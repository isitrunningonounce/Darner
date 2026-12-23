//! Direct 1:1 mouse camera (`DARNER_MOUSE_CAMERA=direct`, default on when MnK is
//! active), for build 1.0.2.1 (RVAs from the preferred base `0x140000000`). Set
//! `DARNER_MOUSE_CAMERA=stick` (or `0`/`off`) to restore emulated right-stick
//! camera control (`gameinput::mouse`).
//!
//! Ported from Darner (`crates/darner-hle/src/mousehook.rs`, GPL-3.0,
//! TrustNo1, git.gtahub.st/trustno1/Darner): the look hook and the radial
//! wheel check.
//!
//! Hooks `look_pull` (`0x140e4e3d0`), the one consumer that fills the
//! `LookInputBlock` `(dHeading, dPitch)` radian deltas for both of the
//! title's look cameras. When it returns, the raw mouse motion since the last
//! call, times the sensitivity and the title's own zoom scale (`[block +
//! 0x30]`, `[block + 0x34]`), is added to the deltas `[block + 0x00]`
//! (heading) and `[block + 0x04]` (pitch): no stick, no dead zone, no
//! smoothing, no acceleration. While the weapon / radio wheel is open, or
//! the title has not asked for the camera lately (menus, the map), the mouse
//! goes to the right stick as before. Nothing is hooked unless the hook's
//! prologue matches that build's bytes.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use darner_loader::callhook::{self, Regs};

use crate::modules::gameinput::mouse;

pub(crate) mod linearlook;
pub(crate) mod menumouse;

const PREFERRED: usize = 0x1_4000_0000;
const LOOK_PULL: usize = 0x00e4_e3d0;
const LOOK_PULL_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53];

const ENGINE_TIME_MS: usize = 0x0abb_ef40;
const UI_FRONTEND_ACTIVE: usize = 0x0984_8c01;
const USER_PAUSE: usize = 0x0abb_e2e0;
const MENU_PAUSE: usize = 0x0abb_e2e1;
const SYS_PAUSE: usize = 0x0744_6278;
const LOCAL_PLAYER: usize = 0x0ab5_6e38;
const UI_HUD_MGR: usize = 0x0999_abd8;
const HUD_STD_STATE_VFN: usize = 0x04df_8430;

const HUD_QUICK_SELECT: u32 = 0x2c79_0e9c; // joaat("hud_quick_select"): weapon / equipment / radio wheel
const HUD_PAUSE_MENU: u32 = 0x01c4_6ad2; // joaat("pause_menu")
const HUD_SHOP_MENU: u32 = 0x4ce0_2008; // joaat("shop_menu")

/// Radians per mouse count at `sensitivity = 1.0` (Darner's default).
const DEFAULT_CAMERA_SENS: f32 = 0.0015;
/// The camera counts as live while the title asked for it this recently.
const LIVE_US: u64 = 100_000;
/// Longer than that it is still live, up to this long, while no more than [`SLOW_FRAMES`] of
/// the title's frames went by: a slow frame, not a menu or the map. Its motion is kept.
const SLOW_US: u64 = 1_000_000;
/// The title's camera runs up to this many presents ahead of the picture.
const SLOW_FRAMES: u64 = 2;
/// A second look camera that asks within this time gets the same motion.
const BLEND_US: u64 = 1_500;
/// Maximum age of the cached radial-wheel hint before falling back to a live HUD check.
const RADIAL_HINT_MAX_AGE_US: u64 = 50_000;

/// The image, once the look hook is in (0: not hooked).
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The image, once it is known to be the build whose offsets these are (0: not),
/// for reading its pause flags whether or not the look hook is in
/// (`DARNER_PAUSE_IDLE_SECS`).
static READ_BASE: AtomicUsize = AtomicUsize::new(0);
static AFTER: AtomicUsize = AtomicUsize::new(0);
/// Cached radial-wheel flag refreshed on the 8 ms poll so `look_returned` avoids
/// walking the HUD table on the camera thread.
static RADIAL_WHEEL_CACHED: AtomicBool = AtomicBool::new(false);
static RADIAL_WHEEL_CACHED_US: AtomicU64 = AtomicU64::new(0);
/// Mouse counts not yet given to the camera.
static CAM_DX: AtomicI32 = AtomicI32::new(0);
static CAM_DY: AtomicI32 = AtomicI32::new(0);
/// When the title last asked for the camera (µs since [`START`]; 0: never).
static LAST_LOOK_US: AtomicU64 = AtomicU64::new(0);
/// The title's frames presented by then.
static LAST_LOOK_FRAME: AtomicU64 = AtomicU64::new(0);
/// `(block, when, dx, dy)` of the last hand-out, for the second camera
/// (`DARNER_MOUSE_CAMERA_LATCH=1` only).
static BLEND_LATCH: Mutex<(usize, u64, i32, i32)> = Mutex::new((0, 0, 0, 0));
/// Running sums of the mouse counts, never reset: each look block takes the
/// difference since its own last call ([`Cursor`]).
static SUM_DX: AtomicI64 = AtomicI64::new(0);
static SUM_DY: AtomicI64 = AtomicI64::new(0);
/// Each look block's place in [`SUM_DX`] / [`SUM_DY`].
static CURSORS: Mutex<Vec<Cursor>> = Mutex::new(Vec::new());
/// At most this many look blocks are followed (the title has two).
const MAX_CURSORS: usize = 8;
static START: LazyLock<Instant> = LazyLock::new(Instant::now);
/// The title's image when it is the known build (its look function's
/// prologue matched), whether or not the camera hook is placed: for
/// [`is_menu_or_paused`].
static IMAGE: AtomicUsize = AtomicUsize::new(0);
/// More pause flags and the modal dialogs' manager (build 1.0.2.1), for
/// [`is_menu_or_paused`].
const EXTRA_PAUSE: usize = 0x0745_3ed0;
const UI_MODAL_MGR: usize = 0x09e2_4df8;

fn parse_direct_camera(value: Option<&str>) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        None => true,
        Some(v) if v.is_empty() => true,
        Some(v) => !matches!(v.as_str(), "0" | "off" | "false" | "no" | "stick" | "emulated"),
    }
}

/// Direct 1:1 mouse camera is on by default when mouse and keyboard are active,
/// unless opted out via `DARNER_MOUSE_CAMERA=stick|0|off|false|emulated` (read
/// at the start: the hook is placed then or never).
static CAMERA_ALLOWED: LazyLock<bool> =
    LazyLock::new(|| parse_direct_camera(std::env::var("DARNER_MOUSE_CAMERA").ok().as_deref()));

/// F1 > Controls > DIRECT MOUSE AIM is this switch too: `DARNER_NATIVE_MOUSE=0`
/// (Darner's name for it) keeps the mouse on the right stick. Read again when
/// F1 changes it (`darner_core::live`): the hook stays in and lets the motion
/// through only while it is on.
fn native_mouse_now() -> bool {
    static ON: darner_core::live::Live<bool> =
        darner_core::live::Live::new(|| native_mouse_wanted(std::env::var("DARNER_NATIVE_MOUSE").ok().as_deref()));
    ON.get()
}

