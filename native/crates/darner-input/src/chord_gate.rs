//! The combinations that open and close the menu: View and Menu, or both shoulders and View (a PlayStation pad's Create is View here).
//!
//! They begin with a button that alone opens the map or pauses the game. One of those pressed alone waits a moment: if the combination comes, the
//! game never sees it, and otherwise it gets the press late (a tap too, held long enough to count). From Darner's `chord_gate.rs`.

use std::time::{Duration, Instant};

use crate::hotkeys::CREATE;
use crate::pad::{LEFT_SHOULDER, MENU, PadState, RIGHT_SHOULDER, VIEW};

/// How long View or Menu alone waits for the rest.
const WAIT: Duration = Duration::from_millis(120);
/// How long the game sees a tap that ended while it waited.
const TAP: Duration = Duration::from_millis(60);

fn starters(buttons: u32) -> u32 {
    buttons & MENU | if buttons & (VIEW | CREATE) != 0 { VIEW } else { 0 }
}

fn chord(buttons: u32) -> bool {
    const BUMPERS: u32 = LEFT_SHOULDER | RIGHT_SHOULDER | VIEW;
    let b = buttons | starters(buttons);
    b & (VIEW | MENU) == VIEW | MENU || b & BUMPERS == BUMPERS
}

#[derive(Clone, Copy, Default)]
pub(crate) enum Gate {
    #[default]
    Idle,
    /// Kept from the game since then. `seen`: the game's own among them (Create is not); `mixed`: another button went down meanwhile.
    Waiting { since: Instant, seen: u32, base: u32, mixed: bool },
    /// Let go while it waited: the game sees these until then.
    Tap { until: Instant, bits: u32 },
    /// It waited long enough: the game sees the buttons as they are.
    Passed,
    /// The combination: what began it stays from the game until all of it is up.
    Chord,
}

impl Gate {
    /// One reading of the pad, which becomes what the game may see. True: the combination was just made.
    pub(crate) fn step(&mut self, pad: &mut PadState, now: Instant) -> bool {
        let held = starters(pad.buttons);
        let real = pad.buttons & (VIEW | MENU);
        let was_chord = matches!(self, Self::Chord);
        *self = match *self {
            _ if chord(pad.buttons) => Self::Chord,
            Self::Chord if held != 0 => Self::Chord,
            Self::Idle | Self::Tap { .. } if held != 0 => Self::Waiting { since: now, seen: real, base: pad.buttons, mixed: false },
            Self::Tap { until, bits } if now < until => Self::Tap { until, bits },
            Self::Chord | Self::Idle | Self::Tap { .. } => Self::Idle,
            // (With another button in between it was a combination of the player's: a View after it would open the map.)
            Self::Waiting { seen, mixed, .. } if held == 0 => {
                if seen == 0 || mixed { Self::Idle } else { Self::Tap { until: now + TAP, bits: seen } }
            }
            Self::Waiting { since, .. } if now.duration_since(since) >= WAIT => Self::Passed,
            Self::Waiting { since, seen, base, mixed } => {
                let another = pad.buttons & !base & !(VIEW | MENU | CREATE) != 0;
                Self::Waiting { since, seen: seen | real, base, mixed: mixed || another }
            }
            Self::Passed if held != 0 => Self::Passed,
            Self::Passed => Self::Idle,
        };
        match *self {
            Self::Waiting { .. } | Self::Chord => pad.buttons &= !(VIEW | MENU),
            Self::Tap { bits, .. } => pad.buttons |= bits,
            Self::Idle | Self::Passed => {}
        }
        !was_chord && matches!(self, Self::Chord)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::TOUCHPAD;
    use crate::pad::{A, Y};

    /// What the game sees of `buttons` at so many milliseconds, and whether that made the combination.
    fn all<const N: usize>(at: [(u64, u32); N]) -> [(u32, bool); N] {
        let (mut gate, begin) = (Gate::default(), Instant::now());
        at.map(|(ms, buttons)| {
            let mut pad = PadState { buttons, ..PadState::REST };
            let made = gate.step(&mut pad, begin + Duration::from_millis(ms));
            (pad.buttons, made)
        })
    }

    #[test]
    fn view_then_menu_counts_once_and_never_reaches_the_game() {
        let got = all([(0, VIEW), (40, VIEW), (80, VIEW | MENU), (90, VIEW | MENU), (400, VIEW), (420, 0), (440, 0)]);
        assert_eq!(got, [(0, false), (0, false), (0, true), (0, false), (0, false), (0, false), (0, false)]);
        assert_eq!(all([(0, CREATE), (300, CREATE | MENU)]), [(CREATE, false), (CREATE, true)]);
        const BUMPERS: u32 = LEFT_SHOULDER | RIGHT_SHOULDER;
        assert_eq!(all([(0, BUMPERS), (20, BUMPERS | VIEW), (500, A)]), [(BUMPERS, false), (BUMPERS, true), (A, false)]);
    }

    #[test]
    fn one_alone_reaches_the_game_late() {
        assert_eq!(all([(0, MENU), (130, MENU), (300, MENU), (320, 0)]).map(|(b, _)| b), [0, MENU, MENU, 0]);
        assert_eq!(all([(0, VIEW), (30, 0), (60, 0), (100, 0)]).map(|(b, _)| b), [0, VIEW, VIEW, 0]);
    }

    #[test]
    fn a_quick_combination_of_the_players_opens_no_map() {
        let seen = |second| all([(0, CREATE), (30, second), (60, 0), (90, 0)]).map(|(b, _)| b & VIEW);
        assert_eq!([seen(CREATE | TOUCHPAD), seen(CREATE | Y)], [[0; 4]; 2]);
        assert_eq!(all([(0, VIEW), (20, VIEW | A), (50, 0)]).map(|(b, _)| b & VIEW), [0; 3]);
    }
}
