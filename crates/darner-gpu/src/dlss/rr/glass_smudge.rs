//! Unbaked forward glass smudges (`DLSS.TransparencyLayer`) and glass-pane motion vectors
//! (`DLSS.TransparencyLayerMvecs`) for DLSS Ray Reconstruction.
//!
//! Translated forward RT-reflective glass pixel shaders (`darner_shader::emit::lower::glass_smudge`)
//! omit diffuse surface smudges from HDR `Color` and write the exact post-fog, post-exposure HDR
//! smudge radiance into a persistent render-resolution `R16G16B16A16_FLOAT` UAV (`raw_smudge`)
//! kept permanently in `D3D12_RESOURCE_STATE_UNORDERED_ACCESS` so parallel worker command lists
//! can write without per-list barriers or clears.
//!
//! At `dlss::dispatch`, [`record`] runs one compute pass that:
//! 1. Reads `raw_smudge` and immediately clears it to zero in-place for the next frame.
//! 2. Masks out pixels occluded by opaque foreground geometry using `glass_layer` vs `primary_depth`
//!    (protecting against late-Z UAV writes from alpha-tested glass shaders behind foreground).
//! 3. Computes exact rigid-camera motion vectors for the glass pane surface at `glass_depth`,
//!    matching `specular_motion.rs`'s `motion_scale` convention, into `DLSS.TransparencyLayerMvecs`.
//!
//! Controlled by `DARNER_RR_GLASS_SMUDGE`:
//! - `additive` / `add` (default): moves HDR smudge radiance to `TransparencyLayer.rgb` with
//!   `a = 0`, keeping `mrt1` transmittance in the game so overlapping/double-drawn glass layers do
//!   not make `TransparencyLayer.a` jump between single- and double-coverage opacity under Ray
//!   Reconstruction.
//! - `full` / `1`: moves premultiplied HDR smudge radiance to `TransparencyLayer.rgb` and smudge
//!   opacity (`saturate(smudge_alpha * fade)`) to `TransparencyLayer.a`, removing
//!   `1 - smudge_alpha` from `mrt1` transmittance.
//! - `strip`: strips smudges from `Color` without passing `TransparencyLayer` to NGX (diagnostic).
//! - `0` / `off` / `false` / `no`: disabled.
//!
//! `DARNER_RR_GLASS_SMUDGE_MV=0` omits `DLSS.TransparencyLayerMvecs` for A/B testing.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use darner_shader::emit::{GLASS_SMUDGE_FULL_BIT, GLASS_SMUDGE_SLOT_MASK};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::{View, color_guides, convert, glass};
use crate::host::HostList;
use crate::object::This;

const LAYER_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
const MVECS_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16_FLOAT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    Additive,
    Full,
    StripOnly,
}

fn parse_mode(value: Option<&str>) -> Mode {
    let Some(v) = value else {
        return Mode::Additive;
    };
    match v.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => Mode::Off,
        "full" | "1" => Mode::Full,
        "strip" | "strip_only" => Mode::StripOnly,
        "additive" | "add" => Mode::Additive,
        _ => Mode::Additive,
    }
}

pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let m = parse_mode(std::env::var("DARNER_RR_GLASS_SMUDGE").ok().as_deref());
        tracing::info!(mode = ?m, "Ray Reconstruction: glass smudge unbaking mode (DARNER_RR_GLASS_SMUDGE)");
        m
    })
}

fn mvecs_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        !std::env::var("DARNER_RR_GLASS_SMUDGE_MV")
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
    })
}

struct State {
    size: [u32; 2],
    /// Persistent UAV written by forward glass PS draws; stays permanently in `UNORDERED_ACCESS`.
    raw_smudge: Option<ID3D12Resource>,
    /// True once `raw_smudge` has been zero-cleared on the GPU at least once.
    cleared: bool,
    /// True while `layer_out` may contain non-zero smudges from a recent active frame.
    layer_dirty: bool,
    /// Dynamic UAV descriptor slot in each bound title view `HostHeap` pointing to `raw_smudge`.
    slots: Vec<(usize, u32)>,
    /// Masked `DLSS.TransparencyLayer` output (rests in `convert::STATE`).
    layer_out: Option<ID3D12Resource>,
    /// Glass-pane `DLSS.TransparencyLayerMvecs` output (rests in `convert::STATE`).
    mvecs_out: Option<ID3D12Resource>,
    /// Logged once when active.
    logged_slot: bool,
}

