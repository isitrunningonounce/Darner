//! The rows of F1's Trainer tab, for the menu to show and call (from Darner's `settings/trainer.rs`; `settings` is where `settings.ini` is) (`crate::trainer` does the work): a card per section, and Don't tempt
//! me under them; Enter on a card opens the section's page, a row per option (a switch or
//! an action Enter runs, its hotkeys beside its value, Set hotkey: `super::look`), and back
//! returns to the cards. Spawn's page has a row per class of vehicle instead.
//! The switches and keys are kept in `trainer.ini` beside `settings.ini`, the
//! pad combinations in `settings.ini`'s `[controller]`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU32, Ordering};

use darner_input::mnk as mouse;

use crate::trainer::{self, ACTIONS, Section};

/// The section whose page is open (a `Section::ALL` index, or [`BOUND`]); none: the cards.
static PAGE: AtomicU32 = AtomicU32::new(u32::MAX);

/// The page open: none while the cards show.
pub(crate) fn page() -> Option<usize> {
    let k = PAGE.load(Ordering::Relaxed) as usize;
    if k == BOUND && fold_items(k).is_empty() {
        // Its last hotkey is gone: a page without rows would take the whole tab along.
        set_page(None);
        return None;
    }
    (k <= BOUND).then_some(k)
}

pub(crate) fn set_page(k: Option<usize>) {
    PAGE.store(k.filter(|&k| k <= BOUND).map_or(u32::MAX, |k| k as u32), Ordering::Relaxed);
}

/// Spawn's page: a row per class of vehicle.
pub(crate) fn is_spawn(k: usize) -> bool {
    Section::ALL.get(k) == Some(&Section::Spawn)
}

/// Weapons' page: a row per class of weapon, then its options.
pub(crate) fn is_weapons(k: usize) -> bool {
    Section::ALL.get(k) == Some(&Section::Weapons)
}

/// The one picked in each class: the vehicle classes (`crate::trainer::VEHICLE_CLASSES`),
/// then the weapon classes (`crate::trainer::WEAPON_CLASSES`).
static PICKED: [AtomicU16; 48] = [const { AtomicU16::new(0) }; 48];

pub(crate) fn vehicle_classes() -> usize {
    trainer::VEHICLE_CLASSES.len().min(PICKED.len())
}

/// The weapon classes' rows: they follow the vehicle classes in [`PICKED`].
pub(crate) fn weapon_classes() -> std::ops::Range<usize> {
    let start = vehicle_classes();
    start..(start + trainer::WEAPON_CLASSES.len()).min(PICKED.len())
}

/// The loadouts' row (`crate::trainer::LOADOUTS`): it follows the weapon classes.
pub(crate) fn loadout_row() -> usize {
    weapon_classes().end
}

/// Whether class `c` gives weapons (a weapon class or the loadouts) rather than spawning.
pub(crate) fn gives_weapons(c: usize) -> bool {
    weapon_class(c).is_some() || c == loadout_row()
}

/// Class `c`'s weapon class, when it is one.
pub(crate) fn weapon_class(c: usize) -> Option<&'static trainer::WeaponClass> {
    c.checked_sub(vehicle_classes()).and_then(|w| trainer::WEAPON_CLASSES.get(w))
}

pub(crate) fn class_label(c: usize) -> String {
    if c == loadout_row() {
        return t("trainer.loadouts");
    }
    match weapon_class(c) {
        Some(w) => t(&format!("trainer.weapons.{}", w.key)),
        None => t(&format!("trainer.vehicles.{}", trainer::VEHICLE_CLASSES[c].key)),
    }
}

/// A class's row's about and how-to: a weapon's or a vehicle's.
pub(crate) fn class_about(c: usize) -> (&'static str, &'static str) {
    if c == loadout_row() {
        ("trainer.loadouts.about", "trainer.loadouts.how")
    } else if weapon_class(c).is_some() {
        ("trainer.weapons.about", "trainer.weapons.how")
    } else { ("trainer.vehicles.about", "trainer.vehicles.how") }
}

/// A class's names and the one picked.
pub(crate) fn class_values(c: usize) -> (Vec<String>, usize) {
    let names: Vec<String> = match weapon_class(c) {
        None if c == loadout_row() => trainer::LOADOUTS.iter().map(|l| t(&format!("trainer.loadouts.{}", l.key))).collect(),
        Some(w) => w.weapons.iter().map(|v| v.0.to_owned()).collect(),
        None => trainer::VEHICLE_CLASSES[c].vehicles.iter().map(|v| v.0.to_owned()).collect(),
    };
    let at = (PICKED[c].load(Ordering::Relaxed) as usize).min(names.len().saturating_sub(1));
    (names, at)
}

