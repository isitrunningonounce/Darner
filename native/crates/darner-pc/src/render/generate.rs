//! Generated pictures between the engine's frames: how many are wanted and by whom, what of a frame they are made of, and when each is shown.
//!
//! A generator needs three things of each frame: its depth and how its points moved, which the engine names when it has its picture made as large as
//! the screen and may write again before that is shown, so they are copied there ([`copied`]); its camera, read at the same place ([`camera`]); and
//! the picture itself, at the present (`screen_generated.rs`). The engine records the next frame while this one is still to be shown: what was
//! gathered waits until the list it belongs to goes to the card ([`ran`]), which the thread that shows frames does. From Darner's `dlssfg.rs`
//! (GPL-3.0-or-later). There are three generators: NVIDIA's, by way of us ([`super::dlssg`]) or of Streamline ([`super::streamline`]), AMD's
//! ([`super::fsr::generated`]) and Intel's ([`super::xess`]). Ours and AMD's take what is gathered here, whoever made the engine's picture as large as the screen, as long as that was
//! one of ours and not the engine's own.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use darner_game::hooks::{Hooks, Viewports};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::textures::Tex;
use crate::d3d::err;

/// The most there are to each of the engine's frames (6x, the most NVIDIA's library makes on any card; what it says of this one counts).
pub(super) const MOST: u32 = 5;

fn held<T>(lock: &'static Mutex<T>) -> MutexGuard<'static, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- What is wanted -----------------------------------------------------------------------------------------------------------------------

/// Who makes the pictures.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Generator {
    Dlss,
    Fsr,
    Xess,
}

impl Generator {
    /// Its place among those that are here.
    fn place(self) -> usize {
        match self {
            Generator::Dlss => 0,
            Generator::Fsr => 1,
            Generator::Xess => 2,
        }
    }
}

impl std::fmt::Display for Generator {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Generator::Dlss => "DLSS",
            Generator::Fsr => "FSR",
            Generator::Xess => "XeSS",
        })
    }
}

static ASKED: AtomicU32 = AtomicU32::new(0);
/// As the settings have it: 1 DLSS, 2 FSR, 5 XeSS, else whichever there is ([`chosen`]).
static WHO: AtomicU32 = AtomicU32::new(0);
/// How many each makes at the most on this card, or why none.
static OFFERED: [OnceLock<Result<u32, String>>; 3] = [const { OnceLock::new() }; 3];
static GAVE_UP: [OnceLock<String>; 3] = [const { OnceLock::new() }; 3];
/// Why there is none by one that was never heard of.
const UNHEARD: [&str; 3] =
    ["DLSS is not to be had here", "AMD's library is not to be had here (`darner get-fsr` fetches it)", "Intel's library is not to be had here (`darner get-xess` fetches it)"];
/// The library refuses pictures like the ones there are now.
static REFUSED: AtomicBool = AtomicBool::new(false);

/// So many pictures to each of the engine's frames from its next present on (0: none).
pub fn ask(count: u32) {
    ASKED.store(count.min(MOST), Relaxed);
}

/// Whether the player asks for any, as far as is known before there is a card.
pub(crate) fn meant() -> bool {
    ASKED.load(Relaxed) > 0
}

pub fn ask_generator(who: Option<u32>) {
    WHO.store(who.unwrap_or(0), Relaxed);
}

/// Whom the settings' number means: if they leave it open, DLSS where it makes any, else FSR where that does. (Intel's only by name.)
fn chosen(who: u32, can: [bool; 2]) -> Generator {
    match who {
        1 => Generator::Dlss,
        2 => Generator::Fsr,
        5 => Generator::Xess,
        _ if !can[0] && can[1] => Generator::Fsr,
        _ => Generator::Dlss,
    }
}

/// How many each makes at the most, or why none.
fn answers() -> [Result<u32, String>; 3] {
    std::array::from_fn(|i| match GAVE_UP[i].get() {
        Some(why) => Err(why.clone()),
        None => {
            let offered = OFFERED[i].get().cloned().unwrap_or_else(|| Err(UNHEARD[i].into()));
            match i {
                0 => offered.map(super::mfg::most),
                2 => offered.map(|most| most.min(super::xess::most())),
                _ => offered,
            }
        }
    })
}

