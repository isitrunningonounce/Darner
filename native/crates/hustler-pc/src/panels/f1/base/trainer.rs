//! The trainer (F1 > Trainer): switches and one-shot actions on the player,
//! their vehicle, the police, the world and teleports, build 1.0.2.1 only.
//!
//! Everything it does is a call of the title's own script functions, made
//! after the script update on the title's script thread (`crate::scripthook`).
//! Each function is called by its RVA in 1.0.2.1 once the hash its
//! argument-count guard names matched ([`install`]); a function that does
//! not match is never called, and the actions that need it do nothing.
//!
//! - A switch ([`Def::toggle`]) is put on when it is turned on and again
//!   every two seconds while it is on (or every update, for the ones the
//!   title resets each frame), and put back when it is turned off.
//! - An action runs once, at the next script update after it was asked for
//!   (F1, a key, or a pad binding: [`fire`]).
//!
//! The switches' states and the keys bound to the actions are kept in
//! `trainer.ini` beside `settings.ini` (`crate::panels::f1`'s trainer rows):
//! [`config_text`] and [`parse_config`]. The safe switches (`crate::panels::f1`' `KEPT_AT_START`) come back on at each run as the file kept them; every other switch starts off.
//!
//! Ported (credited in NOTICE.md, GPL-3.0-or-later): the options, the script
//! functions each one calls and their arguments, the flags and values used.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::time::Instant;



pub(crate) use super::vehicles::CLASSES as VEHICLE_CLASSES;
pub(crate) use super::weapons::{CLASSES as WEAPON_CLASSES, LOADOUTS, WeaponClass};

/// Where a row is in F1's Trainer tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Player,
    Weapons,
    Vehicle,
    Police,
    World,
    Teleport,
    Spawn,
    Money,
    Character,
    Camera,
    Story,
}

impl Section {
    pub const ALL: [Section; 11] = [
        Section::Player,
        Section::Weapons,
        Section::Vehicle,
        Section::Police,
        Section::World,
        Section::Teleport,
        Section::Spawn,
        Section::Money,
        Section::Character,
        Section::Camera,
        Section::Story,
    ];

    /// The section's locale key.
    pub fn locale_key(self) -> &'static str {
        match self {
            Section::Player => "trainer.section.player",
            Section::Police => "trainer.section.police",
            Section::Vehicle => "trainer.section.vehicle",
            Section::World => "trainer.section.world",
            Section::Teleport => "trainer.section.teleport",
            Section::Weapons => "trainer.section.weapons",
            Section::Spawn => "trainer.section.spawn",
            Section::Money => "trainer.section.money",
            Section::Character => "trainer.section.character",
            Section::Camera => "trainer.section.camera",
            Section::Story => "trainer.section.story",
        }
    }
}

/// One option: its key (in `trainer.ini`, the locale keys
/// `trainer.<key>.label` / `.about`, and pad bindings' `trainer:<key>`), its
/// section and whether it is a switch (else a one-shot action).
#[derive(Clone, Copy, Debug)]
pub struct Def {
    pub key: &'static str,
    pub section: Section,
    pub toggle: bool,
}

const fn t(key: &'static str, section: Section) -> Def {
    Def { key, section, toggle: true }
}

const fn a(key: &'static str, section: Section) -> Def {
    Def { key, section, toggle: false }
}

use Section::{
    Camera as K, Character as H, Money as D, Player as P, Police as C, Story as S, Teleport as T, Vehicle as V, Weapons as G,
    World as W,
};

/// Every option, in F1's order.
pub const ACTIONS: &[Def] = &[
    t("invincible", P),
    a("heal", P),
    t("infinite_stamina", P),
    a("ragdoll", P),
    t("no_ragdoll", P),
    t("no_fall_damage", P),
    t("infinite_focus", P),
    t("fast_regen", P),
    a("proofs", P),
    t("bulletproof", P),
    t("fireproof", P),
    t("explosion_proof", P),
    t("stagger_proof", P),
    t("never_drown", P),
    t("super_strength", P),
    a("visibility", P),
    t("see_through", P),
    t("invisible", P),
    t("noclip", P),
    t("fly", P),
    a("all_off", P),
    t("infinite_ammo", G),
    a("damage", G),
    t("one_hit_kill", G),
    t("more_damage", G),
    t("fire_ammo", G),
    t("explosive_ammo", G),
    t("no_weapon_wear", G),
    a("clean_weapon", G),
    a("fix_vehicle", V),
    a("flip", V),
    t("auto_flip", V),
    a("boost", V),
    a("stop_vehicle", V),
    t("freeze_vehicle", V),
    a("refuel", V),
    a("make_filthy", V),
    t("invincible_vehicle", V),
    t("auto_repair", V),
    t("no_dents", V),
    t("tyres_never_burst", V),
    t("always_clean", V),
    t("infinite_fuel", V),
    t("unlimited_nitrous", V),
    a("engine", V),
    a("lights", V),
    a("doors", V),
    a("hazards", V),
    a("sirens", V),
    a("lock_vehicle", V),
    t("neon", V),
    t("invisible_vehicle", V),
    t("seatbelt", V),
    a("radio_next", V),
    a("remove_tracker", V),
    a("clear_wanted", C),
    a("wanted", C),
    a("wanted_up", C),
    a("max_wanted", C),
    t("never_wanted", C),
    t("police_ignore", C),
    t("everyone_ignores", C),
    t("no_random_police", C),
    a("suspect", C),
    a("suspect_up", C),
    a("suspect_down", C),
    t("lock_suspect_stars", C),
    a("time_of_day", W),
    t("sync_clock", W),
    a("weather", W),
    a("weather_rain", W),
    a("wind", W),
    a("weather_cycle", W),
    a("waves", W),
    a("sea_level", W),
    a("area_clear", W),
    t("no_people", W),
    t("no_traffic", W),
    t("keep_area_clear", W),
    a("reveal_map", W),
    a("nuke_waypoint", W),
    a("waypoint", T),
    t("auto_waypoint", T),
    a("objective", T),
    a("nearest_road", T),
    a("nearest_vehicle", T),
    a("forward_5", T),
    a("go_back", T),
    a("save_position", T),
    a("load_position", T),
    a("add_cash", D),
    a("add_cash_10k", D),
    a("add_cash_100k", D),
    a("add_cash_1m", D),
    a("switch_character", H),
    a("jason_profile", H),
    a("lucia_profile", H),
    a("wetness", H),
    a("wet_all", H),
    a("wet_skin", H),
    a("wet_hair", H),
    a("wet_clothes", H),
    a("dry_off", H),
    t("hide_me", H),
    a("fly_camera", K),
    t("free_camera", K),
    t("hide_hud", K),
    t("night_vision", K),
    a("screen_look_next", K),
    t("skip_cutscenes", S),
    t("auto_skip_fail", S),
];

