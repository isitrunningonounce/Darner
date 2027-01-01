//! The keys a player set in Darner (`controls.ini`), taken over the first time there is no `bindings.ini` here: each of its lines that says something
//! this side has too, in its words. Its key for a screenshot has no line here and is asked for as it stands, and what has no line in `bindings.ini` at all
//! (vibration, how hard keys press the triggers, a pad's own buttons) is kept in Darner's file ([`keep`]).
use std::collections::HashMap;
use std::path::PathBuf;

use darner_core::text::read as text_of;

use super::mnk::{key, rewrite, with_lines};

/// The first of these that is there: the file named, the one beside Darner (whose folder has the game's program in one of its own), the one with
/// the settings.
fn file() -> Option<(PathBuf, String)> {
    let named = std::env::var_os("DARNER_CONTROLS_INI").filter(|path| !path.is_empty()).map(PathBuf::from);
    let own = std::env::current_exe().ok();
    let beside = own.iter().flat_map(|exe| exe.ancestors().skip(1).take(3)).map(|folder| folder.join("controls.ini"));
    let settings = std::env::var_os("DARNER_DATA_DIR").map(|data| PathBuf::from(data).join("7952987A").join("controls.ini"));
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

/// What Darner's file says, by the names of its lines in small letters; nothing without the file.
pub(crate) fn all() -> HashMap<String, String> {
    file().map_or_else(HashMap::new, |(_, text)| lines(&text))
}

/// Where Darner's file is, if there is one.
pub fn path() -> Option<PathBuf> {
    file().map(|(path, _)| path)
}

/// One line of Darner's file, by its name in small letters.
pub fn kept(name: &str) -> Option<String> {
    all().remove(name)
}

/// Puts these lines into Darner's file, where they are now or at its end; every other line stays as it is.
pub fn keep(these: &[(&str, &str)]) -> Result<PathBuf, String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let first = || std::env::var_os("DARNER_DATA_DIR").map(|data| (PathBuf::from(data).join("7952987A").join("controls.ini"), String::new()));
    let (path, text) = file().or_else(first).ok_or("there is no folder for controls.ini")?;
    // (Is there a file that could not be read, it is not written over.)
    if text.is_empty() && std::fs::metadata(&path).is_ok_and(|file| file.len() > 3) {
        return Err(format!("{} could not be read", path.display()));
    }
    let text = with(&text, these);
    super::mnk::save_atomic(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

fn with(text: &str, these: &[(&str, &str)]) -> String {
    these.iter().fold(text.to_owned(), |text, (name, value)| super::mnk::upsert_ini_key(&text, name, &[], value))
}

pub(crate) fn no_key(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "none" | "unbound")
}

/// The keys of `value` that are known here, as they are written there. None: not one of them is.
pub(crate) fn keys(value: &str) -> Option<Vec<&str>> {
    if no_key(value) {
        return Some(Vec::new());
    }
    let known: Vec<_> = value.split(',').map(str::trim).filter(|name| key(name).is_some()).collect();
    (!known.is_empty()).then_some(known)
}

/// `usual` (a whole `bindings.ini`) with what Darner's file says instead, and how many of its lines changed.
fn taken_over(darner: &str, usual: &str) -> (String, usize) {
    let said = lines(darner);
    let mut new = crate::layouts::rows(&said);
    let number = |name: &str| said.get(name).and_then(|value| value.parse::<f32>().ok()).filter(|n| n.is_finite() && *n >= 0.01);
    if let Some(times) = number("sensitivity").or_else(|| number("mouse_sensitivity")) {
        // (Darner counts in times of what is usual here.)
        new.push(("AimSensitivity", format!("{:.5}", 0.0015 * times)));
    }
    let switch = |name: &str| said.get(name).map(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"));
    for (line, name) in [("InvertY", "invert_y"), ("KeyboardDriving", "keyboard_driving")] {
        if let Some(on) = switch(name) {
            new.push((line, u8::from(on).to_string()));
        }
    }
    let centre = said.get("vehicle_auto_center").and_then(|value| match value.to_ascii_lowercase().as_str() {
        "auto" | "delay" | "pc" => Some("auto"),
        "0" | "off" | "false" | "no" => Some("off"),
        "1" | "on" | "true" | "yes" => Some("on"),
        "always_off" => Some("always_off"),
        _ => None,
    });
    if let Some(centre) = centre {
        new.push(("VehicleAutoCenter", centre.into()));
    }
    if let Some(scale) = number("walk_scale").filter(|n| (0.05..=1.0).contains(n)) {
        new.push(("WalkScale", scale.to_string()));
    }
    let has = |name: &str| usual.lines().find_map(|line| line.split_once(" = ").filter(|(n, _)| *n == name)).map(|(_, value)| value);
    new.retain(|(name, value)| has(name) != Some(value));
    let changed = new.len();
    (with_lines(usual, new), changed)
}

/// Everything a file like Darner's `controls.ini` says (its own, or one a player was given), into the `bindings.ini` in use. Keys it does not name are
/// those of the layout it is for; what the file said before stays beside it.
pub fn take_over(darner: &str) -> Result<PathBuf, String> {
    rewrite(|now| taken_over(darner, &with_lines(now, crate::layouts::Layout::Usual.lines())).0)
}

/// The first `bindings.ini` of a player: `usual`, with the keys they have in Darner.
pub(crate) fn first_bindings(usual: &str) -> String {
    let Some((path, darner)) = file() else { return usual.to_owned() };
    let (text, changed) = taken_over(&darner, usual);
    tracing::info!(file = %path.display(), changed, "mouse and keyboard: Darner's keys are taken over into the new bindings.ini");
    text
}

static SCREENSHOT: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);

/// The keys for a screenshot: Darner's, F12 without a line. (Read once, and after [`screenshot_keys_changed`].)
pub fn screenshot_keys() -> Vec<u8> {
    let mut keys = SCREENSHOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    keys.get_or_insert_with(|| screenshot_in(&file().map(|(_, text)| text).unwrap_or_default())).clone()
}

/// The line for them in Darner's file is another.
pub fn screenshot_keys_changed() {
    *SCREENSHOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

fn screenshot_in(darner: &str) -> Vec<u8> {
    const F12: u8 = 0x7b;
    let said = lines(darner);
    let known = said.get("screenshot").or_else(|| said.get("screen_shot")).and_then(|value| keys(value));
    known.map_or_else(|| vec![F12], |names| names.into_iter().filter_map(key).collect())
}

/// One of Darner's own keys, read from `controls.ini` (besides the screenshot above).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnKey {
    /// Opens and closes the menu (`show_menu`, F1 and F10 by default).
    Menu,
    /// The box that says what limits the frame rate (`show_limits`, F2).
    Limits,
    /// The stats panel (`show_stats`, F3).
    Stats,
    /// The FPS line at the top (`show_fps`, F4).
    Fps,
    /// The performance panel: small, medium, large, off (`show_panels`, F9).
    Panels,
}

impl OwnKey {
    pub const ALL: [OwnKey; 5] = [OwnKey::Menu, OwnKey::Limits, OwnKey::Stats, OwnKey::Fps, OwnKey::Panels];

    /// Its line in `controls.ini`.
    pub const fn line(self) -> &'static str {
        match self {
            OwnKey::Menu => "show_menu",
            OwnKey::Limits => "show_limits",
            OwnKey::Stats => "show_stats",
            OwnKey::Fps => "show_fps",
            OwnKey::Panels => "show_panels",
        }
    }

    /// Its keys without a line in `controls.ini`: the ones Darner has always used.
    pub const fn usual(self) -> &'static [u8] {
        match self {
            OwnKey::Menu => &[0x70, 0x79],
            OwnKey::Limits => &[0x71],
            OwnKey::Stats => &[0x72],
            OwnKey::Fps => &[0x73],
            OwnKey::Panels => &[0x78],
        }
    }
}

