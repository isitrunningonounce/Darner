//! `DARNER_BUFFER_AHEAD` (on by default, `=0` turns it off): the host copy
//! of a buffer view's memory made on a worker thread ahead of the draw.
//!
//! A buffer's host copy is made at its first fetch (`crate::shadow::find`),
//! which a draw's view making (`descriptor::host` `make`) or the heap buffer
//! pass (`draw::State::heap_buffers`) does on a recording thread: the
//! card buffer's creation, mostly off the processor in the driver, inside
//! the frame. The title writes a buffer view's record before it draws with
//! it, and that write's making leaves buffer views for later
//! (`descriptor::host` `make_from`, `By::Write`). Here such a write's buffer
//! range is noted (the first time it is seen, again after [`REHAND_MS`]) and
//! handed to one worker thread (`darner-bufahead`, below normal priority)
//! that calls `crate::shadow::find` for it: the copy is made and stored
//! exactly as a draw's fetch would make it, and the draw then finds it.
//!
//! **Correctness.** Nothing is written into a copy here and nothing is
//! skipped later. The worker's fetch is the same call a draw makes, with the
//! same range (`descriptor::host` `ahead_range` takes what `make` would
//! ask for); the table stores the first copy made for a buffer under its
//! write lock and every other maker drops its own (`shadow::lookup`), so a
//! worker and a draw racing for one buffer end with the one copy. A copy's
//! bytes are brought up to date from title memory by the same paths whoever
//! made it: a mirrored copy by the write watch and the draws' and heap
//! pass's refreshes ahead of each submission, a buffer object's by its first
//! upload and the upload at each close of a write lock (`crate::bufobj`). A
//! new window outside buffers says so to the heap buffer pass's change log
//! (`descriptor::stage::changed`) as it does for any maker.
//!
//! **The fed graphics heap** (`crate::heapfeed`, `DARNER_HEAP_DIRECT`) is
//! left out: its one copy is made once a run under its own lock and answered
//! from the thread's kept answers after; a range in the heap is never handed
//! over (counted). Buffer objects with `DARNER_OBJECT_DIRECT` are made as
//! any draw makes them: the first upload is queued under `OWNED_SENDS`,
//! which is what that switch's marks are kept by.
//!
//! **Bounds.** Per frame at most [`FRAME_BYTES`] and [`FRAME_COPIES`] copies
//! made; while copies made ahead and not yet fetched by a draw exceed
//! [`IDLE_BYTES_MOST`], nothing more is made (they age out of the account
//! after [`AGE_FRAMES`] frames as "never drawn"; the copies themselves are
//! let go by the copy table's own rules, as any copy).
//!
//! The note table is read under a read lock first, so the recording threads
//! do not wait for each other for a range handed lately; a full table first
//! lets go of its dead notes (no live copy, not handed lately), then is
//! cleared.
//!
//! With the switch off nothing is noted, no worker is started and the draw's
//! fetches are not timed: the path as before.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};

use crate::shadow::Shadow;

/// Whether copies are made ahead (`DARNER_BUFFER_AHEAD`, read once).
#[inline]
pub(crate) fn on() -> bool {
    crate::perf_flags::buffer_ahead()
}

/// A range seen again after this long is handed over again (its copy may
/// have been let go, or the memory given to another buffer).
const REHAND_MS: u128 = 2_000;
/// Ranges noted at most.
const MOST_NOTED: usize = 32_768;
/// Hand-overs queued at most (more are dropped: counted).
const MOST_QUEUED: usize = 4_096;
/// Copies made per frame at most, bytes and count.
const FRAME_BYTES: u64 = 32 << 20;
const FRAME_COPIES: u64 = 32;
/// Bytes of copies made ahead and not fetched yet above which none is made.
const IDLE_BYTES_MOST: u64 = 128 << 20;
/// A copy made ahead and not fetched this many frames is counted never drawn.
const AGE_FRAMES: u64 = 300;
/// A draw-time fetch this long or longer is counted slow, ns.
const SLOW_NS: u64 = 1_000_000;

