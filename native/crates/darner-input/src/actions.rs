//! Keys bound to one of the game's own actions. The game's pad has several actions on one button (LS: sprint, horn, nitrous); these keys give each
//! its own. While such a key is held where its action exists, the game's control for it is held by the program around ([`crate::Host::hold`]), and no
//! line of `bindings.ini` sees the key. (Darner's `gameinput/mouse/actions.rs` and its pilot's and drag keys, GPL-3.0-or-later.) The keys are lines
//! of Darner's `controls.ini`.
use std::sync::{Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use crate::keys::Keys;
use crate::native_actions::PadLayout;
use crate::pad::{B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, PadState, RIGHT_SHOULDER, RIGHT_STICK, X};
use crate::vehicle::Seat;
use crate::ways::{self, Melee};

/// A key's line, and the control it holds on foot, in a vehicle and in the pilot's seat (the hash of the control's name; 0: none there).
struct Action {
    line: &'static str,
    controls: [u32; 3],
}

const fn action(line: &'static str, foot: u32, vehicle: u32, pilot: u32) -> Action {
    Action { line, controls: [foot, vehicle, pilot] }
}

const ACTIONS: [Action; 21] = [
    action("nitrous", 0, 0x31cb_d5fd, 0),
    action("headlight_mode", 0, 0xde54_e22b, 0),
    action("vehicle_duck", 0, 0x5b36_90f2, 0),
    action("auto_drive", 0, 0x3d02_8483, 0),
    action("cinematic_camera", 0, 0x620a_6c5e, 0),
    action("indicator_left", 0, 0x1036_a436, 0),
    action("indicator_right", 0, 0xc870_b7ed, 0),
    action("radio_next", 0, 0x22e0_f7e7, 0),
    action("radio_previous", 0, 0x9785_ce13, 0),
    action("radio_off", 0, 0xcd5e_4ff4, 0),
    action("exit_vehicle", 0, 0xfefa_b9b4, 0),
    action("holster", 0xb238_fe0b, 0x09ad_d391, 0),
    action("jump_on_foot", 0xd9d0_e1c0, 0, 0),
    action("crouch_on_foot", 0xdb09_6b85, 0, 0),
    action("take_cover", 0xde79_4e3e, 0, 0),
    action("phone", 0x4cf8_71d0, 0, 0),
    action("switch_character", 0x970e_ed9e, 0, 0),
    action("character_wheel", 0x972f_8d1e, 0, 0),
    action("special_ability", FOCUS, 0, 0),
    action("map_key", 0xe31c_6a41, 0xe31c_6a41, 0xe31c_6a41),
    action("skip_cutscene", 0xcdc4_e4e9, 0xcdc4_e4e9, 0xcdc4_e4e9),
];
const NITROUS: usize = 0;

/// On foot these press their button and not the control: it does the same, and answers the prompts that ask for it. The first two are the buttons of the
/// game's own layout "Classic", as `bindings.ini` names them; in another layout of the game's the action is on another button ([`foot_button`]).
const MOVED: [(&str, u32); 2] = [("jump_on_foot", X), ("crouch_on_foot", LEFT_STICK)];
const BUTTON_ONLY: [(&str, u32); 1] = [("take_cover", RIGHT_SHOULDER)];
/// ... and these their button besides the control, which the game was seen to pass over.
const BUTTON_TOO: [(&str, u32); 3] = [("switch_character", DOWN), ("character_wheel", DOWN), ("special_ability", LEFT_STICK | RIGHT_STICK)];

/// The other keys, by their place in [`Bound::others`].
const OTHERS: [&str; 8] =
    ["radio_wheel", "left_stick_drag", "right_stick_drag", "flight_throttle_up", "flight_throttle_down", "flight_roll_left", "flight_roll_right", "flight_fire"];
const RADIO: usize = 0;
const DRAGS: [usize; 2] = [1, 2];
const PILOT: std::ops::Range<usize> = 3..8;

/// The button that does what the line says on foot, in the layout the game has for its pad.
fn foot_button(line: &str, layout: PadLayout) -> Option<u32> {
    let of = |all: &[(&str, u32)]| all.iter().find(|(l, _)| *l == line).map(|(_, bits)| *bits);
    of(&MOVED).map(|bits| crate::mnk::route_bits(layout, bits)).or_else(|| of(&BUTTON_ONLY))
}

struct Bound {
    actions: [Vec<u8>; ACTIONS.len()],
    others: [Vec<u8>; OTHERS.len()],
}

static BOUND: RwLock<Bound> = RwLock::new(Bound { actions: [const { Vec::new() }; ACTIONS.len()], others: [const { Vec::new() }; OTHERS.len()] });
static GAS_AND_NITROUS: Mutex<Option<Instant>> = Mutex::new(None);
/// Nitrous presses LS only once the gas was down for this long with it: sooner it would be the horn.
const NITROUS_AFTER: Duration = Duration::from_millis(60);

/// Whether a line of `controls.ini` is one of these keys'.
pub fn is(line: &str) -> bool {
    ACTIONS.iter().any(|a| a.line == line) || OTHERS.contains(&line)
}

/// Takes the keys from Darner's `controls.ini`, whose lines `get` reads.
pub fn bind(get: impl Fn(&str) -> Option<String>) {
    let keys = |line: &str| -> Vec<u8> {
        let said = get(line).or_else(|| if line == "nitrous" { get("n2o").or_else(|| get("nitro")) } else { None }).unwrap_or_default();
        said.split(',').filter_map(crate::mnk::key).collect()
    };
    let bound = Bound { actions: std::array::from_fn(|i| keys(ACTIONS[i].line)), others: std::array::from_fn(|i| keys(OTHERS[i])) };
    *BOUND.write().unwrap_or_else(PoisonError::into_inner) = bound;
}

/// What these keys do in a frame.
#[derive(Default)]
pub(crate) struct Taken {
    /// Keys and buttons of the mouse that nothing else is given.
    pub claimed: Keys,
    buttons: u32,
    nitrous: bool,
    /// RT and LT, and the left stick to the side, of a pilot.
    throttle: [f32; 2],
    roll: f32,
    /// A pilot has a key of its own to roll to the left, to the right.
    pub rolls: [bool; 2],
}

/// Which of the sticks (left, right) the mouse places while a key for that is held.
pub(crate) fn drags(held: impl Fn(u8) -> bool) -> [bool; 2] {
    let bound = BOUND.read().unwrap_or_else(PoisonError::into_inner);
    DRAGS.map(|i| bound.others[i].iter().any(|&vk| held(vk)))
}

/// The control for the focus.
const FOCUS: u32 = 0xcee1_2b50;

/// `held`: whether a key of the frame is. `world`: the game is played, with no menu, map or wheel over it. `wheel`: one of the game's wheels is up.
/// `focus`: the keys `bindings.ini` has for both sticks' buttons. These two are the focus in one of the game's layouts for the pad and something else in
/// another, so on foot such a key holds the control as well.
pub(crate) fn poll(held: impl Fn(u8) -> bool, focus: &[u8], seat: Seat, world: bool, wheel: bool) -> Taken {
    let mut taken = Taken::default();
    if !world {
        crate::hold(&[]);
        return taken;
    }
    let bound = BOUND.read().unwrap_or_else(PoisonError::into_inner);
    let claims = |taken: &mut Taken, keys: &[u8]| {
        for &vk in keys {
            taken.claimed.insert(vk);
            crate::mnk::key_sides(vk).into_iter().for_each(|side| taken.claimed.insert(side));
        }
        keys.iter().any(|&vk| held(vk))
    };
    let place = match seat {
        Seat::None => 0,
        Seat::AircraftPilot => 2,
        _ => 1,
    };
    let (mut controls, mut buttons, mut nitrous) = (Vec::new(), 0, false);
    let button = |of: &[(&str, u32)], line| of.iter().find(|(l, _)| place == 0 && *l == line).map(|(_, bits)| *bits);
    // (Without the controls a key keeps what `bindings.ini` has it do. On a wheel, they are the wheel's.)
    if !wheel && crate::controls_ready() {
        for (i, (action, keys)) in ACTIONS.iter().zip(&bound.actions).enumerate().filter(|(_, (a, _))| a.controls[place] != 0) {
            if !claims(&mut taken, keys) {
                continue;
            }
            nitrous |= i == NITROUS;
            if let Some(bits) = foot_button(action.line, crate::native_actions::pad_layout(Seat::None)).filter(|_| place == 0) {
                buttons |= bits;
                continue;
            }
            controls.push(action.controls[place]);
            buttons |= button(&BUTTON_TOO, action.line).unwrap_or(0);
        }
        if place == 0 && !controls.contains(&FOCUS) && focus.iter().any(|&vk| !taken.claimed.has(vk) && held(vk)) {
            controls.push(FOCUS);
        }
    }
    if place == 1 && claims(&mut taken, &bound.others[RADIO]) {
        buttons |= LEFT;
    }
    if place == 2 {
        let [up, down, left, right, fire] = std::array::from_fn(|i| claims(&mut taken, &bound.others[PILOT.start + i]));
        let push = |on| f32::from(u8::from(on));
        (taken.throttle, taken.roll) = ([push(up), push(down)], push(right) - push(left));
        taken.rolls = [2, 3].map(|i| !bound.others[PILOT.start + i].is_empty());
        buttons |= if fire { RIGHT_SHOULDER } else { 0 };
    }
    if place == 1 && wheel && ways::on("wheel_hold") && held(2) {
        buttons |= LEFT_SHOULDER;
    }
    if place == 0 && !wheel && ways::melee() != Melee::Off && held(1) && crate::vehicle::unarmed() {
        match ways::melee() {
            Melee::XAndTrigger => buttons |= X,
            melee => {
                taken.claimed.insert(1);
                buttons |= if melee == Melee::B { B } else { X };
            }
        }
    }
    crate::hold(&controls);
    Taken { buttons, nitrous, ..taken }
}

impl Taken {
    /// `pad` with what these keys press.
    pub(crate) fn over(&self, mut pad: PadState) -> PadState {
        pad.buttons |= self.buttons;
        pad.right_trigger = pad.right_trigger.max(self.throttle[0]);
        pad.left_trigger = pad.left_trigger.max(self.throttle[1]);
        pad.left_x = (pad.left_x + self.roll).clamp(-1.0, 1.0);
        let mut since = GAS_AND_NITROUS.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.nitrous || pad.right_trigger < 0.5 {
            *since = None;
        } else if since.get_or_insert_with(Instant::now).elapsed() >= NITROUS_AFTER {
            pad.buttons |= LEFT_STICK;
        }
        pad
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_are_the_hashes_of_their_names() {
        let names = [("nitrous", 1, "INPUT_VEH_CAR_BOOST"), ("vehicle_duck", 1, "INPUT_VEH_DUCK"), ("map_key", 0, "INPUT_MAP"), ("phone", 0, "INPUT_PHONE")];
        for (line, place, name) in names {
            let of = ACTIONS.iter().find(|a| a.line == line).unwrap();
            assert_eq!(of.controls[place], crate::native_actions::joaat(name), "{line}");
        }
        assert!(poll(|_| true, &[], Seat::None, false, false).claimed.is_empty());
    }

    #[test]
    fn a_pilot_is_known_to_have_keys_to_roll_with() {
        let rolls = |said: &'static [(&str, &str)], seat| {
            bind(|line| said.iter().find(|(l, _)| *l == line).map(|(_, keys)| keys.to_string()));
            let taken = poll(|_| false, &[], seat, true, false);
            bind(|_| None);
            taken.rolls
        };
        let both = &[("flight_roll_left", "Num4"), ("flight_roll_right", "Num6")];
        assert_eq!(rolls(both, Seat::AircraftPilot), [true; 2]);
        assert_eq!(rolls(&[("flight_roll_right", "Num6")], Seat::AircraftPilot), [false, true]);
        assert_eq!(rolls(both, Seat::Driver), [false; 2]);
        assert_eq!(rolls(&[], Seat::AircraftPilot), [false; 2]);
    }

    #[test]
    fn jumping_and_crouching_press_what_the_games_layout_has_them_on() {
        let on = |layout| ["jump_on_foot", "crouch_on_foot", "take_cover", "phone"].map(|line| foot_button(line, layout));
        assert_eq!(on(PadLayout::default()), [Some(X), Some(LEFT_STICK), Some(RIGHT_SHOULDER), None]);
        // Sprint, crouch, jump and reload of the game's layout "Default".
        assert_eq!(on(PadLayout::with_routes(&[(6, 10), (10, 5), (7, 6), (5, 7)])), [Some(crate::pad::A), Some(B), Some(RIGHT_SHOULDER), None]);
    }
}
