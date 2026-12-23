//! `DARNER_HEAP_DIRECT` (on by default, `=0` turns it off): the fed heap's
//! card buffer in card memory the CPU maps (`GPU_UPLOAD`, `Shadow::fed_copy`),
//! and an announcement written into it in place where that is as safe as
//! the queued copy it replaces.
//!
//! The queued copy (`Feed::queue`) puts the bytes up on the copy queue just
//! ahead of the next submission, and every submission waits for the copy
//! queue (`Host::behind_copies`). Written in place, the bytes need no copy
//! and no wait.
//!
//! The cut. A queued copy goes with the first host submission that takes
//! the feed's copies after it was queued (`heapfeed::take_for_send` or
//! `send`, inside `Host::submit`, under the submission lock). Writes in
//! place are numbered by the same moment: [`cut_locked`] is called in every
//! numbered host submission right after its last take of the feed's copies,
//! under the feed's lock, and the submission then waits for the bytes of
//! every write in place decided before it ([`wait_written`]). A write in
//! place decided before submission `n`'s cut is seen by `n` whole, exactly
//! as a copy queued then would be.
//!
//! Per stripe of the heap ([`span`], 64 KiB), two marks, each a host submission
//! number:
//! - `COPY`: the submission whose cut took the newest queued copy into the
//!   stripe, or [`PENDING`] while that copy waits for a cut. Its copy has run
//!   once that submission has finished (`crate::host::finished`: the
//!   submission's queue waits for the copy queue). Until then a write in
//!   place could be overwritten by that older copy, so the stripe is queued.
//! - `DIRECT`: the first submission that can see the stripe's newest write
//!   in place: the one after the newest cut when the write was decided.
//!   While that submission is cut and not finished, a write in place could
//!   change bytes it reads, so the stripe is queued instead, as before: its
//!   copy goes with the next cut, behind the copy queue's ordering.
//!
//! The title itself orders its writes after its fences, as on the console,
//! where the CPU writes this memory directly; the marks only keep what the
//! layer adds (its own queued copies, its submissions' numbering) from
//! breaking that.
//!
//! Needs `GPU_UPLOAD` heaps (a large BAR, and a runtime that has them): on a
//! PC without them, or where the heap cannot be made there, the heap is fed
//! through the copy queue whatever the switch says.

use super::{EVENTS, Event};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};

/// The sizes a stripe can have (`DARNER_HEAP_MARKS_KB`), in KiB.
const MARKS_KB: [&str; 4] = ["64", "16", "4", "1"];

/// The stripe `DARNER_HEAP_MARKS_KB` asks for, in bytes: 64 KiB unless it is
/// one of [`MARKS_KB`].
fn span_of(value: Option<&std::ffi::OsStr>) -> usize {
    let kb = darner_core::switch::word_in("DARNER_HEAP_MARKS_KB", value, &MARKS_KB).and_then(|kb| kb.parse::<usize>().ok());
    kb.unwrap_or(64) << 10
}

/// The stripe the marks are kept by, in bytes of the heap: 64 KiB, or
/// `DARNER_HEAP_MARKS_KB` (goes once measured). Whatever it is, a range waits
/// for every byte of its own: the stripes it touches hold them all. A finer
/// one only no longer makes it wait for its neighbours' bytes.
fn span() -> usize {
    static SPAN: OnceLock<usize> = OnceLock::new();
    *SPAN.get_or_init(|| span_of(std::env::var_os("DARNER_HEAP_MARKS_KB").as_deref()))
}

/// A stripe's `COPY` mark while its newest queued copy waits for a cut.
const PENDING: u64 = u64::MAX;

/// Whether a write in place is safe for a stripe whose marks are `copy` and
/// `direct`, with submissions up to `cut` cut and up to `finished` done.
pub(crate) fn may_write(copy: u64, direct: u64, finished: u64, cut: u64) -> bool {
    let copy_landed = copy <= finished;
    let seen_in_flight = direct > finished && direct <= cut;
    copy_landed && !seen_in_flight
}

/// Why a range may not be written in place ([`Marks::check`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    InPlace,
    /// A queued copy into a stripe has not run (or not been cut).
    CopyPending,
    /// A submission in flight is the first to see a stripe's newest write in place.
    InFlight,
}

/// The two marks of every stripe of the heap.
struct Marks {
    /// A stripe's bytes.
    span: usize,
    copy: Box<[AtomicU64]>,
    direct: Box<[AtomicU64]>,
}

