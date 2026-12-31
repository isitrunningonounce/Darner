//! The in-world item picker (food, drinks, workout weights): whether its list is shown.

use crate::config::{Config, Target, WeaponOp, What, WHEEL_DOWN, WHEEL_UP};

/// A cancel press can precede the widget disappearing by a frame.
pub fn cancel_held(cfg: &Config, held: &[u16]) -> bool {
    !held.is_empty() && cfg.keybind.iter().any(|(action, key)| action == "GAME_MENU_CANCEL" && held.contains(key))
}

/// The picker stays on foot. Borrow only the menu wheel while it owns the selection.
pub fn route<'a>(cfg: &'a Config, code: u16, open: bool, targets: Option<&'a [Target]>) -> Option<&'a [Target]> {
    let original = targets?;
    if open && matches!(code, WHEEL_UP | WHEEL_DOWN)
        && matches!(original, [Target { what: What::Weapon(WeaponOp::Prev | WeaponOp::Next),
            toggle: false, short: false, hold: false, tap: false, .. }])
    {
        // A missing or cleared menu binding means don't scroll, not change weapon.
        return cfg.lookup(&cfg.chain("menu", false), code);
    }
    Some(original)
}

pub fn widget_visible(flags: u32, enabled: u8) -> bool {
    // An enabled picker may briefly set both flags while it redraws.
    enabled == 1 && (flags & 0x400 == 0 || flags & 0x800 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wheel_targets<'a>(cfg: &'a Config, chain: &[usize], code: u16, open: bool) -> Option<&'a [Target]> {
        route(cfg, code, open, cfg.lookup(chain, code))
    }

    #[test]
    fn a_prompt_filtered_out_before_the_picker_stays_filtered() {
        let cfg = Config::parse(include_str!("../../../config/truekeys.ini")).0;
        let key = crate::config::key_code("Mouse1").unwrap();
        assert_eq!(route(&cfg, key, true, Some(&[])), Some(&[][..]));
        assert!(route(&cfg, WHEEL_UP, true, None).is_none());
        assert_eq!(route(&cfg, WHEEL_DOWN, true, Some(&[])), Some(&[][..]));
    }

    #[test]
    fn picker_survives_redraw_but_rejects_disabled_or_hidden_widgets() {
        for flags in [0x80, 0xC80, 0xE80, 0x8000, 0x8C00] {
            assert!(widget_visible(flags, 1));
            assert!(!widget_visible(flags, 0));
        }
        assert!(!widget_visible(0x480, 1));
    }

    #[test]
    fn the_direction_follows_menu_remaps_and_other_bindings_are_untouched() {
        let cfg = Config::parse("[foot : -]\nWheelDown = weapon:next\nWheelUp = weapon:prev\nQ = weapon:prev\n[menu : -]\nWheelUp = key:O\nWheelDown = key:K\n[other : -]\nWheelUp = key:I\nWheelDown = weapon:1\n").0;
        let foot = cfg.chain("foot", false);
        let menu = cfg.chain("menu", false);
        let other = cfg.chain("other", false);
        for key in [WHEEL_UP, WHEEL_DOWN] {
            assert_ne!(cfg.lookup(&foot, key), cfg.lookup(&menu, key));
            assert_eq!(wheel_targets(&cfg, &foot, key, true), cfg.lookup(&menu, key));
            assert_eq!(wheel_targets(&cfg, &foot, key, false), cfg.lookup(&foot, key));
            assert_eq!(wheel_targets(&cfg, &other, key, true), cfg.lookup(&other, key));
        }
        let key = crate::config::key_code("Q").unwrap();
        assert_eq!(wheel_targets(&cfg, &foot, key, true), cfg.lookup(&foot, key));
    }

    #[test]
    fn picker_cancel_follows_the_native_layout() {
        let key = |name| crate::config::key_code(name).unwrap();
        let stock = Config::parse(include_str!("../../../config/truekeys.ini")).0;
        assert!(cancel_held(&stock, &[key("LCtrl")]));
        let remap = Config::parse("[native]\nK = GAME_MENU_CANCEL\nLCtrl = FRONTEND_CANCEL\n").0;
        assert!(cancel_held(&remap, &[WHEEL_DOWN, key("K")]));
        assert!(!cancel_held(&remap, &[key("LCtrl")]));
        assert!(!cancel_held(&remap, &[]));
    }

    #[test]
    fn short_menu_wheel_cancels_if_the_picker_closes_before_release() {
        let cfg = Config::parse("[foot : -]\nWheelUp = weapon:prev\n[menu : -]\nWheelUp = short:key:I\n").0;
        let foot = cfg.chain("foot", false);
        for open in [true, false] {
            let mut tap = crate::tap_hold::TapHold::default();
            tap.step(100, 300, 100, true, &[WHEEL_UP], |_| false, |c| wheel_targets(&cfg, &foot, c, true));
            let out = tap.step(160, 300, 100, true, &[], |_| true, |c| wheel_targets(&cfg, &foot, c, open));
            assert_eq!(out.fired.len(), usize::from(open));
        }
    }

    #[test]
    fn missing_or_disabled_menu_wheel_does_not_equip() {
        let cfg = Config::parse("[foot : -]\nWheelUp = weapon:next\nWheelDown = weapon:prev\n[menu : -]\nWheelDown =\n").0;
        let foot = cfg.chain("foot", false);
        for code in [WHEEL_UP, WHEEL_DOWN] {
            assert_eq!(cfg.lookup(&foot, code).unwrap().len(), 1);
            assert!(wheel_targets(&cfg, &foot, code, true).unwrap_or_default().is_empty());
        }
    }

    #[test]
    fn picker_reuses_the_menu_wheel_without_replacing_the_whole_foot_chain() {
        let cfg = Config::parse("[foot : -]\nWheelUp = weapon:prev\nWheelDown = weapon:next\nE = CONTEXT\n[menu : -]\nWheelUp = tap:key:Up\nWheelDown = tap:key:Down\n").0;
        let foot = cfg.chain("foot", false);
        let menu = cfg.chain("menu", false);
        let interact = crate::config::key_code("E").unwrap();
        assert_eq!(wheel_targets(&cfg, &foot, interact, true), cfg.lookup(&foot, interact));
        for key in [WHEEL_UP, WHEEL_DOWN] {
            let mapped = wheel_targets(&cfg, &foot, key, true).unwrap();
            assert!(mapped[0].tap);
            assert_eq!(Some(mapped), cfg.lookup(&menu, key));
            assert_eq!(wheel_targets(&cfg, &foot, key, false), cfg.lookup(&foot, key));
        }
    }
}
