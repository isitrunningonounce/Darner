//! Which device the player is using (`host_pad = auto`): the keyboard and mouse, or a controller.
//!
//! The native keys take the place of each action's controller button, and the host's pad input is
//! dropped, so a controller does nothing while the keys have the game. The step tells this which
//! device gave input; while the controller is the one in use, the mod's binding lists hold their
//! controller sources again and the host's pad goes through. Any key, mouse button or wheel notch
//! brings the keys back at once.
//!
//! A host may turn keys and the mouse into pad input of its own (a stand-in pad for its start-up
//! screens, a keyboard mode). That is never the controller: pad input only counts once the
//! keyboard and mouse have been quiet for [`QUIET_MS`], longer than such a pad lags behind its key.

use alloc::vec::Vec;

/// Pad input counts as a controller's once the keyboard and mouse were quiet this long.
pub const QUIET_MS: u64 = 400;
/// With the controller in use the mouse must move this many counts within [`WAKE_MS`] to take the
/// game back (a bumped desk doesn't).
pub const WAKE_COUNTS: u32 = 40;
pub const WAKE_MS: u64 = 300;
/// (Darner: with the keyboard and mouse in use, fewer counts than this within [`WAKE_MS`] are a mouse that lies still and trembles. Each such count
/// used to begin the quiet time anew, and a controller's short presses went unheard for as long as it went on.)
pub const STIR_COUNTS: u32 = 12;
/// (Darner: a controller that gives input for so long and is not let in has something in its way: a key that hangs, a program that makes keys of its
/// buttons. The log says what, once.)
pub const KEPT_OUT_MS: u64 = 3000;
/// Without input for so long it begins anew.
const GAP_MS: u64 = 1000;
/// (Darner: or it gave input this many times apart from each other. A player whose pad did nothing tried it with single presses, and no line came.)
const KEPT_OUT_TIMES: u32 = 5;
/// Input after so long without is another time, and after so long it is the first one again.
const APART_MS: u64 = 150;
const FORGOTTEN_MS: u64 = 10_000;

/// (Darner: a key down for so long without a break is no longer a sign of a player at the keyboard, where a controller gives input. One key that hangs
/// used to keep the controller out for as long as the game ran.)
pub const HUNG_MS: u64 = 5000;

/// The keys that are down, each with when it went down.
#[derive(Default)]
pub struct Down(Vec<(u16, u64)>);

impl Down {
    /// `down`: the keys and mouse buttons of this step. Whether one of them went down less than [`HUNG_MS`] ago.
    pub fn step(&mut self, now: u64, down: impl Iterator<Item = u16>) -> bool {
        let mut new: Vec<(u16, u64)> = Vec::new();
        for key in down {
            if new.iter().all(|k| k.0 != key) {
                new.push((key, self.0.iter().find(|k| k.0 == key).map_or(now, |k| k.1)));
            }
        }
        self.0 = new;
        self.0.iter().any(|k| now.saturating_sub(k.1) < HUNG_MS)
    }
}

#[derive(Default)]
pub struct Device {
    /// The controller is the device in use.
    pub pad: bool,
    /// When the keyboard or mouse last gave input.
    kbm_at: u64,
    /// Mouse counts since `wake_from`.
    wake: u32,
    wake_from: u64,
    /// The controller gives input and isn't in use: when that began and when it last did, and whether the log has it.
    out_from: u64,
    out_at: u64,
    out_times: u32,
    told: bool,
}

impl Device {
    /// One step: `keys` a key or mouse button is down (or a wheel notch came), `mouse` the counts
    /// the mouse moved, `pad` the host wrote pad input. Returns whether the device changed.
    pub fn step(&mut self, now: u64, keys: bool, mouse: u32, pad: bool) -> bool {
        let was = self.pad;
        let moved = if mouse == 0 {
            false
        } else {
            if now.saturating_sub(self.wake_from) > WAKE_MS {
                self.wake = 0;
                self.wake_from = now;
            }
            self.wake = self.wake.saturating_add(mouse);
            self.wake >= if self.pad { WAKE_COUNTS } else { STIR_COUNTS }
        };
        if keys || moved {
            self.kbm_at = now;
            self.pad = false;
            // (What comes after a movement is counted by itself.)
            self.wake = 0;
            self.wake_from = now;
        // (Not in a step in which the mouse gave anything: a host may make a stick of that.)
        } else if pad && mouse == 0 && now.saturating_sub(self.kbm_at) >= QUIET_MS {
            self.pad = true;
        }
        if self.pad != was {
            self.wake = 0;
            self.wake_from = now;
        }
        self.pad != was
    }