/// `DARNER_NATIVE_MOUSE`: on unless `0` (Darner's DIRECT MOUSE AIM, on by default).
fn native_mouse_wanted(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// Whether the camera hook is in and DIRECT MOUSE AIM is on now.
fn on() -> bool {
    BASE.load(Ordering::Relaxed) != 0 && native_mouse_now()
}
/// Radians per count at `sensitivity = 1.0` (`DARNER_MOUSE_CAMERA_SENS`).
static CAMERA_SENS: LazyLock<f32> = LazyLock::new(|| {
    std::env::var("DARNER_MOUSE_CAMERA_SENS")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && (0.00005..=0.05).contains(v))
        .unwrap_or(DEFAULT_CAMERA_SENS)
});

/// `DARNER_MOUSE_CAMERA_LATCH=1`: the motion goes to the first look block that asks and is
/// repeated for another asking within [`BLEND_US`] (as before); otherwise (the default) each
/// look block gets exactly the motion since its own last call, however far apart the title
/// asks for its two cameras.
static LATCH: LazyLock<bool> =
    LazyLock::new(|| std::env::var("DARNER_MOUSE_CAMERA_LATCH").is_ok_and(|v| v.trim() == "1"));

/// `DARNER_MOUSE_CAMERA_SMOOTH_MS` (0 to 50; 0, off, by default): spreads each block's
/// motion over about this time, so a mouse that reports less often than the title draws
/// does not turn the camera in steps. Nothing is lost, only delayed.
static SMOOTH_MS: LazyLock<f32> =
    LazyLock::new(|| parse_smooth_ms(std::env::var("DARNER_MOUSE_CAMERA_SMOOTH_MS").ok().as_deref()));

fn parse_smooth_ms(value: Option<&str>) -> f32 {
    value
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map_or(0.0, |v| v.clamp(0.0, 50.0))
}

/// `DARNER_MOUSE_CAMERA_PACE=1` (a trial): each look block gets the motion of the title's own
/// frame time instead of all that came since its last call. The title asks for the camera at
/// uneven moments while its frames, and the turn of a stick, go by its clock; motion taken by
/// the moment then turns the camera in uneven steps. What is held back comes with the next
/// calls, at most [`PACE_HOLD_US`] late.
static PACE: LazyLock<bool> = LazyLock::new(|| std::env::var("DARNER_MOUSE_CAMERA_PACE").is_ok_and(|v| v.trim() == "1"));
/// The most time's worth of motion the pacing holds back.
const PACE_HOLD_US: u64 = 10_000;
/// The title's frame time (seconds, f32) in the timer at [`ENGINE_TIME_MS`].
const ENGINE_FRAME_S: usize = ENGINE_TIME_MS + 0x0c;

/// The title's frame time now, in µs; none for an unknown build or a time out of reason.
fn frame_us() -> Option<u64> {
    let base = IMAGE.load(Ordering::Acquire);
    if base == 0 {
        return None;
    }
    // SAFETY: IMAGE is set only when the title layout has been matched.
    let s = unsafe { ((base + ENGINE_FRAME_S) as *const f32).read_unaligned() };
    (s.is_finite() && s > 0.0005 && s <= 0.25).then(|| (s * 1e6) as u64)
}

/// The share of the motion held to hand out now, `owed` µs of it, in a frame of `frame` µs,
/// and the µs left afterwards.
fn paced(owed: u64, frame: u64) -> (f32, u64) {
    let give = frame.max(owed.saturating_sub(PACE_HOLD_US));
    if owed <= give { (1.0, 0) } else { (give as f32 / owed as f32, owed - give) }
}

/// Mouse reports so far, for [`Steps`].
static REPORTS: AtomicU64 = AtomicU64::new(0);

/// How evenly the title asks for one look block while the mouse moves, written to the log
/// about once a minute of it: tells a camera that jerks at even frames from one that does not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Steps {
    calls: u64,
    /// Time between calls (µs), its sum and the sum of its changes from call to call.
    wall: u64,
    wall_change: u64,
    /// The same of the title's frame time.
    frame: u64,
    frame_change: u64,
    reports: u64,
    /// Calls that found no motion between two that did: the camera stood still for a frame.
    empty: u64,
    /// Whether each of the last calls found motion, the latest in the lowest bit.
    moves: u8,
    /// The last call's: time since the one before, frame time, mouse reports so far.
    last: (u64, u64, u64),
}

/// The time with the mouse moving a [`Steps`] line covers.
const STEPS_US: u64 = 60_000_000;

impl Steps {
    /// A call `wall` µs after the last in a frame of `frame` µs, `reports` mouse reports so
    /// far, the mouse `moved` since. The counts to log when a minute is full.
    fn note(&mut self, wall: u64, frame: u64, reports: u64, moved: bool) -> Option<Steps> {
        let (last_wall, last_frame, last_reports) = self.last;
        self.last = (wall, frame, reports);
        self.moves = (self.moves << 1) | u8::from(moved);
        self.empty += u64::from(self.moves & 0b111 == 0b101);
        if !moved || last_wall == 0 {
            return None;
        }
        self.calls += 1;
        self.wall += wall;
        self.wall_change += wall.abs_diff(last_wall);
        self.frame += frame;
        self.frame_change += frame.abs_diff(last_frame);
        self.reports += reports.saturating_sub(last_reports);
        if self.wall < STEPS_US {
            return None;
        }
        let full = *self;
        *self = Steps { last: self.last, ..Steps::default() };
        Some(full)
    }

    fn log(&self, block: usize) {
        let ms = |sum: u64| format!("{:.2}", sum as f64 / 1000.0 / self.calls.max(1) as f64);
        tracing::info!(
            block = format_args!("{block:#x}"),
            calls = self.calls,
            call_ms = %ms(self.wall),
            call_change_ms = %ms(self.wall_change),
            frame_ms = %ms(self.frame),
            frame_change_ms = %ms(self.frame_change),
            reports_a_second = (self.reports as f64 * 1e6 / self.wall.max(1) as f64).round() as u64,
            empty_between = self.empty,
            paced = *PACE,
            "mouse camera: a minute of mouse look"
        );
    }
}

/// A look block's share of the mouse motion.
#[derive(Clone, Copy, Debug)]
struct Cursor {
    block: usize,
    /// The running sums when it last took its share.
    sum: (i64, i64),
    /// When it last asked (µs).
    last_us: u64,
    /// The title's frames presented by then.
    last_frame: u64,
    /// Counts taken but not yet handed out (smoothing, pacing).
    pending: [f32; 2],
    /// The time (µs) the pending counts took to come (pacing).
    owed: u64,
    steps: Steps,
}

/// Whether the camera was asked for lately, `elapsed` µs and `frames` of the title's frames
/// ago: within [`LIVE_US`], or in a frame slower than that ([`SLOW_US`]).
fn asked_lately(elapsed: u64, frames: u64) -> bool {
    elapsed < LIVE_US || (elapsed < SLOW_US && frames <= SLOW_FRAMES)
}