/// What its library says of this card.
pub(super) fn offered(who: Generator, most: Result<u32, String>) {
    match &most {
        // (Streamline asks its own, and may be told another number.)
        Ok(most) if who == Generator::Dlss && super::streamline::has_reflex() => {
            tracing::info!("frame generation: {who} without Streamline makes up to {most} for each of the engine's here ({}x); Streamline says how many it makes once it begins", most + 1);
        }
        // (Intel's says it of this card only once its swap chain is there: `xess::most`. The number here is what any card may get.)
        Ok(_) if who == Generator::Xess => tracing::info!("frame generation: {who} is there; it says how many it makes for each of the engine's here once it begins"),
        Ok(most) => tracing::info!("frame generation: {who} makes up to {most} for each of the engine's here ({}x)", most + 1),
        Err(why) => tracing::info!("frame generation: none by {who} here: {why}"),
    }
    let _ = OFFERED[who.place()].set(most);
}

/// It failed too often. (If the player left it open who does it, the other one goes on where it can.)
pub(super) fn give_up(who: Generator, why: String) {
    tracing::warn!("frame generation: {who}'s is given up until the next start: {why}");
    let _ = GAVE_UP[who.place()].set(why);
}

/// Whether the library refuses to begin with pictures like the ones there are now.
pub(super) fn refused(is: bool) {
    REFUSED.store(is, Relaxed);
}

/// None are made while a cutscene plays or the camera is the cinematic one, if the player wants that.
static NOT_IN_CUTSCENES: AtomicBool = AtomicBool::new(false);

/// Such a time is now.
fn rests_now() -> bool {
    // (Both are asked: not every cutscene has the bars.)
    NOT_IN_CUTSCENES.load(Relaxed) && (crate::trainer::cutscene_plays() | crate::engine::cutscene_bars::are_in())
}

pub(crate) fn rest_in_cutscenes(on: bool) {
    if NOT_IN_CUTSCENES.swap(on, Relaxed) != on {
        tracing::info!("frame generation: {} in cutscenes and with the cinematic camera", if on { "rests" } else { "goes on" });
    }
}

/// What it does now, for the menu.
pub(crate) fn status() -> String {
    // (Without an upscaler it waits for good, and why is said below.)
    if asked_of_streamline() > 0
        && !super::upscaler::is_own()
        && let Some(does) = super::streamline::does()
    {
        return does;
    }
    let (stands, refused) = (stands(), REFUSED.load(Relaxed));
    let aside = if stands.1 == Generator::Dlss && missing(&stands, refused) { super::streamline::stood_aside() } else { None };
    with_aside(told(&stands, refused, super::mfg::is_left_off()), aside)
}

/// `aside`: why Streamline is not there. What Darner's own way says of the card is not all there is to know then.
fn with_aside(said: String, aside: Option<String>) -> String {
    match aside {
        Some(why) => format!("{said}. Streamline is not used in this start: {why}"),
        None => said,
    }
}

/// The player asks for pictures and gets none, for a reason that does not pass by itself ([`status`] says which).
pub(crate) fn is_missing() -> bool {
    // (What Streamline waits for passes.)
    let by_streamline = asked_of_streamline() > 0 && !super::upscaler::is_own() && super::streamline::live();
    !by_streamline && missing(&stands(), REFUSED.load(Relaxed))
}

/// What ends the reason where a new start is all that is missing.
const NEXT_START: &str = "'s counts from the next start on";

/// The pictures the player asks for come with the next start.
pub(crate) fn waits_for_start() -> bool {
    waits(&stands())
}

fn waits((asked, _, wanted): &(u32, Generator, Result<u32, String>)) -> bool {
    *asked > 0 && wanted.as_ref().is_err_and(|why| why.ends_with(NEXT_START))
}

fn missing((asked, _, wanted): &(u32, Generator, Result<u32, String>), refused: bool) -> bool {
    *asked > 0 && wanted.as_ref().map_or(true, |&made| made > 0 && refused)
}

