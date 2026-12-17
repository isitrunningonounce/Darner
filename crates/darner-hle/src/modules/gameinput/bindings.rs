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
//! an action runs; `crate::trainer::ACTIONS`).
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
use std::sync::{LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use super::hotkeys::{
    self, CREATE, GUIDE, LT, MISC, PADDLE_L1, PADDLE_L2, PADDLE_R1, PADDLE_R2, RT, TOUCHPAD,
};
use super::{
    A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PADS, PadState, RIGHT, RIGHT_SHOULDER, RIGHT_STICK, UP, VIEW,
    X, Y,
};
use crate::settings as menu;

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
/// its bit as the pads give it ([`hotkeys::held`]).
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
    /// Runs one of the Trainer tab's options (`crate::trainer::ACTIONS`' index) on its press.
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
            Action::Trainer(i) => format!("trainer:{}", crate::trainer::ACTIONS.get(i).map_or("?", |d| d.key)),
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
                    return crate::trainer::action_index(key).map(Action::Trainer);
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
    /// where its time ends, not at the poll that saw it, so the polls' 8 ms
    /// do not add up over the steps.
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

/// What one poll's bindings fired besides what they did to the pads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Fired {
    /// The settings menu's actions (`crate::settings`'s bits).
    pub(super) menu: u32,
    /// The F3 panel to show or hide.
    pub(super) stats: bool,
    /// A screenshot to take.
    pub(super) screenshot: bool,
    /// The Trainer tab's options to run (`crate::trainer::ACTIONS`' bits).
    pub(super) trainer: u128,
}

#[derive(Default)]
struct Router {
    /// Per pad: the buttons held at the last poll.
    before: [u32; PADS],
    playing: [Option<Playing>; PADS],
    /// Per pad and modifier: the buttons of combinations pressed and still held.
    latched: [[u32; MODIFIERS.len()]; PADS],
}

/// What a bound button does at one poll: `pressed` the poll it went down.
#[allow(clippy::too_many_arguments)]
fn act(
    action: Action,
    bit: u32,
    pressed: bool,
    config: &Config,
    playing: &mut Option<Playing>,
    now: Instant,
    fired: &mut Fired,
    add: &mut Press,
) {
    match action {
        Action::Title | Action::Off => {}
        Action::Menu if pressed => fired.menu |= menu::TOGGLE,
        Action::FirstPerson if pressed => fired.menu |= menu::FIRST_PERSON,
        Action::StatsPanel if pressed => fired.stats = true,
        Action::Screenshot if pressed => fired.screenshot = true,
        Action::Macro(which) if pressed && playing.is_none() => {
            if config.macros[which].is_some() {
                *playing = Some(Playing { which, source: bit, step: 0, since: now });
            }
        }
        Action::Pad(b) => *add = add.join(Press::of(b)),
        Action::Trainer(i) if pressed && i < 128 => fired.trainer |= 1 << i,
        _ => {}
    }
}

