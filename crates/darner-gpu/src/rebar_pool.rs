//! The title's write-combined heap as card memory the CPU maps
//! (`DARNER_REBAR_POOLS=1`, with ReBAR on; ReBAR stage 3; off by default).
//!
//! Off, nothing here runs: [`asked`] is false, `XMemVirtualAlloc` reserves the
//! heap as before and [`contains`] is one load that finds no pool.
//!
//! On, `XMemVirtualAlloc` asks [`make`] first for the title's write-combined
//! heap (`crate::regions::is_wc_heap`: reserved and committed by one call,
//! 64 MiB to 3 GiB; Darner's census found one, 2.2 GB, never remapped). The
//! pool is a `GPU_UPLOAD` heap (card memory the CPU maps) with one buffer
//! placed over all of it, and the buffer's CPU mapping IS the title's memory:
//! the title writes it where the card reads it. No copy of it is refreshed,
//! compared, sent up, fetched back or write-watched: a title buffer or window
//! wholly in a pool is a buffer placed in the pool's heap
//! (`crate::shadow`, [`place`]).
//!
//! Where the mapping lands: `Map` puts a heap's CPU mapping at the start of the
//! lowest free stretch the system finds (one mapping of up to 3 GiB; 4 GiB is
//! refused). So [`steer`] chooses a stretch of the title's window, holds every
//! OTHER free stretch of the user address space that could take the mapping
//! (`VirtualAlloc(MEM_RESERVE)`; the stretch's own head and tail too, so that
//! the hole is exactly the pool, 2 MiB aligned), makes the heap and maps it,
//! and lets all of them go again, on every path. A mapping that lands
//! elsewhere is undone and the title's heap is reserved as before.
//!
//! What the pool must not be: read by the CPU. A read of such memory is about
//! 1 us a load. The title's CPU reads almost none of it; what Darner's own code
//! reads of it ([`read_title`], from `crate::host`'s one reading routine) goes
//! through the card when it is 4 KiB or more ([`read_via_card`]: the card
//! copies the bytes into READBACK memory, one wait for a batch); smaller reads
//! stay on the CPU and are counted by the line that asked ([`line`]).
//!
//! **Who owns what** (the base's pipeline; CARRY.md has the map):
//! - The registry ([`Registry`]) owns each pool: made by the title's thread
//!   that reserves the heap, under [`Registry::make`]'s steering lock (one
//!   steering at a time) and a slot taken first (at most [`POOLS`]).
//! - A placement ([`Ticket`]) is owned by the host copy it backs
//!   (`crate::shadow`), made by any recording thread; lists hold the copy
//!   until their flight lands, and a copy let go goes through
//!   `crate::host::retire` (after every submission running then).
//! - The title frees a pool (its `VirtualFree`): the ranges are unpublished at
//!   once (no placement is made in it from then on), and the heap and its CPU
//!   mapping are handed to `crate::host::retire`, so they go only after every
//!   submission running then has finished; placements still alive keep the
//!   heap (each holds it) until they go too.
//! - Reads through the card run on copy queues of their own ([`READERS`]),
//!   each with its own fence and a wait per batch; any thread may ask.
//!
//! Every race of that hand-off is caught, counted ([`Race`]) and said in a
//! rate-limited line: a pool freed while submissions run or placements live,
//! freed twice or at an address inside it that is not its base, a pool made
//! while another is being made, asked past the slots, a placement asked while
//! its pool was being freed, a copy placed in a pool freed since asked again,
//! a read through the card that waited for another or ran out of time.
//!
//! Assumptions this relies on (a run that breaks one shows a wrong picture):
//! 1. The title does not rewrite bytes a list it submitted still reads, and
//!    what the card writes there the title reads after the fence it waits on.
//! 2. The CPU's write-combined stores are flushed before the card reads them: a
//!    submission goes through locked instructions and a queue signal after the
//!    title's writes; nothing here adds a fence of its own.
//! 3. The pool's bytes are card memory (counted in `crate::hostmem` as the
//!    copies' card bytes), so the layer's budget sees them as used.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};

use windows::Win32::Graphics::Direct3D12::*;
use windows_sys::Win32::System::Memory as vm;

const K64: usize = 64 << 10;
const MIB: usize = 1 << 20;

/// The least and most bytes of a pool: under the first it is not worth a heap
/// of its own, and the host refuses a mapping of 4 GiB.
pub const LEAST: usize = 64 * MIB;
pub const MOST: usize = 3 << 30;

/// The pools at most (the readers take no lock).
pub(crate) const POOLS: usize = 4;

/// A read of a pool of this many bytes or more goes through the card
/// ([`read_title`]); a smaller one costs less on the CPU than a round trip.
const VIA_CARD_LEAST: usize = 4 << 10;

/// `DARNER_REBAR_POOLS=1` (read once): the title's write-combined heap as card
/// memory the CPU maps, with ReBAR on (F1 > Memory > ReBAR, `DARNER_GPU_UPLOAD`).
/// Anything else, or unset: off.
pub fn asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let raw = std::env::var("DARNER_REBAR_POOLS").ok();
        let on = raw.as_deref().is_some_and(|v| v.trim() == "1");
        if raw.is_some() {
            tracing::info!(on, value = ?raw, "switch DARNER_REBAR_POOLS: the title's write-combined heap as card memory the CPU maps (needs ReBAR on)");
        }
        on
    })
}

/// `DARNER_REBAR_READ_HIGH=1` (read once): the copy queues of [`read_via_card`] at high
/// priority, so that the copy engine serves the round trips ahead of streaming uploads.
fn read_high() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let raw = std::env::var("DARNER_REBAR_READ_HIGH").ok();
        let on = raw.as_deref().is_some_and(|v| v.trim() == "1");
        if raw.is_some() {
            tracing::info!(on, value = ?raw, "switch DARNER_REBAR_READ_HIGH: reads of a ReBAR pool through the card at high priority");
        }
        on
    })
}

/// Whether an `XMemVirtualAlloc` with these arguments (as the title asked them) of `size` bytes is
/// one a pool is made for: the switch on, the title's write-combined heap
/// (`crate::regions::is_wc_heap`), reserved and committed by the call, 64 MiB to 3 GiB.
pub fn wanted(kind: u32, flags: u64, protect: u32, size: usize) -> bool {
    const RESERVE_COMMIT: u32 = 0x2000 | 0x1000;
    asked() && crate::regions::is_wc_heap(kind, flags, protect) && kind & RESERVE_COMMIT == RESERVE_COMMIT && (LEAST..=MOST).contains(&size)
}

// ---------------------------------------------------------------------------
// Races caught.

/// A race, contention or split-ownership case caught at run time: each is
/// counted and said in a line, the first four of a kind and then at every
/// power of two (never every frame).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Race {
    /// A pool was asked for while another thread was making one: it waited for that steering.
    MakeContended,
    /// A pool was asked for with [`POOLS`] live or being made: the heap is reserved as before.
    Exhausted,
    /// A mapping landed over a live pool's range: refused (the system gave the address twice).
    Overlap,
    /// The title freed a pool while submissions ran: its heap and mapping wait for them.
    FreedInFlight,
    /// The title freed a pool while buffers placed in it were alive: they keep its heap.
    FreedWithPlacements,
    /// The title freed a pool's base again.
    FreedTwice,
    /// A release at an address inside a pool that is not its base: refused.
    FreedNotBase,
    /// A decommit of part of a pool: answered as done, nothing decommitted.
    DecommitInPool,
    /// A placement was asked while its pool was being freed (the hand-off): none made.
    GoneBeforePlace,
    /// A copy placed in a pool that was freed since was asked for again: made anew.
    StaleUse,
    /// A read through the card waited for another thread's.
    ReaderContended,
    /// A read through the card did not finish in 10 s: its queue is not used again.
    ReaderBroken,
}

const RACES: usize = Race::ReaderBroken as usize + 1;

const RACE_NAMES: [&str; RACES] = [
    "make contended",
    "exhausted",
    "overlap",
    "freed in flight",
    "freed with placements",
    "freed twice",
    "freed not at the base",
    "decommit in a pool",
    "gone before placement",
    "stale use",
    "reader contended",
    "reader broken",
];

/// Counts one `race` in `counts` and says it (rate limited).
fn caught(counts: &[AtomicU64; RACES], race: Race, detail: impl FnOnce() -> String) -> u64 {
    let n = counts[race as usize].fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 4 || n.is_power_of_two() {
        tracing::warn!(race = RACE_NAMES[race as usize], count = n, "ReBAR pool: {} (DARNER_REBAR_POOLS)", detail());
    }
    n
}

// ---------------------------------------------------------------------------
// The registry: pools, their ranges for readers that take no lock, placements.

/// The ranges of the live pools, `[start, end)`, and their generations, for readers that take no
/// lock. A new one is made and published (and the old one left, about 100 bytes) whenever a pool
/// is made or freed: a handful of times in a run.
struct Ranges {
    n: usize,
    range: [(u64, u64, u64); POOLS],
}

/// What a pool's card memory is, for the registry: a backing whose handle a placement takes.
pub(crate) trait Backing: Send + 'static {
    /// What a placement is made from (a heap, cloned: it holds the heap).
    type Handle;
    fn handle(&self) -> Self::Handle;
}

/// A pool's state that its placements share with the registry.
pub(crate) struct Shared {
    base: usize,
    len: usize,
    /// Never the same for two pools, so that a pool made again at a freed one's address is
    /// told apart from it.
    generation: u64,
    /// False from the moment the title freed it.
    live: AtomicBool,
    /// Buffers placed in it that are alive, and their bytes.
    placements: AtomicU64,
    placed_bytes: AtomicU64,
}

struct Pool<B> {
    shared: Arc<Shared>,
    built: B,
}

/// A pool the title freed, handed to the retirer: its backing goes when this is dropped.
pub(crate) struct Gone<B: Backing> {
    shared: Arc<Shared>,
    built: Option<B>,
    dropped: Arc<AtomicBool>,
}

impl<B: Backing> Drop for Gone<B> {
    fn drop(&mut self) {
        debug_assert!(!self.shared.live.load(Ordering::Acquire), "a pool's backing dropped while it was live");
        drop(self.built.take());
        self.dropped.store(true, Ordering::Release);
    }
}

/// A placement in a pool, owned by what the placed buffer backs: it counts the placement as
/// alive until it is dropped.
pub(crate) struct Ticket {
    shared: Arc<Shared>,
    bytes: u64,
}

