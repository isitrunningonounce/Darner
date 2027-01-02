//! Why a key or a file could not be changed, in the menu's language. The input code says it in English, which is what the log keeps; what Windows
//! itself says is left as it is, so that it can be searched for.

use super::base::core::i18n::{format, text};

/// What the code says, and the catalog's key for it.
const WHOLE: &[(&str, &str)] = &[
    ("The left and the right mouse button stay as they are: they shoot, aim and click in menus.", "why.key.mouse_buttons"),
    ("Esc stays the key for the pause menu.", "why.key.esc"),
    ("That F key is Darner's own. F5, F6 and F8 are free.", "why.key.f_key"),
    ("TrueKeys has no name for that key.", "why.key.no_name"),
    ("This is not in your truekeys.ini in the usual way: change it there.", "why.truekeys.unusual"),
    ("TrueKeys has no key for that.", "why.truekeys.no_key"),
    ("there is no folder for truekeys.ini", "why.truekeys.no_folder"),
    ("there is no truekeys.ini", "why.truekeys.missing"),
    ("there is no bindings.ini", "why.bindings.missing"),
    ("bindings.ini not active", "why.bindings.not_active"),
    ("disabling keyboard input requires a restart", "why.bindings.restart"),
    ("no action assignments yet", "why.bindings.no_actions"),
    ("This button needs one that is held with it: Create, View, L3 or R3.", "why.pad.needs_modifier"),
    ("This combination opens the menu.", "why.pad.opens_menu"),
    ("This combination changes between first and third person.", "why.pad.changes_view"),
    ("Only one button can be held with it.", "why.pad.one_held"),
    ("not a usable name", "why.preset.bad_name"),
    ("a preset has that name", "why.preset.taken"),
    ("no such preset", "why.preset.missing"),
    ("too many deleted presets of that name", "why.preset.too_many_deleted"),
];

/// The same where Windows' own words follow ({0} in the catalog).
const BEGINNINGS: &[(&str, &str)] = &[
    ("what truekeys.ini says now cannot be kept: ", "why.truekeys.not_kept"),
    ("what bindings.ini says now cannot be kept: ", "why.bindings.not_kept"),
    ("Cannot save DLSS 5 settings: ", "why.dlss5.not_saved"),
];

/// `error` in the menu's language; as it is if it is none of these.
pub(super) fn why(error: impl std::fmt::Display) -> String {
    let error = error.to_string();
    if let Some((_, key)) = WHOLE.iter().find(|(said, _)| *said == error) {
        return text(key).to_owned();
    }
    match BEGINNINGS.iter().find_map(|(said, key)| Some((key, error.strip_prefix(said)?))) {
        Some((key, rest)) => format(key, &[&rest]),
        None => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use darner_input::{pad_bindings, truekeys};

    #[test]
    fn every_reason_is_in_the_catalog_as_the_code_says_it() {
        use darner_core::i18n::lookup;
        for (said, key) in WHOLE {
            assert_eq!(lookup(key), Some(*said), "{key}");
        }
        for (said, key) in BEGINNINGS {
            assert_eq!(lookup(key), Some(&*std::format!("{said}{{0}}")), "{key}");
            assert_eq!(why(std::format!("{said}os error 5")), std::format!("{said}os error 5"));
        }
        assert_eq!(why("Access is denied. (os error 5)"), "Access is denied. (os error 5)");
    }

    /// The input code's own refusals are all known here. (These are refused before any file is touched.)
    #[test]
    fn what_the_input_code_refuses_is_known() {
        let known = |said: &str| WHOLE.iter().any(|(one, _)| *one == said);
        for vk in [0x01, 0x1B, 0x70, 0xFF] {
            let said = truekeys::set_key("jump", vk).unwrap_err();
            assert!(known(&said), "{said}");
        }
        for button in 0..pad_bindings::BUTTONS.len() {
            for modifier in std::iter::once(None).chain((0..pad_bindings::MODIFIERS.len()).map(Some)) {
                if let Some(said) = pad_bindings::refusal(pad_bindings::Combo { modifier, button }) {
                    assert!(known(said), "{said}");
                }
            }
        }
    }
}
