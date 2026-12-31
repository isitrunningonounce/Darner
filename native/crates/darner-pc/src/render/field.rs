//! A stretch of the card's addresses that is dealt out in pieces, with memory behind those that are used ([`Field`]): the structures rays
//! are traced through, and what is kept beside them.
//!
//! A buffer takes addresses only. Memory of the card comes behind it by the block, each with a heap of its own, when a piece lies there, and
//! goes again some seconds after the last piece did. So the span can be as long as anybody ever wants, and a program that reads past a piece
//! reads nothing or something else of the same buffer, but never an address that is nobody's. Pieces are dealt out from the front, where
//! there is memory already if they fit, so what is used stays together and the blocks behind it run empty.
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::w;

use super::card;
use super::mapper::{Mapper, Row};
use super::space::buffer_desc;
use crate::d3d::err;

const TILE: u64 = 64 << 10;
/// What has memory or has none: a heap. (Small, as pieces scatter: one keeps all of its block. A heap only the card sees takes 0.2 ms.)
const BLOCK: u64 = 2 << 20;
const TILES: u32 = (BLOCK / TILE) as u32;
/// Pieces begin on multiples of this, as structures have to.
pub(super) const ALIGN: u64 = 256;
/// Frames after which no list uses what was given back any more.
pub(super) const FRAMES: u64 = 6;
/// Frames a block keeps its memory with nothing in it, if that is not too long ([`card::is_done_with`]). (Whoever drives through a town comes for it
/// again at once.)
const KEPT: u64 = 300;

/// See the module. Places are counted from its beginning.
pub(super) struct Field {
    device: ID3D12Device,
    mapper: Arc<Mapper>,
    resource: ID3D12Resource,
    pub(super) va: u64,
    books: Mutex<Books>,
}

#[derive(Default)]
struct Block {
    heap: Option<ID3D12Heap>,
    /// How many pieces with memory lie in it, wholly or in part.
    pieces: u32,
}

/// What of a piece is given back.
#[derive(Clone, Copy, PartialEq)]
struct Of {
    addresses: bool,
    memory: bool,
}

struct Books {
    /// Addresses nobody has: where they begin and how many.
    free: BTreeMap<u64, u64>,
    /// Given back in which frame: where, how much, and what of it.
    leaving: VecDeque<(u64, u64, u64, Of)>,
    blocks: Box<[Block]>,
    /// Blocks whose last piece went, in which frame and when.
    empty: VecDeque<(u64, u32, Instant)>,
    /// Memory nothing leads to any more once the mapper has come so far.
    gone: VecDeque<(u64, ID3D12Heap)>,
    /// Bytes of addresses dealt out, and blocks with memory.
    taken: u64,
    backed: u64,
}

// SAFETY: D3D12 objects are free-threaded; the rest is a mutex.
unsafe impl Send for Field {}
// SAFETY: as above.
unsafe impl Sync for Field {}

impl Drop for Field {
    fn drop(&mut self) {
        self.mapper.settle();
    }
}

/// The blocks some bytes lie in.
fn blocks_of(at: u64, bytes: u64) -> std::ops::Range<usize> {
    (at / BLOCK) as usize..((at + bytes.max(1) - 1) / BLOCK) as usize + 1
}

impl Books {
    /// Addresses for a piece: the first place that is long enough and has memory already, else the first one. `behind`: the end
    /// of the last one that is long enough. (Not where there is memory already: that is among those that go soon.)
    fn addresses(&mut self, bytes: u64, behind: bool) -> Option<u64> {
        let within = |at: u64, len: u64| if behind { at + len - bytes } else { at };
        let fits = |(_, len): &(&u64, &u64)| **len >= bytes;
        let ready = |(at, _): &(&u64, &u64)| self.blocks.get(blocks_of(**at, bytes)).is_some_and(|b| b.iter().all(|b| b.heap.is_some()));
        // (Some thousands at the most, and few are taken in a frame.)
        let all = || self.free.iter().filter(fits);
        let found = if behind {
            let tail = all().next_back();
            if super::rt_budget::transitioning() {
                self.free.iter().rev().take(16).filter(fits).find(|(at, len)| {
                    let to = **at + **len - bytes;
                    self.blocks[blocks_of(to, bytes)].iter().all(|b| b.heap.is_some())
                }).or(tail)
            } else { tail }
        } else { all().find(ready).or_else(|| all().next()) };
        let (&from, &len) = found?;
        let at = within(from, len);
        self.free.remove(&from);
        for (from, to) in [(from, at), (at + bytes, from + len)] {
            if to > from {
                self.free.insert(from, to - from);
            }
        }
        self.taken += bytes;
        Some(at)
    }

