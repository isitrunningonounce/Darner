//! A pad's buttons bound anew, and macros: the `[controller]` section of `settings.ini`, as Darner keeps it (its `bindings.rs`).
//!
//! ```ini
//! [controller]
//! bind_paddle_r1 = menu          ; as F1
//! bind_paddle_l1 = stats_panel   ; the figures
//! bind_paddle_r2 = macro_1
//! bind_paddle_l2 = pad:a         ; acts as A
//! bind_misc      = none          ; does nothing
//! bind_create_x  = screenshot    ; Create held, then Square
//! macro_1 = lb 400, lb+rs_right 300, wait 100, a
//! ```
//!
//! `bind_<button>` is what a button does ([`Action`]), `bind_<modifier>_<button>` what it does while another is held ([`MODIFIERS`]). A bound
//! button, and the one held with it, is kept from the game until it is let go. Create or View with Options and with the touchpad are taken
//! ([`refusal`]): they open the menu and change to first or third person.
//!
//! A macro is steps split by `,`: `<buttons> [<ms> | hold]`, buttons joined by `+`, the sticks as `ls_up` or `rs_left`; `wait <ms>`. Without a time
//! it is a tap; `hold` lasts until the button that began the macro is let go.
//!
//! While the menu is open only `menu` counts: the menu reads the other buttons as they are.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, PoisonError, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

use crate::Asked;
use crate::hotkeys::{self, CREATE, GUIDE, LT, MISC, PADDLE_L1, PADDLE_L2, PADDLE_R1, PADDLE_R2, RT, TOUCHPAD};
use crate::pad::{A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER, RIGHT_STICK, UP, VIEW, X, Y};

/// How many macros there are (`macro_1` to `macro_4`).
pub const MACROS: usize = 4;
/// A tap: how long the buttons are down, then up.
const TAP_DOWN: u32 = 80;
const TAP_UP: u32 = 40;
/// Bounds on a macro: steps (taps count twice), one step's time, and all of them.
const MAX_STEPS: usize = 64;
const MAX_STEP_MS: u32 = 10_000;
const MAX_TOTAL_MS: u32 = 30_000;

/// A button that can be bound: its key in `settings.ini` (`bind_<key>`), and
/// its bit as the pads give it ([`hotkeys::held`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadButton {
    pub key: &'static str,
    pub bit: u32,
}

const fn button(key: &'static str, bit: u32) -> PadButton {
    PadButton { key, bit }
}

/// Every button that can be bound, in the menu's order: the console pad's, then
/// the PlayStation pads' Create and touchpad, then the extra ones.
pub const BUTTONS: [PadButton; 24] = [
    button("a", A),
    button("b", B),
    button("x", X),
    button("y", Y),
    button("lb", LEFT_SHOULDER),
    button("rb", RIGHT_SHOULDER),
    button("lt", LT),
    button("rt", RT),
    button("ls", LEFT_STICK),
    button("rs", RIGHT_STICK),
    button("view", VIEW),
    button("menu", MENU),
    button("up", UP),
    button("down", DOWN),
    button("left", LEFT),
    button("right", RIGHT),
    button("create", CREATE),
    button("touchpad", TOUCHPAD),
    button("guide", GUIDE),
    button("misc", MISC),
    button("paddle_r1", PADDLE_R1),
    button("paddle_l1", PADDLE_L1),
    button("paddle_r2", PADDLE_R2),
    button("paddle_l2", PADDLE_L2),
];

/// The game's buttons a binding can stand for (`pad:<key>`) and a macro can
/// press: [`BUTTONS`]' first sixteen.
pub const REMAPS: &[PadButton] = BUTTONS.split_at(16).0;

/// A button's index in [`BUTTONS`] by its key or another name players use.
pub fn button_index(name: &str) -> Option<usize> {
    let key = match name.trim().to_ascii_lowercase().as_str() {
        "a" | "cross" => "a",
        "b" | "circle" => "b",
        "x" | "square" => "x",
        "y" | "triangle" => "y",
        "lb" | "l1" => "lb",
        "rb" | "r1" => "rb",
        "lt" | "l2" => "lt",
        "rt" | "r2" => "rt",
        "ls" | "l3" => "ls",
        "rs" | "r3" => "rs",
        "view" | "select" | "back" => "view",
        "menu" | "start" | "options" => "menu",
        "up" => "up",
        "down" => "down",
        "left" => "left",
        "right" => "right",
        "create" | "share" => "create",
        "touchpad" | "touch" => "touchpad",
        "guide" | "ps" | "home" | "xbox" => "guide",
        "misc" | "mute" | "mic" | "capture" => "misc",
        // Xbox Elite: P1 upper right, P2 lower right, P3 upper left, P4 lower left.
        "paddle_r1" | "p1" => "paddle_r1",
        "paddle_l1" | "p3" => "paddle_l1",
        "paddle_r2" | "p2" => "paddle_r2",
        "paddle_l2" | "p4" => "paddle_l2",
        _ => return None,
    };
    BUTTONS.iter().position(|b| b.key == key)
}

/// The name of an option of the trainer's, which stays for good: there are few, and each is kept once.
fn option(name: &str) -> Option<&'static str> {
    static KNOWN: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let name = name.trim();
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    Some(known.get(name).copied().unwrap_or_else(|| {
        let name: &'static str = name.to_owned().leak();
        known.insert(name);
        name
    }))
}

