//! The keys a player set in Darner (`controls.ini`), taken over the first time there is no `bindings.ini` here: each of its lines that says something
//! this side has too, in its words. Darner's file is only read. Its key for a screenshot has no line here and is asked for as it stands.
use std::collections::HashMap;
use std::path::PathBuf;

use larp_core::text::read as text_of;

use super::mnk::key;

/// The first of these that is there: the file named, the one beside Darner (whose folder has the game's program in one of its own), the one with
/// the settings.
fn file() -> Option<(PathBuf, String)> {
    let named = std::env::var_os("LARP_CONTROLS_INI").filter(|path| !path.is_empty()).map(PathBuf::from);
    let own = std::env::current_exe().ok();
    let beside = own.iter().flat_map(|exe| exe.ancestors().skip(1).take(3)).map(|folder| folder.join("controls.ini"));
    let settings = std::env::var_os("LARP_DATA_DIR").map(|data| PathBuf::from(data).join("7952987A").join("controls.ini"));
    named.into_iter().chain(beside).chain(settings).find_map(|path| text_of(&path).ok().map(|text| (path, text)))
}

fn lines(text: &str) -> HashMap<String, String> {
    let line = |line: &str| {
        let (name, value) = line.split([';', '#']).next()?.split_once('=')?;
        let (name, value) = (name.trim(), value.trim());
        (!name.is_empty() && !name.starts_with('[') && !value.is_empty()).then(|| (name.to_ascii_lowercase(), value.to_owned()))
    };
    text.trim_start_matches('\u{FEFF}').lines().filter_map(line).collect()
}

/// What Darner's file says for `name` (in small letters), if there is the file and the line.
pub(crate) fn value(name: &str) -> Option<String> {
    lines(&file()?.1).remove(name)
}

fn no_key(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "none" | "unbound")
}

/// The keys of `value` that are known here, as they are written there. None: not one of them is.
fn keys(value: &str) -> Option<Vec<&str>> {
    if no_key(value) {
        return Some(Vec::new());
    }
    let known: Vec<_> = value.split(',').map(str::trim).filter(|name| key(name).is_some()).collect();
    (!known.is_empty()).then_some(known)
}

/// Some of Darner's names for one thing (the first that is in the file counts), and the key it has there without a line.
type Part = (&'static [&'static str], &'static str);

/// A line of `bindings.ini`, and what in Darner's file makes it up: several of its keys press the same button.
const MADE_OF: &[(&str, &[Part])] = &[
    ("MoveUp", &[(&["moveup", "move_up"], "W")]),
    ("MoveDown", &[(&["movedown", "move_down"], "S")]),
    ("MoveLeft", &[(&["moveleft", "move_left"], "A")]),
    ("MoveRight", &[(&["moveright", "move_right"], "D")]),
    ("A", &[(&["a", "sprint"], "Shift"), (&["confirm"], "Enter")]),
    ("B", &[(&["b", "reload"], "R"), (&["cancel"], "Backspace")]),
    ("X", &[(&["x", "jump"], "Space"), (&["melee"], "X")]),
    ("Y", &[(&["y", "enter_vehicle"], "F")]),
    ("LB", &[(&["lb", "weapon_wheel"], "Tab")]),
    ("RB", &[(&["rb", "cover"], "Q")]),
    ("LS", &[(&["ls", "crouch"], "Ctrl")]),
    ("RS", &[(&["rs", "look_behind"], "C")]),
    // (These two are always the mouse's in Darner too, whatever key there is besides.)
    ("LT", &[(&[], "Mouse2"), (&["lt", "aim_key"], "")]),
    ("RT", &[(&[], "Mouse1"), (&["rt", "shoot_key"], "")]),
    ("Menu", &[(&["menu", "start"], "Esc"), (&["pause"], "")]),
    ("View", &[(&["view", "back", "select"], "V")]),
    ("DpadUp", &[(&["dpadup", "dpad_up"], "Up")]),
    ("DpadDown", &[(&["dpaddown", "dpad_down"], "Down")]),
    ("DpadLeft", &[(&["dpadleft", "dpad_left"], "Left")]),
    ("DpadRight", &[(&["interact"], "E"), (&["dpadright", "dpad_right"], "Right")]),
    ("LookUp", &[(&["look_up", "lookup"], "I")]),
    ("LookDown", &[(&["look_down", "lookdown"], "K")]),
    ("LookLeft", &[(&["look_left", "lookleft"], "J")]),
    ("LookRight", &[(&["look_right", "lookright"], "L")]),
    ("Focus", &[(&["focus"], "CapsLock")]),
    ("Handbrake", &[(&["handbrake", "driverhandbrake"], "Space")]),
    ("RightStickMouse", &[(&["rightstickmouse", "right_stick_mouse"], "Alt")]),
    ("Horn", &[(&["horn"], "N")]),
    ("Headlights", &[(&["headlights"], "H")]),
    ("AircraftGear", &[(&["flight_gear", "flightgear"], "G")]),
    ("AircraftYawLeft", &[(&["flight_yaw_left", "flightyawleft"], "Q")]),
    ("AircraftYawRight", &[(&["flight_yaw_right", "flightyawright"], "E")]),
];

