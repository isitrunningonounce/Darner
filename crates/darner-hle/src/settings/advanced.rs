//! Darner's F1 "Advanced (for tests)" tab: switches for tests, each a start
//! option of `super::extra::STARTS` kept in the menu's own file and handed to
//! the next start as Darner's own variable ([`start_vars`], set by
//! `darner run` before the title starts).
//!
//! What each row does in this build:
//! - Console add-ons owned (`DARNER_DLC_OWNED`): the store answers that the
//!   player owns the title's add-ons, for players who own them on their console
//!   (`darner_hle` `xstore.rs`; default off).
//! - Early depth test (`DARNER_EARLY_DEPTH`): the base's early depth test of
//!   the translation, `0` takes it away (`darner_shader::emit::early_depth_on`).
//! - Card compares from (`DARNER_CARD_BUFFERS_MIN_KB`): the least size of a
//!   title buffer copy in the card's memory (`darner_gpu` `shadow::card_least`;
//!   the base's 1024 stays its default).
//! - Recording threads (`DARNER_RECORDING_THREADS`): the base's added
//!   recording threads (`apps/darner` `subrender.rs`; the base's default,
//!   the most the build allows, stays).
//! - Rain fog fix (`DARNER_RAIN_RANGE`), Record set guard
//!   (`DARNER_RECORD_GUARD`), Step over game checks
//!   (`DARNER_SKIP_TITLE_ASSERTS`): fixes of the title's code
//!   (`apps/darner` `hooks.rs`, `record_guard.rs`; `darner_loader` `crash.rs`).
//!
//! The others ([`WAITING`]) drive parts of Darner's renderer the base does
//! not have (its submission relay and line, card steps, thin lists, indirect
//! batches, the renderer port). They are shown dimmed with a note, and cannot
//! be changed, so no row silently does nothing: PARITY.md lists them.

use super::extra::{STARTS, start};

/// The tab's rows whose feature is not in this build (see the module).
pub(super) const WAITING: &[&str] = &[
    "relay",
    "card_steps",
    "placed_fills",
    "narrow_barriers",
    "indirect_batch",
    "port_constants",
    "thin",
    "join_parts",
    "async_submit",
    "bake_flush_narrow",
];

/// The tab's rows that work, each handed to the next start as its variable.
pub(super) const WORKING: &[&str] =
    &["dlc_owned", "early_depth", "card_buffers_min_kb", "recording_threads", "rain_range", "record_guard", "skip_title_asserts"];

/// Whether the start option `i` is one of [`WAITING`]: shown dimmed, with
/// the note `look.start.waiting`, and not changed.
pub(super) fn waiting(i: usize) -> bool {
    STARTS.get(i).is_some_and(|o| WAITING.contains(&o.key))
}

