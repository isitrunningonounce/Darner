//! `DARNER_OBJECT_DIRECT` (on by default, `=0` turns it off): a buffer
//! object's copy in card memory the CPU maps (`Shadow::uploaded_copy`), and
//! the whole object written there in place at a write lock's close, where
//! that is as safe as the queued upload it replaces.
//!
//! The rule is the fed heap's (`crate::heapfeed::direct_may_write`), with
//! the object as its one stripe: the newest submission whose take of the
//! queued uploads (`owned_sends`) took an upload of the copy, or pending
//! while one waits for a take; and the first submission that can see the
//! newest write in place, numbered by the host submissions' cut
//! (`crate::heapfeed::direct_cut`). A close's upload is queued as before
//! while a queued upload of the copy has not run or a submission in flight
//! is the first to see the copy's newest write in place. The decision is
//! made under `OWNED_SENDS` (so in order with the uploads queued around it);
//! the bytes are written under the copy's own lock with `OWNED_SENDS` let
//! go, inside the close's call, so before any host submission the title
//! makes after the close.
//!
//! With the switch off, or where the copy could not be made in card memory
//! the CPU maps, no copy has a [`Direct`] and nothing here runs.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use super::{OWNED_SENDS, Shadow};

/// A copy's mark while an upload of it waits for a take.
const PENDING: u64 = u64::MAX;

/// What a buffer object's copy in card memory the CPU maps has.
pub(super) struct Direct {
    /// Where the CPU maps the copy's buffer (`len` bytes at least).
    map: usize,
    /// The newest submission whose take took an upload of the copy
    /// ([`PENDING`] while one waits), and the first one that can see its
    /// newest write in place.
    marks: [AtomicU64; 2],
    /// Held while bytes are written in place, so two closes write in turn.
    /// Taken with `OWNED_SENDS` held, in that order only.
    lock: Mutex<()>,
}

impl Direct {
    pub(super) fn new(map: *mut u8) -> Direct {
        Direct { map: map as usize, marks: [AtomicU64::new(0), AtomicU64::new(0)], lock: Mutex::new(()) }
    }
}

/// Since the last line: closes written in place (count, bytes), and queued
/// instead because the marks did not allow it (count, bytes).
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// An upload of `shadow` was queued (under `OWNED_SENDS`): pending until a
/// take.
pub(super) fn queued(shadow: &Shadow) {
    if let Some(d) = &shadow.object_direct {
        d.marks[0].store(PENDING, Relaxed);
    }
}

/// Submission `number` took the queued uploads, `shadow`'s among them
/// (under `OWNED_SENDS`; a take empties the list).
pub(super) fn taken(shadow: &Shadow, number: u64) {
    if let Some(d) = &shadow.object_direct {
        d.marks[0].store(number, Relaxed);
    }
}

/// The close of a write lock on the buffer object whose copy `shadow` is in
/// card memory the CPU maps. If no queued upload of the copy is still to run
/// and no submission in flight is the first to see its newest write in place
/// (`crate::heapfeed::direct_may_write`), the write's mark is set under
/// `OWNED_SENDS`, the copy's own lock taken, `OWNED_SENDS` let go and title
/// memory's bytes written into the copy: true. False (nothing done): the
/// caller queues the upload as before.
pub(super) fn written(shadow: &Arc<Shadow>) -> bool {
    let (Some(d), Some(object)) = (&shadow.object_direct, &shadow.uploaded) else { return false };
    let len = shadow.len as usize;
    let sends = OWNED_SENDS.lock().unwrap_or_else(|e| e.into_inner());
    let (finished, cut) = (crate::host::finished(), crate::heapfeed::direct_cut());
    if !crate::heapfeed::direct_may_write(d.marks[0].load(Relaxed), d.marks[1].load(Relaxed), finished, cut) {
        drop(sends);
        COUNTS[2].fetch_add(1, Relaxed);
        COUNTS[3].fetch_add(len as u64, Relaxed);
        return false;
    }
    d.marks[1].fetch_max(cut + 1, Relaxed);
    let writing = d.lock.lock().unwrap_or_else(|e| e.into_inner());
    drop(sends);
    // SAFETY: the copy is mapped whole at `map`, `len` bytes at least;
    // written only under `lock`.
    let into = unsafe { std::slice::from_raw_parts_mut(d.map as *mut u8, len) };
    // Diagnostics builds' check hashes what goes up: read beside, not from
    // the copy (write-combined).
    #[cfg(feature = "diagnostics")]
    {
        let mut beside = vec![0u8; len];
        if !crate::host::read_title(shadow.start as *const u8, &mut beside) {
            beside.fill(0);
        }
        into.copy_from_slice(&beside);
        crate::bufobj::sent(object, crate::bufobj::Sent::Close, &beside);
    }
    #[cfg(not(feature = "diagnostics"))]
    {
        if !crate::host::read_title(shadow.start as *const u8, into) {
            into.fill(0);
        }
        crate::bufobj::sent(object, crate::bufobj::Sent::Close, into);
    }
    // (Drains the write-combining buffers before the lock goes.)
    std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
    drop(writing);
    COUNTS[0].fetch_add(1, Relaxed);
    COUNTS[1].fetch_add(len as u64, Relaxed);
    true
}

/// `DARNER_OBJECT_DIRECT`'s part of the frame line, when in use.
pub(crate) fn line(frames: f64) {
    let c: [u64; 4] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    let all = c[0] + c[2];
    if all == 0 {
        return;
    }
    tracing::debug!(
        "buffer objects written in place at their closes (DARNER_OBJECT_DIRECT) per frame: {:.1} ({:.2} MB); queued \
         instead, an upload pending or a submission in flight saw it {:.1} ({:.2} MB); {:.1} % in place",
        c[0] as f64 / frames,
        c[1] as f64 / 1e6 / frames,
        c[2] as f64 / frames,
        c[3] as f64 / 1e6 / frames,
        100.0 * c[0] as f64 / all as f64,
    );
}

#[cfg(test)]
mod tests {
    use super::{Direct, PENDING};
    use std::sync::atomic::Ordering::Relaxed;

    /// A copy's marks under the heap's rule: its first upload pending holds
    /// it queued; once that upload's take has finished it is written in
    /// place; while the first submission to see that write runs, it is
    /// queued again.
    #[test]
    fn a_copy_follows_the_heaps_rule() {
        let mut map = [0u8; 16];
        let d = Direct::new(map.as_mut_ptr());
        let may = |finished, cut| {
            crate::heapfeed::direct_may_write(d.marks[0].load(Relaxed), d.marks[1].load(Relaxed), finished, cut)
        };
        d.marks[0].store(PENDING, Relaxed);
        assert!(!may(100, 100));
        d.marks[0].store(5, Relaxed);
        assert!(!may(4, 5));
        assert!(may(5, 5));
        d.marks[1].fetch_max(5 + 1, Relaxed);
        assert!(may(5, 5), "the next submission is not cut yet");
        assert!(!may(5, 6), "the first to see it runs");
        assert!(may(6, 7));
    }
}
