//! The game's achievements, kept on this PC.
//!
//! The engine counts how far each of them is and keeps that in a table; what it then sends to the console's online library arrives nowhere here. The
//! one function that puts a new count into the table is looked at on its way in: the achievement's number and its percent. They are kept in the file
//! Darner keeps them in, line by line the same, so a player has one list whichever of the two they play with.
//!
//! `DARNER_ACHIEVEMENTS=0`: none of this. (List, file and rules from Darner, `darner-hle` `achievements.rs`, GPL-3.0-or-later.)
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use darner_loader::callhook::{Regs, hook_entry};

use crate::panels;

pub(crate) mod page;
pub(crate) mod pause;
mod pictures;
/// (The classic version's own file: one place for the numbers.)
#[path = "../../../../crates/darner-hle/src/achievements/rarity.rs"]
mod rarity;

/// `(which, its place in the table, flags)`: the place holds the achievement's number and its percent. Eight registers are saved first.
const COUNTED: usize = 0x220_C530;
const ENTRY: [u8; 12] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53];
const NUMBER: u64 = 0x10;
const PERCENT: u64 = 0x14;

/// How many there are, by number from 1 on, and what each is worth.
const WORTH: [u32; 55] = [
    5, 20, 20, 20, 20, 50, 10, 25, 15, 15, 25, 25, 100, 40, 20, 40, 15, 20, 10, 10, 15, 15, 15, 30, 20, 15, 10, 15, 30, 30, 5, 20, 20, 20, 10, 10, 10,
    10, 40, 10, 20, 20, 5, 5, 5, 5, 5, 5, 5, 5, 20, 15, 15, 15, 0,
];
/// Place of the last, which the console's own service gives for all others together: the game says nothing of it, so it is worked out here and is not
/// in the file.
const ALL: usize = WORTH.len() - 1;
/// Of these the game does not say how they are come by.
const SECRET: std::ops::RangeInclusive<usize> = 46..=49;