const _: () = assert!(ACTIONS.len() <= 128, "the switches are bits of a u128");

/// A row that puts several options on one, picked with left and right (Menyoo's way): the
/// options under it keep their names, so `trainer.ini`'s switches and keys bound to them
/// still work, but F1 lists only the row.
pub struct Group {
    /// The row's option.
    pub key: &'static str,
    /// Held: each pick is a set of switches, on while picked (the first, none, is off).
    /// Otherwise each pick is an action Enter runs.
    pub held: bool,
    pub picks: &'static [&'static [&'static str]],
}

pub const GROUPS: &[Group] = &[
    Group { key: "ragdoll", held: true, picks: &[&[], &["no_ragdoll", "stagger_proof"]] },
    Group { key: "proofs", held: true, picks: &[&[], &["bulletproof"], &["fireproof"], &["explosion_proof"], &["bulletproof", "fireproof", "explosion_proof"]] },
    Group { key: "visibility", held: true, picks: &[&[], &["see_through"], &["invisible"]] },
    Group { key: "damage", held: true, picks: &[&[], &["more_damage"], &["one_hit_kill"]] },
    Group { key: "area_clear", held: true, picks: &[&[], &["no_people"], &["no_traffic"], &["keep_area_clear"]] },
    Group { key: "fly_camera", held: true, picks: &[&[], &["free_camera"], &["fly"]] },
    Group { key: "add_cash", held: false, picks: &[&["add_cash_10k"], &["add_cash_100k"], &["add_cash_1m"]] },
    Group { key: "wetness", held: false, picks: &[&["wet_all"], &["wet_skin"], &["wet_hair"], &["wet_clothes"], &["dry_off"]] },
    Group { key: "wanted", held: false, picks: &[&["wanted_up"], &["max_wanted"]] },
    Group { key: "suspect", held: false, picks: &[&["suspect_up"], &["suspect_down"]] },
];

/// The pick of each row of [`GROUPS`] that runs an action (a held row's pick is its switches).
static GROUP_PICK: [AtomicUsize; 16] = [const { AtomicUsize::new(0) }; 16];

/// Option `i`'s row of [`GROUPS`], if it is one.
pub fn group_of(i: usize) -> Option<usize> {
    let key = ACTIONS.get(i)?.key;
    GROUPS.iter().position(|g| g.key == key)
}

/// Whether option `i` is under a row of [`GROUPS`] (F1 lists the row, not it).
pub fn in_group(i: usize) -> bool {
    let Some(key) = ACTIONS.get(i).map(|d| d.key) else { return false };
    GROUPS.iter().any(|g| g.picks.iter().any(|p| p.contains(&key)))
}

/// Switch bits of `keys`.
fn bits_of(keys: &[&str]) -> u128 {
    keys.iter().fold(0, |m, k| m | 1 << idx(k))
}

/// Row `g`'s pick: a held row's from the switches on (`on`), the first set they match
/// exactly, else the last (all) when any is on.
fn group_pick(g: usize, on: u128) -> usize {
    let row = &GROUPS[g];
    if !row.held {
        return GROUP_PICK[g].load(Ordering::Relaxed) % row.picks.len();
    }
    let mine = on & row.picks.iter().fold(0, |m, p| m | bits_of(p));
    row.picks.iter().position(|p| bits_of(p) == mine).unwrap_or(if mine == 0 { 0 } else { row.picks.len() - 1 })
}

/// Row `g` set to pick `to`: a held row's switches turned to that set's.
fn set_group(g: usize, to: usize) {
    let row = &GROUPS[g];
    let to = to % row.picks.len();
    if row.held {
        ON.with(|b| *b = group_bits(g, to, *b));
    } else {
        GROUP_PICK[g].store(to, Ordering::Relaxed);
    }
}

/// Switches `on` with held row `g`'s set to pick `to`'s (the others' left as they are).
fn group_bits(g: usize, to: usize, on: u128) -> u128 {
    let row = &GROUPS[g];
    let all = row.picks.iter().fold(0, |m, p| m | bits_of(p));
    (on & !all) | bits_of(row.picks[to % row.picks.len()])
}

/// Row `g`'s picks' names.
fn group_names(g: usize) -> Vec<String> {
    let row = &GROUPS[g];
    (0..row.picks.len())
        .map(|k| {
            if row.held && k == 0 {
                crate::panels::f1::base::core::i18n::text("menu.choice.off").to_owned()
            } else {
                crate::panels::f1::base::core::i18n::text(&format!("trainer.{}.pick{k}", row.key)).to_owned()
            }
        })
        .collect()
}

/// An option's index by its key.
pub fn action_index(key: &str) -> Option<usize> {
    let key = key.trim();
    ACTIONS.iter().position(|d| d.key.eq_ignore_ascii_case(key))
}

fn idx(key: &str) -> usize {
    action_index(key).expect("a trainer option")
}

/// The weathers the weather actions step through, by the title's type hash: the title's own
/// first (0). Picked from the title's 168 types by what each does in game (1.0.2.1): the
/// rain rows are the types that make rain at full strength, several have no known name.
/// They are set without the title's aliases ([`without_weather_aliases`]), which turn
/// "rain", "drizzle" and "thunder" into dry backgrounds.
pub const WEATHERS: [u32; 13] = [
    0,
    0x614a_1f91, // sunny
    0x7447_68b7, // am_clouds
    0xcd48_9a71, // am_overcast_light
    0xbb89_8d2d, // overcast
    0x600e_b461, // am_misty
    0xd61b_de01, // fog
    0x1fe6_d881, // am_haze
    0x1a53_7e25, // am_drizzle
    0x2392_c7ac, // type 148: wind and rain
    0x4827_7893, // type 118: rain with thunder and lightning
    0x0365_3f47, // am_hurricane
    0xb17f_6111, // sandstorm
];
/// How many of [`WEATHERS`] are stepped through.
const WEATHER_STEPS: usize = WEATHERS.len();
/// What the weather rows and the note after a step call each of the [`WEATHERS`].
const WEATHER_NAMES: [&str; WEATHER_STEPS] = [
    "the game's own", "Sunny", "Clouds", "Light overcast", "Overcast", "Misty", "Fog", "Haze", "Rain", "Heavy rain", "Thunderstorm", "Hurricane", "Sandstorm",
];
/// The Weather row's list (indices into [`WEATHERS`]): the title's own, then fair weather to
/// storms.
const WEATHER_GROUPS: [&[usize]; 1] = [&[0, 1, 2, 3, 4, 7, 5, 6, 8, 9, 10, 11, 12]];
/// How much rain each of [`WEATHERS`] makes fall at once ([`rain_override`]; 0: none of the
/// trainer's, the weather's own). The title's rain otherwise builds up over minutes, and some
/// of its rainy types never start it.
const WEATHER_RAIN: [f32; WEATHER_STEPS] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 0.0];
/// A weather picked on a weather row, for the script thread to set (`usize::MAX`: none).
static WEATHER_PICK: AtomicUsize = AtomicUsize::new(usize::MAX);