/// Whether the title asked for the camera lately, up to now.
fn look_live() -> bool {
    let last = LAST_LOOK_US.load(Ordering::Relaxed);
    let frames = darner_gpu::queue::presented().saturating_sub(LAST_LOOK_FRAME.load(Ordering::Relaxed));
    last != 0 && asked_lately(now_us().saturating_sub(last), frames)
}

/// The title asked for the camera at `now`.
fn note_look(now: u64) {
    LAST_LOOK_FRAME.store(darner_gpu::queue::presented(), Ordering::Relaxed);
    LAST_LOOK_US.store(now, Ordering::Relaxed);
}

/// The motion (counts) `block` gets at `now`, `frame` frames of the title's presented so far,
/// the running sums being `sum`: what came since its last call, or nothing for a block new or
/// not asked for lately ([`asked_lately`]; menus, the map: the view does not jump afterwards).
/// With `smooth_ms`, a share of it now and the rest over the next calls; with `pace`, the
/// title's frame time in µs, that time's worth of it ([`paced`]).
fn advance(
    cursors: &mut Vec<Cursor>,
    block: usize,
    now: u64,
    frame: u64,
    sum: (i64, i64),
    smooth_ms: f32,
    pace: Option<u64>,
) -> [f32; 2] {
    let Some(c) = cursors.iter_mut().find(|c| c.block == block) else {
        if cursors.len() >= MAX_CURSORS
            && let Some(oldest) = cursors.iter().enumerate().min_by_key(|(_, c)| c.last_us).map(|(i, _)| i)
        {
            cursors.swap_remove(oldest);
        }
        cursors.push(Cursor { block, sum, last_us: now, last_frame: frame, pending: [0.0; 2], owed: 0, steps: Steps::default() });
        return [0.0; 2];
    };
    let elapsed = now.saturating_sub(c.last_us);
    let (dx, dy) = (sum.0.wrapping_sub(c.sum.0), sum.1.wrapping_sub(c.sum.1));
    c.sum = sum;
    let frames = frame.saturating_sub(c.last_frame);
    c.last_us = now;
    c.last_frame = frame;
    if !asked_lately(elapsed, frames) {
        c.pending = [0.0; 2];
        c.owed = 0;
        return [0.0; 2];
    }
    c.pending[0] += dx as f32;
    c.pending[1] += dy as f32;
    let share = if smooth_ms > 0.0 {
        1.0 - (-(elapsed as f32) / (smooth_ms * 1000.0)).exp()
    } else if let Some(frame_us) = pace {
        let (share, owed) = paced(c.owed + elapsed, frame_us);
        c.owed = owed;
        share
    } else {
        1.0
    };
    let out = [c.pending[0] * share, c.pending[1] * share];
    c.pending[0] -= out[0];
    c.pending[1] -= out[1];
    if c.pending[0].abs() < 0.01 && c.pending[1].abs() < 0.01 {
        c.pending = [0.0; 2];
    }
    out
}

thread_local! {
    /// Calls of `look_pull` under way on this thread: `(real_ret, block)`.
    static LOOK_CALLS: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
}

fn now_us() -> u64 {
    START.elapsed().as_micros() as u64 + 1
}

fn ptr_ok(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 3) == 0
}

/// The mapped image's size, from its headers.
fn image_size(base: usize) -> usize {
    // SAFETY: a mapped image keeps its headers: `e_lfanew` at 0x3c, and the
    // 64-bit optional header's `SizeOfImage` at NT headers + 0x50.
    unsafe {
        let nt = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
        ((nt + 0x50) as *const u32).read_unaligned() as usize
    }
}

fn bytes(base: usize, rva: usize, n: usize) -> Vec<u8> {
    if rva.saturating_add(n) > image_size(base) {
        return Vec::new();
    }
    // SAFETY: inside the mapped image, whose headers gave its size.
    unsafe { std::slice::from_raw_parts((base + rva) as *const u8, n) }.to_vec()
}

/// Whether the direct 1:1 mouse camera turns the camera: its hook is installed
/// (`DARNER_MOUSE_CAMERA=direct`) and DIRECT MOUSE AIM is on now.
pub fn active() -> bool {
    BASE.load(Ordering::Acquire) != 0 && native_mouse_now()
}

/// Whether the direct 1:1 mouse camera hook is installed, whatever DIRECT
/// MOUSE AIM says now (it can be turned on at run time).
pub fn hooked() -> bool {
    BASE.load(Ordering::Acquire) != 0
}

pub(crate) fn engine_time_ms() -> Option<u32> {
    let base = IMAGE.load(Ordering::Acquire);
    // SAFETY: IMAGE is set only when the title layout has been matched.
    (base != 0).then(|| unsafe { ((base + ENGINE_TIME_MS) as *const u32).read_unaligned() })
}

/// Refreshes the cached radial-wheel state from the 8 ms input poll thread.
pub fn refresh_radial_wheel_cache() -> bool {
    let open = is_radial_wheel_active();
    RADIAL_WHEEL_CACHED.store(open, Ordering::Relaxed);
    RADIAL_WHEEL_CACHED_US.store(now_us(), Ordering::Release);
    open
}

fn cached_radial_wheel_active() -> bool {
    let last = RADIAL_WHEEL_CACHED_US.load(Ordering::Acquire);
    if last != 0 && now_us().saturating_sub(last) <= RADIAL_HINT_MAX_AGE_US {
        RADIAL_WHEEL_CACHED.load(Ordering::Relaxed)
    } else {
        is_radial_wheel_active()
    }
}

/// Raw mouse motion (counts), from `WM_INPUT` while the mouse is captured.
pub fn add_motion(dx: i32, dy: i32) {
    if on() {
        REPORTS.fetch_add(1, Ordering::Relaxed);
        CAM_DX.fetch_add(dx, Ordering::Relaxed);
        CAM_DY.fetch_add(dy, Ordering::Relaxed);
        SUM_DX.fetch_add(i64::from(dx), Ordering::Relaxed);
        SUM_DY.fetch_add(i64::from(dy), Ordering::Relaxed);
        // Frame Warp foretells the turn from the counts as they come.
        darner_gpu::dlss::framewarp::record_mouse_counts(dx, dy);
    }
}

/// The title's zoom scales of the look block last handed motion (`[block + 0x30]`,
/// `[block + 0x34]`, as f32 bits; 1.0 before the first).
static LAST_ZOOM: [AtomicU32; 2] = [AtomicU32::new(0x3F80_0000), AtomicU32::new(0x3F80_0000)];

/// Whether the player looks through the camera now, for Frame Warp
/// (`darner_gpu::dlss::framewarp`): the title asked for the camera lately, and no wheel or
/// menu of ours is open. Otherwise nothing it learned of the camera carries on.
fn looks() -> bool {
    if !on() || cached_radial_wheel_active() || crate::settings::menu_open() {
        return false;
    }
    look_live()
}