/// What a bound button does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    /// Unbound: what it did before.
    #[default]
    Title,
    /// Nothing: kept from the game.
    Off,
    /// Opens or closes the menu (as F1).
    Menu,
    /// Shows or hides the F3 panel (as F3).
    StatsPanel,
    /// First / third person (as F7).
    FirstPerson,
    /// Saves a screenshot, as the screenshot key.
    Screenshot,
    /// Plays a macro (0 to [`MACROS`] - 1) on its press.
    Macro(usize),
    /// Acts as one of the game's buttons ([`REMAPS`], by its bit).
    Pad(u32),
    /// Runs one of the trainer's options, by its name, on its press.
    Trainer(&'static str),
}

impl Action {
    /// As `settings.ini` keeps it.
    pub fn text(self) -> String {
        match self {
            Action::Title => "default".to_owned(),
            Action::Off => "none".to_owned(),
            Action::Menu => "menu".to_owned(),
            Action::StatsPanel => "stats_panel".to_owned(),
            Action::FirstPerson => "first_person".to_owned(),
            Action::Screenshot => "screenshot".to_owned(),
            Action::Macro(m) => format!("macro_{}", m + 1),
            Action::Pad(bit) => {
                format!("pad:{}", REMAPS.iter().find(|b| b.bit == bit).map_or("?", |b| b.key))
            }
            Action::Trainer(option) => format!("trainer:{option}"),
        }
    }

    /// One written in `settings.ini` (any case, `-` or `_`).
    pub fn parse(text: &str) -> Option<Action> {
        let t = text.trim().to_ascii_lowercase().replace('-', "_");
        Some(match t.as_str() {
            "" | "default" | "title" => Action::Title,
            "none" | "off" | "disabled" => Action::Off,
            "menu" | "f1" | "settings" => Action::Menu,
            "stats_panel" | "stats" | "panel" | "f3" => Action::StatsPanel,
            "first_person" | "firstperson" | "f7" => Action::FirstPerson,
            "screenshot" | "screen_shot" | "photo" => Action::Screenshot,
            _ => {
                if let Some(n) = t.strip_prefix("macro_").or_else(|| t.strip_prefix("macro")) {
                    let n: usize = n.parse().ok()?;
                    return (1..=MACROS).contains(&n).then_some(Action::Macro(n - 1));
                }
                if let Some(key) = t.strip_prefix("trainer:") {
                    return option(key).map(Action::Trainer);
                }
                let name = t.strip_prefix("pad:").or_else(|| t.strip_prefix("pad_"))?;
                let i = button_index(name)?;
                return (i < REMAPS.len()).then_some(Action::Pad(BUTTONS[i].bit));
            }
        })
    }
}

/// Every action a menu offers for a button, in its order.
pub static ACTIONS: LazyLock<Vec<Action>> = LazyLock::new(|| {
    let mut all = vec![Action::Title, Action::Off, Action::Menu, Action::StatsPanel, Action::FirstPerson, Action::Screenshot];
    all.extend((0..MACROS).map(Action::Macro));
    all.extend(REMAPS.iter().map(|b| Action::Pad(b.bit)));
    all
});

/// The buttons a combination is held with, as [`BUTTONS`]' indexes, and the
/// names `settings.ini` takes for each (`bind_<name>_<button>`, the first is
/// written): Create (PlayStation pads only), View (on PlayStation pads the
/// touchpad's click), L3, R3.
pub const MODIFIERS: [(usize, &[&str]); 4] =
    [(16, &["create", "share"]), (10, &["view", "select", "back"]), (8, &["ls", "l3"]), (9, &["rs", "r3"])];

/// The buttons a lone press of binds (no modifier): the ones the game has no use for.
const ALONE: u32 = GUIDE | MISC | PADDLE_R1 | PADDLE_L1 | PADDLE_R2 | PADDLE_L2;

/// A pad combination: a modifier ([`MODIFIERS`]' index) held, then a button
/// ([`BUTTONS`]' index); or, with no modifier, a lone extra button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    pub modifier: Option<usize>,
    pub button: usize,
}

impl Combo {
    /// Its `settings.ini` key: `bind_<modifier>_<button>`, or `bind_<button>`.
    pub fn key(self) -> String {
        match self.modifier {
            Some(m) => format!("bind_{}_{}", MODIFIERS[m].1[0], BUTTONS[self.button].key),
            None => format!("bind_{}", BUTTONS[self.button].key),
        }
    }

    /// As shown: `CREATE + CIRCLE`, `VIEW + B`, `PADDLE R1`.
    pub fn shown(self, playstation: bool) -> String {
        let name = |b: usize| short_name(b, playstation);
        match self.modifier {
            Some(m) => format!("{} + {}", name(MODIFIERS[m].0), name(self.button)),
            None => name(self.button).to_owned(),
        }
    }
}

