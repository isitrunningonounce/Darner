//! Host copies of memory the GPU owns outside the title's alias pool
//! (`crate::shadow`'s owned copies), placed in heaps shared by many.
//!
//! Each such copy was a committed buffer of its own. Making one is a call
//! into the kernel, 1 to 3 ms on an RTX 5060, on the title's render thread
//! that binds the view asking for it. A frame reset made about 210 of them
//! in one frame (190 to 370 ms of the reset's stall), and the world's entry
//! 2,320 (640 ms). Placing a buffer in a heap made already takes
//! microseconds.
//!
//! A copy is placed at the next free offset of the heap made last, and a
//! range is never placed twice: a heap is zeroed when it is made, so a copy
//! starts with zeroed bytes, as a committed buffer did. When a copy does not
//! fit, a new heap is made and the last one is let go here: each placed copy
//! holds its heap (`crate::poolheap::hold`), so a heap goes with the last
//! copy in it, after the card is done with that copy. A copy larger than
//! [`LARGEST`] is committed as before, and so is one whose heap or placement
//! the host refuses.
//!
//! **What heaps keep.** A copy that lives on keeps its whole heap, with the
//! ranges of copies gone before it. So the bytes of the copies alive
//! (`Counts::live`) and of the heaps they keep (`Counts::kept`) are
//! counted, and a heap is made only while the heaps kept, with it, stay
//! within twice the copies alive and [`SLACK`] ([`may_grow`]). Past that a
//! copy is committed on its own until copies are let go. So the heaps
//! kept never pass twice the most bytes of copies alive at once, the slack
//! and the heap being filled; a committed buffer each kept the bytes alive.
//!
//! **On 4 KiB** (`DARNER_TIGHT_COPIES=1`, off). D3D12 places a buffer on
//! 64 KiB and gives it whole 64 KiB, unless the runtime and the driver have
//! tight alignment ([`tight`]) and the buffer asks for it. Then a copy is
//! placed on [`TIGHT`], [`width`] bytes long, and buffer objects' copies in
//! the card's own memory are placed here too, not committed. Copies in card
//! memory the CPU maps stay as they are: the specification does not name
//! that heap type.
//!
//! What a shader reads past a copy's end: a copy on 64 KiB gives zeros up to
//! its last 64 KiB, and what lies next in the heap after that. A copy on
//! 4 KiB has at least [`TAIL`] bytes of zeros behind its last byte, or as
//! many as it had on 64 KiB where that is less; a view of it ends there and
//! reads zeros past it as before. A root view has no end: past the zeros it
//! reads the next copy's bytes, which it did past the 64 KiB before.
//!
//! With `DARNER_HEAP_SPEED=1` the last [`crate::heapspeed::BLOCK`] bytes of
//! every heap hold no copy: that module times reads of them, to say when
//! Windows moved the heap to the PC's memory.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE, D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_FLAGS, ID3D12Heap,
};

/// The bytes of a heap.
const HEAP: u64 = 16 << 20;
/// The bytes of a heap copies are placed in while its end is the block timed
/// (`crate::heapspeed`); else all of it.
const ROOM_TIMED: u64 = HEAP - crate::heapspeed::BLOCK;
/// The largest copy placed: one heap holds 16 of them at least (15 with the
/// block timed).
const LARGEST: u64 = 1 << 20;
/// A buffer's placement alignment.
const ALIGN: u64 = 1 << 16;
/// A copy's placement alignment with tight alignment ([`tight`]). The
/// runtime asks for 256 bytes at most; whole pages keep every offset in a
/// copy on the alignment it had for constant, raw and structured views.
const TIGHT: u64 = 4 << 10;
/// The zeros kept behind a copy's last byte on [`TIGHT`] (module comment).
const TAIL: u64 = 4 << 10;

// From d3d12.h of the Agility SDK 1.618.5 and 1.619; the `windows` crate has
// no names for them.
/// `D3D12_RESOURCE_FLAG_USE_TIGHT_ALIGNMENT`.
pub(crate) const USE_TIGHT_ALIGNMENT: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAGS(0x400);
/// `D3D12_FEATURE_D3D12_TIGHT_ALIGNMENT`, answered with a
/// `D3D12_FEATURE_DATA_TIGHT_ALIGNMENT`: one `D3D12_TIGHT_ALIGNMENT_TIER`.
const FEATURE_TIGHT_ALIGNMENT: D3D12_FEATURE = D3D12_FEATURE(54);
/// `D3D12_TIGHT_ALIGNMENT_TIER_1`: buffers.
const TIGHT_ALIGNMENT_TIER_1: i32 = 1;

