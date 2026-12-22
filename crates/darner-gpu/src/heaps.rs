//! Host buffers cut from heaps of ours, for the buffers a frame makes and
//! lets go.
//!
//! A committed buffer is an allocation of the graphics kernel's on
//! Microsoft's runtime (`crate::made`): made and freed every frame by the
//! hundred, they keep the card at paging work. A placed buffer is a piece of
//! a heap that stays: making one maps nothing, and letting it go gives its
//! piece back for the next. vkd3d-proton cuts its buffers so by itself.
//!
//! A piece is whole multiples of 64 KiB, the alignment D3D12 places a
//! buffer on; it is given back when the host destroys the buffer, by a
//! private-data object of the buffer's that the host releases then (as
//! `crate::host`'s `Gone`). The layer lets a buffer go only once the
//! submissions that name it have finished (`crate::host::retire`, a list's
//! reset), so a piece is never taken again while the card may use it.
//!
//! What a piece holds when it is taken again is what the buffer before it
//! held: a committed buffer starts zeroed, a placed one does not. So only
//! buffers whose taker writes every byte it reads later are cut here: upload
//! memory the CPU fills, read-back buffers a copy fills, ray tracing's
//! structures, scratch, decoded inputs, instance arrays and compacted sizes
//! (zeroed by their maker), and a list's indirect arguments. Host copies of
//! title memory, which are read where nothing was written, stay committed
//! (the fed graphics heap's is placed over a heap of its own, new and
//! zeroed: `Host::uav_buffer_in_heap`).
//!
//! A piece may also be taken with no buffer in it ([`Tiles`]): the memory
//! that tiles of a reserved buffer are mapped to, ray tracing's structure
//! memory and positions' pool (`crate::sparse`), whose takers write every
//! byte before it is read too.
//!
//! **Heaps go back.** A piece is taken from the fullest heap that has room
//! for it, so that pieces gather in few heaps and the others empty. A heap
//! with every piece free is released, but for one spare of each kind kept
//! empty for the next buffers: made and let go every frame, they would
//! otherwise make and release a heap at the boundary, also while the card's
//! use is past the layer's target, where it stays on a small card. So
//! memory the reserved buffers give back is the card's again, but for one
//! heap. A heap's number stays its own while it lives (pieces name it); a released
//! one's number is taken by the next heap made. Releasing is safe once every
//! piece is free: a buffer's piece is given back when the host destroys the
//! buffer, and a [`Tiles`] only once no tile is mapped to it and no
//! submission may use it.
//!
//! **Made ahead** (`DARNER_HEAP_AHEAD`, on; `=0` as before). When a cut
//! leaves a kind's heaps with less free room than its line (its recent use
//! over [`LEAD_MS`], between [`AHEAD_LOW`] and two heaps) and fewer empty
//! heaps than its spares, the worker `darner-heap-ahead` makes the next heap
//! and installs it empty, so the take that would have made it on a frame
//! thread finds room. One making of a kind at a time: a take short of room
//! while another makes one waits for it (a second at most) and looks again.
//! So the worker runs at normal priority: below it, on a busy processor, a
//! draw would wait for a thread that gets no time.
//! A kind that grew twice within a minute keeps two empty heaps; the upload
//! kind keeps every heap while they hold at most [`UPLOAD_BOUND`], and [`UPLOAD_STOCK`] of them are made when the
//! worker starts. A card heap is made ahead only while the card's use stays
//! under its target with it, and (with give-back on) not near its budget.
//!
//! **Given back near the card's budget** (`DARNER_HEAPS_GIVE_BACK`, on;
//! `=0` as before). While the card's use is near or over its budget
//! (`crate::cardmem::pressed`: 90% of it, or past the target) the card kind
//! keeps no empty heap (one while it made a heap in the last
//! [`GRACE_MS`]), makes none ahead, and the worker releases the empty ones
//! past that within its 100 ms look ([`sweep`]), off the frame. A piece is
//! cut from the fullest heap with room and, in it, from the shortest free
//! piece long enough, so heaps empty and go. Free space inside a heap that
//! still holds a piece stays: a piece is never moved. A heap a take cannot
//! do without is still made (a draw never fails for it), counted, and said
//! at most once a minute.
//!
//! **The lock.** `POOLS` protects the table of heaps and their free pieces.
//! The driver call that makes a heap is made with no lock held; the heap is
//! installed under the lock afterwards, its number looked for again there
//! ([`take`]). A heap is released after the lock is let go ([`put_back`]).

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// A heap's size, and the largest buffer cut from one (larger ones are
/// committed, as before).
const HEAP: u64 = 128 << 20;
const MOST: u64 = 32 << 20;

/// The piece a buffer of `size` bytes takes (whole 64 KiB steps); `None`
/// where it is larger than [`MOST`] (the caller commits it).
fn piece_len(size: u64) -> Option<u64> {
    let len = size.max(1).next_multiple_of(STEP);
    (len <= MOST).then_some(len)
}
/// What a buffer is placed on (`D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT`).
const STEP: u64 = 64 << 10;

/// Where a buffer's memory is and how it is reached.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Kind {
    /// The card's memory; shaders may write it.
    Card = 0,
    /// Upload memory, mapped for writing.
    Upload = 1,
    /// Read-back memory.
    ReadBack = 2,
    /// System memory the CPU maps (write-back) and shaders read and write
    /// (`Host::shared_buffer`'s).
    Shared = 3,
}

impl Kind {
    /// Where its heaps lie, for `crate::hostmem`.
    fn place(self) -> crate::hostmem::Place {
        if self == Kind::Card { crate::hostmem::Place::Card } else { crate::hostmem::Place::Pc }
    }
}

struct Heap {
    heap: ID3D12Heap,
    free: Free,
}

impl Heap {
    fn empty(&self) -> bool {
        self.free.empty(HEAP)
    }
}

/// A heap's free pieces, apart from the heap (no device needed to test them).
struct Free {
    /// Offset to length, none touching another.
    pieces: BTreeMap<u64, u64>,
    /// Their bytes.
    bytes: u64,
}