pub(crate) fn pick_vehicle(c: usize, at: usize) {
    PICKED[c].store(at as u16, Ordering::Relaxed);
}

/// The stage's locale key while class `c`'s picked vehicle is being spawned.
pub(crate) fn spawn_stage_of(c: usize) -> Option<&'static str> {
    if gives_weapons(c) {
        return None;
    }
    let (key, stage) = trainer::spawn_stage()?;
    let (_, at) = class_values(c);
    (trainer::VEHICLE_CLASSES[c].vehicles.get(at)?.2 == key).then_some(match stage {
        trainer::SpawnStage::Asked => "trainer.spawn.asked",
        trainer::SpawnStage::Loading => "trainer.spawn.loading",
        trainer::SpawnStage::Placing => "trainer.spawn.placing",
    })
}

/// Spawns class `c`'s picked vehicle: the note.
pub(crate) fn spawn_picked(c: usize) -> String {
    if !trainer::ready() {
        return t("trainer.not_ready");
    }
    let (names, at) = class_values(c);
    if c == loadout_row() {
        trainer::give_loadout(at);
        return darner_core::i18n::format("trainer.loadouts.note", &[&names[at]]);
    }
    if let Some(w) = weapon_class(c) {
        trainer::give_weapon(w.weapons[at].1);
        return darner_core::i18n::format("trainer.weapons.note", &[&names[at]]);
    }
    trainer::spawn_vehicle(trainer::VEHICLE_CLASSES[c].vehicles[at].2);
    darner_core::i18n::format("trainer.spawn.note", &[&names[at]])
}

/// Don't tempt me turned on (asked and answered yes): the trainer stops, the tab goes, and
/// `trainer.ini` keeps it until it is set back to off there.
pub(crate) fn lock(settings: &Path) -> Option<String> {
    trainer::set_locked(true);
    set_page(None);
    save(settings).err()
}

/// The fold after the sections: the options that have a hotkey.
pub(crate) const BOUND: usize = Section::ALL.len();

/// Whether option `i` has a hotkey (a pad combination or a key).
pub(crate) fn has_hotkey(i: usize) -> bool {
    trainer::key(i) != 0 || PAD_HOTKEY.get().is_some_and(|has| has(i))
}

/// Whether an option has a pad combination, answered by whoever keeps those (they run it with `crate::trainer::fire`).
static PAD_HOTKEY: std::sync::OnceLock<fn(usize) -> bool> = std::sync::OnceLock::new();

pub(crate) fn pad_hotkeys(has: fn(usize) -> bool) {
    let _ = PAD_HOTKEY.set(has);
}

/// The options on page `k`: a section's, or [`BOUND`]'s.
pub(crate) fn fold_items(k: usize) -> Vec<usize> {
    match Section::ALL.get(k) {
        Some(&section) => (0..ACTIONS.len()).filter(|&i| ACTIONS[i].section == section && !trainer::in_group(i)).collect(),
        None => (0..ACTIONS.len()).filter(|&i| has_hotkey(i)).collect(),
    }
}

/// A section's locale key ([`BOUND`]'s too).
pub(crate) fn section_key(k: usize) -> &'static str {
    Section::ALL.get(k).map_or("trainer.section.bound", |s| s.locale_key())
}

/// A section card's name.
pub(crate) fn fold_label(k: usize) -> String {
    t(section_key(k))
}

/// A section card's value: how many options it has, and how many are on.
pub(crate) fn fold_value(k: usize) -> String {
    if is_spawn(k) {
        let n: usize = trainer::VEHICLE_CLASSES.iter().map(|c| c.vehicles.len()).sum();
        return darner_core::i18n::format("trainer.fold.vehicles", &[&n]);
    }
    let Some(&section) = Section::ALL.get(k) else {
        return darner_core::i18n::format("trainer.fold.bound_value", &[&fold_items(k).len()]);
    };
    let all: Vec<usize> = (0..ACTIONS.len()).filter(|&i| ACTIONS[i].section == section && !trainer::in_group(i)).collect();
    let on = all.iter().filter(|&&i| trainer::is_on(i) || trainer::group_is_on(i)).count();
    if is_weapons(k) {
        let n: usize = trainer::WEAPON_CLASSES.iter().map(|c| c.weapons.len()).sum();
        return darner_core::i18n::format("trainer.fold.weapons", &[&n, &all.len()]);
    }
    darner_core::i18n::format("trainer.fold.value", &[&all.len(), &on])
}

