//! The performance panel, in a corner of the output: the title's frame rate and frame time over
//! the last second (with the rate frame generation presents at, while it runs, in brackets after
//! the title's) and a graph of the last frames' times, the same pair for the slowest hundredth and
//! thousandth of the last minute's frames and for its longest frame, how busy the card is and what
//! a frame copies, the process's and the card's memory (the card's as use / the limit of the kept
//! textures / budget), what of the card's memory each of the layer's pools holds
//! (`crate::hostmem`), and the host pipelines made and being made. F9 (`darner_hle`'s gameinput)
//! goes through its sizes: small (one line painted by [`super::painted`]: the rate, the frame time
//! and the 1 % low), medium (this panel, as text) and off. Shown from the start with
//! `DARNER_PERF_OVERLAY` (`mini`, or `1` or `medium`). The settings menu, in the middle, shows
//! beside it.
//!
//! Hidden, a present reads one atomic here (and, at most every 50 ms, F9: [`poll_key`]). Shown, each of the title's frames at the host's present
//! notes its time ([`frame`]), and four times a second the panel is made anew from counts kept
//! elsewhere: atomics, the frame line's per-second figures ([`second`]) and the system's memory
//! queries; no lock of the submission path is taken.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// The panel's size: off, small or medium.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Off = 0,
    Small = 1,
    Medium = 2,
}

impl Size {
    pub fn of(n: u32) -> Size {
        match n % 3 {
            1 => Size::Small,
            2 => Size::Medium,
            _ => Size::Off,
        }
    }
}

/// Presses of F9 so far (the size is this modulo 3, [`Size::of`]), with the environment's start
/// size; [`UNREAD`] until the environment was read.
static TOGGLES: AtomicU32 = AtomicU32::new(UNREAD);
const UNREAD: u32 = u32::MAX;

/// [`TOGGLES`], read from the environment the first time.
fn toggles() -> u32 {
    let t = TOGGLES.load(Ordering::Acquire);
    if t != UNREAD {
        return t;
    }
    let start = match std::env::var("DARNER_PERF_OVERLAY").unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" => Size::Off,
        "mini" | "small" => Size::Small,
        _ => Size::Medium,
    };
    let _ = TOGGLES.compare_exchange(UNREAD, start as u32, Ordering::AcqRel, Ordering::Acquire);
    TOGGLES.load(Ordering::Acquire)
}

/// The panel's size now.
pub fn size() -> Size {
    Size::of(toggles())
}

/// Whether F9 is held, as last seen.
static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static F9_RESERVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The Darner mouse layout uses F9 for cursor capture.
pub fn reserve_f9(reserved: bool) {
    F9_RESERVED.store(reserved, Ordering::Relaxed);
}

/// F9 seen held or not (by the title's input or by [`poll_key`]): a press shows the next size.
pub fn key(held: bool) {
    if HELD.swap(held, Ordering::AcqRel) != held && held && !F9_RESERVED.load(Ordering::Relaxed) {
        toggle();
    }
}

/// F9 read while the game's window has the focus, at most every [`POLL_EVERY_MS`]: the title does not
/// poll its input at every moment (at the start, while it loads), and a press then was lost. (A
/// press is held for longer than that, and the queries are system calls: not made at each present.)
fn poll_key() {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1;
    let last = LAST.load(Ordering::Relaxed);
    if last != 0 && now - last < POLL_EVERY_MS {
        return;
    }
    LAST.store(now, Ordering::Relaxed);
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut pid = 0u32;
    // SAFETY: plain queries of the foreground window and the key's state.
    let ours = unsafe {
        let window = GetForegroundWindow();
        !window.is_invalid() && GetWindowThreadProcessId(window, Some(&mut pid)) != 0 && pid == std::process::id()
    };
    if ours {
        // SAFETY: as above.
        key(unsafe { GetAsyncKeyState(0x78) } as u16 & 0x8000 != 0);
        // SAFETY: as above.
        stats_key(unsafe { GetAsyncKeyState(0x72) } as u16 & 0x8000 != 0);
    }
}

/// Whether F3 is held, as last seen.
static STATS_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// F3, Darner's stats key, seen held or not: a press shows the full
/// (medium) panel, or hides it when any size is shown.
pub fn stats_key(held: bool) {
    if STATS_HELD.swap(held, Ordering::AcqRel) != held && held {
        stats_toggle();
    }
}

/// One press of F3 from elsewhere (a controller binding, F1 > Controls): the
/// full (medium) panel shown, or hidden when any size is shown.
pub fn stats_toggle() {
    set_size(if size() == Size::Off { Size::Medium } else { Size::Off });
}

/// The time between two readings of F9 by [`poll_key`].
const POLL_EVERY_MS: u64 = 50;

/// The next size: small, medium, off, and small again.
pub fn toggle() {
    toggles();
    // Under the sampler's lock, so that a panel being made as it is hidden
    // is not shown after.
    let _sampler = sampler::lock();
    let now = Size::of(TOGGLES.fetch_add(1, Ordering::AcqRel).wrapping_add(1));
    if now == Size::Off {
        super::hide_corner();
    }
    super::painted::sized(now);
}

/// Shows the panel at `size` from now on (the settings menu): as F9 would after enough presses.
pub fn set_size(size: Size) {
    let t = toggles();
    let _sampler = sampler::lock();
    let ahead = (size as u32 + 3 - t % 3) % 3;
    if ahead == 0 {
        return;
    }
    TOGGLES.store(t + ahead, Ordering::Release);
    if size == Size::Off {
        super::hide_corner();
    }
    super::painted::sized(size);
}

/// Sessions of the panel so far: one more each time it shows after being off, so that its history
/// starts anew then but not from size to size.
fn session(t: u32) -> u32 {
    // Each round of three presses is one session; the start size counts as the first round's.
    t / 3
}

/// Frame generation now: frames shown for each of the title's (0: off), its name, whether it is
/// AMD's (one added to each), and whether Streamline presents the generated frames (our presents
/// then count only the title's).
pub(super) fn generation() -> (u32, &'static str, bool, bool) {
    if crate::slfg::live() {
        let n = crate::slfg::shown_per_frame().max(crate::slfg::asked_per_frame());
        return if n > 1 { (n, "DLSS", false, true) } else { (0, "", false, true) };
    }
    match crate::dlssfg::running() {
        Some(g) => (
            crate::dlssfg::generated_each() + 1,
            g.name(),
            matches!(g, crate::dlssfg::Generator::Fsr | crate::dlssfg::Generator::Ditto),
            false,
        ),
        None => (0, "", false, false),
    }
}

/// Swap chain presents so far, on either path (the title's frames, and
/// frame generation's own with them).
/// The startup surface waits for a successful swap, excluding occluded presents.
pub static STARTUP_PRESENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// A swap chain present was made.
pub(crate) fn presented() {
    PRESENTS.fetch_add(1, Ordering::Relaxed);
}

/// The frame line's figures of its last second, as f32 bits (NaN before
/// the first): the card's busy share in percent (NaN too while it is not
/// known), and the megabytes of title memory a frame copied.
static BUSY: AtomicU32 = AtomicU32::new(u32::MAX);
static COPIED: AtomicU32 = AtomicU32::new(u32::MAX);

/// The frame line's figures of the second just counted (`host`'s meter).
pub(crate) fn second(busy_percent: Option<f64>, copied_mb: f64) {
    BUSY.store(
        (busy_percent.unwrap_or(f64::NAN) as f32).to_bits(),
        Ordering::Relaxed,
    );
    COPIED.store((copied_mb as f32).to_bits(), Ordering::Relaxed);
}

/// The card's busy share of the last second, in percent (none while it is not known).
pub(super) fn busy_percent() -> Option<f64> {
    let busy = f32::from_bits(BUSY.load(Ordering::Relaxed));
    busy.is_finite().then_some(f64::from(busy))
}

/// What the settings menu's live card shows (F1): the frame rates of the frame-rate line
/// (the same figures, with any panel setting; none until the first second is counted), the
/// card's busy share in percent, and the card's own memory in use and its budget, in bytes.
pub fn live() -> (Option<super::display::Rates>, Option<f64>, Option<(u64, u64)>) {
    (super::display::rates(), busy_percent(), memory_now())
}

/// `DARNER_PANEL_READINGS=0`: the F3 panel takes no readings of its own (the card's memory,
/// CPU use, RAM), a test of whether they cost the frame (#1060: with the panel open, p95 and
/// p99 about 13% worse while the card idles, and painting off the present thread did not
/// help). The panel then shows those rows empty.
pub(crate) fn panel_readings_off() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var("DARNER_PANEL_READINGS").is_ok_and(|v| v.trim() == "0"))
}

/// The card's memory groups for the F3 panel (`Host::video_memory_groups`), asked of the
/// driver at most once a second: the panel asked up to three times every refresh, each two
/// driver queries, on the thread that presents. None with [`panel_readings_off`].
pub(crate) fn panel_vram() -> Option<[[u64; 4]; 2]> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    if panel_readings_off() {
        return None;
    }
    static LAST: Mutex<Option<(Instant, Option<[[u64; 4]; 2]>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, groups)) = *last
        && at.elapsed() < Duration::from_secs(1)
    {
        return groups;
    }
    let groups = crate::host::host().and_then(|h| h.video_memory_groups());
    *last = Some((Instant::now(), groups));
    groups
}

