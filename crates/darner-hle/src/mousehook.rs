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
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use darner_loader::callhook::{self, Regs};

use crate::modules::gameinput::mouse;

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
/// `(block, when, dx, dy)` of the last hand-out, for the second camera.
static BLEND_LATCH: Mutex<(usize, u64, i32, i32)> = Mutex::new((0, 0, 0, 0));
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
/// unless opted out via `DARNER_MOUSE_CAMERA=stick|0|off|false|emulated`.
///
/// F1 > Controls > DIRECT MOUSE AIM is this switch too: `DARNER_NATIVE_MOUSE=0`
/// (Darner's name for it) keeps the mouse on the right stick whatever
/// `DARNER_MOUSE_CAMERA` says.
static WANTED: LazyLock<bool> = LazyLock::new(|| {
    native_mouse_wanted(std::env::var("DARNER_NATIVE_MOUSE").ok().as_deref())
        && parse_direct_camera(std::env::var("DARNER_MOUSE_CAMERA").ok().as_deref())
});

/// `DARNER_NATIVE_MOUSE`: on unless `0` (Darner's DIRECT MOUSE AIM, on by default).
fn native_mouse_wanted(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}
/// Radians per count at `sensitivity = 1.0` (`DARNER_MOUSE_CAMERA_SENS`).
static CAMERA_SENS: LazyLock<f32> = LazyLock::new(|| {
    std::env::var("DARNER_MOUSE_CAMERA_SENS")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && (0.00005..=0.05).contains(v))
        .unwrap_or(DEFAULT_CAMERA_SENS)
});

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

/// Whether the direct 1:1 mouse camera hook is installed (`DARNER_MOUSE_CAMERA=direct`).
pub fn active() -> bool {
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
    if BASE.load(Ordering::Relaxed) != 0 {
        CAM_DX.fetch_add(dx, Ordering::Relaxed);
        CAM_DY.fetch_add(dy, Ordering::Relaxed);
    }
}

/// The title's zoom scales of the look block last handed motion (`[block + 0x30]`,
/// `[block + 0x34]`, as f32 bits; 1.0 before the first), for [`pending_look`].
static LAST_ZOOM: [AtomicU32; 2] = [AtomicU32::new(0x3F80_0000), AtomicU32::new(0x3F80_0000)];

/// The turn the motion not yet handed to the title will make, as (heading, pitch) radians,
/// as [`look_returned`] reckons it; `None` while the mouse does not turn the camera directly.
/// Frame Warp (`darner_gpu::dlss::framewarp`) warps the picture by it just before it is shown.
fn pending_look() -> Option<[f32; 2]> {
    let by_mouse = (camera_live() && mouse::mouse_captured()).then(|| {
        let (dx, dy) = (CAM_DX.load(Ordering::Relaxed), CAM_DY.load(Ordering::Relaxed));
        let zoom = LAST_ZOOM.each_ref().map(|z| f32::from_bits(z.load(Ordering::Relaxed)));
        look_turn(dx, dy, *CAMERA_SENS * mouse::camera_look_sensitivity(), zoom, mouse::look_invert_y())
    });
    let by_pad = pad_pending();
    match (by_mouse, by_pad) {
        (None, None) => None,
        (a, b) => {
            let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
            Some([a[0] + b[0], a[1] + b[1]])
        }
    }
}

/// The right stick as the pads' poll last read it (`gameinput`, every 8 ms), f32 bits.
static STICK_NOW: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// The first pad's right stick, from the pads' poll.
pub(crate) fn note_right_stick(x: f32, y: f32) {
    STICK_NOW[0].store(x.to_bits(), Ordering::Relaxed);
    STICK_NOW[1].store(y.to_bits(), Ordering::Relaxed);
}

/// The turn the title itself made at its last look (the pad's stick): for Frame Warp with a
/// pad, which has no counts to hand out.
#[derive(Clone, Copy, Default)]
struct TitleTurn {
    block: usize,
    at_us: u64,
    /// The time between the last two looks of this block, 0 before the second.
    interval_us: u64,
    /// (heading, pitch) radians a second over that time.
    rate: [f32; 2],
    /// The right stick as the poll had it at that look.
    stick: [f32; 2],
}