// --- State shared with the input and menu threads ---

/// The script functions matched and the update hooked.
static READY: AtomicBool = AtomicBool::new(false);
/// A bit per [`ACTIONS`] index, shared between threads.
struct Bits(Mutex<u128>);

impl Bits {
    const fn new() -> Bits {
        Bits(Mutex::new(0))
    }
    fn with<R>(&self, f: impl FnOnce(&mut u128) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
    fn load(&self) -> u128 {
        self.with(|b| *b)
    }
    fn store(&self, v: u128) {
        self.with(|b| *b = v);
    }
    /// Sets the bits to `v`, giving what they were.
    fn swap(&self, v: u128) -> u128 {
        self.with(|b| std::mem::replace(b, v))
    }
}

/// The switches wanted on, bit per [`ACTIONS`] index.
static ON: Bits = Bits::new();
/// The actions asked for and not run yet, bit per index.
static ASKED: Bits = Bits::new();
/// The key bound to each option (a Windows virtual key; 0: none).
static KEYS: [AtomicU16; 128] = [const { AtomicU16::new(0) }; 128];
/// The weather picked by the weather actions (an index into [`WEATHERS`]).
static WEATHER: AtomicUsize = AtomicUsize::new(0);
/// What the last action did, for F1.
static LAST: Mutex<String> = Mutex::new(String::new());
/// Don't tempt me: the trainer does nothing and F1 has no Trainer tab (`trainer.ini`'s
/// `dont_tempt_me`, set back to `off` there only).
static LOCKED: AtomicBool = AtomicBool::new(false);
/// A vehicle asked for (its model key; 0: none), made at the next script update.
static SPAWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The weapon asked for (`WEAPON_CLASSES`' id), 0 when none is.
static GIVE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The loadout being given (`LOADOUTS`' index), its next weapon, and whether any was taken;
/// one weapon a script update, as the title commits each add a tick or two later.
static LOADOUT: Mutex<Option<(usize, usize, bool)>> = Mutex::new(None);
/// The vehicle being spawned (its model key) and how far it got ([`SpawnStage`]).
static SPAWN_KEY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static SPAWN_STAGE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// How far the vehicle asked for got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnStage {
    /// Waiting for the next script update.
    Asked = 1,
    /// Its model loading.
    Loading = 2,
    /// Made, being put on the ground and given to the player.
    Placing = 3,
}

/// The vehicle being spawned (its model key) and how far it got; none when none is.
pub fn spawn_stage() -> Option<(u64, SpawnStage)> {
    let stage = match SPAWN_STAGE.load(Ordering::Relaxed) {
        1 => SpawnStage::Asked,
        2 => SpawnStage::Loading,
        3 => SpawnStage::Placing,
        _ => return None,
    };
    Some((SPAWN_KEY.load(Ordering::Relaxed), stage))
}

pub(crate) fn set_spawn_stage(stage: Option<SpawnStage>) {
    SPAWN_STAGE.store(stage.map_or(0, |s| s as u8), Ordering::Relaxed);
}

/// Whether Don't tempt me is on.
pub fn locked() -> bool {
    LOCKED.load(Ordering::Relaxed)
}

/// Turns Don't tempt me on or off (on: every switch off as well).
pub fn set_locked(on: bool) {
    LOCKED.store(on, Ordering::Relaxed);
    if on {
        set_switches(0);
        ASKED.store(0);
        SPAWN.store(0, Ordering::Relaxed);
    }
}

/// Asks for a vehicle of model `key` (`VEHICLE_CLASSES`) in front of the player.
pub fn spawn_vehicle(key: u64) {
    if !locked() {
        SPAWN_KEY.store(key, Ordering::Relaxed);
        set_spawn_stage(Some(SpawnStage::Asked));
        SPAWN.store(key, Ordering::Relaxed);
    }
}

/// Asks for weapon `id` (`WEAPON_CLASSES`) to be given to the player.
pub fn give_weapon(id: u32) {
    if !locked() {
        GIVE.store(id, Ordering::Relaxed);
    }
}

/// Asks for loadout `set` (`LOADOUTS`) to be given to the player, weapon by weapon.
pub fn give_loadout(set: usize) {
    if !locked() && set < LOADOUTS.len() {
        *LOADOUT.lock().unwrap_or_else(|e| e.into_inner()) = Some((set, 0, false));
    }
}

/// Keys held at the last poll.
static KEYS_DOWN: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Whether the trainer can act (build 1.0.2.1, the script update hooked).
pub fn ready() -> bool {
    READY.load(Ordering::Acquire)
}


/// Whether switch `i` is on.
pub fn is_on(i: usize) -> bool {
    ON.load() >> i & 1 == 1
}

/// Turns switch `i` on or off.
pub fn set_on(i: usize, on: bool) {
    if ACTIONS.get(i).is_some_and(|d| d.toggle) {
        ON.with(|b| if on { *b |= 1 << i } else { *b &= !(1 << i) });
    }
}

/// The switches on, as bits.
pub fn switches() -> u128 {
    ON.load()
}

/// Sets every switch from bits (only the switches' bits are kept).
pub fn set_switches(bits: u128) {
    ON.store(bits & toggle_mask());
}

fn toggle_mask() -> u128 {
    ACTIONS.iter().enumerate().filter(|(_, d)| d.toggle).fold(0, |m, (i, _)| m | 1 << i)
}

/// Runs option `i`: a switch is flipped, an action asked for (it runs at the
/// next script update). Safe from any thread; does nothing for an unknown `i`.
pub fn fire(i: usize) {
    let Some(d) = ACTIONS.get(i).filter(|_| !locked()) else { return };
    if let Some(g) = group_of(i) {
        // A held row steps to its next pick; another runs the action picked.
        let row = &GROUPS[g];
        let at = group_pick(g, ON.load());
        if row.held {
            set_group(g, at + 1);
            note(format!("{} {}", d.key, (at + 1) % row.picks.len()));
        } else if let Some(&key) = row.picks[at].first() {
            ASKED.with(|b| *b |= 1 << idx(key));
        }
        return;
    }
    if d.key == "all_off" {
        // Every switch off at once (their frame puts back what each changed); keys stay.
        ON.store(0);
        note("trainer.done.all_off".to_owned());
        return;
    }
    if d.toggle {
        let was = ON.with(|b| {
            *b ^= 1 << i;
            *b >> i & 1 == 0
        });
        note(format!("{} {}", d.key, if was { "off" } else { "on" }));
    } else {
        ASKED.with(|b| *b |= 1 << i);
    }
}

fn note(text: String) {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = text;
}

/// What the last action did (its locale key, or a switch's key and state).
pub fn last() -> String {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The text of the last action's result `last` (a locale key): a weather step names the
/// weather it picked, `weather` (an index into [`WEATHERS`]).
pub fn last_text(last: &str, weather: usize) -> String {
    if last == "trainer.done.weather" {
        crate::panels::f1::base::core::i18n::format(last, &[&WEATHER_NAMES[weather % WEATHER_STEPS]])
    } else if last == "trainer.done.rain" {
        crate::panels::f1::base::core::i18n::format(last, &[&rain_name(RAIN_STRENGTH.load(Ordering::Relaxed))])
    } else if let Some(row) = ROWS.iter().find(|r| r.done == last) {
        crate::panels::f1::base::core::i18n::format(last, &[&(row.name)(row.pick.load(Ordering::Relaxed) % row.steps)])
    } else {
        crate::panels::f1::base::core::i18n::text(last).to_owned()
    }
}

/// A key combination's modifiers, above its virtual key (the low byte).
pub const CTRL: u16 = 1 << 8;
pub const SHIFT: u16 = 1 << 9;
pub const ALT: u16 = 1 << 10;

/// Which modifier a key is (Ctrl, Shift or Alt, either side), or 0.
pub fn modifier_of(vk: u8) -> u16 {
    match vk {
        0x11 | 0xA2 | 0xA3 => CTRL,
        0x10 | 0xA0 | 0xA1 => SHIFT,
        0x12 | 0xA4 | 0xA5 => ALT,
        _ => 0,
    }
}

/// The modifiers held in `down`, but `vk`'s own (Shift alone is bound as a key).
pub fn modifiers_held(down: &[u8], vk: u8) -> u16 {
    down.iter().fold(0, |m, &k| m | modifier_of(k)) & !modifier_of(vk)
}

/// A key combination as `trainer.ini` keeps it: `Ctrl+Shift+H`.
pub fn combo_name(k: u16, key_name: impl Fn(u8) -> String) -> String {
    let mut out = String::new();
    for (bit, name) in [(CTRL, "Ctrl+"), (SHIFT, "Shift+"), (ALT, "Alt+")] {
        if k & bit != 0 {
            out.push_str(name);
        }
    }
    out + &key_name(k as u8)
}

/// One written as [`combo_name`] does (any case; a lone `Ctrl` is the key).
pub fn parse_combo(text: &str, parse_key: impl Fn(&str) -> Option<u8>) -> Option<u16> {
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let (last, mods) = parts.split_last()?;
    let mut k = u16::from(parse_key(last).filter(|&vk| vk != 0)?);
    for m in mods {
        k |= match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => CTRL,
            "shift" => SHIFT,
            "alt" => ALT,
            _ => return None,
        };
    }
    Some(k)
}

/// The key combination bound to option `i` (0: none).
pub fn key(i: usize) -> u16 {
    KEYS.get(i).map_or(0, |k| k.load(Ordering::Relaxed))
}

/// The option bound to key combination `k`, but `except`.
pub fn key_owner(k: u16, except: usize) -> Option<usize> {
    (k != 0).then(|| (0..ACTIONS.len()).find(|&j| j != except && key(j) == k)).flatten()
}

/// Binds `vk` (0: none) to option `i`; a key bound to another option leaves it.
pub fn set_key(i: usize, vk: u16) {
    if i >= ACTIONS.len() {
        return;
    }
    if vk != 0 {
        for (j, k) in KEYS.iter().enumerate().take(ACTIONS.len()) {
            if j != i && k.load(Ordering::Relaxed) == vk {
                k.store(0, Ordering::Relaxed);
            }
        }
    }
    KEYS[i].store(vk, Ordering::Relaxed);
}

/// One poll of the keyboard (`down`: the keys held): a bound key's press runs
/// its option. Returns the bound keys held, which the title is not given.
/// While `menu_open` nothing runs and nothing is taken.
pub fn key_poll(down: &[u8], menu_open: bool) -> Vec<u8> {
    let bound: Vec<(usize, u16)> = (0..ACTIONS.len()).map(|i| (i, key(i))).filter(|&(_, k)| k != 0).collect();
    let mut before = KEYS_DOWN.lock().unwrap_or_else(|e| e.into_inner());
    if menu_open || bound.is_empty() || locked() {
        *before = down.to_vec();
        return Vec::new();
    }
    let (fired, taken) = key_edges(&bound, &before, down);
    *before = down.to_vec();
    drop(before);
    for i in fired {
        fire(i);
    }
    taken
}

/// The options whose key went down since `before` with exactly its
/// modifiers held, and the bound keys held (with their modifiers, or alone).
fn key_edges(bound: &[(usize, u16)], before: &[u8], down: &[u8]) -> (Vec<usize>, Vec<u8>) {
    let fits = |k: u16| modifiers_held(down, k as u8) == k & !0xFF;
    let fired = bound
        .iter()
        .filter(|&&(_, k)| down.contains(&(k as u8)) && !before.contains(&(k as u8)) && fits(k))
        .map(|&(i, _)| i)
        .collect();
    let mut taken: Vec<u8> = bound
        .iter()
        .filter(|&&(_, k)| down.contains(&(k as u8)) && (k & !0xFF == 0 || fits(k)))
        .map(|&(_, k)| k as u8)
        .collect();
    taken.dedup();
    (fired, taken)
}

/// `trainer.ini`'s text: each switch's state and each option's key.
pub fn config_text(switches: u128, keys: &[u16], key_name: impl Fn(u8) -> String) -> String {
    let mut out = String::from("; Darner's trainer (F1 > Trainer): Don't tempt me, the switches, then the key of each option.\n");
    out.push_str("[trainer]\n; on: F1 has no Trainer tab and the trainer does nothing. Set it to off here to have them back.\n");
    out.push_str(&format!("dont_tempt_me = {}\n", if locked() { "on" } else { "off" }));
    out.push_str("[switches]\n");
    for (i, d) in ACTIONS.iter().enumerate().filter(|(_, d)| d.toggle) {
        out.push_str(&format!("{} = {}\n", d.key, if switches >> i & 1 == 1 { "on" } else { "off" }));
    }
    out.push_str("[keys]\n");
    for (i, d) in ACTIONS.iter().enumerate() {
        let k = keys.get(i).copied().unwrap_or(0);
        out.push_str(&format!("{} = {}\n", d.key, if k == 0 { "none".to_owned() } else { combo_name(k, &key_name) }));
    }
    out
}

/// Reads `trainer.ini`'s text: the switches on and each option's key (unknown
/// keys and values are passed over; a key given twice stays on the last).
pub fn parse_config(text: &str, parse_key: impl Fn(&str) -> Option<u8>) -> (u128, Vec<u16>) {
    let mut on = 0u128;
    let mut keys = vec![0u16; ACTIONS.len()];
    let mut section = "";
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let line = line.split([';', '#']).next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = match name.trim().to_ascii_lowercase().as_str() {
                "keys" => "keys",
                "trainer" => "trainer",
                _ => "switches",
            };
            continue;
        }
        if section == "trainer" {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let Some(i) = action_index(k) else { continue };
        let v = v.trim();
        if section == "keys" {
            let vk = if v.is_empty() || v.eq_ignore_ascii_case("none") { 0 } else { parse_combo(v, &parse_key).unwrap_or(0) };
            if vk != 0 {
                keys.iter_mut().filter(|x| **x == vk).for_each(|x| *x = 0);
            }
            keys[i] = vk;
        } else if ACTIONS[i].toggle {
            match v.to_ascii_lowercase().as_str() {
                "on" | "1" | "true" | "yes" => on |= 1 << i,
                "off" | "0" | "false" | "no" => on &= !(1 << i),
                _ => {}
            }
        }
    }
    (on, keys)
}

/// Whether `trainer.ini`'s text has Don't tempt me on.
pub fn parse_locked(text: &str) -> bool {
    let mut in_trainer = false;
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let line = line.split([';', '#']).next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_trainer = name.trim().eq_ignore_ascii_case("trainer");
        } else if in_trainer
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("dont_tempt_me")
        {
            return matches!(v.trim().to_ascii_lowercase().as_str(), "on" | "1" | "true" | "yes");
        }
    }
    false
}