impl Free {
    /// A new heap of `size` bytes whose first piece, `len` bytes at 0, is taken.
    fn first_taken(size: u64, len: u64) -> Free {
        let mut pieces = BTreeMap::new();
        if size > len {
            pieces.insert(len, size - len);
        }
        Free {
            pieces,
            bytes: size - len,
        }
    }

    /// The first free piece at least `len` long: its offset and length.
    fn fit(&self, len: u64) -> Option<(u64, u64)> {
        self.pieces
            .iter()
            .find(|&(_, &n)| n >= len)
            .map(|(&at, &n)| (at, n))
    }

    /// The shortest free piece at least `len` long (the first of equals):
    /// its offset and length (`DARNER_HEAPS_GIVE_BACK`).
    fn fit_best(&self, len: u64) -> Option<(u64, u64)> {
        self.pieces
            .iter()
            .filter(|&(_, &n)| n >= len)
            .min_by_key(|&(&at, &n)| (n, at))
            .map(|(&at, &n)| (at, n))
    }

    /// `len` bytes taken from the front of the free piece of `n` at `at` ([`Free::fit`]'s).
    fn take(&mut self, at: u64, n: u64, len: u64) {
        self.pieces.remove(&at);
        if n > len {
            self.pieces.insert(at + len, n - len);
        }
        self.bytes -= len;
    }

    /// A piece free again: joined with the free pieces beside it.
    fn give_back(&mut self, mut at: u64, mut len: u64) {
        self.bytes += len;
        if let Some((&before, &n)) = self.pieces.range(..at).next_back()
            && before + n == at
        {
            self.pieces.remove(&before);
            at = before;
            len += n;
        }
        if let Some(&n) = self.pieces.get(&(at + len)) {
            self.pieces.remove(&(at + len));
            len += n;
        }
        self.pieces.insert(at, len);
    }

    /// Every piece of a heap of `size` bytes is free.
    fn empty(&self, size: u64) -> bool {
        self.bytes == size
    }
}

#[derive(Default)]
struct Pool {
    /// By number; `None`: released, the number free for the next heap made.
    heaps: Vec<Option<Heap>>,
    /// Said once: no more heaps of this kind can be made.
    refused: bool,
}
// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Pool {}

static POOLS: Mutex<[Pool; 4]> = Mutex::new([
    Pool { heaps: Vec::new(), refused: false },
    Pool { heaps: Vec::new(), refused: false },
    Pool { heaps: Vec::new(), refused: false },
    Pool { heaps: Vec::new(), refused: false },
]);

/// Buffers placed, buffers given back, pieces lost (a buffer that took no
/// private data), heaps released.
static COUNT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn pools() -> std::sync::MutexGuard<'static, [Pool; 4]> {
    POOLS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A piece of `len` bytes of a heap of `kind`: the heap, its number and the
/// offset. Taken from the fullest heap with a free piece that long (module
/// comment, "Heaps go back"), first fit within it; a heap is made when none
/// has room.
///
/// `POOLS` protects the table only: the heap is made with no lock held, so
/// that a creation (a driver call of 128 MiB) never holds up the buffers the
/// host gives back ([`put_back`]) or another take that finds room. The made
/// heap is then installed under the lock, in a free number looked for again
/// (one may have been released meanwhile), with its first piece cut from it.
/// A heap is in `POOLS` only once installed, so nothing cuts from it or
/// releases it before. Two takes short of room at once make a heap each
/// (unless [`one_at_a_time`]); one that empties goes by the rule for empty
/// heaps, as any other.
#[track_caller]
fn take(device: &ID3D12Device, kind: Kind, len: u64) -> Option<(ID3D12Heap, usize, u64)> {
    if ahead() || give_back() {
        ahead_start();
    }
    match cut(kind, len) {
        Cut::Piece(piece) => return Some(piece),
        Cut::Refused => return None,
        Cut::NoRoom => {}
    }
    // `DARNER_HEAP_AHEAD`: one making of a kind at a time (the worker's
    // among them). A take that waited for another making looks again; one
    // that has the turn looks once more too, since a making may have ended
    // just before it.
    if ahead() {
        let Some(_turn) = making_turn(kind) else { return take(device, kind, len) };
        match cut(kind, len) {
            Cut::Piece(piece) => {
                if kind == Kind::Card && give_back() && crate::cardmem::pressed() {
                    gb_add(GB_RETRIED, 1);
                }
                return Some(piece);
            }
            Cut::Refused => return None,
            Cut::NoRoom => {}
        }
        return make(device, kind, len);
    }
    // One maker of each kind at a time: the others short of room wait for
    // their turn, then look again, since the heap made before may have room.
    let turn = one_at_a_time().then(|| TURNS[kind as usize].lock().unwrap_or_else(|e| e.into_inner()));
    if turn.is_some() {
        match cut(kind, len) {
            Cut::Piece(piece) => return Some(piece),
            Cut::Refused => return None,
            Cut::NoRoom => {}
        }
    }
    make(device, kind, len)
}

/// `DARNER_HEAP_ONE=1` (off unless asked): one heap of each kind is made at
/// a time; the other takes short of room wait for it, then look in it
/// ([`take`]). Off, each makes its own, which in a burst (entering the
/// world) is many heaps of 128 MiB asked of the driver at once. Trial
/// switch (from a port source's fork): promote it to default or remove it
/// after one release.
fn one_at_a_time() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("DARNER_HEAP_ONE").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("heaps of placed buffers: one of each kind is made at a time (DARNER_HEAP_ONE=1)");
        }
        on
    })
}

/// The turn to make a heap of each kind ([`one_at_a_time`]).
static TURNS: [Mutex<()>; 4] = [const { Mutex::new(()) }; 4];

/// What a look among the heaps there are found ([`cut`]).
enum Cut {
    /// A piece: the heap, its number and the offset.
    Piece((ID3D12Heap, usize, u64)),
    /// No heap has room, and no more can be made of this kind.
    Refused,
    /// No heap has room: one is to be made.
    NoRoom,
}

