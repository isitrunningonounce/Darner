//! TrueKeys' keys as the menu's list has them, and how one is changed there.
//!
//! A key has a line in nearly every section of `truekeys.ini` (on foot, at the wheel, in menus), and other lines press it by its name. So a key is not
//! moved alone: the two keys trade places in the whole file, and what each of them did, the other does. Nothing is lost by that, nothing is on two keys
//! that was not before, and doing it again undoes it. The file says at its top which keys traded places ([`SAID`]), because what an older file lacks is
//! looked for by the usual names ([`usual_names`]).

use super::pad;
#[cfg(test)]
use super::USUAL;

/// How the line begins that says which keys traded places, one pair after the other.
const SAID: &str = "# Darner: keys that traded places in F1:";

/// The rows of the menu's list, and what tells the key of each: a section, and a word its line has there.
const ROWS: &[(&str, &str, &str)] = &[
    ("move_up", "foot", "@LS_UP"),
    ("move_down", "foot", "@LS_DOWN"),
    ("move_left", "foot", "@LS_LEFT"),
    ("move_right", "foot", "@LS_RIGHT"),
    ("look_up", "common", "@RS_UP"),
    ("look_down", "common", "@RS_DOWN"),
    ("look_left", "common", "@RS_LEFT"),
    ("look_right", "common", "@RS_RIGHT"),
    ("sprint_on_foot", "native", "SPRINT"),
    ("jump_on_foot", "native", "JUMP"),
    ("crouch_on_foot", "native", "DUCK"),
    ("take_cover", "native", "COVER"),
    ("reload", "native", "RELOAD"),
    ("enter_vehicle", "native", "ENTER"),
    ("interact", "common", "key:F22"),
    ("weapon_wheel", "native", "OPEN_WHEEL_MENU"),
    ("quick_throw", "native", "QUICK_THROW"),
    ("phone", "native", "PHONE"),
    ("map_key", "native", "MAP"),
    ("look_behind", "native", "LOOK_BEHIND"),
    ("focus", "native", "SPECIAL_ABILITY"),
    ("dpad_up", "native", "PHONE_RESPOND"),
    ("dpad_down", "native", "DROP_WEAPON"),
    ("dpad_left", "native", "ITEM_HAND_SWAP"),
    ("dpad_right", "native", "OPEN_PHOTO_MODE"),
    ("headlights", "native", "VEH_HEADLIGHT_NEXT"),
    ("nitrous", "native", "VEH_CAR_BOOST"),
    ("vehicle_duck", "native", "VEH_DUCK"),
    ("radio_previous", "vehicle", "tap(350-470):HUD_QUICK_SELECT_AUDIO_SELECTION_PREV"),
    ("radio_next", "vehicle", "tap(350-470):HUD_QUICK_SELECT_AUDIO_SELECTION_NEXT"),
    ("flight_pitch_down", "heli", "@PITCH_DOWN"),
    ("flight_pitch_up", "heli", "@PITCH_UP"),
    ("flight_roll_left", "heli", "@ROLL_LEFT"),
    ("flight_roll_right", "heli", "@ROLL_RIGHT"),
];

/// The same for files that had those keys before the groups `@RS_…`, and were left as they are for something of the player's in them.
const OLDER: &[(&str, &str, &str)] = &[
    ("look_up", "foot", "GAME_MENU_RIGHT_STICK_UP"),
    ("look_down", "foot", "GAME_MENU_RIGHT_STICK_DOWN"),
    ("look_left", "foot", "GAME_MENU_RIGHT_STICK_LEFT"),
    ("look_right", "foot", "GAME_MENU_RIGHT_STICK_RIGHT"),
];

/// Whether the list has this row while TrueKeys plays.
pub fn there_is(row: &str) -> bool {
    ROWS.iter().any(|(name, ..)| *name == row)
}

/// A line's section, if it begins one, without what stands behind it (`[aim : -]`).
pub(super) fn section_of(line: &str) -> Option<String> {
    Some(line.trim().strip_prefix('[')?.split([']', ':']).next().unwrap_or("").trim().to_ascii_lowercase())
}

/// F13 to F24, which no keyboard has: they stand for something inside the file.
pub(super) fn is_inner(key: u16) -> bool {
    (0x7C..=0x87).contains(&key)
}

/// The key of a row in this file.
pub(super) fn key_in(text: &str, row: &str) -> Option<u16> {
    ROWS.iter().chain(OLDER).filter(|(name, ..)| *name == row).find_map(|(_, section, word)| key_with(text, section, word))
}

/// The key whose line in this section has the word.
fn key_with(text: &str, section: &str, word: &str) -> Option<u16> {
    let mut now = String::new();
    for line in text.lines() {
        if let Some(name) = section_of(line) {
            now = name;
        } else if now == section
            && let Some((key, what)) = line.split('#').next().unwrap_or("").split_once('=')
            && what.split_whitespace().any(|w| w.eq_ignore_ascii_case(word))
            && let Some(key) = pad::key_code(key.trim()).filter(|key| !is_inner(*key))
        {
            return Some(key);
        }
    }
    None
}