    /// After [`step`](Self::step): the controller (`pad`: it gave input) has been kept out for [`KEPT_OUT_MS`], or [`KEPT_OUT_TIMES`] times. True once.
    pub fn kept_out(&mut self, now: u64, pad: bool) -> bool {
        if self.pad {
            self.out_times = 0;
            return false;
        }
        if self.told || !pad {
            return false;
        }
        let since = now.saturating_sub(self.out_at);
        if self.out_at == 0 || since > FORGOTTEN_MS {
            self.out_times = 1;
        } else if since > APART_MS {
            self.out_times += 1;
        }
        if self.out_at == 0 || now.saturating_sub(self.out_at) > GAP_MS {
            self.out_from = now;
        }
        self.out_at = now;
        self.told = now.saturating_sub(self.out_from) >= KEPT_OUT_MS || self.out_times >= KEPT_OUT_TIMES;
        self.told
    }

    /// Back to the keyboard and mouse (`host_pad` is no longer `auto`). Returns whether that changed anything.
    pub fn reset(&mut self) -> bool {
        core::mem::take(&mut self.pad)
    }
}

/// Whether pad input the host wrote (`seen`) counts as a controller's: with the game's window in front, and behind another
/// one on a host that gives the game its pads there too (`behind`).
/// (Darner: the Alt of Alt + Tab makes the keyboard the device in use, and the controller was then left out until a click brought the window back.)
pub fn pad_counts(seen: bool, focused: bool, behind: bool) -> bool {
    seen && (focused || behind)
}

