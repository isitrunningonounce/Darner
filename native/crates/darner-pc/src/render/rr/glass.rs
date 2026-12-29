//! The guides of glass. The engine draws it after the surfaces' targets, so at a window those have what lies behind the pane, and Ray
//! Reconstruction takes the room's colours, normals and roughness for what the pane mirrors.
//!
//! The engine's resolve of glass's mirrored light reads the layer its rays began at: two words a point, the way the pane faces in three bytes with
//! how rough it is above them, and its depth. Where that is before the picture's depth, `shaders/rr_glass.hlsl` puts the pane's own into the
//! guides, with how far its ray went, and writes down the depth the ray began at. From Darner's `dlss/rr/glass.rs` (GPL-3.0-or-later).
use super::super::records::Says;
use super::*;

/// The engine's resolve of what glass mirrors. The layer, in the table every program can read; how far its rays went and whose they are, in its own.
const RESOLVED: u64 = 0x1069_ceb5_74bc_92ca;
const LAYER: (u8, u32) = (0, 117);
const FAR: (u8, u32) = (1, 2);
const WHOSE: (u8, u32) = (1, 5);

const PROGRAM: &[u8] = include_bytes!("../../../shaders/rr_glass.dxil");
const WORDS: usize = 20;
pub(super) const DEPTH: DXGI_FORMAT = DXGI_FORMAT_R32_FLOAT;

pub(super) struct Glass {
    pub(super) frame: u64,
    pub(super) layer: Weak<Tex>,
    pub(super) far: Weak<Tex>,
    pub(super) whose: Option<Weak<Tex>>,
}

/// The same for one picture.
pub(super) struct Pane {
    pub(super) layer: Arc<Tex>,
    pub(super) far: Arc<Tex>,
    pub(super) whose: Option<Arc<Tex>>,
}

impl Pane {
    pub(super) fn textures(&self) -> impl Iterator<Item = &Arc<Tex>> {
        [&self.layer, &self.far].into_iter().chain(&self.whose)
    }
}

impl Recorder {
    /// The last dispatch may be the engine's resolve of what glass mirrors.
    ///
    /// # Safety
    /// As [`Recorder::tell_of_rays`].
    pub(super) unsafe fn tell_of_glass(&mut self, pipe: Pipe) {
        if self.hashes()[0] != Some(RESOLVED) {
            return;
        }
        let r = self.shared();
        // SAFETY: the caller's.
        let mut seen = |(slot, entry): (u8, u32)| match unsafe { self.says(pipe, slot, entry) } {
            Some(Says::Shader { resource, .. }) => r.textures.get(resource.object).map(|t| Arc::downgrade(&t)),
            _ => None,
        };
        if let (Some(layer), Some(far), whose) = (seen(LAYER), seen(FAR), seen(WHOSE)) {
            held(&TOLD).glass = Some(Glass { frame: r.space.frames(), layer, far, whose });
        }
    }
}

/// Whether glass has guides of its own: not with `DARNER_RR_GLASS_GUIDES=0`, which shows whether something seen in a pane comes from them.
pub(super) fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = guides_for(std::env::var("DARNER_RR_GLASS_GUIDES").ok().as_deref());
        if !on {
            tracing::info!("Ray Reconstruction: glass has no guides of its own (DARNER_RR_GLASS_GUIDES)");
        }
        on
    })
}

pub(super) fn guides_for(said: Option<&str>) -> bool {
    !said.is_some_and(|v| ["0", "off", "false", "no"].contains(&v.trim().to_ascii_lowercase().as_str()))
}

/// What there is of glass for a picture of this size; an error is of what was told and does not fit.
pub(super) fn look(told: &Told, render: [u32; 2], now: u64) -> Result<Option<Pane>, String> {
    let Some(g) = told.glass.as_ref().filter(|g| now.abs_diff(g.frame) <= FRESH) else { return Ok(None) };
    let (Some(layer), Some(far)) = (Tex::still(&g.layer), Tex::still(&g.far)) else { return Ok(None) };
    let half = render.map(|s| s.div_ceil(2));
    if size(&layer) != render || ![render, half].contains(&size(&far)) {
        return Err(format!("glass is {:?} with rays of {:?}, the picture is {render:?}", size(&layer), size(&far)));
    }
    if layer.view_format(17, false, 0) != Some(17) || far.view_format(34, false, 0) != Some(34) {
        return Err(format!("glass is of other formats ({} and {})", layer.format, far.format));
    }
    let whose = g.whose.as_ref().and_then(Tex::still).filter(|w| size(w) == size(&far) && w.view_format(42, false, 0) == Some(42));
    Ok(Some(Pane { layer, far, whose }))
}

fn words(render: [u32; 2], view: &View, pane: &Pane) -> [u32; WORDS] {
    let mut w = [0; WORDS];
    let p = &view.projection;
    w[..4].copy_from_slice(&[render[0], render[1], 1, p[2][2].to_bits()]);
    for (row, axis) in view.back.iter().take(3).enumerate() {
        w[4 + 4 * row..7 + 4 * row].copy_from_slice(&[axis[0], axis[1], axis[2]].map(f32::to_bits));
    }
    (w[7], w[11], w[15]) = (p[0][0].to_bits(), p[1][1].to_bits(), p[3][2].to_bits());
    let [width, height] = size(&pane.far);
    w[16..19].copy_from_slice(&[width, height, pane.whose.is_some().into()]);
    w
}

static PASS: Mutex<Option<Pass>> = Mutex::new(None);

/// Puts it into the guides, which programs write now, as they do `reflector`; what is read of the engine's is at home.
#[allow(clippy::too_many_arguments)]
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, pane: &Pane, view: &View, depth: Seen, guides: &Guides, reflector: &ID3D12Resource, render: [u32; 2]) -> Result<(), String> {
    clock::part("guides of glass");
    let mut pass = held(&PASS);
    if pass.is_none() {
        *pass = Some(Pass::new(device, PROGRAM, WORDS as u32, 4, 5)?);
    }
    let reads = [
        Some((&pane.layer.resource, DXGI_FORMAT_R32G32_UINT)),
        Some(depth),
        Some((&pane.far.resource, DXGI_FORMAT_R16G16_FLOAT)),
        pane.whose.as_ref().map(|w| (&w.resource, DXGI_FORMAT_R32_UINT)),
    ];
    let [colours, mirrors, faces, hits] = guides;
    let writes = [(mirrors, FORMATS[1]), (faces, FORMATS[2]), (hits, FORMATS[3]), (reflector, DEPTH), (colours, FORMATS[0])];
    pass.as_mut().ok_or("no program")?.run(device, list, &words(render, view, pane), &reads, &writes, render.map(|s| s.div_ceil(8)));
    Ok(())
}
