//! Controller bindings (F1 > Controls > CONTROLLER BINDINGS, the
//! `[controller]` section of `settings.ini`): a pad button, the extra ones
//! some pads have too (back paddles, Guide / PS, Share / mute), runs one of
//! Darner's actions, a macro of title pad inputs, or another title button,
//! in place of what it does now. An unbound button acts as before.
//!
//! The settings file's lines:
//!
//! ```ini
//! [controller]
//! bind_paddle_r1 = menu          ; the F1 menu
//! bind_paddle_l1 = stats_panel   ; the F3 panel
//! bind_paddle_r2 = macro_1
//! bind_paddle_l2 = pad:a         ; acts as A
//! bind_misc      = none          ; does nothing
//! bind_create_x  = trainer:heal  ; Create held, then Square
//! macro_1 = lb 400, lb+rs_right 300, wait 100, a
//! ```
//!
//! A binding's value ([`Action`]): `default` (the button acts as before),
//! `none`, `menu`, `stats_panel`, `first_person`, `macro_1` to `macro_4`,
//! `pad:<button>` for one of the title's buttons ([`REMAPS`]), or
//! `trainer:<option>` for one of the Trainer tab's options (a switch flips,
//! an action runs; `crate::panels::f1::base::trainer::ACTIONS`).
//!
//! `bind_<modifier>_<button>` binds a combination ([`Combo`]): a modifier
//! ([`MODIFIERS`]: Create on PlayStation pads, View, L3, R3) held, then the
//! button pressed. The Trainer tab's Set hotkey writes these (and a lone extra
//! button's `bind_<button>`). The button, and the modifier with it, is kept
//! from the title until it is let go, and the button's own binding
//! (`bind_<button>`) does not act meanwhile. Create / View + Options (the F1
//! menu) and + touchpad (first / third person) are Darner's own and cannot be
//! bound ([`refusal`]).
//!
//! A macro is steps split by `,`, played on the pad whose button started it
//! ([`parse_macro`]): `<buttons> [<ms> | hold]`, buttons joined by `+`
//! (the title's buttons, `lt` and `rt` pulled fully, and the sticks pushed
//! fully: `ls_up`, `rs_left`...), or `wait <ms>`. A step with no time is a
//! tap: down 80 ms, then up 40 ms. A step with a time is held that long and
//! the next step follows at once (`lb 400, lb+a 100` keeps LB down). `hold`
//! keeps the step down until the bound button is let go.
//!
//! A bound button is kept from the title while it is held (a trigger's pull
//! too), so the press that runs an action does not also act in the game.
//! While the F1 menu is open only `menu` bindings act (the menu reads the
//! other buttons as before), and while F1 waits for a button to find its row
//! none does.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{LazyLock, RwLock};

use hustler_input::pad::{
    A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, RIGHT, RIGHT_SHOULDER, RIGHT_STICK, UP, VIEW, X, Y,
};

/// What the pads' readers give beside the console's buttons.
pub const CREATE: u32 = 0x4000_0000;
pub const TOUCHPAD: u32 = 0x2000_0000;
const LT: u32 = 0x1000_0000;
const RT: u32 = 0x0800_0000;
const GUIDE: u32 = 0x0100_0000;
const MISC: u32 = 0x0200_0000;
const PADDLE_R1: u32 = 0x0001_0000;
const PADDLE_L1: u32 = 0x0002_0000;
const PADDLE_R2: u32 = 0x0004_0000;
const PADDLE_L2: u32 = 0x0008_0000;

/// The section of `settings.ini` the bindings are kept in.
pub const SECTION: &str = "controller";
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
/// its bit as the pads give it (the pads' readers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadButton {
    pub key: &'static str,
    pub bit: u32,
}

const fn button(key: &'static str, bit: u32) -> PadButton {
    PadButton { key, bit }
}

/// Every button that can be bound, in F1's order: the console pad's, then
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

/// The title's buttons a binding can stand for (`pad:<key>`) and a macro can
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