/// `more`: DLSS would make more to a frame on this card with the unlocker, which is off.
fn told((asked, who, wanted): &(u32, Generator, Result<u32, String>), refused: bool, more: bool) -> String {
    match wanted {
        _ if *asked == 0 => "Frame generation is off".into(),
        Err(why) => format!("No frame generation: {why}"),
        Ok(0) => "Frame generation rests while a cutscene plays".into(),
        Ok(_) if refused => format!("No frame generation: {who} refuses pictures of this size (the log says how)"),
        Ok(made) if made < asked && more && *who == Generator::Dlss => {
            format!("Frame generation: {}x by {who}. For more, turn on the MFG unlocker and restart", made + 1)
        }
        Ok(made) if made < asked => format!("Frame generation: {}x by {who}, the most it makes here", made + 1),
        Ok(made) => format!("Frame generation: {}x by {who}", made + 1),
    }
}

/// How many the player asks for, who is to make them, and how many are made to each frame, or why none.
pub(super) fn stands() -> (u32, Generator, Result<u32, String>) {
    let (count, number, answers) = (ASKED.load(Relaxed), WHO.load(Relaxed), answers());
    let streamline = super::streamline::live();
    let who = chosen(number, [answers[0].is_ok() || streamline, answers[1].is_ok()]);
    let each = if who == Generator::Dlss { forced(count) } else { count };
    let wanted = match allowed(each, who, number, &answers) {
        // (The window is Streamline's until the game ends.)
        Ok(1..) if super::upscaler::is_own() => Err(OWN.into()),
        Ok(1..) if streamline && who != Generator::Dlss => Err(format!("{who}{NEXT_START}")),
        Ok(1..) if rests_now() => Ok(0),
        wanted => wanted,
    };
    (count, who, wanted)
}

/// Why there is none while the engine makes its picture as large as the screen itself.
const OWN: &str = "it needs DLSS or FSR as the upscaler: the game's own does not say what is needed of a frame";

/// How many are made to each frame, or why none.
pub(super) fn wanted() -> Result<u32, String> {
    stands().2
}

/// So many are made to each frame by now, whoever makes them.
pub(super) fn to_a_frame() -> u32 {
    if super::streamline::live() { super::streamline::generated() } else { wanted().unwrap_or(0) }
}

/// As [`to_a_frame`], for the report of a lost card: from any thread, so nothing is asked of the title (cutscenes count as the rest).
pub(super) fn count_now() -> u32 {
    if super::streamline::live() { super::streamline::generated() } else { ASKED.load(Relaxed) }
}

/// ("Force 3x": what is 2x becomes 3x where the card makes so many.)
fn forced(count: u32) -> u32 {
    if count == 1 && super::mfg::forced() { 2 } else { count }
}

/// How many Streamline is to make to each frame, where it is the one who does ([`super::streamline`]).
pub(super) fn asked_of_streamline() -> u32 {
    let count = ASKED.load(Relaxed);
    let rests = count > 0 && rests_now();
    // (Whether DLSS's own library is there besides does not count: Streamline has its own.)
    let who = chosen(WHO.load(Relaxed), [true, false]);
    if who != Generator::Dlss || rests || GAVE_UP[0].get().is_some() { 0 } else { forced(count) }
}

/// `number`: whom the settings name.
fn allowed(count: u32, who: Generator, number: u32, answers: &[Result<u32, String>; 3]) -> Result<u32, String> {
    if count == 0 {
        return Ok(0);
    }
    match (&answers[who.place()], answers) {
        (Ok(most), _) => Ok(count.min(*most)),
        // (Nobody was named, and neither can.)
        (_, [Err(dlss), Err(fsr), _]) if !matches!(number, 1 | 2 | 5) => Err(format!("DLSS: {dlss}; FSR: {fsr}")),
        (Err(why), _) => Err(format!("{who}: {why}")),
    }
}

// ---- The camera ---------------------------------------------------------------------------------------------------------------------------

/// The engine's camera: its matrix (rows right, up, back and place), how near and far it sees, the angle from top to bottom in degrees, and width by
/// height.
#[derive(Clone, Copy, Debug)]
pub(super) struct Camera {
    pub(super) matrix: [[f32; 4]; 4],
    near: f32,
    far: f32,
    pub(super) degrees: f32,
    aspect: f32,
}

static VIEWPORTS: OnceLock<(Viewports, usize)> = OnceLock::new();

/// Where the camera is found in this build, whose program is at `base`.
pub(super) fn camera_is(base: usize, hooks: &Hooks) {
    if let Some(viewports) = hooks.viewports {
        let _ = VIEWPORTS.set((viewports, base));
    }
}

