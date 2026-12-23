//! VIBRATION (F1 > Controls > Vibration): how strongly the pads vibrate, and
//! which situations make them vibrate at all.
//!
//! - **Vibration strength** scales the grip motors of every pad (Xbox pads,
//!   PlayStation pads' motors and a DualSense's USB haptics): 0 to 100 %, in
//!   1 % steps; 100 % (the default) is today's.
//! - **Trigger vibration strength** scales the trigger motors: an Xbox pad's
//!   impulse triggers (`crate::panels::f1::base::impulse`) and the trigger rumble a DualSense
//!   gets from the game's trigger levels. One row per kind of motor, because
//!   the trigger motors sit under the fingers and are felt quite apart from
//!   the grips.
//! - **Game rumble** (on by default): the game's own rumble, everything its
//!   `SetRumble` asks for (grips and trigger levels) and a DualSense's haptic
//!   sounds. Off, only Darner's vehicle feedback below is left.
//! - The vehicle feedback of the impulse triggers, one switch for each case
//!   `crate::panels::f1::base::impulse` tells apart: braking (the hum and ABS pulses), traction
//!   (wheel spin at launch and drifts), gear shifts, a damaged engine,
//!   crashes and landings. All on by default.
//!
//! Kept in `controls.ini` (`vibration_strength`, `trigger_vibration_strength`
//! in percent; the switches `0` / `1`); default values are left out of the
//! file. Every row applies at once. Adaptive trigger resistance (DualSense
//! trigger intensity) is not vibration and keeps its own row.

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

/// Today's strength.
pub(crate) const FULL: f32 = 100.0;

/// The `controls.ini` keys of the two strengths.
pub(crate) const STRENGTH_KEY: &str = "vibration_strength";
pub(crate) const TRIGGER_KEY: &str = "trigger_vibration_strength";

/// A situation that makes the pads vibrate, with its own switch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Source {
    /// The game's own rumble (`SetRumble`) and a DualSense's haptic sounds.
    Game = 0,
    /// Impulse triggers: the braking hum and the ABS pulses (left trigger).
    Braking = 1,
    /// Impulse triggers: wheel spin at launch and drifts (right trigger).
    Traction = 2,
    /// Impulse triggers: a pulse at each upshift (right trigger).
    Shifts = 3,
    /// Impulse triggers: the shake of a damaged engine (right trigger).
    Damage = 4,
    /// Impulse triggers: a pulse on crashes, a sudden loss of speed (both).
    Crashes = 5,
    /// Impulse triggers: a pulse on landing after a jump (both).
    Landings = 6,
}

/// Every switch with its `controls.ini` key, in the menu's order.
pub(crate) const SOURCES: [(Source, &str); 7] = [
    (Source::Game, "vibration_game"),
    (Source::Braking, "vibration_braking"),
    (Source::Traction, "vibration_traction"),
    (Source::Shifts, "vibration_shifts"),
    (Source::Damage, "vibration_damage"),
    (Source::Crashes, "vibration_crashes"),
    (Source::Landings, "vibration_landings"),
];

/// Every switch on: today's behaviour.
const ALL_ON: u8 = (1 << SOURCES.len()) - 1;

/// The strengths now, as `f32` bits of a percentage.
static STRENGTH: AtomicU32 = AtomicU32::new(0x42C8_0000); // 100.0
static TRIGGER: AtomicU32 = AtomicU32::new(0x42C8_0000);
/// The switches now, a bit per [`Source`].
static ON: AtomicU8 = AtomicU8::new(ALL_ON);

/// A strength as written (`60`, `60%`): a whole percent from 0 to 100; none
/// when it is not a number.
pub(crate) fn parse(text: &str) -> Option<f32> {
    let n = text.trim().trim_end_matches('%').trim().parse::<f32>().ok().filter(|n| n.is_finite())?;
    Some(n.clamp(0.0, FULL).round())
}

