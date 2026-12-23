//! KEY PRESS STRENGTH (F1 > Controls > Key press strength): how hard the keys
//! and mouse buttons bound to the triggers press them, as a percentage. LT
//! (aim, brake, throttle down) and RT (shoot, gas, throttle up) each have their
//! own, any whole percent from 1 to 100 in the F1 row; 100 % (the default) is a
//! full press, as before. The two step keys
//! (`trigger_strength_up` / `trigger_strength_down` in `controls.ini`, unbound by
//! default) raise or lower both by the step while playing, and a short note at
//! the top of the screen says the new values.
//!
//! Kept in `controls.ini` as `lt_strength`, `rt_strength` and `strength_step`
//! (percent). Only what keys and mouse buttons press is scaled: real pads, the
//! world map's clicks and the weapon wheel's pulses are not.

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

/// A full press: today's behaviour.
pub(crate) const FULL: f32 = 100.0;
/// The least a strength can be: a key that presses nothing would be unbound.
pub(crate) const LEAST: f32 = 1.0;
/// The step when the file names none.
pub(crate) const DEFAULT_STEP: f32 = 5.0;

/// The `controls.ini` keys.
pub(crate) const LT_KEY: &str = "lt_strength";
pub(crate) const RT_KEY: &str = "rt_strength";
pub(crate) const STEP_KEY: &str = "strength_step";

/// The strengths and the step now, as `f32` bits of a percentage.
static LT: AtomicU32 = AtomicU32::new(0x42C8_0000); // 100.0
static RT: AtomicU32 = AtomicU32::new(0x42C8_0000);
static STEP: AtomicU32 = AtomicU32::new(0x40A0_0000); // 5.0

/// A strength as written (`60`, `60%`, `62.5 %`): clamped to [`LEAST`]..=[`FULL`];
/// none when it is not a number.
pub(crate) fn parse(text: &str) -> Option<f32> {
    let n = text.trim().trim_end_matches('%').trim().parse::<f32>().ok().filter(|n| n.is_finite())?;
    Some(round(n.clamp(LEAST, FULL)))
}

/// A step as written: 0.5 to 50 percent; none otherwise.
pub(crate) fn parse_step(text: &str) -> Option<f32> {
    let n = text.trim().trim_end_matches('%').trim().parse::<f32>().ok().filter(|n| n.is_finite())?;
    (0.5..=50.0).contains(&n).then(|| round(n))
}

/// To a tenth of a percent, so steps of 12.5 do not drift.
fn round(n: f32) -> f32 {
    (n * 10.0).round() / 10.0
}

/// A percentage as the file keeps it: `60`, `62.5`.
pub(crate) fn text(n: f32) -> String {
    let n = round(n);
    if n.fract() == 0.0 { format!("{n:.0}") } else { format!("{n}") }
}

/// A percentage as shown: `60%`, `62.5%`.
pub(crate) fn shown(n: f32) -> String {
    format!("{}%", text(n))
}

fn load(at: &AtomicU32) -> f32 {
    f32::from_bits(at.load(Ordering::Relaxed))
}

/// LT's strength now (percent).
pub(crate) fn lt() -> f32 {
    load(&LT)
}

/// RT's strength now (percent).
pub(crate) fn rt() -> f32 {
    load(&RT)
}

/// The step now (percent).
pub(crate) fn step() -> f32 {
    load(&STEP)
}

/// Takes the values of `controls.ini` (`get` reads a key): an absent or bad one
/// is the default.
pub(crate) fn sync(get: impl Fn(&str) -> Option<String>) {
    let (lt, rt, step) = read(get);
    LT.store(lt.to_bits(), Ordering::Relaxed);
    RT.store(rt.to_bits(), Ordering::Relaxed);
    STEP.store(step.to_bits(), Ordering::Relaxed);
}

/// LT's and RT's strengths and the step the file's values (`get`) give.
fn read(get: impl Fn(&str) -> Option<String>) -> (f32, f32, f32) {
    let one = |key, parse: fn(&str) -> Option<f32>, default| get(key).as_deref().and_then(parse).unwrap_or(default);
    (one(LT_KEY, parse, FULL), one(RT_KEY, parse, FULL), one(STEP_KEY, parse_step, DEFAULT_STEP))
}

