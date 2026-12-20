//! Darner's bindings.ini layout and native mouse mapping (GPL-3.0).

use super::*;
use darner_core::pad::{PadControl as C, fallback_key, letter_position};
use std::sync::LazyLock;

use darner_core::live::Live;

pub(super) const PRESET: &[(&str, &str)] = &[
    ("move_up", "W"), ("move_down", "S"), ("move_left", "A"), ("move_right", "D"),
    ("look_up", "none"), ("look_down", "none"), ("look_left", "none"), ("look_right", "none"),
    ("shoot_key", "Mouse1"), ("aim_key", "Mouse2"),
    ("sprint", "Shift"), ("reload", "R"), ("jump", "Space"),
    ("enter_vehicle", "F"), ("weapon_wheel", "Tab"), ("cover", "Q"),
    ("crouch", "Ctrl"), ("look_behind", "Mouse3"), ("view", "V"), ("menu", "Esc"),
    ("dpad_up", "Up"), ("dpad_down", "Down"), ("dpad_left", "Left"), ("dpad_right", "Right"),
    ("handbrake", "Space"), ("focus", "none"), ("right_stick_mouse", "none"),
    ("confirm", "Enter"), ("cancel", "Backspace"), ("interact", "none"), ("map", "none"), ("pause", "none"),
];

/// `DARNER_NATIVE_MOUSE` (F1 > Controls > DIRECT MOUSE AIM): on unless `0`,
/// read again when F1 changes it (`darner_core::live`).
pub(super) fn native_mouse() -> bool {
    static ON: Live<bool> = Live::new(|| std::env::var("DARNER_NATIVE_MOUSE").map_or(true, |v| v.trim() != "0"));
    ON.get()
}

/// Whether the key rows work the game's own actions now (`super::direct`), which they never
/// do in this layout: its stand-in keys (Q for LB, Tab for View, E for RB, …) press their pad
/// buttons in play too.
pub(super) static IN_PLAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a screen that reads the pad is up (the game's menus, the map, the phone): a key
/// also on Confirm or Back then presses only A or B (`pad_with`).
pub(super) static SCREENS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The button a key on Confirm (A) or Back (B) presses on those screens; `None` for a key on
/// neither.
fn menu_bit(cfg: &super::Bindings, vk: u8) -> Option<u32> {
    let row = |name: &str| super::direct::ROWS.iter().position(|r| r.names[0] == name).and_then(|i| cfg.direct.get(i));
    let on = |name: &str| row(name).is_some_and(|keys| keys.iter().any(|&k| same_key(k, vk)));
    if on("confirm") {
        Some(A)
    } else if on("cancel") {
        Some(B)
    } else {
        None
    }
}

/// `DARNER_BINDINGS_ONLY` (F1 > Controls > BINDINGS ONLY): on when `1`.
fn bindings_only() -> bool {
    static ONLY: Live<bool> = Live::new(|| std::env::var_os("DARNER_BINDINGS_ONLY").is_some_and(|v| v == "1"));
    ONLY.get()
}

/// `DARNER_WHEEL_HOLD` (F1 > Controls > WHEEL HOLD): on when `1`.
fn wheel_hold() -> bool {
    static HOLD: Live<bool> = Live::new(|| std::env::var_os("DARNER_WHEEL_HOLD").is_some_and(|v| v == "1"));
    HOLD.get()
}

pub(super) fn read_legacy() -> Option<String> {
    let path = std::env::var_os("DARNER_MNK_BINDINGS").map(PathBuf::from).or_else(||
        std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("darner").join("bindings.ini")))?;
    let text = read_controls(&path)?;
    tracing::info!(path = %path.display(), "loaded Darner bindings for controls.ini");
    Some(text)
}

pub(super) fn import_legacy(text: &str, raw: &mut String, entries: &mut HashMap<String, String>) {
    let legacy = parse_ini_text(text);
    for meta in CONTROLS.iter().filter(|m| PRESET.iter().any(|&(key, _)| key == m.key)) {
        let default = if meta.key == "handbrake" { "Space" } else { "none" };
        let value = std::iter::once(meta.key).chain(meta.aliases.iter().copied())
            .find_map(|name| legacy.get(name)).and_then(|value| clean_binding(value))
            .unwrap_or_else(|| default.to_owned());
        *raw = upsert_ini_key(raw, meta.key, meta.aliases, &value);
        entries.insert(meta.key.to_owned(), value);
    }
}

