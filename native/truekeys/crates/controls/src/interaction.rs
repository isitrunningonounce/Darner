//! Native prompts own their key. Suppress only the extra melee alias.
//! A hold prompt can still use that alias on a short release.

use crate::config::{Config, Target, What};
use alloc::{string::String, vec::Vec};
use truekeys_host::lock::Lock;

// The mouse layer has its own interaction prompts. For foot bindings use
// every native action sharing the configured melee key, including actions
// known only by index. No icon number, physical key or English text lookup.
const MOUSE_HINTS: [&str; 5] = [
    "CONTEXT_RT",
    "SCRIPT_RT",
    "ID_2B1",
    "ATTACK",
    "TOGGLE_HAND_HOLD",
];
const FRESH_MS: u64 = 120;

struct Hint {
    label: String,
    hash: u32,
    key: u16,
    source: &'static str,
    seen: u64,
    ring: u64,
}

fn fresh(when: u64, now: u64) -> bool {
    when != 0 && now.saturating_sub(when) <= FRESH_MS
}

impl Hint {
    fn hold(&self, now: u64) -> bool {
        // The carried item's single-icon action has no name in actions.tsv.
        // Repeated icons of one button represent a hold ring, not a combo.
        // (Darner: a key that [melee] itself binds, R, has its hold prompts there too.)
        (self.source == "foot" || (self.source == "melee" && !crate::config::is_mouse_button(self.key)))
            && self.label != "THROW_CANCEL"
            && (self.label == "ID_2AB"
                || self.label.ends_with("_HOLD")
                || self.label.ends_with("_HOLD_ON")
                || fresh(self.ring, now))
    }
}

pub(crate) struct Hints(Lock<Vec<Hint>>);

pub(crate) fn token_id(part: &str) -> Option<u32> {
    let name = part
        .trim()
        .trim_start_matches('~')
        .split(['~', '|'])
        .next()?;
    if let Some(hex) = name.strip_prefix("INPUTHC_0x") {
        return u32::from_str_radix(hex, 16).ok();
    }
    name.strip_prefix("INPUT_")?;
    Some(truekeys_host::hash::joaat(name))
}

impl Hints {
    pub const fn new() -> Self {
        Self(Lock::new(Vec::new()))
    }

    pub fn configure(&self, cfg: &Config, hashes: &[u32]) {
        let foot = cfg.chain("foot", false);
        // (Darner: [melee] also has a keyboard key of its own, R, for hits on whoever is held.)
        let melee = cfg.with_layer(Vec::new(), "melee");
        let mut entries = Vec::new();
        for (label, &key) in cfg.keybind.iter().map(|(name, key)| (name, key)) {
            let hash = if let Some(hex) = label.strip_prefix("ID_") {
                let Some(&id) = usize::from_str_radix(hex, 16)
                    .ok()
                    .and_then(|i| hashes.get(i))
                else {
                    continue;
                };
                id
            } else {
                truekeys_host::hash::joaat(&alloc::format!("INPUT_{label}"))
            };
            let mut add = |source| {
                entries.push(Hint {
                    label: label.clone(),
                    hash,
                    key,
                    source,
                    seen: 0,
                    ring: 0,
                })
            };
            let mouse = crate::config::is_mouse_button(key);
            let own = !mouse && cfg.lookup(&melee, key).is_some_and(|ts| ts.iter().any(|t| melee_alias(cfg, t).is_some()));
            if MOUSE_HINTS.contains(&label.as_str()) || own {
                add("melee");
            }
            if let Some(("foot", targets)) = cfg.lookup_with_source(&foot, key) {
                if targets.iter().any(|t| melee_alias(cfg, t).is_some()) {
                    add("foot");
                }
            }
        }
        *self.0.lock() = entries;
    }

    fn matches(h: &Hint, part: &str, hash: u32) -> bool {
        h.hash == hash
            || part
                .trim()
                .trim_start_matches('~')
                .split(['~', '|'])
                .next()
                .and_then(|s| s.strip_prefix("INPUT_"))
                == Some(&h.label)
    }

    pub fn watches(&self, token: &str) -> bool {
        let entries = self.0.lock();
        token.split(',').any(|part| {
            token_id(part).is_some_and(|id| entries.iter().any(|h| Self::matches(h, part, id)))
        })
    }

    // Record the HUD action independently of the current layer. It can be
    // drawn before [melee] activates or remain cached across a layer change.
    // Only the matching layer's extra melee binding is filtered at dispatch.
    pub fn observe(&self, token: &str, now: u64) {
        self.observe_icons(token, now, false);
    }

    pub fn observe_icons(&self, token: &str, now: u64, ring: bool) {
        let mut entries = self.0.lock();
        for part in token.split(',') {
            let Some(id) = token_id(part) else { continue };
            for h in entries.iter_mut() {
                if Self::matches(h, part, id) {
                    if ring || (fresh(h.seen, now) && fresh(h.ring, now)) {
                        h.ring = now;
                    }
                    h.seen = now;
                }
            }
        }
    }

