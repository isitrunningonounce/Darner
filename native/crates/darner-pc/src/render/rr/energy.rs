//! Mirrored light as bright as the engine makes it, for each point's own ray of this picture.
//!
//! The engine presses its samples together with `x / (1 + s * Y(x))` before it takes their mean, and spreads that again: a mean in which bright
//! samples weigh less. With its filters off, its resolve writes the samples as they are, and Ray Reconstruction takes their plain mean, which is
//! brighter where something bright is mirrored in part. So right behind the resolve each point's own sample is scaled by its weight among its
//! neighbours (`shaders/rr_energy.hlsl`); the mean is the engine's then, and each point still has a sample of its own.
//!
//! A point without a ray of this picture keeps what the engine wrote. From Darner's `dlss/rr/energy.rs` (GPL-3.0-or-later).
use super::super::rays;
use super::super::records::Says;
use super::*;

/// The engine's resolve, and where its table names the samples, how surfaces are, and what it writes (twice the same).
const RESOLVED: u64 = 0x4031_c6c0_5fa7_ec48;
const SAMPLES: u32 = 6;
const MATERIAL: u32 = 12;
const LIT: [u32; 2] = [15, 17];
/// In the table every program can read: how bright the picture is taken, by what light is scaled, the frame's constants.
const EXPOSURE: u32 = 86;
const SCALES: u32 = 22;
const FRAME: u32 = 129;
/// In the frame's constants: the engine's two `s`, and how many neighbours it takes.
const PRESSED: [u64; 3] = [0x190, 0x90, 0x74];
/// The dispatch that begins the rays, and where it writes whose they are.
const BEGUN: u64 = TRACED[1];
const WHOSE: u32 = 17;
/// Red, green, blue, alpha in their places.
const PLAIN: u32 = 0x1688;

const PROGRAM: &[u8] = include_bytes!("../../../shaders/rr_energy.dxil");
pub(super) const WORDS: usize = 7;

/// Whose the rays are, as told last, and in which frame.
static RAYS: Mutex<Option<(u64, Weak<Tex>)>> = Mutex::new(None);
static PASS: Mutex<Option<Pass>> = Mutex::new(None);

/// What the program reads and writes, and where the engine's scales are on the card (0: `words` have them).
pub(super) struct Lit<'a> {
    pub(super) samples: &'a Tex,
    pub(super) rays: &'a Tex,
    pub(super) material: (&'a Tex, u32),
    pub(super) exposure: &'a Tex,
    pub(super) lit: &'a Tex,
    pub(super) scales: u64,
    pub(super) words: [u32; WORDS],
}

/// Records it; all textures are at home, before and after.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, l: &Lit) -> Result<(), String> {
    clock::part("how bright mirrored light is");
    let mut pass = held(&PASS);
    if pass.is_none() {
        *pass = Some(Pass::with_buffers(device, PROGRAM, WORDS as u32, 4, 1, [1, 0])?);
    }
    let pass = pass.as_mut().ok_or("no program")?;
    let format = |t: &Tex, asked: u32| t.view_format(asked, false, 0).map(|f| DXGI_FORMAT(f as i32)).ok_or("a texture cannot be read");
    let reads = [
        Some((&l.samples.resource, format(l.samples, 0)?)),
        Some((&l.rays.resource, format(l.rays, 42)?)),
        Some((&l.material.0.resource, format(l.material.0, l.material.1)?)),
        Some((&l.exposure.resource, format(l.exposure, 0)?)),
    ];
    turn(list, &l.lit.resource, Is::Home, Is::Written);
    pass.run_with(device, list, &l.words, &reads, &[(&l.lit.resource, DXGI_FORMAT_R32_UINT)], &[l.scales], size(l.lit).map(|s| s.div_ceil(16)));
    turn(list, &l.lit.resource, Is::Written, Is::Home);
    Ok(())
}

impl Recorder {
    /// The rays begin here: whose they are is kept for the resolve.
    ///
    /// # Safety
    /// As [`Recorder::tell_of_rays`].
    pub(super) unsafe fn rays_begin(&mut self, pipe: Pipe) {
        if self.hashes()[0] != Some(BEGUN) {
            return;
        }
        // SAFETY: the caller's.
        if let Some(Says::Unordered { resource, .. }) = unsafe { self.says(pipe, 1, WHOSE) }
            && let Some(tex) = self.shared().textures.get(resource.object)
        {
            *held(&RAYS) = Some((self.shared().space.frames(), Arc::downgrade(&tex)));
        }
    }

