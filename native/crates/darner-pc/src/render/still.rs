//! What the threads do while the picture stands still (`docs/PC_RENDER.md`, "Long frames").
//!
//! The engine ends itself when it has stood still for half a minute, and only then the log said where its threads were. Most stalls are over before, and
//! most players do not wait that long. So a thread looks fifty times a second whether the window has shown another picture. When none came for some tenths
//! of a second, and again after some seconds, the log gets the stacks of all threads and how far the card is. While pictures come nobody is stopped and
//! nothing is written.
//!
//! Most of what a player feels is shorter. Of the pauses of 0.1 to 0.4 s in players' logs two thirds were "unexplained" by the lines of long frames. So
//! when a frame is late, the two threads that make it, the one that ticks and the one that ends the frame, are looked at up to three times, and one line
//! says where they were.
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use super::{card, frames, hooks, tick};

const LOOK: Duration = Duration::from_millis(20);
/// A stall a player sees, and one that looks like the end.
const SHORT: Duration = Duration::from_millis(400);
const LONG: Duration = Duration::from_secs(4);
/// So long threads may be stopped for each, one after the other. (It is over in a few milliseconds unless the PC has no memory left.)
const SHORT_TAKES: Duration = Duration::from_millis(250);
const LONG_TAKES: Duration = Duration::from_secs(2);
/// So many of each in a run, for each is a hundred lines, and so long between two short ones.
const SHORTS: u32 = 6;
const LONGS: u32 = 3;
const APART: Duration = Duration::from_secs(60);
/// A look that comes this late says that the PC slept, or the whole program stood: nothing to be learnt of its threads.
const SLEPT: Duration = Duration::from_secs(2);

/// A frame is late from here on, and when it takes twice as long as usual.
const LATE: Duration = Duration::from_millis(80);
/// So often a late frame's threads are looked at, so many of them have a line in a run, and so long apart.
const LOOKS: u32 = 3;
const LATES: u32 = 60;
const LATES_APART: Duration = Duration::from_secs(5);

/// `DARNER_STILL=0`: nobody looks.
pub(super) fn start() -> std::io::Result<()> {
    if std::env::var("DARNER_STILL").is_ok_and(|v| v.trim() == "0") {
        return Ok(());
    }
    std::thread::Builder::new().name("pc-still".into()).spawn(work).map(drop)
}

fn work() {
    while !frames::world_drawn() {
        std::thread::sleep(Duration::from_secs(1));
    }
    darner_loader::know_modules();
    let (began, mut watch) = (Instant::now(), Watch::default());
    let (mut late, mut seen) = (Late::default(), Vec::new());
    loop {
        std::thread::sleep(LOOK);
        let (now, shown) = (began.elapsed(), frames::so_far());
        match late.look(now, shown, frames::usual()) {
            Some(Do::Look(since)) => seen.push((since, [&tick::TICKS_ON, &hooks::ENDS_ON].map(|id| stack_of(id.load(Relaxed))))),
            Some(Do::Tell(time)) => tell(time, &std::mem::take(&mut seen)),
            Some(Do::Forget) => seen.clear(),
            None => {}
        }
        match watch.look(now, shown) {
            // (A game that ends shows no more pictures. Only if that takes long is it worth a report.)
            Some(Say::Stands(time)) if time < LONG && crate::system::ending::under_way() => {}
            Some(Say::Stands(time)) => {
                // (The stacks first: what the rest asks for may be what one of them has.)
                tracing::warn!("the picture has stood still for {:.1} s by now; this is where the threads are:", time.as_secs_f64());
                darner_loader::dump_stacks_within(if time < LONG { SHORT_TAKES } else { LONG_TAKES });
                let memory = card::memory().map_or(String::new(), |memory| format!("; {}", card::memory_line(memory)));
                tracing::warn!("while it stood: {} pipelines asked for and not made{memory}", hooks::pipelines_waiting());
                if let Some(memory) = crate::panels::memory_line() {
                    tracing::warn!("while it stood: {memory}");
                }
                tracing::warn!("while it stood: {}", super::how_far());
            }
            Some(Say::GoesOn(time)) => tracing::warn!("the picture goes on; it stood still for {:.1} s", time.as_secs_f64()),
            None => {}
        }
    }
}

