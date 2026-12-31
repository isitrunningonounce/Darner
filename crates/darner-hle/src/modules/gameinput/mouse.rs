//! Full Mouse & Keyboard support for `darner` (`DARNER_CONTROLS=auto|mnk|pad`).
//!
//! - Raw Input (`WM_INPUT`) mouse look mapped smoothly to the right analog stick
//! - Mouse buttons: LMB = Right Trigger (Shoot/Gas), RMB = Left Trigger (Aim/Brake),
//!   MMB = Right Stick Click, XButton1 = LB, XButton2 = RB
//! - Scroll wheel (`WM_MOUSEWHEEL`) for weapon/radio cycling (`DARNER_WHEEL_SENS`, `DARNER_WHEEL_SCROLL_INVERT`)
//! - Natural PC action-game keybinds + customizable `controls.ini` beside `darner`
//! - Mouse & keyboard is off unless asked for (F10 -> Controls -> Mouse & keyboard,
//!   `enabled = 1` in `controls.ini`, or `DARNER_CONTROLS=mnk`); only then does a click in
//!   the window capture the cursor, with release on focus loss, `F10` menu open, or `Alt+Tab`
//! - In gamepad-only mode, hide the OS cursor only over the client area while
//!   the game window is foreground; keep title-bar and resize cursors visible
//! - While captured, the OS cursor is centre-locked (`ClipCursor` 1×1) so relative
//!   Raw Input look does not stall at the window edges (#1063)
//! - On the world map the mouse is let go and drives the map (`crate::mapmouse`:
//!   click = waypoint, drag = pan, wheel = zoom); it is taken back when the map closes.
//!   With `DARNER_MAP_MOUSE=wheel` it stays captured there (no cursor): the wheel
//!   zooms and the buttons press what they press in play

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering,
};
use std::time::Instant;

pub(super) mod darner;
mod actions;
mod direct;
#[cfg(windows)]
mod rawthread;
pub(crate) use darner::{WHEEL_UP, Wheel};

use super::{
    A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER, RIGHT_STICK,
    UP, VIEW, X, Y, KeyState,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ControlsMode {
    Auto,
    Mnk,
    Pad,
}

/// `DARNER_CONTROLS` (F1 > Controls > CONTROLS), read again when F1 changes it
/// (`darner_core::live`).
pub fn controls_mode() -> ControlsMode {
    static MODE: darner_core::live::Live<ControlsMode> = darner_core::live::Live::new(|| {
        controls_mode_of(std::env::var("DARNER_CONTROLS").ok().as_deref())
    });
    MODE.get()
}

/// [`controls_mode`] of the variable's `value`.
fn controls_mode_of(value: Option<&str>) -> ControlsMode {
    match value.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "mnk" | "kbm" | "kb" | "mouse" | "keyboard" => ControlsMode::Mnk,
        // Darner's DUALSENSE (NATIVE) is pads only too; it turns the
        // PlayStation pads and prompts on for it.
        "pad" | "controller" | "gamepad" | "dualsense" => ControlsMode::Pad,
        _ => ControlsMode::Auto,
    }
}

/// `DARNER_MNK` (Darner's MOUSE AND KEYBOARD, F1 > Controls): `1` on, `0`
/// off, anything else leaves it to `enabled` in `controls.ini`.
fn mnk_switch(value: Option<&str>) -> Option<bool> {
    match value.map(str::trim) {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    }
}

/// `DARNER_MOUSE_CAPTURE` (F1 > Controls > MOUSE CAPTURE): on unless `0`.
fn mouse_capture_wanted() -> bool {
    static ON: darner_core::live::Live<bool> =
        darner_core::live::Live::new(|| std::env::var("DARNER_MOUSE_CAPTURE").map_or(true, |v| v.trim() != "0"));
    ON.get()
}

/// `DARNER_GAME_KEYBOARD` (F1 > Controls > KEYBOARD IN THE GAME): on unless `0`. Off, the
/// title gets no key, mapped to a pad or as its keyboard; F1 and our own keys still work.
pub(super) fn game_keyboard() -> bool {
    static ON: darner_core::live::Live<bool> =
        darner_core::live::Live::new(|| std::env::var("DARNER_GAME_KEYBOARD").map_or(true, |v| v.trim() != "0"));
    ON.get()
}

/// Whether a click may capture the cursor: only with mouse & keyboard on
/// (never otherwise), and MOUSE CAPTURE not turned off.
fn capture_allowed(mnk: bool, capture: bool) -> bool {
    mnk && capture
}

pub(crate) fn darner_layout() -> bool {
    DARNER_LAYOUT.load(Ordering::Relaxed)
}

pub(crate) fn darner_active() -> bool {
    mnk_enabled() && darner_layout()
}

/// Direct mouse aim (F1 > Controls), which the game's menus need to take the mouse.
pub(crate) fn menu_mouse_aim() -> bool {
    darner::native_mouse()
}

pub fn mnk_enabled() -> bool {
    if !STORE_INIT.load(Ordering::Acquire) {
        let _ = store();
    }
    mnk_under(controls_mode(), MNK_LIVE_ENABLED.load(Ordering::Relaxed))
}

/// Whether mouse and keyboard is on under CONTROLS' `mode`, with MOUSE AND
/// KEYBOARD (`enabled` in `controls.ini`, `DARNER_MNK`) at `switch`: Gamepad
/// and DualSense keep it off, Mouse and keyboard on, Auto leaves it to the
/// switch. Read at each use, so CONTROLS changes it at once.
fn mnk_under(mode: ControlsMode, switch: bool) -> bool {
    match mode {
        ControlsMode::Pad => false,
        ControlsMode::Mnk => true,
        ControlsMode::Auto => switch,
    }
}

/// F1 changed CONTROLS (`DARNER_CONTROLS`): what follows it at once.
pub(crate) fn controls_changed() {
    let profile_darner = darner_layout();
    darner_gpu::overlay::perf::reserve_f9(profile_darner && mnk_enabled());
    // (The window's messages let go of a captured mouse once mouse and
    // keyboard is off, and the open menu has let go of it already.)
    CONFIG_REV.fetch_add(1, Ordering::Release);
}

/// The fewest counts one raw mouse packet moves for the mouse to count as
/// used (`super::last_input`): a nudged desk does not switch the prompts.
#[cfg(any(windows, test))]
const DELIBERATE_MOTION_COUNTS: i32 = 4;

/// Whether one raw packet of `dx`, `dy` counts as the player using the mouse.
#[cfg(any(windows, test))]
fn deliberate_motion(dx: i32, dy: i32) -> bool {
    dx.saturating_abs().saturating_add(dy.saturating_abs()) >= DELIBERATE_MOTION_COUNTS
}

static RAW_DX: AtomicI32 = AtomicI32::new(0);
static RAW_DY: AtomicI32 = AtomicI32::new(0);
static WHEEL_ACCUM: AtomicI32 = AtomicI32::new(0);
/// The play-only action rows step aside under the game's menus, the map, the wheels and the
/// phone; `DARNER_ACTIONS_IN_MENUS=1` keeps them working there (the old way).
static ACTIONS_STAND_ASIDE: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| !std::env::var("DARNER_ACTIONS_IN_MENUS").is_ok_and(|v| v.trim() == "1"));
/// The wheel turned while the settings menu is open (`WHEEL_DELTA` = 120 a notch), for the
/// menu to take ([`take_menu_wheel`]).
static MENU_WHEEL: AtomicI32 = AtomicI32::new(0);

/// Whether the pointer over the picture may show: false from a pad press until the mouse
/// moves a few pixels or a mouse button is pressed ([`pad_hides_pointer`]).
static POINTER_WANTED: AtomicBool = AtomicBool::new(true);
/// The last `WM_MOUSEMOVE` position (`lParam`), `isize::MIN` before the first.
static POINTER_AT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(isize::MIN);

/// The window that last had the pointer's messages (`WM_SETCURSOR`, `WM_MOUSEMOVE`), 0 before.
static POINTER_HWND: AtomicUsize = AtomicUsize::new(0);

/// A pad was used: the pointer over the picture hides until the mouse is used again. At the
/// switch the window is asked to set its pointer at once: Windows asks only when the mouse
/// moves or a button is pressed, so with the mouse still the arrow stayed up after a pad
/// press until something else asked (a player, 12-20: "takes way too long to disappear").
pub(crate) fn pad_used() {
    if POINTER_WANTED.swap(false, Ordering::Relaxed) {
        #[cfg(windows)]
        ask_for_pointer();
    }
}

/// Posts the window under the pointer a `WM_SETCURSOR` for its picture, as Windows does on a
/// mouse move, so [`pad_hides_pointer`] runs now; nothing when the game is not in front or the
/// pointer is over another window.
#[cfg(windows)]
fn ask_for_pointer() {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    let hwnd = POINTER_HWND.load(Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: plain window queries and a posted message; `hwnd` is only compared and posted
    // to (a window gone makes PostMessageW fail, nothing else).
    unsafe {
        let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
        if wm::GetForegroundWindow() != hwnd || wm::GetCursorPos(&mut at) == 0 || wm::WindowFromPoint(at) != hwnd {
            return;
        }
        let lparam = (wm::HTCLIENT as u32 & 0xffff) | (wm::WM_MOUSEMOVE << 16);
        wm::PostMessageW(hwnd, wm::WM_SETCURSOR, hwnd as usize, lparam as isize);
    }
}

/// Whether a mouse move from `prev` to `now` (`WM_MOUSEMOVE` positions) is the player's: more
/// than 4 pixels either way. Windows sends moves of its own at the same spot (a window shown,
/// the pointer set).
fn pointer_moved(prev: isize, now: isize) -> bool {
    let at = |l: isize| (i32::from(l as u16 as i16), i32::from((l >> 16) as u16 as i16));
    prev != isize::MIN && {
        let ((x0, y0), (x1, y1)) = (at(prev), at(now));
        (x1 - x0).abs() > 4 || (y1 - y0).abs() > 4
    }
}

/// Whether the pointer over the picture is hidden: the pad was used last and the mouse has
/// not moved since. With a pad the arrow otherwise sat in the middle of the picture each time
/// F1 opened or the game let the mouse go (driving, chases) until a click (a player, 12-20).
#[cfg(windows)]
fn pad_hides_pointer(message: u32, lparam: isize, foreground: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    message == wm::WM_SETCURSOR
        && foreground
        && (lparam as u16) == wm::HTCLIENT as u16
        && !POINTER_WANTED.load(Ordering::Relaxed)
        && matches!(super::last_input(), Some(super::LastInput::Pad | super::LastInput::PlayStationPad))
}

#[test]
fn only_the_players_mouse_moves_count() {
    let l = |x: i16, y: i16| (x as u16 as isize) | ((y as u16 as isize) << 16);
    assert!(!pointer_moved(isize::MIN, l(500, 500)));
    assert!(!pointer_moved(l(500, 500), l(500, 500)));
    assert!(!pointer_moved(l(500, 500), l(503, 498)));
    assert!(pointer_moved(l(500, 500), l(510, 500)));
    assert!(pointer_moved(l(-20, 5), l(-20, 30)));
}

/// Whole notches the wheel turned over the open settings menu since the last call, away from
/// the player positive; the part of a notch left stays for the next.
pub(crate) fn take_menu_wheel() -> i32 {
    let mut notches = 0;
    let _ = MENU_WHEEL.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |d| {
        notches = d / 120;
        Some(d - notches * 120)
    });
    notches
}

/// Left clicks on the open settings menu, each as the client point it landed on and the client
/// size then, for the menu to take ([`take_menu_clicks`]). The menu reads the mouse once a
/// frame, and at the menu's frame rate (13 to 30 fps seen) a quick click goes down and up
/// between two reads, so a click read from the button's state is lost; its message is not.
static MENU_CLICKS: Mutex<Vec<MenuClick>> = Mutex::new(Vec::new());
/// More clicks than this between two menu frames are dropped (oldest kept).
const MENU_CLICKS_MAX: usize = 8;

/// A click on the settings menu: `(x, y)` in the window's client area of `(width, height)`.
pub(crate) type MenuClick = ((i32, i32), (i32, i32));

fn push_menu_click(clicks: &mut Vec<MenuClick>, click: MenuClick) {
    if clicks.len() < MENU_CLICKS_MAX {
        clicks.push(click);
    }
}

/// The clicks on the open settings menu since the last call, oldest first.
pub(crate) fn take_menu_clicks() -> Vec<MenuClick> {
    std::mem::take(&mut *MENU_CLICKS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Forgets clicks not taken yet (the menu closed, or takes no input for now).
pub(crate) fn clear_menu_clicks() {
    MENU_CLICKS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Queues `click` as its window message would.
#[cfg(test)]
pub(crate) fn queue_menu_click_for_test(click: MenuClick) {
    push_menu_click(&mut MENU_CLICKS.lock().unwrap_or_else(|e| e.into_inner()), click);
}

#[cfg(windows)]
fn queue_menu_click(hwnd: windows_sys::Win32::Foundation::HWND, lparam: isize) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
    let mut rc = RECT::default();
    // SAFETY: hwnd is the window delivering the message, rc has room for a RECT.
    if unsafe { GetClientRect(hwnd, &mut rc) } == 0 {
        return;
    }
    let point = (i32::from(lparam as i16), i32::from((lparam >> 16) as i16));
    let size = (rc.right - rc.left, rc.bottom - rc.top);
    push_menu_click(&mut MENU_CLICKS.lock().unwrap_or_else(|e| e.into_inner()), (point, size));
}

#[cfg(test)]
mod menu_click_tests {
    use super::{MENU_CLICKS_MAX, push_menu_click};

    #[test]
    fn clicks_between_two_menu_frames_are_kept_in_order_up_to_the_cap() {
        let mut clicks = Vec::new();
        for x in 0..(MENU_CLICKS_MAX as i32 + 3) {
            push_menu_click(&mut clicks, ((x, 5), (1920, 1080)));
        }
        assert_eq!(clicks.len(), MENU_CLICKS_MAX);
        assert_eq!(clicks[0], ((0, 5), (1920, 1080)));
        assert_eq!(clicks[MENU_CLICKS_MAX - 1].0, (MENU_CLICKS_MAX as i32 - 1, 5));
    }
}

static MOUSE_BUTTONS: AtomicU32 = AtomicU32::new(0);
static CAPTURED: AtomicBool = AtomicBool::new(false);
/// Which wheel turns are bound to a key row (bit 0 up, bit 1 down), outside
/// the Darner layout: those turns press the row, the others keep cycling.
static WHEEL_BOUND: AtomicU8 = AtomicU8::new(0);

/// The wheel turns some binding names (`WheelUp` / `WheelDown`) in `entries`.
fn wheel_bound_bits(entries: &HashMap<String, String>) -> u8 {
    let mut bits = 0;
    for (key, value) in entries {
        if key.starts_with("wheel_") {
            continue;
        }
        for k in value.split(',').map(str::trim) {
            if k.eq_ignore_ascii_case("wheelup") {
                bits |= 1;
            } else if k.eq_ignore_ascii_case("wheeldown") {
                bits |= 2;
            }
        }
    }
    bits
}

/// Whether the turn `signed` (positive: up) is bound to a key row.
fn wheel_turn_bound(signed: i32) -> bool {
    let bits = WHEEL_BOUND.load(Ordering::Relaxed);
    if signed > 0 { bits & 1 != 0 } else { bits & 2 != 0 }
}
static RAW_INPUT_HWND: Mutex<usize> = Mutex::new(0);
static CAPTURE_HWND: AtomicUsize = AtomicUsize::new(0);
#[cfg(windows)]
static CAPTURE_STATE_LOCK: Mutex<()> = Mutex::new(());
static STORE_INIT: AtomicBool = AtomicBool::new(false);
static MNK_LIVE_ENABLED: AtomicBool = AtomicBool::new(true);
static REBIND_CAPTURING: AtomicBool = AtomicBool::new(false);
static REBIND_MOUSE_VK: AtomicU8 = AtomicU8::new(0);
static CONFIG_REV: AtomicU64 = AtomicU64::new(0);
static SENS_BITS: AtomicU32 = AtomicU32::new(0);
static INVERT_Y: AtomicBool = AtomicBool::new(false);
static DARNER_LAYOUT: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
static DARNER_WANTS_CAPTURE: AtomicBool = AtomicBool::new(true);
static WHEEL_INVERT: AtomicBool = AtomicBool::new(false);
/// No stick acceleration for mouse (`mouse_linear_look`, `DARNER_MOUSE_LINEAR_LOOK`; on by
/// default): `crate::mousehook::linearlook`.
static LINEAR_LOOK: AtomicBool = AtomicBool::new(true);
static LMB_MELEE: AtomicU8 = AtomicU8::new(LmbMelee::Off as u8);

/// The input sent by left click on foot when the player is unarmed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum LmbMelee {
    #[default]
    Off,
    B,
    X,
    XAndTrigger,
}

impl LmbMelee {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "0" | "false" | "off" => Some(Self::Off),
            "b" => Some(Self::B),
            "x" => Some(Self::X),
            "1" | "true" | "on" => Some(Self::XAndTrigger),
            _ => None,
        }
    }

    pub(crate) fn ini_value(self) -> &'static str {
        match self {
            Self::Off => "0",
            Self::B => "b",
            Self::X => "x",
            Self::XAndTrigger => "1",
        }
    }
}
/// `ads_sensitivity` / `DARNER_ADS_SENS` (1.0 by default: no change): the look
/// sensitivity multiplier while aiming a weapon on foot (stick and direct camera).
static ADS_SENS_BITS: AtomicU32 = AtomicU32::new(0);
/// Aiming a weapon on foot now (set by `mnk_pad`).
static ARMED_AIMING: AtomicBool = AtomicBool::new(false);
/// `walk_scale` / `DARNER_WALK_SCALE`: the left stick's length while the walk key is held.
static WALK_SCALE_BITS: AtomicU32 = AtomicU32::new(0);
const DEFAULT_WALK_SCALE: f32 = 0.4;
/// Vehicle camera auto-center mode (`vehicle_auto_center` / `DARNER_VEHICLE_AUTO_CENTER`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum AutoCenterMode {
    /// Stock title behavior: auto-center vehicle camera normally.
    #[default]
    On = 0,
    /// Hold camera free for 1.5 s after mouse motion, then auto-center smoothly.
    Auto = 1,
    /// Never auto-center vehicle camera while in a vehicle.
    Off = 2,
}

impl AutoCenterMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Auto => "auto",
            Self::Off => "off",
        }
    }

    pub fn ini_value(self) -> &'static str {
        match self {
            Self::On => "1",
            Self::Auto => "auto",
            Self::Off => "0",
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Auto,
            2 => Self::Off,
            _ => Self::On,
        }
    }

    pub fn parse(v: &str) -> Option<Self> {
        match v.trim().to_ascii_lowercase().as_str() {
            "auto" | "delay" | "pc" => Some(Self::Auto),
            "0" | "off" | "false" | "no" => Some(Self::Off),
            "1" | "on" | "true" | "yes" => Some(Self::On),
            _ => None,
        }
    }
}

static VEHICLE_AUTO_CENTER_MODE: AtomicU8 = AtomicU8::new(AutoCenterMode::On as u8);
/// `keyboard_driving` / `DARNER_KEYBOARD_DRIVING` (on by default in Classic PC; `crate::vehicle`).
static KEYBOARD_DRIVING: AtomicBool = AtomicBool::new(false);
/// The capture was let go because the world map opened; taken back when it closes.
static MAP_RELEASED: AtomicBool = AtomicBool::new(false);
/// Capture handoff across the F10 settings menu open/close lifecycle (matching
/// `MAP_RELEASED`): 0 = idle, 1 = F10 released capture before the 8 ms poll
/// thread opened the menu, 2 = menu observed open (re-capture once it closes).
const MENU_CAP_IDLE: u8 = 0;
const MENU_CAP_F10_PENDING: u8 = 1;
const MENU_CAP_OPEN: u8 = 2;
static MENU_CAPTURE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(MENU_CAP_IDLE);
/// True while the player holds `right_stick_mouse` (default Alt) under
/// `DARNER_MOUSE_CAMERA=direct` to steer the 360-degree Right Stick with the mouse.
static RIGHT_STICK_MOUSE_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Cached map-open flag updated every 8 ms poll so high-rate `WM_INPUT` packets
/// avoid calling `mapmouse::is_map_active()` during live captured gameplay (with
/// a 50 ms staleness guard for hybrid `HOST_PAD_USED` sessions).
static MAP_OPEN_HINT: AtomicBool = AtomicBool::new(false);
static LAST_MAP_POLL_US: AtomicU64 = AtomicU64::new(0);
const MAP_HINT_MAX_AGE_US: u64 = 50_000;

pub fn right_stick_mouse_active() -> bool {
    RIGHT_STICK_MOUSE_ACTIVE.load(Ordering::Relaxed)
}

pub(crate) const MIN_SENS: f32 = 0.05;
pub(crate) const MAX_SENS: f32 = 10.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ControlMeta {
    pub(crate) key: &'static str,
    pub(crate) aliases: &'static [&'static str],
    pub(crate) label: &'static str,
    pub(crate) about: &'static str,
    pub(crate) default_text: &'static str,
}

/// Ordered list of controls editable live in `F10 -> Controls`.
pub(crate) const CONTROLS: &[ControlMeta] = &[
    ControlMeta {
        key: "move_up",
        aliases: &["moveup"],
        label: "Move forward / Gas",
        about: "Move forward on foot. Gas in a vehicle only with Keyboard driving on (Vehicle section; applies after a restart); otherwise LMB.",
        default_text: "W",
    },
    ControlMeta {
        key: "move_down",
        aliases: &["movedown"],
        label: "Move backward / Brake",
        about: "Move backward on foot. Brake/reverse in a vehicle only with Keyboard driving on (Vehicle section; applies after a restart); otherwise RMB.",
        default_text: "S",
    },
    ControlMeta {
        key: "move_left",
        aliases: &["moveleft"],
        label: "Move left / Steer left",
        about: "Strafe left on foot, or steer left in a vehicle.",
        default_text: "A",
    },
    ControlMeta {
        key: "move_right",
        aliases: &["moveright"],
        label: "Move right / Steer right",
        about: "Strafe right on foot, or steer right in a vehicle.",
        default_text: "D",
    },
    ControlMeta {
        key: "look_up",
        aliases: &["lookup"],
        label: "Look up",
        about: "Push the right stick up from a key or mouse button.",
        default_text: "I",
    },
    ControlMeta {
        key: "look_down",
        aliases: &["lookdown"],
        label: "Look down",
        about: "Push the right stick down from a key or mouse button.",
        default_text: "K",
    },
    ControlMeta {
        key: "look_left",
        aliases: &["lookleft"],
        label: "Look left",
        about: "Push the right stick left from a key or mouse button.",
        default_text: "J",
    },
    ControlMeta {
        key: "look_right",
        aliases: &["lookright"],
        label: "Look right",
        about: "Push the right stick right from a key or mouse button.",
        default_text: "L",
    },
    ControlMeta {
        key: "sprint",
        aliases: &["a"],
        label: "Jump / Confirm (A)",
        about: "Default game layout: jump on foot, confirm in menus, handbrake in vehicles.",
        default_text: "Shift",
    },
    ControlMeta {
        key: "jump",
        aliases: &["x"],
        label: "Melee (X)",
        about: "Default game layout: melee on foot and contextual actions.",
        default_text: "Space",
    },
    ControlMeta {
        key: "reload",
        aliases: &["b"],
        label: "Crouch / Back (B)",
        about: "Default game layout: crouch on foot and go back in menus.",
        default_text: "R",
    },
    ControlMeta {
        key: "enter_vehicle",
        aliases: &["y"],
        label: "Enter / Hijack (Y)",
        about: "Xbox Y: enter, hijack, or exit vehicles.",
        default_text: "F",
    },
    ControlMeta {
        key: "interact",
        aliases: &[],
        label: "Interact (D-pad Right)",
        about: "Context interact action (also drives D-pad Right).",
        default_text: "E",
    },
    ControlMeta {
        key: "confirm",
        aliases: &[],
        label: "Confirm (menus)",
        about: "Accepts in menus, prompts and on the phone (A there); never jumps.",
        default_text: "Enter",
    },
    ControlMeta {
        key: "cancel",
        aliases: &[],
        label: "Back (menus)",
        about: "Goes back in menus, prompts and on the phone (B there); never crouches.",
        default_text: "Backspace",
    },
    ControlMeta {
        key: "weapon_wheel",
        aliases: &["lb"],
        label: "Weapon wheel (LB)",
        about: "Left bumper: hold to open the weapon/item wheel.",
        default_text: "Tab",
    },
    ControlMeta {
        key: "cover",
        aliases: &["rb"],
        label: "Cover / Next inventory (RB)",
        about: "Take cover on foot, switch inventory panels while holding the wheel key, fire from vehicles.",
        default_text: "Q",
    },
    ControlMeta {
        key: "crouch",
        aliases: &["ls"],
        label: "Sprint / Horn (LS)",
        about: "Default game layout: sprint on foot, horn in vehicles.",
        default_text: "Ctrl",
    },
    ControlMeta {
        key: "look_behind",
        aliases: &["rs"],
        label: "Look behind (RS)",
        about: "Right stick click: look behind you. An unassigned middle click also sends this input.",
        default_text: "C",
    },
    ControlMeta {
        key: "focus",
        aliases: &[],
        label: "Focus / Special (LS+RS)",
        about: "Presses LS + RS together in one button (CapsLock, Mouse4, Mouse5, or any key).",
        default_text: "CapsLock",
    },
    ControlMeta {
        key: "menu",
        aliases: &["start"],
        label: "Pause / Menu (Start)",
        about: "Open the pause menu.",
        default_text: "Esc",
    },
    ControlMeta {
        key: "view",
        aliases: &["back", "select"],
        label: "Open the map (View button)",
        about: "Tap: open the map. Hold: the prompts that ask to hold it, such as showing a new marker on the map.",
        default_text: "V",
    },
    ControlMeta {
        key: "dpad_up",
        aliases: &["dpadup"],
        label: "D-pad Up (Phone)",
        about: "D-pad Up: phone / menu up.",
        default_text: "Up",
    },
    ControlMeta {
        key: "dpad_down",
        aliases: &["dpaddown"],
        label: "D-pad Down",
        about: "D-pad Down: character switch / menu down.",
        default_text: "Down",
    },
    ControlMeta {
        key: "dpad_left",
        aliases: &["dpadleft"],
        label: "D-pad Left",
        about: "D-pad Left: context action / menu left.",
        default_text: "Left",
    },
    ControlMeta {
        key: "dpad_right",
        aliases: &["dpadright"],
        label: "D-pad Right",
        about: "D-pad Right: interact / menu right.",
        default_text: "Right",
    },
    ControlMeta {
        key: "shoot_key",
        aliases: &["rt"],
        label: "Shoot fallback (RT)",
        about: "Keyboard fallback for Right Trigger (LMB always fires/accelerates).",
        default_text: "X",
    },
    ControlMeta {
        key: "aim_key",
        aliases: &["lt"],
        label: "Aim fallback (LT)",
        about: "Keyboard fallback for Left Trigger (RMB always aims/brakes).",
        default_text: "Z",
    },
    ControlMeta {
        key: "handbrake",
        aliases: &["driverhandbrake"],
        label: "Driving handbrake (A)",
        about: "Vehicle handbrake when keyboard_driving=1 (yields to X in Cinematic Camera for Auto Drive).",
        default_text: "Space",
    },
    ControlMeta {
        key: "right_stick_mouse",
        aliases: &["rightstickmouse"],
        label: "Mouse -> Right stick",
        about: "Hold under DARNER_MOUSE_CAMERA=direct to steer the 360-degree Right Stick with mouse (minigames).",
        default_text: "Alt",
    },
    ControlMeta {
        key: "walk",
        aliases: &[],
        label: "Walk (hold)",
        about: "Hold to walk slowly: the left stick is shortened to walk_scale (DARNER_WALK_SCALE, 0.4). Unbound unless set here or by DARNER_WALK_KEY.",
        default_text: "none",
    },
    ControlMeta {
        key: "horn",
        aliases: &[],
        label: "Horn (in vehicle)",
        about: "Hold to sound the horn in a vehicle: works the game's own horn action (VEH_HORN) through the script hook (build b99f876b), so it never boosts, whatever the throttle does. Without the hook it presses LS at the wheel (keyboard_driving) and lets the throttle go. Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "nitrous",
        aliases: &["n2o", "nitro"],
        label: "Nitrous (in vehicle)",
        about: "Hold with the gas to fire nitrous in a vehicle: works the game's own boost action (VEH_CAR_BOOST) through the script hook (build b99f876b) and presses LS a moment after the gas, as the pad boosts (it gives no throttle of its own). Without the hook it presses LS with full throttle at the wheel (keyboard_driving). Replaces that key's on-foot action, and Shift / Ctrl lean, in a vehicle. Unbound by default; Shift leans in Classic PC, so pick a free key.",
        default_text: "none",
    },
    ControlMeta {
        key: "radio_wheel",
        aliases: &[],
        label: "Radio / vehicle menu (in vehicle)",
        about: "While driving (keyboard_driving): D-pad Left, the indicator / vehicle menu at the wheel. A shared Cover / Next inventory key resumes its RB binding while the wheel is open.",
        default_text: "none",
    },
    ControlMeta {
        key: "screenshot",
        aliases: &["screen_shot"],
        label: "Screenshot",
        about: "Saves a screenshot as a PNG in the screenshots folder inside the Darner folder (HDR is turned into SDR). Works with mouse and keyboard on or off. F12 by default.",
        default_text: "F12",
    },
    ControlMeta {
        key: "headlights",
        aliases: &[],
        label: "Headlights (in vehicle)",
        about: "In a vehicle: switches the headlights with the game's own headlight action (VEH_HEADLIGHT) through the script hook (build b99f876b), so holding it never ducks (Duck has its own key). Without the hook it presses X at the wheel (keyboard_driving), which ducks when held. Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    // Keys that work one game action each (`actions::GAME_ACTIONS`), through
    // the script hook: their pad button does several things.
    ControlMeta {
        key: "headlight_mode",
        aliases: &[],
        label: "Headlights: next mode (in vehicle)",
        about: "In a vehicle: the game's next-headlight-mode action (VEH_HEADLIGHT_NEXT), for example full beam. Needs build b99f876b (script hook). Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "vehicle_duck",
        aliases: &[],
        label: "Duck (in vehicle)",
        about: "Hold in a vehicle to duck (VEH_DUCK); on the pad this is X held, which also switches the headlights. Needs build b99f876b (script hook). Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "auto_drive",
        aliases: &[],
        label: "Auto drive on / off (in vehicle)",
        about: "In a vehicle: turns auto drive on or off (VEH_AUTODRIVE_TOGGLE); on the pad it shares X with the headlights and needs the cinematic camera. Needs build b99f876b (script hook). Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "cinematic_camera",
        aliases: &[],
        label: "Cinematic camera (in vehicle)",
        about: "In a vehicle: the game's cinematic camera action (CINEMATIC_CAM). Needs build b99f876b (script hook). Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "indicator_left",
        aliases: &[],
        label: "Indicator left (in vehicle)",
        about: "In a vehicle: the left indicator (VEH_INDICATOR_LEFT), which the pad reaches through the D-pad Left vehicle menu. Needs build b99f876b (script hook). Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "indicator_right",
        aliases: &[],
        label: "Indicator right (in vehicle)",
        about: "In a vehicle: the right indicator (VEH_INDICATOR_RIGHT), which the pad reaches through the D-pad Left vehicle menu. Needs build b99f876b (script hook). Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "radio_next",
        aliases: &[],
        label: "Next radio station (in vehicle)",
        about: "In a vehicle: the next radio station (VEH_NEXT_RADIO), without the D-pad Left wheel. Needs build b99f876b (script hook). Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "radio_previous",
        aliases: &[],
        label: "Previous radio station (in vehicle)",
        about: "In a vehicle: the previous radio station (VEH_PREV_RADIO), without the D-pad Left wheel. Needs build b99f876b (script hook). Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "radio_off",
        aliases: &[],
        label: "Radio on / off (in vehicle)",
        about: "In a vehicle: turns the radio on or off (VEH_RADIO_ON_OFF). Needs build b99f876b (script hook). Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "exit_vehicle",
        aliases: &[],
        label: "Exit vehicle",
        about: "In a vehicle: get out (VEH_EXIT); on the pad Y also enters and hijacks on foot. Needs build b99f876b (script hook). Replaces that key's on-foot action in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "holster",
        aliases: &[],
        label: "Holster / draw weapon",
        about: "On foot or in a vehicle: puts the weapon away or draws it (TOGGLE_HOLSTER / VEH_TOGGLE_HOLSTER), without the weapon wheel that LB opens when held. Needs build b99f876b (script hook). The key does nothing else on foot or in a vehicle. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "sprint_on_foot",
        aliases: &[],
        label: "Sprint (on foot)",
        about: "On foot: sprint (SPRINT); on the pad LS, which is the horn and nitrous in a vehicle. Needs build b99f876b (script hook). In a vehicle the key keeps its other bindings. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "jump_on_foot",
        aliases: &[],
        label: "Jump (on foot)",
        about: "On foot: jump (JUMP); on the pad A, which is also the handbrake and confirm. Needs build b99f876b (script hook). In a vehicle the key keeps its other bindings. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "crouch_on_foot",
        aliases: &[],
        label: "Crouch (on foot)",
        about: "On foot: crouch (DUCK); on the pad B, which is also back in menus. Needs build b99f876b (script hook). In a vehicle the key keeps its other bindings. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "take_cover",
        aliases: &[],
        label: "Take cover (on foot)",
        about: "On foot: take cover (COVER); on the pad RB, which also switches wheel panels and fires from vehicles. Needs build b99f876b (script hook). In a vehicle the key keeps its other bindings. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "phone",
        aliases: &[],
        label: "Phone (on foot)",
        about: "On foot: takes out the phone (PHONE); on the pad D-pad Up, which also moves up in menus. Needs build b99f876b (script hook). In a vehicle the key keeps its other bindings. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "switch_character",
        aliases: &[],
        label: "Switch character (on foot)",
        about: "On foot: switches to the other character at once (SWITCH_CHARACTER); on the pad D-pad Down, whose hold opens the character wheel. Needs build b99f876b (script hook). In a vehicle the key keeps its other bindings. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "character_wheel",
        aliases: &[],
        label: "Character wheel (on foot)",
        about: "On foot: hold for the character wheel (CHARACTER_WHEEL); on the pad D-pad Down held. Needs build b99f876b (script hook). In a vehicle the key keeps its other bindings. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "special_ability",
        aliases: &[],
        label: "Special ability (on foot)",
        about: "On foot: the special ability (SPECIAL_ABILITY); on the pad LS and RS together (Focus / Special). Needs build b99f876b (script hook). In a vehicle the key keeps its other bindings. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "map_key",
        aliases: &[],
        label: "Map",
        about: "Opens the map (MAP) anywhere, without the pause menu. Needs build b99f876b (script hook). The key does nothing else. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "skip_cutscene",
        aliases: &[],
        label: "Skip cutscene",
        about: "Hold to skip a cutscene (SKIP_CUTSCENE), which the pad shares with A. Needs build b99f876b (script hook). The key does nothing else. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "left_stick_drag",
        aliases: &[],
        label: "Puzzle drag: left stick (hold)",
        about: "For left-stick puzzles, hold the binding and move the mouse. Releasing it centers the stick. Classic PC uses Mouse4.",
        default_text: "none",
    },
    ControlMeta {
        key: "right_stick_drag",
        aliases: &[],
        label: "Puzzle drag: right stick (R icon)",
        about: "When a puzzle shows the R stick icon, hold R or Mouse5 and move the mouse. Releasing it centers the stick. The binding can be changed here.",
        default_text: "none",
    },
    ControlMeta {
        key: "flight_throttle_up",
        aliases: &["flightthrottleup"],
        label: "Aircraft: throttle up / climb",
        about: "Pilot seat only: plane throttle, helicopter climb (Right Trigger). Replaces the key's normal action while flying. Unbound by default (Classic PC profile: W, Num+).",
        default_text: "none",
    },
    ControlMeta {
        key: "flight_throttle_down",
        aliases: &["flightthrottledown"],
        label: "Aircraft: throttle down / descend",
        about: "Pilot seat only: plane brake / reverse, helicopter descend (Left Trigger). Unbound by default (Classic PC profile: S, Num-).",
        default_text: "none",
    },
    ControlMeta {
        key: "flight_yaw_left",
        aliases: &["flightyawleft"],
        label: "Aircraft: yaw left (X)",
        about: "Pilot seat only: yaw / rudder left (sends X, the game's aircraft scheme). Unbound by default (Classic PC profile: A, Num7).",
        default_text: "none",
    },
    ControlMeta {
        key: "flight_yaw_right",
        aliases: &["flightyawright"],
        label: "Aircraft: yaw right (B)",
        about: "Pilot seat only: yaw / rudder right (sends B, the game's aircraft scheme). Unbound by default (Classic PC profile: D, Num9).",
        default_text: "none",
    },
    ControlMeta {
        key: "flight_pitch_down",
        aliases: &["flightpitchdown"],
        label: "Aircraft: pitch forward (nose down)",
        about: "Pilot seat only: left stick forward. Unbound by default (Classic PC profile: Num8, I).",
        default_text: "none",
    },
    ControlMeta {
        key: "flight_pitch_up",
        aliases: &["flightpitchup"],
        label: "Aircraft: pitch back (nose up)",
        about: "Pilot seat only: left stick back (lift off / climb). Unbound by default (Classic PC profile: Num5, K).",
        default_text: "none",
    },
    ControlMeta {
        key: "flight_roll_left",
        aliases: &["flightrollleft"],
        label: "Aircraft: roll left",
        about: "Pilot seat only: left stick left. Unbound by default (Classic PC profile: Num4, J).",
        default_text: "none",
    },
    ControlMeta {
        key: "flight_roll_right",
        aliases: &["flightrollright"],
        label: "Aircraft: roll right",
        about: "Pilot seat only: left stick right. Unbound by default (Classic PC profile: Num6, L).",
        default_text: "none",
    },
    ControlMeta {
        key: "flight_fire",
        aliases: &["flightfire"],
        label: "Aircraft: fire (RB)",
        about: "Pilot seat only: fire the aircraft's weapons (sends RB, the game's aircraft scheme). Unbound by default (Classic PC profile: Space, Num0).",
        default_text: "none",
    },
    ControlMeta {
        key: "flight_gear",
        aliases: &["flightgear"],
        label: "Aircraft: landing gear (L3)",
        about: "Pilot seat only: landing gear (sends Left Stick click). Unbound by default (Classic PC profile: G).",
        default_text: "none",
    },
    ControlMeta {
        key: "trigger_strength_up",
        aliases: &[],
        label: "Trigger strength up",
        about: "Raises how hard keys and mouse buttons press the triggers (LT and RT) by the step, while playing. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "trigger_strength_down",
        aliases: &[],
        label: "Trigger strength down",
        about: "Lowers how hard keys and mouse buttons press the triggers (LT and RT) by the step, while playing. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "lt_strength_up",
        aliases: &[],
        label: "LT strength up",
        about: "Raises how hard keys and mouse buttons press the left trigger (LT) alone by the step, while playing. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "lt_strength_down",
        aliases: &[],
        label: "LT strength down",
        about: "Lowers how hard keys and mouse buttons press the left trigger (LT) alone by the step, while playing. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "rt_strength_up",
        aliases: &[],
        label: "RT strength up",
        about: "Raises how hard keys and mouse buttons press the right trigger (RT) alone by the step, while playing. Unbound by default.",
        default_text: "none",
    },
    ControlMeta {
        key: "rt_strength_down",
        aliases: &[],
        label: "RT strength down",
        about: "Lowers how hard keys and mouse buttons press the right trigger (RT) alone by the step, while playing. Unbound by default.",
        default_text: "none",
    },
];

/// The keys that fly an aircraft from the pilot's seat (`flight_*`,
/// `flight_gear` in `controls.ini`). All unbound by default (the Modern PC
/// profile): mouse & keyboard then flies as before, through the on-foot keys.
#[derive(Clone, Debug, Default, PartialEq)]
struct FlightBinds {
    throttle_up: Vec<u8>,
    throttle_down: Vec<u8>,
    yaw_left: Vec<u8>,
    yaw_right: Vec<u8>,
    pitch_down: Vec<u8>,
    pitch_up: Vec<u8>,
    roll_left: Vec<u8>,
    roll_right: Vec<u8>,
    fire: Vec<u8>,
    gear: Vec<u8>,
}

impl FlightBinds {
    fn all(&self) -> impl Iterator<Item = u8> + '_ {
        [
            &self.throttle_up,
            &self.throttle_down,
            &self.yaw_left,
            &self.yaw_right,
            &self.pitch_down,
            &self.pitch_up,
            &self.roll_left,
            &self.roll_right,
            &self.fire,
            &self.gear,
        ]
        .into_iter()
        .flatten()
        .copied()
    }

    /// Any flight key is bound: only then is the pilot's seat read and flown.
    fn any(&self) -> bool {
        self.all().next().is_some()
    }

    fn claims(&self, vk: u8) -> bool {
        self.all().any(|k| k == vk)
    }
}