    fn join(&mut self, at: u64, bytes: u64) {
        self.taken -= bytes;
        let (mut at, mut len) = (at, bytes);
        if let Some((&before, &its)) = self.free.range(..at).next_back()
            && before + its == at
        {
            self.free.remove(&before);
            (at, len) = (before, its + len);
        }
        if let Some(its) = self.free.remove(&(at + len)) {
            len += its;
        }
        self.free.insert(at, len);
    }
}

impl Field {
    /// `span` bytes of addresses, of which the last tile is never dealt out. `structures`: rays are traced through what lies in it. Memory is
    /// put behind it through `mapper`, for which queues that run lists wait.
    pub(super) fn new(device: &ID3D12Device, mapper: &Arc<Mapper>, span: u64, structures: bool) -> Result<Field, String> {
        // (Windows' device in software makes none so long; tests need little of it.)
        #[cfg(test)]
        let span = if std::env::var("HUSTLER_WARP").is_ok_and(|v| v == "1") { span.min(1 << 30) } else { span };
        let desc = buffer_desc(span, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let state = if structures { D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE } else { D3D12_RESOURCE_STATE_COMMON };
        let mut resource: Option<ID3D12Resource> = None;
        // SAFETY: plain creations and a query.
        unsafe {
            device.CreateReservedResource(&desc, state, None, &mut resource).map_err(err("a field's addresses"))?;
            let resource = resource.ok_or("no addresses for a field")?;
            // (For whoever looks at a capture.)
            let _ = resource.SetName(if structures { w!("structures for rays") } else { w!("beside the structures") });
            let books = Books {
                free: BTreeMap::from([(0, span - TILE)]),
                leaving: VecDeque::new(),
                blocks: (0..span.div_ceil(BLOCK)).map(|_| Block::default()).collect(),
                empty: VecDeque::new(),
                gone: VecDeque::new(),
                taken: 0,
                backed: 0,
            };
            Ok(Field { device: device.clone(), mapper: mapper.clone(), va: resource.GetGPUVirtualAddress(), resource, books: Mutex::new(books) })
        }
    }

    fn lock(&self) -> MutexGuard<'_, Books> {
        self.books.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn whole(bytes: u64) -> u64 {
        bytes.max(1).next_multiple_of(ALIGN)
    }

    /// A piece of the addresses, without memory. `None`: there is none that long.
    pub(super) fn take_bare(&self, bytes: u64) -> Option<u64> {
        self.lock().addresses(Self::whole(bytes), false)
    }

    /// A piece with memory behind it.
    pub(super) fn take(&self, bytes: u64) -> Result<u64, String> {
        self.with_memory(bytes, false)
    }

    fn with_memory(&self, bytes: u64, behind: bool) -> Result<u64, String> {
        let bytes = Self::whole(bytes);
        let mut b = self.lock();
        let at = b.addresses(bytes, behind).ok_or("a field has no piece that long")?;
        self.put_memory(&mut b, at, bytes).inspect_err(|_| b.join(at, bytes))?;
        Ok(at)
    }

    /// The same at the other end of the addresses, for pieces that stay long: they lie together there.
    pub(super) fn take_behind(&self, bytes: u64) -> Result<u64, String> {
        self.with_memory(bytes, true)
    }

    // Only optional compact destinations spend this allowance. A zero
    // growth fit is always eligible. The first request may be oversized.
    pub(super) fn compact(&self, bytes: u64, spent: &mut u64) -> Result<Option<u64>, String> {
        const GROWTH: u64 = 16 << 20;
        let bytes = Self::whole(bytes);
        let mut b = self.lock();
        let at = b.addresses(bytes, true).ok_or("a field has no piece that long")?;
        let fresh = blocks_of(at, bytes).filter(|&i| b.blocks[i].heap.is_none()).count() as u64 * BLOCK;
        if *spent != 0 && fresh > GROWTH.saturating_sub(*spent) {
            b.join(at, bytes);
            return Ok(None);
        }
        self.put_memory(&mut b, at, bytes).inspect_err(|_| b.join(at, bytes))?;
        *spent += fresh;
        Ok(Some(at))
    }

    /// Memory stands behind these bytes until it is given back ([`Self::leave_memory`], once for each time).
    pub(super) fn back(&self, at: u64, bytes: u64) -> Result<(), String> {
        self.put_memory(&mut self.lock(), at, bytes)
    }

    fn put_memory(&self, b: &mut Books, at: u64, bytes: u64) -> Result<(), String> {
        let blocks = blocks_of(at, bytes);
        if blocks.end > b.blocks.len() {
            return Err("past the end of a field".into());
        }
        // No tile may be published until the whole request succeeds.
        // Inline the common one-heap case to avoid a hot-path Vec allocation.
        let mut first = None;
        let mut more = Vec::new();
        for n in blocks.clone() {
            if b.blocks[n].heap.is_some() {
                continue;
            }
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: BLOCK,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS | D3D12_HEAP_FLAG_CREATE_NOT_ZEROED,
                ..Default::default()
            };
            let mut heap: Option<ID3D12Heap> = None;
            // SAFETY: a plain creation.
            unsafe { self.device.CreateHeap(&desc, &mut heap) }.map_err(err("a field's memory"))?;
            super::stood::asked(super::stood::What::Made, BLOCK);
            let heap = heap.ok_or("no memory for a field")?;
            if first.is_none() { first = Some((n, heap)); } else { more.push((n, heap)); }
        }
        for (n, heap) in first.into_iter().chain(more) {
            card::stays(&self.device, &heap, true);
            self.map(n, Some(&heap));
            b.blocks[n].heap = Some(heap);
            b.backed += 1;
        }
        blocks.for_each(|n| b.blocks[n].pieces += 1);
        Ok(())
    }

