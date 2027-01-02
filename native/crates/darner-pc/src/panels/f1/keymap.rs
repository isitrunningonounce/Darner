//! F1's picture of the keyboard and the mouse (the tab Keyboard/Mouse): the keys that do something have a colour, the one under the mouse says what it
//! does, and a click on it gives that to another key.
//!
//! With TrueKeys the two keys trade places in its whole file (`darner_input::truekeys::trade`); with Darner's own controls in all rows of the list that
//! have one of them ([`mouse::trade_keys`]). Darner's own hotkeys are in the picture either way, and the trainer's in a colour of their own: those are
//! in `trainer.ini` and trade places among themselves ([`trainer::bind_keys`]).

use std::collections::BTreeMap;

use darner_input::mnk;
use darner_input::truekeys::{self, Does, Place};

use super::base::core::i18n::{format, text as t};
use super::base::mouse;
use super::menu::{BACK, CONFIRM, DOWN, LEFT, RIGHT, UP};
use super::overlay::dmenu::{self, CapTone};
use super::{textbox, trainer};
use crate::trainer as options;

/// The wheel's two ways, as `truekeys.ini` numbers them.
const WHEEL_UP: u16 = 0x100;
const WHEEL_DOWN: u16 = 0x101;
const LEFT_BUTTON: u8 = 0x01;
const RIGHT_BUTTON: u8 = 0x02;
const ESC: u8 = 0x1B;
/// The key that changes the view (`crate::settings::f7_counts`), which has no row.
const VIEW: u16 = 0x76;
/// F10 opens the menu whatever else does: it is not heard as a new key.
const F10: u8 = 0x79;

/// How far apart the blocks of keys are, and the row of F keys from the others, in keys.
const GAP: f32 = 0.4;
const UNDER_F: f32 = 0.25;
const MAIN_W: f32 = 15.0;
const MAIN_H: f32 = 6.0 + UNDER_F;
const NAV_W: f32 = 3.0;
const PAD_W: f32 = 4.0;

/// A key of the picture: its number in `truekeys.ini` (Windows' own, left and right apart), what is on it, what it is called, and where it is (left,
/// top, width and height, in keys).
#[derive(Clone, Debug, PartialEq)]
struct Key {
    code: u16,
    label: String,
    name: String,
    at: [f32; 4],
}

/// What a key does for whom: each can go to another key without the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// For the game, or for Darner.
    Game,
    Trainer,
}

/// A key that is to trade places with the next one pressed: which, what of it, and what else of it if it is pressed again itself.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Change {
    key: usize,
    part: Part,
    then: Option<Part>,
}

/// The picture as the player left it: whether it is for a narrow menu, its keys, the one it tells of, the change that waits for a key, and what it says
/// of the last one.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct KeyMap {
    narrow: bool,
    keys: Vec<Key>,
    at: usize,
    change: Option<Change>,
    says: Option<String>,
}

/// What the player does with the picture since the last look at it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Input<'a> {
    /// What the menu is asked (`UP` ... `BACK`), and whether a pad asks.
    pub act: u32,
    pub by_pad: bool,
    /// The keys that went down (not those that were held already), and the button of the mouse the window kept for us.
    pub fresh: &'a [u8],
    pub button: Option<u8>,
    /// What a click landed on, and the key the mouse was moved to.
    pub click: Option<dmenu::Hit>,
    pub over: Option<usize>,
}

impl Input<'_> {
    /// Whether the player did more than move the mouse.
    pub(super) fn asks(&self) -> bool {
        self.act != 0 || !self.fresh.is_empty() || self.button.is_some() || self.click.is_some()
    }
}

/// Two keys that are to trade places: in TrueKeys' file, or in Darner's; or the trainer's options that get another key, with that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Trade {
    TrueKeys(u16, u16),
    Rows(String, String),
    Trainer(Vec<(usize, u16)>),
}

impl Trade {
    /// Does it, in the files. (The trainer's is beside `settings`.)
    pub(super) fn run(&self, settings: &std::path::Path) -> Result<(), String> {
        match self {
            Trade::TrueKeys(one, two) => truekeys::trade(*one, *two).map(|_| ()),
            Trade::Rows(one, two) => mouse::trade_keys(one, two),
            Trade::Trainer(keys) => trainer::bind_keys(settings, keys),
        }
    }
}

/// Of a trainer's hotkey, which of Ctrl, Shift and Alt are held with it.
const HELD_WITH: u16 = 0xFF00;

/// What the keys do now.
#[derive(Clone, Debug, Default)]
pub(super) struct Duties {
    /// TrueKeys has the keyboard and the mouse: what its file gives each key to do.
    truekeys: Option<BTreeMap<u16, Vec<Does>>>,
    /// The rows of Darner's own files and their keys, by name.
    rows: Vec<(&'static str, Vec<String>)>,
    /// F7 changes the view.
    view: bool,
    /// The trainer's options that have a hotkey, with that. (None: there is no trainer, as the player asked.)
    trainer: Option<Vec<(usize, u16)>>,
}

impl Duties {
    pub(super) fn now() -> Self {
        let hotkeys = || (0..options::ACTIONS.len()).map(|i| (i, options::key(i))).filter(|&(_, hotkey)| hotkey != 0).collect();
        Duties {
            truekeys: truekeys::on().then(truekeys::keys),
            rows: mouse::rows_and_keys(),
            view: crate::settings::f7_counts(),
            trainer: (!options::locked()).then(hotkeys),
        }
    }

    /// The trainer's options with that key, alone or with others held.
    fn options_of(&self, code: u16) -> impl Iterator<Item = (usize, u16)> {
        let names = u8::try_from(code).map_or([0; 2], |vk| [vk, mouse::normalize_rebind_vk(vk)]);
        self.trainer.iter().flatten().copied().filter(move |&(_, hotkey)| names.contains(&(hotkey as u8)))
    }

    /// Whether the trainer has the key for itself: of one that is its hotkey alone the game hears nothing.
    fn trainer_takes(&self, code: u16) -> bool {
        self.options_of(code).any(|(_, hotkey)| hotkey & HELD_WITH == 0)
    }

    fn is_hotkey(&self, code: u16) -> bool {
        self.options_of(code).next().is_some()
    }

    /// What of this key can go to another one, first what has its colour. `live`: the keyboard and the mouse play the game.
    fn parts(&self, code: u16, live: bool) -> Vec<Part> {
        let mut parts = Vec::new();
        if live && self.moves(code) {
            parts.push(Part::Game);
        }
        if self.is_hotkey(code) {
            parts.insert(if self.trainer_takes(code) { 0 } else { parts.len() }, Part::Trainer);
        }
        parts
    }