/// A key combination as shown and kept: `Ctrl+H`.
pub(crate) fn key_name(k: u16) -> String {
    trainer::combo_name(k, mouse::vk_name)
}

fn file(settings: &Path) -> PathBuf {
    settings.with_file_name("trainer.ini")
}

fn t(key: &str) -> String {
    darner_core::i18n::text(key).to_owned()
}

/// Reads `trainer.ini` (none: no key bound). The switches in [`KEPT_AT_START`] come back on
/// as the file kept them (a player's request: vehicle invincibility and the like stay on at
/// every launch); every other switch starts off, whatever the file kept: one left on
/// (noclip, say) does not act before the player is in the game and has chosen it again.
pub(crate) fn load(settings: &Path) {
    let path = file(settings);
    if let Ok(text) = darner_core::text::read(&path) {
        let (on, keys) = at_start(&text);
        trainer::apply_config(on, &keys);
        trainer::set_locked(trainer::parse_locked(&text));
    }
}

/// The switches that come back on at the start when `trainer.ini` kept them on: ones that
/// only protect or help the player while on (health, vehicle care, police, ammo) or are a
/// lasting preference (cutscene skipping, the clock). Left out, so starting off: what moves
/// the player or camera (noclip, fly, free camera, frozen vehicle), what hides things
/// (invisibility, the HUD, people and traffic, see-through and night vision) and the one-scene
/// holds (suspect stars, hide me).
pub(crate) const KEPT_AT_START: &[&str] = &[
    "invincible",
    "infinite_stamina",
    "no_ragdoll",
    "no_fall_damage",
    "infinite_focus",
    "fast_regen",
    "bulletproof",
    "fireproof",
    "explosion_proof",
    "stagger_proof",
    "never_drown",
    "super_strength",
    "infinite_ammo",
    "one_hit_kill",
    "more_damage",
    "fire_ammo",
    "explosive_ammo",
    "no_weapon_wear",
    "auto_flip",
    "invincible_vehicle",
    "auto_repair",
    "no_dents",
    "tyres_never_burst",
    "always_clean",
    "infinite_fuel",
    "unlimited_nitrous",
    "neon",
    "seatbelt",
    "never_wanted",
    "police_ignore",
    "everyone_ignores",
    "no_random_police",
    "sync_clock",
    "auto_waypoint",
    "skip_cutscenes",
    "auto_skip_fail",
];

/// The bits of [`KEPT_AT_START`].
fn kept_mask() -> u128 {
    KEPT_AT_START.iter().filter_map(|k| trainer::action_index(k)).fold(0, |m, i| m | 1 << i)
}

/// The switches and keys a run starts with, from `trainer.ini`'s text: its keys, and of the
/// switches it kept on only those in [`KEPT_AT_START`].
fn at_start(text: &str) -> (u128, Vec<u16>) {
    let (on, keys) = trainer::parse_config(text, mouse::key_of);
    (on & kept_mask(), keys)
}

/// The whole new file in the place of the old one, or the old one as it was.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let new = path.with_extension("ini.new");
    std::fs::write(&new, text)?;
    std::fs::rename(&new, path)
}

fn save(settings: &Path) -> Result<(), String> {
    let keys: Vec<u16> = (0..ACTIONS.len()).map(trainer::key).collect();
    let text = trainer::config_text(trainer::switches(), &keys, mouse::vk_name);
    replace(&file(settings), &text).map_err(|e| darner_core::i18n::format("trainer.not_saved", &[&e.to_string()]))
}

/// The tab's sections: each one's locale key and its options' indices.
#[cfg(test)]
pub(crate) fn sections() -> Vec<(&'static str, Vec<usize>)> {
    Section::ALL
        .iter()
        .map(|&s| (s.locale_key(), (0..ACTIONS.len()).filter(|&i| ACTIONS[i].section == s && !trainer::in_group(i)).collect()))
        .collect()
}

pub(crate) fn label(i: usize) -> String {
    t(&format!("trainer.{}.label", ACTIONS[i].key))
}