/// The camera of the frame this thread of the engine's records: the one its upscaler's description is made of, picked as the engine picks it.
pub(super) fn camera() -> Option<Camera> {
    let (v, base) = VIEWPORTS.get()?;
    let block = crate::engine::thread_block();
    if block == 0 {
        return None;
    }
    // SAFETY: a thread of the engine's with its block; globals of the program, and a record within their table.
    unsafe {
        let flags = ((block + v.thread_flags) as *const u32).read_unaligned();
        let index = ((base + v.index[usize::from(flags & v.thread_mask != 0)]) as *const i32).read_volatile();
        if !(0..16).contains(&index) {
            return None;
        }
        let record = base + v.table + index as usize * v.record;
        let matrix = ((record + v.camera) as *const [[f32; 4]; 4]).read_volatile();
        let [near, far, degrees, aspect] = ((record + v.perspective) as *const [f32; 4]).read_volatile();
        Some(Camera { matrix, near, far, degrees, aspect })
    }
}

pub(super) type M4 = [[f64; 4]; 4];

fn mul(a: &M4, b: &M4) -> M4 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}

pub(super) fn single(m: &M4) -> [[f32; 4]; 4] {
    m.map(|row| row.map(|v| v as f32))
}

/// A camera as generators want it. Vectors are rows, and a matrix stands to their right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct View {
    pub(super) to_world: M4,
    pub(super) from_world: M4,
    /// To where it is on the screen (without the picture's movement by parts of a pixel), and back.
    pub(super) to_clip: M4,
    pub(super) from_clip: M4,
    pub(super) near: f32,
    pub(super) far: f32,
    /// Radians.
    pub(super) fov: f32,
    pub(super) aspect: f32,
}

impl View {
    /// None: that is not the camera the upscaler's description (`planes`, `fov` in radians) was made of.
    fn of(camera: &Camera, planes: [f32; 2], fov: f32, inverted: bool) -> Option<View> {
        let [right, up, back, at] = camera.matrix.map(|row| [0, 1, 2].map(|i| f64::from(row[i])));
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let unit = |a| (dot(a, a) - 1.0).abs() < 0.02;
        let square = |a, b| dot(a, b).abs() < 0.02;
        let axes = unit(right) && unit(up) && unit(back) && square(right, up) && square(up, back) && square(back, right);
        if !axes || !at.iter().all(|v| v.is_finite()) {
            return None;
        }
        let ordered = |a: f32, b: f32| (f64::from(a.min(b)), f64::from(a.max(b)));
        let ((near, far), (least, most)) = (ordered(camera.near, camera.far), ordered(planes[0], planes[1]));
        let (angle, aspect) = (f64::from(camera.degrees).to_radians(), f64::from(camera.aspect));
        let sane = near > 0.0 && far > near && far.is_finite() && angle > 0.01 && angle < 3.1 && aspect > 0.1 && aspect < 10.0;
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(b.abs());
        if !(sane && close(near, least) && close(far, most) && close(angle, f64::from(fov))) {
            return None;
        }
        let row = |a: [f64; 3], w| [a[0], a[1], a[2], w];
        let to_world = [row(right, 0.0), row(up, 0.0), row(back, 0.0), row(at, 1.0)];
        let column = |i: usize| [right[i], up[i], back[i], 0.0];
        let from_world = [column(0), column(1), column(2), [-dot(at, right), -dot(at, up), -dot(at, back), 1.0]];
        // It looks down its third axis the other way.
        let (sx, sy) = (1.0 / ((angle / 2.0).tan() * aspect), 1.0 / (angle / 2.0).tan());
        let (a, b) = if inverted { (near / (far - near), near * far / (far - near)) } else { (far / (near - far), near * far / (near - far)) };
        let to_clip = [[sx, 0.0, 0.0, 0.0], [0.0, sy, 0.0, 0.0], [0.0, 0.0, a, -1.0], [0.0, 0.0, b, 0.0]];
        let from_clip = [[1.0 / sx, 0.0, 0.0, 0.0], [0.0, 1.0 / sy, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0 / b], [0.0, 0.0, -1.0, a / b]];
        Some(View { to_world, from_world, to_clip, from_clip, near: near as f32, far: far as f32, fov: angle as f32, aspect: aspect as f32 })
    }

