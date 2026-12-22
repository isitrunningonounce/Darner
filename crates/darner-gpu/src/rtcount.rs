//! What the title's ray-tracing builds are, counted for the report of the card's time
//! (`DARNER_CARD_TIMES`) and for diagnostics builds: how many structures, of how many triangles
//! and instances, and whether the bottom-level build calls of one command list could be recorded
//! as one.
//!
//! The title builds its bottom levels in several calls, each of which the layer ends with a wait.
//! They could share one wait where nothing between them needs it: no other work of the title's
//! recorded there, and no call that writes a structure or a scratch range of one before it. This
//! counts how often that is so; nothing is recorded differently for it.
//!
//! And whether the lists that build, update and copy one structure are submitted in the order they
//! were recorded in ([`Order`]): the layer knows a structure by the order of the recordings, so an
//! update takes the flags of the build recorded before it, which must run before it too.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::object::This;

/// What is counted.
#[derive(Clone, Copy)]
pub(crate) enum N {
    /// Bottom levels built in full (also those of a rehydrate) and updated, and their triangles.
    Builds,
    BuildTriangles,
    Refits,
    RefitTriangles,
    /// Top levels, and their instances.
    Tops,
    Instances,
    /// Updates made with their structure's flags where the title's were others.
    OtherFlags,
    /// Updates whose compacted size is not asked of the card.
    Unasked,
    /// Bottom-level calls, and those of them behind another on their list.
    Calls,
    Behind,
    /// Between those and the call before: the title's other work, and its barriers.
    Work,
    Barriers,
    /// Of those behind another: with no other work between; that write a structure, or a scratch
    /// range, of an earlier call of the list; that could be recorded with the call before.
    NoWork,
    DestAgain,
    ScratchAgain,
    Joins,
    /// Updates recorded while the last build, update or copy of their structure stood on another
    /// list not submitted yet.
    Elsewhere,
    /// Lists submitted before such a list, whatever they do with the structure.
    OutOfOrder,
}
const COUNTS: usize = N::OutOfOrder as usize + 1;
static TOTAL: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// The most calls in a row that could be recorded as one.
static MOST: AtomicU64 = AtomicU64::new(0);

/// Whether anything is counted in this run.
#[inline]
pub(crate) fn on() -> bool {
    cfg!(feature = "diagnostics") || crate::cardzones::times()
}

/// Counts `by` of `n`; asked only where [`on`].
pub(crate) fn add(n: N, by: u64) {
    TOTAL[n as usize].fetch_add(by, Relaxed);
}

/// A range written (address, bytes) and the group of calls that wrote it.
type Written = (u64, u64, u32);

/// The bottom-level calls of the list a thread records, since its first.
#[derive(Default)]
struct Run {
    /// The list; 0 for none.
    list: usize,
    /// Its recording (`crate::list::recording`): the list may be closed, and recorded again, on
    /// other threads.
    recording: u64,
    /// Since the last call.
    work: u64,
    barriers: u64,
    /// The calls that could be recorded as one with the last: which group, and how many.
    group: u32,
    calls: u64,
    dests: Vec<Written>,
    scratches: Vec<Written>,
}

/// A bottom-level call behind another on its list.
#[derive(Debug, PartialEq, Eq)]
struct Behind {
    work: u64,
    barriers: u64,
    dest_again: bool,
    scratch_again: bool,
    joins: bool,
}

/// Whether one of `new` shares a byte with one of `kept`, of `group` alone if one is given.
fn again(kept: &[Written], new: &[(u64, u64)], group: Option<u32>) -> bool {
    kept.iter()
        .filter(|k| group.is_none_or(|g| g == k.2))
        .any(|k| new.iter().any(|&n| crate::rt::meet((k.0, k.1), n)))
}

impl Run {
    /// A call on `list`, in its recording `recording`, that writes `dests` with `scratches`; what
    /// stands before it, if the recording has one before it.
    fn call(
        &mut self,
        list: usize,
        recording: u64,
        dests: &[(u64, u64)],
        scratches: &[(u64, u64)],
    ) -> Option<Behind> {
        let behind = if (self.list, self.recording) == (list, recording) {
            let joins = self.work == 0
                && !again(&self.dests, dests, Some(self.group))
                && !again(&self.scratches, scratches, Some(self.group));
            Some(Behind {
                work: self.work,
                barriers: self.barriers,
                dest_again: again(&self.dests, dests, None),
                scratch_again: again(&self.scratches, scratches, None),
                joins,
            })
        } else {
            *self = Run { list, recording, ..Run::default() };
            None
        };
        if behind.as_ref().is_some_and(|b| b.joins) {
            self.calls += 1;
        } else {
            self.group += 1;
            self.calls = 1;
        }
        (self.work, self.barriers) = (0, 0);
        let group = self.group;
        self.dests.extend(dests.iter().map(|d| (d.0, d.1, group)));
        self.scratches.extend(scratches.iter().map(|s| (s.0, s.1, group)));
        behind
    }
}

thread_local! {
    /// A list is recorded by one thread at a time: a list that goes on on another thread
    /// begins again there.
    static RUN: RefCell<Run> = RefCell::default();
}