impl Ticket {
    /// Whether its pool was freed since it was made (the placement's heap is kept by it, but
    /// the title's memory there is no longer that heap).
    pub(crate) fn stale(&self) -> bool {
        !self.shared.live.load(Ordering::Acquire)
    }

    pub(crate) fn generation(&self) -> u64 {
        self.shared.generation
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let before = self.shared.placements.fetch_sub(1, Ordering::AcqRel);
        // Each ticket counts once and drops once: fewer would be a placement freed twice.
        debug_assert!(before > 0, "a ReBAR pool placement counted out twice");
        if before == 0 {
            self.shared.placements.fetch_add(1, Ordering::AcqRel);
        }
        self.shared.placed_bytes.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

/// Why a placement was not made.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// No live pool holds the range.
    NoPool,
    /// The pool was freed while the placement was being made.
    Gone,
    /// The host made no buffer.
    Host,
}

/// What [`Registry::free`] did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Freed {
    /// A pool began there: unpublished, its backing handed to the retirer (`deferred`: kept for
    /// running work), with `placements` alive at the time.
    Freed { deferred: bool, placements: u64 },
    /// It was a pool's base, freed before.
    Twice,
    /// Inside a pool, not at its base: nothing done.
    NotBase,
    /// No pool's address.
    Unknown,
}

/// Since the start: pools made, missed (not made), freed; buffers placed, their bytes, refused.
const MADE: usize = 0;
const MISSED: usize = 1;
const FREED: usize = 2;
const PLACED: usize = 3;
const PLACED_BYTES: usize = 4;
const REFUSED: usize = 5;

/// The pools, their published ranges and their counts.
pub(crate) struct Registry<B> {
    pools: Mutex<Vec<Pool<B>>>,
    /// Held for the whole of a steering: two at once would hold each other's targets.
    making: Mutex<()>,
    /// Pools live or being made (at most [`POOLS`]).
    slots: AtomicUsize,
    next_generation: AtomicU64,
    /// The bases (and generations) of the last pools freed, to tell a second release apart.
    freed: Mutex<VecDeque<(usize, u64)>>,
    ranges: AtomicPtr<Ranges>,
    stats: [AtomicU64; 6],
    races: [AtomicU64; RACES],
}

/// Gives a slot back unless a pool took it.
struct Slot<'a>(Option<&'a AtomicUsize>);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if let Some(slots) = self.0 {
            slots.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl<B: Backing> Registry<B> {
    pub(crate) const fn new() -> Self {
        Self {
            pools: Mutex::new(Vec::new()),
            making: Mutex::new(()),
            slots: AtomicUsize::new(0),
            next_generation: AtomicU64::new(0),
            freed: Mutex::new(VecDeque::new()),
            ranges: AtomicPtr::new(std::ptr::null_mut()),
            stats: [const { AtomicU64::new(0) }; 6],
            races: [const { AtomicU64::new(0) }; RACES],
        }
    }

    fn pools(&self) -> MutexGuard<'_, Vec<Pool<B>>> {
        self.pools.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ranges(&self) -> Option<&Ranges> {
        // SAFETY: published pointers are leaked boxes, never freed; Acquire pairs with the
        // publisher's Release, so the ranges' bytes are there when the pointer is.
        unsafe { self.ranges.load(Ordering::Acquire).as_ref() }
    }

    /// Publishes the ranges of `pools` (under their lock) to the readers that take no lock.
    fn publish(&self, pools: &[Pool<B>]) {
        debug_assert!(pools.len() <= POOLS, "more pools than slots");
        let mut r = Ranges { n: pools.len().min(POOLS), range: [(0, 0, 0); POOLS] };
        for (slot, pool) in r.range.iter_mut().zip(pools) {
            *slot = (pool.shared.base as u64, (pool.shared.base + pool.shared.len) as u64, pool.shared.generation);
        }
        // No two live pools share a byte.
        debug_assert!(
            (0..r.n).all(|i| (0..r.n).all(|k| i == k || r.range[i].1 <= r.range[k].0 || r.range[k].1 <= r.range[i].0)),
            "published ReBAR pools overlap"
        );
        self.ranges.store(Box::into_raw(Box::new(r)), Ordering::Release);
    }

    pub(crate) fn caught(&self, race: Race, detail: impl FnOnce() -> String) -> u64 {
        caught(&self.races, race, detail)
    }

    #[cfg(test)]
    pub(crate) fn race_count(&self, race: Race) -> u64 {
        self.races[race as usize].load(Ordering::Relaxed)
    }

    /// Whether `[at, at + len)` lies inside one pool. One load, and no pool, when none was made.
    #[inline]
    pub(crate) fn contains(&self, at: u64, len: u64) -> bool {
        let Some(r) = self.ranges() else { return false };
        let Some(end) = at.checked_add(len) else { return false };
        r.range[..r.n].iter().any(|&(s, e, _)| at >= s && end <= e)
    }

    /// Whether `[at, at + len)` shares a byte with a pool (a length of 0 counts as one byte).
    #[inline]
    pub(crate) fn overlaps(&self, at: usize, len: usize) -> bool {
        let Some(r) = self.ranges() else { return false };
        let (at, end) = (at as u64, (at as u64).saturating_add(len.max(1) as u64));
        r.range[..r.n].iter().any(|&(s, e, _)| at < e && s < end)
    }

    /// How many bytes of `[at, at + len)` lie in a pool.
    fn inside(&self, at: usize, len: usize) -> u64 {
        let Some(r) = self.ranges() else { return 0 };
        let (at, end) = (at as u64, (at as u64).saturating_add(len as u64));
        r.range[..r.n].iter().map(|&(s, e, _)| e.min(end).saturating_sub(s.max(at))).sum()
    }

    pub(crate) fn any(&self) -> bool {
        self.ranges().is_some_and(|r| r.n > 0)
    }

    pub(crate) fn is_base(&self, at: usize) -> bool {
        self.ranges().is_some_and(|r| r.range[..r.n].iter().any(|&(s, _, _)| s == at as u64))
    }

    /// Live pools and their bytes, and the buffers placed in them now and their bytes.
    pub(crate) fn live(&self) -> (usize, u64, u64, u64) {
        let pools = self.pools();
        let bytes = pools.iter().map(|p| p.shared.len as u64).sum();
        let placed = pools.iter().map(|p| p.shared.placements.load(Ordering::Relaxed)).sum();
        let placed_bytes = pools.iter().map(|p| p.shared.placed_bytes.load(Ordering::Relaxed)).sum();
        (pools.len(), bytes, placed, placed_bytes)
    }

    pub(crate) fn stat(&self, i: usize) -> u64 {
        self.stats[i].load(Ordering::Relaxed)
    }

    /// A pool of `len` bytes made by `build` (which steers and maps it: its address and backing,
    /// or `None`): its address, or `None` (the caller reserves as before). One steering at a time;
    /// a slot is taken before it, so pools never pass [`POOLS`] however many threads ask.
    pub(crate) fn make(&self, len: usize, build: impl FnOnce() -> Option<(usize, B)>) -> Option<usize> {
        if self.slots.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < POOLS).then_some(n + 1)).is_err() {
            self.stats[MISSED].fetch_add(1, Ordering::Relaxed);
            self.caught(Race::Exhausted, || format!("a pool of {} MB asked with {POOLS} live or being made: reserved as before", len >> 20));
            return None;
        }
        let mut slot = Slot(Some(&self.slots));
        debug_assert!(self.slots.load(Ordering::Acquire) <= POOLS, "ReBAR pool slots past the most");
        let _making = match self.making.try_lock() {
            Ok(held) => held,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => {
                self.caught(Race::MakeContended, || format!("a pool of {} MB asked while another is being made: it waits for that steering", len >> 20));
                self.making.lock().unwrap_or_else(|e| e.into_inner())
            }
        };
        let Some((base, built)) = build() else {
            self.stats[MISSED].fetch_add(1, Ordering::Relaxed);
            return None;
        };
        let mut pools = self.pools();
        if let Some(other) = pools.iter().find(|p| base < p.shared.base + p.shared.len && p.shared.base < base + len) {
            let (other_base, other_len) = (other.shared.base, other.shared.len);
            drop(pools);
            self.stats[MISSED].fetch_add(1, Ordering::Relaxed);
            self.caught(Race::Overlap, || {
                format!("a mapping at {base:#x}+{len:#x} landed over the live pool {other_base:#x}+{other_len:#x}: refused, reserved as before")
            });
            drop(built);
            return None;
        }
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed) + 1;
        let remade = self.freed.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(at, _)| at == base);
        if remade {
            tracing::info!(base = format_args!("{base:#x}"), generation, "ReBAR pool made again at a freed pool's address: its old placements are told apart by generation (DARNER_REBAR_POOLS)");
        }
        let shared = Arc::new(Shared {
            base,
            len,
            generation,
            live: AtomicBool::new(true),
            placements: AtomicU64::new(0),
            placed_bytes: AtomicU64::new(0),
        });
        pools.push(Pool { shared, built });
        // (Published before the caller hands the address on.)
        self.publish(&pools);
        // The slot is the pool's now; [`Registry::free`] gives it back.
        slot.0 = None;
        self.stats[MADE].fetch_add(1, Ordering::Relaxed);
        Some(base)
    }

    /// The title let go of the pool at `at`: its ranges are unpublished at once (no placement is
    /// made in it from now on), and its backing is handed to `retire`, which drops it once the
    /// work running now has finished (`crate::host::retire`). Placements alive keep their own
    /// hold on the backing's heap.
    pub(crate) fn free(&self, at: usize, retire: impl FnOnce(Gone<B>)) -> Freed {
        let mut pools = self.pools();
        let Some(i) = pools.iter().position(|p| p.shared.base == at) else {
            let inside = pools.iter().find(|p| p.shared.base < at && at < p.shared.base + p.shared.len).map(|p| (p.shared.base, p.shared.len));
            drop(pools);
            if let Some((base, len)) = inside {
                self.caught(Race::FreedNotBase, || format!("a release at {at:#x}, inside the pool {base:#x}+{len:#x} and not its base: refused"));
                return Freed::NotBase;
            }
            if self.freed.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(b, _)| b == at) {
                self.caught(Race::FreedTwice, || format!("the pool at {at:#x} released again: nothing to do"));
                return Freed::Twice;
            }
            return Freed::Unknown;
        };
        let pool = pools.remove(i);
        pool.shared.live.store(false, Ordering::Release);
        self.publish(&pools);
        debug_assert!(!self.ranges().is_some_and(|r| r.range[..r.n].iter().any(|&(_, _, g)| g == pool.shared.generation)), "a freed pool still published");
        {
            let mut freed = self.freed.lock().unwrap_or_else(|e| e.into_inner());
            if freed.len() >= 16 {
                freed.pop_front();
            }
            freed.push_back((at, pool.shared.generation));
        }
        drop(pools);
        self.slots.fetch_sub(1, Ordering::AcqRel);
        self.stats[FREED].fetch_add(1, Ordering::Relaxed);
        let Pool { shared, built } = pool;
        let placements = shared.placements.load(Ordering::Acquire);
        if placements > 0 {
            let bytes = shared.placed_bytes.load(Ordering::Relaxed);
            self.caught(Race::FreedWithPlacements, || {
                format!("the pool at {at:#x} freed with {placements} buffers placed in it alive ({} MB): they keep its heap until they go", bytes >> 20)
            });
        }
        let dropped = Arc::new(AtomicBool::new(false));
        retire(Gone { shared, built: Some(built), dropped: dropped.clone() });
        let deferred = !dropped.load(Ordering::Acquire);
        if deferred {
            self.caught(Race::FreedInFlight, || format!("the pool at {at:#x} freed while work that may use it runs: its heap and mapping wait for it"));
        }
        Freed::Freed { deferred, placements }
    }

    /// A placement of `[at, end)` (64 KiB aligned) in the pool that holds it, made by `make` from
    /// the pool's handle and the offset in it, outside the registry's lock. Counted alive before
    /// the lock goes, so a free from then on sees it; checked again after it is made, so one whose
    /// pool was freed meanwhile is refused ([`Race::GoneBeforePlace`]).
    pub(crate) fn place<P>(&self, at: usize, end: usize, make: impl FnOnce(B::Handle, u64) -> Option<P>) -> Result<(P, Ticket), Refused> {
        debug_assert!(at < end && at % K64 == 0 && end % K64 == 0, "a ReBAR pool placement off the 64 KiB grid");
        if !self.contains(at as u64, (end - at) as u64) {
            return Err(Refused::NoPool);
        }
        let bytes = (end - at) as u64;
        let (ticket, handle, offset) = {
            let pools = self.pools();
            let Some(pool) = pools.iter().find(|p| p.shared.base <= at && end <= p.shared.base + p.shared.len) else {
                drop(pools);
                // The look without the lock found it, the lock does not: freed between.
                self.caught(Race::GoneBeforePlace, || format!("{at:#x}+{:#x}: its pool was freed while the placement was asked", end - at));
                return Err(Refused::Gone);
            };
            debug_assert!(pool.shared.live.load(Ordering::Acquire), "a registered ReBAR pool not live");
            pool.shared.placements.fetch_add(1, Ordering::AcqRel);
            pool.shared.placed_bytes.fetch_add(bytes, Ordering::AcqRel);
            (Ticket { shared: pool.shared.clone(), bytes }, pool.built.handle(), (at - pool.shared.base) as u64)
        };
        debug_assert!(offset + bytes <= ticket.shared.len as u64);
        let Some(made) = make(handle, offset) else {
            self.stats[REFUSED].fetch_add(1, Ordering::Relaxed);
            return Err(Refused::Host);
        };
        if ticket.stale() {
            let generation = ticket.generation();
            self.caught(Race::GoneBeforePlace, || format!("{at:#x}+{:#x}: its pool (generation {generation}) was freed while the buffer was made: let go", end - at));
            return Err(Refused::Gone);
        }
        self.stats[PLACED].fetch_add(1, Ordering::Relaxed);
        self.stats[PLACED_BYTES].fetch_add(bytes, Ordering::Relaxed);
        Ok((made, ticket))
    }

}

