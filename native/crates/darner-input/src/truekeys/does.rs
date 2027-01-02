//! What each key of `truekeys.ini` does, for the menu's picture of the keyboard.
//!
//! The file names the game's own actions, hundreds of them, and most keys have several for the same thing. [`NAMES`] has the ones a player knows; the
//! others are left out, such as those of small games and of the pages of the weapon wheel.

use std::collections::BTreeMap;

use super::pad;
use super::rows::{is_inner, section_of};

/// Where a key does something.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Foot,
    Wheel,
    Air,
    Menus,
    Everywhere,
}

/// One thing a key does: where, the key of the text that names it, and the number that belongs into that text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Does {
    pub place: Place,
    pub text: &'static str,
    pub number: Option<u8>,
}

const FOOT: u8 = 1 << Place::Foot as u8;
const WHEEL: u8 = 1 << Place::Wheel as u8;
const AIR: u8 = 1 << Place::Air as u8;
const MENUS: u8 = 1 << Place::Menus as u8;
const EVERYWHERE: u8 = 1 << Place::Everywhere as u8;
const PLACES: [Place; 5] = [Place::Foot, Place::Wheel, Place::Air, Place::Menus, Place::Everywhere];

/// The actions (and groups, and layers) a player has a name for: what the file calls it, where it counts, and the text. What is named first is said
/// first.
const NAMES: &[(&str, u8, &str)] = &[
    ("@LS_UP", FOOT, "look.key.walk_forward"),
    ("@LS_DOWN", FOOT, "look.key.walk_back"),
    ("@LS_LEFT", FOOT, "look.key.walk_left"),
    ("@LS_RIGHT", FOOT, "look.key.walk_right"),
    ("ATTACK", FOOT, "look.key.shoot"),
    ("AIM", FOOT, "look.key.aim"),
    ("SPRINT", FOOT, "look.bind.sprint_on_foot"),
    ("JUMP", FOOT, "look.bind.jump_on_foot"),
    ("DUCK", FOOT, "look.bind.crouch_on_foot"),
    ("DIVE", FOOT, "look.bind.dive"),
    ("COVER", FOOT, "look.bind.take_cover"),
    ("RELOAD", FOOT, "look.key.reload"),
    ("MELEE_ATTACK", FOOT, "look.key.melee"),
    ("ENTER", FOOT, "look.bind.enter_vehicle"),
    ("CONTEXT", FOOT | WHEEL, "look.bind.interact"),
    ("PICKUP", FOOT, "look.key.pick_up"),
    ("OPEN_WHEEL_MENU", FOOT, "look.bind.weapon_wheel"),
    ("QUICK_THROW", FOOT, "look.bind.quick_throw"),
    ("DETONATE", FOOT, "look.key.detonate"),
    ("SWITCH_SHOULDER", FOOT, "look.bind.switch_shoulder"),
    ("ACCURATE_AIM", FOOT, "look.key.sight"),
    ("SNIPER_ZOOM_IN_SECONDARY", FOOT, "look.key.zoom_in"),
    ("SNIPER_ZOOM_OUT_SECONDARY", FOOT, "look.key.zoom_out"),
    ("PHONE", FOOT, "look.bind.phone"),
    ("PHONE_RESPOND", FOOT, "look.key.answer"),
    ("PING", FOOT, "look.key.ping"),
    ("DROP_WEAPON", FOOT, "look.key.drop_weapon"),
    ("ITEM_HAND_SWAP", FOOT, "look.key.swap_hands"),
    ("OPEN_PHOTO_MODE", FOOT, "look.key.photo_mode"),
    ("DYNAMIC_REST_SCENARIO", FOOT, "look.key.rest"),
    ("VEH_ACCELERATE", WHEEL, "look.key.gas"),
    ("VEH_BRAKE", WHEEL, "look.key.brake"),
    ("@STEER_LEFT", WHEEL, "look.key.steer_left"),
    ("@STEER_RIGHT", WHEEL, "look.key.steer_right"),
    ("VEH_HANDBRAKE", WHEEL, "look.bind.handbrake"),
    ("VEH_ATTACK", WHEEL, "look.key.shoot"),
    ("VEH_AIM", WHEEL, "look.key.aim"),
    ("VEH_EXIT", WHEEL, "look.bind.exit_vehicle"),
    ("VEH_CAR_BOOST", WHEEL, "look.bind.nitrous"),
    ("VEH_HORN", WHEEL, "look.bind.horn"),
    ("VEH_HEADLIGHT_NEXT", WHEEL, "look.bind.headlights"),
    ("VEH_DUCK", WHEEL, "look.bind.vehicle_duck"),
    ("VEH_AUTODRIVE_TOGGLE", WHEEL, "look.bind.auto_drive"),
    ("LAYER:RADIO", FOOT | WHEEL, "look.bind.radio_wheel"),
    ("HUD_QUICK_SELECT_AUDIO_SELECTION_PREV", WHEEL, "look.bind.radio_previous"),
    ("HUD_QUICK_SELECT_AUDIO_SELECTION_NEXT", WHEEL, "look.bind.radio_next"),
    ("@LEAN_FORWARD", WHEEL, "look.key.lean_forward"),
    ("@LEAN_BACK", WHEEL, "look.key.lean_back"),
    ("VEH_SELECT_PREV_WEAPON", WHEEL, WEAPON_BEFORE),
    ("VEH_SELECT_NEXT_WEAPON", WHEEL, WEAPON_AFTER),
    ("VEH_FLY_THROTTLE_UP", AIR, "look.bind.flight_throttle_up"),
    ("VEH_FLY_THROTTLE_DOWN", AIR, "look.bind.flight_throttle_down"),
    ("@PITCH_DOWN", AIR, "look.bind.flight_pitch_down"),
    ("@PITCH_UP", AIR, "look.bind.flight_pitch_up"),
    ("@ROLL_LEFT", AIR, "look.bind.flight_roll_left"),
    ("@ROLL_RIGHT", AIR, "look.bind.flight_roll_right"),
    ("VEH_FLY_YAW_LEFT", AIR, "look.bind.flight_yaw_left"),
    ("VEH_FLY_YAW_RIGHT", AIR, "look.bind.flight_yaw_right"),
    ("VEH_FLY_VERTICAL_FLIGHT_MODE", AIR, "look.key.vertical_flight"),
    ("VEH_FLY_ATTACK", AIR, "look.key.shoot"),
    ("VEH_FLY_SELECT_TARGET_LEFT", AIR, "look.key.target_previous"),
    ("VEH_FLY_SELECT_TARGET_RIGHT", AIR, "look.key.target_next"),
    ("VEH_FLY_SELECT_PREV_WEAPON", AIR, WEAPON_BEFORE),
    ("VEH_FLY_SELECT_NEXT_WEAPON", AIR, WEAPON_AFTER),
    ("ID_2A7", FOOT, "look.key.trunk"),
    ("INTERACT_LOCKON_POS", FOOT | WHEEL, "look.key.greet"),
    ("INTERACT_LOCKON_NEG", FOOT | WHEEL, "look.key.taunt"),
    ("LOOK_BEHIND", FOOT | WHEEL, "look.bind.look_behind"),
    ("SPECIAL_ABILITY", FOOT | WHEEL, "look.bind.focus"),
    ("FRONTEND_ACCEPT", MENUS, "look.bind.confirm"),
    ("FRONTEND_CANCEL", MENUS, "look.bind.cancel"),
    ("GAME_MENU_STICK_UP", MENUS, "look.key.up"),
    ("GAME_MENU_STICK_DOWN", MENUS, "look.key.down"),
    ("GAME_MENU_STICK_LEFT", MENUS, "look.key.left"),
    ("GAME_MENU_STICK_RIGHT", MENUS, "look.key.right"),
    ("FRONTEND_UP", MENUS, "look.key.up"),
    ("FRONTEND_DOWN", MENUS, "look.key.down"),
    ("FRONTEND_LEFT", MENUS, "look.key.left"),
    ("FRONTEND_RIGHT", MENUS, "look.key.right"),
    ("GAME_MENU_TAB_LEFT", MENUS, "look.key.tab_previous"),
    ("GAME_MENU_TAB_RIGHT", MENUS, "look.key.tab_next"),
    ("GAME_MENU_TAB_LEFT_SECONDARY", MENUS, "look.key.section_previous"),
    ("GAME_MENU_TAB_RIGHT_SECONDARY", MENUS, "look.key.section_next"),
    ("GAME_MENU_OPTION", MENUS, "look.key.option"),
    ("GAME_MENU_EXTRA_OPTION", MENUS, "look.key.option_more"),
    ("FRONTEND_DELETE", MENUS, "look.key.delete"),
    ("FRONTEND_PAUSE", EVERYWHERE, "look.bind.menu"),
    ("MAP", EVERYWHERE, "look.bind.map_key"),
    ("SELECT_RADAR_MODE", EVERYWHERE, "look.key.radar"),
    ("NEXT_CAMERA", EVERYWHERE, "look.key.camera"),
    ("@RS_UP", EVERYWHERE, "look.bind.look_up"),
    ("@RS_DOWN", EVERYWHERE, "look.bind.look_down"),
    ("@RS_LEFT", EVERYWHERE, "look.bind.look_left"),
    ("@RS_RIGHT", EVERYWHERE, "look.bind.look_right"),
];