// SAFETY: COM pointers and descriptor indices guarded by `STATE` mutex.
unsafe impl Send for State {}

static STATE: Mutex<State> = Mutex::new(State {
    size: [0, 0],
    raw_smudge: None,
    cleared: false,
    layer_dirty: true,
    slots: Vec::new(),
    layer_out: None,
    mvecs_out: None,
    logged_slot: false,
});

/// Latest presentation frame (`presented() + 1`) on which a forward RT glass smudge draw bound the
/// UAV; lets [`record`] skip full-screen compute work on glass-free frames.
static LAST_WRITE_FRAME: AtomicU64 = AtomicU64::new(0);

/// Returns the `USER_GLASS_SMUDGE_UAV` root word for a forward glass pixel shader draw,
/// or `0` when disabled, not yet initialized, or targeting an off-screen surface.
pub(crate) fn uav_word(targets: &[usize], depth: usize, view_heap: usize) -> u32 {
    if !super::asked() || targets.len() != 1 || view_heap == 0 {
        return 0;
    }
    let m = mode();
    if m == Mode::Off {
        return 0;
    }
    let color_serial = color_guides::color_serial();
    if color_serial == 0 {
        return 0;
    }
    if crate::resource::host_copy_made(targets[0] as This).map_or(0, |h| h.serial) != color_serial {
        return 0;
    }
    let primary_depth = color_guides::primary_depth_serial();
    if primary_depth != 0 && depth != 0 {
        let d_serial = crate::resource::host_copy_made(depth as This).map_or(0, |h| h.serial);
        if d_serial != 0 && d_serial != primary_depth {
            return 0;
        }
    }
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !st.cleared {
        return 0;
    }
    let Some(raw_smudge) = st.raw_smudge.clone() else {
        return 0;
    };
    let slot = if let Some(&(_, slot)) = st.slots.iter().find(|&&(h, _)| h == view_heap) {
        slot
    } else {
        let Some(host) = crate::host::host() else {
            return 0;
        };
        let Some(host_heap) = crate::descriptor::heap(view_heap as This).host() else {
            return 0;
        };
        let Some(slot) = host_heap.dynamic(1) else {
            return 0;
        };
        let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: LAYER_FORMAT,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 },
            },
        };
        // SAFETY: `raw_smudge` is a live R16G16B16A16_FLOAT UAV texture and `slot` is an owned
        // dynamic descriptor slot in `host_heap`.
        unsafe {
            host.device.CreateUnorderedAccessView(
                &raw_smudge,
                None::<&ID3D12Resource>,
                Some(&desc),
                host_heap.cpu(slot),
            );
        }
        st.slots.push((view_heap, slot));
        if !st.logged_slot {
            st.logged_slot = true;
            tracing::info!(
                slot,
                mode = ?m,
                size = format_args!("{}x{}", st.size[0], st.size[1]),
                "Ray Reconstruction: bound glass smudge UAV descriptor slot"
            );
        }
        slot
    };
    LAST_WRITE_FRAME.store(crate::queue::presented() + 1, Relaxed);
    let flags = if m == Mode::Full { GLASS_SMUDGE_FULL_BIT } else { 0 };
    (slot & GLASS_SMUDGE_SLOT_MASK) | flags
}

pub(super) struct Prepared {
    pub transparency_layer: Option<ID3D12Resource>,
    pub transparency_mvecs: Option<ID3D12Resource>,
}

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=28, b0), DescriptorTable(SRV(t0, numDescriptors=3), UAV(u0, numDescriptors=3))"
cbuffer Constants : register(b0) {
    uint2 size;
    float2 motion_scale;
    float2 jitter;
    float depth_bias;
    float depth_scale;
    uint has_glass;
    uint has_reproj;
    // 0 = active frame (extract + mask + clear), 1 = clear raw_smudge only, 2 = clear layer_out only.
    uint pass_mode;
    uint _pad;
    row_major float4x4 clip_to_previous;
};
Texture2D<uint2> glass_layer_in : register(t0);
Texture2D<float> primary_depth_in : register(t1);
Texture2D<float2> primary_motion_in : register(t2);
RWTexture2D<float4> raw_smudge : register(u0);
RWTexture2D<float4> layer_out : register(u1);
RWTexture2D<float2> mvecs_out : register(u2);