/// Where a thread is; it is stopped for some ten microseconds.
fn stack_of(thread: u32) -> Vec<u64> {
    let mut stack = Vec::new();
    if let Some(thread) = darner_loader::Thread::of(thread) {
        thread.stack(&mut stack);
    }
    stack
}

/// A place that is the same as at the look before is not said again.
fn tell(time: Duration, seen: &[(Duration, [Vec<u64>; 2])]) {
    let mut line = format!("a frame came late, after {} ms", time.as_millis());
    for (thread, name) in ["the engine's thread", "the one that ends the frame"].into_iter().enumerate() {
        let mut last: Option<&Vec<u64>> = None;
        for (since, stacks) in seen {
            let here = &stacks[thread];
            let what = if here.is_empty() { "nowhere".into() } else if last == Some(here) { "still there".into() } else { darner_loader::places(here) };
            line += &format!("; {name} at {} ms: {what}", since.as_millis());
            last = Some(here);
        }
    }
    tracing::info!("{line}");
}

#[derive(Debug, PartialEq)]
enum Do {
    Look(Duration),
    Tell(Duration),
    /// It became a stall, which has a report of its own, or the PC slept.
    Forget,
}

/// Frames that are late, but no stall yet.
#[derive(Default)]
struct Late {
    shown: u64,
    came: Duration,
    looked: Duration,
    looks: u32,
    told: u32,
    last: Option<Duration>,
}

impl Late {
    fn look(&mut self, now: Duration, shown: u64, usual: Duration) -> Option<Do> {
        let slept = now.saturating_sub(self.looked) > SHORT;
        self.looked = now;
        let stands = now.saturating_sub(self.came);
        if shown != self.shown || slept {
            let had = std::mem::take(&mut self.looks) > 0;
            (self.shown, self.came) = (shown, now);
            return match had {
                false => None,
                true if slept || stands >= SHORT => Some(Do::Forget),
                true => {
                    (self.told, self.last) = (self.told + 1, Some(now));
                    Some(Do::Tell(stands))
                }
            };
        }
        let rested = self.last.is_none_or(|last| now - last >= LATES_APART);
        if usual.is_zero() || stands < LATE.max(2 * usual) || stands >= SHORT || self.looks >= LOOKS || self.told >= LATES || !rested {
            return None;
        }
        self.looks += 1;
        Some(Do::Look(stands))
    }
}

#[derive(Debug, PartialEq)]
enum Say {
    Stands(Duration),
    GoesOn(Duration),
}

#[derive(Default)]
struct Watch {
    /// The pictures so far, when there was another one, and the last look.
    shown: u64,
    came: Duration,
    looked: Duration,
    /// What was said of this stall: nothing, the short one, the long one.
    short: bool,
    long: bool,
    shorts: u32,
    longs: u32,
    last: Option<Duration>,
}