/// A trigger's value from keys (0 to 1) at `percent`.
pub(crate) fn scaled(value: f32, percent: f32) -> f32 {
    if percent >= FULL { value } else { value * (percent / FULL) }
}

/// A strength one step up or down, kept within [`LEAST`]..=[`FULL`].
pub(crate) fn stepped(now: f32, step: f32, up: bool) -> f32 {
    round(if up { now + step } else { now - step }.clamp(LEAST, FULL))
}

/// Which step key was pressed at this poll, given which are held now and which
/// were at the last (`state`): up, down, or none (both at once is none).
pub(crate) fn pressed(state: &mut u8, up_held: bool, down_held: bool) -> Option<bool> {
    let now = u8::from(up_held) | (u8::from(down_held) << 1);
    let fresh = now & !*state;
    *state = now;
    match (now, fresh) {
        (3, _) => None,
        (_, 1) => Some(true),
        (_, 2) => Some(false),
        _ => None,
    }
}

/// The step keys held at the last poll, two bits (up, down) per pair: both
/// triggers, LT alone, RT alone.
static HELD: AtomicU8 = AtomicU8::new(0);

/// Which strengths each pair of step keys moves: (LT, RT).
const PAIRS: [(bool, bool); 3] = [(true, true), (true, false), (false, true)];

/// The strengths after this poll's presses (`up_down` per pair as in [`PAIRS`], with
/// `state` the bits held at the last poll): `None` when no step key was newly pressed.
fn after(state: &mut u8, up_down: [(bool, bool); 3], lt: f32, rt: f32, step: f32) -> Option<(f32, f32)> {
    let (mut l, mut r, mut moved) = (lt, rt, false);
    let mut next = 0;
    for (i, ((up_held, down_held), (on_lt, on_rt))) in up_down.into_iter().zip(PAIRS).enumerate() {
        let mut bits = (*state >> (2 * i)) & 3;
        let up = pressed(&mut bits, up_held, down_held);
        next |= bits << (2 * i);
        let Some(up) = up else { continue };
        moved = true;
        if on_lt {
            l = stepped(l, step, up);
        }
        if on_rt {
            r = stepped(r, step, up);
        }
    }
    *state = next;
    moved.then_some((l, r))
}

/// The poll's step: with a step key newly pressed, its strengths move by the step
/// (both triggers, or LT or RT alone); the new values are returned (LT, RT) for the
/// caller to keep and show.
pub(crate) fn poll(up_down: [(bool, bool); 3]) -> Option<(f32, f32)> {
    let mut state = HELD.load(Ordering::Relaxed);
    let now = after(&mut state, up_down, lt(), rt(), step());
    HELD.store(state, Ordering::Relaxed);
    let (lt, rt) = now?;
    LT.store(lt.to_bits(), Ordering::Relaxed);
    RT.store(rt.to_bits(), Ordering::Relaxed);
    Some((lt, rt))
}

#[test]
fn the_lt_and_rt_keys_move_one_trigger_and_the_shared_keys_both() {
    let none = (false, false);
    let mut s = 0;
    assert_eq!(after(&mut s, [none, (true, false), none], 60.0, 60.0, 5.0), Some((65.0, 60.0)));
    // Still held: no second step.
    assert_eq!(after(&mut s, [none, (true, false), none], 65.0, 60.0, 5.0), None);
    assert_eq!(after(&mut s, [none, none, (false, true)], 65.0, 60.0, 5.0), Some((65.0, 55.0)));
    assert_eq!(after(&mut s, [none, none, none], 65.0, 55.0, 5.0), None);
    assert_eq!(after(&mut s, [(true, false), none, none], 65.0, 55.0, 5.0), Some((70.0, 60.0)));
}

/// The note shown after a step: both triggers' strengths.
pub(crate) fn note(lt: f32, rt: f32) -> String {
    crate::panels::f1::base::core::i18n::format("look.strength.note", &[&shown(lt), &shown(rt)])
}
