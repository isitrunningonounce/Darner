//! `DARNER_HEAP_SPEED=1` (off by default): whether the shared heaps of small
//! copies of GPU-owned memory (`crate::ownedslab`) are still read at the
//! card's speed. A measurement: the switch, and this module with it, goes
//! once the question below is answered. Off, nothing here is made, no thread
//! runs, and the heaps hold copies to their last byte.
//!
//! Under pressure Windows moves heaps of the card's memory to the PC's. A
//! heap moved stays valid, only slow, and the system's figures name no
//! heap. In some starts a family of compute programs turned 3 to 30 times
//! slower right after the card's memory ran short and stayed so. That these
//! heaps had been moved is the suspicion this module is to settle: it times
//! a read of each and says when one changes.
//!
//! **What is read** is a block of [`BLOCK`] bytes at the end of each such
//! heap that no copy is ever placed in ([`Block`]). Windows moves a heap
//! whole, so the block is where the copies are. No copy is read, written or
//! named, so their contents and states are as they were.
//!
//! **Where it runs**: on a compute queue of this module's own, fed by its
//! own thread. The graphics queue would have to run empty before each read
//! for its timestamps to mean the read alone, and that is frame time. Copy
//! queues need not have timestamps, and there the card's own memory is read
//! at the copy engine's speed, not the memory's. On a queue beside the
//! frame's a read can only come out too long, by what else the card does, so
//! the shortest of up to [`READS`] reads in different frames counts, and
//! only a heap whose answer would change is read again.
//!
//! **What slow is** ([`Yard`]): two buffers are read with the heaps, one of
//! the card's memory and one of the PC's (upload memory, which is always
//! there). A heap is slow when its read is nearer the PC's time than the
//! card's, by ratio. No figure of any card is written here. Where the two
//! are not [`APART`] times apart (a card without memory of its own) nothing
//! is judged, nor in a round where the known card buffer is slow itself.
//!
//! **When** ([`Pace`]): every [`EVERY`], and once [`AFTER`] the free card
//! memory fell under [`SHORT`]. A round is a list of at most [`BATCH`] heaps
//! every [`GAP`]. Each list reads 256 KiB per heap and as much of the known
//! card buffer; the first reads the PC's too. By the bus's nominal speed
//! that is 10 to 20 us once a round for the PC's and about 1 to 2 us for
//! each read on the card; a debug line gives the measured sum of each round.
//!
//! Off under Wine too: what moves memory there is not Windows.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, Once, OnceLock, Weak};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::hostmem::Pool;

/// The bytes of a heap's block, and of each read. Long enough that the bus
/// outweighs what a copy and its barrier take by themselves.
pub(crate) const BLOCK: u64 = 256 << 10;
/// The most heaps one list reads.
const BATCH: usize = 4;
/// The most reads of a heap in a round.
const READS: usize = 3;
/// The time between two lists: a frame or more at 60.
const GAP: Duration = Duration::from_millis(20);
/// How often the thread looks at the free memory.
const POLL: Duration = Duration::from_millis(250);
/// The time between two rounds.
const EVERY: Duration = Duration::from_secs(30);
/// From the free memory's fall under [`SHORT`] to a round.
const AFTER: Duration = Duration::from_secs(5);
/// Free card memory under this is short; twice this ends the shortage.
const SHORT: u64 = 256 << 20;
/// How many times the card's time the PC's must be for a verdict.
const APART: f64 = 3.0;

/// Whether `DARNER_HEAP_SPEED` asks for the timed reads; read once, so the
/// heaps are laid out one way for the whole run.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("DARNER_HEAP_SPEED").is_ok_and(|v| v.trim() == "1") && !crate::host::on_wine();
        if on {
            tracing::info!("shared heaps of small copies of GPU-owned memory: timed (DARNER_HEAP_SPEED=1)");
        }
        on
    })
}

/// The least free card memory noted since [`take_least_free`]; `u64::MAX`:
/// none noted.
static LEAST_FREE: AtomicU64 = AtomicU64::new(u64::MAX);

/// `free` bytes of the card's memory were free, by the system's own budget,
/// at a look of `crate::cardmem`'s.
pub(crate) fn note_free(free: u64) {
    if on() {
        LEAST_FREE.fetch_min(free, Relaxed);
    }
}