/// What a bound button does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    /// Unbound: what it did before.
    #[default]
    Title,
    /// Nothing: kept from the title.
    Off,
    /// Opens or closes the F1 menu (as F1).
    Menu,
    /// Shows or hides the F3 panel (as F3).
    StatsPanel,
    /// First / third person (as F7).
    FirstPerson,
    /// Saves a screenshot (`crate::modules::display::take_now`), as the screenshot key.
    Screenshot,
    /// Plays a macro (0 to [`MACROS`] - 1) on its press.
    Macro(usize),
    /// Acts as one of the title's buttons ([`REMAPS`], by its bit).
    Pad(u32),
    /// Runs one of the Trainer tab's options (`crate::panels::f1::base::trainer::ACTIONS`' index) on its press.
    Trainer(usize),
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
            Action::Trainer(i) => format!("trainer:{}", crate::panels::f1::base::trainer::ACTIONS.get(i).map_or("?", |d| d.key)),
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
                    return crate::panels::f1::base::trainer::action_index(key).map(Action::Trainer);
                }
                let name = t.strip_prefix("pad:").or_else(|| t.strip_prefix("pad_"))?;
                let i = button_index(name)?;
                return (i < REMAPS.len()).then_some(Action::Pad(BUTTONS[i].bit));
            }
        })
    }
}

/// Every action F1 offers for a button, in its order.
pub static ACTIONS: LazyLock<Vec<Action>> = LazyLock::new(|| {
    let mut all = vec![Action::Title, Action::Off, Action::Menu, Action::StatsPanel, Action::FirstPerson, Action::Screenshot];
    all.extend((0..MACROS).map(Action::Macro));
    all.extend(REMAPS.iter().map(|b| Action::Pad(b.bit)));
    // The trainer's options are bound from the Trainer tab (Set hotkey), not from this list.
    all
});

/// The buttons a combination is held with, as [`BUTTONS`]' indexes, and the
/// names `settings.ini` takes for each (`bind_<name>_<button>`, the first is
/// written): Create (PlayStation pads only), View (on PlayStation pads the
/// touchpad's click), L3, R3.
pub const MODIFIERS: [(usize, &[&str]); 4] =
    [(16, &["create", "share"]), (10, &["view", "select", "back"]), (8, &["ls", "l3"]), (9, &["rs", "r3"])];

/// The buttons a lone press of binds (no modifier): the ones the title has no use for.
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