    fn game(&self, code: u16) -> Option<&Vec<Does>> {
        self.truekeys.as_ref()?.get(&code)
    }

    /// The rows of Darner's own files with that key.
    fn rows_of(&self, code: u16) -> impl Iterator<Item = &'static str> {
        let names = row_names(code);
        self.rows.iter().filter(move |(_, keys)| keys.iter().any(|key| names.contains(key))).map(|(row, _)| *row)
    }

    fn does_something(&self, code: u16) -> bool {
        self.game(code).is_some() || self.is_view(code) || self.rows_of(code).next().is_some()
    }

    fn is_view(&self, code: u16) -> bool {
        self.view && code == VIEW
    }

    /// Whether what this key does can go to another one.
    fn moves(&self, code: u16) -> bool {
        if self.is_view(code) {
            return false;
        }
        if self.game(code).is_some() { truekeys::can_move(code) } else { self.rows_of(code).next().is_some() && row_key(code).is_some() }
    }

    fn tone(&self, code: u16) -> CapTone {
        if self.trainer_takes(code) || self.is_hotkey(code) && !self.does_something(code) {
            return CapTone::Trainer;
        }
        match (self.does_something(code), self.moves(code)) {
            (false, _) => CapTone::Free,
            (true, false) => CapTone::Fixed,
            (true, true) => CapTone::Set,
        }
    }

    /// What the key does: each place, and what it does there.
    fn lines(&self, code: u16) -> Vec<(String, String)> {
        let mut lines: Vec<(&str, Vec<String>)> = Vec::new();
        let hotkeys: Vec<String> = self
            .options_of(code)
            .map(|(i, hotkey)| if hotkey & HELD_WITH == 0 { trainer::label(i) } else { format!("{} ({})", trainer::label(i), trainer::key_name(hotkey)) })
            .collect();
        if !hotkeys.is_empty() {
            lines.push(("look.tab.trainer", hotkeys));
        }
        let mut say = |place: &'static str, what: String| match lines.iter_mut().find(|(at, _)| *at == place) {
            Some((_, said)) if said.contains(&what) => {}
            Some((_, said)) => said.push(what),
            None => lines.push((place, vec![what])),
        };
        if let Some(all) = self.game(code) {
            for does in all {
                let name = does.number.map_or_else(|| short(does.text), |n| format(does.text, &[&n]));
                say(place_key(does.place), name);
            }
            if all.is_empty() {
                say("look.key.place.game", t("look.keymap.own").to_owned());
            }
        }
        for row in self.rows_of(code) {
            say(if mouse::is_own_hotkey(row) { "look.key.place.darner" } else { "look.key.place.game" }, short(&mouse::name_key(row)));
        }
        if self.is_view(code) {
            say("look.key.place.darner", t("look.padbind.action.first_person").to_owned());
        }
        lines.into_iter().map(|(place, what)| (t(place).to_owned(), what.join("  \u{b7}  "))).collect()
    }

    /// `from`'s place for `to`, and the other way round; or why not.
    fn trade(&self, from: &Key, to: &Key, part: Part) -> Result<Trade, String> {
        match part {
            Part::Game => self.trade_duties(from, to),
            Part::Trainer => self.trade_hotkeys(from, to),
        }
    }

    fn trade_duties(&self, from: &Key, to: &Key) -> Result<Trade, String> {
        let no = || format("look.keymap.refused", &[&to.name]);
        if self.is_view(to.code) {
            return Err(no());
        }
        // (Nothing would be heard of it there.)
        if self.trainer_takes(to.code) || self.trainer_takes(from.code) && self.does_something(to.code) {
            return Err(format("look.keymap.in_use", &[&to.name]));
        }
        let hotkeys = |code| self.truekeys.is_some() && self.rows_of(code).next().is_some();
        // (The game's keys and Darner's are in different files: one that has both would do both.)
        if self.game(from.code).is_some() && hotkeys(to.code) || hotkeys(from.code) && self.game(to.code).is_some() {
            return Err(format("look.keymap.in_use", &[&to.name]));
        }
        if self.game(from.code).is_some() {
            return if truekeys::can_move(to.code) { Ok(Trade::TrueKeys(from.code, to.code)) } else { Err(no()) };
        }
        match (row_key(from.code), row_key(to.code)) {
            (Some(one), Some(two)) => Ok(Trade::Rows(one, two)),
            _ => Err(no()),
        }
    }

    /// The same with the trainer's hotkeys on the two, what is held with each as it was. None takes a key from the game that the game still had.
    fn trade_hotkeys(&self, from: &Key, to: &Key) -> Result<Trade, String> {
        let Some((new, old)) = hotkey_vk(to.code).zip(u8::try_from(from.code).ok().map(mouse::normalize_rebind_vk)) else {
            return Err(format("look.keymap.refused", &[&to.name]));
        };
        let takes = |one: &Key, other: &Key| self.trainer_takes(one.code) && !self.trainer_takes(other.code) && self.does_something(other.code);
        let darners = self.rows_of(to.code).any(mouse::is_own_hotkey);
        if darners || takes(from, to) || takes(to, from) {
            return Err(format("look.keymap.in_use", &[&to.name]));
        }
        let on = |key: &Key, vk: u8| self.options_of(key.code).map(move |(i, hotkey)| (i, hotkey & HELD_WITH | u16::from(vk))).collect::<Vec<_>>();
        Ok(Trade::Trainer([on(from, new), on(to, old)].concat()))
    }
}

/// The key as a hotkey of the trainer's, if it can be one: as on its own tab not Shift, Ctrl or Alt and none of Darner's, nor the buttons that shoot and
/// aim; and one that `trainer.ini` has a name for.
fn hotkey_vk(code: u16) -> Option<u8> {
    let vk = u8::try_from(code).ok()?;
    let never = options::modifier_of(vk) != 0 || super::look::DARNERS_KEYS.contains(&vk) || matches!(vk, LEFT_BUTTON | RIGHT_BUTTON);
    (!never && mnk::key_of(&mnk::vk_name(vk)) == Some(vk)).then_some(vk)
}

fn place_key(place: Place) -> &'static str {
    match place {
        Place::Foot => "look.key.place.foot",
        Place::Wheel => "look.key.place.wheel",
        Place::Air => "look.key.place.air",
        Place::Menus => "look.key.place.menus",
        Place::Everywhere => "look.key.place.everywhere",
    }
}