/// Puts a read `trainer.ini` in place.
pub fn apply_config(switches: u128, keys: &[u16]) {
    set_switches(switches);
    for (i, k) in KEYS.iter().enumerate() {
        k.store(keys.get(i).copied().unwrap_or(0), Ordering::Relaxed);
    }
}

/// The weather picked by the weather actions (an index into [`WEATHERS`]).
pub fn weather() -> usize {
    WEATHER.load(Ordering::Relaxed)
}

/// Whether option `i` is picked with left and right: a weather row or a row of [`GROUPS`].
pub fn is_list(i: usize) -> bool {
    matches!(ACTIONS.get(i).map(|d| d.key), Some("weather" | "weather_rain")) || row_of(i).is_some() || group_of(i).is_some()
}

/// Whether option `i` is a held row of [`GROUPS`] with a pick on.
pub fn group_is_on(i: usize) -> bool {
    group_of(i).is_some_and(|g| GROUPS[g].held && group_pick(g, ON.load()) != 0)
}

/// Whether option `i` is a row of [`GROUPS`] whose pick is switches (saved with them).
pub fn is_held_group(i: usize) -> bool {
    group_of(i).is_some_and(|g| GROUPS[g].held)
}

/// A weather menu row picked with left and right: its action, how many picks, the pick,
/// what each is called, and the note's locale key.
struct Row {
    key: &'static str,
    steps: usize,
    pick: &'static AtomicUsize,
    name: fn(usize) -> String,
    done: &'static str,
}

