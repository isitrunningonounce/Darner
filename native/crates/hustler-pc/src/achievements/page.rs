//! The achievements' page, which the pause menu's entry opens (`super::pause`): what it lists and what is chosen; [`crate::panels`] gives it the
//! player's keys and pads, which the game does not get meanwhile, and paints it. (Darner's `achievements/hub.rs`, GPL-3.0-or-later.)
//!
//! Up and down go through a page, left and right to another, LB and RB (Q and E) to another tab, A or Enter pins the chosen one or no longer,
//! B, Esc or Backspace goes back to the pause menu. Pins are kept beside the progress, in Darner's `pinned-achievements.txt`.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::{Progress, SECRET, WORTH, text};
use crate::panels::awards::{HubDetail, HubRow, HubView, Prompts, set_background, set_icons};

/// Rows a page.
const ROWS: usize = 8;
/// The filter tabs.
const TABS: [&str; 4] = ["achievements.hub.all", "achievements.hub.unlocked", "achievements.hub.locked", "achievements.hub.pinned"];

/// What the player wants of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Go {
    Up,
    Down,
    PageBefore,
    PageAfter,
    TabBefore,
    TabAfter,
    Pin,
    Back,
}

#[derive(Debug)]
struct Hub {
    tab: usize,
    /// The chosen one's place in the tab's list.
    at: usize,
    /// Read once.
    pins: Option<Vec<usize>>,
    save_failed: bool,
    /// A pad was used last: its buttons are shown.
    pad: bool,
    opened: Option<Instant>,
}

/// The key that opened the page may be heard of only now, and pins nothing.
const LATE: Duration = Duration::from_millis(200);

static OPEN: AtomicBool = AtomicBool::new(false);
static HUB: Mutex<Hub> = Mutex::new(Hub { tab: 0, at: 0, pins: None, save_failed: false, pad: false, opened: None });

fn hub() -> MutexGuard<'static, Hub> {
    HUB.lock().unwrap_or_else(PoisonError::into_inner)
}

fn pins_file() -> Option<std::path::PathBuf> {
    super::file().map(|f| f.with_file_name("pinned-achievements.txt"))
}

