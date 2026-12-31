//! Overlay mode (`[options] overlay_key`): for another mod's window drawn over the game. The game
//! still counts as in play then, so the cursor stays pinned to the centre (confine.rs) and clicks
//! and keys act behind the overlay. While the mode is on the cursor is out and free in the window,
//! and the game reads every action as let go. The overlay's own keyboard and mouse reads aren't
//! touched: only what the game reads from its actions is.

use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

static ON: AtomicBool = AtomicBool::new(false);

#[inline]
pub fn on() -> bool {
    ON.load(Relaxed)
}

/// Own the complete toggle press, including a hold that crosses a settings reload.
#[derive(Default)]
pub struct Switch {
    pressed: Option<u16>,
    on: bool,
}

impl Switch {
    // On the closing edge the same button could otherwise reach both its
    // gameplay alias and the game's own native action on every held frame.
    fn active(&self) -> bool {
        self.on || self.pressed.is_some()
    }

    /// Losing focus is not a release. Wait for a sample of the original key.
    pub fn step(&mut self, key: Option<u16>, focused: bool, down: impl Fn(u16) -> bool) -> Option<bool> {
        let was = self.active();
        if key.is_none() {
            self.on = false;
        }
        if focused {
            if let Some(code) = self.pressed {
                if !down(code) {
                    self.pressed = None;
                }
            } else if let Some(code) = key.filter(|&code| down(code)) {
                self.on = !self.on;
                self.pressed = Some(code);
            }
        }
        let active = self.active();
        (active != was).then_some(active)
    }

    /// Only accept a buffered exit press after the opening press has been released.
    pub fn exit_key(&self, key: Option<u16>) -> Option<u16> {
        key.filter(|&code| self.on && self.pressed.is_none() && code < crate::config::WHEEL_UP)
    }

    /// Makes the state what the hooks see.
    pub fn publish(&self) {
        ON.store(self.active(), Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::key_code;

    #[test]
    fn one_change_per_press() {
        for name in ["Mouse1", "Mouse5", "F6", "PageDown"] {
            let mut s = Switch::default();
            let key = key_code(name);
            for _ in 0..3 {
                assert_eq!(s.step(key, true, |_| false), None);
                assert_eq!(s.step(key, true, |_| true), Some(true));
                assert_eq!(s.step(key, true, |_| true), None);
                assert_eq!(s.step(key, true, |_| false), None);
                for _ in 0..10 {
                    assert_eq!(s.step(key, true, |_| true), None);
                    assert!(s.active());
                }
                assert_eq!(s.step(key, true, |_| false), Some(false));
                assert!(!s.active());
            }
        }
    }

    #[test]
    fn the_exit_listener_never_reuses_the_open_or_close_press() {
        let key = key_code("Mouse1");
        let mut s = Switch::default();
        for _ in 0..8 {
            assert_eq!(s.exit_key(key), None);
            assert_eq!(s.step(key, true, |_| true), Some(true));
            assert_eq!(s.exit_key(key), None);
            assert_eq!(s.step(key, true, |_| false), None);
            assert_eq!(s.exit_key(key), key);
            assert_eq!(s.step(key, true, |_| true), None);
            assert_eq!(s.exit_key(key), None);
            assert_eq!(s.step(key, true, |_| false), Some(false));
        }
    }

    #[test]
    fn taking_the_key_away_turns_it_off() {
        let mut s = Switch::default();
        s.step(key_code("F6"), true, |_| true);
        assert_eq!(s.step(None, true, |_| false), Some(false));
        assert_eq!(s.step(None, true, |_| panic!("no key to poll")), None);
    }

    #[test]
    fn closing_press_survives_focus_loss_and_live_remapping() {
        let click = key_code("Mouse1").unwrap();
        for next in [None, key_code("F6"), Some(click)] {
            let mut s = Switch::default();
            for down in [true, false, true] {
                s.step(Some(click), true, |_| down);
            }
            assert_eq!(s.step(next, false, |_| panic!("unfocused")), None);
            assert_eq!(s.step(next, true, |code| code == click), None);
            assert!(s.active());
            assert_eq!(s.step(next, true, |_| false), Some(false));
            if next != Some(click) {
                assert_eq!(s.step(next, true, |code| code == click), None);
                assert!(!s.active());
            }
        }
    }
}