const MB_LEFT: u32 = 1 << 0;
const MB_RIGHT: u32 = 1 << 1;
const MB_MIDDLE: u32 = 1 << 2;
const MB_X1: u32 = 1 << 3;
const MB_X2: u32 = 1 << 4;

#[derive(Clone, Debug, PartialEq)]
struct Bindings {
    /// The letters the player wrote in `controls.ini` (bit 0 = A .. bit 25 = Z): read as the
    /// layout prints them only, never also by their US place ([`darner::held`]).
    printed: u32,
    // Map of virtual key code -> button bit
    buttons: Vec<(u8, u32)>,
    /// Keys or side mouse buttons that press LS + RS simultaneously (Focus / Special).
    focus_vks: Vec<u8>,
    left_trigger_vk: u8,
    right_trigger_vk: u8,
    darner: Option<darner::Bindings>,
    look: [Vec<u8>; 4],
    move_up: Vec<u8>,
    move_down: Vec<u8>,
    move_left: Vec<u8>,
    move_right: Vec<u8>,
    /// Vehicle handbrake key when `keyboard_driving = 1` (default Space -> Xbox A,
    /// yielding back to Xbox X in Cinematic Camera so holding Space enables Auto Drive).
    handbrake_vk: u8,
    /// Modifier held under `DARNER_MOUSE_CAMERA=direct` to steer the analog Right Stick
    /// with the mouse (carjacking, lockpicking, fishing; default Alt).
    right_stick_mouse_vk: u8,
    /// Held: walk (the left stick shortened to `walk_scale`). None unless
    /// `walk` in controls.ini or `DARNER_WALK_KEY` names keys.
    walk_vks: Vec<u8>,
    /// Held while driving (`keyboard_driving`): sounds the horn (presses LS). None by default.
    horn_vks: Vec<u8>,
    /// Held while driving: nitrous (presses LS with full throttle). None by default.
    nitrous_vks: Vec<u8>,
    /// Held while driving: radio / vehicle menu (presses D-pad Left). None by default.
    radio_vks: Vec<u8>,
    /// Held while driving: headlights (presses X). None by default.
    headlights_vks: Vec<u8>,
    /// The screenshot key (`screenshot`, F12 by default), read by `super::screenshot_key`.
    screenshot_vks: Vec<u8>,
    /// Held: the mouse places the left / right stick (puzzle drag). None by default.
    left_drag_vks: Vec<u8>,
    right_drag_vks: Vec<u8>,
    /// Pilot-seat keys. None by default.
    flight: FlightBinds,
    /// Pressed: the triggers' key strength one step up / down (`super::strength`). None by default.
    strength: [Vec<u8>; 6],
    /// The keys of each game action (`actions::GAME_ACTIONS`, same order). None by default.
    actions: Vec<Vec<u8>>,
    /// The keys of each row that works game actions directly (`direct::ROWS`, same order).
    direct: Vec<Vec<u8>>,
}

pub(crate) fn parse_vk(name: &str) -> Option<u8> {
    let s = name.trim().to_ascii_uppercase();
    if s.len() == 1 {
        let b = s.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Some(b);
        }
    }
    if let Some(hex) = s.strip_prefix("0X") {
        if let Ok(v) = u8::from_str_radix(hex, 16) {
            return Some(v);
        }
    }
    match s.as_str() {
        "WHEELUP" => Some(darner::WHEEL_UP),
        "WHEELDOWN" => Some(darner::WHEEL_DOWN),
        "MOUSE1" | "LMB" | "LEFTMOUSE" => Some(0x01),
        "MOUSE2" | "RMB" | "RIGHTMOUSE" => Some(0x02),
        "MOUSE3" | "MMB" => Some(0x04),
        "MOUSE4" | "XBUTTON1" => Some(0x05),
        "MOUSE5" | "XBUTTON2" => Some(0x06),
        "SPACE" | "SPACEBAR" => Some(0x20),
        "SHIFT" => Some(0x10),
        "LSHIFT" | "LEFT_SHIFT" | "LEFTSHIFT" => Some(0xA0),
        "RSHIFT" | "RIGHT_SHIFT" | "RIGHTSHIFT" => Some(0xA1),
        "CTRL" | "CONTROL" => Some(0x11),
        "LCTRL" | "LCONTROL" | "LEFT_CTRL" | "LEFTCTRL" => Some(0xA2),
        "RCTRL" | "RCONTROL" | "RIGHT_CTRL" | "RIGHTCTRL" => Some(0xA3),
        "ALT" | "MENU" => Some(0x12),
        "LALT" | "LMENU" | "LEFT_ALT" | "LEFTALT" => Some(0xA4),
        "RALT" | "RMENU" | "RIGHT_ALT" | "RIGHTALT" => Some(0xA5),
        "TAB" => Some(0x09),
        "ENTER" | "RETURN" => Some(0x0D),
        "ESC" | "ESCAPE" => Some(0x1B),
        "BACKSPACE" | "BACK" => Some(0x08),
        "UP" | "ARROW_UP" => Some(0x26),
        "DOWN" | "ARROW_DOWN" => Some(0x28),
        "LEFT" | "ARROW_LEFT" => Some(0x25),
        "RIGHT" | "ARROW_RIGHT" => Some(0x27),
        "CAPSLOCK" | "CAPS" => Some(0x14),
        "INSERT" | "INS" => Some(0x2D),
        "DELETE" | "DEL" => Some(0x2E),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PAGEUP" | "PGUP" => Some(0x21),
        "PAGEDOWN" | "PGDN" => Some(0x22),
        "F1" => Some(0x70),
        "F2" => Some(0x71),
        "F3" => Some(0x72),
        "F4" => Some(0x73),
        "F5" => Some(0x74),
        "F6" => Some(0x75),
        "F7" => Some(0x76),
        "F8" => Some(0x77),
        "F9" => Some(0x78),
        "F10" => Some(0x79),
        "F11" => Some(0x7A),
        "F12" => Some(0x7B),
        "NUM0" | "NUMPAD0" => Some(0x60),
        "NUM1" | "NUMPAD1" => Some(0x61),
        "NUM2" | "NUMPAD2" => Some(0x62),
        "NUM3" | "NUMPAD3" => Some(0x63),
        "NUM4" | "NUMPAD4" => Some(0x64),
        "NUM5" | "NUMPAD5" => Some(0x65),
        "NUM6" | "NUMPAD6" => Some(0x66),
        "NUM7" | "NUMPAD7" => Some(0x67),
        "NUM8" | "NUMPAD8" => Some(0x68),
        "NUM9" | "NUMPAD9" => Some(0x69),
        "NUMMULTIPLY" | "NUMPADMULTIPLY" | "NUM*" => Some(0x6A),
        "NUMADD" | "NUMPADADD" | "NUMPLUS" | "NUM+" => Some(0x6B),
        "NUMSUBTRACT" | "NUMPADSUBTRACT" | "NUMMINUS" | "NUM-" => Some(0x6D),
        "NUMDECIMAL" | "NUMPADDECIMAL" | "NUM." => Some(0x6E),
        "NUMDIVIDE" | "NUMPADDIVIDE" | "NUM/" => Some(0x6F),
        "MINUS" | "-" => Some(0xBD),
        "EQUALS" | "PLUS" | "=" => Some(0xBB),
        "COMMA" | "," => Some(0xBC),
        "PERIOD" | "DOT" | "." => Some(0xBE),
        "SLASH" | "/" => Some(0xBF),
        "SEMICOLON" | ";" => Some(0xBA),
        "LBRACKET" | "[" => Some(0xDB),
        "RBRACKET" | "]" => Some(0xDD),
        "BACKSLASH" | "\\" => Some(0xDC),
        "GRAVE" | "TILDE" | "`" => Some(0xC0),
        "QUOTE" | "'" => Some(0xDE),
        _ => None,
    }
}

pub(crate) fn vk_name(vk: u8) -> String {
    if vk == darner::WHEEL_UP { return "WheelUp".into(); }
    if vk == darner::WHEEL_DOWN { return "WheelDown".into(); }
    if vk.is_ascii_uppercase() || vk.is_ascii_digit() {
        return (vk as char).to_string();
    }
    match vk {
        0x01 => "Mouse1".to_owned(),
        0x02 => "Mouse2".to_owned(),
        0x04 => "Mouse3".to_owned(),
        0x05 => "Mouse4".to_owned(),
        0x06 => "Mouse5".to_owned(),
        0x20 => "Space".to_owned(),
        0x10 => "Shift".to_owned(),
        0xA0 => "LShift".to_owned(),
        0xA1 => "RShift".to_owned(),
        0x11 => "Ctrl".to_owned(),
        0xA2 => "LCtrl".to_owned(),
        0xA3 => "RCtrl".to_owned(),
        0x12 => "Alt".to_owned(),
        0xA4 => "LAlt".to_owned(),
        0xA5 => "RAlt".to_owned(),
        0x09 => "Tab".to_owned(),
        0x0D => "Enter".to_owned(),
        0x1B => "Esc".to_owned(),
        0x08 => "Backspace".to_owned(),
        0x26 => "Up".to_owned(),
        0x28 => "Down".to_owned(),
        0x25 => "Left".to_owned(),
        0x27 => "Right".to_owned(),
        0x14 => "CapsLock".to_owned(),
        0x2D => "Insert".to_owned(),
        0x2E => "Delete".to_owned(),
        0x24 => "Home".to_owned(),
        0x23 => "End".to_owned(),
        0x21 => "PageUp".to_owned(),
        0x22 => "PageDown".to_owned(),
        0x70..=0x7B => format!("F{}", vk - 0x70 + 1),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x6A => "NumMultiply".to_owned(),
        0x6B => "NumAdd".to_owned(),
        0x6D => "NumSubtract".to_owned(),
        0x6E => "NumDecimal".to_owned(),
        0x6F => "NumDivide".to_owned(),
        0xBD => "Minus".to_owned(),
        0xBB => "Equals".to_owned(),
        0xBC => "Comma".to_owned(),
        0xBE => "Period".to_owned(),
        0xBF => "Slash".to_owned(),
        0xBA => "Semicolon".to_owned(),
        0xDB => "LBracket".to_owned(),
        0xDD => "RBracket".to_owned(),
        0xDC => "Backslash".to_owned(),
        0xC0 => "Grave".to_owned(),
        0xDE => "Quote".to_owned(),
        other => format!("0x{other:02X}"),
    }
}

pub(crate) fn normalize_rebind_vk(vk: u8) -> u8 {
    match vk {
        0xA0 | 0xA1 => 0x10, // LShift / RShift -> Shift
        0xA2 | 0xA3 => 0x11, // LCtrl / RCtrl -> Ctrl
        0xA4 | 0xA5 => 0x12, // LAlt / RAlt -> Alt
        other => other,
    }
}

pub(crate) fn parse_ini_text(text: &str) -> HashMap<String, String> {
    let mut custom = HashMap::new();
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let t = line.split([';', '#']).next().unwrap_or("").trim();
        if t.is_empty() || t.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            let key = k.trim().trim_start_matches('\u{FEFF}').to_ascii_lowercase();
            let val = v.trim().to_owned();
            if !key.is_empty() && !val.is_empty() {
                custom.insert(key, val);
            }
        }
    }
    custom
}

/// The text of the `controls.ini` at `path`, or none when it cannot be read:
/// UTF-16 by its byte order mark (LE or BE), else UTF-8 with any byte that
/// is not (a code page's accented letter in a comment) replaced. The keys
/// and values are ASCII, so no binding is lost to the encoding.
fn read_controls(path: &Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .map(|bytes| decode_controls(&bytes))
}

/// A `controls.ini`'s bytes as text, as [`read_controls`] decodes them.
pub(crate) fn decode_controls(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], word: fn([u8; 2]) -> u16| {
        let words = rest.chunks_exact(2).map(|c| word([c[0], c[1]]));
        char::decode_utf16(words)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect()
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn key_held(keys: &[KeyState], vk: u8) -> bool {
    // `gameinput::host::keys()` intentionally omits generic VK_SHIFT/CONTROL/MENU
    // (0x10..=0x12) and reports left/right virtual keys (0xA0..=0xA5) instead.
    match vk {
        0x10 => keys.iter().any(|k| matches!(k.virtual_key, 0x10 | 0xA0 | 0xA1)),
        0x11 => keys.iter().any(|k| matches!(k.virtual_key, 0x11 | 0xA2 | 0xA3)),
        0x12 => keys.iter().any(|k| matches!(k.virtual_key, 0x12 | 0xA4 | 0xA5)),
        _ => keys.iter().any(|k| k.virtual_key == vk),
    }
}

struct LiveStore {
    path: PathBuf,
    raw_text: String,
    entries: HashMap<String, String>,
    bindings: Arc<Bindings>,
    sens: f32,
    invert_y: bool,
    wheel_invert: bool,
    linear_look: bool,
    vehicle_auto_center: AutoCenterMode,
    keyboard_driving: bool,
    lmb_melee: LmbMelee,
    enabled: bool,
    profile: Profile,
}

/// The places a `controls.ini` is looked for, in order: `searched` (the
/// environment's, the Darner folder's, the folder of `darner.exe`, the working
/// folder), then the folder of the title's `settings.ini` (its data folder,
/// by `DARNER_DATA_DIR` or in the user's folder), each place once (the folder
/// of `darner.exe` is often the working folder).
/// The first of `candidates` that can be read, with its text (an empty
/// file counts: it is the user's, and says "no custom keys"); and the
/// places tried, in order, up to and with it.
fn first_controls(candidates: &[PathBuf]) -> (Option<(PathBuf, String)>, Vec<String>) {
    let mut tried = Vec::new();
    for path in candidates {
        tried.push(path.display().to_string());
        if let Some(text) = read_controls(path) {
            return (Some((path.clone(), text)), tried);
        }
    }
    (None, tried)
}

fn controls_candidates(mut searched: Vec<PathBuf>, settings: &std::path::Path) -> Vec<PathBuf> {
    if let Some(dir) = settings.parent().filter(|d| !d.as_os_str().is_empty()) {
        searched.push(dir.join("controls.ini"));
    }
    let mut seen = std::collections::HashSet::new();
    searched.retain(|p| seen.insert(place_key(p)));
    searched
}

/// What makes two candidate paths one place on Windows: its paths ignore
/// case and take either slash, so `C:\Games\Darner` and `c:/games/darner` name
/// the same folder.
fn place_key(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn default_controls_save_path() -> PathBuf {
    if let Ok(explicit) = std::env::var("DARNER_CONTROLS_INI") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin) = exe.parent() {
            if bin
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("bin"))
                && let Some(root) = bin.parent()
            {
                return root.join("controls.ini");
            }
            return bin.join("controls.ini");
        }
    }
    PathBuf::from("controls.ini")
}

/// The walk keys: `walk` in controls.ini, else `DARNER_WALK_KEY`, else none.
fn walk_keys(custom: &HashMap<String, String>) -> Vec<u8> {
    let raw = custom
        .get("walk")
        .cloned()
        .or_else(|| std::env::var("DARNER_WALK_KEY").ok())
        .unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("unbound")
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    for part in trimmed.split(',') {
        if let Some(vk) = parse_vk(part.trim())
            && !out.contains(&vk)
        {
            out.push(vk);
        }
    }
    out
}

fn key_list(custom: &HashMap<String, String>, names: &[&str], default: u8) -> Vec<u8> {
    for &name in names {
        if let Some(raw) = custom.get(name) {
            let trimmed = raw.trim();
            if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("unbound") {
                return Vec::new();
            }
            let mut parsed = Vec::new();
            for part in trimmed.split(',') {
                if let Some(vk) = parse_vk(part.trim())
                    && !parsed.contains(&vk)
                {
                    parsed.push(vk);
                }
            }
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }
    vec![default]
}

/// The letters written as key values in `controls.ini` (bit 0 = A .. bit 25 = Z).
fn printed_letters(custom: &HashMap<String, String>) -> u32 {
    custom
        .values()
        .flat_map(|v| v.split(','))
        .filter_map(|part| parse_vk(part.trim()))
        .filter(u8::is_ascii_uppercase)
        .fold(0, |bits, vk| bits | 1 << (vk - b'A'))
}

fn build_bindings(custom: &HashMap<String, String>) -> Bindings {
    let key_for = |names: &[&str], default: u8| -> Vec<u8> {
        for &name in names {
            if let Some(raw) = custom.get(name) {
                let trimmed = raw.trim();
                if trimmed.eq_ignore_ascii_case("none")
                    || trimmed.eq_ignore_ascii_case("unbound")
                {
                    return Vec::new();
                }
                let parsed: Vec<u8> = trimmed
                    .split(',')
                    .filter_map(|part| parse_vk(part.trim()))
                    .collect();
                if !parsed.is_empty() {
                    return parsed;
                }
            }
        }
        vec![default]
    };

    // Supports both darner controls.ini names (sprint, jump, enter_vehicle, ...)
    // and Darner bindings.ini names (A, X, Y, B, LB, RB, LS, RS, Menu, View, DpadUp, MoveUp, ...),
    // including comma-separated multi-key binds (e.g. `A = Shift, Enter`).
    let mut buttons: Vec<(u8, u32)> = Vec::new();
    let mut push_bind = |names: &[&str], default: u8, bit: u32| {
        for vk in key_for(names, default) {
            buttons.push((vk, bit));
        }
    };
    push_bind(&["menu", "start"], 0x1B, MENU);
    push_bind(&["pause"], b'P', MENU);
    push_bind(&["view", "back", "select"], b'V', VIEW);
    push_bind(&["map"], b'M', MENU);
    push_bind(&["a", "sprint"], 0x10, A);
    push_bind(&["confirm"], 0x0D, A);
    push_bind(&["x", "jump"], 0x20, X);
    push_bind(&["b", "reload"], b'R', B);
    push_bind(&["cancel"], 0x08, B);
    push_bind(&["y", "enter_vehicle"], b'F', Y);
    push_bind(&["interact"], b'E', RIGHT);
    push_bind(&["lb", "weapon_wheel"], 0x09, LEFT_SHOULDER);
    push_bind(&["rb", "cover"], b'Q', RIGHT_SHOULDER);
    push_bind(&["ls", "crouch"], 0x11, LEFT_STICK);
    push_bind(&["rs", "look_behind"], b'C', RIGHT_STICK);
    push_bind(&["dpadup", "dpad_up"], 0x26, UP);
    push_bind(&["dpaddown", "dpad_down"], 0x28, DOWN);
    push_bind(&["dpadleft", "dpad_left"], 0x25, LEFT);
    push_bind(&["dpadright", "dpad_right"], 0x27, RIGHT);
    // `melee`: more keys for X beside jump's, none by default.
    for vk in key_for(&["melee"], 0) {
        if vk != 0 {
            buttons.push((vk, X));
        }
    }
    buttons.push((b'1', UP));
    buttons.push((b'2', DOWN));
    buttons.push((b'3', LEFT));
    buttons.push((b'4', RIGHT));

    let single_key = |names: &[&str], default: u8| -> u8 {
        for &name in names {
            if let Some(raw) = custom.get(name) {
                let trimmed = raw.trim();
                if trimmed.eq_ignore_ascii_case("none")
                    || trimmed.eq_ignore_ascii_case("unbound")
                {
                    return 0;
                }
                if let Some(vk) = trimmed.split(',').find_map(|part| parse_vk(part.trim())) {
                    return vk;
                }
            }
        }
        default
    };

    // Keys that are unbound unless the file names them.
    let optional_keys = |names: &[&str]| -> Vec<u8> {
        key_for(names, 0).into_iter().filter(|&vk| vk != 0).collect()
    };

    let darner = (custom.get("profile").and_then(|v| Profile::parse(v)) == Some(Profile::Darner))
        .then(|| darner::Bindings::new(
            key_for(&["lt", "aim_key"], 0x02),
            key_for(&["rt", "shoot_key"], 0x01),
        ));
    Bindings {
        printed: printed_letters(custom),
        buttons,
        look: [
            key_for(&["look_up", "lookup"], b'I'),
            key_for(&["look_down", "lookdown"], b'K'),
            key_for(&["look_left", "lookleft"], b'J'),
            key_for(&["look_right", "lookright"], b'L'),
        ],
        darner,
        focus_vks: key_for(&["focus"], 0x14),
        left_trigger_vk: single_key(&["lt", "aim_key"], b'Z'),
        right_trigger_vk: single_key(&["rt", "shoot_key"], b'X'),
        move_up: key_list(custom, &["moveup", "move_up"], b'W'),
        move_down: key_list(custom, &["movedown", "move_down"], b'S'),
        move_left: key_list(custom, &["moveleft", "move_left"], b'A'),
        move_right: key_list(custom, &["moveright", "move_right"], b'D'),
        handbrake_vk: single_key(&["handbrake", "driverhandbrake"], 0x20),
        right_stick_mouse_vk: single_key(&["rightstickmouse", "right_stick_mouse"], 0x12),
        walk_vks: walk_keys(custom),
        horn_vks: optional_keys(&["horn"]),
        nitrous_vks: optional_keys(&["nitrous", "n2o", "nitro"]),
        radio_vks: optional_keys(&["radio_wheel"]),
        headlights_vks: optional_keys(&["headlights"]),
        screenshot_vks: key_for(&["screenshot", "screen_shot"], 0x7B).into_iter().filter(|&vk| vk != 0).collect(),
        left_drag_vks: optional_keys(&["left_stick_drag"]),
        right_drag_vks: optional_keys(&["right_stick_drag"]),
        flight: FlightBinds {
            throttle_up: optional_keys(&["flight_throttle_up", "flightthrottleup"]),
            throttle_down: optional_keys(&["flight_throttle_down", "flightthrottledown"]),
            yaw_left: optional_keys(&["flight_yaw_left", "flightyawleft"]),
            yaw_right: optional_keys(&["flight_yaw_right", "flightyawright"]),
            pitch_down: optional_keys(&["flight_pitch_down", "flightpitchdown"]),
            pitch_up: optional_keys(&["flight_pitch_up", "flightpitchup"]),
            roll_left: optional_keys(&["flight_roll_left", "flightrollleft"]),
            roll_right: optional_keys(&["flight_roll_right", "flightrollright"]),
            fire: optional_keys(&["flight_fire", "flightfire"]),
            gear: optional_keys(&["flight_gear", "flightgear"]),
        },
        strength: [
            optional_keys(&["trigger_strength_up"]),
            optional_keys(&["trigger_strength_down"]),
            optional_keys(&["lt_strength_up"]),
            optional_keys(&["lt_strength_down"]),
            optional_keys(&["rt_strength_up"]),
            optional_keys(&["rt_strength_down"]),
        ],
        actions: actions::GAME_ACTIONS.iter()
            .map(|a| optional_keys(&std::iter::once(a.key).chain(a.aliases.iter().copied()).collect::<Vec<_>>()))
            .collect(),
        direct: direct::rows_keys(|names, default| key_for(names, default)),
    }
}

/// Updates `key = value` inside an INI text in place while preserving comments,
/// sections, and unrelated lines. Removes duplicate `aliases` so old alias keys
/// cannot shadow a newly edited value.
fn upsert_ini_key(text: &str, key: &str, aliases: &[&str], value: &str) -> String {
    let matches_target = |k: &str| -> bool {
        k.eq_ignore_ascii_case(key) || aliases.iter().any(|a| k.eq_ignore_ascii_case(a))
    };
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out_lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for raw_line in text.trim_start_matches('\u{FEFF}').lines() {
        let trimmed = raw_line.trim();
        let code = trimmed.split([';', '#']).next().unwrap_or("").trim();
        if !code.is_empty()
            && !code.starts_with('[')
            && let Some((lhs, _)) = code.split_once('=')
            && matches_target(lhs.trim())
        {
            if !replaced {
                out_lines.push(format!("{key} = {value}"));
                replaced = true;
            }
            continue;
        }
        out_lines.push(raw_line.to_owned());
    }
    if !replaced {
        if out_lines.is_empty() {
            out_lines.push("# Mouse & Keyboard controls for darner (editable live via F10 -> Controls)".to_owned());
        }
        out_lines.push(format!("{key} = {value}"));
    }
    let mut joined = String::new();
    if text.starts_with('\u{FEFF}') { joined.push('\u{FEFF}'); }
    joined.push_str(&out_lines.join(eol));
    joined.push_str(eol);
    joined
}

fn save_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("ini.new");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

fn sync_atomics(s: &LiveStore) {
    DARNER_LAYOUT.store(s.profile == Profile::Darner, Ordering::Relaxed);
    WHEEL_BOUND.store(wheel_bound_bits(&s.entries), Ordering::Relaxed);
    darner_gpu::overlay::perf::reserve_f9(s.profile == Profile::Darner && mnk_under(controls_mode(), s.enabled));
    SENS_BITS.store(s.sens.to_bits(), Ordering::Relaxed);
    INVERT_Y.store(s.invert_y, Ordering::Relaxed);
    WHEEL_INVERT.store(s.wheel_invert, Ordering::Relaxed);
    LINEAR_LOOK.store(s.linear_look, Ordering::Relaxed);
    VEHICLE_AUTO_CENTER_MODE.store(s.vehicle_auto_center as u8, Ordering::Relaxed);
    crate::vehicle::set_auto_center_mode(s.vehicle_auto_center);
    KEYBOARD_DRIVING.store(s.keyboard_driving, Ordering::Relaxed);
    LMB_MELEE.store(s.lmb_melee as u8, Ordering::Relaxed);
    MNK_LIVE_ENABLED.store(s.enabled, Ordering::Relaxed);
    super::strength::sync(|key| s.entries.get(key).cloned());
    super::vibration::sync(|key| s.entries.get(key).cloned());
    // F1 > Controls > MAP CONTROLLER BUTTONS: a generic pad's buttons (`super::generic`).
    super::generic::set_mapped(s.entries.get(PAD_BUTTONS_KEY).map(String::as_str));
    CONFIG_REV.fetch_add(1, Ordering::Release);
    STORE_INIT.store(true, Ordering::Release);
}

fn store() -> &'static Mutex<LiveStore> {
    static STORE: OnceLock<Mutex<LiveStore>> = OnceLock::new();
    STORE.get_or_init(|| {
        let mut sens = std::env::var("DARNER_MOUSE_SENS")
            .or_else(|_| std::env::var("DARNER_MOUSE_SENS"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| if v <= 0.05 { v / 0.0015 } else { v })
            .unwrap_or(1.0);
        let mut invert_y = std::env::var("DARNER_MOUSE_INVERT_Y")
            .or_else(|_| std::env::var("DARNER_MOUSE_INVERT_Y"))
            .is_ok_and(|v| v.trim() == "1");
        let mut wheel_inv = std::env::var("DARNER_WHEEL_SCROLL_INVERT")
            .or_else(|_| std::env::var("DARNER_WHEEL_SCROLL_INVERT"))
            .is_ok_and(|v| v.trim() == "1");
        let mut linear_look = linear_look_wanted(std::env::var("DARNER_MOUSE_LINEAR_LOOK").ok().as_deref());
        let mut auto_center = std::env::var("DARNER_VEHICLE_AUTO_CENTER")
            .or_else(|_| std::env::var("DARNER_VEHICLE_AUTO_CENTER"))
            .ok()
            .and_then(|v| AutoCenterMode::parse(&v))
            .unwrap_or(AutoCenterMode::On);
        // Off unless asked for: with it off the cursor is never captured. This is
        // the switch CONTROLS' Auto follows; Mouse and keyboard and the pads decide
        // over it at each use (`mnk_under`), so CONTROLS can change at run time.
        let mut enabled = false;

        let mut custom: HashMap<String, String> = HashMap::new();
        let mut raw_text = String::new();
        let mut loaded_path: Option<PathBuf> = None;
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(explicit) = std::env::var("DARNER_CONTROLS_INI") {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                candidates.push(PathBuf::from(trimmed));
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(root) = exe.parent().and_then(|p| p.parent()) {
                candidates.push(root.join("controls.ini"));
                candidates.push(root.join("data").join("7952987A").join("controls.ini"));
            }
            if let Some(bin) = exe.parent() {
                candidates.push(bin.join("controls.ini"));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("controls.ini"));
        }
        let candidates = controls_candidates(candidates, &crate::runtime::title().settings_file());
        let (found, tried) = first_controls(&candidates);
        if let Some((path, text)) = found {
            custom = parse_ini_text(&text);
            raw_text = text;
            tracing::info!(
                path = %path.display(),
                entries = custom.len(),
                "loaded custom controls.ini"
            );
            loaded_path = Some(path);
        }
        if loaded_path.is_none() {
            apply_profile_to(&mut raw_text, &mut custom, Profile::Darner);
            if let Some(text) = darner::read_legacy() {
                darner::import_legacy(&text, &mut raw_text, &mut custom);
                if std::env::var_os("DARNER_MOUSE_SENS").is_none()
                    && let Some(sens) = darner::legacy_sensitivity(&text)
                {
                    let value = sens.to_string();
                    raw_text = upsert_ini_key(&raw_text, "sensitivity", &[], &value);
                    custom.insert("sensitivity".into(), value);
                }
            }
            tracing::debug!(
                searched = %tried.join("; "),
                "no controls.ini found (default keybinds in use). To customise keys, copy controls.example.ini to controls.ini in your Darner folder (next to options.ini), or set DARNER_CONTROLS_INI to its full path"
            );
        }

        if let Some(v) = custom
            .get("sensitivity")
            .or_else(|| custom.get("mouse_sensitivity"))
            .and_then(|s| s.parse::<f32>().ok())
        {
            if v.is_finite() && v >= 0.01 {
                sens = v;
            }
        }
        if let Some(v) = custom.get("invert_y") {
            invert_y = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
        }
        if let Some(v) = custom.get("wheel_invert") {
            wheel_inv = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
        }
        if let Some(v) = custom.get("mouse_linear_look") {
            linear_look = linear_look_wanted(Some(v));
        }
        if let Some(v) = custom.get("vehicle_auto_center")
            && let Some(mode) = AutoCenterMode::parse(v)
        {
            auto_center = mode;
        }
        if let Some(v) = custom.get("enabled") {
            enabled = !(v == "0" || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off"));
        }
        // Darner's MOUSE AND KEYBOARD switch (`DARNER_MNK`): before the file.
        if let Some(on) = mnk_switch(std::env::var("DARNER_MNK").ok().as_deref()) {
            enabled = on;
        }
        let profile = load_profile(&mut raw_text, &mut custom);
        let on_off = |v: &str| v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
        if profile == Profile::Darner && controls_mode() != ControlsMode::Pad && !custom.contains_key("vehicle_auto_center")
            && std::env::var_os("DARNER_VEHICLE_AUTO_CENTER").is_none()
        {
            auto_center = AutoCenterMode::Off;
        }
        let keyboard_driving = if let Some(v) = custom.get("keyboard_driving") {
            on_off(v)
        } else if let Ok(v) = std::env::var("DARNER_KEYBOARD_DRIVING") {
            v.trim() == "1"
        } else {
            // Preserve the resolved option if the user later changes profile or rebinds a key.
            let on = matches!(profile, Profile::Darner | Profile::Classic);
            let value = if on { "1" } else { "0" };
            custom.insert("keyboard_driving".to_owned(), value.to_owned());
            raw_text = upsert_ini_key(&raw_text, "keyboard_driving", &[], value);
            on
        };
        let env_f32 = |name: &str| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
        };
        let lmb_melee = custom
            .get("lmb_melee")
            .and_then(|v| LmbMelee::parse(v))
            .or_else(|| std::env::var("DARNER_LMB_MELEE").ok().and_then(|v| LmbMelee::parse(&v)))
            .unwrap_or_default();
        let ads_sens = custom
            .get("ads_sensitivity")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .or_else(|| env_f32("DARNER_ADS_SENS"))
            .unwrap_or(1.0)
            .clamp(0.1, 2.0);
        let walk_scale = custom
            .get("walk_scale")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .or_else(|| env_f32("DARNER_WALK_SCALE"))
            .unwrap_or(DEFAULT_WALK_SCALE)
            .clamp(0.1, 0.95);
        let flight_mouse = custom
            .get("flight_mouse")
            .map(|v| on_off(v))
            .unwrap_or_else(|| std::env::var("DARNER_FLIGHT_MOUSE").is_ok_and(|v| on_off(v.trim())));
        let drag_range = custom
            .get("stick_drag_range")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .or_else(|| env_f32("DARNER_STICK_DRAG_RANGE"))
            .unwrap_or(DEFAULT_DRAG_RANGE)
            .clamp(50.0, 5000.0);
        FLIGHT_MOUSE.store(flight_mouse, Ordering::Relaxed);
        DRAG_RANGE_BITS.store(drag_range.to_bits(), Ordering::Relaxed);
        ADS_SENS_BITS.store(ads_sens.to_bits(), Ordering::Relaxed);
        WALK_SCALE_BITS.store(walk_scale.to_bits(), Ordering::Relaxed);

        let bindings = Arc::new(build_bindings(&custom));
        if lmb_melee != LmbMelee::Off || ads_sens != 1.0 || !bindings.walk_vks.is_empty() {
            tracing::info!(
                ?lmb_melee,
                ads_sensitivity = ads_sens,
                walk_keys = ?bindings.walk_vks.iter().map(|&vk| vk_name(vk)).collect::<Vec<_>>(),
                walk_scale,
                "mouse & keyboard extras on"
            );
        }
        if bindings.flight.any() || !bindings.left_drag_vks.is_empty() || !bindings.right_drag_vks.is_empty() {
            let names = |vks: &[u8]| vks.iter().map(|&vk| vk_name(vk)).collect::<Vec<_>>();
            tracing::info!(
                left_stick_drag = ?names(&bindings.left_drag_vks),
                right_stick_drag = ?names(&bindings.right_drag_vks),
                stick_drag_range = drag_range,
                flight_keys = bindings.flight.any(),
                flight_mouse,
                "mouse & keyboard: puzzle drag / pilot-seat flight keys"
            );
        }
        tracing::info!(
            sensitivity = sens,
            invert_y,
            wheel_invert = wheel_inv,
            mouse_linear_look = linear_look,
            binds = bindings.buttons.len(),
            profile = profile.as_str(),
            "mouse & keyboard config ready"
        );

        let live = LiveStore {
            path: loaded_path.unwrap_or_else(default_controls_save_path),
            raw_text,
            entries: custom,
            bindings,
            sens,
            invert_y,
            wheel_invert: wheel_inv,
            linear_look,
            vehicle_auto_center: auto_center,
            keyboard_driving,
            lmb_melee,
            enabled,
            profile,
        };
        sync_atomics(&live);
        Mutex::new(live)
    })
}

/// Returns the active bindings snapshot (cached per thread via `CONFIG_REV` so
/// the 8 ms poll never contends on `store()` unless settings were edited).
fn load_config() -> Arc<Bindings> {
    if !STORE_INIT.load(Ordering::Acquire) {
        let _ = store();
    }
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(u64, Arc<Bindings>)>> = const { std::cell::RefCell::new(None) };
    }
    let rev = CONFIG_REV.load(Ordering::Acquire);
    CACHE.with(|cell| {
        if let Some((cached_rev, ref b)) = *cell.borrow()
            && cached_rev == rev
        {
            return Arc::clone(b);
        }
        let guard = store().lock().unwrap_or_else(|e| e.into_inner());
        let b = Arc::clone(&guard.bindings);
        let cur_rev = CONFIG_REV.load(Ordering::Acquire);
        drop(guard);
        *cell.borrow_mut() = Some((cur_rev, Arc::clone(&b)));
        b
    })
}

fn mutate_and_save(f: impl FnOnce(&mut LiveStore)) -> Result<PathBuf, String> {
    let mut guard = store().lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard);
    guard.bindings = Arc::new(build_bindings(&guard.entries));
    sync_atomics(&guard);
    save_atomic(&guard.path, &guard.raw_text)
        .map(|()| guard.path.clone())
        .map_err(|e| e.to_string())
}

pub(crate) fn controls_path() -> PathBuf {
    store().lock().unwrap_or_else(|e| e.into_inner()).path.clone()
}

pub(crate) fn set_capturing_rebind(capturing: bool) {
    REBIND_CAPTURING.store(capturing, Ordering::Relaxed);
    REBIND_MOUSE_VK.store(0, Ordering::Relaxed);
}

pub(crate) fn take_rebind_mouse_vk() -> Option<u8> {
    match REBIND_MOUSE_VK.swap(0, Ordering::Relaxed) {
        0 => None,
        vk => Some(vk),
    }
}

pub(crate) fn live_enabled() -> bool {
    mnk_enabled()
}

pub(crate) fn set_live_enabled(on: bool) -> Result<PathBuf, String> {
    if controls_mode() == ControlsMode::Pad {
        return Err("fixed by DARNER_CONTROLS=pad".to_owned());
    }
    mutate_and_save(|s| {
        s.enabled = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("enabled".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "enabled", &[], val);
    })
}

pub(crate) fn set_sensitivity(sens: f32) -> Result<PathBuf, String> {
    let clamped = sens.clamp(MIN_SENS, MAX_SENS);
    mutate_and_save(|s| {
        s.sens = clamped;
        let val = format!("{clamped:.2}");
        s.entries.insert("sensitivity".to_owned(), val.clone());
        s.entries.remove("mouse_sensitivity");
        s.raw_text = upsert_ini_key(&s.raw_text, "sensitivity", &["mouse_sensitivity"], &val);
    })
}