/// Whether copies are placed on [`TIGHT`]: `DARNER_TIGHT_COPIES=1`, and the
/// device has tight alignment and gives buffers no more than their width on
/// it. Read once, so that every heap is laid out one way. Trial switch:
/// promote it to default or remove it once measured.
pub(crate) fn tight() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if !std::env::var("DARNER_TIGHT_COPIES").is_ok_and(|v| v.trim() == "1") {
            return false;
        }
        let on = supported().unwrap_or(false);
        tracing::info!(on, "small copies of title memory on 4 KiB in place of 64 KiB (DARNER_TIGHT_COPIES=1; off where the device has no tight alignment)");
        on
    })
}

/// Whether the device has tight alignment of buffers, and says of a few
/// sizes that they take their width and lie on [`TIGHT`] at most.
fn supported() -> Option<bool> {
    let host = crate::host::host()?;
    let mut tier = 0i32;
    // SAFETY: a plain query into a value of the size the feature asks for.
    let asked = unsafe {
        host.device.CheckFeatureSupport(FEATURE_TIGHT_ALIGNMENT, (&raw mut tier).cast(), size_of_val(&tier) as u32)
    };
    if asked.is_err() || tier < TIGHT_ALIGNMENT_TIER_1 {
        return Some(false);
    }
    Some([TIGHT, 3 * TIGHT, ALIGN + TIGHT, LARGEST].into_iter().all(|size| {
        let mut desc = crate::poolheap::buffer_desc(size);
        desc.Flags |= USE_TIGHT_ALIGNMENT;
        // SAFETY: a plain query on a live device.
        let info = unsafe { host.device.GetResourceAllocationInfo(0, &[desc]) };
        info.SizeInBytes <= size && info.Alignment <= TIGHT
    }))
}

/// The alignment of this run's copies.
fn align() -> u64 {
    if tight() { TIGHT } else { ALIGN }
}

/// The bytes of the buffer placed for a copy of `len` bytes, on 4 KiB if
/// `tight`: with [`TAIL`] bytes behind them, and never more than on 64 KiB.
fn width_of(len: u64, tight: bool) -> u64 {
    let wide = len.next_multiple_of(ALIGN);
    if tight { (len + TAIL).next_multiple_of(TIGHT).min(wide) } else { wide }
}

/// [`width_of`] in this run: what to [`place`] for a copy of `len` bytes.
pub(crate) fn width(len: u64) -> u64 {
    width_of(len, tight())
}

/// What the heaps kept may hold past twice the copies alive.
const SLACK: u64 = 64 << 20;

/// The bytes of copies placed and alive, and of the heaps that hold them
/// (with the one placed in now).
#[derive(Default)]
struct Counts {
    live: AtomicU64,
    kept: AtomicU64,
    /// The copies alive, and what they would take on 64 KiB.
    copies: AtomicU64,
    wide: AtomicU64,
}

impl Counts {
    fn add(&self, bytes: u64) {
        self.live.fetch_add(bytes, Relaxed);
        self.copies.fetch_add(1, Relaxed);
        self.wide.fetch_add(bytes.next_multiple_of(ALIGN), Relaxed);
    }

    fn sub(&self, bytes: u64) {
        self.live.fetch_sub(bytes, Relaxed);
        self.copies.fetch_sub(1, Relaxed);
        self.wide.fetch_sub(bytes.next_multiple_of(ALIGN), Relaxed);
    }
}

static COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
    copies: AtomicU64::new(0),
    wide: AtomicU64::new(0),
};

/// With copies on 4 KiB: the line of what that gives (`crate::shadow`'s
/// memory line, once a minute).
pub(crate) fn line() {
    if !tight() {
        return;
    }
    let [live, kept, copies, wide] = [&COUNTS.live, &COUNTS.kept, &COUNTS.copies, &COUNTS.wide].map(|c| c.load(Relaxed));
    tracing::info!(
        "  small copies on 4 KiB (DARNER_TIGHT_COPIES=1): {copies} alive in {} MB, {} MB less than on 64 KiB; the heaps \
         that hold them {} MB",
        live >> 20,
        wide.saturating_sub(live) >> 20,
        kept >> 20,
    );
}

/// A heap's share of `Counts::kept`, given back when the last copy in it
/// and the heap's turn as the one placed in are over.
struct Book {
    counts: &'static Counts,
    /// The heap's block timed, and with it the heap: for as long as the
    /// copies in it keep the heap anyway.
    timed: OnceLock<Arc<crate::heapspeed::Block>>,
}

