//! `DARNER_LONG_FRAMES=1` (off by default): a log line for every frame of 50 ms or more, with what
//! its own time went to, so the lines around a hitch say what it was. The once-a-second frame-rate
//! lines average a hitch away.
//!
//! Port of the long-frame log of Darner's main (our PR #7; the idea is lobomfz/VIctory-xmem PR #258,
//! author Jojonobody2). A child of `host` because the counters are private to `host.rs`.
//!
//! The counters are zeroed by the once-a-second line, which calls [`taken`] so the next frame's
//! difference starts from 0. Off: one relaxed load a frame. On: six relaxed loads and an
//! uncontended lock a frame, no allocation; a line only for a long frame, at most 5,000 a run.
//!
//! **The hitch line** (always on, at INFO, so a player's log has it): one line for a frame that took
//! over [`HITCH_MS`] and over [`HITCH_TIMES`] times the median of the last [`USUAL_OF`] frames, with
//! the time our own calls took in it:
//!
//! `hitch 312 ms (usual 33): most time in present | present 287 (0 in the air) | card wait 3 | pipelines 0
//! (0) | heap 0 | submit 9 | other 13; card 10.4 of 10.7 GB`
//!
//! All in ms. A part marked + is said only when it is a millisecond or more.
//! - `present`: the swap chain's `Present`, on the title's thread or frame generation's; in brackets
//!   the earlier presents the card had not finished at the call (left out with our own frame
//!   generation, which does not count them). Long with none in the air: the card had nothing of
//!   those left to do, and the system or the driver held the call.
//! - `streamline` +: its hooks before and after that call. `frame gen lock` +: the title's present
//!   waited for the thread that shows the pictures.
//! - `card wait`: threads stood for the card to finish. The line ends with the longest of these since
//!   the frame before that were for submissions in the air, and what it was for ([`settled_for`]).
//! - `pipelines`: title threads waited for pipelines; in brackets the pipelines loaded or compiled
//!   meanwhile on any thread, and `compile memory` +: compiles held back for the PC's memory
//!   (`crate::compilemem`, workers' among them).
//! - `heap`: heaps of placed buffers made where they were needed, and `waited` +: takes that waited
//!   for another's making (`crate::heaps`).
//! - `pieces` +: uploads waited for a submission to take those before (`crate::pieces`).
//! - `submit`: submissions from their call to the end of their preparing, the wait for the submission
//!   lock among them; `copies` +: title memory copied in it.
//! - `copy back` +: what shaders wrote put back into title memory, also on the thread that lands.
//! - `other`: the gap less all of these, at least 0.
//! - `card`: the card's memory in use and its budget at the last look (`crate::cardmem`).
//!
//! **The parts may add up to more than the gap**, and one alone may be longer than it: threads wait
//! at once, each part is summed over them, some lie in others (a wait for the card before a
//! submission's preparing is in `card wait` and `submit`), and a wait counts in the frame it ends in.
//! So `other` may be too small, never too large by that.
//!
//! **The part with the most time** is named only if it comes to at least half the gap; else the line
//! says `not in our calls` (then look at `other`, and at the parts where several share the gap). It
//! is a sum over threads like the others: four threads that wait 40 ms at once make 160, so it says
//! where to look first and proves no cause. Waits come before what may hold them ([`most_in`]).
//!
//! Not while the title is held at its menu for its pipelines, nor before [`USUAL_LEAST`] frames give
//! a median. The first [`IN_FULL`] hitches of a run each get a line, later ones at most one per
//! [`AFTER_THAT`], with the number left out before it. A frame costs some 20 relaxed loads and an
//! uncontended lock; the median is taken only for a frame over [`HITCH_MS`].

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::{COPY_BACK, COPY_BACK_TAKEN, PREPARING, PREPARING_TAKEN, SUBMISSION_TAKEN, SUBMISSION_US};

/// A frame at least this long gets a line.
const LONG_MS: f32 = 50.0;
/// At most this many lines in a run.
const MAX_LINES: u64 = 5000;
/// Counters read: submission preparing and GPU wait (microseconds), title copies (microseconds,
/// bytes), copy-back (microseconds, bytes).
const N: usize = 6;

/// Last frame's reading; `None` until the first frame, and after a line zeroed the counters.
static LAST: Mutex<Option<[u64; N]>> = Mutex::new(None);
static TOLD: AtomicU64 = AtomicU64::new(0);