/// A button's short name, as the pad in hand prints it.
pub fn short_name(b: usize, playstation: bool) -> &'static str {
    const XBOX: [&str; 24] = [
        "A", "B", "X", "Y", "LB", "RB", "LT", "RT", "L3", "R3", "VIEW", "MENU", "UP", "DOWN", "LEFT", "RIGHT", "CREATE",
        "TOUCHPAD", "GUIDE", "SHARE", "PADDLE R1", "PADDLE L1", "PADDLE R2", "PADDLE L2",
    ];
    const PLAYSTATION: [&str; 24] = [
        "CROSS", "CIRCLE", "SQUARE", "TRIANGLE", "L1", "R1", "L2", "R2", "L3", "R3", "TOUCHPAD", "OPTIONS", "UP", "DOWN",
        "LEFT", "RIGHT", "CREATE", "TOUCHPAD", "PS", "MUTE", "BACK R", "BACK L", "FN R", "FN L",
    ];
    (if playstation { PLAYSTATION } else { XBOX }).get(b).copied().unwrap_or("?")
}

/// Why `c` cannot be bound or none.
pub fn refusal(c: Combo) -> Option<&'static str> {
    let bit = BUTTONS.get(c.button)?.bit;
    match c.modifier {
        None if bit & ALONE == 0 => Some("This button needs one that is held with it: Create, View, L3 or R3."),
        None => None,
        Some(m) => {
            let modifier = BUTTONS[MODIFIERS[m].0].bit;
            let taken = modifier == CREATE || modifier == VIEW;
            if taken && bit == MENU {
                Some("This combination opens the menu.")
            } else if bit == TOUCHPAD || (taken && (bit == CREATE || bit == VIEW)) {
                Some("This combination changes between first and third person.")
            } else if MODIFIERS.iter().any(|&(i, _)| i == c.button) {
                Some("Only one button can be held with it.")
            } else {
                None
            }
        }
    }
}

/// The combination a `bind_*` key names, if it is one.
fn combo_of_key(key: &str) -> Option<Combo> {
    let name = key.strip_prefix("bind_")?;
    for (m, (_, names)) in MODIFIERS.iter().enumerate() {
        for n in *names {
            if let Some(button) = name.strip_prefix(n).and_then(|r| r.strip_prefix('_').or_else(|| r.strip_prefix('+'))) {
                return Some(Combo { modifier: Some(m), button: button_index(button)? });
            }
        }
    }
    None
}

/// What a step of a macro (or a binding to a game button) presses.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Press {
    buttons: u32,
    left_trigger: bool,
    right_trigger: bool,
    /// The sticks pushed fully: x and y, -1, 0 or 1 (up positive).
    left: (i8, i8),
    right: (i8, i8),
}

impl Press {
    /// One of the game's buttons ([`REMAPS`]), the triggers as a full pull.
    fn of(bit: u32) -> Press {
        match bit {
            LT => Press { left_trigger: true, ..Press::default() },
            RT => Press { right_trigger: true, ..Press::default() },
            bit => Press { buttons: bit, ..Press::default() },
        }
    }

    fn join(self, other: Press) -> Press {
        let either = |a: (i8, i8), b: (i8, i8)| (if b.0 != 0 { b.0 } else { a.0 }, if b.1 != 0 { b.1 } else { a.1 });
        Press {
            buttons: self.buttons | other.buttons,
            left_trigger: self.left_trigger || other.left_trigger,
            right_trigger: self.right_trigger || other.right_trigger,
            left: either(self.left, other.left),
            right: either(self.right, other.right),
        }
    }

    /// One name of a macro's step.
    fn named(name: &str) -> Option<Press> {
        let stick = |dir: &str| match dir {
            "up" => Some((0, 1)),
            "down" => Some((0, -1)),
            "left" => Some((-1, 0)),
            "right" => Some((1, 0)),
            _ => None,
        };
        if let Some(dir) = name.strip_prefix("ls_") {
            return Some(Press { left: stick(dir)?, ..Press::default() });
        }
        if let Some(dir) = name.strip_prefix("rs_") {
            return Some(Press { right: stick(dir)?, ..Press::default() });
        }
        let i = button_index(name)?;
        (i < REMAPS.len()).then(|| Press::of(BUTTONS[i].bit))
    }

    /// Put on a pad's reading: buttons added, triggers and sticks set.
    fn onto(&self, pad: &mut PadState) {
        pad.buttons |= self.buttons;
        if self.left_trigger {
            pad.left_trigger = 1.0;
        }
        if self.right_trigger {
            pad.right_trigger = 1.0;
        }
        for (v, at) in [(self.left.0, &mut pad.left_x), (self.left.1, &mut pad.left_y), (self.right.0, &mut pad.right_x), (self.right.1, &mut pad.right_y)] {
            if v != 0 {
                *at = f32::from(v);
            }
        }
    }
}

/// How long a step lasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Length {
    Ms(u32),
    /// Until the button that started the macro is let go.
    Hold,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Step {
    press: Press,
    length: Length,
}

/// A macro: its steps in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Macro {
    steps: Vec<Step>,
}

impl Macro {
    /// How long it plays, `hold` steps not counted.
    fn total_ms(&self) -> u32 {
        self.steps.iter().map(|s| if let Length::Ms(ms) = s.length { ms } else { 0 }).sum()
    }
}

