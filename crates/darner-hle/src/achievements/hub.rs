//! The achievements hub: the full-screen page the pause menu's Achievements
//! entry opens (`super::pause`), painted by `darner_gpu::overlay::hub`.
//!
//! While it shows, the title gets no input ([`input`] says so to the input
//! path): up and down move (pad, arrows), left and right a page, LB and RB
//! (Q and E) the filter tab (All, Unlocked, Locked, Pinned), A or Enter pins
//! or unpins the selected one, B, Esc or Backspace closes it back to the
//! title's pause menu. Pins are kept beside the progress, in
//! `pinned-achievements.txt`. Ported in part (credited in NOTICE.md).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use darner_gpu::overlay::hub::{HubDetail, HubRow, HubView, Prompts};

use super::{COUNT, LIST, Progress};

/// Rows a page.
pub const ROWS: usize = 8;
/// The filter tabs.
const TABS: [&str; 4] = ["achievements.hub.all", "achievements.hub.unlocked", "achievements.hub.locked", "achievements.hub.pinned"];

/// The navigation the input path hands over, as held now.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Nav {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub prev_tab: bool,
    pub next_tab: bool,
    pub select: bool,
    pub back: bool,
    /// A pad was used last (prompts show pad buttons).
    pub pad: bool,
}

impl Nav {
    fn bits(self) -> u16 {
        [self.up, self.down, self.left, self.right, self.prev_tab, self.next_tab, self.select, self.back]
            .iter()
            .enumerate()
            .fold(0, |b, (i, &on)| b | (u16::from(on) << i))
    }
}

#[derive(Debug, Default)]
struct Hub {
    open: bool,
    tab: usize,
    /// The selected one's place in the tab's list.
    at: usize,
    pins: Vec<usize>,
    pins_read: bool,
    save_failed: bool,
    /// What was held at the last poll (edges), and when a held move repeats next.
    held: u16,
    repeat_at: Option<Instant>,
    pad: bool,
    /// Input stays held from the title until everything is let go after closing.
    draining: bool,
    shown: Option<HubView>,
}

static HUB: Mutex<Hub> = Mutex::new(Hub {
    open: false,
    tab: 0,
    at: 0,
    pins: Vec::new(),
    pins_read: false,
    save_failed: false,
    held: 0,
    repeat_at: None,
    pad: false,
    draining: false,
    shown: None,
});

fn t(key: &str) -> &str {
    darner_core::i18n::text(key)
}

fn pins_file() -> Option<std::path::PathBuf> {
    super::file().map(|f| f.with_file_name("pinned-achievements.txt"))
}

/// The ids (1-based) in the pins file, one a line.
fn read_pins(text: &str) -> Vec<usize> {
    let mut pins = Vec::new();
    for id in text.lines().filter_map(|l| l.trim().parse::<usize>().ok()) {
        if (1..=COUNT).contains(&id) && !pins.contains(&(id - 1)) {
            pins.push(id - 1);
        }
    }
    pins
}

fn pins_text(pins: &[usize]) -> String {
    pins.iter().map(|i| format!("{}\n", i + 1)).collect()
}

/// The achievements a tab lists, in the title's order.
fn listed(tab: usize, p: &Progress, pins: &[usize]) -> Vec<usize> {
    (0..COUNT)
        .filter(|&i| match tab {
            1 => p.items[i].unlocked(),
            2 => !p.items[i].unlocked(),
            3 => pins.contains(&i),
            _ => true,
        })
        .collect()
}

/// Opens the hub (the pause menu's Achievements entry).
pub fn open() {
    if !super::enabled() {
        return;
    }
    let mut h = HUB.lock().unwrap_or_else(|e| e.into_inner());
    if !h.pins_read {
        h.pins_read = true;
        h.pins = pins_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| read_pins(&t)).unwrap_or_default();
    }
    // The pictures, read once on a thread of their own; the page shows them when read.
    static PICTURES: std::sync::Once = std::sync::Once::new();
    PICTURES.call_once(|| {
        let _ = std::thread::Builder::new().name("achievement pictures".into()).spawn(|| {
            darner_gpu::overlay::hub::set_icons(super::icons::load());
            if let Some((w, h, bgr)) = super::icons::background() {
                darner_gpu::overlay::hub::set_background(w, h, bgr);
            }
            let mut h = HUB.lock().unwrap_or_else(|e| e.into_inner());
            if h.open {
                h.shown = None;
                refresh(&mut h);
            }
        });
    });
    h.open = true;
    h.draining = true;
    h.shown = None;
    h.repeat_at = None;
    tracing::info!("achievements: hub opened");
    refresh(&mut h);
}

/// Whether the hub is open.
pub fn is_open() -> bool {
    HUB.lock().unwrap_or_else(|e| e.into_inner()).open
}

