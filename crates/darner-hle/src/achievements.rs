//! Achievements: the title's own 54, kept on this PC.
//!
//! The title reports an achievement's progress the way it does on console: it
//! builds a `progressUpdate` body (`{ "id", "percentComplete" }` per
//! achievement) and hands it to its HTTP library. [`capture`] binds the
//! title's two body-setting imports of that library to wrappers that read the
//! body ([`parse`]) and pass it on unchanged; nothing about the title's own
//! logic is changed, and no game address is needed for it.
//!
//! Progress is kept in `%LOCALAPPDATA%\darner\Achievements\progress.txt`
//! (`id percent unlocked_unix` lines), a format an earlier achievement plugin
//! for this runtime also wrote there, so its players keep what they had.
//! A first unlock shows a notice through the overlay; F1 > Achievements lists
//! them ([`crate::settings`]), and the pause menu gets Achievements and
//! Darner menu entries ([`pause`]). Ported in part (credited in NOTICE.md).

pub mod capture;
pub mod hub;
pub mod icons;
mod parse;
#[cfg(windows)]
pub mod pause;
pub mod rarity;

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// The title's achievements in id order (id = index + 1): their gamerscore and
/// whether the title keeps the condition secret (the description is a hint).
/// The order and values were matched against ids the title sends (story
/// chapters in order, gamerscore summing to 1000).
pub const LIST: [(u32, bool); 54] = [
    (5, false),
    (20, false),
    (20, false),
    (20, false),
    (20, false),
    (50, false),
    (10, false),
    (25, false),
    (15, false),
    (15, false),
    (25, false),
    (25, false),
    (100, false),
    (40, false),
    (20, false),
    (40, false),
    (15, false),
    (20, false),
    (10, false),
    (10, false),
    (15, false),
    (15, false),
    (15, false),
    (30, false),
    (20, false),
    (15, false),
    (10, false),
    (15, false),
    (30, false),
    (30, false),
    (5, false),
    (20, false),
    (20, false),
    (20, false),
    (10, false),
    (10, false),
    (10, false),
    (10, false),
    (40, false),
    (10, false),
    (20, false),
    (20, false),
    (5, false),
    (5, false),
    (5, false),
    (5, true),
    (5, true),
    (5, true),
    (5, true),
    (5, false),
    (20, false),
    (15, false),
    (15, false),
    (15, false),
];

pub const COUNT: usize = LIST.len();

/// The gamerscore of all of them.
pub fn total_score() -> u32 {
    LIST.iter().map(|a| a.0).sum()
}

/// The locale key of achievement `index`'s name.
pub fn name_key(index: usize) -> String {
    format!("achievements.{:02}.name", index + 1)
}

/// The locale key of achievement `index`'s description.
pub fn desc_key(index: usize) -> String {
    format!("achievements.{:02}.desc", index + 1)
}

/// One achievement's progress: the most percent the title reported, and when
/// it was first unlocked (Unix seconds, `0` while locked).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub pct: u8,
    pub unlocked_at: u64,
}

impl Entry {
    pub fn unlocked(self) -> bool {
        self.unlocked_at != 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub items: [Entry; COUNT],
}

impl Default for Progress {
    fn default() -> Self {
        Progress { items: [Entry::default(); COUNT] }
    }
}

fn index(id: u64) -> Option<usize> {
    (1..=COUNT as u64).contains(&id).then(|| (id - 1) as usize)
}

impl Progress {
    /// Takes the title's report of `pct` percent for `id`; `true` when that is
    /// the achievement's first unlock. Percent never goes down.
    pub fn apply(&mut self, id: u32, pct: u32, now: u64) -> bool {
        let Some(at) = index(u64::from(id)) else {
            return false;
        };
        if pct > 100 {
            return false;
        }
        let was = self.items[at];
        let first = pct == 100 && was.unlocked_at == 0;
        self.items[at] = Entry {
            pct: was.pct.max(pct as u8),
            unlocked_at: if first { now.max(1) } else { was.unlocked_at },
        };
        first
    }

    /// How many are unlocked, and their gamerscore.
    pub fn unlocked(&self) -> (usize, u32) {
        self.items
            .iter()
            .zip(LIST)
            .filter(|(e, _)| e.unlocked())
            .fold((0, 0), |(n, score), (_, (g, _))| (n + 1, score + g))
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("# id percent unlocked_unix\n");
        for (id, e) in (1..=COUNT).zip(&self.items) {
            if *e != Entry::default() {
                let _ = writeln!(out, "{id} {} {}", e.pct, e.unlocked_at);
            }
        }
        out
    }

    /// Reads [`Self::to_text`]'s lines; anything else is skipped. A line seen
    /// twice keeps the higher percent and the earlier unlock.
    pub fn from_text(text: &str) -> Self {
        let mut p = Self::default();
        for line in text.lines() {
            let mut cols = line.split_ascii_whitespace();
            let (Some(id), Some(pct), Some(at), None) = (cols.next(), cols.next(), cols.next(), cols.next()) else {
                continue;
            };
            let (Ok(id), Ok(pct), Ok(at)) = (id.parse::<u64>(), pct.parse::<u64>(), at.parse::<u64>()) else {
                continue;
            };
            if let Some(i) = index(id) {
                let e = &mut p.items[i];
                e.pct = e.pct.max(pct.min(100) as u8);
                if at != 0 {
                    e.unlocked_at = if e.unlocked_at == 0 { at } else { e.unlocked_at.min(at) };
                }
            }
        }
        p
    }
}

/// `%LOCALAPPDATA%\darner\Achievements\progress.txt`.
pub fn file() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|d| !d.is_empty())
        .map(|d| PathBuf::from(d).join("darner").join("Achievements").join("progress.txt"))
}

