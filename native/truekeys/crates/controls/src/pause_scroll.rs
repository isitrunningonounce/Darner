//! The character stats list reads FRONTEND_RIGHT_AXIS_Y, even though the
//! map camera may still be drawn behind this tab. A drawn map alone isn't
//! enough to decide which layer gets a wheel notch.
use crate::config::{Config, What, WHEEL_DOWN, WHEEL_UP};

const RIGHT_X: usize = 0x188;
pub const RIGHT_Y: usize = 0x189;
const SELECT: usize = 0x19c;
const LB: usize = 0x190;
const RB: usize = 0x191;
const MAP_ACCEPT: usize = 0x205;
const MAP_ROTATE: usize = 0x1a8;

pub fn watches_action(id: usize) -> bool {
    matches!(id, RIGHT_X | RIGHT_Y | SELECT | LB | RB | MAP_ACCEPT | MAP_ROTATE)
}

/// A narrow, tall category column at the upper left of the parent
/// viewport. Allow a small layout inset, independent of screen resolution.
pub fn category_column([x, y, w, h]: [f32; 4], [cx, cy, cw, ch]: [f32; 4]) -> bool {
    cw < w * 0.5 && ch > h * 0.5 && ch <= h
        && (cx - x).abs() < cw * 0.05 && (cy - y).abs() < ch * 0.05
}

/// Require the tab controls together. Ignore reads from the transition
/// frame, which can have both the map and the front end reading input.
pub fn active(read: impl Fn(usize, u32) -> bool) -> bool {
    [RIGHT_Y, RIGHT_X, SELECT, LB, RB].into_iter().all(|id| read(id, 3))
        && !read(MAP_ACCEPT, 3)
        && !read(MAP_ROTATE, 3)
}