/// A step's time: `250`, `250ms`, `1.5s`.
fn parse_ms(text: &str) -> Option<u32> {
    let ms = if let Some(n) = text.strip_suffix("ms") {
        n.trim().parse::<f64>().ok()?
    } else if let Some(n) = text.strip_suffix('s') {
        n.trim().parse::<f64>().ok()? * 1000.0
    } else {
        text.parse::<f64>().ok()?
    };
    (ms.is_finite() && ms >= 1.0 && ms <= f64::from(MAX_STEP_MS)).then(|| ms.round() as u32)
}

/// A macro as `settings.ini` writes it (module comment), or why not.
pub fn parse_macro(text: &str) -> Result<Macro, String> {
    let mut steps = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let lower = part.to_ascii_lowercase();
        let mut words = lower.split_whitespace();
        let what = words.next().unwrap_or_default();
        let length = match (words.next(), words.next()) {
            (None, _) => None,
            (Some("hold"), None) => Some(Length::Hold),
            (Some(t), None) => Some(Length::Ms(parse_ms(t).ok_or_else(|| {
                format!("`{part}`: `{t}` is no time (1 to {MAX_STEP_MS} ms, or hold)")
            })?)),
            (Some(_), Some(_)) => return Err(format!("`{part}`: one time at most")),
        };
        if what == "wait" {
            match length {
                Some(Length::Ms(ms)) => steps.push(Step { press: Press::default(), length: Length::Ms(ms) }),
                _ => return Err(format!("`{part}`: wait needs a time in ms")),
            }
            continue;
        }
        let mut press = Press::default();
        for name in what.split('+') {
            press = press.join(Press::named(name).ok_or_else(|| format!("`{part}`: `{name}` is no game button"))?);
        }
        match length {
            Some(length) => steps.push(Step { press, length }),
            None => {
                steps.push(Step { press, length: Length::Ms(TAP_DOWN) });
                steps.push(Step { press: Press::default(), length: Length::Ms(TAP_UP) });
            }
        }
    }
    let m = Macro { steps };
    if m.steps.is_empty() {
        return Err("no steps".to_owned());
    }
    if m.steps.len() > MAX_STEPS {
        return Err(format!("{} steps, {MAX_STEPS} at most (a tap is two)", m.steps.len()));
    }
    if m.total_ms() > MAX_TOTAL_MS {
        return Err(format!("{} ms long, {MAX_TOTAL_MS} at most", m.total_ms()));
    }
    Ok(m)
}

/// The bindings and macros in force.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    binds: [Action; BUTTONS.len()],
    /// A modifier ([`MODIFIERS`]' index) held, then the button ([`BUTTONS`]' index).
    chords: [[Action; BUTTONS.len()]; MODIFIERS.len()],
    macros: [Option<Macro>; MACROS],
    /// The macros as written (shown in the menu), parsed or not.
    macro_text: [String; MACROS],
}

impl Config {
    fn any(&self) -> bool {
        self.binds.iter().chain(self.chords.iter().flatten()).any(|&a| a != Action::Title)
    }
}

/// Whether a `settings.ini` key is one of the bindings' (`bind_*`, `macro_*`).
pub fn is_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.starts_with("bind_") || k.starts_with("macro_")
}

/// Whether `key = value` is one entry the bindings take as it stands (a known button, chord or
/// macro and a value it reads): what an export of the settings carries and an import takes.
pub fn entry_ok(key: &str, value: &str) -> bool {
    is_key(key) && parse_config([(key, value)]).1.is_empty()
}

/// The `settings.ini` key of [`BUTTONS`]' `i`.
pub fn key_of(i: usize) -> String {
    format!("bind_{}", BUTTONS[i].key)
}

/// The config in `entries` (`settings.ini`'s `key = value`, the last of a
/// key counts), and a warning for each entry left out.
pub fn parse_config<'a>(entries: impl IntoIterator<Item = (&'a str, &'a str)>) -> (Config, Vec<String>) {
    let mut config = Config::default();
    let mut warnings = Vec::new();
    for (key, value) in entries {
        let k = key.trim().to_ascii_lowercase();
        if let Some(c) = combo_of_key(&k).filter(|c| c.modifier.is_some()) {
            let m = c.modifier.unwrap_or(0);
            match (refusal(c), Action::parse(value)) {
                (Some(_), _) => warnings.push(format!("{key}: that combination is taken or cannot be held")),
                (None, Some(action)) => config.chords[m][c.button] = action,
                (None, None) => warnings.push(format!("{key}: `{value}` is no action")),
            }
        } else if let Some(name) = k.strip_prefix("bind_") {
            match (button_index(name), Action::parse(value)) {
                (Some(i), Some(action)) => config.binds[i] = action,
                (None, _) => warnings.push(format!("{key}: `{name}` is no button")),
                (_, None) => warnings.push(format!("{key}: `{value}` is no action")),
            }
        } else if let Some(n) = k.strip_prefix("macro_") {
            match n.parse::<usize>().ok().filter(|n| (1..=MACROS).contains(n)) {
                Some(n) => {
                    config.macro_text[n - 1] = value.trim().to_owned();
                    config.macros[n - 1] = if value.trim().is_empty() {
                        None
                    } else {
                        match parse_macro(value) {
                            Ok(m) => Some(m),
                            Err(why) => {
                                warnings.push(format!("{key}: {why}"));
                                None
                            }
                        }
                    };
                }
                None => warnings.push(format!("{key}: macros are macro_1 to macro_{MACROS}")),
            }
        }
    }
    (config, warnings)
}