static WIND_PICK: AtomicUsize = AtomicUsize::new(0);
static CYCLE_PICK: AtomicUsize = AtomicUsize::new(0);

/// The criminal profile rows' picks: 0 the title's own, else 1 + the level ([`PROFILE_NAMES`]).
static PROFILE_PICKS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
const PROFILE_NAMES: [&str; 4] = ["Psycho", "Violent", "Hardened", "Professional"];

fn profile_name(s: usize) -> String {
    s.checked_sub(1).and_then(|i| PROFILE_NAMES.get(i)).map_or_else(|| "the game's own".to_owned(), |n| (*n).to_owned())
}

/// The profile picked on Jason's (`who` 0) or Lucia's (1) row: 0 the title's own, else 1 + the level.
pub(crate) fn profile_pick(who: usize) -> usize {
    PROFILE_PICKS[who].load(Ordering::Relaxed) % (PROFILE_NAMES.len() + 1)
}

const ROWS: [Row; 7] = [
    Row { key: "jason_profile", steps: PROFILE_NAMES.len() + 1, pick: &PROFILE_PICKS[0], name: profile_name, done: "trainer.done.profile" },
    Row { key: "lucia_profile", steps: PROFILE_NAMES.len() + 1, pick: &PROFILE_PICKS[1], name: profile_name, done: "trainer.done.profile" },
    Row { key: "sea_level", steps: SEA_LEVELS.len(), pick: &SEA_PICK, name: sea_name, done: "trainer.done.sea" },
    Row { key: "waves", steps: SEAS.len() + 1, pick: &WAVES_PICK, name: waves_name, done: "trainer.done.waves" },
    Row { key: "time_of_day", steps: TIMES.len() + 1, pick: &TIME_PICK, name: time_name, done: "trainer.done.time" },
    Row { key: "wind", steps: WINDS.len(), pick: &WIND_PICK, name: wind_name, done: "trainer.done.wind" },
    Row { key: "weather_cycle", steps: CYCLES.len(), pick: &CYCLE_PICK, name: cycle_name, done: "trainer.done.weather_cycle" },
];