/// Runs `f` on the calling thread's [`Run`] if it is of `list`.
fn of(list: This, f: impl FnOnce(&mut Run)) {
    if !on() || list.is_null() {
        return;
    }
    let _ = RUN.try_with(|r| {
        let mut r = r.borrow_mut();
        if r.list == list as usize {
            f(&mut r);
        }
    });
}

/// The title records work other than a bottom-level build on `list` (a draw, a dispatch, a copy,
/// a clear, a top-level build, a place the list is cut at).
#[inline]
pub(crate) fn work(list: This) {
    of(list, |r| r.work += 1);
}

/// The title records `count` barriers on `list`.
#[inline]
pub(crate) fn barriers(list: This, count: u64) {
    of(list, |r| r.barriers += count);
}

/// The recordings that build, update or copy structures and are not submitted yet, and what each
/// follows. Numbers of recordings are `crate::list::recording`'s.
#[derive(Default)]
struct Order {
    /// The last recording to write each structure (its address), while not submitted.
    last: HashMap<u64, u64>,
    /// Each recording not submitted: those, not submitted when it was recorded, whose structures
    /// it reads or writes after them.
    pending: HashMap<u64, Vec<u64>>,
}

impl Order {
    /// `recording` reads the structure at `at`: whether another recording not submitted yet wrote
    /// it last.
    fn reads(&mut self, recording: u64, at: u64) -> bool {
        let before = self.last.get(&at).copied().filter(|&b| b != recording);
        let follows = self.pending.entry(recording).or_default();
        if let Some(before) = before
            && !follows.contains(&before)
        {
            follows.push(before);
        }
        before.is_some()
    }

    /// `recording` builds, updates or replaces the structure at `at`: as [`Order::reads`].
    fn writes(&mut self, recording: u64, at: u64) -> bool {
        let elsewhere = self.reads(recording, at);
        self.last.insert(at, recording);
        elsewhere
    }

    /// `recording` is submitted, or will never be: whether one it follows is still to be.
    fn leaves(&mut self, recording: u64) -> bool {
        let Some(follows) = self.pending.remove(&recording) else { return false };
        self.last.retain(|_, &mut last| last != recording);
        follows.iter().any(|f| self.pending.contains_key(f))
    }
}

static ORDER: Mutex<Option<Order>> = Mutex::new(None);

