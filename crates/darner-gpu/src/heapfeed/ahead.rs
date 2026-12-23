//! `DARNER_COPIES_AHEAD` (off): the fed heap's queued copies recorded before
//! the submission that takes them, by the threads that announce them.
//!
//! Without card memory the CPU maps every announcement is a copy, some
//! thousands a frame, and the submitting thread records them all. With this
//! on, an announcement that finds enough of them queued takes the whole queue
//! out as one part ([`Ahead`]), under the feed's lock, and records it into a
//! copy list of its own with no lock held.
//!
//! **Order.** The parts are kept in the order they were taken out, each holds
//! every copy queued before it that no earlier part holds, and what is queued
//! after the last is the rest: parts, then rest, is the order the bytes were
//! taken in. The submission sends the parts' lists and the rest's in that order
//! in one call, and every list after the first begins with the barrier that
//! puts its copies behind those before it, as between the runs of one list
//! (`Host::copy_send_refs`).
//!
//! **No waiting.** The submitting thread may hold what an announcing thread
//! wants, or be on a PC where that thread does not run, so it never waits for
//! a part's list. It claims each part ([`Handover`]): the list if it is done,
//! else it records the part's copies itself, and the late thread finds the
//! part claimed and puts its own list back, never sent. The lock between the
//! two is held for one move.
//!
//! **Lives.** The upload memory of a part's copies stays counted as waiting
//! in its arena until a submission takes the part, and that submission's from
//! then on, as with the copies it records itself. A part holds references to
//! every buffer it names, so a list still being recorded names live buffers
//! whatever became of its copies. A sent list is kept until its submission has
//! finished.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use super::{Event, Taken};
use crate::host::{CopiesRecorded, CopyClass, CopyRef, Host};

/// The most parts that wait for a submission. While none comes (loading), the
/// copies past them stay in the queue as without this.
const PARTS_MOST: usize = 64;

/// Whether an announcement (`event`) that leaves `queued` copies in the queue
/// takes them out as a part, with `parts` waiting: `most` copies asked for (0:
/// off), and the heap not written in place (`direct`). Not a write of the
/// layer's own: it may be made inside a submission.
pub(super) fn due(most: usize, direct: bool, event: Event, queued: usize, parts: usize) -> bool {
    most != 0 && !direct && event != Event::Layer && queued >= most && parts < PARTS_MOST
}

/// What one thread makes and another takes, without waiting for it.
struct Handover<T>(Mutex<State<T>>);

enum State<T> {
    Making,
    Made(T),
    /// The taker came: whatever it got, what is made now is too late.
    Claimed,
}

impl<T> Handover<T> {
    const fn new() -> Handover<T> {
        Handover(Mutex::new(State::Making))
    }

    /// `made` for the taker; given back where the taker came before.
    fn give(&self, made: T) -> Option<T> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*state, State::Making) {
            *state = State::Made(made);
            None
        } else {
            Some(made)
        }
    }

    /// What was made, if it is; from now on it is too late.
    fn claim(&self) -> Option<T> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match std::mem::replace(&mut *state, State::Claimed) {
            State::Made(made) => Some(made),
            State::Making | State::Claimed => None,
        }
    }
}

/// A part of the queue taken out to be recorded ahead of its submission.
pub(crate) struct Ahead {
    pub(super) copies: Taken,
    list: Handover<CopiesRecorded>,
}

impl Ahead {
    pub(super) fn new(copies: Taken) -> Arc<Ahead> {
        Arc::new(Ahead { copies, list: Handover::new() })
    }

    /// Its copies in the order they were queued.
    pub(crate) fn refs(&self) -> impl Iterator<Item = CopyRef<'_>> {
        self.copies.queued.iter().map(move |q| CopyRef {
            class: CopyClass::Heap,
            to: &self.copies.to,
            from: self.copies.source(q),
            offset: q.offset,
            at: q.at,
            len: q.len,
        })
    }

    /// The upload buffers of their own among its copies, with their bytes: the
    /// submission that takes it keeps them until it has finished.
    pub(crate) fn own_buffers(&self) -> impl Iterator<Item = (&ID3D12Resource, u64)> {
        self.copies.queued.iter().filter_map(|q| Some((q.own.as_ref()?, q.len)))
    }

    /// Records it, on the announcing thread with no lock of the feed's held.
    /// Where no list could be had the submission finds none and records it.
    pub(super) fn record(&self) {
        let Some(host) = crate::host::host() else { return };
        let copies: Vec<CopyRef<'_>> = self.refs().collect();
        if let Some(list) = host.copies_recorded(&copies)
            && let Some(late) = self.list.give(list)
        {
            late.not_sent();
        }
    }

    /// Its list, for the submission that took it: the one recorded ahead, or
    /// one recorded now. `None` where none can be had: the caller then sends its
    /// copies, and those of every part after it, with its own.
    pub(crate) fn claim(&self, host: &Host) -> Option<CopiesRecorded> {
        let made = self.list.claim();
        count_claim(made.is_some());
        made.or_else(|| {
            let copies: Vec<CopyRef<'_>> = self.refs().collect();
            host.copies_recorded(&copies)
        })
    }
}

/// Counts a part taken by its submission: `ready`, or late, and then recorded by the
/// submission too, which is what the trial must not do often. Said every 4,096 parts.
fn count_claim(ready: bool) {
    static READY: AtomicU64 = AtomicU64::new(0);
    static LATE: AtomicU64 = AtomicU64::new(0);
    let of = if ready { &READY } else { &LATE };
    of.fetch_add(1, Ordering::Relaxed);
    let (ready, late) = (READY.load(Ordering::Relaxed), LATE.load(Ordering::Relaxed));
    if (ready + late).is_multiple_of(4096) {
        tracing::info!(ready, late, "perf: heap copies recorded ahead: parts ready for their submission, and late ones");
    }
}

#[cfg(test)]
mod tests {
    use super::{Event, Handover, PARTS_MOST, due};

    #[test]
    fn a_part_is_taken_out_only_when_asked_for_and_enough_wait() {
        assert!(!due(0, false, Event::WriteBack, 5000, 0), "off");
        assert!(!due(64, true, Event::WriteBack, 5000, 0), "written in place");
        assert!(!due(64, false, Event::Layer, 5000, 0), "a write of ours, maybe inside a submission");
        assert!(!due(64, false, Event::WriteBack, 63, 0));
        assert!(due(64, false, Event::WriteBack, 64, 0));
        assert!(due(64, false, Event::Material, 64, PARTS_MOST - 1));
        assert!(!due(64, false, Event::Material, 64, PARTS_MOST));
    }

    #[test]
    fn what_is_made_in_time_is_taken_and_what_is_late_comes_back() {
        let in_time = Handover::new();
        assert_eq!(in_time.give(1), None);
        assert_eq!(in_time.claim(), Some(1));
        assert_eq!(in_time.claim(), None);
        let late = Handover::new();
        assert_eq!(late.claim(), None);
        assert_eq!(late.give(2), Some(2));
    }

    /// Of two threads that meet, exactly one ends up with what was made.
    #[test]
    fn what_is_made_has_one_owner() {
        for _ in 0..500 {
            let h = Handover::new();
            let (taken, back) = std::thread::scope(|s| {
                let giver = s.spawn(|| h.give(7));
                let taken = h.claim();
                (taken, giver.join().unwrap())
            });
            assert!(taken.is_some() != back.is_some(), "{taken:?} {back:?}");
        }
    }
}
