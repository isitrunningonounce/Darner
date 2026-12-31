//! A session in a few lines, in a file beside the log (`x-summary.txt` for `x.log`): how fast it was, how often the picture stopped and why, the least
//! memory there was, and what had errors. Nobody has to read megabytes for that. It is written anew every minute by a thread of its own, so that a
//! session that ends without a word has one, too.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// How often the PC's memory is looked at, and at every how many of these the file is written.
const LOOK: Duration = Duration::from_secs(5);
const WRITTEN: u32 = 12;
/// A frame that took longer is none: the PC slept.
const SLEPT: Duration = Duration::from_secs(60);
/// A long frame from here on counts as a stutter, and from here on as a freeze.
const STUTTER: Duration = Duration::from_millis(50);
const FREEZE: Duration = Duration::from_millis(400);
/// So many causes are named.
const CAUSES: usize = 4;

struct Sum {
    /// Frames of the world by how many milliseconds they took; the last has all that took longer.
    took: [u32; 512],
    all: Duration,
    longest: Duration,
    stutters: u32,
    freezes: u32,
    causes: BTreeMap<&'static str, u32>,
    /// The least that was free, in bytes: of what Windows gives of the card, of the PC's memory, and of that with the page file.
    least: [Option<u64>; 3],
}

static SUM: Mutex<Sum> = Mutex::new(Sum::new());
static FILE: OnceLock<PathBuf> = OnceLock::new();
static BEGAN: OnceLock<Instant> = OnceLock::new();

fn with(does: impl FnOnce(&mut Sum)) {
    does(&mut SUM.lock().unwrap_or_else(PoisonError::into_inner));
}

/// The window has shown a frame of the world.
pub(super) fn frame(took: Duration) {
    with(|s| s.frame(took));
}

/// One took much longer than usual, because of `why`.
pub(super) fn long(took: Duration, why: &'static str) {
    if super::frames::world_drawn() {
        with(|s| s.long(took, why));
    }
}

/// The card's memory: in use, given by Windows, beside it.
pub(super) fn card(memory: Option<[u64; 3]>) {
    if let Some([used, room, _]) = memory {
        with(|s| s.less(0, room.saturating_sub(used)));
    }
}

/// Begins to write it, if there is a log.
pub(super) fn start() -> std::io::Result<()> {
    let Some(log) = std::env::var_os("DARNER_LOG_FILE").filter(|log| !log.is_empty()).map(PathBuf::from) else { return Ok(()) };
    let Some(file) = beside(&log) else { return Ok(()) };
    BEGAN.get_or_init(Instant::now);
    FILE.get_or_init(|| file);
    std::thread::Builder::new().name("pc-summary".into()).spawn(|| {
        for n in 1u32.. {
            std::thread::sleep(LOOK);
            if let Some([free, left]) = crate::panels::memory_left() {
                with(|s| {
                    s.less(1, free);
                    s.less(2, left);
                });
            }
            if n % WRITTEN == 0 {
                let text = SUM.lock().unwrap_or_else(PoisonError::into_inner).text(true);
                if let Err(e) = write(&text) {
                    return tracing::warn!("the session's summary could not be written: {e}");
                }
            }
        }
    })?;
    Ok(())
}

/// The game ends: it is written once more. (Whoever had the sum may be gone already: nobody waits for that.)
pub(crate) fn ends() {
    let text = SUM.try_lock().ok().map(|s| s.text(false));
    let _ = text.map(|text| write(&text));
}

fn beside(log: &Path) -> Option<PathBuf> {
    Some(log.with_file_name(format!("{}-summary.txt", log.file_stem()?.to_str()?)))
}

/// (Under another name first: if the PC stops meanwhile, the last one is still there.)
fn write(text: &str) -> std::io::Result<()> {
    let (Some(file), Some(began)) = (FILE.get(), BEGAN.get()) else { return Ok(()) };
    let head = format!("{} minutes since the renderer began\n", began.elapsed().as_secs() / 60);
    let new = file.with_extension("new");
    std::fs::write(&new, head + text)?;
    std::fs::rename(&new, file)
}

impl Sum {
    const fn new() -> Sum {
        Sum { took: [0; 512], all: Duration::ZERO, longest: Duration::ZERO, stutters: 0, freezes: 0, causes: BTreeMap::new(), least: [None; 3] }
    }

    fn frame(&mut self, took: Duration) {
        if took < SLEPT {
            self.took[(took.as_millis() as usize).min(self.took.len() - 1)] += 1;
            self.all += took;
            self.longest = self.longest.max(took);
        }
    }