pub(crate) fn adjust_sensitivity(factor: f32) -> f32 {
    let cur = look_sensitivity();
    let next = (cur * factor).clamp(MIN_SENS, MAX_SENS);
    let _ = set_sensitivity(next);
    next
}

pub(crate) fn set_invert_y(on: bool) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.invert_y = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("invert_y".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "invert_y", &[], val);
    })
}

pub(crate) fn wheel_invert() -> bool {
    let _ = load_config();
    WHEEL_INVERT.load(Ordering::Relaxed)
}

/// `DARNER_MOUSE_LINEAR_LOOK` / `mouse_linear_look`: on unless `0`, `off`, `false` or `no`.
fn linear_look_wanted(value: Option<&str>) -> bool {
    value.is_none_or(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// No stick acceleration for mouse (F1 > Controls; `crate::mousehook::linearlook`).
pub(crate) fn linear_look() -> bool {
    let _ = load_config();
    LINEAR_LOOK.load(Ordering::Relaxed)
}

/// The same switch, without reading `controls.ini` first: for the camera thread, after the
/// file was read once (the switch stays on, its default, until then).
pub(crate) fn linear_look_now() -> bool {
    LINEAR_LOOK.load(Ordering::Relaxed)
}

pub(crate) fn set_linear_look(on: bool) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.linear_look = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("mouse_linear_look".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "mouse_linear_look", &[], val);
    })
}

pub(crate) fn set_wheel_invert(on: bool) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.wheel_invert = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("wheel_invert".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "wheel_invert", &[], val);
    })
}

/// `controls.ini`'s key for a generic pad's buttons mapped in F1, in the
/// order of `DARNER_PAD_BUTTONS`.
pub(crate) const PAD_BUTTONS_KEY: &str = "pad_buttons";

/// Reads `controls.ini` if it has not been yet.
pub(super) fn load_store() {
    let _ = store();
}

/// Keeps (or with `None` takes out) the generic pad buttons mapped in F1;
/// they apply to the next report.
pub(crate) fn set_pad_buttons(text: Option<&str>) -> Result<PathBuf, String> {
    mutate_and_save(|s| match text {
        Some(val) => {
            s.entries.insert(PAD_BUTTONS_KEY.to_owned(), val.to_owned());
            s.raw_text = upsert_ini_key(&s.raw_text, PAD_BUTTONS_KEY, &[], val);
        }
        None => {
            s.entries.remove(PAD_BUTTONS_KEY);
            s.raw_text = remove_ini_keys(&s.raw_text, &[PAD_BUTTONS_KEY]);
        }
    })
}

/// Keeps a key press strength option (`super::strength`: `lt_strength`,
/// `rt_strength`, `strength_step`) as a percentage; full strengths and the
/// default step are taken out of the file.
pub(crate) fn set_strength_option(key: &str, percent: f32) -> Result<PathBuf, String> {
    use super::strength;
    let default = if key == strength::STEP_KEY { strength::DEFAULT_STEP } else { strength::FULL };
    mutate_and_save(|s| {
        if percent == default {
            s.entries.remove(key);
            s.raw_text = remove_ini_keys(&s.raw_text, &[key]);
        } else {
            let val = strength::text(percent);
            s.entries.insert(key.to_owned(), val.clone());
            s.raw_text = upsert_ini_key(&s.raw_text, key, &[], &val);
        }
    })
}

/// Keeps a VIBRATION option (`super::vibration`): a strength as a percentage
/// (`vibration_strength`, `trigger_vibration_strength`) or a switch (`0` /
/// `1`); default values (100 %, on) are taken out of the file.
pub(crate) fn set_vibration_option(key: &str, value: &str) -> Result<PathBuf, String> {
    mutate_and_save(|s| keep_vibration_option(s, key, value))
}

fn keep_vibration_option(s: &mut LiveStore, key: &str, value: &str) {
    use super::vibration;
    let kept = if vibration::source_of(key).is_some() {
        if vibration::parse_switch(value).unwrap_or(true) { None } else { Some("0".to_owned()) }
    } else {
        let percent = vibration::parse(value).unwrap_or(vibration::FULL);
        (percent < vibration::FULL).then(|| vibration::text(percent))
    };
    match kept {
        None => {
            s.entries.remove(key);
            s.raw_text = remove_ini_keys(&s.raw_text, &[key]);
        }
        Some(val) => {
            s.entries.insert(key.to_owned(), val.clone());
            s.raw_text = upsert_ini_key(&s.raw_text, key, &[], &val);
        }
    }
}

/// The screenshot key(s) bound in `controls.ini` (`screenshot`, F12 by default).
pub(crate) fn screenshot_keys() -> Vec<u8> {
    load_config().screenshot_vks.clone()
}

/// Reads `controls.ini` once, for what the pads' rumble takes from it
/// (`super::vibration`) when nothing else read it yet.
pub(crate) fn ensure_loaded() {
    if !STORE_INIT.load(Ordering::Acquire) {
        let _ = store();
    }
}

/// The step keys' poll: on a fresh press both strengths move by the step, the
/// note goes up, and the new values are kept (off the poll's thread).
fn step_strength(cfg: &Bindings, keys: &[KeyState], mb: u32) {
    if cfg.strength.iter().all(Vec::is_empty) {
        return;
    }
    let held = |i: usize| any_bound_vk_held(keys, mb, &cfg.strength[i]);
    let Some((lt, rt)) = super::strength::poll([(held(0), held(1)), (held(2), held(3)), (held(4), held(5))]) else {
        return;
    };
    darner_gpu::overlay::display::toast(&super::strength::note(lt, rt));
    tracing::info!(lt, rt, "mouse: trigger key strength stepped");
    let _ = std::thread::Builder::new().name("darner-strength".into()).spawn(move || {
        for (key, value) in [(super::strength::LT_KEY, lt), (super::strength::RT_KEY, rt)] {
            if let Err(e) = set_strength_option(key, value) {
                tracing::warn!("controls.ini not written ({e})");
            }
        }
    });
}

pub(crate) fn set_vehicle_auto_center_mode(mode: AutoCenterMode) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.vehicle_auto_center = mode;
        let val = mode.ini_value();
        s.entries
            .insert("vehicle_auto_center".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "vehicle_auto_center", &[], val);
    })
}

pub(crate) fn set_lmb_melee(mode: LmbMelee) -> Result<PathBuf, String> {
    let value = mode.ini_value();
    mutate_and_save(|s| {
        s.lmb_melee = mode;
        s.entries.insert("lmb_melee".to_owned(), value.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "lmb_melee", &[], value);
    })
}

/// Saves whether W/S should drive the vehicle throttle and brake. The hook
/// reads this preference at title startup, so the setting takes effect after a restart.
pub(crate) fn set_keyboard_driving(on: bool) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.keyboard_driving = on;
        let val = if on { "1" } else { "0" };
        s.entries
            .insert("keyboard_driving".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "keyboard_driving", &[], val);
    })
}

pub(crate) fn format_binding(control_key: &str) -> String {
    let guard = store().lock().unwrap_or_else(|e| e.into_inner());
    shown_binding(&guard.entries, &guard.bindings.walk_vks, control_key)
}

/// A control's keys as `entries` (a `controls.ini`'s) give them: key names joined
/// by `, `, `(unbound)`, or `(unknown)` for a key that is not a control.
fn shown_binding(entries: &HashMap<String, String>, walk_vks: &[u8], control_key: &str) -> String {
    let Some(meta) = CONTROLS.iter().find(|m| m.key == control_key) else {
        return "(unknown)".to_owned();
    };
    let lookup = std::iter::once(meta.key)
        .chain(meta.aliases.iter().copied())
        .find_map(|k| entries.get(k));
    match lookup {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("unbound") {
                "(unbound)".to_owned()
            } else {
                let names: Vec<String> = trimmed
                    .split(',')
                    .filter_map(|p| parse_vk(p.trim()).map(vk_name))
                    .collect();
                if names.is_empty() {
                    meta.default_text.to_owned()
                } else {
                    names.join(", ")
                }
            }
        }
        None if meta.key == "walk" => {
            let names: Vec<String> = walk_vks.iter().map(|&vk| vk_name(vk)).collect();
            if names.is_empty() { "(unbound)".to_owned() } else { names.join(", ") }
        }
        None if meta.default_text == "none" => "(unbound)".to_owned(),
        None => meta.default_text.to_owned(),
    }
}

pub(crate) fn rebind_control(control_key: &str, raw_vk: u8) -> Result<(String, PathBuf), String> {
    let meta = CONTROLS
        .iter()
        .find(|m| m.key == control_key)
        .ok_or_else(|| format!("unknown control: {control_key}"))?;
    let vk = normalize_rebind_vk(raw_vk);
    let name = vk_name(vk);
    // The control's other keys stay: only its first key is replaced (cover's
    // "Q, MOUSE3" rebound to E is "E, MOUSE3"), and a key it has already changes nothing.
    let text = rebound_text(binding_text(control_key).as_deref().unwrap_or("none"), &name);
    let path = mutate_and_save(|s| {
        for &alias in meta.aliases {
            s.entries.remove(alias);
        }
        s.entries.insert(meta.key.to_owned(), text.clone());
        s.raw_text = upsert_ini_key(&s.raw_text, meta.key, meta.aliases, &text);
        mark_custom(s);
    })?;
    Ok((text, path))
}

/// Adds `raw_vk` to the keys of `control_key` (F1's Right on a key row): the
/// row keeps every key it had, and a key it has already changes nothing.
pub(crate) fn add_control_key(control_key: &str, raw_vk: u8) -> Result<(String, PathBuf), String> {
    let meta = CONTROLS
        .iter()
        .find(|m| m.key == control_key)
        .ok_or_else(|| format!("unknown control: {control_key}"))?;
    let name = vk_name(normalize_rebind_vk(raw_vk));
    let text = added_text(binding_text(control_key).as_deref().unwrap_or("none"), &name);
    let path = mutate_and_save(|s| {
        for &alias in meta.aliases {
            s.entries.remove(alias);
        }
        s.entries.insert(meta.key.to_owned(), text.clone());
        s.raw_text = upsert_ini_key(&s.raw_text, meta.key, meta.aliases, &text);
        mark_custom(s);
    })?;
    Ok((text, path))
}

/// A control's key text with `name` added at the end (unchanged when it has it).
fn added_text(current: &str, name: &str) -> String {
    let mut keys: Vec<&str> =
        current.split(',').map(str::trim).filter(|k| !k.is_empty() && !k.eq_ignore_ascii_case("none")).collect();
    if !keys.iter().any(|k| k.eq_ignore_ascii_case(name)) {
        keys.push(name);
    }
    keys.join(", ")
}

/// The labels of the other key rows that have `raw_vk` too, so F1 can say
/// where else the key works (a key on a game-action row is that row's alone
/// where the action applies).
pub(crate) fn rows_sharing_key(control_key: &str, raw_vk: u8) -> Vec<&'static str> {
    let name = vk_name(normalize_rebind_vk(raw_vk));
    CONTROLS
        .iter()
        .filter(|m| m.key != control_key)
        .filter(|m| {
            binding_text(m.key)
                .is_some_and(|t| t.split(',').map(str::trim).any(|k| k.eq_ignore_ascii_case(&name)))
        })
        .map(|m| m.label)
        .collect()
}

/// A control's key text after a menu rebind to `name`: `current` unchanged when it
/// has `name` already, else `name` in place of its first key, the others kept.
fn rebound_text(current: &str, name: &str) -> String {
    let keys: Vec<&str> = current.split(',').map(str::trim).filter(|k| !k.is_empty() && !k.eq_ignore_ascii_case("none")).collect();
    if keys.iter().any(|k| k.eq_ignore_ascii_case(name)) {
        return keys.join(", ");
    }
    std::iter::once(name).chain(keys.into_iter().skip(1)).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod rebind_tests {
    use super::{added_text, rebound_text, wheel_bound_bits};
    use std::collections::HashMap;

    #[test]
    fn a_rebind_replaces_one_key_and_keeps_the_others() {
        assert_eq!(rebound_text("Q, MOUSE3", "E"), "E, MOUSE3");
        assert_eq!(rebound_text("Q, MOUSE3", "Q"), "Q, MOUSE3");
        assert_eq!(rebound_text("Q, MOUSE3", "MOUSE3"), "Q, MOUSE3");
        assert_eq!(rebound_text("C", "V"), "V");
        assert_eq!(rebound_text("none", "G"), "G");
        assert_eq!(rebound_text("", "G"), "G");
    }

    #[test]
    fn adding_a_key_keeps_every_key_the_row_has() {
        assert_eq!(added_text("Space", "Enter"), "Space, Enter");
        assert_eq!(added_text("Space, Enter", "ENTER"), "Space, Enter");
        assert_eq!(added_text("none", "G"), "G");
        assert_eq!(added_text("", "G"), "G");
    }

    #[test]
    fn wheel_turns_count_only_on_key_rows() {
        let entries = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())).collect()
        };
        assert_eq!(wheel_bound_bits(&entries(&[("reload", "R, WheelUp")])), 1);
        assert_eq!(wheel_bound_bits(&entries(&[("jump", "wheeldown"), ("sprint", "WHEELUP")])), 3);
        assert_eq!(wheel_bound_bits(&entries(&[("wheel_invert", "WheelUp"), ("jump", "Space")])), 0);
    }
}

pub(crate) fn clear_control(control_key: &str) -> Result<PathBuf, String> {
    let meta = CONTROLS
        .iter()
        .find(|m| m.key == control_key)
        .ok_or_else(|| format!("unknown control: {control_key}"))?;
    mutate_and_save(|s| {
        for &alias in meta.aliases {
            s.entries.remove(alias);
        }
        s.entries.insert(meta.key.to_owned(), "none".to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, meta.key, meta.aliases, "none");
        mark_custom(s);
    })
}

/// The key text of a control as the F10 Controls tab has it now, for the
/// settings export: key names joined by `, `, or `none` when unbound.
pub(crate) fn binding_text(control_key: &str) -> Option<String> {
    let shown = format_binding(control_key);
    match shown.as_str() {
        "(unknown)" => None,
        "(unbound)" => Some("none".to_owned()),
        _ => Some(shown),
    }
}

/// A key text from a settings file checked and written the way the file
/// keeps it: each key name known (`none` for unbound), none otherwise.
pub(crate) fn clean_binding(text: &str) -> Option<String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("unbound") {
        return Some("none".to_owned());
    }
    let names: Option<Vec<String>> = t.split(',').map(|p| parse_vk(p.trim()).map(vk_name)).collect();
    names.filter(|n| !n.is_empty()).map(|n| n.join(", "))
}

/// What a settings import changes in `controls.ini` (the F10 Controls tab's
/// own values, each checked by the caller); every part is optional.
#[derive(Default)]
pub(crate) struct ControlsImport {
    pub(crate) profile: Option<Profile>,
    pub(crate) enabled: Option<bool>,
    pub(crate) sensitivity: Option<f32>,
    pub(crate) invert_y: Option<bool>,
    pub(crate) wheel_invert: Option<bool>,
    pub(crate) vehicle_auto_center: Option<AutoCenterMode>,
    pub(crate) keyboard_driving: Option<bool>,
    pub(crate) lmb_melee: Option<LmbMelee>,
    pub(crate) vibration: Vec<(&'static str, String)>,
    /// Control key (`CONTROLS`) and its key text (`clean_binding`'s).
    pub(crate) binds: Vec<(&'static str, String)>,
}

impl ControlsImport {
    /// How many values it sets.
    pub(crate) fn count(&self) -> usize {
        [
            self.profile.is_some(),
            self.enabled.is_some(),
            self.sensitivity.is_some(),
            self.invert_y.is_some(),
            self.wheel_invert.is_some(),
            self.vehicle_auto_center.is_some(),
            self.keyboard_driving.is_some(),
            self.lmb_melee.is_some(),
        ]
        .into_iter()
        .filter(|&b| b)
        .count()
            + self.binds.len()
            + self.vibration.len()
    }
}

/// Applies the import live and saves `controls.ini` once. A profile other
/// than Custom replaces every binding first; the listed bindings come after
/// and make the profile Custom.
pub(crate) fn import_controls(c: &ControlsImport) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        if let Some(p) = c.profile {
            apply_profile_to(&mut s.raw_text, &mut s.entries, p);
            s.profile = p;
        }
        if let Some(on) = c.enabled
            && controls_mode() != ControlsMode::Pad
        {
            s.enabled = on;
            let val = if on { "1" } else { "0" };
            s.entries.insert("enabled".to_owned(), val.to_owned());
            s.raw_text = upsert_ini_key(&s.raw_text, "enabled", &[], val);
        }
        if let Some(sens) = c.sensitivity {
            let clamped = sens.clamp(MIN_SENS, MAX_SENS);
            s.sens = clamped;
            let val = format!("{clamped:.2}");
            s.entries.insert("sensitivity".to_owned(), val.clone());
            s.entries.remove("mouse_sensitivity");
            s.raw_text = upsert_ini_key(&s.raw_text, "sensitivity", &["mouse_sensitivity"], &val);
        }
        if let Some(on) = c.invert_y {
            s.invert_y = on;
            let val = if on { "1" } else { "0" };
            s.entries.insert("invert_y".to_owned(), val.to_owned());
            s.raw_text = upsert_ini_key(&s.raw_text, "invert_y", &[], val);
        }
        if let Some(on) = c.wheel_invert {
            s.wheel_invert = on;
            let val = if on { "1" } else { "0" };
            s.entries.insert("wheel_invert".to_owned(), val.to_owned());
            s.raw_text = upsert_ini_key(&s.raw_text, "wheel_invert", &[], val);
        }
        if let Some(mode) = c.vehicle_auto_center {
            s.vehicle_auto_center = mode;
            let val = mode.ini_value();
            s.entries.insert("vehicle_auto_center".to_owned(), val.to_owned());
            s.raw_text = upsert_ini_key(&s.raw_text, "vehicle_auto_center", &[], val);
        }
        if let Some(on) = c.keyboard_driving {
            s.keyboard_driving = on;
            let val = if on { "1" } else { "0" };
            s.entries.insert("keyboard_driving".to_owned(), val.to_owned());
            s.raw_text = upsert_ini_key(&s.raw_text, "keyboard_driving", &[], val);
        }
        if let Some(mode) = c.lmb_melee {
            s.lmb_melee = mode;
            let value = mode.ini_value();
            s.entries.insert("lmb_melee".to_owned(), value.to_owned());
            s.raw_text = upsert_ini_key(&s.raw_text, "lmb_melee", &[], value);
        }
        for (key, value) in &c.vibration {
            keep_vibration_option(s, key, value);
        }
        for (key, value) in &c.binds {
            let Some(meta) = CONTROLS.iter().find(|m| m.key == *key) else { continue };
            for &alias in meta.aliases {
                s.entries.remove(alias);
            }
            s.entries.insert(meta.key.to_owned(), value.clone());
            s.raw_text = upsert_ini_key(&s.raw_text, meta.key, meta.aliases, value);
        }
        if !c.binds.is_empty() {
            mark_custom(s);
        }
    })
}

