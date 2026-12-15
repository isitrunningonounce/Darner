//! Mirrors without the title's rays: light for the mirror's view.
//!
//! The title draws what a mirror shows as a second view of its own: the
//! scene again from behind the glass (its mirror reflection programs), into
//! images the size of the picture, in a rectangle the size of the mirror on
//! screen. It lights that view with one full-screen draw for each kind of
//! material into an image of its own, then draws
//! the sky and the air into the same image (its mirror sky program), and
//! the rest of the frame shows the result where the mirror is.
//!
//! The lighting takes its indirect light from the probes the title's rays
//! fill. Without the rays the view has the sun's direct light alone, and a
//! room is black in it (first house, the bathroom: the lit image held a small
//! sunlit patch and nothing else).
//!
//! Here, right before the sky's draw, a pass of ours adds to the lit image
//! the light around times each texel's own colour. The light around is what
//! the stand-in for the indirect light gives the room itself
//! ([`crate::ambient::around`]): the mean of its points' light with a fifth
//! of the picture's slow mean, at the stand-in's own share, so that a wall
//! in the mirror is about as bright as the wall beside it. It has no
//! direction: the view is seen from behind the glass, where the picture's
//! points are not. The colour is the view's own (the image the view's
//! material mask is made from, by its material mask program, which is where
//! its address is taken). Where the view drew nothing its colour is black
//! and nothing is added: the sky's draw fills those texels.
//!
//! `DARNER_MIRROR_AMBIENT=<multiple>` of that light (F1 > Lighting > Mirror light; default
//! 1; `0`: off).
//! Nothing is added while the stand-in for the indirect light is off or has
//! kept no frame yet, nor while the title's rays run.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::core::s;

use crate::host::{HostList, host};
use crate::object::This;
use crate::program_text::Text;

/// A pixel program's part in a mirror's view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Part {
    /// Makes the view's material mask from its colour and depth.
    Mask,
    /// Draws the sky into the view's lit image: the first draw after the
    /// materials' lighting.
    Sky,
}

/// The texts of the two programs' names [`part`] looks for ([`crate::program_text`]): the
/// mirror view's sky and its material mask.
struct PartTexts {
    sky: Text,
    mask: Text,
}

const PARTS: PartTexts = PartTexts { sky: Text::new(24, 0x6BDC_5503_FEE5_54B0), mask: Text::new(25, 0xECDC_DF11_CEE4_CFEE) };

/// The pixel program's part, by its name in the container.
pub(crate) fn part(container: &[u8]) -> Option<Part> {
    part_in(container, &PARTS)
}

/// Says once for each part the hash of its program, as `DARNER_RECORD` takes
/// it, so the pass recorder can be pointed at a mirror's draws.
pub(crate) fn note_program(part: Part, hash: &str) {
    static SAID: [std::sync::Once; 2] = [const { std::sync::Once::new() }; 2];
    SAID[part as usize].call_once(|| tracing::info!(?part, program = hash, "mirror light: a mirror view's program"));
}

fn part_in(container: &[u8], t: &PartTexts) -> Option<Part> {
    if t.sky.is_in(container) {
        Some(Part::Sky)
    } else if t.mask.is_in(container) {
        Some(Part::Mask)
    } else {
        None
    }
}

/// The multiple of the light around a mirror's view is given; 0: none.
pub(crate) fn level() -> f32 {
    static LEVEL: darner_core::live::Live<f32> = darner_core::live::Live::new(|| parse(std::env::var("DARNER_MIRROR_AMBIENT").ok().as_deref()));
    LEVEL.get()
}

fn parse(set: Option<&str>) -> f32 {
    match set.map(str::trim) {
        None | Some("") => 1.0,
        Some(v) => v.parse::<f32>().ok().filter(|l| l.is_finite() && *l >= 0.0).unwrap_or(1.0).min(16.0),
    }
}

/// The colour of a mirror view's surfaces as the last material mask was made
/// from it: the title texture, the frame that was in and the host list
/// (`HostList::id`) its draw was recorded in. One lock, so a mask drawn on
/// another thread cannot pair its texture with this one's list.
#[derive(Clone, Copy)]
pub(crate) struct Colour {
    pub(crate) resource: usize,
    frame: u64,
    pub(crate) list: u64,
}

static COLOUR: Mutex<Option<Colour>> = Mutex::new(None);

/// The mask's draw, recorded in host list `list`, reads `resource` as the
/// view's colour.
pub(crate) fn note_colour(resource: usize, list: u64) {
    let noted = Colour { resource, frame: crate::frame::current(), list };
    *COLOUR.lock().unwrap_or_else(|e| e.into_inner()) = Some(noted);
}

