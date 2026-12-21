//! Keyboard rows that drive the game's own actions (Classic PC and Custom
//! layouts; the Darner layout's keys press their pad buttons). Each row of F1 > Key bindings named after a pad button (its
//! label says what that button does on foot) works the game action itself
//! through the script hook, never the pad button: Backspace on Cancel backs
//! out of a menu and does not crouch. Rows whose action on foot is their own
//! button's (A, B, Y, Interact / D-pad Right, RS; `0` below) press the pad
//! button there instead, so the prompts that read it answer. While such a key is held, the row's
//! action for where the player is and the menu actions of its button (the
//! game's frontend and script controls, which dialog prompts, minigames and
//! scripted screens read) are held at 1.0 each script update.
//!
//! Left to the pad button: the movement and look sticks and the triggers
//! (analog: movement, aiming, throttle), the rows with no verified action of
//! their own (the weapon wheel and the radio wheel, held with a stick; melee
//! on X; D-pad Down and Left, whose tap and hold differ), a row in a place
//! where it has no action (`0` below), and everything while the game's own
//! menus, the map, the weapon wheel or the phone are up: their screens read
//! the pad, and the game's scripts do not run under the pause menu. On the
//! phone the left mouse button selects and the right one goes back.
//!
//! Needs build 1.0.2.1 (the script hook); without it every row presses its
//! pad button as before.

use super::{Bindings, KeyState, actions::Place, bound_vk_held};
use std::time::{Duration, Instant};

/// The control ids: joaat of their `INPUT_` names, each found in the title's
/// control table (build 1.0.2.1, `.rdata` 0x6190040..0x6190da8).
pub(crate) mod control {
    pub(crate) const JUMP: u32 = 0xd9d0_e1c0;
    pub(crate) const DUCK: u32 = 0xdb09_6b85;
    pub(crate) const ENTER: u32 = 0xcefd_9220;
    pub(crate) const VEH_EXIT: u32 = 0xfefa_b9b4;
    pub(crate) const SPRINT: u32 = 0x8ffc_75d6;
    pub(crate) const LOOK_BEHIND: u32 = 0x9959_a6f0;
    pub(crate) const COVER: u32 = 0xde79_4e3e;
    pub(crate) const FRONTEND_PAUSE: u32 = 0xd82e_0bd2;
    pub(crate) const NEXT_CAMERA: u32 = 0x7f8d_09b8;
    pub(crate) const PHONE: u32 = 0x4cf8_71d0;
    pub(crate) const MAP: u32 = 0xe31c_6a41;
    pub(crate) const CONTEXT: u32 = 0xb73b_ca77;
    pub(crate) const SPECIAL_ABILITY: u32 = 0xcee1_2b50;
    pub(crate) const VEH_HANDBRAKE: u32 = 0x65d2_4c98;
    pub(crate) const VEH_FLY_YAW_LEFT: u32 = 0x3158_9ad1;
    pub(crate) const VEH_FLY_YAW_RIGHT: u32 = 0xbd14_3fc6;
    pub(crate) const VEH_FLY_ATTACK: u32 = 0x1d71_d7aa;
    pub(crate) const FRONTEND_ACCEPT: u32 = 0xc7b5_340a;
    pub(crate) const FRONTEND_CANCEL: u32 = 0x156f_7119;
    pub(crate) const FRONTEND_X: u32 = 0x6db8_c62f;
    pub(crate) const FRONTEND_Y: u32 = 0x7c01_62c0;
    pub(crate) const FRONTEND_RB: u32 = 0x17be_c168;
    pub(crate) const FRONTEND_LS: u32 = 0x43cd_a5b0;
    pub(crate) const FRONTEND_RS: u32 = 0x7da4_8d2a;
    pub(crate) const FRONTEND_SELECT: u32 = 0x1719_10dc;
    pub(crate) const FRONTEND_UP: u32 = 0x6319_db71;
    pub(crate) const FRONTEND_DOWN: u32 = 0x05ca_7c52;
    pub(crate) const FRONTEND_LEFT: u32 = 0xa65e_bab4;
    pub(crate) const FRONTEND_RIGHT: u32 = 0xdeb3_4313;
    pub(crate) const SCRIPT_RDOWN: u32 = 0x3793_3367;
    pub(crate) const SCRIPT_RRIGHT: u32 = 0x22a3_b800;
    pub(crate) const SCRIPT_RLEFT: u32 = 0xa4db_0458;
    pub(crate) const SCRIPT_RUP: u32 = 0x771d_6e13;
    pub(crate) const SCRIPT_RB: u32 = 0x91e9_231c;
    pub(crate) const SCRIPT_LS: u32 = 0xaadd_c975;
    pub(crate) const SCRIPT_RS: u32 = 0xd04e_9fe2;
    pub(crate) const SCRIPT_SELECT: u32 = 0xc872_2109;
    pub(crate) const SCRIPT_PAD_UP: u32 = 0x0dc1_5add;
    pub(crate) const SCRIPT_PAD_DOWN: u32 = 0xb1da_5574;
    pub(crate) const SCRIPT_PAD_LEFT: u32 = 0x1af8_1d9e;
    pub(crate) const SCRIPT_PAD_RIGHT: u32 = 0x82a9_b758;
    pub(crate) const CELLPHONE_CANCEL: u32 = 0xdd83_3287;
}