/// The radians a count turns the camera at the title's `zoom` scales, as Frame Warp takes
/// them: right and up positive (the counts' y runs down).
fn count_scale(sens: f32, zoom: [f32; 2], invert_y: bool) -> [f32; 2] {
    let [dh, dp] = look_turn(1.0, 1.0, sens, zoom, invert_y);
    [-dh, dp]
}

/// The title took the motion so far, at the look block's zoom scales.
fn consumed(zoom: [f32; 2]) {
    let scale = count_scale(*CAMERA_SENS * mouse::camera_look_sensitivity(), zoom, mouse::look_invert_y());
    darner_gpu::dlss::framewarp::mark_input_consumed(scale);
}

/// The (heading, pitch) radians `dx`, `dy` counts turn the camera at `sens` radians a count
/// and the title's `zoom` scales. Z up, right handed: the mouse right (+dx) turns clockwise
/// (-heading), the mouse up (-dy) raises the pitch.
fn look_turn(dx: f32, dy: f32, sens: f32, zoom: [f32; 2], invert_y: bool) -> [f32; 2] {
    let dh = -dx * sens * zoom[0];
    let dp = if invert_y { dy } else { -dy } * sens * zoom[1];
    [dh, dp]
}

/// Drops motion not yet given to the camera (the mouse was let go).
pub fn clear_motion() {
    CAM_DX.store(0, Ordering::Relaxed);
    CAM_DY.store(0, Ordering::Relaxed);
    let sum = (SUM_DX.load(Ordering::Relaxed), SUM_DY.load(Ordering::Relaxed));
    for c in CURSORS.lock().unwrap_or_else(|e| e.into_inner()).iter_mut() {
        c.sum = sum;
        c.pending = [0.0; 2];
        c.owed = 0;
    }
    darner_gpu::dlss::framewarp::discard_mouse();
}

/// Whether the mouse turns the camera directly now: the hook is in, the
/// title asked for the camera lately, and no weapon / radio wheel is open.
/// Otherwise the mouse goes to the right stick.
pub fn camera_live() -> bool {
    if !on() || mouse::right_stick_mouse_active() {
        return false;
    }
    look_live() && !cached_radial_wheel_active()
}

/// The motion (counts) for `block` now: its own share ([`advance`]), or with
/// `DARNER_MOUSE_CAMERA_LATCH=1` the latch below.
fn take_motion(block: usize) -> [f32; 2] {
    if *LATCH {
        let (dx, dy) = take_motion_latched(block);
        return [dx as f32, dy as f32];
    }
    let now = now_us();
    note_look(now);
    // `CAM_DX` / `CAM_DY` are only the latch's; emptied so they do not grow.
    CAM_DX.store(0, Ordering::Relaxed);
    CAM_DY.store(0, Ordering::Relaxed);
    let mut cursors = CURSORS.lock().unwrap_or_else(|e| e.into_inner());
    let sum = (SUM_DX.load(Ordering::Acquire), SUM_DY.load(Ordering::Acquire));
    let frame_us = frame_us();
    let before = cursors.iter().find(|c| c.block == block).map(|c| (c.last_us, c.sum));
    let out = advance(&mut cursors, block, now, darner_gpu::queue::presented(), sum, *SMOOTH_MS, frame_us.filter(|_| *PACE));
    let full = match (before, frame_us, cursors.iter_mut().find(|c| c.block == block)) {
        (Some((last_us, last_sum)), Some(frame), Some(c)) => {
            c.steps.note(now.saturating_sub(last_us), frame, REPORTS.load(Ordering::Relaxed), last_sum != sum)
        }
        _ => None,
    };
    drop(cursors);
    if let Some(full) = full {
        full.log(block);
    }
    out
}

/// The motion since the last hand-out; repeated for the second camera that
/// asks within [`BLEND_US`]. Motion gathered while the camera was not asked
/// for (menus, the map) is dropped, so the view does not jump afterwards.
fn take_motion_latched(block: usize) -> (i32, i32) {
    let now = now_us();
    let live = look_live();
    note_look(now);
    let mut latch = BLEND_LATCH.lock().unwrap_or_else(|e| e.into_inner());
    let (last_block, last_us, last_dx, last_dy) = *latch;
    if block != last_block && last_block != 0 && now.saturating_sub(last_us) < BLEND_US {
        return (last_dx, last_dy);
    }
    let dx = CAM_DX.swap(0, Ordering::AcqRel);
    let dy = CAM_DY.swap(0, Ordering::AcqRel);
    let (dx, dy) = if live { (dx, dy) } else { (0, 0) };
    *latch = (block, now, dx, dy);
    (dx, dy)
}

unsafe extern "C" fn look_entered(regs: *mut Regs) {
    // SAFETY: `callhook`'s saved volatile registers and stack return slot.
    let regs = unsafe { &mut *regs };
    let block = regs.rcx;
    if !ptr_ok(block) {
        return;
    }
    LOOK_CALLS.with(|c| c.borrow_mut().push((regs.ret, block)));
    regs.ret = AFTER.load(Ordering::Relaxed) as u64;
}

unsafe extern "C" fn look_returned(_rax: u64, slot: *mut u64) {
    let Some((ret, block)) = LOOK_CALLS.with(|c| c.borrow_mut().pop()) else {
        crate::hook_return_lost("the mouse look hook (mousehook)");
    };
    // SAFETY: `after_code`'s return-address slot on the stack.
    unsafe { *slot = ret };

    if !mouse::mouse_captured() || !native_mouse_now() {
        clear_motion();
        note_look(now_us());
        return;
    }
    if cached_radial_wheel_active() || mouse::right_stick_mouse_active() {
        clear_motion();
        return;
    }
    let [dx, dy] = take_motion(block as usize);
    if dx == 0.0 && dy == 0.0 {
        consumed(LAST_ZOOM.each_ref().map(|z| f32::from_bits(z.load(Ordering::Relaxed))));
        return;
    }
    let _ = std::panic::catch_unwind(|| {
        let base = BASE.load(Ordering::Relaxed);
        let sens = *CAMERA_SENS * mouse::camera_look_sensitivity();
        let invert_y = mouse::look_invert_y();
        // SAFETY: `block` is the live `LookInputBlock` whose callee just
        // filled `+0x00..+0x38`; `base + ENGINE_TIME_MS` lies inside mapped `.data`.
        unsafe {
            let zoom_x = (block as *const u8).add(0x30).cast::<f32>().read_unaligned();
            let zoom_y = (block as *const u8).add(0x34).cast::<f32>().read_unaligned();
            let sx = if zoom_x.is_finite() && (0.02..=2.0).contains(&zoom_x) { zoom_x } else { 1.0 };
            let sy = if zoom_y.is_finite() && (0.02..=2.0).contains(&zoom_y) { zoom_y } else { 1.0 };
            LAST_ZOOM[0].store(sx.to_bits(), Ordering::Relaxed);
            LAST_ZOOM[1].store(sy.to_bits(), Ordering::Relaxed);
            consumed([sx, sy]);
            let [dh, dp] = look_turn(dx, dy, sens, [sx, sy], invert_y);
            let heading_ptr = (block as *mut u8).cast::<f32>();
            let pitch_ptr = (block as *mut u8).add(0x04).cast::<f32>();
            let cur_h = heading_ptr.read_unaligned();
            let cur_p = pitch_ptr.read_unaligned();
            heading_ptr.write_unaligned(if cur_h.is_finite() { cur_h + dh } else { dh });
            pitch_ptr.write_unaligned(if cur_p.is_finite() { cur_p + dp } else { dp });
            // The block's "looked lately" fields, as a stick that moved.
            let now_ms = ((base + ENGINE_TIME_MS) as *const u32).read_unaligned();
            (block as *mut u8).add(0x8c).cast::<f32>().write_unaligned(1.0);
            (block as *mut u8).add(0x90).cast::<u32>().write_unaligned(now_ms);
            (block as *mut u8).add(0x94).write(1);
        }
    });
}