    /// Behind a dispatch: was it the engine's resolve, what it wrote is made as bright as the engine makes it.
    ///
    /// # Safety
    /// As [`Recorder::dispatch`], right behind it, with nothing more to come into its list: that ends here.
    pub(in crate::render) unsafe fn even_out(&mut self, pipe: Pipe) {
        if self.hashes()[0] != Some(RESOLVED) || !filters::raw() || filters::keeps().bright {
            return;
        }
        static SAID: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
        // SAFETY: the caller's.
        match unsafe { self.evened(pipe) } {
            Ok(()) if !SAID[0].swap(true, Relaxed) => tracing::info!("Ray Reconstruction: mirrored light is as bright as the engine makes it"),
            Err(why) if !SAID[1].swap(true, Relaxed) => tracing::warn!("Ray Reconstruction: mirrored light may be too bright: {why}"),
            _ => {}
        }
    }

    unsafe fn evened(&mut self, pipe: Pipe) -> Result<(), String> {
        // SAFETY: the caller's, all the way down.
        unsafe {
            let r = self.shared();
            let mut seen = |slot: u8, entry: u32, written: bool| match self.says(pipe, slot, entry) {
                Some(Says::Shader { resource, desc }) if !written => r.textures.get(resource.object).map(|t| (t, desc)),
                Some(Says::Unordered { resource, desc }) if written => r.textures.get(resource.object).map(|t| (t, desc)),
                _ => None,
            };
            let missing = |what: &str| format!("{what} not found");
            let (samples, _) = seen(1, SAMPLES, false).ok_or_else(|| missing("its samples are"))?;
            let (material, shown) = seen(1, MATERIAL, false).ok_or_else(|| missing("how surfaces are is"))?;
            polished::told(r.space.frames(), &material, shown.map_or(0, |d| d[0]), shown.map_or(PLAIN, |d| d[2]));
            let [lit, again] = LIT.map(|entry| seen(1, entry, true).map(|t| t.0));
            let lit = lit.zip(again).filter(|(a, b)| a.id == b.id && a.id != samples.id).ok_or_else(|| missing("what the engine writes is"))?.0;
            let (exposure, _) = seen(0, EXPOSURE, false).ok_or_else(|| missing("how bright the picture is taken is"))?;
            let now = r.space.frames();
            let rays = held(&RAYS).as_ref().filter(|(frame, _)| now.abs_diff(*frame) <= 1).and_then(|(_, t)| Tex::still(t)).ok_or_else(|| missing("whose the rays are is"))?;
            let of = size(&lit);
            if [&samples, &material, &rays].iter().any(|t| size(t) != of) {
                return Err(format!("the engine writes {of:?}, from {:?}, {:?} and {:?}", size(&samples), size(&material), size(&rays)));
            }
            if lit.view_format(42, true, 0) != Some(42) || rays.view_format(42, false, 0) != Some(42) {
                return Err("its textures are of other formats".into());
            }

            let Some(Says::Constant { address, size: bytes }) = self.says(pipe, 0, FRAME) else { return Err(missing("the frame's constants are")) };
            let number = |address: u64| {
                let mut v = [0u8; 4];
                r.space.read(address, v.as_mut_ptr(), 4).then(|| u32::from_le_bytes(v))
            };
            let frame = r.space.title_address(address);
            let mut words = [0; WORDS];
            for (word, at) in words.iter_mut().zip(PRESSED) {
                *word = (at + 4 <= u64::from(bytes)).then(|| number(frame + at)).flatten().ok_or_else(|| missing("the frame's constants are"))?;
            }
            let (format, mapping) = shown.map_or((0, PLAIN), |d| (d[0], d[2]));
            words[3] = mapping;
            // By what light is scaled: the card may have written it, so it is read there if memory of the card's shows it.
            let (scales, _) = self.bytes_said(pipe, 0, SCALES).filter(|(_, bytes)| *bytes >= 8).ok_or_else(|| missing("by what light is scaled is"))?;
            let at = if scales % 4 == 0 && r.space.backed(scales, 8) { r.space.va(scales) } else { 0 };
            if at == 0 {
                let [Some(a), Some(b)] = [0, 4].map(|n| number(scales + n)) else { return Err(missing("by what light is scaled is")) };
                (words[4], words[5], words[6]) = (a, b, 1);
            }

            let mut done = Err("there is no list".to_owned());
            let all = [samples.clone(), material.clone(), exposure.clone(), rays.clone(), lit.clone()];
            let l = Lit { samples: &samples, rays: &rays, material: (&material, format), exposure: &exposure, lit: &lit, scales: at, words };
            self.aside("rr energy", &all, |list| {
                rays::barrier(list);
                done = record(&r.device, list, &l);
            });
            done
        }
    }
}