    pub fn clear(&self) {
        for h in self.0.lock().iter_mut() {
            h.seen = 0;
            h.ring = 0;
        }
    }

    fn for_button<T>(
        &self,
        button: u16,
        source: &str,
        now: u64,
        select: impl FnOnce(&Hint) -> T,
    ) -> Option<T> {
        let entries = self.0.lock();
        // A tap prompt takes precedence even if a hold ring lingers behind it.
        entries
            .iter()
            .filter(|h| h.key == button && h.source == source && fresh(h.seen, now))
            .min_by_key(|h| {
                (
                    h.hold(now),
                    h.label != "THROW_CANCEL",
                    // A generic attack icon can refresh after the real interaction.
                    h.source == "melee" && h.label == "ATTACK",
                    core::cmp::Reverse(h.seen),
                )
            })
            .map(select)
    }
}

/// Keep native input for the entire press, even if the prompt is consumed
/// immediately. Holding a punch when a new prompt appears must not change it.
#[derive(Default)]
pub(crate) struct Presses(Vec<Guard>);

struct Guard {
    code: u16,
    source: &'static str,
    filtered: Vec<Target>,
    pending_tap: Option<(u16, u64)>,
}

fn melee_alias(cfg: &Config, t: &Target) -> Option<u16> {
    match t.what {
        What::Key(key)
            if cfg
                .keybind
                .iter()
                // (Darner: the grapple's blows are on a key of their own, and belong to the punch.)
                .any(|(a, k)| *k == key && (a == "MELEE_ATTACK" || a == "MELEE_GRAPPLE_ATTACK")) =>
        {
            Some(key)
        }
        _ => None,
    }
}

fn without_melee(cfg: &Config, targets: &[Target]) -> Option<(u16, Vec<Target>)> {
    let key = targets.iter().find_map(|t| melee_alias(cfg, t))?;
    Some((
        key,
        targets
            .iter()
            .filter(|t| melee_alias(cfg, t).is_none())
            .cloned()
            .collect(),
    ))
}

impl Presses {
    /// The melee layer cannot suppress both sides of a click. If the
    /// interaction prompt claimed this press, leave native input alone.
    pub fn unclaimed_attack(&self, blocked: Option<u16>) -> Option<u16> {
        blocked.filter(|code| !self.0.iter().any(|g| g.source == "melee" && g.code == *code))
    }

    pub fn awaiting_release_for(&self, code: u16) -> bool {
        self.0
            .iter()
            .any(|guard| guard.code == code && guard.pending_tap.is_some())
    }

    pub fn awaiting_release(&self) -> bool {
        self.0.iter().any(|guard| guard.pending_tap.is_some())
    }

    // A held native Drop stays with the game. Defer just its extra melee
    // alias to a short release. Cancel wins even if it appeared mid-press.
    pub fn finish_frame(
        &mut self,
        cfg: &Config,
        chain: Option<&[usize]>,
        hints: &Hints,
        held: &[u16],
        now: u64,
    ) -> Option<u16> {
        let mut kick = None;
        self.0.retain_mut(|guard| {
            let down = held.contains(&guard.code);
            if let Some((alias, deadline)) = guard.pending_tap {
                let same_binding = chain
                    .and_then(|c| cfg.lookup_with_source(c, guard.code))
                    .is_some_and(|(source, _)| source == guard.source);
                let cancel =
                    hints.for_button(guard.code, guard.source, now, |h| !h.hold(now)) == Some(true);
                if now >= deadline || cancel || !same_binding {
                    guard.pending_tap = None;
                } else if !down {
                    kick = Some(alias);
                }
            }
            down
        });
        kick
    }

    // Keep an accepted press guarded through a live reload, but use the
    // latest targets for every other binding on that key.
    pub fn reload(&mut self, cfg: &Config) {
        self.0.retain_mut(|guard| {
            let chain = cfg.with_layer(Vec::new(), guard.source);
            let Some((_, filtered)) = cfg
                .lookup(&chain, guard.code)
                .and_then(|ts| without_melee(cfg, ts))
            else {
                return false;
            };
            guard.filtered = filtered;
            guard.pending_tap = None;
            true
        });
    }

    #[cfg(test)]
    pub(crate) fn press(&mut self, cfg: &Config, chain: &[usize], hints: &Hints, code: u16, now: u64) -> Option<String> {
        self.press_with_swing(cfg, chain, hints, code, now, None)
    }