    fn long(&mut self, took: Duration, why: &'static str) {
        if (STUTTER..SLEPT).contains(&took) {
            *(if took < FREEZE { &mut self.stutters } else { &mut self.freezes }) += 1;
            *self.causes.entry(why).or_default() += 1;
        }
    }

    fn less(&mut self, which: usize, bytes: u64) {
        self.least[which] = Some(self.least[which].map_or(bytes, |least| least.min(bytes)));
    }

    /// The slowest hundredth of the frames took at least this many milliseconds.
    fn slowest(&self) -> usize {
        let mut left = self.took.iter().map(|&n| u64::from(n)).sum::<u64>().div_ceil(100);
        for (ms, &n) in self.took.iter().enumerate().rev() {
            left = left.saturating_sub(n.into());
            if left == 0 {
                return ms;
            }
        }
        0
    }

    fn text(&self, goes_on: bool) -> String {
        let mut text = String::new();
        let frames: u64 = self.took.iter().map(|&n| u64::from(n)).sum();
        let _ = writeln!(text, "{}", if goes_on { "the game was running when this was written; if it is not now, it ended without a word" } else { "the game ended itself" });
        if frames == 0 {
            text += "the world was not shown\n";
        } else {
            let seconds = self.all.as_secs_f64();
            let _ = writeln!(
                text,
                "in the world, pauses included: {:.0} minutes, {:.1} fps, the slowest hundredth of the frames {} ms and more, the longest {} ms",
                seconds / 60.0,
                frames as f64 / seconds,
                self.slowest(),
                self.longest.as_millis()
            );
            let _ = write!(text, "stutters of {} ms and more: {}; freezes of {} ms and more: {}", STUTTER.as_millis(), self.stutters, FREEZE.as_millis(), self.freezes);
            let mut causes: Vec<_> = self.causes.iter().collect();
            causes.sort_by_key(|c| std::cmp::Reverse(c.1));
            let causes: Vec<_> = causes.iter().take(CAUSES).map(|(why, n)| format!("{why} {n}")).collect();
            let _ = writeln!(text, "{}{}", if causes.is_empty() { "" } else { "; mostly: " }, causes.join(", "));
        }
        let least = ["on the card", "of the PC's memory", "of that with the page file"].into_iter().zip(self.least);
        let least: Vec<_> = least.filter_map(|(what, bytes)| Some(format!("{} MiB {what}", bytes? >> 20))).collect();
        if !least.is_empty() {
            let _ = writeln!(text, "the least that was free: {}", least.join(", "));
        }
        let errors = darner_core::logging::errors().unwrap_or_default();
        let errors: Vec<_> = errors.iter().map(|(about, n)| format!("{about} {n}")).collect();
        let _ = writeln!(text, "errors in the log: {}", if errors.is_empty() { "none".into() } else { errors.join(", ") });
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_in_a_few_lines() {
        let ms = Duration::from_millis;
        let mut sum = Sum::new();
        assert!(sum.text(true).contains("the world was not shown"));
        // 990 frames of 20 ms, nine of 100 and one of a second; and the PC slept.
        (0..990).for_each(|_| sum.frame(ms(20)));
        (0..9).for_each(|_| sum.frame(ms(100)));
        [ms(1000), ms(7_200_000)].into_iter().for_each(|took| sum.frame(took));
        (0..9).for_each(|n| sum.long(ms(100), if n < 6 { "unexplained" } else { "buffers" }));
        [ms(1000), ms(30), ms(7_200_000)].into_iter().for_each(|took| sum.long(took, "buffers"));
        for (which, mib) in [(0, 900), (0, 300), (0, 700), (1, 2048)] {
            sum.less(which, mib << 20);
        }
        assert_eq!(sum.slowest(), 100);
        let text = sum.text(false);
        assert!(text.starts_with("the game ended itself\nin the world, pauses included: 0 minutes, 46.1 fps, the slowest hundredth of the frames 100 ms and more, the longest 1000 ms\n"), "{text}");
        assert!(text.contains("stutters of 50 ms and more: 9; freezes of 400 ms and more: 1; mostly: unexplained 6, buffers 4\n"), "{text}");
        assert!(text.contains("the least that was free: 300 MiB on the card, 2048 MiB of the PC's memory\n"), "{text}");
        assert_eq!(beside(Path::new("C:/logs/darner-1.log")), Some(PathBuf::from("C:/logs/darner-1-summary.txt")));
    }
}