    /// From this one's screen to `other`'s.
    pub(super) fn to(&self, other: &View) -> M4 {
        mul(&mul(&mul(&self.from_clip, &self.to_world), &other.from_world), &other.to_clip)
    }

    /// Right, up, forward, and where it is.
    pub(super) fn axes(&self) -> [[f32; 3]; 4] {
        let row = |i: usize, sign: f64| [0, 1, 2].map(|j| (self.to_world[i][j] * sign) as f32);
        [row(0, 1.0), row(1, 1.0), row(2, -1.0), row(3, 1.0)]
    }
}

// ---- What a frame gives --------------------------------------------------------------------------------------------------------------------

/// What the engine says to its upscaler of a frame.
#[derive(Clone, Copy)]
pub(super) struct Said {
    pub(super) render: [u32; 2],
    /// The part of the movements' texture that is used.
    pub(super) vectors_size: [u32; 2],
    pub(super) vectors_scale: [f32; 2],
    /// In pixels as drawn.
    pub(super) jitter: [f32; 2],
    pub(super) reset: bool,
    pub(super) planes: [f32; 2],
    /// Radians.
    pub(super) fov: f32,
    pub(super) inverted: bool,
    pub(super) vectors_jittered: bool,
}

/// Ours of a frame's depth and movements. Whoever names them in a list keeps them until it has run.
pub(super) struct Copies {
    pub(super) depth: ID3D12Resource,
    pub(super) vectors: ID3D12Resource,
    pub(super) of: [(u64, u32, i32, u16, u16); 2],
}

#[cfg(test)]
impl Copies {
    pub(super) fn for_tests(depth: ID3D12Resource, vectors: ID3D12Resource) -> Copies {
        Copies { depth, vectors, of: Default::default() }
    }
}

impl Copies {
    /// Two more like these, at home.
    pub(super) fn another(&self, device: &ID3D12Device) -> Result<Copies, String> {
        // SAFETY: plain questions about live textures.
        let descs = [&self.depth, &self.vectors].map(|t| unsafe { t.GetDesc() });
        Ok(Copies { depth: texture(device, &like(&descs[0]))?, vectors: texture(device, &like(&descs[1]))?, of: self.of })
    }

    /// Records a copy of both into those of `into`.
    ///
    /// # Safety
    /// An open list; all four are alike, at home, and live until it has run.
    pub(super) unsafe fn copy_into(&self, list: &ID3D12GraphicsCommandList7, into: &Copies) {
        let theirs = [&into.depth, &into.vectors];
        // SAFETY: the caller's.
        unsafe {
            turn(list, &theirs, Lie::Home, Lie::CopiedInto);
            list.CopyResource(&into.depth, &self.depth);
            list.CopyResource(&into.vectors, &self.vectors);
            turn(list, &theirs, Lie::CopiedInto, Lie::Home);
        }
    }
}

/// A texture of ours like the engine's.
fn like(d: &D3D12_RESOURCE_DESC) -> D3D12_RESOURCE_DESC1 {
    D3D12_RESOURCE_DESC1 {
        DepthOrArraySize: d.DepthOrArraySize,
        MipLevels: d.MipLevels,
        ..plain([d.Width as u32, d.Height], d.Format, d.Flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)
    }
}

pub(super) struct Inputs {
    pub(super) copies: Arc<Copies>,
    pub(super) said: Said,
    pub(super) view: Option<View>,
    /// What the engine had taken of the mouse and the stick when its camera was read, for [`super::warp`].
    pub(super) consumed: super::warp::ConsumedInput,
}

static COPIES: Mutex<Option<Arc<Copies>>> = Mutex::new(None);
/// Copies nobody makes any more, which lists on their way may still use.
static LEFT: Mutex<Vec<(Instant, Arc<Copies>)>> = Mutex::new(Vec::new());

/// How a texture lies, for a list of ours. All rest [`Lie::Home`].
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Lie {
    Home,
    CopiedInto,
    Read,
    Written,
}