fn take_least_free() -> Option<u64> {
    Some(LEAST_FREE.swap(u64::MAX, Relaxed)).filter(|&free| free != u64::MAX)
}

/// A heap's block, and whether the heap was slow when it was last judged.
/// Holds the heap: a read under way keeps both.
pub(crate) struct Block {
    // Dropped in this order: the placed buffer before its heap.
    buffer: ID3D12Resource,
    _heap: ID3D12Heap,
    slow: AtomicBool,
}

/// The heaps alive, held by `crate::ownedslab` for as long as a copy lies in
/// them.
static BLOCKS: Mutex<Vec<Weak<Block>>> = Mutex::new(Vec::new());

/// The [`BLOCK`] bytes of `heap` from `at`, which hold no copy, as a block
/// read from now on for as long as the caller keeps it. Asked for only while
/// [`on`]. `None`: refused by the host.
pub(crate) fn watch(heap: &ID3D12Heap, at: u64) -> Option<Arc<Block>> {
    let buffer = crate::host::host()?.uav_buffer_from(heap, at, BLOCK)?;
    crate::host::name(&buffer, || "shared heap of small copies: the block timed".to_owned());
    let block = Arc::new(Block { buffer, _heap: heap.clone(), slow: AtomicBool::new(false) });
    let mut blocks = BLOCKS.lock().unwrap_or_else(|e| e.into_inner());
    blocks.retain(|b| b.strong_count() > 0);
    blocks.push(Arc::downgrade(&block));
    drop(blocks);
    static START: Once = Once::new();
    START.call_once(|| {
        if let Err(e) = std::thread::Builder::new().name("darner-heap-speed".into()).spawn(run) {
            tracing::debug!(error = %e, "shared heaps of small copies: no thread to time them");
        }
    });
    Some(block)
}

fn alive() -> Vec<Arc<Block>> {
    BLOCKS.lock().unwrap_or_else(|e| e.into_inner()).iter().filter_map(Weak::upgrade).collect()
}

/// When a round is due; time is passed in, as the time since the start.
struct Pace {
    next: Duration,
    /// The round asked for by a shortage.
    due: Option<Duration>,
    /// The next fall under [`SHORT`] asks for a round.
    armed: bool,
}

impl Pace {
    const fn new() -> Self {
        Self { next: EVERY, due: None, armed: true }
    }

    /// A look at `now`, the least free memory since the last one being
    /// `free` (`None`: no figures): whether a round is due. The regular
    /// round leaves a shortage's in place: the move may come after it.
    fn step(&mut self, now: Duration, free: Option<u64>) -> bool {
        match free {
            Some(free) if free < SHORT => {
                if self.armed {
                    self.armed = false;
                    self.due = Some(now + AFTER);
                }
            }
            Some(free) if free >= 2 * SHORT => self.armed = true,
            _ => {}
        }
        let after = self.due.is_some_and(|due| now >= due);
        if after {
            self.due = None;
        }
        if after || now >= self.next {
            self.next = now + EVERY;
            return true;
        }
        false
    }
}

/// The shortest read of [`BLOCK`] bytes seen so far from the card's memory
/// and from the PC's, in ns. What else the card does only lengthens a read,
/// so the shortest is the nearest to the memory's own.
#[derive(Clone, Copy, Debug)]
struct Yard {
    card: f64,
    pc: f64,
}

impl Yard {
    const fn new() -> Self {
        Self { card: f64::INFINITY, pc: f64::INFINITY }
    }

    /// Whether the two are far enough apart to tell one from the other.
    fn tells(&self) -> bool {
        self.pc.is_finite() && self.card.is_finite() && self.pc >= APART * self.card
    }

    /// Whether a read of `ns` is nearer the PC's than the card's, by ratio.
    fn slow(&self, ns: f64) -> bool {
        ns * ns > self.card * self.pc
    }
}

/// Whether a heap last judged `was` changes by its shortest read `ns`
/// (`None`: not read, so it stays as it was).
fn changes(yard: &Yard, was: bool, ns: Option<f64>) -> bool {
    ns.is_some_and(|ns| yard.slow(ns) != was)
}