/// Whether the HUD component `hash` is shown, from the HUD manager's sorted
/// table (`count` entries at `entries`).
unsafe fn hud_comp_visible(base: usize, entries: u64, count: usize, hash: u32) -> bool {
    let (mut lo, mut hi) = (0usize, count);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let entry = entries + (mid * 16) as u64;
        // SAFETY: the caller checked `entries` points at a table of `count` entries.
        let entry_hash = unsafe { (entry as *const u32).read_unaligned() };
        match entry_hash.cmp(&hash) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                // SAFETY: the entry lies in the caller's checked table.
                return unsafe { hud_entry_visible(base, entry) };
            }
        }
    }
    false
}

/// Whether the HUD table entry at `entry` (hash, then component pointer) is shown.
///
/// # Safety
/// `entry` lies in a table [`hud_table`] returned.
unsafe fn hud_entry_visible(base: usize, entry: u64) -> bool {
    // SAFETY: each pointer is checked before it is read through.
    unsafe {
        let comp = ((entry + 8) as *const u64).read_unaligned();
        if !ptr_ok(comp) {
            return false;
        }
        let vtbl = (comp as *const u64).read_unaligned();
        if !ptr_ok(vtbl)
            || ((vtbl + 0x28) as *const u64).read_unaligned() != (base + HUD_STD_STATE_VFN) as u64
        {
            return false;
        }
        if ((comp + 0x3a) as *const u8).read() != 2 || ((comp + 0x38) as *const u16).read_unaligned() != 0 {
            return false;
        }
        let vis = ((comp + 0x34) as *const u32).read_unaligned();
        (vis & 2) != 0 || (vis & 1) == 0
    }
}

/// Log the HUD components that appear or go (their name hashes), to find the ones a
/// screen Darner doesn't know yet shows (the phone camera, a shop). On for the first
/// [`HUD_LOG_LINES`] changes of a run, so a player's log carries it without a setting;
/// `DARNER_LOG_HUD=0` turns it off, `1` lifts the cap.
static LOG_HUD: LazyLock<Option<u32>> = LazyLock::new(|| match std::env::var("DARNER_LOG_HUD").ok().as_deref().map(str::trim) {
    Some("0") => None,
    Some("1") => Some(u32::MAX),
    _ => Some(HUD_LOG_LINES),
});
const HUD_LOG_LINES: u32 = 300;
static HUD_LOGGED: AtomicU32 = AtomicU32::new(0);

/// The hashes in `now` and not in `before`, and in `before` and not in `now` (both sorted).
fn hud_changes(before: &[u32], now: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let shown = now.iter().filter(|h| before.binary_search(h).is_err()).copied().collect();
    let gone = before.iter().filter(|h| now.binary_search(h).is_err()).copied().collect();
    (shown, gone)
}

fn log_hud_changes(base: usize, entries: u64, count: usize) {
    static LAST: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    let mut now = Vec::new();
    for i in 0..count {
        let entry = entries + (i * 16) as u64;
        // SAFETY: `entry` lies in the table `hud_table` returned.
        if unsafe { hud_entry_visible(base, entry) } {
            // SAFETY: as above.
            now.push(unsafe { (entry as *const u32).read_unaligned() });
        }
    }
    now.sort_unstable();
    let Ok(mut last) = LAST.lock() else { return };
    if *last == now {
        return;
    }
    let (shown, gone) = hud_changes(&last, &now);
    let hex = |v: &[u32]| v.iter().map(|h| format!("{h:#010x}")).collect::<Vec<_>>().join(" ");
    HUD_LOGGED.fetch_add(1, Ordering::Relaxed);
    tracing::info!(shown = %hex(&shown), gone = %hex(&gone), visible = now.len(), "HUD components changed (DARNER_LOG_HUD)");
    *last = now;
}

#[test]
fn hud_changes_lists_what_came_and_went() {
    assert_eq!(hud_changes(&[1, 2, 5], &[2, 3, 5, 9]), (vec![3, 9], vec![1]));
    assert_eq!(hud_changes(&[], &[]), (vec![], vec![]));
}

/// The HUD table, when it is there: `(entries, count)`.
unsafe fn hud_table(base: usize) -> Option<(u64, usize)> {
    // SAFETY: `base + UI_HUD_MGR` lies in the known build's `.data`; the
    // manager is checked before it is read through.
    unsafe {
        let mgr = ((base + UI_HUD_MGR) as *const u64).read_unaligned();
        if !ptr_ok(mgr) {
            return None;
        }
        let entries = ((mgr + 0x20) as *const u64).read_unaligned();
        let count = ((mgr + 0x28) as *const u16).read_unaligned() as usize;
        ((1..=4096).contains(&count) && ptr_ok(entries)).then_some((entries, count))
    }
}

/// Whether the title shows its weapon / equipment / radio wheel
/// (`hud_quick_select`), and no pause or shop menu.
pub fn is_radial_wheel_active() -> bool {
    let base = IMAGE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    // SAFETY: `IMAGE` is set only for the known build; the RVAs lie in its `.data`.
    unsafe {
        if *((base + UI_FRONTEND_ACTIVE) as *const u8) != 0
            || *((base + USER_PAUSE) as *const u8) != 0
            || *((base + MENU_PAUSE) as *const u8) != 0
            || *((base + SYS_PAUSE) as *const u8) != 0
            || ((base + LOCAL_PLAYER) as *const u64).read_unaligned() == 0
        {
            return false;
        }
        if let Some((entries, count)) = hud_table(base) {
            if hud_comp_visible(base, entries, count, HUD_PAUSE_MENU)
                || hud_comp_visible(base, entries, count, HUD_SHOP_MENU)
            {
                return false;
            }
            return hud_comp_visible(base, entries, count, HUD_QUICK_SELECT);
        }
    }
    false
}