/// The key's name in the file for one that Windows tells of, or why it cannot be a key of the list.
pub(super) fn taken(vk: u8) -> Result<u16, &'static str> {
    // (The file knows left and right apart; which of them was pressed is not told here.)
    let key = match vk {
        0x10 => 0xA0,
        0x11 => 0xA2,
        0x12 => 0xA4,
        other => u16::from(other),
    };
    match key {
        0x01 | 0x02 => Err("The left and the right mouse button stay as they are: they shoot, aim and click in menus."),
        0x1B => Err("Esc stays the key for the pause menu."),
        // (F5, F6 and F8 are nobody's.)
        0x70..=0x87 if !matches!(key, 0x74 | 0x75 | 0x77) => Err("That F key is Darner's own. F5, F6 and F8 are free."),
        _ if !pad::key_name(key).starts_with("vk") => Ok(key),
        _ => Err("TrueKeys has no name for that key."),
    }
}

/// `text` with the two keys in each other's place: where a line begins with one, where a line presses one (`key:`), and in the options that name one.
fn traded(text: &str, one: u16, two: u16) -> String {
    let other = |name: &str| match pad::key_code(name) {
        Some(key) if key == one => Some(pad::key_name(two)),
        Some(key) if key == two => Some(pad::key_name(one)),
        _ => None,
    };
    // One word in its place, with the blanks around it.
    let put = |word: &str| match other(word.trim()) {
        Some(name) => word.replacen(word.trim(), &name, 1),
        None => word.to_owned(),
    };
    let mut section = String::new();
    let mut out = String::with_capacity(text.len() + 64);
    for line in text.split_inclusive('\n') {
        if let Some(name) = section_of(line) {
            section = name;
        }
        let (says, remark) = line.split_at(line.find('#').unwrap_or(line.len()));
        let Some((key, what)) = says.split_once('=').filter(|_| !matches!(section.as_str(), "" | "mouse")) else {
            out.push_str(line);
            continue;
        };
        if section == "options" {
            let names_one = matches!(key.trim().to_ascii_lowercase().as_str(), "aim_key" | "pressure_key");
            let what = if names_one { put(what) } else { what.to_owned() };
            out.extend([key, "=", &what, remark]);
            continue;
        }
        out.push_str(&if section == "groups" { key.to_owned() } else { put(key) });
        out.push('=');
        for word in what.split_inclusive(char::is_whitespace) {
            match word.rfind("key:").map(|at| word.split_at(at + 4)) {
                Some((before, name)) => {
                    out.push_str(before);
                    out.push_str(&put(name));
                }
                None => out.push_str(word),
            }
        }
        out.push_str(remark);
    }
    out
}

/// The pairs that traded places in this file, the first one first.
fn pairs(text: &str) -> Vec<(u16, u16)> {
    let said = text.lines().find_map(|line| line.trim().strip_prefix(SAID)).unwrap_or("");
    let pair = |two: &str| {
        let (one, two) = two.trim().split_once(' ')?;
        Some((pad::key_code(one)?, pad::key_code(two)?))
    };
    said.split(';').filter_map(pair).collect()
}

/// The pairs in words.
pub(super) fn said(pairs: &[(u16, u16)]) -> String {
    let pair = |(one, two): &(u16, u16)| format!("{} {}", pad::key_name(*one), pad::key_name(*two));
    pairs.iter().map(pair).collect::<Vec<_>>().join("; ")
}

/// The file with these pairs said at its top (and no others).
fn saying(text: &str, pairs: &[(u16, u16)]) -> String {
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let rest = text.split_inclusive('\n').filter(|line| !line.trim().starts_with(SAID));
    let first = if pairs.is_empty() { String::new() } else { format!("{SAID} {}{end}", said(pairs)) };
    std::iter::once(first.as_str()).chain(rest).collect()
}

/// `text` with the row's key and `key` in each other's place; none if the row has that key already.
pub(super) fn changed(text: &str, row: &str, key: u16) -> Result<Option<String>, String> {
    let now = key_in(text, row).ok_or("This is not in your truekeys.ini in the usual way: change it there.")?;
    Ok((now != key).then(|| after_trade(text, now, key)))
}

/// `text` with the two keys in each other's place, which it says at its top.
pub(super) fn after_trade(text: &str, now: u16, key: u16) -> String {
    let mut pairs = pairs(text);
    // (Back again: as if nothing had been.)
    if pairs.last().is_some_and(|&(one, two)| (one, two) == (now, key) || (two, one) == (now, key)) {
        pairs.pop();
    } else {
        pairs.push((now, key));
    }
    saying(&traded(text, now, key), &pairs)
}

/// The file as it would be had no key traded its place, and the pairs that did.
pub(super) fn usual_names(text: String) -> (String, Vec<(u16, u16)>) {
    let pairs = pairs(&text);
    if pairs.is_empty() {
        return (text, pairs);
    }
    let back = pairs.iter().rev().fold(text, |text, &(one, two)| traded(&text, one, two));
    (saying(&back, &[]), pairs)
}