static TITLE_TURN: Mutex<TitleTurn> = Mutex::new(TitleTurn { block: 0, at_us: 0, interval_us: 0, rate: [0.0; 2], stick: [0.0; 2] });

/// A look older than this is no look (menus, the map): no turn to carry on.
const TITLE_TURN_FRESH_US: u64 = 250_000;

/// The title filled `block`'s (heading, pitch) deltas for this tick, before any mouse motion
/// is added: kept as a turn rate, with the stick as it stood.
fn note_title_turn(block: usize, delta: [f32; 2]) {
    let now = now_us();
    let mut turn = TITLE_TURN.lock().unwrap_or_else(|e| e.into_inner());
    // The second camera that asks within the blend time repeats the first.
    if block != turn.block && turn.block != 0 && now.saturating_sub(turn.at_us) < BLEND_US {
        return;
    }
    let interval_us = if turn.at_us != 0 { now.saturating_sub(turn.at_us) } else { 0 };
    let fresh = interval_us != 0 && interval_us < TITLE_TURN_FRESH_US && delta.iter().all(|v| v.is_finite());
    let rate = if fresh { delta.map(|d| d / (interval_us as f32 / 1e6)) } else { [0.0; 2] };
    let stick = STICK_NOW.each_ref().map(|s| f32::from_bits(s.load(Ordering::Relaxed)));
    *turn = TitleTurn { block, at_us: now, interval_us: if fresh { interval_us } else { 0 }, rate, stick };
}

/// The turn a held stick makes between the title's last look and now, as (heading, pitch)
/// radians; `None` while the title does not look (menus) or a wheel is open.
fn pad_pending() -> Option<[f32; 2]> {
    if BASE.load(Ordering::Relaxed) == 0 || cached_radial_wheel_active() {
        return None;
    }
    let turn = *TITLE_TURN.lock().unwrap_or_else(|e| e.into_inner());
    let age = now_us().saturating_sub(turn.at_us);
    if turn.at_us == 0 || turn.interval_us == 0 || age >= TITLE_TURN_FRESH_US {
        return None;
    }
    let now = STICK_NOW.each_ref().map(|s| f32::from_bits(s.load(Ordering::Relaxed)));
    Some(pad_turn(turn.rate, age.min(turn.interval_us) as f32 / 1e6, turn.stick, now))
}

/// The turn at `rate` radians a second over `seconds`, each axis by how far its stick stands
/// now against where it stood at the look (`then`): a stick let go turns no further, one
/// pushed further turns more (at most half again).
fn pad_turn(rate: [f32; 2], seconds: f32, then: [f32; 2], now: [f32; 2]) -> [f32; 2] {
    std::array::from_fn(|i| {
        let share = if then[i].abs() < 0.05 { 1.0 } else { (now[i] / then[i]).clamp(0.0, 1.5) };
        rate[i] * seconds * share
    })
}

/// The (heading, pitch) radians `dx`, `dy` counts turn the camera at `sens` radians a count
/// and the title's `zoom` scales. Z up, right handed: the mouse right (+dx) turns clockwise
/// (-heading), the mouse up (-dy) raises the pitch.
fn look_turn(dx: i32, dy: i32, sens: f32, zoom: [f32; 2], invert_y: bool) -> [f32; 2] {
    let dh = -(dx as f32) * sens * zoom[0];
    let dp = if invert_y { dy as f32 } else { -(dy as f32) } * sens * zoom[1];
    [dh, dp]
}

/// Drops motion not yet given to the camera (the mouse was let go).
pub fn clear_motion() {
    CAM_DX.store(0, Ordering::Relaxed);
    CAM_DY.store(0, Ordering::Relaxed);
}

/// Whether the mouse turns the camera directly now: the hook is in, the
/// title asked for the camera lately, and no weapon / radio wheel is open.
/// Otherwise the mouse goes to the right stick.
pub fn camera_live() -> bool {
    if BASE.load(Ordering::Relaxed) == 0 || mouse::right_stick_mouse_active() {
        return false;
    }
    let last = LAST_LOOK_US.load(Ordering::Relaxed);
    last != 0 && now_us().saturating_sub(last) < LIVE_US && !cached_radial_wheel_active()
}