/// The names Darner's own files may have for a key: of Shift, Ctrl and Alt they usually mean both.
fn row_names(code: u16) -> Vec<String> {
    match (code, u8::try_from(code)) {
        (WHEEL_UP, _) => vec!["WheelUp".to_owned()],
        (WHEEL_DOWN, _) => vec!["WheelDown".to_owned()],
        (_, Ok(vk)) => vec![mouse::vk_name(mouse::normalize_rebind_vk(vk)), mouse::vk_name(vk)],
        _ => Vec::new(),
    }
}

/// The name such a key is written with, if one can be.
fn row_key(code: u16) -> Option<String> {
    let name = row_names(code).into_iter().next()?;
    mouse::parse_vk(&name).map(|_| name)
}

/// The name of what a key does, without what the list says beside it: the pad's button or the place in brackets, and the kind of vehicle before a
/// colon.
fn short(key: &str) -> String {
    without_remarks(t(key), key.starts_with(AIRCRAFT))
}

/// How the keys of the texts begin that name the vehicle first.
const AIRCRAFT: &str = "look.bind.flight_";

fn without_remarks(name: &str, vehicle_first: bool) -> String {
    let mut name = name.trim();
    while name.ends_with([')', '\u{ff09}'])
        && let Some(open) = name.rfind(['(', '\u{ff08}']).filter(|&open| open > 0)
    {
        name = name[..open].trim_end();
    }
    let Some((_, rest)) = name.split_once([':', '\u{ff1a}']).filter(|_| vehicle_first) else {
        return name.to_owned();
    };
    let mut rest = rest.trim_start().chars();
    rest.next().map_or_else(String::new, |first| first.to_uppercase().chain(rest).collect())
}

/// What is on a key and what it is called, in this layout of the keyboard: its letter, or its name. The numpad's and the mouse's have their names.
fn words(code: u16, layout: usize) -> (String, String) {
    let name = truekeys::key_name(code);
    let on_it = match code {
        0x08 => "Bksp",
        0x14 => "Caps",
        0x21 => "PgUp",
        0x22 => "PgDn",
        0x2C => "PrtSc",
        0x2D => "Ins",
        0x2E => "Del",
        0x5B | 0x5C => "Win",
        0x5D => "Menu",
        0x60..=0x69 => return (name[3..].to_owned(), name),
        0x6A => "*",
        0x6B => "+",
        0x6D => "-",
        0x6E => ".",
        0x6F => "/",
        0x90 => "Num",
        0x91 => "ScrLk",
        0xA0 | 0xA1 => "Shift",
        0xA2 | 0xA3 => "Ctrl",
        0xA4 | 0xA5 => "Alt",
        WHEEL_UP => "Wheel+",
        WHEEL_DOWN => "Wheel-",
        _ => {
            let Some(letter) = letter(code, layout) else { return (name.clone(), name) };
            return (letter.clone(), letter);
        }
    };
    // (The file has no name for some, which it cannot use either.)
    (on_it.to_owned(), if name.starts_with("vk") { on_it.to_owned() } else { name })
}

/// The character a key types in this layout. (Space and the like have names.)
fn letter(code: u16, layout: usize) -> Option<String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{HKL, MAPVK_VK_TO_CHAR, MapVirtualKeyExW};
    /// (Set for an accent that waits for its letter.)
    const DEAD: u32 = 1 << 31;
    // SAFETY: a plain question.
    let typed = unsafe { MapVirtualKeyExW(code.into(), MAPVK_VK_TO_CHAR, layout as HKL) } & !DEAD;
    char::from_u32(typed).filter(|c| !c.is_control() && !c.is_whitespace()).map(String::from)
}

/// The key at this place of the keyboard, by the number it sends, in this layout. (None: the layout has nothing there.)
fn at_place(scan: u32, layout: usize) -> Option<u16> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{HKL, MAPVK_VSC_TO_VK, MapVirtualKeyExW};
    // SAFETY: a plain question.
    let code = unsafe { MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK, layout as HKL) };
    u16::try_from(code).ok().filter(|&code| code != 0)
}

/// The keys' places on the keyboard that differ from country to country, by the number each sends: beside the left Shift, and over or beside Enter.
const BESIDE_SHIFT: u32 = 0x56;
const BY_ENTER: u32 = 0x2B;

/// The keys, by the layout of the game's window. Where the key beside the left Shift types something of its own there is one, and Enter is a high key.
fn keys(narrow: bool, layout: usize) -> Vec<Key> {
    let types = |scan| at_place(scan, layout).and_then(|code| letter(code, layout));
    let high_enter = types(BESIDE_SHIFT).is_some_and(|c| types(BY_ENTER).as_ref() != Some(&c));
    arranged(narrow, high_enter, |scan| at_place(scan, layout), |code| words(code, layout))
}

