//! The F1 menu's pad chords (View + Menu, LB + RB + View) start with one of
//! their buttons, and alone View opens the map and Menu the pause menu. A View
//! or Menu pressed alone is kept from the title for a moment: if the chord forms
//! in that time the title never sees it, else it gets the press late (a tap
//! too, held long enough to count).

use std::time::{Duration, Instant};

use super::{PadState, LEFT_SHOULDER, MENU, PADS, RIGHT_SHOULDER, VIEW};

/// How long a lone View or Menu waits for the rest of a chord.
const WAIT: Duration = Duration::from_millis(120);
/// How long a tap let go while waiting is held for the title afterwards.
const TAP: Duration = Duration::from_millis(60);

/// The buttons that start a chord, with the PlayStation pad's Create as View.
fn starters(buttons: u32) -> u32 {
    let view = if buttons & (VIEW | super::hotkeys::CREATE) != 0 { VIEW } else { 0 };
    (buttons & MENU) | view
}

fn chord(buttons: u32) -> bool {
    let b = buttons | starters(buttons);
    b & (VIEW | MENU) == VIEW | MENU || b & (LEFT_SHOULDER | RIGHT_SHOULDER | VIEW) == LEFT_SHOULDER | RIGHT_SHOULDER | VIEW
}

#[derive(Clone, Copy, Default)]
enum Slot {
    #[default]
    Idle,
    /// A lone starter, kept from the title since then: `seen` the title's View / Menu among
    /// them (Create is none of the title's), `mixed` once another button went down meanwhile.
    Waiting { since: Instant, seen: u32, base: u32, mixed: bool },
    /// Let go while waiting: these buttons go to the title until then.
    Tap { until: Instant, bits: u32 },
    /// Waited out: the title sees the buttons as they are.
    Passed,
    /// A chord formed: its starters stay from the title until all are up.
    Chord,
}

#[derive(Default)]
pub(super) struct Gate {
    slots: [Slot; PADS],
}