/// A piece of `len` bytes of a heap of `kind` there is ([`take`]).
fn cut(kind: Kind, len: u64) -> Cut {
    let best = give_back();
    let mut pools = pools();
    let pool = &mut pools[kind as usize];
    let fullest = pool
        .heaps
        .iter()
        .enumerate()
        .filter_map(|(i, h)| {
            let h = h.as_ref()?;
            let (at, n) = if best { h.free.fit_best(len)? } else { h.free.fit(len)? };
            Some((h.free.bytes, i, at, n))
        })
        .min_by_key(|&(free, ..)| free);
    if let Some((_, i, at, n)) = fullest
        && let Some(h) = pool.heaps[i].as_mut()
    {
        h.free.take(at, n, len);
        let piece = (h.heap.clone(), i, at);
        // `DARNER_HEAP_AHEAD`: room under the kind's line and fewer empty
        // heaps than it keeps: the next heap is made ahead, on the worker.
        let low = ahead() && {
            CUT[kind as usize].fetch_add(len, Ordering::Relaxed);
            short_of_room(pool, kind)
        };
        drop(pools);
        if low {
            ahead_want(kind);
        }
        return Cut::Piece(piece);
    }
    if pool.refused { Cut::Refused } else { Cut::NoRoom }
}

/// Microseconds since the start, for the hitch line (`crate::host`'s
/// `long_frame`); nothing zeroes them. Heaps made by the takes that needed
/// them, and takes that waited for another making ([`making_turn`]); what
/// the worker makes ahead is in neither.
pub(crate) static DEMAND_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static WAITED_US: AtomicU64 = AtomicU64::new(0);

/// A new heap of `kind`, installed with its first piece of `len` bytes cut
/// from it ([`take`]); `None` (said once) where the driver refuses it.
#[track_caller]
fn make(device: &ID3D12Device, kind: Kind, len: u64) -> Option<(ID3D12Heap, usize, u64)> {
    if ahead() || give_back() {
        note_grown(kind);
    }
    let began = std::time::Instant::now();
    let made = create(device, kind, "a heap of placed buffers");
    let ns = began.elapsed().as_nanos() as u64;
    DEMAND_US.fetch_add(ns / 1000, Ordering::Relaxed);
    if ahead() {
        a_add(A_DEMAND, 1);
        a_add(A_DEMAND_NS, ns);
        A_LONGEST.fetch_max(ns, Ordering::Relaxed);
    }
    let Some(heap) = made else {
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        if !pool.refused {
            pool.refused = true;
            tracing::warn!(kind = kind as usize, "no heap for placed buffers: buffers of this kind are committed from now on");
        }
        return None;
    };
    if kind == Kind::Card && give_back() && crate::cardmem::pressed() {
        made_past_budget();
    }
    let number = install(kind, Heap { heap: heap.clone(), free: Free::first_taken(HEAP, len) });
    Some((heap, number, 0))
}

/// The description of a heap of `kind`.
fn heap_desc(kind: Kind) -> D3D12_HEAP_DESC {
    D3D12_HEAP_DESC {
        SizeInBytes: HEAP,
        Properties: match kind {
            Kind::Card => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Kind::Upload => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() },
            Kind::ReadBack => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
            Kind::Shared => D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            },
        },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    }
}

/// A new heap of `kind`, counted, its residency set and named `name`, not
/// installed; `None` where the driver refuses it. No lock is held.
#[track_caller]
fn create(device: &ID3D12Device, kind: Kind, name: &'static str) -> Option<ID3D12Heap> {
    let desc = heap_desc(kind);
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = unsafe { device.CreateHeap(&desc, &mut heap) };
    let heap = made.ok().and(heap)?;
    crate::made::at("heap of placed buffers", HEAP);
    crate::hostmem::heap_of_pieces(kind.place(), HEAP);
    crate::residency::set_heap(
        device,
        &heap,
        if kind == Kind::Card { crate::residency::Priority::Critical } else { crate::residency::Priority::Low },
    );
    crate::host::name(&heap, || name.into());
    Some(heap)
}

/// `made` installed in `kind`'s table, in the first free number: that number.
fn install(kind: Kind, made: Heap) -> usize {
    let mut pools = pools();
    let pool = &mut pools[kind as usize];
    match pool.heaps.iter().position(Option::is_none) {
        Some(i) => {
            pool.heaps[i] = Some(made);
            i
        }
        None => {
            pool.heaps.push(Some(made));
            pool.heaps.len() - 1
        }
    }
}

/// Gives a placed buffer's piece back ([`put_back`]), counted.
fn give(kind: usize, heap: usize, at: u64, len: u64) {
    put_back(kind, heap, at, len);
    COUNT[1].fetch_add(1, Ordering::Relaxed);
}

/// A piece free again: joined with the free pieces beside it. A heap it
/// leaves empty is released unless it is its kind's spare (module comment,
/// "Heaps go back").
fn put_back(kind: usize, heap: usize, at: u64, len: u64) {
    let released = {
        let mut pools = pools();
        let pool = &mut pools[kind];
        let Some(Some(h)) = pool.heaps.get_mut(heap) else { return };
        h.free.give_back(at, len);
        // Spares kept: one, or with `DARNER_HEAP_AHEAD` the kind's
        // ([`spares`]; the upload kind every heap within its bound).
        let keep = if ahead() { keep_ahead(pool, kind) } else { 1 };
        let other_empty =
            || pool.heaps.iter().enumerate().filter(|&(i, h)| i != heap && h.as_ref().is_some_and(Heap::empty)).count() >= keep;
        if pool.heaps[heap].as_ref().is_some_and(Heap::empty) && other_empty() {
            pool.heaps[heap].take()
        } else {
            None
        }
    };
    // Dropped outside the lock: the host's release of the heap.
    if let Some(h) = released {
        let place = if kind == Kind::Card as usize { crate::hostmem::Place::Card } else { crate::hostmem::Place::Pc };
        crate::hostmem::heap_of_pieces_gone(place, HEAP);
        COUNT[3].fetch_add(1, Ordering::Relaxed);
        drop(h);
    }
}

/// The piece a placed buffer lies in, given back when the host destroys the
/// buffer: private data of the buffer, a minimal COM object (its first
/// field the table of `IUnknown`'s three methods). Its bytes are counted in
/// `pool` (`crate::hostmem`) while it is taken.
#[repr(C)]
struct Piece {
    methods: &'static Methods,
    refs: AtomicU32,
    pool: crate::hostmem::Pool,
    kind: Kind,
    heap: usize,
    at: u64,
    len: u64,
}