    /// Puts a heap behind a block, or nothing: then it reads as noughts, and what is written there is lost.
    fn map(&self, block: usize, heap: Option<&ID3D12Heap>) {
        self.mapper.map(&self.resource, heap, &[Row { to: block as u32 * TILES, from: 0, tiles: TILES }]);
    }

    /// Nobody asks for a piece any more; it is dealt out again when no list of this frame's (`now`) can use it.
    pub(super) fn leave(&self, at: u64, bytes: u64, now: u64) {
        self.lock().leaving.push_back((now, at, Self::whole(bytes), Of { addresses: true, memory: true }));
    }

    /// The same of a piece without memory ([`Self::take_bare`]).
    pub(super) fn leave_bare(&self, at: u64, bytes: u64, now: u64) {
        self.lock().leaving.push_back((now, at, Self::whole(bytes), Of { addresses: true, memory: false }));
    }

    /// The same of the memory alone ([`Self::back`]).
    pub(super) fn leave_memory(&self, at: u64, bytes: u64, now: u64) {
        self.lock().leaving.push_back((now, at, bytes, Of { addresses: false, memory: true }));
    }

    pub(super) fn frame(&self, now: u64) {
        let mut b = self.lock();
        while b.leaving.front().is_some_and(|(since, ..)| since + FRAMES <= now) {
            let (_, at, bytes, of) = b.leaving.pop_front().expect("just seen");
            if of.memory {
                for n in blocks_of(at, bytes) {
                    b.blocks[n].pieces -= 1;
                    if b.blocks[n].pieces == 0 {
                        b.empty.push_back((now, n as u32, Instant::now()));
                    }
                }
            }
            if of.addresses {
                b.join(at, bytes);
            }
        }
        let mut freed = Vec::new();
        while b.empty.front().is_some_and(|&(since, _, at)| since + KEPT <= now || card::is_done_with(at)) {
            let (since, n, _) = b.empty.pop_front().expect("just seen");
            // (Used again since: if it ran empty again, that is written down behind this one.)
            let again = b.empty.iter().any(|&(later, m, _)| m == n && later > since);
            if b.blocks[n as usize].pieces == 0
                && !again
                && let Some(heap) = b.blocks[n as usize].heap.take()
            {
                self.map(n as usize, None);
                b.backed -= 1;
                freed.push(heap);
            }
        }
        if !freed.is_empty() {
            let sent = self.mapper.sent();
            b.gone.extend(freed.into_iter().map(|h| (sent, h)));
        }
        let done = self.mapper.done();
        let count = b.gone.iter().take_while(|(sent, _)| *sent <= done).count();
        let gone: Vec<_> = b.gone.drain(..count).map(|(_, heap)| heap).collect();
        drop(b);
        // (The engine's thread is in here, and a heap may take the driver milliseconds.)
        super::away::goes(gone);
    }