/// The pool of `pools` (under the registry's lock) that holds `[at, at + len)`.
fn pool_holding<B>(pools: &[Pool<B>], at: usize, len: usize) -> Option<&Pool<B>> {
    pools.iter().find(|p| p.shared.base <= at && at.checked_add(len).is_some_and(|e| e <= p.shared.base + p.shared.len))
}

// ---------------------------------------------------------------------------
// The card's side: the heap, its buffer and mapping.

/// The heap, the buffer over all of it and its CPU mapping; unmapped when dropped (after the work
/// that may use it, `crate::host::retire`).
pub(crate) struct Built {
    heap: ID3D12Heap,
    buffer: ID3D12Resource,
    /// The buffer's host GPU address.
    gpu: u64,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Built {}

impl Drop for Built {
    fn drop(&mut self) {
        // SAFETY: mapped once when it was made.
        unsafe { self.buffer.Unmap(0, None) };
    }
}

impl Backing for Built {
    type Handle = ID3D12Heap;
    fn handle(&self) -> ID3D12Heap {
        self.heap.clone()
    }
}

static REGISTRY: Registry<Built> = Registry::new();

/// Whether `[at, at + len)` lies inside one pool. One load, and no pool, when the switch is off.
#[inline]
pub fn contains(at: u64, len: u64) -> bool {
    REGISTRY.contains(at, len)
}

/// Whether `[at, at + len)` shares a byte with a pool (a length of 0 counts as one byte).
#[inline]
pub fn overlaps(at: usize, len: usize) -> bool {
    REGISTRY.overlaps(at, len)
}

/// Whether any pool is live (one load; false when the switch is off).
#[inline]
pub fn any() -> bool {
    REGISTRY.any()
}

/// Whether a pool begins at `at`.
pub fn is_base(at: usize) -> bool {
    REGISTRY.is_base(at)
}

/// A free stretch of the address space, `[start, end)`, 64 KiB aligned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stretch {
    start: usize,
    end: usize,
}

impl Stretch {
    /// `[start, end)` cut inward to whole 64 KiB, if anything is left.
    fn inward(start: usize, end: usize) -> Option<Stretch> {
        let (start, end) = (start.checked_next_multiple_of(K64)?, end & !(K64 - 1));
        (end > start).then_some(Stretch { start, end })
    }

    fn len(self) -> usize {
        self.end - self.start
    }
}

/// Where a mapping of `size` bytes is to land, and what must be held so that it does.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    /// The first byte, aligned.
    target: usize,
    /// What is to be held (reserved): every free stretch that could take the mapping, but the
    /// target's own hole `[target, target + hole)`, whose head and tail are held too.
    hold: Vec<Stretch>,
}

/// The plan for a mapping of `size` bytes aligned to `align` (at least 2 MiB) from `lowest`, ending
/// by `limit` (exclusive), among the free stretches `free` (in address order): the first stretch
/// that holds it takes it. `None` if none does.
fn plan(free: &[Stretch], lowest: usize, limit: usize, size: usize, align: usize) -> Option<Plan> {
    let align = align.max(2 * MIB).next_power_of_two();
    // (The hole is whole 2 MiB, in case the host rounds a mapping up.)
    let hole = size.next_multiple_of(2 * MIB);
    // Stretches smaller than this cannot take it; the 4 MiB are the host's own rounding, held
    // against.
    let big = size.saturating_sub(4 * MIB).max(K64);
    let (chosen, target) = free.iter().enumerate().find_map(|(i, s)| {
        let at = s.start.max(lowest).checked_next_multiple_of(align)?;
        (at.checked_add(size)? <= limit && at.checked_add(hole)? <= s.end).then_some((i, at))
    })?;
    let mut hold = Vec::new();
    for (i, &s) in free.iter().enumerate() {
        if i == chosen {
            hold.extend((target > s.start).then_some(Stretch { start: s.start, end: target }));
            hold.extend((s.end > target + hole).then_some(Stretch { start: target + hole, end: s.end }));
        } else if s.len() >= big {
            hold.push(s);
        }
    }
    Some(Plan { target, hold })
}

/// The free stretches of `[from, to)`, in address order.
fn walk(from: usize, to: usize) -> Vec<Stretch> {
    let mut free = Vec::new();
    let mut at = from;
    while at < to {
        // SAFETY: plain data, filled by the call.
        let mut info: vm::MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a plain query of our own address space into a sized structure.
        if unsafe { vm::VirtualQuery(at as *const c_void, &mut info, size_of::<vm::MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let base = info.BaseAddress as usize;
        let end = base.saturating_add(info.RegionSize);
        if info.State == vm::MEM_FREE {
            free.extend(Stretch::inward(base.max(from), end.min(to)));
        }
        if end <= at {
            break;
        }
        at = end;
    }
    free
}

/// The first address past the user address space.
fn user_end() -> usize {
    // SAFETY: plain data, filled by the call.
    let mut info: windows_sys::Win32::System::SystemInformation::SYSTEM_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: an out parameter of the right size.
    unsafe { windows_sys::Win32::System::SystemInformation::GetSystemInfo(&mut info) };
    info.lpMaximumApplicationAddress as usize & !(K64 - 1)
}

/// Stretches held by `VirtualAlloc(MEM_RESERVE)`, released when it drops (on every path, a
/// panic too).
struct Held {
    pieces: Vec<Stretch>,
    refused: usize,
}

impl Held {
    fn take(hold: &[Stretch]) -> Held {
        let mut held = Held { pieces: Vec::with_capacity(hold.len()), refused: 0 };
        for &s in hold {
            // SAFETY: free address space of our own as the walk found it; released by the drop.
            let got = unsafe { vm::VirtualAlloc(s.start as *const c_void, s.len(), vm::MEM_RESERVE, vm::PAGE_NOACCESS) };
            if got.is_null() {
                // (Taken by another thread since the walk.)
                held.refused += 1;
            } else {
                held.pieces.push(s);
            }
        }
        held
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        for s in &self.pieces {
            // SAFETY: a reservation of ours.
            unsafe { vm::VirtualFree(s.start as *mut c_void, 0, vm::MEM_RELEASE) };
        }
    }
}

/// Why a steered mapping was not made.
#[derive(Debug)]
enum Missed {
    /// No free stretch of the window holds it.
    NoRoom,
    /// `map` made nothing.
    Refused,
    /// It landed at `at`, not at the target (another thread's allocation took the target).
    Landed { target: usize, at: usize },
}

/// What a steering did: the mapping's address and what `map` gave with it, or why not; and the
/// stretches that were held meanwhile and are let go again.
struct Steered<T> {
    result: Result<(usize, T), Missed>,
    held: Vec<Stretch>,
    refused: usize,
}

/// Calls `map`, which makes a mapping of `size` bytes and returns its address and something that
/// ends it when dropped, with every other stretch that could take it held, so that it lands where
/// [`plan`] chose in `[lowest, highest]` (`highest` is the last address). Holds are released
/// before this returns, on every path; a mapping that did not land at the target is dropped.
fn steer<T>(lowest: usize, highest: usize, size: usize, align: usize, map: impl FnOnce() -> Option<(usize, T)>) -> Steered<T> {
    let free = walk(K64, user_end());
    let Some(plan) = plan(&free, lowest, highest.saturating_add(1), size, align) else {
        return Steered { result: Err(Missed::NoRoom), held: Vec::new(), refused: 0 };
    };
    drop(free);
    // (Nothing below allocates: the PC's allocator and the driver find their memory in the small
    // stretches left free.)
    let held = Held::take(&plan.hold);
    let made = map();
    let (pieces, refused) = (held.pieces.clone(), held.refused);
    drop(held);
    let result = match made {
        None => Err(Missed::Refused),
        Some((at, made)) if at == plan.target => Ok((at, made)),
        Some((at, made)) => {
            drop(made);
            Err(Missed::Landed { target: plan.target, at })
        }
    };
    Steered { result, held: pieces, refused }
}

/// Whether the device has `GPU_UPLOAD` heaps and ReBAR is on (not `DARNER_GPU_UPLOAD=0`).
fn upload_heaps(device: &ID3D12Device) -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| {
        if crate::barcap::forced_off() {
            tracing::info!("ReBAR pool: ReBAR is off (F1 > Memory > ReBAR, DARNER_GPU_UPLOAD=0): the title's heap is reserved as before (DARNER_REBAR_POOLS)");
            return false;
        }
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
        // SAFETY: a plain query into a struct of its size.
        let asked = unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS16, (&raw mut options).cast(), size_of_val(&options) as u32) };
        let has = asked.is_ok() && options.GPUUploadHeapSupported.as_bool();
        if !has {
            tracing::warn!("ReBAR pool: the driver has no GPU upload heaps: the title's heap is reserved as before (DARNER_REBAR_POOLS)");
        }
        has
    })
}