use control as c;

/// A row with no game action in a place, only the menu actions of its button.
pub(crate) const MENU_ONLY: u32 = u32::MAX;

/// One key row: its `controls.ini` names and built-in key (as the pad-button
/// bindings read them), its action on foot, in a vehicle and in the pilot's
/// seat (`0`: none there, the key presses its pad button; [`MENU_ONLY`]: only
/// the menu actions), and the menu actions of its button.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Row {
    pub(crate) names: &'static [&'static str],
    pub(crate) default: u8,
    foot: u32,
    vehicle: u32,
    pilot: u32,
    menu: &'static [u32],
}

impl Row {
    fn action(&self, place: Place) -> u32 {
        match place {
            Place::OnFoot => self.foot,
            Place::Vehicle => self.vehicle,
            Place::Pilot => self.pilot,
        }
    }
}

const A: &[u32] = &[c::FRONTEND_ACCEPT, c::SCRIPT_RDOWN];
const B: &[u32] = &[c::FRONTEND_CANCEL, c::SCRIPT_RRIGHT, c::CELLPHONE_CANCEL];

const fn row(names: &'static [&'static str], default: u8, foot: u32, vehicle: u32, pilot: u32, menu: &'static [u32]) -> Row {
    Row { names, default, foot, vehicle, pilot, menu }
}

