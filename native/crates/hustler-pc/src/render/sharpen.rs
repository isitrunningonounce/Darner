//! The picture DLSS made, sharpened: with AMD's RCAS or CAS, two small programs of public sources (`shaders/rcas.hlsl`, `cas.hlsl`). DLSS has no
//! sharpening any more. It writes into a texture of ours then, and the program from that into the engine's. From Darner (GPL-3.0-or-later).
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

use super::passes::{Is, Pass, plain, texture, turn};
use super::textures::Tex;

/// How strong if nothing is said.
const USUAL: f32 = 0.2;
static STRENGTH: AtomicU32 = AtomicU32::new(USUAL.to_bits());
static CAS: AtomicBool = AtomicBool::new(false);

/// How strong, 0 (not at all) to 1; none: as usual.
pub(crate) fn ask(strength: Option<f64>) {
    STRENGTH.store((strength.map_or(USUAL, |s| s as f32)).clamp(0.0, 1.0).to_bits(), Relaxed);
}

/// CAS instead of RCAS.
pub(crate) fn ask_cas(cas: bool) {
    CAS.store(cas, Relaxed);
}

pub(super) fn strength() -> f32 {
    f32::from_bits(STRENGTH.load(Relaxed))
}

/// RCAS, CAS; each for a picture of numbers from 0 to 1 and for one of light.
const PROGRAMS: [&[u8]; 4] = [
    include_bytes!("../../shaders/rcas.dxil"),
    include_bytes!("../../shaders/rcas_hdr.dxil"),
    include_bytes!("../../shaders/cas.dxil"),
    include_bytes!("../../shaders/cas_hdr.dxil"),
];

/// What the programs take for a strength: RCAS a part of its most, CAS what a neighbour weighs (a fifth less than nothing at the most).
fn first(cas: bool, strength: f32) -> f32 {
    if cas { -0.2 * strength } else { strength }
}

/// A texture of ours that takes the picture, and what it was made for.
struct Between {
    texture: ID3D12Resource,
    size: [u32; 2],
    format: i32,
}

#[derive(Default)]
struct All {
    passes: [Option<Pass>; 4],
    between: Option<Between>,
    /// Those that lists on their way may still use.
    left: Vec<(Instant, ID3D12Resource)>,
    broken: bool,
    said: Option<usize>,
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for All {}

static ALL: Mutex<Option<All>> = Mutex::new(None);

/// Where a picture of `size` for `out` is to be made first, at home; none: it is made in its place, and not sharpened.
pub(super) fn between(device: &ID3D12Device, out: &Tex, size: [u32; 2]) -> Option<ID3D12Resource> {
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    all.left.retain(|(since, _)| since.elapsed() < Duration::from_secs(5));
    let wanted = strength() > 0.0 && !all.broken;
    let format = plain(windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(out.format as i32));
    if all.between.as_ref().is_some_and(|b| !wanted || b.size != size || b.format != format.0) {
        all.left.extend(all.between.take().map(|b| (Instant::now(), b.texture)));
    }
    if wanted && all.between.is_none() {
        match texture(device, size, format) {
            Ok(texture) => all.between = Some(Between { texture, size, format: format.0 }),
            Err(why) => all.fails(&why),
        }
    }
    all.between.as_ref().map(|b| b.texture.clone())
}

impl All {
    fn fails(&mut self, why: &str) {
        self.broken = true;
        tracing::warn!("sharpening: none from now on: {why}");
    }
}

/// Sharpens what [`between`] gave out, which shaders have just written, into `out`, which they write next. It is at home afterwards.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, from: &ID3D12Resource, out: &Tex, size: [u32; 2], hdr: bool) {
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    let cas = CAS.load(Relaxed);
    let which = 2 * usize::from(cas) + usize::from(hdr);
    turn(list, from, Is::Written, Is::Read);
    if all.passes[which].is_none() {
        match Pass::new(device, PROGRAMS[which], 3, 1, 1) {
            Ok(pass) => all.passes[which] = Some(pass),
            Err(why) => all.fails(&why),
        }
    }
    if let Some(pass) = &mut all.passes[which] {
        let format = plain(windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(out.format as i32));
        let constants = [first(cas, strength()).to_bits(), size[0], size[1]];
        pass.run(device, list, &constants, &[Some((from, format))], &[(&out.resource, format)], size.map(|s| s.div_ceil(8)));
        if all.said.replace(which) != Some(which) {
            let kind = if hdr { "light" } else { "colours" };
            tracing::info!("sharpening: {} at {:.1} on a picture of {kind}, {}x{}", if cas { "CAS" } else { "RCAS" }, strength(), size[0], size[1]);
        }
    }
    turn(list, from, Is::Read, Is::Home);
}

#[cfg(test)]
#[path = "sharpen_tests.rs"]
mod tests;