/// Darner's own texts, by language, named as [`darner_core::i18n::language_tag`] names them.
const TEXTS: [(&str, &str); 12] = [
    ("en", include_str!("../../../../locales/en.json")),
    ("cs", include_str!("../../../../locales/cs.json")),
    ("de", include_str!("../../../../locales/de.json")),
    ("es", include_str!("../../../../locales/es.json")),
    ("fr", include_str!("../../../../locales/fr.json")),
    ("it", include_str!("../../../../locales/it.json")),
    ("pl", include_str!("../../../../locales/pl.json")),
    ("pt-BR", include_str!("../../../../locales/pt-BR.json")),
    ("ru", include_str!("../../../../locales/ru.json")),
    ("tr", include_str!("../../../../locales/tr.json")),
    ("zh-CN", include_str!("../../../../locales/zh-CN.json")),
    ("zh-TW", include_str!("../../../../locales/zh-TW.json")),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Entry {
    percent: u8,
    /// When it was got (seconds since 1970); nought: not yet.
    got: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Progress([Entry; WORTH.len()]);

impl Default for Progress {
    fn default() -> Self {
        Progress([Entry::default(); WORTH.len()])
    }
}

impl Progress {
    /// The game says that `number` is at `percent`. Whether it is got by that. (It never goes back.)
    fn apply(&mut self, number: u32, percent: u32, now: u64) -> bool {
        let Some(entry) = (number as usize).checked_sub(1).and_then(|i| self.0[..ALL].get_mut(i)).filter(|_| percent <= 100) else { return false };
        entry.percent = entry.percent.max(percent as u8);
        let first = percent == 100 && entry.got == 0;
        if first {
            entry.got = now.max(1);
        }
        self.sum();
        first
    }

    /// Brings the one for all others to where they are: got with the last of them.
    fn sum(&mut self) {
        let (others, all) = self.0.split_at_mut(ALL);
        let got = others.iter().filter(|e| e.got > 0).count();
        all[0].percent = (got * 100 / ALL) as u8;
        all[0].got = if got == ALL { others.iter().map(|e| e.got).max().unwrap_or(0) } else { 0 };
    }

    fn text(&self) -> String {
        let mut text = String::from("# id percent unlocked_unix\n");
        for (i, e) in self.0[..ALL].iter().enumerate().filter(|(_, e)| **e != Entry::default()) {
            let _ = writeln!(text, "{} {} {}", i + 1, e.percent, e.got);
        }
        text
    }

    /// (What is no such line is passed over; of two for the same one the better of each counts.)
    fn of(text: &str) -> Progress {
        let mut all = Progress::default();
        for line in text.lines() {
            let numbers: Option<Vec<u64>> = line.split_ascii_whitespace().map(|n| n.parse().ok()).collect();
            let Some([number, percent, got]) = numbers.as_deref() else { continue };
            let Some(e) = usize::try_from(*number).ok().and_then(|n| all.0[..ALL].get_mut(n.checked_sub(1)?)) else { continue };
            e.percent = e.percent.max((*percent).min(100) as u8);
            e.got = if e.got == 0 || *got == 0 { e.got.max(*got) } else { e.got.min(*got) };
        }
        all.sum();
        all
    }

    /// (A file that cannot be read is not one without lines: it would be written over.)
    fn read(file: &Path) -> std::io::Result<Progress> {
        match std::fs::read_to_string(file) {
            Ok(text) => Ok(Progress::of(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Progress::default()),
            Err(e) => Err(e),
        }
    }

    fn write(&self, file: &Path) -> std::io::Result<()> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let new = file.with_extension("tmp");
        std::fs::write(&new, self.text())?;
        std::fs::rename(&new, file)
    }
}

/// Where Darner has them: in its folder (`DARNER_HOME`, else `%LOCALAPPDATA%\darner`).
fn file() -> Option<PathBuf> {
    let of = |name: &str| std::env::var_os(name).filter(|folder| !folder.is_empty()).map(PathBuf::from);
    places(of("DARNER_HOME"), of("LOCALAPPDATA")).0
}

/// Where they were whatever `DARNER_HOME` said, if that is somewhere else.
fn former() -> Option<PathBuf> {
    let of = |name: &str| std::env::var_os(name).filter(|folder| !folder.is_empty()).map(PathBuf::from);
    places(of("DARNER_HOME"), of("LOCALAPPDATA")).1
}

fn places(home: Option<PathBuf>, local: Option<PathBuf>) -> (Option<PathBuf>, Option<PathBuf>) {
    let in_folder = |folder: PathBuf| folder.join("Achievements").join("progress.txt");
    let own = local.map(|local| in_folder(local.join("darner")));
    match home.map(in_folder) {
        Some(file) => {
            let former = own.filter(|own| *own != file);
            (Some(file), former)
        }
        None => (own, None),
    }
}

/// A file beside them to be read: the one in Darner's folder, or where they were before while there is none.
fn beside(name: impl AsRef<Path>) -> Option<PathBuf> {
    found(file(), former(), name.as_ref())
}

fn found(file: Option<PathBuf>, former: Option<PathBuf>, name: &Path) -> Option<PathBuf> {
    [file, former].into_iter().flatten().filter_map(|f| Some(f.parent()?.join(name))).find(|f| f.is_file())
}

/// What `file` has together with what `former` has, which stays as it is. Something new of that is written at once: that folder may go some day.
fn together(file: &Path, former: Option<&Path>) -> std::io::Result<Progress> {
    let own = Progress::read(file)?;
    let Some(former) = former else { return Ok(own) };
    let old = match Progress::read(former) {
        Ok(old) => old,
        Err(e) => {
            tracing::warn!("achievements: those in {} are left out this time: {e}", former.display());
            return Ok(own);
        }
    };
    let all = Progress::of(&(own.text() + &old.text()));
    if all != own {
        match all.write(file) {
            Ok(()) => tracing::info!("achievements: those in {} are taken over", former.display()),
            Err(e) => tracing::warn!("achievements: not kept in {}: {e}", file.display()),
        }
    }
    Ok(all)
}

/// The value of `key` in one of the files of texts, which have one text a line.
fn text_in(all: &str, key: &str) -> Option<String> {
    let name = format!("\"{key}\":");
    let value = all.lines().find_map(|line| line.trim_start().strip_prefix(&name))?;
    let value = value.trim().trim_end_matches(',').strip_prefix('"')?.strip_suffix('"')?;
    let (mut text, mut letters) = (String::new(), value.chars());
    while let Some(c) = letters.next() {
        text.push(match c {
            '\\' => match letters.next()? {
                'n' => '\n',
                't' => '\t',
                'u' => char::from_u32(u32::from_str_radix(&letters.by_ref().take(4).collect::<String>(), 16).ok()?)?,
                other => other,
            },
            c => c,
        });
    }
    Some(text)
}

/// The texts in the language of Darner's others: F1's row "Interface language", else what `DARNER_LANGUAGE` names, else Windows'.
fn texts() -> &'static str {
    language(darner_core::i18n::language())
}

fn language(tag: &str) -> &'static str {
    let known = darner_core::i18n::language_tag(tag);
    TEXTS.iter().find(|(name, _)| Some(*name) == known).unwrap_or(&TEXTS[0]).1
}