// ---------------------------------------------------------------- counters

#[derive(Clone, Copy)]
enum C {
    Handed,
    HandedBytes,
    InHeap,
    QueueDrops,
    NotesCleared,
    Made,
    MadeBytes,
    MadeNs,
    FoundMade,
    NoCopy,
    SkipFrame,
    SkipIdle,
    Used,
    NeverAged,
    NeverLetGo,
    SlowFetch,
    SlowFetchNs,
}
const N: usize = C::SlowFetchNs as usize + 1;
static COUNTS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
static MADE_LONGEST: AtomicU64 = AtomicU64::new(0);

#[inline]
fn add(c: C, n: u64) {
    COUNTS[c as usize].fetch_add(n, Relaxed);
}

// ---------------------------------------------------------------- the notes

struct Note {
    end: u64,
    first: Instant,
    /// The copy made or found for it.
    copy: Option<Weak<Shadow>>,
}

impl Note {
    /// Handed less than [`REHAND_MS`] ago.
    fn lately(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.first).as_millis() < REHAND_MS
    }

    /// Worth keeping when the table is full: its copy is alive, or it was
    /// handed lately.
    fn alive(&self, now: Instant) -> bool {
        self.copy.as_ref().is_some_and(|w| w.strong_count() > 0) || self.lately(now)
    }
}

static NOTED: RwLock<BTreeMap<u64, Note>> = RwLock::new(BTreeMap::new());

/// A copy made ahead, until a draw fetches it or it ages.
struct Ahead {
    copy: Weak<Shadow>,
    bytes: u64,
    frame: u64,
}
static AHEAD: Mutex<Option<HashMap<usize, Ahead>>> = Mutex::new(None);
/// Entries in [`AHEAD`] (a draw's fetch takes no lock while it is 0).
static AHEAD_N: AtomicU64 = AtomicU64::new(0);
/// Bytes of copies made ahead and not fetched yet (alive or not, until aged).
static IDLE_BYTES: AtomicU64 = AtomicU64::new(0);

static QUEUE: Mutex<VecDeque<(u64, u64)>> = Mutex::new(VecDeque::new());
static WAKE: Condvar = Condvar::new();

thread_local! {
    /// A fetch on this thread made a copy ([`creating`]).
    static CREATED: Cell<bool> = const { Cell::new(false) };
}

/// `crate::shadow`: the fetch on this thread makes a new copy (read by the
/// worker; one thread-local write, whatever the switch).
#[inline]
pub(crate) fn creating() {
    CREATED.set(true);
}

/// The title wrote a buffer view's record for `[address, address + len)`,
/// left for the draw by its making (call with the switch on).
pub(crate) fn written(address: u64, len: u64) {
    if address == 0 || len == 0 {
        return;
    }
    let Some(end) = address.checked_add(len) else { return };
    let now = Instant::now();
    // Handed lately: told under the read lock.
    if NOTED.read().unwrap_or_else(|e| e.into_inner()).get(&address).is_some_and(|n| n.end == end && n.lately(now)) {
        return;
    }
    {
        let mut noted = NOTED.write().unwrap_or_else(|e| e.into_inner());
        if noted.get(&address).is_some_and(|n| n.end == end && n.lately(now)) {
            return;
        }
        if noted.len() >= MOST_NOTED {
            noted.retain(|_, n| n.alive(now));
            if noted.len() >= MOST_NOTED {
                noted.clear();
                add(C::NotesCleared, 1);
            }
        }
        noted.insert(address, Note { end, first: now, copy: None });
    }
    // The fed graphics heap: its copy is the feed's (module doc).
    if crate::regions::in_graphics_heap(address as usize, end as usize) {
        add(C::InHeap, 1);
        return;
    }
    add(C::Handed, 1);
    add(C::HandedBytes, len);
    start_worker();
    let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if q.len() >= MOST_QUEUED {
        add(C::QueueDrops, 1);
        return;
    }
    q.push_back((address, len));
    drop(q);
    WAKE.notify_one();
}