/// The card's own memory in use and its budget, in bytes.
fn memory_now() -> Option<(u64, u64)> {
    let [budget, used, ..] = crate::host::host()?.video_memory()?;
    Some((used, budget))
}

#[cfg(test)]
mod panel_off_present {
    #[test]
    fn a_frame_does_not_wait_for_the_panels_refresh() {
        super::set_size(super::Size::Medium);
        // The panel's state held, as a refresh reading the PC's figures holds it.
        let refreshing = super::sampler::lock();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            super::sampler::frame();
            let _ = tx.send(());
        });
        let returned = rx.recv_timeout(std::time::Duration::from_millis(500)).is_ok();
        drop(refreshing);
        super::set_size(super::Size::Off);
        assert!(returned, "the present waited for the panel's refresh");
    }
}

pub(crate) use sampler::frame;

// A trial is explicitly armed by F1. Measure title presents before frame generation.
static TRIAL_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TRIAL: std::sync::Mutex<Option<Trial>> = std::sync::Mutex::new(None);
struct Trial {
    start: std::time::Instant,
    last: std::time::Instant,
    intervals: Vec<f32>,
    done: bool,
}

pub fn trial_start() {
    let now = std::time::Instant::now();
    *TRIAL.lock().unwrap_or_else(|e| e.into_inner()) = Some(Trial {
        start: now, last: now, intervals: Vec::with_capacity(1024), done: false,
    });
    TRIAL_ACTIVE.store(true, std::sync::atomic::Ordering::Release);
}

fn record_trial() {
    let mut guard = TRIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(t) = guard.as_mut() else { return };
    let now = std::time::Instant::now();
    let ms = now.duration_since(t.last).as_secs_f32() * 1000.0;
    t.last = now;
    if t.done || now.duration_since(t.start).as_secs() < 3 { return }
    t.intervals.push(ms);
    if now.duration_since(t.start).as_secs() >= 23 {
        t.done = true;
        TRIAL_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
    }
}

pub fn trial_take(cancel: bool) -> Option<Vec<f32>> {
    if !cancel && TRIAL_ACTIVE.load(std::sync::atomic::Ordering::Acquire) { return None }
    let mut guard = TRIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !cancel && !guard.as_ref().is_some_and(|t| t.done) { return None }
    TRIAL_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
    guard.take().filter(|t| t.done).map(|t| t.intervals)
}


/// The swap chain's size as the overlay last drew on it (width << 32 |
/// height), for the panel's output row.
pub(crate) static OUTPUT: AtomicU64 = AtomicU64::new(0);

/// The title's output for the panel's Picture rows, from [`OUTPUT`] (the
/// window's back buffer, `w << 32 | h`), and the run's supersampling: with it
/// on, the title's output is above the window's size
/// (`darner_core::supersample`). `(0, 0)` before the first panel.
fn title_output(out: u64) -> ((u32, u32), Option<darner_core::supersample::Supersample>) {
    let (w, h) = ((out >> 32) as u32, out as u32);
    match darner_core::supersample::active() {
        Some(s) if w > 0 => (s.output, Some(s)),
        ss => ((w, h), ss.filter(|_| w > 0)),
    }
}

/// A factor as the panel says it: `1.5x`, `2x`, `1.25x`.
fn factor_text(f: f32) -> String {
    let t = format!("{f:.2}");
    format!("{}x", t.trim_end_matches('0').trim_end_matches('.'))
}

/// Frame times (ms) for the 1% low, 0.1% low, and longest frame. Both F9
/// panels use the mean duration of the slowest fraction of title frames.
pub(super) fn frame_lows(times: impl ExactSizeIterator<Item = f32>) -> Option<[f32; 3]> {
    let count = times.len();
    if count < 100 {
        return None;
    }
    let mut samples: Vec<_> = times.collect();
    let one = count.div_ceil(100);
    let tenth = count.div_ceil(1000);
    let descending = |a: &f32, b: &f32| b.total_cmp(a);
    samples.select_nth_unstable_by(one - 1, descending);
    let tail = &mut samples[..one];
    tail.sort_unstable_by(descending);
    Some([tail.iter().sum::<f32>() / one as f32, tail[..tenth].iter().sum::<f32>() / tenth as f32, tail[0]])
}

#[cfg(test)]
#[test]
fn the_panel_says_supersampling_s_factor_shortly() {
    assert_eq!(factor_text(1.5), "1.5x");
    assert_eq!(factor_text(2.0), "2x");
    assert_eq!(factor_text(1.25), "1.25x");
    // Without supersampling (this test process sets none): the back buffer's size.
    assert_eq!(title_output(2560 << 32 | 1440), ((2560, 1440), None));
    assert_eq!(title_output(0), ((0, 0), None));
}

#[cfg(test)]
#[test]
fn frame_lows_match_the_sorted_tail_across_cutoffs_and_ties() {
    for n in [0usize, 99, 100, 101, 200, 999, 1000, 1001, 3600] {
        let mut times: Vec<_> = (0..n).map(|i| (i * 37 % 53 + 5) as f32).collect();
        let got = frame_lows(times.iter().copied());
        if n < 100 {
            assert_eq!(got, None);
            continue;
        }
        times.sort_by(|a, b| b.total_cmp(a));
        let mean = |k: usize| times[..k].iter().sum::<f32>() / k as f32;
        assert_eq!(got, Some([mean(n.div_ceil(100)), mean(n.div_ceil(1000)), times[0]]));
    }
}