/// A keybind preset's bindings put into a `controls.ini`'s text and entries:
/// the layout `profile` first (as choosing it in the menu does), then each
/// control whose keys differ from what that layout gives. When none differ the
/// layout stays as saved; else it is Custom (Darner stays Darner, as a rebind
/// keeps it). `binds` are checked key texts (`clean_binding`'s). Returns the
/// profile the file ends with.
fn apply_keybind_preset_to(
    raw_text: &mut String,
    entries: &mut HashMap<String, String>,
    profile: Profile,
    binds: &[(&'static str, String)],
) -> Profile {
    // Custom starts from no binding keys at all (Modern's), so the file ends with the
    // preset's keys and nothing of what it had.
    apply_profile_to(raw_text, entries, if profile == Profile::Custom { Profile::Modern } else { profile });
    let walk = walk_keys(entries);
    let differ: Vec<&(&'static str, String)> = binds
        .iter()
        .filter(|(key, text)| {
            let shown = shown_binding(entries, &walk, key);
            let now = if shown == "(unbound)" { "none".to_owned() } else { shown };
            now != *text
        })
        .collect();
    for (key, value) in &differ {
        let Some(meta) = CONTROLS.iter().find(|m| m.key == *key) else { continue };
        for &alias in meta.aliases {
            entries.remove(alias);
        }
        entries.insert(meta.key.to_owned(), value.clone());
        *raw_text = upsert_ini_key(raw_text, meta.key, meta.aliases, value);
    }
    let end = if differ.is_empty() || profile == Profile::Darner { profile } else { Profile::Custom };
    entries.insert("profile".to_owned(), end.as_str().to_owned());
    *raw_text = upsert_ini_key(raw_text, "profile", &[], end.as_str());
    end
}

/// Loads a keybind preset live (F1 > Controls > Key bindings > Keybind presets)
/// and saves `controls.ini` once; see [`apply_keybind_preset_to`].
pub(crate) fn apply_keybind_preset(profile: Profile, binds: &[(&'static str, String)]) -> Result<(Profile, PathBuf), String> {
    let mut end = profile;
    let path = mutate_and_save(|s| {
        end = apply_keybind_preset_to(&mut s.raw_text, &mut s.entries, profile, binds);
        s.profile = end;
    })?;
    Ok((end, path))
}

/// Every control's key text as `entries` give them (`binding_text`'s form), for
/// a keybind preset made from a `controls.ini` text (the tests).
#[cfg(test)]
pub(crate) fn binding_texts_of(text: &str) -> Vec<(&'static str, String)> {
    let entries = parse_ini_text(text);
    let walk = walk_keys(&entries);
    CONTROLS
        .iter()
        .map(|m| {
            let shown = shown_binding(&entries, &walk, m.key);
            (m.key, if shown == "(unbound)" { "none".to_owned() } else { shown })
        })
        .collect()
}

/// [`apply_keybind_preset_to`] on a `controls.ini` text, for the tests: the
/// text after and the profile it ends with.
#[cfg(test)]
pub(crate) fn keybind_preset_applied(text: &str, profile: Profile, binds: &[(&'static str, String)]) -> (String, Profile) {
    let mut raw = text.to_owned();
    let mut entries = parse_ini_text(text);
    let end = apply_keybind_preset_to(&mut raw, &mut entries, profile, binds);
    (raw, end)
}

/// The profile a `controls.ini` text names (`profile = ...`), for the tests.
#[cfg(test)]
pub(crate) fn profile_named_in(text: &str) -> Option<Profile> {
    parse_ini_text(text).get("profile").and_then(|v| Profile::parse(v))
}

/// A set of key & mouse bindings the F10 Controls tab can switch between.
///
/// `Modern` is the built-in layout (a file without binding keys); `Classic` is the
/// classic PC action-game layout (`CLASSIC_PRESET`); `Custom` is whatever the file
/// says, and is what any single rebind, clear or hand-edit turns the profile into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Profile {
    Darner,
    Modern,
    Classic,
    Custom,
}

impl Profile {
    pub(crate) const ALL: [Profile; 4] = [Profile::Darner, Profile::Classic, Profile::Modern, Profile::Custom];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Profile::Darner => "darner",
            Profile::Modern => "modern",
            Profile::Classic => "classic",
            Profile::Custom => "custom",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Profile::Darner => "Darner (default)",
            Profile::Modern => "Modern PC",
            Profile::Classic => "Classic PC",
            Profile::Custom => "Custom",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Profile> {
        match text.trim().to_ascii_lowercase().as_str() {
            "modern" | "default" => Some(Profile::Modern),
            "darner" => Some(Profile::Darner),
            "classic" => Some(Profile::Classic),
            "custom" => Some(Profile::Custom),
            _ => None,
        }
    }

    /// The `controls.ini` entries the profile sets (every binding key it does
    /// not list is unbound from the file, i.e. at the built-in default).
    fn preset(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Profile::Darner => darner::PRESET,
            Profile::Classic => CLASSIC_PRESET,
            Profile::Modern | Profile::Custom => &[],
        }
    }
}

/// The Classic PC keyboard layout. The INI names identify the pad buttons,
/// and the title's selected controller scheme determines their actions.
const CLASSIC_PRESET: &[(&str, &str)] = &[
    ("move_up", "W"),
    ("move_down", "S"),
    ("move_left", "A"),
    ("move_right", "D"),
    ("walk", "G"),
    ("sprint", "SHIFT"),
    ("jump", "SPACE, B"),
    ("crouch", "CTRL"),
    ("reload", "BACKSPACE"),
    // F / E -> Y (interact on foot, enter / exit vehicle).
    ("enter_vehicle", "F, E"),
    ("interact", "none"),
    ("weapon_wheel", "TAB"),
    // The middle button can press RB while the other hand holds Tab (LB).
    ("cover", "Q, MOUSE3"),
    ("look_behind", "C"),
    ("focus", "CAPSLOCK"),
    ("confirm", "ENTER"),
    ("cancel", "BACKSPACE"),
    ("view", "V, M"),
    ("menu", "ESC"),
    ("pause", "P"),
    ("map", "none"),
    ("dpad_up", "UP, T"),
    ("dpad_down", "DOWN"),
    ("dpad_left", "LEFT"),
    ("dpad_right", "RIGHT"),
    ("aim_key", "Z"),
    ("shoot_key", "X"),
    ("handbrake", "SPACE"),
    ("right_stick_mouse", "ALT"),
    ("horn", "G"),
    // Q in a vehicle -> D-pad Left (radio on foot; indicator / vehicle menu at the wheel).
    ("radio_wheel", "Q"),
    ("headlights", "H"),
    // Added after the profile shipped (see `PRESET_ADDITIONS`): puzzle drag
    // on the mouse's side buttons, and classic PC flight keys (pilot seat only).
    ("left_stick_drag", "MOUSE4"),
    ("right_stick_drag", "R, MOUSE5"),
    // W/S work the throttle, A/D the rudder. IJKL mirror the numpad pitch and roll
    // so the throttle and stick can be held together on any keyboard.
    ("flight_throttle_up", "W, NUMADD"),
    ("flight_throttle_down", "S, NUMSUBTRACT"),
    ("flight_yaw_left", "A, NUM7"),
    ("flight_yaw_right", "D, NUM9"),
    ("flight_pitch_down", "NUM8, I"),
    ("flight_pitch_up", "NUM5, K"),
    ("flight_roll_left", "NUM4, J"),
    ("flight_roll_right", "NUM6, L"),
    ("flight_fire", "SPACE, NUM0"),
    ("flight_gear", "G"),
];

/// Preset keys added after `profile = classic` files were already written. A
/// file that names the profile but not these keys is still that profile:
/// the missing keys take the preset's value (filled in at load, so the
/// Classic PC profile picks up new bindings without turning Custom).
const PRESET_ADDITIONS: &[&str] = &[
    "left_stick_drag",
    "right_stick_drag",
    "flight_throttle_up",
    "flight_throttle_down",
    "flight_yaw_left",
    "flight_yaw_right",
    "flight_pitch_down",
    "flight_pitch_up",
    "flight_roll_left",
    "flight_roll_right",
    "flight_fire",
    "flight_gear",
];

fn has_binding(entries: &HashMap<String, String>, key: &str) -> bool {
    entries.contains_key(key)
        || CONTROLS.iter().any(|meta| meta.key == key && meta.aliases.iter().any(|alias| entries.contains_key(*alias)))
}

/// `entries` with every [`PRESET_ADDITIONS`] key it lacks set to `p`'s value.
fn with_preset_additions(entries: &HashMap<String, String>, p: Profile) -> HashMap<String, String> {
    let mut filled = entries.clone();
    for &(k, v) in p.preset() {
        if PRESET_ADDITIONS.contains(&k) && !has_binding(entries, k) {
            filled.insert(k.to_owned(), v.to_owned());
        }
    }
    filled
}

/// Every `controls.ini` key (and alias) that binds a key or mouse button.
fn binding_key_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for m in CONTROLS {
        names.push(m.key);
        names.extend(m.aliases.iter().copied());
    }
    names.extend(["melee", "confirm", "cancel", "pause", "map"]);
    names
}

/// `text` without the lines that set any of `names` (comments and the rest stay).
fn remove_ini_keys(text: &str, names: &[&str]) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let kept: Vec<&str> = text
        .trim_start_matches('\u{FEFF}')
        .lines()
        .filter(|raw_line| {
            let code = raw_line.split([';', '#']).next().unwrap_or("").trim();
            if code.is_empty() || code.starts_with('[') {
                return true;
            }
            match code.split_once('=') {
                Some((lhs, _)) => !names.iter().any(|n| lhs.trim().eq_ignore_ascii_case(n)),
                None => true,
            }
        })
        .collect();
    let mut joined = kept.join(eol);
    if !joined.is_empty() {
        joined.push_str(eol);
    }
    joined
}

fn preset_entries(p: Profile) -> HashMap<String, String> {
    p.preset().iter().map(|&(k, v)| (k.to_owned(), v.to_owned())).collect()
}

fn matches_preset(entries: &HashMap<String, String>, p: Profile) -> bool {
    build_bindings(&preset_entries(p)) == build_bindings(&with_preset_additions(entries, p))
}

const PREVIOUS_CLASSIC_FLIGHT: &[(&str, &str)] = &[
    ("flight_throttle_up", "NUMADD"),
    ("flight_throttle_down", "NUMSUBTRACT"),
    ("flight_yaw_left", "Q, NUM7"),
    ("flight_yaw_right", "E, NUM9"),
    ("flight_pitch_down", "W, NUM8"),
    ("flight_pitch_up", "S, NUM5"),
    ("flight_roll_left", "A, NUM4"),
    ("flight_roll_right", "D, NUM6"),
];

const PREVIOUS_CLASSIC_ACTIONS: &[(&str, &str)] = &[
    ("sprint", "SPACE"),
    ("jump", "B"),
    ("crouch", "SHIFT"),
    ("reload", "CTRL"),
];

/// Recognize older stock layouts without treating edited layouts as presets.
fn matches_previous_classic(entries: &HashMap<String, String>) -> bool {
    let filled = with_preset_additions(entries, Profile::Classic);
    let explicit_drag = entries.contains_key("right_stick_drag");
    [&[][..], PREVIOUS_CLASSIC_ACTIONS].into_iter().any(|actions| {
        let mut previous = preset_entries(Profile::Classic);
        previous.extend(actions.iter().map(|&(key, value)| (key.to_owned(), value.to_owned())));
        if build_bindings(&filled) == build_bindings(&previous)
            || matches_classic_before_drag_update(filled.clone(), previous.clone(), explicit_drag)
        {
            return true;
        }

        let mut actual = filled.clone();
        for &(key, value) in PREVIOUS_CLASSIC_FLIGHT {
            previous.insert(key.into(), value.into());
            if !has_binding(entries, key) {
                actual.insert(key.into(), value.into());
            }
        }
        build_bindings(&actual) == build_bindings(&previous)
            || matches_classic_before_drag_update(actual, previous, explicit_drag)
    })
}

fn matches_classic_before_drag_update(
    mut actual: HashMap<String, String>,
    mut previous: HashMap<String, String>,
    explicit_drag: bool,
) -> bool {
    previous.insert("right_stick_drag".into(), "MOUSE5".into());
    if !explicit_drag {
        actual.insert("right_stick_drag".into(), "MOUSE5".into());
    }
    let actual = build_bindings(&actual);
    if actual == build_bindings(&previous) {
        return true;
    }
    previous.insert("cover".into(), "Q".into());
    previous.insert("jump".into(), "MOUSE3, B".into());
    if actual == build_bindings(&previous) {
        return true;
    }
    // Some older files set the same keys in the separate melee entry.
    previous.insert("jump".into(), "none".into());
    previous.insert("melee".into(), "MOUSE3, B".into());
    actual == build_bindings(&previous)
}

/// Read presets by name or exact layout. Keep edited and explicitly custom
/// files as they are. A file with only non-binding options uses Classic PC.
fn infer_profile(entries: &HashMap<String, String>) -> Profile {
    let no_bindings = || !binding_key_names().iter().any(|key| entries.contains_key(*key));
    let classic = || {
        no_bindings()
            || matches_preset(entries, Profile::Classic)
            || matches_previous_classic(entries)
    };
    match entries.get("profile").and_then(|v| Profile::parse(v)) {
        Some(Profile::Darner) => Profile::Darner,
        Some(Profile::Classic) | None if classic() => Profile::Classic,
        Some(Profile::Modern) | None if matches_preset(entries, Profile::Modern) => Profile::Modern,
        _ => Profile::Custom,
    }
}

fn load_profile(raw_text: &mut String, entries: &mut HashMap<String, String>) -> Profile {
    let profile = infer_profile(entries);
    if profile == Profile::Darner {
        for &(key, value) in profile.preset() {
            if !has_binding(entries, key) {
                entries.insert(key.to_owned(), value.to_owned());
                *raw_text = upsert_ini_key(raw_text, key, &[], value);
            }
        }
    } else if profile == Profile::Classic {
        if matches_preset(entries, profile) {
            // Older Classic files may omit the puzzle and flight keys.
            for &(key, value) in profile.preset() {
                if PRESET_ADDITIONS.contains(&key) && !has_binding(entries, key) {
                    entries.insert(key.to_owned(), value.to_owned());
                    *raw_text = upsert_ini_key(raw_text, key, &[], value);
                }
            }
        } else {
            apply_profile_to(raw_text, entries, profile);
        }
    }
    profile
}

fn set_profile_entry(s: &mut LiveStore, p: Profile) {
    s.profile = p;
    s.entries.insert("profile".to_owned(), p.as_str().to_owned());
    s.raw_text = upsert_ini_key(&s.raw_text, "profile", &[], p.as_str());
}

/// Darner retains its driving and mouse rules when a binding is edited.
fn mark_custom(s: &mut LiveStore) {
    if s.profile != Profile::Darner {
        set_profile_entry(s, Profile::Custom);
    }
}

/// Makes `p` the active profile in the file's text and entries: a preset
/// replaces every binding (options such as sensitivity stay), Custom only
/// names the bindings as they are.
fn apply_profile_to(raw_text: &mut String, entries: &mut HashMap<String, String>, p: Profile) {
    if p != Profile::Custom {
        let names = binding_key_names();
        *raw_text = remove_ini_keys(raw_text, &names);
        entries.retain(|k, _| !names.contains(&k.as_str()));
        for &(k, v) in p.preset() {
            entries.insert(k.to_owned(), v.to_owned());
            *raw_text = upsert_ini_key(raw_text, k, &[], v);
        }
    }
    entries.insert("profile".to_owned(), p.as_str().to_owned());
    *raw_text = upsert_ini_key(raw_text, "profile", &[], p.as_str());
}

/// The active profile.
pub(crate) fn profile() -> Profile {
    store().lock().unwrap_or_else(|e| e.into_inner()).profile
}

/// Switches to profile `p` and saves `controls.ini`.
pub(crate) fn set_profile(p: Profile) -> Result<PathBuf, String> {
    let legacy = (p == Profile::Darner).then(darner::read_legacy).flatten();
    mutate_and_save(|s| {
        apply_profile_to(&mut s.raw_text, &mut s.entries, p);
        if let Some(text) = &legacy {
            darner::import_legacy(text, &mut s.raw_text, &mut s.entries);
        }
        s.profile = p;
    })
}

pub(crate) fn supports_binding(profile: Profile, key: &str) -> bool {
    profile != Profile::Darner || darner::PRESET.iter().any(|&(name, _)| name == key)
        // The pilot seat's keys: Darner's layout flies with them too (`apply_flight_overrides`).
        || key.starts_with("flight_")
        || matches!(key, "walk" | "left_stick_drag" | "right_stick_drag" | "trigger_strength_up" | "trigger_strength_down" | "lt_strength_up" | "lt_strength_down" | "rt_strength_up" | "rt_strength_down" | "screenshot")
        || actions::GAME_ACTIONS.iter().any(|a| a.key == key)
}

fn default_controls_ini_text(keyboard_driving: bool) -> String {
    let mut lines = vec![
        "# Mouse & Keyboard controls for darner (editable live via F10 -> Controls)".to_owned(),
        format!("enabled = {}", u8::from(controls_mode() == ControlsMode::Mnk)),
        "sensitivity = 1.00".to_owned(),
        "invert_y = 0".to_owned(),
        "wheel_invert = 0".to_owned(),
        "vehicle_auto_center = 1".to_owned(),
        format!(
            "keyboard_driving = {}",
            if keyboard_driving { "1" } else { "0" }
        ),
    ];
    for m in CONTROLS.iter().filter(|m| m.default_text != "none") {
        lines.push(format!("{} = {}", m.key, m.default_text));
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

pub(crate) fn reset_defaults() -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.keyboard_driving = true;
        s.raw_text = default_controls_ini_text(s.keyboard_driving);
        s.entries = parse_ini_text(&s.raw_text);
        s.sens = 1.0;
        s.invert_y = false;
        s.wheel_invert = false;
        s.linear_look = true;
        s.lmb_melee = LmbMelee::Off;
        s.vehicle_auto_center = AutoCenterMode::Off;
        s.raw_text = upsert_ini_key(&s.raw_text, "vehicle_auto_center", &[], "0");
        s.entries.insert("vehicle_auto_center".into(), "0".into());
        s.enabled = controls_mode() == ControlsMode::Mnk;
        apply_profile_to(&mut s.raw_text, &mut s.entries, Profile::Darner);
        s.profile = Profile::Darner;
    })
}

/// The keys mouse & keyboard binds to each gamepad control (`controls.ini`,
/// or the defaults), first choice first: what the key-cap prompts show
/// (`darner_game::prompts::use_bound_keys`). The right stick's directions are
/// the mouse and are left out, so their prompts keep the stick's picture.
pub fn bound_keys() -> Vec<(darner_core::pad::PadControl, Vec<u8>)> {
    let cfg = load_config();
    let bound = bound_keys_of(&cfg);
    let bound = if cfg.darner.is_some() { everywhere_keys_first(bound, cfg.handbrake_vk) } else { bound };
    menu_keys_first(bound)
}

/// The Darner layout's keys that work in vehicles too, first: driving, it reads Shift and
/// Ctrl as gas and brake and the handbrake key (Space) as A, so a prompt naming them in a
/// vehicle (a boat's DOCK, which is X) named a key that did nothing there. They go after a
/// control's other keys (the stand-ins keep working); a control with only them keeps them.
fn everywhere_keys_first(mut bound: Vec<(darner_core::pad::PadControl, Vec<u8>)>, handbrake: u8) -> Vec<(darner_core::pad::PadControl, Vec<u8>)> {
    let driving_only_not = |vk: u8| matches!(vk, 0x10 | 0x11 | 0xa0..=0xa3) || (handbrake != 0 && vk == handbrake);
    for (_, keys) in &mut bound {
        let (late, early): (Vec<u8>, Vec<u8>) = keys.iter().partition(|&&k| driving_only_not(k));
        *keys = early.into_iter().chain(late).collect();
    }
    bound
}

/// A and B as the menus read them: Enter and Backspace (Confirm and Back) shown first when
/// they are bound. The prompts are drawn once, and A and B are mostly SELECT and BACK in
/// menus; in play their first keys (Shift, R in the Darner layout) still work.
fn menu_keys_first(mut bound: Vec<(darner_core::pad::PadControl, Vec<u8>)>) -> Vec<(darner_core::pad::PadControl, Vec<u8>)> {
    use darner_core::pad::PadControl as C;
    const VK_BACK: u8 = 0x08;
    const VK_RETURN: u8 = 0x0D;
    for (control, keys) in &mut bound {
        let menu = match control {
            C::A => VK_RETURN,
            C::B => VK_BACK,
            _ => continue,
        };
        if let Some(at) = keys.iter().position(|&k| k == menu) {
            let k = keys.remove(at);
            keys.insert(0, k);
        }
    }
    bound
}

fn bound_keys_of(cfg: &Bindings) -> Vec<(darner_core::pad::PadControl, Vec<u8>)> {
    use darner_core::pad::PadControl as C;
    // Virtual keys of the mouse buttons, as `prompts::key_label` names them.
    const VK_LBUTTON: u8 = 0x01;
    const VK_RBUTTON: u8 = 0x02;
    const VK_MBUTTON: u8 = 0x04;
    const VK_XBUTTON1: u8 = 0x05;
    const VK_XBUTTON2: u8 = 0x06;

    // In the order `load_config` binds them, which puts a control's named
    // action (sprint, enter_vehicle, interact, ...) before its extra keys.
    let keys = |bit: u32| -> Vec<u8> {
        let mut found: Vec<u8> = Vec::new();
        for &(vk, bound) in &cfg.buttons {
            if bound == bit && !found.contains(&vk) {
                found.push(vk);
            }
        }
        found
    };
    let then = |mut first: Vec<u8>, more: &[u8]| -> Vec<u8> {
        for &vk in more {
            if vk != 0 && !first.contains(&vk) {
                first.push(vk);
            }
        }
        first
    };
    let mouse_claimed = |vk: u8| {
        cfg.buttons.iter().any(|&(k, _)| k == vk)
            || cfg.focus_vks.contains(&vk)
            || cfg.walk_vks.contains(&vk)
            || cfg.left_drag_vks.contains(&vk)
            || cfg.right_drag_vks.contains(&vk)
    };
    let then_mouse = |first: Vec<u8>, vk: u8| -> Vec<u8> {
        if mouse_claimed(vk) {
            first
        } else {
            then(first, &[vk])
        }
    };
    if let Some(bindings) = &cfg.darner {
        return darner::bound_keys(cfg, bindings, keys);
    }
    let mut result = vec![
        (C::Menu, keys(MENU)),
        (C::View, keys(VIEW)),
        (C::A, keys(A)),
        (C::B, keys(B)),
        (C::X, keys(X)),
        (C::Y, keys(Y)),
        (C::Up, keys(UP)),
        (C::Down, keys(DOWN)),
        (C::Left, keys(LEFT)),
        (C::Right, keys(RIGHT)),
        (C::LeftShoulder, then_mouse(keys(LEFT_SHOULDER), VK_XBUTTON1)),
        (C::RightShoulder, then_mouse(keys(RIGHT_SHOULDER), VK_XBUTTON2)),
        (C::LeftStick, keys(LEFT_STICK)),
        (C::RightStick, then_mouse(keys(RIGHT_STICK), VK_MBUTTON)),
        // The mouse buttons are the triggers first (`mnk_pad`): aim and shoot. Last, a key that
        // presses one in menus only ([`menu_trigger_key`]); a prompt shows the first.
        (C::LeftTrigger, then(vec![VK_RBUTTON], &[cfg.left_trigger_vk, menu_trigger_key(cfg, cfg.left_trigger_vk, b'Z').unwrap_or(0)])),
        (C::RightTrigger, then(vec![VK_LBUTTON], &[cfg.right_trigger_vk, menu_trigger_key(cfg, cfg.right_trigger_vk, b'X').unwrap_or(0)])),
        (C::LeftStickUp, cfg.move_up.clone()),
        (C::LeftStickDown, cfg.move_down.clone()),
        (C::LeftStickLeft, cfg.move_left.clone()),
        (C::LeftStickRight, cfg.move_right.clone()),
    ];
    // Right-stick prompts stay as stick icons unless their key bindings were edited.
    for (keys, control) in cfg.look.iter().zip([
        C::RightStickUp, C::RightStickDown, C::RightStickLeft, C::RightStickRight,
    ]) {
        let default = darner_core::pad::fallback_key(control);
        if keys.as_slice() != [default] && !keys.is_empty() { result.push((control, keys.clone())); }
    }
    result
}

pub fn mouse_captured() -> bool {
    CAPTURED.load(Ordering::Relaxed)
}

pub(super) fn discard_motion() {
    RAW_DX.store(0, Ordering::Relaxed);
    RAW_DY.store(0, Ordering::Relaxed);
    WHEEL_ACCUM.store(0, Ordering::Relaxed);
    darner::clear();
    crate::mousehook::menumouse::clear();
    // F10 / other blocked input stops calling `mnk_pad`, which is what
    // otherwise clears this. Leave it set and the F10 Controls row (and
    // `[` / `]` adjustment) would read the ADS-scaled sensitivity.
    ARMED_AIMING.store(false, Ordering::Relaxed);
    crate::mousehook::clear_motion();
    let mut f = LOOK_FILTER.lock().unwrap_or_else(|e| e.into_inner());
    f.vx = 0.0;
    f.vy = 0.0;
    f.last = None;
    f.last_motion = None;
}

/// The saved look sensitivity (`controls.ini` `sensitivity`, `DARNER_MOUSE_SENS`;
/// 1.0 by default). Used by F10 Controls and the `[` / `]` adjustment; this is
/// never multiplied by `ads_sensitivity`.
pub fn look_sensitivity() -> f32 {
    let _ = load_config();
    f32::from_bits(SENS_BITS.load(Ordering::Relaxed)).max(0.01)
}

/// Runtime camera look: `look_sensitivity()` times `ads_sensitivity` while
/// aiming a weapon. Used by `mnk_pad` and the direct mouse camera.
pub fn camera_look_sensitivity() -> f32 {
    effective_look_sensitivity(
        look_sensitivity(),
        ads_multiplier(),
        ARMED_AIMING.load(Ordering::Relaxed),
    )
}

/// `base`, times `ads_mult` while aiming a weapon (`ads_sensitivity`).
fn effective_look_sensitivity(base: f32, ads_mult: f32, armed_aiming: bool) -> f32 {
    if armed_aiming { (base * ads_mult).max(0.01) } else { base.max(0.01) }
}

fn ads_multiplier() -> f32 {
    match ADS_SENS_BITS.load(Ordering::Relaxed) {
        0 => 1.0,
        bits => f32::from_bits(bits).clamp(0.1, 2.0),
    }
}

pub(crate) fn lmb_melee() -> LmbMelee {
    let _ = load_config();
    match LMB_MELEE.load(Ordering::Relaxed) {
        x if x == LmbMelee::B as u8 => LmbMelee::B,
        x if x == LmbMelee::X as u8 => LmbMelee::X,
        x if x == LmbMelee::XAndTrigger as u8 => LmbMelee::XAndTrigger,
        _ => LmbMelee::Off,
    }
}

/// Whether the weapon-aware extras need a supported title build.
pub fn weapon_read_wanted() -> bool {
    lmb_melee() != LmbMelee::Off || ads_multiplier() != 1.0
}

/// Translate only the mouse click. A keyboard or other mouse button bound
/// to the trigger stays available while unarmed.
fn melee_click(mode: LmbMelee, unarmed: bool, mouse_buttons: &mut u32) -> u32 {
    if !unarmed || *mouse_buttons & MB_LEFT == 0 {
        return 0;
    }
    match mode {
        LmbMelee::Off => 0,
        LmbMelee::XAndTrigger => X,
        LmbMelee::B | LmbMelee::X => {
            *mouse_buttons &= !MB_LEFT;
            if mode == LmbMelee::B { B } else { X }
        }
    }
}

/// The left stick shortened to `scale` (its direction kept) while walking.
fn walk_stick(x: f32, y: f32, scale: f32) -> (f32, f32) {
    let len = x.hypot(y);
    if len <= 0.001 {
        return (x, y);
    }
    (x / len * scale, y / len * scale)
}

/// Vehicle camera auto-center mode (`vehicle_auto_center`, `DARNER_VEHICLE_AUTO_CENTER`).
pub fn vehicle_auto_center_mode() -> AutoCenterMode {
    let _ = load_config();
    AutoCenterMode::from_u8(VEHICLE_AUTO_CENTER_MODE.load(Ordering::Relaxed))
}

/// Whether the title's vehicle camera auto-center is enabled (`on` or `auto`).
pub fn vehicle_auto_center() -> bool {
    vehicle_auto_center_mode() != AutoCenterMode::Off
}

/// Whether the last read of the keys had forward and back as gas and brake.
static AT_WHEEL: AtomicBool = AtomicBool::new(false);

/// Whether forward and back are gas and brake now (keyboard driving, in the driver's seat;
/// in the Classic layout with no menu up): the key caps of the triggers name them then.
pub fn at_the_wheel() -> bool {
    AT_WHEEL.load(Ordering::Relaxed)
}

/// Whether a menu of the title's took the mouse at the last read of the keys: a click there
/// is confirm or back (`crate::mousehook::menumouse`), never a trigger.
static MENU_TAKES_MOUSE: AtomicBool = AtomicBool::new(false);

/// Whether a menu of the title's takes the mouse now: the key caps of the triggers name their
/// keys then, not the mouse buttons.
pub fn menu_takes_mouse() -> bool {
    MENU_TAKES_MOUSE.load(Ordering::Relaxed)
}

/// Whether keyboard driving is asked for (`keyboard_driving`,
/// `DARNER_KEYBOARD_DRIVING`; on by default in Classic PC). `crate::vehicle::keyboard_driving`
/// says whether it is on.
pub fn keyboard_driving_wanted() -> bool {
    let _ = load_config();
    KEYBOARD_DRIVING.load(Ordering::Relaxed)
}

/// Whether any pilot-seat flight key is bound (`flight_*` / `flight_gear`):
/// `crate::vehicle` then reads where the player sits.
pub fn flight_keys_wanted() -> bool {
    mnk_enabled() && load_config().flight.any()
}

/// Whether the mouse's vertical look is inverted (`invert_y`).
pub fn look_invert_y() -> bool {
    let _ = load_config();
    INVERT_Y.load(Ordering::Relaxed)
}

#[cfg(any(windows, test))]
fn needs_raw_input_registration(current_target: usize, hwnd: usize, force_retarget: bool) -> bool {
    if hwnd == 0 || current_target == hwnd {
        return false;
    }
    force_retarget || current_target == 0
}

#[cfg(any(windows, test))]
fn active_capture_matches(captured: bool, capture_hwnd: usize, hwnd: usize) -> bool {
    captured && hwnd != 0 && capture_hwnd == hwnd
}

#[cfg(any(windows, test))]
fn owns_window_focus(capture_hwnd: usize, raw_input_hwnd: usize, hwnd: usize) -> bool {
    if hwnd == 0 {
        return false;
    }
    if capture_hwnd != 0 {
        return capture_hwnd == hwnd;
    }
    raw_input_hwnd == 0 || raw_input_hwnd == hwnd
}

#[cfg(windows)]
thread_local! {
    static THREAD_HIDDEN_BY_HWND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(windows)]
fn thread_hidden_by_hwnd() -> usize {
    THREAD_HIDDEN_BY_HWND.with(std::cell::Cell::get)
}

#[cfg(all(windows, test))]
fn set_thread_hidden_by_hwnd_for_test(hwnd: usize) {
    THREAD_HIDDEN_BY_HWND.with(|cell| cell.set(hwnd));
}

#[cfg(windows)]
fn is_captured() -> bool {
    CAPTURED.load(Ordering::Acquire)
}

#[cfg(windows)]
fn capture_hwnd() -> usize {
    CAPTURE_HWND.load(Ordering::Acquire)
}

#[cfg(windows)]
fn raw_input_hwnd() -> usize {
    *RAW_INPUT_HWND.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(windows)]
fn owns_capture(hwnd: usize) -> bool {
    active_capture_matches(is_captured(), capture_hwnd(), hwnd)
}

#[cfg(windows)]
fn hide_cursor_on_this_thread(hwnd: usize) {
    if hwnd == 0 {
        return;
    }
    let prev = THREAD_HIDDEN_BY_HWND.with(|cell| {
        let prev = cell.get();
        cell.set(hwnd);
        prev
    });
    if prev == 0 {
        os_hide_cursor();
    }
}

#[cfg(windows)]
fn show_cursor_on_this_thread() {
    if THREAD_HIDDEN_BY_HWND.with(|cell| cell.replace(0)) != 0 {
        os_show_cursor();
    }
}

#[cfg(windows)]
fn reconcile_thread_cursor() {
    let hidden_for = thread_hidden_by_hwnd();
    if hidden_for != 0 && !owns_capture(hidden_for) {
        show_cursor_on_this_thread();
    }
}

#[cfg(all(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MockOsOp {
    RegisterRaw(usize),
    ClipCenter(usize),
    HideCursor,
    ShowCursor,
    Unclip,
    PostCursorSync(usize),
}

#[cfg(all(windows, test))]
type RegisterHook = Arc<dyn Fn(usize) -> bool + Send + Sync>;

#[cfg(all(windows, test))]
struct MockOsState {
    register_result: bool,
    register_hook: Option<RegisterHook>,
    raw_mouse_delta: Option<(i32, i32)>,
    ops: Vec<MockOsOp>,
    thread_cursor_counts: HashMap<std::thread::ThreadId, (usize, usize)>,
}

#[cfg(all(windows, test))]
static MOCK_OS: Mutex<Option<MockOsState>> = Mutex::new(None);

#[cfg(all(windows, test))]
fn with_mock_os<R>(f: impl FnOnce(&mut MockOsState) -> R) -> Option<R> {
    let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_mut().map(f)
}

#[cfg(windows)]
fn os_register_raw_mouse(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    #[cfg(test)]
    if let Some((default_ok, hook)) = with_mock_os(|mock| {
        mock.ops.push(MockOsOp::RegisterRaw(hwnd as usize));
        (mock.register_result, mock.register_hook.clone())
    }) {
        return hook.map_or(default_ok, |f| f(hwnd as usize));
    }
    use windows_sys::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RegisterRawInputDevices};
    let register = |flags, target| {
        let rid = RAWINPUTDEVICE {
            usUsagePage: 0x01, // HID_USAGE_PAGE_GENERIC
            usUsage: 0x02,     // HID_USAGE_GENERIC_MOUSE
            dwFlags: flags,
            hwndTarget: target,
        };
        // SAFETY: one device, its size as passed.
        unsafe { RegisterRawInputDevices(&rid, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 }
    };
    // The reports come to our own thread's window; `hwnd` is the window they are for.
    rawthread::sink().is_some_and(|sink| register(RIDEV_INPUTSINK, sink)) || register(0, hwnd)
}

#[cfg(windows)]
fn os_clip_center(hwnd: windows_sys::Win32::Foundation::HWND) {
    #[cfg(test)]
    if with_mock_os(|mock| mock.ops.push(MockOsOp::ClipCenter(hwnd as usize))).is_some() {
        return;
    }
    clip_cursor_to_client_center(hwnd);
}

#[cfg(windows)]
fn os_hide_cursor() {
    #[cfg(test)]
    if with_mock_os(|mock| {
        mock.ops.push(MockOsOp::HideCursor);
        let counts = mock
            .thread_cursor_counts
            .entry(std::thread::current().id())
            .or_insert((0, 0));
        counts.0 += 1;
    })
    .is_some()
    {
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::ShowCursor;
    unsafe {
        while ShowCursor(0) >= 0 {}
    }
}

#[cfg(windows)]
fn os_show_cursor() {
    #[cfg(test)]
    if with_mock_os(|mock| {
        mock.ops.push(MockOsOp::ShowCursor);
        let counts = mock
            .thread_cursor_counts
            .entry(std::thread::current().id())
            .or_insert((0, 0));
        counts.1 += 1;
    })
    .is_some()
    {
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::ShowCursor;
    unsafe {
        while ShowCursor(1) < 0 {}
    }
}

#[cfg(windows)]
fn os_unclip() {
    #[cfg(test)]
    if with_mock_os(|mock| mock.ops.push(MockOsOp::Unclip)).is_some() {
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::ClipCursor;
    unsafe {
        ClipCursor(std::ptr::null());
    }
}

#[cfg(windows)]
fn os_post_cursor_sync(hwnd: usize) {
    if hwnd == 0 {
        return;
    }
    #[cfg(test)]
    if with_mock_os(|mock| mock.ops.push(MockOsOp::PostCursorSync(hwnd))).is_some() {
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_NULL};
    unsafe {
        let _ = PostMessageW(hwnd as windows_sys::Win32::Foundation::HWND, WM_NULL, 0, 0);
    }
}

#[cfg(windows)]
fn os_raw_mouse_delta(lparam: isize) -> Option<(i32, i32)> {
    #[cfg(test)]
    if let Some(delta) = with_mock_os(|mock| mock.raw_mouse_delta) {
        return delta;
    }
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTHEADER, RID_INPUT, RIM_TYPEMOUSE,
    };
    let mut raw = std::mem::MaybeUninit::<RAWINPUT>::zeroed();
    let mut size = size_of::<RAWINPUT>() as u32;
    let got = unsafe {
        GetRawInputData(
            lparam as HRAWINPUT,
            RID_INPUT,
            raw.as_mut_ptr().cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if got == u32::MAX {
        return None;
    }
    let raw = unsafe { raw.assume_init() };
    if raw.header.dwType != RIM_TYPEMOUSE {
        return None;
    }
    let m = unsafe { raw.data.mouse };
    if (m.usFlags & 1) != 0 {
        return None;
    }
    Some((m.lLastX, m.lLastY))
}

/// Whether the mouse's motion counts now, the mouse being captured: in Darner's layout only
/// while the keys are the title's.
#[cfg(windows)]
fn takes_motion() -> bool {
    !DARNER_LAYOUT.load(Ordering::Relaxed) || super::maps_keys()
}

/// The relative motion of the raw input `lparam`, for the camera and the stick.
#[cfg(windows)]
fn take_raw_motion(lparam: isize) {
    let Some((dx, dy)) = os_raw_mouse_delta(lparam) else { return };
    RAW_DX.fetch_add(dx, Ordering::Relaxed);
    RAW_DY.fetch_add(dy, Ordering::Relaxed);
    if dx != 0 || dy != 0 {
        crate::vehicle::note_mouse_motion();
    }
    if deliberate_motion(dx, dy) {
        super::note_input(super::LastInput::KeyboardMouse);
    }
    // The direct camera's share (DARNER_MOUSE_CAMERA=direct; nothing otherwise).
    if !RIGHT_STICK_MOUSE_ACTIVE.load(Ordering::Relaxed) {
        crate::mousehook::add_motion(dx, dy);
    }
}

#[cfg(windows)]
pub fn register_raw_mouse(hwnd: windows_sys::Win32::Foundation::HWND) {
    let _ = register_raw_mouse_if_unset(hwnd as usize);
}

#[cfg(windows)]
fn register_raw_mouse_if_unset(hwnd: usize) -> bool {
    register_raw_mouse_inner(hwnd, false)
}

#[cfg(windows)]
fn register_raw_mouse_for(hwnd: usize) -> bool {
    register_raw_mouse_inner(hwnd, true)
}

#[cfg(windows)]
fn register_raw_mouse_inner(hwnd: usize, force_retarget: bool) -> bool {
    if hwnd == 0 || !mnk_enabled() {
        return false;
    }
    let _ = load_config();
    let raw_hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    let outcome = {
        let mut guard = RAW_INPUT_HWND.lock().unwrap_or_else(|e| e.into_inner());
        let current = *guard;
        if current == hwnd {
            return true;
        }
        if !needs_raw_input_registration(current, hwnd, force_retarget) {
            return false;
        }
        if os_register_raw_mouse(raw_hwnd) {
            *guard = hwnd;
            Ok(current)
        } else {
            Err(())
        }
    };
    match outcome {
        Ok(0) => {
            tracing::info!(
                hwnd = format_args!("{raw_hwnd:p}"),
                "mouse: Raw Input registered for KB+M camera control"
            );
            true
        }
        Ok(prev) => {
            tracing::info!(
                from = format_args!("{prev:#x}"),
                to = format_args!("{raw_hwnd:p}"),
                "mouse: Raw Input retargeted to foreground window"
            );
            true
        }
        Err(()) => {
            tracing::warn!(
                hwnd = format_args!("{raw_hwnd:p}"),
                "mouse: RegisterRawInputDevices failed"
            );
            false
        }
    }
}

#[cfg(windows)]
fn clear_raw_input_hwnd(hwnd: usize) -> bool {
    if hwnd == 0 {
        return false;
    }
    let mut guard = RAW_INPUT_HWND.lock().unwrap_or_else(|e| e.into_inner());
    if *guard == hwnd {
        *guard = 0;
        true
    } else {
        false
    }
}

/// Pins the OS cursor to a 1×1 clip at the client centre while captured.
/// Full-client `ClipCursor` lets the pointer ride the edges and stalls relative
/// Raw Input deltas; centre-lock matches Darner/FPS relative-mouse behaviour (#1063).
#[cfg(windows)]
fn clip_cursor_to_client_center(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ClipCursor, GetClientRect, SetCursorPos};
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc) == 0 {
            return;
        }
        let mut center = POINT {
            x: (rc.left + rc.right) / 2,
            y: (rc.top + rc.bottom) / 2,
        };
        ClientToScreen(hwnd, &mut center);
        let _ = SetCursorPos(center.x, center.y);
        let clip = RECT {
            left: center.x,
            top: center.y,
            right: center.x + 1,
            bottom: center.y + 1,
        };
        ClipCursor(&clip);
    }
}

/// Acquires, transfers, or releases relative mouse capture for `hwnd`.
///
/// Returns `true` when `capture` is `true` and `hwnd` holds active mouse capture
/// (with Raw Input registered to `hwnd`), or `false` when releasing capture
/// (`capture == false`) or when capture acquisition fails (`hwnd` is null,
/// KB+M is disabled, or `RegisterRawInputDevices` fails — leaving any existing
/// capture owner undisturbed).
#[cfg(windows)]
pub fn set_capture(hwnd: windows_sys::Win32::Foundation::HWND, capture: bool) -> bool {
    let target = hwnd as usize;
    if capture {
        // F1 > Controls > MOUSE CAPTURE off: the pointer stays free (and the
        // mouse plays no part); never captured without mouse & keyboard either.
        if target == 0 || !capture_allowed(mnk_enabled(), mouse_capture_wanted()) {
            return false;
        }
        let _state_guard = CAPTURE_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !register_raw_mouse_for(target) {
            return false;
        }
        let hidden_here = thread_hidden_by_hwnd();
        let prev_hwnd = CAPTURE_HWND.swap(target, Ordering::AcqRel);
        let prev = CAPTURED.swap(true, Ordering::AcqRel);
        if !prev {
            os_clip_center(hwnd);
            hide_cursor_on_this_thread(target);
            if prev_hwnd != 0 && prev_hwnd != target && hidden_here != prev_hwnd {
                os_post_cursor_sync(prev_hwnd);
            }
            tracing::debug!(
                hwnd = format_args!("{hwnd:p}"),
                "mouse: captured for camera look (centre-locked)"
            );
        } else if prev_hwnd != target {
            os_clip_center(hwnd);
            // Win32 ShowCursor maintains a per-thread display count: hide once on
            // this thread (or hand off ownership on the same thread without a second
            // hide) and post WM_NULL to prev_hwnd when it ran on another thread.
            hide_cursor_on_this_thread(target);
            if prev_hwnd != 0 && hidden_here != prev_hwnd {
                os_post_cursor_sync(prev_hwnd);
            }
            tracing::debug!(
                from = format_args!("{prev_hwnd:#x}"),
                to = format_args!("{hwnd:p}"),
                "mouse: capture transferred to foreground window"
            );
        } else {
            hide_cursor_on_this_thread(target);
        }
        true
    } else {
        let _state_guard = CAPTURE_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let current_hwnd = CAPTURE_HWND.load(Ordering::Acquire);
        if target != 0 && current_hwnd != 0 && current_hwnd != target {
            drop(_state_guard);
            reconcile_thread_cursor();
            return false;
        }
        let hidden_here = thread_hidden_by_hwnd();
        let prev_hwnd = CAPTURE_HWND.swap(0, Ordering::AcqRel);
        let prev = CAPTURED.swap(false, Ordering::AcqRel);
        if prev {
            os_unclip();
            if hidden_here != 0 {
                show_cursor_on_this_thread();
            }
            if prev_hwnd != 0 && hidden_here != prev_hwnd {
                os_post_cursor_sync(prev_hwnd);
            }
            MOUSE_BUTTONS.store(0, Ordering::Relaxed);
            RIGHT_STICK_MOUSE_ACTIVE.store(false, Ordering::Relaxed);
            discard_motion();
            tracing::debug!("mouse: released");
        } else if hidden_here != 0 {
            show_cursor_on_this_thread();
        }
        false
    }
}

/// What the open world map does with a window message: whether the mouse is
/// let go for it (and taken back once the map closes), and whether the
/// message goes to the map (`crate::mapmouse`) instead of the play handling.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MapRoute {
    let_go: bool,
    to_map: bool,
}

/// [`MapRoute`] of `message` while the map is open. With
/// `DARNER_MAP_MOUSE=wheel` (`wheel_only`) the mouse is never let go and the
/// map gets the wheel alone: moves, raw input and the buttons stay on the
/// captured path, as in play.
#[cfg(windows)]
fn map_route(wheel_only: bool, message: u32) -> MapRoute {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    if wheel_only {
        return MapRoute {
            let_go: false,
            to_map: message == wm::WM_MOUSEWHEEL,
        };
    }
    let to_map = matches!(
        message,
        wm::WM_MOUSEMOVE
            | wm::WM_LBUTTONDOWN
            | wm::WM_LBUTTONUP
            | wm::WM_RBUTTONDOWN
            | wm::WM_RBUTTONUP
            | wm::WM_MBUTTONDOWN
            | wm::WM_MBUTTONUP
            | wm::WM_XBUTTONDOWN
            | wm::WM_MOUSEWHEEL
    );
    MapRoute { let_go: true, to_map }
}

#[cfg(windows)]
fn should_hide_pad_cursor(message: u32, lparam: isize, foreground: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    message == wm::WM_SETCURSOR && foreground && (lparam as u16) == wm::HTCLIENT as u16
}

/// Whether the pointer over the window's client area is the arrow: while the F1 menu is
/// open, whatever the input mode (as Darner's window has it), so its tabs, rows and buttons
/// can be clicked. With mouse and keyboard off the pad's hidden pointer is otherwise kept, and
/// with them on the capture is let go but the window names no pointer of its own.
#[cfg(windows)]
fn menu_arrow(message: u32, lparam: isize, menu_open: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    menu_open && message == wm::WM_SETCURSOR && (lparam as u16) == wm::HTCLIENT as u16
}

/// Whether the pointer over the client area is set to the arrow outright: with mouse and
/// keyboard on and the mouse let go (the game's menus, the map's free pointer). Left to the
/// window class, Windows sometimes kept its "starting" pointer (the blue circle) there until
/// F1 was opened and closed, which sets the arrow ([`menu_arrow`]; a tester, 12-18).
#[cfg(windows)]
fn free_pointer_arrow(message: u32, lparam: isize, mnk: bool, captured: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    mnk && !captured && message == wm::WM_SETCURSOR && (lparam as u16) == wm::HTCLIENT as u16
}

#[cfg(all(test, windows))]
#[test]
fn the_let_go_pointer_is_the_arrow_over_the_picture_only() {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    let client = wm::HTCLIENT as isize;
    assert!(free_pointer_arrow(wm::WM_SETCURSOR, client, true, false));
    assert!(!free_pointer_arrow(wm::WM_SETCURSOR, client, true, true));
    assert!(!free_pointer_arrow(wm::WM_SETCURSOR, client, false, false));
    assert!(!free_pointer_arrow(wm::WM_SETCURSOR, wm::HTLEFT as isize, true, false));
}

#[cfg(windows)]
pub fn handle_window_message(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;

    if message == rawthread::NUDGE {
        // The mouse moved; its motion is taken already (`rawthread`).
        rawthread::nudged();
        let _ = handle_window_message(hwnd, wm::WM_INPUT, 0, 0);
        return true;
    }
    reconcile_thread_cursor();

    if crate::settings::is_open() && REBIND_CAPTURING.load(Ordering::Relaxed) {
        let vk = match message {
            wm::WM_LBUTTONDOWN => 0x01,
            wm::WM_RBUTTONDOWN => 0x02,
            wm::WM_MBUTTONDOWN => 0x04,
            wm::WM_XBUTTONDOWN if wparam >> 16 == 1 => 0x05,
            wm::WM_XBUTTONDOWN if wparam >> 16 == 2 => 0x06,
            wm::WM_MOUSEWHEEL => {
                if ((wparam >> 16) as i16) > 0 { darner::WHEEL_UP } else { darner::WHEEL_DOWN }
            }
            _ => 0,
        };
        if vk != 0 {
            REBIND_MOUSE_VK.store(vk, Ordering::Relaxed);
            return true;
        }
    }

    // A left click on F1 is kept from its message, whatever the input mode (see
    // `MENU_CLICKS`). The message goes on as before.
    if message == wm::WM_LBUTTONDOWN
        && crate::settings::is_open()
        && !hwnd.is_null()
        && unsafe { wm::GetForegroundWindow() } == hwnd
    {
        queue_menu_click(hwnd, lparam);
    }

    // The wheel scrolls F1 whatever the input mode (with mouse and keyboard off the window's
    // messages go no further than below).
    if message == wm::WM_MOUSEWHEEL
        && crate::settings::is_open()
        && !hwnd.is_null()
        && unsafe { wm::GetForegroundWindow() } == hwnd
    {
        MENU_WHEEL.fetch_add(i32::from(((wparam >> 16) as u16) as i16), Ordering::Relaxed);
        return false;
    }
    if matches!(message, wm::WM_SETCURSOR | wm::WM_MOUSEMOVE) && !hwnd.is_null() {
        POINTER_HWND.store(hwnd as usize, Ordering::Relaxed);
    }
    if message == wm::WM_MOUSEMOVE && pointer_moved(POINTER_AT.swap(lparam, Ordering::Relaxed), lparam) {
        POINTER_WANTED.store(true, Ordering::Relaxed);
    }
    if matches!(message, wm::WM_LBUTTONDOWN | wm::WM_RBUTTONDOWN | wm::WM_MBUTTONDOWN | wm::WM_XBUTTONDOWN) {
        POINTER_WANTED.store(true, Ordering::Relaxed);
    }
    if pad_hides_pointer(message, lparam, !hwnd.is_null() && unsafe { wm::GetForegroundWindow() } == hwnd) {
        // SAFETY: no pointer over this window's picture, for this message.
        unsafe { wm::SetCursor(std::ptr::null_mut()) };
        return true;
    }
    if menu_arrow(message, lparam, crate::settings::is_open()) {
        // SAFETY: the system's own arrow; setting the pointer for this window's message.
        unsafe { wm::SetCursor(wm::LoadCursorW(std::ptr::null_mut(), wm::IDC_ARROW)) };
        return true;
    }

    let target = hwnd as usize;
    if free_pointer_arrow(message, lparam, mnk_enabled(), owns_capture(target)) {
        // SAFETY: the system's own arrow; setting the pointer for this window's message.
        unsafe { wm::SetCursor(wm::LoadCursorW(std::ptr::null_mut(), wm::IDC_ARROW)) };
        return true;
    }
    let cleared_raw_target = if matches!(message, wm::WM_DESTROY | wm::WM_NCDESTROY) {
        clear_raw_input_hwnd(target)
    } else {
        false
    };
    if !mnk_enabled() {
        if owns_capture(target) {
            MAP_RELEASED.store(false, Ordering::Relaxed);
            MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
            set_capture(hwnd, false);
        }
        let foreground = !hwnd.is_null() && unsafe { wm::GetForegroundWindow() == hwnd };
        if should_hide_pad_cursor(message, lparam, foreground) {
            unsafe { wm::SetCursor(std::ptr::null_mut()) };
            return true;
        }
        return false;
    }
    if target != 0
        && !matches!(message, wm::WM_INPUT | wm::WM_DESTROY | wm::WM_NCDESTROY)
        && raw_input_hwnd() == 0
    {
        let _ = register_raw_mouse_if_unset(target);
    }

    // Fast path for high-rate captured `WM_INPUT` packets: skip `mapmouse::is_map_active()`
    // when the 8 ms poll recently confirmed the map is closed.
    let hint_fresh = {
        let last = LAST_MAP_POLL_US.load(Ordering::Acquire);
        last != 0 && super::now().saturating_sub(last) <= MAP_HINT_MAX_AGE_US
    };
    let on_map = if message == wm::WM_INPUT
        && owns_capture(target)
        && !MAP_RELEASED.load(Ordering::Relaxed)
        && hint_fresh
        && !MAP_OPEN_HINT.load(Ordering::Relaxed)
    {
        false
    } else {
        crate::mapmouse::is_map_active()
    };
    let menu_open = crate::settings::is_open();
    if menu_open {
        if owns_capture(target) {
            set_capture(hwnd, false);
            MENU_CAPTURE.store(MENU_CAP_OPEN, Ordering::Relaxed);
        } else if MENU_CAPTURE.load(Ordering::Relaxed) == MENU_CAP_F10_PENDING
            && owns_window_focus(capture_hwnd(), raw_input_hwnd(), target)
        {
            MENU_CAPTURE.store(MENU_CAP_OPEN, Ordering::Relaxed);
        }
    }
    let darner = DARNER_LAYOUT.load(Ordering::Relaxed);
    // The game's menus take the mouse in every layout (Classic and Custom too, a player's
    // request 12-18), with Menu mouse and Direct mouse aim on: the pointer is let go there.
    let title_ui = !menu_open && !on_map
        && ((darner && darner::native_mouse()) || crate::mousehook::menumouse::enabled())
        && crate::mousehook::is_menu_or_paused();
    let darner_focus_capture = darner && darner::native_mouse() && !menu_open && !on_map && !title_ui
        && !darner_gpu::pipeline::holding_input()
        && DARNER_WANTS_CAPTURE.load(Ordering::Relaxed);
    if title_ui && owns_window_focus(capture_hwnd(), raw_input_hwnd(), target) {
        if owns_capture(target) {
            set_capture(hwnd, false);
            MAP_RELEASED.store(true, Ordering::Relaxed);
        }
        if crate::mousehook::menumouse::enabled() {
            crate::mousehook::menumouse::on_message(hwnd, message, wparam, lparam);
        }
        if matches!(message, wm::WM_MOUSEMOVE | wm::WM_INPUT | wm::WM_LBUTTONDOWN | wm::WM_RBUTTONDOWN
            | wm::WM_MBUTTONDOWN | wm::WM_XBUTTONDOWN | wm::WM_MOUSEWHEEL)
        {
            return false;
        }
    }
    if on_map && crate::mapmouse::mouse_on() && !menu_open {
        let route = map_route(crate::mapmouse::wheel_only(), message);
        if route.let_go && owns_capture(target) {
            set_capture(hwnd, false);
            MAP_RELEASED.store(true, Ordering::Relaxed);
        }
        if route.to_map && owns_window_focus(capture_hwnd(), raw_input_hwnd(), target) {
            crate::mapmouse::on_message(hwnd, message, wparam, lparam);
            return false;
        }
    } else if !on_map && !title_ui && (MAP_RELEASED.load(Ordering::Relaxed)
        || MENU_CAPTURE.load(Ordering::Relaxed) == MENU_CAP_OPEN)
        && matches!(message, wm::WM_MOUSEMOVE | wm::WM_INPUT)
        && !menu_open
        && owns_window_focus(capture_hwnd(), raw_input_hwnd(), target)
        && set_capture(hwnd, true)
    {
        MAP_RELEASED.store(false, Ordering::Relaxed);
        MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
    }

    if !menu_open
        && matches!(
            message,
            wm::WM_LBUTTONDOWN
                | wm::WM_RBUTTONDOWN
                | wm::WM_MBUTTONDOWN
                | wm::WM_XBUTTONDOWN
                | wm::WM_MOUSEWHEEL
        )
    {
        super::note_input(super::LastInput::KeyboardMouse);
    }

    match message {
        wm::WM_SIZE | wm::WM_MOVE => {
            if owns_capture(target) {
                os_clip_center(hwnd);
            }
            false
        }
        wm::WM_SETFOCUS => {
            if target != 0 {
                let _ = register_raw_mouse_for(target);
            }
            if owns_capture(target) {
                os_clip_center(hwnd);
            }
            false
        }
        wm::WM_KILLFOCUS => {
            if owns_window_focus(capture_hwnd(), raw_input_hwnd(), target) {
                MAP_RELEASED.store(false, Ordering::Relaxed);
                MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                crate::mapmouse::on_focus_lost();
                crate::mousehook::menumouse::clear();
                set_capture(hwnd, false);
            }
            false
        }
        wm::WM_ACTIVATE => {
            if (wparam & 0xFFFF) == 0 {
                if owns_window_focus(capture_hwnd(), raw_input_hwnd(), target) {
                    MAP_RELEASED.store(false, Ordering::Relaxed);
                    MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                    crate::mapmouse::on_focus_lost();
                    crate::mousehook::menumouse::clear();
                    set_capture(hwnd, false);
                }
            } else {
                if target != 0 {
                    let _ = register_raw_mouse_for(target);
                }
                if owns_capture(target) {
                    os_clip_center(hwnd);
                } else if (wparam & 0xFFFF) == wm::WA_ACTIVE as usize
                    && darner_focus_capture && !is_captured() && super::maps_keys()
                {
                    set_capture(hwnd, true);
                }
            }
            false
        }
        wm::WM_DESTROY | wm::WM_NCDESTROY => {
            let cap = capture_hwnd();
            let owns_focus = if cap != 0 {
                cap == target
            } else {
                cleared_raw_target || owns_window_focus(0, raw_input_hwnd(), target)
            };
            if target != 0 && owns_focus {
                MAP_RELEASED.store(false, Ordering::Relaxed);
                MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                crate::mapmouse::on_focus_lost();
                crate::mousehook::menumouse::clear();
                set_capture(hwnd, false);
            }
            false
        }
        wm::WM_LBUTTONDOWN => {
            if menu_open || REBIND_CAPTURING.load(Ordering::Relaxed) {
                return false;
            }
            if !owns_capture(target) {
                if super::maps_keys() && set_capture(hwnd, true) {
                    if darner { DARNER_WANTS_CAPTURE.store(true, Ordering::Relaxed); }
                    MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                    return true;
                }
                return false;
            }
            MOUSE_BUTTONS.fetch_or(MB_LEFT, Ordering::Relaxed);
            false
        }
        wm::WM_LBUTTONUP => {
            if !is_captured() || owns_capture(target) {
                MOUSE_BUTTONS.fetch_and(!MB_LEFT, Ordering::Relaxed);
            }
            false
        }
        wm::WM_RBUTTONDOWN => {
            if owns_capture(target) {
                MOUSE_BUTTONS.fetch_or(MB_RIGHT, Ordering::Relaxed);
            }
            false
        }
        wm::WM_RBUTTONUP => {
            if !is_captured() || owns_capture(target) {
                MOUSE_BUTTONS.fetch_and(!MB_RIGHT, Ordering::Relaxed);
            }
            false
        }
        wm::WM_MBUTTONDOWN => {
            if REBIND_CAPTURING.load(Ordering::Relaxed) {
                REBIND_MOUSE_VK.store(0x04, Ordering::Relaxed);
                return true;
            }
            if owns_capture(target) {
                MOUSE_BUTTONS.fetch_or(MB_MIDDLE, Ordering::Relaxed);
            }
            false
        }
        wm::WM_MBUTTONUP => {
            if !is_captured() || owns_capture(target) {
                MOUSE_BUTTONS.fetch_and(!MB_MIDDLE, Ordering::Relaxed);
            }
            false
        }
        wm::WM_XBUTTONDOWN => {
            let hi = (wparam >> 16) as u16;
            if REBIND_CAPTURING.load(Ordering::Relaxed) {
                if hi == 1 {
                    REBIND_MOUSE_VK.store(0x05, Ordering::Relaxed);
                    return true;
                } else if hi == 2 {
                    REBIND_MOUSE_VK.store(0x06, Ordering::Relaxed);
                    return true;
                }
            }
            if owns_capture(target) {
                if hi == 1 {
                    MOUSE_BUTTONS.fetch_or(MB_X1, Ordering::Relaxed);
                } else if hi == 2 {
                    MOUSE_BUTTONS.fetch_or(MB_X2, Ordering::Relaxed);
                }
            }
            false
        }
        wm::WM_XBUTTONUP => {
            let hi = (wparam >> 16) as u16;
            if !is_captured() || owns_capture(target) {
                if hi == 1 {
                    MOUSE_BUTTONS.fetch_and(!MB_X1, Ordering::Relaxed);
                } else if hi == 2 {
                    MOUSE_BUTTONS.fetch_and(!MB_X2, Ordering::Relaxed);
                }
            }
            false
        }
        wm::WM_MOUSEWHEEL => {
            if menu_open && owns_window_focus(capture_hwnd(), raw_input_hwnd(), target) {
                // The settings menu (Darner's look) scrolls with the wheel.
                MENU_WHEEL.fetch_add(i32::from(((wparam >> 16) as u16) as i16), Ordering::Relaxed);
                return false;
            }
            if owns_capture(target) {
                let delta = ((wparam >> 16) as u16) as i16;
                let signed = if WHEEL_INVERT.load(Ordering::Relaxed) {
                    -i32::from(delta)
                } else {
                    i32::from(delta)
                };
                if crate::mousehook::is_phone_open() {
                    // On the phone the wheel steps its list (`poll`: d-pad up / down).
                    WHEEL_ACCUM.fetch_add(signed, Ordering::Relaxed);
                } else if darner {
                    darner::queue_wheel(signed, darner::native_mouse() && crate::mousehook::is_radial_wheel_active());
                } else if wheel_turn_bound(signed) {
                    // A wheel turn bound to a key row presses that row (one press a notch).
                    darner::queue_wheel(signed, false);
                } else {
                    WHEEL_ACCUM.fetch_add(signed, Ordering::Relaxed);
                }
            }
            false
        }
        wm::WM_SYSKEYDOWN => {
            // On Windows, F10 delivers WM_SYSKEYDOWN rather than WM_KEYDOWN.
            // Release capture when opening the menu and mark it to re-capture on close.
            if wparam == 0x79 /* VK_F10 */ && owns_capture(target) && !menu_open {
                set_capture(hwnd, false);
                MENU_CAPTURE.store(MENU_CAP_F10_PENDING, Ordering::Relaxed);
            }
            false
        }
        wm::WM_KEYDOWN => {
            // F10 releases mouse capture cleanly (and re-captures on close); F5 toggles force on-foot mode,
            // F6 toggles cursor capture, F8 cycles vehicle camera auto-center when hooked,
            // and '[' / ']' adjust look sensitivity live.
            let is_repeat = (lparam & (1 << 30)) != 0;
            if wparam == 0x79 /* VK_F10 */ || wparam == 0x70 /* VK_F1, Darner's menu key */ {
                if owns_capture(target) && !menu_open {
                    set_capture(hwnd, false);
                    MENU_CAPTURE.store(MENU_CAP_F10_PENDING, Ordering::Relaxed);
                }
            } else if !is_repeat
                && !menu_open
                && !REBIND_CAPTURING.load(Ordering::Relaxed)
            {
                if wparam == 0x74 /* VK_F5 */ {
                    let next = !FORCE_ON_FOOT_MODE.fetch_xor(true, Ordering::SeqCst);
                    tracing::info!(active = next, "mouse: force on-foot mode toggled (F5)");
                    return true;
                } else if wparam == 0x75 /* VK_F6 */ || (wparam == 0x78 && darner) {
                    if darner && (title_ui || on_map) {
                        let previous = DARNER_WANTS_CAPTURE.fetch_xor(true, Ordering::Relaxed);
                        MAP_RELEASED.store(!previous, Ordering::Relaxed);
                        return true;
                    }
                    if is_captured() {
                        if owns_capture(target) {
                            MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                            MAP_RELEASED.store(false, Ordering::Relaxed);
                            if darner { DARNER_WANTS_CAPTURE.store(false, Ordering::Relaxed); }
                            set_capture(hwnd, false);
                            return true;
                        }
                    } else if set_capture(hwnd, true) {
                        if darner { DARNER_WANTS_CAPTURE.store(true, Ordering::Relaxed); }
                        MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                        return true;
                    }
                } else if wparam == 0x77 /* VK_F8 */
                    && crate::vehicle::auto_center_hook_active()
                {
                    let next = if darner_active() {
                        let mode = if vehicle_auto_center() { AutoCenterMode::Off } else { AutoCenterMode::On };
                        crate::vehicle::set_auto_center_mode(mode);
                        mode
                    } else {
                        crate::vehicle::cycle_auto_center()
                    };
                    let _ = set_vehicle_auto_center_mode(next);
                    return true;
                } else if owns_capture(target) {
                    if wparam == 0xDB /* '[' */ {
                        let next = adjust_sensitivity(1.0 / 1.15);
                        tracing::info!(sensitivity = next, "mouse sensitivity decreased");
                        return true;
                    } else if wparam == 0xDD /* ']' */ {
                        let next = adjust_sensitivity(1.15);
                        tracing::info!(sensitivity = next, "mouse sensitivity increased");
                        return true;
                    }
                }
            }
            false
        }
        wm::WM_INPUT => {
            if owns_capture(target) && takes_motion() {
                take_raw_motion(lparam);
            }
            false
        }
        _ => false,
    }
}

struct LookFilter {
    vx: f32,
    vy: f32,
    last: Option<Instant>,
    last_motion: Option<Instant>,
}

static LOOK_FILTER: Mutex<LookFilter> = Mutex::new(LookFilter {
    vx: 0.0,
    vy: 0.0,
    last: None,
    last_motion: None,
});

/// Converts raw mouse counts into a responsive right-stick vector using Darner's
/// velocity-filtered radial deadzone-clear curve (`0.24 + 0.76 * len.min(1.0)`).
/// Clearing the game's ~0.24 right-stick deadzone radially preserves exact aim
/// direction while keeping slow and fast mouse sweeps responsive (Issues #11, #30).
fn smooth_mouse_stick(dx: f32, dy: f32, sens: f32, invert_y: bool) -> (f32, f32) {
    let now = Instant::now();
    let (vx, vy) = {
        let mut f = LOOK_FILTER.lock().unwrap_or_else(|e| e.into_inner());
        let dt = f
            .last
            .replace(now)
            .map(|t| now.duration_since(t).as_secs_f32())
            .unwrap_or(0.004)
            .clamp(0.001, 0.05);
        if dx != 0.0 || dy != 0.0 {
            f.last_motion = Some(now);
        }
        if f.last_motion
            .is_none_or(|t| now.duration_since(t).as_millis() >= 40)
        {
            f.vx = 0.0;
            f.vy = 0.0;
            return (0.0, 0.0);
        }
        // Exponential smoothing (~20 ms tau, matching Darner's mnk.rs)
        let weight = 1.0 - (-dt / 0.020).exp();
        // Scale so `sensitivity = 1.0` maps ~800 counts/sec to full stick deflection
        // (responsive PC-like feel; scales linearly with `sensitivity` in controls.ini).
        let scale = sens * 0.00125 / dt;
        let y_sign = if invert_y { 1.0 } else { -1.0 };
        let target_x = dx * scale;
        let target_y = dy * y_sign * scale;
        f.vx += weight * (target_x - f.vx);
        f.vy += weight * (target_y - f.vy);
        (f.vx, f.vy)
    };

    let length = vx.hypot(vy);
    if length <= 0.001 {
        return (0.0, 0.0);
    }
    // Darner radial deadzone clear (0.24 floor, linear to 1.0) preserving exact angle.
    let gain = (0.24 + 0.76 * length.min(1.0)) / length;
    ((vx * gain).clamp(-1.0, 1.0), (vy * gain).clamp(-1.0, 1.0))
}

fn bound_vk_held(keys: &[KeyState], mb: u32, vk: u8) -> bool {
    match vk {
        0x01 => mb & MB_LEFT != 0,
        0x02 => mb & MB_RIGHT != 0,
        0x04 => mb & MB_MIDDLE != 0,
        0x05 => mb & MB_X1 != 0,
        0x06 => mb & MB_X2 != 0,
        darner::WHEEL_UP => mb & darner::MB_WHEEL_UP != 0,
        darner::WHEEL_DOWN => mb & darner::MB_WHEEL_DOWN != 0,
        _ => key_held(keys, vk),
    }
}

fn any_bound_vk_held(keys: &[KeyState], mb: u32, vks: &[u8]) -> bool {
    vks.iter().any(|&vk| bound_vk_held(keys, mb, vk))
}

/// Whether `vk` names a mouse button (Mouse1..Mouse5), not a keyboard key.
fn is_mouse_vk(vk: u8) -> bool {
    matches!(vk, 0x01 | 0x02 | 0x04 | 0x05 | 0x06)
}

/// The key that presses a trigger in the title's menus while they take the mouse, where the
/// trigger's own row names no key of the keyboard: a click there is confirm or back, so no key
/// pressed it (a workshop's engine rev, with the shoot row on the left button; a player,
/// 2026-12-23). It is that row's default, `stand_in`, unless another row has it.
fn menu_trigger_key(cfg: &Bindings, row: u8, stand_in: u8) -> Option<u8> {
    let taken = |vk: u8| {
        cfg.buttons.iter().any(|&(k, _)| k == vk)
            || [cfg.left_trigger_vk, cfg.right_trigger_vk, cfg.handbrake_vk, cfg.right_stick_mouse_vk].contains(&vk)
            || [
                &cfg.focus_vks, &cfg.move_up, &cfg.move_down, &cfg.move_left, &cfg.move_right, &cfg.walk_vks,
                &cfg.horn_vks, &cfg.nitrous_vks, &cfg.radio_vks, &cfg.headlights_vks, &cfg.screenshot_vks,
                &cfg.left_drag_vks, &cfg.right_drag_vks,
            ]
            .into_iter()
            .chain(&cfg.look)
            .chain(&cfg.strength)
            .chain(&cfg.actions)
            .chain(&cfg.direct)
            .any(|keys| keys.contains(&vk))
    };
    (cfg.darner.is_none() && (row == 0 || is_mouse_vk(row)) && !taken(stand_in)).then_some(stand_in)
}

/// `F5` temporarily overrides `keyboard_driving` back to on-foot bindings
/// (useful in scripted vehicle seats where the game expects normal prompts).
static FORCE_ON_FOOT_MODE: AtomicBool = AtomicBool::new(false);

fn normalize_unit_circle(x: f32, y: f32) -> (f32, f32) {
    let len = x.hypot(y);
    if len > 1.0 { (x / len, y / len) } else { (x, y) }
}

/// A radio key that shares its key with Cover / Next (RB) and was held while
/// the wheel was still shut: it keeps holding D-pad Left after the wheel opens,
/// until it is let go, so the game sees a hold and not a tap.
static RADIO_HOLD: AtomicBool = AtomicBool::new(false);

/// Whether a shared radio key goes back to RB at this poll (the wheel is open
/// and the key was not already holding the wheel). `latched`: the hold above.
fn radio_key_navigates(cfg: &Bindings, keys: &[KeyState], mb: u32, driving: bool, wheel_open: bool, latched: &mut bool) -> bool {
    let shared_held = driving
        && cfg
            .radio_vks
            .iter()
            .any(|&vk| cfg.buttons.contains(&(vk, RIGHT_SHOULDER)) && bound_vk_held(keys, mb, vk));
    if !shared_held {
        *latched = false;
    } else if !wheel_open {
        *latched = true;
    }
    wheel_open && !*latched
}

/// Whether the keys keep their driving meanings (Shift / Ctrl lean, the handbrake key
/// is A, horn, radio, headlights) in `eval_buttons`: at the wheel, but not while the
/// phone or a menu is up, whose screens read the pad. Ctrl (Back) and the confirm key
/// reached neither the phone nor the pause menu in a car (a tester, 12-18). Gas and
/// brake stay on W / S ([`apply_driving_overrides`]).
fn wheel_keys(driving: bool, phone_open: bool, menu: bool) -> bool {
    driving && !phone_open && !menu
}

#[test]
fn the_phone_and_menus_take_ctrl_and_the_handbrake_key_back_from_the_wheel() {
    assert!(wheel_keys(true, false, false));
    assert!(!wheel_keys(true, true, false));
    assert!(!wheel_keys(true, false, true));
    assert!(!wheel_keys(false, false, false));
}

fn eval_buttons(
    cfg: &Bindings,
    keys: &[KeyState],
    mb: u32,
    driving: bool,
    cinematic: bool,
    direct_active: bool,
    wheel_open: bool,
) -> u32 {
    // Horn / radio / headlights keys act only at the wheel; their on-foot action stays on foot.
    let in_vehicle = driving;
    // Once the wheel opens, the key shown for Next (RB) should navigate.
    // A dedicated radio key still sends D-pad Left.
    let radio_override = |vk| cfg.radio_vks.contains(&vk)
        && !(wheel_open && cfg.buttons.contains(&(vk, RIGHT_SHOULDER)));
    // At the wheel Shift / Ctrl lean, and the configurable handbrake key (default
    // Space) acts as Xbox A handbrake instead of its on-foot binding — yielding
    // back to its on-foot binding (Xbox X) in Cinematic Camera so holding Space
    // enables/disables Auto Drive as prompted on screen.
    let lean_key = |vk: u8| matches!(vk, 0x10 | 0x11 | 0xA0..=0xA3);
    let handbrake_active = driving && !cinematic && cfg.handbrake_vk != 0;
    let mut buttons = cfg
        .buttons
        .iter()
        .filter(|&&(vk, _)| {
            !(driving && lean_key(vk))
                && !(handbrake_active && vk == cfg.handbrake_vk)
                // Horn / radio keys do that, not their on-foot action, at the wheel.
                && !(in_vehicle
                    && (cfg.horn_vks.contains(&vk)
                        || cfg.nitrous_vks.contains(&vk)
                        || radio_override(vk)
                        || cfg.headlights_vks.contains(&vk)))
                && bound_vk_held(keys, mb, vk)
        })
        .fold(0u32, |all, &(_, bit)| all | bit);
    if in_vehicle {
        if any_bound_vk_held(keys, mb, &cfg.horn_vks) {
            buttons |= LEFT_STICK;
        }
        // D-pad Left is radio on foot and the indicator / vehicle menu at the wheel.
        if cfg.radio_vks.iter().any(|&vk| radio_override(vk) && bound_vk_held(keys, mb, vk)) {
            buttons |= LEFT;
        }
        if any_bound_vk_held(keys, mb, &cfg.headlights_vks) {
            buttons |= X;
        }
    }
    if handbrake_active && bound_vk_held(keys, mb, cfg.handbrake_vk) {
        buttons |= A;
    }

    if cfg.focus_vks.iter().copied().any(|vk| bound_vk_held(keys, mb, vk)) {
        buttons |= LEFT_STICK | RIGHT_STICK;
    }

    let mouse_claimed = |vk: u8| {
        cfg.buttons.iter().any(|&(k, _)| k == vk)
            || cfg.focus_vks.contains(&vk)
            || (handbrake_active && cfg.handbrake_vk == vk)
            || (direct_active && cfg.right_stick_mouse_vk == vk)
            || cfg.left_trigger_vk == vk
            || cfg.right_trigger_vk == vk
            || cfg.walk_vks.contains(&vk)
            || cfg.left_drag_vks.contains(&vk)
            || cfg.right_drag_vks.contains(&vk)
            || cfg.strength.iter().any(|keys| keys.contains(&vk))
            || (in_vehicle
                && (cfg.horn_vks.contains(&vk)
                    || cfg.nitrous_vks.contains(&vk)
                    || radio_override(vk)
                    || cfg.headlights_vks.contains(&vk)))
    };
    if mb & MB_MIDDLE != 0 && !mouse_claimed(0x04) {
        buttons |= RIGHT_STICK;
    }
    if mb & MB_X1 != 0 && !mouse_claimed(0x05) {
        buttons |= LEFT_SHOULDER;
    }
    if mb & MB_X2 != 0 && !mouse_claimed(0x06) {
        buttons |= RIGHT_SHOULDER;
    }
    buttons
}

fn apply_driving_overrides(
    cfg: &Bindings,
    keys: &[KeyState],
    mb: u32,
    radial_wheel_active: bool,
    cinematic: bool,
    buttons: &mut u32,
    left_trigger: &mut f32,
    right_trigger: &mut f32,
    left_y: &mut f32,
) {
    let on = |vk: u8| -> f32 {
        if key_held(keys, vk) {
            1.0
        } else {
            0.0
        }
    };
    let on_any = |vks: &[u8]| -> f32 {
        if any_bound_vk_held(keys, mb, vks) {
            1.0
        } else {
            0.0
        }
    };
    // Move up / down are gas / brake, Shift / Ctrl lean, and the handbrake key
    // sends A (in `eval_buttons`). In normal driving, LMB fires RB without RMB
    // strobing the LB wheel; in Cinematic Camera, RMB / LMB stay LT / RT so
    // `SPEED 1 / 2 / 3 [RMB] [LMB]` prompts work directly alongside W / S.
    if cinematic {
        *left_trigger = (*left_trigger).max(on_any(&cfg.move_down));
        *right_trigger = (*right_trigger).max(on_any(&cfg.move_up));
    } else {
        *left_trigger = on(cfg.left_trigger_vk).max(on_any(&cfg.move_down));
        *right_trigger = on(cfg.right_trigger_vk).max(on_any(&cfg.move_up));
        if !radial_wheel_active && (mb & MB_LEFT) != 0 {
            *buttons |= RIGHT_SHOULDER;
        }
    }
    // A lean key bound to nitrous boosts instead of leaning.
    let lean = |vk: u8| if cfg.nitrous_vks.iter().any(|&k| same_lean(k, vk)) { 0.0 } else { on(vk) };
    *left_y = lean(0x10) - lean(0x11);
}

/// Whether nitrous key `k` is lean key `vk` (Shift / Ctrl, either side).
fn same_lean(k: u8, vk: u8) -> bool {
    match vk {
        0x10 => matches!(k, 0x10 | 0xA0 | 0xA1),
        0x11 => matches!(k, 0x11 | 0xA2 | 0xA3),
        _ => k == vk,
    }
}

/// Horn and nitrous at the wheel: both are LS in the game, which boosts when LS
/// comes with throttle. Nitrous adds full throttle; the horn (without nitrous)
/// lets the throttle go so it only honks.
/// When the gas and the Nitrous key have been down together since this poll.
static NITRO_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

/// Whether Nitrous presses LS now: only with the gas down (the game reads LS with the
/// throttle as the boost; the key gives no throttle of its own, so with the nitrous used up it
/// does not drive the car), and only once both have been down [`NITRO_LS_AFTER`], so LS
/// never lands before the throttle and honks instead (a tester, 12-19).
fn nitro_ls(key: bool, throttle: f32, now: Instant) -> bool {
    let mut since = NITRO_SINCE.lock().unwrap_or_else(|e| e.into_inner());
    nitro_step(&mut since, key, throttle, now)
}

const NITRO_LS_AFTER: std::time::Duration = std::time::Duration::from_millis(60);

fn nitro_step(since: &mut Option<Instant>, key: bool, throttle: f32, now: Instant) -> bool {
    if !key || throttle < 0.5 {
        *since = None;
        return false;
    }
    let start = *since.get_or_insert(now);
    now.duration_since(start) >= NITRO_LS_AFTER
}

#[test]
fn nitrous_presses_ls_only_after_the_gas_has_been_down_a_moment() {
    let t = Instant::now();
    let ms = |n| t + std::time::Duration::from_millis(n);
    let mut s = None;
    // No gas: nothing, ever.
    assert!(!nitro_step(&mut s, true, 0.0, t));
    assert!(!nitro_step(&mut s, true, 0.0, ms(500)));
    // Gas and key: LS after the moment.
    assert!(!nitro_step(&mut s, true, 1.0, ms(600)));
    assert!(!nitro_step(&mut s, true, 1.0, ms(640)));
    assert!(nitro_step(&mut s, true, 1.0, ms(670)));
    // Gas let go: LS stops at once and the wait starts again.
    assert!(!nitro_step(&mut s, true, 0.0, ms(700)));
    assert!(!nitro_step(&mut s, true, 1.0, ms(710)));
}

fn horn_and_nitrous(cfg: &Bindings, keys: &[KeyState], mb: u32, buttons: &mut u32, right_trigger: &mut f32) {
    let nitrous = any_bound_vk_held(keys, mb, &cfg.nitrous_vks);
    if nitrous {
        *buttons |= LEFT_STICK;
        *right_trigger = 1.0;
    } else if any_bound_vk_held(keys, mb, &cfg.horn_vks) {
        *right_trigger = 0.0;
    }
}

/// The game's stick dead zone, cleared radially for the puzzle drag (as the
/// mouse-look curve does) so a small drag already registers its direction.
const DRAG_DEAD_ZONE: f32 = 0.24;
/// Drags shorter than this (stick units) stay centered.
const DRAG_REST: f32 = 0.02;
const DEFAULT_DRAG_RANGE: f32 = 400.0;

/// `stick_drag_range` / `DARNER_STICK_DRAG_RANGE`: mouse counts from the center
/// to a full stick (400 by default: about half an inch at 800 DPI).
static DRAG_RANGE_BITS: AtomicU32 = AtomicU32::new(0);
/// `flight_mouse` / `DARNER_FLIGHT_MOUSE` (off by default): in the pilot's seat
/// (with flight keys bound) the mouse flies (pitch / roll on the left stick)
/// instead of turning the camera, like the classic PC "mouse control for flying".
static FLIGHT_MOUSE: AtomicBool = AtomicBool::new(false);

/// Where the puzzle drag has put each stick (raw, before the dead-zone clear).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct DragSticks {
    left: Option<(f32, f32)>,
    right: Option<(f32, f32)>,
}