/// The variables the tab's working rows ([`WORKING`]) ask for at the next
/// start: for each row the menu's file keeps a value of other than the
/// default, its variable and that value (`value` reads the file by key). A
/// value the row does not offer is left out, as is the default: the code's
/// own default is the row's.
pub fn start_vars(value: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, &'static str)> {
    WORKING
        .iter()
        .filter_map(|&key| {
            let o = &STARTS[start(key)?];
            let kept = value(key)?;
            let at = o.values.iter().position(|(v, _)| *v == kept.trim())?;
            (at != 0).then_some((o.first?, o.values[at].0))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every row of the tab is a start option kept in the menu's file with
    /// Darner's variable, once, and is either working or waiting.
    #[test]
    fn every_row_is_a_kept_start_option_with_its_variable() {
        let vars = [
            ("dlc_owned", "DARNER_DLC_OWNED"),
            ("early_depth", "DARNER_EARLY_DEPTH"),
            ("relay", "DARNER_RELAY"),
            ("card_steps", "DARNER_CARD_STEPS"),
            ("placed_fills", "DARNER_PLACED_FILLS"),
            ("narrow_barriers", "DARNER_NARROW_BARRIERS"),
            ("indirect_batch", "DARNER_INDIRECT_BATCH"),
            ("card_buffers_min_kb", "DARNER_CARD_BUFFERS_MIN_KB"),
            ("port_constants", "DARNER_PORT_CONSTANTS"),
            ("thin", "DARNER_THIN"),
            ("join_parts", "DARNER_JOIN_PARTS"),
            ("async_submit", "DARNER_ASYNC_SUBMIT"),
            ("recording_threads", "DARNER_RECORDING_THREADS"),
            ("bake_flush_narrow", "DARNER_BAKE_FLUSH_NARROW"),
            ("rain_range", "DARNER_RAIN_RANGE"),
            ("record_guard", "DARNER_RECORD_GUARD"),
            ("skip_title_asserts", "DARNER_SKIP_TITLE_ASSERTS"),
        ];
        assert_eq!(vars.len(), WAITING.len() + WORKING.len());
        for (key, var) in vars {
            let i = start(key).unwrap_or_else(|| panic!("{key}"));
            assert_eq!(STARTS[i].first, Some(var), "{key}");
            assert_eq!(STARTS[i].store, super::super::extra::Store::Menu, "{key}");
            assert!(WAITING.contains(&key) != WORKING.contains(&key), "{key}");
            assert_eq!(waiting(i), WAITING.contains(&key), "{key}");
        }
    }

    /// Darner's shipped defaults first (the base's where it ships the
    /// feature with another): what the next start gets when nothing is kept.
    #[test]
    fn the_defaults_are_darners_or_the_bases() {
        let first = |key: &str| STARTS[start(key).unwrap()].values[0].0;
        for (key, default) in [
            ("dlc_owned", "0"),
            ("early_depth", "1"),
            ("relay", "2"),
            ("card_steps", "2"),
            ("placed_fills", "0"),
            ("narrow_barriers", "0"),
            ("indirect_batch", "2"),
            // The base's card copies start at 1 MiB (Darner's launcher: 64).
            ("card_buffers_min_kb", "1024"),
            ("port_constants", ""),
            ("thin", "1"),
            ("join_parts", "8"),
            ("async_submit", "0"),
            // The base's added threads: the most the build allows.
            ("recording_threads", ""),
            ("bake_flush_narrow", "1"),
            ("rain_range", "1"),
            ("record_guard", "1"),
            ("skip_title_asserts", "0"),
        ] {
            assert_eq!(first(key), default, "{key}");
        }
    }

    /// Kept values reach the next start as the variables the code reads;
    /// defaults, values not offered and waiting rows do not.
    #[test]
    fn kept_values_become_the_variables() {
        let kept = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| pairs.iter().find(|(k, _)| *k == key).map(|(_, v)| (*v).to_owned())
        };
        assert!(start_vars(kept(&[])).is_empty());
        let vars = start_vars(kept(&[
            ("early_depth", "0"),
            ("card_buffers_min_kb", "64"),
            ("recording_threads", "title"),
            ("rain_range", "0"),
            ("record_guard", "0"),
            ("skip_title_asserts", "1"),
            ("relay", "0"),
            ("thin", "0"),
        ]));
        assert_eq!(
            vars,
            [
                ("DARNER_EARLY_DEPTH", "0"),
                ("DARNER_CARD_BUFFERS_MIN_KB", "64"),
                ("DARNER_RECORDING_THREADS", "title"),
                ("DARNER_RAIN_RANGE", "0"),
                ("DARNER_RECORD_GUARD", "0"),
                ("DARNER_SKIP_TITLE_ASSERTS", "1"),
            ]
        );
        // The default, and a value the row does not offer.
        let vars = start_vars(kept(&[("early_depth", "1"), ("card_buffers_min_kb", "7"), ("recording_threads", " 6 ")]));
        assert_eq!(vars, [("DARNER_RECORDING_THREADS", "6")]);
    }
}
