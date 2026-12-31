//! Off unless `DARNER_RR_WET_GUIDE=1`: the way surfaces face and how rough they are where the engine sent a ray, as its rays had it.
//!
//! The guides come from the surfaces' own targets, and those know nothing of rain: a puddle is as rough there as the dry road, though the engine mirrors
//! in it as in a mirror. What its resolve reads ([`super::energy`]) has the surfaces as the rays began at them.
use std::sync::OnceLock;

use super::*;

const PROGRAM: &[u8] = include_bytes!("../../../shaders/rr_polished.dxil");

/// The frame, the texture, the format it is seen in, and how the view puts its four numbers.
static TOLD_LAST: Mutex<Option<(u64, Weak<Tex>, u32, u32)>> = Mutex::new(None);
static PASS: Mutex<Option<Pass>> = Mutex::new(None);

#[derive(Clone)]
pub(super) struct Polished {
    pub(super) texture: Arc<Tex>,
    pub(super) format: u32,
    pub(super) mapping: u32,
}

/// The engine's resolve reads this.
pub(super) fn told(frame: u64, texture: &Arc<Tex>, format: u32, mapping: u32) {
    if !wanted() {
        return;
    }
    *held(&TOLD_LAST) = Some((frame, Arc::downgrade(texture), format, mapping));
}

fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("DARNER_RR_WET_GUIDE").is_some_and(|v| v == "1"))
}

/// That of this frame, as large as the picture.
pub(super) fn look(render: [u32; 2], now: u64) -> Option<Polished> {
    if !wanted() {
        return None;
    }
    let (frame, texture, format, mapping) = held(&TOLD_LAST).clone()?;
    let texture = Tex::still(&texture).filter(|t| now.abs_diff(frame) <= 1 && size(t) == render)?;
    Some(Polished { texture, format, mapping })
}

/// Puts it into the guide, which programs write now; what is read is at home.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, p: &Polished, rays: &Tex, guides: &Guides, render: [u32; 2]) -> Result<(), String> {
    clock::part("guides of wet surfaces");
    let mut pass = held(&PASS);
    if pass.is_none() {
        *pass = Some(Pass::new(device, PROGRAM, 3, 2, 1)?);
    }
    let format = p.texture.view_format(p.format, false, 0).ok_or("it cannot be read")?;
    let reads = [Some((&p.texture.resource, DXGI_FORMAT(format as i32))), Some((&rays.resource, DXGI_FORMAT_R32_UINT))];
    pass.as_mut().ok_or("no program")?.run(device, list, &[render[0], render[1], p.mapping], &reads, &[(&guides[2], FORMATS[2])], render.map(|s| s.div_ceil(8)));
    Ok(())
}