/// Takes the input path's navigation; `true` while the title must get no input
/// (the hub is open, or the press that closed it is still held).
pub fn input(nav: Nav) -> bool {
    let mut h = HUB.lock().unwrap_or_else(|e| e.into_inner());
    let bits = nav.bits();
    if !h.open {
        if h.draining && bits == 0 {
            h.draining = false;
        }
        h.held = bits;
        return h.draining;
    }
    // The press that opened the hub is not one of its own.
    if h.draining {
        if bits & (1 << 6) == 0 {
            h.draining = false;
        }
        h.held = bits & !(1 << 6);
        return true;
    }
    let fresh = bits & !h.held;
    let now = Instant::now();
    // Up and down repeat while held.
    let moving = bits & 0b11;
    let repeat = moving != 0 && fresh & 0b11 == 0 && h.repeat_at.is_some_and(|at| now >= at);
    if fresh & 0b11 != 0 {
        h.repeat_at = Some(now + Duration::from_millis(400));
    } else if repeat {
        h.repeat_at = Some(now + Duration::from_millis(80));
    } else if moving == 0 {
        h.repeat_at = None;
    }
    let step = |mask: u16| fresh & mask != 0 || (repeat && bits & mask != 0);
    h.held = bits;
    if nav.pad != h.pad {
        h.pad = nav.pad;
    }
    let p = super::snapshot();
    let n = listed(h.tab, &p, &h.pins).len();
    if fresh & (1 << 7) != 0 {
        close(&mut h);
        return true;
    }
    if fresh & (1 << 4) != 0 {
        h.tab = (h.tab + TABS.len() - 1) % TABS.len();
        h.at = 0;
    }
    if fresh & (1 << 5) != 0 {
        h.tab = (h.tab + 1) % TABS.len();
        h.at = 0;
    }
    if step(1 << 0) {
        h.at = h.at.saturating_sub(1);
    }
    if step(1 << 1) && n > 0 {
        h.at = (h.at + 1).min(n - 1);
    }
    if fresh & (1 << 2) != 0 {
        h.at = h.at.saturating_sub(ROWS);
    }
    if fresh & (1 << 3) != 0 && n > 0 {
        h.at = (h.at + ROWS).min(n - 1);
    }
    if fresh & (1 << 6) != 0 {
        let list = listed(h.tab, &p, &h.pins);
        if let Some(&id) = list.get(h.at) {
            match h.pins.iter().position(|&x| x == id) {
                Some(at) => {
                    h.pins.remove(at);
                }
                None => h.pins.push(id),
            }
            h.save_failed = save_pins(&h.pins).is_err();
        }
    }
    refresh(&mut h);
    true
}

fn save_pins(pins: &[usize]) -> std::io::Result<()> {
    let Some(f) = pins_file() else { return Ok(()) };
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(f, pins_text(pins))
}

fn close(h: &mut Hub) {
    h.open = false;
    h.draining = true;
    h.shown = None;
    darner_gpu::overlay::hub::hide();
    tracing::info!("achievements: hub closed");
}

/// Shows the hub again when what it shows changed (progress too: an unlock
/// while it is open shows at the next poll).
fn refresh(h: &mut Hub) {
    let v = view(h, &super::snapshot());
    if h.shown.as_ref() != Some(&v) {
        darner_gpu::overlay::hub::show(v.clone());
        h.shown = Some(v);
    }
}

fn view(h: &mut Hub, p: &Progress) -> HubView {
    let list = listed(h.tab, p, &h.pins);
    h.at = h.at.min(list.len().saturating_sub(1));
    let (page, selected) = (h.at / ROWS, h.at % ROWS);
    let pages = list.len().div_ceil(ROWS).max(1);
    let name = |i: usize| t(&super::name_key(i)).to_owned();
    let rows = list
        .iter()
        .skip(page * ROWS)
        .take(ROWS)
        .map(|&i| HubRow { index: i, name: name(i), points: LIST[i].0, unlocked: p.items[i].unlocked(), pinned: h.pins.contains(&i) })
        .collect();
    let detail = list.get(h.at).map(|&i| {
        let e = p.items[i];
        let mut description = t(&super::desc_key(i)).to_owned();
        if LIST[i].1 {
            description = darner_core::i18n::format("achievements.secret", &[&description]);
        }
        let note = if e.unlocked() {
            darner_core::i18n::format("achievements.unlocked_on", &[&super::date(e.unlocked_at)])
        } else if e.pct > 0 {
            format!("{}%", e.pct)
        } else {
            String::new()
        };
        HubDetail {
            index: i,
            name: name(i),
            description,
            status: t(if e.unlocked() { "achievements.hub.unlocked_one" } else { "achievements.hub.locked_one" }).to_owned(),
            unlocked: e.unlocked(),
            points: LIST[i].0,
            note,
        }
    });
    let (n, score) = p.unlocked();
    let pinned = list.get(h.at).is_some_and(|i| h.pins.contains(i));
    HubView {
        title: t("achievements.title").to_owned(),
        tabs: TABS.iter().map(|k| t(k).to_owned()).collect(),
        tab: h.tab,
        count_left: darner_core::i18n::format("achievements.hub.count", &[&list.len()]),
        count_right: darner_core::i18n::format("achievements.hub.count_unlocked", &[&n]),
        rows,
        selected,
        page,
        pages,
        counter: if list.is_empty() { String::new() } else { format!("{} / {}", h.at + 1, list.len()) },
        empty: list.is_empty().then(|| t("achievements.hub.empty").to_owned()),
        detail,
        progress_label: t("achievements.hub.progress").to_owned(),
        progress: n as f32 / COUNT as f32,
        score: format!("{score} / {}", super::total_score()),
        score_label: t("achievements.hub.gamerscore").to_owned(),
        earned: format!("{n} / {COUNT}"),
        earned_label: t("achievements.hub.unlocked").to_owned(),
        primary: list.get(h.at).map(|_| t(if pinned { "achievements.hub.unpin" } else { "achievements.hub.pin" }).to_owned()),
        back: t("achievements.hub.back").to_owned(),
        prompts: if h.pad { pad_prompts() } else { Prompts::Keys },
        note: if h.save_failed { t("achievements.hub.pins_not_saved").to_owned() } else { String::new() },
    }
}