/// Every key row that works game actions, with the names and built-in keys
/// of `build_bindings`' pad-button rows.
pub(crate) const ROWS: &[Row] = &[
    row(&["menu", "start"], 0x1B, c::FRONTEND_PAUSE, c::FRONTEND_PAUSE, c::FRONTEND_PAUSE, &[]),
    row(&["pause"], b'P', c::FRONTEND_PAUSE, c::FRONTEND_PAUSE, c::FRONTEND_PAUSE, &[]),
    // "Camera / View (Back)": everywhere the pad's View itself, whose own action is the camera
    // and whose hold the prompts read: a new map marker's "hold to show it on the map" did
    // nothing with NEXT_CAMERA alone on Classic PC and Custom (a tester's log, 12-21).
    row(&["view", "back", "select"], b'V', 0, 0, 0, &[c::FRONTEND_SELECT, c::SCRIPT_SELECT]),
    row(&["map"], b'M', c::MAP, c::MAP, c::MAP, &[]),
    // "Jump (A)": on foot the pad's A itself, which jumps and also answers the prompts
    // that read A there (greeting a character jumped instead on Classic PC and Custom with
    // the JUMP action alone, #1153); in menus it is held back and Confirm accepts (A and B
    // keep their menu presses off these rows, see `world_only`).
    // At the wheel Shift and Ctrl lean a bike and the handbrake and horn have
    // rows of their own, so A and LS keep the driving keys' handling there.
    row(&["a", "sprint"], 0x10, 0, 0, 0, &[]),
    row(&["confirm"], 0x0D, MENU_ONLY, MENU_ONLY, MENU_ONLY, A),
    // "Melee (X)": which melee control the pad press maps to is not known
    // (docs/controls-actions.md), so on foot it stays X; menus get their X.
    row(&["x", "jump"], 0x20, 0, 0, 0, &[c::FRONTEND_X, c::SCRIPT_RLEFT]),
    // "Crouch (B)": on foot the pad's B itself, which crouches and also answers the prompts
    // that read B there (a puzzle's "Take it out" on the B key did nothing with the DUCK
    // action alone and left a mission stuck, a tester 12-18). In menus it is held back
    // and Cancel backs out (`world_only`).
    row(&["b", "reload"], b'R', 0, 0, 0, &[]),
    row(&["cancel"], 0x08, MENU_ONLY, MENU_ONLY, MENU_ONLY, B),
    // "Enter vehicle (Y)": on foot the pad's Y itself, which enters and hijacks and also
    // works the prompts that read Y there (the trunk: the ENTER action alone left it shut
    // on Classic PC and Custom, 2026-12-17). At the wheel too the pad's Y itself: a rideshare
    // job's ride kept the player in the seat and its hold-to-skip prompt did nothing with the
    // exit action held (a tester's log, 12-19). Piloting keeps the exit action.
    row(&["y", "enter_vehicle"], b'F', 0, 0, c::VEH_EXIT, &[c::FRONTEND_Y, c::SCRIPT_RUP]),
    // "Interact (D-pad Right)": on foot the pad's D-pad Right itself, the context action
    // and every prompt that reads it (studying an animal did nothing with CONTEXT alone,
    // a tester 12-18).
    row(&["interact"], b'E', 0, 0, 0, &[c::FRONTEND_RIGHT, c::SCRIPT_PAD_RIGHT]),
    // "Cover / Next inventory (RB)": on foot the pad's RB itself (cover, and the prompts
    // that read RB).
    row(&["rb", "cover"], b'Q', 0, 0, 0, &[c::FRONTEND_RB, c::SCRIPT_RB]),
    // "Sprint / Horn (LS)"
    row(&["ls", "crouch"], 0x11, c::SPRINT, 0, 0, &[c::FRONTEND_LS, c::SCRIPT_LS]),
    // "Look behind (RS)": on foot the pad's RS itself (a thrown item's arc, shown on this
    // key while aiming, did nothing with LOOK_BEHIND alone, a tester 12-18).
    row(&["rs", "look_behind"], b'C', 0, 0, 0, &[c::FRONTEND_RS, c::SCRIPT_RS]),
    // "Focus / Special (LS+RS)"
    row(&["focus"], 0, c::SPECIAL_ABILITY, 0, 0, &[]),
    // "D-pad Up (Phone)"
    // On foot and in a vehicle the pad's D-pad Up itself: tapped it takes the phone out, held
    // it opens an app (the PHONE action alone only ever tapped, a tester 12-18), and a gas
    // station's Services menu in a car, which reads the pad, steps up (a tester 12-18).
    row(&["dpadup", "dpad_up"], 0x26, 0, 0, 0, &[c::FRONTEND_UP, c::SCRIPT_PAD_UP]),
    row(&["dpaddown", "dpad_down"], 0x28, 0, 0, 0, &[c::FRONTEND_DOWN, c::SCRIPT_PAD_DOWN]),
    row(&["dpadleft", "dpad_left"], 0x25, 0, 0, 0, &[c::FRONTEND_LEFT, c::SCRIPT_PAD_LEFT]),
    row(&["dpadright", "dpad_right"], 0x27, 0, 0, 0, &[c::FRONTEND_RIGHT, c::SCRIPT_PAD_RIGHT]),
    // "Driving handbrake (A)": at the wheel the pad's A itself (`eval_buttons`), which is the
    // handbrake and also answers the prompts that read A there. The HANDBRAKE action alone
    // left a gas station's services prompt (A) unanswered (a tester, 12-18), as JUMP did
    // greeting on foot (#1153).
    // Its built-in key is Space, as the handbrake binding's (`Bindings::handbrake_vk`): with
    // the row unset Confirm kept Space at the wheel, so held it never pressed A for a gas
    // station's hold prompt (a tester's log, 12-18).
    row(&["handbrake", "driverhandbrake"], 0x20, 0, 0, 0, &[]),
    // The pilot's yaw and fire.
    row(&["flight_yaw_left", "flightyawleft"], 0, 0, 0, c::VEH_FLY_YAW_LEFT, &[]),
    row(&["flight_yaw_right", "flightyawright"], 0, 0, 0, c::VEH_FLY_YAW_RIGHT, &[]),
    row(&["flight_fire", "flightfire"], 0, 0, 0, c::VEH_FLY_ATTACK, &[]),
];

/// What the rows do at this poll: the controls to hold and the keys and
/// mouse buttons taken from the pad bindings.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Held {
    pub(crate) controls: Vec<u32>,
    pub(crate) claimed: Vec<u8>,
}

/// Rows whose button means something else in menus (A accept, B back):
/// their keys press nothing there, Confirm and Cancel do that.
fn world_only(row: &Row) -> bool {
    matches!(row.names[0], "a" | "b")
}