impl Drop for Book {
    fn drop(&mut self) {
        self.counts.kept.fetch_sub(HEAP, Relaxed);
    }
}

/// A copy's place: kept with the copy, it counts the copy's bytes as alive
/// and its heap as kept until the copy is let go.
pub(crate) struct Placed {
    book: Arc<Book>,
    bytes: u64,
}

impl Placed {
    /// The bytes the copy's buffer takes in its heap.
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for Placed {
    fn drop(&mut self) {
        self.book.counts.sub(self.bytes);
    }
}

/// The bytes of every heap that copies are placed in: the same for the whole
/// run (`crate::heapspeed::on` is read once).
fn room() -> u64 {
    if crate::heapspeed::on() { ROOM_TIMED } else { HEAP }
}

/// Where in a heap with `room` bytes for copies, whose next free offset is
/// `next`, a buffer of `size` bytes goes on `align` (the offset, and the
/// next free one after it); `None` if it does not fit.
fn fit(next: u64, size: u64, room: u64, align: u64) -> Option<(u64, u64)> {
    let at = next.checked_next_multiple_of(align)?;
    let end = at.checked_add(size.checked_next_multiple_of(align)?)?;
    (end <= room).then_some((at, end))
}

/// Whether one more heap may be made for a copy of `size` bytes, with
/// `live` bytes of copies alive and `kept` bytes of heaps kept.
fn may_grow(live: u64, kept: u64, size: u64) -> bool {
    kept.saturating_add(HEAP)
        <= live
            .saturating_add(size)
            .saturating_mul(2)
            .saturating_add(SLACK)
}

/// The heap placed in now, and its next free offset.
struct Now<H> {
    heap: H,
    next: u64,
    book: Arc<Book>,
}

/// The heaps copies are placed in, of `H` (a host heap; a stand-in in the
/// tests).
struct Slabs<H> {
    counts: &'static Counts,
    /// The bytes of a heap for copies ([`room`]).
    room: fn() -> u64,
    /// The alignment of copies ([`align`]).
    align: fn() -> u64,
    now: Option<Now<H>>,
}

impl<H: Clone> Slabs<H> {
    /// A heap and an offset in it, never placed before, for a buffer of
    /// `size` bytes, made by `make` if the last does not hold it; `None`
    /// for a copy to commit on its own.
    fn place(&mut self, size: u64, make: impl FnOnce() -> Option<H>) -> Option<(H, u64, Placed)> {
        if size == 0 || size > LARGEST {
            return None;
        }
        let align = (self.align)();
        let bytes = size.next_multiple_of(align);
        let counts = self.counts;
        if let Some(n) = self.now.as_mut()
            && let Some((at, end)) = fit(n.next, bytes, (self.room)(), align)
        {
            n.next = end;
            counts.add(bytes);
            let placed = Placed {
                book: n.book.clone(),
                bytes,
            };
            return Some((n.heap.clone(), at, placed));
        }
        // The last heap is let go here: the copies in it hold it.
        self.now = None;
        if !may_grow(counts.live.load(Relaxed), counts.kept.load(Relaxed), bytes) {
            return None;
        }
        let heap = make()?;
        counts.kept.fetch_add(HEAP, Relaxed);
        let book = Arc::new(Book {
            counts,
            timed: OnceLock::new(),
        });
        let (at, end) = fit(0, bytes, (self.room)(), align)?;
        counts.add(bytes);
        let placed = Placed {
            book: book.clone(),
            bytes,
        };
        self.now = Some(Now {
            heap: heap.clone(),
            next: end,
            book,
        });
        Some((heap, at, placed))
    }
}

static SLABS: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs {
    counts: &COUNTS,
    room,
    align,
    now: None,
});

/// A heap and an offset in it, never placed before, for a buffer of
/// `size` bytes, and the place to keep with the copy; `None` for a copy to
/// commit on its own.
pub(crate) fn place(size: u64) -> Option<(ID3D12Heap, u64, Placed)> {
    let (heap, at, placed) = SLABS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .place(size, make)?;
    // The first copy of a new heap: no range is placed twice.
    if at == 0
        && crate::heapspeed::on()
        && let Some(block) = crate::heapspeed::watch(&heap, ROOM_TIMED)
    {
        let _ = placed.book.timed.set(block);
    }
    Some((heap, at, placed))
}