impl Lie {
    fn api(self) -> (D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS, D3D12_BARRIER_LAYOUT) {
        match self {
            Lie::Home => (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_ACCESS_COMMON, D3D12_BARRIER_LAYOUT_COMMON),
            Lie::CopiedInto => (D3D12_BARRIER_SYNC_COPY, D3D12_BARRIER_ACCESS_COPY_DEST, D3D12_BARRIER_LAYOUT_COPY_DEST),
            Lie::Read => (D3D12_BARRIER_SYNC_COMPUTE_SHADING, D3D12_BARRIER_ACCESS_SHADER_RESOURCE, D3D12_BARRIER_LAYOUT_SHADER_RESOURCE),
            Lie::Written => (D3D12_BARRIER_SYNC_COMPUTE_SHADING, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS, D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS),
        }
    }
}

/// # Safety
/// An open list; the textures lie as `from` says and live until it has run.
pub(super) unsafe fn turn(list: &ID3D12GraphicsCommandList7, textures: &[&ID3D12Resource], from: Lie, to: Lie) {
    let ((sync, access, layout), (next, wants, then)) = (from.api(), to.api());
    let one = |texture: &&ID3D12Resource| D3D12_TEXTURE_BARRIER {
        SyncBefore: sync,
        SyncAfter: next,
        AccessBefore: access,
        AccessAfter: wants,
        LayoutBefore: layout,
        LayoutAfter: then,
        // SAFETY: a borrowed pointer the barrier never releases.
        pResource: unsafe { std::mem::transmute_copy(*texture) },
        Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: u32::MAX, ..Default::default() },
        Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
    };
    let all: Vec<_> = textures.iter().map(one).collect();
    if all.is_empty() {
        return;
    }
    let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_TEXTURE, NumBarriers: all.len() as u32, Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: all.as_ptr() } };
    // SAFETY: the caller's.
    unsafe { list.Barrier(&[group]) };
}

/// A texture of ours, at home.
pub(super) fn texture(device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC1) -> Result<ID3D12Resource, String> {
    let device: ID3D12Device10 = device.cast().map_err(err("a device that knows layouts"))?;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made = None;
    // SAFETY: a plain creation; the descriptions live for the call.
    unsafe { device.CreateCommittedResource3(&heap, D3D12_HEAP_FLAG_NONE, desc, D3D12_BARRIER_LAYOUT_COMMON, None, None, None, &mut made) }
        .map_err(err("a texture of ours"))?;
    made.inspect(|made| super::away::made(&device, made)).ok_or_else(|| "no texture".into())
}

/// What a picture of ours is like.
pub(super) fn plain([width, height]: [u32; 2], format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC1 {
    D3D12_RESOURCE_DESC1 {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: width.into(),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    }
}

fn copies(device: &ID3D12Device, depth: &ID3D12Resource, vectors: &ID3D12Resource) -> Result<Arc<Copies>, String> {
    // SAFETY: plain questions about live textures.
    let descs = [depth, vectors].map(|t| unsafe { t.GetDesc() });
    let of = descs.map(|d| (d.Width, d.Height, d.Format.0, d.MipLevels, d.DepthOrArraySize));
    let mut now = held(&COPIES);
    if let Some(copies) = now.as_ref().filter(|c| c.of == of) {
        return Ok(copies.clone());
    }
    let made = Arc::new(Copies { depth: texture(device, &like(&descs[0]))?, vectors: texture(device, &like(&descs[1]))?, of });
    tracing::info!("copies of a frame's depth and movement (width, height, format): {of:?}");
    held(&LEFT).extend(now.replace(made.clone()).map(|old| (Instant::now(), old)));
    Ok(made)
}

/// Copies the frame's depth and movements behind what is in `list`, which is open.
pub(super) fn copy(list: &ID3D12GraphicsCommandList7, depth: &Tex, vectors: &Tex) -> Result<Arc<Copies>, String> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: a plain question.
    unsafe { depth.resource.GetDevice(&mut device) }.map_err(err("the card of a texture"))?;
    let copies = copies(&device.ok_or("a texture without a card")?, &depth.resource, &vectors.resource)?;
    let ours = [&copies.depth, &copies.vectors];
    // SAFETY: an open list; the engine's two textures are at home, where copies read them, and kept with it; ours are kept long enough ([`LEFT`]).
    unsafe {
        turn(list, &ours, Lie::Home, Lie::CopiedInto);
        list.CopyResource(&copies.depth, &depth.resource);
        list.CopyResource(&copies.vectors, &vectors.resource);
        turn(list, &ours, Lie::CopiedInto, Lie::Home);
    }
    Ok(copies)
}