/// The rows' keys (`keys`, in [`ROWS`]' order) at `place`: every key of a row
/// with an action there is claimed, held or not, so a key half-way through a
/// press never reaches the pad; a held one holds the row's action and its
/// button's menu actions. When `on` is false (no script hook, a game menu,
/// the map, the wheel or the phone up) nothing is held; with `menus` (the
/// hook is up and a menu is) the Jump and Crouch keys are still claimed, so
/// they do not accept or back out.
pub(crate) fn poll(rows_keys: &[Vec<u8>], keys: &[KeyState], mb: u32, place: Place, on: bool, menus: bool) -> Held {
    let mut held = Held::default();
    if !on {
        if menus {
            // A key the player also put on Confirm or Cancel stays free: it accepts or backs out.
            let menu_keys: Vec<u8> = ROWS
                .iter()
                .zip(rows_keys)
                .filter(|(r, _)| matches!(r.names[0], "confirm" | "cancel"))
                .flat_map(|(_, vks)| vks.iter().copied())
                .collect();
            for (_, vks) in ROWS.iter().zip(rows_keys).filter(|(r, _)| world_only(r)) {
                for &vk in vks {
                    if !menu_keys.contains(&vk) && !held.claimed.contains(&vk) {
                        held.claimed.push(vk);
                    }
                }
            }
        }
        return held;
    }
    // Keys of the Jump row on foot, where it presses the pad's A: Confirm (the same button) leaves
    // them to it, so a key on both answers A's prompts there (#1153).
    let pad_a: Vec<u8> = ROWS
        .iter()
        .zip(rows_keys)
        .filter(|(r, _)| (place == Place::OnFoot && r.names[0] == "a" && r.action(place) == 0)
            // At the wheel the handbrake key presses A (`eval_buttons`): Confirm leaves it.
            || (place == Place::Vehicle && r.names[0] == "handbrake"))
        .flat_map(|(_, vks)| vks.iter().copied())
        .collect();
    // The same for the Crouch (B) row and Cancel: a key on both presses the pad's B on foot,
    // which crouches and backs out (#1139's R on both), and at the wheel, where a gas station's
    // Services menu (no menu Darner knows) backs out on B (a tester's log, 12-18).
    let pad_b: Vec<u8> = ROWS
        .iter()
        .zip(rows_keys)
        .filter(|(r, _)| matches!(place, Place::OnFoot | Place::Vehicle) && r.names[0] == "b" && r.action(place) == 0)
        .flat_map(|(_, vks)| vks.iter().copied())
        .collect();
    for (row, vks) in ROWS.iter().zip(rows_keys) {
        let action = row.action(place);
        if action == 0 || vks.is_empty() {
            continue;
        }
        let shared = |vk: &u8| (row.names[0] == "confirm" && pad_a.contains(vk))
            || (row.names[0] == "cancel" && pad_b.contains(vk));
        let vks: Vec<u8> = vks.iter().copied().filter(|vk| !shared(vk)).collect();
        for &vk in &vks {
            if !held.claimed.contains(&vk) {
                held.claimed.push(vk);
            }
        }
        if !vks.iter().any(|&vk| bound_vk_held(keys, mb, vk)) {
            continue;
        }
        let actions = (action != MENU_ONLY).then_some(action).into_iter().chain(row.menu.iter().copied());
        for a in actions {
            if !held.controls.contains(&a) {
                held.controls.push(a);
            }
        }
    }
    held
}

/// How long a key on both Map and Camera / View (Back) is held before it counts as a hold
/// and presses the pad's View.
const MAP_VIEW_HOLD: Duration = Duration::from_millis(300);
/// How long a tap of that key holds the map action: about one tap's worth.
const MAP_TAP_PULSE: Duration = Duration::from_millis(120);

/// A key on both the Map row and the Camera / View (Back) row (a tester, 12-21): a tap opens the
/// map, a hold presses the pad's View, whose hold the prompts read (a new map marker's "hold to
/// show it on the map"). With the Map row alone the map opened the moment the key went down, so
/// no hold was ever seen.
#[derive(Debug, Default)]
pub(crate) struct MapViewSplit {
    down_since: Option<Instant>,
    passed: bool,
    pulse_until: Option<Instant>,
}

impl MapViewSplit {
    pub(crate) const fn new() -> Self {
        Self { down_since: None, passed: false, pulse_until: None }
    }

