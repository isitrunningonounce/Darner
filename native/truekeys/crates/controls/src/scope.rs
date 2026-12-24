//! The mouse wheel as a scope's / the binoculars' zoom. The game zooms for as long as the key is
//! down, so notches played one at a time (a press, then a gap) zoom in jerks. Here each notch adds
//! its time to one press instead: a spin of the wheel is one smooth zoom.

/// The most zoom that waits (in notches): a long spin stops soon after the wheel does.
const NOTCHES_MAX: u64 = 4;

/// Whether `action` is a zoom step (the [native] keys the wheel presses).
pub fn is_zoom(action: &str) -> bool {
    action.starts_with("SNIPER_ZOOM_")
}

// The helicopter observation sequence keeps the passenger bindings. Its
// binoculars read both secondary zoom controls and TAG_TARGET together.
const ZOOM_IN: usize = 0x052;
const ZOOM_OUT: usize = 0x053;
const TAG_TARGET: usize = 0x055;

pub fn watches_action(id: usize) -> bool {
    matches!(id, ZOOM_IN | ZOOM_OUT | TAG_TARGET)
}

pub fn binocular_keys(cfg: &crate::config::Config, chain: &[usize], read: impl Fn(usize, u32) -> bool) -> Option<[u16; 2]> {
    if ![ZOOM_IN, ZOOM_OUT, TAG_TARGET].into_iter().all(|id| read(id, 5)) {
        return None;
    }
    cfg.binocular_keys(chain)
}

/// Which way the zoom runs, and until when (ms).
#[derive(Clone, Copy, Default)]
pub struct Zoom {
    inward: bool,
    until: u64,
}

impl Zoom {
    /// One frame: the wheel's scroll since the last (120 a notch, + up; less from a high-resolution
    /// wheel) and how long a notch zooms. Some(in?) while the key is to be down.
    pub fn step(&mut self, now: u64, delta: i32, notch_ms: u64) -> Option<bool> {
        if delta != 0 {
            let inward = delta > 0;
            // The other way round: what was still to come is dropped.
            let from = if inward == self.inward { self.until.max(now) } else { now };
            let more = u64::from(delta.unsigned_abs()) * notch_ms / 120;
            *self = Zoom { inward, until: (from + more).min(now + NOTCHES_MAX * notch_ms) };
        }
        (now < self.until).then_some(self.inward)
    }

    /// Moves what is still to come `ms` later (the zoom waits while another key taps first).
    pub fn delay(&mut self, ms: u64) {
        self.until += ms;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spin_is_one_press() {
        let mut z = Zoom::default();
        assert_eq!(z.step(1000, 0, 120), None);
        // One notch: one press of its length.
        assert_eq!(z.step(1000, 120, 120), Some(true));
        assert_eq!(z.step(1119, 0, 120), Some(true));
        assert_eq!(z.step(1120, 0, 120), None);
        // Notches 100 ms apart: no gap between them.
        let mut z = Zoom::default();
        for now in (2000..2500).step_by(10) {
            let delta = if now % 100 == 0 { -120 } else { 0 };
            assert_eq!(z.step(now, delta, 120), Some(false), "at {now}");
        }
    }

    #[test]
    fn turning_back_acts_at_once_and_a_long_spin_ends_soon() {
        let mut z = Zoom::default();
        z.step(1000, 120 * 50, 120);
        assert_eq!(z.step(1000 + 4 * 120 - 1, 0, 120), Some(true));
        assert_eq!(z.step(1000 + 4 * 120, 0, 120), None);
        z.step(2000, 360, 120);
        assert_eq!(z.step(2010, -120, 120), Some(false));
        assert_eq!(z.step(2130, 0, 120), None);
    }

    #[test]
    fn a_high_resolution_wheel_zooms_by_parts_of_a_notch() {
        let mut z = Zoom::default();
        assert_eq!(z.step(1000, 30, 120), Some(true));
        assert_eq!(z.step(1030, 0, 120), None);
    }

    #[test]
    fn a_delay_keeps_the_whole_zoom() {
        let mut z = Zoom::default();
        assert_eq!(z.step(1000, 120, 120), Some(true));
        z.delay(100);
        assert_eq!(z.step(1219, 0, 120), Some(true));
        assert_eq!(z.step(1220, 0, 120), None);
    }

    #[test]
    fn passenger_binoculars_require_both_zoom_reads_and_tagging() {
        let (cfg, _) = crate::config::Config::parse(include_str!("../../../config/truekeys.ini"));
        let chain = cfg.chain("passenger", false);
        assert_eq!(binocular_keys(&cfg, &chain, |id, _| watches_action(id)), Some([0x80, 0x81]));
        for missing in [ZOOM_IN, ZOOM_OUT, TAG_TARGET] {
            assert_eq!(binocular_keys(&cfg, &chain, |id, _| id != missing), None);
        }
    }

    #[test]
    fn passenger_binoculars_keep_custom_wheels_and_follow_spare_keys() {
        let text = "[native]\nF15 = SNIPER_ZOOM_IN_SECONDARY\nF16 = SNIPER_ZOOM_OUT_SECONDARY\n[vehicle]\nWheelUp = VEH_SELECT_PREV_WEAPON\nWheelDown = VEH_SELECT_NEXT_WEAPON\n[passenger : vehicle]\n";
        let keys = |s: &str| {
            let (cfg, notes) = crate::config::Config::parse(s);
            assert!(notes.is_empty(), "{notes:?}");
            binocular_keys(&cfg, &cfg.chain("passenger", false), |_, _| true)
        };
        assert_eq!(keys(text), Some([0x7E, 0x7F]));
        for line in ["WheelUp =\n", "WheelDown = key:F18\n", "WheelUp = VEH_SELECT_PREV_WEAPON\n"] {
            assert_eq!(keys(&alloc::format!("{text}{line}")), None);
        }
        for changed in ["tap:VEH_SELECT_PREV_WEAPON", "VEH_SELECT_PREV_WEAPON JUMP", "JUMP"] {
            assert_eq!(keys(&text.replace("VEH_SELECT_PREV_WEAPON", changed)), None);
        }
        assert_eq!(keys(&text.replace("F16", "F15")), None);
        assert_eq!(keys(&text.replace("F15", "Z")), None);
        assert_eq!(keys(&text.replace("IN_SECONDARY", "IN_SECONDARY JUMP")), None);
    }
}