static const float2 ndc_to_uv = float2(0.5, -0.5);

[RootSignature(RS)]
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    if (pass_mode == 1u) {
        raw_smudge[id.xy] = float4(0.0, 0.0, 0.0, 0.0);
        return;
    }
    if (pass_mode == 2u) {
        layer_out[id.xy] = float4(0.0, 0.0, 0.0, 0.0);
        return;
    }
    float4 smudge = raw_smudge[id.xy];
    // Fast path for non-smudged pixels (~85-95% of the frame): skip redundant raw_smudge clear
    // writes, glass_layer/primary_depth reads, and 4x4 reprojection math.
    if (all(smudge == 0.0)) {
        layer_out[id.xy] = float4(0.0, 0.0, 0.0, 0.0);
        mvecs_out[id.xy] = primary_motion_in[id.xy];
        return;
    }
    raw_smudge[id.xy] = float4(0.0, 0.0, 0.0, 0.0);
    bool is_glass = false;
    float glass_depth = 0.0;
    if (has_glass != 0u) {
        uint2 layer = glass_layer_in[id.xy];
        glass_depth = asfloat(layer.y);
        float pdepth = primary_depth_in[id.xy];
        is_glass = (layer.x & 0xffffffu) != 0u && glass_depth > 0.0 && glass_depth >= pdepth * 0.999;
    }
    if (!all(isfinite(smudge))) {
        smudge = float4(0.0, 0.0, 0.0, 0.0);
    }
    float4 clean = is_glass ? float4(max(smudge.rgb, 0.0), saturate(smudge.a)) : float4(0.0, 0.0, 0.0, 0.0);
    layer_out[id.xy] = clean;

    float2 mv = primary_motion_in[id.xy];
    if (is_glass && has_reproj != 0u) {
        float2 ndc = ((float2(id.xy) + 0.5) / float2(size) - 0.5) / ndc_to_uv + jitter;
        float z = depth_scale / (glass_depth + depth_bias);
        if (isfinite(z) && z > 0.0) {
            float4 clip = float4(ndc * z, depth_scale - depth_bias * z, z);
            float4 prev = mul(clip, clip_to_previous);
            if (all(isfinite(prev)) && prev.w > 1e-6) {
                float2 delta = prev.xy / prev.w - ndc;
                float2 cand = delta * ndc_to_uv / motion_scale;
                if (all(isfinite(cand))) {
                    mv = cand;
                }
            }
        }
    }
    mvecs_out[id.xy] = mv;
}
"#;

struct Pipeline {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

// SAFETY: immutable D3D12 pipeline objects.
unsafe impl Send for Pipeline {}
// SAFETY: immutable D3D12 pipeline objects.
unsafe impl Sync for Pipeline {}

fn pipeline(device: &ID3D12Device) -> Result<&'static Pipeline, String> {
    static MADE: OnceLock<Result<Pipeline, String>> = OnceLock::new();
    MADE.get_or_init(|| {
        let code = super::compile_cs(SOURCE, "main")
            .map_err(|e| format!("glass smudge prepare shader: {e}"))?;
        let bytes = code.as_slice();
        // SAFETY: the compiled shader, alive through the creations.
        unsafe {
            let root: ID3D12RootSignature = crate::root_text::make(&device, SOURCE, bytes)
                .map_err(|e| format!("glass smudge root signature: {e}"))?;
            let pso: ID3D12PipelineState = device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() },
                    ..Default::default()
                })
                .map_err(|e| format!("glass smudge PSO: {e}"))?;
            Ok(Pipeline { root, pso })
        }
    })
    .as_ref()
    .map_err(Clone::clone)
}