fn noted_copy(address: u64, copy: &Arc<Shadow>) {
    if let Some(n) = NOTED.write().unwrap_or_else(|e| e.into_inner()).get_mut(&address) {
        n.copy = Some(Arc::downgrade(copy));
    }
}

// ---------------------------------------------------------------- the worker

fn start_worker() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let spawned = std::thread::Builder::new().name("darner-bufahead".into()).spawn(worker);
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "DARNER_BUFFER_AHEAD: the worker was not started (nothing is made ahead)");
        }
    });
}

fn worker() {
    #[cfg(windows)]
    // SAFETY: the calling thread's pseudo handle.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    let mut frame = 0u64;
    let (mut frame_bytes, mut frame_count) = (0u64, 0u64);
    loop {
        let (address, len) = {
            let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(item) = q.pop_front() {
                    break item;
                }
                q = WAKE.wait_timeout(q, Duration::from_millis(500)).map(|r| r.0).unwrap_or_else(|e| e.into_inner().0);
            }
        };
        let now_frame = crate::frame::current();
        if now_frame != frame {
            (frame, frame_bytes, frame_count) = (now_frame, 0, 0);
        }
        age(now_frame);
        if frame_bytes + len > FRAME_BYTES || frame_count >= FRAME_COPIES {
            add(C::SkipFrame, 1);
            continue;
        }
        if IDLE_BYTES.load(Relaxed) > IDLE_BYTES_MOST {
            add(C::SkipIdle, 1);
            continue;
        }
        let began = Instant::now();
        CREATED.set(false);
        let copy = crate::shadow::find(address, len);
        let made = CREATED.get();
        let ns = began.elapsed().as_nanos() as u64;
        let Some(copy) = copy else {
            add(C::NoCopy, 1);
            continue;
        };
        noted_copy(address, &copy);
        if !made {
            add(C::FoundMade, 1);
            continue;
        }
        add(C::Made, 1);
        add(C::MadeBytes, len);
        add(C::MadeNs, ns);
        MADE_LONGEST.fetch_max(ns, Relaxed);
        frame_bytes += len;
        frame_count += 1;
        let mut g = AHEAD.lock().unwrap_or_else(|e| e.into_inner());
        let map = g.get_or_insert_with(HashMap::new);
        let id = Arc::as_ptr(&copy) as usize;
        if map.insert(id, Ahead { copy: Arc::downgrade(&copy), bytes: len, frame: now_frame }).is_none() {
            IDLE_BYTES.fetch_add(len, Relaxed);
        }
        AHEAD_N.store(map.len() as u64, Relaxed);
    }
}

/// Copies made ahead and not fetched for [`AGE_FRAMES`], or let go: out of
/// the account, counted never drawn.
fn age(frame: u64) {
    let mut g = AHEAD.lock().unwrap_or_else(|e| e.into_inner());
    let Some(map) = g.as_mut() else { return };
    map.retain(|_, a| {
        let gone = a.copy.strong_count() == 0;
        let old = frame.saturating_sub(a.frame) > AGE_FRAMES;
        if gone || old {
            add(if gone { C::NeverLetGo } else { C::NeverAged }, 1);
            idle_less(a.bytes);
            return false;
        }
        true
    });
    AHEAD_N.store(map.len() as u64, Relaxed);
}

fn idle_less(bytes: u64) {
    let _ = IDLE_BYTES.fetch_update(Relaxed, Relaxed, |b| Some(b.saturating_sub(bytes)));
}

// ---------------------------------------------------------------- draw-time fetches

/// A draw's fetch of a buffer's copy begins (`Some` with the switch on).
#[inline]
pub(crate) fn fetch_begin() -> Option<Instant> {
    on().then(Instant::now)
}

