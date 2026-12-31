//! In the supported game the car horn doubles as the boost button under
//! throttle. The native boost binding is already configurable. Give the two
//! readings separate jobs, without touching the pad or vehicle state.
use crate::config::{Config, HostPad, What};
use core::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub struct Route(bool);

impl Route {
    pub fn new(cfg: &Config) -> Self {
        const BOOST: &str = "VEH_CAR_BOOST";
        const HORN: &str = "VEH_HORN";
        if cfg.host_pad == HostPad::Keep {
            return Self(false);
        }
        // Check the effective car profile, including a key that reaches
        // both actions via an alias or a direct action in the same layer.
        let chain = cfg.chain("car", false);
        let keys = |name: &str| {
            cfg.keybind
                .iter()
                .filter_map(|(a, code)| (a == name).then_some(*code))
                .collect::<alloc::vec::Vec<_>>()
        };
        let (boost, horn) = (keys(BOOST), keys(HORN));
        let mut bound = false;
        for code in cfg.keys() {
            let targets = cfg.lookup(&chain, code).unwrap_or_default();
            let sends = |action: &str, native: &[u16]| {
                native.contains(&code) || targets.iter().any(|t| match &t.what {
                    What::Key(key) => native.contains(key),
                    What::Action(name, _, _) => name == action,
                    _ => false,
                })
            };
            if sends(BOOST, &boost) {
                if sends(HORN, &horn) {
                    return Self(false);
                }
                bound = true;
            }
        }
        Self(bound)
    }

    pub fn active(&self, state: &str, keyboard: bool) -> bool {
        self.0 && keyboard && state == "car"
    }
}

// One vehicle update selects the horn, optionally checks the previous
// horn flag under throttle, then packs the boost control. Some updates
// skip the last step. Never reuse the previous result on a later update
// or hand it to another thread. No pointers or input history are kept.
pub struct Query(AtomicU64);

impl Query {
    pub const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    pub fn begin(&self, thread: u32, local_car: bool) {
        self.0.store(
            if local_car {
                u64::from(thread) << 32
            } else {
                0
            },
            Ordering::Relaxed,
        );
    }

    pub fn selected(&self, thread: u32) -> bool {
        thread != 0 && self.0.load(Ordering::Relaxed) == u64::from(thread) << 32
    }

    pub fn arm(&self, thread: u32, held: bool) -> bool {
        let owner = u64::from(thread) << 32;
        thread != 0
            && self
                .0
                .compare_exchange(
                    owner,
                    owner | 1 | (u64::from(held) << 1),
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                )
                .is_ok()
    }

    pub fn take(&self, thread: u32) -> Option<bool> {
        let pending = self.0.load(Ordering::Relaxed);
        if pending >> 32 != u64::from(thread) || pending & 1 == 0 {
            return None;
        }
        self.0
            .compare_exchange(pending, 0, Ordering::Relaxed, Ordering::Relaxed)
            .ok()
            .map(|value| value & 2 != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_remaps_and_hands_control_back() {
        let (cfg, notes) = Config::parse(
            "[options]\nhost_pad = auto\n[native]\nJ = VEH_CAR_BOOST\nK = VEH_HORN\n",
        );
        assert!(notes.is_empty(), "{notes:?}");
        let route = Route::new(&cfg);
        assert!(route.active("car", true));
        assert!(!route.active("car", false));
        for state in [
            "foot",
            "passenger",
            "menu",
            "vehicle",
            "motorbike",
            "bicycle",
            "boat",
            "plane",
            "heli",
        ] {
            assert!(!route.active(state, true));
        }
    }

    #[test]
    fn respects_custom_car_layers_and_missing_bindings() {
        for (profile, expected) in [
            ("[native]\nZ = VEH_HORN\n", false),
            (
                "[options]\nhost_pad = keep\n[native]\nJ = VEH_CAR_BOOST\n",
                false,
            ),
            ("[native]\nJ = VEH_HORN VEH_CAR_BOOST\n", false),
            ("[foot]\nJ = VEH_CAR_BOOST\n[car]\n", false),
            ("[vehicle]\nJ = VEH_CAR_BOOST\n[car : vehicle]\n", true),
            (
                "[vehicle]\nJ = VEH_CAR_BOOST\n[car : vehicle]\nJ =\n",
                false,
            ),
        ] {
            let (cfg, notes) = Config::parse(profile);
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(Route::new(&cfg).active("car", true), expected, "{profile}");
        }
    }

    #[test]
    fn aliases_and_direct_actions_cannot_split_a_shared_key() {
        let preset = include_str!("../../../config/truekeys.ini");
        // (Darner: its own file has the horn with the boost, which is the way before this one and still works.)
        let preset = preset.replace("B = VEH_CAR_BOOST VEH_HORN", "B = VEH_CAR_BOOST");
        let boost = "B = VEH_CAR_BOOST";
        let remapped = preset.replace(boost, "Z = VEH_CAR_BOOST");
        let independent = Config::parse(&remapped).0;
        assert!(Route::new(&independent).active("car", true));
        for extra in [
            "[car : vehicle]\nG = key:Z",
            "[car : vehicle]\nZ = key:G",
            "[car : vehicle]\nF6 = key:Z key:G",
            "[car : vehicle]\nG = VEH_CAR_BOOST",
            "[car : vehicle]\nZ = VEH_HORN",
            "[native]\nG = VEH_CAR_BOOST",
            "[native]\nZ = VEH_HORN",
        ] {
            let (cfg, notes) = Config::parse(&alloc::format!("{remapped}\n{extra}\n"));
            assert!(notes.is_empty(), "{notes:?}");
            assert!(!Route::new(&cfg).active("car", true), "{extra}");
        }
        let direct = Config::parse("[native]\nZ = VEH_HORN\n[car]\nZ = VEH_CAR_BOOST\n").0;
        assert!(!Route::new(&direct).active("car", true));
    }

    #[test]
    fn only_this_drivers_eligible_query_replaces_the_shared_button() {
        let q = Query::new();
        q.begin(1, false);
        assert!(!q.arm(1, true));
        q.begin(1, true);
        assert!(q.selected(1));
        assert_eq!(q.take(1), None); // no throttle or no boost installed
        assert!(!q.arm(2, true));
        assert!(q.arm(1, true));
        assert_eq!(q.take(2), None);
        assert_eq!(q.take(1), Some(true));
        assert_eq!(q.take(1), None);
        q.begin(1, true);
        assert!(q.arm(1, false));
        assert_eq!(q.take(1), Some(false)); // horn only
        q.begin(1, true);
        assert!(q.arm(1, true));
        q.begin(1, true); // skipped a prior writer
        assert_eq!(q.take(1), None);
        q.begin(0, true);
        assert!(!q.selected(0));
        assert!(!q.arm(0, true));
    }
}