/// The colour noted in the frame being recorded, if one was (an address
/// from an earlier frame may be of a texture the title has released).
pub(crate) fn colour() -> Option<Colour> {
    let noted = (*COLOUR.lock().unwrap_or_else(|e| e.into_inner()))?;
    (noted.resource != 0 && noted.frame == crate::frame::current()).then_some(noted)
}

/// What became of a mirror view's sky draw, for the line every ten seconds
/// ([`note`]). Only the first few passes are logged, so without this a log
/// cannot tell a pass that runs every frame from one that ran three times.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Outcome {
    /// The light around was added.
    Lit,
    /// No mask draw noted a colour in the frame being recorded, or the colour
    /// is the lit image itself.
    NoColour,
    /// The colour may not be readable here (`draw::lighting`'s
    /// `colour_readable`).
    Held,
    /// The pass did not run on these images: the stand-in off, their sizes
    /// or formats, or no pipeline (said once, [`light`]).
    Refused,
}

static OUTCOMES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Counts `outcome`; every ten seconds or more, says the counts since the
/// last line and starts them again.
pub(crate) fn note(outcome: Outcome) {
    OUTCOMES[outcome as usize].fetch_add(1, Relaxed);
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    let Some(since) = *last else {
        *last = Some(now);
        return;
    };
    if now.duration_since(since).as_secs_f32() < 10.0 {
        return;
    }
    *last = Some(now);
    let counts = OUTCOMES.each_ref().map(|a| a.swap(0, Relaxed));
    tracing::info!("{}", outcome_line(now.duration_since(since).as_secs_f32(), counts));
}

fn outcome_line(seconds: f32, [lit, no_colour, held, refused]: [u64; 4]) -> String {
    format!(
        "mirror light in the last {seconds:.0} s, mirror sky draws: lit {lit}, no colour this frame {no_colour}, held back (layout) {held}, refused {refused}"
    )
}

const VIEWS: u32 = 64;

/// The stand-in's buffers as `crate::ambient` lays them out: 64 x 36 cells
/// and then their slow mean; 160 x 90 points of three entries, each colour's
/// light in `w`.
const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=4, b0), DescriptorTable(SRV(t0)), UAV(u1), UAV(u2)"
#define CELLS (64 * 36)
#define PX 160
#define POINTS_READY (PX * 90 * 3)
cbuffer Set : register(b0) { float level; float decode; float constant; float spare; };
Texture2D<float4> colour : register(t0);
RWStructuredBuffer<float4> cells : register(u1);
RWStructuredBuffer<float4> points : register(u2);
struct Corner {
    float4 at : SV_Position;
    nointerpolation float3 around : AROUND;
};
// The light around, once for the triangle: the constant, or the mean of one
// point in a hundred with a fifth of the picture's slow mean (as the
// resolve's stand-in mixes them for a texel).
[RootSignature(RS)]
Corner corner(uint i : SV_VertexID) {
    Corner c;
    c.at = float4(float(i & 1) * 4.0 - 1.0, float(i >> 1) * 4.0 - 1.0, 0.0, 1.0);
    if (constant > 0.0) {
        c.around = float3(1.0, 0.98, 0.94) * constant;
        return c;
    }
    float4 room = cells[CELLS];
    if (room.a == 0.0) {
        c.around = 0.0;
        return c;
    }
    float3 mean = room.rgb;
    mean = any(isnan(mean)) || any(isinf(mean)) ? 0.0 : max(mean, 0.0);
    if (points[POINTS_READY].x == 0.0) {
        c.around = mean * level;
        return c;
    }
    float3 sum = 0.0;
    for (uint y = 0; y < 9; y++) for (uint x = 0; x < 16; x++) {
        uint at0 = ((y * 10 + 5) * PX + x * 10 + 5) * 3;
        float3 l = float3(points[at0].w, points[at0 + 1].w, points[at0 + 2].w);
        sum += any(isnan(l)) || any(isinf(l)) ? 0.0 : max(l, 0.0);
    }
    c.around = lerp(sum / 144.0, mean, 0.2) * level;
    return c;
}
[RootSignature(RS)]
float4 light(Corner at) : SV_Target {
    float3 c = max(colour.Load(int3(int2(at.at.xy), 0)).rgb, 0.0);
    if (decode > 0.0) c = pow(c, 2.2);
    return float4(c * at.around, 0.0);
}
"#;