fn create_raw_uav_texture(device: &ID3D12Device, size: [u32; 2]) -> Result<ID3D12Resource, String> {
    let mut texture: Option<ID3D12Resource> = None;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: LAYER_FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    // SAFETY: plain committed Texture2D created directly in `UNORDERED_ACCESS`.
    unsafe {
        device
            .CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                None,
                &mut texture,
            )
            .map_err(|e| format!("glass smudge raw UAV texture: {e}"))?;
    }
    texture.ok_or_else(|| "glass smudge raw UAV texture missing".into())
}

fn depth_srv_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match format {
        DXGI_FORMAT_R32G8X24_TYPELESS => Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS),
        DXGI_FORMAT_R24G8_TYPELESS => Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS),
        DXGI_FORMAT_R32_TYPELESS => Some(DXGI_FORMAT_R32_FLOAT),
        DXGI_FORMAT_R32_FLOAT | DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS | DXGI_FORMAT_R24_UNORM_X8_TYPELESS => {
            Some(format)
        }
        _ => None,
    }
}

fn uav_barrier(resource: &ID3D12Resource) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                // SAFETY: non-owning copy of live COM pointer for the duration of `ResourceBarrier`.
                pResource: unsafe { std::mem::transmute_copy(resource) },
            }),
        },
    }
}