pub(crate) fn text(key: &str) -> String {
    text_in(texts(), key).or_else(|| text_in(TEXTS[0].1, key)).unwrap_or_else(|| key.to_owned())
}

/// Says on the picture how hard keys press the triggers when one of the player's keys has changed that.
pub(crate) fn tell_of_steps() {
    use darner_input::strength;
    strength::on_step(|lt, rt| {
        let line = text("look.strength.note").replace("{0}", &strength::shown(lt)).replace("{1}", &strength::shown(rt));
        panels::notice(text("look.section.key_strength"), line);
    });
}

/// One as a player reads of it.
pub(crate) struct Shown {
    pub(crate) name: String,
    pub(crate) about: String,
    pub(crate) state: String,
}

static ON: OnceLock<Sender<(u32, u32)>> = OnceLock::new();
static NOW: Mutex<Option<Progress>> = Mutex::new(None);

/// Whether they are kept in this run.
fn kept() -> bool {
    ON.get().is_some()
}

fn progress() -> Progress {
    NOW.lock().unwrap_or_else(PoisonError::into_inner).clone().unwrap_or_default()
}

/// All of them as they are; none if they are not kept.
pub(crate) fn shown() -> Vec<Shown> {
    let now = NOW.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(progress) = &*now else { return Vec::new() };
    let of = |(i, e): (usize, &Entry)| {
        let about = text(&format!("achievements.{:02}.desc", i + 1));
        Shown {
            name: text(&format!("achievements.{:02}.name", i + 1)),
            about: if SECRET.contains(&(i + 1)) { text("achievements.secret").replace("{0}", &about) } else { about },
            state: match e {
                Entry { got: 1.., .. } => format!("{}, {} G", text("achievements.hub.unlocked_one"), WORTH[i]),
                Entry { percent, .. } => format!("{percent} %, {} G", WORTH[i]),
            },
        }
    };
    progress.0.iter().enumerate().map(of).collect()
}

/// # Safety
/// `regs` are the registers the engine's function was called with.
unsafe extern "C" fn counted(regs: *mut Regs) {
    // SAFETY: by contract; the second argument is the achievement's place, whose percent the function itself reads first of all.
    let (number, percent) = unsafe {
        let place = (*regs).rdx;
        (((place + NUMBER) as *const u32).read(), ((place + PERCENT) as *const u32).read())
    };
    // (Files and panels are not for the engine's thread to wait for.)
    if let Some(on) = ON.get() {
        let _ = on.send((number, percent));
    }
}

/// The game said something of one of them.
fn heard(file: &Path, number: u32, percent: u32) {
    let mut now = NOW.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(progress) = &mut *now else { return };
    let before = progress.clone();
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let got = progress.apply(number, percent, seconds);
    let all = progress.0[ALL].got > before.0[ALL].got;
    if *progress == before {
        return;
    }
    tracing::info!("achievements: {number} is at {percent} %");
    if let Err(e) = progress.write(file) {
        tracing::warn!("achievements: not kept in {}: {e}", file.display());
    }
    drop(now);
    panels::page_changed();
    for number in [got.then_some(number), all.then_some(ALL as u32 + 1)].into_iter().flatten() {
        let name = text(&format!("achievements.{number:02}.name"));
        let line = text("achievements.unlocked.line").replace("{0}", &name).replace("{1}", &WORTH[number as usize - 1].to_string());
        panels::notice(text("achievements.unlocked"), line);
    }
}