/// The other way round.
pub(super) fn own_names(text: String, pairs: &[(u16, u16)]) -> String {
    if pairs.is_empty() {
        return text;
    }
    saying(&pairs.iter().fold(text, |text, &(one, two)| traded(&text, one, two)), pairs)
}

/// The usual keys of all rows.
#[cfg(test)]
pub(super) fn usual_keys() -> Vec<u16> {
    ROWS.iter().filter_map(|(row, ..)| usual(row)).collect()
}

/// The usual key of a row.
#[cfg(test)]
fn usual(row: &str) -> Option<u16> {
    key_in(USUAL, row)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u16 = b'T' as u16;
    const R: u16 = b'R' as u16;

    #[test]
    fn every_row_has_a_key_of_its_own_in_the_usual_file() {
        let mut keys: Vec<u16> = ROWS.iter().map(|(row, ..)| usual(row).unwrap_or_else(|| panic!("{row} has no key"))).collect();
        assert_eq!(["move_up", "reload", "interact", "focus", "radio_next"].map(|row| usual(row).map(pad::key_name)), ["W", "R", "E", "CapsLock", "Period"].map(|k| Some(k.to_owned())));
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), ROWS.len());
        // The right stick, by the older lines as well.
        assert_eq!(key_in("[common]\nP = key:Esc\n[foot]\nJ = GAME_MENU_RIGHT_STICK_LEFT\n", "look_left"), Some(u16::from(b'J')));
        assert_eq!(usual("look_left"), Some(u16::from(b'J')));
        assert!(there_is("reload") && !there_is("walk") && key_in(USUAL, "walk").is_none());
    }

    #[test]
    fn two_keys_trade_places_wherever_they_stand() {
        let text = "[options]\r\naim_key = Mouse3 # R\r\nhost_pad = r\r\n[native]\r\nR = RELOAD   # R\r\nT = DETONATE\r\n[groups]\r\n@R = R T key:R\r\n[foot]\r\nt = short(0-80):key:R hold:key:F23 @R\r\nMouse3 = key:t\r\n[mouse]\r\nr = T\r\n";
        let after = traded(text, R, T);
        assert_eq!(after, "[options]\r\naim_key = Mouse3 # R\r\nhost_pad = r\r\n[native]\r\nT = RELOAD   # R\r\nR = DETONATE\r\n[groups]\r\n@R = R T key:T\r\n[foot]\r\nR = short(0-80):key:T hold:key:F23 @R\r\nMouse3 = key:R\r\n[mouse]\r\nr = T\r\n");
        assert!(traded(text, 0x04, T).contains("aim_key = T # R"));
        // Every line stays, and the same again undoes it.
        assert_eq!(traded(&traded(USUAL, R, T), R, T), USUAL);
        assert_eq!(traded(USUAL, R, T).lines().count(), USUAL.lines().count());
    }

    #[test]
    fn a_change_says_so_and_the_way_back_leaves_nothing() {
        let once = changed(USUAL, "reload", T).unwrap().expect("another key");
        assert_eq!((key_in(&once, "reload"), pairs(&once)), (Some(T), vec![(R, T)]));
        assert!(changed(&once, "reload", T).unwrap().is_none());
        assert_eq!(changed(&once, "reload", R).unwrap().as_deref(), Some(USUAL));
        // Several, one through the other; all of them come back in their order.
        let twice = changed(&once, "phone", T).unwrap().unwrap();
        assert_eq!(["phone", "reload"].map(|row| key_in(&twice, row).map(pad::key_name)), [Some("T".into()), Some("N".into())]);
        let (back, said) = usual_names(twice.clone());
        assert_eq!((back.as_str(), said.len()), (USUAL, 2));
        assert_eq!(own_names(back, &said), twice);
        assert!(changed("[native]\nR = PHONE\n", "reload", T).is_err());
    }

    #[test]
    fn a_file_with_changed_keys_gets_what_is_new_under_its_own_names() {
        // The trunk's line of an older file is missing, and R and U traded places.
        let older = USUAL.replace("Space = hold:key:F24", "");
        let own = changed(&older, "reload", u16::from(b'U')).unwrap().unwrap();
        let (names, said) = usual_names(own);
        assert_eq!(names, older);
        let newer = own_names(names.replace("[foot]\n", "[foot]\nR = PHONE\n").replace("[foot]\r\n", "[foot]\r\nR = PHONE\r\n"), &said);
        assert!(newer.contains("\nU = PHONE") && !newer.contains("\nR = PHONE"));
    }

    #[test]
    fn some_keys_are_not_for_the_list() {
        assert_eq!([0x10, 0x11, 0x12, 0x05, 0x74, b'T'].map(taken), [Ok(0xA0), Ok(0xA2), Ok(0xA4), Ok(0x05), Ok(0x74), Ok(T)]);
        assert!([0x01, 0x02, 0x1B, 0x70, 0x7B, 0x87, 0x5B, 0xFF].map(taken).iter().all(Result::is_err));
    }
}
