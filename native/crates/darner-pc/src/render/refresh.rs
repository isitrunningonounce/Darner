//! How a present goes with the screen's refreshes (`docs/PC_RENDER.md`, "Pace"), as the player wants it: at once, on every so many of them
//! (`sync_interval`, or `DARNER_VSYNC=1` for each), or evenly (`pace`).
//!
//! Frames come out of the card at uneven times, and a screen without a variable rate shows each for as many refreshes as that happens to take. With a
//! pace each frame of the world stays for the same number of them: the present waits for the refresh its frame is due after. One that is late goes at
//! once, and it is counted from there. `auto` begins with as many as come closest to 30 frames a second. While nearly all frames would be there a
//! refresh earlier it goes down by one every 48 of them, until one fewer does not hold. From then on: when more than a quarter of 192 frames were late,
//! each stays for one more; now and then one fewer is tried, and kept if no more than a sixth is late. From Darner's `refreshpace.rs`
//! (GPL-3.0-or-later).
//!
//! A screen with a variable rate has no refreshes to go by: it refreshes when a frame is presented, or when it can wait no longer. A present that waits
//! for its next one first then waits for the second, 20 ms and more ([`Beat`]). There the clock says when a frame is due. `auto` does not count in
//! refreshes there either: a frame that takes 4.1 of them would stay for 5. It goes as [`EVEN`] does.
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::{IDXGIOutput, IDXGISwapChain3};
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::core::{Interface, PCWSTR};

/// Nought: not at all; less: as few as go ([`EVEN`]: by the clock).
static PACE: AtomicI32 = AtomicI32::new(0);
/// Even distances by the clock ([`super::by_clock`]).
const EVEN: i32 = -2;
static INTERVAL: AtomicU32 = AtomicU32::new(0);

pub(crate) fn set_pace(refreshes: i32) {
    PACE.store(refreshes.clamp(EVEN, 64), Relaxed);
}

/// Every present waits for so many refreshes; nothing: as `DARNER_VSYNC` has it.
pub(crate) fn set_interval(refreshes: Option<u32>) {
    INTERVAL.store(refreshes.unwrap_or(0).min(4), Relaxed);
}

/// How many refreshes a present waits for (0: none).
pub(super) fn interval() -> u32 {
    match INTERVAL.load(Relaxed) {
        0 => unsaid(),
        n => n,
    }
}

/// The same while the settings say nothing. (The title's own number for it, which waits at its console's screen, is not read here.)
pub(crate) fn unsaid() -> u32 {
    static ALWAYS: OnceLock<bool> = OnceLock::new();
    u32::from(*ALWAYS.get_or_init(|| super::screen::on("DARNER_VSYNC")))
}

/// How even it is to be, and has been.
#[derive(Debug, Default)]
struct Count {
    /// A frame stays for so many refreshes.
    refreshes: u32,
    frames: u32,
    late: u32,
    /// So many of them would have been in time with one refresh fewer.
    spare: u32,
    /// Frames until one fewer may be tried, and how long that is after a try that failed.
    hold: u32,
    again: u32,
    tries: bool,
    /// No try has failed yet: one fewer is tried as soon as the frames have the time for it. (Only now and then, a fast PC with a screen of 100 Hz stood
    /// at 33 frames a second for half a minute, and one of 240 Hz took a minute and a half to get to its rate.)
    quick: bool,
}

impl Count {
    const SOON: u32 = 384;
    const LATER: u32 = 2048;
    const LATEST: u32 = 16384;
    /// So many frames say enough of whether one fewer goes.
    const FEW: u32 = 48;

    fn from(refreshes: u32) -> Count {
        Count { refreshes, hold: Self::LATER / 2, again: Self::LATER, quick: true, ..Default::default() }
    }