pub(crate) fn about(i: usize) -> String {
    t(&format!("trainer.{}.about", ACTIONS[i].key))
}

pub(crate) fn is_toggle(i: usize) -> bool {
    ACTIONS[i].toggle
}

/// A row's values and the one it has: a switch's off and on, an action's run.
pub(crate) fn values(i: usize) -> (Vec<String>, usize) {
    if trainer::is_list(i) {
        trainer::list_names(i)
    } else if is_toggle(i) {
        (vec![t("menu.choice.off"), t("menu.choice.on")], usize::from(trainer::is_on(i)))
    } else {
        (vec![t("trainer.run")], 0)
    }
}

/// A switch set (and saved): the note to show, if any.
pub(crate) fn set(settings: &Path, i: usize, on: bool) -> Option<String> {
    if !is_toggle(i) || trainer::is_on(i) == on {
        return None;
    }
    trainer::set_on(i, on);
    save(settings).err().or_else(|| (!trainer::ready()).then(|| t("trainer.not_ready")))
}

/// Whether row `i` is "All switches off".
pub(crate) fn is_all_off(i: usize) -> bool {
    ACTIONS[i].key == "all_off"
}

/// Every switch off at once and saved, the hotkeys kept: the note. Each switch's frame
/// puts back what it changed, as when it is turned off on its own row.
pub(crate) fn all_off(settings: &Path) -> String {
    trainer::set_switches(0);
    match save(settings) {
        Ok(()) => t("trainer.done.all_off"),
        Err(e) => e,
    }
}

/// An action asked for (it runs at the next script update): the note.
pub(crate) fn run(i: usize) -> String {
    if !trainer::ready() {
        return t("trainer.not_ready");
    }
    trainer::fire(i);
    // (A switch or a row that keeps its pick says what it is now; what else was asked for is still to be done.)
    if is_toggle(i) || trainer::is_held_group(i) {
        let (names, at) = values(i);
        return format!("{}: {}", label(i), names[at]);
    }
    darner_core::i18n::format("trainer.asked", &[&label(i)])
}

/// A list row stepped with left or right (back when `back`): the note. A row of switches is saved.
pub(crate) fn step(settings: &Path, i: usize, back: bool) -> String {
    trainer::step_list(i, back);
    if trainer::is_held_group(i) && let Err(e) = save(settings) {
        return e;
    }
    label(i)
}