/// What a key does that is only tapped for the player (`tap:key:Tab`), where that is another thing than holding it.
const TAPPED: &[(&str, u8, &str)] = &[("TOGGLE_HOLSTER", FOOT, "look.bind.holster")];

const WEAPON_BEFORE: &str = "look.key.weapon_previous";
const WEAPON_AFTER: &str = "look.key.weapon_next";
const WEAPON_SLOT: &str = "look.key.weapon_slot";
/// The option that names the key for how far the triggers are pressed.
const PRESSURE: &str = "look.key.pressure";

/// Where the lines of a section count; none: it is not told of.
fn places_of(section: &str) -> u8 {
    match section {
        "native" => FOOT | WHEEL | AIR | MENUS | EVERYWHERE,
        "common" => FOOT | WHEEL | AIR | EVERYWHERE,
        "foot" | "aim" | "melee" => FOOT | EVERYWHERE,
        "vehicle" | "car" | "motorbike" | "bicycle" | "boat" | "passenger" => WHEEL | EVERYWHERE,
        "heli" | "plane" => AIR | EVERYWHERE,
        "menu" | "map" => MENUS | EVERYWHERE,
        // (A drone's as well: beside the helicopter's they would say two things of one key in the air.)
        _ => 0,
    }
}

/// A word of a line without what says when it counts (`tap:`, `short(0-80):`, `hold:`, `toggle:`) and how strongly (`*-1`), and whether it is a tap.
fn bare(word: &str) -> (&str, bool) {
    let (mut rest, mut tap) = (word, false);
    while let Some((before, after)) = rest.split_once(':') {
        let when = before.split('(').next().unwrap_or("").to_ascii_lowercase();
        if !matches!(when.as_str(), "tap" | "short" | "hold" | "toggle") {
            break;
        }
        tap |= when == "tap";
        rest = after;
    }
    (rest.split('*').next().unwrap_or(rest), tap)
}