/// After the binding lists changed their sources, the game is told to file its input listeners
/// again (the controls' `LISTENERS_STALE`): frames left to tell it in. While the routing is still
/// to be rebuilt the count only runs down (the listeners must be filed after it), then two more.
pub fn relisten_left(left: u8, routing_dirty: bool) -> u8 {
    if routing_dirty { left.saturating_sub(1) } else { left.min(2).saturating_sub(1) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_listeners_are_filed_again_until_the_routing_is_rebuilt() {
        // Dirty for three frames, then rebuilt: told in each of those and in two more.
        let mut left = 30;
        let mut told = 0;
        for dirty in [true, true, true, false, false, false, false] {
            if left != 0 {
                told += 1;
                left = relisten_left(left, dirty);
            }
        }
        assert_eq!(told, 5);
        // A routing that is never rebuilt doesn't keep it going for ever.
        assert_eq!((0..100).fold(30, |l, _| relisten_left(l, true)), 0);
    }

    #[test]
    fn a_controller_takes_over_once_the_keys_are_quiet() {
        let mut d = Device::default();
        assert!(d.step(10_000, false, 0, true));
        assert!(d.pad);
        // No change while it stays in use, with or without input.
        assert!(!d.step(10_016, false, 0, true));
        assert!(!d.step(10_032, false, 0, false));
        assert!(d.pad);
    }

    #[test]
    fn a_key_that_hangs_does_not_keep_the_controller_out() {
        const W: u16 = 0x57;
        const E: u16 = 0x45;
        let (mut d, mut down) = (Device::default(), Down::default());
        let mut step = |now: u64, keys: &[u16], pad: bool| {
            let fresh = down.step(now, keys.iter().copied());
            d.step(now, fresh, 0, pad);
            d.pad
        };
        // Held to drive: the keyboard has the game, and nothing takes it away without a controller.
        assert!((0..1000).all(|i| !step(10_000 + i * 16, &[W], false)));
        // A controller is let in, and stays.
        assert!(step(30_000, &[W], true) && step(30_016, &[W], false));
        // Another key takes the game back at once, for as long as it is held and the quiet time after it.
        assert!(!step(31_000, &[W, E], true) && !step(31_100, &[W, E], true) && !step(31_116, &[W], true));
        assert!(step(31_100 + QUIET_MS, &[W], true));
        // Let go and pressed anew it is a key like any other.
        assert!(step(32_000, &[], false) && !step(32_016, &[W], true));
        // Held for less it keeps the controller out, as before.
        assert!(!step(32_016 + HUNG_MS - 16, &[W], true));
    }

    #[test]
    fn single_presses_that_come_to_nothing_are_told_of_too() {
        let told = |apart: u64, times: u64| {
            let mut d = Device::default();
            // A key hangs all the while; each press of the controller lasts 48 ms.
            (0..times).filter(|n| (0..3).any(|i| {
                let now = 10_000 + n * apart + i * 16;
                d.step(now, true, 0, true);
                d.kept_out(now, true)
            })).collect::<alloc::vec::Vec<_>>()
        };
        assert_eq!(told(1500, 9), [u64::from(KEPT_OUT_TIMES) - 1]);
        // One now and then is none that came to nothing.
        assert!(told(20_000, 30).is_empty());
    }

    #[test]
    fn a_controller_that_is_kept_out_for_long_is_told_of_once() {
        // A key hangs: the controller's input never counts.
        let mut d = Device::default();
        let told: Vec<_> = (0..400).map(|i| 10_000 + i * 16).filter(|&now| !d.step(now, true, 0, true) && d.kept_out(now, true)).collect();
        assert_eq!(told, [10_000 + KEPT_OUT_MS.next_multiple_of(16)]);
        // A few short presses with pauses between them are the stand-in for a key now and then.
        let mut d = Device::default();
        for i in 0..u64::from(KEPT_OUT_TIMES) - 1 {
            let now = 10_000 + i * (GAP_MS + 1);
            d.step(now, true, 0, true);
            assert!(!d.kept_out(now, true) && !d.kept_out(now + 1, false));
        }
        // In use, there is nothing to tell.
        let mut d = Device::default();
        assert!((0..400).all(|i| { d.step(10_000 + i * 16, false, 0, true); !d.kept_out(10_000 + i * 16, true) }) && d.pad);
    }

    #[test]
    fn a_controller_takes_over_behind_another_window_where_the_host_gives_the_game_its_pads() {
        let mut d = Device::default();
        // The controller is in use; Alt + Tab, and another window is in front.
        d.step(10_000, false, 0, pad_counts(true, true, true));
        assert!(d.step(10_100, true, 0, false) && !d.pad);
        assert!(d.step(11_000, false, 0, pad_counts(true, false, true)));
        assert!(d.pad);
        // Another host keeps to its window, and nothing is made of a pad that lies still.
        assert!(!pad_counts(true, false, false) && !pad_counts(false, true, true) && !pad_counts(false, false, true));
    }

    #[test]
    fn pad_input_with_or_right_after_a_key_is_the_hosts_stand_in() {
        let mut d = Device::default();
        // Enter held: the host presses its stand-in pad's A with it.
        assert!(!d.step(10_000, true, 0, true));
        // Let go: the host's pad lags a few frames behind.
        assert!(!d.step(10_016, false, 0, true));
        assert!(!d.step(10_000 + QUIET_MS - 1, false, 0, true));
        assert!(!d.pad);
        // Still pressed long after: a controller.
        assert!(d.step(10_000 + QUIET_MS, false, 0, true));
        assert!(d.pad);
    }

    #[test]
    fn a_host_that_makes_a_stick_of_the_mouse_never_looks_like_a_controller() {
        let mut d = Device::default();
        for i in 0..200 {
            assert!(!d.step(10_000 + i * 16, false, 3, true));
        }
        assert!(!d.pad);
    }

    #[test]
    fn a_mouse_that_trembles_where_it_lies_does_not_keep_the_controller_out() {
        let mut d = Device::default();
        // The mouse was in use, and lies still but for a count every tenth of a second.
        assert!(!d.step(10_000, false, 60, false));
        for i in 1..=5 {
            assert!(!d.step(10_000 + i * 100, false, 1, false));
        }
        // A short press between two of them.
        assert!(d.step(10_516, false, 0, true));
        assert!(d.pad);
        // Moved by a hand it still keeps the controller waiting.
        let mut d = Device::default();
        assert!(!d.step(10_000, false, STIR_COUNTS, false));
        assert!(!d.step(10_016, false, 0, true));
        assert!(!d.pad);
    }

    #[test]
    fn a_key_takes_the_game_back_at_once() {
        let mut d = Device { pad: true, ..Device::default() };
        assert!(d.step(10_000, true, 0, true));
        assert!(!d.pad);
        // The controller needs the quiet time again.
        assert!(!d.step(10_016, false, 0, true));
        assert!(d.step(10_000 + QUIET_MS, false, 0, true));
    }

    #[test]
    fn the_mouse_takes_the_game_back_when_moved_not_when_bumped() {
        let mut d = Device { pad: true, ..Device::default() };
        // A bump: a few counts, then nothing.
        assert!(!d.step(10_000, false, 6, false));
        assert!(!d.step(10_016, false, 5, false));
        assert!(d.pad);
        // Another bump much later starts from nothing.
        assert!(!d.step(10_000 + WAKE_MS + 100, false, WAKE_COUNTS - 1, false));
        assert!(d.pad);
        // Moved on purpose.
        assert!(d.step(10_000 + WAKE_MS + 116, false, 12, false));
        assert!(!d.pad);
    }

    #[test]
    fn reset_goes_back_to_the_keys() {
        let mut d = Device { pad: true, ..Device::default() };
        assert!(d.reset());
        assert!(!d.pad);
        assert!(!d.reset());
    }
}