    /// Bytes dealt out, and bytes of memory.
    pub(super) fn bytes(&self) -> (u64, u64) {
        let b = self.lock();
        (b.taken, b.backed * BLOCK)
    }

    /// The buffer itself, for copies.
    pub(super) fn resource(&self) -> &ID3D12Resource {
        &self.resource
    }

    /// Where the last piece that anybody has ends.
    pub(super) fn end(&self) -> u64 {
        self.lock().free.last_key_value().map_or(0, |(&at, _)| at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::testgpu::Gpu;

    #[test]
    fn pieces_have_memory_and_are_dealt_out_again_later() {
        let Some(gpu) = Gpu::get() else { return };
        let f = Field::new(&gpu.device, &Mapper::new(&gpu.device).unwrap(), 64 << 20, false).expect("a field");
        let a = f.take(100).unwrap();
        let b = f.take(TILE).unwrap();
        let c = f.take(BLOCK + 5).unwrap();
        assert_eq!((a, b, c), (0, 256, 256 + TILE), "one behind the other");
        assert_eq!(f.bytes(), (256 + TILE + BLOCK + 256, 2 * BLOCK));
        assert_eq!(f.end(), 256 + TILE + BLOCK + 256);
        // (So big a piece begins in the first block and ends in the second.)
        gpu.write_buffer(f.resource(), c + BLOCK - 8, &[1, 2, 3, 4, 5, 6, 7, 8]);
        gpu.write_buffer(f.resource(), b, &[9; 4]);
        assert_eq!(gpu.read_buffer(f.resource(), c + BLOCK - 8, 8), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(gpu.read_buffer(f.resource(), b, 4), [9; 4]);
        // What is given back stays as it is for the lists of some frames, and joins its neighbours then.
        f.leave(b, TILE, 10);
        f.leave(a, 100, 10);
        f.frame(9 + FRAMES);
        assert_eq!(f.take(8).unwrap(), 512 + TILE + BLOCK);
        f.frame(10 + FRAMES);
        assert_eq!(f.take(256 + TILE).unwrap(), 0);
        // The last tile is nobody's, and what does not fit is refused.
        assert!(f.take(64 << 20).is_err());
        let rest = f.take_bare((31 << 20) - 3 * TILE).expect("addresses alone");
        assert_eq!(f.bytes().1, 2 * BLOCK, "no memory for them yet");
        f.back(rest + (20 << 20), 4096).unwrap();
        gpu.write_buffer(f.resource(), rest + (20 << 20), &[7; 16]);
        assert_eq!(gpu.read_buffer(f.resource(), rest + (20 << 20), 16), [7; 16]);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn memory_goes_some_time_after_the_last_piece() {
        let Some(gpu) = Gpu::get() else { return };
        let f = Field::new(&gpu.device, &Mapper::new(&gpu.device).unwrap(), 64 << 20, false).expect("a field");
        let [low, high, last] = [BLOCK - 256, BLOCK, BLOCK / 2].map(|bytes| f.take(bytes).unwrap());
        assert_eq!((low, high, last, f.bytes().1), (0, BLOCK - 256, 2 * BLOCK - 256, 3 * BLOCK));
        gpu.write_buffer(f.resource(), high + 1024, &[5; 8]);
        f.leave(high, BLOCK, 100);
        f.frame(100 + FRAMES);
        // A smaller one fits in its place, where there is memory, so the first two blocks stay in use and the third does by the last piece.
        let small = f.take(4096).unwrap();
        assert_eq!(small, high);
        f.leave(last, BLOCK / 2, 101);
        f.frame(101 + FRAMES);
        f.frame(100 + FRAMES + KEPT);
        assert_eq!(f.bytes().1, 3 * BLOCK, "a moment too early");
        f.frame(101 + FRAMES + KEPT);
        assert_eq!(f.bytes(), (BLOCK - 256 + 4096, 2 * BLOCK));
        assert_eq!(gpu.read_buffer(f.resource(), 2 * BLOCK + 64, 4), [0; 4], "nothing is behind it");
        f.frame(102 + FRAMES + KEPT);
        assert!(f.lock().gone.is_empty(), "the heap is gone when the queue has come by");
        // What lies there next has memory again. A block that was used in between is not taken for empty since the first time.
        let again = f.take(2 * BLOCK).unwrap();
        gpu.write_buffer(f.resource(), again + BLOCK, &[6; 8]);
        assert_eq!(gpu.read_buffer(f.resource(), again + BLOCK, 8), [6; 8]);
        f.leave(again, 2 * BLOCK, 1000);
        f.frame(1000 + FRAMES);
        let third = f.take(2 * BLOCK).unwrap();
        assert_eq!(third, again);
        f.leave(third, 2 * BLOCK, 1200);
        f.frame(1200 + FRAMES);
        f.frame(1000 + FRAMES + KEPT);
        assert!(f.bytes().1 > 2 * BLOCK);
        f.frame(1200 + FRAMES + KEPT);
        assert_eq!(f.bytes(), (BLOCK - 256 + 4096, 2 * BLOCK));
        // Addresses alone, with memory for a part of them.
        let bare = f.take_bare(20 << 20).unwrap();
        f.back(bare + BLOCK, 100).unwrap();
        f.back(bare + BLOCK + 512, 100).unwrap();
        let with = f.bytes().1;
        f.leave_memory(bare + BLOCK, 100, 2000);
        f.frame(2000 + FRAMES);
        f.frame(2000 + FRAMES + KEPT);
        assert_eq!(f.bytes().1, with, "the other one is still there");
        f.leave_memory(bare + BLOCK + 512, 100, 2500);
        f.leave_bare(bare, 20 << 20, 2500);
        f.frame(2500 + FRAMES);
        f.frame(2500 + FRAMES + KEPT);
        assert_eq!(f.bytes(), (BLOCK - 256 + 4096, 2 * BLOCK));
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn pieces_that_stay_lie_together_at_the_other_end() {
        let Some(gpu) = Gpu::get() else { return };
        let f = Field::new(&gpu.device, &Mapper::new(&gpu.device).unwrap(), 64 << 20, false).expect("a field");
        let end = (64 << 20) - TILE;
        let front = f.take(4096).unwrap();
        let [a, b, c] = [300, 4096, BLOCK].map(|bytes| f.take_behind(bytes).unwrap());
        assert_eq!((front, a, b, c), (0, end - 512, end - 512 - 4096, end - 512 - 4096 - BLOCK));
        assert_eq!(f.bytes(), (4096 + 512 + 4096 + BLOCK, 3 * BLOCK));
        gpu.write_buffer(f.resource(), b, &[7; 8]);
        assert_eq!(gpu.read_buffer(f.resource(), b, 8), [7; 8]);
        // What is free between them is used first, and by its end.
        f.leave(b, 4096, 1);
        f.frame(1 + FRAMES);
        assert_eq!((f.take_behind(1024).unwrap(), f.take(8192).unwrap()), (b + 3072, 4096));
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:?}");
    }
}