/// The upscaler's work is in `list`, which is open: the frame's depth and movements are copied behind it. Nothing, if nobody wants them.
/// [`recorded`] has to follow.
pub(super) fn copied(list: &ID3D12GraphicsCommandList7, depth: &Tex, vectors: &Tex, said: Said) -> Option<Inputs> {
    if !matches!(wanted(), Ok(1..)) && super::streamline::wants() == 0 && !super::warp::wanted() {
        return None;
    }
    let copies = match copy(list, depth, vectors) {
        Ok(copies) => copies,
        Err(why) => {
            give_up(stands().1, why);
            return None;
        }
    };
    let camera = camera();
    let view = camera.as_ref().and_then(|c| View::of(c, said.planes, said.fov, said.inverted));
    static SAID: AtomicBool = AtomicBool::new(false);
    if view.is_none() && !SAID.swap(true, Relaxed) {
        tracing::warn!("frame generation: a frame without: the camera is not the one of the upscaler: {camera:?}, planes {:?}, angle {}", said.planes, said.fov);
    }
    let consumed = super::warp::seen(view.filter(|_| !said.reset));
    Some(Inputs { copies, said, view, consumed })
}

/// What was gathered, on its way to a present.
struct Way {
    /// By the number of the list it was recorded in.
    pending: Vec<(u64, Inputs)>,
    /// Its list went to the card, and no present took it yet.
    ran: Option<Inputs>,
}

static WAY: Mutex<Way> = Mutex::new(Way { pending: Vec::new(), ran: None });
static ANY: AtomicBool = AtomicBool::new(false);

impl Way {
    fn recorded(&mut self, list: u64, inputs: Inputs) {
        // (Lists that never go to the card leave theirs here.)
        if self.pending.len() >= 8 {
            self.pending.remove(0);
        }
        self.pending.push((list, inputs));
    }

    fn ran(&mut self, list: u64) {
        let Some(i) = self.pending.iter().position(|&(of, _)| of == list) else { return };
        let mut inputs = self.pending.remove(i).1;
        // (Nobody showed the one before: that the picture has nothing before it still counts.)
        inputs.said.reset |= self.ran.as_ref().is_some_and(|before| before.said.reset);
        self.ran = Some(inputs);
    }
}

/// They were recorded in the list of this number.
pub(super) fn recorded(list: u64, inputs: Inputs) {
    held(&WAY).recorded(list, inputs);
    ANY.store(true, Release);
}

/// The list of this number goes to the card.
#[inline]
pub(super) fn ran(list: u64) {
    if ANY.load(Acquire) {
        let mut way = held(&WAY);
        way.ran(list);
        ANY.store(!way.pending.is_empty(), Release);
    }
}

/// What the frame that is shown now is made of; none: nothing was made as large as the screen for it (a menu, a film, a load).
pub(super) fn take() -> Option<Inputs> {
    held(&WAY).ran.take()
}

/// Copies left long ago go. (Once a frame.)
pub(super) fn sweep() {
    held(&LEFT).retain(|(since, _)| since.elapsed() < Duration::from_secs(5));
}

/// Nobody wants any more pictures.
pub(super) fn let_go() {
    let mut way = held(&WAY);
    way.pending.clear();
    way.ran = None;
    drop(way);
    copies_go();
}

/// Nobody wants the copies; who still does has them made anew.
pub(super) fn copies_go() {
    let last = held(&COPIES).take();
    held(&LEFT).extend(last.map(|old| (Instant::now(), old)));
}

// ---- When each is shown --------------------------------------------------------------------------------------------------------------------

/// One of a frame's pictures.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum One {
    Generated(usize),
    /// The engine's own.
    Real,
}

/// What [`Pace::next`] says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Next<T> {
    /// No frame waits.
    Nothing,
    /// The card is not through with the next frame.
    Card,
    /// Nothing before this.
    At(Instant),
    /// This one of that frame's, now.
    Show(T, One),
}

/// A frame whose pictures wait for their time.
struct Turn<T> {
    of: T,
    each: u32,
    /// The card's signal behind the list that makes them, and when it was seen.
    made: u64,
    ready: Option<Instant>,
    /// When the first is shown, and how far apart they are.
    from: Option<(Instant, Duration)>,
    next: u32,
}