/// Whether the idle power saver may slow the title down: the settings menu is
/// open, the map shows, or the title is in the world (`LOCAL_PLAYER != 0`) and
/// on a pause menu. Never during the start, the shader preload or the first
/// load, before a local player exists (Darner's `is_pause_menu_open`).
pub fn is_pause_menu_open() -> bool {
    if crate::settings::menu_open() || crate::mapmouse::is_map_active() {
        return true;
    }
    let base = READ_BASE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    // SAFETY: `READ_BASE` is set only for the known build; the RVAs lie in its `.data`.
    unsafe {
        if ((base + LOCAL_PLAYER) as *const u64).read_unaligned() == 0 {
            return false;
        }
        if *((base + USER_PAUSE) as *const u8) != 0
            || *((base + MENU_PAUSE) as *const u8) != 0
            || *((base + SYS_PAUSE) as *const u8) != 0
        {
            return true;
        }
        if let Some((entries, count)) = hud_table(base) {
            return hud_comp_visible(base, entries, count, HUD_PAUSE_MENU);
        }
    }
    false
}

/// Whether the title shows its own full-screen pause menu or world map (not
/// Darner's settings menu): a wide output then puts black bars beside the
/// menu's 16:9 picture ([`darner_gpu::planes::set_pause_probe`]).
pub fn is_title_pause_screen() -> bool {
    if crate::mapmouse::is_map_active() {
        return true;
    }
    let base = READ_BASE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    // SAFETY: `READ_BASE` is set only for the known build; the RVAs lie in its `.data`.
    unsafe {
        if ((base + LOCAL_PLAYER) as *const u64).read_unaligned() == 0 {
            return false;
        }
        if let Some((entries, count)) = hud_table(base) {
            return hud_comp_visible(base, entries, count, HUD_PAUSE_MENU);
        }
    }
    false
}

/// How far the title's cutscene bars are in: 0 none, 1 whole.
const LETTERBOX_BLEND: usize = 0x98c_16cc;

/// How far the title's cutscene bars are in, for a wide output
/// ([`darner_gpu::planes::set_letterbox_probe`]).
fn cutscene_bars() -> f32 {
    let base = READ_BASE.load(Ordering::Acquire);
    if base == 0 || BARS_HIDDEN.load(Ordering::Relaxed) {
        return 0.0;
    }
    // SAFETY: `READ_BASE` is set only for the known build; the RVA lies in its `.data`.
    let v = unsafe { ((base + LETTERBOX_BLEND) as *const f32).read_unaligned() };
    v
}

/// In the title's update of its cutscene bars (title+0x191_4670): `seta al`, `vucomiss xmm1,
/// xmm9` (how far they are in, against 0), `seta cl`, `or al, bl`, `and al, cl`, `mov ecx, esi`;
/// `al` then goes into the "bars are drawn" flag (title+0x98c_16d5). The flag's copy for the
/// frame decides two things only: whether the bars are drawn, and whether the passes leave out
/// the scene under them. Scripts, the HUD and the camera read how far the bars are in, which
/// stays as it is.
const BARS_SHOWN: usize = 0x191_488c;
const BARS_SHOWN_CODE: [u8; 17] = [0x0f, 0x97, 0xc0, 0xc4, 0xc1, 0x78, 0x2e, 0xc9, 0x0f, 0x97, 0xc1, 0x08, 0xd8, 0x20, 0xc8, 0x89, 0xf1];
/// The byte of it that makes `seta cl` (0x97) `setl cl` (0x9c), which is never true after a
/// `vucomiss`: the bars count as not shown. One byte, so it can change while the title runs.
const BARS_SHOWN_AT: usize = 9;
const BARS_BY_THE_TITLE: u8 = 0x97;
const BARS_NEVER: u8 = 0x9c;

/// The code is the known one, as the title has it: the byte may be changed.
static BARS_KNOWN: AtomicBool = AtomicBool::new(false);
static BARS_HIDDEN: AtomicBool = AtomicBool::new(false);
// The byte changed is the condition of the second `seta`.
const _: () = assert!(BARS_SHOWN_CODE[BARS_SHOWN_AT] == BARS_BY_THE_TITLE && BARS_SHOWN_CODE[BARS_SHOWN_AT - 1] == 0x0f);

/// `DARNER_CUTSCENE_BARS=0` (F1 > Display and info > Black bars in cutscenes): the title's bars
/// above and below its cutscenes are not drawn and the scene shows there. At the title's next
/// script update after a change.
pub(crate) fn cutscene_bars_tick() {
    static SHOWN: darner_core::live::Live<bool> = darner_core::live::Live::new(|| std::env::var("DARNER_CUTSCENE_BARS").map_or(true, |v| v.trim() != "0"));
    if !BARS_KNOWN.load(Ordering::Acquire) {
        return;
    }
    let hide = !SHOWN.get();
    if BARS_HIDDEN.swap(hide, Ordering::Relaxed) == hide {
        return;
    }
    let at = READ_BASE.load(Ordering::Acquire) + BARS_SHOWN + BARS_SHOWN_AT;
    let byte = if hide { BARS_NEVER } else { BARS_BY_THE_TITLE };
    // SAFETY: one byte of the known build's code (`BARS_KNOWN`), either value a whole
    // instruction; the call makes the page writable for the write and flushes the code.
    let done = unsafe {
        use windows_sys::Win32::System::{Diagnostics::Debug::WriteProcessMemory, Threading::GetCurrentProcess};
        WriteProcessMemory(GetCurrentProcess(), at as *const _, (&raw const byte).cast(), 1, std::ptr::null_mut()) != 0
    };
    if done {
        tracing::info!(hide, "the title's bars in cutscenes (DARNER_CUTSCENE_BARS)");
    } else {
        BARS_KNOWN.store(false, Ordering::Release);
        BARS_HIDDEN.store(false, Ordering::Relaxed);
        tracing::warn!("the title's cutscene bars stay as they are: their code could not be changed");
    }
}

/// Whether a menu, the world map, the pause screen or a dialog is up, or the
/// settings menu is open, so keys that push a stick move a selection, not the
/// player (Darner's MAP KEY SPEED, `crate::modules::gameinput::keymenu`).
/// False on an unknown build, which has no such flags to read.
pub fn is_menu_or_paused() -> bool {
    if crate::settings::is_open() || crate::mapmouse::is_map_active() {
        return true;
    }
    let base = IMAGE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    // SAFETY: `IMAGE` is set only for the known build (its look function's
    // prologue matched); the RVAs lie in its mapped `.data`, and each pointer
    // is checked before it is read through.
    unsafe {
        if *((base + UI_FRONTEND_ACTIVE) as *const u8) != 0
            || *((base + USER_PAUSE) as *const u8) != 0
            || *((base + MENU_PAUSE) as *const u8) != 0
            || *((base + SYS_PAUSE) as *const u8) != 0
            || ((base + LOCAL_PLAYER) as *const u64).read_unaligned() == 0
        {
            return true;
        }
        if let Some((entries, count)) = hud_table(base) {
            if hud_comp_visible(base, entries, count, HUD_PAUSE_MENU)
                || hud_comp_visible(base, entries, count, HUD_SHOP_MENU)
            {
                return true;
            }
            // The weapon wheel is play, not a menu.
            if hud_comp_visible(base, entries, count, HUD_QUICK_SELECT) {
                return false;
            }
        }
        if ((base + EXTRA_PAUSE) as *const u32).read_unaligned() != 0 {
            return true;
        }
        let modal = ((base + UI_MODAL_MGR) as *const u64).read_unaligned();
        ptr_ok(modal) && ((modal + 0x14) as *const u32).read_unaligned() != 0
    }
}