/// `usual` (a whole `bindings.ini`) with what Darner's file says instead, and how many of its lines changed.
fn taken_over(darner: &str, usual: &str) -> (String, usize) {
    let said = lines(darner);
    let mut new: HashMap<&str, String> = HashMap::new();
    for &(line, parts) in MADE_OF {
        let of = |names: &[&str]| names.iter().find_map(|&name| said.get(name)).and_then(|value| keys(value));
        if !parts.iter().any(|(names, _)| of(names).is_some()) {
            continue;
        }
        let mut all: Vec<&str> = Vec::new();
        for name in parts.iter().flat_map(|&(names, usual)| of(names).unwrap_or_else(|| if usual.is_empty() { Vec::new() } else { vec![usual] })) {
            if !all.iter().any(|&has| key(has) == key(name)) {
                all.push(name);
            }
        }
        new.insert(line, if all.is_empty() { "none".into() } else { all.join(", ") });
    }
    let has = |name: &str| usual.lines().find_map(|line| line.split_once(" = ").filter(|(n, _)| *n == name)).map(|(_, value)| value);
    new.retain(|name, value| has(name) != Some(value));
    // (In Darner a key presses the button it is set to, whatever layout the game has for pads.)
    if !new.is_empty() {
        new.insert("AutoPadLayout", "0".into());
    }
    let number = |name: &str| said.get(name).and_then(|value| value.parse::<f32>().ok()).filter(|n| n.is_finite() && *n >= 0.01);
    if let Some(times) = number("sensitivity").or_else(|| number("mouse_sensitivity")) {
        // (Darner counts in times of what is usual here.)
        new.insert("AimSensitivity", format!("{:.5}", 0.0015 * times));
    }
    let switch = |name: &str| said.get(name).map(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"));
    for (line, name) in [("InvertY", "invert_y"), ("KeyboardDriving", "keyboard_driving")] {
        if let Some(on) = switch(name) {
            new.insert(line, u8::from(on).to_string());
        }
    }
    let centre = said.get("vehicle_auto_center").and_then(|value| match value.to_ascii_lowercase().as_str() {
        "auto" | "delay" | "pc" => Some("auto"),
        "0" | "off" | "false" | "no" => Some("off"),
        "1" | "on" | "true" | "yes" => Some("on"),
        _ => None,
    });
    if let Some(centre) = centre {
        new.insert("VehicleAutoCenter", centre.into());
    }
    new.retain(|name, value| has(name) != Some(value));
    let line = |line: &str| match line.split_once(" = ").and_then(|(name, _)| new.get_key_value(name)) {
        Some((name, value)) => format!("{name} = {value}\n"),
        None => format!("{line}\n"),
    };
    (usual.lines().map(line).collect(), new.len())
}

/// The first `bindings.ini` of a player: `usual`, with the keys they have in Darner.
pub(crate) fn first_bindings(usual: &str) -> String {
    let Some((path, darner)) = file() else { return usual.to_owned() };
    let (text, changed) = taken_over(&darner, usual);
    tracing::info!(file = %path.display(), changed, "mouse and keyboard: Darner's keys are taken over into the new bindings.ini");
    text
}

/// The keys for a screenshot: Darner's, F12 without a line. (Read once.)
pub fn screenshot_keys() -> &'static [u8] {
    static KEYS: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| screenshot_in(&file().map(|(_, text)| text).unwrap_or_default()))
}

fn screenshot_in(darner: &str) -> Vec<u8> {
    const F12: u8 = 0x7b;
    let said = lines(darner);
    let known = said.get("screenshot").or_else(|| said.get("screen_shot")).and_then(|value| keys(value));
    known.map_or_else(|| vec![F12], |names| names.into_iter().filter_map(key).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mnk::DEFAULT_BINDINGS_INI as USUAL;

    fn line<'a>(text: &'a str, name: &str) -> &'a str {
        text.lines().find_map(|line| line.split_once(" = ").filter(|(n, _)| *n == name)).unwrap_or_else(|| panic!("no {name}")).1
    }

    #[test]
    fn darners_keys_stand_in_the_new_file() {
        let darner = "\u{FEFF}; mine\n[keys]\nsprint = LShift ; run\nmelee = Mouse4\nenter_vehicle=G\nPAUSE = P\nshoot_key = X\ncover = none\nhorn = nonsense\n\
            sensitivity = 2\ninvert_y = 1\nkeyboard_driving = 0\nvehicle_auto_center = 0\n";
        let (text, changed) = taken_over(darner, USUAL);
        assert_eq!(["A", "X", "Y", "Menu", "RT", "RB"].map(|n| line(&text, n)), ["LShift, Enter", "Space, Mouse4", "G", "Esc, P", "Mouse1, X", "none"]);
        assert_eq!(["Horn", "MoveUp", "B"].map(|n| line(&text, n)), ["N", "W", "R, Backspace"], "what it does not say, or not so that it is known");
        assert_eq!(["AimSensitivity", "InvertY", "KeyboardDriving", "VehicleAutoCenter", "AutoPadLayout"].map(|n| line(&text, n)), ["0.00300", "1", "0", "off", "0"]);
        assert_eq!(changed, 11);
        assert_eq!(text.lines().count(), USUAL.lines().count());
    }

    #[test]
    fn what_is_usual_in_both_changes_nothing() {
        for darner in ["", "sprint = Shift\nmenu = Esc\nenabled = 1\n"] {
            let (text, changed) = taken_over(darner, USUAL);
            assert_eq!((text.as_str(), changed), (USUAL, 0));
        }
        // Every line named here is one of the file's.
        MADE_OF.iter().for_each(|(name, _)| _ = line(USUAL, name));
    }

    #[test]
    fn the_key_for_a_screenshot_is_darners() {
        assert_eq!(screenshot_in(""), [0x7b]);
        assert_eq!(screenshot_in("screenshot = F9, Num5"), [0x78, 0x65]);
        assert!(screenshot_in("screenshot = none").is_empty());
    }
}