fn order<R>(f: impl FnOnce(&mut Order) -> R) -> R {
    f(ORDER.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// A build or update of the structure at `at`, or a copy to it, is recorded in `recording`:
/// whether the last one was in another recording not submitted yet. Asked only where [`on`].
pub(crate) fn wrote(recording: u64, at: u64) -> bool {
    recording != 0 && order(|o| o.writes(recording, at))
}

/// A copy of the structure at `at` is recorded in `recording`. Asked only where [`on`].
pub(crate) fn reads(recording: u64, at: u64) {
    if recording != 0 {
        order(|o| o.reads(recording, at));
    }
}

/// The title submits the list with `recording`. Asked only where [`on`].
pub(crate) fn submitted(recording: u64) {
    if order(|o| o.leaves(recording)) {
        add(N::OutOfOrder, 1);
    }
}

/// `recording` ends with its list's reset or the list itself, submitted or not.
pub(crate) fn dropped(recording: u64) {
    if on() {
        order(|o| o.leaves(recording));
    }
}

/// The title builds the bottom levels at `dests` (address, bytes) on `list` in one call, in its
/// recording `recording`, with the ranges `scratches` of its own scratch.
pub(crate) fn bottoms(list: usize, recording: u64, dests: &[(u64, u64)], scratches: &[(u64, u64)]) {
    let _ = RUN.try_with(|r| {
        let mut r = r.borrow_mut();
        add(N::Calls, 1);
        if let Some(b) = r.call(list, recording, dests, scratches) {
            add(N::Behind, 1);
            add(N::Work, b.work);
            add(N::Barriers, b.barriers);
            add(N::NoWork, u64::from(b.work == 0));
            add(N::DestAgain, u64::from(b.dest_again));
            add(N::ScratchAgain, u64::from(b.scratch_again));
            add(N::Joins, u64::from(b.joins));
        }
        MOST.fetch_max(r.calls, Relaxed);
    });
}

/// The counts since the last report, over `frames` frames; nothing where there are none (no ray
/// tracing, or the other report has just said them).
pub(crate) fn report(frames: f64) {
    let n: Vec<f64> = TOTAL.iter().map(|c| c.swap(0, Relaxed) as f64 / frames).collect();
    let most = MOST.swap(0, Relaxed);
    if n.iter().all(|&n| n == 0.0) {
        return;
    }
    let of = |i: N| n[i as usize];
    tracing::info!(
        "ray-tracing builds per frame: {:.1} bottom levels built ({:.0} triangles), {:.1} updated ({:.0} triangles; {:.1} \
         with their structure's flags in place of the title's, {:.1} with no compacted size asked), {:.1} top levels \
         ({:.0} instances)",
        of(N::Builds),
        of(N::BuildTriangles),
        of(N::Refits),
        of(N::RefitTriangles),
        of(N::OtherFlags),
        of(N::Unasked),
        of(N::Tops),
        of(N::Instances),
    );
    tracing::info!(
        "bottom-level build calls per frame: {:.2}, {:.2} of them behind another on their list, with {:.2} other commands \
         and {:.2} barriers of the title's between; of those behind another {:.2} have no other command between, {:.2} \
         write a structure and {:.2} a scratch range of an earlier call, and {:.2} could be recorded with the call before \
         (at most {most} calls as one)",
        of(N::Calls),
        of(N::Behind),
        of(N::Work),
        of(N::Barriers),
        of(N::NoWork),
        of(N::DestAgain),
        of(N::ScratchAgain),
        of(N::Joins),
    );
    tracing::info!(
        "ray-tracing structures on several lists, in all of these {frames:.0} frames: {:.0} updates recorded while their \
         structure's last build, update or copy stood on another list not submitted yet, {:.0} lists submitted before \
         such a list (must be 0: their updates may have other flags than what they update)",
        of(N::Elsewhere) * frames,
        of(N::OutOfOrder) * frames,
    );
}

#[cfg(test)]
mod tests {
    use super::{Behind, Order, Run};

    const NOTHING: Behind = Behind { work: 0, barriers: 0, dest_again: false, scratch_again: false, joins: true };

    #[test]
    fn calls_with_only_barriers_between_and_ranges_of_their_own_join() {
        let mut r = Run::default();
        assert_eq!(r.call(1, 1, &[(0, 256)], &[(0x1000, 256)]), None);
        r.barriers = 2;
        assert_eq!(r.call(1, 1, &[(256, 256)], &[(0x1100, 256)]), Some(Behind { barriers: 2, ..NOTHING }));
        assert_eq!(r.call(1, 1, &[(512, 256)], &[(0x1200, 256)]), Some(NOTHING));
        assert_eq!(r.calls, 3);
    }

    #[test]
    fn a_scratch_range_used_again_ends_the_group_and_the_next_call_joins_the_new_one() {
        let mut r = Run::default();
        r.call(1, 1, &[(0, 256)], &[(0x1000, 256)]);
        let again = r.call(1, 1, &[(256, 256)], &[(0x1000, 256)]);
        assert_eq!(again, Some(Behind { scratch_again: true, joins: false, ..NOTHING }));
        assert_eq!(r.call(1, 1, &[(512, 256)], &[(0x1100, 256)]), Some(NOTHING));
        assert_eq!(r.calls, 2);
        // A range of the first group again: said, but nothing the second group has to wait for.
        let earlier = r.call(1, 1, &[(0, 256)], &[(0x1200, 256)]);
        assert_eq!(earlier, Some(Behind { dest_again: true, ..NOTHING }));
    }

    #[test]
    fn other_work_between_ends_the_group_and_is_counted_once() {
        let mut r = Run::default();
        r.call(1, 1, &[(0, 256)], &[(0x1000, 256)]);
        r.work = 3;
        assert_eq!(r.call(1, 1, &[(256, 256)], &[(0x1100, 256)]), Some(Behind { work: 3, joins: false, ..NOTHING }));
        assert_eq!(r.call(1, 1, &[(512, 256)], &[(0x1200, 256)]), Some(NOTHING));
    }

    #[test]
    fn another_list_or_another_recording_of_it_begins_again() {
        let mut r = Run::default();
        r.call(1, 1, &[(0, 256)], &[(0x1000, 256)]);
        assert_eq!(r.call(2, 2, &[(0, 256)], &[(0x1000, 256)]), None);
        assert_eq!((r.list, r.calls), (2, 1));
        // (closed and reset on other threads, which this one is not told)
        assert_eq!(r.call(2, 3, &[(0, 256)], &[(0x1000, 256)]), None);
        assert_eq!((r.recording, r.calls), (3, 1));
    }

    #[test]
    fn an_update_submitted_before_the_build_it_follows_is_out_of_order() {
        let mut o = Order::default();
        assert!(!o.writes(1, 0x100));
        assert!(!o.writes(1, 0x100));
        assert!(o.writes(2, 0x100));
        assert!(o.leaves(2));
        assert!(!o.leaves(1));
    }

    #[test]
    fn a_build_recorded_after_an_update_and_submitted_before_it_is_out_of_order_too() {
        let mut o = Order::default();
        o.writes(1, 0x100);
        assert!(o.writes(2, 0x100));
        // A copy's source counts as much.
        assert!(!o.reads(2, 0x200));
        assert!(o.leaves(2));
        // Another structure's list follows none.
        assert!(!o.writes(3, 0x300));
        assert!(!o.leaves(3));
    }

    #[test]
    fn lists_submitted_as_recorded_are_in_order_and_leave_nothing_behind() {
        let mut o = Order::default();
        o.writes(1, 0x100);
        assert!(o.writes(2, 0x100));
        assert!(!o.leaves(1));
        assert!(!o.leaves(2));
        // Submitted: the next recording follows nothing.
        assert!(!o.writes(3, 0x100));
        assert!(!o.leaves(3));
        assert!(o.last.is_empty() && o.pending.is_empty());
    }
}