impl Watch {
    fn look(&mut self, now: Duration, shown: u64) -> Option<Say> {
        let slept = now.saturating_sub(self.looked) > SLEPT;
        self.looked = now;
        if shown != self.shown || slept {
            let stood = now.saturating_sub(self.came);
            let told = self.short || self.long;
            (self.shown, self.came, self.short, self.long) = (shown, now, false, false);
            return (told && !slept).then_some(Say::GoesOn(stood));
        }
        let stands = now - self.came;
        if stands >= LONG && !self.long && self.longs < LONGS {
            (self.long, self.longs) = (true, self.longs + 1);
            return Some(Say::Stands(stands));
        }
        let rested = self.last.is_none_or(|last| now - last >= APART);
        if (SHORT..LONG).contains(&stands) && !self.short && self.shorts < SHORTS && rested {
            (self.short, self.shorts, self.last) = (true, self.shorts + 1, Some(now));
            return Some(Say::Stands(stands));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Looks every tenth of a second from `from` to `to`, at a window that has shown `shown`: what is said, and when.
    fn looks(watch: &mut Watch, from: u64, to: u64, shown: impl Fn(u64) -> u64) -> Vec<(u64, Say)> {
        (from..to).step_by(100).filter_map(|at| Some((at, watch.look(ms(at), shown(at))?))).collect()
    }

    #[test]
    fn a_stall_is_told_soon_and_again_when_it_lasts() {
        let mut watch = Watch::default();
        assert_eq!(looks(&mut watch, 100, 10_000, |at| at), [], "pictures come");
        let said = looks(&mut watch, 10_000, 20_000, |_| 9_900);
        assert_eq!(said, [(10_300, Say::Stands(ms(400))), (13_900, Say::Stands(ms(4000)))]);
        assert_eq!(watch.look(ms(20_000), 9_901), Some(Say::GoesOn(ms(10_100))));
        assert_eq!(looks(&mut watch, 20_100, 21_000, |at| at), []);
    }

    #[test]
    fn many_short_ones_do_not_fill_the_log() {
        let mut watch = Watch::default();
        // Half a second without a picture, again and again, for an hour.
        let said = looks(&mut watch, 100, 3_600_000, |at| 1 + at / 500);
        let told: Vec<u64> = said.iter().filter(|(_, say)| matches!(say, Say::Stands(_))).map(|s| s.0).collect();
        assert_eq!(told.len(), SHORTS as usize);
        assert!(told.windows(2).all(|two| two[1] - two[0] >= APART.as_millis() as u64));
        // A long one is still told of.
        assert!(looks(&mut watch, 3_600_000, 3_610_000, |_| 1).contains(&(3_604_000, Say::Stands(LONG))));
    }

    #[test]
    fn a_pc_that_slept_is_no_stall() {
        let mut watch = Watch::default();
        looks(&mut watch, 100, 1000, |at| at);
        assert_eq!(watch.look(ms(3_600_000), 900), None);
        assert_eq!(watch.look(ms(3_600_100), 900), None);
        assert_eq!(watch.look(ms(3_600_200), 901), None);
    }

    /// Looks every 20 ms until `to`, at a window that shows a picture at each of these times.
    fn lates(late: &mut Late, to: u64, pictures: &[u64], usual: u64) -> Vec<(u64, Do)> {
        let shown = |at: u64| pictures.iter().filter(|&&p| p <= at).count() as u64;
        (0..to).step_by(20).filter_map(|at| Some((at, late.look(ms(at), shown(at), ms(usual))?))).collect()
    }

    #[test]
    fn a_late_frame_is_looked_at_and_told_of_once() {
        // Every 20 ms until 200, then one after 180 ms.
        let mut pictures: Vec<u64> = (0..=200).step_by(20).collect();
        pictures.push(380);
        let all = lates(&mut Late::default(), 400, &pictures, 20);
        assert_eq!(all, [(280, Do::Look(ms(80))), (300, Do::Look(ms(100))), (320, Do::Look(ms(120))), (380, Do::Tell(ms(180)))]);
        // Where frames take 60 ms anyway, 100 ms are not late; and nobody knows what is late while nothing is usual.
        for usual in [60, 0] {
            assert_eq!(lates(&mut Late::default(), 400, &[0, 100, 200, 300], usual), []);
        }
    }

    #[test]
    fn a_stall_is_the_other_reports_and_two_late_frames_are_apart() {
        let all = lates(&mut Late::default(), 760, &[0, 700], 20);
        assert_eq!(all.last(), Some(&(700, Do::Forget)));
        assert!(all.iter().all(|(_, d)| !matches!(d, Do::Tell(_))), "{all:?}");
        // One after 200 ms, the same again at once: only the first has a line.
        let all = lates(&mut Late::default(), 500, &[0, 200, 400], 20);
        assert_eq!(all.iter().filter(|(_, d)| matches!(d, Do::Tell(_))).count(), 1, "{all:?}");
    }
}