/// Begins to listen. Without it the game runs as well.
///
/// # Safety
/// The program of this build ([`crate::title::BUILD`]) is mapped at `base` and nothing of it runs yet.
pub(crate) unsafe fn install(base: usize) {
    if std::env::var("DARNER_ACHIEVEMENTS").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false")) {
        return tracing::info!("achievements: none are kept (DARNER_ACHIEVEMENTS)");
    }
    let begin = || -> Result<PathBuf, String> {
        let file = file().ok_or("there is no folder for them")?;
        let progress = together(&file, former().as_deref()).map_err(|e| format!("{}: {e}", file.display()))?;
        let (say, says) = channel();
        let its = file.clone();
        let listen = move || says.iter().for_each(|(number, percent)| heard(&its, number, percent));
        std::thread::Builder::new().name("pc-achievements".into()).spawn(listen).map_err(|e| e.to_string())?;
        // SAFETY: by contract; the bytes are compared, and are whole instructions that name no place.
        unsafe { hook_entry(base + COUNTED, &ENTRY, counted) }.map_err(|e| e.to_string())?;
        let _ = ON.set(say);
        *NOW.lock().unwrap_or_else(PoisonError::into_inner) = Some(progress);
        Ok(file)
    };
    match begin() {
        Ok(file) => tracing::info!("achievements: kept in {}", file.display()),
        Err(why) => tracing::warn!("achievements: none are kept: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_darners() {
        let old = "# id percent unlocked_unix\n1 100 123\n34 74 0\n";
        let mut p = Progress::of(old);
        assert_eq!(p.text(), old);
        assert!(!p.apply(34, 20, 55) && p.0[33].percent == 74, "it never goes back");
        assert!(p.apply(34, 100, 456) && !p.apply(34, 100, 500), "got once");
        assert_eq!(Progress::of(&p.text()), p);
        assert_eq!(p.0[33], Entry { percent: 100, got: 456 });
        // What is no such line, or of none there is.
        assert!(![0, 55, u32::MAX].iter().any(|&n| p.apply(n, 100, 1)) && !p.apply(2, 101, 1));
        assert_eq!(Progress::of("x\n0 100 5\n55 100 5\n2 100\n3 50 0 9\n"), Progress::default());
        assert_eq!(Progress::of("5 40 0\n5 100 900\n5 90 300\n").0[4], Entry { percent: 100, got: 300 });
    }

    /// The last is there once all others are, and comes back by itself: an older version neither knows it nor keeps it.
    #[test]
    fn the_last_is_got_with_all_others() {
        let mut p = Progress::default();
        assert!(!p.apply(ALL as u32 + 1, 100, 5) && p == Progress::default(), "nobody says it but the others");
        for n in 1..ALL as u32 {
            p.apply(n, 100, 1000 + u64::from(n));
        }
        assert_eq!(p.0[ALL], Entry { percent: 98, got: 0 });
        p.apply(ALL as u32, 99, 5000);
        assert_eq!(p.0[ALL].got, 0);
        p.apply(ALL as u32, 100, 6000);
        assert_eq!(p.0[ALL], Entry { percent: 100, got: 6000 });
        assert!(!p.text().contains("\n55 "));
        assert_eq!(Progress::of(&p.text()), p);
    }

    #[test]
    fn it_is_written_and_read_again() {
        let folder = std::env::temp_dir().join(format!("hustler-achievements-{}", std::process::id()));
        let file = folder.join("Achievements").join("progress.txt");
        assert_eq!(Progress::read(&file).unwrap(), Progress::default());
        let mut p = Progress::default();
        p.apply(7, 30, 1);
        p.write(&file).unwrap();
        p.apply(7, 100, 9);
        p.write(&file).unwrap();
        assert_eq!(Progress::read(&file).unwrap(), p);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn they_are_in_darners_folder_wherever_that_is() {
        let of = |folder: &str| Some(PathBuf::from(folder));
        let file = |folder: &str| Some(Path::new(folder).join("Achievements").join("progress.txt"));
        assert_eq!(places(None, of("local")), (file("local/darner"), None));
        assert_eq!(places(of("home"), of("local")), (file("home"), file("local/darner")));
        assert_eq!(places(of("local/darner"), of("local")), (file("local/darner"), None));
        assert_eq!(places(of("home"), None), (file("home"), None));
        assert_eq!(places(None, None), (None, None));
    }

    #[test]
    fn what_was_in_the_other_folder_is_not_lost() {
        let folder = std::env::temp_dir().join(format!("hustler-achievements-moved-{}", std::process::id()));
        let file = |of: &str| folder.join(of).join("Achievements").join("progress.txt");
        let (new, old) = (file("new"), file("old"));
        // Neither is there: nothing is made.
        assert_eq!(together(&new, Some(&old)).unwrap(), Progress::default());
        assert!(!folder.exists());
        let mut before = Progress::default();
        before.apply(7, 100, 9);
        before.apply(8, 40, 1);
        before.write(&old).unwrap();
        assert_eq!(together(&new, Some(&old)).unwrap(), before);
        assert_eq!(Progress::read(&new).unwrap(), before);
        // Both have some: the better of each, and the other file stays as it is.
        let mut since = before.clone();
        since.apply(8, 70, 2);
        since.apply(9, 100, 20);
        since.write(&new).unwrap();
        before.apply(10, 100, 30);
        before.write(&old).unwrap();
        let mut both = since;
        both.apply(10, 100, 30);
        assert_eq!(together(&new, Some(&old)).unwrap(), both);
        assert_eq!((Progress::read(&new).unwrap(), Progress::read(&old).unwrap()), (both, before));
        // Pins and pictures: from there only while there are none here.
        let pins = |of: &str| file(of).with_file_name("pins.txt");
        let seen = || found(Some(new.clone()), Some(old.clone()), Path::new("pins.txt"));
        assert_eq!(seen(), None);
        std::fs::write(pins("old"), "7").unwrap();
        assert_eq!(seen(), Some(pins("old")));
        std::fs::write(pins("new"), "8").unwrap();
        assert_eq!(seen(), Some(pins("new")));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn every_one_has_its_texts_in_every_language() {
        assert_eq!(WORTH.iter().sum::<u32>(), 1000);
        for (tag, all) in TEXTS {
            for key in (1..=WORTH.len()).flat_map(|n| [format!("achievements.{n:02}.name"), format!("achievements.{n:02}.desc")]) {
                assert!(text_in(all, &key).is_some_and(|t| !t.is_empty()), "{tag}: {key}");
            }
            for key in ["achievements.unlocked", "achievements.unlocked.line", "achievements.title", "achievements.hub.unlocked_one", "achievements.secret"] {
                assert!(text_in(all, key).is_some(), "{tag}: {key}");
            }
            for key in ["rare", "share", "sort", "rarest", "common"] {
                assert!(text_in(all, &format!("achievements.hub.{key}")).is_some(), "{tag}: {key}");
            }
        }
        assert!(language("pt-BR") == TEXTS[7].1 && language("xx") == TEXTS[0].1);
        // Every language F1 offers has its texts here, too.
        for (tag, _) in darner_core::i18n::languages() {
            assert!(TEXTS.iter().any(|(name, all)| *name == tag && language(tag) == *all), "{tag}");
        }
        for (asked, tag) in [("tr-TR", "tr"), ("zh_CN.UTF-8", "zh-CN"), ("zh-Hans-CN", "zh-CN"), ("zh-HK", "zh-TW"), ("zh-Hant-TW", "zh-TW"), ("de-AT", "de")] {
            assert!(TEXTS.iter().any(|(name, all)| *name == tag && language(asked) == *all), "{asked}");
        }
        assert_eq!(text_in(r#"  "a": "x \"y\" \u00e9\\","#, "a").as_deref(), Some(r#"x "y" é\"#));
    }

    #[test]
    fn number_and_percent_are_read_from_the_place() {
        let place: [u32; 10] = [0, 0, 0, 0, 12, 40, 0, 0, 0, 0];
        let (say, says) = channel();
        ON.set(say).unwrap();
        // SAFETY: plain numbers.
        let mut regs: Regs = unsafe { std::mem::zeroed() };
        regs.rdx = place.as_ptr() as u64;
        // SAFETY: a place as the engine has them.
        unsafe { counted(&mut regs) };
        assert_eq!(says.try_recv(), Ok((12, 40)));
    }
}