    pub fn press_with_swing(
        &mut self,
        cfg: &Config,
        chain: &[usize],
        hints: &Hints,
        code: u16,
        now: u64,
        swing: Option<u16>,
    ) -> Option<String> {
        if self.0.iter().any(|guard| guard.code == code) {
            return None;
        }
        let (source, targets) = match cfg.lookup_with_source(chain, code) {
            Some(active) => active,
            // A native click can start when no layer adds melee. If its
            // prompt is visible at that point, guard the dormant alias so
            // [melee] becoming active cannot turn that hold into a punch.
            None if cfg.binds_in("melee", code) => {
                cfg.lookup_with_source(&cfg.with_layer(Vec::new(), "melee"), code)?
            }
            None => return None,
        };
        let (label, source, hold) = hints.for_button(code, source, now, |h| {
            (h.label.clone(), h.source, h.hold(now))
        })?;
        // The knife advertises ATTACK even outside aim. That alone is
        // not an interaction prompt and must not turn a swing into a throw.
        if swing == Some(code) && source == "melee" && label == "ATTACK" {
            return None;
        }
        let (alias, filtered) = without_melee(cfg, targets)?;
        self.0.push(Guard {
            code,
            source,
            filtered,
            pending_tap: hold.then_some((alias, now.saturating_add(cfg.hold_ms))),
        });
        Some(label)
    }

