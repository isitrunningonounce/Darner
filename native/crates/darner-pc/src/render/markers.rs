//! The signs of the interface that go with the world (waypoints, what the map knows around the player) in the pictures of frame generation. The
//! interface is laid over each picture and is the same for all of a frame, so these jumped from one of the engine's frames to the next, while the
//! world under them moved twice as often. Here its parts are found, each is looked for in the interface of the frame before, and where it was says
//! where it is drawn in the pictures between (`shaders/markers.hlsl`, `shaders/screen.hlsl`).
use std::sync::Arc;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::generate::{self, View};
use super::super::passes::{self, Is};
use crate::d3d::err;

/// In the order they run: the last once for each picture.
const PROGRAMS: [&[u8]; 9] = [
    include_bytes!("../../shaders/markers_squares.dxil"),
    include_bytes!("../../shaders/markers_seeds.dxil"),
    include_bytes!("../../shaders/markers_joins.dxil"),
    include_bytes!("../../shaders/markers_adds.dxil"),
    include_bytes!("../../shaders/markers_lists.dxil"),
    include_bytes!("../../shaders/markers_finds.dxil"),
    include_bytes!("../../shaders/markers_settles.dxil"),
    include_bytes!("../../shaders/markers_tells.dxil"),
    include_bytes!("../../shaders/markers_lays.dxil"),
];
/// Texels of a square, from side to side.
const SQUARE: u32 = 8;
/// As the programs have them: parts there are at the most, and those of them that move.
const MOST: u64 = 512;
const MOVING: u64 = 64;
const CONSTANTS: usize = 24;
/// Words of what is counted for the log, and after how many frames it is looked at: soon until there was something to say, then seldom.
const COUNTS: usize = 5;
const SAID_AFTER: [u32; 2] = [300, 1800];

/// Why the signs of an interface lie where the engine drew them, without any work on the card. None: they are drawn on their way.
pub(super) fn rests(set: Option<&str>, bright: bool, warped: bool) -> Option<&'static str> {
    if set.is_some_and(|set| matches!(set.trim(), "0" | "off" | "false")) {
        Some("DARNER_FG_SIGNS says so")
    } else if bright {
        // (Its colours are in another range there, which nobody has tried.)
        Some("the screen is in HDR")
    } else if warped {
        // (That turns the pictures under the interface, which stays.)
        Some("Frame Warp is on")
    } else {
        None
    }
}

/// What `DARNER_FG_SIGNS` is set to.
pub(super) fn set() -> Option<&'static str> {
    static SET: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    SET.get_or_init(|| std::env::var("DARNER_FG_SIGNS").ok()).as_deref()
}

/// Of an interface of a size: the squares, what each belongs to, sums, and the parts of two frames.
pub(super) struct Books {
    size: [u32; 2],
    squares: ID3D12Resource,
    roots: ID3D12Resource,
    sums: ID3D12Resource,
    parts: [ID3D12Resource; 2],
    /// What is counted, and where the processor reads it.
    tally: ID3D12Resource,
    back: ID3D12Resource,
}

#[derive(Default)]
pub(super) struct Markers {
    passes: Vec<passes::Pass>,
    books: Option<Arc<Books>>,
    /// Which of the two tables is the last frame's.
    last: usize,
    /// Frames since something was said, how often it was, and the signal behind the list that copies the counts.
    frames: u32,
    said: usize,
    counted: Option<u64>,
    counts: [u32; COUNTS],
}

/// What the log says of the counts of some frames.
fn line([frames, parts, moved, left, many]: [u32; COUNTS]) -> Option<String> {
    let each = |n: u32| f64::from(n) / f64::from(frames.max(1));
    (moved + left + many > 0).then(|| {
        format!(
            "frame generation: the interface's signs, in {frames} frames: {:.1} parts a frame, {:.1} drawn on their way, {:.1} left where the engine drew them for a doubt; more than {MOVING} moved in {many} frames, and none was drawn on its way",
            each(parts),
            each(moved),
            each(left)
        )
    })
}

fn squares([width, height]: [u32; 2]) -> [u32; 2] {
    [width.div_ceil(SQUARE), height.div_ceil(SQUARE)]
}

