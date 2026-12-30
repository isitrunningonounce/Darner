//! What glass and water mirror, each point by its own ray.
//!
//! The engine's two resolves take a word of the ray for which of four points it went from. With a ray for each point ([`filters::raw`]) those bits
//! are 0, so three of four points take the sample of some neighbour within one and a half: what a window or water mirrors is blurred before Ray
//! Reconstruction sees it. So right behind the resolve each point with a ray gets the sample of that ray (`shaders/rr_own.hlsl`).
//!
//! Points without one keep what the engine wrote. Of those the engine left out for its budget, water's keep it as well; at glass's the samples have
//! a neighbour's already. From Darner's `emit/lower/reflection_color.rs`, which changes the resolves themselves (GPL-3.0-or-later).
use super::super::records::Says;
use super::*;

/// The engine's resolves of glass and water, and the bits with which a point keeps what they wrote.
const RESOLVED: [(u64, u32); 2] = [(0x1069_ceb5_74bc_92ca, 0), (0x441c_0b39_40dd_fa2d, 1 << 29)];
/// In the table of both: the samples, whose the rays are, and what is written (twice the same).
const SAMPLES: u32 = 9;
const WHOSE: u32 = 5;
const LIT: [u32; 2] = [10, 11];

const PROGRAM: &[u8] = include_bytes!("../../../shaders/rr_own.dxil");
static PASS: Mutex<Option<Pass>> = Mutex::new(None);

/// What a program with this sum leaves to do: the bits.
pub(super) fn after(hash: Option<u64>) -> Option<u32> {
    RESOLVED.iter().find(|(of, _)| Some(*of) == hash).map(|(_, filled)| *filled)
}

/// Whether the textures are one point for each point, and of the kinds the program takes.
pub(super) fn fits(samples: &Tex, rays: &Tex, lit: &Tex) -> Result<(), String> {
    let of = size(lit);
    if size(samples) != of || size(rays) != of {
        return Err(format!("the engine writes {of:?}, from {:?} and {:?}", size(samples), size(rays)));
    }
    if lit.view_format(42, true, 0) != Some(42) || rays.view_format(42, false, 0) != Some(42) {
        return Err("its textures are of other formats".into());
    }
    Ok(())
}

/// Records it; all textures are at home, before and after.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, samples: &Tex, rays: &Tex, lit: &Tex, filled: u32) -> Result<(), String> {
    let mut pass = held(&PASS);
    if pass.is_none() {
        *pass = Some(Pass::new(device, PROGRAM, 1, 2, 1)?);
    }
    let shown = samples.view_format(0, false, 0).ok_or("a texture cannot be read")?;
    let reads = [Some((&samples.resource, DXGI_FORMAT(shown as i32))), Some((&rays.resource, DXGI_FORMAT_R32_UINT))];
    clock::part("each point's own ray");
    turn(list, &lit.resource, Is::Home, Is::Written);
    pass.as_mut().ok_or("no program")?.run(device, list, &[filled], &reads, &[(&lit.resource, DXGI_FORMAT_R32_UINT)], size(lit).map(|s| s.div_ceil(8)));
    turn(list, &lit.resource, Is::Written, Is::Home);
    Ok(())
}

impl Recorder {
    /// Behind a dispatch: was it the engine's resolve of glass or water, each point gets the sample of its own ray.
    ///
    /// # Safety
    /// As [`Recorder::even_out`].
    pub(in crate::render) unsafe fn own_rays(&mut self, pipe: Pipe) {
        let Some(filled) = after(self.hashes()[0]).filter(|_| filters::raw()) else { return };
        static SAID: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
        // SAFETY: the caller's.
        match unsafe { self.owned(pipe, filled) } {
            Ok(()) if !SAID[0].swap(true, Relaxed) => tracing::info!("Ray Reconstruction: glass and water mirror by each point's own ray"),
            Err(why) if !SAID[1].swap(true, Relaxed) => tracing::warn!("Ray Reconstruction: what glass or water mirrors stays blurred: {why}"),
            _ => {}
        }
    }

    unsafe fn owned(&mut self, pipe: Pipe, filled: u32) -> Result<(), String> {
        let r = self.shared();
        let mut seen = |entry: u32, written: bool| {
            // SAFETY: the caller's.
            match unsafe { self.says(pipe, 1, entry) } {
                Some(Says::Shader { resource, .. }) if !written => r.textures.get(resource.object),
                Some(Says::Unordered { resource, .. }) if written => r.textures.get(resource.object),
                _ => None,
            }
        };
        let samples = seen(SAMPLES, false).ok_or("its samples are not found")?;
        let rays = seen(WHOSE, false).ok_or("whose the rays are is not found")?;
        let [lit, again] = LIT.map(|entry| seen(entry, true));
        let lit = lit.zip(again).filter(|(a, b)| a.id == b.id && a.id != samples.id).ok_or("what the engine writes is not found")?.0;
        fits(&samples, &rays, &lit)?;
        let mut done = Err("there is no list".to_owned());
        // SAFETY: the caller's.
        unsafe { self.aside("rr own", &[samples.clone(), rays.clone(), lit.clone()], |list| done = record(&r.device, list, &samples, &rays, &lit, filled)) };
        done
    }
}