/// Why `c` cannot be bound (a locale key), or none.
pub fn refusal(c: Combo) -> Option<&'static str> {
    let bit = BUTTONS.get(c.button)?.bit;
    match c.modifier {
        None if bit & ALONE == 0 => Some("trainer.combo.needs_modifier"),
        None => None,
        Some(m) => {
            let modifier = BUTTONS[MODIFIERS[m].0].bit;
            let darners = modifier == CREATE || modifier == VIEW;
            if darners && bit == MENU {
                Some("trainer.combo.is_menu")
            } else if bit == TOUCHPAD || (darners && (bit == CREATE || bit == VIEW)) {
                Some("trainer.combo.is_first_person")
            } else if MODIFIERS.iter().any(|&(i, _)| i == c.button) {
                Some("trainer.combo.two_modifiers")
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

/// What a step of a macro (or a binding to a title button) presses.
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
    /// One of the title's buttons ([`REMAPS`]), the triggers as a full pull.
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
            press = press.join(Press::named(name).ok_or_else(|| format!("`{part}`: `{name}` is no title button"))?);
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
    /// The macros as written (shown in F1), parsed or not.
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
/// macro and a value it reads): what F1's settings export carries and its import takes.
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
                (Some(_), _) => warnings.push(format!("{key}: that combination is Darner's own or cannot be held")),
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








static CONFIG: LazyLock<RwLock<Config>> = LazyLock::new(RwLock::default);
/// Whether any button is bound (the poll's fast way past).
static ANY: AtomicBool = AtomicBool::new(false);
/// F1 waits for a button to find its row: no binding acts.
static FINDING: AtomicBool = AtomicBool::new(false);
/// Every pad's buttons as held at the last poll, before the bindings.
static RAW: AtomicU32 = AtomicU32::new(0);

fn config() -> std::sync::RwLockReadGuard<'static, Config> {
    CONFIG.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn set_config(c: Config) {
    ANY.store(c.any(), Ordering::Relaxed);
    *CONFIG.write().unwrap_or_else(std::sync::PoisonError::into_inner) = c;
}

/// The bindings of `settings.ini` (its `bind_*` and `macro_*` entries), at
/// the start; each one left out is said in the log.
pub fn load<'a>(entries: impl IntoIterator<Item = (&'a str, &'a str)>) {
    let (c, warnings) = parse_config(entries);
    for w in &warnings {
        tracing::warn!("settings: [{SECTION}] {w}, left out");
    }
    let bound: Vec<String> = BUTTONS
        .iter()
        .zip(&c.binds)
        .filter(|(_, a)| **a != Action::Title)
        .map(|(b, a)| format!("{}={}", b.key, a.text()))
        .chain(c.chords.iter().enumerate().flat_map(|(m, row)| {
            BUTTONS
                .iter()
                .zip(row)
                .filter(|(_, a)| **a != Action::Title)
                .map(move |(b, a)| format!("{}+{}={}", MODIFIERS[m].1[0], b.key, a.text()))
        }))
        .collect();
    if !bound.is_empty() {
        tracing::info!("controller     bindings: {}", bound.join(", "));
    }
    set_config(c);
}

/// What [`BUTTONS`]' `i` is bound to.
pub fn binding(i: usize) -> Action {
    config().binds.get(i).copied().unwrap_or_default()
}

/// Binds [`BUTTONS`]' `i` from now on (the caller keeps it in the file).
pub fn set_binding(i: usize, action: Action) {
    let mut c = config().clone();
    if let Some(at) = c.binds.get_mut(i) {
        *at = action;
    }
    set_config(c);
}

impl Config {
    fn at(&self, c: Combo) -> Action {
        match c.modifier {
            Some(m) => self.chords.get(m).and_then(|row| row.get(c.button)).copied().unwrap_or_default(),
            None => self.binds.get(c.button).copied().unwrap_or_default(),
        }
    }

    fn set_at(&mut self, c: Combo, action: Action) {
        let at = match c.modifier {
            Some(m) => self.chords.get_mut(m).and_then(|row| row.get_mut(c.button)),
            None => self.binds.get_mut(c.button),
        };
        if let Some(at) = at {
            *at = action;
        }
    }

    /// Every combination bound to `action`, lone buttons first.
    fn combos_of(&self, action: Action) -> Vec<Combo> {
        let alone = (0..BUTTONS.len()).map(|b| Combo { modifier: None, button: b });
        let held = (0..MODIFIERS.len()).flat_map(|m| (0..BUTTONS.len()).map(move |b| Combo { modifier: Some(m), button: b }));
        alone.chain(held).filter(|&c| self.at(c) == action).collect()
    }
}

/// What combination `c` runs now.
pub fn bound_at(c: Combo) -> Action {
    config().at(c)
}

/// Every combination bound to `action` (a trainer option's hotkeys).
pub fn combos_of(action: Action) -> Vec<Combo> {
    config().combos_of(action)
}

/// Binds `c` to `action` from now on (the caller keeps it in the file).
pub fn set_combo(c: Combo, action: Action) {
    let mut config = config().clone();
    config.set_at(c, action);
    set_config(config);
}

/// Macro `m` as written, and whether it plays (it parsed).
pub fn macro_text(m: usize) -> Option<(String, bool)> {
    let c = config();
    let text = c.macro_text.get(m)?;
    (!text.is_empty()).then(|| (text.clone(), c.macros[m].is_some()))
}

/// Every pad's buttons held at the last poll, before the bindings took any
/// ([`BUTTONS`]' bits): what F1 finds a row by.
pub fn raw_held() -> u32 {
    RAW.load(Ordering::Relaxed)
}








/// F1 waits for a button (`true`) or no longer.
pub fn finding(on: bool) {
    FINDING.store(on, Ordering::Relaxed);
}
