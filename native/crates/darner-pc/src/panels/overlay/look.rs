//! How the panels look, as the player wants it: the options of Darner's menu (`panel_*`, `stats_*`), each with the environment variable that says it
//! at the start.
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::super::page::Colour;
use super::draw::{Ground, theme};

/// The parts of the whole panel that can be left out, by their variables and the menu's names; whether they are there if nothing is said.
const PARTS: [(&str, &str, bool); 10] = [
    ("DARNER_PANEL_FPS", "stats_fps", true),
    ("DARNER_PANEL_GAME", "stats_game", true),
    ("DARNER_PANEL_PICTURE", "stats_picture", true),
    ("DARNER_PANEL_GPU", "stats_gpu", true),
    ("DARNER_PANEL_MEMORY", "stats_memory", true),
    ("DARNER_PANEL_CPU", "stats_cpu", true),
    ("DARNER_PANEL_SPECS", "stats_specs", true),
    ("DARNER_PANEL_GRAPHS", "stats_graphs", true),
    ("DARNER_PANEL_COST", "stats_cost", false),
    ("DARNER_PANEL_GPU_TEMP", "stats_gpu_temp", false),
];

/// One of them, by its place in [`PARTS`].
#[derive(Clone, Copy, Debug)]
pub(super) enum Part {
    Fps,
    Game,
    Picture,
    Gpu,
    Memory,
    Cpu,
    Specs,
    Graphs,
    Cost,
    Warm,
}

/// The rest: variables and names.
const OTHERS: [(&str, &str); 9] = [
    ("DARNER_PANEL_CORNER", "panel_corner"),
    ("DARNER_PANEL_ACROSS", "panel_across"),
    ("DARNER_PANEL_DOWN", "panel_down"),
    ("DARNER_PANEL_OPACITY", "panel_opacity"),
    ("DARNER_PANEL_COLOR", "panel_color"),
    ("DARNER_PANEL_FONT", "panel_font"),
    ("DARNER_PANEL_SMALL_DETAIL", "panel_small_detail"),
    ("DARNER_PANEL_SEE", "stats_see"),
    ("DARNER_UI_PCT", "ui_pct"),
];

/// The colours of the ground at its corners (top left, top right, bottom left, bottom right); the first is the usual one, the menu's.
const COLOURS: [(&str, [Colour; 4]); 11] = [
    ("darner", [theme::BG, theme::BG_FAR, theme::BG, theme::BG_FAR]),
    ("black", [[0, 0, 0], [22, 22, 26], [0, 0, 0], [8, 8, 10]]),
    ("plum", [[90, 46, 99], [146, 77, 138], [69, 36, 86], [91, 37, 101]]),
    ("graphite", [[38, 40, 44], [62, 65, 70], [30, 32, 35], [44, 46, 50]]),
    ("navy", [[14, 24, 58], [32, 52, 104], [10, 18, 44], [18, 30, 70]]),
    ("petrol", [[8, 50, 60], [18, 88, 100], [6, 38, 46], [10, 58, 68]]),
    ("forest", [[16, 52, 30], [34, 90, 52], [12, 40, 22], [20, 58, 34]]),
    ("wine", [[76, 14, 30], [124, 30, 52], [58, 10, 22], [86, 18, 34]]),
    ("violet", [[52, 26, 96], [90, 52, 150], [40, 18, 76], [60, 30, 106]]),
    ("brown", [[64, 40, 22], [104, 70, 42], [50, 30, 16], [72, 46, 26]]),
    ("midnight", [[10, 12, 30], [26, 30, 64], [6, 8, 22], [14, 16, 38]]),
];

/// Where something begins that leaves `free` of the picture and lies `way` hundredths of the way between the two margins.
pub(super) fn on_the_way(way: u32, free: u32, margin: u32) -> u32 {
    margin.min(free) + (free.saturating_sub(2 * margin) * way + 50) / 100
}

/// Where they lie along one side of the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum End {
    /// Left, or at the top.
    Near,
    Middle,
    /// Right, or at the bottom.
    Far,
}