#[repr(C)]
struct Methods {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

static METHODS: Methods = Methods { query: Piece::query, add_ref: Piece::add_ref, release: Piece::release };

/// The key of a [`Piece`] in a buffer's private data.
const KEY: GUID = GUID::from_u128(0x8f3a_2c51_6d0b_4e7a_9c14_5b2e_71d8_a6f3);

impl Piece {
    unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if out.is_null() {
            return windows::Win32::Foundation::E_POINTER;
        }
        // SAFETY: the caller's pointers; `this` is a live `Piece`.
        unsafe {
            if !iid.is_null() && *iid == IUnknown::IID {
                Piece::add_ref(this);
                *out = this;
                return windows::Win32::Foundation::S_OK;
            }
            *out = std::ptr::null_mut();
        }
        windows::Win32::Foundation::E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        // SAFETY: a live `Piece`.
        unsafe { &*this.cast::<Piece>() }.refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        // SAFETY: a live `Piece`.
        let left = unsafe { &*this.cast::<Piece>() }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            // SAFETY: the last reference: made by `Box::into_raw` in `buffer`.
            let piece = unsafe { Box::from_raw(this.cast::<Piece>()) };
            crate::hostmem::piece_back(piece.pool, piece.kind.place(), piece.len);
            give(piece.kind as usize, piece.heap, piece.at, piece.len);
        }
        left
    }
}

/// A buffer of `size` bytes of `kind` for `pool`, placed in a heap of ours,
/// starting in `state` with `flags`; `None` where it is too large for one
/// or no heap can be made (the caller makes a committed one, as before).
/// Its bytes are not zeroed.
#[track_caller]
pub(crate) fn buffer(
    device: &ID3D12Device,
    kind: Kind,
    pool: crate::hostmem::Pool,
    size: u64,
    state: D3D12_RESOURCE_STATES,
    flags: D3D12_RESOURCE_FLAGS,
) -> Option<ID3D12Resource> {
    let len = piece_len(size)?;
    let (heap, number, at) = take(device, kind, len)?;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a heap of ours and a piece of it nothing else lies in.
    let placed = unsafe { device.CreatePlacedResource(&heap, at, &desc, state, None, &mut made) };
    let Some(buffer) = placed.as_ref().ok().and(made) else {
        give(kind as usize, number, at, len);
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                error = ?placed.err(),
                size,
                kind = kind as usize,
                "a buffer could not be placed in a heap of ours: committed instead (said once)"
            );
        });
        return None;
    };
    let piece = Box::into_raw(Box::new(Piece {
        methods: &METHODS,
        refs: AtomicU32::new(1),
        pool,
        kind,
        heap: number,
        at,
        len,
    }));
    // SAFETY: a COM object of ours, its first field its method table; the
    // `IUnknown` made here owns the reference it was made with.
    let unknown = unsafe { IUnknown::from_raw(piece.cast()) };
    // SAFETY: a plain call on a live buffer; the host takes a reference of
    // its own, and releases it when it destroys the buffer.
    if unsafe { buffer.SetPrivateDataInterface(&KEY, &unknown) }.is_err() {
        // The piece is given back when `unknown` goes, right here: keep it
        // out of the heap instead, so that nothing else is placed in it
        // while this buffer lives.
        std::mem::forget(unknown);
        COUNT[2].fetch_add(1, Ordering::Relaxed);
    }
    // Counted while taken; a lost piece stays counted, as it stays taken.
    crate::hostmem::piece(pool, kind.place(), len);
    COUNT[0].fetch_add(1, Ordering::Relaxed);
    Some(buffer)
}

/// A piece of a heap of ours with no buffer placed in it: memory that tiles of a reserved
/// resource are mapped to (`crate::sparse`). Counted in its pool (`crate::hostmem`) while it is
/// held, and given back when it is dropped: its holder drops it only once no tile is mapped to
/// it and no submission that may use it is running, so a piece is never another buffer's while
/// the card may reach it through a mapping.
/// A piece that was one buffer's is another's only in a later submission: D3D12 needs no
/// aliasing barrier there ("the synchronization definition of ExecuteCommandLists is equivalent
/// to an aliasing barrier", `CreatePlacedResource`), and a buffer needs no initialization.
pub(crate) struct Tiles {
    heap: ID3D12Heap,
    number: usize,
    at: u64,
    len: u64,
    kind: Kind,
    pool: crate::hostmem::Pool,
}

// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Tiles {}
// SAFETY: as above.
unsafe impl Sync for Tiles {}

impl Tiles {
    /// The heap it lies in.
    pub(crate) fn heap(&self) -> &ID3D12Heap {
        &self.heap
    }

    /// Its offset in the heap, in bytes (on 64 KiB, a tile's size).
    pub(crate) fn at(&self) -> u64 {
        self.at
    }
}

impl Drop for Tiles {
    fn drop(&mut self) {
        crate::hostmem::piece_back(self.pool, self.kind.place(), self.len);
        put_back(self.kind as usize, self.number, self.at, self.len);
    }
}

/// A piece of `len` bytes (whole 64 KiB tiles, at most the largest piece a buffer is cut from)
/// of a heap of `kind` for `pool`, with no buffer in it; `None` where it is larger or no heap
/// has room and none can be made.
pub(crate) fn tiles(device: &ID3D12Device, kind: Kind, pool: crate::hostmem::Pool, len: u64) -> Option<Tiles> {
    if len == 0 || !len.is_multiple_of(STEP) || len > MOST {
        return None;
    }
    let (heap, number, at) = take(device, kind, len)?;
    crate::hostmem::piece(pool, kind.place(), len);
    Some(Tiles { heap, number, at, len, kind, pool })
}

/// For the line of `crate::made`: buffers placed and given back since the
/// start, pieces lost, heaps held, heaps released since the start.
pub(crate) fn counts() -> [u64; 5] {
    let heaps = pools().iter().map(|p| p.heaps.iter().flatten().count() as u64).sum();
    [
        COUNT[0].load(Ordering::Relaxed),
        COUNT[1].load(Ordering::Relaxed),
        COUNT[2].load(Ordering::Relaxed),
        heaps,
        COUNT[3].load(Ordering::Relaxed),
    ]
}