/// The shorter of a read so far and a new one.
fn shorter(so_far: Option<f64>, new: Option<f64>) -> Option<f64> {
    match (so_far, new) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// A read's time from its two timestamps; `None` where they do not follow
/// each other.
fn ns(begin: u64, end: u64, frequency: u64) -> Option<f64> {
    (end > begin && frequency > 0).then(|| (end - begin) as f64 * 1e9 / frequency as f64)
}

/// GB/s of a read of [`BLOCK`] bytes in `ns` (bytes a ns are GB a second).
fn speed(ns: f64) -> f64 {
    BLOCK as f64 / ns
}

/// The middle one of `reads`; `None` for none.
fn middle(mut reads: Vec<f64>) -> Option<f64> {
    reads.sort_by(f64::total_cmp);
    reads.get(reads.len() / 2).copied()
}

/// The timestamps of a list: two for each heap, the card's buffer and the
/// PC's.
const STAMPS: u32 = 2 * (BATCH as u32 + 2);

/// The queue, its one list and what the reads go between.
struct Meter {
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList7,
    fence: ID3D12Fence,
    sent: u64,
    frequency: u64,
    stamps: ID3D12QueryHeap,
    back: ID3D12Resource,
    /// The known buffer of the card's memory, and where every read goes.
    card: ID3D12Resource,
    sink: ID3D12Resource,
    /// The known buffer of the PC's memory.
    pc: ID3D12Resource,
}

/// One list's reads, in ns.
struct Reads {
    card: Option<f64>,
    pc: Option<f64>,
    heaps: Vec<Option<f64>>,
}

impl Meter {
    fn new(host: &crate::host::Host) -> Option<Meter> {
        let card = host.uav_buffer(Pool::Diagnostics, BLOCK)?;
        let sink = host.uav_buffer(Pool::Diagnostics, BLOCK)?;
        for buffer in [&card, &sink] {
            crate::residency::set_resource(&host.device, buffer, crate::residency::Priority::Critical);
        }
        let (pc, _) = host.upload_buffer(Pool::Diagnostics, BLOCK)?;
        let back = host.read_back_buffer(Pool::Diagnostics, u64::from(STAMPS) * 8)?;
        let made = || -> windows::core::Result<Meter> {
            // SAFETY: plain creation of objects of our own.
            unsafe {
                let queue: ID3D12CommandQueue = host.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_COMPUTE,
                    ..Default::default()
                })?;
                let frequency = queue.GetTimestampFrequency()?;
                let allocator: ID3D12CommandAllocator =
                    host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COMPUTE)?;
                let list: ID3D12GraphicsCommandList =
                    host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COMPUTE, &allocator, None)?;
                crate::host::dred_name(&list, "darner heap speed");
                list.Close()?;
                let mut stamps: Option<ID3D12QueryHeap> = None;
                host.device.CreateQueryHeap(
                    &D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: STAMPS, NodeMask: 0 },
                    &mut stamps,
                )?;
                Ok(Meter {
                    allocator,
                    list: list.cast()?,
                    fence: host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                    sent: 0,
                    frequency,
                    stamps: stamps.ok_or_else(windows::core::Error::empty)?,
                    back,
                    card,
                    sink,
                    pc,
                    queue,
                })
            }
        };
        made()
            .inspect_err(|e| tracing::debug!(error = %e, "shared heaps of small copies: no queue to time them on"))
            .ok()
    }

    /// Reads the known card buffer, the PC's (`with_pc`) and `heaps`
    /// ([`BATCH`] at most), each by itself, and waits for the list. `None`:
    /// the device is gone or refused the list.
    fn read(&mut self, heaps: &[Arc<Block>], with_pc: bool) -> Option<Reads> {
        let mut from: Vec<&ID3D12Resource> = vec![&self.card];
        if with_pc {
            from.push(&self.pc);
        }
        from.extend(heaps.iter().map(|b| &b.buffer));
        debug_assert!(from.len() * 2 <= STAMPS as usize);
        self.sent += 1;
        let sent = self.send(&from, self.sent);
        if let Err(e) = sent {
            tracing::debug!(error = %e, "shared heaps of small copies: a list to time them was refused; no longer timed");
            // It may have been sent and only its signal refused: what it
            // reads is never let go (nor is the meter, by [`run`]).
            std::mem::forget(heaps.to_vec());
            return None;
        }
        // The heaps, the list and its allocator are kept until it has run.
        loop {
            // SAFETY: a plain query.
            match unsafe { self.fence.GetCompletedValue() } {
                // The device was removed.
                u64::MAX => return None,
                done if done >= self.sent => break,
                _ => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        let stamps = self.stamps(from.len() * 2)?;
        let mut reads = stamps.chunks_exact(2).map(|s| ns(s[0], s[1], self.frequency));
        Some(Reads {
            card: reads.next().flatten(),
            pc: if with_pc { reads.next().flatten() } else { None },
            heaps: reads.collect(),
        })
    }

    fn send(&self, from: &[&ID3D12Resource], value: u64) -> windows::core::Result<()> {
        // Each read is behind the one before it, and its timestamps with it.
        let copies = D3D12_GLOBAL_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC_COPY,
            SyncAfter: D3D12_BARRIER_SYNC_COPY,
            AccessBefore: D3D12_BARRIER_ACCESS_COPY_DEST,
            AccessAfter: D3D12_BARRIER_ACCESS_COPY_DEST,
        };
        let behind = D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_GLOBAL,
            NumBarriers: 1,
            Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &copies },
        };
        // SAFETY: the list's last run finished ([`Meter::read`] waits); live
        // buffers of `BLOCK` bytes at least, which the caller keeps until
        // this run has. They are in the common state, which a copy moves
        // them out of and the list's end back to.
        unsafe {
            self.allocator.Reset()?;
            self.list.Reset(&self.allocator, None)?;
            for (i, from) in from.iter().enumerate() {
                let at = 2 * i as u32;
                self.list.EndQuery(&self.stamps, D3D12_QUERY_TYPE_TIMESTAMP, at);
                self.list.CopyBufferRegion(&self.sink, 0, *from, 0, BLOCK);
                self.list.Barrier(&[behind]);
                self.list.EndQuery(&self.stamps, D3D12_QUERY_TYPE_TIMESTAMP, at + 1);
            }
            self.list.ResolveQueryData(
                &self.stamps,
                D3D12_QUERY_TYPE_TIMESTAMP,
                0,
                2 * from.len() as u32,
                &self.back,
                0,
            );
            self.list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.queue.Signal(&self.fence, value)
        }
    }

    /// The first `count` timestamps of the list that ran.
    fn stamps(&self, count: usize) -> Option<Vec<u64>> {
        let mut data = std::ptr::null_mut();
        // SAFETY: a read-back buffer of `STAMPS` values, `count` of them
        // written by a list that has run.
        unsafe {
            self.back.Map(0, Some(&D3D12_RANGE { Begin: 0, End: count * 8 }), Some(&mut data)).ok()?;
            let stamps = std::slice::from_raw_parts(data.cast::<u64>(), count).to_vec();
            self.back.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            Some(stamps)
        }
    }

    /// One round over the heaps alive; `None`: the device is gone.
    fn round(&mut self, yard: &mut Yard) -> Option<Round> {
        let blocks = alive();
        let mut round = Round { best: vec![None; blocks.len()], card: None, spent: 0.0, blocks };
        let mut left: Vec<usize> = (0..round.blocks.len()).collect();
        for pass in 0..READS {
            for (i, some) in left.chunks(BATCH).enumerate() {
                let heaps: Vec<Arc<Block>> = some.iter().map(|&i| round.blocks[i].clone()).collect();
                let reads = self.read(&heaps, pass == 0 && i == 0)?;
                round.card = shorter(round.card, reads.card);
                yard.pc = yard.pc.min(reads.pc.unwrap_or(f64::INFINITY));
                for (&i, &read) in some.iter().zip(&reads.heaps) {
                    round.best[i] = shorter(round.best[i], read);
                }
                for read in reads.heaps.iter().chain([&reads.card, &reads.pc]).flatten() {
                    round.spent += read;
                }
                std::thread::sleep(GAP);
            }
            for read in round.best.iter().chain([&round.card]).flatten() {
                yard.card = yard.card.min(*read);
            }
            if !yard.tells() {
                break;
            }
            left.retain(|&i| changes(yard, round.blocks[i].slow.load(Relaxed), round.best[i]));
            if left.is_empty() {
                break;
            }
        }
        Some(round)
    }
}