pub(super) fn legacy_sensitivity(text: &str) -> Option<f32> {
    let value = parse_ini_text(text).get("sensitivity")?.parse::<f32>().ok()?;
    // The shipped legacy stick sensitivity is 0.135. This file keeps a multiplier.
    (value > 0.0 && value.is_finite()).then(|| (value / 0.135).clamp(MIN_SENS, MAX_SENS))
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Bindings {
    lt: Vec<u8>,
    rt: Vec<u8>,
    /// Only the bound keys whatever F1 says (the tests'); see [`Bindings::only`].
    only: bool,
}

impl Bindings {
    pub(super) fn new(lt: Vec<u8>, rt: Vec<u8>) -> Self {
        Self { lt, rt, only: false }
    }

    /// Whether only the bound keys press (BINDINGS ONLY, or DIRECT MOUSE AIM
    /// off), as F1 has them now.
    fn only(&self) -> bool {
        self.only || bindings_only() || !native_mouse()
    }
}

const BUTTONS: &[(C, u32)] = &[
    (C::Menu, MENU), (C::View, VIEW), (C::A, A), (C::B, B), (C::X, X), (C::Y, Y),
    (C::Up, UP), (C::Down, DOWN), (C::Left, LEFT), (C::Right, RIGHT),
    (C::LeftShoulder, LEFT_SHOULDER), (C::RightShoulder, RIGHT_SHOULDER),
    (C::LeftStick, LEFT_STICK), (C::RightStick, RIGHT_STICK),
];
const EXTRA_BUTTONS: &[(u8, u32)] = &[
    (b' ', A), (b'R', B), (0xa0, LEFT_STICK), (0xa1, LEFT_STICK),
    (0xa2, RIGHT_STICK), (0xa3, RIGHT_STICK),
];

/// Whether `vk` is held: as the layout prints it, and for the stand-in pad's letters also by
/// their US place (Z/Q/S/D on AZERTY move as W/A/S/D do). Not by place for a letter the player
/// wrote in `controls.ini`, nor where the key at that place prints such a letter: on AZERTY
/// `move_left = Q` and `cover = A` otherwise each pressed both (Q's place is A's key and A's
/// place is Q's; a player, 12-20).
pub(super) fn held(cfg: &super::Bindings, keys: &[KeyState], mb: u32, vk: u8) -> bool {
    let written = |vk: u8| vk.is_ascii_uppercase() && cfg.printed & 1 << (vk - b'A') != 0;
    bound_vk_held(keys, mb, vk)
        || !written(vk)
            && letter_position(vk)
                .is_some_and(|scan| keys.iter().any(|k| k.scan_code == scan && !written(k.virtual_key)))
}

fn same_key(bound: u8, fallback: u8) -> bool {
    bound == fallback || matches!((bound, fallback), (0x10, 0xA0 | 0xA1) | (0x11, 0xA2 | 0xA3) | (0x12, 0xA4 | 0xA5))
}

fn claimed(cfg: &super::Bindings, binds: &Bindings, vk: u8) -> bool {
    cfg.buttons.iter().any(|&(key, _)| same_key(key, vk))
        || cfg.focus_vks.iter().any(|&key| same_key(key, vk))
        || [&cfg.move_up, &cfg.move_down, &cfg.move_left, &cfg.move_right, &binds.lt, &binds.rt]
            .into_iter().chain(&cfg.look).chain(&cfg.strength).chain([&cfg.nitrous_vks]).any(|keys| keys.iter().any(|&key| same_key(key, vk)))
}

fn axis(cfg: &super::Bindings, binds: &Bindings, keys: &[KeyState], mb: u32, mapped: &[u8], control: C) -> f32 {
    let vk = fallback_key(control);
    f32::from(mapped.iter().any(|&vk| held(cfg, keys, mb, vk))
        || (!binds.only() && held(cfg, keys, mb, vk) && !claimed(cfg, binds, vk)))
}

pub(super) fn look(cfg: &super::Bindings, binds: &Bindings, keys: &[KeyState], mb: u32) -> (f32, f32) {
    let [up, down, left, right] = &cfg.look;
    let on = |mapped: &[u8], c| axis(cfg, binds, keys, mb, mapped, c);
    normalize_unit_circle(on(right, C::RightStickRight) - on(left, C::RightStickLeft),
        on(up, C::RightStickUp) - on(down, C::RightStickDown))
}

pub(super) fn pad(cfg: &super::Bindings, binds: &Bindings, keys: &[KeyState], mb: u32, driving: bool, radial: bool) -> PadState {
    pad_with(cfg, binds, keys, mb, driving, radial, SCREENS.load(std::sync::atomic::Ordering::Relaxed))
}

/// [`pad`] with `screens`: a menu, the map or the phone is up. There a key the player also
/// put on Confirm or Back presses only A or B: Space on Confirm pressed A and Jump's X at once
/// and Ctrl on Back B and Crouch's LS, and the phone took neither (a player, 2026-12-17).
fn pad_with(cfg: &super::Bindings, binds: &Bindings, keys: &[KeyState], mb: u32, driving: bool, radial: bool, screens: bool) -> PadState {
    // Keyboard driving (W / S gas and brake) whatever DIRECT MOUSE AIM says: with it off
    // W / S went to the stick and the mouse buttons stayed gas / brake (a player, 2026-12-16).
    let on = |mapped: &[u8], c| axis(cfg, binds, keys, mb, mapped, c);
    let forward = on(&cfg.move_up, C::LeftStickUp);
    let backward = on(&cfg.move_down, C::LeftStickDown);
    let triggers = |mapped: &[u8], c| {
        let mouse = if driving { mb & !(MB_LEFT | MB_RIGHT) } else { mb };
        axis(cfg, binds, keys, mouse, mapped, c)
    };
    let allowed = |vk| !driving || (!matches!(vk, 0x10 | 0x11 | 0xa0..=0xa3)
        && cfg.handbrake_vk != vk);
    let mut buttons = cfg.buttons.iter()
        .filter(|&&(vk, bit)| allowed(vk) && held(cfg, keys, mb, vk) && (!screens || menu_bit(cfg, vk).is_none_or(|m| m == bit)))
        .fold(0, |all, &(_, bit)| all | bit);
    // Focus (both sticks at once), as the classic layout reads it.
    if cfg.focus_vks.iter().any(|&vk| held(cfg, keys, mb, vk)) {
        buttons |= LEFT_STICK | RIGHT_STICK;
    }
    if !binds.only() && !IN_PLAY.load(std::sync::atomic::Ordering::Relaxed) {
        let fallbacks = BUTTONS.iter().map(|&(c, bit)| (fallback_key(c), bit))
            .chain(EXTRA_BUTTONS.iter().copied());
        for (vk, bit) in fallbacks {
            if allowed(vk) && held(cfg, keys, mb, vk) && !claimed(cfg, binds, vk) {
                buttons |= bit;
            }
        }
        if !claimed(cfg, binds, 0x04) && mb & MB_MIDDLE != 0 {
            buttons |= RIGHT_STICK;
        }
    }
    if driving {
        if cfg.handbrake_vk != 0 && held(cfg, keys, mb, cfg.handbrake_vk) {
            buttons |= A;
        }
        // The right button presses nothing at the wheel: LB there opens the weapon wheel,
        // which the right button kept doing (a player, 12-18). The wheel has its own key, and
        // the Classic layout leaves the right button out the same way.
        if radial && wheel_hold() && mb & MB_RIGHT != 0 { buttons |= LEFT_SHOULDER; }
        if !radial && mb & MB_LEFT != 0 { buttons |= RIGHT_SHOULDER; }
    }
    let lt = triggers(&binds.lt, C::LeftTrigger);
    let rt = triggers(&binds.rt, C::RightTrigger);
    PadState {
        buttons,
        left_x: on(&cfg.move_right, C::LeftStickRight) - on(&cfg.move_left, C::LeftStickLeft),
        left_y: if driving { f32::from(held(cfg, keys, mb, 0x10)) - f32::from(held(cfg, keys, mb, 0x11)) } else { forward - backward },
        left_trigger: if driving { lt.max(backward) } else { lt },
        right_trigger: if driving { rt.max(forward) } else { rt },
        ..PadState::default()
    }
}

pub(super) fn bound_keys(
    cfg: &super::Bindings, binds: &Bindings, keys: impl Fn(u32) -> Vec<u8>,
) -> Vec<(C, Vec<u8>)> {
    let with_fallback = |control, mut keys: Vec<u8>| {
        let vk = fallback_key(control);
        if !binds.only() && !claimed(cfg, binds, vk) { keys.push(vk); }
        (control, keys)
    };
    BUTTONS.iter().map(|&(c, bit)| with_fallback(c, keys(bit))).chain(
        [
            (C::LeftTrigger, &binds.lt), (C::RightTrigger, &binds.rt),
            (C::LeftStickUp, &cfg.move_up), (C::LeftStickDown, &cfg.move_down),
            (C::LeftStickLeft, &cfg.move_left), (C::LeftStickRight, &cfg.move_right),
            (C::RightStickUp, &cfg.look[0]), (C::RightStickDown, &cfg.look[1]),
            (C::RightStickLeft, &cfg.look[2]), (C::RightStickRight, &cfg.look[3]),
        ].into_iter().map(|(c, keys)| {
            if matches!(c, C::RightStickUp | C::RightStickDown | C::RightStickLeft | C::RightStickRight) {
                (c, keys.clone())
            } else {
                with_fallback(c, keys.clone())
            }
        })
    ).collect()
}

/// The mouse wheel as two pseudo virtual keys. Real keyboards have no VK 0x0E or 0x0F (both
/// unassigned, above the mouse buttons 0x01-0x06), so they cannot collide with a key.
pub(crate) const WHEEL_UP: u8 = 0x0E;
pub(super) const WHEEL_DOWN: u8 = 0x0F;
/// One wheel notch, as `WM_MOUSEWHEEL` counts (`WHEEL_DELTA`).
const WHEEL_DELTA: i32 = 120;
/// A notch presses its pseudo key this long, then lets go for `WHEEL_GAP_MS`: a few polls of
/// a title that reads the pad once a frame, so a press is not missed, and notches queued
/// behind each other are separate presses.
const WHEEL_PULSE_MS: u64 = 70;
const WHEEL_GAP_MS: u64 = 40;
/// Notches waiting to be pressed, at most: a wild spin is not played back for seconds.
const WHEEL_QUEUE_MAX: usize = 16;

/// Turns wheel deltas into key presses. A wheel has no held state, so each whole notch is one
/// short press of its pseudo key, played one after another.
#[derive(Default)]
pub(crate) struct Wheel {
    /// Delta short of a whole notch (smooth-scroll wheels and touchpads send fractions).
    rest: i32,
    queue: std::collections::VecDeque<u8>,
    /// The key being pressed, and until when (ms).
    now: Option<(u8, u64)>,
    /// No new press before this time (ms).
    free_at: u64,
}

impl Wheel {
    /// Takes a wheel delta (positive: away from the user, up) and queues the notches it completes.
    /// A turn the other way drops what was left of the first.
    pub(crate) fn scroll(&mut self, delta: i32) {
        if delta != 0 && self.rest != 0 && (delta < 0) != (self.rest < 0) {
            self.rest = 0;
        }
        self.rest = self.rest.saturating_add(delta);
        let key = if self.rest > 0 { WHEEL_UP } else { WHEEL_DOWN };
        let n = (self.rest / WHEEL_DELTA).unsigned_abs() as usize;
        self.rest %= WHEEL_DELTA;
        let room = WHEEL_QUEUE_MAX.saturating_sub(self.queue.len());
        self.queue.extend(std::iter::repeat_n(key, n.min(room)));
    }

    /// The pseudo key pressed at time `ms` (rising), if any.
    pub(crate) fn poll(&mut self, ms: u64) -> Option<u8> {
        if let Some((key, until)) = self.now {
            if ms < until {
                return Some(key);
            }
            self.now = None;
            self.free_at = until + WHEEL_GAP_MS;
        }
        if ms >= self.free_at
            && let Some(key) = self.queue.pop_front()
        {
            self.now = Some((key, ms + WHEEL_PULSE_MS));
            return Some(key);
        }
        None
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum WheelPhase {
    #[default]
    Idle,
    PreRelease {
        rt: bool,
        start_us: u64,
        start_engine_ms: Option<u32>,
    },
    Pulse {
        rt: bool,
        start_us: u64,
        start_engine_ms: Option<u32>,
    },
    Gap {
        rt: bool,
        start_us: u64,
        start_engine_ms: Option<u32>,
    },
}

#[derive(Clone, Copy, Debug, Default)]
struct WheelState {
    active: bool,
    cursor_initialized: bool,
    cx: f32,
    cy: f32,
    wheel_rem: i32,
    scroll_steps: i32,
    phase: WheelPhase,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct RadialWheelOut {
    right_x: f32,
    right_y: f32,
    lt_override: Option<f32>,
    rt_override: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default)]
struct WheelStepCtx {
    now_us: u64,
    engine_time_ms: Option<u32>,
    pad_delivered_ts: u64,
    base_lt: f32,
    base_rt: f32,
}

fn phase_ready(
    start_us: u64,
    start_engine_ms: Option<u32>,
    ctx: WheelStepCtx,
    min_with_engine_us: u64,
    fallback_us: u64,
) -> bool {
    let elapsed_us = ctx.now_us.saturating_sub(start_us);
    if elapsed_us >= WHEEL_STALL_CAP_US {
        return true;
    }
    match (start_engine_ms, ctx.engine_time_ms) {
        (Some(start_ms), Some(cur_ms)) => {
            elapsed_us >= min_with_engine_us
                && cur_ms != start_ms
                && ctx.pad_delivered_ts >= start_us
        }
        _ => elapsed_us >= fallback_us,
    }
}

fn trigger_override(rt: bool, value: f32) -> (Option<f32>, Option<f32>) {
    if rt {
        (None, Some(value))
    } else {
        (Some(value), None)
    }
}

fn step_radial_wheel(
    ws: &mut WheelState,
    wheel_active: bool,
    dx: i32,
    dy: i32,
    sens: f32,
    ctx: WheelStepCtx,
) -> RadialWheelOut {
    if !wheel_active {
        *ws = WheelState::default();
        return RadialWheelOut::default();
    }
    let (rx, ry) = if !ws.cursor_initialized {
        ws.active = true;
        ws.cursor_initialized = true;
        ws.cx = 0.0;
        ws.cy = 0.0;
        (0.0, 0.0)
    } else {
        ws.cx += (dx as f32) * sens;
        ws.cy += -(dy as f32) * sens;
        let r = ws.cx.hypot(ws.cy);
        if r > 1.0 {
            ws.cx /= r;
            ws.cy /= r;
        }
        let r = ws.cx.hypot(ws.cy);
        if r < WHEEL_DEADZONE {
            (0.0, 0.0)
        } else {
            let out = r.clamp(WHEEL_MIN_DEFLECTION, 1.0);
            (ws.cx / r * out, ws.cy / r * out)
        }
    };

    let begin_notch = |rt: bool, already_zero: bool| -> (WheelPhase, (Option<f32>, Option<f32>)) {
        let trigger_down = if already_zero {
            false
        } else if rt {
            ctx.base_rt >= 0.5
        } else {
            ctx.base_lt >= 0.5
        };
        if trigger_down {
            (
                WheelPhase::PreRelease {
                    rt,
                    start_us: ctx.now_us,
                    start_engine_ms: ctx.engine_time_ms,
                },
                trigger_override(rt, 0.0),
            )
        } else {
            (
                WheelPhase::Pulse {
                    rt,
                    start_us: ctx.now_us,
                    start_engine_ms: ctx.engine_time_ms,
                },
                trigger_override(rt, 1.0),
            )
        }
    };

    let (lt_override, rt_override) = match ws.phase {
        WheelPhase::Idle => {
            if ws.scroll_steps != 0 {
                let rt = ws.scroll_steps < 0;
                if rt {
                    ws.scroll_steps += 1;
                } else {
                    ws.scroll_steps -= 1;
                }
                let (next_phase, ov) = begin_notch(rt, false);
                ws.phase = next_phase;
                ov
            } else {
                (None, None)
            }
        }
        WheelPhase::PreRelease {
            rt,
            start_us,
            start_engine_ms,
        } => {
            if phase_ready(start_us, start_engine_ms, ctx, 0, WHEEL_MIN_PHASE_US) {
                ws.phase = WheelPhase::Pulse {
                    rt,
                    start_us: ctx.now_us,
                    start_engine_ms: ctx.engine_time_ms,
                };
                trigger_override(rt, 1.0)
            } else {
                trigger_override(rt, 0.0)
            }
        }
        WheelPhase::Pulse {
            rt,
            start_us,
            start_engine_ms,
        } => {
            if phase_ready(
                start_us,
                start_engine_ms,
                ctx,
                WHEEL_MIN_PHASE_US,
                WHEEL_MIN_PHASE_US,
            ) {
                ws.phase = WheelPhase::Gap {
                    rt,
                    start_us: ctx.now_us,
                    start_engine_ms: ctx.engine_time_ms,
                };
                trigger_override(rt, 0.0)
            } else {
                trigger_override(rt, 1.0)
            }
        }
        WheelPhase::Gap {
            rt,
            start_us,
            start_engine_ms,
        } => {
            if phase_ready(
                start_us,
                start_engine_ms,
                ctx,
                WHEEL_MIN_PHASE_US,
                WHEEL_MIN_PHASE_US,
            ) {
                if ws.scroll_steps != 0 {
                    let next_rt = ws.scroll_steps < 0;
                    if next_rt {
                        ws.scroll_steps += 1;
                    } else {
                        ws.scroll_steps -= 1;
                    }
                    let (next_phase, ov) = begin_notch(next_rt, next_rt == rt);
                    ws.phase = next_phase;
                    ov
                } else {
                    ws.phase = WheelPhase::Idle;
                    (None, None)
                }
            } else {
                trigger_override(rt, 0.0)
            }
        }
    };

    RadialWheelOut {
        right_x: rx,
        right_y: ry,
        lt_override,
        rt_override,
    }
}

fn queue_wheel_scroll(ws: &mut WheelState, delta: i32) {
    if !ws.active || delta == 0 {
        return;
    }
    ws.wheel_rem = ws.wheel_rem.saturating_add(delta);
    let notches = ws.wheel_rem / 120;
    if notches != 0 {
        ws.wheel_rem %= 120;
        ws.scroll_steps = (ws.scroll_steps + notches).clamp(-6, 6);
    }
}


pub(super) const MB_WHEEL_UP: u32 = 1 << 5;
pub(super) const MB_WHEEL_DOWN: u32 = 1 << 6;
static WHEEL: LazyLock<Mutex<Wheel>> = LazyLock::new(|| Mutex::new(Wheel::default()));
static RADIAL: LazyLock<Mutex<WheelState>> = LazyLock::new(|| Mutex::new(WheelState::default()));

const WHEEL_DEADZONE: f32 = 0.28;
const WHEEL_MIN_DEFLECTION: f32 = 0.90;
const WHEEL_MIN_PHASE_US: u64 = 45_000;
const WHEEL_STALL_CAP_US: u64 = 500_000;
static PAD_READ_AT: AtomicU64 = AtomicU64::new(0);

pub(in crate::modules::gameinput) fn note_pad_read(now: u64) {
    PAD_READ_AT.store(now, Ordering::Relaxed);
}

pub(super) fn clear() {
    *WHEEL.lock().unwrap_or_else(|e| e.into_inner()) = Wheel::default();
    *RADIAL.lock().unwrap_or_else(|e| e.into_inner()) = WheelState::default();
}

pub(super) fn wheel_button() -> u32 {
    match WHEEL.lock().unwrap_or_else(|e| e.into_inner()).poll(super::super::now() / 1000) {
        Some(WHEEL_UP) => MB_WHEEL_UP,
        Some(WHEEL_DOWN) => MB_WHEEL_DOWN,
        _ => 0,
    }
}

pub(super) fn end_radial() {
    let mut state = RADIAL.lock().unwrap_or_else(|e| e.into_inner());
    if state.active { *state = WheelState::default(); }
}

pub(super) fn queue_wheel(delta: i32, radial: bool) {
    if radial {
        let mut state = RADIAL.lock().unwrap_or_else(|e| e.into_inner());
        state.active = true;
        queue_wheel_scroll(&mut state, delta);
    } else {
        WHEEL.lock().unwrap_or_else(|e| e.into_inner()).scroll(delta);
    }
}

pub(super) fn radial(dx: f32, dy: f32, lt: f32, rt: f32) -> (f32, f32, f32, f32) {
    static SENS: Live<f32> = Live::new(|| std::env::var("DARNER_WHEEL_SENS").ok()
        .and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite())
        .unwrap_or(0.008).clamp(0.0005, 0.1));
    let ctx = WheelStepCtx {
        now_us: super::super::now(),
        engine_time_ms: crate::mousehook::engine_time_ms(),
        pad_delivered_ts: PAD_READ_AT.load(Ordering::Relaxed),
        base_lt: lt,
        base_rt: rt,
    };
    let mut state = RADIAL.lock().unwrap_or_else(|e| e.into_inner());
    let out = step_radial_wheel(&mut state, true, dx as i32, dy as i32, SENS.get(), ctx);
    (out.right_x, out.right_y, out.lt_override.unwrap_or(lt), out.rt_override.unwrap_or(rt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_written_in_controls_ini_are_read_as_printed_only() {
        let custom = super::super::parse_ini_text("move_left = Q\ncover = A\n");
        let cfg = super::super::build_bindings(&custom);
        // AZERTY: the key printed A sits at US Q's place (0x10), the key printed Q at US A's (0x1E).
        let key = |vk: u8, scan: u32| KeyState { virtual_key: vk, scan_code: scan, ..Default::default() };
        let a_key = [key(b'A', 0x10)];
        let q_key = [key(b'Q', 0x1E)];
        assert!(held(&cfg, &a_key, 0, b'A') && !held(&cfg, &a_key, 0, b'Q'));
        assert!(held(&cfg, &q_key, 0, b'Q') && !held(&cfg, &q_key, 0, b'A'));
        // A stand-in letter nobody wrote is still read by its place: W's place prints Z on AZERTY.
        assert!(held(&cfg, &[key(b'Z', 0x11)], 0, b'W'));
    }

    fn keys(vks: &[u8]) -> Vec<KeyState> {
        vks.iter().map(|&virtual_key| KeyState { virtual_key, ..KeyState::default() }).collect()
    }

    /// A trigger strength step key is claimed: the layout does not also give it
    /// the pad button it gives unclaimed keys.
    #[test]
    fn a_strength_step_key_is_claimed() {
        let mut entries = HashMap::new();
        apply_profile_to(&mut String::new(), &mut entries, Profile::Darner);
        let free = (0x30..=0x5A).find(|&vk| !claimed(&build_bindings(&entries), build_bindings(&entries).darner.as_ref().unwrap(), vk))
            .expect("a free key");
        entries.insert("trigger_strength_up".to_owned(), vk_name(free));
        let cfg = build_bindings(&entries);
        assert!(claimed(&cfg, cfg.darner.as_ref().unwrap(), free));
    }

    #[test]
    fn shipped_bindings_override_the_stock_button_and_follow_the_seat() {
        let mut entries = HashMap::new();
        apply_profile_to(&mut String::new(), &mut entries, Profile::Darner);
        let cfg = build_bindings(&entries);
        let binds = cfg.darner.as_ref().unwrap();
        let held = keys(b"FW ");
        let on_foot = pad(&cfg, binds, &held, MB_LEFT, false, false);
        assert_eq!(on_foot.buttons, X | Y);
        assert_eq!((on_foot.left_y, on_foot.right_trigger), (1.0, 1.0));
        let in_vehicle = pad(&cfg, binds, &held, MB_LEFT | MB_RIGHT, true, false);
        assert_eq!(in_vehicle.buttons, A | Y | RIGHT_SHOULDER, "the right button opens no weapon wheel at the wheel");
        assert_eq!((in_vehicle.left_y, in_vehicle.right_trigger), (0.0, 1.0));
    }

    /// On a screen that reads the pad, Space on Confirm and Ctrl on Back press only A and B;
    /// in play they keep Jump's X and Crouch's LS as well.
    #[test]
    fn confirm_and_back_keys_press_only_a_and_b_on_screens() {
        let mut entries = HashMap::new();
        apply_profile_to(&mut String::new(), &mut entries, Profile::Darner);
        entries.insert("confirm".to_owned(), "Space".to_owned());
        entries.insert("cancel".to_owned(), "Ctrl".to_owned());
        let cfg = build_bindings(&entries);
        let binds = cfg.darner.as_ref().unwrap();
        assert_eq!(pad_with(&cfg, binds, &keys(b" "), 0, false, false, true).buttons, A);
        assert_eq!(pad_with(&cfg, binds, &keys(&[0x11]), 0, false, false, true).buttons, B);
        let play = pad_with(&cfg, binds, &keys(b" "), 0, false, false, false).buttons;
        assert_eq!(play, A | X);
        // A key on neither row is untouched on screens.
        assert_eq!(pad_with(&cfg, binds, &keys(b"F"), 0, false, false, true).buttons, Y);
    }

    /// The focus key presses both sticks in this layout too.
    #[test]
    fn the_focus_key_presses_both_sticks() {
        let mut entries = HashMap::new();
        apply_profile_to(&mut String::new(), &mut entries, Profile::Darner);
        let stock = build_bindings(&entries);
        let focus = (0x30..=0x5A).find(|&vk| !claimed(&stock, stock.darner.as_ref().unwrap(), vk)).expect("a free key");
        entries.insert("focus".to_owned(), vk_name(focus));
        let cfg = build_bindings(&entries);
        let binds = cfg.darner.as_ref().unwrap();
        assert!(claimed(&cfg, binds, focus));
        let both = LEFT_STICK | RIGHT_STICK;
        assert_eq!(pad(&cfg, binds, &keys(&[focus]), 0, false, false).buttons & both, both);
        assert_eq!(pad(&cfg, binds, &[], 0, false, false).buttons & both, 0);
    }

    #[test]
    fn radial_scroll_releases_a_held_trigger_before_pulsing_it() {
        let mut state = WheelState { active: true, ..WheelState::default() };
        queue_wheel_scroll(&mut state, -120);
        let mut ctx = WheelStepCtx { now_us: 1, base_rt: 1.0, ..WheelStepCtx::default() };
        let release = step_radial_wheel(&mut state, true, 0, 0, 0.008, ctx);
        assert_eq!(release.rt_override, Some(0.0));

        ctx.now_us += WHEEL_MIN_PHASE_US;
        let pulse = step_radial_wheel(&mut state, true, 70, 0, 0.008, ctx);
        assert_eq!(pulse.rt_override, Some(1.0));
        assert_eq!((pulse.right_x, pulse.right_y), (WHEEL_MIN_DEFLECTION, 0.0));
    }

    #[test]
    fn reads_legacy_alternates_and_keeps_wheel_pulses_distinct() {
        let (mut text, mut entries) = (String::new(), HashMap::new());
        apply_profile_to(&mut text, &mut entries, Profile::Darner);
        import_legacy("RT = Mouse4, X\nLookUp = I\nA = WheelUp\nDriverHandbrake = G\n", &mut text, &mut entries);
        let cfg = build_bindings(&entries);
        let mut binds = cfg.darner.clone().unwrap();
        binds.only = true;
        assert_eq!(pad(&cfg, &binds, &keys(b"X"), MB_WHEEL_UP, false, false).right_trigger, 1.0);
        assert_eq!(pad(&cfg, &binds, &[], MB_X1 | MB_WHEEL_UP, false, false).buttons, A);
        assert_eq!(cfg.handbrake_vk, b'G');
        let mut wheel = Wheel::default();
        wheel.scroll(240);
        assert_eq!(wheel.poll(0), Some(WHEEL_UP));
        assert_eq!(wheel.poll(70), None);
        assert_eq!(wheel.poll(110), Some(WHEEL_UP));
    }
}