/// The keys in their places. `narrow`: the menu is a column, so the blocks beside the letters are under them. `at_place`: the key at a place of the
/// keyboard; `words`: what is on a key, and what it is called.
fn arranged(narrow: bool, high_enter: bool, at_place: impl Fn(u32) -> Option<u16>, words: impl Fn(u16) -> (String, String)) -> Vec<Key> {
    let mut out: Vec<Key> = Vec::new();
    let mut put = |code: u16, at: [f32; 4]| {
        let (label, name) = words(code);
        out.push(Key { code, label, name, at });
    };
    let row = |n: usize| if n == 0 { 0.0 } else { n as f32 + UNDER_F };
    // Esc and the F keys, in fours.
    put(0x1B, [0.0, 0.0, 1.0, 1.0]);
    for n in 0..12u16 {
        put(0x70 + n, [2.0 + f32::from(n) + 0.5 * f32::from(n / 4), 0.0, 1.0, 1.0]);
    }
    // The letters' block.
    let mut line = |n: usize, mut x: f32, scans: &mut dyn Iterator<Item = u32>| {
        for scan in scans {
            if let Some(code) = at_place(scan) {
                put(code, [x, row(n), 1.0, 1.0]);
            }
            x += 1.0;
        }
    };
    line(1, 0.0, &mut std::iter::once(0x29).chain(0x02..=0x0D));
    line(2, 1.5, &mut (0x10..=0x1B));
    line(3, 1.75, &mut (0x1E..=0x28));
    if high_enter {
        line(3, 12.75, &mut std::iter::once(BY_ENTER));
        line(4, 1.25, &mut std::iter::once(BESIDE_SHIFT));
    }
    line(4, 2.25, &mut (0x2C..=0x35));
    let (shift, slash, enter) = if high_enter { (1.25, None, [13.75, row(2), 1.25, 2.0]) } else { (2.25, at_place(BY_ENTER), [12.75, row(3), 2.25, 1.0]) };
    if let Some(slash) = slash {
        put(slash, [13.5, row(2), 1.5, 1.0]);
    }
    for (code, at) in [
        (0x08, [13.0, row(1), 2.0, 1.0]),
        (0x09, [0.0, row(2), 1.5, 1.0]),
        (0x14, [0.0, row(3), 1.75, 1.0]),
        (0x0D, enter),
        (0xA0, [0.0, row(4), shift, 1.0]),
        (0xA1, [12.25, row(4), 2.75, 1.0]),
        (0xA2, [0.0, row(5), 1.25, 1.0]),
        (0x5B, [1.25, row(5), 1.25, 1.0]),
        (0xA4, [2.5, row(5), 1.25, 1.0]),
        (0x20, [3.75, row(5), 6.25, 1.0]),
        (0xA5, [10.0, row(5), 1.25, 1.0]),
        (0x5C, [11.25, row(5), 1.25, 1.0]),
        (0x5D, [12.5, row(5), 1.25, 1.0]),
        (0xA3, [13.75, row(5), 1.25, 1.0]),
    ] {
        put(code, at);
    }
    // The other blocks: beside it, or under it without the line of F keys, whose three are at the right there.
    let (x, y) = if narrow { (0.0, MAIN_H + GAP - row(1)) } else { (MAIN_W + GAP, 0.0) };
    let (three, line) = if narrow { (MAIN_W - 3.0, 1) } else { (0.0, 0) };
    for (code, column, n) in [
        (0x2C, three, line),
        (0x91, three + 1.0, line),
        (0x13, three + 2.0, line),
        (0x2D, 0.0, 1),
        (0x24, 1.0, 1),
        (0x21, 2.0, 1),
        (0x2E, 0.0, 2),
        (0x23, 1.0, 2),
        (0x22, 2.0, 2),
        (0x26, 1.0, 4),
        (0x25, 0.0, 5),
        (0x28, 1.0, 5),
        (0x27, 2.0, 5),
    ] {
        put(code, [x + column, y + row(n), 1.0, 1.0]);
    }
    let x = x + NAV_W + GAP;
    for (code, column, n, w, h) in [
        (0x90, 0.0, 1, 1.0, 1.0),
        (0x6F, 1.0, 1, 1.0, 1.0),
        (0x6A, 2.0, 1, 1.0, 1.0),
        (0x6D, 3.0, 1, 1.0, 1.0),
        (0x67, 0.0, 2, 1.0, 1.0),
        (0x68, 1.0, 2, 1.0, 1.0),
        (0x69, 2.0, 2, 1.0, 1.0),
        (0x6B, 3.0, 2, 1.0, 2.0),
        (0x64, 0.0, 3, 1.0, 1.0),
        (0x65, 1.0, 3, 1.0, 1.0),
        (0x66, 2.0, 3, 1.0, 1.0),
        (0x61, 0.0, 4, 1.0, 1.0),
        (0x62, 1.0, 4, 1.0, 1.0),
        (0x63, 2.0, 4, 1.0, 1.0),
        (0x0D, 3.0, 4, 1.0, 2.0),
        (0x60, 0.0, 5, 2.0, 1.0),
        (0x6E, 2.0, 5, 1.0, 1.0),
    ] {
        put(code, [x + column, y + row(n), w, h]);
    }
    // The mouse: its two buttons with the wheel between them, and the two at its side.
    let (x, side, middle) = (x + PAD_W + GAP, 1.3, 1.2);
    for (code, at) in [
        (0x01, [x, y + row(1), side, 2.0]),
        (WHEEL_UP, [x + side, y + row(1), middle, 1.0]),
        (0x04, [x + side, y + row(2), middle, 1.0]),
        (WHEEL_DOWN, [x + side, y + row(3), middle, 1.0]),
        (0x02, [x + side + middle, y + row(1), side, 2.0]),
        (0x06, [x, y + row(3), side, 1.0]),
        (0x05, [x, y + row(4), side, 1.0]),
    ] {
        put(code, at);
    }
    out
}

impl KeyMap {
    /// The picture for the keyboard of the game's window, telling of W.
    pub(super) fn new(narrow: bool) -> Self {
        Self::of(narrow, keys(narrow, textbox::layout()))
    }

    fn of(narrow: bool, keys: Vec<Key>) -> Self {
        let at = keys.iter().position(|key| key.code == u16::from(b'W')).unwrap_or(0);
        KeyMap { narrow, keys, at, change: None, says: None }
    }

    /// Whether it is the one for a menu of that shape.
    pub(super) fn is_for(&self, narrow: bool) -> bool {
        self.narrow == narrow
    }

    /// Whether it waits for a key.
    pub(super) fn waits(&self) -> bool {
        self.change.is_some()
    }

    /// Does what the player asks; whether anything is another way then. `live`: the keyboard and the mouse play the game. `run` writes a change.
    pub(super) fn step(&mut self, input: Input, duties: &Duties, live: bool, run: impl FnOnce(&Trade) -> Result<(), String>) -> bool {
        let before = self.clone();
        if let Some(over) = input.over.filter(|&over| over < self.keys.len()) {
            self.at = over;
        }
        match self.change {
            Some(change) => self.hear(change, input, duties, run),
            None => self.look(input, duties, live),
        }
        *self != before
    }

    /// Nothing is waited for: goes from key to key, and begins a change.
    fn look(&mut self, input: Input, duties: &Duties, live: bool) {
        self.go(input.act);
        let picked = match input.click {
            Some(dmenu::Hit::Cap(key)) if key < self.keys.len() => Some(key),
            _ => (input.act & CONFIRM != 0).then_some(self.at),
        };
        if let Some(key) = picked {
            self.at = key;
            self.says = None;
            let code = self.keys[key].code;
            // (If nothing can, what is said of the key says why: it is free, or stays.)
            let parts = duties.parts(code, live);
            self.change = parts.first().map(|&part| Change { key, part, then: parts.get(1).copied() });
            if self.change.is_none() && duties.moves(code) {
                self.says = Some(t("look.bind.needs_mnk").to_owned());
            }
        }
    }