/// Option `i`'s left-and-right row, if it is one.
fn row_of(i: usize) -> Option<&'static Row> {
    let key = ACTIONS.get(i)?.key;
    ROWS.iter().find(|r| r.key == key)
}

/// The Wind slider's steps: the first leaves the weather its own wind; then the wind at
/// least this strong, in m/s (the title's own wind when it blows harder), a breeze to a storm.
const WINDS: [f32; 11] = [0.0, 2.5, 5.0, 7.5, 10.0, 12.5, 15.0, 17.5, 20.0, 22.5, 25.0];

/// A slider of `steps` with `at` picked: `[O---------]` the first (the title's own), the `O`
/// moving right.
fn slider(steps: usize, at: usize) -> String {
    let bar: String = (0..steps).map(|i| if i == at { 'O' } else { '-' }).collect();
    format!("[{bar}]")
}

fn wind_name(s: usize) -> String {
    slider(WINDS.len(), s)
}

/// How often the weather changes by itself to one picked at random, in minutes: the first
/// leaves it as picked.
const CYCLES: [u64; 6] = [0, 1, 2, 5, 10, 30];

fn cycle_name(s: usize) -> String {
    match CYCLES.get(s).copied().unwrap_or(0) {
        0 => "off".to_owned(),
        1 => "every minute".to_owned(),
        m => format!("every {m} minutes"),
    }
}

