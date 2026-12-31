//! The chapter 5 grate asks for both a movement axis and a separate cut button.
//! Only consult read stamps after the pair of prompts appears. Never infer
//! the scene from physical A/D or a click (bindings may have been edited).
pub const MOVE: usize = 0x041;
// F23 drives unarmed melee. Use a key no keyboard has as an internal event, and
// only when free. The player still uses the configured on-foot directions.
// (Darner: not F24, which holds the parachute's smoke and the grapple's blows.)
pub const SOURCE: u16 = 0x97;
pub fn available(cfg: &crate::config::Config, keys: &[u16]) -> bool {
    !keys.contains(&SOURCE) && !cfg.sections.iter().flat_map(|s| &s.binds).any(|(_, ts)| {
        ts.iter().any(|t| matches!(t.what, crate::config::What::Key(SOURCE)))
    })
}
// The HUD often only builds one pair of labels for BOTH rows. Keep checking
// for the second row through the intervening animation. Do not keep sending.
const ROW_CHANGE: u32 = 420;
const ATTACK: usize = 0x033;
const TRIGGER: usize = 0x098;
const ENTER: usize = 0x032;
const NORMAL_CAMERA: usize = 0x001;
pub fn watches(id: usize) -> bool {
    matches!(id, MOVE | ATTACK | TRIGGER | ENTER | NORMAL_CAMERA)
}

#[derive(Default)]
pub struct Grate {
    pub active: bool,
    x: f32,
    pub watching: bool,
    pub available: bool,
    pub mapped: bool,
    sent: f32,
    last_scene: Option<u32>,
}

impl Grate {
    pub fn step(
        &mut self,
        frame: u32,
        pair: (u32, u32),
        eligible: bool,
        input: f32,
        read: impl Fn(usize, u32) -> bool,
    ) -> bool {
        let fresh = |t: u32| t != 0 && frame.wrapping_sub(t) <= 120;
        let appeared = fresh(pair.0) && fresh(pair.1) && pair.0.abs_diff(pair.1) <= 12;
        // Rebuilding the action routing briefly polls unrelated controls.
        // Stay armed through that, but send neutral on the very first bad sample.
        let during_cut = self.last_scene.is_some_and(|n| frame.wrapping_sub(n) <= ROW_CHANGE);
        let check = appeared || during_cut;
        let scene = check
            && read(TRIGGER, 10)
            && read(MOVE, 10)
            && read(ATTACK, 10)
            && !read(ENTER, 5)
            && !read(NORMAL_CAMERA, 5);
        if scene {
            self.last_scene = Some(frame);
        }
        self.watching = check;
        self.active = eligible && scene;
        self.x = if self.active && input.is_finite() {
            input.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        self.watching
    }

    pub fn transition(&mut self, attached: bool) -> Option<f32> {
        let x = if attached && self.mapped && self.active {
            self.x
        } else {
            0.0
        };
        if self.sent == x {
            return None;
        }
        self.sent = if self.sent * x < 0.0 { 0.0 } else { x };
        Some(self.sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn seen(id: usize, _: u32) -> bool {
        matches!(id, TRIGGER | MOVE | ATTACK)
    }
    #[test]
    fn the_internal_key_must_be_free_in_all_layers_and_aliases() {
        use crate::config::Config;
        let ini = include_str!("../../../config/truekeys.ini");
        let cfg = Config::parse(ini).0;
        assert!(available(&cfg, &cfg.keys()));
        let melee = Config::parse("[native]\nF23 = MELEE_ATTACK\n[melee]\nMouse1 = key:F23").0;
        assert!(available(&melee, &melee.keys()));
        assert!(!available(&cfg, &[SOURCE]), "a player's own binding of it");
    }
    #[test]
    fn physical_keys_are_not_assumed_and_release_is_neutral() {
        let mut g = Grate::default();
        for (a, d, x) in [
            (true, false, -1.0),
            (false, true, 1.0),
            (true, true, 0.0),
            (false, false, 0.0),
        ] {
            g.step(115, (107, 108), true, (d as i8 - a as i8) as f32, seen);
            assert_eq!(g.x, x);
        }
        for frame in 116..1500 {
            assert!(g.step(frame, (107, 108), true, 0.0, seen));
        }
        assert!(g.step(1500, (107, 108), true, -0.4, seen));
        assert_eq!(g.x, -0.4);
        g.step(1501, (107, 108), false, 1.0, seen);
        assert_eq!(g.x, 0.0);
        assert!(g.step(1502, (107, 108), true, 1.0, |_, _| false));
        assert!(!g.active);
        // A row change takes longer than 45 frames at 60 Hz. The title
        // leaves the old hints on screen, so no new timestamps are delivered.
        assert!(g.step(1701, (107, 108), true, 1.0, |_, _| false));
        assert!(!g.active);
        assert_eq!(g.x, 0.0);
        assert!(g.step(1702, (107, 108), true, 1.0, seen));
        assert!(g.active);
        assert_eq!(g.x, 1.0);
        assert!(!g.step(1703 + ROW_CHANGE, (107, 108), true, 1.0, |_, _| false));
        assert_eq!(g.x, 0.0);
        g.step(1704 + ROW_CHANGE, (107, 108), true, 1.0, seen);
        assert_eq!(g.x, 0.0);
    }
    #[test]
    fn expired_pair_cannot_rearm_after_skipped_frames_or_an_unrelated_menu() {
        let mut g = Grate::default();
        assert!(g.step(10, (9, 10), true, 1.0, seen));
        assert!(!g.step(11 + ROW_CHANGE, (9, 10), true, 1.0, seen));
        assert!(!g.active);
        assert!(!g.step(12 + ROW_CHANGE, (9, 10), true, f32::NAN, |_, _| panic!("cold path")));
        assert_eq!(g.x, 0.0);
    }

    #[test]
    fn release_on_overlay_or_shared_turn_and_no_repeat() {
        let mut g = Grate::default();
        g.step(105, (104, 104), true, -1.0, seen);
        assert_eq!(g.transition(true), None);
        g.mapped = true;
        assert_eq!(g.transition(true), Some(-1.0));
        assert_eq!(g.transition(true), None);
        g.step(108, (104, 104), true, 1.0, seen);
        assert_eq!(g.transition(true), Some(0.0));
        assert_eq!(g.transition(true), Some(1.0));
        g.step(110, (104, 104), false, 1.0, seen);
        assert_eq!(g.transition(true), Some(0.0));
        assert_eq!(g.transition(true), None);
        g.step(111, (104, 104), true, -1.0, seen);
        assert_eq!(g.transition(true), Some(-1.0));
        assert_eq!(g.transition(false), Some(0.0));
    }
    #[test]
    fn no_guess_on_single_prompt_free_roam_or_other_trigger_actions() {
        for pair in [(0, 0), (0, 100), (100, 0), (90, 110)] {
            let mut g = Grate::default();
            assert!(!g.step(112, pair, true, -1.0, seen));
            assert_eq!(g.x, 0.0);
        }
        for missing in [MOVE, ATTACK, TRIGGER, ENTER, NORMAL_CAMERA] {
            assert!(watches(missing));
            let mut g = Grate::default();
            g.step(102, (99, 100), true, -1.0, |id, n| {
                seen(id, n) ^ (id == missing)
            });
            assert_eq!(g.x, 0.0);
        }
    }
}