struct Pass {
    root: ID3D12RootSignature,
    vs: Vec<u8>,
    ps: Vec<u8>,
    /// One pipeline for each format of a lit image met.
    made: Mutex<Vec<(i32, Option<ID3D12PipelineState>)>>,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass() -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let host = host()?;
        let made = || -> windows::core::Result<Pass> {
            let vs = crate::host::compile(SOURCE, s!("corner"), s!("vs_5_1"))?;
            let ps = crate::host::compile(SOURCE, s!("light"), s!("ps_5_1"))?;
            let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            // SAFETY: plain creations and queries.
            unsafe {
                let root: ID3D12RootSignature = crate::root_text::make(&host.device, SOURCE, &ps[..])?;
                let views: ID3D12DescriptorHeap = host.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: VIEWS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })?;
                Ok(Pass {
                    root,
                    vs,
                    ps,
                    made: Mutex::default(),
                    cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                    gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                    step: host.device.GetDescriptorHandleIncrementSize(kind),
                    views,
                    next: AtomicU32::new(0),
                })
            }
        };
        made().inspect_err(|e| tracing::warn!(error = %e, "no light for mirrors' views")).ok()
    })
    .as_ref()
}

impl Pass {
    /// The pipeline that adds into a target of `format`.
    fn pipeline(&self, format: DXGI_FORMAT) -> Option<ID3D12PipelineState> {
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, pipeline)) = made.iter().find(|m| m.0 == format.0) {
            return pipeline.clone();
        }
        let pipeline = self
            .make(format)
            .inspect_err(|e| tracing::warn!(error = %e, format = format.0, "no pipeline to light a mirror's view of this format"))
            .ok();
        made.push((format.0, pipeline.clone()));
        pipeline
    }

    fn make(&self, format: DXGI_FORMAT) -> windows::core::Result<ID3D12PipelineState> {
        let device = &host().ok_or_else(windows::core::Error::empty)?.device;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() };
        let mut blend = D3D12_BLEND_DESC::default();
        // What is there, plus ours.
        blend.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_ONE,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ZERO,
            DestBlendAlpha: D3D12_BLEND_ONE,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            RenderTargetWriteMask: 0xf,
            ..Default::default()
        };
        let mut formats = [DXGI_FORMAT(0); 8];
        formats[0] = format;
        // SAFETY: the description points at live data and never releases its pointer.
        unsafe {
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
                VS: code(&self.vs[..]),
                PS: code(&self.ps[..]),
                BlendState: blend,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: formats,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            device.CreateGraphicsPipelineState(&desc)
        }
    }
}