/// A macro playing on a pad.
#[derive(Clone, Copy, Debug)]
struct Playing {
    which: usize,
    /// The bound button that started it (a `hold` step waits on it).
    source: u32,
    step: usize,
    /// When the step began.
    since: Instant,
}

impl Playing {
    /// What the macro presses at `now`, `None` once it is over. A step ends
    /// where its time ends, not at the reading that saw it, so the time between readings
    /// does not add up over the steps.
    fn at(&mut self, m: &Macro, held: u32, now: Instant) -> Option<Press> {
        loop {
            let step = m.steps.get(self.step)?;
            let ended = match step.length {
                Length::Ms(ms) => {
                    let end = self.since + Duration::from_millis(u64::from(ms));
                    (now >= end).then_some(end)
                }
                Length::Hold => (held & self.source == 0).then_some(now),
            };
            let Some(end) = ended else { return Some(step.press) };
            self.since = end;
            self.step += 1;
        }
    }
}

/// The buttons as they were in the reading before, and what goes on.
#[derive(Default)]
pub(crate) struct Router {
    before: u32,
    playing: Option<Playing>,
    /// By modifier: the buttons of combinations that were pressed and are still held.
    latched: [u32; MODIFIERS.len()],
}

/// A held bound button in one reading.
struct Held<'a> {
    config: &'a Config,
    now: Instant,
    asked: &'a mut Vec<Asked>,
    add: Press,
}

impl Held<'_> {
    /// `pressed`: it went down in this reading.
    fn act(&mut self, action: Action, bit: u32, pressed: bool, playing: &mut Option<Playing>) {
        let asks = match action {
            Action::Pad(b) => {
                self.add = self.add.join(Press::of(b));
                return;
            }
            Action::Macro(which) => {
                if pressed && playing.is_none() && self.config.macros[which].is_some() {
                    *playing = Some(Playing { which, source: bit, step: 0, since: self.now });
                }
                return;
            }
            Action::Title | Action::Off => return,
            Action::Menu => Asked::Menu,
            Action::StatsPanel => Asked::Figures,
            Action::FirstPerson => Asked::FirstPerson,
            Action::Screenshot => Asked::Screenshot,
            Action::Trainer(option) => Asked::Trainer(option),
        };
        if pressed {
            self.asked.push(asks);
        }
    }
}

impl Router {
    /// One reading of the pad: the bound buttons are taken out, and what they stand for put in.
    fn step(&mut self, config: &Config, pad: &mut PadState, menu_open: bool, now: Instant, asked: &mut Vec<Asked>) {
        let held = hotkeys::held(pad);
        let new = held & !std::mem::replace(&mut self.before, held);
        if menu_open {
            // The menu reads the pad: no macro plays on.
            *self = Self { before: held, ..Self::default() };
            for (b, _) in BUTTONS.iter().zip(&config.binds).filter(|(b, a)| **a == Action::Menu && held & b.bit != 0) {
                take(pad, b.bit);
                if new & b.bit != 0 {
                    asked.push(Asked::Menu);
                }
            }
            return;
        }
        let mut on = Held { config, now, asked, add: Press::default() };
        // A button pressed while a modifier is held is the combination's until it is let go (the modifier may go first).
        let mut chorded = 0;
        for (m, &(mi, _)) in MODIFIERS.iter().enumerate() {
            let modifier = BUTTONS[mi].bit;
            let mut latched = 0;
            for (b, &action) in BUTTONS.iter().zip(&config.chords[m]) {
                if action == Action::Title || held & b.bit == 0 || chorded & b.bit != 0 {
                    continue;
                }
                let pressed = held & modifier != 0 && new & b.bit != 0;
                if !pressed && self.latched[m] & b.bit == 0 {
                    continue;
                }
                latched |= b.bit;
                take(pad, b.bit);
                on.act(action, b.bit, pressed, &mut self.playing);
            }
            self.latched[m] = latched;
            chorded |= latched;
            if latched != 0 && held & modifier != 0 {
                take(pad, modifier);
                chorded |= modifier;
            }
        }
        for (b, &action) in BUTTONS.iter().zip(&config.binds) {
            if action != Action::Title && held & b.bit != 0 && chorded & b.bit == 0 {
                take(pad, b.bit);
                on.act(action, b.bit, new & b.bit != 0, &mut self.playing);
            }
        }
        let mut add = on.add;
        if let Some(p) = &mut self.playing {
            match config.macros[p.which].as_ref().and_then(|m| p.at(m, held, now)) {
                Some(press) => add = add.join(press),
                None => self.playing = None,
            }
        }
        add.onto(pad);
    }

    /// One reading of the pad, by the bindings in force.
    pub(crate) fn turn(&mut self, pad: &mut PadState, menu_open: bool, now: Instant, asked: &mut Vec<Asked>) {
        RAW.store(hotkeys::held(pad), Relaxed);
        if ANY.load(Relaxed) && !FINDING.load(Relaxed) {
            self.step(&config(), pad, menu_open, now, asked);
        } else {
            *self = Self { before: hotkeys::held(pad), ..Self::default() };
        }
    }
}