    /// Keep the native action and any other layer's binding intact.
    pub fn lookup<'a>(
        &'a self,
        cfg: &'a Config,
        chain: &[usize],
        code: u16,
    ) -> Option<&'a [Target]> {
        let (source, targets) = cfg.lookup_with_source(chain, code)?;
        if let Some(guard) = self.0.iter().find(|g| g.code == code && g.source == source) {
            return Some(&guard.filtered);
        }
        Some(targets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::key_code;

    fn configured(cfg: &Config) -> Hints {
        let hashes: Vec<_> = include_str!("../../../data/actions.tsv")
            .lines()
            .map(|line| {
                let hash = line.split('\t').nth(1).unwrap();
                u32::from_str_radix(hash.trim_start_matches("0x"), 16).unwrap()
            })
            .collect();
        let hints = Hints::new();
        hints.configure(cfg, &hashes);
        hints
    }

    fn stock() -> Config {
        let (cfg, notes) = Config::parse(include_str!("../../../config/truekeys.ini"));
        assert!(notes.is_empty(), "{notes:?}");
        cfg
    }

    fn alias(targets: &[Target], name: &str) -> bool {
        targets
            .iter()
            .any(|t| matches!(t.what, What::Key(c) if c == key_code(name).unwrap()))
    }

    #[test]
    fn cached_dispose_and_throw_stay_native_across_icon_and_layer_changes() {
        let cfg = stock();
        let click = key_code("Mouse1").unwrap();
        let foot = cfg.chain("foot", false);
        let melee = cfg.with_layer(foot.clone(), "melee");
        for first in ["INPUTHC_0x0d1cac3e", "~INPUTHC_0x07ce1e61~"] {
            let hints = configured(&cfg);
            let mut keys = Presses::default();
            let mut widgets = crate::prompt_widgets::Widgets::new();
            if hints.watches(first) {
                widgets.remember(1, 123);
            }
            // Widget created before its icons, then on screen for ten seconds.
            // There are no new callbacks from the icon resolver in that time.
            let visible = |token: &str, now: u64| {
                widgets.visit(
                    |at, bytes| match at {
                        1 => {
                            bytes[..8].copy_from_slice(&123usize.to_le_bytes());
                            bytes[0x155] = 1;
                            bytes[0x160..0x168].copy_from_slice(&2usize.to_le_bytes());
                            bytes[0x1c8] = 1;
                            true
                        }
                        2 => {
                            bytes[..token.len()].copy_from_slice(token.as_bytes());
                            true
                        }
                        _ => false,
                    },
                    |text| hints.observe(text, now),
                );
            };
            visible(first, 10_000);
            assert!(
                keys.press(&cfg, &melee, &hints, click, 10_000).is_some(),
                "{first}"
            );
            assert!(keys.lookup(&cfg, &melee, click).unwrap().is_empty());
            visible("INPUT_ATTACK", 10_200);
            visible("INPUT_THROW_CANCEL", 10_360);
            assert_eq!(
                keys.finish_frame(&cfg, Some(&foot), &hints, &[click], 10_370),
                None
            );
            assert!(keys.lookup(&cfg, &foot, click).is_none());
            assert!(keys.lookup(&cfg, &melee, click).unwrap().is_empty());
            assert_eq!(
                keys.finish_frame(&cfg, Some(&melee), &hints, &[], 11_000),
                None
            );
            assert!(keys.press(&cfg, &melee, &hints, click, 11_100).is_none());
            assert!(alias(keys.lookup(&cfg, &melee, click).unwrap(), "F23"));
        }
    }

    #[test]
    fn native_throw_started_before_melee_layer_does_not_turn_into_a_punch() {
        let cfg = stock();
        let click = key_code("Mouse1").unwrap();
        let foot = cfg.chain("foot", false);
        let melee = cfg.with_layer(foot.clone(), "melee");
        let hints = configured(&cfg);
        let mut keys = Presses::default();
        hints.observe("INPUT_ID_2B1", 100);
        keys.press(&cfg, &foot, &hints, click, 105);
        assert!(keys.lookup(&cfg, &foot, click).is_none());
        hints.clear();
        assert_eq!(
            keys.finish_frame(&cfg, Some(&melee), &hints, &[click], 500),
            None
        );
        assert!(keys.lookup(&cfg, &melee, click).unwrap().is_empty());
        assert_eq!(
            keys.finish_frame(&cfg, Some(&melee), &hints, &[], 600),
            None
        );
        assert!(alias(keys.lookup(&cfg, &melee, click).unwrap(), "F23"));
    }

    #[test]
    fn native_click_wins_without_cancel_or_aim_and_melee_returns_on_next_press() {
        let cfg = stock();
        let chain = cfg.with_layer(cfg.chain("foot", false), "melee");
        let click = key_code("Mouse1").unwrap();
        for token in [
            "INPUT_CONTEXT_RT",
            "~INPUTHC_0x0d1cac3e~",
            "INPUTHC_0x07ce1e61|0",
            "INPUT_SCRIPT_RT",
            "INPUT_TOGGLE_HAND_HOLD",
            "~INPUTHC_0x462cdb2c~",
        ] {
            let hints = configured(&cfg);
            let mut presses = Presses::default();
            hints.observe(token, 1000);
            assert!(
                presses
                    .press(&cfg, &chain, &hints, click, 1017)
                    .as_deref()
                    .is_some(),
                "{token}"
            );
            assert!(presses.lookup(&cfg, &chain, click).unwrap().is_empty());
            assert!(cfg
                .keybind
                .iter()
                .any(|(a, k)| a == "ATTACK" && *k == click));
            assert!(alias(
                presses
                    .lookup(&cfg, &chain, key_code("R").unwrap())
                    .unwrap(),
                "F23"
            ));
            hints.clear();
            assert_eq!(
                presses.finish_frame(&cfg, Some(&chain), &hints, &[click], 1500),
                None
            );
            assert!(presses.lookup(&cfg, &chain, click).unwrap().is_empty());
            assert_eq!(
                presses.finish_frame(&cfg, Some(&chain), &hints, &[], 1550),
                None
            );
            assert_eq!(
                presses.press(&cfg, &chain, &hints, click, 2000).as_deref(),
                None
            );
            assert!(alias(presses.lookup(&cfg, &chain, click).unwrap(), "F23"));
        }
    }

    #[test]
    fn hand_hold_tap_on_a_remapped_button_never_punches_on_release() {
        let (cfg, notes) = Config::parse(
            "[native]\nF18 = MELEE_ATTACK\nMouse4 = TOGGLE_HAND_HOLD\n[melee : -]\nMouse4 = key:F18\n",
        );
        assert!(notes.is_empty(), "{notes:?}");
        let chain = cfg.with_layer(cfg.chain("foot", false), "melee");
        let side = key_code("Mouse4").unwrap();
        let hints = configured(&cfg);
        let mut keys = Presses::default();
        let token = "INPUT_TOGGLE_HAND_HOLD";
        assert!(hints.watches(token));
        hints.observe(token, 100);
        assert_eq!(
            keys.press(&cfg, &chain, &hints, side, 105).as_deref(),
            Some("TOGGLE_HAND_HOLD")
        );
        assert!(keys.lookup(&cfg, &chain, side).unwrap().is_empty());
        hints.clear();
        assert_eq!(
            keys.finish_frame(&cfg, Some(&chain), &hints, &[], 150),
            None
        );
        assert!(alias(keys.lookup(&cfg, &chain, side).unwrap(), "F18"));
    }

    #[test]
    fn held_throw_and_cancel_have_independent_releases() {
        let cfg = stock();
        let chain = cfg.with_layer(cfg.chain("foot", false), "melee");
        let click = key_code("Mouse1").unwrap();
        let cancel = key_code("R").unwrap();
        let hints = configured(&cfg);
        let mut presses = Presses::default();
        hints.observe("INPUTHC_0x0d1cac3e", 1000);
        assert_eq!(
            presses.press(&cfg, &chain, &hints, click, 1010).as_deref(),
            Some("ID_2B1")
        );
        assert!(alias(presses.lookup(&cfg, &chain, cancel).unwrap(), "F23"));

        // The throw becomes a regular hold. Its original prompt has expired.
        hints.observe("INPUTHC_0x83809060", 1372);
        assert_eq!(
            presses.press(&cfg, &chain, &hints, cancel, 1400).as_deref(),
            Some("THROW_CANCEL")
        );
        for action in ["THROW_CANCEL", "RELOAD"] {
            assert!(cfg.keybind.iter().any(|(a, k)| a == action && *k == cancel));
        }
        hints.clear();
        assert_eq!(
            presses.finish_frame(&cfg, Some(&chain), &hints, &[click, cancel], 1410),
            None
        );
        assert!(presses.lookup(&cfg, &chain, click).unwrap().is_empty());
        assert!(presses.lookup(&cfg, &chain, cancel).unwrap().is_empty());
        assert_eq!(
            presses.finish_frame(&cfg, Some(&chain), &hints, &[cancel], 1430),
            None
        );
        assert!(alias(presses.lookup(&cfg, &chain, click).unwrap(), "F23"));
        assert!(presses.lookup(&cfg, &chain, cancel).unwrap().is_empty());
        assert_eq!(
            presses.finish_frame(&cfg, Some(&chain), &hints, &[], 1450),
            None
        );
        assert_eq!(
            presses.press(&cfg, &chain, &hints, cancel, 2050).as_deref(),
            None
        );
        assert!(alias(presses.lookup(&cfg, &chain, cancel).unwrap(), "F23"));
    }

    #[test]
    fn cancel_does_not_require_a_bin_or_melee_layer_and_respects_the_wheel() {
        let cfg = stock();
        let foot = cfg.chain("foot", true);
        let wheel = cfg.with_layer(foot.clone(), "wheel");
        let cancel = key_code("R").unwrap();
        let hints = configured(&cfg);
        let mut presses = Presses::default();
        hints.observe("~INPUT_THROW_CANCEL~", 50);
        assert_eq!(
            presses.press(&cfg, &wheel, &hints, cancel, 53).as_deref(),
            None
        );
        assert_eq!(
            presses.press(&cfg, &foot, &hints, cancel, 75).as_deref(),
            Some("THROW_CANCEL")
        );
        assert!(presses.lookup(&cfg, &foot, cancel).unwrap().is_empty());
        assert_eq!(
            presses.lookup(&cfg, &wheel, cancel),
            cfg.lookup(&wheel, cancel)
        );
        assert_eq!(
            presses.finish_frame(&cfg, Some(&foot), &hints, &[], 85),
            None
        );
        hints.observe("INPUT_RELOAD", 500);
        assert_eq!(
            presses.press(&cfg, &foot, &hints, cancel, 510).as_deref(),
            Some("RELOAD")
        );
        assert_eq!(
            presses.finish_frame(&cfg, Some(&foot), &hints, &[], 550),
            None
        );
        assert_eq!(
            presses.press(&cfg, &foot, &hints, cancel, 730).as_deref(),
            None
        );
        assert!(alias(presses.lookup(&cfg, &foot, cancel).unwrap(), "F23"));
    }

    #[test]
    fn drop_kicks_once_on_short_release_and_never_at_or_after_the_threshold() {
        let cfg = stock();
        let chain = cfg.with_layer(cfg.chain("foot", false), "melee");
        let r = key_code("R").unwrap();
        let kick = key_code("F23");
        for duration in [20, cfg.hold_ms - 1, cfg.hold_ms, cfg.hold_ms + 1, 1500] {
            let hints = configured(&cfg);
            let mut keys = Presses::default();
            hints.observe("~INPUTHC_0xa9f2f468~", 980);
            assert_eq!(
                keys.press(&cfg, &chain, &hints, r, 1000).as_deref(),
                Some("ID_2AB")
            );
            assert!(keys.lookup(&cfg, &chain, r).unwrap().is_empty());
            assert_eq!(
                keys.finish_frame(&cfg, Some(&chain), &hints, &[r], 1000),
                None
            );
            // Prompt can disappear immediately. Include a release where no
            // frame sampled the held key exactly at the threshold.
            hints.clear();
            let expected = if duration < cfg.hold_ms { kick } else { None };
            assert_eq!(
                keys.finish_frame(&cfg, Some(&chain), &hints, &[], 1000 + duration),
                expected
            );
            assert_eq!(
                keys.finish_frame(&cfg, Some(&chain), &hints, &[], 1010 + duration),
                None
            );
            assert!(alias(keys.lookup(&cfg, &chain, r).unwrap(), "F23"));
        }
    }

    #[test]
    fn cancel_beats_drop_before_during_and_on_release() {
        let cfg = stock();
        let chain = cfg.chain("foot", true);
        let r = key_code("R").unwrap();
        for cancel_at in [980, 1000, 1040, 1140] {
            let hints = configured(&cfg);
            let mut keys = Presses::default();
            if cancel_at <= 1000 {
                hints.observe("INPUT_THROW_CANCEL", cancel_at);
            }
            hints.observe("INPUT_ID_2AB", 1000);
            let expected = if cancel_at <= 1000 {
                "THROW_CANCEL"
            } else {
                "ID_2AB"
            };
            assert_eq!(
                keys.press(&cfg, &chain, &hints, r, 1000).as_deref(),
                Some(expected)
            );
            if cancel_at == 1040 {
                hints.observe("INPUTHC_0x83809060", cancel_at);
            }
            assert_eq!(
                keys.finish_frame(&cfg, Some(&chain), &hints, &[r], 1040),
                None
            );
            hints.clear();
            hints.observe("INPUT_ID_2AB", 1130);
            if cancel_at == 1140 {
                hints.observe("INPUTHC_0x83809060", cancel_at);
            }
            assert_eq!(
                keys.finish_frame(&cfg, Some(&chain), &hints, &[], 1140),
                None
            );
        }
    }

    #[test]
    fn unrelated_held_mouse_input_does_not_invent_a_cancel_prompt() {
        let cfg = stock();
        let chain = cfg.with_layer(cfg.chain("foot", false), "melee");
        let click = key_code("Mouse1").unwrap();
        let r = key_code("R").unwrap();
        let mut keys = Presses::default();
        let hints = configured(&cfg);
        hints.observe("INPUT_ATTACK", 100);
        assert_eq!(
            keys.press(&cfg, &chain, &hints, click, 110).as_deref(),
            Some("ATTACK")
        );
        assert_eq!(keys.press(&cfg, &chain, &hints, r, 900).as_deref(), None);
        assert!(alias(keys.lookup(&cfg, &chain, r).unwrap(), "F23"));
        hints.observe("INPUT_ID_2AB", 1000);
        assert_eq!(
            keys.press(&cfg, &chain, &hints, r, 1010).as_deref(),
            Some("ID_2AB")
        );
        assert_eq!(
            keys.finish_frame(&cfg, Some(&chain), &hints, &[click], 1100),
            key_code("F23")
        );
    }

    #[test]
    fn losing_focus_changing_layers_or_reloading_disarms_a_pending_tap() {
        let cfg = stock();
        let chain = cfg.chain("foot", false);
        let wheel = cfg.with_layer(chain.clone(), "wheel");
        let r = key_code("R").unwrap();
        for mode in 0..3 {
            let mut keys = Presses::default();
            let hints = configured(&cfg);
            hints.observe("INPUT_ID_2AB", 100);
            assert_eq!(
                keys.press(&cfg, &chain, &hints, r, 105).as_deref(),
                Some("ID_2AB")
            );
            if mode == 2 {
                keys.reload(&cfg);
            }
            let context = match mode {
                0 => None,
                1 => Some(wheel.as_slice()),
                _ => Some(chain.as_slice()),
            };
            assert_eq!(keys.finish_frame(&cfg, context, &hints, &[r], 120), None);
            assert_eq!(
                keys.finish_frame(&cfg, Some(&chain), &hints, &[], 170),
                None
            );
        }
    }

    #[test]
    fn drop_follows_the_configured_key_alias_and_hold_time() {
        let (cfg, notes) = Config::parse("[options]\nhold_ms = 80\n[native]\nF18 = MELEE_ATTACK\nZ = ID_2AB THROW_CANCEL\nR = RELOAD\n[foot]\nZ = key:F18 key:K\nR = key:F18\n");
        assert!(notes.is_empty(), "{notes:?}");
        let chain = cfg.chain("foot", false);
        let drop = key_code("Z").unwrap();
        let r = key_code("R").unwrap();
        for duration in [50, 80] {
            let hints = configured(&cfg);
            let mut keys = Presses::default();
            hints.observe("INPUT_ID_2AB", 100);
            assert_eq!(keys.press(&cfg, &chain, &hints, r, 105).as_deref(), None);
            assert_eq!(
                keys.press(&cfg, &chain, &hints, drop, 110).as_deref(),
                Some("ID_2AB")
            );
            let kept = keys.lookup(&cfg, &chain, drop).unwrap();
            assert_eq!(kept.len(), 1);
            assert!(alias(kept, "K"));
            let expected = if duration < 80 { key_code("F18") } else { None };
            assert_eq!(
                keys.finish_frame(&cfg, Some(&chain), &hints, &[], 110 + duration),
                expected
            );
        }
    }

    #[test]
    fn remapped_cancel_filters_only_the_extra_melee_target_through_reload() {
        let (cfg, notes) = Config::parse("[native]\nF18 = MELEE_ATTACK\nZ = THROW_CANCEL\nR = RELOAD\n[foot]\nZ = key:F18 key:K\nR = key:F18\n");
        assert!(notes.is_empty(), "{notes:?}");
        let chain = cfg.chain("foot", false);
        let cancel = key_code("Z").unwrap();
        let reload = key_code("R").unwrap();
        let hints = configured(&cfg);
        let mut presses = Presses::default();
        hints.observe("INPUTHC_0x83809060|0", 400);
        assert_eq!(
            presses.press(&cfg, &chain, &hints, reload, 410).as_deref(),
            None
        );
        assert_eq!(
            presses.press(&cfg, &chain, &hints, cancel, 410).as_deref(),
            Some("THROW_CANCEL")
        );
        assert!(alias(presses.lookup(&cfg, &chain, reload).unwrap(), "F18"));
        let kept = presses.lookup(&cfg, &chain, cancel).unwrap();
        assert_eq!(kept.len(), 1);
        assert!(alias(kept, "K"));
        let (next, notes) = Config::parse("[native]\nF18 = MELEE_ATTACK\nZ = THROW_CANCEL\nR = RELOAD\n[foot]\nZ = key:F18 key:J\nR = key:F18\n");
        assert!(notes.is_empty(), "{notes:?}");
        presses.reload(&next);
        let kept = presses
            .lookup(&next, &next.chain("foot", false), cancel)
            .unwrap();
        assert_eq!(kept.len(), 1);
        assert!(alias(kept, "J"));
    }

    #[test]
    fn ordinary_melee_and_unrelated_prompts_stay_live() {
        let cfg = stock();
        let click = key_code("Mouse1").unwrap();
        let chain = cfg.with_layer(cfg.chain("foot", false), "melee");
        let hints = configured(&cfg);
        let mut presses = Presses::default();
        for token in [
            "",
            "INPUT_THROW_CANCEL",
            "INPUT_MELEE_ATTACK",
            "INPUTHC_0xc70bfbb8",
            "INPUT_CONTEXT_LT",
            "INPUT_DRAW_WEAPON",
            "INPUT_VEH_ATTACK",
            "INPUT_ATTACK_OTHER",
        ] {
            hints.observe(token, 42);
            assert_eq!(
                presses.press(&cfg, &chain, &hints, click, 43).as_deref(),
                None
            );
            assert!(alias(presses.lookup(&cfg, &chain, click).unwrap(), "F23"));
        }
        hints.observe("INPUT_CONTEXT_RT", 50);
        assert_eq!(
            presses
                .press(&cfg, &chain, &hints, click, 50 + FRESH_MS + 1)
                .as_deref(),
            None
        );
        hints.observe("INPUTHC_0x07B8BEAF", 8100);
        assert_eq!(
            presses.press(&cfg, &chain, &hints, click, 8120).as_deref(),
            Some("CONTEXT_RT")
        );
        assert!(alias(
            presses
                .lookup(&cfg, &cfg.chain("menu", false), click)
                .unwrap(),
            "Space"
        ));
        assert!(presses
            .lookup(&cfg, &cfg.chain("foot", false), click)
            .is_none());
    }

    #[test]
    fn custom_keys_and_other_targets_and_layers_are_preserved() {
        let (cfg, notes) = Config::parse("[native]\nF18 = MELEE_ATTACK\nMouse4 = CONTEXT_RT\nMouse1 = ATTACK\n[foot]\nK = key:F18\n[melee : -]\nMouse4 = key:F18 key:K\nMouse1 = key:F18\n[other : -]\nMouse4 = key:F18\n");
        assert!(notes.is_empty(), "{notes:?}");
        let side = key_code("Mouse4").unwrap();
        let chain = cfg.with_layer(cfg.chain("foot", true), "melee");
        let hints = configured(&cfg);
        let mut presses = Presses::default();
        hints.observe("~INPUT_CONTEXT_LT,INPUT_CONTEXT_RT~", 200);
        assert_eq!(
            presses
                .press(&cfg, &chain, &hints, key_code("Mouse1").unwrap(), 220)
                .as_deref(),
            None
        );
        assert_eq!(
            presses.press(&cfg, &chain, &hints, side, 220).as_deref(),
            Some("CONTEXT_RT")
        );
        let kept = presses.lookup(&cfg, &chain, side).unwrap();
        assert_eq!(kept.len(), 1);
        assert!(alias(kept, "K"));
        let higher = cfg.with_layer(chain, "other");
        assert!(alias(presses.lookup(&cfg, &higher, side).unwrap(), "F18"));
    }

    #[test]
    fn tap_prompts_on_the_same_key_block_only_the_melee_alias() {
        let cfg = stock();
        let hints = configured(&cfg);
        let chain = cfg.chain("foot", false);
        let r = key_code("R").unwrap();
        let mut keys = Presses::default();
        for (token, label) in [
            ("INPUTHC_0x83809060", "THROW_CANCEL"),
            // (Darner: the trunk menu's two, ID_2A7 and ID_2B7, are on U, which punches nothing.)
            ("INPUTHC_0xe3bf959b", "CONTEXT_X"),
            ("INPUTHC_0xe30cd707", "RELOAD"),
        ] {
            hints.clear();
            assert!(hints.watches(token), "{token}");
            hints.observe(token, 1000);
            assert_eq!(
                keys.press(&cfg, &chain, &hints, r, 1005).as_deref(),
                Some(label)
            );
            assert!(!keys.awaiting_release());
            assert!(keys.lookup(&cfg, &chain, r).unwrap().is_empty());
            hints.clear();
            assert_eq!(
                keys.finish_frame(&cfg, Some(&chain), &hints, &[], 1050),
                None
            );
            assert!(alias(keys.lookup(&cfg, &chain, r).unwrap(), "F23"));
        }
    }

    #[test]
    fn ring_on_a_remapped_native_prompt_allows_only_a_short_release() {
        let (cfg, notes) = Config::parse("[options]\nhold_ms = 80\n[native]\nF18 = MELEE_ATTACK\nZ = CONTEXT_X THROW_CANCEL\n[foot]\nZ = key:F18 key:K\n");
        assert!(notes.is_empty(), "{notes:?}");
        let hints = configured(&cfg);
        let chain = cfg.chain("foot", false);
        let z = key_code("Z").unwrap();
        for (duration, tap_prompt, expected) in [
            (50, false, key_code("F18")),
            (80, false, None),
            (400, false, None),
            (50, true, None),
        ] {
            hints.clear();
            let mut keys = Presses::default();
            hints.observe_icons("INPUT_CONTEXT_X", 10, true);
            for t in (50..1000).step_by(50) {
                hints.observe("INPUT_CONTEXT_X", t);
            }
            assert_eq!(
                keys.press(&cfg, &chain, &hints, z, 1000).as_deref(),
                Some("CONTEXT_X")
            );
            assert!(keys.awaiting_release());
            assert!(alias(keys.lookup(&cfg, &chain, z).unwrap(), "K"));
            if tap_prompt {
                hints.observe("INPUT_THROW_CANCEL", 1010);
            }
            assert_eq!(
                keys.finish_frame(&cfg, Some(&chain), &hints, &[], 1000 + duration),
                expected
            );
        }
    }

    #[test]
    fn a_visible_native_prompt_wins_even_if_the_knife_was_just_selected() {
        use crate::weapons::{AttackPress, CloseRange};
        let cfg = stock();
        let key = key_code("Mouse1").unwrap();
        let chain = cfg.with_layer(cfg.chain("foot", false), "melee");
        let hints = configured(&cfg);
        let mut input = Presses::default();
        let mut attack = AttackPress::default();
        hints.observe("INPUT_CONTEXT_RT", 20);
        hints.observe("INPUT_ATTACK", 21);
        assert_eq!(
            input.press_with_swing(&cfg, &chain, &hints, key, 22, Some(key)).as_deref(),
            Some("CONTEXT_RT")
        );

        // The prompt can vanish on the first frame. Native must still get
        // this press, and the extra swing must stay off until release.
        hints.clear();
        for aim in [false, true, false] {
            let (block, _) = attack.step(&cfg, &[key], CloseRange::ThrowableMelee, aim, true);
            assert_eq!(input.unclaimed_attack(block), None);
            assert!(input.lookup(&cfg, &chain, key).unwrap().is_empty());
        }

        input.finish_frame(&cfg, Some(&chain), &hints, &[], 300);
        attack.step(&cfg, &[], CloseRange::ThrowableMelee, false, true);
        assert!(input.press_with_swing(&cfg, &chain, &hints, key, 350, Some(key)).is_none());
        let (block, _) = attack.step(&cfg, &[key], CloseRange::ThrowableMelee, false, true);
        assert_eq!(input.unclaimed_attack(block), Some(key));
        assert!(!input.lookup(&cfg, &chain, key).unwrap().is_empty());
    }

    #[test]
    fn generic_attack_does_not_take_a_knife_swing_away_from_the_melee_layer() {
        use crate::weapons::{AttackPress, CloseRange};
        let cfg = stock();
        let key = key_code("Mouse1").unwrap();
        let chain = cfg.with_layer(cfg.chain("foot", false), "melee");
        for text in ["INPUT_ATTACK", "~INPUTHC_0x07ce1e61~"] {
            let hints = configured(&cfg);
            let mut input = Presses::default();
            hints.observe(text, 10);
            let mut press = AttackPress::default();
            let (block, _) = press.step(&cfg, &[key], CloseRange::ThrowableMelee, false, true);
            assert!(input.press_with_swing(&cfg, &chain, &hints, key, 11, block).is_none());
            assert_eq!(input.unclaimed_attack(block), Some(key));
            assert!(!input.lookup(&cfg, &chain, key).unwrap().is_empty());

            // Without an exclusive knife swing, keep #214's ordinary
            // item disposal and fetch prompts on the native path.
            let mut ordinary = Presses::default();
            assert!(ordinary.press_with_swing(&cfg, &chain, &hints, key, 11, None).is_some());
            assert!(ordinary.lookup(&cfg, &chain, key).unwrap().is_empty());
        }
    }
}