fn buffer(device: &ID3D12Device, bytes: u64) -> Result<ID3D12Resource, String> {
    buffer_in(device, bytes, D3D12_HEAP_TYPE_DEFAULT)
}

fn buffer_in(device: &ID3D12Device, bytes: u64, heap: D3D12_HEAP_TYPE) -> Result<ID3D12Resource, String> {
    let (flags, state) = if heap == D3D12_HEAP_TYPE_READBACK { (D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST) } else { (D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON) };
    let (desc, heap) = (super::super::space::buffer_desc(bytes, flags), D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() });
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.map_err(err("a buffer for the interface's signs"))?;
    made.ok_or_else(|| "no buffer for the interface's signs".into())
}

/// What the signs of an interface of this size move by in one picture, for [`super::Laid::moves`].
pub(super) fn moves(device: &ID3D12Device, size: [u32; 2]) -> Result<ID3D12Resource, String> {
    let [across, down] = squares(size).map(u64::from);
    buffer(device, MOVING * 8 + across * down * 4)
}

/// What one program wrote is there for the next.
fn written(list: &ID3D12GraphicsCommandList7) {
    let (sync, access) = (D3D12_BARRIER_SYNC_COMPUTE_SHADING, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS);
    let barrier = D3D12_GLOBAL_BARRIER { SyncBefore: sync, SyncAfter: sync, AccessBefore: access, AccessAfter: access };
    let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &barrier } };
    // SAFETY: an open list of ours.
    unsafe { list.Barrier(&[group]) };
}

/// The counts of a list that has run.
fn counts(of: &ID3D12Resource) -> Option<[u32; COUNTS]> {
    let mut at = std::ptr::null_mut();
    // SAFETY: a buffer for reading back of that many words; the card is through with it.
    unsafe {
        of.Map(0, None, Some(&mut at)).ok()?;
        let counts = at.cast::<[u32; COUNTS]>().read_unaligned();
        of.Unmap(0, None);
        Some(counts)
    }
}

impl Markers {
    /// Nothing is looked for: what was known goes, as the next interface will not be the one after it.
    pub(super) fn rest(&mut self) {
        (self.books, self.counted, self.frames) = (None, None, 0);
    }