const HUD_CELLPHONE: u32 = 0xc44a_10d7; // joaat("cellphone")
const HUD_PHONE: u32 = 0x515f_8e76; // joaat("phone")
/// The phone's camera app: shown while it is open, when `cellphone` goes (a tester's
/// `DARNER_LOG_HUD` log, three openings, #1159). Its name is not known.
const HUD_PHONE_CAMERA: u32 = 0x85f4_84de;

/// Whether the phone is up: the HUD's "cellphone" or "phone" component
/// shows (both names are in build 1.0.2.1's HUD table; which one the phone
/// uses is logged once each time it changes, for checking). False on an
/// unknown build.
pub fn is_phone_open() -> bool {
    static LAST: AtomicUsize = AtomicUsize::new(0);
    let base = IMAGE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    // SAFETY: as `is_menu_or_paused`: the known build's `.data`, pointers checked.
    let (cell, phone) = unsafe {
        match hud_table(base) {
            Some((entries, count)) => (
                {
                    if LOG_HUD.is_some_and(|cap| HUD_LOGGED.load(Ordering::Relaxed) < cap) {
                        log_hud_changes(base, entries, count);
                    }
                    hud_comp_visible(base, entries, count, HUD_CELLPHONE)
                },
                hud_comp_visible(base, entries, count, HUD_PHONE)
                    || hud_comp_visible(base, entries, count, HUD_PHONE_CAMERA),
            ),
            None => (false, false),
        }
    };
    let now = usize::from(cell) | usize::from(phone) << 1;
    if LAST.swap(now, Ordering::Relaxed) != now {
        tracing::info!(cellphone = cell, phone, "phone HUD components shown");
    }
    cell || phone
}

/// Whether the phone's camera app is up (its HUD component, `HUD_PHONE_CAMERA`): counted as the
/// phone ([`is_phone_open`]), but its shutter is the pad's RT, not the phone's select (A).
pub fn is_phone_camera_open() -> bool {
    let base = IMAGE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    // SAFETY: as `is_phone_open`.
    unsafe { hud_table(base).is_some_and(|(entries, count)| hud_comp_visible(base, entries, count, HUD_PHONE_CAMERA)) }
}