// ------------------------------------------------------------- made ahead

/// `DARNER_HEAP_AHEAD` (on unless `=0`, read once): heaps made ahead on a
/// worker (module comment, "Made ahead").
fn ahead() -> bool {
    crate::perf_flags::heap_ahead()
}

/// Free bytes of a kind's heaps under which the next is made ahead, at
/// least: the line is the kind's recent use over [`LEAD_MS`] (its peak
/// rate, decaying), between this and two heaps.
const AHEAD_LOW: u64 = 48 << 20;
/// How far ahead of its use a kind's room is kept: a heap's making takes up
/// to a few hundred ms under a load's storage burst.
const LEAD_MS: u64 = 1_000;
/// A kind that grew twice within this long keeps two empty heaps.
const GREW_TWICE_MS: u64 = 60_000;
/// The upload heaps are not released while they hold no more than this.
const UPLOAD_BOUND: u64 = 1 << 30;
/// Upload heaps made when the worker starts (within [`UPLOAD_BOUND`]).
const UPLOAD_STOCK: u64 = 4;
/// How long a take short of room waits for another making of its kind
/// before it makes its own.
const TURN_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

fn ms_now() -> u64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

/// Bytes cut per kind since the start, and its use rate (bytes/s, the
/// peak decaying a tenth a look of the worker).
static CUT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static RATE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Per kind: when (ms, 0 never) its last two heaps were made.
static GREW: Mutex<[[u64; 2]; 4]> = Mutex::new([[0; 2]; 4]);

/// The kind's line ([`AHEAD_LOW`]).
fn line(kind: Kind) -> u64 {
    line_of(RATE[kind as usize].load(Ordering::Relaxed))
}

fn line_of(rate: u64) -> u64 {
    (rate.saturating_mul(LEAD_MS) / 1000).clamp(AHEAD_LOW, 2 * HEAP)
}

/// Empty heaps a kind keeps with heaps made ahead: two if it grew twice
/// within [`GREW_TWICE_MS`] or its use over [`LEAD_MS`] is past a heap,
/// else one.
fn spares(kind: usize) -> usize {
    let [a, b] = GREW.lock().unwrap_or_else(|e| e.into_inner())[kind];
    spares_of(a, b, ms_now(), RATE[kind].load(Ordering::Relaxed))
}

fn spares_of(a: u64, b: u64, now: u64, rate: u64) -> usize {
    let twice = a != 0 && b != 0 && now.saturating_sub(a.min(b)) < GREW_TWICE_MS;
    if twice || rate.saturating_mul(LEAD_MS) / 1000 > HEAP { 2 } else { 1 }
}

/// Under the lock: the empty heaps `put_back` leaves `pool` of `kind`
/// with ahead on: [`spares`], and for the upload kind every heap while
/// they hold at most [`UPLOAD_BOUND`].
fn keep_ahead(pool: &Pool, kind: usize) -> usize {
    if kind == Kind::Upload as usize && held_bytes(pool) <= UPLOAD_BOUND { usize::MAX } else { spares(kind) }
}

fn held_bytes(pool: &Pool) -> u64 {
    pool.heaps.iter().flatten().count() as u64 * HEAP
}

/// A heap of `kind` is being made (on demand or ahead).
fn note_grown(kind: Kind) {
    let mut g = GREW.lock().unwrap_or_else(|e| e.into_inner());
    let k = &mut g[kind as usize];
    *k = [k[1], ms_now().max(1)];
}

/// Whether a heap of `kind` was made in the last `ms`.
fn grew_within(kind: usize, ms: u64) -> bool {
    let last = GREW.lock().unwrap_or_else(|e| e.into_inner())[kind][1];
    last != 0 && ms_now().saturating_sub(last) < ms
}

/// Under the lock: whether `pool` of `kind` is short of room ahead.
fn short_of_room(pool: &Pool, kind: Kind) -> bool {
    let (free, empty) =
        pool.heaps.iter().flatten().fold((0u64, 0usize), |(f, e), h| (f + h.free.bytes, e + usize::from(h.empty())));
    free < line(kind) && empty < keep_now(kind as usize)
}

/// One making of a kind's heap at a time, whoever makes it.
static MAKING: Mutex<[bool; 4]> = Mutex::new([false; 4]);
static MADE: std::sync::Condvar = std::sync::Condvar::new();

/// Held while making a heap of its kind (`usize::MAX`: a take that gave up
/// waiting holds none).
struct MakingGuard(usize);

impl Drop for MakingGuard {
    fn drop(&mut self) {
        if self.0 < 4 {
            MAKING.lock().unwrap_or_else(|e| e.into_inner())[self.0] = false;
            MADE.notify_all();
        }
    }
}

/// The turn to make a heap of `kind` without waiting, if no one makes one.
fn making_try(kind: Kind) -> Option<MakingGuard> {
    let k = kind as usize;
    let mut m = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    if m[k] {
        return None;
    }
    m[k] = true;
    Some(MakingGuard(k))
}

/// `Some`: make it (no other making of `kind`, or another one still making
/// after [`TURN_WAIT`]). `None`: another making ended while this waited:
/// take again.
fn making_turn(kind: Kind) -> Option<MakingGuard> {
    let k = kind as usize;
    let mut m = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    if !m[k] {
        m[k] = true;
        return Some(MakingGuard(k));
    }
    let began = std::time::Instant::now();
    while m[k] && began.elapsed() < TURN_WAIT {
        m = MADE.wait_timeout(m, std::time::Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
    }
    let ns = began.elapsed().as_nanos() as u64;
    WAITED_US.fetch_add(ns / 1000, Ordering::Relaxed);
    a_add(A_WAITED, 1);
    a_add(A_WAITED_NS, ns);
    if m[k] {
        a_add(A_GAVE_UP, 1);
        return Some(MakingGuard(usize::MAX));
    }
    None
}

/// The worker, started at the first take with either switch on.
fn ahead_start() {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        if let Err(e) = std::thread::Builder::new().name("darner-heap-ahead".into()).spawn(ahead_worker) {
            tracing::warn!(error = %e, "DARNER_HEAP_AHEAD: no worker thread; heaps are made on demand as before");
        }
    });
}