/// The button style the title's own prompts show now (`darner run`'s choice:
/// `None` Xbox, else key caps or PlayStation), set once at the start.
static STYLE: std::sync::OnceLock<fn() -> Option<darner_game::prompts::Style>> = std::sync::OnceLock::new();

/// Gives the page the title's prompt style, so its pad buttons match the game's.
pub fn set_prompt_style(style: fn() -> Option<darner_game::prompts::Style>) {
    let _ = STYLE.set(style);
}

/// The pad buttons shown: PlayStation where the title shows PlayStation
/// symbols, or shows key caps while a PlayStation pad was used last; else Xbox.
fn pad_prompts() -> Prompts {
    use crate::modules::gameinput::{LastInput, last_input};
    let playstation_last = last_input() == Some(LastInput::PlayStationPad);
    let style = STYLE.get().map(|f| f());
    pad_prompts_of(style, playstation_last)
}

fn pad_prompts_of(style: Option<Option<darner_game::prompts::Style>>, playstation_last: bool) -> Prompts {
    use darner_game::prompts::Style;
    match style {
        Some(Some(Style::PlayStation)) => Prompts::PlayStation,
        Some(None) => Prompts::Xbox,
        Some(Some(Style::KeyCaps | Style::DrivingKeyCaps | Style::MenuKeyCaps)) | None => {
            if playstation_last {
                Prompts::PlayStation
            } else {
                Prompts::Xbox
            }
        }
    }
}

/// Called after an unlock: an open hub shows it.
pub(super) fn changed() {
    let mut h = HUB.lock().unwrap_or_else(|e| e.into_inner());
    if h.open {
        refresh(&mut h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_buttons_follow_the_titles_prompts() {
        use darner_game::prompts::Style;
        assert_eq!(pad_prompts_of(Some(Some(Style::PlayStation)), false), Prompts::PlayStation);
        assert_eq!(pad_prompts_of(Some(None), true), Prompts::Xbox, "Xbox asked stays Xbox");
        assert_eq!(pad_prompts_of(Some(Some(Style::KeyCaps)), true), Prompts::PlayStation);
        assert_eq!(pad_prompts_of(Some(Some(Style::KeyCaps)), false), Prompts::Xbox);
        assert_eq!(pad_prompts_of(None, false), Prompts::Xbox);
    }

    #[test]
    fn pins_read_back_and_skip_bad_lines() {
        assert_eq!(read_pins("3\n1\nx\n0\n55\n3\n"), vec![2, 0]);
        assert_eq!(read_pins(&pins_text(&[5, 0, 53])), vec![5, 0, 53]);
    }

    #[test]
    fn tabs_filter_unlocked_locked_and_pinned() {
        let mut p = Progress::default();
        p.apply(2, 100, 10);
        p.apply(4, 100, 10);
        assert_eq!(listed(0, &p, &[]).len(), COUNT);
        assert_eq!(listed(1, &p, &[]), vec![1, 3]);
        assert_eq!(listed(2, &p, &[]).len(), COUNT - 2);
        assert_eq!(listed(3, &p, &[7, 0]), vec![0, 7]);
    }

    #[test]
    fn the_view_pages_eight_rows_and_keeps_the_cursor_in_the_list() {
        let mut h = Hub { at: 9, ..Hub::default() };
        let v = view(&mut h, &Progress::default());
        assert_eq!((v.page, v.selected, v.pages, v.rows.len()), (1, 1, 7, ROWS));
        assert_eq!(v.counter, "10 / 54");
        let mut h = Hub { at: 30, tab: 1, ..Hub::default() };
        let v = view(&mut h, &Progress::default());
        assert!(v.rows.is_empty() && v.detail.is_none() && v.empty.is_some() && h.at == 0);
    }
}
