//! Keys bound to one of the game's own actions (its controls), worked through
//! the script hook instead of a pad button: the game's controller shares one
//! button between several actions (LS: sprint, horn, nitrous), and these keys
//! give each action its own key. While such a key is held in its context, the
//! input poll asks `crate::trainer` to hold that control at 1.0 every script
//! update, and the key is taken away from every pad binding (it presses no
//! pad button). Needs build 1.0.2.1 (the script hook); without it the keys
//! are free again (Horn, Nitrous and Headlights then press their pad buttons,
//! as before).

use super::{Bindings, KeyState, MB_LEFT, MB_MIDDLE, MB_RIGHT, MB_X1, MB_X2, bound_vk_held};
use crate::vehicle::Seat;

/// The game's control ids: joaat of their names, each found in the title's
/// own control table (build 1.0.2.1, `.rdata` 0x6190040..0x6190da8, 858 ids).
pub(crate) mod control {
    pub(crate) const VEH_HORN: u32 = 0x63a0_d258;
    pub(crate) const VEH_CAR_BOOST: u32 = 0x31cb_d5fd;
    pub(crate) const VEH_HEADLIGHT: u32 = 0xf130_1666;
    pub(crate) const VEH_HEADLIGHT_NEXT: u32 = 0xde54_e22b;
    pub(crate) const VEH_DUCK: u32 = 0x5b36_90f2;
    pub(crate) const VEH_AUTODRIVE_TOGGLE: u32 = 0x3d02_8483;
    pub(crate) const CINEMATIC_CAM: u32 = 0x620a_6c5e;
    pub(crate) const VEH_INDICATOR_LEFT: u32 = 0x1036_a436;
    pub(crate) const VEH_INDICATOR_RIGHT: u32 = 0xc870_b7ed;
    pub(crate) const VEH_NEXT_RADIO: u32 = 0x22e0_f7e7;
    pub(crate) const VEH_PREV_RADIO: u32 = 0x9785_ce13;
    pub(crate) const VEH_RADIO_ON_OFF: u32 = 0xcd5e_4ff4;
    pub(crate) const VEH_EXIT: u32 = 0xfefa_b9b4;
    pub(crate) const TOGGLE_HOLSTER: u32 = 0xb238_fe0b;
    pub(crate) const VEH_TOGGLE_HOLSTER: u32 = 0x09ad_d391;
    pub(crate) const PHONE: u32 = 0x4cf8_71d0;
    pub(crate) const SWITCH_CHARACTER: u32 = 0x970e_ed9e;
    pub(crate) const CHARACTER_WHEEL: u32 = 0x972f_8d1e;
    pub(crate) const SPECIAL_ABILITY: u32 = 0xcee1_2b50;
    pub(crate) const SPRINT: u32 = 0x8ffc_75d6;
    pub(crate) const DUCK: u32 = 0xdb09_6b85;
    pub(crate) const JUMP: u32 = 0xd9d0_e1c0;
    pub(crate) const COVER: u32 = 0xde79_4e3e;
    pub(crate) const MAP: u32 = 0xe31c_6a41;
    pub(crate) const SKIP_CUTSCENE: u32 = 0xcdc4_e4e9;
}

/// Where the player is, as far as these keys care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    OnFoot,
    /// Driver or passenger of a car, bike or boat.
    Vehicle,
    /// Pilot of an aircraft.
    Pilot,
}

impl Place {
    pub(crate) fn of(seat: Seat) -> Place {
        match seat {
            Seat::None => Place::OnFoot,
            Seat::Driver | Seat::Wheelchair | Seat::Passenger => Place::Vehicle,
            Seat::AircraftPilot => Place::Pilot,
        }
    }
}

/// One key that works a game action: its `controls.ini` key, and the
/// control it holds on foot, in a vehicle and in the pilot's seat (0: none,
/// the key then keeps its pad bindings there).
#[derive(Clone, Copy, Debug)]
pub(crate) struct GameAction {
    pub(crate) key: &'static str,
    pub(crate) aliases: &'static [&'static str],
    on_foot: u32,
    vehicle: u32,
    pilot: u32,
}

impl GameAction {
    pub(crate) fn control(&self, place: Place) -> u32 {
        match place {
            Place::OnFoot => self.on_foot,
            Place::Vehicle => self.vehicle,
            Place::Pilot => self.pilot,
        }
    }
}