/// The wind pick as last set, so it is set once per change.
static WIND_SET: AtomicUsize = AtomicUsize::new(0);
/// When the weather cycle last changed the weather.
static CYCLE_AT: Mutex<Option<Instant>> = Mutex::new(None);
/// The random picks' state.
static SEED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A number below `n`, picked at random.
fn random_below(n: usize) -> usize {
    let mut x = SEED.load(Ordering::Relaxed);
    if x == 0 {
        x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    SEED.store(x, Ordering::Relaxed);
    (x % n.max(1) as u64) as usize
}

/// A weather other than the title's own and other than `now`, picked at random.
fn random_weather(now: usize) -> usize {
    loop {
        let w = 1 + random_below(WEATHER_STEPS - 1);
        if w != now % WEATHER_STEPS {
            return w;
        }
    }
}

/// The title's wind as its effects, hair, cloth, plants, debris and water read it: a vector the
/// weather sets each update, speed then two gust strengths after the direction. A hurricane
/// brings them to about 30.7, 32.1 and 50.1; sunny weather to about 1.9, 0.8 and 16.
const WIND_VECTOR_SPEED: usize = 0x9fe_ffcc;
const WIND_GUST: usize = 0x9fe_ffd4;
const WIND_GUST_WIDE: usize = 0x9fe_ffd8;
/// The full Wind step's gust strengths: the hurricane's.
const GUST_TOP: (f32, f32) = (32.1, 50.1);
/// Where the weather writes the speed (`vmovss [WIND_VECTOR_SPEED], xmm6`), one reader reads it
/// (`vbroadcastss xmm0, [WIND_VECTOR_SPEED]`), and the weather eases the two gusts
/// (`vmovss [WIND_GUST], xmm0`, `vmovss [WIND_GUST_WIDE], xmm0`).
const WIND_VECTOR_CODE: [(usize, &str); 4] = [
    (0x6e_78ce, "C5 FA 11 35 F6 86 90 09"),
    (0x4f2_296f, "C4 E2 79 18 05 54 D6 0C 05"),
    (0x546_e352, "C5 FA 11 05 7A 1C B8 04"),
    (0x546_e3a2, "C5 FA 11 05 2E 1C B8 04"),
];

/// What the Wind step holds the vector at, at least: speed, gust, wide gust.
fn wind_vector_for(want: usize) -> [f32; 3] {
    let share = want as f32 / (WINDS.len() - 1) as f32;
    [WINDS[want], GUST_TOP.0 * share, GUST_TOP.1 * share]
}




/// The Rain strength row's pick: 0 the weather's own rain, else that many tenths of full rain,
/// whatever the weather.
static RAIN_STRENGTH: AtomicUsize = AtomicUsize::new(0);
/// How many picks the Rain strength row has: the weather's own, then 10% to 100%.
const RAIN_STEPS: usize = 11;

/// What the Rain strength row calls pick `s`.
fn rain_name(s: usize) -> String {
    if s == 0 { "the weather's own".to_owned() } else { format!("{}%", s * 10) }
}

/// The rain the trainer makes fall at once for rain strength `s` and weather `w` (an index
/// into [`WEATHERS`]): the strength picked, else the weather's ([`WEATHER_RAIN`]); `None`
/// leaves the title its own rain.
fn rain_amount(s: usize, w: usize) -> Option<f32> {
    if s > 0 {
        return Some(s.min(RAIN_STEPS - 1) as f32 / 10.0);
    }
    let rain = WEATHER_RAIN.get(w).copied().unwrap_or(0.0);
    (rain > 0.0).then_some(rain)
}


/// Option `i`'s weather list, for Fair weather and Rain, fog and storms.
pub fn weather_group(i: usize) -> Option<usize> {
    match ACTIONS.get(i).map(|d| d.key) {
        Some("weather") => Some(0),
        _ => None,
    }
}

/// Weather row `i`'s names, and the one picked (its list's first, the title's own, when
/// the weather picked is on the other list).
pub fn list_names(i: usize) -> (Vec<String>, usize) {
    if let Some(g) = group_of(i) {
        return (group_names(g), group_pick(g, ON.load()));
    }
    if let Some(row) = row_of(i) {
        return ((0..row.steps).map(row.name).collect(), row.pick.load(Ordering::Relaxed) % row.steps);
    }
    if ACTIONS.get(i).map(|d| d.key) == Some("weather_rain") {
        return ((0..RAIN_STEPS).map(rain_name).collect(), RAIN_STRENGTH.load(Ordering::Relaxed) % RAIN_STEPS);
    }
    let now = weather() % WEATHER_STEPS;
    let g = weather_group(i).unwrap_or(0);
    (
        WEATHER_GROUPS[g].iter().map(|&w| WEATHER_NAMES[w].to_owned()).collect(),
        WEATHER_GROUPS[g].iter().position(|&w| w == now).unwrap_or(0),
    )
}

/// The weather one step on (back when `back`) in list `g` from `from`.
fn step_group(g: usize, from: usize, back: bool) -> usize {
    let list = WEATHER_GROUPS[g];
    let at = list.iter().position(|&w| w == from % WEATHER_STEPS).unwrap_or(0);
    let n = list.len();
    list[if back { (at + n - 1) % n } else { (at + 1) % n }]
}

/// Weather row `i` steps (back when `back`): the weather goes to the script thread.
pub fn step_list(i: usize, back: bool) {
    if let Some(g) = group_of(i) {
        let n = GROUPS[g].picks.len();
        let at = group_pick(g, ON.load());
        set_group(g, if back { at + n - 1 } else { at + 1 });
        return;
    }
    if let Some(row) = row_of(i) {
        let s = row.pick.load(Ordering::Relaxed) % row.steps;
        let to = if matches!(row.key, "wind" | "sea_level") {
            // A slider: it stops at the ends.
            if back { s.saturating_sub(1) } else { (s + 1).min(row.steps - 1) }
        } else if back {
            (s + row.steps - 1) % row.steps
        } else {
            (s + 1) % row.steps
        };
        row.pick.store(to, Ordering::Relaxed);
        if row.key == "time_of_day" {
            TIME_PICKED.store(true, Ordering::Relaxed);
        }
        if row.key == "weather_cycle" {
            *CYCLE_AT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        return;
    }
    if ACTIONS.get(i).map(|d| d.key) == Some("weather_rain") {
        let s = RAIN_STRENGTH.load(Ordering::Relaxed) % RAIN_STEPS;
        RAIN_STRENGTH.store(if back { (s + RAIN_STEPS - 1) % RAIN_STEPS } else { (s + 1) % RAIN_STEPS }, Ordering::Relaxed);
        return;
    }
    if let Some(g) = weather_group(i) {
        // From a pick the script thread has yet to set, so quick presses all count.
        let pending = WEATHER_PICK.load(Ordering::Relaxed);
        let from = if pending < WEATHER_STEPS { pending } else { weather() };
        WEATHER_PICK.store(step_group(g, from, back), Ordering::Relaxed);
    }
}


/// The sea states on the Beaufort scale, 0 to 12, the Ocean waves row's after the weather's own.
const SEAS: [&str; 13] = [
    "calm", "light air", "light breeze", "gentle breeze", "moderate breeze", "fresh breeze", "strong breeze",
    "near gale", "gale", "strong gale", "storm", "violent storm", "hurricane",
];

fn waves_name(s: usize) -> String {
    match s.checked_sub(1).and_then(|b| SEAS.get(b).map(|n| (b, n))) {
        Some((b, name)) => format!("{b} {name}"),
        None => "the weather's own".to_owned(),
    }
}

/// The Ocean waves pick (0 the weather's own, else 1 + the Beaufort number), and the one last
/// set.
static WAVES_PICK: AtomicUsize = AtomicUsize::new(0);
static WAVES_SET: AtomicUsize = AtomicUsize::new(0);


/// The Sea level slider's levels, in metres from the title's own: drained in 5 m steps down to
/// 100 m; flooded in half-metre steps up to 2 m, the most the title still draws the sea's
/// surface at (from 3 m it floats boats and swims on water it no longer draws).
const SEA_LEVELS: [f32; 25] = {
    let mut levels = [0.0; 25];
    let mut i = 0;
    while i < levels.len() {
        levels[i] = if i <= SEA_NORMAL { -100.0 + 5.0 * i as f32 } else { 0.5 * (i - SEA_NORMAL) as f32 };
        i += 1;
    }
    levels
};
/// The title's own sea level among [`SEA_LEVELS`].
const SEA_NORMAL: usize = 20;
/// The sea level picked, and the one the script thread last set.
static SEA_PICK: AtomicUsize = AtomicUsize::new(SEA_NORMAL);
static SEA_SET: AtomicUsize = AtomicUsize::new(SEA_NORMAL);

/// The Sea level slider: drained on the left, flooded on the right, `|` the title's own level.
fn sea_name(i: usize) -> String {
    let bar: String = (0..SEA_LEVELS.len()).map(|at| if at == i { 'O' } else if at == SEA_NORMAL { '|' } else { '-' }).collect();
    format!("[{bar}]")
}


/// The PC's local time: hour, minute, second.
fn pc_clock() -> (u64, u64, u64) {
    let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    // SAFETY: fills the struct it is given.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut now) };
    (u64::from(now.wHour), u64::from(now.wMinute), u64::from(now.wSecond))
}

/// The Time of day row's steps after the first (the game's own clock), three hours apart from
/// midnight.
const TIMES: [&str; 8] = ["Midnight", "Night", "Dawn", "Morning", "Noon", "Afternoon", "Evening", "Late evening"];

fn time_name(s: usize) -> String {
    match s.checked_sub(1).and_then(|i| TIMES.get(i).map(|n| (i, n))) {
        Some((i, name)) => format!("{:02}:00 {name}", i * 3),
        None => "the game's own".to_owned(),
    }
}

/// The Time of day row's pick: 0 leaves the game's clock alone, else 1 + the step to set.
static TIME_PICK: AtomicUsize = AtomicUsize::new(0);
/// Whether [`TIME_PICK`] was picked and is yet to be set.
static TIME_PICKED: AtomicBool = AtomicBool::new(false);
