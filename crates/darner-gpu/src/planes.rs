//! The display planes of a present, drawn into the window's back buffer.
//!
//! The title hands the display one or two planes with each present
//! (`frame_end`): its back buffer, and, where its video settings ask for a
//! user interface of its own size (its Series S preset does), a second
//! back buffer that its HUD phase draws the whole interface into: start
//! screen, menus, map, HUD (`pass_rphase_hud_postfx_q`; with one plane it
//! draws the interface into a target of its own and lays that over its
//! back buffer itself). Each plane covers the whole screen (the placement
//! it passes is the constant 0, 0, 1, 1) whatever its size, and the
//! console's display lays them over each other.
//!
//! Here the window's back buffer is the screen: every plane is drawn over
//! all of it, stretched if it is of another size, the base plane as it is
//! and each other one, in the order the title gives them, blended over what
//! is there by its alpha. The blend takes the plane's colours as already
//! weighted by its alpha (one, one minus alpha): that is what blending
//! interface elements into a cleared target leaves in it.
//!
//! The base is the first plane, except under an HDR output mode with two
//! planes: there `frame_end` gives the interface first (sRGB, 8 bits) and
//! the scene second (HDR10 colour space, 10 bits), and the scene is the
//! base, the interface blended over it (`queue::base_plane`).
//!
//! Not read in the title: the blend its own one-plane path uses for the
//! same picture.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const SOURCE: &str = r#"
Texture2D<float4> plane : register(t0);
SamplerState stretch : register(s0);
cbuffer Params : register(b0) {
    float exposure_mul;
    float paper_white_nits;
    uint flags;
    float shadow_lift;
};
struct Corner {
    float4 at : SV_Position;
    float2 uv : TEXCOORD0;
};
Corner corner(uint i : SV_VertexID) {
    Corner c;
    c.uv = float2(float(i & 1), float(i >> 1)) * 2.0;
    c.at = float4(c.uv.x * 2.0 - 1.0, 1.0 - c.uv.y * 2.0, 0.0, 1.0);
    return c;
}
float3 pq_to_linear(float3 pq) {
    float3 p = pow(max(pq, 0.0), 1.0 / 78.84375);
    float3 num = max(p - 0.8359375, 0.0);
    float3 den = max(18.8515625 - 18.6875 * p, 1e-6);
    return pow(num / den, 1.0 / 0.1593017578125) * 10000.0;
}
float3 linear_to_pq(float3 nits) {
    float3 y = saturate(nits / 10000.0);
    float3 p = pow(y, 0.1593017578125);
    return pow((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p), 78.84375);
}
// Supersampling's downscale (flags & 4, `darner_core::supersample`): each window pixel is the
// average of the plane's pixels it covers, each weighted by the part of it covered (an area, or
// box, filter), in linear light: (flags >> 3) & 3 says how the plane is encoded, 0 linear
// (scRGB, or a premultiplied interface plane averaged as it is), 1 gamma 2.2 (SDR), 2 PQ (HDR10).
float3 to_linear(float3 c, uint encoding) {
    if (encoding == 1u) return pow(max(c, 0.0), 2.2);
    if (encoding == 2u) return pq_to_linear(c);
    return c;
}
float3 from_linear(float3 c, uint encoding) {
    if (encoding == 1u) return pow(max(c, 0.0), 1.0 / 2.2);
    if (encoding == 2u) return linear_to_pq(c);
    return c;
}
float4 area(float2 uv, float2 foot, uint encoding) {
    uint w, h;
    plane.GetDimensions(w, h);
    float2 size = float2(w, h);
    // The window pixel's footprint on the plane, in the plane's pixels.
    float2 span = foot * size;
    float2 lo = uv * size - span * 0.5;
    float2 hi = lo + span;
    int2 first = int2(floor(lo));
    int2 last = int2(ceil(hi)) - 1;
    float4 sum = 0.0;
    float weights = 0.0;
    // At most 6 pixels each way: factors up to 5 (the filter is asked for up to 2).
    [loop] for (int j = 0; j < 6; j++) {
        int y = first.y + j;
        if (y > last.y) break;
        float wy = min(hi.y, y + 1.0) - max(lo.y, float(y));
        [loop] for (int i = 0; i < 6; i++) {
            int x = first.x + i;
            if (x > last.x) break;
            float wx = min(hi.x, x + 1.0) - max(lo.x, float(x));
            float4 t = plane.Load(int3(clamp(int2(x, y), int2(0, 0), int2(size) - 1), 0));
            t.rgb = to_linear(t.rgb, encoding);
            sum += t * (wx * wy);
            weights += wx * wy;
        }
    }
    float4 col = sum / max(weights, 1e-6);
    col.rgb = from_linear(col.rgb, encoding);
    return col;
}
float4 texel(Corner c) : SV_Target {
    // The footprint before any branch (derivatives of the full-screen triangle's uv).
    float2 foot = float2(abs(ddx(c.uv.x)), abs(ddy(c.uv.y)));
    float4 col;
    [branch] if ((flags & 4u) != 0u) {
        col = area(c.uv, foot, (flags >> 3) & 3u);
    } else {
        col = plane.Sample(stretch, c.uv);
    }
    // flags & 2: SDR UI plane over HDR10 PQ back buffer
    if ((flags & 2u) != 0u) {
        float3 lin709 = pow(saturate(col.rgb), 2.2);
        float3 lin2020 = float3(
            0.6274039 * lin709.r + 0.3292830 * lin709.g + 0.0433131 * lin709.b,
            0.0690973 * lin709.r + 0.9195404 * lin709.g + 0.0113623 * lin709.b,
            0.0163914 * lin709.r + 0.0880133 * lin709.g + 0.8955953 * lin709.b
        );
        col.rgb = linear_to_pq(lin2020 * paper_white_nits);
        return col;
    }
    if (exposure_mul != 1.0) {
        if ((flags & 1u) != 0u) {
            col.rgb = linear_to_pq(pq_to_linear(col.rgb) * exposure_mul);
        } else {
            float3 lin = pow(max(col.rgb, 0.0), 2.2) * exposure_mul;
            col.rgb = pow(saturate(lin), 1.0 / 2.2);
        }
    }
    // DARNER_SHADOW_LIFT (F1 > Lighting > Gray shadow lift): dark scene pixels lifted in
    // display space, bright and saturated ones kept (Darner's compose pass). SDR only.
    if (shadow_lift > 0.0 && (flags & 1u) == 0u) {
        float dark = saturate(1.0 - 2.0 * max(col.r, max(col.g, col.b)));
        col.rgb += shadow_lift * dark * dark;
    }
    return col;
}
"#;