/// The draw-time fetch begun at `began` found the copy `copy` (its
/// address, [`copy_id`]; 0 none): a copy made ahead is out of the idle
/// account, and a fetch of 1 ms or more is counted.
pub(crate) fn fetch_end(began: Option<Instant>, copy: usize) {
    let Some(began) = began else { return };
    let ns = began.elapsed().as_nanos() as u64;
    if copy != 0 && AHEAD_N.load(Relaxed) != 0 {
        let mut g = AHEAD.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(map) = g.as_mut()
            && let Some(a) = map.remove(&copy)
        {
            add(C::Used, 1);
            idle_less(a.bytes);
            AHEAD_N.store(map.len() as u64, Relaxed);
        }
    }
    if ns >= SLOW_NS {
        add(C::SlowFetch, 1);
        add(C::SlowFetchNs, ns);
    }
}

/// The key of a copy for [`fetch_end`].
#[inline]
pub(crate) fn copy_id(copy: Option<&Arc<Shadow>>) -> usize {
    copy.map_or(0, |c| Arc::as_ptr(c) as usize)
}

// ---------------------------------------------------------------- the line

/// The 5 s line of the frame meter, with the switch on: the counts since
/// the last line.
pub(crate) fn line() {
    if !on() {
        return;
    }
    let c: [u64; N] = COUNTS.each_ref().map(|a| a.swap(0, Relaxed));
    let g = |x: C| c[x as usize];
    let ms = |ns: u64| ns as f64 / 1e6;
    let mb = |b: u64| b as f64 / 1048576.0;
    let (idle_n, idle_b) = AHEAD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or((0, 0), |m| (m.len(), m.values().map(|a| a.bytes).sum::<u64>()));
    tracing::debug!(
        "buffer ahead (DARNER_BUFFER_AHEAD) since the last line: buffer view writes handed over {} ({:.1} MB), in the \
         fed heap (not handed) {}, queue drops {}, notes cleared {}; made ahead {} ({:.1} MB, {:.3} ms, longest {:.3} ms), \
         found made already {}, no copy {}, skipped for the frame cap {} / the idle cap {}; made ahead and drawn {}, never \
         drawn: aged {} / let go {}; not drawn yet now {} ({:.1} MB); draw fetches of 1 ms+ {} ({:.3} ms)",
        g(C::Handed),
        mb(g(C::HandedBytes)),
        g(C::InHeap),
        g(C::QueueDrops),
        g(C::NotesCleared),
        g(C::Made),
        mb(g(C::MadeBytes)),
        ms(g(C::MadeNs)),
        ms(MADE_LONGEST.swap(0, Relaxed)),
        g(C::FoundMade),
        g(C::NoCopy),
        g(C::SkipFrame),
        g(C::SkipIdle),
        g(C::Used),
        g(C::NeverAged),
        g(C::NeverLetGo),
        idle_n,
        mb(idle_b),
        g(C::SlowFetch),
        ms(g(C::SlowFetchNs)),
    );
}

#[cfg(test)]
mod tests {
    use super::{Note, REHAND_MS};
    use std::sync::Weak;
    use std::time::{Duration, Instant};

    #[test]
    fn a_full_table_keeps_only_notes_with_a_live_copy_or_handed_lately() {
        let now = Instant::now();
        let old = now.checked_sub(Duration::from_millis(REHAND_MS as u64 + 1)).unwrap();
        let note = |first, copy| Note { end: 1, first, copy };
        assert!(!note(old, None).alive(now), "old, never made");
        assert!(!note(old, Some(Weak::new())).alive(now), "old, its copy let go");
        assert!(note(now, None).alive(now), "handed lately");
        assert!(note(now, Some(Weak::new())).alive(now), "handed lately, its copy let go");
        assert!(!note(old, None).lately(now));
    }
}
