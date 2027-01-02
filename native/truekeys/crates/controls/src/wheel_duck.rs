//! Crouching and dropping what the weapon wheel points at are natively on one key (LCtrl), and the game drops it once the wheel closes: the same press
//! made the character crouch then. Crouching is out while the wheel is open, and after it until that press is over.
use crate::config::Config;

pub const DUCK: usize = 0x047;
const DROP: &str = "HUD_QUICK_SELECT_DROP_TARGET";
/// How long crouching stays out after the press and the wheel, in milliseconds (the game looks at the last moments of a key too).
const AFTER: u64 = 300;

/// The key that does both, if one does.
fn shared(cfg: &Config) -> Option<u16> {
    let has = |action: &str, key: u16| cfg.keybind.iter().any(|(name, k)| name == action && *k == key);
    cfg.keybind.iter().filter(|(name, _)| name == "DUCK").map(|&(_, key)| key).find(|&key| has(DROP, key))
}

#[derive(Default)]
pub struct WheelDuck {
    /// The key went down with the wheel open and has not come up since.
    pressed: bool,
    until: u64,
}

impl WheelDuck {
    /// Whether the game is not to see crouching now.
    pub fn step(&mut self, cfg: &Config, wheel: bool, held: &[u16], now: u64) -> bool {
        let Some(key) = shared(cfg) else {
            *self = Self::default();
            return false;
        };
        self.pressed = held.contains(&key) && (wheel || self.pressed);
        if self.pressed {
            self.until = now + AFTER;
        }
        // (Pressed and let go while it is open, it is still dropped when the wheel closes.)
        if wheel && self.until != 0 {
            self.until = now + AFTER;
        }
        let out = wheel || now < self.until;
        if !out {
            self.until = 0;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::key_code;

    fn usual() -> Config {
        Config::parse(include_str!("../../../config/truekeys.ini")).0
    }

    #[test]
    fn a_drop_in_the_wheel_is_no_crouch() {
        let (cfg, ctrl) = (usual(), key_code("LCtrl").unwrap());
        let mut w = WheelDuck::default();
        // Without the wheel the key crouches.
        assert!(!w.step(&cfg, false, &[ctrl], 1000) && !w.step(&cfg, false, &[], 1010));
        // Held until after the wheel has closed: nothing until it is up, and a moment after.
        assert!(w.step(&cfg, true, &[], 2000) && w.step(&cfg, true, &[ctrl], 2010));
        assert!(w.step(&cfg, false, &[ctrl], 2020) && w.step(&cfg, false, &[ctrl], 9000));
        assert!(w.step(&cfg, false, &[], 9010) && !w.step(&cfg, false, &[], 9300));
        assert!(!w.step(&cfg, false, &[ctrl], 9400));
        // Up again before the wheel closes, which may be long after.
        let mut w = WheelDuck::default();
        assert!(w.step(&cfg, true, &[ctrl], 1000) && w.step(&cfg, true, &[], 1010) && w.step(&cfg, true, &[], 5000));
        assert!(w.step(&cfg, false, &[], 5010) && !w.step(&cfg, false, &[ctrl], 5300));
    }

    #[test]
    fn the_wheel_alone_keeps_nobody_from_crouching_after_it() {
        let (cfg, ctrl) = (usual(), key_code("LCtrl").unwrap());
        let mut w = WheelDuck::default();
        assert!(w.step(&cfg, true, &[], 1000) && !w.step(&cfg, false, &[ctrl], 1010));
    }

    #[test]
    fn who_has_them_on_two_keys_is_left_alone() {
        let mut cfg = usual();
        let other = key_code("B").unwrap();
        cfg.keybind.iter_mut().filter(|(name, _)| name == DROP).for_each(|(_, key)| *key = other);
        assert!(!WheelDuck::default().step(&cfg, true, &[key_code("LCtrl").unwrap()], 1000));
    }
}