    /// One more frame; `spare`: it would have been in time with one refresh fewer. How many refreshes from now on, if that is another number.
    fn frame(&mut self, late: bool, spare: bool) -> Option<u32> {
        self.frames += 1;
        self.late += u32::from(late);
        self.spare += u32::from(spare);
        self.hold = self.hold.saturating_sub(1);
        let fails = self.tries && (self.frames >= Self::FEW && self.late * 3 > self.frames || self.frames >= 192 && self.late * 6 > self.frames);
        let was = self.refreshes;
        if fails {
            self.refreshes += 1;
            self.tries = false;
            if std::mem::take(&mut self.quick) {
                self.hold = Self::LATER / 2;
            } else {
                self.again = (self.again * 2).min(Self::LATEST);
                self.hold = self.again;
            }
        } else if self.quick && self.refreshes > 1 && self.frames >= Self::FEW && self.spare * 16 >= self.frames * 15 {
            self.refreshes -= 1;
            self.tries = true;
        } else if self.frames >= 192 {
            if self.tries {
                (self.tries, self.again, self.hold) = (false, Self::LATER, Self::SOON);
            } else if self.late * 4 > self.frames && self.refreshes < 64 {
                self.refreshes += 1;
                (self.again, self.hold) = (Self::LATER, Self::SOON);
            } else if self.hold == 0 && self.refreshes > 1 {
                self.refreshes -= 1;
                self.tries = true;
            }
            (self.frames, self.late, self.spare) = (0, 0, 0);
        }
        if self.refreshes == was {
            return None;
        }
        (self.frames, self.late, self.spare) = (0, 0, 0);
        Some(self.refreshes)
    }
}

/// How a screen's refreshes come.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Beat {
    refresh: Duration,
    /// Waits for one refresh that took much longer than one, less those that did not.
    long: u32,
    /// They do not come evenly: the clock counts in their place, for as long as the window and the wish stay.
    clock: bool,
}

impl Beat {
    /// So many more long waits than others are no accident. (A thread that is woken late has one now and then.)
    const ENOUGH: u32 = 6;

    /// `measured`: the shortest of a few; `mode`: as the screen's mode has it, if that is known.
    fn from(measured: Duration, mode: Option<Duration>) -> Beat {
        match mode {
            Some(mode) if Self::is_long(measured, mode) => Beat { refresh: mode, long: 0, clock: true },
            _ => Beat { refresh: measured, long: 0, clock: false },
        }
    }

    fn is_long(took: Duration, refresh: Duration) -> bool {
        took > refresh * 3 / 2 + Duration::from_millis(1)
    }

    /// One wait for a refresh, begun anywhere between two, took so long. Whether that settles it.
    fn waited(&mut self, took: Duration) -> bool {
        self.long = if Self::is_long(took, self.refresh) { self.long + 1 } else { self.long.saturating_sub(1) };
        self.clock |= self.long >= Self::ENOUGH;
        self.clock
    }

    /// Whether a frame stays for as long as the frames take, and not for whole refreshes: nobody asked for a number of them, and the screen has none.
    fn by_clock_alone(&self, wish: i32) -> bool {
        self.clock && wish < 0
    }
}