impl Marks {
    /// For a heap of `heap_len` bytes whose first fill is queued: every
    /// stripe, of `span` bytes, waits for its cut.
    fn new(heap_len: usize, span: usize) -> Marks {
        let stripes = heap_len.div_ceil(span);
        Marks {
            span,
            copy: (0..stripes).map(|_| AtomicU64::new(PENDING)).collect(),
            direct: (0..stripes).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    /// The stripes heap offsets `[from, to)` (`from < to`) touch.
    fn stripes_of(&self, from: usize, to: usize) -> std::ops::RangeInclusive<usize> {
        from / self.span..=(to - 1) / self.span
    }

    /// Heap offsets `[from, to)` (`from < to`) against submissions cut up to
    /// `cut` and finished up to `finished`.
    fn check(&self, from: usize, to: usize, finished: u64, cut: u64) -> Verdict {
        let mut verdict = Verdict::InPlace;
        for s in self.stripes_of(from, to) {
            let (Some(c), Some(d)) = (self.copy.get(s), self.direct.get(s)) else { return Verdict::CopyPending };
            let (c, d) = (c.load(Relaxed), d.load(Relaxed));
            if !may_write(c, d, finished, cut) {
                if c > finished {
                    return Verdict::CopyPending;
                }
                verdict = Verdict::InFlight;
            }
        }
        verdict
    }

    /// `[from, to)` written in place with submissions up to `cut` cut: the
    /// next one is the first to see it.
    fn wrote(&self, from: usize, to: usize, cut: u64) {
        for s in self.stripes_of(from, to) {
            if let Some(d) = self.direct.get(s) {
                d.fetch_max(cut + 1, Relaxed);
            }
        }
    }

    /// `[from, to)` queued for a copy: pending until a cut takes it.
    fn queued(&self, from: usize, to: usize) {
        for s in self.stripes_of(from, to) {
            if let Some(c) = self.copy.get(s) {
                c.store(PENDING, Relaxed);
            }
        }
    }

    /// Submission `number`'s cut took the copies into `[at, at + len)` of
    /// `ranges`: every copy queued so far (a take empties the feed's list, all
    /// under its lock), so each stripe's newest copy is among them.
    fn sent(&self, ranges: impl Iterator<Item = (u64, u64)>, number: u64) {
        for (at, len) in ranges.filter(|&(_, len)| len > 0) {
            for s in self.stripes_of(at as usize, (at + len) as usize) {
                if let Some(c) = self.copy.get(s) {
                    c.store(number, Relaxed);
                }
            }
        }
    }
}

static MARKS: OnceLock<Marks> = OnceLock::new();

/// The newest host submission past its cut ([`cut_locked`]).
static CUT: AtomicU64 = AtomicU64::new(0);

/// Raised at each cut; writes in place decided under it are counted in
/// [`WRITING`] by its parity until their bytes are written.
static EPOCH: AtomicU64 = AtomicU64::new(0);
static WRITING: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Since the last line: writes in place and bytes; announcements queued
/// instead because a copy into the stripe was pending, and bytes; because a
/// submission in flight saw the stripe, and bytes.
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Since the last line, with `DARNER_CARD_TIMES` only: per [`Event`], the
/// announcements queued instead of written in place because a copy into a
/// stripe was pending, and their bytes; because a submission in flight saw a
/// stripe, and their bytes.
static WHY: [[AtomicU64; 4]; EVENTS] = [const { [const { AtomicU64::new(0) }; 4] }; EVENTS];

/// Whether writes in place are in use (the heap is in card memory the CPU
/// maps and was filled): one load.
pub(super) fn in_use() -> bool {
    MARKS.get().is_some()
}

/// The heap's `heap_len` bytes went up whole by a queued copy (the first
/// fill): every stripe waits for its cut.
pub(super) fn start(heap_len: usize) {
    let _ = MARKS.set(Marks::new(heap_len, span()));
}

/// Heap offsets `[from, to)` (`from < to`), announced by `event`: whether
/// they may be written in place now. Under the feed's lock.
pub(super) fn may(from: usize, to: usize, event: Event) -> bool {
    let Some(m) = MARKS.get() else { return false };
    let verdict = m.check(from, to, crate::host::finished(), CUT.load(Relaxed));
    let bytes = (to - from) as u64;
    let why = |at: usize| {
        if crate::cardzones::times() {
            WHY[event as usize][at].fetch_add(1, Relaxed);
            WHY[event as usize][at + 1].fetch_add(bytes, Relaxed);
        }
    };
    match verdict {
        Verdict::InPlace => {}
        Verdict::CopyPending => {
            COUNTS[2].fetch_add(1, Relaxed);
            COUNTS[3].fetch_add(bytes, Relaxed);
            why(0);
        }
        Verdict::InFlight => {
            COUNTS[4].fetch_add(1, Relaxed);
            COUNTS[5].fetch_add(bytes, Relaxed);
            why(2);
        }
    }
    verdict == Verdict::InPlace
}

/// Heap offsets `[from, to)` are to be written in place: marked, under the
/// feed's lock.
pub(super) fn wrote(from: usize, to: usize) {
    COUNTS[0].fetch_add(1, Relaxed);
    COUNTS[1].fetch_add((to - from) as u64, Relaxed);
    if let Some(m) = MARKS.get() {
        m.wrote(from, to, CUT.load(Relaxed));
    }
}

/// Heap offsets `[from, to)` were queued for a copy. Under the feed's lock.
pub(super) fn queued(from: usize, to: usize) {
    if let Some(m) = MARKS.get() {
        m.queued(from, to);
    }
}

/// Submission `number`'s take of the queued copies (heap offsets `at..at +
/// len`). Under the feed's lock.
pub(super) fn sent(queued: &[super::Queued], number: u64) {
    if let Some(m) = MARKS.get() {
        m.sent(queued.iter().map(|q| (q.at, q.len)), number);
    }
}

/// `n` writes in place decided under the feed's lock (held): counted until
/// their bytes are written ([`written`]); the epoch to give it.
pub(super) fn writing(n: usize) -> u64 {
    let epoch = EPOCH.load(Relaxed);
    WRITING[(epoch & 1) as usize].fetch_add(n as u64, Release);
    epoch
}

/// The `n` writes of `epoch` ([`writing`]) have their bytes in the card
/// buffer. The fence drains the processor's write-combining buffers first.
pub(super) fn written(epoch: u64, n: usize) {
    std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
    WRITING[(epoch & 1) as usize].fetch_sub(n as u64, Release);
}

/// Submission `number` is past its last take of the feed's copies, under the
/// feed's lock (held when the heap is written in place; with buffer objects'
/// writes in place alone, not needed: theirs are decided under their own
/// lock and written inside the close's call): from here on a write in place
/// is first seen by the next one. The epoch whose writes the cut waits for
/// ([`wait_written`]).
pub(super) fn cut_locked(number: u64) -> u64 {
    CUT.fetch_max(number, Relaxed);
    EPOCH.fetch_add(1, Relaxed)
}

/// The newest host submission past its cut ([`cut_locked`]).
pub(super) fn cut_now() -> u64 {
    CUT.load(Relaxed)
}

/// Waits until the writes in place of `epoch` (decided before its cut) have
/// their bytes in the card buffer: a short spin, then yields. The feed's
/// lock is not held.
pub(super) fn wait_written(epoch: u64) {
    let writing = &WRITING[(epoch & 1) as usize];
    for _ in 0..2_000 {
        if writing.load(Acquire) == 0 {
            return;
        }
        std::hint::spin_loop();
    }
    while writing.load(Acquire) != 0 {
        std::thread::yield_now();
    }
}

/// The frame line's part (`heapfeed::line`), when in use.
pub(super) fn line(frames: f64) {
    let c: [u64; 6] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    if MARKS.get().is_none() {
        return;
    }
    let all = c[0] + c[2] + c[4];
    // With `DARNER_CARD_TIMES` an INFO line, as a release build has no other.
    macro_rules! say {
        ($($t:tt)*) => {
            if crate::cardzones::times() { tracing::info!($($t)*) } else { tracing::debug!($($t)*) }
        };
    }
    say!(
        "the fed graphics heap written in place (DARNER_HEAP_DIRECT) per frame: {:.0} ranges ({:.2} MB); queued instead, \
         a copy into the stripe still pending {:.1} ({:.3} MB), the stripe seen by a submission in flight {:.1} ({:.3} MB); \
         {:.2} % in place",
        c[0] as f64 / frames,
        c[1] as f64 / 1e6 / frames,
        c[2] as f64 / frames,
        c[3] as f64 / 1e6 / frames,
        c[4] as f64 / frames,
        c[5] as f64 / 1e6 / frames,
        if all == 0 { 0.0 } else { 100.0 * c[0] as f64 / all as f64 },
    );
    if crate::cardzones::times() {
        why_line(frames);
    }
}

/// [`WHY`] by announcement, the kinds with none left out.
fn why_line(frames: f64) {
    const NAMES: [(Event, &str); EVENTS] = [
        (Event::WriteBack, "cache write-backs"),
        (Event::Flip, "the frame heaps' flip"),
        (Event::TransientRelease, "transient releases"),
        (Event::TransientKick, "transient kicks"),
        (Event::TransientRetired, "retired transient pages"),
        (Event::Material, "the material constants"),
        (Event::RecordPool, "the record pool"),
        (Event::InstanceLists, "views' instance lists"),
        (Event::Layer, "writes of ours"),
    ];
    let parts: Vec<String> = NAMES
        .iter()
        .map(|&(event, name)| (name, WHY[event as usize].each_ref().map(|n| n.swap(0, Relaxed) as f64 / frames)))
        .filter(|(_, n)| n[0] + n[2] > 0.0)
        .map(|(name, n)| format!("{name} {:.1} ({:.1} KB) and {:.1} ({:.1} KB)", n[0], n[1] / 1e3, n[2], n[3] / 1e3))
        .collect();
    if !parts.is_empty() {
        tracing::info!(
            "why ranges of the fed graphics heap were queued and not written in place (DARNER_CARD_TIMES), marks of {} KiB, per \
             frame by announcement, each a copy into the stripe pending and the stripe seen by a submission in flight: {}",
            span() >> 10,
            parts.join("; ")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{MARKS_KB, Marks, PENDING, Verdict, may_write, span_of};

    const SPAN: usize = 64 << 10;

    #[test]
    fn the_marks_are_64_kib_unless_a_size_there_is_asks_otherwise() {
        let of = |v: &str| span_of(Some(std::ffi::OsStr::new(v)));
        assert_eq!(span_of(None), 64 << 10);
        assert_eq!([of("64"), of("16"), of(" 4 "), of("1")], [64 << 10, 16 << 10, 4 << 10, 1 << 10]);
        assert_eq!([of(""), of("0"), of("2"), of("4k"), of("-1")], [64 << 10; 5]);
    }

    /// With every size: a range is held by each stripe it touches, first and
    /// last byte included, pending or in flight, and by no other.
    #[test]
    fn a_range_is_held_by_every_stripe_it_touches_whatever_their_size() {
        for kb in MARKS_KB {
            let span = kb.parse::<usize>().unwrap() << 10;
            let len = 6 * span + 1;
            // The bytes held: within a stripe, one byte at either edge, over an edge, the last stripe's one byte.
            let held = [
                (2 * span, 2 * span + 1),
                (3 * span - 1, 3 * span),
                (2 * span + 5, 2 * span + 9),
                (3 * span - 1, 3 * span + 1),
                (2 * span, 4 * span),
                (6 * span, len),
            ];
            for (a, b) in held {
                let pending = Marks::new(len, span);
                pending.sent([(0, len as u64)].into_iter(), 1);
                pending.queued(a, b);
                // Taken by 5, which has not finished.
                let taken = Marks::new(len, span);
                taken.sent([(0, len as u64)].into_iter(), 1);
                taken.queued(a, b);
                taken.sent([(a as u64, (b - a) as u64)].into_iter(), 5);
                // First seen by 5, which is cut and has not finished.
                let flying = Marks::new(len, span);
                flying.sent([(0, len as u64)].into_iter(), 1);
                flying.wrote(a, b, 4);
                let edges = (0..=6).flat_map(|s| [(s * span).saturating_sub(1), s * span, s * span + 1]);
                let edges: Vec<usize> = edges.filter(|&e| e <= len).collect();
                for &c in &edges {
                    for &d in edges.iter().filter(|&&d| d > c) {
                        let touches = c / span <= (b - 1) / span && a / span <= (d - 1) / span;
                        let said = [pending.check(c, d, 4, 5), taken.check(c, d, 4, 5), flying.check(c, d, 4, 5)];
                        let want = if touches {
                            [Verdict::CopyPending, Verdict::CopyPending, Verdict::InFlight]
                        } else {
                            [Verdict::InPlace; 3]
                        };
                        assert_eq!(said, want, "{kb} KiB: [{c}, {d}) against [{a}, {b})");
                        // A byte in common is never written over.
                        assert!(touches || d <= a || c >= b);
                    }
                }
                // 5 finished: all but the copy not taken yet is free.
                assert_eq!(pending.check(a, b, 5, 5), Verdict::CopyPending);
                assert_eq!(taken.check(a, b, 5, 5), Verdict::InPlace);
                assert_eq!(flying.check(a, b, 5, 5), Verdict::InPlace);
            }
        }
    }

    #[test]
    fn a_pending_copy_keeps_the_stripe_queued() {
        // Copy cut by submission 10; 9 finished: not yet run.
        assert!(!may_write(10, 0, 9, 9));
        assert!(!may_write(10, 0, 9, 12));
        // 10 finished: the copy has run.
        assert!(may_write(10, 0, 10, 12));
        // Not cut yet: never landed, whatever has finished.
        assert!(!may_write(PENDING, 0, u64::MAX - 1, u64::MAX - 1));
    }

    #[test]
    fn a_submission_in_flight_that_sees_the_stripe_keeps_it_queued() {
        // Written in place for submission 7, which is cut (7) and not finished (6).
        assert!(!may_write(0, 7, 6, 7));
        // Not yet cut: more writes for it are fine.
        assert!(may_write(0, 7, 6, 6));
        // Finished: fine.
        assert!(may_write(0, 7, 7, 9));
    }

    #[test]
    fn untouched_stripes_are_written_in_place() {
        assert!(may_write(0, 0, 0, 0));
        assert!(may_write(3, 2, 5, 8));
    }

    /// A copy queued while submission 11 was being prepared, which 11 did not
    /// take, goes with 12: the pending mark holds until the copy's own cut
    /// has finished.
    #[test]
    fn a_copy_not_cut_yet_holds_past_finished_submissions() {
        let m = Marks::new(4 * SPAN, SPAN);
        m.sent([(0, 4 * SPAN as u64)].into_iter(), 10);
        m.queued(SPAN + 5, SPAN + 9);
        assert_eq!(m.check(SPAN, SPAN + 16, 11, 11), Verdict::CopyPending);
        assert_eq!(m.check(0, 16, 11, 11), Verdict::InPlace);
        m.sent([((SPAN + 5) as u64, 4)].into_iter(), 12);
        assert_eq!(m.check(SPAN, SPAN + 16, 11, 12), Verdict::CopyPending);
        assert_eq!(m.check(SPAN, SPAN + 16, 12, 12), Verdict::InPlace);
        // A range over two stripes is held by either.
        assert_eq!(m.check(SPAN - 4, SPAN + 4, 11, 12), Verdict::CopyPending);
    }

    #[test]
    fn the_first_fill_holds_every_stripe_until_it_has_run() {
        let m = Marks::new(3 * SPAN + 1, SPAN);
        assert_eq!(m.check(0, 1, 50, 50), Verdict::CopyPending);
        assert_eq!(m.check(3 * SPAN, 3 * SPAN + 1, 50, 50), Verdict::CopyPending);
        m.sent([(0, (3 * SPAN + 1) as u64)].into_iter(), 51);
        assert_eq!(m.check(0, 3 * SPAN + 1, 50, 51), Verdict::CopyPending);
        assert_eq!(m.check(0, 3 * SPAN + 1, 51, 51), Verdict::InPlace);
        // Past the heap: not in place.
        assert_eq!(m.check(4 * SPAN, 4 * SPAN + 1, 51, 51), Verdict::CopyPending);
    }

    #[test]
    fn a_write_in_place_holds_its_stripe_while_its_first_viewer_runs() {
        let m = Marks::new(2 * SPAN, SPAN);
        m.sent([(0, 2 * SPAN as u64)].into_iter(), 1);
        // Written with submissions cut up to 7: 8 sees it first.
        m.wrote(10, 20, 7);
        // 8 not cut: still in place.
        assert_eq!(m.check(0, 30, 7, 7), Verdict::InPlace);
        // 8 cut and running: queued.
        assert_eq!(m.check(0, 30, 7, 8), Verdict::InFlight);
        // The other stripe is free.
        assert_eq!(m.check(SPAN, SPAN + 30, 7, 8), Verdict::InPlace);
        // 8 finished.
        assert_eq!(m.check(0, 30, 8, 9), Verdict::InPlace);
        // A copy queued meanwhile wins over the in-flight reason.
        m.wrote(10, 20, 9);
        m.queued(0, 4);
        assert_eq!(m.check(0, 30, 9, 10), Verdict::CopyPending);
    }
}
