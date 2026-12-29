//! What light does under skin. The engine lays its scattering over the lit picture in draws of their own; Ray Reconstruction takes by how much the
//! picture's brightness changed there, and keeps the detail of skin that it would smooth away otherwise.
//!
//! Right before the first of those draws `shaders/rr_skin.hlsl` writes how bright the picture is, and before the next thing the recorder does what
//! was added. From Darner's `dlss/rr/color_guides.rs` (GPL-3.0-or-later).
use super::*;

/// The programs for the pixels of those draws.
const SCATTERS: [u64; 2] = [0xe070_816c_3b88_9df0, 0x3fda_1840_1a28_1695];
const PROGRAM: &[u8] = include_bytes!("../../../shaders/rr_skin.dxil");
const WORDS: usize = 4;
/// Less than this is none.
const LEAST: f32 = 1e-6;
pub(super) const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16_FLOAT;

/// How long lists on their way may still use a guide.
const GONE: Duration = Duration::from_secs(5);

/// The guide of one picture, when it was last written, and the frame that recorded both runs last.
struct Skin {
    picture: u32,
    size: [u32; 2],
    guide: ID3D12Resource,
    used: Instant,
    whole: Option<u64>,
}

struct Kept {
    pass: Option<Pass>,
    /// One for each picture: with a mirror in view, light under skin is laid over its picture as well as the frame's own, in every frame. They may be of
    /// one size.
    skins: Vec<Skin>,
    /// Those that lists on their way may still use.
    left: Vec<(Instant, ID3D12Resource)>,
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Kept {}

static KEPT: Mutex<Kept> = Mutex::new(Kept { pass: None, skins: Vec::new(), left: Vec::new() });

/// `DARNER_RR_SSS_GUIDE=0` turns it off, as in Classic.
fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("DARNER_RR_SSS_GUIDE").is_ok_and(|v| ["0", "off", "false", "no"].contains(&v.trim().to_ascii_lowercase().as_str())))
}

/// Whether a draw with this program for its pixels is one of them.
pub(super) fn scatters(pixel: Option<u64>) -> bool {
    pixel.is_some_and(|p| SCATTERS.contains(&p))
}

/// Records one of the two runs in frame `now`; the picture and the guide are at home, before and after.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, picture: &Tex, behind: bool, now: u64) -> Result<ID3D12Resource, String> {
    let size = size(picture);
    let format = picture.view_format(0, false, 0).map(|f| plain(DXGI_FORMAT(f as i32))).ok_or("the picture cannot be read")?;
    let mut kept = held(&KEPT);
    let kept = &mut *kept;
    kept.left.retain(|(since, _)| since.elapsed() < GONE);
    let unused = kept.skins.extract_if(.., |s| s.picture != picture.id && s.used.elapsed() >= GONE);
    kept.left.extend(unused.map(|s| (Instant::now(), s.guide)));
    if !kept.skins.iter().any(|s| s.picture == picture.id) {
        if behind {
            return Err("there is nothing from before".into());
        }
        kept.skins.push(Skin { picture: picture.id, size, guide: texture(device, size, FORMAT)?, used: Instant::now(), whole: None });
    }
    if kept.pass.is_none() {
        kept.pass = Some(Pass::new(device, PROGRAM, WORDS as u32, 1, 1)?);
    }
    let (Some(pass), Some(skin)) = (&mut kept.pass, kept.skins.iter_mut().find(|s| s.picture == picture.id)) else { return Err("no guide".into()) };
    skin.used = Instant::now();
    let words = [size[0], size[1], LEAST.to_bits(), u32::from(behind)];
    clock::part("skin");
    turn(list, &skin.guide, Is::Home, Is::Written);
    pass.run(device, list, &words, &[Some((&picture.resource, format))], &[(&skin.guide, FORMAT)], size.map(|s| s.div_ceil(8)));
    turn(list, &skin.guide, Is::Written, Is::Home);
    if behind {
        skin.whole = Some(now);
    }
    Ok(skin.guide.clone())
}

/// The guide for this picture, of size `render`, at frame `now`, if the engine drew skin for it.
pub(in crate::render) fn guide(picture: &Tex, render: [u32; 2], now: u64) -> Option<ID3D12Resource> {
    let kept = held(&KEPT);
    // (The upscaler is given the very picture the light was laid over. Should it be given another one, the last of its size counts.)
    let skin = kept.skins.iter().filter(|s| s.size == render).max_by_key(|s| (s.picture == picture.id, s.used))?;
    // (Lists of a frame are recorded beside each other: this one's may not have been told of yet, and still run before the picture is made.)
    skin.whole.filter(|frame| now.abs_diff(*frame) <= 1)?;
    has("skin");
    Some(skin.guide.clone())
}

/// As if so much more time had passed since each guide was written, and since each was left.
#[cfg(test)]
pub(super) fn rest(long: Duration) {
    let kept = &mut *held(&KEPT);
    for time in kept.skins.iter_mut().map(|s| &mut s.used).chain(kept.left.iter_mut().map(|l| &mut l.0)) {
        *time = time.checked_sub(long).expect("the PC runs longer");
    }
}

/// How many guides there are, and how many more that lists may still use.
#[cfg(test)]
pub(super) fn count() -> (usize, usize) {
    let kept = held(&KEPT);
    (kept.skins.len(), kept.left.len())
}

impl Recorder {
    /// Before a draw of the scattering, its targets bound: the first of them has the picture measured. Whether a list of ours was recorded: then the
    /// draw's own has to be begun anew, with all it needs.
    ///
    /// # Safety
    /// As [`Recorder::draw`].
    pub(in crate::render) unsafe fn skin_begins(&mut self) -> bool {
        if self.skin.is_some() || !scatters(self.hashes()[2]) || !wanted() {
            return false;
        }
        let Some(picture) = self.bound_colour() else { return false };
        if picture.title.samples != 1 || picture.title.volume() {
            return false;
        }
        self.skin = Some(picture.clone());
        // SAFETY: the caller's.
        unsafe { self.measure(&picture, false) };
        true
    }

    /// Before anything that is not one of those draws: what they added is measured. Whether a list of ours was recorded.
    ///
    /// # Safety
    /// As [`Self::skin_begins`].
    pub(in crate::render) unsafe fn skin_is_over(&mut self) -> bool {
        let Some(picture) = self.skin.take() else { return false };
        // SAFETY: the caller's.
        unsafe { self.measure(&picture, true) };
        true
    }

    /// As if the bound picture had just had light under skin laid over it.
    ///
    /// # Safety
    /// As [`Self::skin_begins`].
    #[cfg(test)]
    pub(in crate::render) unsafe fn skin_was_drawn(&mut self) {
        assert!(self.skin.is_none(), "measured before the last draw");
        let picture = self.bound_colour().expect("a picture is bound");
        self.skin = Some(picture.clone());
        // SAFETY: the caller's.
        unsafe { self.measure(&picture, false) };
        assert!(self.skin.is_some(), "it could be measured");
    }

    unsafe fn measure(&mut self, picture: &Arc<Tex>, behind: bool) {
        let r = self.shared();
        let mut done = Err("there is no list".to_owned());
        // SAFETY: the caller's.
        unsafe { self.aside("rr skin", std::slice::from_ref(picture), |list| done = record(&r.device, list, picture, behind, r.space.frames())) };
        if let Err(why) = done {
            self.skin = None;
            lacks::<()>("skin", &why);
        }
    }
}