/// A refresh of the screen's by its mode.
fn by_mode(screen: &IDXGIOutput) -> Option<Duration> {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: plain questions; the name ends with a nought and lives for the call.
    let known = unsafe {
        let said = screen.GetDesc().ok()?;
        EnumDisplaySettingsW(PCWSTR(said.DeviceName.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool()
    };
    // (0 and 1: the hardware's own rate, whatever that is.)
    (known && mode.dmDisplayFrequency > 1).then(|| Duration::from_secs(1) / mode.dmDisplayFrequency)
}

/// Returns at `due`.
fn until(due: Instant) {
    const AWAKE: Duration = Duration::from_millis(1);
    if let Some(left) = due.saturating_duration_since(Instant::now()).checked_sub(AWAKE) {
        std::thread::sleep(left);
    }
    while Instant::now() < due {
        std::thread::yield_now();
    }
}

/// The screen a window is on, and what was shown on it last.
struct Paced {
    chain: usize,
    wish: i32,
    /// None: its refreshes cannot be waited for.
    screen: Option<IDXGIOutput>,
    beat: Beat,
    shown: Option<Instant>,
    count: Count,
}

// SAFETY: an object of DXGI's, which any thread may use; one at a time does, behind the lock.
unsafe impl Send for Paced {}

/// How long a refresh takes: the shortest of a few that are waited for.
fn measured(screen: &IDXGIOutput) -> Option<Duration> {
    let mut last: Option<Instant> = None;
    let mut shortest: Option<Duration> = None;
    for _ in 0..7 {
        // SAFETY: a wait on a live object.
        unsafe { screen.WaitForVBlank() }.ok()?;
        let now = Instant::now();
        // (The first wait begins anywhere; one that ends at once was none.)
        let took = last.replace(now).map(|last| now - last).filter(|took| *took > Duration::from_micros(500));
        shortest = shortest.into_iter().chain(took).min();
    }
    shortest
}

const BY_CLOCK: &str = "pace: the screen's refreshes do not come evenly (a variable rate?): the clock says when a frame is due";

impl Paced {
    fn new(chain: &IDXGISwapChain3, wish: i32) -> Paced {
        // SAFETY: a plain question.
        let screen = unsafe { chain.GetContainingOutput() }.ok();
        let beat = screen.as_ref().and_then(|screen| Some(Beat::from(measured(screen)?, by_mode(screen))));
        let refresh = beat.map(|beat| beat.refresh);
        let refreshes = match (refresh, wish) {
            (Some(refresh), ..0) => (1.0 / 30.0 / refresh.as_secs_f64()).round().max(1.0) as u32,
            _ => wish.max(1) as u32,
        };
        match refresh {
            Some(refresh) => tracing::info!("pace: each frame stays for {refreshes} refreshes of {refresh:?}{}", if wish < 0 { ", until more or fewer go better" } else { "" }),
            None => tracing::warn!("pace: the screen's refreshes cannot be waited for: frames are shown as they come"),
        }
        if beat.is_some_and(|beat| beat.clock) {
            tracing::info!("{BY_CLOCK}");
        }
        let (screen, beat) = (screen.filter(|_| beat.is_some()), beat.unwrap_or(Beat { refresh: Duration::ZERO, long: 0, clock: false }));
        Paced { chain: chain.as_raw() as usize, wish, screen, beat, shown: None, count: Count::from(refreshes) }
    }

    /// Waits until the frame is due. Whether it is paced at all.
    fn wait(&mut self, world: bool) -> bool {
        let Some(screen) = &self.screen else { return false };
        let (Some(shown), true) = (self.shown, world) else {
            // (Menus and the pictures while the game loads go at once.)
            self.shown = world.then(Instant::now);
            return true;
        };
        let (due, half, ready) = (shown + self.beat.refresh * self.count.refreshes, self.beat.refresh / 2, Instant::now());
        for _ in 0..self.count.refreshes + 2 {
            let before = Instant::now();
            if self.beat.clock {
                until(due);
                break;
            }
            if before + half >= due {
                break;
            }
            // SAFETY: a wait on a live object.
            if unsafe { screen.WaitForVBlank() }.is_err() {
                self.screen = None;
                return false;
            }
            if self.beat.waited(before.elapsed()) {
                tracing::info!("{BY_CLOCK}");
                break;
            }
        }
        self.shown = Some(Instant::now());
        let before = self.count.refreshes;
        if self.wish < 0
            && let Some(now) = self.count.frame(ready > due + half, ready + self.beat.refresh <= due + half)
        {
            tracing::info!("pace: each frame stays for {now} refreshes and no longer for {before}: {:.1} a second", 1.0 / (self.beat.refresh.as_secs_f64() * f64::from(now)));
        }
        true
    }
}

/// Whether the frames are the world's, by how much is drawn for them.
struct World {
    is: bool,
    /// Frames in a row that say otherwise.
    other: u32,
}

impl World {
    /// Menus and the pictures while the game loads have fewer draws.
    const DRAWS: u64 = 200;
    /// (With the map open a frame has about as many: taken one by one, some were paced and their neighbours not, and the rate jumped.)
    const LASTS: u32 = 30;

    fn frame(&mut self, draws: u64) -> bool {
        self.other = if (draws >= Self::DRAWS) == self.is { 0 } else { self.other + 1 };
        if self.other >= Self::LASTS {
            (self.is, self.other) = (!self.is, 0);
        }
        self.is
    }
}

/// Waits until the frame is due by the clock, if that is wished for. Whether it is held to a time at all.
fn by_clock(wished: bool) -> bool {
    static BY_CLOCK: Mutex<Option<super::by_clock::Even>> = Mutex::new(None);
    static SAID: AtomicU32 = AtomicU32::new(0);
    let mut now = BY_CLOCK.lock().unwrap_or_else(PoisonError::into_inner);
    if !wished {
        *now = None;
        return false;
    }
    let even = now.get_or_insert_default();
    until(even.due(Instant::now(), super::pace::now()));
    let held = even.every();
    // (A line for each whole frame a second it goes by, and no more than those of the first hundred.)
    let rate = held.map_or(0, |every| (1.0 / every.as_secs_f64()).round() as u32);
    static LINES: AtomicU32 = AtomicU32::new(0);
    if SAID.swap(rate, Relaxed) != rate && LINES.fetch_add(1, Relaxed) < 100 {
        match held {
            Some(every) => tracing::info!("pace: a frame every {every:?} now, by the clock"),
            None => tracing::info!("pace: the frames keep the limit, or are too slow to be held: they are shown as they come"),
        }
    }
    held.is_some()
}

/// Before a present; `drawn`: all draws so far. Whether the present is to be one that cannot tear.
pub(super) fn wait(chain: &IDXGISwapChain3, drawn: u64) -> bool {
    static NOW: Mutex<Option<Paced>> = Mutex::new(None);
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    static WORLD: Mutex<World> = Mutex::new(World { is: false, other: 0 });
    let draws = drawn.saturating_sub(DRAWN.swap(drawn, Relaxed));
    let world = WORLD.lock().unwrap_or_else(PoisonError::into_inner).frame(draws);
    let wish = PACE.load(Relaxed);
    let mut now = NOW.lock().unwrap_or_else(PoisonError::into_inner);
    let alone = now.as_ref().is_some_and(|p| (p.chain, p.wish) == (chain.as_raw() as usize, wish) && p.beat.by_clock_alone(wish));
    let is_even = by_clock((wish == EVEN || alone) && world);
    if wish == 0 || wish == EVEN {
        *now = None;
        return is_even;
    }
    if alone {
        return is_even;
    }
    if now.as_ref().is_none_or(|p| (p.chain, p.wish) != (chain.as_raw() as usize, wish)) {
        *now = Some(Paced::new(chain, wish));
    }
    now.as_mut().is_some_and(|p| p.wait(world))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// So many frames of which every `nth` is late (0: none): what came of it last.
    fn frames(c: &mut Count, n: u32, nth: u32) -> Option<u32> {
        (1..=n).filter_map(|i| c.frame(nth > 0 && i % nth == 0, false)).last()
    }

    /// Frames that take so many refreshes each, until `n` were shown: how many each stays for then.
    fn taking(c: &mut Count, n: u32, refreshes: f64) -> u32 {
        for _ in 0..n {
            let due = f64::from(c.refreshes) + 0.5;
            c.frame(refreshes > due, refreshes + 1.0 <= due);
        }
        c.refreshes
    }

    #[test]
    fn lasting_lateness_adds_a_refresh_and_a_quiet_stretch_tries_one_fewer() {
        let mut c = Count::from(8);
        assert_eq!(frames(&mut c, 192, 3), Some(9));
        // Too early to try one fewer; then it is tried, and holds.
        assert_eq!(frames(&mut c, 192, 0), None);
        assert_eq!(frames(&mut c, 192, 0), Some(8));
        assert!(c.tries);
        assert_eq!(frames(&mut c, 192, 0), None);
        assert!(!c.tries);
        // The next one does not hold: back at once, and longer until the next try.
        c.quick = false;
        assert_eq!(frames(&mut c, 384, 0), Some(7));
        assert_eq!(frames(&mut c, 48, 2), Some(8));
        assert_eq!((c.hold, c.again), (4096, 4096));
        // A few late frames are no lasting lateness.
        assert_eq!(frames(&mut c, 192, 19), None);
    }

    #[test]
    fn frames_with_time_to_spare_get_to_their_rate_within_seconds() {
        // 100 Hz, from 33 frames a second to 100; 240 Hz, from 30 to 240.
        for (from, frames) in [(3, 96), (8, 336)] {
            let mut c = Count::from(from);
            assert_eq!(taking(&mut c, frames, 0.6), 1);
            assert_eq!(taking(&mut c, 20_000, 0.6), 1, "and it stays there");
        }
        // One that keeps up with every fourth stays with that: nothing is tried that the frames have no time for.
        let mut c = Count::from(8);
        assert_eq!(taking(&mut c, 192, 3.8), 4);
        assert!(c.quick);
        // The processor is done early and the card is not, which shows only once fewer are tried: back at once, and not again soon.
        let mut c = Count::from(3);
        assert_eq!((1..=48).filter_map(|_| c.frame(false, true)).last(), Some(2));
        assert_eq!((1..=48).filter_map(|_| c.frame(true, false)).last(), Some(3));
        assert_eq!((c.quick, c.hold, c.again), (false, 1024, 2048));
        assert_eq!((1..=1000).filter_map(|_| c.frame(false, true)).last(), None);
        // The frames' own rate held by something else, as by a limit of 30: they have no time to spare, and nothing changes.
        let mut c = Count::from(3);
        assert_eq!(taking(&mut c, 900, 3.33), 3);
    }

    #[test]
    fn a_screen_that_refreshes_when_it_likes_is_left_to_the_clock() {
        let ms = |ms: f64| Duration::from_secs_f64(ms / 1000.0);
        // 120 Hz, even: a wait takes up to one refresh, and a thread that is woken late now and then is no sign of anything.
        let mut even = Beat::from(ms(8.31), Some(ms(8.33)));
        assert!((0..10_000).all(|i| !even.waited(ms(if i % 10 == 0 { 25.0 } else { f64::from(i % 9) }))));
        // The same screen with a variable rate, seen only once frames are paced: 23 ms for each wait. Within a quarter of a second it is known, for good.
        let mut own = Beat::from(ms(8.05), Some(ms(8.33)));
        assert_eq!((1..100).find(|_| own.waited(ms(23.2))), Some(Beat::ENOUGH));
        assert!(own.waited(ms(1.0)));
        // Seen at once: 200 Hz by its mode, and 20.6 ms for the shortest of all that were measured.
        assert_eq!(Beat::from(ms(20.57), Some(ms(5.0))), Beat { refresh: ms(5.0), long: 0, clock: true });
        // With such a screen only a number the player chose is counted in refreshes; with any other `auto` is, too.
        assert!(own.by_clock_alone(-1) && !own.by_clock_alone(4));
        assert!(!even.by_clock_alone(-1) && !even.by_clock_alone(4));
        // Nobody knows its mode: as measured.
        assert_eq!(Beat::from(ms(20.57), None), Beat { refresh: ms(20.57), long: 0, clock: false });
    }

    #[test]
    fn the_clock_returns_when_the_frame_is_due() {
        let now = Instant::now();
        until(now + Duration::from_millis(12));
        assert!(now.elapsed() >= Duration::from_millis(12));
        // One that is due already goes at once.
        let late = Instant::now();
        until(now);
        assert!(late.elapsed() < Duration::from_millis(5));
    }

    #[test]
    fn frames_about_as_full_as_a_menu_do_not_turn_the_pace_on_and_off() {
        let mut w = World { is: false, other: 0 };
        let mut go = |n: u32, draws: &[u64]| (0..n).map(|i| w.frame(draws[i as usize % draws.len()])).collect::<Vec<_>>();
        assert!(go(29, &[4000]).iter().all(|is| !is) && go(1, &[4000])[0]);
        // The map: some have a few more draws than the least of the world's, some fewer.
        assert!(go(998, &[190, 210, 150, 180, 199, 200]).iter().all(|is| *is));
        // A menu that stays: from its thirtieth frame on.
        assert!(go(29, &[60]).iter().all(|is| *is));
        assert!(go(100, &[60]).iter().all(|is| !is));
        assert!(go(1000, &[190, 210]).iter().all(|is| !is));
    }

    #[test]
    fn a_present_waits_only_if_it_is_asked_to() {
        set_interval(Some(3));
        assert_eq!(interval(), 3);
        set_interval(None);
        assert!(interval() <= 1);
    }
}