mod sampler {
    use std::collections::VecDeque;
    use std::sync::{Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    use super::super::dfont::{Rgb, theme};
    use super::super::dstats::{self, Piece, StatRow, Unit, detail, largest_first, metric};
    use super::super::{Band, Panel, Row, Span, Tone};
    use crate::host::temps;
    use crate::hostmem::{Place, Pool};
    use crate::submitzones::{PART_NAMES, PARTS, PLACES, SLOTS, Place as Stage, longest_taken, parts_now, spent_now};
    use super::{BUSY, COPIED, OUTPUT, Ordering, PRESENTS, Size, TOGGLES, session, toggles};

    /// The per-phase bar's parts (Darner's SUBMIT bar, with a part for each
    /// stage and place the base times, `crate::submitzones::Place`, in its
    /// order): label and colour.
    const PHASES: [(&str, [u8; 3]); PLACES] = [
        ("perf.phase.lock", [255, 120, 110]),
        ("perf.phase.plan", [120, 230, 180]),
        ("perf.phase.blocked", [255, 160, 90]),
        ("perf.phase.sweep", [150, 200, 120]),
        ("perf.phase.begin", [110, 200, 150]),
        ("perf.phase.write_watch", [255, 190, 70]),
        ("perf.phase.steps", [80, 214, 230]),
        ("perf.phase.preludes", [100, 180, 230]),
        ("perf.phase.flush", [120, 160, 240]),
        ("perf.phase.snapshots", [140, 210, 235]),
        ("perf.phase.pieces_send", [190, 150, 255]),
        ("perf.phase.texture_send", [210, 130, 250]),
        ("perf.phase.small_send", [230, 160, 240]),
        ("perf.phase.cut_wait", [250, 190, 220]),
        ("perf.phase.tiles_send", [180, 140, 190]),
        ("perf.phase.card_copies", [244, 124, 206]),
        ("perf.phase.execute", [170, 155, 255]),
        ("perf.phase.after", [160, 240, 205]),
        ("perf.phase.sync", [255, 98, 124]),
        ("perf.phase.title_queue", [255, 140, 70]),
        ("perf.phase.join", [200, 120, 255]),
        ("perf.phase.flights", [180, 100, 230]),
        ("perf.phase.landings", [255, 230, 100]),
        ("perf.phase.release", [230, 210, 120]),
        ("perf.phase.present", [86, 156, 255]),
        ("perf.phase.signal", [168, 196, 92]),
        ("perf.phase.wait", [204, 164, 126]),
        ("perf.phase.frame_wait", [136, 140, 150]),
    ];
    /// The frame bar's short names of the parts of [`PHASES`], in its order, as Darner's
    /// SUBMIT bar names its parts.
    const SHORT: [&str; PLACES] = [
        "LCK", "PLN", "SET", "SWP", "BEG", "WW", "STP", "PRE", "FLS", "SNP", "PCS", "TXS", "SML", "CUT", "TIL", "CPY", "EXE", "AFT",
        "SYN", "TQ", "JON", "FLT", "LND", "REL", "PRS", "SIG", "QW", "FW",
    ];
    /// The rest of the frame on its thread: the title's own work (its game
    /// and render code, and our recording of its lists inside its calls).
    const OUTSIDE: [u8; 3] = [84, 92, 110];
    /// How much of each new sample the bar takes; the rest is what it
    /// showed, so that one slow frame does not throw it about.
    const SMOOTH: f32 = 0.25;
    /// The bar's mark: a frame at 30 fps.
    const MARK_MS: f32 = 1000.0 / 30.0;
    /// Bars of each history graph (FPS, CPU, RAM, VRAM): one a refresh, as Darner's.
    const HISTORY: usize = dstats::HISTORY;
    /// The frame bar's parts under this many microseconds are joined into one (Darner's).
    const TIME_LEAST: u64 = 500;
    /// The card's memory bar's parts under this many bytes are joined into one (Darner's).
    const PIECE_LEAST: u64 = 100 << 20;
    /// The phases of one sample: the frame's thread's, per frame, and the
    /// other threads' submit work per frame.
    #[derive(Clone, Copy)]
    struct Phases {
        frame: [f32; PLACES],
        others: f32,
    }

    /// The panel's width in characters with English labels: its values are
    /// laid against it, and [`Panel::fit`] widens the panel when a
    /// translated label needs more. The graph has a bar for each three
    /// pixels of the width before scaling ([`graph`] frames).
    const COLUMNS: u16 = 30;
    /// The frames the graph has bars for at a panel `columns` wide.
    fn graph(columns: u16) -> usize {
        usize::from(columns) * 4
    }
    /// How often the panel is made anew.
    const REFRESH: Duration = Duration::from_millis(500);
    /// The frames the rate and the time are of: the last second's.
    const RATE_OVER_MS: f32 = 1000.0;
    /// The frames the lows and the longest frame are of: the last minute's.
    const LOWS_OVER_MS: f32 = 60_000.0;
    /// The samples of the presents' count the presented rate is over (the
    /// last second's, at [`REFRESH`]).
    const PRESENT_SAMPLES: usize = 5;

    /// What the panel is made from, kept while it shows.
    pub(super) struct Sampler {
        /// The [`session`] it was started in: shown again, it starts anew.
        session: u32,
        last: Instant,
        /// The last frames' times, milliseconds, oldest first.
        times: VecDeque<f32>,
        /// The times of the last [`LOWS_OVER_MS`] of frames, oldest first,
        /// and their sum.
        minute: VecDeque<f32>,
        minute_ms: f32,
        refreshed: Option<Instant>,
        /// The presents' count at the last refreshes, oldest first.
        presents: VecDeque<(Instant, u64)>,
        /// `crate::submitzones::SPENT` at the last refresh, the frames and
        /// their milliseconds since, and the per-phase bar, smoothed.
        spent: [[u64; PLACES]; SLOTS],
        /// `crate::submitzones::parts_now` at the last refresh.
        parts: [[u64; PARTS]; SLOTS],
        frames_since: u32,
        ms_since: f32,
        phases: Option<Phases>,
        /// For the next check line ([`Sampler::check`]).
        checked: Instant,
        /// The CPU times and card clock at the last reading ([`Pc`]), the
        /// readings, and the history graphs (fractions, oldest first).
        cpu_then: Option<(Instant, (u64, u64, u64), [u64; 2], u64, u64)>,
        pc: Pc,
        graphs: [VecDeque<f32>; dstats::GRAPHS],
        /// The panel's own cost: microseconds a frame, smoothed.
        cost_us: f32,
        /// The widest the panel was made while it shows: it does not
        /// narrow again as a row comes and goes or a figure loses a digit,
        /// which would move every value at the refresh.
        columns: u16,
    }

    static SAMPLER: Mutex<Option<Sampler>> = Mutex::new(None);

    pub(super) fn lock() -> MutexGuard<'static, Option<Sampler>> {
        SAMPLER.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One of the title's frames reached the host's present (on either
    /// path).
    pub(crate) fn frame() {
        super::poll_key();
        if super::TRIAL_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
            super::record_trial();
        }
        let size = Size::of(toggles());
        if size == Size::Off {
            return;
        }
        if size == Size::Small {
            // (The small panel is painted: its record is `painted`'s.)
            super::super::painted::frame(PRESENTS.load(Ordering::Relaxed));
            return;
        }
        if Size::of(TOGGLES.load(Ordering::Acquire)) != Size::Medium {
            return;
        }
        // The present only notes when the frame ended; the panel's thread does the rest.
        {
            let mut ends = ENDS.lock().unwrap_or_else(|e| e.into_inner());
            if ends.len() < MAX_ENDS {
                ends.push(Instant::now());
            }
        }
        PANEL_THREAD.get_or_init(|| {
            let _ = std::thread::Builder::new().name("darner-panel".into()).spawn(panel_thread);
        });
    }

    /// The frames' ends the present noted since the panel's thread last looked.
    static ENDS: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
    /// At most this many are kept (a stalled panel thread does not grow the list).
    const MAX_ENDS: usize = 4096;
    static PANEL_THREAD: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    /// How often the panel's thread looks for new frames.
    const LOOK_EVERY: Duration = Duration::from_millis(100);

    /// The panel's thread: everything the medium panel does at a frame but note its end.
    /// Its half-second refresh reads Windows' and the driver's figures (the processors' clock
    /// through PDH, the PC's and the card's memory, the card memory manager's figures, under
    /// its lock) and paints with GDI; done in the present, it held the present tens of
    /// milliseconds twice a second (1440p, RTX 5070 Ti: the frame after came 45 ms late and
    /// the one after 15 ms early, 5 % of the bench flight's frames a second lost).
    fn panel_thread() {
        loop {
            std::thread::sleep(LOOK_EVERY);
            let ends = std::mem::take(&mut *ENDS.lock().unwrap_or_else(|e| e.into_inner()));
            if !ends.is_empty() {
                take_frames(&ends);
            }
        }
    }

    /// The frames that ended at `ends` (oldest first), then the panel's refresh when due.
    fn take_frames(ends: &[Instant]) {
        let mut held = lock();
        // Read under the lock F9 takes: a panel hidden meanwhile is not shown again.
        let t = TOGGLES.load(Ordering::Acquire);
        let Some(&first) = ends.first() else { return };
        if Size::of(t) != Size::Medium {
            return;
        }
        if held.as_ref().is_none_or(|s| s.session != session(t)) {
            // (What the panel's last session left.)
            longest_taken();
            *held = Some(Sampler {
                session: session(t),
                last: first,
                times: VecDeque::with_capacity(graph(COLUMNS) + 1),
                minute: VecDeque::new(),
                minute_ms: 0.0,
                refreshed: None,
                presents: VecDeque::with_capacity(PRESENT_SAMPLES + 1),
                spent: spent_now(),
                parts: parts_now(),
                frames_since: 0,
                ms_since: 0.0,
                phases: None,
                checked: first,
                cpu_then: None,
                pc: Pc::default(),
                graphs: std::array::from_fn(|_| VecDeque::new()),
                cost_us: 0.0,
                columns: COLUMNS,
            });
        }
        let s = held.as_mut().expect("made above");
        for &at in ends {
            s.note(at);
        }
        let now = Instant::now();
        if s.refreshed.is_some_and(|at| now.duration_since(at) < REFRESH) {
            return;
        }
        s.refreshed = Some(now);
        s.sample_phases();
        s.sample_pc(now);
        s.presents.push_back((now, PRESENTS.load(Ordering::Relaxed)));
        if s.presents.len() > PRESENT_SAMPLES {
            s.presents.pop_front();
        }
        // Darner's panel, painted; the base's text panel if it cannot be.
        let (rows, graphs, below) = s.darner_panel();
        let height = (OUTPUT.load(Ordering::Relaxed) as u32).max(720);
        match dstats::paint(&rows, graphs.as_deref(), &below, height) {
            Some(picture) => super::super::show_painted_in_corner(std::sync::Arc::new(move |_, _| Some(picture.clone()))),
            None => {
                let panel = s.panel().fit(s.columns);
                s.columns = panel.columns;
                super::super::show_in_corner(panel);
            }
        }
        // The panel's own cost a frame: what making it took, over the frames of a refresh.
        let cost = now.elapsed().as_secs_f32() * 1e6 / (REFRESH.as_secs_f32() * 1000.0 / s.times.back().copied().unwrap_or(16.7).max(1.0));
        s.cost_us += SMOOTH * (cost - s.cost_us);
    }

    impl Sampler {
        /// A frame that ended at `now`: its time into the graph and the minute's lows.
        fn note(&mut self, now: Instant) {
            let s = self;
            if s.refreshed.is_some() {
                let ms = now.duration_since(s.last).as_secs_f32() * 1000.0;
                s.times.push_back(ms);
                while s.times.len() > graph(s.columns) {
                    s.times.pop_front();
                }
                s.minute.push_back(ms);
                s.minute_ms += ms;
                s.frames_since += 1;
                s.ms_since += ms;
                while s.minute.len() > 1 && s.minute_ms - s.minute[0] >= LOWS_OVER_MS {
                    s.minute_ms -= s.minute.pop_front().unwrap_or(0.0);
                }
            }
            s.last = now;
            // The first frame after the panel was made only starts the count.
            if s.refreshed.is_none() {
                s.refreshed = Some(now.checked_sub(REFRESH).unwrap_or(now));
            }
        }
    }

    fn span(column: u16, text: impl Into<String>, tone: Tone) -> Span {
        Span {
            column,
            text: text.into(),
            tone,
        }
    }

    /// A span that ends at the panel's right edge.
    fn right(text: impl Into<String>, tone: Tone) -> Span {
        let text = text.into();
        span(COLUMNS.saturating_sub(darner_core::i18n::display_width(&text) as u16), text, tone)
    }

    /// A row of a label at the left and its value at the right.
    fn line(label: &str, value: impl Into<String>, tone: Tone) -> Row {
        Row {
            band: Band::Plain,
            spans: vec![span(0, label, Tone::Dim), right(value, tone)],
        }
    }

    /// A frame time as the rate it makes and itself, in the columns every
    /// such row shares: "<rate> fps  <time> ms", the time with a decimal
    /// under 100 ms.
    fn rate_and_time(ms: f32) -> String {
        let time = if ms < 99.95 { format!("{ms:.1}") } else { format!("{ms:.0}") };
        format!("{:>3.0} fps {time:>6} ms", 1000.0 / ms.max(0.001))
    }

    fn gb(bytes: u64) -> f64 {
        bytes as f64 / f64::from(1u32 << 30)
    }

    /// A size as the pools' rows give it: GB with a decimal from 1 GB on,
    /// else MB.
    fn size(bytes: u64) -> String {
        if bytes >= 1 << 30 { format!("{:.1} GB", gb(bytes)) } else { format!("{} MB", bytes >> 20) }
    }

    /// A pool's colour, distinct from the others' on the panel's dark
    /// ground.
    fn colour(pool: Pool) -> [u8; 3] {
        match pool {
            Pool::Streamed => [86, 156, 255],
            Pool::Textures => [255, 146, 72],
            Pool::Copies => [96, 206, 124],
            Pool::FedHeap => [236, 206, 76],
            Pool::Geometry => [184, 124, 255],
            Pool::RayTracing => [255, 98, 124],
            Pool::Bind => [80, 214, 214],
            Pool::FrameGen => [244, 124, 206],
            Pool::Sharpen => [140, 232, 176],
            Pool::Upload => [168, 196, 92],
            Pool::ReadBack => [204, 164, 126],
            Pool::Diagnostics => [164, 164, 196],
            Pool::AliasPool => [226, 232, 120],
        }
    }

    /// The rate frame generation presents at, in the head.
    const GENERATED: [u8; 3] = [132, 204, 148];

    /// The free space of the layer's heaps, what is under [`ROW_LEAST`]
    /// together, and the card's memory no pool names.
    const FREE: [u8; 3] = [112, 132, 162];
    const OTHER: [u8; 3] = [136, 140, 150];
    const UNNAMED: [u8; 3] = [84, 92, 110];

    /// A pool with less than this on the card has no row of its own.
    const ROW_LEAST: u64 = 64 << 20;

    /// The card's memory by the layer's pools, under the `VRAM` row: a bar
    /// of the pools and the free space of the layer's heaps stacked,
    /// largest first, and the memory no pool names after them, on a scale
    /// whose whole width is the larger of `budget` and `used` (or of what
    /// the pools hold), with a mark at the budget; then, largest first, a
    /// row for each of these of [`ROW_LEAST`] or more, its name in its
    /// colour and its size, with a bar of its share of the same scale
    /// under it; the smaller ones, whatever they are, in one row.
    fn memory(rows: &mut Vec<Row>, budget: u64, used: u64) {
        let a = crate::hostmem::now();
        let mut parts: Vec<(&str, u64, [u8; 3])> =
            a.largest(Place::Card).into_iter().map(|(p, bytes)| (p.name(), bytes, colour(p))).collect();
        if a.free[Place::Card as usize] > 0 {
            parts.push((darner_core::i18n::text("perf.heaps_free"), a.free[Place::Card as usize], FREE));
        }
        parts.sort_by_key(|&(_, bytes, _)| std::cmp::Reverse(bytes));
        let named = a.total(Place::Card);
        let unnamed = used.saturating_sub(named);
        let scale = budget.max(used).max(named).max(1);
        let share = |bytes: u64| (u128::from(bytes) * u128::from(u16::MAX) / u128::from(scale)) as u16;
        let meter = |parts: Vec<(u16, [u8; 3])>, mark: Option<u16>, thick: u8| Row {
            band: Band::Meter { parts, mark, thick },
            spans: Vec::new(),
        };
        let stacked = parts.iter().map(|&(_, bytes, c)| (share(bytes), c)).chain([(share(unnamed), UNNAMED)]).collect();
        rows.push(meter(stacked, Some(share(budget)), 4));
        if unnamed > 0 {
            let at = parts.iter().position(|p| p.1 < unnamed).unwrap_or(parts.len());
            parts.insert(at, (darner_core::i18n::text("perf.unnamed_vram"), unnamed, UNNAMED));
        }
        let small: u64 = parts.iter().filter(|p| p.1 < ROW_LEAST).map(|p| p.1).sum();
        parts.retain(|p| p.1 >= ROW_LEAST);
        if small > 0 {
            parts.push((darner_core::i18n::text("perf.smaller_pools"), small, OTHER));
        }
        for (name, bytes, c) in parts {
            // The remainder's name in the panel's dim tone: its colour is
            // dimmer, as its bar's place is.
            let tone = if c == UNNAMED { Tone::Dim } else { Tone::Rgb(c) };
            let spans = vec![span(0, name, tone), right(size(bytes), Tone::Text)];
            rows.push(Row { band: Band::Plain, spans });
            rows.push(meter(vec![(share(bytes), c)], None, 2));
        }
    }

    /// The end of the check line: the parts of `texture_send`, per frame over
    /// the last refresh as the line's other figures, and as those of the
    /// presenting thread alone (the title sends nearly all its lists on it);
    /// then the longest single submission since the last line (`longest`,
    /// milliseconds: each part's own, then the whole stage's), of whatever
    /// thread, which an average over a refresh does not show. Nothing where
    /// neither comes to what the line shows of a stage.
    fn texture_parts(stage: f32, parts: [f32; PARTS], longest: [f32; PARTS + 1]) -> String {
        if stage < 0.05 && longest[PARTS] < 0.05 {
            return String::new();
        }
        let named = |ms: &[f32]| {
            PART_NAMES.iter().zip(ms).map(|(name, ms)| format!("{name} {ms:.2}")).collect::<Vec<_>>().join(", ")
        };
        format!(
            "; texture_send on the presenting thread is {}; its longest in one submission since the last line, any thread: \
             {:.2} ms (each part's longest: {})",
            named(&parts),
            longest[PARTS],
            named(&longest[..PARTS])
        )
    }

    #[cfg(test)]
    #[test]
    fn the_check_line_has_the_parts_of_the_texture_stage_where_it_has_the_stage() {
        let parts = [0.1, 0.25, 1.5, 0.0, 0.02, 0.3];
        let longest = [0.05, 0.2, 3.0, 0.0, 0.0, 0.1, 3.2];
        assert_eq!(texture_parts(0.04, parts, [0.01; PARTS + 1]), "");
        let line = "; texture_send on the presenting thread is submission 0.10, record 0.25, remakes 1.50, drain 0.00, send 0.02, \
                    held 0.30; its longest in one submission since the last line, any thread: 3.20 ms (each part's longest: \
                    submission 0.05, record 0.20, remakes 3.00, drain 0.00, send 0.00, held 0.10)";
        assert_eq!(texture_parts(2.17, parts, longest), line);
        // A spike in a stretch whose average is nothing.
        assert_eq!(texture_parts(0.04, parts, longest), line);
    }

    impl Sampler {
        /// The per-phase bar's new sample: the thread that presents is the
        /// frame's (the most time in the title's present, else the most of
        /// all), its places and stages per frame; the other threads' time
        /// beside it. Smoothed.
        fn sample_phases(&mut self) {
            let now = spent_now();
            let parts = parts_now();
            if self.frames_since > 0 {
                let frames = self.frames_since as f32;
                let delta: [[u64; PLACES]; SLOTS] =
                    std::array::from_fn(|t| std::array::from_fn(|p| now[t][p].saturating_sub(self.spent[t][p])));
                let total = |t: usize| delta[t].iter().sum::<u64>();
                let present = Stage::Present as usize;
                let frame = (0..SLOTS)
                    .filter(|&t| delta[t][present] > 0)
                    .max_by_key(|&t| delta[t][present])
                    .or_else(|| (0..SLOTS).max_by_key(|&t| total(t)))
                    .unwrap_or(0);
                let fresh = Phases {
                    frame: std::array::from_fn(|p| delta[frame][p] as f32 / 1e6 / frames),
                    others: (0..SLOTS).filter(|&t| t != frame).map(total).sum::<u64>() as f32 / 1e6 / frames,
                };
                self.phases = Some(match self.phases {
                    Some(old) => Phases {
                        frame: std::array::from_fn(|p| old.frame[p] + SMOOTH * (fresh.frame[p] - old.frame[p])),
                        others: old.others + SMOOTH * (fresh.others - old.others),
                    },
                    None => fresh,
                });
                let texture = std::array::from_fn(|p| parts[frame][p].saturating_sub(self.parts[frame][p]) as f32 / 1e6 / frames);
                self.check(fresh, texture, self.ms_since / frames);
            }
            self.spent = now;
            self.parts = parts;
            self.frames_since = 0;
            self.ms_since = 0.0;
        }

        /// Every ten seconds while the panel shows, a line in the log that
        /// checks the bar: the frame's time against its phases and the
        /// rest (the title's own work), unsmoothed; and what `texture_send`
        /// is made of (`texture`, per frame).
        fn check(&mut self, p: Phases, texture: [f32; PARTS], frame_ms: f32) {
            if self.checked.elapsed() < Duration::from_secs(10) {
                return;
            }
            self.checked = Instant::now();
            let ours: f32 = p.frame.iter().sum();
            let mut parts: Vec<(usize, f32)> = p.frame.iter().copied().enumerate().filter(|&(_, ms)| ms >= 0.05).collect();
            parts.sort_by(|a, b| b.1.total_cmp(&a.1));
            let parts: Vec<String> =
                parts.iter().map(|&(i, ms)| format!("{} {ms:.2}", PHASES[i].0.trim_start_matches("perf.phase."))).collect();
            tracing::info!(
                "F3 phases: frame {frame_ms:.2} ms = our calls {ours:.2} ms + the title's own work {:.2} ms (over by {:.2}); \
                 other threads' submit work {:.2} ms; {}{}",
                (frame_ms - ours).max(0.0),
                (ours - frame_ms).max(0.0),
                p.others,
                parts.join(", "),
                texture_parts(p.frame[Stage::TextureSend as usize], texture, longest_taken().map(|ns| ns as f32 / 1e6))
            );
        }

        /// The per-phase bar: the frame's thread's phases and the rest of
        /// its frame (the title's own work) stacked on a scale of at least
        /// [`MARK_MS`] with a mark there, so that the parts add up to the
        /// frame time; then a row for each part of 0.1 ms or more, and the
        /// other threads' submit work.
        fn phase_rows(&self, rows: &mut Vec<Row>, frame_ms: f32) {
            let Some(p) = self.phases else { return };
            let ours: f32 = p.frame.iter().sum();
            let outside = (frame_ms - ours).max(0.0);
            rows.push(line(darner_core::i18n::text("perf.submit"), format!("{:.1} / {frame_ms:.1} ms", ours), Tone::Value));
            let scale = MARK_MS.max(frame_ms).max(ours).max(0.001);
            let share = |ms: f32| ((ms / scale).clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
            let parts = PHASES.iter().zip(p.frame).map(|(&(_, c), ms)| (share(ms), c)).chain([(share(outside), OUTSIDE)]).collect();
            rows.push(Row { band: Band::Meter { parts, mark: Some(share(MARK_MS)), thick: 4 }, spans: Vec::new() });
            let mut shown: Vec<(&str, [u8; 3], f32)> =
                PHASES.iter().zip(p.frame).filter(|&(_, ms)| ms >= 0.1).map(|(&(k, c), ms)| (k, c, ms)).collect();
            shown.sort_by(|a, b| b.2.total_cmp(&a.2));
            shown.push(("perf.phase.outside", OUTSIDE, outside));
            for (key, c, ms) in shown {
                let tone = if c == OUTSIDE { Tone::Dim } else { Tone::Rgb(c) };
                rows.push(Row { band: Band::Plain, spans: vec![span(0, darner_core::i18n::text(key), tone), right(format!("{ms:.1} ms"), Tone::Text)] });
            }
            rows.push(line(darner_core::i18n::text("perf.phase.other_threads"), format!("{:.1} ms", p.others), Tone::Dim));
        }

        /// The CPU's and memory's readings (Darner's panel), every half
        /// second, and a bar of each history graph.
        fn sample_pc(&mut self, now: Instant) {
            if super::panel_readings_off() {
                return;
            }
            let cpu = cpu_times();
            let clock = [
                crate::host::CARD_CLOCK_TOTAL[0].load(Ordering::Relaxed),
                crate::host::CARD_CLOCK_TOTAL[1].load(Ordering::Relaxed),
            ];
            let (draws, dropped) = (crate::draw::drawn(), crate::draw::dropped_now());
            match self.cpu_then {
                Some((then, before, clock_then, draws_then, dropped_then)) if now.duration_since(then) >= Duration::from_millis(500) => {
                    let seconds = now.duration_since(then).as_secs_f64();
                    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
                    let (game, pc) = cpu_percent(before, cpu, seconds, cores);
                    let (free, total, commit_left) = crate::host::specs::pc_memory();
                    let frames = (self.presents_per_second() * seconds).max(1.0);
                    let per = |a: u64, b: u64| a.saturating_sub(b) as f64 / frames;
                    self.pc = Pc {
                        cpu_game: game,
                        cpu_pc: pc,
                        free,
                        total,
                        commit_left,
                        idle_ms: per(clock[0], clock_then[0]) / 1e3,
                        gpu_wait_ms: per(clock[1], clock_then[1]) / 1e3,
                        draws: per(draws, draws_then),
                        dropped: per(dropped, dropped_then),
                        read: true,
                    };
                    self.cpu_then = Some((now, cpu, clock, draws, dropped));
                }
                Some(_) => {}
                None => self.cpu_then = Some((now, cpu, clock, draws, dropped)),
            }
            let vram = crate::overlay::perf::panel_vram().map(|g| g[0]);
            let fps = self.presents_per_second() as f32;
            let samples = [
                fps / 60.0,
                (self.pc.cpu_game / 100.0) as f32,
                if self.pc.total > 0 { (1.0 - self.pc.free as f64 / self.pc.total as f64) as f32 } else { 0.0 },
                vram.map_or(0.0, |g| if g[0] > 0 { g[1] as f32 / g[0] as f32 } else { 0.0 }),
            ];
            for (graph, v) in self.graphs.iter_mut().zip(samples) {
                graph.push_back(v.clamp(0.0, 1.0));
                while graph.len() > HISTORY {
                    graph.pop_front();
                }
            }
        }

        /// Darner's panel (F3, `dstats`): its parts top to bottom with a line between two of
        /// them, as Darner orders them, with the base's own figures in the part they belong
        /// to; the history graphs; then the frame's time bar with a line for each of its parts
        /// (every one, so that each millisecond of the frame is named), and the card's memory
        /// bar with a line for each pool. Each part under its `DARNER_PANEL_*` switch (on but
        /// the cost, as in Darner).
        fn darner_panel(&self) -> (Vec<StatRow>, Option<Vec<Vec<f32>>>, Vec<StatRow>) {
            let t = darner_core::i18n::text;
            let part = |name: &str, default: bool| match std::env::var(format!("DARNER_PANEL_{name}")).as_deref() {
                Ok("0") => false,
                Ok("1") => true,
                _ => default,
            };
            let small = |label: &str, value: String| StatRow::Metric { label: label.to_uppercase(), value, color: theme::MUTED, bold: false, small: true };
            let rgb = |c: [u8; 3]| -> Rgb { (c[0], c[1], c[2]) };
            let (mut n, mut sum) = (0u32, 0.0f32);
            for &ms in self.times.iter().rev() {
                if sum >= RATE_OVER_MS {
                    break;
                }
                (n, sum) = (n + 1, sum + ms);
            }
            let frame_ms = if n > 0 { sum / n as f32 } else { 0.0 };
            let fps = if n > 0 { n as f32 * 1000.0 / sum } else { 0.0 };
            let mut groups: Vec<Vec<StatRow>> = Vec::new();
            if part("FPS", true) {
                let mut g = vec![
                    StatRow::Metric { label: t("perf.fps").to_uppercase(), value: format!("{fps:.1}"), color: theme::CYAN, bold: true, small: false },
                    metric(t("perf.frame"), format!("{frame_ms:.1} MS"), theme::TEXT),
                ];
                match super::frame_lows(self.minute.iter().copied()) {
                    Some([one, tenth, longest]) => {
                        g.push(metric(t("perf.1pct_low"), format!("{:.1} FPS", 1000.0 / one.max(0.001)), theme::TEXT));
                        g.push(metric(t("perf.01pct_low"), format!("{:.1} FPS", 1000.0 / tenth.max(0.001)), theme::TEXT));
                        g.push(metric(t("perf.longest"), format!("{longest:.0} MS"), theme::MUTED));
                    }
                    None => g.push(metric(t("perf.longest"), "-".into(), theme::MUTED)),
                }
                groups.push(g);
            }
            if part("GAME", true) {
                let console = match crate::console::current() {
                    crate::console::Console::SeriesS => t("perf.console.series_s"),
                    _ => t("perf.console.series_x"),
                };
                groups.push(vec![
                    metric(t("perf.console"), console.to_uppercase(), theme::TEXT),
                    metric(t("perf.build"), crate::host::build_name().to_uppercase().chars().take(28).collect(), theme::MUTED),
                ]);
            }
            if part("PICTURE", true) {
                let mut g = Vec::new();
                let ((w, h), ss) = super::title_output(OUTPUT.load(Ordering::Relaxed));
                if w > 0 {
                    if crate::dlss::answers() {
                        let (sw, sh) = crate::dlss::render_size(w as i32, h as i32);
                        g.push(metric(t("perf.scene"), format!("{sw}X{sh}"), theme::TEXT));
                    }
                    let hdr = if crate::hdr::hdr_active() { "  HDR" } else { "" };
                    g.push(metric(t("perf.output"), format!("{w}X{h}{hdr}"), theme::TEXT));
                    if let Some(s) = ss {
                        let (ww, wh) = s.window;
                        g.push(metric(t("perf.window"), format!("{ww}X{wh}"), theme::TEXT));
                        g.push(metric(t("perf.supersampling"), super::factor_text(s.effective()).to_uppercase(), theme::CYAN));
                    }
                }
                let (upscaler, on) = match crate::dlss::upscaler() {
                    crate::dlss::DLSS => (if crate::dlss::neural::running() { "DLSS 5" } else { "DLSS" }.to_owned(), true),
                    crate::dlss::FSR => ("FSR".to_owned(), true),
                    crate::dlss::DITTO => ("DITTOSR".to_owned(), true),
                    _ => (super::own_upscaler().to_uppercase(), false),
                };
                g.push(metric(t("perf.upscaler"), upscaler, if on { theme::CYAN } else { theme::MUTED }));
                // By `generation`, which knows Streamline's frame generation too: asked of
                // darner's own alone (`crate::dlssfg::running`), the row said OFF while
                // Streamline generated (2026-12-13).
                let (each, name, _, _) = super::generation();
                if each > 1 {
                    g.push(StatRow::Metric {
                        label: t("perf.frame_gen").to_uppercase(),
                        value: format!("{name} {each}X  {:.0} FPS", fps * each as f32).to_uppercase(),
                        color: theme::MINT,
                        bold: true,
                        small: false,
                    });
                } else {
                    g.push(metric(t("perf.frame_gen"), t("perf.off").to_uppercase(), theme::MUTED));
                }
                let (reflex, on) = match crate::reflex::mode_now() {
                    2 => (t("perf.reflex.boost"), true),
                    1 => (t("perf.on"), true),
                    _ => (t("perf.off"), false),
                };
                g.push(metric(t("perf.reflex"), reflex.to_uppercase(), if on { theme::MINT } else { theme::MUTED }));
                if let Some((warp, on)) = super::frame_warp_row() {
                    g.push(metric(t("perf.frame_warp"), warp.to_uppercase(), if on { theme::MINT } else { theme::MUTED }));
                }
                let rays = crate::bvh::hooked() && !crate::rt_mode::off();
                g.push(StatRow::Metric {
                    label: t("perf.ray_tracing").to_uppercase(),
                    value: if rays { t("perf.ray_tracing.hardware") } else { t("perf.off") }.to_uppercase(),
                    color: if rays { theme::PINK } else { theme::MUTED },
                    bold: rays,
                    small: false,
                });
                groups.push(g);
            }
            let pc = self.pc;
            let mut g = Vec::new();
            if part("GPU", true) {
                if pc.read {
                    if crate::host::card_clock_watched() {
                        g.push(metric(t("perf.gpu_busy"), format!("{:.1} MS", (f64::from(frame_ms) - pc.idle_ms).max(0.0)), theme::TEXT));
                    }
                    g.push(metric(t("perf.gpu_wait"), format!("{:.1} MS", pc.gpu_wait_ms), theme::TEXT));
                    g.push(metric(t("perf.draws"), format!("{:.0}", pc.draws), theme::TEXT));
                    g.push(metric(t("perf.dropped"), format!("{:.0}", pc.dropped), if pc.dropped >= 1.0 { theme::CORAL } else { theme::MINT }));
                }
                // The base's own: the card's busy share and what was copied to it, from its
                // frame line.
                let [busy, copied] = [&BUSY, &COPIED].map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
                if !copied.is_nan() {
                    let busy = if busy.is_nan() { "-".to_owned() } else { format!("{busy:.0}%") };
                    g.push(small(t("perf.gpu"), format!("{busy}  {copied:.0} MB/FRAME")));
                }
            }
            // The card's temperature, off by default; in the GPU part, or a part of its own
            // when that is hidden (no row on a card without a source).
            if let Some((value, heat)) = gpu_temp(&part, true) {
                let colour = match heat {
                    temps::Heat::Waiting => theme::MUTED,
                    temps::Heat::Normal => theme::TEXT,
                    temps::Heat::Hot => theme::AMBER,
                };
                g.push(metric(t("perf.gpu_temp"), value, colour));
            }
            if !g.is_empty() {
                groups.push(g);
            }
            let groups_vram = crate::overlay::perf::panel_vram();
            if part("MEMORY", true) {
                let (working, _) = process_memory();
                let mut g = vec![
                    metric(t("perf.game_ram"), format!("{:.1} GB", gb(working)), theme::TEXT),
                    small(t("perf.commit"), format!("{:.1} GB", gb(crate::host::private_bytes()))),
                ];
                if let Some(v) = groups_vram {
                    let colour = if v[0][0] > 0 && v[0][1] as f64 > v[0][0] as f64 * 0.85 { theme::CORAL } else { theme::TEXT };
                    let target = crate::cardmem::figures().map_or(v[0][0], |f| f.target());
                    g.push(metric(t("perf.vram"), format!("{:.1}/{:.1}/{:.1} GB", gb(v[0][1]), gb(target), gb(v[0][0])), colour));
                    g.push(small(t("perf.shared"), format!("{:.1}/{:.1} GB", gb(v[1][1]), gb(v[1][0]))));
                }
                groups.push(g);
            }
            if part("CPU", true) {
                let mut g = Vec::new();
                if pc.read {
                    g.push(metric(t("perf.game_cpu"), format!("{:.0}%", pc.cpu_game), theme::TEXT));
                    g.push(metric(t("perf.system_cpu"), format!("{:.0}%", pc.cpu_pc), theme::TEXT));
                    let free = if pc.free < 3 << 30 { theme::AMBER } else { theme::TEXT };
                    g.push(metric(t("perf.free_ram"), format!("{:.1}/{:.0} GB", gb(pc.free), gb(pc.total)), free));
                    g.push(small(t("perf.commit_left"), format!("{:.1} GB", gb(pc.commit_left))));
                }
                // Shaders the processor is still making: while there are any, stutter and
                // missing objects are the compiling, not the settings.
                let [made, loaded, making, waiting] = crate::pipeline::host_counts();
                if waiting > 0 {
                    let queued = waiting.saturating_sub(making);
                    g.push(metric(t("perf.shaders"), darner_core::i18n::format("perf.compiling_detail", &[&making, &queued]).to_uppercase(), theme::AMBER));
                } else {
                    g.push(metric(t("perf.shaders"), t("perf.ready").to_uppercase(), theme::MUTED));
                }
                g.push(small(t("perf.pipelines"), format!("{}", made + loaded)));
                groups.push(g);
            }
            if part("SPECS", true)
                && let Some(host) = crate::host::host()
            {
                let lines = crate::host::specs::lines(host, 40);
                if !lines.is_empty() {
                    groups.push(lines.into_iter().map(StatRow::Line).collect());
                }
            }
            if part("COST", false) {
                groups.push(vec![small(t("perf.panel_cost"), darner_core::i18n::format("perf.cost_value", &[&format_args!("{:.0}", self.cost_us)]).to_uppercase())]);
            }
            let mut rows = Vec::new();
            for g in groups {
                if !rows.is_empty() {
                    rows.push(StatRow::Divider);
                }
                rows.extend(g);
            }
            let graphs_on = part("GRAPHS", true);
            let graphs = graphs_on.then(|| self.graphs.iter().map(|g| g.iter().copied().collect()).collect());
            let mut below = Vec::new();
            if graphs_on {
                // The frame's time: the frame thread's phases and the title's own work, the
                // bar up to 30 FPS and on past it on a red ground (Darner's SUBMIT bar), then
                // a line for every part, largest first, and the other threads' submit work.
                if let Some(p) = self.phases {
                    let us = |ms: f32| (ms.max(0.0) * 1000.0).round() as u64;
                    let ours: f32 = p.frame.iter().sum();
                    let outside = (frame_ms - ours).max(0.0);
                    let mut all: Vec<Piece> = PHASES
                        .iter()
                        .zip(SHORT)
                        .zip(p.frame)
                        .map(|((&(key, c), short), ms)| Piece { name: short.to_owned(), full: t(key).to_uppercase(), amount: us(ms), count: None, color: rgb(c) })
                        .collect();
                    all.push(Piece { name: "TTL".into(), full: t("perf.phase.outside").to_uppercase(), amount: us(outside), count: None, color: rgb(OUTSIDE) });
                    let mark = us(MARK_MS);
                    let whole = (mark * 3 / 2).max(us(frame_ms.max(ours)));
                    below.push(StatRow::Bar {
                        name: t("perf.bar.frame").to_uppercase(),
                        pieces: largest_first(all.clone(), TIME_LEAST, &t("perf.smaller_parts").to_uppercase()),
                        whole,
                        mark,
                        over: true,
                    });
                    below.push(StatRow::Metric {
                        label: t("perf.submit").to_uppercase(),
                        value: format!("{ours:.1} + {outside:.1} = {frame_ms:.1} MS"),
                        color: theme::TEXT,
                        bold: true,
                        small: true,
                    });
                    let mut parts: Vec<&Piece> = all.iter().filter(|p| p.amount >= 50).collect();
                    parts.sort_by(|a, b| b.amount.cmp(&a.amount));
                    below.extend(parts.into_iter().map(|p| detail(p, Unit::Micros)));
                    below.push(small(t("perf.phase.other_threads"), format!("{:.1} MS", p.others)));
                }
                // The card's memory by the layer's pools (the base's own), largest first, with
                // what no pool names after them and a mark at the budget.
                if let Some(v) = groups_vram {
                    let (budget, used) = (v[0][0], v[0][1]);
                    let a = crate::hostmem::now();
                    let mut all: Vec<Piece> = a
                        .largest(Place::Card)
                        .into_iter()
                        .map(|(pool, bytes)| {
                            let name: String = pool.name().chars().filter(|c| c.is_ascii_alphanumeric()).take(3).collect::<String>().to_uppercase();
                            Piece { name, full: pool.name().to_uppercase(), amount: bytes, count: None, color: rgb(colour(pool)) }
                        })
                        .collect();
                    if a.free[Place::Card as usize] > 0 {
                        all.push(Piece { name: "FRE".into(), full: t("perf.heaps_free").to_uppercase(), amount: a.free[Place::Card as usize], count: None, color: rgb(FREE) });
                    }
                    let named = a.total(Place::Card);
                    let mut pieces = largest_first(all.clone(), PIECE_LEAST, &t("perf.smaller_pools").to_uppercase());
                    if used > named {
                        all.push(Piece { name: "DRV".into(), full: t("perf.unnamed_vram").to_uppercase(), amount: used - named, count: None, color: rgb(UNNAMED) });
                        pieces.push(all.last().expect("pushed").clone());
                    }
                    let whole = pieces.iter().map(|p| p.amount).sum::<u64>().max(budget).max(used);
                    below.push(StatRow::Bar { name: t("perf.vram").to_uppercase(), pieces, whole, mark: budget, over: false });
                    let mut parts: Vec<&Piece> = all.iter().filter(|p| p.amount >= ROW_LEAST).collect();
                    parts.sort_by(|a, b| b.amount.cmp(&a.amount));
                    below.extend(parts.into_iter().map(|p| detail(p, Unit::Bytes)));
                }
            }
            (rows, graphs, below)
        }

        /// The title's frames a second lately (from the frames' times).
        fn presents_per_second(&self) -> f64 {
            let (n, sum) = self.times.iter().rev().take(60).fold((0u32, 0.0f32), |(n, s), &ms| (n + 1, s + ms));
            if n == 0 { 0.0 } else { f64::from(n) * 1000.0 / f64::from(sum) }
        }

        /// Darner's panel parts beyond the base's own rows, each under its
        /// switch (`DARNER_PANEL_GAME`, `_PICTURE`, `_GPU`, `_MEMORY`, `_CPU`,
        /// `_SPECS`, `_GRAPHS`, `_COST`; on but the cost, as in Darner).
        fn darner_rows(&self, rows: &mut Vec<Row>, frame_ms: f32, part: impl Fn(&str, bool) -> bool) {
            let t = darner_core::i18n::text;
            let rule = |rows: &mut Vec<Row>| rows.push(Row { band: Band::Rule, spans: Vec::new() });
            if part("GAME", true) {
                rule(rows);
                let console = match crate::console::current() {
                    crate::console::Console::SeriesS => t("perf.console.series_s"),
                    _ => t("perf.console.series_x"),
                };
                rows.push(line(t("perf.console"), console, Tone::Value));
                rows.push(line(t("perf.build"), crate::host::build_name().chars().take(18).collect::<String>(), Tone::Dim));
            }
            if part("PICTURE", true) {
                rule(rows);
                let ((w, h), ss) = super::title_output(OUTPUT.load(Ordering::Relaxed));
                if w > 0 {
                    let (sw, sh) = if crate::dlss::answers() { crate::dlss::render_size(w as i32, h as i32) } else { (w as i32, h as i32) };
                    rows.push(line(t("perf.scene"), format!("{sw}x{sh}"), Tone::Value));
                    let hdr = if crate::hdr::hdr_active() { " HDR" } else { "" };
                    rows.push(line(t("perf.output"), format!("{w}x{h}{hdr}"), Tone::Value));
                    if let Some(s) = ss {
                        rows.push(line(t("perf.window"), format!("{}x{}", s.window.0, s.window.1), Tone::Value));
                        rows.push(line(t("perf.supersampling"), super::factor_text(s.effective()), Tone::Value));
                    }
                }
                let upscaler = match crate::dlss::upscaler() {
                    crate::dlss::DLSS => if crate::dlss::neural::running() { "DLSS 5" } else { "DLSS" }.to_owned(),
                    crate::dlss::FSR => "FSR".to_owned(),
                    crate::dlss::DITTO => "DittoSR".to_owned(),
                    _ => super::own_upscaler().to_owned(),
                };
                rows.push(line(t("perf.upscaler"), upscaler, Tone::Value));
                // (as the painted panel's row: Streamline's frame generation too)
                let generation = match super::generation() {
                    (each, name, _, _) if each > 1 => format!("{name} {each}x"),
                    _ => t("perf.off").to_owned(),
                };
                rows.push(line(t("perf.frame_gen"), generation, Tone::Value));
                let reflex = match crate::reflex::mode_now() {
                    2 => t("perf.reflex.boost"),
                    1 => t("perf.on"),
                    _ => t("perf.off"),
                };
                rows.push(line(t("perf.reflex"), reflex, Tone::Value));
                if let Some((warp, _)) = super::frame_warp_row() {
                    rows.push(line(t("perf.frame_warp"), warp, Tone::Value));
                }
                let rays = if crate::bvh::hooked() && !crate::rt_mode::off() { t("perf.ray_tracing.hardware") } else { t("perf.off") };
                rows.push(line(t("perf.ray_tracing"), rays, Tone::Value));
            }
            let pc = self.pc;
            let temp = gpu_temp(&part, false);
            if (part("GPU", true) && pc.read) || temp.is_some() {
                rule(rows);
            }
            if part("GPU", true) && pc.read {
                if crate::host::card_clock_watched() {
                    rows.push(line(t("perf.gpu_busy"), format!("{:.1} ms", (f64::from(frame_ms) - pc.idle_ms).max(0.0)), Tone::Value));
                }
                rows.push(line(t("perf.gpu_wait"), format!("{:.1} ms", pc.gpu_wait_ms), Tone::Value));
                rows.push(line(t("perf.draws"), format!("{:.0}", pc.draws), Tone::Value));
                rows.push(line(t("perf.dropped"), format!("{:.0}", pc.dropped), if pc.dropped >= 1.0 { Tone::Fixed } else { Tone::Value }));
            }
            if let Some((value, heat)) = temp {
                let tone = match heat {
                    temps::Heat::Waiting => Tone::Dim,
                    temps::Heat::Normal => Tone::Value,
                    temps::Heat::Hot => Tone::Fixed,
                };
                rows.push(line(t("perf.gpu_temp"), value, tone));
            }
            if part("MEMORY", true) {
                rule(rows);
                let (working, _) = process_memory();
                rows.push(line(t("perf.game_ram"), format!("{:.1} GB", gb(working)), Tone::Value));
            }
            if part("CPU", true) && pc.read {
                rule(rows);
                rows.push(line(t("perf.game_cpu"), format!("{:.0}%", pc.cpu_game), Tone::Value));
                rows.push(line(t("perf.system_cpu"), format!("{:.0}%", pc.cpu_pc), Tone::Value));
                let free = if pc.free < 3 << 30 { Tone::Fixed } else { Tone::Value };
                rows.push(line(t("perf.free_ram"), format!("{:.1} / {:.0} GB", gb(pc.free), gb(pc.total)), free));
                rows.push(line(t("perf.commit_left"), format!("{:.1} GB", gb(pc.commit_left)), Tone::Dim));
            }
            if part("SPECS", true) && let Some(host) = crate::host::host() {
                rule(rows);
                for l in crate::host::specs::lines(host, usize::from(COLUMNS)) {
                    rows.push(Row { band: Band::Plain, spans: vec![span(0, l, Tone::Dim)] });
                }
            }
            if part("GRAPHS", true) {
                for (key, graph) in ["perf.graph.cpu", "perf.graph.ram", "perf.graph.vram"].into_iter().zip(&self.graphs) {
                    let last = graph.back().copied().unwrap_or(0.0);
                    rows.push(line(t(key), format!("{:.0}%", last * 100.0), Tone::Dim));
                    let bars = graph.iter().map(|&v| ((v * 255.0) as u8, if v > 0.9 { Tone::Fixed } else { Tone::Value })).collect();
                    rows.push(Row { band: Band::Bars(bars), spans: Vec::new() });
                }
            }
            if part("COST", false) {
                rows.push(line(t("perf.panel_cost"), darner_core::i18n::format("perf.cost_value", &[&format_args!("{:.0}", self.cost_us)]), Tone::Dim));
            }
        }

        fn panel(&self) -> Panel {
            // The title's frames: the last second's rate, large, and its
            // frame time; after the rate, in brackets, what the swap chain
            // was given while frame generation runs.
            let (mut n, mut sum) = (0u32, 0.0f32);
            for &ms in self.times.iter().rev() {
                if sum >= RATE_OVER_MS {
                    break;
                }
                (n, sum) = (n + 1, sum + ms);
            }
            let (each, _, _, streamline) = super::generation();
            let shown = if streamline {
                // (Streamline presents the generated frames itself: the title's rate times them.)
                (each > 1 && n > 0).then(|| f64::from(n) * 1000.0 / f64::from(sum) * f64::from(each))
            } else {
                match (self.presents.front(), self.presents.back()) {
                    (Some(&(t0, c0)), Some(&(t1, c1))) if each > 0 && t1 > t0 => {
                        Some((c1 - c0) as f64 / t1.duration_since(t0).as_secs_f64())
                    }
                    _ => None,
                }
            };
            let longest = self.times.iter().copied().fold(0.0f32, f32::max);
            let mut head = Vec::new();
            if n > 0 {
                let rate = format!("{:.0}", n as f32 * 1000.0 / sum);
                let mut after = rate.chars().count() as u16 * 2 + 1;
                head.push(span(0, rate, Tone::Heading));
                if let Some(shown) = shown {
                    let shown = format!("({shown:.0})");
                    let width = shown.chars().count() as u16;
                    head.push(span(after, shown, Tone::Rgb(GENERATED)));
                    after += width + 1;
                }
                head.push(span(after, "fps", Tone::Dim));
                head.push(right(format!("{:.1} ms", sum / n as f32), Tone::Value));
            } else {
                head.push(span(0, "-", Tone::Dim));
                head.push(span(3, "fps", Tone::Dim));
            }
            let mut rows = vec![Row { band: Band::Head, spans: head }];
            // The frames' times, a bar each, the top of the graph the
            // longest (at least 33.3 ms, a frame at 30 fps); one more than
            // half again as long as the median is a hitch.
            let mut sorted: Vec<f32> = self.times.iter().copied().collect();
            sorted.sort_by(f32::total_cmp);
            let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
            let top = longest.max(1000.0 / 30.0);
            let bars = self
                .times
                .iter()
                .map(|&ms| {
                    let tone = if ms > 1.5 * median { Tone::Fixed } else { Tone::Value };
                    ((ms / top * 255.0).clamp(0.0, 255.0) as u8, tone)
                })
                .collect();
            rows.push(Row {
                band: Band::Bars(bars),
                spans: Vec::new(),
            });
            // The last minute's frames: the slowest hundredth and the
            // slowest thousandth of them, each as the mean of those
            // frames' times (at least one frame), and the longest.
            if let Some([one, tenth, longest]) = super::frame_lows(self.minute.iter().copied()) {
                rows.push(line(darner_core::i18n::text("perf.1pct_low"), rate_and_time(one), Tone::Value));
                rows.push(line(darner_core::i18n::text("perf.01pct_low"), rate_and_time(tenth), Tone::Value));
                rows.push(line(darner_core::i18n::text("perf.longest"), rate_and_time(longest), Tone::Dim));
            } else {
                for key in ["perf.1pct_low", "perf.01pct_low", "perf.longest"] {
                    rows.push(line(darner_core::i18n::text(key), "-", Tone::Dim));
                }
            }
            // The card's last second, from the frame line.
            let [busy, copied] =
                [&BUSY, &COPIED].map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
            if !copied.is_nan() {
                let busy = if busy.is_nan() {
                    "-".to_owned()
                } else {
                    format!("{busy:.0}%")
                };
                rows.push(line(
                    "GPU",
                    format!("{busy}  {copied:.0} MB/frame"),
                    Tone::Value,
                ));
            }
            // The frame's phases (Darner's per-phase bar, F3).
            let frame_ms = if n > 0 { sum / n as f32 } else { 0.0 };
            self.phase_rows(&mut rows, frame_ms);
            // Memory: the process's committed private memory, labelled
            // Commit, not RAM: it counts pages committed whether in the PC's
            // physical memory or not, so it reads above the resident figure
            // (`crate::host::private_bytes`: one counter, no walk of the
            // working set on the present thread); the card's own memory in
            // use, the target the layer aims to stay under
            // (`crate::cardmem`) and the budget, then that memory by the
            // layer's pools ([`memory`]); and the PC's memory shared with
            // the card once it is used.
            rows.push(line("Commit", format!("{:.1} GB", gb(crate::host::private_bytes())), Tone::Value));
            if let Some(g) = crate::overlay::perf::panel_vram() {
                let over = |group: [u64; 4]| if group[1] > group[0] { Tone::Fixed } else { Tone::Value };
                let target = crate::cardmem::figures().map_or(g[0][0], |f| f.target());
                rows.push(line("VRAM", format!("{:.1} / {:.1} / {:.1} GB", gb(g[0][1]), gb(target), gb(g[0][0])), over(g[0])));
                memory(&mut rows, g[0][0], g[0][1]);
                if g[1][1] >= 1 << 29 {
                    rows.push(line(
                        darner_core::i18n::text("perf.shared"),
                        format!("{:.1} / {:.1} GB", gb(g[1][1]), gb(g[1][0])),
                        over(g[1]),
                    ));
                }
            }
            // Host pipelines made and loaded so far; and, while any is being
            // made, those being made now and those queued behind them (the
            // queue's count holds both).
            let [made, loaded, making, waiting] = crate::pipeline::host_counts();
            rows.push(line(darner_core::i18n::text("perf.pipelines"), format!("{}", made + loaded), Tone::Value));
            if waiting > 0 {
                let queued = waiting.saturating_sub(making);
                rows.push(line(
                    darner_core::i18n::text("perf.compiling"),
                    darner_core::i18n::format("perf.compiling_detail", &[&making, &queued]),
                    Tone::Fixed,
                ));
            }
            // Darner's panel parts.
            let part = |name: &str, default: bool| match std::env::var(format!("DARNER_PANEL_{name}")).as_deref() {
                Ok("0") => false,
                Ok("1") => true,
                _ => default,
            };
            self.darner_rows(&mut rows, frame_ms, part);
            Panel { columns: COLUMNS, rows }
        }
    }

    /// The GPU temperature row's value under its switch (`DARNER_PANEL_GPU_TEMP`, off by
    /// default; none too with `DARNER_PANEL_READINGS=0`), with the degree sign when `degree`
    /// (the painted panel's font has it, the text panel's has not); none for no row.
    fn gpu_temp(part: &impl Fn(&str, bool) -> bool, degree: bool) -> Option<(String, temps::Heat)> {
        if !part("GPU_TEMP", false) || super::panel_readings_off() {
            return None;
        }
        temps::row(temps::gpu(), degree)
    }

    /// What the panel says of the PC, from the last reading.
    #[derive(Clone, Copy, Default)]
    struct Pc {
        cpu_game: f64,
        cpu_pc: f64,
        free: u64,
        total: u64,
        commit_left: u64,
        /// Per frame: the card with nothing of ours queued, and the
        /// submitting thread waiting for it (ms); draws, and draws dropped.
        idle_ms: f64,
        gpu_wait_ms: f64,
        draws: f64,
        dropped: f64,
        read: bool,
    }

    /// The process's memory in bytes: in physical memory, and committed.
    fn process_memory() -> (u64, u64) {
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
        // SAFETY: our own process and a sized structure.
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
        (c.WorkingSetSize as u64, c.PagefileUsage as u64)
    }

    /// CPU time in 100 ns units: this process's (kernel and user), and the
    /// whole PC's idle and busy-or-idle.
    fn cpu_times() -> (u64, u64, u64) {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};
        let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        let z = || FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (z(), z(), z(), z());
        // SAFETY: our own process; room for the answers.
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) };
        let (mut idle, mut sys_kernel, mut sys_user) = (z(), z(), z());
        // SAFETY: room for the answers.
        unsafe { GetSystemTimes(&mut idle, &mut sys_kernel, &mut sys_user) };
        (t(kernel) + t(user), t(idle), t(sys_kernel) + t(sys_user))
    }

    /// The game's and the PC's CPU use in percent between two [`cpu_times`]
    /// `seconds` apart on `cores` logical processors.
    fn cpu_percent(before: (u64, u64, u64), now: (u64, u64, u64), seconds: f64, cores: f64) -> (f64, f64) {
        let ours = now.0.saturating_sub(before.0) as f64 / 1e7;
        let game = 100.0 * ours / (seconds * cores).max(1e-9);
        let (idle, all) = (now.1.saturating_sub(before.1) as f64, now.2.saturating_sub(before.2) as f64);
        let pc = if all > 0.0 { 100.0 * (all - idle) / all } else { 0.0 };
        (game.clamp(0.0, 100.0), pc.clamp(0.0, 100.0))
    }

    #[test]
    fn cpu_use_is_shared_over_the_cores() {
        // One core's worth of a second on eight cores: 12.5%; the PC half idle.
        let (game, pc) = cpu_percent((0, 0, 0), (10_000_000, 5, 10), 1.0, 8.0);
        assert!((game - 12.5).abs() < 1e-9);
        assert!((pc - 50.0).abs() < 1e-9);
    }
}

/// The upscaler row with no upscaler of the layer's: "Off" when the title
/// draws its scene at the output's size (nothing upscales), else "Title's
/// own" (its temporal pass scales a smaller scene up).
fn own_upscaler() -> &'static str {
    if darner_core::TITLE_SCENE_NATIVE.load(Ordering::Relaxed) {
        darner_core::i18n::lookup("perf.off").unwrap_or("Off")
    } else {
        darner_core::i18n::lookup("perf.upscaler.own").unwrap_or("Title's own")
    }
}

/// The Frame Warp row (`crate::dlss::framewarp`): its value and whether it runs; none on a
/// card that does not offer it while it is not asked for.
fn frame_warp_row() -> Option<(&'static str, bool)> {
    crate::dlss::framewarp::panel()
}
