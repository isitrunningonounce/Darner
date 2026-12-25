//! What a PlayStation controller does beyond buttons, as the player chooses it: rows of the menu, by their names and the words of their values, and the
//! variables that say some of them at the start. Everything here counts at once.

use crate::options::{self, ControllerOption as O};

/// A row: its name, the variable that says it at the start, what it sets, and what its words mean.
struct Row {
    key: &'static str,
    variable: Option<&'static str>,
    option: O,
    means: fn(&str) -> Option<Option<f32>>,
}

const fn row(key: &'static str, variable: Option<&'static str>, option: O, means: fn(&str) -> Option<Option<f32>>) -> Row {
    Row { key, variable, option, means }
}

const ROWS: &[Row] = &[
    row("ds_link", Some("DARNER_DS_LINK"), O::Connection, link),
    row("ds_trigger_strength", Some("DARNER_DS_TRIGGER_STRENGTH"), O::TriggerStrength, strength),
    row("ds_aim_trigger", None, O::AimTrigger, strength),
    row("ds_shoot_trigger", None, O::ShootTrigger, strength),
    row("ds_brake_trigger", None, O::BrakeTrigger, strength),
    row("ds_gas_trigger", None, O::GasTrigger, strength),
    row("ds_stiffness", None, O::AlwaysOnStiffness, |word| number(word, 0..=10)),
    row("ds_lightbar", Some("DARNER_DS_LIGHTBAR"), O::LightBarColor, colour),
    row("ds_lightbar_first", None, O::FirstLightBar, colour),
    row("ds_lightbar_second", None, O::SecondLightBar, colour),
    row("ds_police_lights", None, O::LightBar, switch),
    row("ds_wanted_stars", None, O::WantedStars, switch),
    row("ds_haptics_boost", None, O::HapticsBoost, boost),
    row("ds_speaker", Some("DARNER_DS_SPEAKER"), O::Speaker, speaker),
    row("ds_speaker_volume", Some("DARNER_DS_SPEAKER_VOLUME"), O::SpeakerVolume, volume),
    row("ds_phone", None, O::PhoneSpeaker, switch),
    row("ds_police_radio", None, O::CopScanner, switch),
    row("ds_mute_button", None, O::MuteButton, switch),
    row("ds_touchpad", Some("DARNER_DS_TOUCHPAD"), O::Touchpad, touchpad),
    row("ds_touch_speed", None, O::TouchSpeed, speed),
    row("ds_touch_invert", None, O::TouchInvert, switch),
    row("ds_swipe_up", None, O::SwipeUp, button),
    row("ds_swipe_down", None, O::SwipeDown, button),
    row("ds_swipe_left", None, O::SwipeLeft, button),
    row("ds_swipe_right", None, O::SwipeRight, button),
    row("ds_swipe_up_hold", None, O::SwipeHoldUp, button),
    row("ds_swipe_down_hold", None, O::SwipeHoldDown, button),
    row("ds_swipe_left_hold", None, O::SwipeHoldLeft, button),
    row("ds_swipe_right_hold", None, O::SwipeHoldRight, button),
];

fn is_one_of(word: &str, words: &[&str]) -> bool {
    words.iter().any(|w| word.eq_ignore_ascii_case(w))
}

fn is_off(word: &str) -> bool {
    is_one_of(word, &["0", "off", "false", "no", "none"])
}

/// The usual: nothing chosen.
fn is_usual(word: &str) -> bool {
    is_one_of(word, &["", "default", "same", "dynamic", "auto"])
}

fn number(word: &str, range: std::ops::RangeInclusive<u8>) -> Option<Option<f32>> {
    if is_off(word) {
        return Some(Some(0.0));
    }
    word.parse::<u8>().ok().filter(|n| range.contains(n)).map(|n| Some(f32::from(n)))
}

fn switch(word: &str) -> Option<Option<f32>> {
    match word {
        _ if is_off(word) => Some(Some(0.0)),
        _ if is_one_of(word, &["1", "on", "true", "yes"]) => Some(Some(1.0)),
        _ => is_usual(word).then_some(None),
    }
}

fn link(word: &str) -> Option<Option<f32>> {
    match word {
        _ if is_one_of(word, &["bluetooth", "bt", "wireless"]) => Some(Some(1.0)),
        _ if is_one_of(word, &["usb", "cable", "wired"]) => Some(Some(2.0)),
        _ => is_usual(word).then_some(None),
    }
}

