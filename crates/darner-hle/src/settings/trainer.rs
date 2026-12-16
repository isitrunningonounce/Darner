//! F1's Trainer tab (`crate::trainer` does the work): a card per section, and Don't tempt
//! me under them; Enter on a card opens the section's page, a row per option (a switch or
//! an action Enter runs, its hotkeys beside its value, Set hotkey: `super::look`), and back
//! returns to the cards. Spawn's page has a row per class of vehicle instead.
//! The switches and keys are kept in `trainer.ini` beside `settings.ini`, the
//! pad combinations in `settings.ini`'s `[controller]`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU32, Ordering};

use crate::modules::gameinput::mouse;
use crate::trainer::{self, ACTIONS, Section};

/// The section whose page is open (a `Section::ALL` index, or [`BOUND`]); none: the cards.
static PAGE: AtomicU32 = AtomicU32::new(u32::MAX);

/// The page open: none while the cards show.
pub(super) fn page() -> Option<usize> {
    let k = PAGE.load(Ordering::Relaxed) as usize;
    (k <= BOUND).then_some(k)
}

pub(super) fn set_page(k: Option<usize>) {
    PAGE.store(k.filter(|&k| k <= BOUND).map_or(u32::MAX, |k| k as u32), Ordering::Relaxed);
}

/// Spawn's page: a row per class of vehicle.
pub(super) fn is_spawn(k: usize) -> bool {
    Section::ALL.get(k) == Some(&Section::Spawn)
}

/// The vehicle picked in each class (`crate::trainer::VEHICLE_CLASSES`).
static PICKED: [AtomicU16; 32] = [const { AtomicU16::new(0) }; 32];

pub(super) fn vehicle_classes() -> usize {
    trainer::VEHICLE_CLASSES.len().min(PICKED.len())
}

pub(super) fn class_label(c: usize) -> String {
    t(&format!("trainer.vehicles.{}", trainer::VEHICLE_CLASSES[c].key))
}

/// A class's vehicles' names and the one picked.
pub(super) fn class_values(c: usize) -> (Vec<String>, usize) {
    let all = trainer::VEHICLE_CLASSES[c].vehicles;
    let at = (PICKED[c].load(Ordering::Relaxed) as usize).min(all.len().saturating_sub(1));
    (all.iter().map(|v| v.0.to_owned()).collect(), at)
}

pub(super) fn pick_vehicle(c: usize, at: usize) {
    PICKED[c].store(at as u16, Ordering::Relaxed);
}

/// The stage's locale key while class `c`'s picked vehicle is being spawned.
pub(super) fn spawn_stage_of(c: usize) -> Option<&'static str> {
    let (key, stage) = trainer::spawn_stage()?;
    let (_, at) = class_values(c);
    (trainer::VEHICLE_CLASSES[c].vehicles.get(at)?.2 == key).then_some(match stage {
        trainer::SpawnStage::Asked => "trainer.spawn.asked",
        trainer::SpawnStage::Loading => "trainer.spawn.loading",
        trainer::SpawnStage::Placing => "trainer.spawn.placing",
    })
}

/// Spawns class `c`'s picked vehicle: the note.
pub(super) fn spawn_picked(c: usize) -> String {
    if !trainer::ready() {
        return t("trainer.not_ready");
    }
    let (names, at) = class_values(c);
    trainer::spawn_vehicle(trainer::VEHICLE_CLASSES[c].vehicles[at].2);
    darner_core::i18n::format("trainer.spawn.note", &[&names[at]])
}

/// Don't tempt me turned on (asked and answered yes): the trainer stops, the tab goes, and
/// `trainer.ini` keeps it until it is set back to off there.
pub(super) fn lock(settings: &Path) -> Option<String> {
    trainer::set_locked(true);
    set_page(None);
    save(settings).err()
}

/// The fold after the sections: the options that have a hotkey.
pub(super) const BOUND: usize = Section::ALL.len();

/// Whether option `i` has a hotkey (a pad combination or a key).
pub(super) fn has_hotkey(i: usize) -> bool {
    use crate::modules::gameinput::bindings::{self, Action};
    trainer::key(i) != 0 || !bindings::combos_of(Action::Trainer(i)).is_empty()
}

/// The options on page `k`: a section's, or [`BOUND`]'s.
pub(super) fn fold_items(k: usize) -> Vec<usize> {
    match Section::ALL.get(k) {
        Some(&section) => (0..ACTIONS.len()).filter(|&i| ACTIONS[i].section == section).collect(),
        None => (0..ACTIONS.len()).filter(|&i| has_hotkey(i)).collect(),
    }
}

/// A section's locale key ([`BOUND`]'s too).
pub(super) fn section_key(k: usize) -> &'static str {
    Section::ALL.get(k).map_or("trainer.section.bound", |s| s.locale_key())
}

/// A section card's name.
pub(super) fn fold_label(k: usize) -> String {
    t(section_key(k))
}

/// A section card's value: how many options it has, and how many are on.
pub(super) fn fold_value(k: usize) -> String {
    if is_spawn(k) {
        let n: usize = trainer::VEHICLE_CLASSES.iter().map(|c| c.vehicles.len()).sum();
        return darner_core::i18n::format("trainer.fold.vehicles", &[&n]);
    }
    let Some(&section) = Section::ALL.get(k) else {
        return darner_core::i18n::format("trainer.fold.bound_value", &[&fold_items(k).len()]);
    };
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

/// Reads `trainer.ini` (none: no key bound). Every switch starts off, whatever the file
/// kept from the last run: one left on (noclip, say) does not act before the player is in
/// the game and has chosen it again.
pub(super) fn load(settings: &Path) {
    let path = file(settings);
    if let Ok(text) = std::fs::read_to_string(&path) {
        let (on, keys) = at_start(&text);
        trainer::apply_config(on, &keys);
        trainer::set_locked(trainer::parse_locked(&text));
    }
}

/// The switches and keys a run starts with, from `trainer.ini`'s text: its keys, no switch on.
fn at_start(text: &str) -> (u128, Vec<u16>) {
    let (_, keys) = trainer::parse_config(text, mouse::parse_vk);
    (0, keys)
}

fn save(settings: &Path) -> Result<(), String> {
    let keys: Vec<u16> = (0..ACTIONS.len()).map(trainer::key).collect();
    let text = trainer::config_text(trainer::switches(), &keys, mouse::vk_name);
    super::save(&file(settings), &text).map_err(|e| darner_core::i18n::format("trainer.not_saved", &[&e.to_string()]))
}

/// The tab's sections: each one's locale key and its options' indices.
#[cfg(test)]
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
    if trainer::is_weather(i) {
        trainer::weather_names(i)
    } else if is_toggle(i) {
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
        notes.push(darner_core::i18n::format("trainer.last", &[&trainer::last_text(&last, trainer::weather())]));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A switch left on when the game closed (noclip) starts off at the next run; the keys
    /// bound to the options are kept.
    #[test]
    fn switches_left_on_start_off_and_keys_are_kept() {
        let noclip = trainer::action_index("noclip").expect("noclip");
        let mut keys = vec![0u16; ACTIONS.len()];
        keys[noclip] = u16::from(b'N');
        let text = trainer::config_text(1 << noclip, &keys, mouse::vk_name);
        assert_eq!(trainer::parse_config(&text, mouse::parse_vk).0, 1 << noclip, "the file keeps noclip on");
        let (on, kept) = at_start(&text);
        assert_eq!(on, 0, "noclip came back on at the start");
        assert_eq!(kept[noclip], u16::from(b'N'));
    }
}