    /// A new key is waited for.
    fn hear(&mut self, change: Change, input: Input, duties: &Duties, run: impl FnOnce(&Trade) -> Result<(), String>) {
        let Change { key: place, part, then } = change;
        let from = self.keys[place].clone();
        // (So does a click on something else of the menu, which does nothing more.)
        let elsewhere = input.click.is_some_and(|hit| !matches!(hit, dmenu::Hit::Cap(_)));
        let stops = input.fresh.contains(&ESC) || input.by_pad && input.act & BACK != 0 || elsewhere;
        if stops {
            (self.change, self.at) = (None, place);
            return;
        }
        // (The keyboard's own arrows and Enter are keys like any other here.)
        if input.by_pad {
            self.go(input.act);
        }
        let to = match input.click {
            Some(dmenu::Hit::Cap(key)) => self.keys.get(key).cloned(),
            _ if input.by_pad && input.act & CONFIRM != 0 => Some(self.keys[self.at].clone()),
            _ => pressed(input).map(|vk| self.key(vk)),
        };
        let Some(to) = to else { return };
        if to.code == from.code {
            self.change = then.map(|part| Change { key: place, part, then: None });
            (self.at, self.says) = (place, None);
            return;
        }
        let says = match (part, duties.does_something(to.code), duties.is_hotkey(to.code)) {
            (Part::Game, true, _) => "look.keymap.traded",
            (Part::Game, false, _) => "look.keymap.moved",
            (Part::Trainer, _, true) => "look.keymap.trainer_traded",
            (Part::Trainer, _, false) => "look.keymap.trainer_moved",
        };
        match duties.trade(&from, &to, part).and_then(|trade| run(&trade).map(|()| trade)) {
            Ok(trade) => {
                tracing::info!("controls       the picture of the keyboard: {trade:?}");
                self.change = None;
                self.at = self.keys.iter().position(|key| key.code == to.code).unwrap_or(place);
                self.says = Some(format(says, &[&from.name, &to.name]));
            }
            // (It goes on waiting: another key may be pressed at once.)
            Err(why) => self.says = Some(super::why::why(why)),
        }
    }

    /// The key Windows tells of, as the picture has it.
    fn key(&self, vk: u8) -> Key {
        let code = u16::from(vk);
        self.keys.iter().find(|key| key.code == code).cloned().unwrap_or_else(|| {
            let name = truekeys::key_name(code);
            Key { code, label: name.clone(), name, at: [0.0; 4] }
        })
    }

    /// To the next key up, down, left or right.
    fn go(&mut self, act: u32) {
        for (bit, (dx, dy)) in [(UP, (0.0, -1.0)), (DOWN, (0.0, 1.0)), (LEFT, (-1.0, 0.0)), (RIGHT, (1.0, 0.0))] {
            if act & bit != 0 {
                self.at = self.next(dx, dy).unwrap_or(self.at);
            }
        }
    }

    /// The key nearest in that direction: straight on before aside.
    fn next(&self, dx: f32, dy: f32) -> Option<usize> {
        const ASIDE: f32 = 3.0;
        const NEAR: f32 = 0.3;
        let middle = |[x, y, w, h]: [f32; 4]| (x + w / 2.0, y + h / 2.0);
        let (x, y) = middle(self.keys[self.at].at);
        let far = |key: &Key| {
            let (kx, ky) = middle(key.at);
            let (on, aside) = ((kx - x) * dx + (ky - y) * dy, ((kx - x) * dy).abs() + ((ky - y) * dx).abs());
            (on > NEAR).then_some(on + aside * ASIDE)
        };
        let all = self.keys.iter().enumerate().filter_map(|(i, key)| Some((i, far(key)?)));
        all.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
    }

    /// What the menu paints of it.
    pub(super) fn view(&self, duties: &Duties) -> dmenu::KeyMap {
        let key = &self.keys[self.at];
        let lines = duties.lines(key.code);
        let says = match (self.change, &self.says) {
            (Some(change), Some(why)) => format!("{why} {}", self.asks(change)),
            (Some(change), None) => self.asks(change) + &self.asks_again(change),
            (None, Some(says)) => says.clone(),
            (None, None) if duties.trainer_takes(key.code) && duties.does_something(key.code) => {
                format!("{} {}", t("look.keymap.trainer_takes"), t("look.keymap.change"))
            }
            (None, None) if duties.is_hotkey(key.code) => t("look.keymap.change").to_owned(),
            (None, None) => t(match duties.tone(key.code) {
                CapTone::Free => "look.keymap.nothing",
                CapTone::Fixed => "look.keymap.stays",
                CapTone::Set | CapTone::Trainer => "look.keymap.change",
            })
            .to_owned(),
        };
        let mut legend = vec![(CapTone::Set, "look.keymap.legend.set"), (CapTone::Fixed, "look.keymap.legend.fixed"), (CapTone::Free, "look.keymap.legend.free")];
        if duties.trainer.is_some() {
            legend.insert(2, (CapTone::Trainer, "look.keymap.legend.trainer"));
        }
        let cap = |key: &Key| {
            let tone = duties.tone(key.code);
            dmenu::Cap { label: key.label.clone(), at: key.at, tone, hotkey: tone != CapTone::Trainer && duties.is_hotkey(key.code) }
        };
        dmenu::KeyMap {
            caps: self.keys.iter().map(cap).collect(),
            at: self.at,
            waiting: self.change.map(|change| change.key),
            legend: legend.into_iter().map(|(tone, key)| (tone, t(key).to_owned())).collect(),
            name: key.name.clone(),
            lines,
            says,
        }
    }

    fn asks(&self, change: Change) -> String {
        format(if change.part == Part::Game { "look.keymap.press" } else { "look.keymap.trainer_press" }, &[&self.keys[change.key].name])
    }

    /// What the same key does if it is pressed again, if anything.
    fn asks_again(&self, change: Change) -> String {
        change.then.map_or_else(String::new, |then| {
            let again = if then == Part::Game { "look.keymap.again_game" } else { "look.keymap.again_trainer" };
            format!(" {}", format(again, &[&self.keys[change.key].name]))
        })
    }
}

