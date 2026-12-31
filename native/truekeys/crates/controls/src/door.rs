//! Locked doors ask for MELEE_ATTACK_HOLD_ON. The native punch binding also
//! fires attack/draw and the other punch actions. At a stationary break-in
//! prompt the group can be ignored, while the single action works (#192, #243).
use crate::config::{Config, What};
use crate::interaction::Presses;

pub const HOLD: usize = 0x134;
const PUNCH: usize = 0x135;
const STRAFE: usize = 0x133;
const INTERACT: usize = 0x2a5;

pub fn watches(id: usize) -> bool {
    matches!(id, HOLD | PUNCH | STRAFE | INTERACT)
}

/// A standalone HUD token, never one component of a combination.
pub fn hint_token(token: &str) -> bool {
    !token.contains(',') && crate::interaction::token_id(token) == Some(0xc70bfbb8)
}

/// The physical key, plus the native source it would normally press.
pub type Source = (u16, u16);

/// Follow the existing punch binding, including a remapped [melee] key.
/// Explicit tap/hold macros or a higher-priority binding keep their own timing.
pub fn source(cfg: &Config, chain: &[usize], key: u16, presses: &Presses) -> Option<Source> {
    let native = cfg.keybind.iter().find(|(name, _)| name == "MELEE_ATTACK_HOLD_ON")?.1;
    // A native interaction can already own the same button (#214).
    // (Darner: the same click also carries the grapple's blows, on a key of their own.)
    let grapple = cfg.keybind.iter().find(|(name, _)| name == "MELEE_GRAPPLE_ATTACK_HOLD_ON").map(|b| b.1);
    let plain = |t: &crate::config::Target| !t.tap && !t.hold && !t.short && !t.toggle;
    let part = |t: &crate::config::Target| plain(t) && (t.what == What::Key(native) || grapple.is_some_and(|g| t.what == What::Key(g)));
    match presses.lookup(cfg, chain, key) {
        Some(ts) if ts.iter().all(part) && ts.iter().any(|t| t.what == What::Key(native)) => Some((key, native)),
        None if native == key => Some((key, native)),
        _ => None,
    }
}

#[derive(Default)]
pub struct Door {
    /// The game can draw the same cached keycap without resolving it again.
    widget: bool,
    watching: bool,
    ready: bool,
    warmup: u8,
    owned: Option<Source>,
    until: u64,
}

impl Door {
    /// A visible widget can outlive the resolver and a brief interruption in
    /// reads. If the renderer never supplied one, use the resolver alone.
    pub fn widget_hint(&mut self, visible: bool) -> Option<bool> {
        let was_visible = core::mem::replace(&mut self.widget, visible);
        (visible || was_visible).then_some(visible)
    }

    /// The HUD can resolve the token before the reader is running. Only
    /// track reads near this prompt, and never rely on diagnostic logging.
    pub fn observe(&mut self, eligible: bool, hint: Option<bool>, read: impl Fn(usize, u32) -> bool) -> bool {
        if !eligible {
            // Stop the pulse on a menu or device change. If the key is
            // still held, its original punch must still wait for key-up.
            *self = Self { owned: self.owned, ..Self::default() };
            return false;
        }
        if let Some(shown) = hint {
            self.watching = shown;
            self.warmup = if shown { 12 } else { 0 };
        }
        let hold = self.watching && read(HOLD, 4);
        if hold {
            self.warmup = 0;
        } else if self.warmup > 0 {
            self.warmup -= 1;
        } else {
            self.watching = false;
        }
        // On LMB the same closed door can read both HOLD and #2a5
        // (adjacent interactions), or HOLD alone. Only a real HUD prompt
        // authorizes this route. Combat and a changed prompt still veto it.
        self.ready = hold && !read(PUNCH, 4) && !read(STRAFE, 4);
        self.watching
    }

    pub fn ready(&self) -> bool {
        self.ready && self.owned.is_none()
    }