/// The ids (1-based) in the pins file, one a line.
fn read_pins(text: &str) -> Vec<usize> {
    let mut pins = Vec::new();
    for id in text.lines().filter_map(|l| l.trim().parse::<usize>().ok()) {
        if (1..=WORTH.len()).contains(&id) && !pins.contains(&(id - 1)) {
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
    (0..WORTH.len())
        .filter(|&i| match tab {
            1 => p.0[i].got > 0,
            2 => p.0[i].got == 0,
            3 => pins.contains(&i),
            _ => true,
        })
        .collect()
}

pub(crate) fn is_open() -> bool {
    OPEN.load(Relaxed)
}

/// Opens it over the pause menu, which the pads and keys then no longer reach.
pub(super) fn open() {
    if !crate::panels::there_are_any() {
        return;
    }
    // The pictures are read once, by a thread of their own; the page has them once they are there.
    static PICTURES: std::sync::Once = std::sync::Once::new();
    PICTURES.call_once(|| {
        let read = || {
            set_icons(super::pictures::load());
            if let Some((w, h, bgr)) = super::pictures::background() {
                set_background(w, h, bgr);
            }
            crate::panels::page_changed();
        };
        let _ = std::thread::Builder::new().name("pc-achievement-pictures".into()).spawn(read);
    });
    {
        let mut h = hub();
        h.pins.get_or_insert_with(|| pins_file().and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(Vec::new, |t| read_pins(&t)));
        h.pad = hustler_input::last_pad_used().is_some();
        h.opened = Some(Instant::now());
    }
    OPEN.store(true, Relaxed);
    tracing::info!("achievements: the page is open");
    crate::panels::page_changed();
}

/// Does what the player wants, with a pad or a key.
pub(crate) fn go(what: Go, pad: bool) {
    let mut h = hub();
    if what == Go::Pin && !pad && h.opened.is_some_and(|at| at.elapsed() < LATE) {
        return;
    }
    h.pad = pad;
    if what == Go::Back {
        OPEN.store(false, Relaxed);
        return tracing::info!("achievements: the page is closed");
    }
    let list = listed(h.tab, &super::progress(), h.pins());
    let last = list.len().saturating_sub(1);
    match what {
        Go::Up => h.at = h.at.saturating_sub(1),
        Go::Down => h.at = (h.at + 1).min(last),
        Go::PageBefore => h.at = h.at.saturating_sub(ROWS),
        Go::PageAfter => h.at = (h.at + ROWS).min(last),
        Go::TabBefore => (h.tab, h.at) = ((h.tab + TABS.len() - 1) % TABS.len(), 0),
        Go::TabAfter => (h.tab, h.at) = ((h.tab + 1) % TABS.len(), 0),
        Go::Pin | Go::Back => {
            if let Some(&id) = list.get(h.at) {
                let pins = h.pins.get_or_insert_default();
                match pins.iter().position(|&x| x == id) {
                    Some(at) => _ = pins.remove(at),
                    None => pins.push(id),
                }
                h.save_failed = save_pins(h.pins()).inspect_err(|e| tracing::warn!("achievements: the pins are not kept: {e}")).is_err();
            }
        }
    }
}

impl Hub {
    fn pins(&self) -> &[usize] {
        self.pins.as_deref().unwrap_or_default()
    }
}

/// The page as it is to be painted; none while it is not open.
pub(crate) fn shown() -> Option<HubView> {
    is_open().then(|| view(&mut hub(), &super::progress()))
}

fn save_pins(pins: &[usize]) -> std::io::Result<()> {
    let Some(f) = pins_file() else { return Ok(()) };
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(f, pins_text(pins))
}

fn view(h: &mut Hub, p: &Progress) -> HubView {
    let list = listed(h.tab, p, h.pins());
    h.at = h.at.min(list.len().saturating_sub(1));
    let (page, selected) = (h.at / ROWS, h.at % ROWS);
    let pages = list.len().div_ceil(ROWS).max(1);
    let name = |i: usize| text(&format!("achievements.{:02}.name", i + 1));
    let rows = list
        .iter()
        .skip(page * ROWS)
        .take(ROWS)
        .map(|&i| HubRow { index: i, name: name(i), points: WORTH[i], unlocked: p.0[i].got > 0, pinned: h.pins().contains(&i) })
        .collect();
    let detail = list.get(h.at).map(|&i| {
        let e = p.0[i];
        let mut description = text(&format!("achievements.{:02}.desc", i + 1));
        if SECRET.contains(&(i + 1)) {
            description = filled("achievements.secret", &description);
        }
        let note = if e.got > 0 {
            filled("achievements.unlocked_on", &date(e.got))
        } else if e.percent > 0 {
            format!("{}%", e.percent)
        } else {
            String::new()
        };
        HubDetail {
            index: i,
            name: name(i),
            description,
            status: text(if e.got > 0 { "achievements.hub.unlocked_one" } else { "achievements.hub.locked_one" }),
            unlocked: e.got > 0,
            points: WORTH[i],
            note,
        }
    });
    let got = || p.0.iter().zip(WORTH).filter(|(e, _)| e.got > 0);
    let (n, score) = (got().count(), got().map(|(_, worth)| worth).sum::<u32>());
    let pinned = list.get(h.at).is_some_and(|i| h.pins().contains(i));
    HubView {
        title: text("achievements.title"),
        tabs: TABS.iter().map(|k| text(k)).collect(),
        tab: h.tab,
        count_left: filled("achievements.hub.count", &list.len().to_string()),
        count_right: filled("achievements.hub.count_unlocked", &n.to_string()),
        rows,
        selected,
        page,
        pages,
        counter: if list.is_empty() { String::new() } else { format!("{} / {}", h.at + 1, list.len()) },
        empty: list.is_empty().then(|| text("achievements.hub.empty")),
        detail,
        progress_label: text("achievements.hub.progress"),
        progress: n as f32 / WORTH.len() as f32,
        score: format!("{score} / {}", WORTH.iter().sum::<u32>()),
        score_label: text("achievements.hub.gamerscore"),
        earned: format!("{n} / {}", WORTH.len()),
        earned_label: text("achievements.hub.unlocked"),
        primary: list.get(h.at).map(|_| text(if pinned { "achievements.hub.unpin" } else { "achievements.hub.pin" })),
        back: text("achievements.hub.back"),
        prompts: match hustler_input::last_pad_used() {
            _ if !h.pad => Prompts::Keys,
            Some(true) => Prompts::PlayStation,
            _ => Prompts::Xbox,
        },
        note: if h.save_failed { text("achievements.hub.pins_not_saved") } else { String::new() },
    }
}

fn filled(key: &str, with: &str) -> String {
    text(key).replace("{0}", with)
}

/// The day, as Howard Hinnant counts them.
fn date(seconds: u64) -> String {
    let z = (seconds / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(listed(0, &p, &[]).len(), WORTH.len());
        assert_eq!(listed(1, &p, &[]), vec![1, 3]);
        assert_eq!(listed(2, &p, &[]).len(), WORTH.len() - 2);
        assert_eq!(listed(3, &p, &[7, 0]), vec![0, 7]);
    }

    #[test]
    fn the_view_pages_eight_rows_and_keeps_the_cursor_in_the_list() {
        let mut h = Hub { tab: 0, at: 9, pins: None, save_failed: false, pad: false, opened: None };
        let v = view(&mut h, &Progress::default());
        assert_eq!((v.page, v.selected, v.pages, v.rows.len()), (1, 1, 7, ROWS));
        assert_eq!(v.counter, "10 / 54");
        let mut h = Hub { tab: 1, at: 30, pins: None, save_failed: false, pad: false, opened: None };
        let v = view(&mut h, &Progress::default());
        assert!(v.rows.is_empty() && v.detail.is_none() && v.empty.is_some() && h.at == 0);
    }

    #[test]
    fn days() {
        assert_eq!([0, 951_782_400, 1_797_379_200].map(date), ["1970-01-01", "2000-02-29", "2026-12-16"]);
    }
}
