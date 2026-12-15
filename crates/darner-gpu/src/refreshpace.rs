//! Frame pacing by refreshes (`DARNER_PACE`, F1 > Display and info > Frame
//! pacing; Darner's pace). Off by default, as in Darner.
//!
//! `DARNER_PACE=<n>`: every frame of the scene is shown for `n` refreshes of the
//! display; `DARNER_PACE=auto`: for as few refreshes as the frames keep up
//! with (0 or unset: each as soon as it is there).
//!
//! Frames come out of the card at uneven times (an RTX 5090, 3840x2160: every
//! 28.2 ms at the median, 24.3 at the fifth percentile, 34.8 at the
//! ninety-fifth), and a display without variable refresh shows each for as
//! many refreshes as that happens to take: at 240 Hz five to nine of them,
//! which reads as judder. With a pace the present waits for the refresh `n`
//! after the one of the present before, then is made right after it with no
//! tearing; a frame that is late is presented at once and the count goes on
//! from it. At 240 Hz 8 is 30 frames a second, 7 is 34.3 and 6 is 40. The
//! title waits for the present, so it is held to that rate. Measured in Darner,
//! 100 s of the opening: with 8, 94 % of the frames stayed for exactly 8
//! refreshes; with 7, which the card did not quite keep up with, 69 %.
//!
//! `auto` starts at the count nearest 30 frames a second and looks every 192
//! frames: more than a quarter of them late, one refresh more; now and then it
//! tries one refresh fewer, keeps it if no more than a sixth of the frames are
//! late, and otherwise goes back and waits twice as long before the next try.
//! Frames of fewer than 200 draws (menus, loading) are not paced, nor are
//! frame generation's presents (its own pacer or Streamline's swap chain shows
//! those).

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::{IDXGIOutput, IDXGISwapChain3};
use windows::core::Interface;

/// What `DARNER_PACE` asks: a count of refreshes (0: off), or -1 for `auto`.
fn asked() -> i32 {
    static PACE: darner_core::live::Live<i32> = darner_core::live::Live::new(|| parse(std::env::var("DARNER_PACE").ok().as_deref()));
    PACE.get()
}

fn parse(value: Option<&str>) -> i32 {
    match value.map(str::trim) {
        Some("auto") => -1,
        Some(n) => n.parse().ok().filter(|n| (0..=64).contains(n)).unwrap_or(0),
        None => 0,
    }
}

/// Whether frames are paced at all.
pub(crate) fn on() -> bool {
    asked() != 0
}

/// The pace's state for the swap chain presented to.
#[derive(Default)]
struct Pace {
    /// The swap chain the output and the period were asked of.
    chain: usize,
    output: Option<IDXGIOutput>,
    /// One refresh.
    period: Duration,
    /// The refresh the last present was made after.
    shown: Option<Instant>,
    /// Refreshes a frame now.
    refreshes: u32,
    /// Since the last look: frames, and late ones.
    counts: [u32; 2],
    /// Frames until one refresh fewer may be tried, and how long that wait is
    /// after a try that did not hold.
    hold: u32,
    again: u32,
    /// One refresh fewer is being tried.
    trying: bool,
}

// SAFETY: the output is used by one thread at a time, under [`PACE`]'s lock.
unsafe impl Send for Pace {}

static PACE: Mutex<Option<Pace>> = Mutex::new(None);

/// Before the present of a frame to `chain`: waits for the refresh it is due
/// after. `scene`: a frame of the world (not a menu or a loading screen).
/// Whether a pace is kept (the present is then one that cannot tear).
pub(crate) fn wait(chain: &IDXGISwapChain3, scene: bool) -> bool {
    let asked = asked();
    if asked == 0 {
        return false;
    }
    let mut held = PACE.lock().unwrap_or_else(|e| e.into_inner());
    held.get_or_insert_with(Pace::default).wait(chain, scene, asked)
}

/// The present returned: one the driver held past its refresh moves the count on.
pub(crate) fn presented() {
    if asked() == 0 {
        return;
    }
    if let Some(p) = PACE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        p.presented(Instant::now());
    }
}

/// The next step of `auto` after a frame: the refreshes a frame from now on.
/// Pure, for testing (the counts and the tries are in `p`).
fn adjust(p: &mut Pace) -> Option<(u32, u32, u32)> {
    let [frames, late] = p.counts;
    let before = p.refreshes;
    if p.trying && frames >= 48 && late * 3 > frames {
        // One refresh fewer does not hold: back, and longer until the next try.
        p.refreshes += 1;
        p.trying = false;
        p.again = (p.again * 2).min(16384);
        p.hold = p.again;
    } else if frames >= 192 {
        if p.trying && late * 6 > frames {
            p.refreshes += 1;
            p.again = (p.again * 2).min(16384);
            p.hold = p.again;
        } else if p.trying {
            // It holds: the next try soon.
            (p.again, p.hold) = (2048, 384);
        } else if late * 4 > frames && p.refreshes < 64 {
            // Lasting lateness (stutters at a change of scene are fewer than these).
            p.refreshes += 1;
            (p.again, p.hold) = (2048, 384);
        } else if p.hold == 0 && p.refreshes > 1 {
            p.refreshes -= 1;
            p.trying = true;
            p.counts = [0; 2];
        }
        if !(p.trying && p.refreshes < before) {
            p.trying = false;
        }
    }
    if p.refreshes != before {
        p.counts = [0; 2];
        return Some((p.refreshes, late, frames));
    }
    None
}