    /// Rewrites `held` (from [`poll`] with the same keys) for the shared keys at `now`.
    pub(crate) fn apply(&mut self, rows_keys: &[Vec<u8>], keys: &[KeyState], mb: u32, on: bool, now: Instant, held: &mut Held) {
        let of = |name: &str| ROWS.iter().zip(rows_keys).find(|(r, _)| r.names[0] == name).map(|(_, v)| v.as_slice()).unwrap_or(&[]);
        let (map, view) = (of("map"), of("view"));
        let shared: Vec<u8> = map.iter().copied().filter(|vk| *vk != 0 && view.contains(vk)).collect();
        if !on || shared.is_empty() {
            *self = Self::default();
            return;
        }
        let map_other = map.iter().any(|&vk| !shared.contains(&vk) && bound_vk_held(keys, mb, vk));
        let pressed = shared.iter().any(|&vk| bound_vk_held(keys, mb, vk));
        if pressed {
            let since = *self.down_since.get_or_insert(now);
            self.pulse_until = None;
            if now.duration_since(since) >= MAP_VIEW_HOLD {
                self.passed = true;
            }
        } else {
            if self.down_since.is_some() && !self.passed {
                self.pulse_until = Some(now + MAP_TAP_PULSE);
            }
            self.down_since = None;
            self.passed = false;
        }
        let pulse = self.pulse_until.is_some_and(|until| now < until);
        if !pulse {
            self.pulse_until = None;
        }
        if !map_other && !pulse {
            held.controls.retain(|&control| control != c::MAP);
        } else if pulse && !held.controls.contains(&c::MAP) {
            held.controls.push(c::MAP);
        }
        if self.passed {
            // The hold: the keys reach the pad bindings, which press View.
            held.claimed.retain(|vk| !shared.contains(vk));
        }
    }
}

/// The rows' keys as `build_bindings` reads them (`key_for`: the first name
/// set, else the built-in key; `0` is none).
/// Enter on the Jump row and Backspace on the Crouch row (saved by older
/// layouts, where those rows also accepted and backed out) count as Confirm
/// and Cancel keys: they accept and back out and never jump or crouch.
pub(crate) fn rows_keys(key_for: impl Fn(&[&str], u8) -> Vec<u8>) -> Vec<Vec<u8>> {
    let mut keys: Vec<Vec<u8>> =
        ROWS.iter().map(|r| key_for(r.names, r.default).into_iter().filter(|&vk| vk != 0).collect()).collect();
    let at = |name: &str| ROWS.iter().position(|r| r.names[0] == name);
    for (from, to, vk) in [("a", "confirm", 0x0D), ("b", "cancel", 0x08)] {
        let (Some(from), Some(to)) = (at(from), at(to)) else { continue };
        if keys[from].contains(&vk) {
            keys[from].retain(|&k| k != vk);
            if !keys[to].contains(&vk) {
                keys[to].push(vk);
            }
        }
    }
    keys
}