/// 10 is as on a PlayStation 5. (The words are from when there were only these.)
fn strength(word: &str) -> Option<Option<f32>> {
    match word {
        _ if is_one_of(word, &["strong", "high"]) => Some(Some(10.0)),
        _ if is_one_of(word, &["medium", "mid"]) => Some(Some(7.0)),
        _ if is_one_of(word, &["weak", "low"]) => Some(Some(3.0)),
        _ if is_usual(word) => Some(None),
        _ => number(word, 0..=20),
    }
}

fn colour(word: &str) -> Option<Option<f32>> {
    const COLOURS: [&[&str]; 7] = [&["blue"], &["red"], &["amber", "orange"], &["magenta", "pink"], &["green"], &["purple"], &["white"]];
    if is_off(word) {
        return Some(Some(0.0));
    }
    let at = COLOURS.iter().position(|words| is_one_of(word, words)).map(|at| Some(at as f32 + 1.0));
    at.or(is_usual(word).then_some(None))
}

fn boost(word: &str) -> Option<Option<f32>> {
    const BOOSTS: [(&str, f32); 4] = [("low", 3.25), ("medium", 5.5), ("high", 7.75), ("max", 10.0)];
    if is_off(word) || is_usual(word) {
        return Some(None);
    }
    BOOSTS.iter().find(|(of, _)| word.eq_ignore_ascii_case(of)).map(|&(_, by)| Some(by))
}

fn speaker(word: &str) -> Option<Option<f32>> {
    if word.eq_ignore_ascii_case("both") { Some(Some(2.0)) } else if word.eq_ignore_ascii_case("pad") { Some(Some(1.0)) } else { switch(word) }
}

/// 10 to 100, of the steps the controller has: from 64, below which nothing is heard, to 100.
fn volume(word: &str) -> Option<Option<f32>> {
    if is_usual(word) {
        return Some(None);
    }
    word.trim_end_matches('%').trim().parse::<f32>().ok().filter(|n| n.is_finite()).map(|n| Some(60.0 + n.clamp(10.0, 100.0) * 0.4))
}

fn touchpad(word: &str) -> Option<Option<f32>> {
    match word {
        _ if word.eq_ignore_ascii_case("map") => Some(Some(1.0)),
        _ if word.eq_ignore_ascii_case("swipes") => Some(Some(3.0)),
        _ if word.eq_ignore_ascii_case("split") => Some(Some(4.0)),
        _ if is_off(word) => Some(Some(0.0)),
        _ => (is_usual(word) || is_one_of(word, &["1", "on", "true", "yes"])).then_some(None),
    }
}

fn speed(word: &str) -> Option<Option<f32>> {
    const SPEEDS: [f32; 10] = [0.3, 0.45, 0.6, 0.8, 1.0, 1.25, 1.5, 1.9, 2.4, 3.0];
    if is_usual(word) {
        return Some(None);
    }
    word.parse::<usize>().ok().and_then(|n| SPEEDS.get(n.checked_sub(1)?)).map(|&by| Some(by))
}

/// The buttons a swipe can press, in the order of [`crate::touchpad`]'s table.
const BUTTONS: [&str; 16] = [
    "cross", "circle", "square", "triangle", "l1", "r1", "l2", "r2", "l3", "r3", "up", "down", "left", "right", "options", "touchpad",
];

fn button(word: &str) -> Option<Option<f32>> {
    if is_off(word) {
        return Some(Some(0.0));
    }
    let at = BUTTONS.iter().position(|of| word.eq_ignore_ascii_case(of)).map(|at| Some(at as f32 + 1.0));
    at.or(is_usual(word).then_some(None))
}

/// The rows' names.
pub fn rows() -> impl Iterator<Item = &'static str> {
    ROWS.iter().map(|row| row.key)
}

/// The haptics (`DARNER_DS_HAPTICS`) from now on: "1", "0" or "auto". `false`: that counts from the next start on.
pub fn set_haptics(word: &str) -> bool {
    crate::haptics::set_live_mode(word)
}

/// Whether [`set_haptics`] counts at once.
pub fn haptics_change_at_once() -> bool {
    crate::haptics::is_hooked()
}

/// Whether the row is one of these.
pub fn is(key: &str) -> bool {
    ROWS.iter().any(|row| row.key == key)
}