impl Router {
    /// One poll: `pads` with the bound buttons taken out and what they stand
    /// for put in, and the actions fired.
    fn step(&mut self, config: &Config, pads: &mut [Option<PadState>; PADS], menu_open: bool, now: Instant) -> Fired {
        let mut fired = Fired::default();
        for (slot, pad) in pads.iter_mut().enumerate() {
            let Some(pad) = pad else {
                self.before[slot] = 0;
                self.playing[slot] = None;
                self.latched[slot] = [0; MODIFIERS.len()];
                continue;
            };
            let held = hotkeys::held(pad);
            let newly = held & !self.before[slot];
            self.before[slot] = held;
            if menu_open {
                // The menu reads the pads: only its own key acts, and no macro plays on.
                self.playing[slot] = None;
                self.latched[slot] = [0; MODIFIERS.len()];
                for (b, _) in BUTTONS.iter().zip(&config.binds).filter(|(_, a)| **a == Action::Menu) {
                    if held & b.bit != 0 {
                        take(pad, b.bit);
                    }
                    if newly & b.bit != 0 {
                        fired.menu |= menu::TOGGLE;
                    }
                }
                continue;
            }
            let mut add = Press::default();
            // Combinations: a button pressed while a modifier is held is the
            // combination's until it is let go (the modifier may go first).
            let mut chorded = 0;
            for (m, &(mi, _)) in MODIFIERS.iter().enumerate() {
                let modifier = BUTTONS[mi].bit;
                let mut latched = 0;
                for (b, &action) in BUTTONS.iter().zip(&config.chords[m]) {
                    if action == Action::Title || held & b.bit == 0 || chorded & b.bit != 0 {
                        continue;
                    }
                    let pressed = held & modifier != 0 && newly & b.bit != 0;
                    if !pressed && self.latched[slot][m] & b.bit == 0 {
                        continue;
                    }
                    latched |= b.bit;
                    take(pad, b.bit);
                    act(action, b.bit, pressed, config, &mut self.playing[slot], now, &mut fired, &mut add);
                }
                self.latched[slot][m] = latched;
                chorded |= latched;
                if latched != 0 && held & modifier != 0 {
                    // The modifier too, while its combination is held (Create never reaches the title anyway).
                    take(pad, modifier);
                    chorded |= modifier;
                }
            }
            for (b, &action) in BUTTONS.iter().zip(&config.binds) {
                if action == Action::Title || held & b.bit == 0 || chorded & b.bit != 0 {
                    continue;
                }
                take(pad, b.bit);
                act(action, b.bit, newly & b.bit != 0, config, &mut self.playing[slot], now, &mut fired, &mut add);
            }
            if let Some(p) = &mut self.playing[slot] {
                match config.macros[p.which].as_ref().and_then(|m| p.at(m, held, now)) {
                    Some(press) => add = add.join(press),
                    None => self.playing[slot] = None,
                }
            }
            add.onto(pad);
        }
        fired
    }
}

/// Takes a held bound button from what the title sees: the touchpad with the
/// View (or split-click Menu) its click gives, a trigger's pull.
fn take(pad: &mut PadState, bit: u32) {
    match bit {
        LT => pad.left_trigger = 0.0,
        RT => pad.right_trigger = 0.0,
        TOUCHPAD => pad.buttons &= !(TOUCHPAD | VIEW | MENU),
        bit => pad.buttons &= !bit,
    }
}

static CONFIG: LazyLock<RwLock<Config>> = LazyLock::new(RwLock::default);
static ROUTER: LazyLock<Mutex<Router>> = LazyLock::new(Mutex::default);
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
        println!("controller     bindings: {}", bound.join(", "));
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

/// The first pad's left stick (x, y) and triggers (right, left) at the last
/// poll, before the bindings took anything: what the trainer's flying
/// switches steer by.
static AXES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

/// While on, the title gets no left stick, no triggers and none of [`FLIGHT_KEYS`]: the
/// trainer's noclip and free camera steer by them ([`flight_axes`] still has them).
static FLIGHT_HELD: AtomicBool = AtomicBool::new(false);

/// Noclip's keys (W A S D, Space, Ctrl and Shift, either side).
const FLIGHT_KEYS: [u8; 11] = [0x57, 0x41, 0x53, 0x44, 0x20, 0x11, 0xa2, 0xa3, 0x10, 0xa0, 0xa1];

/// Keeps the steering from the title (`true`) or gives it back.
pub fn hold_flight(on: bool) {
    FLIGHT_HELD.store(on, Ordering::Relaxed);
}

/// Takes the left stick and the triggers out of `pads` while [`hold_flight`] is on.
pub(super) fn hold_flight_axes(pads: &mut [Option<PadState>; PADS]) {
    if !FLIGHT_HELD.load(Ordering::Relaxed) {
        return;
    }
    for p in pads.iter_mut().flatten() {
        (p.left_x, p.left_y, p.left_trigger, p.right_trigger) = (0.0, 0.0, 0.0, 0.0);
    }
}

/// Whether the title is kept from `vk` now (the steering has it).
pub(super) fn flight_holds_key(vk: u8) -> bool {
    FLIGHT_HELD.load(Ordering::Relaxed) && FLIGHT_KEYS.contains(&vk)
}

/// The first pad's left stick and triggers: `[x, y, right, left]`.
pub fn flight_axes() -> [f32; 4] {
    AXES.each_ref().map(|a| f32::from_bits(a.load(Ordering::Relaxed)))
}