/// What a round read, in ns: each heap's shortest, the known card buffer's,
/// and all reads together.
struct Round {
    blocks: Vec<Arc<Block>>,
    best: Vec<Option<f64>>,
    card: Option<f64>,
    spent: f64,
}

impl Round {
    /// Takes the round's verdicts over and says the changes. `least`: the
    /// least free card memory since the round before the last.
    fn say(&self, yard: &Yard, least: Option<u64>) {
        let (mut slowed, mut back) = (0, 0);
        let (mut slow, mut normal) = (Vec::new(), Vec::new());
        for (block, &best) in self.blocks.iter().zip(&self.best) {
            let was = block.slow.load(Relaxed);
            let now = was != changes(yard, was, best);
            block.slow.store(now, Relaxed);
            slowed += u32::from(now && !was);
            back += u32::from(was && !now);
            if let Some(best) = best {
                if now { slow.push(best) } else { normal.push(best) }
            }
        }
        if slowed + back == 0 {
            return;
        }
        let said = |ns: Option<f64>| ns.map_or_else(|| "none".to_owned(), |ns| format!("{:.1} GB/s", speed(ns)));
        tracing::info!(
            "shared heaps of small copies of GPU-owned memory: {} of {} read slowly now, as from the PC's memory \
             ({slowed} turned slow, {back} back to normal); a slow one {}, a normal one {}, the known card buffer {}, \
             the PC's memory {}; least free card memory since the round before the last: {}",
            self.blocks.iter().filter(|b| b.slow.load(Relaxed)).count(),
            self.blocks.len(),
            said(middle(slow)),
            said(middle(normal)),
            said(self.card),
            said(Some(yard.pc)),
            least.map_or_else(|| "not given".to_owned(), |b| format!("{} MB", b >> 20)),
        );
    }
}