/// A switch as written: `1` / `on` / `true` or `0` / `off` / `false`.
pub(crate) fn parse_switch(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// A percentage as the file keeps it.
pub(crate) fn text(n: f32) -> String {
    format!("{:.0}", n.round())
}

/// The `controls.ini` key of a switch.
pub(crate) fn key_of(source: Source) -> &'static str {
    SOURCES.iter().find(|(s, _)| *s == source).map_or("", |(_, k)| k)
}

/// The switch a `controls.ini` key names.
pub(crate) fn source_of(key: &str) -> Option<Source> {
    SOURCES.iter().find(|(_, k)| *k == key).map(|(s, _)| *s)
}

/// The grip motors' strength now (percent).
pub(crate) fn strength() -> f32 {
    f32::from_bits(STRENGTH.load(Ordering::Relaxed))
}

/// The trigger motors' strength now (percent).
pub(crate) fn trigger_strength() -> f32 {
    f32::from_bits(TRIGGER.load(Ordering::Relaxed))
}

/// Whether `source` may make the pads vibrate now.
pub(crate) fn on(source: Source) -> bool {
    ON.load(Ordering::Relaxed) & (1 << source as u8) != 0
}

/// Sets one strength now (`key` is [`STRENGTH_KEY`] or [`TRIGGER_KEY`]).
pub(crate) fn set_strength(key: &str, percent: f32) {
    let at = if key == TRIGGER_KEY { &TRIGGER } else { &STRENGTH };
    at.store(percent.clamp(0.0, FULL).to_bits(), Ordering::Relaxed);
}

/// Sets one switch now.
pub(crate) fn set_on(source: Source, on: bool) {
    let bit = 1 << source as u8;
    if on {
        ON.fetch_or(bit, Ordering::Relaxed);
    } else {
        ON.fetch_and(!bit, Ordering::Relaxed);
    }
}

/// Takes the values of `controls.ini` (`get` reads a key): an absent or bad
/// one is the default.
pub(crate) fn sync(get: impl Fn(&str) -> Option<String>) {
    let (strength, trigger, on) = read(get);
    STRENGTH.store(strength.to_bits(), Ordering::Relaxed);
    TRIGGER.store(trigger.to_bits(), Ordering::Relaxed);
    ON.store(on, Ordering::Relaxed);
}

/// The strengths and the switches' bits the file's values (`get`) give.
fn read(get: impl Fn(&str) -> Option<String>) -> (f32, f32, u8) {
    let percent = |key| get(key).as_deref().and_then(parse).unwrap_or(FULL);
    let mut on = ALL_ON;
    for (source, key) in SOURCES {
        if get(key).as_deref().and_then(parse_switch) == Some(false) {
            on &= !(1 << source as u8);
        }
    }
    (percent(STRENGTH_KEY), percent(TRIGGER_KEY), on)
}

/// A motor level (0 to 1) at `percent`.
pub(crate) fn scaled(level: f32, percent: f32) -> f32 {
    if percent >= FULL { level } else { level * (percent.max(0.0) / FULL) }
}

/// What the game's `SetRumble` asked for (grips low and high, triggers left
/// and right, 0 to 1) as the pads get it: silent with Game rumble off, else
/// each kind of motor at its strength.
pub(crate) fn game_levels(levels: [f32; 4]) -> [f32; 4] {
    game_levels_at(levels, on(Source::Game), strength(), trigger_strength())
}

fn game_levels_at([low, high, left, right]: [f32; 4], game: bool, grips: f32, triggers: f32) -> [f32; 4] {
    if !game {
        return [0.0; 4];
    }
    [scaled(low, grips), scaled(high, grips), scaled(left, triggers), scaled(right, triggers)]
}

/// The gain on a DualSense's haptic sounds: none with Game rumble off, else
/// the grips' strength.
pub(crate) fn haptics_scale() -> f32 {
    if on(Source::Game) { scaled(1.0, strength()) } else { 0.0 }
}

/// A trigger level of Darner's vehicle feedback (0 to 1) as the trigger motor
/// gets it.
pub(crate) fn vehicle_trigger(level: f32) -> f32 {
    scaled(level, trigger_strength())
}