/// A heap of `len` bytes of card memory the CPU maps, a buffer placed over all of it and mapped:
/// its address and the objects.
fn build(device: &ID3D12Device, len: usize) -> Option<(usize, Built)> {
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: len as u64,
        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    if let Err(e) = unsafe { device.CreateHeap(&desc, &mut heap) } {
        tracing::warn!(mb = len >> 20, error = %e, "ReBAR pool: no GPU upload heap of that size (DARNER_REBAR_POOLS)");
        return None;
    }
    let heap = heap?;
    let buffer_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: len as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut buffer: Option<ID3D12Resource> = None;
    // SAFETY: a buffer over the whole of a live heap of its size.
    if let Err(e) = unsafe { device.CreatePlacedResource(&heap, 0, &buffer_desc, D3D12_RESOURCE_STATE_COMMON, None, &mut buffer) } {
        tracing::warn!(mb = len >> 20, error = %e, "ReBAR pool: no buffer over the heap (DARNER_REBAR_POOLS)");
        return None;
    }
    let buffer = buffer?;
    let mut data: *mut c_void = std::ptr::null_mut();
    // SAFETY: a live buffer in a CPU-visible heap; nothing read (an empty read range).
    if let Err(e) = unsafe { buffer.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut data)) } {
        tracing::warn!(mb = len >> 20, error = %e, "ReBAR pool: not mapped (DARNER_REBAR_POOLS)");
        return None;
    }
    // Counted with the copies' card bytes until the heap goes, and kept resident before staging.
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    crate::residency::set_heap(device, &heap, crate::residency::Priority::Elevated);
    crate::host::name(&buffer, || format!("the title's write-combined heap, {} MB of card memory the CPU maps", len >> 20));
    // SAFETY: a live buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    Some((data as usize, Built { heap, buffer, gpu }))
}

/// A pool of `size` bytes (to 64 KiB) in card memory the CPU maps, at an address in
/// `[lowest, highest]` (`highest` the last address) aligned to `align` (2 MiB at least), for the
/// title's reservation: the address, or `None` (the caller reserves as before). Needs the host
/// device (made if it is not yet).
pub fn make(lowest: usize, highest: usize, size: usize, align: usize) -> Option<usize> {
    if !asked() || !(LEAST..=MOST).contains(&size) {
        return None;
    }
    let host = crate::host::host()?;
    if !upload_heaps(&host.device) {
        REGISTRY.stats[MISSED].fetch_add(1, Ordering::Relaxed);
        return None;
    }
    make_on(&host.device, lowest, highest, size, align)
}

/// [`make`] on `device`.
pub(crate) fn make_on(device: &ID3D12Device, lowest: usize, highest: usize, size: usize, align: usize) -> Option<usize> {
    let len = size.next_multiple_of(K64);
    REGISTRY.make(len, || {
        // (`DARNER_GPU_UPLOAD_MB`, for testing: past the budget, the title's heap is reserved as
        // before. Taken here, not in `build`: nothing allocates while `steer` holds the stretches.)
        if !crate::barcap::take(len as u64) {
            return None;
        }
        let started = std::time::Instant::now();
        let steered = steer(lowest, highest, len, align, || build(device, len));
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        match steered.result {
            Ok((base, built)) => {
                crate::barcap::hang(&built.heap, len as u64);
                tracing::info!(
                    start = format_args!("{base:#x}"),
                    mb = len >> 20,
                    gpu = format_args!("{:#x}", built.gpu),
                    held = steered.held.len(),
                    refused = steered.refused,
                    ms,
                    "the title's write-combined heap is card memory the CPU maps: the title writes it where the card reads it, nothing copied or watched (DARNER_REBAR_POOLS)"
                );
                Some((base, built))
            }
            Err(why) => {
                crate::barcap::give_back(len as u64);
                let (target, landed) = match &why {
                    Missed::Landed { target, at } => (*target, *at),
                    _ => (0, 0),
                };
                tracing::warn!(
                    mb = len >> 20,
                    ?why,
                    target = format_args!("{target:#x}"),
                    landed = format_args!("{landed:#x}"),
                    held = steered.held.len(),
                    refused = steered.refused,
                    ms,
                    "ReBAR pool not made: the title's heap is reserved as before (DARNER_REBAR_POOLS)"
                );
                None
            }
        }
    })
}

/// The title let go of the pool at `at` (its `VirtualFree`, `darner_hle` xmem): the ranges go at
/// once, the mapping and heap once the submissions running now have finished
/// (`crate::host::retire`). False if no pool begins there (a second release, or one inside a
/// pool: counted).
pub fn free(at: usize) -> bool {
    match REGISTRY.free(at, crate::host::retire) {
        Freed::Freed { deferred, placements } => {
            tracing::info!(start = format_args!("{at:#x}"), deferred, placements, "the title freed its heap in card memory (DARNER_REBAR_POOLS)");
            true
        }
        Freed::Twice | Freed::NotBase | Freed::Unknown => false,
    }
}

/// The title decommits `[at, at + len)` of a pool: the memory is not the system's to decommit, so
/// nothing is done and the title is told it was (counted). False if it is not a pool's.
pub fn decommit(at: usize, len: usize) -> bool {
    if !REGISTRY.overlaps(at, len) {
        return false;
    }
    REGISTRY.caught(Race::DecommitInPool, || format!("the title decommits {at:#x}+{len:#x} of a pool in card memory: left as it is"));
    true
}

/// The title's `VirtualFree` of `[at, at + size)` (`release`: `MEM_RELEASE`, `decommit`:
/// `MEM_DECOMMIT`), when it is the pools' business: what to answer (`true` done). A release of a
/// pool's base frees it ([`free`]); a second release of a freed pool's base, or a release inside a
/// pool, fails without reaching the host (the address may still be the old pool's mapping, kept
/// for running work); a decommit in a pool is answered as done ([`decommit`]). Each odd case is
/// counted. `None`: not a pool's, the host's call as before (always with the switch off).
pub fn title_free(at: usize, size: usize, release: bool, decommit_asked: bool) -> Option<bool> {
    if !asked() {
        return None;
    }
    if release && size == 0 {
        return match REGISTRY.free(at, crate::host::retire) {
            Freed::Freed { deferred, placements } => {
                tracing::info!(start = format_args!("{at:#x}"), deferred, placements, "the title freed its heap in card memory (DARNER_REBAR_POOLS)");
                Some(true)
            }
            Freed::Twice | Freed::NotBase => Some(false),
            Freed::Unknown => None,
        };
    }
    if !REGISTRY.overlaps(at, size) {
        return None;
    }
    if decommit_asked {
        return Some(decommit(at, size));
    }
    if release {
        REGISTRY.caught(Race::FreedNotBase, || format!("a release of {at:#x}+{size:#x} in a pool, not of its base: refused"));
        return Some(false);
    }
    None
}

/// A buffer placed in the pool that holds title memory `[at, end)` (64 KiB aligned): the card
/// reads and writes the pool's bytes where the title has them. The ticket counts it as alive
/// until it is dropped. `None` if no pool holds it, its pool was freed meanwhile, or the host made
/// no buffer (counted).
pub(crate) fn place(at: usize, end: usize) -> Option<(ID3D12Resource, Ticket)> {
    let host = crate::host::host()?;
    REGISTRY.place(at, end, |heap, offset| host.owned_title_buffer((end - at) as u64, Some((&heap, offset)))).ok()
}

/// A copy placed in a pool that was freed since was asked for again (`crate::shadow`): it is made
/// anew. Counted.
pub(crate) fn stale_use(start: u64, len: u64, generation: u64) {
    REGISTRY.caught(Race::StaleUse, || format!("a copy of {start:#x}+{len:#x} placed in the freed pool of generation {generation} asked again: made anew"));
}

// ---------------------------------------------------------------------------
// Reads through the card.

/// A queue of ours that copies pool bytes into READBACK memory ([`read_via_card`]).
struct Reader {
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    /// The event of `fence`, as a handle number.
    event: usize,
    done: u64,
    ring: Option<Ring>,
    /// A wait ran out: the card may still be copying into the ring, which is not used again.
    broken: bool,
}

// SAFETY: D3D12 objects are free-threaded; the event is a handle number.
unsafe impl Send for Reader {}

impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: our event.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(self.event as *mut c_void));
        }
    }
}

/// READBACK memory, mapped for good, that the card copies pool bytes into.
struct Ring {
    buffer: ID3D12Resource,
    cap: usize,
    data: usize,
}

impl Ring {
    fn new(device: &ID3D12Device, cap: usize) -> Option<Ring> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: cap as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut buffer: Option<ID3D12Resource> = None;
        // SAFETY: plain creation.
        unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut buffer) }.ok()?;
        let buffer = buffer?;
        crate::hostmem::committed(crate::hostmem::Pool::ReadBack, &heap, &buffer);
        let mut data: *mut c_void = std::ptr::null_mut();
        // SAFETY: a live read-back buffer, mapped until it is dropped.
        unsafe { buffer.Map(0, None, Some(&mut data)) }.ok()?;
        Some(Ring { buffer, cap, data: data as usize })
    }
}

impl Drop for Ring {
    fn drop(&mut self) {
        // SAFETY: mapped once when it was made.
        unsafe { self.buffer.Unmap(0, None) };
    }
}

impl Reader {
    fn new(device: &ID3D12Device) -> windows::core::Result<Reader> {
        // SAFETY: plain creation of objects of our own: a copy queue (the card's copy engine: it
        // does not wait behind the title's lists on the graphics engine).
        unsafe {
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_COPY,
                // `DARNER_REBAR_READ_HIGH=1`: high priority, so the copy engine serves these round
                // trips ahead of streaming uploads.
                Priority: if read_high() { D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0 } else { 0 },
                ..Default::default()
            })?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)?;
            crate::host::dred_name(&list, "darner rebar copy");
            list.Close()?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let event = windows::Win32::System::Threading::CreateEventW(None, false, false, None)?;
            Ok(Reader { queue, allocator, list, fence, event: event.0 as usize, done: 0, ring: None, broken: false })
        }
    }
}

/// The readers: one thread at a time on each; a thread takes the first free one, and waits for
/// one ([`Race::ReaderContended`]) only when all are busy.
static READERS: [Mutex<Option<Reader>>; 2] = [const { Mutex::new(None) }; 2];

/// The most bytes one round trip of [`read_via_card`] takes (a read of more goes in several), and
/// the most of one copy.
const RING_MOST: usize = 64 * MIB;
const PIECE_MOST: usize = 16 * MIB;

/// Since the last line: calls of [`read_via_card`] (round trips), reads, bytes, microseconds.
static VIA: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The device a buffer was made on.
fn device_of(buffer: &ID3D12Resource) -> Option<ID3D12Device> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: a live buffer; the out pointer is ours.
    unsafe { buffer.GetDevice(&mut device) }.ok()?;
    device
}

/// The bytes of a pool the card copies for a read of `len` bytes at `off`: from `off` rounded down
/// to 4 (the copy's own unit) for as many bytes, rounded up to 4; each is placed at a multiple of 16
/// in the ring.
fn rounded(off: usize, len: usize) -> (usize, usize) {
    let from = off & !3;
    (from, (off + len).next_multiple_of(4) - from)
}

/// A free reader, or the first one waited for (counted).
fn reader() -> MutexGuard<'static, Option<Reader>> {
    for slot in &READERS {
        match slot.try_lock() {
            Ok(guard) => return guard,
            Err(TryLockError::Poisoned(e)) => return e.into_inner(),
            Err(TryLockError::WouldBlock) => {}
        }
    }
    REGISTRY.caught(Race::ReaderContended, || format!("a read of a pool through the card waited: all {} readers busy", READERS.len()));
    READERS[0].lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads `(src, len, dst)`, each of title memory wholly in a pool, into `dst` through the card:
/// one command list copies each from the pool's whole buffer into READBACK memory, one wait for
/// the lot (more only for more than 64 MiB), then each piece is copied to its `dst`. The CPU never
/// reads the pool. It reads what the title's CPU wrote, as a CPU read would; it does not wait for
/// work of ours that writes the pool, which is what the CPU read assumes too. False, with nothing
/// promised about any `dst`, if some read is not wholly in a pool or the card could not do it:
/// the caller reads on the CPU then.
///
/// # Safety
/// Each `dst` is writable for its `len` bytes and not touched by anything else meanwhile.
pub(crate) unsafe fn read_via_card(reads: &[(usize, usize, *mut u8)]) -> bool {
    // Pieces: (buffer, offset in it, bytes, dst), cut at PIECE_MOST. Each holds the pool's buffer,
    // so a pool freed meanwhile keeps its card memory until the copies are done.
    let mut pieces: Vec<(ID3D12Resource, usize, usize, *mut u8)> = Vec::with_capacity(reads.len());
    {
        let pools = REGISTRY.pools();
        for &(src, len, dst) in reads {
            if len == 0 {
                continue;
            }
            let Some(pool) = pool_holding(&pools, src, len) else {
                return false;
            };
            let mut done = 0;
            while done < len {
                let n = (len - done).min(PIECE_MOST);
                // SAFETY: inside `dst`'s `len` bytes, by the caller's word.
                pieces.push((pool.built.buffer.clone(), src - pool.shared.base + done, n, unsafe { dst.add(done) }));
                done += n;
            }
        }
    }
    if pieces.is_empty() {
        return true;
    }
    let started = std::time::Instant::now();
    let mut guard = reader();
    if guard.is_none() {
        let Some(device) = device_of(&pieces[0].0) else { return false };
        match Reader::new(&device) {
            Ok(reader) => *guard = Some(reader),
            Err(e) => {
                tracing::warn!(error = %e, "ReBAR pool: no copy queue to read the pool through the card (DARNER_REBAR_POOLS)");
                return false;
            }
        }
    }
    let Some(reader) = guard.as_mut().filter(|r| !r.broken) else { return false };
    let mut at = 0;
    while at < pieces.len() {
        let mut end = at;
        let mut total = 0usize;
        while end < pieces.len() {
            let (_, off, len, _) = &pieces[end];
            let (_, n) = rounded(*off, *len);
            if end > at && total + n.next_multiple_of(16) > RING_MOST {
                break;
            }
            total += n.next_multiple_of(16);
            end += 1;
        }
        let group = &pieces[at..end];
        if reader.ring.as_ref().is_none_or(|r| r.cap < total) {
            // (Nothing is in flight: every call waits for its own copies.)
            reader.ring = None;
            let Some(device) = device_of(&group[0].0) else { return false };
            let Some(ring) = Ring::new(&device, total.next_power_of_two().max(MIB)) else {
                tracing::warn!(mb = total >> 20, "ReBAR pool: no read-back memory to read the pool through the card (DARNER_REBAR_POOLS)");
                return false;
            };
            reader.ring = Some(ring);
        }
        let ring = reader.ring.as_ref().expect("a ring");
        // SAFETY: our allocator and list, one thread at a time (the reader's lock), the card done
        // with them (every call waits); the buffers are live and the ranges inside them and the ring.
        let ok = unsafe {
            reader.allocator.Reset().is_ok()
                && reader.list.Reset(&reader.allocator, None).is_ok()
                && {
                    let mut place = 0u64;
                    for (buffer, off, len, _) in group {
                        let (from, n) = rounded(*off, *len);
                        reader.list.CopyBufferRegion(&ring.buffer, place, buffer, from as u64, n as u64);
                        place += (n as u64).next_multiple_of(16);
                    }
                    true
                }
                && reader.list.Close().is_ok()
                && {
                    use windows::core::Interface;
                    match reader.list.cast::<ID3D12CommandList>() {
                        Ok(list) => {
                            reader.queue.ExecuteCommandLists(&[Some(list)]);
                            reader.done += 1;
                            reader.queue.Signal(&reader.fence, reader.done).is_ok()
                                && reader.fence.SetEventOnCompletion(reader.done, windows::Win32::Foundation::HANDLE(reader.event as *mut c_void)).is_ok()
                        }
                        Err(_) => false,
                    }
                }
        };
        if !ok {
            reader.broken = true;
            tracing::warn!("ReBAR pool: the card's copy of pool bytes failed to start: reads of the pool go on the CPU (DARNER_REBAR_POOLS)");
            return false;
        }
        // SAFETY: our event, set by the fence.
        let waited = unsafe { windows::Win32::System::Threading::WaitForSingleObject(windows::Win32::Foundation::HANDLE(reader.event as *mut c_void), 10_000) };
        if waited.0 != 0 {
            reader.broken = true;
            REGISTRY.caught(Race::ReaderBroken, || "the card did not finish copying pool bytes in 10 s: that reader is not used again, reads go on the CPU".to_owned());
            return false;
        }
        let mut place = 0usize;
        for (_, off, len, dst) in group {
            let (from, n) = rounded(*off, *len);
            // SAFETY: the ring holds the copied bytes at `place`; `dst` is the caller's for `len`.
            unsafe { std::ptr::copy_nonoverlapping((ring.data + place + (off - from)) as *const u8, *dst, *len) };
            place += n.next_multiple_of(16);
        }
        at = end;
    }
    VIA[0].fetch_add(1, Ordering::Relaxed);
    VIA[1].fetch_add(reads.len() as u64, Ordering::Relaxed);
    VIA[2].fetch_add(reads.iter().map(|r| r.1 as u64).sum(), Ordering::Relaxed);
    VIA[3].fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
    true
}

// ---------------------------------------------------------------------------
// What Darner's CPU reads and writes of the pools.

/// Reads of pool memory on the CPU by the source line that asked (through `#[track_caller]`
/// callers): slots claimed by a compare-exchange on the location's address, never freed.
const SITES: usize = 64;
static SITE_KEY: [AtomicUsize; SITES] = [const { AtomicUsize::new(0) }; SITES];
static SITE_STATS: [[AtomicU64; 2]; SITES] = [const { [const { AtomicU64::new(0) }; 2] }; SITES];
/// Since the last line: reads on the CPU (calls, bytes); copies of ours into the pools.
static CPU_READS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static WRITES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn by_site(site: &'static std::panic::Location<'static>, bytes: u64) {
    let key = site as *const _ as usize;
    let start = (key >> 3) % SITES;
    for k in 0..SITES {
        let i = (start + k) % SITES;
        let now = SITE_KEY[i].load(Ordering::Relaxed);
        if now == key
            || now == 0 && SITE_KEY[i].compare_exchange(0, key, Ordering::Relaxed, Ordering::Relaxed).map_or_else(|v| v == key, |_| true)
        {
            SITE_STATS[i][0].fetch_add(1, Ordering::Relaxed);
            SITE_STATS[i][1].fetch_add(bytes, Ordering::Relaxed);
            return;
        }
    }
}