impl Pace {
    fn wait(&mut self, chain: &IDXGISwapChain3, scene: bool, asked: i32) -> bool {
        let key = chain.as_raw() as usize;
        if self.chain != key {
            // SAFETY: a plain query of the swap chain presented to now.
            *self = Pace { chain: key, output: unsafe { chain.GetContainingOutput() }.ok(), again: 2048, hold: 1024, ..Default::default() };
            // One refresh: the shortest of a few waits for the next.
            if let Some(output) = &self.output {
                let mut last = Instant::now();
                let mut shortest = Duration::MAX;
                for i in 0..6 {
                    // SAFETY: a wait on a live output.
                    if unsafe { output.WaitForVBlank() }.is_err() {
                        shortest = Duration::MAX;
                        break;
                    }
                    let now = Instant::now();
                    if i > 0 && now - last > Duration::from_micros(500) {
                        shortest = shortest.min(now - last);
                    }
                    last = now;
                }
                if shortest == Duration::MAX {
                    self.output = None;
                    tracing::warn!("frames are not paced: the display's refresh could not be waited for (DARNER_PACE)");
                } else {
                    self.period = shortest;
                    // (auto: the count nearest 30 frames a second.)
                    let thirty = (1.0 / 30.0 / shortest.as_secs_f64()).round().max(1.0) as u32;
                    self.refreshes = if asked < 0 { thirty } else { asked as u32 };
                    tracing::info!(
                        refreshes = self.refreshes,
                        refresh_us = shortest.as_micros() as u64,
                        auto = asked < 0,
                        "frames are paced: each is shown for that many refreshes (DARNER_PACE)"
                    );
                }
            }
        }
        let Some(output) = &self.output else { return false };
        let (Some(shown), true) = (self.shown, scene) else {
            // The first frame, and menus and loading screens: at once.
            self.shown = scene.then(Instant::now);
            return true;
        };
        let due = shown + self.period * self.refreshes;
        let ready = Instant::now();
        let mut waits = 0;
        // (Right after the due refresh: within half a refresh of it.)
        while Instant::now() + self.period / 2 < due && waits < self.refreshes + 2 {
            // SAFETY: as above.
            if unsafe { output.WaitForVBlank() }.is_err() {
                self.output = None;
                return true;
            }
            waits += 1;
        }
        self.shown = Some(Instant::now());
        self.counts[0] += 1;
        self.counts[1] += u32::from(ready > due + self.period / 2);
        self.hold = self.hold.saturating_sub(1);
        if asked < 0
            && let Some((refreshes, late, frames)) = adjust(self)
        {
            tracing::info!(
                refreshes,
                a_second = format!("{:.1}", 1.0 / (self.period.as_secs_f64() * f64::from(refreshes))),
                late,
                frames,
                trying = self.trying,
                "the pace changed (DARNER_PACE=auto)"
            );
        }
        if self.counts[0] >= 192 {
            if self.counts[1] > 0 {
                tracing::info!(refreshes = self.refreshes, late = self.counts[1], frames = self.counts[0], "paced frames that were late since the last line (DARNER_PACE)");
            }
            self.counts = [0; 2];
        }
        true
    }

    fn presented(&mut self, now: Instant) {
        if let Some(shown) = self.shown
            && !self.period.is_zero()
            && now > shown + self.period
        {
            self.shown = Some(now);
        }
    }
}

/// Whether the frame presented now is one of the scene's: 200 draws or more
/// since the one before (menus and loading screens have fewer).
pub(crate) fn scene(drawn: u64) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    drawn.saturating_sub(DRAWN.swap(drawn, Relaxed)) >= 200
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_a_count_or_auto() {
        assert_eq!(parse(None), 0);
        assert_eq!(parse(Some("auto")), -1);
        assert_eq!(parse(Some(" 4 ")), 4);
        assert_eq!(parse(Some("65")), 0);
        assert_eq!(parse(Some("-1")), 0);
        assert_eq!(parse(Some("x")), 0);
    }

    /// `auto`: lasting lateness adds a refresh; a quiet stretch tries one
    /// fewer, which is kept when it holds and dropped when it does not.
    #[test]
    fn auto_adds_a_refresh_when_late_and_tries_one_fewer_when_not() {
        let mut p = Pace { refreshes: 8, again: 2048, hold: 0, ..Default::default() };
        p.counts = [192, 60];
        assert_eq!(adjust(&mut p), Some((9, 60, 192)));
        assert!(!p.trying);
        // On time, the hold done: one fewer is tried.
        p.hold = 0;
        p.counts = [192, 0];
        assert_eq!(adjust(&mut p), Some((8, 0, 192)));
        assert!(p.trying);
        // It does not hold: back, and the next try waits twice as long.
        p.counts = [48, 20];
        assert_eq!(adjust(&mut p), Some((9, 20, 48)));
        assert!(!p.trying);
        assert_eq!((p.again, p.hold), (4096, 4096));
        // A few late frames are not lasting lateness.
        p.counts = [192, 10];
        p.hold = 5;
        assert_eq!(adjust(&mut p), None);
    }

    #[test]
    fn a_frame_of_few_draws_is_not_the_scenes() {
        // (One counter for the whole process: steps from where it stands.)
        let at = 1 << 50;
        scene(at);
        assert!(!scene(at + 199));
        assert!(scene(at + 199 + 200));
    }
}