    /// Reads the counts that are there, and has them copied when it is time. `until`: the signal behind `list`; `done`: the card's last one.
    fn count(&mut self, list: &ID3D12GraphicsCommandList7, books: &Books, [until, done]: [u64; 2]) {
        if self.counted.is_some_and(|at| done >= at) {
            self.counted = None;
            if let Some(now) = counts(&books.back) {
                // (Of other books they begin anew.)
                let last = if now[0] < self.counts[0] { [0; COUNTS] } else { self.counts };
                self.counts = now;
                if let Some(line) = line(std::array::from_fn(|i| now[i].wrapping_sub(last[i]))) {
                    self.said += 1;
                    tracing::info!("{line}");
                }
            }
        }
        self.frames += 1;
        if self.counted.is_some() || self.frames < SAID_AFTER[self.said.min(1)] {
            return;
        }
        (self.frames, self.counted) = (0, Some(until));
        let barrier = |sync: [D3D12_BARRIER_SYNC; 2], access: [D3D12_BARRIER_ACCESS; 2]| {
            let barrier = D3D12_GLOBAL_BARRIER { SyncBefore: sync[0], SyncAfter: sync[1], AccessBefore: access[0], AccessAfter: access[1] };
            let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &barrier } };
            // SAFETY: an open list of ours.
            unsafe { list.Barrier(&[group]) };
        };
        let (sync, access) = ([D3D12_BARRIER_SYNC_COMPUTE_SHADING, D3D12_BARRIER_SYNC_COPY], [D3D12_BARRIER_ACCESS_UNORDERED_ACCESS, D3D12_BARRIER_ACCESS_COPY_SOURCE]);
        barrier(sync, access);
        // SAFETY: both are that long, and live until the list has run.
        unsafe { list.CopyBufferRegion(&books.back, 0, &books.tally, 0, COUNTS as u64 * 4) };
        barrier([sync[1], sync[0]], [access[1], access[0]]);
    }

    /// Records what the signs in `over` move by in each of the pictures between the frame before, seen from `earlier` (none: there is nothing between
    /// them), and this one, into buffers of [`moves`]. What is given back is
    /// kept until the list has run. `signals`: the one behind the list, and the card's last.
    ///
    /// # Safety
    /// `list` is open; `over` is at home, where it is left; all live until the list has run, as does this.
    pub(super) unsafe fn record(
        &mut self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList7,
        over: (&ID3D12Resource, DXGI_FORMAT),
        view: &View,
        earlier: Option<&View>,
        into: &[ID3D12Resource],
        signals: [u64; 2],
    ) -> Result<Arc<Books>, String> {
        // SAFETY: a plain question.
        let desc = unsafe { over.0.GetDesc() };
        let size = [desc.Width as u32, desc.Height];
        let cells = squares(size);
        if u64::from(cells[0]) * u64::from(cells[1]) < MOVING {
            return Err(format!("the interface is only {size:?}"));
        }
        if self.passes.is_empty() {
            self.passes = PROGRAMS.iter().map(|code| passes::Pass::with_buffers(device, code, CONSTANTS as u32, 1, 0, [0, 7])).collect::<Result<_, _>>()?;
        }
        let known = self.books.as_ref().is_some_and(|b| b.size == size);
        if !known {
            let all = u64::from(cells[0]) * u64::from(cells[1]);
            let table = || buffer(device, (1 + MOST + MOVING) * 64);
            self.books = Some(Arc::new(Books {
                size,
                squares: buffer(device, all * 32)?,
                roots: buffer(device, all * 4)?,
                sums: buffer(device, all * 48)?,
                parts: [table()?, table()?],
                tally: buffer(device, COUNTS as u64 * 4)?,
                back: buffer_in(device, COUNTS as u64 * 4, D3D12_HEAP_TYPE_READBACK)?,
            }));
            self.counted = None;
        }
        let Some(books) = self.books.clone() else { return Err("no room for it".into()) };
        let earlier = earlier.filter(|_| known);
        let mut words = [0u32; CONSTANTS];
        if let Some(earlier) = earlier {
            words.iter_mut().zip(generate::single(&view.to(earlier)).iter().flatten()).for_each(|(w, v)| *w = v.to_bits());
        }
        words[16..18].copy_from_slice(&size);
        words[18..20].copy_from_slice(&cells);
        words[20] = earlier.is_some().into();
        words[21] = (size[0] as f32 / size[1] as f32 / view.aspect).to_bits();
        // (Of a depth that is 1 near the camera; else the other way round.)
        words[22] = (if view.to_clip[2][2] >= 0.0 { 0.0f32 } else { 1.0 }).to_bits();
        // SAFETY: plain questions.
        let at = |b: &ID3D12Resource| unsafe { b.GetGPUVirtualAddress() };
        let now = 1 - self.last;
        let mut buffers = [at(&books.squares), at(&books.roots), at(&books.sums), at(&books.parts[now]), at(&books.parts[self.last]), 0, at(&books.tally)];
        let groups = cells.map(|n| n.div_ceil(8));
        passes::turn(list, over.0, Is::Home, Is::Read);
        written(list);
        let reads = [Some((over.0, passes::plain(over.1)))];
        let Some((lays, before)) = self.passes.split_last_mut() else { return Err("no programs for it".into()) };
        // (Two of them go from part to part, and the last runs once.)
        let finds = before.len() - 3;
        for (n, pass) in before.iter_mut().enumerate() {
            pass.run_with(device, list, &words, &reads, &[], &buffers, if n < finds { groups } else if n < finds + 2 { [(MOST / 64) as u32, 1] } else { [1, 1] });
            written(list);
        }
        for (n, moves) in into.iter().enumerate() {
            words[23] = (1.0 - (n + 1) as f32 / (into.len() + 1) as f32).to_bits();
            buffers[5] = at(moves);
            lays.run_with(device, list, &words, &reads, &[], &buffers, groups);
        }
        written(list);
        passes::turn(list, over.0, Is::Read, Is::Home);
        self.last = now;
        self.count(list, &books, signals);
        Ok(books)
    }
}

#[cfg(test)]
#[path = "markers_tests.rs"]
mod tests;