/// Counts since the last line: heaps made on demand (count, ns), made ahead
/// (count, ns), card heaps not made ahead for the card's memory, takes
/// that waited for another making (count, ns) and gave up after
/// [`TURN_WAIT`], upload heaps stocked at the start; give-back: card heaps
/// released, made on demand near the budget, found room at the second look.
const A_DEMAND: usize = 0;
const A_DEMAND_NS: usize = 1;
const A_AHEAD: usize = 2;
const A_AHEAD_NS: usize = 3;
const A_REFUSED: usize = 4;
const A_WAITED: usize = 5;
const A_WAITED_NS: usize = 6;
const A_GAVE_UP: usize = 7;
const A_STOCKED: usize = 8;
const GB_GIVEN: usize = 9;
const GB_PAST: usize = 10;
const GB_RETRIED: usize = 11;
const A_N: usize = 12;
static A_COUNTS: [AtomicU64; A_N] = [const { AtomicU64::new(0) }; A_N];
static A_LONGEST: AtomicU64 = AtomicU64::new(0);

fn a_add(at: usize, n: u64) {
    A_COUNTS[at].fetch_add(n, Ordering::Relaxed);
}

fn gb_add(at: usize, n: u64) {
    a_add(at, n);
}

static WANT: [std::sync::atomic::AtomicBool; 4] = [const { std::sync::atomic::AtomicBool::new(false) }; 4];
static WAKE_LOCK: Mutex<bool> = Mutex::new(false);
static WAKE: std::sync::Condvar = std::sync::Condvar::new();

/// A cut left `kind` short of room: the worker is woken for it.
fn ahead_want(kind: Kind) {
    if WANT[kind as usize].swap(true, Ordering::Relaxed) {
        return;
    }
    ahead_start();
    *WAKE_LOCK.lock().unwrap_or_else(|e| e.into_inner()) = true;
    WAKE.notify_one();
}

const KINDS: [Kind; 4] = [Kind::Card, Kind::Upload, Kind::ReadBack, Kind::Shared];