/// Live exposure offset in EV (`DARNER_EXPOSURE`, -2.0 to +2.0, 0.0 = off), stored as f32 bits.
static EXPOSURE_EV: AtomicU32 = AtomicU32::new(0);

/// Sets the live exposure offset in EV (clamped to `-2.0..=2.0`, 0.0 = off).
pub fn ask_exposure(ev: f64) {
    let clamped = if ev.is_finite() { (ev as f32).clamp(-2.0, 2.0) } else { 0.0 };
    EXPOSURE_EV.store(clamped.to_bits(), Ordering::Relaxed);
}

/// Current exposure offset in EV.
pub fn exposure_ev() -> f32 {
    f32::from_bits(EXPOSURE_EV.load(Ordering::Relaxed))
}

/// Whether a non-zero exposure offset is currently active.
pub(crate) fn exposure_active() -> bool {
    exposure_ev().abs() > 1e-4
}

/// The gray shadow lift (`DARNER_SHADOW_LIFT`, F1 > Lighting, Darner's row): 0 (off) to 0.3,
/// read from the variable at the first ask, then as the menu sets it (live). Stored as f32 bits;
/// `u32::MAX` while not read yet.
static SHADOW_LIFT: AtomicU32 = AtomicU32::new(u32::MAX);

/// A lift from the switch's text: a finite number clamped to 0..=0.3; anything else 0.
fn parse_lift(value: Option<&str>) -> f32 {
    value.and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0).clamp(0.0, 0.3)
}