/// The progress, read from [`file`] on first use.
static STATE: Mutex<Option<Progress>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Progress) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let p = guard.get_or_insert_with(|| {
        file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|t| Progress::from_text(&t))
            .unwrap_or_default()
    });
    f(p)
}

/// The progress now (for F1).
pub fn snapshot() -> Progress {
    with(|p| p.clone())
}

fn save(p: &Progress) {
    let Some(path) = file() else { return };
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, p.to_text())?;
        std::fs::rename(&tmp, &path)
    };
    if let Err(e) = write() {
        tracing::warn!(error = %e, path = %path.display(), "achievements: progress not saved");
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Whether achievements are on: F1 > Display and info > Achievements, kept as
/// `DARNER_ACHIEVEMENTS` (`0` = off; read once, at the start). Off, the title's
/// updates are not read, nothing is kept or shown and the pause menu has no
/// Achievements entry.
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on_by(std::env::var("DARNER_ACHIEVEMENTS").ok().as_deref()))
}

fn on_by(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), Some("0" | "off" | "false"))
}

/// Takes the title's reports: keeps them, saves when anything changed, and
/// shows a notice for each first unlock.
pub(crate) fn record(events: &[(u32, u32)]) {
    if !enabled() {
        return;
    }
    let unlocked: Vec<usize> = with(|p| {
        let before = p.clone();
        let t = now();
        let firsts: Vec<usize> = events.iter().filter(|&&(id, pct)| p.apply(id, pct, t)).map(|&(id, _)| id as usize - 1).collect();
        if *p != before {
            save(p);
        }
        firsts
    });
    for &(id, pct) in events {
        tracing::info!(id, pct, "achievements: progress");
    }
    let any = !unlocked.is_empty();
    for i in unlocked {
        tracing::info!(id = i + 1, "achievements: unlocked");
        notice(i);
    }
    if any {
        hub::changed();
    }
}

/// `YYYY-MM-DD` (UTC) of Unix seconds.
pub(crate) fn date(secs: u64) -> String {
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = (secs / 86_400) as i64 + 719_468;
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

/// The lines of an unlock notice: the heading, then the name and gamerscore.
pub fn notice_lines(index: usize) -> Vec<String> {
    vec![
        darner_core::i18n::text("achievements.unlocked").to_uppercase(),
        darner_core::i18n::format("achievements.unlocked.line", &[&darner_core::i18n::text(&name_key(index)), &LIST[index].0]),
    ]
}

fn notice(index: usize) {
    darner_gpu::overlay::display::notice(notice_lines(index));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_off_value_turns_them_off() {
        assert!(on_by(None) && on_by(Some("1")) && on_by(Some("")));
        assert!(!on_by(Some("0")) && !on_by(Some(" off ")) && !on_by(Some("false")));
    }

    #[test]
    fn dates() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(951_782_400), "2000-02-29");
        assert_eq!(date(1_797_379_200), "2026-12-16");
    }

    #[test]
    fn the_list_adds_up_to_1000() {
        assert_eq!(total_score(), 1000);
        assert_eq!(COUNT, 54);
    }

    #[test]
    fn the_saved_text_reads_back_and_keeps_old_lines() {
        let old = "# id percent unlocked_unix\n1 100 123\n34 74 0\n";
        let mut p = Progress::from_text(old);
        assert_eq!(p.to_text(), old);
        assert!(!p.apply(34, 20, 55), "lower percent is no unlock");
        assert_eq!(p.items[33].pct, 74, "percent never goes down");
        assert!(p.apply(34, 100, 456));
        assert!(!p.apply(34, 100, 500), "a second 100 is not a second unlock");
        assert_eq!(p.items[33].unlocked_at, 456);
        assert_eq!(Progress::from_text(&p.to_text()), p);
        assert_eq!(p.unlocked(), (2, 5 + 20));
    }

    #[test]
    fn bad_ids_and_percents_change_nothing() {
        let mut p = Progress::default();
        assert!(!p.apply(0, 100, 1));
        assert!(!p.apply(55, 100, 1));
        assert!(!p.apply(1, 101, 1));
        assert_eq!(p, Progress::default());
        let read = Progress::from_text("x\n0 100 5\n55 100 5\n2 100\n3 50 0 9\n");
        assert_eq!(read, Progress::default());
    }

    #[test]
    fn a_repeated_line_keeps_the_best_of_both() {
        let p = Progress::from_text("5 40 0\n5 100 900\n5 90 300\n");
        assert_eq!(p.items[4], Entry { pct: 100, unlocked_at: 300 });
    }

    #[test]
    fn every_locale_names_and_describes_every_achievement() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        for f in std::fs::read_dir(&dir).expect("locales") {
            let path = f.expect("entry").path();
            let text = std::fs::read_to_string(&path).expect("read");
            let json: serde_json::Value = serde_json::from_str(&text).expect("json");
            let messages = &json["messages"];
            let mut keys = vec!["achievements.unlocked".to_owned(), "achievements.unlocked.line".to_owned()];
            keys.extend(["rare", "share", "sort", "rarest", "common"].map(|k| format!("achievements.hub.{k}")));
            for i in 0..COUNT {
                keys.push(name_key(i));
                keys.push(desc_key(i));
            }
            for k in keys {
                assert!(
                    messages[&k].as_str().is_some_and(|s| !s.is_empty()),
                    "{} lacks {k}",
                    path.display()
                );
            }
        }
    }
}
