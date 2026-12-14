//! F1's Trainer tab (`crate::trainer` does the work): a row per section that
//! opens and closes, under it a row per option, a switch or an action that
//! Enter runs, with its hotkeys beside its value (Set hotkey: `super::look`).
//! The switches and keys are kept in `trainer.ini` beside `settings.ini`, the
//! pad combinations in `settings.ini`'s `[controller]`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

use crate::modules::gameinput::mouse;
use crate::trainer::{self, ACTIONS, Section};

/// The Trainer tab's sections open, bit per `Section::ALL` index (all closed at the start).
static OPEN: AtomicU8 = AtomicU8::new(0);

pub(super) fn is_open(k: usize) -> bool {
    OPEN.load(Ordering::Relaxed) >> k & 1 == 1
}

pub(super) fn set_open(k: usize, open: bool) {
    if k < 8 {
        if open {
            OPEN.fetch_or(1 << k, Ordering::Relaxed);
        } else {
            OPEN.fetch_and(!(1 << k), Ordering::Relaxed);
        }
    }
}

/// A section row's name: open or closed, and the section.
pub(super) fn fold_label(k: usize) -> String {
    let name = Section::ALL.get(k).map(|s| t(s.locale_key())).unwrap_or_default();
    format!("{} {name}", if is_open(k) { "-" } else { "+" })
}

/// A section row's value: how many options it has, and how many are on.
pub(super) fn fold_value(k: usize) -> String {
    let Some(&section) = Section::ALL.get(k) else { return String::new() };
    let all: Vec<usize> = (0..ACTIONS.len()).filter(|&i| ACTIONS[i].section == section).collect();
    let on = all.iter().filter(|&&i| trainer::is_on(i)).count();
    darner_core::i18n::format("trainer.fold.value", &[&all.len(), &on])
}

/// A key combination as shown and kept: `Ctrl+H`.
pub(super) fn key_name(k: u16) -> String {
    trainer::combo_name(k, mouse::vk_name)
}

fn file(settings: &Path) -> PathBuf {
    settings.with_file_name("trainer.ini")
}

fn t(key: &str) -> String {
    darner_core::i18n::text(key).to_owned()
}

/// Reads `trainer.ini` (none: every switch off, no key bound).
pub(super) fn load(settings: &Path) {
    let path = file(settings);
    if let Ok(text) = std::fs::read_to_string(&path) {
        let (on, keys) = trainer::parse_config(&text, mouse::parse_vk);
        trainer::apply_config(on, &keys);
    }
}

fn save(settings: &Path) -> Result<(), String> {
    let keys: Vec<u16> = (0..ACTIONS.len()).map(trainer::key).collect();
    let text = trainer::config_text(trainer::switches(), &keys, mouse::vk_name);
    super::save(&file(settings), &text).map_err(|e| darner_core::i18n::format("trainer.not_saved", &[&e.to_string()]))
}

/// The tab's sections: each one's locale key and its options' indices.
pub(super) fn sections() -> Vec<(&'static str, Vec<usize>)> {
    Section::ALL
        .iter()
        .map(|&s| (s.locale_key(), (0..ACTIONS.len()).filter(|&i| ACTIONS[i].section == s).collect()))
        .collect()
}

pub(super) fn label(i: usize) -> String {
    t(&format!("trainer.{}.label", ACTIONS[i].key))
}

pub(super) fn about(i: usize) -> String {
    t(&format!("trainer.{}.about", ACTIONS[i].key))
}

pub(super) fn is_toggle(i: usize) -> bool {
    ACTIONS[i].toggle
}

/// A row's values and the one it has: a switch's off and on, an action's run.
pub(super) fn values(i: usize) -> (Vec<String>, usize) {
    if is_toggle(i) {
        (vec![t("menu.choice.off"), t("menu.choice.on")], usize::from(trainer::is_on(i)))
    } else {
        (vec![t("trainer.run")], 0)
    }
}

/// A switch set (and saved): the note to show, if any.
pub(super) fn set(settings: &Path, i: usize, on: bool) -> Option<String> {
    if !is_toggle(i) || trainer::is_on(i) == on {
        return None;
    }
    trainer::set_on(i, on);
    save(settings).err().or_else(|| (!trainer::ready()).then(|| t("trainer.not_ready")))
}

/// An action asked for (it runs at the next script update): the note.
pub(super) fn run(i: usize) -> String {
    if !trainer::ready() {
        return t("trainer.not_ready");
    }
    trainer::fire(i);
    darner_core::i18n::format("trainer.asked", &[&label(i)])
}

/// The notes under a row: the result of the last action and whether the trainer runs.
pub(super) fn notes() -> Vec<String> {
    let mut notes = Vec::new();
    if !trainer::ready() {
        notes.push(t("trainer.not_ready"));
    }
    let last = trainer::last();
    if last.starts_with("trainer.") {
        notes.push(darner_core::i18n::format("trainer.last", &[&t(&last)]));
    }
    notes.push(t("trainer.untested"));
    notes
}

/// Option `i`'s key combination set (0: none, taken off another option it was on), and saved.
pub(super) fn bind_key(settings: &Path, i: usize, k: u16) -> Result<(), String> {
    if i < ACTIONS.len() {
        trainer::set_key(i, k);
    }
    save(settings)
}