/// The gray shadow lift now.
pub fn shadow_lift() -> f32 {
    let bits = SHADOW_LIFT.load(Ordering::Relaxed);
    if bits != u32::MAX {
        return f32::from_bits(bits);
    }
    let lift = parse_lift(std::env::var("DARNER_SHADOW_LIFT").ok().as_deref());
    // (A set from the menu in between wins.)
    let _ = SHADOW_LIFT.compare_exchange(u32::MAX, lift.to_bits(), Ordering::Relaxed, Ordering::Relaxed);
    f32::from_bits(SHADOW_LIFT.load(Ordering::Relaxed))
}

/// Sets the gray shadow lift at once (the F1 row), from its text.
pub fn set_shadow_lift(value: &str) {
    SHADOW_LIFT.store(parse_lift(Some(value)).to_bits(), Ordering::Relaxed);
}

/// Whether the picture is drawn rather than copied: an exposure offset or a shadow lift.
pub(crate) fn picture_adjusted() -> bool {
    exposure_active() || shadow_lift() > 0.0
}

/// Status string for the F10 settings menu.
pub fn exposure_status() -> String {
    let ev = exposure_ev();
    if ev.abs() <= 1e-4 {
        String::new()
    } else {
        let sign_ev = format!("{ev:+.2}");
        let mul = format!("{:.2}", ev.exp2());
        darner_core::i18n::format("status.exposure_active", &[&sign_ev, &mul])
    }
}

/// Views of planes, in a heap of ours used as a ring: a view lasts until
/// its list has run, and a present records one for each plane it draws.
const VIEWS: u32 = 64;

/// What the planes are drawn with: the heap of their views, the root
/// signature, and a pipeline for each back buffer format, blending or not
/// (`None`: the host refused).
struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    made: Mutex<Vec<(i32, bool, Option<ID3D12PipelineState>)>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| match Pass::new(device) {
        Ok(pass) => Some(pass),
        Err(e) => {
            tracing::warn!(error = %e, "present planes: nothing to draw them with, only the first is shown, if it has the window's size");
            None
        }
    })
    .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
        };
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: 4,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at the live parameter, range and
        // sampler; the blob's bytes are used before it is dropped; plain
        // heap creation and queries.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
                root,
                made: Mutex::default(),
            })
        }
    }

    /// The pipeline that draws into a target of `format`, blending over it
    /// (`blend`) or not.
    fn pipeline(&self, device: &ID3D12Device, format: DXGI_FORMAT, blend: bool) -> Option<ID3D12PipelineState> {
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, pipeline)) = made.iter().find(|m| (m.0, m.1) == (format.0, blend)) {
            return pipeline.clone();
        }
        let pipeline = match self.make(device, format, blend) {
            Ok(pipeline) => Some(pipeline),
            Err(e) => {
                tracing::warn!(error = %e, format = format.0, blend, "present planes: no pipeline to draw one, it is not shown");
                None
            }
        };
        made.push((format.0, blend, pipeline.clone()));
        pipeline
    }

    fn make(&self, device: &ID3D12Device, format: DXGI_FORMAT, blend: bool) -> windows::core::Result<ID3D12PipelineState> {
        use windows::core::s;
        let vs = crate::host::compile(SOURCE, s!("corner"), s!("vs_5_1"))?;
        let ps = crate::host::compile(SOURCE, s!("texel"), s!("ps_5_1"))?;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() };
        let mut blending = D3D12_BLEND_DESC::default();
        blending.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: blend.into(),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            LogicOp: D3D12_LOGIC_OP_NOOP,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let mut targets = [DXGI_FORMAT_UNKNOWN; 8];
        targets[0] = format;
        // SAFETY: the description points at live data through the call.
        unsafe {
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
                VS: code(&vs[..]),
                PS: code(&ps[..]),
                BlendState: blending,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: targets,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            device.CreateGraphicsPipelineState(&desc)
        }
    }
}