/// The notes under a row: the result of the last action and whether the trainer runs.
pub(crate) fn notes() -> Vec<String> {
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
pub(crate) fn bind_key(settings: &Path, i: usize, k: u16) -> Result<(), String> {
    if i < ACTIONS.len() {
        trainer::set_key(i, k);
    }
    save(settings)
}

/// The same for more than one at once, which may have had each other's. As it was before if it cannot be saved.
pub(crate) fn bind_keys(settings: &Path, keys: &[(usize, u16)]) -> Result<(), String> {
    let put = |keys: &[(usize, u16)]| {
        keys.iter().for_each(|&(i, _)| trainer::set_key(i, 0));
        keys.iter().for_each(|&(i, k)| trainer::set_key(i, k));
    };
    let before: Vec<(usize, u16)> = (0..ACTIONS.len()).map(|i| (i, trainer::key(i))).collect();
    put(keys);
    save(settings).inspect_err(|_| put(&before))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (The hotkeys are for the whole process: one test at a time sets them, or counts on them.)
    static HOTKEYS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Two options have each other's keys at once, in the file too; and where nothing can be saved, their own still.
    #[test]
    fn hotkeys_trade_places_and_come_back_if_that_cannot_be_saved() {
        let _alone = HOTKEYS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("darner-trainer-trade-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.ini");
        let [heal, noclip] = ["heal", "noclip"].map(|key| trainer::action_index(key).unwrap());
        let (one, two) = (u16::from(b'1'), trainer::CTRL | u16::from(b'2'));
        bind_keys(&settings, &[(heal, one), (noclip, two)]).unwrap();
        bind_keys(&settings, &[(heal, two), (noclip, one)]).unwrap();
        let (_, saved) = trainer::parse_config(&std::fs::read_to_string(file(&settings)).unwrap(), mouse::key_of);
        let now = [heal, noclip].map(trainer::key);
        let failed = bind_keys(&dir.join("nowhere").join("settings.ini"), &[(heal, one), (noclip, two)]);
        let after = [heal, noclip].map(trainer::key);
        bind_keys(&settings, &[(heal, 0), (noclip, 0)]).unwrap();
        assert_eq!((now, [heal, noclip].map(|i| saved[i])), ([two, one], [two, one]));
        assert!(failed.is_err());
        assert_eq!(after, [two, one], "nothing was saved");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (Set by hand, not fired: whether the trainer is ready is for the whole process.)
    #[test]
    fn a_switch_says_what_it_is() {
        let i = trainer::action_index("invincible").expect("invincible");
        assert!(is_toggle(i));
        assert_eq!(values(i).0, [t("menu.choice.off"), t("menu.choice.on")]);
        for g in (0..ACTIONS.len()).filter(|&g| trainer::is_held_group(g)) {
            let (names, at) = values(g);
            assert!(at < names.len(), "{}", ACTIONS[g].key);
        }
    }

    /// A switch left on when the game closed (noclip) starts off at the next run; the keys
    /// bound to the options are kept.
    #[test]
    fn switches_left_on_start_off_and_keys_are_kept() {
        let noclip = trainer::action_index("noclip").expect("noclip");
        let mut keys = vec![0u16; ACTIONS.len()];
        keys[noclip] = u16::from(b'N');
        let text = trainer::config_text(1 << noclip, &keys, mouse::vk_name);
        assert_eq!(trainer::parse_config(&text, mouse::key_of).0, 1 << noclip, "the file keeps noclip on");
        let (on, kept) = at_start(&text);
        assert_eq!(on, 0, "noclip came back on at the start");
        assert_eq!(kept[noclip], u16::from(b'N'));
    }

    /// Vehicle invincibility left on comes back on at the next run; noclip beside it does not.
    #[test]
    fn kept_switches_come_back_on() {
        let car = trainer::action_index("invincible_vehicle").expect("invincible_vehicle");
        let noclip = trainer::action_index("noclip").expect("noclip");
        let text = trainer::config_text(1 << car | 1 << noclip, &vec![0u16; ACTIONS.len()], mouse::vk_name);
        assert_eq!(at_start(&text).0, 1 << car);
    }

    /// "All switches off" turns every switch off and saves that, keys kept as they were.
    #[test]
    fn all_off_saves_every_switch_off_and_keeps_keys() {
        let _alone = HOTKEYS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("darner-trainer-all-off-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.ini");
        let row = trainer::action_index("all_off").expect("all_off");
        assert!(is_all_off(row) && !ACTIONS[row].toggle);
        let car = trainer::action_index("invincible_vehicle").expect("invincible_vehicle");
        trainer::set_switches(1 << car);
        let keys: Vec<u16> = (0..ACTIONS.len()).map(trainer::key).collect();
        assert_eq!(all_off(&settings), t("trainer.done.all_off"));
        let text = std::fs::read_to_string(file(&settings)).unwrap();
        let (on, saved_keys) = trainer::parse_config(&text, mouse::key_of);
        assert_eq!(on, 0, "every switch saved off");
        assert_eq!(saved_keys, keys, "hotkeys kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every name in the kept list is a switch of the trainer (a renamed one would drop out quietly).
    #[test]
    fn kept_names_are_switches() {
        for k in KEPT_AT_START {
            let i = trainer::action_index(k).unwrap_or_else(|| panic!("{k} is no trainer option"));
            assert!(ACTIONS[i].toggle, "{k} is an action, not a switch");
        }
        for k in ["noclip", "fly", "free_camera", "freeze_vehicle", "invisible", "hide_hud"] {
            assert!(!KEPT_AT_START.contains(&k), "{k} must start off");
        }
    }

    /// Without a hotkey the page of those that have one is none: the tab shows its cards, and stays.
    #[test]
    fn no_hotkeys_no_page_of_them() {
        let _alone = HOTKEYS.lock().unwrap_or_else(|e| e.into_inner());
        assert!(fold_items(BOUND).is_empty(), "a test bound one");
        set_page(Some(BOUND));
        assert_eq!(page(), None);
        let noclip = trainer::action_index("noclip").expect("noclip");
        trainer::set_key(noclip, u16::from(b'N'));
        assert_eq!(page(), None, "it does not open by itself later");
        set_page(Some(BOUND));
        assert_eq!(page(), Some(BOUND));
        trainer::set_key(noclip, 0);
        assert_eq!(page(), None, "its last hotkey went while it was open");
    }
}