/// Places the look hook when `DARNER_MOUSE_CAMERA=direct` and the image is
/// build 1.0.2.1 (its hook's prologue matches).
///
/// # Safety
/// `base` is the mapped title image and no title thread runs yet.
pub unsafe fn install(base: usize) {
    let found = bytes(base, LOOK_PULL, LOOK_PULL_PROLOGUE.len());
    if found == LOOK_PULL_PROLOGUE {
        // The known build: its pause flags tell the idle power saver when the
        // title sits on a pause menu.
        READ_BASE.store(base, Ordering::Release);
        darner_gpu::pauseidle::set_probe(is_pause_menu_open);
        darner_gpu::planes::set_pause_probe(is_title_pause_screen);
        darner_gpu::planes::set_letterbox_probe(cutscene_bars);
        BARS_KNOWN.store(bytes(base, BARS_SHOWN, BARS_SHOWN_CODE.len()) == BARS_SHOWN_CODE, Ordering::Release);
        cutscene_bars_tick();
        // The known build: its pause and menu flags can be read
        // ([`is_menu_or_paused`]), hook or no hook.
        IMAGE.store(base, Ordering::Release);
        // SAFETY: the title build matched and its threads have not started.
        unsafe { menumouse::install(base) };
        // No stick acceleration for mouse: the stick path, so whatever DIRECT MOUSE AIM says.
        // SAFETY: as above; it checks its own bytes.
        unsafe { linearlook::install(base, image_size(base)) };
    }
    if !*CAMERA_ALLOWED {
        return;
    }
    if found != LOOK_PULL_PROLOGUE {
        tracing::warn!(
            ?found,
            "mouse camera: the title's look function differs (another build?): the mouse stays on the right stick"
        );
        return;
    }
    let stub = match callhook::after_stub(look_returned) {
        Ok(stub) => stub,
        Err(e) => {
            tracing::warn!(error = %e, "mouse camera: no direct camera (after_stub failed)");
            return;
        }
    };
    AFTER.store(stub, Ordering::Relaxed);
    BASE.store(base, Ordering::Release);
    darner_gpu::dlss::framewarp::set_look_source(looks);
    // SAFETY: the caller's promise; `hook_entry` checks the 8-byte prologue again.
    match unsafe { callhook::hook_entry(base + LOOK_PULL, &LOOK_PULL_PROLOGUE, look_entered) } {
        Ok(()) => tracing::info!(
            at = format_args!("{:#x}", PREFERRED + LOOK_PULL),
            radians_per_count = *CAMERA_SENS,
            "mouse camera: direct 1:1 camera hook installed (DARNER_MOUSE_CAMERA=direct)"
        ),
        Err(e) => {
            BASE.store(0, Ordering::Release);
            tracing::warn!(error = %e, "mouse camera: hook not placed; the mouse stays on the right stick");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Cursor, LIVE_US, MAX_CURSORS, PACE_HOLD_US, SLOW_US, STEPS_US, Steps, count_scale, look_turn, native_mouse_wanted, parse_direct_camera, parse_smooth_ms};

    /// [`super::advance`] without the pacing.
    fn advance(c: &mut Vec<Cursor>, block: usize, now: u64, frame: u64, sum: (i64, i64), smooth_ms: f32) -> [f32; 2] {
        super::advance(c, block, now, frame, sum, smooth_ms, None)
    }

    #[test]
    fn paced_motion_is_even_at_uneven_calls_and_none_is_lost() {
        // One count each 100 µs, frames of 20 ms, asked for 24 and 16 ms apart in turn.
        let mut c = Vec::new();
        let mut now = 0;
        super::advance(&mut c, 1, now, 0, (0, 0), 0.0, Some(20_000));
        let (mut total, mut steps) = (0.0, Vec::new());
        for i in 0..20u64 {
            now += if i % 2 == 0 { 24_000 } else { 16_000 };
            let out = super::advance(&mut c, 1, now, i, ((now / 100) as i64, 0), 0.0, Some(20_000))[0];
            total += out;
            steps.push(out);
        }
        assert!(steps.iter().all(|s| (s - 200.0).abs() < 0.1), "{steps:?}");
        // The mouse stops: the little held back still comes.
        now += 20_000;
        let sum = ((now - 20_000) / 100) as i64;
        total += super::advance(&mut c, 1, now, 21, (sum, 0), 0.0, Some(20_000))[0];
        assert!((total - sum as f32).abs() < 0.1, "{total}");
        // A frame time far too short: no more than PACE_HOLD_US stays behind.
        let (_, owed) = super::paced(50_000, 1_000);
        assert_eq!(owed, PACE_HOLD_US);
    }

    #[test]
    fn a_minute_of_look_steps_is_counted_while_the_mouse_moves() {
        let mut s = Steps::default();
        assert_eq!(s.note(20_000, 20_000, 0, true), None, "the first call has none before it");
        assert_eq!(s.note(24_000, 20_000, 20, false), None);
        assert_eq!(s.calls, 0, "the mouse stood still");
        let mut full = None;
        let mut n = 0;
        while full.is_none() {
            n += 1;
            full = s.note(if n % 2 == 0 { 24_000 } else { 16_000 }, 20_000, 20 + n * 20, true);
        }
        let full = full.unwrap();
        assert!(full.wall >= STEPS_US);
        assert_eq!(full.empty, 1, "the still call between two with motion");
        assert_eq!((full.calls, full.reports), (n, n * 20));
        assert_eq!((full.wall_change, full.frame_change), (n * 8_000, 0));
        assert_eq!(s.calls, 0, "counted from the start again");
    }

    #[test]
    fn each_look_block_gets_all_motion_since_its_own_last_call() {
        let mut c = Vec::new();
        // New blocks start at the running sums: nothing yet.
        assert_eq!(advance(&mut c, 0xA, 1_000, 0, (0, 0), 0.0), [0.0, 0.0]);
        assert_eq!(advance(&mut c, 0xB, 1_100, 0, (0, 0), 0.0), [0.0, 0.0]);
        // Block A asks; block B asks 5 ms later (past the old 1.5 ms latch) with more counts
        // in: each gets what came since its own last call, nothing lost, nothing twice.
        assert_eq!(advance(&mut c, 0xA, 17_000, 0, (30, -6), 0.0), [30.0, -6.0]);
        assert_eq!(advance(&mut c, 0xB, 22_000, 0, (34, -6), 0.0), [34.0, -6.0]);
        assert_eq!(advance(&mut c, 0xA, 33_000, 0, (40, -6), 0.0), [10.0, 0.0]);
        assert_eq!(advance(&mut c, 0xB, 38_000, 0, (40, -6), 0.0), [6.0, 0.0]);
        // A block not asked for in LIVE_US drops what came meanwhile (menus, the map).
        assert_eq!(advance(&mut c, 0xA, 38_000 + LIVE_US, 9, (500, 0), 0.0), [0.0, 0.0]);
        assert_eq!(advance(&mut c, 0xA, 54_000 + LIVE_US, 10, (505, 0), 0.0), [5.0, 0.0]);
    }

    #[test]
    fn a_slow_frame_keeps_the_motion_a_menu_drops_it() {
        let mut c = Vec::new();
        advance(&mut c, 0xA, 0, 5, (0, 0), 0.0);
        // One frame of 250 ms: all of its motion turns the camera.
        assert_eq!(advance(&mut c, 0xA, 250_000, 6, (80, 4), 0.0), [80.0, 4.0]);
        // The same time in a menu, whose frames go on: dropped.
        assert_eq!(advance(&mut c, 0xA, 500_000, 21, (900, 0), 0.0), [0.0, 0.0]);
        // Frames that stand for a second (loading): dropped.
        assert_eq!(advance(&mut c, 0xA, 500_000 + SLOW_US, 22, (950, 0), 0.0), [0.0, 0.0]);
        assert_eq!(advance(&mut c, 0xA, 520_000 + SLOW_US, 23, (953, 0), 0.0), [3.0, 0.0]);
    }

    #[test]
    fn smoothing_spreads_motion_without_losing_it() {
        let mut c = Vec::new();
        advance(&mut c, 1, 0, 0, (0, 0), 8.0);
        // 16 counts in one report, then none: handed out over the next calls.
        let first = advance(&mut c, 1, 7_000, 0, (16, 0), 8.0)[0];
        assert!(first > 0.0 && first < 16.0, "{first}");
        let mut total = first;
        for i in 2..40 {
            total += advance(&mut c, 1, 7_000 * i, 0, (16, 0), 8.0)[0];
        }
        assert!((total - 16.0).abs() < 0.02, "{total}");
        // Off: all at once.
        let mut c = Vec::new();
        advance(&mut c, 1, 0, 0, (0, 0), 0.0);
        assert_eq!(advance(&mut c, 1, 7_000, 0, (16, 0), 0.0), [16.0, 0.0]);
    }

    #[test]
    fn at_most_max_cursors_blocks_are_followed() {
        let mut c = Vec::new();
        for b in 0..(MAX_CURSORS + 3) {
            advance(&mut c, b + 1, b as u64 * 10, 0, (0, 0), 0.0);
        }
        assert_eq!(c.len(), MAX_CURSORS);
        assert!(c.iter().all(|k| k.block > 3), "the oldest went first");
    }

    #[test]
    fn smoothing_time_is_off_by_default_and_kept_in_range() {
        assert_eq!(parse_smooth_ms(None), 0.0);
        assert_eq!(parse_smooth_ms(Some("x")), 0.0);
        assert_eq!(parse_smooth_ms(Some(" 8 ")), 8.0);
        assert_eq!(parse_smooth_ms(Some("-3")), 0.0);
        assert_eq!(parse_smooth_ms(Some("500")), 50.0);
    }

    #[test]
    fn frame_warp_count_scale_matches_the_camera_hook() {
        // Right turns clockwise (heading down), up raises the pitch; zoom scales each axis.
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-7 && (a[1] - b[1]).abs() < 1e-7;
        assert!(near(look_turn(10.0, -4.0, 0.001, [1.0, 0.5], false), [-0.01, 0.002]));
        assert!(near(look_turn(0.0, -4.0, 0.001, [1.0, 1.0], true), [0.0, -0.004]));
        // Frame Warp's scale: a count right turns right, a count down (+y) lowers the view
        // unless inverted.
        assert!(near(count_scale(0.001, [1.0, 0.5], false), [0.001, -0.0005]));
        assert!(near(count_scale(0.001, [0.5, 1.0], true), [0.0005, 0.001]));
    }

    #[test]
    fn direct_mouse_aim_is_on_unless_0() {
        assert!(native_mouse_wanted(None));
        assert!(native_mouse_wanted(Some("")));
        assert!(native_mouse_wanted(Some("1")));
        assert!(!native_mouse_wanted(Some("0")));
        assert!(!native_mouse_wanted(Some(" 0 ")));
    }

    #[test]
    fn direct_camera_defaults_on_with_stick_opt_out() {
        assert!(parse_direct_camera(None));
        assert!(parse_direct_camera(Some("")));
        assert!(parse_direct_camera(Some("direct")));
        assert!(parse_direct_camera(Some("1")));
        assert!(parse_direct_camera(Some("native")));
        assert!(!parse_direct_camera(Some("stick")));
        assert!(!parse_direct_camera(Some("emulated")));
        assert!(!parse_direct_camera(Some("0")));
        assert!(!parse_direct_camera(Some("off")));
        assert!(!parse_direct_camera(Some("false")));
        assert!(!parse_direct_camera(Some(" OFF ")));
    }
}