/// Takes a held bound button from what the game sees: the touchpad with the View or Menu its click gives, a trigger's pull.
fn take(pad: &mut PadState, bit: u32) {
    match bit {
        LT => pad.left_trigger = 0.0,
        RT => pad.right_trigger = 0.0,
        TOUCHPAD => pad.buttons &= !(TOUCHPAD | VIEW | MENU),
        bit => pad.buttons &= !bit,
    }
}

static CONFIG: LazyLock<RwLock<Config>> = LazyLock::new(RwLock::default);
/// Some button is bound.
static ANY: AtomicBool = AtomicBool::new(false);
/// A menu waits for a button, to find its line: no binding counts.
static FINDING: AtomicBool = AtomicBool::new(false);
/// The buttons as they were held last, before the bindings.
static RAW: AtomicU32 = AtomicU32::new(0);

fn config() -> RwLockReadGuard<'static, Config> {
    CONFIG.read().unwrap_or_else(PoisonError::into_inner)
}

fn change(what: impl FnOnce(&mut Config)) {
    let mut config = CONFIG.write().unwrap_or_else(PoisonError::into_inner);
    what(&mut config);
    ANY.store(config.any(), Relaxed);
}

impl Config {
    fn at(&self, c: Combo) -> Action {
        let row = c.modifier.map_or(&self.binds, |m| &self.chords[m]);
        row.get(c.button).copied().unwrap_or_default()
    }

    /// Every combination that does `action`, the buttons alone first.
    fn combos_of(&self, action: Action) -> Vec<Combo> {
        combos().filter(|&c| self.at(c) == action).collect()
    }
}

/// The bindings and macros of `settings.ini` count from now on; what is left out of them is in the log.
pub fn load<'a>(entries: impl IntoIterator<Item = (&'a str, &'a str)>) {
    let (new, warnings) = parse_config(entries);
    for warning in &warnings {
        tracing::warn!("settings: [controller] {warning}, left out");
    }
    let bound: Vec<_> = bound(&new).into_iter().map(|(c, action)| format!("{} = {}", c.key(), action.text())).collect();
    if !bound.is_empty() {
        tracing::info!("input: the pad's buttons bound anew: {}", bound.join(", "));
    }
    change(|config| *config = new);
}

/// Every button alone, and then with each that can be held with it.
fn combos() -> impl Iterator<Item = Combo> {
    let modifiers = std::iter::once(None).chain((0..MODIFIERS.len()).map(Some));
    modifiers.flat_map(|modifier| (0..BUTTONS.len()).map(move |button| Combo { modifier, button }))
}

fn bound(config: &Config) -> Vec<(Combo, Action)> {
    combos().map(|c| (c, config.at(c))).filter(|&(_, action)| action != Action::Title).collect()
}

/// Everything that is bound now, the buttons alone first.
pub fn all_bound() -> Vec<(Combo, Action)> {
    bound(&config())
}

/// What a combination does now.
pub fn bound_at(c: Combo) -> Action {
    config().at(c)
}

/// Every combination that does `action`.
pub fn combos_of(action: Action) -> Vec<Combo> {
    config().combos_of(action)
}

/// It does `action` from now on. (Whoever calls this writes [`Combo::key`] and [`Action::text`] into the file.)
pub fn set(c: Combo, action: Action) {
    change(|config| {
        let row = c.modifier.map_or(&mut config.binds, |m| &mut config.chords[m]);
        if let Some(at) = row.get_mut(c.button) {
            *at = action;
        }
    });
}

/// Macro `m` (from 0) as it is written, and whether it can be played.
pub fn macro_text(m: usize) -> Option<(String, bool)> {
    let config = config();
    let text = config.macro_text.get(m)?;
    (!text.is_empty()).then(|| (text.clone(), config.macros[m].is_some()))
}

/// Macro `m` is `text` from now on, nothing if that is empty. An error says what is wrong with it, and then the one before stays.
pub fn set_macro(m: usize, text: &str) -> Result<(), String> {
    let text = text.trim();
    let new = if text.is_empty() { None } else { Some(parse_macro(text)?) };
    if m >= MACROS {
        return Err(format!("macros are macro_1 to macro_{MACROS}"));
    }
    change(|config| (config.macros[m], config.macro_text[m]) = (new, text.to_owned()));
    Ok(())
}

/// The buttons held now, before any binding ([`BUTTONS`]' bits): to find a button's line by pressing it.
pub fn raw_held() -> u32 {
    RAW.load(Relaxed)
}