fn run() {
    // SAFETY: the calling thread's pseudo handle.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    let began = Instant::now();
    let (mut pace, mut yard) = (Pace::new(), Yard::new());
    let mut meter: Option<Meter> = None;
    // The least free memory since the last round, and in the one before.
    let (mut least, mut before): (Option<u64>, Option<u64>) = (None, None);
    let mut card_slow = false;
    loop {
        std::thread::sleep(POLL);
        let free = take_least_free();
        least = least.into_iter().chain(free).min();
        if !pace.step(began.elapsed(), free) || alive().is_empty() {
            continue;
        }
        if meter.is_none() {
            meter = crate::host::host_if_initialized().and_then(Meter::new);
        }
        let Some(round) = meter.as_mut().and_then(|m| m.round(&mut yard)) else {
            // The device is gone or refused a list, which may still run.
            std::mem::forget(meter);
            return;
        };
        tracing::debug!(
            heaps = round.blocks.len(),
            card_us = round.spent / 1e3,
            card_read_us = yard.card / 1e3,
            pc_read_us = yard.pc / 1e3,
            told_apart = yard.tells(),
            "shared heaps of small copies: a round of timed reads"
        );
        let lowest = before.into_iter().chain(least).min();
        (before, least) = (least, None);
        if !yard.tells() {
            continue;
        }
        let slow = round.card.is_some_and(|ns| yard.slow(ns));
        if slow != card_slow {
            card_slow = slow;
            tracing::info!(
                "shared heaps of small copies of GPU-owned memory: the known card buffer they are held against reads {}",
                if slow { "slowly itself: nothing is said of them until it does not" } else { "at the card's speed again" }
            );
        }
        if !slow {
            round.say(&yard, lowest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn a_round_comes_at_the_regular_pace() {
        let mut p = Pace::new();
        assert!(!p.step(EVERY - S, Some(4 * SHORT)));
        assert!(p.step(EVERY, Some(4 * SHORT)));
        assert!(!p.step(EVERY + S, None));
        assert!(p.step(2 * EVERY, None));
    }

    #[test]
    fn a_shortage_asks_for_one_round_until_it_is_over() {
        let mut p = Pace::new();
        assert!(!p.step(S, Some(SHORT - 1)));
        assert!(!p.step(2 * S, Some(0)));
        assert!(p.step(S + AFTER, Some(0)));
        // Still short, or hardly over: no other but the regular one.
        assert!(!p.step(2 * S + AFTER, Some(0)));
        assert!(!p.step(3 * S + AFTER, Some(SHORT)));
        assert!(!p.step(4 * S + AFTER, Some(0)));
        assert!(!p.step(4 * S + 2 * AFTER, Some(0)));
        // Over, then short again.
        assert!(!p.step(5 * S + 2 * AFTER, Some(2 * SHORT)));
        assert!(!p.step(6 * S + 2 * AFTER, Some(0)));
        assert!(p.step(6 * S + 3 * AFTER, Some(0)));
    }

    #[test]
    fn a_regular_round_leaves_the_shortage_s_in_place() {
        let mut p = Pace::new();
        assert!(!p.step(EVERY - S, Some(0)));
        assert!(p.step(EVERY, None));
        assert!(p.step(EVERY - S + AFTER, None));
    }

    #[test]
    fn slow_is_nearer_the_pc_s_time_than_the_card_s() {
        let yard = Yard { card: 1_000.0, pc: 16_000.0 };
        assert!(yard.tells());
        assert!(!yard.slow(1_000.0));
        assert!(!yard.slow(3_900.0));
        assert!(yard.slow(4_100.0));
        assert!(yard.slow(16_000.0));
        // The same reads on a card ten times slower are judged alike.
        let slower = Yard { card: 10_000.0, pc: 160_000.0 };
        assert!(!slower.slow(39_000.0) && slower.slow(41_000.0));
    }

    #[test]
    fn nothing_is_told_without_both_times_well_apart() {
        assert!(!Yard::new().tells());
        assert!(!Yard { card: 1_000.0, pc: f64::INFINITY }.tells());
        assert!(!Yard { card: 1_000.0, pc: 2_900.0 }.tells());
        assert!(Yard { card: 1_000.0, pc: 3_000.0 }.tells());
    }

    #[test]
    fn a_heap_not_read_stays_as_it_was() {
        let yard = Yard { card: 1_000.0, pc: 16_000.0 };
        for was in [false, true] {
            assert!(!changes(&yard, was, None));
        }
        assert!(changes(&yard, false, Some(12_000.0)) && !changes(&yard, true, Some(12_000.0)));
        assert!(changes(&yard, true, Some(1_100.0)) && !changes(&yard, false, Some(1_100.0)));
    }

    #[test]
    fn reads_are_timed_and_the_shortest_counts() {
        assert_eq!(ns(100, 200, 1_000_000_000), Some(100.0));
        assert_eq!(ns(100, 200, 100_000_000), Some(1_000.0));
        assert_eq!(ns(200, 200, 1_000), None);
        assert_eq!(ns(200, 100, 1_000), None);
        assert_eq!(ns(1, 2, 0), None);
        assert_eq!(shorter(None, None), None);
        assert_eq!(shorter(Some(2.0), None), Some(2.0));
        assert_eq!(shorter(None, Some(3.0)), Some(3.0));
        assert_eq!(shorter(Some(2.0), Some(1.0)), Some(1.0));
        assert_eq!(speed(BLOCK as f64), 1.0);
        assert_eq!(middle(vec![]), None);
        assert_eq!(middle(vec![3.0, 1.0, 2.0]), Some(2.0));
    }

    /// On a card with memory of its own a read of it is well apart from one
    /// of the PC's, and a heap just made is not slow:
    /// `DARNER_HEAP_SPEED=1 <darner-gpu test binary> --ignored a_fresh_heap`.
    #[test]
    #[ignore = "requires a D3D12 device with memory of its own and DARNER_HEAP_SPEED=1"]
    fn a_fresh_heap_reads_at_the_card_s_speed() {
        if !on() {
            eprintln!("skipped: DARNER_HEAP_SPEED is not 1, so no heap has a block to time");
            return;
        }
        let (_heap, _at, _placed) = crate::ownedslab::place(1 << 16).expect("a place in a shared heap");
        let mut meter = Meter::new(crate::host::host().expect("a host device")).expect("a queue to time on");
        let mut yard = Yard::new();
        let round = meter.round(&mut yard).expect("a round");
        eprintln!("{yard:?}, the round took {:.1} us of the card", round.spent / 1e3);
        assert!(!round.blocks.is_empty());
        assert!(yard.tells(), "{yard:?}");
        assert!(round.best.iter().any(Option::is_some), "no heap was read: {:?}", round.best);
        assert!(round.best.iter().flatten().all(|&ns| !yard.slow(ns)), "{yard:?} {:?}", round.best);
    }
}