/// Whether the rows work game actions for `cfg` now: Classic PC and Custom only. In the
/// Darner layout (the previous release had them there too) its keys press their pad buttons again:
/// with the rows Shift forced a jump instead of A's sprint, and its stand-in keys (Q, E, F,
/// ...) pressed nothing in play, which broke prompts, interactions and apps that read the
/// pad (three players' reports on 2026-12-16).
pub(crate) fn active(cfg: &Bindings, hook: bool, ui_up: bool) -> bool {
    cfg.darner.is_none() && hook && !ui_up
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(vk: u8) -> KeyState {
        KeyState { virtual_key: vk, ..Default::default() }
    }

    fn keys_of(names: &[&str], vks: &[u8]) -> Vec<Vec<u8>> {
        ROWS.iter().map(|r| if r.names.iter().any(|n| names.contains(n)) { vks.to_vec() } else { Vec::new() }).collect()
    }

    #[test]
    fn the_ids_are_the_hashes_of_their_names() {
        for (name, id) in [
            ("INPUT_JUMP", c::JUMP),
            ("INPUT_DUCK", c::DUCK),
            ("INPUT_ENTER", c::ENTER),
            ("INPUT_VEH_EXIT", c::VEH_EXIT),
            ("INPUT_SPRINT", c::SPRINT),
            ("INPUT_LOOK_BEHIND", c::LOOK_BEHIND),
            ("INPUT_COVER", c::COVER),
            ("INPUT_FRONTEND_PAUSE", c::FRONTEND_PAUSE),
            ("INPUT_NEXT_CAMERA", c::NEXT_CAMERA),
            ("INPUT_PHONE", c::PHONE),
            ("INPUT_MAP", c::MAP),
            ("INPUT_CONTEXT", c::CONTEXT),
            ("INPUT_SPECIAL_ABILITY", c::SPECIAL_ABILITY),
            ("INPUT_VEH_HANDBRAKE", c::VEH_HANDBRAKE),
            ("INPUT_VEH_FLY_YAW_LEFT", c::VEH_FLY_YAW_LEFT),
            ("INPUT_VEH_FLY_YAW_RIGHT", c::VEH_FLY_YAW_RIGHT),
            ("INPUT_VEH_FLY_ATTACK", c::VEH_FLY_ATTACK),
            ("INPUT_FRONTEND_ACCEPT", c::FRONTEND_ACCEPT),
            ("INPUT_FRONTEND_CANCEL", c::FRONTEND_CANCEL),
            ("INPUT_FRONTEND_X", c::FRONTEND_X),
            ("INPUT_FRONTEND_Y", c::FRONTEND_Y),
            ("INPUT_FRONTEND_RB", c::FRONTEND_RB),
            ("INPUT_FRONTEND_LS", c::FRONTEND_LS),
            ("INPUT_FRONTEND_RS", c::FRONTEND_RS),
            ("INPUT_FRONTEND_SELECT", c::FRONTEND_SELECT),
            ("INPUT_FRONTEND_UP", c::FRONTEND_UP),
            ("INPUT_FRONTEND_DOWN", c::FRONTEND_DOWN),
            ("INPUT_FRONTEND_LEFT", c::FRONTEND_LEFT),
            ("INPUT_FRONTEND_RIGHT", c::FRONTEND_RIGHT),
            ("INPUT_SCRIPT_RDOWN", c::SCRIPT_RDOWN),
            ("INPUT_SCRIPT_RRIGHT", c::SCRIPT_RRIGHT),
            ("INPUT_SCRIPT_RLEFT", c::SCRIPT_RLEFT),
            ("INPUT_SCRIPT_RUP", c::SCRIPT_RUP),
            ("INPUT_SCRIPT_RB", c::SCRIPT_RB),
            ("INPUT_SCRIPT_LS", c::SCRIPT_LS),
            ("INPUT_SCRIPT_RS", c::SCRIPT_RS),
            ("INPUT_SCRIPT_SELECT", c::SCRIPT_SELECT),
            ("INPUT_SCRIPT_PAD_UP", c::SCRIPT_PAD_UP),
            ("INPUT_SCRIPT_PAD_DOWN", c::SCRIPT_PAD_DOWN),
            ("INPUT_SCRIPT_PAD_LEFT", c::SCRIPT_PAD_LEFT),
            ("INPUT_SCRIPT_PAD_RIGHT", c::SCRIPT_PAD_RIGHT),
            ("INPUT_CELLPHONE_CANCEL", c::CELLPHONE_CANCEL),
        ] {
            assert_eq!(crate::trainer::joaat(name), id, "{name}");
        }
    }

    #[test]
    fn the_crouch_key_on_foot_is_the_pads_b() {
        // A puzzle's "Take it out" reads the pad's B (the prompt shows the Crouch key): on
        // foot the key is not claimed, so it presses B, which crouches.
        let rows = keys_of(&["reload"], &[0x08]);
        assert_eq!(poll(&rows, &[key(0x08)], 0, Place::OnFoot, true, false), Held::default());
        // In a menu the key is still taken, so it does not back out.
        let menu = poll(&rows, &[key(0x08)], 0, Place::OnFoot, false, true);
        assert!(menu.controls.is_empty() && menu.claimed == vec![0x08]);
        // Cancel is not taken in a menu: it presses B there.
        assert_eq!(poll(&keys_of(&["cancel"], &[0x08]), &[key(0x08)], 0, Place::OnFoot, false, true), Held::default());
        // In a vehicle B has no single action: the key stays on the pad button.
        assert_eq!(poll(&rows, &[key(0x08)], 0, Place::Vehicle, true, false), Held::default());
    }

    #[test]
    fn a_crouch_key_also_on_cancel_backs_out_in_menus() {
        // Issue #1139: reload = R and cancel = Backspace, R: R backs out in menus.
        let keys = rows_keys(|names, _| match names[0] {
            "b" => vec![b'R'],
            "cancel" => vec![0x08, b'R'],
            _ => Vec::new(),
        });
        let menu = poll(&keys, &[key(b'R')], 0, Place::OnFoot, false, true);
        assert!(!menu.claimed.contains(&b'R'), "{:?}", menu.claimed);
        // In play on foot it presses the pad's B, which crouches and backs out.
        let play = poll(&keys, &[key(b'R')], 0, Place::OnFoot, true, false);
        assert!(!play.claimed.contains(&b'R'), "{:?}", play.claimed);
    }

    #[test]
    fn cancel_only_backs_out_and_never_crouches() {
        let rows = keys_of(&["cancel"], &[0x08]);
        for place in [Place::OnFoot, Place::Vehicle, Place::Pilot] {
            let held = poll(&rows, &[key(0x08)], 0, place, true, false);
            assert_eq!(held.claimed, vec![0x08]);
            assert!(!held.controls.contains(&c::DUCK));
            assert_eq!(held.controls, vec![c::FRONTEND_CANCEL, c::SCRIPT_RRIGHT, c::CELLPHONE_CANCEL]);
        }
    }

    #[test]
    fn the_jump_key_on_foot_is_the_pads_a() {
        // #1153: greeting a character reads the pad's A (the prompt shows the Jump key);
        // on foot the key is not claimed, so it presses A.
        let rows = keys_of(&["a"], &[0x20]);
        assert_eq!(poll(&rows, &[key(0x20)], 0, Place::OnFoot, true, false), Held::default());
        // In menus it is still held back (Confirm accepts there).
        assert!(poll(&rows, &[key(0x20)], 0, Place::OnFoot, false, true).claimed.contains(&0x20));
        // The reporter's rows: Space on Jump (A) and on Confirm. On foot it presses A;
        // in a vehicle Confirm still has it (accepts only, A there is the handbrake).
        let both = keys_of(&["a", "confirm"], &[0x20]);
        assert_eq!(poll(&both, &[key(0x20)], 0, Place::OnFoot, true, false), Held::default());
        let drive = poll(&both, &[key(0x20)], 0, Place::Vehicle, true, false);
        assert!(drive.claimed.contains(&0x20) && drive.controls.contains(&c::FRONTEND_ACCEPT));
        // In menus Space accepts (it is a Confirm key): not held back.
        assert!(!poll(&both, &[key(0x20)], 0, Place::OnFoot, false, true).claimed.contains(&0x20));
    }

    #[test]
    fn confirm_leaves_the_handbrake_key_to_the_pads_a_at_the_wheel() {
        // A tester's rows: Space on Handbrake and on Confirm. At the wheel Space presses A
        // (handbrake, and a gas station's A prompt); on foot Confirm still has it.
        let both = keys_of(&["handbrake", "confirm"], &[0x20]);
        assert!(!poll(&both, &[key(0x20)], 0, Place::Vehicle, true, false).claimed.contains(&0x20));
        assert!(poll(&both, &[key(0x20)], 0, Place::OnFoot, true, false).claimed.contains(&0x20));
    }

    #[test]
    fn an_unset_handbrake_row_is_space_and_confirm_leaves_it_at_the_wheel() {
        // A tester's controls.ini had Space on Confirm and no handbrake line.
        let keys = rows_keys(|names, default| {
            if names.contains(&"confirm") { vec![0x20] } else if default != 0 { vec![default] } else { Vec::new() }
        });
        assert!(!poll(&keys, &[key(0x20)], 0, Place::Vehicle, true, false).claimed.contains(&0x20));
    }

    #[test]
    fn a_key_on_map_and_view_taps_the_map_and_holds_view() {
        let rows = keys_of(&["map", "view"], &[0x09]);
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let step = |split: &mut MapViewSplit, down: bool, at: Instant| {
            let keys: Vec<KeyState> = if down { vec![key(0x09)] } else { Vec::new() };
            let mut held = poll(&rows, &keys, 0, Place::OnFoot, true, false);
            split.apply(&rows, &keys, 0, true, at, &mut held);
            held
        };
        // A tap: nothing while down, the map action for a moment after it.
        let mut split = MapViewSplit::default();
        let down = step(&mut split, true, ms(0));
        assert!(down.controls.is_empty() && down.claimed.contains(&0x09));
        let up = step(&mut split, false, ms(100));
        assert_eq!(up.controls, vec![c::MAP]);
        assert!(step(&mut split, false, ms(300)).controls.is_empty());
        // A hold: past 300 ms the key goes to the pad (View), and never opens the map.
        let mut split = MapViewSplit::default();
        step(&mut split, true, ms(0));
        let held = step(&mut split, true, ms(350));
        assert!(held.controls.is_empty() && !held.claimed.contains(&0x09));
        assert!(step(&mut split, false, ms(2000)).controls.is_empty());
    }

    #[test]
    fn a_map_key_of_its_own_still_opens_the_map_at_once() {
        let rows = keys_of(&["map"], &[b'M']);
        let mut held = poll(&rows, &[key(b'M')], 0, Place::OnFoot, true, false);
        MapViewSplit::default().apply(&rows, &[key(b'M')], 0, true, Instant::now(), &mut held);
        assert_eq!(held.controls, vec![c::MAP]);
    }

    #[test]
    fn the_view_rows_key_presses_the_pads_view_everywhere() {
        // A tester's Tab on Camera / View (Back): a new map marker's hold prompt reads the
        // pad's View, so the key is never claimed for an action of its own.
        let rows = keys_of(&["view"], &[0x09]);
        for place in [Place::OnFoot, Place::Vehicle, Place::Pilot] {
            assert_eq!(poll(&rows, &[key(0x09)], 0, place, true, false), Held::default());
        }
    }

    #[test]
    fn cancel_leaves_the_b_rows_key_to_the_pads_b_at_the_wheel() {
        // A tester's rows: R on Crouch / Back (B) and on Cancel; the Services menu reads B.
        let both = keys_of(&["b", "cancel"], &[b'R']);
        assert!(!poll(&both, &[key(b'R')], 0, Place::Vehicle, true, false).claimed.contains(&b'R'));
    }

    #[test]
    fn rows_follow_the_place_and_go_quiet_when_off() {
        let rows = keys_of(&["enter_vehicle"], b"F");
        // On foot F presses the pad's Y (the trunk and other Y prompts read it): not claimed.
        assert_eq!(poll(&rows, &[key(b'F')], 0, Place::OnFoot, true, false), Held::default());
        // At the wheel too (a rideshare ride's exit and skip read Y).
        assert_eq!(poll(&rows, &[key(b'F')], 0, Place::Vehicle, true, false), Held::default());
        assert_eq!(poll(&rows, &[key(b'F')], 0, Place::Pilot, true, false).controls[0], c::VEH_EXIT);
        // Bound, not held: claimed, nothing held.
        let idle = poll(&rows, &[], 0, Place::Pilot, true, false);
        assert!(idle.controls.is_empty() && idle.claimed == b"F");
        // Off (no hook, a menu, the phone): the pad buttons as before.
        assert_eq!(poll(&rows, &[key(b'F')], 0, Place::OnFoot, false, false), Held::default());
    }

    #[test]
    fn rows_without_a_verified_action_keep_their_button() {
        let rows = keys_of(&["jump", "dpad_down", "dpad_left"], b"K");
        assert!(poll(&rows, &[key(b'K')], 0, Place::OnFoot, true, false).claimed.is_empty());
    }

    #[test]
    fn saved_enter_and_backspace_on_jump_and_crouch_are_menu_keys() {
        // An older Darner layout: sprint = Shift, Enter; reload = R, Backspace; confirm / cancel none.
        let keys = rows_keys(|names, _| match names[0] {
            "a" => vec![0x10, 0x0D],
            "b" => vec![b'R', 0x08],
            _ => Vec::new(),
        });
        let row = |n: &str| &keys[ROWS.iter().position(|r| r.names[0] == n).unwrap()];
        assert_eq!(row("a"), &vec![0x10]);
        assert_eq!(row("b"), &vec![b'R']);
        assert_eq!(row("confirm"), &vec![0x0D]);
        assert_eq!(row("cancel"), &vec![0x08]);
        // In a menu Enter and Backspace stay free, so they press A and B there.
        assert!(poll(&keys, &[key(0x0D), key(0x08)], 0, Place::OnFoot, false, true).claimed == vec![0x10, b'R']);
        // In play they accept / back out and do not jump or crouch.
        let play = poll(&keys, &[key(0x0D)], 0, Place::OnFoot, true, false);
        assert!(!play.controls.contains(&c::JUMP) && play.controls.contains(&c::FRONTEND_ACCEPT));
    }

    #[test]
    fn a_rows_names_match_the_pad_bindings() {
        // Every row's first name is a key row or a pad-button name the bindings read.
        for r in ROWS {
            assert!(!r.names.is_empty());
        }
        assert_eq!(rows_keys(|_, d| vec![d]).len(), ROWS.len());
        // A built-in key of 0 (no key) is left out.
        assert!(rows_keys(|_, d| vec![d]).iter().zip(ROWS).all(|(k, r)| r.default != 0 || k.is_empty()));
    }
}