/// Records the pass: into title texture `lit` (in the render target state),
/// within `rect`, the light around times the colour in title texture
/// `colour` (readable by pixel shaders). It leaves a heap, a root signature,
/// a pipeline, a target, a viewport, a scissor and a topology of ours on the
/// host list: the caller sets the title's again (`State::replay`). False if
/// nothing was recorded.
pub(crate) fn light(list: &HostList, lit: This, colour: This, rect: RECT) -> bool {
    let multiple = level();
    if multiple == 0.0 || crate::rt::rays_found() {
        return false;
    }
    let Some((cells, points, share, constant)) = crate::ambient::around() else {
        return false;
    };
    let (level, constant) = (share * multiple, constant * multiple);
    let (Some(host), Some(pass)) = (host(), pass()) else {
        return false;
    };
    let (Some(target), Some(source)) = (crate::resource::host_resource(lit), crate::resource::host_resource(colour)) else {
        return false;
    };
    // SAFETY: live resources.
    let (to, from) = unsafe { (target.GetDesc(), source.GetDesc()) };
    // The colour as the title stores it: 8 bits a channel, its curve the
    // sRGB one. A typeless texture is viewed as sRGB; a plain one is decoded
    // in the pass.
    let colour_view = match from.Format.0 {
        27 | 29 => Some((29, 0.0f32)),
        28 => Some((28, 1.0)),
        _ => None,
    };
    let Some((view, decode)) = colour_view.filter(|_| {
        (to.Width, to.Height) == (from.Width, from.Height)
            && to.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && from.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && to.SampleDesc.Count == 1
            && from.SampleDesc.Count == 1
    }) else {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::info!(
                lit = ?[to.Width, u64::from(to.Height), u64::from(to.SampleDesc.Count)],
                lit_format = to.Format.0,
                colour = ?[from.Width, u64::from(from.Height), u64::from(from.SampleDesc.Count)],
                colour_format = from.Format.0,
                "mirror light: not added, the lit image and the colour do not match (said once)"
            )
        });
        return false;
    };
    let Some(pipeline) = pass.pipeline(to.Format) else {
        return false;
    };
    let slot = pass.next.fetch_add(1, Relaxed) % VIEWS;
    let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT(view),
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let cpu = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + (slot * pass.step) as usize };
    let gpu = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) };
    let rtv = host.rtv(0, Some(target), None);
    let words = [level.to_bits(), decode.to_bits(), constant.to_bits(), 0];
    list.keep(cells);
    list.keep(points);
    list.keep(&pipeline);
    let l = &list.list;
    // SAFETY: an open list; a slot of our heap; live resources and objects
    // (the pass's own live as long as the process, the pipeline is kept by
    // the list); the buffer is the stand-in's, always in the unordered
    // access state.
    unsafe {
        host.device.CreateShaderResourceView(source, Some(&srv), cpu);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetGraphicsRootSignature(&pass.root);
        l.SetPipelineState(&pipeline);
        l.SetGraphicsRoot32BitConstants(0, 4, words.as_ptr().cast(), 0);
        l.SetGraphicsRootDescriptorTable(1, gpu);
        l.SetGraphicsRootUnorderedAccessView(2, cells.GetGPUVirtualAddress());
        l.SetGraphicsRootUnorderedAccessView(3, points.GetGPUVirtualAddress());
        l.OMSetRenderTargets(1, Some(&rtv), false, None);
        l.RSSetViewports(&[D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: to.Width as f32,
            Height: to.Height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]);
        l.RSSetScissorRects(&[rect]);
        l.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(4));
        l.DrawInstanced(3, 1, 0, 0);
    }
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Relaxed) < 3 {
        tracing::info!(
            level,
            constant,
            size = ?[to.Width, u64::from(to.Height)],
            rect = ?[rect.left, rect.top, rect.right, rect.bottom],
            format = to.Format.0,
            colour_format = from.Format.0,
            "a mirror's view is given the light around (DARNER_MIRROR_AMBIENT)"
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_by_name() {
        const T: PartTexts = PartTexts { sky: Text::of(b"ExMirrorSky"), mask: Text::of(b"ExMaterialMask") };
        let part = |c: &[u8]| part_in(c, &T);
        assert_eq!(part(b"..ExMirrorSky_c35156a8_Wrapped.."), Some(Part::Sky));
        assert_eq!(part(b"..ExMaterialMask_e3b05401_Wrapped.."), Some(Part::Mask));
        // the other mirror programs are none of ours
        assert_eq!(part(b"..ExMirrorScattering_c35156a8.."), None);
        assert_eq!(part(b"..ExMirrorSk.."), None);
    }

    /// The labels are the lengths of the names they stand for.
    #[test]
    fn the_labels_are_whole_names() {
        assert_eq!(PARTS.sky.len(), 24);
        assert_eq!(PARTS.mask.len(), 25);
    }

    /// Both programs of the pass compile, and their root signature takes them.
    #[test]
    fn the_pass_builds() {
        let vs = crate::host::compile(SOURCE, s!("corner"), s!("vs_5_1")).unwrap();
        let ps = crate::host::compile(SOURCE, s!("light"), s!("ps_5_1")).unwrap();
        crate::root_text::check::graphics(SOURCE, &vs, &ps, windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT);
    }

    /// Each outcome has its own count, and the line names them in that order.
    #[test]
    fn the_outcome_line_names_each_count() {
        let all = [Outcome::Lit, Outcome::NoColour, Outcome::Held, Outcome::Refused];
        assert_eq!(all.map(|o| o as usize), [0, 1, 2, 3]);
        assert_eq!(OUTCOMES.len(), all.len());
        let line = outcome_line(10.2, [3, 540, 7, 1]);
        assert!(line.contains("last 10 s"), "{line}");
        assert!(line.contains("lit 3,"), "{line}");
        assert!(line.contains("no colour this frame 540,"), "{line}");
        assert!(line.contains("held back (layout) 7,"), "{line}");
        assert!(line.ends_with("refused 1"), "{line}");
    }

    #[test]
    fn levels() {
        assert_eq!(parse(None), 1.0);
        assert_eq!(parse(Some("")), 1.0);
        assert_eq!(parse(Some("0")), 0.0);
        assert_eq!(parse(Some(" 2.5 ")), 2.5);
        assert_eq!(parse(Some("-1")), 1.0);
        assert_eq!(parse(Some("x")), 1.0);
        assert_eq!(parse(Some("100")), 16.0);
    }
}