/// F1 waits for a button (`true`) or no longer.
pub fn finding(on: bool) {
    FINDING.store(on, Ordering::Relaxed);
}

/// One poll of the host's pads: the settings menu's actions fired. The
/// bound buttons are taken out of `pads` and what they stand for put in.
pub(super) fn apply(pads: &mut [Option<PadState>; PADS], menu_open: bool) -> u32 {
    RAW.store(pads.iter().flatten().fold(0, |all, p| all | hotkeys::held(p)), Ordering::Relaxed);
    let axes = pads.iter().flatten().next().map_or([0.0; 4], |p| [p.left_x, p.left_y, p.right_trigger, p.left_trigger]);
    for (a, v) in AXES.iter().zip(axes) {
        a.store(v.to_bits(), Ordering::Relaxed);
    }
    if !ANY.load(Ordering::Relaxed) || FINDING.load(Ordering::Relaxed) {
        return 0;
    }
    let fired = super::lock(&ROUTER).step(&config(), pads, menu_open, Instant::now());
    if fired.stats {
        darner_gpu::overlay::perf::stats_toggle();
    }
    if fired.screenshot {
        crate::modules::display::take_now();
    }
    for i in (0..128).filter(|i| fired.trainer >> i & 1 == 1) {
        crate::trainer::fire(i);
    }
    fired.menu
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(lines: &[(&str, &str)]) -> Config {
        let (c, warnings) = parse_config(lines.iter().copied());
        assert!(warnings.is_empty(), "{warnings:?}");
        c
    }

    fn one(state: PadState) -> [Option<PadState>; PADS] {
        let mut pads = [None; PADS];
        pads[0] = Some(state);
        pads
    }

    fn buttons(bits: u32) -> [Option<PadState>; PADS] {
        one(PadState { buttons: bits, ..Default::default() })
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn actions_parse_and_print_back_alike() {
        for &a in ACTIONS.iter() {
            assert_eq!(Action::parse(&a.text()), Some(a), "{a:?}");
        }
        assert_eq!(Action::parse(" Stats-Panel "), Some(Action::StatsPanel));
        assert_eq!(Action::parse("screenshot"), Some(Action::Screenshot));
        assert_eq!(Action::Screenshot.text(), "screenshot");
        assert!(ACTIONS.contains(&Action::Screenshot));
        assert_eq!(Action::parse("F1"), Some(Action::Menu));
        assert_eq!(Action::parse("macro2"), Some(Action::Macro(1)));
        assert_eq!(Action::parse("pad:cross"), Some(Action::Pad(A)));
        assert_eq!(Action::parse("pad:l2"), Some(Action::Pad(LT)));
        assert_eq!(Action::parse("macro_5"), None);
        assert_eq!(Action::parse("pad:paddle_r1"), None, "an extra button is no title button");
        assert_eq!(Action::parse("jump"), None);
        assert_eq!(Action::parse("trainer:Heal"), crate::trainer::action_index("heal").map(Action::Trainer));
        assert_eq!(Action::parse("trainer:nope"), None);
        assert_eq!(ACTIONS.len(), 6 + MACROS + REMAPS.len(), "the trainer's options are bound from the Trainer tab");
    }

    #[test]
    fn button_names_and_aliases() {
        assert_eq!(button_index("Cross"), button_index("a"));
        assert_eq!(BUTTONS[button_index("p1").unwrap()].bit, PADDLE_R1);
        assert_eq!(BUTTONS[button_index("p4").unwrap()].bit, PADDLE_L2);
        assert_eq!(BUTTONS[button_index("mute").unwrap()].bit, MISC);
        assert_eq!(BUTTONS[button_index("ps").unwrap()].bit, GUIDE);
        assert_eq!(BUTTONS[button_index("share").unwrap()].bit, CREATE);
        assert_eq!(button_index("paddle_r3"), None);
        // Every key is its own name, every bit is one button's.
        for (i, b) in BUTTONS.iter().enumerate() {
            assert_eq!(button_index(b.key), Some(i));
            assert_eq!(b.bit.count_ones(), 1);
            assert!(BUTTONS[..i].iter().all(|o| o.bit != b.bit));
        }
    }

    #[test]
    fn a_config_parses_and_leaves_out_bad_lines() {
        let (c, warnings) = parse_config([
            ("bind_paddle_r1", "menu"),
            ("BIND_P3", "stats_panel"),
            ("bind_lt", "pad:rb"),
            ("bind_nope", "menu"),
            ("bind_a", "jump"),
            ("macro_1", "lb 400, lb+a 100"),
            ("macro_2", "a 99999"),
            ("macro_9", "a"),
            ("bind_paddle_r1", "first_person"),
        ]);
        assert_eq!(warnings.len(), 4, "{warnings:?}");
        assert_eq!(c.binds[button_index("paddle_r1").unwrap()], Action::FirstPerson, "the last line counts");
        assert_eq!(c.binds[button_index("paddle_l1").unwrap()], Action::StatsPanel);
        assert_eq!(c.binds[button_index("lt").unwrap()], Action::Pad(RIGHT_SHOULDER));
        assert_eq!(c.binds[button_index("a").unwrap()], Action::Title);
        assert!(c.macros[0].is_some());
        assert!(c.macros[1].is_none());
        assert_eq!(c.macro_text[1], "a 99999", "kept as written for F1");
        assert!(is_key("bind_a") && is_key("Macro_1") && !is_key("resolution"));
    }

    #[test]
    fn macro_steps_taps_holds_and_waits() {
        let m = parse_macro("a, lb 400, lb+rs_right 300ms, wait 1.5s, lt+ls_up hold").unwrap();
        let a = Press::of(A);
        let lb = Press::of(LEFT_SHOULDER);
        assert_eq!(
            m.steps,
            vec![
                Step { press: a, length: Length::Ms(TAP_DOWN) },
                Step { press: Press::default(), length: Length::Ms(TAP_UP) },
                Step { press: lb, length: Length::Ms(400) },
                Step { press: Press { buttons: LEFT_SHOULDER, right: (1, 0), ..Press::default() }, length: Length::Ms(300) },
                Step { press: Press::default(), length: Length::Ms(1500) },
                Step { press: Press { left_trigger: true, left: (0, 1), ..Press::default() }, length: Length::Hold },
            ]
        );
        assert!(parse_macro("").is_err());
        assert!(parse_macro("wait").is_err(), "a wait needs a time");
        assert!(parse_macro("a 0").is_err());
        assert!(parse_macro("a 20000").is_err());
        assert!(parse_macro("a 10 20").is_err());
        assert!(parse_macro("paddle_r1").is_err(), "a macro presses the title's buttons");
        assert!(parse_macro("ls_sideways").is_err());
        assert!(parse_macro(&["a"; 33].join(",")).is_err(), "too many steps");
        assert!(parse_macro(&["a 9000"; 4].join(",")).is_err(), "too long");
    }

    /// While the trainer flies its camera, the left stick, the triggers and noclip's keys
    /// are kept from the title (buttons and the right stick still reach it); once it lets go,
    /// the next poll reaches the title whole again.
    #[test]
    fn flying_keeps_the_steering_from_the_title_until_it_lets_go() {
        let state = PadState { buttons: A, left_x: 0.6, left_y: -0.4, right_x: 0.5, left_trigger: 0.3, right_trigger: 0.8, ..Default::default() };
        hold_flight(true);
        let mut p = one(state);
        hold_flight_axes(&mut p);
        let held = p[0].unwrap();
        assert_eq!((held.left_x, held.left_y, held.left_trigger, held.right_trigger), (0.0, 0.0, 0.0, 0.0));
        assert_eq!((held.buttons, held.right_x), (A, 0.5), "buttons and the right stick still reach the title");
        assert!(flight_holds_key(0x57) && flight_holds_key(0xa0), "W and left Shift kept");
        assert!(!flight_holds_key(0x45), "E still reaches the title");
        hold_flight(false);
        let mut p = one(state);
        hold_flight_axes(&mut p);
        assert_eq!(p[0], Some(state), "let go: the next poll reaches the title whole");
        assert!(!flight_holds_key(0x57));
    }

    #[test]
    fn an_unbound_button_reaches_the_title_unchanged() {
        let c = config(&[("bind_paddle_r1", "menu")]);
        let mut r = Router::default();
        let t0 = Instant::now();
        let state = PadState { buttons: A | VIEW, left_trigger: 0.7, left_x: 0.3, ..Default::default() };
        let mut p = one(state);
        assert_eq!(r.step(&c, &mut p, false, t0), Fired::default());
        assert_eq!(p[0], Some(state));
    }

    #[test]
    fn a_darner_action_fires_once_per_press_and_never_reaches_the_title() {
        let c = config(&[("bind_paddle_r1", "menu"), ("bind_view", "stats_panel"), ("bind_rt", "first_person")]);
        let mut r = Router::default();
        let t0 = Instant::now();
        let mut p = buttons(PADDLE_R1 | A);
        assert_eq!(r.step(&c, &mut p, false, t0).menu, menu::TOGGLE);
        assert_eq!(p[0].unwrap().buttons, A);
        let mut p = buttons(PADDLE_R1 | A);
        assert_eq!(r.step(&c, &mut p, false, t0 + ms(8)), Fired::default(), "held: no second fire");
        assert_eq!(p[0].unwrap().buttons, A);
        let mut p = buttons(VIEW);
        assert_eq!(r.step(&c, &mut p, false, t0 + ms(16)), Fired { menu: 0, stats: true, screenshot: false, trainer: 0 });
        assert_eq!(p[0].unwrap().buttons, 0, "View kept from the title");
        let mut p = one(PadState { right_trigger: 0.9, ..Default::default() });
        assert_eq!(r.step(&c, &mut p, false, t0 + ms(24)).menu, menu::FIRST_PERSON);
        assert_eq!(p[0].unwrap().right_trigger, 0.0, "the trigger's pull kept from the title");
        let mut p = one(PadState { right_trigger: 0.3, ..Default::default() });
        r.step(&c, &mut p, false, t0 + ms(32));
        assert_eq!(p[0].unwrap().right_trigger, 0.3, "under half way it is no press, and stays the title's");
    }

    #[test]
    fn a_bound_touchpad_hides_the_select_its_click_gives() {
        let c = config(&[("bind_touchpad", "none")]);
        let mut r = Router::default();
        let mut p = buttons(TOUCHPAD | VIEW | B);
        r.step(&c, &mut p, false, Instant::now());
        assert_eq!(p[0].unwrap().buttons, B);
    }

    #[test]
    fn a_remap_holds_the_title_button_while_held() {
        let c = config(&[("bind_paddle_l2", "pad:a"), ("bind_a", "pad:b"), ("bind_paddle_r2", "pad:lt")]);
        let mut r = Router::default();
        let t0 = Instant::now();
        let mut p = buttons(PADDLE_L2);
        r.step(&c, &mut p, false, t0);
        assert_eq!(p[0].unwrap().buttons, A);
        // A itself now acts as B; the paddle's A is still A.
        let mut p = buttons(PADDLE_L2 | A);
        r.step(&c, &mut p, false, t0 + ms(8));
        assert_eq!(p[0].unwrap().buttons, A | B);
        let mut p = buttons(PADDLE_R2);
        r.step(&c, &mut p, false, t0 + ms(16));
        assert_eq!(p[0].unwrap().left_trigger, 1.0);
        let mut p = buttons(0);
        r.step(&c, &mut p, false, t0 + ms(24));
        assert_eq!(p[0].unwrap(), PadState::default());
    }

    #[test]
    fn a_macro_plays_its_steps_on_time() {
        let c = config(&[("bind_paddle_r1", "macro_1"), ("macro_1", "lb 400, lb+a 100, wait 50, y")]);
        let mut r = Router::default();
        let t0 = Instant::now();
        let at = |r: &mut Router, t: u64, held: u32| {
            let mut p = buttons(held);
            r.step(&c, &mut p, false, t0 + ms(t));
            p[0].unwrap().buttons
        };
        assert_eq!(at(&mut r, 0, PADDLE_R1), LEFT_SHOULDER);
        assert_eq!(at(&mut r, 8, 0), LEFT_SHOULDER, "plays on after the button is let go");
        assert_eq!(at(&mut r, 399, 0), LEFT_SHOULDER);
        assert_eq!(at(&mut r, 400, 0), LEFT_SHOULDER | A);
        assert_eq!(at(&mut r, 499, 0), LEFT_SHOULDER | A);
        assert_eq!(at(&mut r, 500, 0), 0);
        assert_eq!(at(&mut r, 549, 0), 0);
        assert_eq!(at(&mut r, 550, 0), Y);
        assert_eq!(at(&mut r, 629, 0), Y);
        assert_eq!(at(&mut r, 630, 0), 0, "the tap's 80 ms");
        assert_eq!(at(&mut r, 669, 0), 0);
        assert_eq!(at(&mut r, 670, 0), 0, "over");
        assert!(r.playing[0].is_none());
        // A late poll skips the steps whose time passed, the next one on time.
        assert_eq!(at(&mut r, 1000, PADDLE_R1), LEFT_SHOULDER);
        assert_eq!(at(&mut r, 1000 + 520, 0), 0, "500 to 550 is the wait");
        assert_eq!(at(&mut r, 1000 + 550, 0), Y);
    }

    #[test]
    fn a_press_while_a_macro_plays_does_not_start_it_again() {
        let c = config(&[("bind_paddle_r1", "macro_1"), ("macro_1", "a 100, b 100")]);
        let mut r = Router::default();
        let t0 = Instant::now();
        r.step(&c, &mut buttons(PADDLE_R1), false, t0);
        r.step(&c, &mut buttons(0), false, t0 + ms(50));
        let mut p = buttons(PADDLE_R1);
        r.step(&c, &mut p, false, t0 + ms(150));
        assert_eq!(p[0].unwrap().buttons, B);
    }

    #[test]
    fn a_hold_step_lasts_until_the_button_is_let_go() {
        let c = config(&[("bind_paddle_l1", "macro_2"), ("macro_2", "lb hold, a")]);
        let mut r = Router::default();
        let t0 = Instant::now();
        let at = |r: &mut Router, t: u64, held: u32| {
            let mut p = buttons(held);
            r.step(&c, &mut p, false, t0 + ms(t));
            p[0].unwrap().buttons
        };
        assert_eq!(at(&mut r, 0, PADDLE_L1), LEFT_SHOULDER);
        assert_eq!(at(&mut r, 5000, PADDLE_L1), LEFT_SHOULDER);
        assert_eq!(at(&mut r, 5008, 0), A, "let go: the next step");
        assert_eq!(at(&mut r, 5008 + 80, 0), 0);
    }

    #[test]
    fn a_macro_with_sticks_and_triggers_sets_them_fully() {
        let c = config(&[("bind_misc", "macro_3"), ("macro_3", "lt+rs_left+ls_down 100")]);
        let mut r = Router::default();
        let mut p = one(PadState { buttons: MISC, right_y: 0.4, ..Default::default() });
        r.step(&c, &mut p, false, Instant::now());
        let got = p[0].unwrap();
        assert_eq!((got.left_trigger, got.right_x, got.left_y, got.right_y), (1.0, -1.0, -1.0, 0.4));
        assert_eq!(got.buttons, 0);
    }

    #[test]
    fn an_unparsed_macro_does_nothing_but_its_button_stays_bound() {
        let (c, warnings) = parse_config([("bind_paddle_r1", "macro_4"), ("macro_4", "nonsense")]);
        assert_eq!(warnings.len(), 1);
        let mut r = Router::default();
        let mut p = buttons(PADDLE_R1 | X);
        assert_eq!(r.step(&c, &mut p, false, Instant::now()), Fired::default());
        assert_eq!(p[0].unwrap().buttons, X);
    }

    #[test]
    fn with_the_menu_open_only_the_menu_binding_acts() {
        let c = config(&[("bind_paddle_r1", "menu"), ("bind_a", "pad:b"), ("bind_paddle_l1", "macro_1"), ("macro_1", "y 500")]);
        let mut r = Router::default();
        let t0 = Instant::now();
        let mut p = buttons(A | PADDLE_L1);
        assert_eq!(r.step(&c, &mut p, true, t0), Fired::default());
        assert_eq!(p[0].unwrap().buttons, A | PADDLE_L1, "the menu reads A as A");
        assert!(r.playing[0].is_none());
        let mut p = buttons(PADDLE_R1);
        assert_eq!(r.step(&c, &mut p, true, t0 + ms(8)).menu, menu::TOGGLE);
        assert_eq!(p[0].unwrap().buttons, 0);
    }

    #[test]
    fn pads_are_routed_apart() {
        let c = config(&[("bind_paddle_r1", "macro_1"), ("macro_1", "a 100")]);
        let mut r = Router::default();
        let t0 = Instant::now();
        let mut p = [None; PADS];
        p[0] = Some(PadState::default());
        p[1] = Some(PadState { buttons: PADDLE_R1, ..Default::default() });
        r.step(&c, &mut p, false, t0);
        assert_eq!(p[0].unwrap().buttons, 0, "the macro plays on the pad that started it");
        assert_eq!(p[1].unwrap().buttons, A);
    }

    #[test]
    fn combinations_parse_and_refuse_darners_own() {
        let (c, warnings) = parse_config([
            ("bind_create_x", "trainer:heal"),
            ("bind_create+triangle", "trainer:waypoint"),
            ("bind_view_a", "trainer:flip"),
            ("bind_l3_up", "trainer:boost"),
            ("bind_create_menu", "trainer:heal"),
            ("bind_view_options", "menu"),
            ("bind_create_touchpad", "menu"),
            ("bind_create_view", "menu"),
            ("bind_ls_rs", "menu"),
            ("bind_create_nope", "menu"),
            ("bind_create_a", "trainer:nope"),
        ]);
        assert_eq!(warnings.len(), 7, "{warnings:?}");
        let ix = |k: &str| crate::trainer::action_index(k).unwrap();
        let b = |n: &str| button_index(n).unwrap();
        assert_eq!(c.chords[0][b("x")], Action::Trainer(ix("heal")));
        assert_eq!(c.binds[b("x")], Action::Title, "the button alone stays as it was");
        assert_eq!(c.chords[0][b("y")], Action::Trainer(ix("waypoint")));
        assert_eq!(c.chords[1][b("a")], Action::Trainer(ix("flip")));
        assert_eq!(c.chords[2][b("up")], Action::Trainer(ix("boost")));
        assert_eq!(c.at(Combo { modifier: Some(1), button: b("a") }), Action::Trainer(ix("flip")));
        assert_eq!(c.combos_of(Action::Trainer(ix("heal"))), vec![Combo { modifier: Some(0), button: b("x") }]);
    }

    #[test]
    fn combination_keys_names_and_refusals() {
        let b = |n: &str| button_index(n).unwrap();
        let create_x = Combo { modifier: Some(0), button: b("x") };
        assert_eq!(create_x.key(), "bind_create_x");
        assert_eq!(combo_of_key(&create_x.key()), Some(create_x));
        assert_eq!(create_x.shown(true), "CREATE + SQUARE");
        assert_eq!(Combo { modifier: Some(1), button: b("b") }.shown(false), "VIEW + B");
        let paddle = Combo { modifier: None, button: b("paddle_r1") };
        assert_eq!(paddle.key(), "bind_paddle_r1");
        assert_eq!(paddle.shown(false), "PADDLE R1");
        assert_eq!(refusal(paddle), None);
        assert_eq!(refusal(Combo { modifier: None, button: b("a") }), Some("trainer.combo.needs_modifier"));
        assert_eq!(refusal(Combo { modifier: Some(0), button: b("menu") }), Some("trainer.combo.is_menu"));
        assert_eq!(refusal(Combo { modifier: Some(1), button: b("menu") }), Some("trainer.combo.is_menu"));
        assert_eq!(refusal(Combo { modifier: Some(0), button: b("touchpad") }), Some("trainer.combo.is_first_person"));
        assert_eq!(refusal(Combo { modifier: Some(2), button: b("rs") }), Some("trainer.combo.two_modifiers"));
        assert_eq!(refusal(Combo { modifier: Some(2), button: b("menu") }), None, "L3 + Options is free");
        assert_eq!(refusal(create_x), None);
    }

    #[test]
    fn a_view_combination_keeps_view_and_the_button_from_the_title() {
        let c = config(&[("bind_view_a", "trainer:flip")]);
        let flip = crate::trainer::action_index("flip").unwrap();
        let mut r = Router::default();
        let t0 = Instant::now();
        let mut p = buttons(VIEW);
        assert_eq!(r.step(&c, &mut p, false, t0), Fired::default());
        assert_eq!(p[0].unwrap().buttons, VIEW, "View alone still reaches the title");
        let mut p = buttons(VIEW | A);
        assert_eq!(r.step(&c, &mut p, false, t0 + ms(8)).trainer, 1 << flip);
        assert_eq!(p[0].unwrap().buttons, 0, "neither View nor A while the combination is held");
        let mut p = buttons(A);
        r.step(&c, &mut p, false, t0 + ms(16));
        assert_eq!(p[0].unwrap().buttons, 0, "A stays the combination's until let go");
    }

    #[test]
    fn a_create_combination_runs_its_trainer_option_and_keeps_the_button_from_the_title() {
        let c = config(&[("bind_create_x", "trainer:heal"), ("bind_x", "stats_panel")]);
        let heal = crate::trainer::action_index("heal").unwrap();
        let mut r = Router::default();
        let t0 = Instant::now();
        // Create first, then Square: the combination fires once.
        let mut p = buttons(CREATE);
        assert_eq!(r.step(&c, &mut p, false, t0), Fired::default());
        let mut p = buttons(CREATE | X);
        let f = r.step(&c, &mut p, false, t0 + ms(8));
        assert_eq!(f.trainer, 1 << heal);
        assert!(!f.stats, "the button's own binding does not act with Create");
        assert_eq!(p[0].unwrap().buttons & X, 0, "Square is kept from the title");
        // Held on: no second run, still kept, even once Create is let go.
        let mut p = buttons(CREATE | X);
        assert_eq!(r.step(&c, &mut p, false, t0 + ms(16)).trainer, 0);
        let mut p = buttons(X);
        let f = r.step(&c, &mut p, false, t0 + ms(24));
        assert_eq!(f, Fired::default());
        assert_eq!(p[0].unwrap().buttons & X, 0);
        // Let go, then Square alone: its own binding.
        let mut p = buttons(0);
        r.step(&c, &mut p, false, t0 + ms(32));
        let mut p = buttons(X);
        let f = r.step(&c, &mut p, false, t0 + ms(40));
        assert!(f.stats);
        assert_eq!(f.trainer, 0);
    }

    #[test]
    fn a_button_held_before_create_is_no_combination() {
        let c = config(&[("bind_create_a", "trainer:heal")]);
        let mut r = Router::default();
        let t0 = Instant::now();
        let mut p = buttons(A);
        r.step(&c, &mut p, false, t0);
        let mut p = buttons(A | CREATE);
        assert_eq!(r.step(&c, &mut p, false, t0 + ms(8)).trainer, 0);
        assert_eq!(p[0].unwrap().buttons & A, A, "A held from before still reaches the title");
    }

    #[test]
    fn create_combinations_do_not_act_while_the_menu_is_open() {
        let c = config(&[("bind_create_a", "trainer:heal")]);
        let mut r = Router::default();
        let t0 = Instant::now();
        let mut p = buttons(CREATE);
        r.step(&c, &mut p, true, t0);
        let mut p = buttons(CREATE | A);
        assert_eq!(r.step(&c, &mut p, true, t0 + ms(8)), Fired::default());
        assert_eq!(p[0].unwrap().buttons & A, A, "the menu reads A");
    }

    #[test]
    fn a_trainer_binding_on_a_plain_button_fires_on_its_press() {
        let c = config(&[("bind_paddle_r1", "trainer:flip")]);
        let flip = crate::trainer::action_index("flip").unwrap();
        let mut r = Router::default();
        let t0 = Instant::now();
        let mut p = buttons(PADDLE_R1);
        assert_eq!(r.step(&c, &mut p, false, t0).trainer, 1 << flip);
        let mut p = buttons(PADDLE_R1);
        assert_eq!(r.step(&c, &mut p, false, t0 + ms(8)).trainer, 0);
    }
}