/// Records into `list`, a list of the layer's own, the draw of `plane`
/// over all of `back`: `back` a render target of `size` and `format`,
/// `plane` readable by pixel shaders and viewed as `viewed`; blended over
/// what `back` holds (`blend`) or in place of it. The draw sets the list's
/// descriptor heap, root signature, pipeline, target, viewport, scissor
/// and topology and puts none of them back. False if nothing was drawn.
/// Computes an aspect-preserving viewport inside `buf` (`[buf_w, buf_h]`) for a window
/// client size `win` (`[win_w, win_h]`) so DWM's stretch onto 16:10 (`1920x1200`),
/// 21:9 (`3440x1440`), or 32:9 (`5120x1440`) monitors produces unstretched square pixels
/// with black letterbox/pillarbox bars (Issue #22). Returns `None` when the aspect ratio
/// already matches within 1% (all 16:9 monitors) or when `DARNER_STRETCH=1` is set.
fn aspect_viewport_for(buf: [u32; 2], win: [u32; 2]) -> Option<D3D12_VIEWPORT> {
    if buf[0] == 0 || buf[1] == 0 || win[0] == 0 || win[1] == 0 {
        return None;
    }
    let buf_ar = buf[0] as f32 / buf[1] as f32;
    let win_ar = win[0] as f32 / win[1] as f32;
    if (win_ar - buf_ar).abs() / buf_ar < 0.01 {
        return None;
    }
    let (bw, bh) = (buf[0] as f32, buf[1] as f32);
    let (x, y, w, h) = if win_ar < buf_ar {
        // Taller monitor (e.g. 1920x1200 16:10): letterbox top & bottom.
        let h = bh * (win_ar / buf_ar);
        (0.0, (bh - h) * 0.5, bw, h)
    } else {
        // Wider monitor (e.g. 3440x1440 21:9, 5120x1440 32:9): pillarbox left & right.
        let w = bw * (buf_ar / win_ar);
        ((bw - w) * 0.5, 0.0, w, bh)
    };
    Some(D3D12_VIEWPORT {
        TopLeftX: x,
        TopLeftY: y,
        Width: w,
        Height: h,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    })
}

/// Whether the title's full-screen pause menu or map is up (`darner-hle` sets it
/// for the known build).
static PAUSE_PROBE: OnceLock<fn() -> bool> = OnceLock::new();

/// Sets the check [`pause_bars`] asks.
pub fn set_pause_probe(probe: fn() -> bool) {
    let _ = PAUSE_PROBE.set(probe);
}

/// Black bars beside the menus' 16:9 picture on a wide output while the title's
/// pause menu or map shows: the world went on showing in the strips beside the
/// map (ultrawide feedback, 12-17). `DARNER_PAUSE_BARS=0` leaves the world there.
fn pause_bars() -> bool {
    static ON: darner_core::live::Live<bool> = darner_core::live::Live::new(|| std::env::var("DARNER_PAUSE_BARS").map_or(true, |v| v.trim() != "0"));
    ON.get() && PAUSE_PROBE.get().is_some_and(|probe| probe())
}

/// How far the title's cutscene bars are in, 0 (none) to 1 (`darner-hle` sets it for the
/// known build).
static LETTERBOX_PROBE: OnceLock<fn() -> f32> = OnceLock::new();

/// Sets the reading [`letterbox`] asks.
pub fn set_letterbox_probe(probe: fn() -> f32) {
    let _ = LETTERBOX_PROBE.set(probe);
}