fn make() -> Option<ID3D12Heap> {
    let host = crate::host::host()?;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: HEAP,
        Properties: D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(error = ?made.err(), "host copies: no heap to place them in: each is made on its own (said once)")
        });
        return None;
    };
    // The card writes and reads these every frame, many with atomics. They are small, and
    // slow for good once Windows moves them to PC memory: they go last, like the targets.
    crate::residency::set_heap(&host.device, &heap, crate::residency::Priority::Critical);
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    crate::host::name(&heap, || "host copies of memory the GPU owns".to_owned());
    tracing::debug!(
        live_mb = COUNTS.live.load(Relaxed) >> 20,
        kept_mb = (COUNTS.kept.load(Relaxed) + HEAP) >> 20,
        "host copies: a heap made for copies of memory the GPU owns"
    );
    Some(heap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts() -> &'static Counts {
        Box::leak(Box::default())
    }

    #[test]
    fn copies_are_placed_one_after_another_on_64_kib() {
        assert_eq!(fit(0, 1, HEAP, ALIGN), Some((0, ALIGN)));
        assert_eq!(fit(ALIGN, 3 * ALIGN, HEAP, ALIGN), Some((ALIGN, 4 * ALIGN)));
        assert_eq!(fit(ALIGN + 1, ALIGN, HEAP, ALIGN), Some((2 * ALIGN, 3 * ALIGN)));
    }

    #[test]
    fn a_copy_on_4_kib_keeps_zeros_behind_it_and_is_never_larger() {
        assert_eq!(width_of(1, true), 2 * TIGHT);
        assert_eq!(width_of(TIGHT, true), 2 * TIGHT);
        assert_eq!(width_of(TIGHT + 1, true), 3 * TIGHT);
        assert_eq!(width_of(ALIGN, true), ALIGN, "none behind it on 64 KiB either");
        for len in (1..3 * ALIGN).step_by(97) {
            let (tight, wide) = (width_of(len, true), width_of(len, false));
            assert_eq!(wide, len.next_multiple_of(ALIGN));
            assert!(tight.is_multiple_of(TIGHT) && tight <= wide);
            assert!(tight - len >= TAIL.min(wide - len), "{len}");
            // A constant view's whole 256 bytes stay inside the buffer.
            assert!(len.next_multiple_of(256) <= tight);
        }
    }

    #[test]
    fn copies_on_4_kib_share_what_one_took_and_the_gain_is_counted() {
        let c = counts();
        let mut slabs = Slabs::<u32> { counts: c, room: || HEAP, align: || TIGHT, now: None };
        let a = slabs.place(2 * TIGHT, || Some(1)).unwrap();
        let b = slabs.place(3 * TIGHT, || unreachable!()).unwrap();
        assert_eq!((a.1, b.1, b.2.bytes()), (0, 2 * TIGHT, 3 * TIGHT));
        let read = || [&c.live, &c.copies, &c.wide].map(|n| n.load(Relaxed));
        assert_eq!(read(), [5 * TIGHT, 2, 2 * ALIGN]);
        drop(a);
        assert_eq!(read(), [3 * TIGHT, 1, ALIGN]);
        // The range let go is not placed again: its bytes are not zeros.
        let d = slabs.place(TIGHT, || unreachable!()).unwrap();
        assert_eq!(d.1, 5 * TIGHT);
        drop((b, d));
        assert_eq!(read(), [0, 0, 0]);
    }

    #[test]
    fn a_copy_that_does_not_fit_asks_for_a_new_heap() {
        for room in [HEAP, ROOM_TIMED] {
            assert_eq!(fit(room - ALIGN, ALIGN, room, ALIGN), Some((room - ALIGN, room)));
            assert_eq!(fit(room - ALIGN, ALIGN + 1, room, ALIGN), None);
            assert_eq!(fit(room, 1, room, ALIGN), None);
            assert_eq!(fit(u64::MAX - 1, ALIGN, room, ALIGN), None);
        }
    }

    /// The block timed is on a buffer's alignment and past every copy; with
    /// nothing timed, copies fill a heap to its end.
    #[test]
    fn copies_leave_the_block_timed_free_and_only_that() {
        const { assert!(ROOM_TIMED.is_multiple_of(ALIGN)) };
        for (room, copies) in [((|| HEAP) as fn() -> u64, 256), ((|| ROOM_TIMED) as fn() -> u64, 252)] {
            let mut slabs = Slabs::<u32> {
                counts: counts(),
                room,
                align: || ALIGN,
                now: None,
            };
            let mut heaps = 0;
            let mut in_first = 0;
            while heaps < 2 {
                let (heap, at, _) = slabs
                    .place(ALIGN, || {
                        heaps += 1;
                        Some(heaps)
                    })
                    .unwrap();
                assert!(at + ALIGN <= room());
                in_first += u32::from(heap == 1);
            }
            assert_eq!(in_first, copies);
        }
    }

    #[test]
    fn the_largest_copy_fits_a_fresh_heap_many_times() {
        const { assert!(LARGEST <= HEAP / 16 && LARGEST <= ROOM_TIMED / 15) };
        assert_eq!(fit(0, LARGEST, HEAP, ALIGN), Some((0, LARGEST)));
    }

    #[test]
    fn copies_and_heaps_are_counted_until_let_go() {
        let c = counts();
        let mut slabs = Slabs::<u32> {
            counts: c,
            room: || HEAP,
            align: || ALIGN,
            now: None,
        };
        let a = slabs.place(1, || Some(1)).unwrap();
        let b = slabs.place(ALIGN + 1, || unreachable!()).unwrap();
        assert_eq!((a.0, a.1, b.0, b.1), (1, 0, 1, ALIGN));
        assert_eq!(
            (c.live.load(Relaxed), c.kept.load(Relaxed)),
            (3 * ALIGN, HEAP)
        );
        assert!(slabs.place(LARGEST + 1, || unreachable!()).is_none());
        drop((a, b));
        assert_eq!(c.live.load(Relaxed), 0);
        // The heap placed in now is still kept.
        assert_eq!(c.kept.load(Relaxed), HEAP);
        slabs.now = None;
        assert_eq!(c.kept.load(Relaxed), 0);
    }

    /// Places 200,000 copies of 64 KiB, the `n`th let go `life(n)` copies
    /// later (never for `None`), and checks after each that the heaps kept
    /// stay within twice the most copies alive so far, the slack and the
    /// heap being filled. Returns the copies placed, those left to commit,
    /// and the bytes of copies alive and of heaps kept at the end.
    fn churn(life: impl Fn(u32) -> Option<u32>) -> (u32, u32, u64, u64) {
        let c = counts();
        let mut slabs = Slabs::<u32> {
            counts: c,
            room: || HEAP,
            align: || ALIGN,
            now: None,
        };
        let mut alive: std::collections::BTreeMap<u32, Vec<Placed>> = Default::default();
        let mut forever = Vec::new();
        let (mut placed, mut committed, mut most) = (0, 0, 0);
        for n in 0..200_000u32 {
            alive.remove(&n);
            match slabs.place(ALIGN, || Some(n)) {
                Some((_, _, p)) => {
                    placed += 1;
                    match life(n) {
                        Some(l) => alive.entry(n + l.max(1)).or_default().push(p),
                        None => forever.push(p),
                    }
                }
                None => committed += 1,
            }
            let (live, kept) = (c.live.load(Relaxed), c.kept.load(Relaxed));
            most = most.max(live);
            assert!(
                kept <= 2 * most + SLACK + HEAP,
                "kept {kept} most alive {most} at {n}"
            );
        }
        (
            placed,
            committed,
            c.live.load(Relaxed),
            c.kept.load(Relaxed),
        )
    }

    /// Copies let go after a few hundred others, as a frame's are: all are
    /// placed.
    #[test]
    fn short_lived_copies_are_all_placed() {
        let (placed, committed, _, kept) = churn(|n| Some(200 + n % 300));
        assert_eq!((placed, committed), (200_000, 0));
        // The copies of about two heaps alive at the end.
        assert!(kept <= 3 * HEAP, "kept {kept}");
    }

    /// Lifetimes from one copy to about 100,000, spread: the heaps kept stay
    /// within the bound, and every copy is placed or committed.
    #[test]
    fn staggered_lifetimes_stay_within_the_bound() {
        let (placed, committed, _, _) = churn(|n| Some(n.wrapping_mul(2_654_435_761) % 100_000));
        assert_eq!(placed + committed, 200_000);
    }

    /// One copy in seven kept for good pins every heap: past the bound the
    /// rest are committed on their own, and the heaps kept stay within it.
    #[test]
    fn copies_kept_for_good_fall_back_to_their_own_buffers() {
        let (placed, committed, _, _) = churn(|n| (n % 7 != 0).then_some(300));
        assert!(
            placed > 0 && committed > 0,
            "placed {placed} committed {committed}"
        );
    }
}