/// Keep the existing up/down presses for ordinary lists. Follow their
/// resolved native bindings and the menu wheel aliases, never a fixed key.
/// Explicit axis mappings and user wheel actions take precedence.
pub fn axis(cfg: &Config, chain: &[usize], held: &[u16]) -> Option<f32> {
    // (Darner: the keys that are the pad's whole right stick, I J K L, don't count as a binding of the list's scroll.)
    let stick = |key: u16| cfg.keybind.iter().any(|(a, k)| *k == key && a.trim_end_matches(['-', '+']) == "LOOK_UD");
    if held.is_empty()
        || cfg.keybind.iter().any(|(action, k)| action.trim_end_matches(['-', '+']) == "FRONTEND_RIGHT_AXIS_Y" && !stick(*k))
        || chain.iter().any(|&index| {
            cfg.sections[index].binds.iter().any(|(_, targets)| {
                !targets.iter().any(|t| matches!(&t.what, What::Action(a, _, _) if a == "LOOK_UD"))
                    && targets.iter().any(|t| matches!(&t.what, What::Action(a, _, _) if a == "FRONTEND_RIGHT_AXIS_Y"))
            })
        })
    {
        return None;
    }
    let mut up = false;
    let mut down = false;
    for &code in held {
        let key = match code {
            WHEEL_UP | WHEEL_DOWN => match cfg.lookup(chain, code) {
                Some([t]) if !t.tap && !t.short && !t.hold && !t.toggle => match t.what {
                    What::Key(key) => key,
                    _ => continue,
                },
                _ => continue,
            },
            _ => code,
        };
        for (action, k) in &cfg.keybind {
            if key == *k {
                up |= action == "FRONTEND_UP";
                down |= action == "FRONTEND_DOWN";
            }
        }
    }
    match (up, down) {
        (true, false) => Some(-1.0),
        (false, true) => Some(1.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::key_code;

    #[test]
    fn only_an_overlaid_category_column_covers_the_pause_cards() {
        let cards = [64., 351., 3776., 1458.];
        let categories = [64., 348., 928., 1253.];
        for scale in [0.5, 1.0, 2.0] {
            assert!(category_column(cards.map(|v| v * scale), categories.map(|v| v * scale)));
        }
        assert!(!category_column(cards, cards));
        assert!(!category_column(cards, [1900., 348., 928., 1253.]));
        assert!(!category_column(cards, [64., 900., 928., 1253.]));
        assert!(!category_column(cards, [64., 348., 928., 150.]));
    }

    #[test]
    fn character_tab_wins_over_map_camera_but_not_active_map_inputs() {
        let tab = [RIGHT_X, RIGHT_Y, SELECT, LB, RB];
        assert!(active(|id, n| n == 3 && tab.contains(&id)));
        for id in tab {
            assert!(watches_action(id));
            assert!(!active(|i, _| i != id && tab.contains(&i)));
        }
        for map in [MAP_ACCEPT, MAP_ROTATE] {
            assert!(watches_action(map));
            assert!(!active(|id, _| id == map || tab.contains(&id)));
        }
        assert!(!active(|_, _| false));
        assert!(!active(|_, _| true));
    }

    #[test]
    fn wheel_and_arrows_follow_the_resolved_layout_and_cancel() {
        let (cfg, notes) = Config::parse(
            "[native]\nI = FRONTEND_UP\nK = FRONTEND_DOWN\n[menu : -]\nWheelUp = key:K\nWheelDown = key:I\n",
        );
        assert!(notes.is_empty(), "{notes:?}");
        let menu = cfg.chain("menu", false);
        let up = key_code("I").unwrap();
        let down = key_code("K").unwrap();
        let run = |held: &[u16]| axis(&cfg, &menu, held);
        assert_eq!(run(&[up]), Some(-1.0));
        assert_eq!(run(&[down]), Some(1.0));
        assert_eq!(run(&[WHEEL_UP]), Some(1.0));
        assert_eq!(run(&[WHEEL_DOWN]), Some(-1.0));
        assert_eq!(run(&[up, WHEEL_UP]), None);
        assert_eq!(run(&[up, WHEEL_DOWN]), Some(-1.0));
        assert_eq!(run(&[key_code("Up").unwrap()]), None);
        assert_eq!(run(&[]), None);
    }

    #[test]
    fn respects_overrides_unbinds_and_explicit_scroll_bindings() {
        for custom in ["", "key:Enter", "tap:key:I", "key:I key:Enter", "FRONTEND_ACCEPT", "key:I\nK = FRONTEND_RIGHT_AXIS_Y"] {
            let text = alloc::format!("[native]\nI = FRONTEND_UP\n[menu : -]\nWheelUp = {custom}\n");
            let (cfg, notes) = Config::parse(&text);
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(axis(&cfg, &cfg.chain("menu", false), &[WHEEL_UP]), None);
        }
    }

    #[test]
    fn a_native_binding_on_either_half_owns_the_axis() {
        for axis_name in ["FRONTEND_RIGHT_AXIS_Y", "FRONTEND_RIGHT_AXIS_Y-", "ID_189+"] {
            let text = alloc::format!("[native]\nI = FRONTEND_UP\nK = {axis_name}\n[menu : -]\nWheelUp = key:I\n");
            let (cfg, notes) = Config::parse(&text);
            assert!(notes.is_empty(), "{notes:?}");
            let menu = cfg.chain("menu", false);
            for key in [key_code("I").unwrap(), WHEEL_UP] {
                assert_eq!(axis(&cfg, &menu, &[key]), None, "{axis_name}");
            }
        }
    }

    #[test]
    fn shipped_wheel_controls_scroll_both_ways_without_a_second_binding() {
        let (cfg, _) = Config::parse(include_str!("../../../config/truekeys.ini"));
        let menu = cfg.chain("menu", false);
        assert_eq!(axis(&cfg, &menu, &[WHEEL_UP]), Some(-1.0));
        assert_eq!(axis(&cfg, &menu, &[WHEEL_DOWN]), Some(1.0));
        let map = cfg.with_layer(menu, "map");
        assert_eq!(axis(&cfg, &map, &[WHEEL_UP]), None);
    }
}