impl Gate {
    /// One poll: `pads` as the title should see them.
    pub(super) fn step(&mut self, pads: &mut [Option<PadState>; PADS], now: Instant) {
        for (slot, pad) in self.slots.iter_mut().zip(pads.iter_mut()) {
            let Some(pad) = pad else {
                *slot = Slot::Idle;
                continue;
            };
            let held = starters(pad.buttons);
            let real = pad.buttons & (VIEW | MENU);
            let next = match *slot {
                _ if chord(pad.buttons) => Slot::Chord,
                Slot::Chord if held != 0 => Slot::Chord,
                Slot::Chord => Slot::Idle,
                Slot::Idle | Slot::Tap { .. } if held != 0 => {
                    Slot::Waiting { since: now, seen: real, base: pad.buttons, mixed: false }
                }
                Slot::Tap { until, bits } if now < until => Slot::Tap { until, bits },
                Slot::Idle | Slot::Tap { .. } => Slot::Idle,
                // Let go: a tap of the title's View / Menu reaches it late. Not a Create tap (the
                // title never has Create), nor a starter let go with another button pressed
                // meanwhile: that was a controller hotkey (Create + a button), and the replayed
                // View opened the map (a player, 12-20).
                Slot::Waiting { seen, mixed, .. } if held == 0 => {
                    if seen == 0 || mixed { Slot::Idle } else { Slot::Tap { until: now + TAP, bits: seen } }
                }
                Slot::Waiting { since, .. } if now.duration_since(since) >= WAIT => Slot::Passed,
                Slot::Waiting { since, seen, base, mixed } => Slot::Waiting {
                    since,
                    seen: seen | real,
                    base,
                    mixed: mixed || pad.buttons & !base & !(VIEW | MENU | super::hotkeys::CREATE) != 0,
                },
                Slot::Passed if held != 0 => Slot::Passed,
                Slot::Passed => Slot::Idle,
            };
            *slot = next;
            match next {
                Slot::Waiting { .. } | Slot::Chord => pad.buttons &= !(VIEW | MENU),
                Slot::Tap { bits, .. } => pad.buttons |= bits,
                Slot::Idle | Slot::Passed => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pads(buttons: u32) -> [Option<PadState>; PADS] {
        let mut p = [None; PADS];
        p[0] = Some(PadState { buttons, ..Default::default() });
        p
    }

    fn seen(gate: &mut Gate, buttons: u32, at: Instant) -> u32 {
        let mut p = pads(buttons);
        gate.step(&mut p, at);
        p[0].unwrap().buttons
    }

    #[test]
    fn view_then_menu_never_reaches_the_title() {
        let (mut g, t) = (Gate::default(), Instant::now());
        assert_eq!(seen(&mut g, VIEW, t), 0);
        assert_eq!(seen(&mut g, VIEW, t + Duration::from_millis(40)), 0);
        assert_eq!(seen(&mut g, VIEW | MENU, t + Duration::from_millis(80)), 0);
        // Menu let go first, View still held: still the chord's.
        assert_eq!(seen(&mut g, VIEW, t + Duration::from_millis(400)), 0);
        assert_eq!(seen(&mut g, 0, t + Duration::from_millis(420)), 0);
        assert_eq!(seen(&mut g, 0, t + Duration::from_millis(440)), 0);
    }

    #[test]
    fn a_lone_menu_held_reaches_the_title_after_the_wait() {
        let (mut g, t) = (Gate::default(), Instant::now());
        assert_eq!(seen(&mut g, MENU, t), 0);
        assert_eq!(seen(&mut g, MENU, t + Duration::from_millis(130)), MENU);
        assert_eq!(seen(&mut g, MENU, t + Duration::from_millis(300)), MENU);
        assert_eq!(seen(&mut g, 0, t + Duration::from_millis(320)), 0);
    }

    #[test]
    fn a_quick_tap_of_view_still_reaches_the_title() {
        let (mut g, t) = (Gate::default(), Instant::now());
        assert_eq!(seen(&mut g, VIEW, t), 0);
        assert_eq!(seen(&mut g, 0, t + Duration::from_millis(30)), VIEW);
        assert_eq!(seen(&mut g, 0, t + Duration::from_millis(60)), VIEW);
        assert_eq!(seen(&mut g, 0, t + Duration::from_millis(100)), 0);
    }

    #[test]
    fn a_quick_create_hotkey_opens_no_map() {
        let (mut g, t) = (Gate::default(), Instant::now());
        let create = super::super::hotkeys::CREATE;
        // Create + touchpad: the hotkeys took the touchpad's View off already.
        assert_eq!(seen(&mut g, create, t) & VIEW, 0);
        assert_eq!(seen(&mut g, create | super::super::hotkeys::TOUCHPAD, t + Duration::from_millis(30)) & VIEW, 0);
        assert_eq!(seen(&mut g, 0, t + Duration::from_millis(60)), 0);
        assert_eq!(seen(&mut g, 0, t + Duration::from_millis(90)), 0);
        // Create + Triangle let go quickly: no View either.
        assert_eq!(seen(&mut g, create, t + Duration::from_millis(500)) & VIEW, 0);
        assert_eq!(seen(&mut g, create | super::super::Y, t + Duration::from_millis(520)) & VIEW, 0);
        assert_eq!(seen(&mut g, 0, t + Duration::from_millis(560)), 0);
        // View + A quickly (a hotkey of View and a button): no replayed View.
        assert_eq!(seen(&mut g, VIEW, t + Duration::from_millis(900)), 0);
        assert_eq!(seen(&mut g, VIEW | super::super::A, t + Duration::from_millis(920)) & VIEW, 0);
        assert_eq!(seen(&mut g, 0, t + Duration::from_millis(950)), 0);
    }

    #[test]
    fn bumpers_then_view_is_a_chord_and_other_buttons_pass() {
        let (mut g, t) = (Gate::default(), Instant::now());
        let bumpers = LEFT_SHOULDER | RIGHT_SHOULDER;
        assert_eq!(seen(&mut g, bumpers, t), bumpers);
        assert_eq!(seen(&mut g, bumpers | VIEW, t + Duration::from_millis(20)), bumpers);
        assert_eq!(seen(&mut g, super::super::A, t + Duration::from_millis(500)), super::super::A);
    }
}