/// The title's cutscene bars now, 0 to 1; anything else read counts as none.
fn letterbox() -> f32 {
    LETTERBOX_PROBE.get().map_or(0.0, |probe| Some(probe()).filter(|v| v.is_finite() && (0.0..=1.0).contains(v)).unwrap_or(0.0))
}

/// The top and bottom ends of the side `strips` as deep as the title's cutscene bars, `blend`
/// of the way in. The title draws those bars into its 16:9 menu plane, for a 2:1 picture (80 of
/// 1440 lines each); beside the plane a wide output showed the scene's own shallower ones, so
/// the bars had steps in them.
fn letterbox_ends(strips: &[RECT], blend: f32) -> Vec<RECT> {
    strips
        .iter()
        .flat_map(|r| {
            let deep = ((r.bottom - r.top) as f32 / 18.0 * blend).round() as i32;
            [RECT { bottom: r.top + deep, ..*r }, RECT { top: r.bottom - deep, ..*r }]
        })
        .filter(|r| r.bottom > r.top)
        .collect()
}

/// The strips left and right of a `width` wide picture centred in `vp`, in whole
/// pixels; none narrower than a pixel.
fn side_strips(vp: &D3D12_VIEWPORT, width: f32) -> Vec<RECT> {
    let (top, bottom) = (vp.TopLeftY.round() as i32, (vp.TopLeftY + vp.Height).round() as i32);
    let left = (vp.TopLeftX + (vp.Width - width) * 0.5).floor() as i32;
    let right = (vp.TopLeftX + (vp.Width + width) * 0.5).ceil() as i32;
    let (x0, x1) = (vp.TopLeftX.round() as i32, (vp.TopLeftX + vp.Width).round() as i32);
    [RECT { left: x0, top, right: left, bottom }, RECT { left: right, top, right: x1, bottom }]
        .into_iter()
        .filter(|r| r.right > r.left && r.bottom > r.top)
        .collect()
}

pub(crate) fn aspect_viewport(buf: [u32; 2]) -> Option<D3D12_VIEWPORT> {
    static STRETCH: darner_core::live::Live<bool> = darner_core::live::Live::new(|| std::env::var("DARNER_STRETCH").is_ok_and(|v| v.trim() == "1"));
    if STRETCH.get() {
        return None;
    }
    let win = crate::host::shown_client_size()?;
    aspect_viewport_for(buf, win)
}

/// Where the picture shows in the window's client area, as fractions of it
/// (left, top, width, height), when it is pillarboxed or letterboxed there; none
/// when it fills the client. The map's mouse places the cursor in it.
pub fn picture_in_client() -> Option<[f32; 4]> {
    let size = crate::host::output_size()?;
    aspect_viewport(size).map(|vp| fractions(&vp, size))
}

fn fractions(vp: &D3D12_VIEWPORT, size: [u32; 2]) -> [f32; 4] {
    let (w, h) = (size[0] as f32, size[1] as f32);
    [vp.TopLeftX / w, vp.TopLeftY / h, vp.Width / w, vp.Height / h]
}

/// `DARNER_SUPERSAMPLING_FILTER=0`: supersampling's output stretched down by
/// the sampler, as before (to compare); on by default.
fn filter_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("DARNER_SUPERSAMPLING_FILTER").map_or(true, |v| v.trim() != "0"))
}

/// The size a plane is drawn at in a `size` back buffer: its viewport's.
fn window_extent(size: [u32; 2], viewport: Option<D3D12_VIEWPORT>) -> [u32; 2] {
    match viewport {
        Some(vp) => [vp.Width.round().max(1.0) as u32, vp.Height.round().max(1.0) as u32],
        None => size,
    }
}