impl End {
    /// Where something begins that leaves `free` of the picture, `margin` from its edge.
    pub(super) fn begins(self, free: u32, margin: u32) -> u32 {
        match self {
            End::Near => margin.min(free),
            End::Middle => free / 2,
            End::Far => free.saturating_sub(margin),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Look {
    /// Where they lie across and down; none: `panel_side` of the settings says the side.
    pub(super) corner: Option<[End; 2]>,
    /// How far they lie from the left and from the top, in hundredths of the way to the other side: in the place of the corner, each for itself.
    pub(super) way: [Option<u32>; 2],
    /// How much of the ground covers (0 to 1), and how much one sees through that of the whole one if it has a say of its own.
    pub(super) opacity: f32,
    pub(super) see: Option<f32>,
    colour: usize,
    /// Consolas, in the place of the menu's letters.
    even: bool,
    /// The small one says more than how fast it is.
    pub(super) detail: bool,
    /// The scale of the text in percent, in the place of the one for the picture's height.
    pub(super) percent: Option<u32>,
    parts: [bool; PARTS.len()],
}

impl Default for Look {
    fn default() -> Look {
        Look { corner: None, way: [None; 2], opacity: 0.75, see: None, colour: 0, even: false, detail: true, percent: None, parts: PARTS.map(|p| p.2) }
    }
}

impl Look {
    fn of(says: impl Fn(&str) -> Option<String>) -> Look {
        let mut look = Look::default();
        let names = OTHERS.into_iter().chain(PARTS.map(|(variable, key, _)| (variable, key)));
        for (variable, key) in names {
            if let Some(value) = says(variable).filter(|v| !v.trim().is_empty()) {
                look.set(key, &value);
            }
        }
        look
    }

    /// An option by the menu's name for it; what is no value of it is its usual one. `false`: it is none of these.
    pub(super) fn set(&mut self, key: &str, value: &str) -> bool {
        let (value, usual) = (value.trim(), Look::default());
        let part = || value.trim_end_matches('%').parse::<f32>().ok().map(|n| n.clamp(0.0, 100.0) / 100.0);
        let off = matches!(value, "0" | "off" | "false" | "hidden");
        match key {
            "panel_corner" => {
                self.corner = match value {
                    "top-left" | "left" => Some([End::Near, End::Near]),
                    "top-right" | "right" => Some([End::Far, End::Near]),
                    "bottom-left" => Some([End::Near, End::Far]),
                    "bottom-right" => Some([End::Far, End::Far]),
                    "top-center" => Some([End::Middle, End::Near]),
                    "bottom-center" => Some([End::Middle, End::Far]),
                    _ => None,
                }
            }
            "panel_across" | "panel_down" => self.way[usize::from(key == "panel_down")] = value.trim_end_matches('%').parse().ok().map(|n: u32| n.min(100)),
            "panel_opacity" => self.opacity = part().unwrap_or(usual.opacity),
            "panel_color" => self.colour = COLOURS.iter().position(|c| c.0 == value).unwrap_or(0),
            "panel_font" => self.even = value == "consolas",
            "panel_small_detail" => self.detail = !off,
            "stats_see" => self.see = part(),
            "ui_pct" => self.percent = value.parse().ok().filter(|&n| n >= 50).map(|n: u32| n.min(400)),
            _ => match PARTS.iter().position(|p| p.1 == key) {
                Some(i) => self.parts[i] = if value.is_empty() { PARTS[i].2 } else { !off },
                None => return false,
            },
        }
        true
    }

    pub(super) fn has(&self, part: Part) -> bool {
        self.parts[part as usize]
    }

    /// The ground of every size but the whole one.
    pub(super) fn ground(&self) -> Ground {
        // (Some are light: words have to be read on them.)
        let dark = |c: u8| if self.colour > 1 { (u16::from(c) * 3 / 5) as u8 } else { c };
        Ground { colours: COLOURS[self.colour].1.map(|colour| colour.map(dark)), covers: self.opacity, even: self.even }
    }

    /// That of the whole one.
    pub(super) fn whole_ground(&self) -> Ground {
        Ground { covers: self.see.map_or(self.opacity, |see| 1.0 - see), ..self.ground() }
    }
}

static LOOK: Mutex<Option<Look>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<Look>> {
    LOOK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn from_start() -> Look {
    Look::of(|name| std::env::var(name).ok())
}

pub(super) fn now() -> Look {
    held().get_or_insert_with(from_start).clone()
}

/// The menu changes one of the options, by Darner's name for it (`panel_corner`, `panel_across`, `panel_down`, `panel_opacity`, `panel_color`, `panel_font`, `panel_small_detail`, `stats_*`): the
/// panel follows with its next figures. `false`: it is none of these.
#[allow(dead_code, reason = "for Darner's menu, which has these options")]
pub(crate) fn set(key: &str, value: &str) -> bool {
    held().get_or_insert_with(from_start).set(key, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_come_from_the_start_and_from_the_menu() {
        assert_eq!(Look::of(|_| None), Look::default());
        let says = [("DARNER_PANEL_CORNER", "bottom-right"), ("DARNER_PANEL_OPACITY", "100"), ("DARNER_PANEL_GRAPHS", "0"), ("DARNER_PANEL_COST", "1"), ("DARNER_UI_PCT", "20")];
        let mut look = Look::of(|name| says.iter().find(|s| s.0 == name).map(|s| s.1.to_owned()));
        assert_eq!((look.corner, look.opacity, look.percent), (Some([End::Far, End::Far]), 1.0, None));
        assert!(look.set("panel_corner", "top-center"));
        assert_eq!(look.corner, Some([End::Middle, End::Near]));
        assert!(!look.has(Part::Graphs) && look.has(Part::Cost) && look.has(Part::Fps));
        assert!(look.set("panel_color", "navy") && look.set("stats_see", "25%") && look.set("stats_graphs", "1") && look.set("panel_opacity", "much"));
        assert_eq!((look.ground().colours[0], look.see, look.has(Part::Graphs), look.opacity), ([8, 14, 34], Some(0.25), true, 0.75));
        assert_eq!((look.ground().covers, look.whole_ground().covers), (0.75, 0.75));
        assert!(look.set("panel_opacity", "100") && look.set("stats_see", ""));
        assert_eq!(look.whole_ground().covers, 1.0, "what is said of all counts for the whole one too");
        // Nothing said: both grounds are the menu's, and one sees through both alike.
        assert_eq!((Look::default().ground(), Look::default().ground().colours[0]), (Look::default().whole_ground(), theme::BG));
        assert!(!look.set("vignette", "off"));
        // The letters are the menu's, until the older ones are asked for: for the whole one and the small one.
        assert!(!look.ground().even && look.set("panel_font", "consolas"));
        assert!(look.ground().even && look.whole_ground().even);
        assert!(look.set("panel_font", "") && !look.ground().even);
        // Each part is where its name says.
        assert_eq!([Part::Fps, Part::Specs, Part::Cost].map(|p| PARTS[p as usize].1), ["stats_fps", "stats_specs", "stats_cost"]);
    }
}