/// The sites that read most since the last line, by bytes.
fn top_sites(frames: f64) -> String {
    let mut rows: Vec<(u64, u64, String)> = (0..SITES)
        .filter_map(|i| {
            let key = SITE_KEY[i].load(Ordering::Relaxed);
            let calls = SITE_STATS[i][0].swap(0, Ordering::Relaxed);
            let bytes = SITE_STATS[i][1].swap(0, Ordering::Relaxed);
            // SAFETY: keys are addresses of `&'static Location`s stored by `by_site`.
            let site = (key != 0 && bytes != 0).then(|| unsafe { &*(key as *const std::panic::Location<'static>) })?;
            Some((bytes, calls, format!("{}:{}", site.file().rsplit(['\\', '/']).next().unwrap_or(""), site.line())))
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    rows.iter()
        .take(6)
        .map(|(b, c, s)| format!("{s} {:.1} calls {:.1} KB", *c as f64 / frames, *b as f64 / frames / 1024.0))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Darner's CPU reads `len` bytes of title memory at `at` into `dst`, memory of ours
/// (`crate::host`'s reading routine): with any of it in a pool, a read wholly in one of
/// [`VIA_CARD_LEAST`] or more is done through the card (`Some(true)`); anything else is counted
/// by the line asking and left to the CPU (`None`). One load when no pool is live.
///
/// # Safety
/// `dst` is writable for `len` bytes and not touched by anything else meanwhile.
#[inline]
#[track_caller]
pub(crate) unsafe fn read_title(at: usize, dst: *mut u8, len: usize) -> Option<bool> {
    if !REGISTRY.any() {
        return None;
    }
    let bytes = REGISTRY.inside(at, len);
    if bytes == 0 {
        return None;
    }
    // SAFETY: the caller's word on `dst`.
    if len >= VIA_CARD_LEAST && REGISTRY.contains(at as u64, len as u64) && unsafe { read_via_card(&[(at, len, dst)]) } {
        return Some(true);
    }
    CPU_READS[0].fetch_add(1, Ordering::Relaxed);
    CPU_READS[1].fetch_add(bytes, Ordering::Relaxed);
    by_site(std::panic::Location::caller(), bytes);
    None
}

/// A copy of ours wrote `len` bytes at `at` (writes are fine: counted).
#[inline]
pub(crate) fn wrote(at: usize, len: usize) {
    if !REGISTRY.any() {
        return;
    }
    let bytes = REGISTRY.inside(at, len);
    if bytes != 0 {
        WRITES[0].fetch_add(1, Ordering::Relaxed);
        WRITES[1].fetch_add(bytes, Ordering::Relaxed);
    }
}

/// Beside the memory line (at most once a minute, from `crate::host`'s frame-rate line): the pools, what is placed in them, what
/// Darner's CPU read of them per frame and by which line, the reads through the card, and the
/// races caught since the start. Nothing when no pool was ever asked for.
pub(crate) fn line() {
    if !asked() || REGISTRY.stat(MADE) + REGISTRY.stat(MISSED) == 0 {
        return;
    }
    // At most once a minute (the frame-rate line that calls this comes more often).
    const EVERY_MS: u64 = 60_000;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now_ms = crate::host::now_ms();
    let next = NEXT.load(Ordering::Relaxed);
    if now_ms < next || NEXT.compare_exchange(next, now_ms + EVERY_MS, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    static LAST_FRAME: AtomicU64 = AtomicU64::new(0);
    let now = crate::frame::current();
    let frames = now.saturating_sub(LAST_FRAME.swap(now, Ordering::Relaxed)).max(1) as f64;
    let (live, bytes, placed, placed_bytes) = REGISTRY.live();
    let via: Vec<f64> = VIA.iter().map(|s| s.swap(0, Ordering::Relaxed) as f64 / frames).collect();
    let cpu = (CPU_READS[0].swap(0, Ordering::Relaxed) as f64 / frames, CPU_READS[1].swap(0, Ordering::Relaxed) as f64 / frames / 1024.0);
    let put = (WRITES[0].swap(0, Ordering::Relaxed) as f64 / frames, WRITES[1].swap(0, Ordering::Relaxed) as f64 / frames / 1024.0);
    let races: Vec<String> = (0..RACES)
        .filter_map(|i| {
            let n = REGISTRY.races[i].load(Ordering::Relaxed);
            (n != 0).then(|| format!("{} {n}", RACE_NAMES[i]))
        })
        .collect();
    tracing::info!(
        "ReBAR pools (DARNER_REBAR_POOLS=1): {live} live ({} MB), {placed} buffers placed in them now ({} MB); since the start {} made, {} missed, {} freed, \
         {} placed ({} MB), {} refused; races caught since the start: {}",
        bytes >> 20,
        placed_bytes >> 20,
        REGISTRY.stat(MADE),
        REGISTRY.stat(MISSED),
        REGISTRY.stat(FREED),
        REGISTRY.stat(PLACED),
        REGISTRY.stat(PLACED_BYTES) >> 20,
        REGISTRY.stat(REFUSED),
        if races.is_empty() { "none".to_owned() } else { races.join(", ") },
    );
    tracing::info!(
        "ReBAR pools (DARNER_REBAR_POOLS=1): per frame, read through the card instead of by the CPU: {:.2} round trips, {:.1} reads, {:.1} KB, {:.2} ms; \
         read by the CPU: {:.1} calls, {:.1} KB (by the line asking: {}); copies of ours into them: {:.1} ({:.1} KB)",
        via[0],
        via[1],
        via[2] / 1024.0,
        via[3] / 1000.0,
        cpu.0,
        cpu.1,
        top_sites(frames),
        put.0,
        put.1,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(start: usize, end: usize) -> Stretch {
        Stretch { start, end }
    }

    const G: usize = 1 << 30;

    /// The first stretch that holds the pool takes it, at an aligned start; every other stretch big
    /// enough is held, the small ones are left, and the target's head and tail are held so that the
    /// hole is the pool.
    #[test]
    fn the_plan_holds_every_other_stretch_that_could_take_it() {
        let free = [s(0x1_0000, 0x1000_0000), s(4 * G + 0x3_0000, 8 * G), s(10 * G, 14 * G), s(20 * G, 20 * G + 256 * MIB)];
        let p = plan(&free, 4 * G, 1 << 40, G, 0).unwrap();
        assert_eq!(p.target, 4 * G + 2 * MIB);
        assert_eq!(p.hold, vec![s(4 * G + 0x3_0000, 4 * G + 2 * MIB), s(5 * G + 2 * MIB, 8 * G), s(10 * G, 14 * G)]);
    }

    #[test]
    fn the_plan_aligns_and_ends_inside_the_window() {
        let free = [s(0x1_0000, 3 * G), s(5 * G + 0x1_0000, 9 * G)];
        let p = plan(&free, 0x1_0000, 1 << 40, G, 256 * MIB).unwrap();
        assert_eq!(p.target, 256 * MIB);
        let p = plan(&free, 2 * G, 1 << 40, G, 256 * MIB).unwrap();
        assert_eq!(p.target, 2 * G);
        assert_eq!(p.hold, vec![s(0x1_0000, 2 * G), s(5 * G + 0x1_0000, 9 * G)]);
        assert!(plan(&free, 2 * G, 2 * G + G / 2, G, 0).is_none());
        assert!(plan(&[s(0x1_0000, G / 2)], 0, 1 << 40, G, 0).is_none());
    }

    #[test]
    fn the_hole_is_the_pool_and_its_alignment_whole() {
        let free = [s(6 * G, 10 * G)];
        let p = plan(&free, 0, 1 << 40, 100 * MIB + 5 * K64, 0).unwrap();
        assert_eq!(p.target, 6 * G);
        let hole = (100 * MIB + 5 * K64).next_multiple_of(2 * MIB);
        assert_eq!(p.hold, vec![s(6 * G + hole, 10 * G)]);
    }

    #[test]
    fn stretches_are_cut_inward_to_64_kib() {
        assert_eq!(Stretch::inward(0x1000, 0x30000), Some(s(0x1_0000, 0x3_0000)));
        assert_eq!(Stretch::inward(0x1_0000, 0x1_8000), None);
        assert_eq!(Stretch::inward(0x1_0000, 0x2_0000), Some(s(0x1_0000, 0x2_0000)));
    }

    /// The card's copy covers a read, rounded out to 4 bytes either side.
    #[test]
    fn a_read_is_rounded_out_to_whole_dwords() {
        assert_eq!(rounded(0, 4), (0, 4));
        assert_eq!(rounded(1, 1), (0, 4));
        assert_eq!(rounded(3, 2), (0, 8));
        assert_eq!(rounded(7, 9), (4, 12));
        assert_eq!(rounded(8, 0), (8, 0));
        for off in 0..9usize {
            for len in 1..9usize {
                let (from, n) = rounded(off, len);
                assert!(from <= off && off + len <= from + n && from % 4 == 0 && n % 4 == 0 && off - from < 4 && from + n - (off + len) < 4);
            }
        }
    }

    /// Reads through the card with nothing to read from are refused (the caller reads on the CPU).
    #[test]
    fn a_read_outside_any_pool_is_refused() {
        let mut out = [0u8; 8];
        // SAFETY: `out` is ours.
        assert!(!unsafe { read_via_card(&[(0x1000_0000, 8, out.as_mut_ptr())]) });
        // SAFETY: nothing to write.
        assert!(unsafe { read_via_card(&[]) });
        // SAFETY: nothing is written.
        assert!(unsafe { read_via_card(&[(0x1000_0000, 0, out.as_mut_ptr())]) });
        // SAFETY: `out` is ours; no pool, so not even counted.
        assert_eq!(unsafe { read_title(0x1000_0000, out.as_mut_ptr(), 8) }, None);
    }

    /// Off (the default): no pool is wanted for any reservation, and every look finds none.
    #[test]
    fn off_by_default_nothing_is_wanted_or_found() {
        if std::env::var_os("DARNER_REBAR_POOLS").is_some() {
            return;
        }
        assert!(!asked());
        // The title's write-combined heap's own arguments.
        assert!(!wanted(0x2000_3000, 0x283, 0x2404, 2200 * MIB));
        assert!(make(4 * G, (1 << 40) - 1, 2200 * MIB, 2 * MIB).is_none());
        assert!(!contains(0xd_8040_0000, 1) && !overlaps(0xd_8040_0000, 1) && !any() && !is_base(0xd_8040_0000));
        assert!(!free(0xd_8040_0000) && !decommit(0xd_8040_0000, K64));
        // The title's releases go to the host as before.
        assert_eq!(title_free(0xd_8040_0000, 0, true, false), None);
        assert_eq!(title_free(0xd_8040_0000, K64, false, true), None);
        // SAFETY: nothing is written: no pool.
        assert_eq!(unsafe { read_title(0xd_8040_0000, std::ptr::null_mut(), 1 << 20) }, None);
    }

    /// Ranges that wrap or lie outside are no pool's.
    #[test]
    fn no_pool_holds_what_wraps() {
        assert!(!contains(u64::MAX, 2));
        assert!(!contains(0x1000, u64::MAX));
    }

    // -- The registry's ownership rules, on a backing that counts its drops.

    /// A backing that says when it goes; its handle holds it, as a placed buffer holds its heap.
    struct Fake {
        heap: Arc<FakeHeap>,
    }

    struct FakeHeap {
        gone: Arc<AtomicU64>,
    }

    impl Drop for FakeHeap {
        fn drop(&mut self) {
            self.gone.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Backing for Fake {
        type Handle = Arc<FakeHeap>;
        fn handle(&self) -> Arc<FakeHeap> {
            self.heap.clone()
        }
    }

    fn fake(gone: &Arc<AtomicU64>) -> Fake {
        Fake { heap: Arc::new(FakeHeap { gone: gone.clone() }) }
    }

    /// Two host queues, each with a fence: a retirer that keeps what it is handed until both
    /// queues have passed the values signalled when it was handed over (as the base's
    /// `host::retire` keeps an object until every submission running then has finished, on
    /// either queue).
    struct Queues {
        signalled: [AtomicU64; 2],
        completed: [AtomicU64; 2],
        graves: Mutex<Vec<([u64; 2], Box<dyn std::any::Any + Send>)>>,
    }

    impl Queues {
        fn new() -> Self {
            Queues { signalled: [AtomicU64::new(0), AtomicU64::new(0)], completed: [AtomicU64::new(0), AtomicU64::new(0)], graves: Mutex::new(Vec::new()) }
        }

        /// Work sent to `queue`: the fence value it signals.
        fn send(&self, queue: usize) -> u64 {
            self.signalled[queue].fetch_add(1, Ordering::SeqCst) + 1
        }

        /// `queue`'s fence reached `value`: what waited for it goes.
        fn complete(&self, queue: usize, value: u64) {
            self.completed[queue].fetch_max(value, Ordering::SeqCst);
            let done: Vec<_> = {
                let mut graves = self.graves.lock().unwrap();
                let (done, keep) = std::mem::take(&mut *graves)
                    .into_iter()
                    .partition(|(marks, _)| (0..2).all(|q| self.completed[q].load(Ordering::SeqCst) >= marks[q]));
                *graves = keep;
                done
            };
            drop(done);
        }

        fn retire<T: Send + 'static>(&self, object: T) {
            let marks = [0, 1].map(|q| self.signalled[q].load(Ordering::SeqCst));
            if (0..2).all(|q| self.completed[q].load(Ordering::SeqCst) >= marks[q]) {
                drop(object);
            } else {
                self.graves.lock().unwrap().push((marks, Box::new(object)));
            }
        }
    }

    /// Cross-queue ownership: a pool's buffer placed and used on queue 0, then on queue 1; the title
    /// frees the pool while both run. The ranges go at once (no new placement), but the backing goes
    /// only once BOTH queues' fences have passed and the placement is let go; the free is counted as
    /// in flight and with placements alive.
    #[test]
    fn a_pool_freed_on_one_queue_waits_for_the_other_queues_fence() {
        let reg: Registry<Fake> = Registry::new();
        let gone = Arc::new(AtomicU64::new(0));
        let queues = Queues::new();
        let base = reg.make(64 * MIB, || Some((0x40_0000_0000, fake(&gone)))).unwrap();
        // Placed for queue 0's work; its handle holds the heap.
        let (heap, ticket) = reg.place(base + K64, base + 3 * K64, |h, off| Some((h, off))).unwrap();
        assert_eq!(heap.1, K64 as u64);
        let on_graphics = queues.send(0);
        let on_compute = queues.send(1);
        // Freed while both queues run.
        let freed = reg.free(base, |g| queues.retire(g));
        assert_eq!(freed, Freed::Freed { deferred: true, placements: 1 });
        assert_eq!(reg.race_count(Race::FreedInFlight), 1);
        assert_eq!(reg.race_count(Race::FreedWithPlacements), 1);
        // Unpublished at once: no look finds it, no placement is made in it.
        assert!(!reg.contains(base as u64, 1) && !reg.any() && !reg.is_base(base));
        assert_eq!(reg.place(base, base + K64, |h, o| Some((h, o))).err(), Some(Refused::NoPool));
        assert!(ticket.stale());
        // Queue 0 done: queue 1 is not, nothing goes.
        queues.complete(0, on_graphics);
        assert_eq!(gone.load(Ordering::SeqCst), 0);
        // Queue 1 done: the pool's own hold goes, the placement's stays.
        queues.complete(1, on_compute);
        assert_eq!(gone.load(Ordering::SeqCst), 0, "the placement still holds the heap");
        drop((heap, ticket));
        assert_eq!(gone.load(Ordering::SeqCst), 1, "the heap goes with the last holder");
        // Freed again: caught as twice, nothing done.
        assert_eq!(reg.free(base, |g| queues.retire(g)), Freed::Twice);
        assert_eq!(reg.race_count(Race::FreedTwice), 1);
    }

    /// The caught cases one by one: a release inside a pool, a decommit-like overlap, the slots
    /// exhausted, a mapping over a live pool, a placement whose pool goes while it is made, a free
    /// with nothing running (not deferred).
    #[test]
    fn every_caught_case_is_counted() {
        let reg: Registry<Fake> = Registry::new();
        let gone = Arc::new(AtomicU64::new(0));
        let queues = Queues::new();
        let bases: Vec<usize> = (0..POOLS).map(|i| reg.make(64 * MIB, || Some((0x100_0000_0000 + i * G, fake(&gone)))).unwrap()).collect();
        // A fifth: exhausted, its build never called.
        assert!(reg.make(64 * MIB, || panic!("built past the slots")).is_none());
        assert_eq!(reg.race_count(Race::Exhausted), 1);
        // Released inside, not at the base.
        assert_eq!(reg.free(bases[0] + K64, |g| queues.retire(g)), Freed::NotBase);
        assert_eq!(reg.race_count(Race::FreedNotBase), 1);
        assert!(reg.is_base(bases[0]));
        // Not ours at all.
        assert_eq!(reg.free(0x1234_0000, |g| queues.retire(g)), Freed::Unknown);
        // Freed with nothing running: dropped at once, not counted as in flight.
        assert_eq!(reg.free(bases[3], |g| queues.retire(g)), Freed::Freed { deferred: false, placements: 0 });
        assert_eq!(reg.race_count(Race::FreedInFlight), 0);
        assert_eq!(gone.load(Ordering::SeqCst), 1);
        // A mapping that lands over a live pool: refused, its slot given back, the backing dropped.
        assert!(reg.make(64 * MIB, || Some((bases[1] + 32 * MIB, fake(&gone)))).is_none());
        assert_eq!(reg.race_count(Race::Overlap), 1);
        assert_eq!(gone.load(Ordering::SeqCst), 2);
        assert_eq!(reg.slots.load(Ordering::SeqCst), 3);
        // A placement whose pool is freed while the buffer is made: refused, counted, and the
        // placement count is given back.
        let refused = reg.place(bases[2], bases[2] + K64, |h, o| {
            assert_eq!(reg.free(bases[2], |g| queues.retire(g)), Freed::Freed { deferred: false, placements: 1 });
            Some((h, o))
        });
        assert_eq!(refused.err(), Some(Refused::Gone));
        assert_eq!(reg.race_count(Race::GoneBeforePlace), 1);
        // A failed host buffer: refused, nothing left counted.
        assert_eq!(reg.place(bases[1], bases[1] + K64, |_, _| None::<()>).err(), Some(Refused::Host));
        assert_eq!(reg.live().2, 0);
        // A pool made again at a freed pool's address is a new generation.
        let again = reg.make(64 * MIB, || Some((bases[3], fake(&gone)))).unwrap();
        assert_eq!(again, bases[3]);
        let (_, t) = reg.place(again, again + K64, |h, o| Some((h, o))).unwrap();
        assert!(!t.stale() && t.generation() > POOLS as u64);
    }

    /// Several threads at once make and free pools, place buffers in them and let them go, look up
    /// ranges without the lock and free at wrong addresses. Throughout: never more than [`POOLS`]
    /// live, no placement handed out in a pool that is not live when it is handed out, and at the
    /// end every backing made is dropped exactly once, every count back at zero, and the counts of
    /// made and freed agree.
    #[test]
    fn many_threads_hammering_the_pools_keep_every_rule() {
        const THREADS: usize = 8;
        const ROUNDS: usize = 3000;
        let reg: Arc<Registry<Fake>> = Arc::new(Registry::new());
        let gone = Arc::new(AtomicU64::new(0));
        let built = Arc::new(AtomicU64::new(0));
        let queues = Arc::new(Queues::new());
        let next = Arc::new(AtomicUsize::new(0));
        let most_live = Arc::new(AtomicUsize::new(0));
        let workers: Vec<_> = (0..THREADS)
            .map(|t| {
                let (reg, gone, built, queues, next, most_live) =
                    (reg.clone(), gone.clone(), built.clone(), queues.clone(), next.clone(), most_live.clone());
                std::thread::spawn(move || {
                    let mut seed = 0x9E37_79B9_7F4A_7C15u64 ^ (t as u64 + 1).wrapping_mul(0xA24B_AED4_963E_E407);
                    let mut rand = move || {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        seed
                    };
                    let mut mine: Vec<usize> = Vec::new();
                    let mut held: Vec<(Arc<FakeHeap>, Ticket)> = Vec::new();
                    for _ in 0..ROUNDS {
                        match rand() % 8 {
                            0 | 1 => {
                                // A new pool at an address no other has had.
                                let at = 0x200_0000_0000 + next.fetch_add(1, Ordering::SeqCst) * 128 * MIB;
                                if let Some(base) = reg.make(64 * MIB, || {
                                    built.fetch_add(1, Ordering::SeqCst);
                                    Some((at, fake(&gone)))
                                }) {
                                    mine.push(base);
                                }
                                most_live.fetch_max(reg.slots.load(Ordering::SeqCst), Ordering::SeqCst);
                            }
                            2 if !mine.is_empty() => {
                                let base = mine.swap_remove(rand() as usize % mine.len());
                                let q = rand() as usize % 2;
                                queues.send(q);
                                assert!(matches!(reg.free(base, |g| queues.retire(g)), Freed::Freed { .. }));
                                // A wrong release: twice, or inside.
                                let wrong = reg.free(if rand() % 2 == 0 { base } else { base + K64 }, |g| queues.retire(g));
                                assert!(matches!(wrong, Freed::Twice | Freed::Unknown | Freed::NotBase), "{wrong:?}");
                            }
                            3 | 4 => {
                                // A placement somewhere in the address span pools are made in.
                                let span = next.load(Ordering::SeqCst).max(1);
                                let base = 0x200_0000_0000 + (rand() as usize % span) * 128 * MIB;
                                let off = (rand() as usize % 1000) * K64;
                                if let Ok((h, ticket)) = reg.place(base + off, base + off + K64, |h, _| Some(h)) {
                                    held.push((h, ticket));
                                }
                            }
                            5 if !held.is_empty() => {
                                let i = rand() as usize % held.len();
                                drop(held.swap_remove(i));
                            }
                            6 => {
                                let q = rand() as usize % 2;
                                let v = queues.signalled[q].load(Ordering::SeqCst);
                                queues.complete(q, v);
                            }
                            _ => {
                                // Looks without the lock never see a torn table.
                                let span = next.load(Ordering::SeqCst).max(1);
                                let at = 0x200_0000_0000 + (rand() as usize % span) * 128 * MIB;
                                let _ = reg.contains(at as u64, K64 as u64) && reg.overlaps(at, K64);
                            }
                        }
                    }
                    for base in mine {
                        queues.send(0);
                        assert!(matches!(reg.free(base, |g| queues.retire(g)), Freed::Freed { .. }));
                    }
                    drop(held);
                })
            })
            .collect();
        for w in workers {
            w.join().expect("a worker");
        }
        // Every queue done: everything held for them goes.
        for q in 0..2 {
            let v = queues.signalled[q].load(Ordering::SeqCst);
            queues.complete(q, v);
        }
        assert!(most_live.load(Ordering::SeqCst) <= POOLS, "more than {POOLS} pools at once");
        assert_eq!(reg.slots.load(Ordering::SeqCst), 0, "every slot given back");
        assert_eq!(reg.live(), (0, 0, 0, 0));
        assert!(!reg.any());
        assert_eq!(reg.stat(MADE), reg.stat(FREED), "made and freed agree");
        assert_eq!(gone.load(Ordering::SeqCst), built.load(Ordering::SeqCst), "every backing made dropped exactly once");
        assert!(queues.graves.lock().unwrap().is_empty());
        // Under contention some asks found the slots full and some waited for another's steering.
        assert!(reg.race_count(Race::Exhausted) > 0, "the slots were never full");
        assert!(reg.race_count(Race::FreedTwice) + reg.race_count(Race::FreedNotBase) > 0);
    }

    /// A placement handed out is always in a live pool at the moment it is handed out, whatever
    /// another thread frees meanwhile: one thread frees and remakes the same pool while others
    /// place in it; any placement handed out stale was freed after it was handed out, which the
    /// freeing thread's own count of frees bounds.
    #[test]
    fn placements_race_frees_and_are_never_handed_out_dead() {
        const PLACERS: usize = 6;
        let reg: Arc<Registry<Fake>> = Arc::new(Registry::new());
        let gone = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let base = 0x300_0000_0000usize;
        let placers: Vec<_> = (0..PLACERS)
            .map(|_| {
                let (reg, stop) = (reg.clone(), stop.clone());
                std::thread::spawn(move || {
                    let mut got = 0u64;
                    while !stop.load(Ordering::SeqCst) {
                        if let Ok((_h, ticket)) = reg.place(base, base + K64, |h, _| Some(h)) {
                            // Its generation was live when it was handed out: it is one the
                            // registry made, and if stale now, it was freed after.
                            assert!(ticket.generation() >= 1);
                            got += 1;
                        }
                    }
                    got
                })
            })
            .collect();
        let mut frees = 0;
        for _ in 0..2000 {
            if reg.make(64 * MIB, || Some((base, fake(&gone)))).is_some() {
                std::thread::yield_now();
                assert!(matches!(reg.free(base, drop), Freed::Freed { .. }));
                frees += 1;
            }
        }
        stop.store(true, Ordering::SeqCst);
        let placed: u64 = placers.into_iter().map(|p| p.join().unwrap()).sum();
        assert_eq!(gone.load(Ordering::SeqCst), frees, "every pool's backing dropped once its last placement went");
        assert_eq!(reg.live(), (0, 0, 0, 0));
        assert_eq!(reg.stat(PLACED), placed, "every placement counted was handed out");
        // (Some placements found the pool going: refused and counted, never handed out.)
        let _ = reg.race_count(Race::GoneBeforePlace);
    }

    /// Two threads making pools at once: the second waits for the first's steering (counted), and
    /// both are made.
    #[test]
    fn two_makes_at_once_are_one_after_the_other() {
        let reg: Arc<Registry<Fake>> = Arc::new(Registry::new());
        let gone = Arc::new(AtomicU64::new(0));
        let inside = Arc::new(AtomicUsize::new(0));
        let both = Arc::new(std::sync::Barrier::new(2));
        let threads: Vec<_> = (0..2)
            .map(|i| {
                let (reg, gone, inside, both) = (reg.clone(), gone.clone(), inside.clone(), both.clone());
                std::thread::spawn(move || {
                    both.wait();
                    reg.make(64 * MIB, || {
                        // Never two steerings at once.
                        assert_eq!(inside.fetch_add(1, Ordering::SeqCst), 0, "two steerings at once");
                        std::thread::sleep(std::time::Duration::from_millis(200));
                        inside.fetch_sub(1, Ordering::SeqCst);
                        Some((0x400_0000_0000 + i * G, fake(&gone)))
                    })
                })
            })
            .collect();
        let made: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        assert!(made.iter().all(Option::is_some));
        assert_eq!(reg.race_count(Race::MakeContended), 1);
        assert_eq!(reg.live().0, 2);
    }

    fn hardware_device() -> Option<ID3D12Device> {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Dxgi::*;
        // SAFETY: plain DXGI enumeration and device creation on the card.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
            let mut i = 0;
            while let Ok(adapter) = factory.EnumAdapters1(i) {
                i += 1;
                let Ok(desc) = adapter.GetDesc1() else { continue };
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let mut device: Option<ID3D12Device> = None;
                if D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).is_ok() {
                    return device;
                }
            }
            None
        }
    }

    /// What the title's CPU wrote at pool offset `i` in the test below.
    fn pattern(i: usize) -> u8 {
        (i.wrapping_mul(31) ^ (i >> 9) ^ (i >> 17)) as u8
    }

    /// `read_via_card` against bytes the CPU wrote (ignored: it needs the card, ReBAR and a free
    /// PC): many small reads at odd offsets and lengths in one batch, one that ends at the pool's
    /// last byte, one of 70 MiB (several round trips), all in one pool of 256 MiB; each equals what
    /// was written. The pool is only read through the card. Then it is freed.
    /// `cargo test --release --locked -p darner-gpu --lib rebar_pool -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "needs the card with ReBAR; the game must not be running"]
    fn the_card_reads_what_the_cpu_wrote_in_a_pool() {
        let Some(device) = hardware_device() else { return };
        const SIZE: usize = 256 * MIB;
        const WRITTEN: usize = 80 * MIB;
        let base = make_on(&device, 4usize << 30, (1usize << 37) - 1, SIZE, 0).expect("the pool is made");
        for k in 0..WRITTEN / (4 * MIB) {
            let part: Vec<u8> = (0..4 * MIB).map(|i| pattern(k * 4 * MIB + i)).collect();
            // SAFETY: inside the pool, mapped; `part` is ours.
            unsafe { std::ptr::copy_nonoverlapping(part.as_ptr(), (base + k * 4 * MIB) as *mut u8, part.len()) };
        }
        let tail: Vec<u8> = (0..64).map(|i| pattern(SIZE - 64 + i)).collect();
        // SAFETY: inside the pool.
        unsafe { std::ptr::copy_nonoverlapping(tail.as_ptr(), (base + SIZE - 64) as *mut u8, 64) };
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut specs: Vec<(usize, usize)> = (0..600).map(|_| ((next() as usize) % (WRITTEN - 10_000), 1 + (next() as usize) % 9_000)).collect();
        specs.push((1, 1));
        specs.push((SIZE - 61, 61));
        let mut outs: Vec<Vec<u8>> = specs.iter().map(|&(_, len)| vec![0xEE; len]).collect();
        let reads: Vec<(usize, usize, *mut u8)> = specs.iter().zip(&mut outs).map(|(&(off, len), out)| (base + off, len, out.as_mut_ptr())).collect();
        // SAFETY: each `out` is its own vector of `len` bytes.
        assert!(unsafe { read_via_card(&reads) }, "the card read them");
        for (&(off, len), out) in specs.iter().zip(&outs) {
            let want: Vec<u8> = (0..len).map(|i| pattern(off + i)).collect();
            assert!(*out == want, "read of {len} bytes at offset {off:#x}");
        }
        let long = 70 * MIB + 5;
        let mut out = vec![0u8; long];
        // SAFETY: `out` is ours.
        assert!(unsafe { read_via_card(&[(base + 3, long, out.as_mut_ptr())]) });
        assert!(out.iter().enumerate().all(|(i, &b)| b == pattern(3 + i)), "the long read");
        let mut one = [0u8; 4];
        // SAFETY: `one` is ours.
        assert!(!unsafe { read_via_card(&[(base + SIZE - 2, 4, one.as_mut_ptr())]) });
        assert!(free(base));
        assert!(!contains(base as u64, 1) && !free(base));
    }
}