/// How the shader's downscale reads a plane in `viewed` format
/// (`(flags >> 3) & 3`): 0 linear (scRGB, or an interface plane, whose
/// premultiplied colours are averaged as they are), 2 PQ (the HDR10 scene),
/// 1 gamma 2.2 (an SDR scene).
fn encoding_of(viewed: DXGI_FORMAT, hdr: bool, blend: bool) -> u32 {
    if blend || viewed == DXGI_FORMAT_R16G16B16A16_FLOAT {
        0
    } else if hdr {
        2
    } else {
        1
    }
}

/// The shader's downscale flags for a `plane`-sized plane drawn at
/// `drawn` in the window: on (4, with the encoding in bits 3 and 4) when
/// supersampling asks for it (`on`) and the plane is larger than where it is
/// drawn along either axis; else none (the sampler's stretch).
fn downscale_flags(on: bool, plane: (u32, u32), drawn: [u32; 2], encoding: u32) -> u32 {
    if on && (plane.0 > drawn[0] || plane.1 > drawn[1]) { 4 | (encoding & 3) << 3 } else { 0 }
}

pub(crate) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    size: [u32; 2],
    format: DXGI_FORMAT,
    plane: &ID3D12Resource,
    viewed: DXGI_FORMAT,
    blend: bool,
) -> bool {
    // The trainer's Hide HUD: a plane laid over the base is the title's interface.
    if blend && crate::hudless::interface_hidden() {
        return true;
    }
    let Some(pass) = pass(&host.device) else { return false };
    let Some(pipeline) = pass.pipeline(&host.device, format, blend) else { return false };
    let slot = pass.next.fetch_add(1, Ordering::Relaxed) % VIEWS;
    let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: viewed,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let cpu = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + (slot * pass.step) as usize };
    let gpu = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) };
    let target = host.rtv(0, Some(back), None);
    // SAFETY: an open list; a slot of our heap; live resources and objects
    // (the pass's own live as long as the process).
    unsafe {
        host.device.CreateShaderResourceView(plane, Some(&view), cpu);
        crate::shows::wrote(cpu, Some(plane), "as a pass's view of a plane");
        list.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        list.SetGraphicsRootSignature(&pass.root);
        list.SetPipelineState(&pipeline);
        list.SetGraphicsRootDescriptorTable(0, gpu);
        let hdr = crate::hdr::hdr_active();
        let exposure_mul = if blend { 1.0f32 } else { exposure_ev().exp2() };
        let paper_white = crate::hdr::paper_white();
        let flags: u32 = if hdr && blend {
            2
        } else if hdr {
            1
        } else {
            0
        };
        // Supersampling: Darner's own downscale of a plane larger than where it is drawn.
        let source = plane.GetDesc();
        let flags = flags | downscale_flags(
            darner_core::supersample::active().is_some() && filter_on(),
            (source.Width as u32, source.Height),
            window_extent(size, aspect_viewport(size)),
            encoding_of(viewed, hdr, blend),
        );
        let lift = if blend { 0.0f32 } else { shadow_lift() };
        let constants = [exposure_mul.to_bits(), paper_white.to_bits(), flags, lift.to_bits()];
        list.SetGraphicsRoot32BitConstants(1, constants.len() as u32, constants.as_ptr().cast(), 0);
        let window_viewport = aspect_viewport(size);
        let mut vp = window_viewport.unwrap_or(D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: size[0] as f32,
            Height: size[1] as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        });
        if blend && !crate::hud_layout::active()
            && darner_core::NATIVE_OUTPUT.get() == Some(&(size[0], size[1])) {
            if source.Height > 0 && source.Width * 9 == u64::from(source.Height) * 16 {
                let width = vp.Width * (size[1] as f32 * 16.0 / 9.0) / size[0] as f32;
                // The cutscene bars go two pixels under the plane, which is drawn over them: at a
                // width that is no whole number its edge column let the scene through.
                let strips = if pause_bars() { side_strips(&vp, width) } else { letterbox_ends(&side_strips(&vp, width - 4.0), letterbox()) };
                if !strips.is_empty() {
                    list.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0], Some(&strips));
                }
                vp.TopLeftX += (vp.Width - width) * 0.5;
                vp.Width = width;
            }
        }
        if !blend && window_viewport.is_some() {
            list.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0], None);
        }
        list.OMSetRenderTargets(1, Some(&target), false, None);
        list.RSSetViewports(&[vp]);
        list.RSSetScissorRects(&[RECT { left: 0, top: 0, right: size[0] as i32, bottom: size[1] as i32 }]);
        list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(4));
        list.DrawInstanced(3, 1, 0, 0);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both programs of the pass compile, the downscale's loops and derivatives with them.
    #[test]
    fn the_pass_compiles() {
        use windows::core::s;
        crate::host::compile(SOURCE, s!("corner"), s!("vs_5_1")).unwrap();
        crate::host::compile(SOURCE, s!("texel"), s!("ps_5_1")).unwrap();
    }

    /// Supersampling's downscale runs only when asked and the plane is larger than where it
    /// is drawn; Off keeps the sampler's stretch.
    #[test]
    fn the_downscale_runs_only_for_a_larger_plane_with_supersampling() {
        let window = [2560, 1440];
        assert_eq!(downscale_flags(true, (3840, 2160), window, 1), 4 | 1 << 3);
        assert_eq!(downscale_flags(true, (3840, 2160), window, 2), 4 | 2 << 3);
        assert_eq!(downscale_flags(true, (3840, 2160), window, 0), 4);
        // Not asked (Off, or DARNER_SUPERSAMPLING_FILTER=0): the stretch.
        assert_eq!(downscale_flags(false, (3840, 2160), window, 1), 0);
        // A plane of the window's size or smaller (an interface plane at 1440p): the stretch.
        assert_eq!(downscale_flags(true, (2560, 1440), window, 1), 0);
        assert_eq!(downscale_flags(true, (1920, 1080), window, 1), 0);
        // Larger along one axis only (a letterboxed viewport): the filter.
        assert_eq!(downscale_flags(true, (3840, 2160), [3440, 1440], 1) & 4, 4);
    }

    /// HDR10 is averaged as light (PQ decoded), SDR through gamma 2.2, scRGB and the
    /// premultiplied interface as they are.
    #[test]
    fn each_plane_is_averaged_in_its_light() {
        assert_eq!(encoding_of(DXGI_FORMAT_R10G10B10A2_UNORM, true, false), 2);
        assert_eq!(encoding_of(DXGI_FORMAT_R10G10B10A2_UNORM, false, false), 1);
        assert_eq!(encoding_of(DXGI_FORMAT_R8G8B8A8_UNORM, false, false), 1);
        assert_eq!(encoding_of(DXGI_FORMAT_R16G16B16A16_FLOAT, true, false), 0);
        assert_eq!(encoding_of(DXGI_FORMAT_R8G8B8A8_UNORM, true, true), 0);
        assert_eq!(encoding_of(DXGI_FORMAT_R8G8B8A8_UNORM, false, true), 0);
    }

    #[test]
    fn a_plane_is_drawn_at_its_viewport_s_size() {
        assert_eq!(window_extent([2560, 1440], None), [2560, 1440]);
        let vp = D3D12_VIEWPORT { TopLeftX: 440.0, TopLeftY: 0.0, Width: 2560.0, Height: 1440.0, MinDepth: 0.0, MaxDepth: 1.0 };
        assert_eq!(window_extent([3440, 1440], Some(vp)), [2560, 1440]);
    }

    #[test]
    fn the_lift_is_clamped_and_read_from_its_text() {
        assert_eq!(parse_lift(None), 0.0);
        assert_eq!(parse_lift(Some("")), 0.0);
        assert_eq!(parse_lift(Some("0.12")), 0.12);
        assert_eq!(parse_lift(Some(" 0.3 ")), 0.3);
        assert_eq!(parse_lift(Some("1")), 0.3);
        assert_eq!(parse_lift(Some("-1")), 0.0);
        assert_eq!(parse_lift(Some("nan")), 0.0);
    }

    /// The menu's thread sets it while present threads read it: every read is a value set.
    #[test]
    fn the_lift_is_set_live_across_threads() {
        set_shadow_lift("0.06");
        std::thread::scope(|s| {
            s.spawn(|| {
                for i in 0..1000 {
                    set_shadow_lift(if i % 2 == 0 { "0.15" } else { "0.06" });
                }
            });
            for _ in 0..1000 {
                let v = shadow_lift();
                assert!(v == 0.06 || v == 0.15, "{v}");
            }
        });
        set_shadow_lift("0");
        assert_eq!(shadow_lift(), 0.0);
    }

    #[test]
    fn the_cutscene_bars_go_on_beside_the_menu_plane_at_21_9() {
        let vp = D3D12_VIEWPORT { Width: 3440.0, Height: 1440.0, MaxDepth: 1.0, ..Default::default() };
        let strips = side_strips(&vp, 2560.0);
        let ends: Vec<_> = letterbox_ends(&strips, 1.0).iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect();
        assert_eq!(ends, [(0, 0, 440, 80), (0, 1360, 440, 1440), (3000, 0, 3440, 80), (3000, 1360, 3440, 1440)]);
        assert!(letterbox_ends(&strips, 0.0).is_empty());
        assert!(letterbox_ends(&[], 1.0).is_empty());
    }

    #[test]
    fn the_pause_bars_cover_what_the_menus_leave_at_21_9() {
        let vp = D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: 3440.0, Height: 1440.0, MinDepth: 0.0, MaxDepth: 1.0 };
        let strips = side_strips(&vp, 2560.0);
        assert_eq!(strips.len(), 2);
        assert_eq!((strips[0].left, strips[0].right, strips[0].bottom), (0, 440, 1440));
        assert_eq!((strips[1].left, strips[1].right), (3000, 3440));
        // A 16:9 output: nothing beside the menus.
        let vp = D3D12_VIEWPORT { Width: 2560.0, ..vp };
        assert!(side_strips(&vp, 2560.0).is_empty());
    }

    #[test]
    fn a_pillarboxed_picture_s_place_is_given_as_fractions_of_the_client() {
        // 1920x1080 shown on 3440x1440: the picture is 2560 of 3440 wide, centred.
        let vp = aspect_viewport_for([1920, 1080], [3440, 1440]).expect("pillarboxed");
        let [x, y, w, h] = fractions(&vp, [1920, 1080]);
        assert!((w - 2560.0 / 3440.0).abs() < 1e-4 && (x - 440.0 / 3440.0).abs() < 1e-4);
        assert!(y.abs() < 1e-6 && (h - 1.0).abs() < 1e-6);
    }

    #[test]
    fn aspect_viewport_matches_16_9_and_letterboxes_16_10_and_21_9() {
        assert!(aspect_viewport_for([3840, 2160], [1920, 1080]).is_none());
        assert!(aspect_viewport_for([3840, 2160], [2560, 1440]).is_none());
        // 1920x1200 (16:10): letterboxed vertically so displayed image is 1920x1080
        let vp = aspect_viewport_for([3840, 2160], [1920, 1200]).unwrap();
        assert_eq!(vp.TopLeftX, 0.0);
        assert!((vp.Height - 1944.0).abs() < 0.5);
        assert!((vp.TopLeftY - 108.0).abs() < 0.5);
        // 3440x1440 (21:9): pillarboxed horizontally so displayed image is 2560x1440
        let uw = aspect_viewport_for([3840, 2160], [3440, 1440]).unwrap();
        assert_eq!(uw.TopLeftY, 0.0);
        assert!((uw.Width - 2857.67).abs() < 1.0);
    }
}