static OWN_KEYS: std::sync::Mutex<Option<[Vec<u8>; 5]>> = std::sync::Mutex::new(None);

/// The keys of one of Darner's own keys: its line in `controls.ini`, or its usual keys without one.
/// (Read once, and after [`own_keys_changed`].)
pub fn own_keys(which: OwnKey) -> Vec<u8> {
    let mut keys = OWN_KEYS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let all = keys.get_or_insert_with(|| own_keys_in(&file().map(|(_, text)| text).unwrap_or_default()));
    all[which as usize].clone()
}

/// The lines for them changed: read them again.
pub fn own_keys_changed() {
    *OWN_KEYS.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

fn own_keys_in(darner: &str) -> [Vec<u8>; 5] {
    let said = lines(darner);
    OwnKey::ALL.map(|which| {
        said.get(which.line())
            .and_then(|value| keys(value))
            .map_or_else(|| which.usual().to_vec(), |names| names.into_iter().filter_map(key).collect())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mnk::DEFAULT_BINDINGS_INI as USUAL;

    fn line<'a>(text: &'a str, name: &str) -> &'a str {
        text.lines().find_map(|line| line.split_once(" = ").filter(|(n, _)| *n == name)).unwrap_or_else(|| panic!("no {name}")).1
    }

    #[test]
    fn only_the_lines_that_were_changed_are_others() {
        let old = "# mine\r\njump = Space\r\nlt_strength = 60 # half\r\n";
        assert_eq!(with(old, &[("lt_strength", "55"), ("rt_strength", "80")]), "# mine\r\njump = Space\r\nlt_strength = 55\r\nrt_strength = 80\r\n");
        assert_eq!(lines(&with("", &[("vibrate_game", "0")]))["vibrate_game"], "0");
    }

    #[test]
    fn darners_keys_stand_in_the_new_file() {
        let darner = "\u{FEFF}; mine\n[keys]\nsprint = LShift ; run\nmelee = Mouse4\nenter_vehicle=G\nPAUSE = P\nshoot_key = X\ncover = none\nhorn = nonsense\n\
            sensitivity = 2\ninvert_y = 1\nkeyboard_driving = 0\nvehicle_auto_center = 0\nwalk = LAlt\nwalk_scale = 0.3\n";
        let (text, _) = taken_over(darner, USUAL);
        assert_eq!(["A", "X", "Y", "Menu", "RT", "RB", "Walk"].map(|n| line(&text, n)), ["LShift, Enter", "Space, Mouse4", "G", "Esc, P, M", "Mouse1, X", "none", "LAlt"]);
        assert_eq!(["Horn", "MoveUp", "B"].map(|n| line(&text, n)), ["N", "W", "R, Backspace"], "what it does not say, or not so that it is known");
        assert_eq!(["AimSensitivity", "InvertY", "KeyboardDriving", "VehicleAutoCenter", "AutoPadLayout", "WalkScale"].map(|n| line(&text, n)), ["0.00300", "1", "0", "off", "0", "0.3"]);
        assert_eq!(text.lines().count(), USUAL.lines().count() + 1, "WalkScale has no line in the usual file");
    }

    #[test]
    fn darners_own_layout_changes_nothing_but_what_the_player_did() {
        let (text, changed) = taken_over("profile = darner\nlook_behind = Mouse3\nfocus = none\nsprint = SHIFT\n", USUAL);
        assert_eq!((text.as_str(), changed), (USUAL, 0));
        let (text, changed) = taken_over("profile = darner\ncover = Mouse5\n", USUAL);
        assert_eq!((line(&text, "RB"), line(&text, "AutoPadLayout"), changed), ("Mouse5", "0", 2));
    }

    #[test]
    fn a_file_without_keys_is_the_classic_layout_as_darner_reads_it() {
        let (text, _) = taken_over("sensitivity = 2\n", USUAL);
        assert_eq!(["Y", "Walk", "QuickThrow", "AimSensitivity"].map(|n| line(&text, n)), ["F, E", "G", "none", "0.00300"]);
    }

    #[test]
    fn the_key_for_a_screenshot_is_darners() {
        assert_eq!(screenshot_in(""), [0x7b]);
        assert_eq!(screenshot_in("screenshot = F9, Num5"), [0x78, 0x65]);
        assert!(screenshot_in("screenshot = none").is_empty());
    }

    #[test]
    fn darners_own_keys_are_read_and_keep_their_old_defaults() {
        assert_eq!(
            own_keys_in(""),
            [vec![0x70, 0x79], vec![0x71], vec![0x72], vec![0x73], vec![0x78]],
            "F1 and F10, F2, F3, F4 and F9 without lines"
        );
        let said = own_keys_in("show_menu = F9\nshow_limits = none\nshow_stats = F6, Num5\nshow_fps = P\nshow_panels = nonsense\n");
        assert_eq!(
            said,
            [vec![0x78], vec![], vec![0x75, 0x65], vec![b'P'], vec![0x78]],
            "chosen keys, an unbound box and an unknown name left at its default"
        );
    }
}