/// The key or button that was pressed for the change: one that is not Shift, Ctrl or Alt before those, as in the list. The left button picks a key of the
/// picture.
fn pressed(input: Input) -> Option<u8> {
    let held_with_others = |vk: u8| matches!(vk, 0x10..=0x12 | 0xA0..=0xA5);
    let keys = || input.fresh.iter().copied().filter(|&vk| vk != F10);
    let button = input.button.filter(|&vk| vk != LEFT_BUTTON);
    button.or_else(|| keys().find(|&vk| !held_with_others(vk))).or_else(|| keys().next())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::f1::base::core::i18n;

    const USUAL: &str = include_str!("../../../../../truekeys/config/truekeys.ini");
    const W: u8 = b'W';
    const F: u8 = b'F';
    const U: u8 = b'U';
    /// (Nobody's in the usual file.)
    const O: u8 = b'O';
    const F2: u8 = 0x71;
    const F5: u8 = 0x74;

    /// The numbers the keys of a keyboard send, with those of the United States.
    fn american(scan: u32) -> Option<u16> {
        const LINES: [(u32, &[u16]); 4] = [
            (0x02, &[0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x30, 0xBD, 0xBB]),
            (0x10, &[0x51, 0x57, 0x45, 0x52, 0x54, 0x59, 0x55, 0x49, 0x4F, 0x50, 0xDB, 0xDD]),
            (0x1E, &[0x41, 0x53, 0x44, 0x46, 0x47, 0x48, 0x4A, 0x4B, 0x4C, 0xBA, 0xDE, 0xC0, 0, BESIDE_ENTER]),
            (0x2C, &[0x5A, 0x58, 0x43, 0x56, 0x42, 0x4E, 0x4D, 0xBC, 0xBE, 0xBF]),
        ];
        const BESIDE_ENTER: u16 = 0xDC;
        if scan == BESIDE_SHIFT {
            return Some(0xE2);
        }
        LINES.iter().find_map(|(first, line)| line.get(usize::try_from(scan.checked_sub(*first)?).ok()?).copied()).filter(|&code| code != 0)
    }

    fn picture(narrow: bool, high_enter: bool) -> Vec<Key> {
        arranged(narrow, high_enter, american, |code| (truekeys::key_name(code), truekeys::key_name(code)))
    }

    /// The usual keys, and Darner's own on theirs.
    fn usual() -> Duties {
        let rows = [("show_menu", vec!["F1", "F10"]), ("show_limits", vec!["F2"]), ("screenshot", vec!["F12"])];
        let rows = rows.map(|(row, keys)| (row, keys.into_iter().map(str::to_owned).collect())).to_vec();
        Duties { truekeys: Some(truekeys::keys_in(USUAL)), rows, view: true, trainer: Some(Vec::new()) }
    }

    fn option(name: &str) -> usize {
        options::action_index(name).unwrap()
    }

    /// The usual keys with a trainer's: on 1 and 2, which the game has too, on O, which it has not, and on F with Ctrl.
    fn with_hotkeys() -> Duties {
        let hotkeys = [("heal", u16::from(b'1')), ("noclip", u16::from(b'2')), ("clear_wanted", u16::from(O)), ("invincible", options::CTRL | u16::from(F))];
        Duties { trainer: Some(hotkeys.map(|(name, hotkey)| (option(name), hotkey)).to_vec()), ..usual() }
    }

    /// The picture as a player has it before him, and what was written.
    struct Played {
        map: KeyMap,
        duties: Duties,
        live: bool,
        fails: bool,
        done: Vec<Trade>,
    }

    impl Played {
        fn new() -> Self {
            Played { map: KeyMap::of(false, picture(false, false)), duties: usual(), live: true, fails: false, done: Vec::new() }
        }

        fn step(&mut self, input: Input) -> bool {
            let (done, fails) = (&mut self.done, self.fails);
            self.map.step(input, &self.duties, self.live, |trade| {
                if fails {
                    return Err("no room on the disk".to_owned());
                }
                done.push(trade.clone());
                Ok(())
            })
        }

        fn at(&self, vk: u8) -> usize {
            self.map.keys.iter().position(|key| key.code == u16::from(vk)).unwrap()
        }

        /// A click. (While a key is waited for the window keeps the button for us as well.)
        fn click(&mut self, vk: u8) {
            let cap = dmenu::Hit::Cap(self.at(vk));
            self.step(Input { click: Some(cap), button: self.map.waits().then_some(LEFT_BUTTON), ..Input::default() });
        }

        fn press(&mut self, vk: u8) {
            self.step(Input { fresh: &[vk], ..Input::default() });
        }

        fn says(&self) -> String {
            self.map.view(&self.duties).says
        }
    }

    fn moved(one: u8, two: u8) -> Trade {
        Trade::TrueKeys(one.into(), two.into())
    }

    #[test]
    fn every_key_that_does_something_is_in_the_picture_once_and_none_lies_on_another() {
        let duties = usual();
        for (narrow, high_enter) in [(false, false), (false, true), (true, false), (true, true)] {
            let keys = picture(narrow, high_enter);
            for code in duties.truekeys.as_ref().unwrap().keys() {
                assert!(keys.iter().any(|key| key.code == *code), "{} is not there", truekeys::key_name(*code));
            }
            // (Enter is there twice.)
            for key in &keys {
                assert_eq!(keys.iter().filter(|other| other.code == key.code).count(), if key.code == 0x0D { 2 } else { 1 }, "{}", key.name);
            }
            for (i, one) in keys.iter().enumerate() {
                let [x, y, w, h] = one.at;
                assert!(x >= 0.0 && y >= 0.0 && (!narrow || x + w <= MAIN_W + 0.01), "{one:?}");
                for two in &keys[i + 1..] {
                    let [a, b, c, d] = two.at;
                    let apart = x + w <= a + 0.01 || a + c <= x + 0.01 || y + h <= b + 0.01 || b + d <= y + 0.01;
                    assert!(apart, "{} lies on {}", one.name, two.name);
                }
            }
        }
        // The keyboard of this computer, whatever it is.
        assert!(keys(false, textbox::layout()).len() > 90);
    }

    #[test]
    fn a_key_has_the_colour_of_what_can_be_done_with_it() {
        let duties = usual();
        let tone = |key: u16| duties.tone(key);
        // (The left Shift, a side button of the mouse, Darner's own F2.)
        for key in [W.into(), 0xA0, 0x05, F2.into()] {
            assert_eq!(tone(key), CapTone::Set, "{}", truekeys::key_name(key));
        }
        // (The buttons that shoot and aim, Esc, the wheel, F7.)
        for key in [0x01, 0x02, ESC.into(), WHEEL_UP, WHEEL_DOWN, VIEW] {
            assert_eq!(tone(key), CapTone::Fixed, "{}", truekeys::key_name(key));
        }
        assert_eq!([O, F5].map(|key| tone(key.into())), [CapTone::Free; 2]);
        // F7 left alone is free, and with Darner's own controls the rows of the list say all of it.
        assert_eq!(Duties { view: false, ..usual() }.tone(VIEW), CapTone::Free);
        let own = Duties { rows: vec![("jump_on_foot", vec!["Space".into()]), ("sprint_on_foot", vec!["Shift".into()])], ..Duties::default() };
        assert_eq!([0x20, 0xA0, 0xA1, u16::from(W)].map(|key| own.tone(key)), [CapTone::Set, CapTone::Set, CapTone::Set, CapTone::Free]);
    }

    #[test]
    fn a_key_says_what_it_does_and_where() {
        let duties = usual();
        // (In whatever language: by the texts themselves.)
        assert_eq!(duties.lines(F.into()), [
            (t("look.key.place.foot").to_owned(), short("look.bind.enter_vehicle")),
            (t("look.key.place.wheel").to_owned(), short("look.bind.exit_vehicle")),
        ]);
        assert_eq!(duties.lines(b'3'.into()), [(t("look.key.place.foot").to_owned(), format("look.key.weapon_slot", &[&3]))]);
        assert_eq!(duties.lines(F2.into()), [(t("look.key.place.darner").to_owned(), t("look.bind.show_limits").to_owned())]);
        assert!(duties.lines(O.into()).is_empty());
        // Something of the player's own has a word for it.
        let own = Duties { truekeys: Some(truekeys::keys_in("[foot]\nO = MY_OWN\n")), ..Duties::default() };
        assert_eq!(own.lines(O.into()), [(t("look.key.place.game").to_owned(), t("look.keymap.own").to_owned())]);
    }

    #[test]
    fn what_keys_do_is_said_without_remarks_in_every_language() {
        let duties = usual();
        let mut texts: Vec<&str> = duties.truekeys.iter().flat_map(|keys| keys.values().flatten()).map(|does| does.text).collect();
        texts.sort_unstable();
        texts.dedup();
        assert!(texts.len() > 60);
        for key in texts {
            let all: Vec<_> = i18n::in_every(key).collect();
            assert!(!all.is_empty(), "{key} has no text");
            for name in all {
                let said = without_remarks(name, key.starts_with(AIRCRAFT));
                let bare = !said.is_empty() && (key == "look.key.pressure" || !said.contains(['(', ')', '\u{ff08}', '\u{ff09}']));
                assert!(bare && !(key.starts_with(AIRCRAFT) && said.contains([':', '\u{ff1a}'])), "{key}: {name:?} is {said:?}");
            }
        }
        assert_eq!(without_remarks("Aircraft: yaw left (X)", true), "Yaw left");
        assert_eq!(without_remarks("\u{8df3}\u{8dc3}\u{ff08}\u{6b65}\u{884c}\u{ff09}", false), "\u{8df3}\u{8dc3}");
    }

    #[test]
    fn a_click_and_a_key_give_a_key_another_place_and_another_change_can_follow_at_once() {
        let mut played = Played::new();
        played.click(F);
        assert!(played.map.waits());
        played.press(U);
        assert_eq!((played.done.as_slice(), played.map.waits()), (&[moved(F, U)][..], false));
        // It tells of the key that has it now.
        assert_eq!((played.map.at, played.says()), (played.at(U), format("look.keymap.traded", &[&"F", &"U"])));
        // The next one while U is still held: U is not taken for it, and the key is heard however soon it comes.
        played.click(W);
        played.step(Input::default());
        assert!(played.map.waits() && played.done.len() == 1);
        played.press(O);
        assert_eq!(played.done, [moved(F, U), moved(W, O)]);
        assert_eq!(played.says(), format("look.keymap.moved", &[&"W", &"O"]));
        // By clicks alone, and with a button at the mouse's side.
        played.click(F);
        played.click(O);
        played.click(F);
        played.step(Input { button: Some(0x05), ..Input::default() });
        assert_eq!(played.done[2..], [moved(F, O), moved(F, 0x05)]);
    }

    #[test]
    fn what_cannot_be_is_refused_and_nothing_is_written() {
        let mut played = Played::new();
        for still in [0x01, 0x02, ESC, O] {
            played.click(still);
            assert!(!played.map.waits(), "{still:#x}");
        }
        // Not a key of Darner's own, not the right button, and none the file has no name for; it goes on waiting, and takes the next.
        played.click(F);
        for (not, why) in [(F2, "look.keymap.in_use"), (0x02, "look.keymap.refused"), (0x76, "look.keymap.refused"), (0xAD, "look.keymap.refused")] {
            played.press(not);
            let name = truekeys::key_name(not.into());
            assert!(played.map.waits() && played.says().starts_with(&format(why, &[&name])), "{not:#x}: {}", played.says());
        }
        assert!(played.done.is_empty());
        played.press(U);
        assert_eq!(played.done, [moved(F, U)]);
        // What the disk says is said.
        played.fails = true;
        played.click(W);
        played.press(O);
        assert!(played.map.waits() && played.says().contains("no room on the disk") && played.done.len() == 1);
        // Mouse and keyboard are off.
        let mut played = Played { live: false, ..Played::new() };
        played.click(F);
        assert_eq!((played.map.waits(), played.says()), (false, t("look.bind.needs_mnk").to_owned()));
    }

    #[test]
    fn a_change_can_be_left() {
        let mut played = Played::new();
        for leaves in [Input { fresh: &[ESC], act: BACK, ..Input::default() }, Input { fresh: &[F], ..Input::default() }, Input { click: Some(dmenu::Hit::Tab(0)), ..Input::default() }, Input { act: BACK, by_pad: true, ..Input::default() }] {
            played.click(F);
            assert!(played.map.waits());
            assert!(played.step(leaves), "{leaves:?}");
            assert!(!played.map.waits() && played.map.at == played.at(F));
        }
        assert!(played.done.is_empty());
        // Then the same is nothing to the picture: it is the menu's.
        assert!(!played.step(Input { fresh: &[ESC], act: BACK, ..Input::default() }));
        assert!(!played.step(Input { click: Some(dmenu::Hit::Tab(0)), ..Input::default() }));
    }

    #[test]
    fn darners_own_hotkeys_move_in_darners_files() {
        let mut played = Played::new();
        played.click(F2);
        played.press(W);
        assert!(played.map.waits() && played.done.is_empty());
        played.press(F5);
        assert_eq!(played.done, [Trade::Rows("F2".into(), "F5".into())]);
        // With Darner's own controls all of them are there, and Shift is both.
        let rows = vec![("jump_on_foot", vec!["Space".into()]), ("sprint_on_foot", vec!["Shift".into()])];
        let mut played = Played { duties: Duties { rows, ..Duties::default() }, ..Played::new() };
        played.click(0xA1);
        played.press(0x20);
        assert_eq!(played.done, [Trade::Rows("Shift".into(), "Space".into())]);
    }

    #[test]
    fn the_trainers_hotkeys_have_a_colour_of_their_own() {
        let duties = with_hotkeys();
        // (F is the game's still, with a mark.)
        assert_eq!([b'1', b'2', O, F, b'3', F5].map(|key| duties.tone(key.into())), [CapTone::Trainer, CapTone::Trainer, CapTone::Trainer, CapTone::Set, CapTone::Set, CapTone::Free]);
        let map = KeyMap::of(false, picture(false, false));
        let marked = |duties: &Duties| map.view(duties).caps.into_iter().filter(|cap| cap.hotkey).map(|cap| cap.label).collect::<Vec<_>>();
        assert_eq!(marked(&duties), ["F"]);
        assert!(map.view(&duties).legend.iter().any(|(tone, _)| *tone == CapTone::Trainer));
        // What it does for the trainer comes first, with what is held for it, and then what the game has on it.
        let trainer = |what: String| (t("look.tab.trainer").to_owned(), what);
        assert_eq!(duties.lines(O.into()), [trainer(trainer::label(option("clear_wanted")))]);
        assert_eq!(duties.lines(b'1'.into())[0], trainer(trainer::label(option("heal"))));
        assert_eq!(duties.lines(b'1'.into())[1..], usual().lines(b'1'.into()));
        assert_eq!(duties.lines(F.into())[0], trainer(format!("{} (Ctrl+F)", trainer::label(option("invincible")))));
        // And that the game hears nothing of the key, where that is so.
        let says = |key: u8| {
            let mut played = Played { duties: with_hotkeys(), ..Played::new() };
            played.step(Input { over: Some(played.at(key)), ..Input::default() });
            played.says()
        };
        assert_eq!([b'1', O, F].map(|key| says(key).contains(t("look.keymap.trainer_takes"))), [true, false, false]);
        // Without a trainer nothing is said of one.
        let none = Duties { trainer: None, ..usual() };
        assert!(map.view(&none).legend.iter().all(|(tone, _)| *tone != CapTone::Trainer) && marked(&none).is_empty());
    }

    #[test]
    fn a_hotkey_of_the_trainers_goes_to_another_key_and_the_games_stays() {
        let mut played = Played { duties: with_hotkeys(), ..Played::new() };
        let to = |name, hotkey: u16| (option(name), hotkey);
        played.click(b'1');
        assert!(played.says().starts_with(&format("look.keymap.trainer_press", &[&"1"])));
        played.press(F5);
        assert_eq!(played.done, [Trade::Trainer(vec![to("heal", F5.into())])]);
        assert_eq!(played.says(), format("look.keymap.trainer_moved", &[&"1", &"F5"]));
        // Two hotkeys trade places, also where the game has both keys: it had neither before.
        played.click(b'1');
        played.click(b'2');
        assert_eq!(played.done[1..], [Trade::Trainer(vec![to("heal", b'2'.into()), to("noclip", b'1'.into())])]);
        assert_eq!(played.says(), format("look.keymap.trainer_traded", &[&"1", &"2"]));
        // Of a key with both the game's goes first. The same key again is for the other, and once more for neither.
        played.click(F);
        assert!(played.says().ends_with(&format("look.keymap.again_trainer", &[&"F"])));
        played.click(F);
        assert_eq!(played.says(), format("look.keymap.trainer_press", &[&"F"]));
        played.click(F);
        assert!(!played.map.waits() && played.done.len() == 2);
        played.click(F);
        played.press(F);
        played.press(W);
        assert_eq!(played.done[2..], [Trade::Trainer(vec![to("invincible", options::CTRL | u16::from(W))])], "with Ctrl it takes nothing from the game");
        played.click(F);
        played.press(U);
        assert_eq!(played.done[3..], [moved(F, U)]);
        // Of one the trainer has for itself the trainer's goes first, and then the game's.
        played.click(b'2');
        assert!(played.says().ends_with(&format("look.keymap.again_game", &[&"2"])));
        played.click(b'2');
        played.press(F5);
        assert_eq!(played.done[4..], [moved(b'2', F5)]);
        // It needs no mouse and keyboard in the game.
        let mut played = Played { duties: with_hotkeys(), live: false, ..Played::new() };
        played.click(F);
        assert_eq!(played.says(), format("look.keymap.trainer_press", &[&"F"]));
    }

    #[test]
    fn no_key_is_given_to_the_trainer_and_the_game() {
        let mut played = Played { duties: with_hotkeys(), ..Played::new() };
        played.click(O);
        for (not, why) in [(W, "look.keymap.in_use"), (F2, "look.keymap.in_use"), (0xA0, "look.keymap.refused"), (0x02, "look.keymap.refused"), (0x70, "look.keymap.refused")] {
            played.press(not);
            let name = truekeys::key_name(not.into());
            assert!(played.map.waits() && played.says().starts_with(&format(why, &[&name])), "{not:#x}: {}", played.says());
        }
        // (In 1's place the game would lose O's for clear_wanted, which it does not have: 1 is the trainer's already.)
        played.press(b'1');
        assert_eq!(played.done, [Trade::Trainer(vec![(option("clear_wanted"), b'1'.into()), (option("heal"), O.into())])]);
        // The game's do not go where the trainer would take them: to a key of its own, or for another to one it leaves.
        played.click(W);
        played.press(O);
        assert!(played.map.waits() && played.says().starts_with(&format("look.keymap.in_use", &[&"O"])));
        played.press(ESC);
        played.click(b'1');
        played.click(b'1');
        played.press(W);
        assert!(played.map.waits() && played.says().starts_with(&format("look.keymap.in_use", &[&"W"])));
        assert_eq!(played.done.len(), 1);
    }

    #[test]
    fn a_pad_and_the_arrows_go_from_key_to_key() {
        let mut played = Played::new();
        let go = |played: &mut Played, act| {
            played.step(Input { act, by_pad: true, ..Input::default() });
            played.map.keys[played.map.at].name.clone()
        };
        assert_eq!([RIGHT, DOWN, LEFT, UP, UP].map(|act| go(&mut played, act)), ["E", "D", "S", "W", "2"]);
        // Past the uppermost and the lowest there is none, which the menu is told: it goes on from there.
        for (key, act) in [(ESC, UP), (0x20, DOWN)] {
            played.map.at = played.at(key);
            assert!(!played.step(Input { act, ..Input::default() }) && played.map.at == played.at(key));
        }
        // Every key can be come to.
        let mut seen = std::collections::BTreeSet::from([played.map.at]);
        let mut open: Vec<usize> = seen.iter().copied().collect();
        while let Some(at) = open.pop() {
            for act in [UP, DOWN, LEFT, RIGHT] {
                played.map.at = at;
                go(&mut played, act);
                if seen.insert(played.map.at) {
                    open.push(played.map.at);
                }
            }
        }
        assert_eq!(seen.len(), played.map.keys.len());
        // A picks the key, and the one it goes to.
        played.map.at = played.at(F);
        for act in [CONFIRM, RIGHT, CONFIRM] {
            played.step(Input { act, by_pad: true, ..Input::default() });
        }
        assert_eq!(played.done, [moved(F, b'G')]);
    }

    #[test]
    fn the_mouse_over_a_key_tells_of_it() {
        let mut played = Played::new();
        let over = Some(played.at(F));
        assert!(played.step(Input { over, ..Input::default() }));
        assert_eq!(played.map.view(&played.duties).name, "F");
        assert!(!played.step(Input { over, ..Input::default() }));
    }
}