    /// Only a fresh press can start a kick. Swallow its normal mouse/relay
    /// events until key-up so holding through the animation cannot punch.
    /// Return whether to send the isolated action for this frame.
    pub fn route(&mut self, now: u64, press: Option<Source>, held: &[u16], events: &mut alloc::vec::Vec<u16>) -> bool {
        if self.ready() {
            if let Some(src) = press {
                // A consumed resolver token must not arm another kick after
                // entry, even when the reader keeps polling both actions.
                // A still-visible break-in widget may re-arm on the next step.
                self.watching = false;
                self.ready = false;
                self.warmup = 0;
                self.owned = Some(src);
                self.until = now.saturating_add(170);
            }
        }
        if let Some((key, native)) = self.owned {
            if held.contains(&key) {
                events.retain(|&code| code != key && code != native);
            } else {
                self.owned = None;
            }
        }
        now < self.until
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    fn door(id: usize, _: u32) -> bool {
        id == HOLD
    }

    #[test]
    fn needs_the_prompt_and_isolated_read_outside_combat() {
        let mut d = Door::default();
        assert!(!d.observe(true, None, door));
        assert!(d.observe(true, Some(true), |_, _| false));
        assert!(!d.ready());
        assert!(d.observe(true, None, |i, _| i == INTERACT));
        assert!(!d.ready());
        for id in [PUNCH, STRAFE] {
            assert!(d.observe(true, None, |i, f| door(i, f) || i == id));
            assert!(!d.ready());
        }
        assert!(d.observe(true, None, door) && d.ready());
        assert!(!d.observe(true, None, |_, _| false));
        assert!(!d.observe(true, None, door));
        assert!(!d.ready());
        assert!(watches(HOLD) && watches(INTERACT) && !watches(0));
    }

    #[test]
    fn cached_door_prompt_survives_scans_and_stops_at_the_open_door() {
        let mut d = Door::default();
        let scan = |i, _| watches(i);
        assert!(d.observe(true, Some(true), scan));
        assert!(!d.ready());
        for _ in 0..400 {
            assert!(d.observe(true, None, door) && d.ready());
        }
        assert!(d.observe(true, None, scan) && !d.ready());
        assert!(d.observe(true, None, door) && d.ready());
        // An ordinary interaction prompt takes precedence; a mere
        // read of its action is insufficient to disprove a locked door.
        assert!(d.observe(true, None, |i, _| matches!(i, HOLD | INTERACT)) && d.ready());
        assert!(!d.observe(true, Some(false), door));
        assert!(!d.observe(true, None, door));
        assert!(!d.ready());
    }

    #[test]
    fn closed_porch_door_can_poll_interact_with_hold_but_a_spent_token_cannot_rearm() {
        let mut d = Door::default();
        let both = |i, _| matches!(i, HOLD | INTERACT);
        assert!(!d.observe(true, None, both) && !d.ready());
        assert!(d.observe(true, Some(true), both) && d.ready());
        for _ in 0..300 {
            assert!(d.observe(true, None, both) && d.ready());
        }
        let mut events = vec![1, 23, 5];
        assert!(d.route(100, Some((1, 23)), &[1], &mut events));
        assert_eq!(events, [5]);
        assert!(!d.observe(true, None, both) && !d.ready());
        assert!(!d.route(300, None, &[], &mut events));
        let mut next = vec![1, 23];
        assert!(!d.route(301, Some((1, 23)), &[1], &mut next));
        assert_eq!(next, [1, 23]);
        // A genuine new prompt is allowed, but not with attack/strafe.
        assert!(d.observe(true, Some(true), |i, f| both(i, f) || i == STRAFE));
        assert!(!d.ready());
        assert!(d.observe(true, None, both) && d.ready());
        assert!(!d.observe(true, Some(false), both) && !d.ready());
    }

    #[test]
    fn a_visible_single_widget_refreshes_a_cached_prompt_until_hidden() {
        assert!(hint_token("INPUTHC_0xc70bfbb8"));
        assert!(hint_token("~INPUT_MELEE_ATTACK_HOLD_ON~"));
        assert!(!hint_token("INPUTHC_0xf2bb78bb"));
        assert!(!hint_token("INPUT_MELEE_ATTACK_HOLD_ON,INPUT_ATTACK"));
        assert!(!hint_token("INPUT_MELEE_ATTACK"));
        let mut d = Door::default();
        assert_eq!(d.widget_hint(false), None);
        assert!(d.observe(true, Some(true), door));
        assert!(!d.observe(true, None, |_, _| false));
        let visible = d.widget_hint(true);
        assert!(d.observe(true, visible, door) && d.ready());
        let hidden = d.widget_hint(false);
        assert!(!d.observe(true, hidden, door));
        assert!(!d.ready());
    }

    #[test]
    fn default_click_uses_only_hold_unless_a_native_interaction_owns_it() {
        use crate::config::key_code;
        use crate::interaction::Hints;
        let (cfg, _) = Config::parse(include_str!("../../../config/truekeys.ini"));
        let chain = cfg.with_layer(cfg.chain("foot", false), "melee");
        let mouse = key_code("Mouse1").unwrap();
        let relay = key_code("F23").unwrap();
        let reload = key_code("R").unwrap();
        let mut presses = Presses::default();
        let click = source(&cfg, &chain, mouse, &presses);
        assert_eq!(click, Some((mouse, relay)));
        let mut d = Door::default();
        let mut events = vec![mouse, relay, reload];
        d.observe(true, Some(true), door);
        assert!(d.route(100, click, &[mouse], &mut events));
        assert_eq!(events, [reload]);
        assert!(d.route(155, None, &[], &mut events));
        assert!(!d.route(270, None, &[], &mut events));
        let hints = Hints::new();
        hints.configure(&cfg, &[]);
        hints.observe("INPUT_CONTEXT_RT", 300);
        assert!(presses.press(&cfg, &chain, &hints, mouse, 301).is_some());
        assert_eq!(source(&cfg, &chain, mouse, &presses), None);
    }

    #[test]
    fn a_short_click_works_and_a_long_one_does_not_punch_after_entry() {
        let mut d = Door::default();
        let mut events = vec![5, 17, 44];
        d.observe(true, Some(true), door);
        assert!(!d.route(99, None, &[5], &mut events)); // held before the prompt
        assert!(d.route(100, Some((5, 17)), &[5], &mut events));
        assert_eq!(events, [44]);
        assert!(!d.observe(true, Some(false), door)); // E replaces the kick
        events.push(5);
        assert!(!d.route(270, None, &[5], &mut events));
        assert_eq!(events, [44]);
        assert!(!d.route(300, None, &[], &mut events));
        events.push(5);
        assert!(!d.route(320, Some((5, 17)), &[5], &mut events));
        assert_eq!(events, [44, 5]);
        d.observe(true, Some(true), door);
        assert!(d.route(400, Some((5, 17)), &[5], &mut events));
        assert!(d.route(420, None, &[], &mut events));
        d.observe(false, None, door); // menu, focus loss, driver, real pad, etc.
        assert!(!d.route(430, None, &[], &mut events));
        d.observe(true, Some(true), door);
        assert!(d.route(500, Some((5, 17)), &[5], &mut events));
        d.observe(false, None, door);
        events.extend([5, 17]);
        assert!(!d.route(520, None, &[5], &mut events));
        assert_eq!(events, [44]);
        d.route(530, None, &[], &mut events);
        events.push(5);
        assert!(!d.route(540, None, &[5], &mut events));
        assert_eq!(events, [44, 5]);
    }

    #[test]
    fn follows_remapped_punch_keys_and_respects_other_layers() {
        let (cfg, notes) = Config::parse("[native]\nF17 = MELEE_ATTACK_HOLD_ON\n[foot]\nT = key:F17\n[melee : -]\nMouse4 = key:F17\n[other : -]\nMouse4 = key:Enter\nT = tap:key:F17\n");
        assert!(notes.is_empty(), "{notes:?}");
        let chain = cfg.with_layer(cfg.chain("foot", false), "melee");
        let mouse = crate::config::key_code("Mouse4").unwrap();
        let other = crate::config::key_code("T").unwrap();
        let relay = crate::config::key_code("F17").unwrap();
        let presses = Presses::default();
        assert_eq!(source(&cfg, &chain, mouse, &presses), Some((mouse, relay)));
        assert_eq!(source(&cfg, &chain, other, &presses), Some((other, relay)));
        let layer = cfg.with_layer(chain, "other");
        assert_eq!(source(&cfg, &layer, mouse, &presses), None);
        assert_eq!(source(&cfg, &layer, other, &presses), None);
    }
}