fn transition_barrier(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: non-owning copy of live COM pointer for the duration of `ResourceBarrier`.
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

/// Prepares `DLSS.TransparencyLayer` and `DLSS.TransparencyLayerMvecs`, and clears `raw_smudge`
/// in-place for the next frame.
#[allow(clippy::too_many_arguments)]
pub(super) fn record(
    host: &HostList,
    render: [u32; 2],
    primary_depth: &ID3D12Resource,
    primary_motion: &ID3D12Resource,
    current: &View,
    previous: Option<&View>,
    mvec_scale: [f32; 2],
    held: &mut Vec<crate::resource::Held>,
    fresh: u64,
) -> Prepared {
    let m = mode();
    if m == Mode::Off || render.contains(&0) {
        return Prepared { transparency_layer: None, transparency_mvecs: None };
    }
    let Some(device) = crate::host::host().map(|h| &h.device) else {
        return Prepared { transparency_layer: None, transparency_mvecs: None };
    };
    let pipe = match pipeline(device) {
        Ok(p) => p,
        Err(why) => {
            tracing::warn!("Ray Reconstruction: {why}");
            return Prepared { transparency_layer: None, transparency_mvecs: None };
        }
    };

    // Allocate or resize persistent textures. On the first frame of a new `raw_smudge` texture,
    // run `pass_mode = 1` (clear raw_smudge) so worker lists never read uninitialized VRAM.
    // On idle frames with zero forward glass smudge draws, clear `layer_out` once (`pass_mode = 2`)
    // and skip the compute pass completely on subsequent idle frames.
    let now = crate::queue::presented() + 1;
    let last_write = LAST_WRITE_FRAME.load(Relaxed);
    let active_frame = last_write != 0 && now.saturating_sub(last_write) <= 1;
    let (raw_smudge, layer_out, mvecs_out, pass_mode) = {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if st.size != render || st.raw_smudge.is_none() {
            let Ok(raw) = create_raw_uav_texture(device, render) else {
                return Prepared { transparency_layer: None, transparency_mvecs: None };
            };
            let Ok(layer) = convert::texture(device, render, LAYER_FORMAT) else {
                return Prepared { transparency_layer: None, transparency_mvecs: None };
            };
            let Ok(mvecs) = convert::texture(device, render, MVECS_FORMAT) else {
                return Prepared { transparency_layer: None, transparency_mvecs: None };
            };
            st.size = render;
            st.raw_smudge = Some(raw);
            st.layer_out = Some(layer);
            st.mvecs_out = Some(mvecs);
            st.slots.clear();
            st.cleared = false;
            st.layer_dirty = true;
            st.logged_slot = false;
        }
        let mode_code = if !st.cleared {
            st.cleared = true;
            st.layer_dirty = true;
            1u32
        } else if active_frame {
            st.layer_dirty = true;
            0u32
        } else if st.layer_dirty {
            st.layer_dirty = false;
            2u32
        } else {
            3u32
        };
        (
            st.raw_smudge.clone().expect("raw_smudge allocated"),
            st.layer_out.clone().expect("layer_out allocated"),
            st.mvecs_out.clone().expect("mvecs_out allocated"),
            mode_code,
        )
    };

    // Idle frame with an already-clean zero `layer_out`: skip dispatch and barriers completely.
    if pass_mode == 3u32 {
        if m == Mode::StripOnly {
            return Prepared { transparency_layer: None, transparency_mvecs: None };
        }
        host.keep(&layer_out);
        let with_mvecs = mvecs_enabled();
        let mvecs = if with_mvecs {
            host.keep(primary_motion);
            Some(primary_motion.clone())
        } else {
            None
        };
        return Prepared { transparency_layer: Some(layer_out), transparency_mvecs: mvecs };
    }

    // Optional glass layer SRV for visibility masking & glass_depth (only needed on active frames).
    let glass_layer = if pass_mode == 0u32 {
        glass::latest_layer_resource(fresh).and_then(|res| {
            let (tex, _) = super::prepared_texture(host, res, "glass smudge layer", held, render).ok()?;
            // SAFETY: live host texture.
            let d = unsafe { tex.GetDesc() };
            (d.Format == DXGI_FORMAT_R32G32_UINT && d.Width >= u64::from(render[0]) && d.Height >= render[1])
                .then_some(tex)
        })
    } else {
        None
    };

    // SAFETY: live host textures.
    let (depth_desc, motion_desc) = unsafe { (primary_depth.GetDesc(), primary_motion.GetDesc()) };
    let Some(depth_fmt) = depth_srv_format(depth_desc.Format) else {
        return Prepared { transparency_layer: None, transparency_mvecs: None };
    };
    if !matches!(motion_desc.Format, DXGI_FORMAT_R16G16_FLOAT | DXGI_FORMAT_R32G32_FLOAT) {
        return Prepared { transparency_layer: None, transparency_mvecs: None };
    }

    let matrix = if pass_mode == 0u32 { previous.map(|p| current.clip_to_previous(p)) } else { None };
    let valid_reproj = matrix.is_some_and(|mat| {
        !mvec_scale.iter().any(|v| !v.is_finite() || *v == 0.0)
            && !current.jitter.iter().any(|v| !v.is_finite())
            && current.projection[2][2].is_finite()
            && current.projection[3][2].is_finite()
            && current.projection[3][2] != 0.0
            && !mat.iter().flatten().any(|v| !v.is_finite())
    });

    let mut constants = [0u32; 28];
    constants[0] = render[0];
    constants[1] = render[1];
    constants[2] = mvec_scale[0].to_bits();
    constants[3] = mvec_scale[1].to_bits();
    constants[4] = current.jitter[0].to_bits();
    constants[5] = current.jitter[1].to_bits();
    constants[6] = current.projection[2][2].to_bits();
    constants[7] = current.projection[3][2].to_bits();
    constants[8] = u32::from(glass_layer.is_some());
    constants[9] = u32::from(valid_reproj);
    constants[10] = pass_mode;
    constants[11] = 0;
    if let Some(mat) = matrix.filter(|_| valid_reproj) {
        for (out, val) in constants[12..28].iter_mut().zip(mat.into_iter().flatten()) {
            *out = val.to_bits();
        }
    }

    let Ok(slice) = super::alloc_descriptors(device, 6) else {
        return Prepared { transparency_layer: None, transparency_mvecs: None };
    };

    let srv_state = D3D12_RESOURCE_STATES(convert::STATE as i32);
    // SAFETY: live descriptors, textures, and open host command list.
    unsafe {
        // t0: glass_layer_in (or null Texture2D<uint2> when unavailable)
        let glass_srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32G32_UINT,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
            },
        };
        device.CreateShaderResourceView(glass_layer.as_ref(), Some(&glass_srv), slice.at(0));

        // t1: primary_depth_in
        let depth_srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: depth_fmt,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
            },
        };
        device.CreateShaderResourceView(primary_depth, Some(&depth_srv), slice.at(1));

        // t2: primary_motion_in
        let motion_srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: motion_desc.Format,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
            },
        };
        device.CreateShaderResourceView(primary_motion, Some(&motion_srv), slice.at(2));

        // u0: raw_smudge, u1: layer_out, u2: mvecs_out
        for (idx, (tex, fmt)) in [
            (&raw_smudge, LAYER_FORMAT),
            (&layer_out, LAYER_FORMAT),
            (&mvecs_out, MVECS_FORMAT),
        ]
        .into_iter()
        .enumerate()
        {
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: fmt,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 },
                },
            };
            device.CreateUnorderedAccessView(tex, None::<&ID3D12Resource>, Some(&uav), slice.at(3 + idx));
        }

        match pass_mode {
            1u32 => {
                host.list.ResourceBarrier(&[uav_barrier(&raw_smudge)]);
            }
            2u32 => {
                host.list.ResourceBarrier(&[transition_barrier(
                    &layer_out,
                    srv_state,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                )]);
            }
            _ => {
                host.list.ResourceBarrier(&[
                    uav_barrier(&raw_smudge),
                    transition_barrier(&layer_out, srv_state, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                    transition_barrier(&mvecs_out, srv_state, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                ]);
            }
        }

        host.list.SetDescriptorHeaps(&[Some(slice.heap.clone())]);
        host.list.SetComputeRootSignature(&pipe.root);
        host.list.SetPipelineState(&pipe.pso);
        host.list.SetComputeRoot32BitConstants(0, constants.len() as u32, constants.as_ptr().cast(), 0);
        host.list.SetComputeRootDescriptorTable(1, slice.gpu_handle());
        host.list.Dispatch(render[0].div_ceil(8), render[1].div_ceil(8), 1);

        match pass_mode {
            1u32 => {
                host.list.ResourceBarrier(&[uav_barrier(&raw_smudge)]);
            }
            2u32 => {
                host.list.ResourceBarrier(&[transition_barrier(
                    &layer_out,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    srv_state,
                )]);
            }
            _ => {
                host.list.ResourceBarrier(&[
                    uav_barrier(&raw_smudge),
                    transition_barrier(&layer_out, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, srv_state),
                    transition_barrier(&mvecs_out, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, srv_state),
                ]);
            }
        }
    }

    host.keep(&raw_smudge);
    host.keep(&layer_out);
    if pass_mode == 0u32 {
        host.keep(&mvecs_out);
    }
    if let Some(ref g) = glass_layer {
        host.keep(g);
    }
    host.keep(primary_depth);
    host.keep(primary_motion);

    if pass_mode == 1u32 || m == Mode::StripOnly {
        return Prepared { transparency_layer: None, transparency_mvecs: None };
    }
    let with_mvecs = mvecs_enabled();
    super::once!(
        info,
        mode = ?m,
        with_mvecs,
        "Ray Reconstruction: tagged DLSS.TransparencyLayer for unbaked glass smudges"
    );
    let mvecs = if with_mvecs {
        if pass_mode == 2u32 { Some(primary_motion.clone()) } else { Some(mvecs_out) }
    } else {
        None
    };
    Prepared {
        transparency_layer: Some(layer_out),
        transparency_mvecs: mvecs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_smudge_mode_defaults_to_additive() {
        assert_eq!(parse_mode(None), Mode::Additive);
        assert_eq!(parse_mode(Some("additive")), Mode::Additive);
        assert_eq!(parse_mode(Some("add")), Mode::Additive);
        assert_eq!(parse_mode(Some("1")), Mode::Full);
        assert_eq!(parse_mode(Some("full")), Mode::Full);
        assert_eq!(parse_mode(Some("strip")), Mode::StripOnly);
        assert_eq!(parse_mode(Some("0")), Mode::Off);
        assert_eq!(parse_mode(Some("off")), Mode::Off);
    }

    #[cfg(windows)]
    #[test]
    fn compiles_glass_smudge_prepare_shader() {
        let bytecode = super::super::compile_cs(super::SOURCE, "main")
            .expect("glass smudge prepare HLSL must compile");
        assert!(!bytecode.is_empty());
        crate::root_text::check::compute(super::SOURCE, &[&bytecode]);
    }
}