/// The motion since the last hand-out; repeated for the second camera that
/// asks within [`BLEND_US`]. Motion gathered while the camera was not asked
/// for (menus, the map) is dropped, so the view does not jump afterwards.
fn take_motion(block: usize) -> (i32, i32) {
    let now = now_us();
    let last = LAST_LOOK_US.swap(now, Ordering::Relaxed);
    let mut latch = BLEND_LATCH.lock().unwrap_or_else(|e| e.into_inner());
    let (last_block, last_us, last_dx, last_dy) = *latch;
    if block != last_block && last_block != 0 && now.saturating_sub(last_us) < BLEND_US {
        return (last_dx, last_dy);
    }
    let dx = CAM_DX.swap(0, Ordering::AcqRel);
    let dy = CAM_DY.swap(0, Ordering::AcqRel);
    let (dx, dy) = if last == 0 || now.saturating_sub(last) >= LIVE_US { (0, 0) } else { (dx, dy) };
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

    if ptr_ok(block) {
        // SAFETY: the live `LookInputBlock` the callee just filled (`+0x00`, `+0x04`).
        let delta = unsafe { [(block as *const f32).read_unaligned(), (block as *const u8).add(4).cast::<f32>().read_unaligned()] };
        note_title_turn(block as usize, delta);
    }
    if !mouse::mouse_captured() {
        clear_motion();
        LAST_LOOK_US.store(now_us(), Ordering::Relaxed);
        return;
    }
    if cached_radial_wheel_active() || mouse::right_stick_mouse_active() {
        clear_motion();
        return;
    }
    let (dx, dy) = take_motion(block as usize);
    if dx == 0 && dy == 0 {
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
                // SAFETY: each pointer is checked before it is read through.
                unsafe {
                    let comp = ((entry + 8) as *const u64).read_unaligned();
                    if !ptr_ok(comp) {
                        return false;
                    }
                    let vtbl = (comp as *const u64).read_unaligned();
                    if !ptr_ok(vtbl)
                        || ((vtbl + 0x28) as *const u64).read_unaligned()
                            != (base + HUD_STD_STATE_VFN) as u64
                    {
                        return false;
                    }
                    if ((comp + 0x3a) as *const u8).read() != 2
                        || ((comp + 0x38) as *const u16).read_unaligned() != 0
                    {
                        return false;
                    }
                    let vis = ((comp + 0x34) as *const u32).read_unaligned();
                    return (vis & 2) != 0 || (vis & 1) == 0;
                }
            }
        }
    }
    false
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
        // The known build: its pause and menu flags can be read
        // ([`is_menu_or_paused`]), hook or no hook.
        IMAGE.store(base, Ordering::Release);
        // SAFETY: the title build matched and its threads have not started.
        unsafe { menumouse::install(base) };
    }
    if !*WANTED {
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
    darner_gpu::dlss::framewarp::set_look_source(pending_look);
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
    use super::{look_turn, native_mouse_wanted, pad_turn, parse_direct_camera};

    #[test]
    fn a_pad_turn_follows_the_stick_as_it_stands_now() {
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6;
        // Held as it was: the rate over the time.
        assert!(near(pad_turn([2.0, -1.0], 0.02, [1.0, -0.5], [1.0, -0.5]), [0.04, -0.02]));
        // Let go: no further; reversed: none; pushed further: at most half again.
        assert!(near(pad_turn([2.0, -1.0], 0.02, [1.0, -0.5], [0.0, 0.5]), [0.0, 0.0]));
        assert!(near(pad_turn([2.0, 0.0], 0.02, [0.4, 0.0], [1.0, 0.0]), [0.06, 0.0]));
    }

    #[test]
    fn frame_warp_turn_matches_the_camera_hook() {
        // Right turns clockwise (heading down), up raises the pitch; zoom scales each axis.
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-7 && (a[1] - b[1]).abs() < 1e-7;
        assert!(near(look_turn(10, -4, 0.001, [1.0, 0.5], false), [-0.01, 0.002]));
        assert!(near(look_turn(0, -4, 0.001, [1.0, 1.0], true), [0.0, -0.004]));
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