/// The lines of the file with a key: section, key, and the words.
fn lines(text: &str) -> Vec<(String, u16, Vec<&str>)> {
    let mut section = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(name) = section_of(line) {
            section = name;
            continue;
        }
        if matches!(section.as_str(), "" | "options" | "mouse" | "groups") {
            continue;
        }
        let Some((key, what)) = line.split('#').next().unwrap_or("").split_once('=') else { continue };
        if let Some(key) = pad::key_code(key) {
            out.push((section.clone(), key, what.split_whitespace().collect()));
        }
    }
    out
}

/// The key an option names.
fn option_key(text: &str, name: &str) -> Option<u16> {
    let mut options = false;
    for line in text.lines() {
        if let Some(section) = section_of(line) {
            options = section == "options";
        } else if options
            && let Some((key, what)) = line.split('#').next().unwrap_or("").split_once('=')
            && key.trim().eq_ignore_ascii_case(name)
        {
            return pad::key_code(what);
        }
    }
    None
}

/// The names among these words that count at `places`, with their rank in the table.
fn named(table: &[(&str, u8, &'static str)], words: &[&str], places: u8, found: &mut Vec<(usize, Does)>) {
    for word in words {
        let (action, _) = bare(word);
        for (rank, (_, counts, text)) in table.iter().enumerate().filter(|(_, (name, ..))| name.eq_ignore_ascii_case(action)) {
            let at = PLACES.into_iter().filter(|place| counts & places & 1 << *place as u8 != 0);
            found.extend(at.map(|place| (rank, Does { place, text, number: None })));
        }
    }
}

/// What a `weapon:` word does.
fn weapon(word: &str, places: u8) -> Option<Does> {
    let (kind, which) = word.split_once(':')?;
    let place = PLACES.into_iter().find(|place| places & 1 << *place as u8 != 0)?;
    if !kind.eq_ignore_ascii_case("weapon") {
        return None;
    }
    let (text, number) = match which.to_ascii_lowercase().as_str() {
        "prev" => (WEAPON_BEFORE, None),
        "next" => (WEAPON_AFTER, None),
        slot => (WEAPON_SLOT, Some(slot.parse().ok()?)),
    };
    Some(Does { place, text, number })
}

/// Every key this file gives something to do, and what: by place, what matters most first. A key without a list does something there is no name for.
pub(super) fn all(text: &str) -> BTreeMap<u16, Vec<Does>> {
    let lines = lines(text);
    let natives = |key: u16| lines.iter().filter(move |(section, of, _)| section == "native" && *of == key).flat_map(|(.., words)| words.iter().copied());
    let mut found: BTreeMap<u16, Vec<(usize, Does)>> = BTreeMap::new();
    for (section, key, words) in lines.iter().filter(|(_, key, words)| !is_inner(*key) && !words.is_empty()) {
        let places = places_of(section);
        let out = found.entry(*key).or_default();
        named(NAMES, words, places, out);
        for (word, tap) in words.iter().map(|word| bare(word)) {
            out.extend(weapon(word, places).map(|does| (0, does)));
            // Another key's native actions, as far as they count here.
            let Some(other) = word.strip_prefix("key:").and_then(pad::key_code) else { continue };
            let presses: Vec<&str> = natives(other).collect();
            let before = out.len();
            if tap {
                named(TAPPED, &presses, places, out);
            }
            if out.len() == before {
                named(NAMES, &presses, places, out);
            }
        }
    }
    if let Some(key) = option_key(text, "pressure_key") {
        found.entry(key).or_default().push((NAMES.len(), Does { place: Place::Wheel, text: PRESSURE, number: None }));
    }
    let sorted = |mut all: Vec<(usize, Does)>| {
        all.sort_by_key(|(rank, does)| (does.place, *rank));
        let mut out: Vec<Does> = Vec::new();
        for (_, does) in all {
            if !out.contains(&does) {
                out.push(does);
            }
        }
        out
    };
    found.into_iter().map(|(key, all)| (key, sorted(all))).collect()
}

#[cfg(test)]
mod tests {
    use super::super::USUAL;
    use super::*;

    /// What a key does at a place, without `look.key.` and `look.bind.`.
    fn at(text: &str, key: &str, place: Place) -> Vec<&'static str> {
        let all = all(text).remove(&pad::key_code(key).unwrap()).unwrap_or_default();
        all.into_iter().filter(|does| does.place == place).map(|does| does.text.rsplit('.').next().unwrap()).collect()
    }

    #[test]
    fn every_key_of_the_usual_file_has_something_to_say() {
        let all = all(USUAL);
        for (key, does) in &all {
            println!("{:10} {}", pad::key_name(*key), does.iter().map(|d| format!("{:?}:{}", d.place, d.text)).collect::<Vec<_>>().join(" "));
        }
        let silent: Vec<_> = all.iter().filter(|(_, does)| does.is_empty()).map(|(key, _)| pad::key_name(*key)).collect();
        assert!(silent.is_empty(), "{silent:?}");
        assert!(all.len() > 60 && !all.keys().any(|key| is_inner(*key)));
        // Every row of the menu's list is a key of the picture.
        let rows = super::super::rows::usual_keys();
        assert!(rows.iter().all(|key| all.contains_key(key)));
    }

    #[test]
    fn a_key_says_what_it_does_where_it_does_it() {
        assert_eq!(at(USUAL, "F", Place::Foot), ["enter_vehicle"]);
        assert_eq!(at(USUAL, "F", Place::Wheel), ["exit_vehicle"]);
        assert_eq!(at(USUAL, "W", Place::Foot), ["walk_forward"]);
        assert_eq!((at(USUAL, "W", Place::Wheel), at(USUAL, "W", Place::Air), at(USUAL, "W", Place::Menus)), (vec!["gas"], vec!["flight_throttle_up"], vec!["up"]));
        // By its press's length E takes a weapon or does what is asked for.
        assert_eq!(at(USUAL, "E", Place::Foot), ["interact", "pick_up"]);
        // X taps the wheel's key to put the weapon away: it does not open the wheel. While aiming it changes the shoulder.
        assert_eq!(at(USUAL, "X", Place::Foot), ["holster", "switch_shoulder"]);
        // Q has the radio's menu at the wheel, and Esc goes back in menus (as Ctrl) and pauses the game.
        assert_eq!(at(USUAL, "Q", Place::Wheel), ["radio_wheel"]);
        assert_eq!((at(USUAL, "Esc", Place::Menus), at(USUAL, "Esc", Place::Everywhere)), (vec!["cancel"], vec!["menu"]));
        assert_eq!(at(USUAL, "LAlt", Place::Wheel), ["pressure"]);
        let slot = all(USUAL)[&u16::from(b'3')].clone();
        assert_eq!(slot, [Does { place: Place::Foot, text: WEAPON_SLOT, number: Some(3) }]);
    }

    #[test]
    fn a_key_pressed_for_another_does_only_what_counts_there() {
        // In a menu the left button is Space, which jumps on foot: that is not said of the button.
        let text = "[native]\nSpace = JUMP FRONTEND_ACCEPT\n[menu : -]\nMouse1 = key:Space\n[foot]\nU = hold:key:Space\nT = MY_OWN\nY =\n";
        assert_eq!((at(text, "Mouse1", Place::Menus), at(text, "Mouse1", Place::Foot)), (vec!["confirm"], vec![]));
        assert_eq!((at(text, "U", Place::Foot), at(text, "U", Place::Menus)), (vec!["jump_on_foot"], vec![]));
        // An action without a name still makes it a key that does something; an empty line does not.
        let all = all(text);
        assert_eq!(all.get(&u16::from(b'T')), Some(&Vec::new()));
        assert!(!all.contains_key(&u16::from(b'Y')));
    }
}