/// At normal priority: draws wait for its makings ([`making_turn`]).
fn ahead_worker() {
    if ahead() {
        upload_stock();
    }
    let mut last = std::time::Instant::now();
    let mut last_cut = [0u64; 4];
    loop {
        {
            // Woken by a take short of room, else a look every 100 ms.
            let mut woken = WAKE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if !*woken {
                woken = WAKE.wait_timeout(woken, std::time::Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
            }
            *woken = false;
        }
        // Each kind's use rate: the peak, decaying a tenth a look.
        let dt = last.elapsed().as_secs_f64().max(0.01);
        last = std::time::Instant::now();
        for k in 0..4 {
            let cut = CUT[k].load(Ordering::Relaxed);
            let now_rate = (cut.saturating_sub(last_cut[k]) as f64 / dt) as u64;
            last_cut[k] = cut;
            let r = RATE[k].load(Ordering::Relaxed);
            RATE[k].store(now_rate.max(r - r / 10), Ordering::Relaxed);
        }
        // `DARNER_HEAPS_GIVE_BACK`: the card's figures looked at (once a
        // frame at most, `crate::cardmem`), and near the budget the card
        // kind's empty heaps past what it keeps there released, here, off
        // the frame. Under it nothing is swept.
        if give_back() {
            let _ = crate::cardmem::figures();
            if crate::cardmem::pressed() {
                sweep(Kind::Card, keep_now(Kind::Card as usize));
            }
        }
        if !ahead() {
            continue;
        }
        for kind in KINDS {
            // A kind in use is looked at whether asked or not (the line
            // moves with the rate); at most two heaps of it a look.
            let asked = WANT[kind as usize].swap(false, Ordering::Relaxed);
            if asked || CUT[kind as usize].load(Ordering::Relaxed) != 0 {
                for _ in 0..2 {
                    if !ahead_make(kind) {
                        break;
                    }
                }
            }
        }
    }
}

/// Whether a card heap made now would take the use near its budget or past
/// its target: not made ahead then.
fn card_refuses_ahead() -> bool {
    if give_back() {
        if crate::cardmem::pressed() {
            return true;
        }
        // One more heap would be near the budget: the sweep would release
        // it again.
        let (used, budget) = crate::cardmem::pressure_figures();
        if budget > 0 && used + HEAP >= budget / 100 * crate::cardmem::NEAR_PCT {
            return true;
        }
    }
    !crate::cardmem::may_grow(HEAP)
}

/// The worker: the next heap of `kind`, if its heaps are still short of
/// room; whether one was made.
fn ahead_make(kind: Kind) -> bool {
    {
        let pools = pools();
        let pool = &pools[kind as usize];
        if pool.refused || !short_of_room(pool, kind) {
            return false;
        }
        if kind == Kind::Upload && held_bytes(pool) + HEAP > UPLOAD_BOUND {
            return false;
        }
    }
    if kind == Kind::Card && card_refuses_ahead() {
        a_add(A_REFUSED, 1);
        return false;
    }
    // A take of this kind making one now: that one serves.
    let Some(_making) = making_try(kind) else { return false };
    let Some(host) = crate::host::host_if_initialized() else { return false };
    note_grown(kind);
    let began = std::time::Instant::now();
    let Some(heap) = create(&host.device, kind, "a heap of placed buffers (made ahead)") else { return false };
    a_add(A_AHEAD, 1);
    a_add(A_AHEAD_NS, began.elapsed().as_nanos() as u64);
    install(kind, Heap { heap, free: Free::first_taken(HEAP, 0) });
    true
}

/// The worker's start: the upload kind stocked with [`UPLOAD_STOCK`] empty
/// heaps, within its bound, before the world loads; one at a time, with the
/// kind's making held.
fn upload_stock() {
    let Some(host) = crate::host::host_if_initialized() else { return };
    for _ in 0..UPLOAD_STOCK {
        let held = held_bytes(&pools()[Kind::Upload as usize]);
        if held / HEAP >= UPLOAD_STOCK || held + HEAP > UPLOAD_BOUND {
            break;
        }
        let Some(_making) = making_try(Kind::Upload) else { break };
        let Some(heap) = create(&host.device, Kind::Upload, "a heap of placed buffers (upload, stocked at start)") else {
            break;
        };
        a_add(A_STOCKED, 1);
        install(Kind::Upload, Heap { heap, free: Free::first_taken(HEAP, 0) });
    }
}

// -------------------------------------------------------------- give back

/// While the card kind made a heap within this long, it keeps one empty
/// heap near the budget (not none).
const GRACE_MS: u64 = 10_000;
/// A heap made on demand near the budget is said at most once in this long.
const PAST_SAY_MS: u64 = 60_000;

/// `DARNER_HEAPS_GIVE_BACK` (on unless `=0`, read once): empty card heaps
/// given back near the card's budget (module comment).
fn give_back() -> bool {
    crate::perf_flags::heaps_give_back()
}

/// Empty heaps a kind keeps: `old` (its rule otherwise), or near the
/// card's budget for the card kind with give-back on, none, one while it
/// `grew` within [`GRACE_MS`].
fn keep_spares(old: usize, on: bool, pressed: bool, grew: bool) -> usize {
    if on && pressed { usize::from(grew).min(old) } else { old }
}

/// [`keep_spares`] of `kind` now.
fn keep_now(kind: usize) -> usize {
    let old = if ahead() { spares(kind) } else { 1 };
    let on = give_back() && kind == Kind::Card as usize;
    if !on {
        return old;
    }
    keep_spares(old, on, crate::cardmem::pressed(), grew_within(kind, GRACE_MS))
}

/// Of a kind's heaps (number, whether empty), the numbers of the empty ones
/// past the first `keep` empty ones: those to release.
fn sweep_pick(heaps: impl Iterator<Item = (usize, bool)>, keep: usize) -> Vec<usize> {
    heaps.filter(|&(_, empty)| empty).map(|(i, _)| i).skip(keep).collect()
}

/// Releases `kind`'s empty heaps past `keep` ([`sweep_pick`]), outside the
/// lock; how many. An empty heap holds no piece, and a piece goes back only
/// once no submission may use it (module comment), so none is in use.
fn sweep(kind: Kind, keep: usize) -> u64 {
    let gone: Vec<Heap> = {
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        let heaps = pool.heaps.iter().enumerate().filter_map(|(i, h)| h.as_ref().map(|h| (i, h.empty())));
        let numbers = sweep_pick(heaps, keep);
        numbers.into_iter().filter_map(|i| pool.heaps[i].take()).collect()
    };
    let n = gone.len() as u64;
    for h in gone {
        crate::hostmem::heap_of_pieces_gone(kind.place(), HEAP);
        COUNT[3].fetch_add(1, Ordering::Relaxed);
        drop(h);
    }
    gb_add(GB_GIVEN, n);
    n
}

/// When (ms; `u64::MAX` never) the last heap made near the budget was said.
static PAST_SAID: AtomicU64 = AtomicU64::new(u64::MAX);

/// Whether a thing last said at `last` (ms; `u64::MAX` never) is said again
/// at `now`: once per `every`; `last` set to `now` if so.
fn due(last: &AtomicU64, now: u64, every: u64) -> bool {
    let was = last.load(Ordering::Relaxed);
    (was == u64::MAX || now >= was.saturating_add(every))
        && last.compare_exchange(was, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

/// A card heap made on demand with the card near its budget: no heap had
/// room, and the take cannot fail. Counted, said at most once a minute.
fn made_past_budget() {
    gb_add(GB_PAST, 1);
    if due(&PAST_SAID, ms_now(), PAST_SAY_MS) {
        let (used, budget) = crate::cardmem::pressure_figures();
        let (held, free) = {
            let pools = pools();
            let p = &pools[Kind::Card as usize];
            (p.heaps.iter().flatten().count(), p.heaps.iter().flatten().map(|h| h.free.bytes).sum::<u64>())
        };
        tracing::warn!(
            "card memory near its budget: the card's use {} of a budget of {} MB, and a {} MiB card heap of placed \
             buffers was made on demand: no free piece long enough in the {held} held ({} MB free in them); a draw \
             needs it, so it is made (said at most once a minute)",
            used >> 20,
            budget >> 20,
            HEAP >> 20,
            free >> 20,
        );
    }
}

// ------------------------------------------------------------------ line

/// The 5 s line of the frame meter, with either switch on: the counts
/// since the last line.
pub(crate) fn ahead_line() {
    if !ahead() && !give_back() {
        return;
    }
    let c: [u64; A_N] = std::array::from_fn(|i| A_COUNTS[i].swap(0, Ordering::Relaxed));
    let ms = |ns: u64| ns as f64 / 1e6;
    let (held, free): ([usize; 4], [u64; 4]) = {
        let pools = pools();
        (
            std::array::from_fn(|k| pools[k].heaps.iter().flatten().count()),
            std::array::from_fn(|k| pools[k].heaps.iter().flatten().map(|h| h.free.bytes).sum()),
        )
    };
    let (used, budget) = crate::cardmem::pressure_figures();
    tracing::debug!(
        "heaps of placed buffers (DARNER_HEAP_AHEAD={}, DARNER_HEAPS_GIVE_BACK={}) since the last line: made on demand \
         {} ({:.1} ms, longest {:.1} ms), made ahead {} ({:.1} ms), card heaps not made ahead for the card's memory {}, \
         takes that waited for another making {} ({:.1} ms; gave up {}), upload heaps stocked {}; card heaps released \
         empty {}, made on demand near the budget {} (room at the second look {}); the card near its budget now {} \
         (use {} of {} MB); heaps held card/upload/read-back/shared {:?}, free in them {:?} MB",
        u8::from(ahead()),
        u8::from(give_back()),
        c[A_DEMAND],
        ms(c[A_DEMAND_NS]),
        ms(A_LONGEST.swap(0, Ordering::Relaxed)),
        c[A_AHEAD],
        ms(c[A_AHEAD_NS]),
        c[A_REFUSED],
        c[A_WAITED],
        ms(c[A_WAITED_NS]),
        c[A_GAVE_UP],
        c[A_STOCKED],
        c[GB_GIVEN],
        c[GB_PAST],
        c[GB_RETRIED],
        if crate::cardmem::pressed() { "yes" } else { "no" },
        used >> 20,
        budget >> 20,
        held,
        free.map(|b| b >> 20),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The turn that `take` holds while it makes a heap: two threads short of
    /// room, one at a time, the second one finds the heap of the first.
    #[test]
    fn a_second_taker_short_of_room_looks_again_after_the_turn() {
        use std::sync::atomic::AtomicUsize;
        let turn = Mutex::new(());
        let heaps = AtomicUsize::new(0);
        let room = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    if room.load(Ordering::SeqCst) > 0 {
                        return;
                    }
                    let _t = turn.lock().unwrap();
                    if room.load(Ordering::SeqCst) > 0 {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    heaps.fetch_add(1, Ordering::SeqCst);
                    room.store(1, Ordering::SeqCst);
                });
            }
        });
        assert_eq!(heaps.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_line_is_the_use_over_the_lead_between_its_bounds() {
        assert_eq!(line_of(0), AHEAD_LOW);
        assert_eq!(line_of(100 << 20), 100 << 20);
        assert_eq!(line_of(u64::MAX), 2 * HEAP);
    }

    #[test]
    fn a_kind_that_grew_twice_in_a_minute_keeps_two_spares() {
        assert_eq!(spares_of(0, 0, 100_000, 0), 1);
        assert_eq!(spares_of(0, 90_000, 100_000, 0), 1, "grew once");
        assert_eq!(spares_of(50_000, 90_000, 100_000, 0), 2);
        assert_eq!(spares_of(10_000, 90_000, 100_000, 0), 1, "the first growth over a minute ago");
        assert_eq!(spares_of(0, 0, 100_000, 2 * HEAP), 2, "its use is past a heap");
    }

    #[test]
    fn near_the_budget_the_card_keeps_no_spare_but_after_a_growth() {
        assert_eq!(keep_spares(2, true, true, false), 0);
        assert_eq!(keep_spares(2, true, true, true), 1);
        assert_eq!(keep_spares(2, true, false, false), 2, "under the budget");
        assert_eq!(keep_spares(1, false, true, false), 1, "give-back off");
    }

    #[test]
    fn a_sweep_releases_the_empty_heaps_past_those_kept() {
        let heaps = [(0, false), (1, true), (2, true), (3, false), (4, true)];
        assert_eq!(sweep_pick(heaps.into_iter(), 0), [1, 2, 4]);
        assert_eq!(sweep_pick(heaps.into_iter(), 1), [2, 4]);
        assert!(sweep_pick(heaps.into_iter(), 3).is_empty());
    }

    #[test]
    fn the_best_fit_takes_the_shortest_free_piece_that_fits() {
        let mut free = Free::first_taken(HEAP, 0);
        // Free: [0, 4 steps) taken, [4, 6) free, [6, 7) taken, [7, ..) free.
        free.take(0, HEAP, 7 * STEP);
        free.give_back(4 * STEP, 2 * STEP);
        assert_eq!(free.fit(STEP), Some((4 * STEP, 2 * STEP)));
        assert_eq!(free.fit_best(STEP), Some((4 * STEP, 2 * STEP)));
        assert_eq!(free.fit_best(3 * STEP), Some((7 * STEP, HEAP - 7 * STEP)));
        // Two free pieces, the later one shorter.
        free.take(7 * STEP, HEAP - 7 * STEP, HEAP - 8 * STEP);
        assert_eq!(free.fit(STEP), Some((4 * STEP, 2 * STEP)));
        assert_eq!(free.fit_best(STEP), Some((HEAP - STEP, STEP)));
    }

    #[test]
    fn near_the_budget_from_90_percent_or_past_the_target() {
        use crate::cardmem::{Figures, near_budget};
        const GB: u64 = 1 << 30;
        let near = |budget: u64, used: u64| near_budget(&Figures { budget, system: budget, used });
        assert!(!near(16 * GB, 16 * GB / 100 * 89));
        assert!(near(16 * GB, 16 * GB / 100 * 90));
        assert!(near(16 * GB, 17 * GB), "over the budget");
        // A small budget: the target (budget less 256 MB) is under 90%.
        let (budget, used) = (2 * GB, 2 * GB - (230 << 20));
        assert!(used < budget / 100 * 90);
        assert!(near(budget, used));
    }

    #[test]
    fn a_piece_is_whole_steps_up_to_the_largest() {
        assert_eq!(piece_len(0), Some(STEP));
        assert_eq!(piece_len(STEP + 1), Some(2 * STEP));
        assert_eq!(piece_len(MOST - 1), Some(MOST));
        assert_eq!(piece_len(MOST), Some(MOST));
        // Larger buffers are committed, not placed.
        assert_eq!(piece_len(MOST + 1), None);
    }

    /// A heap as large as its largest piece: that piece fills it and
    /// leaves no free piece behind.
    #[test]
    fn a_heap_filled_by_one_piece_is_empty_once_it_is_back() {
        let mut free = Free::first_taken(MOST, MOST);
        assert!(free.pieces.is_empty());
        assert!(!free.empty(MOST));
        assert_eq!(free.fit(STEP), None);
        free.give_back(0, MOST);
        assert!(free.empty(MOST));
        assert_eq!(free.pieces.iter().collect::<Vec<_>>(), [(&0, &MOST)]);
    }

    #[test]
    fn a_heap_is_empty_only_after_its_last_piece_is_back() {
        let mut free = Free::first_taken(HEAP, STEP);
        let mut taken = vec![(0, STEP)];
        for len in [3 * STEP, 8 * STEP, 100 * STEP] {
            let (at, n) = free.fit(len).expect("room");
            free.take(at, n, len);
            taken.push((at, len));
        }
        // The rest of the heap, so that no byte is free.
        let (at, n) = free.fit(STEP).expect("room");
        free.take(at, n, n);
        taken.push((at, n));
        assert_eq!(free.bytes, 0);
        // Back out of order, the last one between two free pieces.
        for &i in &[0, 2, 4, 1] {
            let (at, len) = taken[i];
            free.give_back(at, len);
            assert!(!free.empty(HEAP));
        }
        let (at, len) = taken[3];
        free.give_back(at, len);
        assert!(free.empty(HEAP));
        assert_eq!(free.pieces.iter().collect::<Vec<_>>(), [(&0, &HEAP)]);
    }
}