/// A menu waits for a button, or no longer: meanwhile no binding counts.
pub fn finding(on: bool) {
    FINDING.store(on, Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(lines: &[(&str, &str)]) -> Config {
        let (config, warnings) = parse_config(lines.iter().copied());
        assert!(warnings.is_empty(), "{warnings:?}");
        config
    }

    fn b(name: &str) -> usize {
        button_index(name).unwrap()
    }

    fn pressed(buttons: u32) -> PadState {
        PadState { buttons, ..PadState::REST }
    }

    /// A pad read with these bindings.
    struct Read(Config, Router, Instant);

    impl Read {
        fn with(lines: &[(&str, &str)]) -> Self {
            Self(config(lines), Router::default(), Instant::now())
        }

        /// What the game sees so many milliseconds after the beginning, and what is asked.
        fn at(&mut self, ms: u64, mut pad: PadState, menu_open: bool) -> (PadState, Vec<Asked>) {
            let mut asked = Vec::new();
            self.1.step(&self.0, &mut pad, menu_open, self.2 + Duration::from_millis(ms), &mut asked);
            (pad, asked)
        }

        fn buttons(&mut self, ms: u64, held: u32) -> u32 {
            self.at(ms, pressed(held), false).0.buttons
        }
    }

    #[test]
    fn actions_and_buttons_are_read_as_they_are_written() {
        assert!(ACTIONS.iter().all(|&a| Action::parse(&a.text()) == Some(a)));
        let of = |text| Action::parse(text);
        assert_eq!([of(" Stats-Panel "), of("F1"), of("macro2")], [Some(Action::StatsPanel), Some(Action::Menu), Some(Action::Macro(1))]);
        assert_eq!([of("pad:l2"), of("macro_5"), of("pad:paddle_r1"), of("jump")], [Some(Action::Pad(LT)), None, None, None]);
        assert_eq!((of("trainer:Heal"), Action::Trainer("heal").text()), (Some(Action::Trainer("heal")), "trainer:heal".into()));
        assert_eq!([b("p1"), b("mute"), b("share")].map(|i| BUTTONS[i].bit), [PADDLE_R1, MISC, CREATE]);
        for (i, button) in BUTTONS.iter().enumerate() {
            assert_eq!((b(button.key), button.bit.count_ones()), (i, 1));
            assert!(BUTTONS[..i].iter().all(|o| o.bit != button.bit));
        }
    }

    #[test]
    fn what_is_wrong_in_the_file_is_left_out() {
        let lines = [
            ("bind_paddle_r1", "menu"),
            ("BIND_P3", "stats_panel"),
            ("bind_nope", "menu"),
            ("bind_a", "jump"),
            ("macro_1", "lb 400, lb+a 100"),
            ("macro_2", "a 99999"),
            ("macro_9", "a"),
            ("bind_paddle_r1", "first_person"),
            ("bind_create+triangle", "screenshot"),
            ("bind_l3_up", "pad:a"),
            ("bind_create_menu", "menu"),
            ("bind_view_touchpad", "menu"),
            ("bind_ls_rs", "menu"),
        ];
        let (config, warnings) = parse_config(lines);
        assert_eq!(warnings.len(), 7, "{warnings:?}");
        let mine: Vec<_> = bound(&config).into_iter().map(|(c, a)| (c.key(), a)).collect();
        let want = [
            ("bind_paddle_r1", Action::FirstPerson),
            ("bind_paddle_l1", Action::StatsPanel),
            ("bind_create_y", Action::Screenshot),
            ("bind_ls_up", Action::Pad(A)),
        ];
        assert_eq!(mine, want.map(|(key, a)| (key.to_owned(), a)));
        assert!(config.macros[0].is_some() && config.macros[1].is_none());
        assert_eq!(config.macro_text[1], "a 99999", "a menu shows it as it is");
        assert!(entry_ok("bind_a", "pad:b") && !entry_ok("bind_a", "jump") && !entry_ok("resolution", "1"));
    }

    #[test]
    fn combinations_have_names_and_some_are_taken() {
        let c = |modifier, name| Combo { modifier, button: b(name) };
        assert_eq!((c(Some(0), "x").shown(true), c(Some(1), "b").shown(false)), ("CREATE + SQUARE".into(), "VIEW + B".into()));
        assert_eq!(combo_of_key("bind_create_x"), Some(c(Some(0), "x")));
        let free = [c(None, "p1"), c(Some(2), "menu"), c(Some(0), "x")];
        assert!(free.iter().all(|&c| refusal(c).is_none()));
        let taken = [c(None, "a"), c(Some(0), "menu"), c(Some(1), "menu"), c(Some(0), "touchpad"), c(Some(2), "rs")];
        assert!(taken.iter().all(|&c| refusal(c).is_some()));
    }

    #[test]
    fn an_unbound_button_is_the_games() {
        let mut read = Read::with(&[("bind_paddle_r1", "menu")]);
        let pad = PadState { buttons: A | VIEW, left_trigger: 0.7, left_x: 0.3, ..PadState::REST };
        assert_eq!(read.at(0, pad, false), (pad, vec![]));
    }

    #[test]
    fn a_press_asks_once_and_the_game_does_not_see_it() {
        let mut read = Read::with(&[("bind_paddle_r1", "menu"), ("bind_view", "stats_panel"), ("bind_rt", "first_person")]);
        assert_eq!(read.at(0, pressed(PADDLE_R1 | A), false), (pressed(A), vec![Asked::Menu]));
        assert_eq!(read.at(8, pressed(PADDLE_R1 | A), false), (pressed(A), vec![]));
        assert_eq!(read.at(16, pressed(VIEW), false), (PadState::REST, vec![Asked::Figures]));
        let pull = |right_trigger| PadState { right_trigger, ..PadState::REST };
        assert_eq!(read.at(24, pull(0.9), false), (PadState::REST, vec![Asked::FirstPerson]));
        assert_eq!(read.at(32, pull(0.3), false), (pull(0.3), vec![]), "less than half way it is no press");
        let mut read = Read::with(&[("bind_touchpad", "none")]);
        assert_eq!(read.at(0, pressed(TOUCHPAD | VIEW | B), false), (pressed(B), vec![]));
    }

    #[test]
    fn a_button_is_another_while_it_is_held() {
        let mut read = Read::with(&[("bind_paddle_l2", "pad:a"), ("bind_a", "pad:b"), ("bind_paddle_r2", "pad:lt")]);
        assert_eq!([read.buttons(0, PADDLE_L2), read.buttons(8, PADDLE_L2 | A)], [A, A | B]);
        assert_eq!(read.at(16, pressed(PADDLE_R2), false).0, PadState { left_trigger: 1.0, ..PadState::REST });
        assert_eq!(read.at(24, PadState::REST, false).0, PadState::REST);
    }

    #[test]
    fn a_macro_is_read_and_its_limits_are_kept() {
        let steps = parse_macro("a, lb+rs_right 300ms, wait 1.5s, lt+ls_up hold").unwrap().steps;
        let step = |press, length| Step { press, length };
        let want = [
            step(Press::of(A), Length::Ms(TAP_DOWN)),
            step(Press::default(), Length::Ms(TAP_UP)),
            step(Press { buttons: LEFT_SHOULDER, right: (1, 0), ..Press::default() }, Length::Ms(300)),
            step(Press::default(), Length::Ms(1500)),
            step(Press { left_trigger: true, left: (0, 1), ..Press::default() }, Length::Hold),
        ];
        assert_eq!(steps, want);
        let (many, long) = (["a"; 33].join(","), ["a 9000"; 4].join(","));
        let wrong = ["", "wait", "a 0", "a 20000", "a 10 20", "paddle_r1", "ls_sideways", &many, &long];
        assert!(wrong.iter().all(|text| parse_macro(text).is_err()));
    }

    #[test]
    fn a_macro_plays_its_steps_on_time() {
        let mut read = Read::with(&[("bind_paddle_r1", "macro_1"), ("macro_1", "lb 400, lb+a 100, wait 50, y")]);
        const LB: u32 = LEFT_SHOULDER;
        let at = [(0, LB), (8, LB), (399, LB), (400, LB | A), (499, LB | A), (500, 0), (549, 0), (550, Y), (629, Y), (630, 0), (670, 0)];
        for (ms, want) in at {
            assert_eq!(read.buttons(ms, if ms == 0 { PADDLE_R1 } else { 0 }), want, "{ms}");
        }
        assert!(read.1.playing.is_none());
        // A late reading leaves out the steps whose time went by, and the next is on time.
        assert_eq!([(1000, PADDLE_R1), (1520, 0), (1550, 0)].map(|(ms, held)| read.buttons(ms, held)), [LB, 0, Y]);
        let mut read = Read::with(&[("bind_p3", "macro_2"), ("macro_2", "lb hold, a")]);
        let held = [(0, PADDLE_L1), (5000, PADDLE_L1), (5008, 0), (5088, 0)].map(|(ms, held)| read.buttons(ms, held));
        assert_eq!(held, [LB, LB, A, 0]);
        let mut read = Read::with(&[("bind_misc", "macro_3"), ("macro_3", "lt+rs_left+ls_down 100")]);
        let (pad, _) = read.at(0, PadState { right_y: 0.4, ..pressed(MISC) }, false);
        assert_eq!(pad, PadState { left_trigger: 1.0, right_x: -1.0, left_y: -1.0, right_y: 0.4, ..PadState::REST });
    }

    #[test]
    fn with_the_menu_open_only_its_own_binding_counts() {
        let lines = [("bind_paddle_r1", "menu"), ("bind_a", "pad:b"), ("bind_p3", "macro_1"), ("macro_1", "y 500"), ("bind_create_a", "menu")];
        let mut read = Read::with(&lines);
        for (ms, held) in [(0, A | PADDLE_L1), (8, CREATE), (16, CREATE | A)] {
            assert_eq!(read.at(ms, pressed(held), true), (pressed(held), vec![]));
        }
        assert_eq!(read.at(24, pressed(PADDLE_R1), true), (PadState::REST, vec![Asked::Menu]));
    }

    #[test]
    fn a_combination_keeps_its_buttons_until_they_are_let_go() {
        let mut read = Read::with(&[("bind_create_x", "trainer:heal"), ("bind_x", "stats_panel"), ("bind_view_a", "screenshot")]);
        let mut at = |ms, held| read.at(ms, pressed(held), false);
        assert_eq!(at(0, CREATE), (pressed(CREATE), vec![]));
        assert_eq!(at(8, CREATE | X), (PadState::REST, vec![Asked::Trainer("heal")]));
        assert_eq!([at(16, CREATE | X), at(24, X)], [(PadState::REST, vec![]), (PadState::REST, vec![])]);
        at(32, 0);
        assert_eq!(at(40, X), (PadState::REST, vec![Asked::Figures]), "alone it does what it is bound to alone");
        assert_eq!(at(48, VIEW), (pressed(VIEW), vec![]));
        assert_eq!(at(56, VIEW | A), (PadState::REST, vec![Asked::Screenshot]));
        assert_eq!(at(64, A), (PadState::REST, vec![]));
        at(72, 0);
        at(80, A);
        assert_eq!(at(88, A | VIEW), (pressed(A | VIEW), vec![]), "held before the other it is none");
    }
}