const fn veh(key: &'static str, aliases: &'static [&'static str], c: u32) -> GameAction {
    GameAction { key, aliases, on_foot: 0, vehicle: c, pilot: 0 }
}
const fn foot(key: &'static str, c: u32) -> GameAction {
    GameAction { key, aliases: &[], on_foot: c, vehicle: 0, pilot: 0 }
}
const fn anywhere(key: &'static str, c: u32) -> GameAction {
    GameAction { key, aliases: &[], on_foot: c, vehicle: c, pilot: c }
}

use control as k;

/// Every key that works a game action, in `CONTROLS`' order.
pub(crate) const GAME_ACTIONS: &[GameAction] = &[
    veh("horn", &[], k::VEH_HORN),
    veh("nitrous", &["n2o", "nitro"], k::VEH_CAR_BOOST),
    veh("headlights", &[], k::VEH_HEADLIGHT),
    veh("headlight_mode", &[], k::VEH_HEADLIGHT_NEXT),
    veh("vehicle_duck", &[], k::VEH_DUCK),
    veh("auto_drive", &[], k::VEH_AUTODRIVE_TOGGLE),
    veh("cinematic_camera", &[], k::CINEMATIC_CAM),
    veh("indicator_left", &[], k::VEH_INDICATOR_LEFT),
    veh("indicator_right", &[], k::VEH_INDICATOR_RIGHT),
    veh("radio_next", &[], k::VEH_NEXT_RADIO),
    veh("radio_previous", &[], k::VEH_PREV_RADIO),
    veh("radio_off", &[], k::VEH_RADIO_ON_OFF),
    veh("exit_vehicle", &[], k::VEH_EXIT),
    GameAction { key: "holster", aliases: &[], on_foot: k::TOGGLE_HOLSTER, vehicle: k::VEH_TOGGLE_HOLSTER, pilot: 0 },
    foot("sprint_on_foot", k::SPRINT),
    foot("jump_on_foot", k::JUMP),
    foot("crouch_on_foot", k::DUCK),
    foot("take_cover", k::COVER),
    foot("phone", k::PHONE),
    foot("switch_character", k::SWITCH_CHARACTER),
    foot("character_wheel", k::CHARACTER_WHEEL),
    foot("special_ability", k::SPECIAL_ABILITY),
    anywhere("map_key", k::MAP),
    anywhere("skip_cutscene", k::SKIP_CUTSCENE),
];

/// The keys that keep their pad method when the script hook is not there.
pub(crate) fn has_pad_fallback(key: &str) -> bool {
    matches!(key, "horn" | "nitrous" | "headlights")
}

/// What the keys bound to game actions do at this poll.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Held {
    /// The controls to hold (in `GAME_ACTIONS`' order, no repeats).
    pub(crate) controls: Vec<u32>,
    /// The keys and mouse buttons taken from the pad bindings.
    pub(crate) claimed: Vec<u8>,
    /// Pad buttons pressed besides the controls, for actions whose control alone the
    /// game was seen to ignore (`PAD_TOO`).
    pub(crate) buttons: u32,
}

/// Actions whose control, held through the script hook, did nothing in game (a tester
/// on 2026-12-16: Switch character, Character wheel, Special ability): they press their
/// pad button(s) as well. D-pad Down tapped switches, held opens the wheel.
const PAD_TOO: &[(&str, u32)] = &[
    ("switch_character", super::DOWN),
    ("character_wheel", super::DOWN),
    ("special_ability", super::LEFT_STICK | super::RIGHT_STICK),
];

/// On-foot action rows that press only their pad button there, not the action: the
/// button does the same thing and also answers the prompts that read it (a tester 12-18:
/// Space on Jump (on foot) left a focus menu's "Defuse [Space]" unanswered, Ctrl on Crouch
/// (on foot) the close-up read view's Exit), as the pad-button rows do (#1153).
const PAD_ONLY: &[(&str, u32)] = &[
    ("jump_on_foot", super::A),
    ("crouch_on_foot", super::B),
    ("take_cover", super::RIGHT_SHOULDER),
];

/// The game actions' keys at `place`: every key bound to an action that has a
/// control there is claimed (held or not, so a key half-way through a press
/// never reaches the pad), and the held ones' controls are held. Nothing
/// when `hook` (the script hook can set controls) is false.
pub(crate) fn poll(cfg: &Bindings, keys: &[KeyState], mb: u32, place: Place, hook: bool) -> Held {
    let mut held = Held::default();
    if !hook {
        return held;
    }
    for (action, vks) in GAME_ACTIONS.iter().zip(&cfg.actions) {
        let c = action.control(place);
        if c == 0 || vks.is_empty() {
            continue;
        }
        for &vk in vks {
            if !held.claimed.contains(&vk) {
                held.claimed.push(vk);
            }
        }
        if vks.iter().any(|&vk| bound_vk_held(keys, mb, vk)) {
            if let Some(&(_, bits)) = PAD_ONLY.iter().find(|(key, _)| *key == action.key)
                && place == Place::OnFoot
            {
                held.buttons |= bits;
                continue;
            }
            if !held.controls.contains(&c) {
                held.controls.push(c);
            }
            if let Some(&(_, bits)) = PAD_TOO.iter().find(|(key, _)| *key == action.key)
                && place == Place::OnFoot
            {
                held.buttons |= bits;
            }
        }
    }
    held
}

/// Whether any key is bound to a game action.
pub(crate) fn any_bound(cfg: &Bindings) -> bool {
    cfg.actions.iter().any(|vks| !vks.is_empty())
}

/// Whether held key `k` is (or is a side of) claimed key `vk`.
fn is_claimed_key(k: &KeyState, vk: u8) -> bool {
    match vk {
        0x10 => matches!(k.virtual_key, 0x10 | 0xA0 | 0xA1),
        0x11 => matches!(k.virtual_key, 0x11 | 0xA2 | 0xA3),
        0x12 => matches!(k.virtual_key, 0x12 | 0xA4 | 0xA5),
        _ => k.virtual_key == vk,
    }
}

/// `keys` and `mb` without the claimed keys and mouse buttons, so no pad
/// binding (or the Darner layout's stock keys) sees them.
pub(crate) fn without(claimed: &[u8], keys: &[KeyState], mb: u32) -> (Vec<KeyState>, u32) {
    let free = keys.iter().copied().filter(|k| !claimed.iter().any(|&vk| is_claimed_key(k, vk))).collect();
    let mut mb = mb;
    for &vk in claimed {
        mb &= !match vk {
            0x01 => MB_LEFT,
            0x02 => MB_RIGHT,
            0x04 => MB_MIDDLE,
            0x05 => MB_X1,
            0x06 => MB_X2,
            super::darner::WHEEL_UP => super::darner::MB_WHEEL_UP,
            super::darner::WHEEL_DOWN => super::darner::MB_WHEEL_DOWN,
            _ => 0,
        };
    }
    (free, mb)
}