/// The frames whose pictures wait for their time. The steps begin when the card has made them, not when the engine shows the frame: with all it can do it is
/// frames behind, and what was sent to it at even steps would come out all at once.
pub(super) struct Pace<T> {
    /// The pictures are made beside the next frame: they are there later, and at less even times. One frame more may wait, or the engine's own were left out.
    pub(super) later: bool,
    turns: VecDeque<Turn<T>>,
    /// When the card was through with the last frame, and how long one takes it lately.
    last: Option<Instant>,
    every: Duration,
    /// Where the steps of the last frame end.
    free: Option<Instant>,
}

impl<T> Default for Pace<T> {
    fn default() -> Self {
        Pace { later: false, turns: VecDeque::new(), last: None, every: Duration::ZERO, free: None }
    }
}

impl<T: Clone> Pace<T> {
    /// The most frames that wait. (The engine is two ahead of the card, and one is being shown.)
    pub(super) const MOST: usize = 3;

    /// A frame with `each` pictures and its own; the card has made them at signal `made`. Where too many wait, the oldest is left out.
    pub(super) fn plan(&mut self, of: T, each: u32, made: u64) {
        self.turns.push_back(Turn { of, each, made, ready: None, from: None, next: 0 });
        while self.turns.len() > Self::MOST + usize::from(self.later) {
            self.turns.pop_front();
        }
    }

    pub(super) fn waiting(&self) -> impl Iterator<Item = &T> {
        self.turns.iter().map(|turn| &turn.of)
    }

    /// Whether the card still makes something of what waits.
    pub(super) fn makes(&self) -> bool {
        self.turns.iter().any(|turn| turn.ready.is_none())
    }

    /// The card has come to `done`.
    pub(super) fn next(&mut self, done: u64, now: Instant) -> Next<T> {
        for turn in self.turns.iter_mut().filter(|turn| turn.ready.is_none() && turn.made <= done) {
            turn.ready = Some(now);
            if let Some(last) = self.last.replace(now) {
                // (Neither a hitch nor two frames at once say how long the next takes.)
                let took = now.saturating_duration_since(last).clamp(Duration::from_millis(4), Duration::from_millis(160));
                self.every = if self.every.is_zero() { took } else { (self.every * 3 + took) / 4 };
            }
        }
        let behind = self.turns.get(1).and_then(|turn| turn.ready);
        let Some(turn) = self.turns.front_mut() else { return Next::Nothing };
        let Some(ready) = turn.ready else { return Next::Card };
        let (from, step) = *turn.from.get_or_insert_with(|| {
            let step = self.every / (turn.each + 1);
            // (Where the last frame's steps end, if that is no more than half a step from now: frames do not come as evenly as they are shown. Those made beside
            // the next frame come less evenly still, and may wait for a whole one.)
            let room = if self.later { step } else { step / 2 };
            let from = self.free.map_or(ready, |free| free.clamp(ready, ready + room));
            (from.max(now), step)
        });
        let at = from + step * turn.next;
        // (The frame behind it has waited for a step already: the engine's own is shown, and that one follows.)
        let late = behind.is_some_and(|ready| ready + step < now);
        if at > now && !late {
            return Next::At(at);
        }
        // Generated ones that the next has overtaken are left out, the engine's own never.
        while turn.next < turn.each && (late || from + step * (turn.next + 1) <= now) {
            turn.next += 1;
        }
        let (of, one) = (turn.of.clone(), if turn.next < turn.each { One::Generated(turn.next as usize) } else { One::Real });
        turn.next += 1;
        if one == One::Real {
            self.free = Some(from + step * (turn.each + 1));
            self.turns.pop_front();
        }
        Next::Show(of, one)
    }

    /// What is shown next, if nothing is left out for being late.
    pub(super) fn ahead(&self) -> Option<(T, One)> {
        let turn = self.turns.front()?;
        Some((turn.of.clone(), if turn.next < turn.each { One::Generated(turn.next as usize) } else { One::Real }))
    }

    /// Something else is shown now: the last frame that waits, whose own picture was not shown yet.
    pub(super) fn over(&mut self) -> Option<T> {
        let last = self.turns.pop_back().map(|turn| turn.of);
        (self.last, self.free) = (None, None);
        self.turns.clear();
        last
    }
}

#[cfg(test)]
#[path = "generate_tests.rs"]
pub(super) mod tests;
