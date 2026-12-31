//! What the threads do while the picture stands still (`docs/PC_RENDER.md`, "Long frames").
//!
//! The engine ends itself when it has stood still for half a minute, and only then the log said where its threads were. Most stalls are over before, and
//! most players do not wait that long. So a thread looks ten times a second whether the window has shown another picture. When none came for some tenths
//! of a second, and again after some seconds, the log gets the stacks of all threads and how far the card is. While pictures come nobody is stopped and
//! nothing is written.
use std::time::{Duration, Instant};

use super::{card, frames, hooks};

const LOOK: Duration = Duration::from_millis(100);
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
    loop {
        std::thread::sleep(LOOK);
        match watch.look(began.elapsed(), frames::so_far()) {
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
}