static DRAG: Mutex<DragSticks> = Mutex::new(DragSticks { left: None, right: None });

/// The stick's place after `dx`, `dy` mouse counts: `range` counts make a
/// full stick, mouse up is stick up (unless `invert_y`), and it stays inside
/// the unit circle, so circling the mouse turns the stick round its rim.
fn drag_step(pos: (f32, f32), dx: f32, dy: f32, range: f32, invert_y: bool) -> (f32, f32) {
    let y_sign = if invert_y { 1.0 } else { -1.0 };
    normalize_unit_circle(pos.0 + dx / range, pos.1 + dy * y_sign / range)
}

/// The stick a drag place gives the game: centered while short, else its
/// direction kept and its length lifted past the dead zone.
fn drag_output(pos: (f32, f32)) -> (f32, f32) {
    let len = pos.0.hypot(pos.1);
    if len < DRAG_REST {
        return (0.0, 0.0);
    }
    let out = DRAG_DEAD_ZONE + (1.0 - DRAG_DEAD_ZONE) * len.min(1.0);
    (pos.0 / len * out, pos.1 / len * out)
}

/// Advances one stick's drag: held, it starts at the center and follows the
/// mouse; released, it is gone (the stick recenters).
fn advance_drag(slot: &mut Option<(f32, f32)>, held: bool, dx: f32, dy: f32, range: f32, invert_y: bool) -> Option<(f32, f32)> {
    if !held {
        *slot = None;
        return None;
    }
    let pos = drag_step(slot.unwrap_or((0.0, 0.0)), dx, dy, range, invert_y);
    *slot = Some(pos);
    Some(drag_output(pos))
}

fn drag_range() -> f32 {
    match DRAG_RANGE_BITS.load(Ordering::Relaxed) {
        0 => DEFAULT_DRAG_RANGE,
        bits => f32::from_bits(bits),
    }
}

/// What the keys made of the pad this frame, for `DARNER_LOG_KEYPAD`.
#[derive(Clone, Debug, PartialEq, Default)]
struct KeyPadLog {
    buttons: u32,
    /// LT and RT pressed (past a quarter), bit 0 and 1: the mouse buttons' usual place.
    triggers: u8,
    driving: bool,
    flying: bool,
    ui_up: bool,
    direct_on: bool,
    menu: bool,
    phone_open: bool,
    claimed: Vec<u8>,
    controls: Vec<u32>,
}

/// `DARNER_LOG_KEYPAD=1` logs each change of the pad buttons the keys and mouse press, with
/// the screen state that decided them (first 3000 changes), to see which step drops a key on
/// a tester's setup (a hold prompt that a held key never answered, 12-18).
static LOG_KEYPAD: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
    std::env::var("DARNER_LOG_KEYPAD").is_ok_and(|v| !matches!(v.trim(), "" | "0" | "off" | "false"))
});