/// The row has this value from now on. `false`: there is no such row, or no such value.
pub fn say(key: &str, word: &str) -> bool {
    let Some(row) = ROWS.iter().find(|row| row.key == key) else { return false };
    let Some(value) = (row.means)(word.trim()) else { return false };
    options::set(row.option, value);
    if row.option == O::LightBarColor && value.is_none() {
        crate::playstation::let_lightbar_go();
    }
    true
}

/// Whether the word is one of the row's.
pub fn knows(key: &str, word: &str) -> bool {
    ROWS.iter().any(|row| row.key == key && (row.means)(word.trim()).is_some())
}

/// What the variables say, when the program begins.
pub(crate) fn begin() {
    for row in ROWS {
        let Some(variable) = row.variable else { continue };
        let Some(word) = std::env::var(variable).ok().filter(|word| !word.trim().is_empty()) else { continue };
        if !say(row.key, &word) && !(variable == "DARNER_DS_LIGHTBAR" && crate::playstation::configured_lightbar().is_some()) {
            tracing::warn!("input: {variable}={word:?} is none of its values");
        }
    }
    // (One for each trigger, wherever the player is, from before there were four.)
    for (variable, options) in
        [("DARNER_DS_TRIGGER_STRENGTH_LEFT", [O::AimTrigger, O::BrakeTrigger]), ("DARNER_DS_TRIGGER_STRENGTH_RIGHT", [O::ShootTrigger, O::GasTrigger])]
    {
        let Some(value) = std::env::var(variable).ok().and_then(|word| strength(word.trim())) else { continue };
        for option in options {
            if value.is_some() {
                options::set(option, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_mean_what_the_parts_read() {
        let of = |key: &str, word: &str| (ROWS.iter().find(|row| row.key == key).unwrap().means)(word);
        assert_eq!(["strong", "medium", "weak", "off", "20", "1", "21", "x"].map(|w| of("ds_trigger_strength", w)), [
            Some(Some(10.0)), Some(Some(7.0)), Some(Some(3.0)), Some(Some(0.0)), Some(Some(20.0)), Some(Some(1.0)), None, None
        ]);
        assert_eq!(["same", "off", "3"].map(|w| of("ds_aim_trigger", w)), [Some(None), Some(Some(0.0)), Some(Some(3.0))]);
        assert_eq!(["dynamic", "off", "blue", "white", "#112233"].map(|w| of("ds_lightbar", w)), [Some(None), Some(Some(0.0)), Some(Some(1.0)), Some(Some(7.0)), None]);
        assert_eq!(["10", "50", "100", "x"].map(|w| of("ds_speaker_volume", w)), [Some(Some(64.0)), Some(Some(80.0)), Some(Some(100.0)), None]);
        assert_eq!(["both", "pad", "0"].map(|w| of("ds_speaker", w)), [Some(Some(2.0)), Some(Some(1.0)), Some(Some(0.0))]);
        assert_eq!(["on", "0", "map", "swipes", "split"].map(|w| of("ds_touchpad", w)), [Some(None), Some(Some(0.0)), Some(Some(1.0)), Some(Some(3.0)), Some(Some(4.0))]);
        assert_eq!(["auto", "bluetooth", "usb"].map(|w| of("ds_link", w)), [Some(None), Some(Some(1.0)), Some(Some(2.0))]);
        assert_eq!(["off", "low", "max"].map(|w| of("ds_haptics_boost", w)), [Some(None), Some(Some(3.25)), Some(Some(10.0))]);
        assert_eq!(["5", "10", "0", "11"].map(|w| of("ds_touch_speed", w)), [Some(Some(1.0)), Some(Some(3.0)), None, None]);
        assert_eq!(["default", "off", "cross", "touchpad"].map(|w| of("ds_swipe_up", w)), [Some(None), Some(Some(0.0)), Some(Some(1.0)), Some(Some(16.0))]);
    }

    #[test]
    fn each_row_sets_an_option_of_its_own() {
        for (i, row) in ROWS.iter().enumerate() {
            assert!(ROWS[..i].iter().all(|other| other.key != row.key && other.option != row.option), "{}", row.key);
        }
        assert!(is("ds_link") && !is("ds_triggers") && !say("ds_link", "smoke") && !say("nothing", "1"));
    }
}