/// What `DARNER_LONG_FRAMES` asks: on when it is `1` (spaces around it ignored).
fn asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on(std::env::var("DARNER_LONG_FRAMES").ok().as_deref()))
}

fn on(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// A frame of `ms` gets a line when it is long and `told` lines were written before it.
fn due(ms: f32, told: u64) -> bool {
    ms >= LONG_MS && told < MAX_LINES
}

/// What a counter grew by. Submitting threads take time back from `PREPARING[0]`, so a counter can
/// go down between two frames: that reads as 0.
fn spent(now: u64, before: u64) -> u64 {
    now.saturating_sub(before)
}

fn round(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn read() -> [u64; N] {
    [
        SUBMISSION_US[0].load(Ordering::Relaxed),
        SUBMISSION_US[1].load(Ordering::Relaxed),
        PREPARING[0].load(Ordering::Relaxed),
        PREPARING[1].load(Ordering::Relaxed),
        COPY_BACK[0].load(Ordering::Relaxed),
        COPY_BACK[1].load(Ordering::Relaxed),
    ]
}

/// The once-a-second line zeroed the counters: the next frame counts from 0.
pub(super) fn taken() {
    if asked() {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some([0; N]);
    }
}

/// A frame was presented, `interval_ms` after the one before.
pub(super) fn frame(interval_ms: f32) {
    hitch(interval_ms);
    if !asked() {
        return;
    }
    let now = read();
    let before = LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(now);
    let Some(before) = before else { return };
    if !due(interval_ms, TOLD.load(Ordering::Relaxed)) {
        return;
    }
    TOLD.fetch_add(1, Ordering::Relaxed);
    let d: [u64; N] = std::array::from_fn(|i| spent(now[i], before[i]));
    tracing::info!(
        ms = round(f64::from(interval_ms)),
        preparing_ms = round(d[0] as f64 / 1e3),
        gpu_wait_ms = round(d[1] as f64 / 1e3),
        copy_ms = round(d[2] as f64 / 1e3),
        copy_mb = round(d[3] as f64 / 1e6),
        copy_back_ms = round(d[4] as f64 / 1e3),
        copy_back_mb = round(d[5] as f64 / 1e6),
        "long frame"
    );
}

// -------------------------------------------------------------- the hitch line

/// A hitch is a frame over this long, and over this many times the usual one.
/// (100 ms and three times until 2026-12-23: that left out half the long frames of players at 30 fps.)
const HITCH_MS: f32 = 80.0;
const HITCH_TIMES: f32 = 2.0;
/// The frames the usual one is the median of, and the fewest that give one.
const USUAL_OF: usize = 64;
const USUAL_LEAST: usize = 16;
/// Hitches said one by one; later ones at most one per [`AFTER_THAT`].
const IN_FULL: u64 = 100;
const AFTER_THAT: Duration = Duration::from_secs(10);

/// Streamline's hooks around the present, microseconds since the start.
pub(super) static HOOKS_US: AtomicU64 = AtomicU64::new(0);
/// Earlier presents the card had not finished at the last one, or [`AIR_UNKNOWN`].
pub(super) static PRESENT_AIR: AtomicU64 = AtomicU64::new(AIR_UNKNOWN);
pub(super) const AIR_UNKNOWN: u64 = u64::MAX;

/// The longest wait for submissions in the air since the last frame: its microseconds above the low
/// four bits, its reason (a `WHY_` place of `host.rs`) in them; 0: none.
static SETTLED: AtomicU64 = AtomicU64::new(0);

/// A thread stood `us` microseconds for submissions in the air, for reason `why`.
pub(super) fn settled(why: usize, us: u64) {
    SETTLED.fetch_max(us << 4 | (why as u64 & 15), Ordering::Relaxed);
}

/// What the longest wait, as [`SETTLED`] holds it, says at the line's end; `None` under a millisecond.
fn settled_for(held: u64) -> Option<String> {
    let ms = ((held >> 4) + 500) / 1000;
    let why = match (held & 15) as usize {
        super::WHY_SYNC => "a stop the title asked for or a submission sent alone",
        super::WHY_VALUE => "a value the title waits on",
        super::WHY_STALE => "a plan gone stale",
        super::WHY_READ => "title memory the card still writes",
        super::WHY_RUN => "a step of ours that may write title memory",
        super::WHY_MOST => "too many lists in the air",
        super::WHY_FENCE => "a fence the title blocks on",
        _ => "another reason",
    };
    (ms > 0).then(|| format!("; longest card wait {ms} for {why}"))
}

/// The run's totals the line is made of, by place: microseconds, [`MADE`] a count.
const PRESENT: usize = 0;
const HOOKS: usize = 1;
const FG_LOCK: usize = 2;
const CARD_WAIT: usize = 3;
const PIPELINES: usize = 4;
const MADE: usize = 5;
const COMPILE_MEMORY: usize = 6;
const HEAP_MADE: usize = 7;
const HEAP_WAITED: usize = 8;
const PIECES: usize = 9;
const BEFORE_PREP: usize = 10;
const PREP: usize = 11;
const COPIES: usize = 12;
const BACK: usize = 13;
const PARTS: usize = 14;

/// The totals now. The three the frame lines zero are read through [`super::total`].
fn totals() -> [u64; PARTS] {
    let [blocked, made] = crate::pipeline::wait_totals();
    let mut t = [0; PARTS];
    t[PRESENT] = super::PRESENT_US.load(Ordering::Relaxed);
    t[HOOKS] = HOOKS_US.load(Ordering::Relaxed);
    t[FG_LOCK] = crate::dlssfg::LOCK_WAIT_US.load(Ordering::Relaxed);
    t[CARD_WAIT] = super::total(&SUBMISSION_US[1], &SUBMISSION_TAKEN[1]);
    t[PIPELINES] = blocked;
    t[MADE] = made;
    t[COMPILE_MEMORY] = crate::compilemem::WAITED_US.load(Ordering::Relaxed);
    t[HEAP_MADE] = crate::heaps::DEMAND_US.load(Ordering::Relaxed);
    t[HEAP_WAITED] = crate::heaps::WAITED_US.load(Ordering::Relaxed);
    t[PIECES] = crate::pieces::ROOM_WAIT_US.load(Ordering::Relaxed);
    t[BEFORE_PREP] = super::SUBMIT_BEFORE_PREP_US.load(Ordering::Relaxed);
    t[PREP] = super::total(&SUBMISSION_US[0], &SUBMISSION_TAKEN[0]);
    t[COPIES] = super::total(&PREPARING[0], &PREPARING_TAKEN[0]);
    t[BACK] = super::total(&COPY_BACK[0], &COPY_BACK_TAKEN[0]);
    t
}

/// What a run total grew by. `PREPARING[0]` is also taken back from, so it can go down between two
/// frames, below zero even (it wraps): that reads as 0.
fn grew(now: u64, before: u64) -> u64 {
    u64::try_from(now.wrapping_sub(before) as i64).unwrap_or(0)
}

/// The last [`USUAL_OF`] frames' times.
struct Usual {
    ms: [f32; USUAL_OF],
    next: usize,
    held: usize,
}

impl Usual {
    const fn new() -> Self {
        Self { ms: [0.0; USUAL_OF], next: 0, held: 0 }
    }

    fn push(&mut self, ms: f32) {
        self.ms[self.next] = ms;
        self.next = (self.next + 1) % USUAL_OF;
        self.held = (self.held + 1).min(USUAL_OF);
    }

    /// `None` before [`USUAL_LEAST`] frames.
    fn median(&self) -> Option<f32> {
        if self.held < USUAL_LEAST {
            return None;
        }
        let mut ms = self.ms;
        let held = &mut ms[..self.held];
        held.sort_unstable_by(f32::total_cmp);
        Some(held[self.held / 2])
    }
}

/// Whether a frame of `ms` is a hitch where the usual one takes `usual`.
fn is_hitch(ms: f32, usual: f32) -> bool {
    ms > HITCH_MS && ms > HITCH_TIMES * usual
}

/// Which hitches get a line.
struct Limit {
    told: u64,
    last: Option<Instant>,
    skipped: u64,
}

impl Limit {
    const fn new() -> Self {
        Self { told: 0, last: None, skipped: 0 }
    }

    /// A hitch at `now`: `Some` if it gets a line, with the number that got none since the last.
    fn ask(&mut self, now: Instant) -> Option<u64> {
        let soon = self.last.is_some_and(|last| now.saturating_duration_since(last) < AFTER_THAT);
        if self.told >= IN_FULL && soon {
            self.skipped += 1;
            return None;
        }
        self.told += 1;
        self.last = Some(now);
        Some(std::mem::take(&mut self.skipped))
    }
}

struct Hitches {
    /// The totals at the last frame; `None` before the first and while the title is held.
    last: Option<[u64; PARTS]>,
    usual: Usual,
    limit: Limit,
}

static HITCHES: Mutex<Hitches> = Mutex::new(Hitches { last: None, usual: Usual::new(), limit: Limit::new() });

/// The part whose time, summed over threads, comes to at least half of a gap of `gap` microseconds,
/// by name; `None`: none does.
///
/// Looked for in three steps, the longest of each: waits and calls that hold no other part; then what
/// may hold one of those (the frame generation lock is held over a `Present`, copies make heaps); then
/// the submission, which may hold all of them. So a submission that stood for the card is the card's.
fn most_in(gap: u64, spent: &[u64; PARTS]) -> Option<&'static str> {
    let covers = |us: u64| us > 0 && us.saturating_mul(2) >= gap;
    // Workers wait for memory too, with no one waiting for them: only a reason why pipelines took long.
    let pipelines = if covers(spent[COMPILE_MEMORY]) { "pipelines, held back for the PC's memory" } else { "pipelines" };
    let steps: [&[(u64, &'static str)]; 3] = [
        &[
            (spent[PRESENT], "present"),
            (spent[HOOKS], "streamline"),
            (spent[CARD_WAIT], "card wait"),
            (spent[PIPELINES], pipelines),
            (spent[HEAP_MADE].max(spent[HEAP_WAITED]), "heap"),
            (spent[PIECES], "pieces"),
        ],
        &[(spent[FG_LOCK], "frame gen lock"), (spent[COPIES], "copies"), (spent[BACK], "copy back")],
        &[(spent[BEFORE_PREP] + spent[PREP], "submit")],
    ];
    steps
        .iter()
        .filter_map(|step| step.iter().copied().max_by_key(|&(us, _)| us))
        .find(|&(us, _)| covers(us))
        .map(|(_, name)| name)
}

/// The line (module comment). `card`: the use and the budget in bytes, a budget of 0 not known.
fn text(gap_ms: f32, usual_ms: f32, spent: &[u64; PARTS], air: Option<u64>, card: (u64, u64), skipped: u64) -> String {
    use std::fmt::Write;
    let gap = (f64::from(gap_ms) * 1e3) as u64;
    let ms = |us: u64| (us + 500) / 1000;
    let mut s = format!("hitch {gap_ms:.0} ms (usual {usual_ms:.0}): ");
    // (Writing to a `String` does not fail.)
    let _ = match most_in(gap, spent) {
        Some(name) => write!(s, "most time in {name}"),
        None => write!(s, "not in our calls"),
    };
    // A part said only when it is there.
    let some = |s: &mut String, before: &str, us: u64, after: &str| {
        if ms(us) > 0 {
            let _ = write!(s, "{before} {}{after}", ms(us));
        }
    };
    let _ = write!(s, " | present {}", ms(spent[PRESENT]));
    if let Some(air) = air {
        let _ = write!(s, " ({air} in the air)");
    }
    some(&mut s, " | streamline", spent[HOOKS], "");
    some(&mut s, " | frame gen lock", spent[FG_LOCK], "");
    let _ = write!(s, " | card wait {}", ms(spent[CARD_WAIT]));
    let _ = write!(s, " | pipelines {} ({}", ms(spent[PIPELINES]), spent[MADE]);
    some(&mut s, ", compile memory", spent[COMPILE_MEMORY], "");
    let _ = write!(s, ") | heap {}", ms(spent[HEAP_MADE]));
    some(&mut s, " (waited", spent[HEAP_WAITED], ")");
    some(&mut s, " | pieces", spent[PIECES], "");
    let _ = write!(s, " | submit {}", ms(spent[BEFORE_PREP] + spent[PREP]));
    some(&mut s, " (copies", spent[COPIES], ")");
    some(&mut s, " | copy back", spent[BACK], "");
    // (Not those said in brackets that lie in another part: copies, the wait for memory.)
    let ours: u64 =
        [PRESENT, HOOKS, FG_LOCK, CARD_WAIT, PIPELINES, HEAP_MADE, HEAP_WAITED, PIECES, BEFORE_PREP, PREP, BACK]
            .iter()
            .map(|&i| spent[i])
            .sum();
    let _ = write!(s, " | other {}", ms(gap.saturating_sub(ours)));
    let (used, budget) = card;
    if budget > 0 {
        let gb = |bytes: u64| bytes as f64 / f64::from(1u32 << 30);
        let _ = write!(s, "; card {:.1} of {:.1} GB", gb(used), gb(budget));
    }
    if skipped > 0 {
        let _ = write!(s, "; {skipped} more since the last line");
    }
    s
}

/// A frame was presented, `ms` after the one before: a line if it was a hitch.
fn hitch(ms: f32) {
    let now = totals();
    let settled = SETTLED.swap(0, Ordering::Relaxed);
    let mut h = HITCHES.lock().unwrap_or_else(|e| e.into_inner());
    if crate::pipeline::holding_input() {
        (h.last, h.usual) = (None, Usual::new());
        return;
    }
    let before = h.last.replace(now);
    // Of the frames before this one.
    let usual = if ms > HITCH_MS { h.usual.median() } else { None };
    h.usual.push(ms);
    let (Some(before), Some(usual)) = (before, usual) else { return };
    if !is_hitch(ms, usual) {
        return;
    }
    let Some(skipped) = h.limit.ask(Instant::now()) else { return };
    drop(h);
    let spent: [u64; PARTS] = std::array::from_fn(|i| grew(now[i], before[i]));
    let air = Some(PRESENT_AIR.load(Ordering::Relaxed)).filter(|&air| air != AIR_UNKNOWN);
    let line = text(ms, usual, &spent, air, crate::cardmem::pressure_figures(), skipped);
    tracing::info!("{line}{}", settled_for(settled).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parts of a hitch, given in ms.
    fn took(parts: &[(usize, u64)]) -> [u64; PARTS] {
        let mut s = [0; PARTS];
        for &(at, ms) in parts {
            s[at] = ms * 1000;
        }
        s
    }

    #[test]
    fn the_longest_card_wait_says_its_reason() {
        let held = |why: usize, us: u64| us << 4 | why as u64;
        assert!(held(super::super::WHY_SYNC, 9_000) > held(super::super::WHY_FENCE, 8_999), "the time decides");
        assert_eq!(
            settled_for(held(super::super::WHY_READ, 119_800)).as_deref(),
            Some("; longest card wait 120 for title memory the card still writes")
        );
        assert_eq!(settled_for(held(super::super::WHY_FENCE, 400)), None);
        assert_eq!(settled_for(0), None);
    }

    #[test]
    fn a_hitch_is_over_eighty_ms_and_twice_the_usual() {
        assert!(!is_hitch(80.0, 16.0));
        assert!(is_hitch(80.5, 16.0));
        assert!(!is_hitch(100.0, 50.0), "a slow stretch is not a row of hitches");
        assert!(is_hitch(101.0, 50.0));
    }

    #[test]
    fn the_usual_frame_is_the_median_of_the_last_ones() {
        let mut u = Usual::new();
        for _ in 0..USUAL_LEAST - 1 {
            u.push(33.0);
        }
        assert_eq!(u.median(), None);
        u.push(900.0);
        assert_eq!(u.median(), Some(33.0), "one hitch does not move it");
        for _ in 0..USUAL_OF {
            u.push(50.0);
        }
        assert_eq!(u.median(), Some(50.0), "old frames are forgotten");
    }

    #[test]
    fn the_first_hundred_get_a_line_then_one_per_ten_seconds() {
        let start = Instant::now();
        let mut l = Limit::new();
        for _ in 0..IN_FULL {
            assert_eq!(l.ask(start), Some(0));
        }
        assert_eq!(l.ask(start + Duration::from_secs(1)), None);
        assert_eq!(l.ask(start + Duration::from_secs(9)), None);
        assert_eq!(l.ask(start + Duration::from_secs(10)), Some(2));
        assert_eq!(l.ask(start + Duration::from_secs(11)), None);
        assert_eq!(l.ask(start + Duration::from_secs(20)), Some(1));
        assert_eq!(l.ask(start + Duration::from_secs(40)), Some(0));
    }

    #[test]
    fn the_part_named_covers_at_least_half_the_gap() {
        assert_eq!(most_in(300_000, &took(&[(PRESENT, 150)])), Some("present"));
        assert_eq!(most_in(300_000, &took(&[(PRESENT, 149)])), None);
        assert_eq!(most_in(300_000, &took(&[(PRESENT, 140), (CARD_WAIT, 140)])), None);
        assert_eq!(most_in(300_000, &took(&[])), None);
        // A count is no time.
        assert_eq!(most_in(300_000, &took(&[(MADE, 300)])), None);
        // Of two, the longer.
        assert_eq!(most_in(300_000, &took(&[(PRESENT, 160), (HEAP_WAITED, 200)])), Some("heap"));
    }

    #[test]
    fn a_wait_is_named_before_what_holds_it() {
        assert_eq!(most_in(300_000, &took(&[(BEFORE_PREP, 280), (CARD_WAIT, 200)])), Some("card wait"));
        assert_eq!(most_in(300_000, &took(&[(FG_LOCK, 290), (PRESENT, 280)])), Some("present"));
        assert_eq!(most_in(300_000, &took(&[(FG_LOCK, 290)])), Some("frame gen lock"));
        assert_eq!(most_in(300_000, &took(&[(PREP, 250), (COPIES, 200)])), Some("copies"));
        assert_eq!(most_in(300_000, &took(&[(BEFORE_PREP, 80), (PREP, 80)])), Some("submit"));
    }

    #[test]
    fn a_wait_for_memory_is_named_only_where_pipelines_were_waited_for() {
        assert_eq!(most_in(300_000, &took(&[(COMPILE_MEMORY, 300)])), None);
        let both = took(&[(COMPILE_MEMORY, 280), (PIPELINES, 290)]);
        assert_eq!(most_in(300_000, &both), Some("pipelines, held back for the PC's memory"));
        assert_eq!(most_in(300_000, &took(&[(PIPELINES, 290)])), Some("pipelines"));
    }

    #[test]
    fn the_line_says_the_parts() {
        let gb = |tenths: u64| (tenths << 30) / 10;
        let s = took(&[(PRESENT, 287), (CARD_WAIT, 3), (BEFORE_PREP, 4), (PREP, 5)]);
        assert_eq!(
            text(312.0, 33.0, &s, Some(0), (gb(104), gb(107)), 0),
            "hitch 312 ms (usual 33): most time in present | present 287 (0 in the air) | card wait 3 | pipelines 0 (0) | \
             heap 0 | submit 9 | other 13; card 10.4 of 10.7 GB"
        );
    }

    #[test]
    fn the_line_says_the_rarer_parts_only_when_there() {
        let mut s = took(&[
            (HOOKS, 1),
            (FG_LOCK, 2),
            (PIPELINES, 900),
            (COMPILE_MEMORY, 700),
            (HEAP_MADE, 3),
            (HEAP_WAITED, 4),
            (PIECES, 5),
            (PREP, 20),
            (COPIES, 6),
            (BACK, 7),
        ]);
        s[MADE] = 12;
        // More than the gap together: threads wait at once.
        assert_eq!(
            text(920.0, 20.0, &s, None, (0, 0), 7),
            "hitch 920 ms (usual 20): most time in pipelines, held back for the PC's memory | present 0 | streamline 1 | \
             frame gen lock 2 | card wait 0 | pipelines 900 (12, compile memory 700) | heap 3 (waited 4) | pieces 5 | \
             submit 20 (copies 6) | copy back 7 | other 0; 7 more since the last line"
        );
        let quiet = text(500.0, 20.0, &took(&[]), Some(2), (0, 0), 0);
        assert!(quiet.starts_with("hitch 500 ms (usual 20): not in our calls | present 0 (2 in the air) | "));
        assert!(quiet.ends_with("| other 500"));
    }

    #[test]
    fn a_total_that_went_back_or_wrapped_reads_right() {
        assert_eq!(grew(130, 100), 30);
        assert_eq!(grew(100, 130), 0);
        assert_eq!(grew(5, 0u64.wrapping_sub(3)), 8);
        assert_eq!(grew(0u64.wrapping_sub(3), 5), 0);
    }

    #[test]
    fn a_frame_is_long_from_fifty_ms() {
        assert!(!due(49.9, 0));
        assert!(due(50.0, 0));
        assert!(due(400.0, 0));
    }

    #[test]
    fn the_cap_stops_the_lines() {
        assert!(due(60.0, MAX_LINES - 1));
        assert!(!due(60.0, MAX_LINES));
    }

    #[test]
    fn a_counter_that_went_back_reads_zero() {
        assert_eq!(spent(130, 100), 30);
        assert_eq!(spent(100, 130), 0);
    }

    #[test]
    fn only_one_switches_it_on() {
        assert!(on(Some("1")));
        assert!(on(Some(" 1 ")));
        assert!(!on(Some("0")));
        assert!(!on(Some("")));
        assert!(!on(None));
    }

    #[test]
    fn figures_round_to_two_places() {
        assert_eq!(round(12.3456), 12.35);
        assert_eq!(round(0.004), 0.0);
    }
}