fn log_key_pad(now: &KeyPadLog) {
    static LAST: Mutex<Option<KeyPadLog>> = Mutex::new(None);
    static LOGGED: AtomicU32 = AtomicU32::new(0);
    if !*LOG_KEYPAD {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref() == Some(now) || LOGGED.fetch_add(1, Ordering::Relaxed) >= 3000 {
        return;
    }
    tracing::info!(
        buttons = format_args!("{:#06x}", now.buttons),
        lt = now.triggers & 1 != 0,
        rt = now.triggers & 2 != 0,
        driving = now.driving,
        flying = now.flying,
        ui_up = now.ui_up,
        rows = now.direct_on,
        menu = now.menu,
        phone = now.phone_open,
        claimed = ?now.claimed,
        controls = ?now.controls,
        "key pad (DARNER_LOG_KEYPAD)"
    );
    *last = Some(now.clone());
}

/// `eval_buttons` in the pilot's seat: keys bound to flying do that only.
fn eval_flight_buttons(cfg: &Bindings, keys: &[KeyState], mb: u32, direct_active: bool) -> u32 {
    let mut free = Bindings {
        buttons: cfg.buttons.iter().copied().filter(|&(vk, _)| !cfg.flight.claims(vk)).collect(),
        focus_vks: cfg.focus_vks.iter().copied().filter(|&vk| !cfg.flight.claims(vk)).collect(),
        ..cfg.clone()
    };
    // A mouse button bound to flying does not also press its stand-in pad button.
    let mut mb_free = mb;
    for (vk, bit) in [(0x04, MB_MIDDLE), (0x05, MB_X1), (0x06, MB_X2)] {
        if cfg.flight.claims(vk) {
            mb_free &= !bit;
        }
    }
    free.walk_vks.clear();
    eval_buttons(&free, keys, mb_free, false, false, direct_active, false)
}

/// The pilot's-seat keys on the pad the game's aircraft read (RT / LT throttle
/// or climb / descend, X / B yaw, the left stick pitch and roll, RB fire, L3
/// the landing gear). Move keys that are not flight
/// keys still move the left stick; LMB / RMB stay RT / LT unless claimed by
/// a flight binding.
#[allow(clippy::too_many_arguments)]
fn apply_flight_overrides(
    cfg: &Bindings,
    keys: &[KeyState],
    mb: u32,
    buttons: &mut u32,
    left_trigger: &mut f32,
    right_trigger: &mut f32,
    left_x: &mut f32,
    left_y: &mut f32,
) {
    let f = &cfg.flight;
    let held = |vks: &[u8]| -> f32 { if any_bound_vk_held(keys, mb, vks) { 1.0 } else { 0.0 } };
    let free = |vks: &[u8]| -> f32 {
        if vks.iter().any(|&vk| !f.claims(vk) && bound_vk_held(keys, mb, vk)) { 1.0 } else { 0.0 }
    };
    *left_x = (held(&f.roll_right) - held(&f.roll_left) + free(&cfg.move_right) - free(&cfg.move_left)).clamp(-1.0, 1.0);
    *left_y = (held(&f.pitch_down) - held(&f.pitch_up) + free(&cfg.move_up) - free(&cfg.move_down)).clamp(-1.0, 1.0);
    *right_trigger = right_trigger.max(held(&f.throttle_up));
    *left_trigger = left_trigger.max(held(&f.throttle_down));
    // the game's aircraft scheme (as documented in upstream PRs #482 and #794):
    // yaw left / right are X / B, fire is RB, the landing gear is L3.
    if held(&f.yaw_left) > 0.0 {
        *buttons |= X;
    }
    if held(&f.yaw_right) > 0.0 {
        *buttons |= B;
    }
    if held(&f.fire) > 0.0 {
        *buttons |= RIGHT_SHOULDER;
    }
    if held(&f.gear) > 0.0 {
        *buttons |= LEFT_STICK;
    }
}

/// Of a key axis and a mouse axis, the one pushed further.
fn stronger(key: f32, mouse: f32) -> f32 {
    if mouse.abs() > key.abs() { mouse } else { key }
}

/// Evaluates a trigger (`LT` or `RT`) from its configured bind and its hard
/// mouse-button fallback (`MB_RIGHT` / `MB_LEFT`). Rebinding the trigger to a
/// mouse button frees the hard mouse button; in the pilot's seat, any key or
/// mouse button claimed by `flight` (e.g. `flight_fire = Mouse1`) is suppressed
/// here so it does not bleed into throttle/brake.
fn trigger_for_seat(
    keys: &[KeyState],
    mb: u32,
    vk: u8,
    hard_bit: u32,
    hard_vk: u8,
    flying: bool,
    flight: &FlightBinds,
) -> f32 {
    if !(flying && flight.claims(vk)) && bound_vk_held(keys, mb, vk) {
        1.0
    } else if !is_mouse_vk(vk) && !(flying && flight.claims(hard_vk)) && mb & hard_bit != 0 {
        1.0
    } else {
        0.0
    }
}

/// Keyboard arrow-style fallback for the right stick (`I/J/K/L`), normalized
/// to the unit circle. While flying, any of `I/J/K/L` claimed by a pilot-seat
/// flight bind (e.g. `flight_pitch_down = I`) is excluded so aircraft controls
/// do not spin the camera.
fn bound_look(cfg: &Bindings, keys: &[KeyState], mb: u32, flying: bool) -> (f32, f32) {
    let axis = |dir: usize| {
        f32::from(cfg.look[dir].iter().any(|&vk|
            !(flying && cfg.flight.claims(vk)) && bound_vk_held(keys, mb, vk)))
    };
    normalize_unit_circle(axis(3) - axis(2), axis(0) - axis(1))
}

/// Builds a `PadState` from PC Mouse & Keyboard when `DARNER_CONTROLS=mnk` or mouse is captured.
pub(super) fn mnk_pad(keys: &[KeyState]) -> PadState {
    let cfg = load_config();

    let direct_active = crate::mousehook::active();
    let captured = CAPTURED.load(Ordering::Relaxed);
    let map_open = crate::mapmouse::is_map_active();
    MAP_OPEN_HINT.store(map_open, Ordering::Relaxed);
    LAST_MAP_POLL_US.store(super::now(), Ordering::Release);
    let wheel_open = crate::mousehook::refresh_radial_wheel_cache();

    let mut mb = if captured { MOUSE_BUTTONS.load(Ordering::Relaxed) } else { 0 };

    let wheel = WHEEL_ACCUM.swap(0, Ordering::Relaxed);
    // The Darner layout's weapon and radio wheels: the mouse picks a slot and holds it
    // there, the scroll wheel steps it (`darner::radial`). Not in the other layouts: the
    // radio wheel scrolled on and on with the mouse's held place (a tester, 2026-12-16).
    let darner_radial = cfg.darner.is_some() && darner::native_mouse() && wheel_open;
    if cfg.darner.is_some() && !darner_radial {
        darner::end_radial();
        if captured { mb |= darner::wheel_button(); }
    } else if cfg.darner.is_none() && captured && WHEEL_BOUND.load(Ordering::Relaxed) != 0 {
        mb |= darner::wheel_button();
    }
    let key_factor = if keys.is_empty() { 1.0 } else { super::keymenu::now() };
    // Keys bound to game actions (`actions`): held ones hold their control through
    // the script hook, and in their context no pad binding sees them.
    // Keyboard rows work the game's own actions (`direct`, and the play-only action rows),
    // except under the game's menus, the map, the wheels and the phone, whose screens read
    // the pad: there a key on an action row (Jump (on foot) on Space) is no longer held
    // back from Confirm or Back (the phone's Select, the map's keys took none).
    let phone_open = crate::mousehook::is_phone_open();
    let ui_up = map_open || wheel_open || phone_open || crate::mousehook::is_menu_or_paused();
    let hook = actions::any_bound(&cfg) && crate::trainer::controls_ready() && !(ui_up && *ACTIONS_STAND_ASIDE);
    let place = if hook { actions::Place::of(crate::vehicle::seat()) } else { actions::Place::OnFoot };
    let mut held = actions::poll(&cfg, keys, mb, place, hook);
    let direct_on = direct::active(&cfg, crate::trainer::controls_ready(), ui_up);
    let direct_place = if direct_on { actions::Place::of(crate::vehicle::seat()) } else { actions::Place::OnFoot };
    darner::IN_PLAY.store(direct_on && cfg.darner.is_some(), Ordering::Relaxed);
    darner::SCREENS.store(cfg.darner.is_some() && (map_open || phone_open || crate::mousehook::is_menu_or_paused()), Ordering::Relaxed);
    let menus = !direct_on && ui_up && crate::trainer::controls_ready();
    let rows = direct::poll(&cfg.direct, keys, mb, direct_place, direct_on, menus);
    for c in rows.controls {
        if !held.controls.contains(&c) {
            held.controls.push(c);
        }
    }
    for vk in rows.claimed {
        if !held.claimed.contains(&vk) {
            held.claimed.push(vk);
        }
    }
    crate::trainer::hold_controls(&held.controls);
    // Nitrous at the wheel also presses the pad's way (LS with the gas down, `nitro_ls`), which
    // the game reads as the boost, with its action held: the action alone fired nothing for a
    // player (a tester, 12-19). Read before the claimed keys leave `keys`.
    let nitrous_held = any_bound_vk_held(keys, mb, &cfg.nitrous_vks);
    let free_keys;
    let keys: &[KeyState] = if held.claimed.is_empty() {
        keys
    } else {
        let (k, m) = actions::without(&held.claimed, keys, mb);
        free_keys = k;
        mb = m;
        &free_keys
    };
    // On the phone the left mouse button selects (A) and the right one goes back (B). In its
    // camera the left button keeps its play role (the pad's RT, the shutter): as A it took no
    // picture once the camera counted as the phone (#1159; two players, 12-20).
    let phone_left = if crate::mousehook::is_phone_camera_open() { 0 } else { MB_LEFT };
    let phone_clicks = if phone_open && captured { mb & (phone_left | MB_RIGHT) } else { 0 };
    mb &= !phone_clicks;
    let click_mode = lmb_melee();
    let weapon_read = ads_multiplier() != 1.0 || (click_mode != LmbMelee::Off && mb & MB_LEFT != 0);
    let unarmed = if weapon_read && !map_open && !wheel_open
        && crate::vehicle::seat() == crate::vehicle::Seat::None
    {
        crate::vehicle::is_unarmed()
    } else {
        None
    };
    let melee = melee_click(click_mode, unarmed == Some(true), &mut mb);
    let on_any = |vks: &[u8]| f32::from(any_bound_vk_held(keys, mb, vks));

    // Where the player sits, read only when a seat feature is on.
    let force_on_foot = FORCE_ON_FOOT_MODE.load(Ordering::Relaxed);
    let seat = if !force_on_foot && (crate::vehicle::keyboard_driving() || cfg.flight.any()) {
        crate::vehicle::seat()
    } else {
        crate::vehicle::Seat::None
    };
    let driving = crate::vehicle::keyboard_driving() && seat == crate::vehicle::Seat::Driver;
    let title_menu = crate::mousehook::is_menu_or_paused();
    AT_WHEEL.store(driving && (cfg.darner.is_some() || !title_menu), Ordering::Relaxed);
    // (As the window's messages have it, `title_ui` there.)
    let menu_mouse = crate::mousehook::menumouse::enabled() || (cfg.darner.is_some() && darner::native_mouse());
    MENU_TAKES_MOUSE.store(menu_mouse && title_menu && !map_open && !crate::settings::is_open(), Ordering::Relaxed);
    let flying = cfg.flight.any() && seat == crate::vehicle::Seat::AircraftPilot;
    let flight_mouse = flying && captured && !map_open && FLIGHT_MOUSE.load(Ordering::Relaxed);

    // Right-Stick mouse hold (default Alt) for carjacking / lockpicking / fishing
    // under `DARNER_MOUSE_CAMERA=direct`: temporarily pauses direct camera look and
    // steers the 360-degree analog right stick directly with the mouse.
    let rs_mouse_held = direct_active
        && captured
        && cfg.right_stick_mouse_vk != 0
        && bound_vk_held(keys, mb, cfg.right_stick_mouse_vk)
        && !key_held(keys, 0x0D) // don't collide with Alt+Enter
        && !key_held(keys, 0x09); // don't collide with Alt+Tab
    // Puzzle drag (`left_stick_drag` / `right_stick_drag`): while held the
    // mouse places that stick, and it stays where the mouse leaves it.
    let drag_ok = captured && !map_open;
    let left_drag_held = drag_ok && any_bound_vk_held(keys, mb, &cfg.left_drag_vks);
    let right_drag_held = drag_ok && any_bound_vk_held(keys, mb, &cfg.right_drag_vks);
    // The mouse is on a stick now, not the direct camera.
    let mouse_on_pad = rs_mouse_held || left_drag_held || right_drag_held || flight_mouse;
    let was_on_pad = RIGHT_STICK_MOUSE_ACTIVE.swap(mouse_on_pad, Ordering::Relaxed);
    if mouse_on_pad && !was_on_pad {
        crate::mousehook::clear_motion();
    }

    let (mut buttons, mut left_trigger, mut right_trigger, mut left_x, mut left_y) =
        if let Some(bindings) = &cfg.darner {
            // In the pilot's seat, keys bound to flying do that only (as `eval_flight_buttons`
            // does for the other layouts): Darner's layout never sees them, then they fly.
            let free: Vec<KeyState>;
            let keys_for_layout = if flying {
                free = keys.iter().copied().filter(|k| !cfg.flight.claims(k.virtual_key)).collect();
                &free[..]
            } else {
                keys
            };
            let pad = darner::pad(&cfg, bindings, keys_for_layout, mb, driving, darner_radial);
            let (mut buttons, mut lt, mut rt) = (pad.buttons, pad.left_trigger, pad.right_trigger);
            let (mut lx, mut ly) = (pad.left_x * key_factor, pad.left_y * key_factor);
            if flying {
                apply_flight_overrides(&cfg, keys, mb, &mut buttons, &mut lt, &mut rt, &mut lx, &mut ly);
            }
            (buttons, lt, rt, lx, ly)
        } else {
            let cinematic = driving && crate::vehicle::is_cinematic_camera_active();
            let mut buttons = if flying {
                eval_flight_buttons(&cfg, keys, mb, direct_active)
            } else {
                let mut latched = RADIO_HOLD.load(Ordering::Relaxed);
                let navigates = radio_key_navigates(&cfg, keys, mb, driving, wheel_open, &mut latched);
                RADIO_HOLD.store(latched, Ordering::Relaxed);
                eval_buttons(&cfg, keys, mb, wheel_keys(driving, phone_open, crate::mousehook::is_menu_or_paused()), cinematic, direct_active, navigates)
            };
            // The wheel steps the phone's list up and down, else the d-pad left / right.
            if wheel > 0 { buttons |= if phone_open { UP } else { LEFT }; }
            if wheel < 0 { buttons |= if phone_open { DOWN } else { RIGHT }; }
            let mut lt = trigger_for_seat(keys, mb, cfg.left_trigger_vk, MB_RIGHT, 0x02, flying, &cfg.flight);
            let mut rt = trigger_for_seat(keys, mb, cfg.right_trigger_vk, MB_LEFT, 0x01, flying, &cfg.flight);
            let mut lx = (on_any(&cfg.move_right) - on_any(&cfg.move_left)) * key_factor;
            let mut ly = (on_any(&cfg.move_up) - on_any(&cfg.move_down)) * key_factor;
            let menu = crate::mousehook::is_menu_or_paused();
            if MENU_TAKES_MOUSE.load(Ordering::Relaxed) {
                let held = |key: Option<u8>| f32::from(key.is_some_and(|vk| bound_vk_held(keys, mb, vk)));
                lt = lt.max(held(menu_trigger_key(&cfg, cfg.left_trigger_vk, b'Z')));
                rt = rt.max(held(menu_trigger_key(&cfg, cfg.right_trigger_vk, b'X')));
            }
            if driving && !menu {
                apply_driving_overrides(&cfg, keys, mb, wheel_open, cinematic, &mut buttons, &mut lt, &mut rt, &mut ly);
                // With the phone up the car still drives (W / S gas and brake), but Ctrl is the
                // phone's Back, not a lean.
                if phone_open {
                    ly = 0.0;
                }
            } else if driving {
                // A shop's or the pause menu's screen in a car reads the pad as menus do:
                // W / S move up and down, and Ctrl (Back) leans nothing. Its lean pushed the
                // stick down, so in a respray shop one press of Back also stepped to the next
                // option (a tester, 12-18).
            } else if flying {
                apply_flight_overrides(&cfg, keys, mb, &mut buttons, &mut lt, &mut rt, &mut lx, &mut ly);
            }
            (buttons, lt, rt, lx, ly)
        };
    if phone_clicks & MB_LEFT != 0 {
        buttons |= A;
    }
    if phone_clicks & MB_RIGHT != 0 {
        buttons |= B;
    }
    buttons |= held.buttons;
    if driving {
        horn_and_nitrous(&cfg, keys, mb, &mut buttons, &mut right_trigger);
        if nitro_ls(nitrous_held, right_trigger, Instant::now()) {
            buttons |= LEFT_STICK;
        }
    }
    buttons |= crate::mousehook::menumouse::buttons();
    // Key press strength (F1 > Controls): what keys and mouse buttons press.
    step_strength(&cfg, keys, mb);
    left_trigger = super::strength::scaled(left_trigger, super::strength::lt());
    right_trigger = super::strength::scaled(right_trigger, super::strength::rt());

    // The world map's clicks (`crate::mapmouse`): short presses of A, B, X,
    // LB, RB and the triggers.
    let map = crate::mapmouse::pad();
    for (pressed, bit) in [
        (map.a, A),
        (map.b, B),
        (map.x, X),
        (map.left_shoulder, LEFT_SHOULDER),
        (map.right_shoulder, RIGHT_SHOULDER),
    ] {
        if pressed {
            buttons |= bit;
        }
    }
    if map.left_trigger {
        left_trigger = 1.0;
    }
    if map.right_trigger {
        right_trigger = 1.0;
    }

    buttons |= melee;
    log_key_pad(&KeyPadLog {
        buttons,
        triggers: u8::from(left_trigger > 0.25) | u8::from(right_trigger > 0.25) << 1,
        driving,
        flying,
        ui_up,
        direct_on,
        menu: crate::mousehook::is_menu_or_paused(),
        phone_open,
        claimed: held.claimed.clone(),
        controls: held.controls.clone(),
    });
    // Any press aims: keys press 0 or 1, times the key strength (which may be under half).
    ARMED_AIMING.store(unarmed == Some(false) && left_trigger > 0.0, Ordering::Relaxed);

    let dx = RAW_DX.swap(0, Ordering::Relaxed) as f32;
    let dy = RAW_DY.swap(0, Ordering::Relaxed) as f32;
    let sens = camera_look_sensitivity();
    let invert_y = INVERT_Y.load(Ordering::Relaxed);
    let (left_drag, right_drag) = {
        let mut d = DRAG.lock().unwrap_or_else(|e| e.into_inner());
        let range = drag_range();
        (
            advance_drag(&mut d.left, left_drag_held, dx, dy, range, invert_y),
            advance_drag(&mut d.right, right_drag_held, dx, dy, range, invert_y),
        )
    };
    // With the direct camera (DARNER_MOUSE_CAMERA=direct) live, the mouse turns the camera
    // itself (`mousehook`), not the stick; in menus, the map, the weapon wheel, and while
    // holding `right_stick_mouse` (Alt) for minigames it stays here.
    let (mut rx, mut ry) = if captured && darner_radial && !mouse_on_pad {
        let (x, y, lt, rt) = darner::radial(dx, dy, left_trigger, right_trigger);
        left_trigger = lt;
        right_trigger = rt;
        (x, y)
    } else if let Some(r) = right_drag {
        r
    } else if left_drag.is_some() {
        (0.0, 0.0)
    } else if flight_mouse {
        let (mx, my) = smooth_mouse_stick(dx, dy, sens, invert_y);
        left_x = stronger(left_x, mx);
        left_y = stronger(left_y, my);
        (0.0, 0.0)
    } else if !rs_mouse_held && crate::mousehook::camera_live() {
        (0.0, 0.0)
    } else if crate::mapmouse::wheel_only() && MAP_OPEN_HINT.load(Ordering::Relaxed) {
        // On the map with `DARNER_MAP_MOUSE=wheel` the mouse moves nothing.
        (0.0, 0.0)
    } else {
        smooth_mouse_stick(dx, dy, sens, invert_y)
    };

    // Keyboard arrow-style fallback for right stick (I/J/K/L) normalized to unit circle
    // so diagonal minigame sweeps stay circular instead of sqrt(2) corners.
    // On the Darner layout's wheels a held look key points the wheel instead of the
    // mouse's held slot: the wheel's prompt shows those keys, and they did nothing
    // there (a player, 2026-12-17).
    {
        let (kx, ky) = if let Some(bindings) = &cfg.darner {
            darner::look(&cfg, bindings, keys, mb)
        } else {
            bound_look(&cfg, keys, mb, flying)
        };
        if darner_radial {
            if kx != 0.0 || ky != 0.0 {
                (rx, ry) = (kx, ky);
            }
        } else if cfg.darner.is_some() {
            rx = stronger(kx * key_factor, rx);
            ry = stronger(ky * key_factor, ry);
        } else if rx == 0.0 && ry == 0.0 {
            (rx, ry) = (kx * key_factor, ky * key_factor);
        }
    }

    if !driving && !flying && cfg.walk_vks.iter().any(|&vk| bound_vk_held(keys, mb, vk)) {
        let scale = match WALK_SCALE_BITS.load(Ordering::Relaxed) {
            0 => DEFAULT_WALK_SCALE,
            bits => f32::from_bits(bits),
        };
        (left_x, left_y) = walk_stick(left_x, left_y, scale);
    }
    if let Some(l) = left_drag {
        (left_x, left_y) = l;
    }

    PadState {
        buttons,
        left_trigger,
        right_trigger,
        left_x,
        left_y,
        right_x: rx,
        right_y: ry,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_look_is_on_unless_turned_off() {
        assert!(linear_look_wanted(None));
        assert!(linear_look_wanted(Some("1")));
        assert!(linear_look_wanted(Some(" on ")));
        assert!(!linear_look_wanted(Some("0")));
        assert!(!linear_look_wanted(Some(" OFF ")));
        assert!(!linear_look_wanted(Some("false")));
        assert!(!linear_look_wanted(Some("no")));
    }

    #[test]
    fn darner_mnk_switch_is_1_or_0_else_the_file() {
        assert_eq!(mnk_switch(Some("1")), Some(true));
        assert_eq!(mnk_switch(Some(" 0 ")), Some(false));
        assert_eq!(mnk_switch(Some("")), None);
        assert_eq!(mnk_switch(Some("yes")), None);
        assert_eq!(mnk_switch(None), None);
    }

    /// CONTROLS decides over MOUSE AND KEYBOARD at each use, so that it changes
    /// at run time: the pads keep it off, Keyboard & Mouse on, Auto follows the switch.
    #[test]
    fn controls_decide_over_the_mouse_and_keyboard_switch_at_each_use() {
        for switch in [false, true] {
            assert!(!mnk_under(ControlsMode::Pad, switch));
            assert!(mnk_under(ControlsMode::Mnk, switch));
            assert_eq!(mnk_under(ControlsMode::Auto, switch), switch);
        }
        assert!(controls_mode_of(Some(" MNK ")) == ControlsMode::Mnk);
        assert!(controls_mode_of(Some("dualsense")) == ControlsMode::Pad);
        assert!(controls_mode_of(Some("pad")) == ControlsMode::Pad);
        assert!(controls_mode_of(Some("auto")) == ControlsMode::Auto);
        assert!(controls_mode_of(None) == ControlsMode::Auto);
    }

    #[test]
    fn the_mouse_is_never_captured_without_mouse_and_keyboard() {
        assert!(!capture_allowed(false, true));
        assert!(!capture_allowed(false, false));
        assert!(!capture_allowed(true, false));
        assert!(capture_allowed(true, true));
    }

    static MOUSE_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    #[cfg(windows)]
    fn gamepad_cursor_hides_only_over_foreground_client_area() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;
        assert!(should_hide_pad_cursor(wm::WM_SETCURSOR, wm::HTCLIENT as isize, true));
        assert!(!should_hide_pad_cursor(wm::WM_SETCURSOR, wm::HTCAPTION as isize, true));
        assert!(!should_hide_pad_cursor(wm::WM_SETCURSOR, wm::HTLEFT as isize, true));
        assert!(!should_hide_pad_cursor(wm::WM_SETCURSOR, wm::HTCLIENT as isize, false));
        // F1 open: the arrow over the client area, the frame's own pointers elsewhere.
        assert!(menu_arrow(wm::WM_SETCURSOR, wm::HTCLIENT as isize, true));
        assert!(!menu_arrow(wm::WM_SETCURSOR, wm::HTCLIENT as isize, false));
        assert!(!menu_arrow(wm::WM_SETCURSOR, wm::HTLEFT as isize, true));
        assert!(!menu_arrow(wm::WM_MOUSEMOVE, wm::HTCLIENT as isize, true));
        assert!(!should_hide_pad_cursor(wm::WM_MOUSEMOVE, wm::HTCLIENT as isize, true));
    }

    fn ks(vk: u8) -> KeyState {
        KeyState {
            virtual_key: vk,
            ..Default::default()
        }
    }

    #[test]
    fn ini_parses_with_utf8_bom_comments_and_sections() {
        let raw = "\u{FEFF}sensitivity = 2.5 ; fast\r\n[Controls]\r\njump = E # remap jump\r\nsprint = LSHIFT\r\n";
        let map = parse_ini_text(raw);
        assert_eq!(map.get("sensitivity").map(String::as_str), Some("2.5"));
        assert_eq!(map.get("jump").map(String::as_str), Some("E"));
        assert_eq!(map.get("sprint").map(String::as_str), Some("LSHIFT"));
    }

    /// A controls.ini in UTF-16 (PowerShell 5's `>` and `Out-File`, Notepad's
    /// "Unicode") or in a code page (an accented comment saved as ANSI) is
    /// read, not skipped as if there were none.
    #[test]
    fn updating_controls_keeps_other_bindings_and_recognizes_the_first_key_after_a_bom() {
        let utf8 = "\u{FEFF}sensitivity = 2\r\njump = E\r\nsensitivity = 1.5\r\n";
        let adjusted = upsert_ini_key(utf8, "sensitivity", &["mouse_sensitivity"], "3");
        assert_eq!(adjusted, "\u{FEFF}sensitivity = 3\r\njump = E\r\n");
        assert_eq!(parse_ini_text(&adjusted).get("sensitivity").map(String::as_str), Some("3"));

        let mut wide = vec![0xFF, 0xFE];
        wide.extend("jump = E\r\ninvert_y = 0\r\n".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(upsert_ini_key(&decode_controls(&wide), "invert_y", &[], "1"), "jump = E\r\ninvert_y = 1\r\n");
    }

    #[test]
    fn a_controls_ini_that_is_not_utf8_is_read() {
        let dir = std::env::temp_dir().join(format!("darner-controls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let text = "jump = E\r\nsensitivity = 2\r\n";
        let mut le = vec![0xFF, 0xFE];
        le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let mut be = vec![0xFE, 0xFF];
        be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        let ansi = b"; touche \xE9\r\njump = E\r\nsensitivity = 2\r\n".to_vec();
        for (name, bytes) in [("le.ini", le), ("be.ini", be), ("ansi.ini", ansi)] {
            let path = dir.join(name);
            std::fs::write(&path, bytes).expect("the file written");
            let map = parse_ini_text(&read_controls(&path).unwrap_or_default());
            let value = |key: &str| map.get(key).cloned();
            assert_eq!(value("jump").as_deref(), Some("E"), "{name}");
            assert_eq!(value("sensitivity").as_deref(), Some("2"), "{name}");
        }
        assert_eq!(read_controls(&dir.join("missing.ini")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn directional_controls_accept_comma_separated_alternatives() {
        use darner_core::pad::PadControl as C;
        let custom = parse_ini_text(
            "move_up = W, Up, W\nmove_down = S, Down\nmove_left = A, Left\nmove_right = D, Right\n",
        );
        let cfg = build_bindings(&custom);
        assert_eq!(cfg.move_up, vec![b'W', 0x26]);
        assert_eq!(cfg.move_down, vec![b'S', 0x28]);
        assert_eq!(cfg.move_left, vec![b'A', 0x25]);
        assert_eq!(cfg.move_right, vec![b'D', 0x27]);

        let bound = bound_keys_of(&cfg);
        assert_eq!(keys_of(&bound, C::LeftStickUp), vec![b'W', 0x26]);
        assert_eq!(keys_of(&bound, C::LeftStickDown), vec![b'S', 0x28]);
        assert_eq!(keys_of(&bound, C::LeftStickLeft), vec![b'A', 0x25]);
        assert_eq!(keys_of(&bound, C::LeftStickRight), vec![b'D', 0x27]);
        assert!(any_bound_vk_held(&[ks(0x26)], 0, &cfg.move_up));
        assert!(any_bound_vk_held(&[ks(b'W')], 0, &cfg.move_up));
        assert!(!any_bound_vk_held(&[ks(b'X')], 0, &cfg.move_up));

        let unbound = build_bindings(&parse_ini_text("move_up = none\n"));
        assert!(unbound.move_up.is_empty());
    }

    #[test]
    fn reset_controls_text_preserves_keyboard_driving_on_and_off() {
        for (enabled, expected) in [(false, "0"), (true, "1")] {
            let parsed = parse_ini_text(&default_controls_ini_text(enabled));
            assert_eq!(
                parsed.get("keyboard_driving").map(String::as_str),
                Some(expected)
            );
        }
    }

    #[test]
    fn walk_key_is_unbound_by_default_and_read_from_controls_ini() {
        let none = build_bindings(&parse_ini_text("sprint = SHIFT\n"));
        if std::env::var("DARNER_WALK_KEY").is_err() {
            assert!(none.walk_vks.is_empty());
        }
        let cfg = build_bindings(&parse_ini_text("walk = G, Mouse4\n"));
        assert_eq!(cfg.walk_vks, vec![b'G', 0x05]);
        let off = build_bindings(&parse_ini_text("walk = none\n"));
        assert!(off.walk_vks.is_empty());
    }

    #[test]
    fn profile_of_a_file_without_the_key_keeps_existing_files_working() {
        let mut text = "sensitivity = 2.0\n".to_owned();
        let mut entries = parse_ini_text(&text);
        assert_eq!(load_profile(&mut text, &mut entries), Profile::Classic);
        assert_eq!(entries.get("sensitivity").map(String::as_str), Some("2.0"));
        assert_eq!(parse_ini_text(&text), entries);
        assert!(matches_preset(&entries, Profile::Classic));
        // Bindings from before profiles: Custom, nothing is rewritten.
        assert_eq!(infer_profile(&parse_ini_text("sprint = Ctrl\n")), Profile::Custom);
        // A file that holds exactly the Classic PC layout is recognised as it.
        assert_eq!(infer_profile(&preset_entries(Profile::Classic)), Profile::Classic);
        let modern = parse_ini_text("profile = modern\n");
        assert_eq!(infer_profile(&modern), Profile::Modern);
    }

    #[test]
    fn profile_key_is_believed_only_while_bindings_match() {
        let mut classic = preset_entries(Profile::Classic);
        classic.insert("profile".to_owned(), "classic".to_owned());
        assert_eq!(infer_profile(&classic), Profile::Classic);
        classic.insert("jump".to_owned(), "J".to_owned());
        assert_eq!(infer_profile(&classic), Profile::Custom, "one edited binding");
        let mut modern = HashMap::new();
        modern.insert("profile".to_owned(), "modern".to_owned());
        assert_eq!(infer_profile(&modern), Profile::Modern);
        modern.insert("sprint".to_owned(), "Ctrl".to_owned());
        assert_eq!(infer_profile(&modern), Profile::Custom);
        // Custom stays Custom even if the bindings equal a preset.
        let mut custom = preset_entries(Profile::Classic);
        custom.insert("profile".to_owned(), "custom".to_owned());
        assert_eq!(infer_profile(&custom), Profile::Custom);
    }

    #[test]
    fn older_classic_files_take_the_mouse_shortcut_without_overwriting_edits() {
        for (name, jump, melee) in [("classic", "MOUSE3, B", None), ("an-older-name", "none", Some("MOUSE3, B"))] {
            let mut text = "sensitivity = 2.0\n".to_owned();
            let mut entries = preset_entries(Profile::Classic);
            entries.insert("profile".into(), name.into());
            entries.insert("jump".into(), jump.into());
            entries.insert("cover".into(), "Q".into());
            entries.insert("right_stick_drag".into(), "MOUSE5".into());
            if let Some(melee) = melee {
                entries.insert("melee".into(), melee.into());
            }
            for (key, value) in &entries {
                text = upsert_ini_key(&text, key, &[], value);
            }
            entries = parse_ini_text(&text);
            assert_eq!(load_profile(&mut text, &mut entries), Profile::Classic);
            assert_eq!(entries.get("cover").map(String::as_str), Some("Q, MOUSE3"));
            assert_eq!(entries.get("jump").map(String::as_str), Some("SPACE, B"));
            assert_eq!(entries.get("right_stick_drag").map(String::as_str), Some("R, MOUSE5"));
            assert_eq!(entries.get("sensitivity").map(String::as_str), Some("2.0"));
            assert_eq!(parse_ini_text(&text), entries);
        }

        let mut text = "profile = classic\ncover = E\n".to_owned();
        let mut entries = parse_ini_text(&text);
        assert_eq!(load_profile(&mut text, &mut entries), Profile::Custom);
        assert_eq!(text, "profile = classic\ncover = E\n");
    }

    #[test]
    fn an_unknown_profile_name_on_the_classic_layout_loads_as_classic_unchanged() {
        // A file written with an older name for the Classic PC profile, layout untouched.
        let mut text = "sensitivity = 1.5\n".to_owned();
        let mut entries = preset_entries(Profile::Classic);
        entries.insert("profile".into(), "an-older-name".into());
        for (key, value) in &entries {
            text = upsert_ini_key(&text, key, &[], value);
        }
        entries = parse_ini_text(&text);
        let before = entries.clone();
        assert_eq!(load_profile(&mut text, &mut entries), Profile::Classic);
        for (key, value) in &before {
            assert_eq!(entries.get(key), Some(value), "{key} kept");
        }
        assert_eq!(parse_ini_text(&text), entries);

        // The same name on a layout that is neither preset stays the user's own.
        let mut text = "profile = an-older-name\ncover = E\n".to_owned();
        let mut entries = parse_ini_text(&text);
        assert_eq!(load_profile(&mut text, &mut entries), Profile::Custom);
        assert_eq!(text, "profile = an-older-name\ncover = E\n");
    }

    #[test]
    fn switching_profile_replaces_bindings_and_keeps_options() {
        let mut text = "# my file\nsensitivity = 2.5\nsprint = Ctrl\nA = Shift\nlb = Q\nprofile = custom\n".to_owned();
        let mut entries = parse_ini_text(&text);
        apply_profile_to(&mut text, &mut entries, Profile::Classic);
        let parsed = parse_ini_text(&text);
        assert_eq!(parsed, entries, "text and entries agree");
        assert_eq!(parsed.get("sensitivity").map(String::as_str), Some("2.5"));
        assert_eq!(parsed.get("sprint").map(String::as_str), Some("SHIFT"));
        assert_eq!(parsed.get("crouch").map(String::as_str), Some("CTRL"));
        assert!(!parsed.contains_key("a") && !parsed.contains_key("lb"));
        assert_eq!(parsed.get("profile").map(String::as_str), Some("classic"));
        assert!(text.contains("# my file"));
        assert_eq!(infer_profile(&parsed), Profile::Classic);

        apply_profile_to(&mut text, &mut entries, Profile::Modern);
        let parsed = parse_ini_text(&text);
        assert_eq!(parsed.get("profile").map(String::as_str), Some("modern"));
        assert!(!parsed.contains_key("jump") && !parsed.contains_key("horn"));
        assert_eq!(parsed.get("sensitivity").map(String::as_str), Some("2.5"));
        assert_eq!(infer_profile(&parsed), Profile::Modern);
        // Modern PC is exactly the default bindings.
        assert_eq!(build_bindings(&parsed), build_bindings(&HashMap::new()));

        // Custom keeps the bindings, only names them.
        let mut text = "jump = J\n".to_owned();
        let mut entries = parse_ini_text(&text);
        apply_profile_to(&mut text, &mut entries, Profile::Custom);
        assert_eq!(parse_ini_text(&text).get("jump").map(String::as_str), Some("J"));
        assert_eq!(infer_profile(&parse_ini_text(&text)), Profile::Custom);
    }

    #[test]
    fn classic_preset_only_uses_known_binding_keys_and_valid_keys() {
        let names = binding_key_names();
        for &(k, v) in CLASSIC_PRESET {
            assert!(names.contains(&k), "{k} is not a binding key");
            if !v.eq_ignore_ascii_case("none") {
                for part in v.split(',') {
                    assert!(parse_vk(part.trim()).is_some(), "{k} = {v}: bad key {part}");
                }
            }
        }
        assert_ne!(build_bindings(&preset_entries(Profile::Classic)), build_bindings(&HashMap::new()));
    }

    #[test]
    fn nitrous_boosts_and_the_horn_only_honks() {
        let mut b = default_bindings();
        b.horn_vks = vec![b'G'];
        b.nitrous_vks = vec![b'N'];
        // Nitrous: LS with full throttle; on foot N does nothing.
        let (mut buttons, mut rt) = (0, 0.0);
        horn_and_nitrous(&b, &[ks(b'N')], 0, &mut buttons, &mut rt);
        assert_eq!((buttons, rt), (LEFT_STICK, 1.0));
        assert_eq!(eval_buttons(&b, &[ks(b'N')], 0, false, false, false, false), 0);
        assert_eq!(eval_buttons(&b, &[ks(b'N')], 0, true, false, false, false), 0);
        // The horn while accelerating: LS (from eval_buttons) with the throttle let go.
        let (mut buttons, mut rt) = (LEFT_STICK, 1.0);
        horn_and_nitrous(&b, &[ks(b'G')], 0, &mut buttons, &mut rt);
        assert_eq!((buttons, rt), (LEFT_STICK, 0.0));
        // Neither held: nothing changes.
        let (mut buttons, mut rt) = (0, 0.7);
        horn_and_nitrous(&b, &[ks(b'W')], 0, &mut buttons, &mut rt);
        assert_eq!((buttons, rt), (0, 0.7));
        // Shift bound to nitrous does not lean.
        b.nitrous_vks = vec![0xA0];
        let (mut bt, mut lt, mut rt, mut ly) = (0, 0.0, 0.0, 0.0);
        apply_driving_overrides(&b, &[ks(0x10), ks(0xA0)], 0, false, false, &mut bt, &mut lt, &mut rt, &mut ly);
        assert_eq!(ly, 0.0);
        assert!(supports_binding(Profile::Darner, "nitrous") && supports_binding(Profile::Classic, "nitrous"));
    }

    #[test]
    fn game_action_controls_are_the_hashes_of_their_names() {
        use actions::control as c;
        for (name, id) in [
            ("INPUT_VEH_HORN", c::VEH_HORN), ("INPUT_VEH_CAR_BOOST", c::VEH_CAR_BOOST),
            ("INPUT_VEH_HEADLIGHT", c::VEH_HEADLIGHT), ("INPUT_VEH_HEADLIGHT_NEXT", c::VEH_HEADLIGHT_NEXT),
            ("INPUT_VEH_DUCK", c::VEH_DUCK), ("INPUT_VEH_AUTODRIVE_TOGGLE", c::VEH_AUTODRIVE_TOGGLE),
            ("INPUT_CINEMATIC_CAM", c::CINEMATIC_CAM), ("INPUT_VEH_INDICATOR_LEFT", c::VEH_INDICATOR_LEFT),
            ("INPUT_VEH_INDICATOR_RIGHT", c::VEH_INDICATOR_RIGHT), ("INPUT_VEH_NEXT_RADIO", c::VEH_NEXT_RADIO),
            ("INPUT_VEH_PREV_RADIO", c::VEH_PREV_RADIO), ("INPUT_VEH_RADIO_ON_OFF", c::VEH_RADIO_ON_OFF),
            ("INPUT_VEH_EXIT", c::VEH_EXIT), ("INPUT_TOGGLE_HOLSTER", c::TOGGLE_HOLSTER),
            ("INPUT_VEH_TOGGLE_HOLSTER", c::VEH_TOGGLE_HOLSTER), ("INPUT_PHONE", c::PHONE),
            ("INPUT_SWITCH_CHARACTER", c::SWITCH_CHARACTER), ("INPUT_CHARACTER_WHEEL", c::CHARACTER_WHEEL),
            ("INPUT_SPECIAL_ABILITY", c::SPECIAL_ABILITY), ("INPUT_SPRINT", c::SPRINT), ("INPUT_DUCK", c::DUCK),
            ("INPUT_JUMP", c::JUMP), ("INPUT_COVER", c::COVER), ("INPUT_MAP", c::MAP),
            ("INPUT_SKIP_CUTSCENE", c::SKIP_CUTSCENE),
        ] {
            assert_eq!(crate::trainer::joaat(name), id, "{name}");
        }
    }

    #[test]
    fn every_game_action_is_a_bindable_row_in_every_layout() {
        for a in actions::GAME_ACTIONS {
            let meta = CONTROLS.iter().find(|m| m.key == a.key).unwrap_or_else(|| panic!("{} has no row", a.key));
            assert_eq!(meta.aliases, a.aliases, "{}", a.key);
            assert_eq!(meta.default_text, "none", "{} is unbound by default", a.key);
            assert!(meta.about.contains("b99f876b"), "{} says it needs the script hook", a.key);
            for p in Profile::ALL {
                assert!(supports_binding(p, a.key), "{} in {p:?}", a.key);
            }
        }
        // Only Classic PC binds any: its horn (G) and headlights (H).
        for p in [Profile::Darner, Profile::Classic, Profile::Modern] {
            let b = build_bindings(&preset_entries(p));
            for (a, vks) in actions::GAME_ACTIONS.iter().zip(&b.actions) {
                let want: &[u8] = match (p, a.key) {
                    (Profile::Classic, "horn") => b"G",
                    (Profile::Classic, "headlights") => b"H",
                    _ => &[],
                };
                assert_eq!(vks.as_slice(), want, "{p:?} {}", a.key);
            }
        }
        let keys: Vec<_> = actions::GAME_ACTIONS.iter().map(|a| a.key).collect();
        assert!(["horn", "nitrous", "headlights"].iter().all(|k| keys.contains(k) && actions::has_pad_fallback(k)));
    }

    fn with_action(mut b: Bindings, key: &str, vks: &[u8]) -> Bindings {
        let i = actions::GAME_ACTIONS.iter().position(|a| a.key == key).unwrap();
        b.actions[i] = vks.to_vec();
        b
    }

    #[test]
    fn a_vehicle_action_holds_its_control_only_in_a_vehicle() {
        use actions::{Place, control as c, poll};
        let b = with_action(default_bindings(), "vehicle_duck", &[b'N']);
        let held = poll(&b, &[ks(b'N')], 0, Place::Vehicle, true);
        assert_eq!(held.controls, vec![c::VEH_DUCK]);
        assert_eq!(held.claimed, vec![b'N']);
        // Bound but not held: still claimed, nothing held.
        let idle = poll(&b, &[], 0, Place::Vehicle, true);
        assert!(idle.controls.is_empty() && idle.claimed == vec![b'N']);
        // On foot and in the pilot's seat the key is free and holds nothing.
        for place in [Place::OnFoot, Place::Pilot] {
            assert_eq!(poll(&b, &[ks(b'N')], 0, place, true), actions::Held::default());
        }
        // No script hook: nothing at all.
        assert_eq!(poll(&b, &[ks(b'N')], 0, Place::Vehicle, false), actions::Held::default());
    }

    #[test]
    fn on_foot_and_anywhere_actions_follow_their_place() {
        use actions::{Place, control as c, poll};
        let b = with_action(with_action(with_action(default_bindings(), "sprint_on_foot", &[0x11]), "map_key", &[b'M']), "holster", &[0x05]);
        let keys = [ks(0xA2), ks(b'M')];
        let foot = poll(&b, &keys, MB_X1, Place::OnFoot, true);
        assert_eq!(foot.controls, vec![c::TOGGLE_HOLSTER, c::SPRINT, c::MAP]);
        let car = poll(&b, &keys, MB_X1, Place::Vehicle, true);
        assert_eq!(car.controls, vec![c::VEH_TOGGLE_HOLSTER, c::MAP]);
        assert!(!car.claimed.contains(&0x11), "Ctrl leans at the wheel");
        let pilot = poll(&b, &keys, MB_X1, Place::Pilot, true);
        assert_eq!(pilot.controls, vec![c::MAP]);
    }

    #[test]
    fn claimed_keys_press_no_pad_button() {
        use actions::{Place, poll, without};
        // Classic PC: Tab is LB, Ctrl LS, Mouse4 the left-stick drag (no pad bit).
        let b = with_action(with_action(build_bindings(&preset_entries(Profile::Classic)), "holster", &[0x09]), "sprint_on_foot", &[0x11]);
        let keys = [ks(0x09), ks(0xA2)];
        assert_eq!(eval_buttons(&b, &keys, 0, false, false, false, false), LEFT_SHOULDER | LEFT_STICK);
        let held = poll(&b, &keys, 0, Place::OnFoot, true);
        let (free, mb) = without(&held.claimed, &keys, 0);
        assert!(free.is_empty());
        assert_eq!(eval_buttons(&b, &free, mb, false, false, false, false), 0);
        // A claimed mouse button is gone too (Mouse4 would otherwise be LB).
        let d = with_action(default_bindings(), "phone", &[0x05]);
        let held = poll(&d, &[], MB_X1, Place::OnFoot, true);
        let (_, mb) = without(&held.claimed, &[], MB_X1);
        assert_eq!(mb, 0);
        assert_eq!(eval_buttons(&d, &[], MB_X1, false, false, false, false), LEFT_SHOULDER);
        assert_eq!(eval_buttons(&d, &[], mb, false, false, false, false), 0);
        // The Darner layout's stock keys do not see a claimed key either (Space = A).
        let mut entries = preset_entries(Profile::Darner);
        entries.insert("profile".to_owned(), "darner".to_owned());
        let dl = with_action(build_bindings(&entries), "jump_on_foot", &[0x20]);
        let held = poll(&dl, &[ks(0x20)], 0, Place::OnFoot, true);
        let (free, mb) = without(&held.claimed, &[ks(0x20)], 0);
        let pad = darner::pad(&dl, dl.darner.as_ref().unwrap(), &free, mb, false, false);
        assert_eq!(pad.buttons & (A | X), 0);
    }

    #[test]
    fn with_the_script_hook_horn_and_nitrous_press_no_pad_button_and_leave_the_throttle() {
        use actions::{Place, control as c, poll, without};
        let mut b = with_action(with_action(default_bindings(), "horn", &[b'G']), "nitrous", &[b'N']);
        b.horn_vks = vec![b'G'];
        b.nitrous_vks = vec![b'N'];
        for (key, control) in [(b'G', c::VEH_HORN), (b'N', c::VEH_CAR_BOOST)] {
            let keys = [ks(key), ks(b'W')];
            let held = poll(&b, &keys, 0, Place::Vehicle, true);
            assert_eq!(held.controls, vec![control]);
            let (free, mb) = without(&held.claimed, &keys, 0);
            assert_eq!(eval_buttons(&b, &free, mb, true, false, false, false), 0);
            let (mut buttons, mut rt) = (0, 1.0);
            horn_and_nitrous(&b, &free, mb, &mut buttons, &mut rt);
            assert_eq!((buttons, rt), (0, 1.0), "W keeps the throttle");
        }
        // Without the hook the old pad method stays.
        assert!(poll(&b, &[ks(b'G')], 0, Place::Vehicle, false).claimed.is_empty());
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, true, false, false, false), LEFT_STICK);
    }

    #[test]
    fn horn_and_radio_keys_act_only_in_a_vehicle() {
        let mut b = default_bindings();
        b.horn_vks = vec![b'G'];
        b.radio_vks = vec![b'Q'];
        // On foot: Q is cover (RB), G does nothing.
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, false, false, false, false), RIGHT_SHOULDER);
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, false, false, false, false), 0);
        // Driving: G is the horn (LS), Q is D-pad Left (radio / vehicle menu), not cover (RB).
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, true, false, false, false), LEFT_STICK);
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, true, false, false, false), LEFT);
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, true, false, false, true), RIGHT_SHOULDER);
        b.radio_vks.push(b'N');
        assert_eq!(eval_buttons(&b, &[ks(b'N')], 0, true, false, false, true), LEFT);
        // Q held before the wheel opens keeps holding D-pad Left once it is open;
        // let go and pressed again with the wheel open, it is RB (Next) again.
        let mut latched = false;
        let nav = |keys: &[KeyState], open: bool, latched: &mut bool| {
            let n = radio_key_navigates(&b, keys, 0, true, open, latched);
            eval_buttons(&b, keys, 0, true, false, false, n)
        };
        assert_eq!(nav(&[ks(b'Q')], false, &mut latched), LEFT);
        assert_eq!(nav(&[ks(b'Q')], true, &mut latched), LEFT);
        assert_eq!(nav(&[ks(b'Q')], true, &mut latched), LEFT);
        assert_eq!(nav(&[], true, &mut latched), 0);
        assert_eq!(nav(&[ks(b'Q')], true, &mut latched), RIGHT_SHOULDER);
        b.headlights_vks = vec![b'H'];
        // On foot H does nothing; driving, H is headlights (X).
        assert_eq!(eval_buttons(&b, &[ks(b'H')], 0, false, false, false, false), 0);
        assert_eq!(eval_buttons(&b, &[ks(b'H')], 0, true, false, false, false), X);
    }

    /// The trigger strength step keys: unbound by default, read from the file,
    /// offered in every layout, and not passed on as the pad buttons a Darner
    /// layout gives unclaimed keys.
    #[test]
    fn the_strength_step_keys_are_unbound_by_default_and_read_from_the_file() {
        for key in ["trigger_strength_up", "trigger_strength_down", "lt_strength_up", "lt_strength_down", "rt_strength_up", "rt_strength_down"] {
            assert!(CONTROLS.iter().any(|m| m.key == key && m.default_text == "none"), "{key}");
            for p in Profile::ALL {
                assert!(supports_binding(p, key), "{key} in {p:?}");
            }
        }
        assert!(build_bindings(&HashMap::new()).strength.iter().all(Vec::is_empty));
        let file: HashMap<String, String> = [
            ("trigger_strength_up".to_owned(), "PAGEUP, MOUSE5".to_owned()),
            ("trigger_strength_down".to_owned(), "R".to_owned()),
            ("profile".to_owned(), "darner".to_owned()),
        ]
        .into_iter()
        .collect();
        let b = build_bindings(&file);
        assert_eq!(b.strength[..2], [vec![0x21, 0x06], vec![b'R']]);
    }

    /// W / S drive only with keyboard_driving on (#2278); their help says so.
    #[test]
    fn the_gas_and_brake_rows_name_the_keyboard_driving_toggle() {
        for key in ["move_up", "move_down"] {
            let m = CONTROLS.iter().find(|m| m.key == key).expect("a row");
            assert!(m.about.contains("Keyboard driving"), "{key}: {}", m.about);
            assert!(m.about.contains("restart"), "{key}: {}", m.about);
        }
    }

    #[test]
    fn old_classic_stock_layout_picks_up_space_jump_but_custom_bindings_stay() {
        let old = preset_entries(Profile::Classic);
        let mut previous = old;
        previous.extend(PREVIOUS_CLASSIC_ACTIONS.iter().map(|&(key, value)| (key.to_owned(), value.to_owned())));
        previous.insert("sensitivity".into(), "1.5".into());
        let mut text = String::new();
        let mut stock = previous.clone();
        assert_eq!(load_profile(&mut text, &mut stock), Profile::Classic);
        assert_eq!(stock["jump"], "SPACE, B");
        assert_eq!(stock["sensitivity"], "1.5");

        previous.insert("jump".into(), "J".into());
        assert_eq!(load_profile(&mut String::new(), &mut previous), Profile::Custom);
        assert_eq!(previous["jump"], "J");
    }

    #[test]
    fn classic_preset_maps_shift_ctrl_and_space_in_gameplay() {
        let b = build_bindings(&preset_entries(Profile::Classic));
        let press = |vk: u8| eval_buttons(&b, &[ks(vk)], 0, false, false, false, false);
        assert_eq!(press(0x10), A);
        assert_eq!(press(0x20), X);
        assert_eq!(press(0x11), LEFT_STICK);
        assert_eq!(press(0x08), B);
        // F / E interact or enter (Y), not D-pad Right.
        assert_eq!(press(b'F'), Y);
        assert_eq!(press(b'E'), Y);
        // R moves the puzzle stick without pressing a pad button.
        assert_eq!(press(b'R'), 0);
        assert!(any_bound_vk_held(&[ks(b'R')], 0, &b.right_drag_vks));
        assert!(any_bound_vk_held(&[], MB_X2, &b.right_drag_vks));
        assert_eq!(press(b'Q'), RIGHT_SHOULDER);
        assert_eq!(press(b'C'), RIGHT_STICK);
        // Tab is the loadout / holster (LB); CapsLock is focus (LS+RS).
        assert_eq!(press(0x09), LEFT_SHOULDER);
        assert_eq!(press(0x14), LEFT_STICK | RIGHT_STICK);
        // Tab can stay held while the mouse switches panels (LB + RB).
        assert_eq!(
            eval_buttons(&b, &[ks(0x09)], MB_MIDDLE, false, false, false, false),
            LEFT_SHOULDER | RIGHT_SHOULDER,
        );
        assert_eq!(eval_buttons(&b, &[], MB_MIDDLE, false, false, false, false), RIGHT_SHOULDER);
        // Keyboard B is an alternate for X.
        assert_eq!(press(b'B'), X);
        // In a vehicle: Space handbrake is A, G horn, Q D-pad Left, H headlights (X).
        assert_eq!(eval_buttons(&b, &[ks(0x20)], 0, true, false, false, false), A);
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, true, false, false, false), LEFT_STICK);
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, true, false, false, false), LEFT);
        assert_eq!(eval_buttons(&b, &[ks(b'H')], 0, true, false, false, false), X);
        // On foot G walks (no pad button) and H is only headlights in a vehicle.
        assert_eq!(press(b'G'), 0);
        assert_eq!(press(b'H'), 0);
    }

    #[test]
    fn walk_stick_keeps_direction_and_shortens() {
        let (x, y) = walk_stick(1.0, 1.0, 0.4);
        assert!((x.hypot(y) - 0.4).abs() < 1e-5);
        assert!((x - y).abs() < 1e-6);
        let (x, y) = walk_stick(0.0, -1.0, 0.4);
        assert!(x.abs() < 1e-6 && (y + 0.4).abs() < 1e-6);
        assert_eq!(walk_stick(0.0, 0.0, 0.4), (0.0, 0.0));
    }

    #[test]
    fn ads_sensitivity_scales_only_while_aiming_armed() {
        assert!((effective_look_sensitivity(0.8, 0.5, false) - 0.8).abs() < 1e-6);
        assert!((effective_look_sensitivity(0.8, 0.5, true) - 0.4).abs() < 1e-6);
    }

    #[cfg(windows)]
    #[test]
    fn on_the_map_the_wheel_mode_keeps_the_mouse_and_gives_the_map_the_wheel_alone() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;
        let buttons = [
            wm::WM_LBUTTONDOWN,
            wm::WM_LBUTTONUP,
            wm::WM_RBUTTONDOWN,
            wm::WM_RBUTTONUP,
            wm::WM_MBUTTONDOWN,
            wm::WM_MBUTTONUP,
            wm::WM_XBUTTONDOWN,
            wm::WM_XBUTTONUP,
        ];
        // `DARNER_MAP_MOUSE=wheel`: the wheel goes to the map and only there
        // (the play handling, which makes D-pad presses of it, never sees it).
        assert_eq!(map_route(true, wm::WM_MOUSEWHEEL), MapRoute { let_go: false, to_map: true });
        // Moves, raw input, the buttons and the focus stay on the captured
        // path, as in play. The mouse is never let go, so nothing is taken
        // back when the map closes.
        for m in [wm::WM_MOUSEMOVE, wm::WM_INPUT, wm::WM_KILLFOCUS, wm::WM_SETFOCUS, wm::WM_ACTIVATE]
            .into_iter()
            .chain(buttons)
        {
            assert_eq!(map_route(true, m), MapRoute { let_go: false, to_map: false }, "message {m:#x}");
        }
        // The full map mouse, as before: let go, and the map takes the moves,
        // the buttons (not an X button's up) and the wheel.
        for m in [wm::WM_MOUSEMOVE, wm::WM_MOUSEWHEEL].into_iter().chain(buttons) {
            let to_map = m != wm::WM_XBUTTONUP;
            assert_eq!(map_route(false, m), MapRoute { let_go: true, to_map }, "message {m:#x}");
        }
        assert_eq!(map_route(false, wm::WM_INPUT), MapRoute { let_go: true, to_map: false });
    }

    #[test]
    fn only_a_deliberate_mouse_movement_counts_as_using_the_mouse() {
        assert!(!deliberate_motion(0, 0));
        assert!(!deliberate_motion(1, -2));
        assert!(deliberate_motion(-4, 0));
        assert!(deliberate_motion(2, 2));
        assert!(deliberate_motion(i32::MIN, i32::MIN));
    }

    #[test]
    fn discard_motion_clears_armed_aiming_so_look_sensitivity_stays_at_the_base() {
        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ARMED_AIMING.store(true, Ordering::Relaxed);
        discard_motion();
        assert!(!ARMED_AIMING.load(Ordering::Relaxed));
    }


    #[test]
    fn unarmed_melee_replaces_only_the_left_click_and_keeps_legacy_x_plus_trigger() {
        let run = |mode, unarmed, mut mb| (melee_click(mode, unarmed, &mut mb), mb);
        assert_eq!(run(LmbMelee::B, true, MB_LEFT | MB_RIGHT), (B, MB_RIGHT));
        assert_eq!(run(LmbMelee::X, true, MB_LEFT), (X, 0));
        assert_eq!(run(LmbMelee::XAndTrigger, true, MB_LEFT), (X, MB_LEFT));
        assert_eq!(run(LmbMelee::Off, true, MB_LEFT), (0, MB_LEFT));
        assert_eq!(run(LmbMelee::B, false, MB_LEFT), (0, MB_LEFT));
        assert_eq!(run(LmbMelee::B, true, MB_RIGHT), (0, MB_RIGHT));

        let (button, mb) = run(LmbMelee::B, true, MB_LEFT);
        let flight = FlightBinds::default();
        assert_eq!(button, B);
        assert_eq!(trigger_for_seat(&[], mb, b'X', MB_LEFT, 0x01, false, &flight), 0.0);
        assert_eq!(trigger_for_seat(&[ks(b'X')], mb, b'X', MB_LEFT, 0x01, false, &flight), 1.0);
    }

    #[test]
    fn reset_text_leaves_walk_to_the_environment() {
        assert!(!parse_ini_text(&default_controls_ini_text(false)).contains_key("walk"));
    }

    #[test]
    fn modifier_vks_match_left_and_right_host_keys() {
        // Host reports VK_LSHIFT (0xA0), VK_RCONTROL (0xA3), VK_LMENU (0xA4)
        let keys = [ks(0xA0), ks(0xA3), ks(0xA4)];
        assert!(key_held(&keys, 0x10), "generic SHIFT must match VK_LSHIFT");
        assert!(key_held(&keys, 0xA0), "explicit LSHIFT must match VK_LSHIFT");
        assert!(!key_held(&keys, 0xA1), "explicit RSHIFT must not match VK_LSHIFT");
        assert!(key_held(&keys, 0x11), "generic CTRL must match VK_RCONTROL");
        assert!(key_held(&keys, 0x12), "generic ALT must match VK_LMENU");
    }

    fn default_bindings() -> Bindings {
        Bindings {
            printed: 0,
            buttons: vec![
                (0x1B, MENU),
                (b'V', VIEW),
                (0x10, A),
                (0x0D, A),
                (0x20, X),
                (b'R', B),
                (0x08, B),
                (b'F', Y),
                (b'E', RIGHT),
                (0x27, RIGHT),
                (0x09, LEFT_SHOULDER),
                (b'Q', RIGHT_SHOULDER),
                (0x11, LEFT_STICK),
                (b'C', RIGHT_STICK),
            ],
            focus_vks: vec![0x14],
            left_trigger_vk: b'Z',
            right_trigger_vk: b'X',
            darner: None,
            look: [vec![b'I'], vec![b'K'], vec![b'J'], vec![b'L']],
            move_up: vec![b'W'],
            move_down: vec![b'S'],
            move_left: vec![b'A'],
            move_right: vec![b'D'],
            handbrake_vk: 0x20,
            right_stick_mouse_vk: 0x12,
            walk_vks: Vec::new(),
            horn_vks: Vec::new(),
            nitrous_vks: Vec::new(),
            radio_vks: Vec::new(),
            headlights_vks: Vec::new(),
            screenshot_vks: Vec::new(),
            left_drag_vks: Vec::new(),
            right_drag_vks: Vec::new(),
            flight: FlightBinds::default(),
            strength: Default::default(),
            actions: vec![Vec::new(); actions::GAME_ACTIONS.len()],
            direct: vec![Vec::new(); direct::ROWS.len()],
        }
    }

    fn keys_of(
        bound: &[(darner_core::pad::PadControl, Vec<u8>)],
        control: darner_core::pad::PadControl,
    ) -> Vec<u8> {
        bound
            .iter()
            .find(|(c, _)| *c == control)
            .map(|(_, keys)| keys.clone())
            .unwrap_or_default()
    }

    #[test]
    fn prompts_get_the_keys_that_drive_each_control() {
        use darner_core::pad::PadControl as C;
        let bound = bound_keys_of(&default_bindings());
        // Issue #62: the prompts named the stand-in pad's keys (Y, X, C, F, ...)
        // while mouse & keyboard reads these.
        assert_eq!(keys_of(&bound, C::Y), vec![b'F']);
        assert_eq!(keys_of(&bound, C::X), vec![0x20]);
        assert_eq!(keys_of(&bound, C::A), vec![0x10, 0x0D]);
        assert_eq!(keys_of(&bound, C::Right), vec![b'E', 0x27]);
        assert_eq!(keys_of(&bound, C::LeftStick), vec![0x11]);
        assert_eq!(keys_of(&bound, C::RightStick), vec![b'C', 0x04]);
        assert_eq!(keys_of(&bound, C::LeftShoulder), vec![0x09, 0x05]);
        assert_eq!(keys_of(&bound, C::RightTrigger), vec![0x01, b'X']);
        assert_eq!(keys_of(&bound, C::LeftTrigger), vec![0x02, b'Z']);
        assert_eq!(keys_of(&bound, C::LeftStickUp), vec![b'W']);
        // The mouse is the right stick: no keys, so its prompts stay a stick.
        assert!(keys_of(&bound, C::RightStickUp).is_empty());
    }

    #[test]
    fn prompts_show_enter_and_backspace_for_a_and_b() {
        use darner_core::pad::PadControl as C;
        let bound = menu_keys_first(bound_keys_of(&default_bindings()));
        assert_eq!(keys_of(&bound, C::A), vec![0x0D, 0x10]);
        assert_eq!(keys_of(&bound, C::Y), vec![b'F'], "other controls keep their order");
        // The Darner layout's lists: the stand-in keys first, Confirm/Back after.
        let darner = menu_keys_first(vec![(C::A, vec![0x10, 0x0D]), (C::B, vec![b'R', 0x08]), (C::X, vec![0x20])]);
        assert_eq!(keys_of(&darner, C::A), vec![0x0D, 0x10]);
        assert_eq!(keys_of(&darner, C::B), vec![0x08, b'R']);
        // Driving reads Space as the handbrake (A) and Shift / Ctrl as gas and brake: X shows
        // its stand-in X, a key that works on foot and in a boat (DOCK).
        let driving = everywhere_keys_first(vec![(C::X, vec![0x20, b'X']), (C::LeftStick, vec![0x11])], 0x20);
        assert_eq!(keys_of(&driving, C::X), vec![b'X', 0x20]);
        assert_eq!(keys_of(&driving, C::LeftStick), vec![0x11], "only Ctrl: kept");
        // Back cleared: B keeps R.
        assert_eq!(keys_of(&menu_keys_first(vec![(C::B, vec![b'R'])]), C::B), vec![b'R']);
    }

    #[test]
    fn a_key_bound_twice_to_one_control_is_listed_once() {
        use darner_core::pad::PadControl as C;
        let mut cfg = default_bindings();
        cfg.buttons.push((b'F', Y));
        cfg.right_trigger_vk = 0x01;
        let bound = bound_keys_of(&cfg);
        assert_eq!(keys_of(&bound, C::Y), vec![b'F']);
        assert_eq!(keys_of(&bound, C::RightTrigger), vec![0x01, b'X'], "X in menus only");
    }

    #[test]
    fn a_trigger_on_a_mouse_button_alone_has_a_free_key_in_menus() {
        let mut cfg = default_bindings();
        assert_eq!(menu_trigger_key(&cfg, cfg.right_trigger_vk, b'X'), None, "its row has a key");
        cfg.right_trigger_vk = 0x01;
        assert_eq!(menu_trigger_key(&cfg, cfg.right_trigger_vk, b'X'), Some(b'X'));
        cfg.right_trigger_vk = 0;
        assert_eq!(menu_trigger_key(&cfg, cfg.right_trigger_vk, b'X'), Some(b'X'));
        cfg.horn_vks = vec![b'X'];
        assert_eq!(menu_trigger_key(&cfg, cfg.right_trigger_vk, b'X'), None, "another row has it");
    }

    #[test]
    fn parse_vk_supports_extended_keys() {
        assert_eq!(parse_vk("SHIFT"), Some(0x10));
        assert_eq!(parse_vk("LSHIFT"), Some(0xA0));
        assert_eq!(parse_vk("RCTRL"), Some(0xA3));
        assert_eq!(parse_vk("F5"), Some(0x74));
        assert_eq!(parse_vk("NUM0"), Some(0x60));
        assert_eq!(parse_vk("0x45"), Some(0x45));
    }

    #[test]
    fn vk_name_round_trips_with_parse_vk() {
        for vk in [
            b'W', b'E', b'0', b'9', 0x20, 0x10, 0x11, 0x12, 0x09, 0x0D, 0x1B, 0x08, 0x25, 0x26,
            0x27, 0x28, 0x14, 0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22, 0x70, 0x7B, 0x60, 0x69, 0x6A, 0x6B, 0x6D, 0x6E, 0x6F, 0xBD,
            0xBB, 0xBC, 0xBE, 0xBF, 0xBA, 0xDB, 0xDD, 0xDC, 0xC0, 0xDE,
        ] {
            let name = vk_name(vk);
            assert_eq!(parse_vk(&name), Some(vk), "round-trip failed for {vk:#x} ({name})");
        }
    }

    #[test]
    fn upsert_ini_key_preserves_comments_and_deduplicates_aliases() {
        let raw = "# User comment\n[Controls]\na = Shift\nsensitivity = 1.5\njump = Space\n";
        let updated = upsert_ini_key(raw, "sprint", &["a"], "Ctrl");
        assert!(updated.contains("# User comment"));
        assert!(updated.contains("[Controls]"));
        assert!(updated.contains("sprint = Ctrl"));
        assert!(!updated.contains("a = Shift"));
        assert!(updated.contains("sensitivity = 1.5"));
        let parsed = parse_ini_text(&updated);
        assert_eq!(parsed.get("sprint").map(String::as_str), Some("Ctrl"));
        assert!(!parsed.contains_key("a"));
    }

    #[test]
    fn unbound_value_clears_control_binding() {
        let map = parse_ini_text("jump = none\nsprint = unbound\nshoot_key = none\n");
        let b = build_bindings(&map);
        assert!(!b.buttons.iter().any(|&(_, bit)| bit == X));
        assert!(!b.buttons.iter().any(|&(vk, bit)| bit == A && vk == 0x10));
        assert_eq!(b.right_trigger_vk, 0);
    }

    #[test]
    fn focus_presses_ls_and_rs_and_mouse4_override_suppresses_default_lb() {
        // Default: CapsLock presses LS + RS, while Mouse4 keeps default LB.
        let def = build_bindings(&HashMap::new());
        assert_eq!(eval_buttons(&def, &[ks(0x14)], 0, false, false, false, false), LEFT_STICK | RIGHT_STICK);
        assert_eq!(eval_buttons(&def, &[], MB_X1, false, false, false, false), LEFT_SHOULDER);

        // Rebound to Mouse4: Mouse4 presses LS + RS only (does not also trigger LB).
        let map = parse_ini_text("focus = Mouse4\n");
        let b = build_bindings(&map);
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, false, false), LEFT_STICK | RIGHT_STICK);
        assert_eq!(eval_buttons(&b, &[], MB_X2, false, false, false, false), RIGHT_SHOULDER);
        assert_eq!(parse_vk("Mouse4"), Some(0x05));
        assert_eq!(parse_vk("Mouse5"), Some(0x06));
        assert_eq!(vk_name(0x05), "Mouse4");
        assert_eq!(vk_name(0x06), "Mouse5");
    }

    #[test]
    fn example_controls_ini_leaves_the_variables_their_options() {
        // A line in controls.ini wins over its variable (`store`), and the
        // Keyboard + Mouse launchers set DARNER_KEYBOARD_DRIVING=1 and
        // DARNER_VEHICLE_AUTO_CENTER=0: a copy of the example must not undo them.
        let example = parse_ini_text(include_str!("../../../../../docs/controls.example.ini"));
        for key in ["sensitivity", "mouse_sensitivity", "invert_y", "wheel_invert", "vehicle_auto_center", "keyboard_driving"] {
            assert_eq!(example.get(key), None, "{key}");
        }
    }

    #[test]
    fn melee_alias_and_mouse_button_trigger_binds() {
        assert_eq!(parse_vk("Mouse1"), Some(0x01));
        assert_eq!(parse_vk("LMB"), Some(0x01));
        assert_eq!(parse_vk("Mouse2"), Some(0x02));
        assert_eq!(vk_name(0x01), "Mouse1");
        assert_eq!(vk_name(0x02), "Mouse2");
        // `melee = Mouse4`: Mouse4 presses X (melee), not the LB fallback.
        let map = parse_ini_text("melee = Mouse4\n");
        let b = build_bindings(&map);
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, false, false), X);
        // `rt = Mouse4`: Mouse4 is claimed by the trigger, no LB fallback.
        let map = parse_ini_text("rt = Mouse4\n");
        let b = build_bindings(&map);
        assert_eq!(b.right_trigger_vk, 0x05);
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, false, false), 0);
    }

    #[test]
    fn melee_adds_a_key_for_x_beside_jump() {
        let mouse4 = |b: &Bindings| eval_buttons(b, &[], MB_X1, false, false, false, false);
        let space = |b: &Bindings| eval_buttons(b, &[ks(0x20)], 0, false, false, false, false);
        // An explicit X binding and a separate melee binding both emit X.
        let b = build_bindings(&parse_ini_text("jump = SPACE\nmelee = Mouse4\n"));
        assert_eq!(mouse4(&b), X, "Mouse4 presses X, not LB");
        assert_eq!(space(&b), X, "Space still jumps");
        // Melee alone keeps jump's default key.
        let b = build_bindings(&parse_ini_text("melee = Mouse4\n"));
        assert_eq!(space(&b), X, "Space still jumps");
        // Each is cleared on its own.
        let b = build_bindings(&parse_ini_text("jump = none\nmelee = Mouse4\n"));
        assert_eq!(mouse4(&b), X);
        assert_eq!(space(&b), 0);
        let b = build_bindings(&parse_ini_text("jump = SPACE\nmelee = none\n"));
        assert_eq!(space(&b), X);
    }

    #[test]
    fn driving_space_maps_to_a_handbrake_without_on_foot_binding() {
        let cfg = default_bindings();
        let buttons = eval_buttons(&cfg, &[ks(0x20)], 0, true, false, false, false);
        assert_ne!(buttons & A, 0, "Space should press A handbrake while driving");
        assert_eq!(buttons & X, 0, "Space must not also trigger on-foot X binding");
    }

    #[test]
    fn driving_rmb_does_not_strobe_lb_while_lmb_fires_rb() {
        let cfg = default_bindings();
        let (mut buttons, mut lt, mut rt, mut ly) = (0u32, 1.0, 0.0, 0.0);
        apply_driving_overrides(&cfg, &[], MB_RIGHT, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
        assert_eq!(buttons & LEFT_SHOULDER, 0, "RMB must not press LB while driving");
        assert_eq!(lt, 0.0, "RMB must not apply brake trigger in keyboard driving");

        apply_driving_overrides(&cfg, &[], MB_LEFT, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
        assert_ne!(buttons & RIGHT_SHOULDER, 0, "LMB should press RB while driving");

        let mut wheel_buttons = 0u32;
        apply_driving_overrides(&cfg, &[], MB_LEFT, true, false, &mut wheel_buttons, &mut lt, &mut rt, &mut ly);
        assert_eq!(
            wheel_buttons & RIGHT_SHOULDER,
            0,
            "LMB must not press RB while the radial wheel is open"
        );

        // In Cinematic Camera, RMB / LMB stay LT / RT for Auto Drive speed controls.
        let (mut cin_buttons, mut cin_lt, mut cin_rt, mut cin_ly) = (0u32, 1.0, 1.0, 0.0);
        apply_driving_overrides(&cfg, &[], MB_LEFT | MB_RIGHT, false, true, &mut cin_buttons, &mut cin_lt, &mut cin_rt, &mut cin_ly);
        assert_eq!((cin_buttons, cin_lt, cin_rt), (0, 1.0, 1.0));
    }

    #[test]
    fn driving_preserves_gas_brake_and_motorcycle_lean() {
        let cfg = default_bindings();
        let keys = [ks(b'W'), ks(0xA0)];
        let mut buttons = eval_buttons(&cfg, &keys, 0, true, false, false, false);
        let (mut lt, mut rt, mut ly) = (0.0, 0.0, 0.0);
        apply_driving_overrides(&cfg, &keys, 0, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
        assert_eq!((lt, rt, ly), (0.0, 1.0, 1.0));
        assert_eq!(buttons & A, 0, "Shift lean should suppress on-foot A binding");
    }

    #[test]
    fn driving_handbrake_sends_a_normally_and_yields_to_x_in_cinematic_mode() {
        let mut cfg = default_bindings();
        cfg.buttons.push((b'G', X));
        let space = [ks(0x20)];
        // On foot: Space remains X.
        assert_eq!(eval_buttons(&cfg, &space, 0, false, false, false, false), X);
        // Normal driving: Space becomes A (Handbrake) and suppresses X.
        assert_eq!(eval_buttons(&cfg, &space, 0, true, false, false, false), A);
        // Normal driving with secondary X key held simultaneously: keeps both A and X.
        let space_and_g = [ks(0x20), ks(b'G')];
        assert_eq!(eval_buttons(&cfg, &space_and_g, 0, true, false, false, false), A | X);
        // Cinematic camera in vehicle: Space yields back to X (Enable Auto Drive).
        assert_eq!(eval_buttons(&cfg, &space, 0, true, true, false, false), X);
        // Mouse4 bound to handbrake: stays LB on foot, pulls pure handbrake (A) while driving.
        let mut mb_cfg = default_bindings();
        mb_cfg.handbrake_vk = 0x05;
        assert_eq!(eval_buttons(&mb_cfg, &[], MB_X1, false, false, false, false), LEFT_SHOULDER);
        assert_eq!(eval_buttons(&mb_cfg, &[], MB_X1, true, false, false, false), A);
    }

    #[test]
    fn auto_center_mode_parses_all_aliases_and_normalizes_right_stick() {
        assert_eq!(AutoCenterMode::parse("auto"), Some(AutoCenterMode::Auto));
        assert_eq!(AutoCenterMode::parse("pc"), Some(AutoCenterMode::Auto));
        assert_eq!(AutoCenterMode::parse("0"), Some(AutoCenterMode::Off));
        assert_eq!(AutoCenterMode::parse("off"), Some(AutoCenterMode::Off));
        assert_eq!(AutoCenterMode::parse("1"), Some(AutoCenterMode::On));
        assert_eq!(AutoCenterMode::parse("true"), Some(AutoCenterMode::On));
        assert_eq!(AutoCenterMode::parse("invalid"), None);

        assert_eq!(normalize_unit_circle(1.0, 0.0), (1.0, 0.0));
        let (dx, dy) = normalize_unit_circle(1.0, 1.0);
        assert!((dx.hypot(dy) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn modern_default_binds_no_flight_or_drag_keys() {
        let b = build_bindings(&HashMap::new());
        assert!(!b.flight.any());
        assert!(b.left_drag_vks.is_empty() && b.right_drag_vks.is_empty());
        // An explicitly selected Modern PC profile can omit its bindings.
        assert_eq!(infer_profile(&parse_ini_text("profile = modern\n")), Profile::Modern);
        let mut modern = HashMap::new();
        modern.insert("profile".to_owned(), "modern".to_owned());
        assert_eq!(with_preset_additions(&modern, Profile::Modern), modern);
    }

    #[test]
    fn classic_preset_flies_with_letter_keys_and_the_numpad() {
        let b = build_bindings(&preset_entries(Profile::Classic));
        let f = &b.flight;
        assert_eq!(f.throttle_up, vec![b'W', 0x6B]);
        assert_eq!(f.throttle_down, vec![b'S', 0x6D]);
        assert_eq!(f.yaw_left, vec![b'A', 0x67]);
        assert_eq!(f.yaw_right, vec![b'D', 0x69]);
        assert_eq!(f.pitch_down, vec![0x68, b'I']);
        assert_eq!(f.pitch_up, vec![0x65, b'K']);
        assert_eq!(f.roll_left, vec![0x64, b'J']);
        assert_eq!(f.roll_right, vec![0x66, b'L']);
        assert_eq!(f.fire, vec![0x20, 0x60]);
        assert_eq!(f.gear, vec![b'G']);
        // No key does two flight actions.
        let all: Vec<u8> = f.all().collect();
        let mut unique = all.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(all.len(), unique.len(), "a key is bound to two flight actions: {all:?}");
        assert_eq!(b.left_drag_vks, vec![0x05]);
        assert_eq!(b.right_drag_vks, vec![b'R', 0x06]);
        for k in PRESET_ADDITIONS {
            assert!(CLASSIC_PRESET.iter().any(|&(n, _)| n == *k), "{k} is not in the preset");
            assert!(CONTROLS.iter().any(|m| m.key == *k && m.default_text == "none"), "{k}: unbound by default");
        }
    }

    #[test]
    fn a_classic_file_from_before_the_flight_keys_stays_classic_and_takes_them() {
        // The user's file: profile = classic with the layout as it shipped.
        let mut old = preset_entries(Profile::Classic);
        for k in PRESET_ADDITIONS {
            old.remove(*k);
        }
        old.insert("profile".to_owned(), "classic".to_owned());
        assert_eq!(infer_profile(&old), Profile::Classic);
        let filled = with_preset_additions(&old, Profile::Classic);
        assert_eq!(filled.get("flight_pitch_down").map(String::as_str), Some("NUM8, I"));
        assert_eq!(filled.get("left_stick_drag").map(String::as_str), Some("MOUSE4"));
        // Without the profile line, the old exact layout is Classic PC too.
        old.remove("profile");
        assert_eq!(infer_profile(&old), Profile::Classic);
        // An edited old binding is still Custom; additions are not forced on Custom.
        old.insert("jump".to_owned(), "J".to_owned());
        assert_eq!(infer_profile(&old), Profile::Custom);
        assert!(!build_bindings(&with_preset_additions(&old, Profile::Custom)).flight.any());
        // A flight key the user cleared is respected (not refilled): Custom.
        let mut cleared = preset_entries(Profile::Classic);
        cleared.insert("profile".to_owned(), "classic".to_owned());
        cleared.insert("flight_pitch_down".to_owned(), "none".to_owned());
        assert_eq!(infer_profile(&cleared), Profile::Custom);
    }

    #[test]
    fn stock_classic_flight_bindings_upgrade_and_custom_bindings_stay() {
        let mut stock = preset_entries(Profile::Classic);
        for &(key, value) in PREVIOUS_CLASSIC_FLIGHT {
            stock.insert(key.into(), value.into());
        }
        stock.insert("profile".into(), "classic".into());

        let load = |entries: &mut HashMap<String, String>| {
            let mut text = entries.iter().map(|(key, value)| format!("{key} = {value}\n")).collect();
            load_profile(&mut text, entries)
        };
        let mut custom = stock.clone();
        custom.insert("flight_pitch_up".into(), "T".into());
        assert_eq!(load(&mut custom), Profile::Custom);
        assert_eq!(build_bindings(&custom).flight.pitch_up, vec![b'T']);

        let mut compact = stock.clone();
        compact.remove("flight_pitch_up");
        compact.insert("flightpitchup".into(), "T".into());
        assert_eq!(load(&mut compact), Profile::Custom);
        assert_eq!(build_bindings(&compact).flight.pitch_up, vec![b'T']);

        let mut older = stock.clone();
        older.insert("right_stick_drag".into(), "MOUSE5".into());
        assert_eq!(load(&mut older), Profile::Classic);
        assert_eq!(build_bindings(&older), build_bindings(&preset_entries(Profile::Classic)));

        assert_eq!(load(&mut stock), Profile::Classic);
        assert_eq!(build_bindings(&stock), build_bindings(&preset_entries(Profile::Classic)));
    }

    #[test]
    fn switching_to_modern_removes_flight_and_drag_keys() {
        let mut text = "sensitivity = 2.0\nflight_pitch_down = NUM8\nleft_stick_drag = MOUSE4\nprofile = classic\n".to_owned();
        let mut entries = parse_ini_text(&text);
        apply_profile_to(&mut text, &mut entries, Profile::Modern);
        let parsed = parse_ini_text(&text);
        assert!(!parsed.contains_key("flight_pitch_down"));
        assert!(!parsed.contains_key("left_stick_drag"));
        assert_eq!(parsed.get("sensitivity").map(String::as_str), Some("2.0"));
        apply_profile_to(&mut text, &mut entries, Profile::Classic);
        let parsed = parse_ini_text(&text);
        assert_eq!(parsed.get("flight_roll_right").map(String::as_str), Some("NUM6, L"));
        assert_eq!(infer_profile(&parsed), Profile::Classic);
    }

    fn fly(b: &Bindings, keys: &[KeyState], mb: u32) -> (u32, f32, f32, f32, f32) {
        let mut buttons = eval_flight_buttons(b, keys, mb, true);
        let (mut lt, mut rt) = (0.0, 0.0);
        let mut lx = 0.0;
        let mut ly = 0.0;
        apply_flight_overrides(b, keys, mb, &mut buttons, &mut lt, &mut rt, &mut lx, &mut ly);
        (buttons, lt, rt, lx, ly)
    }

    /// F1 shows the pilot seat's keys on Darner's layout too (a player's Num4 roll did nothing
    /// there and F1 had no Aircraft rows to bind it, 2026-12-17).
    #[test]
    fn darner_layout_offers_the_pilot_seat_keys() {
        for m in CONTROLS.iter().filter(|m| m.key.starts_with("flight_")) {
            assert!(supports_binding(Profile::Darner, m.key), "{}", m.key);
        }
    }

    #[test]
    fn pilot_seat_keys_map_to_console_pad_flight_controls() {
        let b = build_bindings(&preset_entries(Profile::Classic));
        // Pitch and roll stay independent of throttle.
        for vk in [0x68, b'I'] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (0, 0.0, 0.0, 0.0, 1.0));
        }
        for vk in [0x65, b'K'] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (0, 0.0, 0.0, 0.0, -1.0));
        }
        for vk in [0x64, b'J'] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (0, 0.0, 0.0, -1.0, 0.0));
        }
        for vk in [0x66, b'L'] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (0, 0.0, 0.0, 1.0, 0.0));
        }
        // Yaw sends the game's rudder buttons with the left stick centered.
        for vk in [b'A', 0x67] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (X, 0.0, 0.0, 0.0, 0.0));
        }
        for vk in [b'D', 0x69] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (B, 0.0, 0.0, 0.0, 0.0));
        }
        for vk in [b'W', 0x6B] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (0, 0.0, 1.0, 0.0, 0.0));
        }
        for vk in [b'S', 0x6D] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (0, 1.0, 0.0, 0.0, 0.0));
        }
        // Takeoff: keep W held and pull up with either pitch key, no mouse buttons.
        for vk in [0x65, b'K'] {
            let held = [ks(b'W'), ks(vk)];
            assert_eq!(fly(&b, &held, 0), (0, 0.0, 1.0, 0.0, -1.0));
            assert_eq!(bound_look(&b, &held, 0, true), (0.0, 0.0));
        }
        // Helicopter: climb and pitch forward together, without mouse input.
        assert_eq!(fly(&b, &[ks(b'W'), ks(b'I')], 0), (0, 0.0, 1.0, 0.0, 1.0));
        assert_eq!(fly(&b, &[ks(b'S'), ks(b'I')], 0), (0, 1.0, 0.0, 0.0, 1.0));
        // Space / Num0 fire (RB), it does not jump / handbrake (A).
        for vk in [0x20, 0x60] {
            assert_eq!(fly(&b, &[ks(vk)], 0).0, RIGHT_SHOULDER);
        }
        // G landing gear (L3), not walk.
        assert_eq!(fly(&b, &[ks(b'G')], 0).0, LEFT_STICK);
        // LMB / RMB keep RT / LT (the triggers mnk_pad sets are not cleared).
        let (mut buttons, mut lt, mut rt, mut lx, mut ly) = (0, 1.0, 1.0, 0.0, 0.0);
        apply_flight_overrides(&b, &[], MB_LEFT | MB_RIGHT, &mut buttons, &mut lt, &mut rt, &mut lx, &mut ly);
        assert_eq!((lt, rt), (1.0, 1.0));
        // Diagonals: nose up + roll right together.
        let (_, _, _, lx, ly) = fly(&b, &[ks(0x65), ks(0x66)], 0);
        assert_eq!((lx, ly), (1.0, -1.0));
        // The key and its numpad twin together do not double the stick.
        assert_eq!(fly(&b, &[ks(b'I'), ks(0x68)], 0).4, 1.0);
    }

    #[test]
    fn flight_keys_win_over_their_on_foot_button_and_free_move_keys_still_steer() {
        // Custom: Num8 also bound to D-pad Up, W left as a move key only.
        let b = build_bindings(&parse_ini_text(
            "dpad_up = NUM8\nflight_pitch_down = NUM8\nflight_yaw_left = Q\n",
        ));
        let (buttons, _, rt, _, ly) = fly(&b, &[ks(0x68)], 0);
        assert_eq!(buttons & UP, 0, "Num8 flies, it does not press D-pad Up");
        assert_eq!(ly, 1.0);
        assert_eq!(rt, 0.0);
        // Q is yaw (X), not cover (RB); W still pushes the left stick.
        assert_eq!(fly(&b, &[ks(b'Q')], 0).0, X);
        assert_eq!(fly(&b, &[ks(b'W')], 0).4, 1.0);
        // Off the pilot seat nothing changes: Num8 is D-pad Up, Q is cover.
        assert_eq!(eval_buttons(&b, &[ks(0x68)], 0, false, false, false, false), UP);
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, false, false, false, false), RIGHT_SHOULDER);
    }

    #[test]
    fn flight_keys_accept_the_compact_spelling_of_upstream_pr_794() {
        let b = build_bindings(&parse_ini_text("FlightPitchDown = Num8\nflightyawleft = Q\nFlightFire = Mouse4, Space\nflightgear = G\n"));
        assert_eq!(b.flight.pitch_down, vec![0x68]);
        assert_eq!(b.flight.yaw_left, vec![b'Q']);
        assert_eq!(parse_vk("NumAdd"), Some(0x6B));
        assert_eq!(vk_name(0x6D), "NumSubtract");
        assert_eq!(b.flight.fire, vec![0x05, 0x20]);
        assert_eq!(b.flight.gear, vec![b'G']);
        // Flying with a fire key: Space does not also jump, and Mouse4 is not LB.
        assert_eq!(fly(&b, &[ks(0x20)], 0).0, RIGHT_SHOULDER);
        assert_eq!(fly(&b, &[], MB_X1).0, RIGHT_SHOULDER);
    }

    #[test]
    fn puzzle_drag_holds_its_place_and_turns_round_the_rim() {
        let range = 400.0;
        // 200 counts right: half a stick, held while the mouse rests.
        let p = drag_step((0.0, 0.0), 200.0, 0.0, range, false);
        assert!((p.0 - 0.5).abs() < 1e-6 && p.1 == 0.0);
        assert_eq!(drag_step(p, 0.0, 0.0, range, false), p);
        // Mouse up (negative counts) is stick up; invert_y flips it.
        assert!(drag_step((0.0, 0.0), 0.0, -400.0, range, false).1 > 0.99);
        assert!(drag_step((0.0, 0.0), 0.0, -400.0, range, true).1 < -0.99);
        // Pushed past the rim it stays on the unit circle and turns with the mouse.
        let rim = drag_step((0.0, 0.0), 4000.0, 0.0, range, false);
        assert!((rim.0 - 1.0).abs() < 1e-6);
        let turned = drag_step(rim, 0.0, -400.0, range, false);
        assert!((turned.0.hypot(turned.1) - 1.0).abs() < 1e-5);
        assert!(turned.1 > 0.5, "moving up at the right rim turns it upward");
        // Output: tiny drags rest, others clear the dead zone keeping the angle.
        assert_eq!(drag_output((0.01, 0.0)), (0.0, 0.0));
        let o = drag_output((0.1, 0.1));
        assert!((o.0 - o.1).abs() < 1e-6 && o.0.hypot(o.1) > DRAG_DEAD_ZONE);
        let full = drag_output((1.0, 0.0));
        assert!((full.0 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn puzzle_drag_recenters_on_release_and_starts_from_the_center() {
        let mut slot = None;
        assert!(advance_drag(&mut slot, true, 400.0, 0.0, 400.0, false).is_some());
        let held = advance_drag(&mut slot, true, 0.0, 0.0, 400.0, false).unwrap();
        assert!((held.0 - 1.0).abs() < 1e-5 && held.1 == 0.0, "held where the mouse left it");
        assert_eq!(advance_drag(&mut slot, false, 50.0, 0.0, 400.0, false), None);
        assert_eq!(slot, None);
        let again = advance_drag(&mut slot, true, 0.0, 0.0, 400.0, false);
        assert_eq!(again, Some((0.0, 0.0)), "a new hold starts centered");
    }

    #[test]
    fn side_buttons_bound_to_a_drag_do_not_press_lb_rb_or_show_in_prompts() {
        let b = build_bindings(&preset_entries(Profile::Classic));
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, true, false), 0);
        assert_eq!(eval_buttons(&b, &[], MB_X2, false, false, true, false), 0);
        use darner_core::pad::PadControl as C;
        let bound = bound_keys_of(&b);
        assert!(!keys_of(&bound, C::LeftShoulder).contains(&0x05));
        assert!(!keys_of(&bound, C::RightShoulder).contains(&0x06));
        // Modern PC default: the side buttons are still LB / RB.
        let d = default_bindings();
        assert_eq!(eval_buttons(&d, &[], MB_X1, false, false, true, false), LEFT_SHOULDER);
        assert_eq!(eval_buttons(&d, &[], MB_X2, false, false, true, false), RIGHT_SHOULDER);
    }

    #[test]
    fn raw_input_retarget_and_capture_ownership_policies() {
        // Null HWND never triggers registration; initial non-null HWND does.
        assert!(!needs_raw_input_registration(0, 0, false));
        assert!(!needs_raw_input_registration(0, 0, true));
        assert!(!needs_raw_input_registration(0x1000, 0, true));
        assert!(needs_raw_input_registration(0, 0x1000, false));
        assert!(needs_raw_input_registration(0, 0x1000, true));

        // Same HWND never re-registers even with `force_retarget = true`.
        assert!(!needs_raw_input_registration(0x1000, 0x1000, false));
        assert!(!needs_raw_input_registration(0x1000, 0x1000, true));

        // Distinct HWND only retargets when `force_retarget = true`.
        assert!(!needs_raw_input_registration(0x1000, 0x2000, false));
        assert!(needs_raw_input_registration(0x1000, 0x2000, true));

        // Active capture ownership requires `captured == true`, non-null HWND, and exact match.
        assert!(!active_capture_matches(false, 0, 0));
        assert!(!active_capture_matches(false, 0x2000, 0x2000));
        assert!(!active_capture_matches(true, 0, 0));
        assert!(!active_capture_matches(true, 0, 0x1000));
        assert!(!active_capture_matches(true, 0x2000, 0));
        assert!(active_capture_matches(true, 0x2000, 0x2000));
        assert!(!active_capture_matches(true, 0x2000, 0x1000));

        // Window focus ownership rejects null HWNDs and falls back to RAW_INPUT_HWND when released for F10/map.
        assert!(!owns_window_focus(0, 0, 0));
        assert!(!owns_window_focus(0x2000, 0x2000, 0));
        assert!(owns_window_focus(0x2000, 0x1000, 0x2000));
        assert!(!owns_window_focus(0x2000, 0x1000, 0x1000));
        assert!(owns_window_focus(0, 0, 0x1000));
        assert!(owns_window_focus(0, 0x2000, 0x2000));
        assert!(!owns_window_focus(0, 0x2000, 0x1000));
    }

    #[cfg(windows)]
    struct MockOsGuard;

    #[cfg(windows)]
    impl MockOsGuard {
        fn install() -> Self {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(MockOsState {
                register_result: true,
                register_hook: None,
                raw_mouse_delta: None,
                ops: Vec::new(),
                thread_cursor_counts: HashMap::new(),
            });
            Self
        }

        fn set_register_result(ok: bool) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mock) = guard.as_mut() {
                mock.register_result = ok;
            }
        }

        fn set_register_hook(hook: Option<RegisterHook>) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mock) = guard.as_mut() {
                mock.register_hook = hook;
            }
        }

        fn set_raw_mouse_delta(delta: Option<(i32, i32)>) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mock) = guard.as_mut() {
                mock.raw_mouse_delta = delta;
            }
        }

        fn take_ops() -> Vec<MockOsOp> {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .as_mut()
                .map(|mock| std::mem::take(&mut mock.ops))
                .unwrap_or_default()
        }

        fn thread_cursor_counts(tid: std::thread::ThreadId) -> (usize, usize) {
            let guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .as_ref()
                .and_then(|mock| mock.thread_cursor_counts.get(&tid).copied())
                .unwrap_or((0, 0))
        }
    }

    #[cfg(windows)]
    impl Drop for MockOsGuard {
        fn drop(&mut self) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            *guard = None;
        }
    }

    #[cfg(windows)]
    struct CaptureStateReset {
        prev_presenter_handler: Option<darner_gpu::WindowMessageHandler>,
        install_presenter: bool,
        captured: bool,
        raw_input_hwnd: usize,
        capture_hwnd: usize,
        thread_hidden_by_hwnd: usize,
        mnk_live_enabled: bool,
        darner_layout: bool,
        darner_wants_capture: bool,
        rebind_capturing: bool,
        map_released: bool,
        menu_open: bool,
        menu_capture: u8,
        mouse_buttons: u32,
        right_stick_mouse_active: bool,
        raw_dx: i32,
        raw_dy: i32,
        wheel_accum: i32,
    }

    #[cfg(windows)]
    impl CaptureStateReset {
        fn save_and_reset(install_presenter: bool) -> Self {
            let _ = mnk_enabled();
            let prev_presenter_handler = if install_presenter {
                darner_gpu::on_presenter_message(Some(handle_window_message))
            } else {
                None
            };
            let saved = Self {
                prev_presenter_handler,
                install_presenter,
                captured: CAPTURED.load(Ordering::Relaxed),
                raw_input_hwnd: raw_input_hwnd(),
                capture_hwnd: CAPTURE_HWND.load(Ordering::Relaxed),
                thread_hidden_by_hwnd: thread_hidden_by_hwnd(),
                mnk_live_enabled: MNK_LIVE_ENABLED.load(Ordering::Relaxed),
                darner_layout: DARNER_LAYOUT.swap(false, Ordering::Relaxed),
                darner_wants_capture: DARNER_WANTS_CAPTURE.swap(true, Ordering::Relaxed),
                rebind_capturing: REBIND_CAPTURING.load(Ordering::Relaxed),
                map_released: MAP_RELEASED.load(Ordering::Relaxed),
                menu_open: crate::settings::is_open(),
                menu_capture: MENU_CAPTURE.load(Ordering::Relaxed),
                mouse_buttons: MOUSE_BUTTONS.load(Ordering::Relaxed),
                right_stick_mouse_active: RIGHT_STICK_MOUSE_ACTIVE.load(Ordering::Relaxed),
                raw_dx: RAW_DX.load(Ordering::Relaxed),
                raw_dy: RAW_DY.load(Ordering::Relaxed),
                wheel_accum: WHEEL_ACCUM.load(Ordering::Relaxed),
            };
            MNK_LIVE_ENABLED.store(true, Ordering::Relaxed);
            REBIND_CAPTURING.store(false, Ordering::Relaxed);
            MAP_RELEASED.store(false, Ordering::Relaxed);
            crate::settings::set_menu_open_for_test(false);
            MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
            CAPTURED.store(false, Ordering::Relaxed);
            *RAW_INPUT_HWND.lock().unwrap_or_else(|e| e.into_inner()) = 0;
            CAPTURE_HWND.store(0, Ordering::Relaxed);
            set_thread_hidden_by_hwnd_for_test(0);
            MOUSE_BUTTONS.store(0, Ordering::Relaxed);
            RIGHT_STICK_MOUSE_ACTIVE.store(false, Ordering::Relaxed);
            RAW_DX.store(0, Ordering::Relaxed);
            RAW_DY.store(0, Ordering::Relaxed);
            WHEEL_ACCUM.store(0, Ordering::Relaxed);
            saved
        }
    }

    #[cfg(windows)]
    impl Drop for CaptureStateReset {
        fn drop(&mut self) {
            if self.install_presenter {
                let _ = darner_gpu::on_presenter_message(self.prev_presenter_handler);
            }
            CAPTURED.store(self.captured, Ordering::Relaxed);
            *RAW_INPUT_HWND.lock().unwrap_or_else(|e| e.into_inner()) = self.raw_input_hwnd;
            CAPTURE_HWND.store(self.capture_hwnd, Ordering::Relaxed);
            set_thread_hidden_by_hwnd_for_test(self.thread_hidden_by_hwnd);
            MNK_LIVE_ENABLED.store(self.mnk_live_enabled, Ordering::Relaxed);
            DARNER_LAYOUT.store(self.darner_layout, Ordering::Relaxed);
            DARNER_WANTS_CAPTURE.store(self.darner_wants_capture, Ordering::Relaxed);
            REBIND_CAPTURING.store(self.rebind_capturing, Ordering::Relaxed);
            MAP_RELEASED.store(self.map_released, Ordering::Relaxed);
            crate::settings::set_menu_open_for_test(self.menu_open);
            MENU_CAPTURE.store(self.menu_capture, Ordering::Relaxed);
            MOUSE_BUTTONS.store(self.mouse_buttons, Ordering::Relaxed);
            RIGHT_STICK_MOUSE_ACTIVE.store(self.right_stick_mouse_active, Ordering::Relaxed);
            RAW_DX.store(self.raw_dx, Ordering::Relaxed);
            RAW_DY.store(self.raw_dy, Ordering::Relaxed);
            WHEEL_ACCUM.store(self.wheel_accum, Ordering::Relaxed);
        }
    }

    #[test]
    fn controls_candidates_add_the_data_folder_last_and_each_place_once() {
        let bin = PathBuf::from("/darner/bin/controls.ini");
        let got = controls_candidates(
            vec![
                PathBuf::from("/darner/controls.ini"),
                bin.clone(),
                bin.clone(),
            ],
            std::path::Path::new("/data/7952987A/settings.ini"),
        );
        assert_eq!(
            got,
            vec![
                PathBuf::from("/darner/controls.ini"),
                bin,
                PathBuf::from("/data/7952987A/controls.ini"),
            ]
        );
    }

    #[test]
    fn controls_candidates_take_a_folder_once_whatever_its_case_or_slashes() {
        let got = controls_candidates(
            vec![
                PathBuf::from(r"C:\Games\Darner\controls.ini"),
                PathBuf::from(r"c:\games\darner\CONTROLS.INI"),
                PathBuf::from("c:/Games/Darner/controls.ini"),
            ],
            std::path::Path::new(r"C:\GAMES\DARNER\settings.ini"),
        );
        // The first spelling met is the one kept.
        assert_eq!(got, vec![PathBuf::from(r"C:\Games\Darner\controls.ini")]);
    }

    #[test]
    fn first_controls_takes_the_first_readable_file_even_when_empty() {
        let root = std::env::temp_dir().join(format!("darner-controls-first-{}", std::process::id()));
        let (high, data) = (root.join("darner"), root.join("data").join("7952987A"));
        std::fs::create_dir_all(&high).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let missing = root.join("bin").join("controls.ini");
        std::fs::write(data.join("controls.ini"), "sensitivity=2.5\n").unwrap();

        // Only the title's data folder has one: it is loaded, its keys read.
        let order = [
            missing.clone(),
            high.join("controls.ini"),
            data.join("controls.ini"),
        ];
        let (found, tried) = first_controls(&order);
        let (path, text) = found.unwrap();
        assert_eq!(path, data.join("controls.ini"));
        assert_eq!(
            parse_ini_text(&text).get("sensitivity").map(String::as_str),
            Some("2.5")
        );
        assert_eq!(tried.len(), 3);

        // An empty file earlier in the order wins: loaded (no warning), no keys.
        std::fs::write(high.join("controls.ini"), "").unwrap();
        let (found, tried) = first_controls(&order);
        let (path, text) = found.unwrap();
        assert_eq!(path, high.join("controls.ini"));
        assert!(parse_ini_text(&text).is_empty());
        assert_eq!(tried.len(), 2);

        // None anywhere: nothing loaded, every place tried.
        let none = [missing.clone(), root.join("nowhere").join("controls.ini")];
        assert_eq!(
            first_controls(&none),
            (None, none.iter().map(|p| p.display().to_string()).collect())
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn controls_candidates_skip_a_settings_file_with_no_folder() {
        let got = controls_candidates(
            vec![PathBuf::from("controls.ini")],
            std::path::Path::new("settings.ini"),
        );
        assert_eq!(got, vec![PathBuf::from("controls.ini")]);
    }

    #[cfg(windows)]
    #[test]
    fn darner_focus_capture_leaves_the_first_click_and_manual_release_alone() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);
        DARNER_LAYOUT.store(true, Ordering::Relaxed);
        let hwnd = 0x1001 as windows_sys::Win32::Foundation::HWND;

        handle_window_message(hwnd, wm::WM_ACTIVATE, wm::WA_CLICKACTIVE as usize, 0);
        assert!(!mouse_captured());
        assert!(handle_window_message(hwnd, wm::WM_LBUTTONDOWN, 1, 0));
        assert_eq!(MOUSE_BUTTONS.load(Ordering::Relaxed), 0);
        assert!(handle_window_message(hwnd, wm::WM_KEYDOWN, 0x78, 0));
        handle_window_message(hwnd, wm::WM_ACTIVATE, wm::WA_ACTIVE as usize, 0);
        assert!(!mouse_captured());

        assert!(handle_window_message(hwnd, wm::WM_KEYDOWN, 0x78, 0));
        handle_window_message(hwnd, wm::WM_ACTIVATE, wm::WA_INACTIVE as usize, 0);
        assert!(!mouse_captured());
        handle_window_message(hwnd, wm::WM_ACTIVATE, wm::WA_ACTIVE as usize, 0);
        assert!(mouse_captured());
    }

    #[cfg(windows)]
    #[test]
    fn syskeydown_f10_releases_mouse_capture_without_releasing_on_other_syskeys() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        const TEST_RAW: usize = 0x1001;
        let hwnd = TEST_RAW as windows_sys::Win32::Foundation::HWND;
        assert!(set_capture(hwnd, true));

        // Non-F10 system key (VK_MENU / Alt) must leave capture intact.
        assert!(!handle_window_message(hwnd, wm::WM_SYSKEYDOWN, 0x12, 0));
        assert!(mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_IDLE);

        // Windows delivers F10 via WM_SYSKEYDOWN: releases capture and arms handoff.
        assert!(!handle_window_message(hwnd, wm::WM_SYSKEYDOWN, 0x79, 0));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_F10_PENDING);

        // Mouse motion before the 8 ms poll thread opens the menu must not re-capture early.
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());

        // Once the menu opens, the handoff promotes to MENU_CAP_OPEN while staying released.
        crate::settings::set_menu_open_for_test(true);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_OPEN);

        // Closing the menu by any route restores mouse capture on the next mouse event.
        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_IDLE);

        // If capture was already off before F10 (e.g. F6), opening/closing does not hijack it.
        assert!(!set_capture(hwnd, false));
        assert!(!handle_window_message(hwnd, wm::WM_KEYDOWN, 0x79, 0));
        crate::settings::set_menu_open_for_test(true);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());

        // Losing focus while the menu is open cancels pending re-capture.
        assert!(set_capture(hwnd, true));
        assert!(!handle_window_message(hwnd, wm::WM_SYSKEYDOWN, 0x79, 0));
        crate::settings::set_menu_open_for_test(true);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!handle_window_message(hwnd, wm::WM_KILLFOCUS, 0, 0));
        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());
    }

    #[cfg(windows)]
    #[test]
    fn presenter_hwnd_captures_retargets_raw_input_and_handles_f10_focus_and_teardown() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(true);

        const TITLE_RAW: usize = 0x1001;
        const PRESENTER_RAW: usize = 0x2002;
        const NEXT_PRESENTER_RAW: usize = 0x3003;
        let title_hwnd = TITLE_RAW as windows_sys::Win32::Foundation::HWND;
        let presenter_hwnd = PRESENTER_RAW as windows_sys::Win32::Foundation::HWND;
        let next_presenter_hwnd = NEXT_PRESENTER_RAW as windows_sys::Win32::Foundation::HWND;

        // (a) Initial title HWND registration (plus failed registration does not latch).
        MockOsGuard::set_register_result(false);
        assert!(!handle_window_message(title_hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert_eq!(raw_input_hwnd(), 0);
        assert_eq!(MockOsGuard::take_ops(), vec![MockOsOp::RegisterRaw(TITLE_RAW)]);

        MockOsGuard::set_register_result(true);
        assert!(!handle_window_message(title_hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert_eq!(raw_input_hwnd(), TITLE_RAW);
        assert!(!mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), 0);
        assert_eq!(MockOsGuard::take_ops(), vec![MockOsOp::RegisterRaw(TITLE_RAW)]);

        // Passive mouse move on presenter does not steal Raw Input before focus/click.
        assert!(!darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_MOUSEMOVE,
            0,
            0,
        ));
        assert_eq!(raw_input_hwnd(), TITLE_RAW);
        assert!(MockOsGuard::take_ops().is_empty());

        // (b) Clicking PRESENTER_HWND captures on PRESENTER_HWND and retargets Raw Input.
        assert!(darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_LBUTTONDOWN,
            1,
            0,
        ));
        assert!(mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), PRESENTER_RAW);
        assert_eq!(raw_input_hwnd(), PRESENTER_RAW);
        assert_eq!(MOUSE_BUTTONS.load(Ordering::Relaxed) & MB_LEFT, 0);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![
                MockOsOp::RegisterRaw(PRESENTER_RAW),
                MockOsOp::ClipCenter(PRESENTER_RAW),
                MockOsOp::HideCursor,
            ]
        );

        // Subsequent click while captured on PRESENTER_HWND records MB_LEFT without re-capturing.
        assert!(!darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_LBUTTONDOWN,
            1,
            0,
        ));
        assert_ne!(MOUSE_BUTTONS.load(Ordering::Relaxed) & MB_LEFT, 0);
        assert!(!darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_LBUTTONUP,
            0,
            0,
        ));
        assert_eq!(MOUSE_BUTTONS.load(Ordering::Relaxed) & MB_LEFT, 0);
        assert!(MockOsGuard::take_ops().is_empty());

        // (c) Background TITLE_HWND focus loss, deactivation, resize, or teardown must NOT
        // release PRESENTER_HWND's capture or wipe PRESENTER_HWND's Raw Input target.
        assert!(!handle_window_message(title_hwnd, wm::WM_KILLFOCUS, 0, 0));
        assert!(!handle_window_message(title_hwnd, wm::WM_ACTIVATE, 0, 0));
        assert!(!handle_window_message(title_hwnd, wm::WM_SIZE, 0, 0));
        assert!(!handle_window_message(title_hwnd, wm::WM_DESTROY, 0, 0));
        assert!(!handle_window_message(title_hwnd, wm::WM_NCDESTROY, 0, 0));
        assert!(mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), PRESENTER_RAW);
        assert_eq!(raw_input_hwnd(), PRESENTER_RAW);
        assert!(MockOsGuard::take_ops().is_empty());

        // (d) VK_F10 (WM_SYSKEYDOWN) on PRESENTER_HWND releases and re-acquires after menu close.
        assert!(!darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_SYSKEYDOWN,
            0x79,
            0,
        ));
        assert!(!mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), 0);
        assert_eq!(raw_input_hwnd(), PRESENTER_RAW);
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_F10_PENDING);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::Unclip, MockOsOp::ShowCursor]
        );

        crate::settings::set_menu_open_for_test(true);
        assert!(!darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_MOUSEMOVE,
            0,
            0,
        ));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_OPEN);

        // Background TITLE_HWND focus loss while F10 menu is open on PRESENTER_HWND must
        // preserve MENU_CAPTURE, and a stray TITLE_HWND mouse move after close cannot
        // steal recapture from PRESENTER_HWND.
        assert!(!handle_window_message(title_hwnd, wm::WM_KILLFOCUS, 0, 0));
        assert!(!handle_window_message(title_hwnd, wm::WM_ACTIVATE, 0, 0));
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_OPEN);

        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(title_hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_OPEN);
        assert!(MockOsGuard::take_ops().is_empty());

        assert!(!darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_MOUSEMOVE,
            0,
            0,
        ));
        assert!(mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), PRESENTER_RAW);
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_IDLE);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::ClipCenter(PRESENTER_RAW), MockOsOp::HideCursor]
        );

        // (e) WM_KILLFOCUS on PRESENTER_HWND releases capture.
        assert!(!darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_KILLFOCUS,
            0,
            0,
        ));
        assert!(!mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), 0);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::Unclip, MockOsOp::ShowCursor]
        );

        // (f) WM_DESTROY / WM_NCDESTROY on PRESENTER_HWND releases capture AND clears
        // RAW_INPUT_HWND to 0 so a new presenter HWND re-registers cleanly.
        assert!(darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_LBUTTONDOWN,
            1,
            0,
        ));
        assert!(mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), PRESENTER_RAW);
        let _ = MockOsGuard::take_ops();

        assert!(!darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_DESTROY,
            0,
            0,
        ));
        assert!(!darner_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_NCDESTROY,
            0,
            0,
        ));
        assert!(!mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), 0);
        assert_eq!(raw_input_hwnd(), 0);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::Unclip, MockOsOp::ShowCursor]
        );

        assert!(!darner_gpu::dispatch_presenter_message(
            next_presenter_hwnd,
            wm::WM_MOUSEMOVE,
            0,
            0,
        ));
        assert_eq!(raw_input_hwnd(), NEXT_PRESENTER_RAW);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::RegisterRaw(NEXT_PRESENTER_RAW)]
        );

        // WM_SETFOCUS retargets Raw Input, and clicking a new foreground window on the
        // same thread hands off cursor hide ownership without double-hiding.
        assert!(handle_window_message(title_hwnd, wm::WM_LBUTTONDOWN, 1, 0));
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), TITLE_RAW);
        assert_eq!(raw_input_hwnd(), TITLE_RAW);
        let _ = MockOsGuard::take_ops();

        assert!(!darner_gpu::dispatch_presenter_message(
            next_presenter_hwnd,
            wm::WM_SETFOCUS,
            0,
            0,
        ));
        assert_eq!(raw_input_hwnd(), NEXT_PRESENTER_RAW);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::RegisterRaw(NEXT_PRESENTER_RAW)]
        );

        assert!(darner_gpu::dispatch_presenter_message(
            next_presenter_hwnd,
            wm::WM_LBUTTONDOWN,
            1,
            0,
        ));
        assert!(mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), NEXT_PRESENTER_RAW);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::ClipCenter(NEXT_PRESENTER_RAW)]
        );

        // WM_DESTROY clears RAW_INPUT_HWND even when MNK is temporarily disabled.
        MNK_LIVE_ENABLED.store(false, Ordering::Relaxed);
        assert!(!darner_gpu::dispatch_presenter_message(
            next_presenter_hwnd,
            wm::WM_DESTROY,
            0,
            0,
        ));
        assert_eq!(raw_input_hwnd(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn per_thread_cursor_balances_across_thread_transfer_release_and_same_thread_retarget() {
        use std::sync::mpsc::sync_channel;
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        const HWND_A: usize = 0x1101;
        const HWND_B: usize = 0x2202;

        enum Step {
            Capture(usize),
            Message(usize, u32),
            Release(usize),
            Quit,
        }

        std::thread::scope(|scope| {
            let (cmd_a_tx, cmd_a_rx) = sync_channel::<Step>(0);
            let (ack_a_tx, ack_a_rx) = sync_channel::<usize>(0);
            let (cmd_b_tx, cmd_b_rx) = sync_channel::<Step>(0);
            let (ack_b_tx, ack_b_rx) = sync_channel::<usize>(0);

            let handle_a = scope.spawn(move || {
                while let Ok(step) = cmd_a_rx.recv() {
                    match step {
                        Step::Capture(raw) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            assert!(handle_window_message(h, wm::WM_LBUTTONDOWN, 1, 0));
                        }
                        Step::Message(raw, msg) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            let _ = handle_window_message(h, msg, 0, 0);
                        }
                        Step::Release(raw) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            assert!(!set_capture(h, false));
                        }
                        Step::Quit => break,
                    }
                    ack_a_tx.send(thread_hidden_by_hwnd()).unwrap();
                }
            });

            let handle_b = scope.spawn(move || {
                while let Ok(step) = cmd_b_rx.recv() {
                    match step {
                        Step::Capture(raw) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            assert!(handle_window_message(h, wm::WM_LBUTTONDOWN, 1, 0));
                        }
                        Step::Message(raw, msg) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            let _ = handle_window_message(h, msg, 0, 0);
                        }
                        Step::Release(raw) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            assert!(!set_capture(h, false));
                        }
                        Step::Quit => break,
                    }
                    ack_b_tx.send(thread_hidden_by_hwnd()).unwrap();
                }
            });

            let tid_a = handle_a.thread().id();
            let tid_b = handle_b.thread().id();

            // 1. Thread A acquires capture for hwnd_a (hides cursor once on A).
            cmd_a_tx.send(Step::Capture(HWND_A)).unwrap();
            assert_eq!(ack_a_rx.recv().unwrap(), HWND_A);
            assert!(owns_capture(HWND_A));
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_a), (1, 0));
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_b), (0, 0));
            let _ = MockOsGuard::take_ops();

            // 2. Thread B transfers capture to hwnd_b: hides cursor once on B and posts WM_NULL to hwnd_a.
            cmd_b_tx.send(Step::Capture(HWND_B)).unwrap();
            assert_eq!(ack_b_rx.recv().unwrap(), HWND_B);
            assert!(owns_capture(HWND_B));
            assert!(!owns_capture(HWND_A));
            assert_eq!(
                MockOsGuard::take_ops(),
                vec![
                    MockOsOp::RegisterRaw(HWND_B),
                    MockOsOp::ClipCenter(HWND_B),
                    MockOsOp::HideCursor,
                    MockOsOp::PostCursorSync(HWND_A),
                ]
            );
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_a), (1, 0));
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_b), (1, 0));

            // 3. Thread A processes WM_NULL and reconciles ShowCursor back to balanced (1 == 1).
            cmd_a_tx.send(Step::Message(HWND_A, wm::WM_NULL)).unwrap();
            assert_eq!(ack_a_rx.recv().unwrap(), 0);
            assert_eq!(MockOsGuard::take_ops(), vec![MockOsOp::ShowCursor]);
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_a), (1, 1));
            assert!(owns_capture(HWND_B));
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_b), (1, 0));

            // 4. Thread B releases capture on focus loss and balances ShowCursor back to (1 == 1).
            cmd_b_tx.send(Step::Message(HWND_B, wm::WM_KILLFOCUS)).unwrap();
            assert_eq!(ack_b_rx.recv().unwrap(), 0);
            assert!(!mouse_captured());
            assert_eq!(
                MockOsGuard::take_ops(),
                vec![MockOsOp::Unclip, MockOsOp::ShowCursor]
            );
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_b), (1, 1));

            // 5. Cross-thread release: Thread A captures hwnd_a, Thread B releases hwnd_a,
            //    emitting PostCursorSync(HWND_A) without corrupting B's ShowCursor count.
            cmd_a_tx.send(Step::Capture(HWND_A)).unwrap();
            assert_eq!(ack_a_rx.recv().unwrap(), HWND_A);
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_a), (2, 1));
            let _ = MockOsGuard::take_ops();

            cmd_b_tx.send(Step::Release(HWND_A)).unwrap();
            assert_eq!(ack_b_rx.recv().unwrap(), 0);
            assert!(!mouse_captured());
            assert_eq!(
                MockOsGuard::take_ops(),
                vec![MockOsOp::Unclip, MockOsOp::PostCursorSync(HWND_A)]
            );
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_b), (1, 1));

            cmd_a_tx.send(Step::Message(HWND_A, wm::WM_NULL)).unwrap();
            assert_eq!(ack_a_rx.recv().unwrap(), 0);
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_a), (2, 2));

            cmd_a_tx.send(Step::Quit).unwrap();
            cmd_b_tx.send(Step::Quit).unwrap();
        });

        // 6. Same-thread transfer hwnd_a -> hwnd_b does NOT double-hide and does NOT unhide
        //    on stray messages for hwnd_a while hwnd_b holds capture.
        let tid_main = std::thread::current().id();
        let hwnd_a = HWND_A as windows_sys::Win32::Foundation::HWND;
        let hwnd_b = HWND_B as windows_sys::Win32::Foundation::HWND;
        let _ = MockOsGuard::take_ops();

        assert!(handle_window_message(hwnd_a, wm::WM_LBUTTONDOWN, 1, 0));
        assert_eq!(thread_hidden_by_hwnd(), HWND_A);
        assert_eq!(MockOsGuard::thread_cursor_counts(tid_main), (1, 0));
        let _ = MockOsGuard::take_ops();

        assert!(handle_window_message(hwnd_b, wm::WM_LBUTTONDOWN, 1, 0));
        assert!(owns_capture(HWND_B));
        assert!(!owns_capture(HWND_A));
        assert_eq!(thread_hidden_by_hwnd(), HWND_B);
        assert_eq!(MockOsGuard::thread_cursor_counts(tid_main), (1, 0));
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::RegisterRaw(HWND_B), MockOsOp::ClipCenter(HWND_B)]
        );

        // Stray messages on hwnd_a on the same thread must not unhide hwnd_b's cursor.
        assert!(!handle_window_message(hwnd_a, wm::WM_NULL, 0, 0));
        assert!(!handle_window_message(hwnd_a, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!handle_window_message(hwnd_a, wm::WM_KILLFOCUS, 0, 0));
        assert!(owns_capture(HWND_B));
        assert_eq!(thread_hidden_by_hwnd(), HWND_B);
        assert_eq!(MockOsGuard::thread_cursor_counts(tid_main), (1, 0));
        assert!(MockOsGuard::take_ops().is_empty());

        assert!(!handle_window_message(hwnd_b, wm::WM_KILLFOCUS, 0, 0));
        assert!(!mouse_captured());
        assert_eq!(thread_hidden_by_hwnd(), 0);
        assert_eq!(MockOsGuard::thread_cursor_counts(tid_main), (1, 1));
    }

    #[cfg(windows)]
    #[test]
    fn raw_input_hwnd_serializes_concurrent_registrations_and_teardowns() {
        use std::sync::Barrier;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let overlap_violations = Arc::new(AtomicUsize::new(0));
        let call_seq = Arc::new(AtomicUsize::new(0));
        let os_registered = Arc::new(AtomicUsize::new(0));

        {
            let in_flight = Arc::clone(&in_flight);
            let max_in_flight = Arc::clone(&max_in_flight);
            let overlap_violations = Arc::clone(&overlap_violations);
            let call_seq = Arc::clone(&call_seq);
            let os_registered = Arc::clone(&os_registered);
            MockOsGuard::set_register_hook(Some(Arc::new(move |hwnd| {
                let active = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                max_in_flight.fetch_max(active, Ordering::SeqCst);
                if active != 1 {
                    overlap_violations.fetch_add(1, Ordering::SeqCst);
                }
                std::thread::yield_now();
                let seq = call_seq.fetch_add(1, Ordering::SeqCst);
                let ok = (seq + hwnd) % 3 != 1;
                if ok {
                    os_registered.store(hwnd, Ordering::SeqCst);
                }
                in_flight.fetch_sub(1, Ordering::SeqCst);
                ok
            })));
        }

        // Null HWND never enters OS registration or mutates tracked state.
        assert!(!register_raw_mouse_for(0));
        assert!(!clear_raw_input_hwnd(0));
        assert_eq!(call_seq.load(Ordering::SeqCst), 0);

        const HWNDS: [usize; 4] = [0x4101, 0x4202, 0x4303, 0x4404];
        let barrier = Barrier::new(HWNDS.len());

        // Phase 1: concurrent register_raw_mouse_for + clear_raw_input_hwnd across 4 threads.
        std::thread::scope(|scope| {
            for (idx, &my_hwnd) in HWNDS.iter().enumerate() {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    for step in 0..96usize {
                        let candidate = HWNDS[(idx + step) % HWNDS.len()];
                        if step % 3 == 2 {
                            let _ = clear_raw_input_hwnd(candidate);
                        } else {
                            let _ = register_raw_mouse_for(my_hwnd);
                        }
                    }
                });
            }
        });

        assert_eq!(overlap_violations.load(Ordering::SeqCst), 0);
        assert_eq!(max_in_flight.load(Ordering::SeqCst), 1);
        let tracked_after_mixed = raw_input_hwnd();
        assert!(
            tracked_after_mixed == 0
                || tracked_after_mixed == os_registered.load(Ordering::SeqCst)
        );

        // Phase 2: concurrent register_raw_mouse_for without clears must converge to the
        // exact last successful OS registration target.
        std::thread::scope(|scope| {
            for &my_hwnd in &HWNDS {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    for _ in 0..64 {
                        let _ = register_raw_mouse_for(my_hwnd);
                    }
                });
            }
        });

        assert_eq!(overlap_violations.load(Ordering::SeqCst), 0);
        assert_eq!(max_in_flight.load(Ordering::SeqCst), 1);
        let final_os_target = os_registered.load(Ordering::SeqCst);
        assert_ne!(final_os_target, 0);
        assert_eq!(raw_input_hwnd(), final_os_target);

        // Phase 3: clearing a non-owning HWND preserves the tracked target; clearing the
        // active target resets it to 0.
        let non_owner = HWNDS
            .into_iter()
            .find(|&h| h != final_os_target)
            .unwrap();
        assert!(!clear_raw_input_hwnd(non_owner));
        assert_eq!(raw_input_hwnd(), final_os_target);
        assert!(clear_raw_input_hwnd(final_os_target));
        assert_eq!(raw_input_hwnd(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn failed_raw_input_retarget_preserves_prior_capture_and_wm_input_ignores_non_owner() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        const HWND_A: usize = 0x5101;
        const HWND_B: usize = 0x5202;
        let hwnd_a = HWND_A as windows_sys::Win32::Foundation::HWND;
        let hwnd_b = HWND_B as windows_sys::Win32::Foundation::HWND;

        // hwnd_a acquires capture cleanly.
        assert!(handle_window_message(hwnd_a, wm::WM_LBUTTONDOWN, 1, 0));
        assert!(mouse_captured());
        assert!(owns_capture(HWND_A));
        assert!(!owns_capture(HWND_B));
        assert_eq!(raw_input_hwnd(), HWND_A);
        assert_eq!(thread_hidden_by_hwnd(), HWND_A);
        let _ = MockOsGuard::take_ops();

        // Simulate RegisterRawInputDevices failing when attempting to transfer to hwnd_b.
        MockOsGuard::set_register_result(false);
        assert!(!set_capture(std::ptr::null_mut(), true));
        assert!(!set_capture(hwnd_b, true));
        // WM_LBUTTONDOWN on hwnd_b must NOT swallow the click or latch MB_LEFT on failure.
        assert!(!handle_window_message(hwnd_b, wm::WM_LBUTTONDOWN, 1, 0));

        assert!(mouse_captured());
        assert!(owns_capture(HWND_A));
        assert!(!owns_capture(HWND_B));
        assert_eq!(capture_hwnd(), HWND_A);
        assert_eq!(raw_input_hwnd(), HWND_A);
        assert_eq!(thread_hidden_by_hwnd(), HWND_A);
        assert_eq!(MOUSE_BUTTONS.load(Ordering::Relaxed) & MB_LEFT, 0);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::RegisterRaw(HWND_B), MockOsOp::RegisterRaw(HWND_B)]
        );

        // WM_INPUT arriving on non-owner hwnd_b (or null HWND) is ignored while hwnd_a owns capture.
        MockOsGuard::set_raw_mouse_delta(Some((18, -11)));
        RAW_DX.store(0, Ordering::Relaxed);
        RAW_DY.store(0, Ordering::Relaxed);

        assert!(!handle_window_message(hwnd_b, wm::WM_INPUT, 0, 0xCAFE));
        assert!(!handle_window_message(
            std::ptr::null_mut(),
            wm::WM_INPUT,
            0,
            0xCAFE,
        ));
        assert_eq!(RAW_DX.load(Ordering::Relaxed), 0);
        assert_eq!(RAW_DY.load(Ordering::Relaxed), 0);

        // WM_INPUT arriving on owning hwnd_a accumulates relative motion normally.
        assert!(!handle_window_message(hwnd_a, wm::WM_INPUT, 0, 0xCAFE));
        assert_eq!(RAW_DX.load(Ordering::Relaxed), 18);
        assert_eq!(RAW_DY.load(Ordering::Relaxed), -11);

        // Also verify uncaptured click when RegisterRawInputDevices fails falls through unhandled.
        assert!(!set_capture(hwnd_a, false));
        let _ = MockOsGuard::take_ops();
        assert!(!handle_window_message(hwnd_b, wm::WM_LBUTTONDOWN, 1, 0));
        assert!(!mouse_captured());
        assert_eq!(capture_hwnd(), 0);
        assert_eq!(thread_hidden_by_hwnd(), 0);
        assert_eq!(MockOsGuard::take_ops(), vec![MockOsOp::RegisterRaw(HWND_B)]);
    }

    #[cfg(windows)]
    #[test]
    fn disabled_mnk_releases_capture_only_for_owning_hwnd() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        const HWND_A: usize = 0x6101;
        const HWND_B: usize = 0x6202;
        let hwnd_a = HWND_A as windows_sys::Win32::Foundation::HWND;
        let hwnd_b = HWND_B as windows_sys::Win32::Foundation::HWND;

        assert!(handle_window_message(hwnd_a, wm::WM_LBUTTONDOWN, 1, 0));
        assert!(owns_capture(HWND_A));
        assert_eq!(thread_hidden_by_hwnd(), HWND_A);
        let _ = MockOsGuard::take_ops();

        // Disable KB+M live: messages on non-owning hwnd_b must NOT drop hwnd_a's capture.
        MNK_LIVE_ENABLED.store(false, Ordering::Relaxed);
        assert!(!mnk_enabled());

        assert!(!handle_window_message(hwnd_b, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!handle_window_message(hwnd_b, wm::WM_KILLFOCUS, 0, 0));
        assert!(!handle_window_message(hwnd_b, wm::WM_ACTIVATE, 0, 0));
        assert!(mouse_captured());
        assert!(owns_capture(HWND_A));
        assert_eq!(capture_hwnd(), HWND_A);
        assert_eq!(thread_hidden_by_hwnd(), HWND_A);
        assert!(MockOsGuard::take_ops().is_empty());

        // A message on owning hwnd_a releases capture cleanly.
        assert!(!handle_window_message(hwnd_a, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());
        assert!(!owns_capture(HWND_A));
        assert_eq!(capture_hwnd(), 0);
        assert_eq!(thread_hidden_by_hwnd(), 0);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::Unclip, MockOsOp::ShowCursor]
        );
    }

    #[test]
    fn flight_claimed_mouse_trigger_and_ijkl_do_not_bleed_into_throttle_or_camera() {
        let map = parse_ini_text(
            "flight_throttle_up = W\n\
             flight_pitch_down = I\n\
             flight_pitch_up = K\n\
             flight_roll_left = A, J\n\
             flight_roll_right = D, L\n\
             flight_yaw_left = X\n\
             flight_fire = SPACE, MOUSE1\n",
        );
        let cfg = build_bindings(&map);

        // On foot: LMB still drives RT via the hard fallback, and shoot_key (X) drives RT.
        assert_eq!(trigger_for_seat(&[], MB_LEFT, cfg.right_trigger_vk, MB_LEFT, 0x01, false, &cfg.flight), 1.0);
        assert_eq!(trigger_for_seat(&[ks(b'X')], 0, cfg.right_trigger_vk, MB_LEFT, 0x01, false, &cfg.flight), 1.0);

        // Flying: LMB claimed by flight_fire and X claimed by flight_yaw_left do not bleed into RT,
        // while unclaimed RMB still drives LT.
        assert_eq!(trigger_for_seat(&[], MB_LEFT, cfg.right_trigger_vk, MB_LEFT, 0x01, true, &cfg.flight), 0.0);
        assert_eq!(trigger_for_seat(&[ks(b'X')], 0, cfg.right_trigger_vk, MB_LEFT, 0x01, true, &cfg.flight), 0.0);
        assert_eq!(trigger_for_seat(&[], MB_RIGHT, cfg.left_trigger_vk, MB_RIGHT, 0x02, true, &cfg.flight), 1.0);

        // I/J/K/L drive the right-stick fallback on foot, but not while claimed by flight keys.
        assert_eq!(bound_look(&cfg, &[ks(b'I')], 0, false), (0.0, 1.0));
        assert_eq!(bound_look(&cfg, &[ks(b'I')], 0, true), (0.0, 0.0));
        assert_eq!(bound_look(&cfg, &[ks(b'J')], 0, true), (0.0, 0.0));
        assert_eq!(bound_look(&cfg, &[ks(b'K')], 0, true), (0.0, 0.0));
        assert_eq!(bound_look(&cfg, &[ks(b'L')], 0, true), (0.0, 0.0));
    }
}
