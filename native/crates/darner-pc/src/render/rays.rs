//! Structures rays are traced through (`docs/PC_RENDER.md`, "Structures").
//!
//! The engine describes geometry, asks how big a structure of it gets, takes memory for it, and has it built, updated and made smaller by the
//! console's builder. Here the card's own builder does that, and the engine deals in the card's own addresses: the memory it takes for
//! structures is a [`Field`] of ours. So what it writes into its lists of instances, binds, compares and gives back is right as it stands, and
//! nothing is looked up or exchanged on the way.
//!
//! Three things a PC's builder does not know are done for it here and in the recorder's part ([`super::recorder`], `structures.rs`):
//!
//! * Triangles whose corners are packed in blocks and positions in 8 bytes are unpacked just before a build ([`Geometry`]).
//! * A structure that comes finished in one of the game's files is the console's own. The geometry it was made of comes with it, and it is
//!   built from that.
//! * A program that hit something reads the triangle's corners out of the console's structure. They are kept in a pool beside ours.
use std::collections::{HashMap, VecDeque};
use std::hash::Hasher;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};
use windows::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc, VirtualFree};
use windows::core::{Interface, w};

use super::card::Radeon;
use super::fast::Sum;
use super::field::{ALIGN, Field};
use super::handed::{self, Handed};
use super::mapper::Mapper;
use super::space::buffer_desc;
use super::views::Mapped;
use crate::d3d::err;
use crate::title::get;

/// Addresses for structures; and for what is kept beside them, which programs reach by 32 bits.
const SPAN: u64 = 2 << 30;
const POOL: u64 = 4 << 30;
/// "Nowhere", where a program looks for the triangles it hit.
pub(super) const NOWHERE: u32 = u32::MAX;
/// What the list of places says of a structure whose triangles are not kept. (Of memory without one, and of a structure of instances, it says
/// [`NOWHERE`].)
const UNKEPT: u32 = NOWHERE - 1;

/// Kinds of structures, as the API numbers them: one of instances, one of geometry.
pub(super) const TOP: u32 = 0;
const BOTTOM: u32 = 1;
pub(super) const ALLOW_UPDATE: u32 = 1;
pub(super) const ALLOW_COMPACTION: u32 = 2;
const FAST_TRACE: u32 = 4;
const FAST_BUILD: u32 = 8;
const PERFORM_UPDATE: u32 = 0x20;
/// The flags a PC has. (The engine's others are the console's own.)
const KNOWN: u32 = 0x3f;

/// Formats the console has and a PC does not: numbers of corners packed in blocks (a PC's "16 bits of any kind"), positions in 8 bytes (a
/// PC's two floats).
const PACKED: u32 = 53;
const SMALL: u32 = 16;
const NUMBERS_16: u32 = 57;
const NUMBERS_32: u32 = 42;
const FLOATS_3: u32 = 6;
/// The bytes in front of positions in 8 bytes that say how to read them.
pub(super) const SMALL_HEAD: u64 = 32;
/// Words before a packed buffer's blocks, and the least it has behind them.
pub(super) const PACKED_HEAD: u64 = 12;

/// What a structure is made of: the API's description of it, as the engine has written it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Inputs {
    pub(super) kind: u32,
    pub(super) flags: u32,
    /// Geometries, or instances.
    pub(super) count: u32,
    /// Geometries: one behind the other (0), or an address for each.
    layout: u32,
    /// Where they are.
    pub(super) at: u64,
}

/// `DARNER_PC_RENDER_TOP_BUILD=1` (a trial): structures of instances are built the way the engine asks for, fast to build.
fn as_asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("DARNER_PC_RENDER_TOP_BUILD").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("PC renderer: structures of instances are built as the engine asks");
        }
        on
    })
}

/// `DARNER_PC_RENDER_RAYS_ANEW=1` (a trial): structures of geometry are built anew where the engine has them brought up to date. An update on a PC
/// brings back no triangle whose corners were no numbers when its structure was built; the console's writes them all.
pub(super) fn anew() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("DARNER_PC_RENDER_RAYS_ANEW").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("PC renderer: structures for rays are built anew in place of every update");
        }
        on
    })
}

/// Whether one that is there is built anew then. (Not one that was made smaller: a whole one does not fit into its memory.)
pub(super) fn instead_of_update(anew: bool, top: bool, small: bool) -> bool {
    anew && !top && !small
}

impl Inputs {
    /// A structure rays go through without hitting anything.
    pub(super) fn of_nothing() -> Inputs {
        Inputs { kind: BOTTOM, flags: FAST_TRACE, count: 0, layout: 0, at: 0 }
    }

    #[cfg(test)]
    pub(super) fn new(kind: u32, flags: u32, count: u32, at: u64) -> Inputs {
        Inputs { kind, flags, count, layout: 0, at }
    }

    /// The flags for the card's builder. Rays go through the structures of instances many times a frame, and they are small: they are built to
    /// be traced fast, not to be built fast.
    pub(super) fn wanted(&self) -> u32 {
        let flags = self.flags & KNOWN & !PERFORM_UPDATE;
        if self.kind == TOP && flags & FAST_BUILD != 0 && !as_asked() { flags & !FAST_BUILD | FAST_TRACE } else { flags }
    }

    /// The same for a structure that can be made smaller. (Not one that is brought up to date: on some cards it must not be both.)
    fn to_go_small(self) -> Inputs {
        if self.flags & ALLOW_UPDATE != 0 { self } else { Inputs { flags: self.flags | ALLOW_COMPACTION, ..self } }
    }

    fn goes_small(&self) -> bool {
        self.kind == BOTTOM && self.flags & (ALLOW_UPDATE | ALLOW_COMPACTION) == ALLOW_COMPACTION
    }

    /// The geometries of a structure (none of one of instances).
    ///
    /// # Safety
    /// The engine's own, alive for the call.
    pub(super) unsafe fn geometries(&self) -> Vec<Geometry> {
        if self.kind == TOP || self.at == 0 {
            return Vec::new();
        }
        // SAFETY: the caller's: so many descriptions, or addresses of them, of seven words each.
        (0..self.count as usize)
            .map(|i| unsafe { Geometry(if self.layout == 0 { get(self.at as usize + 56 * i) } else { get(get::<usize>(self.at as usize + 8 * i)) }) })
            .collect()
    }

    /// A number for all that must be the same for a structure to be brought up to date and not built anew.
    pub(super) fn sum(&self, geometries: &[Geometry]) -> u64 {
        let mut sum = Sum::default();
        sum.write_u32(self.kind);
        sum.write_u32(self.wanted());
        // (Instances come and go: a structure of them is always built.)
        sum.write_u32(if self.kind == TOP { 0 } else { self.count });
        for g in geometries {
            let [kind, transform, formats, counts, ..] = g.0;
            [kind, u64::from(transform != 0), formats, counts].iter().for_each(|&w| sum.write_u64(w));
        }
        sum.finish()
    }
}

/// One geometry of a structure: the API's description with the console's formats in it. In words of 8 bytes: what it is and its flags; where
/// it is moved to (an address of 3 rows of 4 floats, or 0); the formats of the corners' numbers and of the corners; how many of each; where the
/// numbers are; where the corners are; from one to the next. Boxes have how many, where, and from one to the next from the second word on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Geometry(pub(super) [u64; 7]);

impl Geometry {
    /// (Everything else the API knows is boxes.)
    pub(super) fn of_triangles(&self) -> bool {
        self.0[0] as u32 == 0
    }
    pub(super) fn transform(&self) -> u64 {
        if self.of_triangles() { self.0[1] } else { 0 }
    }
    /// The formats of the corners' numbers and of the corners.
    fn formats(&self) -> (u32, u32) {
        (self.0[2] as u32, (self.0[2] >> 32) as u32)
    }
    /// How many numbers of corners and how many corners there are.
    pub(super) fn counts(&self) -> (u32, u32) {
        let (numbers, corners) = (self.0[3] as u32, (self.0[3] >> 32) as u32);
        (if self.formats().0 == 0 { 0 } else { numbers }, corners)
    }
    pub(super) fn numbers_at(&self) -> u64 {
        self.0[4]
    }
    /// Where the corners (or the boxes) are.
    pub(super) fn corners_at(&self) -> u64 {
        if self.of_triangles() { self.0[5] } else { self.0[2] }
    }
    /// Bytes from one corner (or box) to the next. (The highest of the 16 bits the console has for it says something else.)
    pub(super) fn stride(&self) -> u64 {
        if self.of_triangles() { self.0[6] & 0x7fff } else { self.0[3] }
    }
    /// A packed triangle's first and last corner change places.
    pub(super) fn turned(&self) -> bool {
        self.of_triangles() && self.0[6] & 0x8000 != 0
    }
    pub(super) fn packed(&self) -> bool {
        self.of_triangles() && self.formats().0 == PACKED
    }
    pub(super) fn small(&self) -> bool {
        self.of_triangles() && self.formats().1 == SMALL
    }

    pub(super) fn triangles(&self) -> u32 {
        if !self.of_triangles() {
            return 0;
        }
        let (numbers, corners) = self.counts();
        (if self.formats().0 == 0 { corners } else { numbers }) / 3
    }

    /// The bytes its corners' numbers take when they are unpacked (two triangles at a time), and its corners.
    pub(super) fn unpacked(&self) -> [u64; 2] {
        let numbers = if self.packed() { 12 * u64::from(self.triangles().div_ceil(2)) } else { 0 };
        let corners = if self.small() { 12 * u64::from(self.counts().1) } else { 0 };
        [numbers, corners].map(|n| n.next_multiple_of(ALIGN))
    }

    /// The bytes of its corners' numbers and of its corners, as the engine has them, at least.
    pub(super) fn bytes(&self) -> [u64; 2] {
        let (numbers, corners) = self.counts();
        let of_numbers = match self.formats().0 {
            0 => 0,
            PACKED => PACKED_HEAD + 4 * u64::from(self.triangles()),
            NUMBERS_32 => 4 * u64::from(numbers),
            _ => 2 * u64::from(numbers),
        };
        let all = if self.of_triangles() { u64::from(corners) } else { self.0[1] };
        [of_numbers, all * self.stride()]
    }

    /// For the card: `places` are where it is moved to, its corners' numbers and its corners (or boxes), the way the card takes them.
    pub(super) fn for_card(&self, places: [u64; 3]) -> D3D12_RAYTRACING_GEOMETRY_DESC {
        let [transform, numbers_at, corners_at] = places;
        let flags = D3D12_RAYTRACING_GEOMETRY_FLAGS((self.0[0] >> 32) as i32 & 3);
        if !self.of_triangles() {
            let boxes = D3D12_RAYTRACING_GEOMETRY_AABBS_DESC {
                AABBCount: self.0[1],
                AABBs: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: corners_at, StrideInBytes: self.stride() },
            };
            return D3D12_RAYTRACING_GEOMETRY_DESC {
                Type: D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS,
                Flags: flags,
                Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 { AABBs: boxes },
            };
        }
        let (numbers, corners) = self.counts();
        let (of_numbers, of_corners) = self.formats();
        let triangles = D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
            Transform3x4: transform,
            IndexFormat: DXGI_FORMAT(if self.packed() { NUMBERS_16 } else { of_numbers } as i32),
            VertexFormat: DXGI_FORMAT(self.corners_format() as i32),
            IndexCount: if self.packed() { 3 * self.triangles() } else { numbers },
            VertexCount: corners,
            IndexBuffer: numbers_at,
            VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: corners_at, StrideInBytes: if of_corners == SMALL { 12 } else { self.stride() } },
        };
        D3D12_RAYTRACING_GEOMETRY_DESC { Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES, Flags: flags, Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 { Triangles: triangles } }
    }

    /// The format of its corners on the card.
    pub(super) fn corners_format(&self) -> u32 {
        if self.small() { FLOATS_3 } else { self.formats().1 }
    }
    /// The bytes of one of its corners' numbers on the card.
    pub(super) fn number_bytes(&self) -> u32 {
        match self.formats().0 {
            0 => 0,
            NUMBERS_32 => 4,
            _ => 2,
        }
    }
}

/// What a structure was built as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Built {
    pub(super) flags: u32,
    /// See [`Inputs::sum`].
    pub(super) sum: u64,
    /// Made smaller since.
    pub(super) small: bool,
    /// It is one of instances: the only kind a program can send rays through.
    pub(super) top: bool,
}

/// The first of the structures' addresses have no memory: they are names of [`NAME`] bytes for structures of files, which lie elsewhere, and somewhere
/// else later. The list of places says where, in the entry behind the name's own.
const NAMES: u64 = 16 << 20;
const NAME: u64 = 2 * ALIGN;

struct Names {
    free: Vec<u64>,
    /// Given back in which frame.
    leaving: VecDeque<(u64, u64)>,
}

/// The one in front, if it is its turn.
fn next_if<T>(all: &mut VecDeque<T>, turn: impl Fn(&T) -> bool) -> Option<T> {
    if all.front().is_some_and(turn) { all.pop_front() } else { None }
}

/// Where a structure lies that goes by a name.
#[derive(Clone, Copy, Debug)]
struct Lies {
    at: u64,
    bytes: u64,
    /// No other has this number, whatever name it goes by.
    id: u64,
    /// The card was asked how small it can be.
    asked: bool,
}

/// A name, and whose it was then.
type Which = (u64, u64);

fn lies_of(taken: &HashMap<u64, Taken>, (at, id): Which) -> Option<Lies> {
    taken.get(&at)?.lies.filter(|l| l.id == id)
}

/// Something the card does in a list, which some lists are through with before others that began earlier.
struct Waits {
    list: Handed,
    /// The frame it was first seen to be handed over in.
    since: Option<u64>,
}

impl Waits {
    fn new(list: u64) -> Waits {
        Waits { list: handed::of(list), since: None }
    }

    /// Nothing more comes of it: the card is through with it, or it never runs.
    fn is_over(&mut self, now: u64) -> bool {
        if self.since.is_none() && self.list.is_over() {
            self.since = Some(now);
        }
        self.list.is_lost() || self.since.is_some_and(|since| since + super::field::FRAMES <= now)
    }
}

/// The card was asked for the size of a structure, and writes it under a number.
struct Asked {
    list: Waits,
    number: u64,
    which: Which,
}

/// A structure is copied to where it stays.
struct Moving {
    list: Waits,
    which: Which,
    to: u64,
    bytes: u64,
}

/// Structures of files on their way from where they were built to where they stay. The oldest are in front.
struct Small {
    /// The card writes smaller sizes here, for the processor: numbers of 8 bytes.
    buffer: ID3D12Resource,
    cpu: usize,
    /// Numbers nobody writes.
    free: Vec<u64>,
    asked: Vec<Asked>,
    known: VecDeque<(Which, u64)>,
    /// There was no room for a copy: none is tried before this frame.
    later: u64,
    moving: Vec<Moving>,
    compact_growth: u64,
    /// Where those lay that have moved: since which frame, where, and how many bytes.
    old: VecDeque<(u64, u64, u64)>,
    /// All bytes of these, and how many there may be.
    waits: u64,
    waits_at_most: u64,
}

/// What a small structure of instances was built of, for us to build it again: the engine's descriptions as they were, in the pool.
#[derive(Clone, Copy, Debug)]
pub(super) struct Kept {
    pub(super) of: Inputs,
    pub(super) place: u64,
}

/// When a structure of instances was built.
#[derive(Default)]
struct Top {
    /// The frame of the last list that built it and was handed over.
    sure: Option<u64>,
    kept: Option<Kept>,
    /// The same of one that is not yet.
    next: Option<(u64, Handed, Option<Kept>)>,
    /// The frame a program last read it in.
    read: u64,
    /// The one we built since, which is shown in its place: where, and how many bytes.
    ours: Option<(u64, u64)>,
}

/// One we build again.
struct Again {
    list: Waits,
    /// The frame it is recorded in, and the one of the engine's that it is built of: which, and since when.
    now: u64,
    of: (u64, u64),
    to: u64,
    bytes: u64,
}

/// What structures of instances leave behind.
#[derive(Default)]
struct Left {
    kept: Vec<Kept>,
    ours: Vec<(u64, u64)>,
}

impl Top {
    fn look(&mut self, left: &mut Left) {
        if !self.next.as_ref().is_some_and(|n| n.1.is_over() || n.1.is_lost()) {
            return;
        }
        let Some((frame, list, kept)) = self.next.take() else { return };
        if list.is_lost() {
            left.kept.extend(kept);
        } else {
            left.kept.extend(std::mem::replace(&mut self.kept, kept));
            left.ours.extend(self.ours.take());
            self.sure = Some(frame);
        }
    }

    fn goes(self, left: &mut Left) {
        left.kept.extend(self.kept.into_iter().chain(self.next.and_then(|n| n.2)));
        left.ours.extend(self.ours);
    }

    /// The engine has it built in a list that may run yet.
    fn is_on_its_way(&self) -> bool {
        self.next.as_ref().is_some_and(|n| !n.1.is_lost())
    }

    /// For the lists that ran.
    fn oldest(&self) -> Option<u64> {
        self.sure.or(self.next.as_ref().map(|n| n.0))
    }

    /// Somebody may still read it: it was built or read not long ago, or we can build it again, and then it is not for long that old places wait for it.
    fn is_in_use(&self, now: u64) -> bool {
        self.kept.is_some() || self.newest().unwrap_or(0).max(self.read) + IN_USE > now
    }

    /// For the one that is recorded.
    fn newest(&self) -> Option<u64> {
        self.next.as_ref().filter(|n| !n.1.is_lost()).map(|n| n.0).or(self.sure)
    }
}

/// Structures of instances, by their places.
#[derive(Default)]
struct Tops {
    built: HashMap<u64, Top>,
    again: Vec<Again>,
    /// What was built up to this frame may name places that are somebody else's by now.
    lost: Option<u64>,
}

/// Frames after which a structure of instances that is neither built nor read holds no old place back, if we cannot build it again ([`FEW`]). (One that is shown is mostly built every frame, but
/// the engine goes on reading some that it no longer builds: for hundreds of frames while a world loads, and in play that for the rays of shadows. After
/// 60 frames alone one was read again behind a teleport, and was empty for 30.)
const IN_USE: u64 = 600;
/// One the engine no longer builds is built again by us so many frames later if something has moved: else all that moves would wait for it.
const AGAIN: u64 = 60;
/// Those of so many instances at the most. (The engine has the large ones built every frame. What it leaves off building and still reads has one.)
const FEW: u32 = 64;
/// So many bytes of old places wait for structures of instances that are in use. What is more goes, and those are shown empty until they are built again.
const WAITS: u64 = 256 << 20;

/// So many sizes can be asked for at once. (The engine has at most 512 structures of files built in a frame. One too many stays as big as it is.)
const SMALL_ASKED: u64 = 8192;
/// So many structures are copied at once.
const MOVES: usize = 256;
/// Frames until a copy is tried again that there was no room for.
const LATER: u64 = 60;

/// Whether structures of files are made smaller, by what `DARNER_PC_RENDER_SMALL_FILES` says. If it says nothing: on AMD's cards, the only ones it was
/// tried with.
fn files_go_small(said: Option<&str>, amd: bool) -> bool {
    match said.map(str::trim) {
        Some("0") => false,
        Some("1") => true,
        _ => amd,
    }
}

impl Small {
    fn new(device: &ID3D12Device) -> Result<Small, String> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let desc = buffer_desc(8 * SMALL_ASKED, D3D12_RESOURCE_FLAG_NONE);
        let mut buffer: Option<ID3D12Resource> = None;
        let mut cpu = std::ptr::null_mut();
        // SAFETY: a plain creation, mapped for good.
        unsafe {
            device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut buffer)
                .map_err(err("the smaller sizes of structures"))?;
            let buffer = buffer.ok_or("no buffer for the smaller sizes of structures")?;
            buffer.Map(0, None, Some(&mut cpu)).map_err(err("the smaller sizes' mapping"))?;
            let free = (0..SMALL_ASKED).rev().map(|n| 8 * n).collect();
            Ok(Small { buffer, cpu: cpu as usize, free, asked: Vec::new(), known: VecDeque::new(), later: 0, moving: Vec::new(), compact_growth: 0, old: VecDeque::new(), waits: 0, waits_at_most: WAITS })
        }
    }

    fn number(&self, at: u64) -> *mut u64 {
        (self.cpu + at as usize) as *mut u64
    }
}

/// Memory of one structure.
#[derive(Clone, Copy, Debug, Default)]
struct Taken {
    len: u64,
    /// It lies somewhere else than its address says, which is a name.
    lies: Option<Lies>,
    /// It lies in the stretch the engine deals out by itself.
    dealt: bool,
    built: Option<Built>,
    /// What is kept beside it, in the pool: where, and how much.
    beside: Option<(u64, u64)>,
}

impl Taken {
    /// How many addresses are its own.
    fn span(&self) -> u64 {
        if self.lies.is_some() { NAME } else { self.len }
    }
}

/// Room for builds to work in, at first. A build that needs more gets it.
const BENCH: u64 = 64 << 20;

/// The same for a recorder of a compute queue, which has a buffer of its own: with several of them [`BENCH`] each is much memory
/// (amarq26 counted 512 MiB for eight).
const OWN_BENCH: u64 = 16 << 20;

/// How large a compute recorder's own buffer is to be, if the one of `has` bytes has no room for `bytes` more behind the `used` ones. `None`: it
/// stays, and is used from its start again. One that is too small for a batch grows until it is as large as the shared one, so a batch is
/// not cut into more pieces than there.
pub(super) fn own_bench(has: Option<u64>, used: u64, bytes: u64) -> Option<u64> {
    let Some(has) = has else { return Some(bytes.max(OWN_BENCH)) };
    let wanted = (used + bytes).min(BENCH).max(bytes);
    (wanted > has).then_some(wanted)
}

/// A buffer builds work in.
#[derive(Clone)]
pub(super) struct Bench {
    pub(super) buffer: ID3D12Resource,
    pub(super) va: u64,
    pub(super) bytes: u64,
}

/// Programs of ours that run for builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Program {
    Triangles,
    Corners,
    Positions,
    Instances,
}

const CODE: [&[u8]; 4] = [
    include_bytes!("../../shaders/rays_triangles.dxil"),
    include_bytes!("../../shaders/rays_corners.dxil"),
    include_bytes!("../../shaders/rays_positions.dxil"),
    include_bytes!("../../shaders/rays_instances.dxil"),
];

/// Since the start.
#[derive(Default)]
pub(crate) struct Counts {
    pub(super) built: AtomicU64,
    pub(super) updated: AtomicU64,
    /// Those the engine wanted brought up to date, but there was nothing the same to start from.
    pub(super) anew: AtomicU64,
    pub(super) of_files: AtomicU64,
    pub(super) of_instances: AtomicU64,
    pub(super) instances: AtomicU64,
    pub(super) made_small: AtomicU64,
    /// Structures of files that were copied to where they stay, and how many bytes less they take there.
    files_small: AtomicU64,
    files_less: AtomicU64,
    /// Times there was no room for such a copy.
    no_room: AtomicU64,
    /// The most bytes of old places that waited for structures of instances in use, and how many bytes did not, as there were too many.
    old_most: AtomicU64,
    old_too_many: AtomicU64,
    /// Structures of instances we built again as the engine did not.
    of_ours: AtomicU64,
    pub(super) unpacked: AtomicU64,
    pub(super) triangles: AtomicU64,
    /// The buffers builds work in (one for the graphics queue, and one of each recorder for a compute queue that has built), and their bytes. They stay.
    pub(super) benches: AtomicU64,
    pub(super) bench_bytes: AtomicU64,
    /// Sizes the engine asked for; memory it took and gave back; what there was none for.
    asked: AtomicU64,
    taken: AtomicU64,
    given_back: AtomicU64,
    refused: AtomicU64,
    /// The most materials of what rays may hit in a frame, the most new structures of files, and frames with as many of those as may be.
    materials: AtomicU64,
    files_new: AtomicU64,
    files_full: AtomicU64,
    /// The most bytes the engine counted in a frame for its own structures, and how many it allows.
    counted: AtomicU64,
    allowed: AtomicU64,
    /// Programs that were given one that has memory, but was never built: they get the one with nothing in it.
    pub(super) early: AtomicU64,
}

/// See the module.
pub(crate) struct Rays {
    device: ID3D12Device5,
    structures: Field,
    /// See [`apart`].
    _numbers: Option<Numbers>,
    /// Where the triangles of a structure's geometry are kept, and for one of instances where each instance's are.
    pool: Field,
    /// For every [`ALIGN`] bytes of the structures' memory: where in the pool the triangles of the one that begins there are.
    places: Mapped,
    /// By their places. Each belongs to whoever took it, until it is given back.
    taken: Mutex<HashMap<u64, Taken>>,
    /// Structures of files are made smaller ([`files_go_small`]).
    pub(super) files_small: AtomicBool,
    /// (Locked before `taken`.)
    small: Mutex<Small>,
    names: Mutex<Names>,
    /// (Locked behind `taken`.)
    tops: Mutex<Tops>,
    /// Given back, but still a structure for the card: since which frame, where, and its bytes. (Locked after `taken`, never before it.)
    fading: Mutex<Vec<(u64, u64, u64)>>,
    /// The stretch the engine deals out by itself.
    dealt: Mutex<Vec<(u64, u64)>>,
    /// What all builds on the graphics queue work in.
    bench: Mutex<Option<Bench>>,
    /// The lists that were given it and are still open.
    at_bench: Mutex<Vec<(u64, Handed)>>,
    pub(super) signature: ID3D12RootSignature,
    programs: [ID3D12PipelineState; 4],
    /// A structure with no instances, for programs whose own is not there.
    pub(super) nothing: u64,
    /// The bytes a structure without geometry takes.
    pub(super) least: u64,
    /// The card can build structures at all.
    builds: bool,
    /// Structures are built (else rays hit nothing: [`super::light::rays`]).
    on: bool,
    /// Flags a structure is not brought up to date with, though it was built with them.
    not_again: u32,
    /// One of AMD's cards: see [`Self::may_be_updated`] and [`Self::at_once`].
    radeon: Option<Radeon>,
    frame: AtomicU64,
    old: Mutex<Vec<(u64, ID3D12Resource, Vec<Handed>)>>,
    /// What became of each structure, if somebody looks at them ([`super::listing::follows_rays`]): when, what, its address, and a number.
    past: Mutex<Vec<(u64, &'static str, u64, u64)>>,
    pub(super) counts: Counts,
}

// SAFETY: D3D12 objects are free-threaded; the rest is atomics and mutexes.
unsafe impl Send for Rays {}
// SAFETY: as above.
unsafe impl Sync for Rays {}

/// What reads and writes structures, and what builds them, waits for what did before.
pub(super) fn barrier(list: &ID3D12GraphicsCommandList7) {
    let structures = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE | D3D12_BARRIER_SYNC_COPY_RAYTRACING_ACCELERATION_STRUCTURE,
        SyncAfter: D3D12_BARRIER_SYNC_ALL,
        AccessBefore: D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_WRITE | D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_READ,
        AccessAfter: D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_WRITE | D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_READ,
    };
    let memory = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_ALL,
        SyncAfter: D3D12_BARRIER_SYNC_ALL,
        AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
        AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
    };
    let all = [memory, structures];
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_GLOBAL,
        NumBarriers: all.len() as u32,
        Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: all.as_ptr() },
    };
    // SAFETY: a list of the caller's; the barriers live for the call.
    unsafe { list.Barrier(&[group]) };
}

/// The API's description of a build's inputs. (`descriptions` has to live as long as it is used.)
pub(super) fn inputs(kind: u32, flags: u32, count: u32, instances: u64, descriptions: &[D3D12_RAYTRACING_GEOMETRY_DESC]) -> D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
    D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE(kind as i32),
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(flags as i32),
        NumDescs: count,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: if kind == TOP {
            D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: instances }
        } else {
            D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: descriptions.as_ptr() }
        },
    }
}

/// How much a structure takes, a build's own notes, and an update's.
fn ask(device: &ID3D12Device5, inputs: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS) -> [u64; 3] {
    let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    // SAFETY: a description that lives for the call, and our own answer.
    unsafe { device.GetRaytracingAccelerationStructurePrebuildInfo(inputs, &mut info) };
    [info.ResultDataMaxSizeInBytes, info.ScratchDataSizeInBytes, info.UpdateScratchDataSizeInBytes].map(|n| n.max(1).next_multiple_of(ALIGN))
}

/// A buffer of the card's own memory that builds work in: programs of ours and the builder read some of it and write some at the same time.
/// (It is made without a state for the whole of it, which would be one or the other.)
pub(super) fn own_buffer(device: &ID3D12Device, bytes: u64) -> Result<ID3D12Resource, String> {
    let desc = D3D12_RESOURCE_DESC1 {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let properties = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let device: ID3D12Device10 = device.cast().map_err(err("the device is no ID3D12Device10"))?;
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource3(&properties, D3D12_HEAP_FLAG_NONE, &desc, D3D12_BARRIER_LAYOUT_UNDEFINED, None, None, None, &mut made) }
        .map_err(err("a buffer for builds"))?;
    let made = made.ok_or("no buffer for builds")?;
    // SAFETY: a name for whoever looks at a capture.
    let _ = unsafe { made.SetName(w!("the builds' bench")) };
    // (Every build writes and reads here. Without a word of ours it would leave a full card before what is drawn into.)
    super::stale::count(&[&made], false);
    Ok(made)
}

impl Rays {
    /// `mapper`: who puts memory behind the structures' addresses.
    pub(crate) fn new(device: &ID3D12Device, mapper: &Arc<Mapper>) -> Result<Rays, String> {
        Rays::on_a_card(device, mapper, super::card::rays_of(device), super::card::radeon())
    }

    /// `tier`: how much of ray tracing the card has. Below 1.1 rays hit nothing, below 1.0 nothing is ever built.
    fn on_a_card(device: &ID3D12Device, mapper: &Arc<Mapper>, tier: i32, radeon: Option<Radeon>) -> Result<Rays, String> {
        let builds = tier >= D3D12_RAYTRACING_TIER_1_0.0;
        let own: ID3D12Device5 = device.cast().map_err(err("the device's ray tracing"))?;
        // SAFETY: plain creations; programs of ours, whose root signature stands in each of them.
        let (queue, signature, programs) = unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .map_err(err("the structures' queue"))?;
            let signature: ID3D12RootSignature = device.CreateRootSignature(0, CODE[0]).map_err(err("the builds' root signature"))?;
            let make = |code: &[u8]| {
                let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                };
                let made = device.CreateComputePipelineState::<ID3D12PipelineState>(&desc);
                std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
                made.map_err(err("a program for builds"))
            };
            (queue, signature.clone(), [make(CODE[0])?, make(CODE[1])?, make(CODE[2])?, make(CODE[3])?])
        };
        let (structures, numbers) = apart(|| Field::new(device, mapper, SPAN, builds))?;
        let pool = Field::new(device, mapper, POOL, false)?;
        let places = Mapped::new(device, SPAN / ALIGN * 4)?;
        // SAFETY: the whole mapping, which is ours.
        unsafe { std::ptr::write_bytes(places.cpu as *mut u8, 0xff, places.bytes as usize) };
        let least = if builds { ask(&own, &inputs(BOTTOM, FAST_TRACE, 0, 0, &[]))[0] } else { NOBODY };
        let names = structures.take_bare(NAMES);
        if names != Some(0) {
            return Err("the names of structures are not the first addresses".into());
        }
        let files_small = files_go_small(std::env::var("DARNER_PC_RENDER_SMALL_FILES").ok().as_deref(), radeon.is_some());
        if !files_small {
            tracing::info!("PC renderer: structures of the game's files stay as big as they are built");
        }
        // (Without builds an address with memory behind it, which no program looks at.)
        let nothing = if builds { empty(device, &own, &queue, &structures, mapper)? } else { structures.va + structures.take(NOBODY)? };
        // (The first of the pool is nobody's and stays noughts: where a program is led there, no triangle is found.)
        pool.take(ALIGN)?;
        Ok(Rays {
            device: own,
            nothing,
            least,
            on: tier >= D3D12_RAYTRACING_TIER_1_1.0 && super::light::rays(),
            builds,
            not_again: if of_nvidia(device) { ALLOW_COMPACTION } else { 0 },
            radeon,
            structures,
            _numbers: numbers,
            pool,
            places,
            taken: Mutex::default(),
            files_small: AtomicBool::new(files_small),
            small: Mutex::new(Small::new(device)?),
            tops: Mutex::default(),
            names: Mutex::new(Names { free: (0..NAMES / NAME).rev().map(|n| n * NAME).collect(), leaving: VecDeque::new() }),
            fading: Mutex::default(),
            dealt: Mutex::default(),
            bench: Mutex::default(),
            at_bench: Mutex::default(),
            signature,
            programs,
            frame: AtomicU64::new(0),
            old: Mutex::default(),
            past: Mutex::default(),
            counts: Counts::default(),
        })
    }

    /// Structures are built.
    pub(super) fn on(&self) -> bool {
        self.on
    }

    /// Whether a structure built with the flags `was` may be brought up to date with `now`, by its card. On AMD's a structure of instances is built
    /// anew instead (the update can stop the card for good), and any other whose smaller copy is wanted now and was not then, or the other way
    /// round. (From VODKA, GPL-3.0-or-later: VGLALALA and iceboerg00.)
    pub(super) fn may_be_updated(&self, top: bool, was: u32, now: u32) -> bool {
        self.radeon.is_none() || !top && (was ^ now) & ALLOW_COMPACTION == 0
    }

    /// So many builds run beside each other at the most, if there is a limit. RX 6000 cards are lost in long rows of them; there nothing of ours runs
    /// beside them either. (VODKA's, too.)
    pub(super) fn at_once(&self) -> Option<usize> {
        (self.radeon == Some(Radeon::Rdna2)).then_some(4)
    }

    /// The flags a structure built with `flags` is brought up to date with.
    pub(super) fn again(&self, flags: u32) -> u32 {
        flags & !self.not_again | PERFORM_UPDATE
    }

    pub(super) fn program(&self, which: Program) -> &ID3D12PipelineState {
        &self.programs[which as usize]
    }

    fn taken(&self) -> MutexGuard<'_, HashMap<u64, Taken>> {
        self.taken.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn fading(&self) -> MutexGuard<'_, Vec<(u64, u64, u64)>> {
        self.fading.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The card's address of the pool, and what programs that look instances up in it want to know of the structures' memory.
    pub(super) fn pool(&self) -> u64 {
        self.pool.va
    }
    pub(super) fn places(&self) -> (u64, [u32; 4]) {
        (self.places.va, [self.structures.va as u32, (self.structures.va >> 32) as u32, (SPAN / ALIGN) as u32, (NAMES / ALIGN) as u32])
    }

    /// An address lies in the structures' memory.
    pub(crate) fn holds(&self, at: u64) -> bool {
        at.wrapping_sub(self.structures.va) < SPAN
    }

    // -----------------------------------------------------------------------
    // What the engine asks.
    // -----------------------------------------------------------------------

    /// How big a structure gets.
    pub(super) fn sizes(&self, of: &Inputs, geometries: &[Geometry]) -> [u64; 3] {
        self.counts.asked.fetch_add(1, Relaxed);
        if !self.builds {
            return [NOBODY; 3];
        }
        // (The builder looks whether an address is there, not where it is.)
        let there = |address: u64| if address != 0 { ALIGN } else { 0 };
        let all: Vec<_> = geometries.iter().map(|g| g.for_card([there(g.transform()), if g.counts().0 != 0 { ALIGN } else { 0 }, ALIGN])).collect();
        ask(&self.device, &inputs(of.kind, of.wanted(), if of.kind == TOP { of.count } else { all.len() as u32 }, ALIGN, &all))
    }

    /// The same for a description of the engine's. Where none are built those of geometry take nothing: that is the engine's own word for none, and it
    /// takes no memory and builds nothing then.
    ///
    /// # Safety
    /// It and its geometries are alive for the call.
    pub(crate) unsafe fn sizes_of(&self, description: usize) -> [u64; 3] {
        // SAFETY: the caller's.
        unsafe {
            let of = get::<Inputs>(description);
            if !self.on && of.kind != TOP {
                return [0; 3];
            }
            self.sizes(&of, &of.geometries())
        }
    }

    /// What a structure of one of the game's files is built from.
    pub(super) fn of_file(&self, of: Inputs) -> Inputs {
        if self.files_small.load(Relaxed) { of.to_go_small() } else { of }
    }

    /// Memory for a structure of one of the game's files, by the description in its record: the address it goes by.
    ///
    /// # Safety
    /// As [`Self::sizes_of`].
    pub(crate) unsafe fn take_file_sized(&self, description: usize) -> Option<(u64, u64)> {
        // SAFETY: the caller's.
        let (of, geometries) = unsafe {
            let of = self.of_file(get(description));
            (of, of.geometries())
        };
        let [bytes, ..] = self.sizes(&of, &geometries);
        let name = if self.files_small.load(Relaxed) && of.goes_small() { self.names().free.pop() } else { None };
        // (Without a name to spare it lies where its address says, as big as it is.)
        let Some(name) = name else { return self.take(bytes).map(|address| (address, bytes)) };
        match self.structures.take(bytes) {
            Ok(place) => {
                self.counts.taken.fetch_add(1, Relaxed);
                self.notes("taken", name, bytes);
                self.places.put((name / ALIGN) as u32 + 1, (place / ALIGN) as u32);
                let id = self.counts.taken.load(Relaxed);
                self.taken().insert(name, Taken { len: bytes, lies: Some(Lies { at: place, bytes, id, asked: false }), ..Default::default() });
                Some((self.structures.va + name, bytes))
            }
            Err(_) => {
                self.names().free.push(name);
                self.counts.refused.fetch_add(1, Relaxed);
                None
            }
        }
    }

    #[cfg(test)]
    pub(crate) unsafe fn take_of_file(&self, description: usize) -> Option<u64> {
        // SAFETY: identical description contract to take_file_sized.
        unsafe { self.take_file_sized(description) }.map(|(address, _)| address)
    }

    /// Where a structure lies that goes by an address, and how much memory it has there.
    pub(super) fn lies(&self, address: u64) -> Option<(u64, u64)> {
        self.taken().get(&address.wrapping_sub(self.structures.va)).map(|t| t.lies.map_or((address, t.len), |l| (self.structures.va + l.at, l.bytes)))
    }

    /// It has been built at its full size and is on its way to a smaller place, or there.
    /// (Not if the list that built it never ran: then there is nothing yet.)
    pub(super) fn gets_small(&self, address: u64) -> bool {
        let at = address.wrapping_sub(self.structures.va);
        let s = self.small();
        let lies = self.taken().get(&at).and_then(|t| t.lies);
        lies.is_some_and(|l| l.asked && !s.asked.iter().any(|a| a.which == (at, l.id) && a.list.list.is_lost()))
    }

    /// The open list `list` builds a file's structure and writes how small it can be: where to. `None`: nobody wants to know.
    pub(super) fn asks_small(&self, address: u64, list: u64) -> Option<(ID3D12Resource, u64)> {
        let at = address.wrapping_sub(self.structures.va);
        let mut s = self.small();
        let mut taken = self.taken();
        let lies = taken.get_mut(&at)?.lies.as_mut()?;
        let which = (at, lies.id);
        // (Whoever asked before did so in a list that never runs.)
        if let Some(n) = s.asked.iter().position(|a| a.which == which) {
            let before = s.asked.remove(n);
            s.free.push(before.number);
        }
        let number = s.free.pop();
        lies.asked = number.is_some();
        let number = number?;
        // SAFETY: a number of the mapping, which no list on its way writes.
        unsafe { s.number(number).write_volatile(0) };
        s.asked.push(Asked { list: Waits::new(list), number, which });
        Some((s.buffer.clone(), number))
    }

    /// Structures of files whose smaller size is known: from where to where the open list `list` has to copy them.
    pub(super) fn moves(&self, list: u64) -> Vec<(u64, u64)> {
        let mut s = self.small();
        let now = self.frame.load(Relaxed);
        let mut all = Vec::new();
        if s.known.is_empty() || now < s.later {
            return all;
        }
        let taken = self.taken();
        while all.len() < MOVES
            && let Some((which, bytes)) = s.known.pop_front()
        {
            // (One that was given back needs none.)
            let Some(lies) = lies_of(&taken, which) else { continue };
            let target = if super::rt_budget::transitioning() {
                self.structures.compact(bytes, &mut s.compact_growth)
            } else {
                self.structures.take_behind(bytes).map(Some)
            };
            let to = match target {
                Ok(Some(to)) => to,
                // A paced copy keeps its live source, including all TLAS
                // references, and remains first in line on the next frame.
                Ok(None) => {
                    s.known.push_front((which, bytes));
                    s.later = now + 1;
                    break;
                }
                Err(_) => {
                    s.known.push_front((which, bytes));
                    s.later = now + LATER;
                    self.counts.no_room.fetch_add(1, Relaxed);
                    break;
                }
            };
            s.moving.push(Moving { list: Waits::new(list), which, to, bytes });
            all.push((self.structures.va + lies.at, self.structures.va + to));
        }
        all
    }

    /// What lists of some frames ago did for structures of files: their smaller size is there, or they are where they stay.
    fn settle(&self, now: u64) {
        let mut s = self.small();
        s.compact_growth = 0;
        let mut taken = self.taken();
        let asked: Vec<_> = s.asked.extract_if(.., |a| a.list.is_over(now)).collect();
        for Asked { list, number, which } in asked {
            // SAFETY: a number of the mapping, and the list that writes it is through or never runs.
            let bytes = unsafe { s.number(number).read_volatile() }.next_multiple_of(ALIGN);
            s.free.push(number);
            let Some(lies) = lies_of(&taken, which) else { continue };
            if list.list.is_lost() {
                // (It was not built either: the engine may have that done again.)
                if let Some(l) = taken.get_mut(&which.0).and_then(|t| t.lies.as_mut()) {
                    l.asked = false;
                }
            } else if bytes != 0 && bytes < lies.bytes {
                s.known.push_back((which, bytes));
            }
        }
        let moved: Vec<_> = s.moving.extract_if(.., |m| m.list.is_over(now)).collect();
        for Moving { list, which, to, bytes } in moved {
            if list.list.is_lost() {
                s.known.push_back((which, bytes));
            }
            if list.list.is_lost() || lies_of(&taken, which).is_none() {
                self.structures.leave(to, bytes, now);
                continue;
            }
            let Some(t) = taken.get_mut(&which.0) else { continue };
            let Some(l) = &mut t.lies else { continue };
            // Lists of instances built from here on name the new place. Those on their way may name either.
            self.places.put((which.0 / ALIGN) as u32 + 1, (to / ALIGN) as u32);
            s.old.push_back((now, l.at, l.bytes));
            s.waits += l.bytes;
            self.counts.files_small.fetch_add(1, Relaxed);
            self.counts.files_less.fetch_add(l.bytes - bytes, Relaxed);
            (l.at, l.bytes) = (to, bytes);
            t.built = t.built.map(|b| Built { small: true, ..b });
        }
        drop(taken);
        let mut tops = self.tops();
        let mut left = Left::default();
        tops.built.values_mut().for_each(|t| t.look(&mut left));
        let over: Vec<_> = tops.again.extract_if(.., |a| a.list.is_over(now)).collect();
        for a in over {
            // (Not if the engine had it built since, or gave it back.)
            let top = tops.built.get_mut(&a.of.0).filter(|t| !a.list.list.is_lost() && !t.is_on_its_way() && t.sure == Some(a.of.1));
            let Some(top) = top else {
                left.ours.push((a.to, a.bytes));
                continue;
            };
            left.ours.extend(top.ours.replace((a.to, a.bytes)));
            top.sure = Some(a.now);
            self.counts.of_ours.fetch_add(1, Relaxed);
        }
        self.leave(left, now);
        let of_all = tops.built.values().filter_map(Top::oldest).min().unwrap_or(u64::MAX);
        let in_use = tops.built.values().filter(|t| t.is_in_use(now)).filter_map(Top::oldest).min().unwrap_or(u64::MAX);
        self.counts.old_most.fetch_max(s.waits, Relaxed);
        while let Some((since, at, bytes)) = {
            let too_many = s.waits > s.waits_at_most;
            next_if(&mut s.old, |o| o.0 < in_use || too_many)
        } {
            if since >= of_all {
                tops.lost = Some(since);
            }
            if since >= in_use && self.counts.old_too_many.fetch_add(bytes, Relaxed) == 0 {
                tracing::warn!("PC renderer: {} MiB of old places of ray structures wait for structures of instances in use: the oldest go (counted from here on)", s.waits >> 20);
            }
            s.waits -= bytes;
            self.structures.leave(at, bytes, now);
        }
    }

    fn leave(&self, left: Left, now: u64) {
        left.kept.iter().for_each(|k| self.pool.leave(k.place, 64 * u64::from(k.of.count), now));
        left.ours.iter().for_each(|&(at, bytes)| self.structures.leave(at, bytes, now));
    }

    /// A program reads the structure of instances there: which one it gets, the engine's or the one we built since. What that names stays for some frames.
    /// `None`: it was built so long ago that what it names may not be there any more.
    pub(super) fn reads(&self, address: u64) -> Option<u64> {
        let mut tops = self.tops();
        let lost = tops.lost;
        let Some(top) = tops.built.get_mut(&address.wrapping_sub(self.structures.va)) else { return Some(address) };
        top.read = self.frame.load(Relaxed);
        if lost.is_some_and(|lost| top.newest().is_some_and(|built| built <= lost)) {
            return None;
        }
        Some(top.ours.filter(|_| !top.is_on_its_way()).map_or(address, |(at, _)| self.structures.va + at))
    }

    /// Room in the pool for the descriptions of a structure of few instances. (`None`: it has more, or there is no room. Then it is not built again by us.)
    pub(super) fn keeps(&self, of: &Inputs) -> Option<Kept> {
        let few = of.kind == TOP && (1..=FEW).contains(&of.count);
        few.then(|| self.pool.take(64 * u64::from(of.count)).ok()).flatten().map(|place| Kept { of: *of, place })
    }

    /// Structures of instances that the engine has not had built for some time, though something they may name has moved since. (Whether they are read or
    /// not: after a long pause the first frame reads them, and then it is too late.)
    pub(super) fn stale(&self) -> Vec<u64> {
        let now = self.frame.load(Relaxed);
        let waits = self.small().old.back().map(|o| o.0);
        let tops = self.tops();
        let Some(moved) = waits.max(tops.lost) else { return Vec::new() };
        let is_stale = |at: &u64, t: &Top| {
            t.kept.is_some() && !t.is_on_its_way() && t.sure.is_some_and(|s| s <= moved && s + AGAIN <= now) && tops.again.iter().all(|a| a.of.0 != *at)
        };
        tops.built.iter().filter(|(at, t)| is_stale(at, t)).map(|(at, _)| *at).collect()
    }

    /// One of these is built again in the open list `list`: what of, and where to. (Not where it is: programs read it there.)
    pub(super) fn again_at(&self, stale: u64, bytes: u64, list: u64) -> Option<(Kept, u64)> {
        let mut tops = self.tops();
        let top = tops.built.get(&stale)?;
        let (kept, since) = (top.kept?, top.sure?);
        let to = self.structures.take(bytes).ok()?;
        tops.again.push(Again { list: Waits::new(list), now: self.frame.load(Relaxed), of: (stale, since), to, bytes });
        Some((kept, self.structures.va + to))
    }

    pub(super) fn kept_of(&self, stale: u64) -> Option<Inputs> {
        self.tops().built.get(&stale)?.kept.map(|k| k.of)
    }

    #[cfg(test)]
    pub(super) fn old_at_most(&self, bytes: u64) {
        self.small().waits_at_most = bytes;
    }

    /// The most bytes of old places that waited, and how many did not though somebody read what names them.
    #[cfg(test)]
    pub(super) fn old_most(&self) -> (u64, u64) {
        (self.counts.old_most.load(Relaxed), self.counts.old_too_many.load(Relaxed))
    }

    fn tops(&self) -> MutexGuard<'_, Tops> {
        self.tops.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn names(&self) -> MutexGuard<'_, Names> {
        self.names.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn small(&self) -> MutexGuard<'_, Small> {
        self.small.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What is dealt out: bytes, and names.
    #[cfg(test)]
    pub(super) fn used(&self) -> (u64, usize) {
        (self.structures.bytes().0, (NAMES / NAME) as usize - self.names().free.len())
    }

    /// All addresses nobody has, so that there are none to be had: for tests.
    #[cfg(test)]
    pub(super) fn take_the_rest(&self) -> Vec<(u64, u64)> {
        let sizes = (0..32).rev().map(|n| ALIGN << n);
        sizes.flat_map(|bytes| std::iter::from_fn(move || self.structures.take_bare(bytes)).map(move |at| (at, bytes))).collect()
    }

    #[cfg(test)]
    pub(super) fn leave_the_rest(&self, rest: Vec<(u64, u64)>) {
        rest.into_iter().for_each(|(at, bytes)| self.structures.leave_bare(at, bytes, self.frame.load(Relaxed)));
    }

    /// Memory for a structure: its address.
    pub(crate) fn take(&self, bytes: u64) -> Option<u64> {
        match self.structures.take(bytes) {
            Ok(at) => {
                self.counts.taken.fetch_add(1, Relaxed);
                self.notes("taken", at, bytes);
                self.taken().insert(at, Taken { len: bytes, ..Default::default() });
                Some(self.structures.va + at)
            }
            Err(_) => {
                self.counts.refused.fetch_add(1, Relaxed);
                None
            }
        }
    }

    /// A stretch the engine deals out by itself: memory comes behind the pieces.
    pub(crate) fn take_stretch(&self, bytes: u64) -> Option<u64> {
        let at = self.structures.take_bare(bytes)?;
        self.dealt.lock().unwrap_or_else(|e| e.into_inner()).push((at, bytes));
        Some(self.structures.va + at)
    }

    /// The engine dealt out a piece of its stretch. `false`: there is no memory for it.
    pub(crate) fn piece(&self, address: u64, bytes: u64) -> bool {
        if !self.holds(address) || bytes == 0 {
            return false;
        }
        let at = address - self.structures.va;
        if self.structures.back(at, bytes).is_err() {
            self.counts.refused.fetch_add(1, Relaxed);
            return false;
        }
        self.counts.taken.fetch_add(1, Relaxed);
        self.notes("dealt out", at, bytes);
        // (What lay there and began elsewhere is overwritten soon. One that begins at the same place gets a new entry when it is built. Where a smaller
        // one was built since at the beginning of what lay there, and this piece lies behind it, the entry is that one's.)
        {
            let taken = self.taken();
            self.fading().retain(|&(_, from, len)| {
                let over = from != at && from < at + bytes && at < from + len;
                if over && taken.get(&from).is_none_or(|t| t.built.is_none()) {
                    self.places.put((from / ALIGN) as u32, NOWHERE);
                }
                !over
            });
        }
        let before = self.taken().insert(at, Taken { len: bytes, dealt: true, ..Default::default() });
        // (One that began there and that nobody told us the end of.)
        if let Some(t) = before {
            self.leaves(at, &t, self.frame.load(Relaxed));
        }
        true
    }

    /// The engine gives an address back (`why`: for whoever looks at it later). `true`: it was ours to deal out, and nobody else has to hear
    /// of it.
    pub(crate) fn given_back(&self, address: u64, why: &'static str) -> bool {
        if !self.holds(address) {
            return false;
        }
        let at = address - self.structures.va;
        self.notes(why, at, 0);
        let now = self.frame.load(Relaxed);
        // (The first piece of a stretch begins where the stretch does. The engine gives the stretch back when nothing of it is used.)
        let gone = self.taken().remove(&at);
        if let Some(t) = gone {
            self.leaves(at, &t, now);
            return !t.dealt;
        }
        let mut stretches = self.dealt.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = stretches.iter().position(|s| s.0 == at) {
            let (at, bytes) = stretches.swap_remove(i);
            let left: Vec<_> = self.taken().extract_if(|a, _| (at..at + bytes).contains(a)).collect();
            left.iter().for_each(|(at, t)| self.leaves(*at, t, now));
            self.structures.leave_bare(at, bytes, now);
            return true;
        }
        // (A piece nobody told us of is the engine's own to give back.)
        !stretches.iter().any(|&(from, bytes)| (from..from + bytes).contains(&at))
    }

    fn notes(&self, what: &'static str, at: u64, number: u64) {
        if super::listing::follows_rays() {
            self.past.lock().unwrap_or_else(|e| e.into_inner()).push((self.frame.load(Relaxed), what, at, number));
        }
    }

    /// What became of each structure, a line each: the frame, what, its address, and a number (bytes, an entry, flags, or another address).
    pub(super) fn past(&self) -> String {
        let all = self.past.lock().unwrap_or_else(|e| e.into_inner());
        let mut text = format!("now {}\n", self.frame.load(Relaxed));
        all.iter().for_each(|(frame, what, at, number)| text.push_str(&format!("{frame} {what} {:#x} {number:#x}\n", self.structures.va + at)));
        text
    }

    /// There is no structure of instances there any more.
    fn forgets(&self, at: u64, now: u64) {
        let Some(top) = self.tops().built.remove(&at) else { return };
        let mut left = Left::default();
        top.goes(&mut left);
        self.leave(left, now);
    }

    fn leaves(&self, at: u64, t: &Taken, now: u64) {
        self.counts.given_back.fetch_add(1, Relaxed);
        self.forgets(at, now);
        // The list of places keeps it until its memory goes ([`Rays::frame`]): the card reads that list when it builds, and may be two frames behind.
        // The engine gives a structure back a frame or two after its last use. (Until 12-24 it was struck out at once, and what it belonged to was
        // missing from reflections for a frame.)
        let mut fading = self.fading();
        fading.retain(|f| f.1 != at);
        fading.push((now, at, t.span()));
        drop(fading);
        if let Some((place, bytes)) = t.beside {
            self.pool.leave(place, bytes, now);
        }
        if let Some(l) = t.lies {
            self.structures.leave(l.at, l.bytes, now);
            self.names().leaving.push_back((now, at));
        } else if t.dealt {
            self.structures.leave_memory(at, t.len, now);
        } else {
            self.structures.leave(at, t.len, now);
        }
    }

    // -----------------------------------------------------------------------
    // What the recorder does.
    // -----------------------------------------------------------------------

    /// How much memory a structure's address has, and what was built there.
    pub(super) fn at(&self, address: u64) -> Option<(u64, Option<Built>)> {
        if !self.holds(address) {
            return None;
        }
        self.taken().get(&(address - self.structures.va)).map(|t| (t.len, t.built))
    }

    /// For people: what lies at an address where no structure's memory begins, and since when.
    pub(super) fn whereabouts(&self, address: u64) -> String {
        if !self.holds(address) {
            return format!("{address:#x}, not among the structures");
        }
        let at = address - self.structures.va;
        if let Some((from, len)) = self.taken().iter().map(|(from, t)| (*from, t.span())).find(|&(from, len)| (from..from + len).contains(&at)) {
            return format!("{address:#x}, {} bytes into one of {len}", at - from);
        }
        let now = self.frame.load(Relaxed);
        if let Some(&(since, from, _)) = self.fading().iter().find(|&&(_, from, len)| (from..from + len).contains(&at)) {
            return format!("{address:#x}, given back {} frames ago{}", now.saturating_sub(since), if from == at { "" } else { ", inside another" });
        }
        let dealt = self.dealt.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(from, len)| (from..from + len).contains(&at));
        format!("{address:#x}, {}", if dealt { "in a stretch of the engine's, dealt out to nobody" } else { "given back long ago or never dealt out" })
    }

    /// A structure is built at an address from here on. `beside`: the bytes that are kept beside it. `top`: it is one of instances, and next time it
    /// may be some more, and what is kept of it ([`Self::keeps`]). Where they go (the same place as before if it serves), or [`NOWHERE`].
    pub(super) fn built(&self, address: u64, built: Built, beside: u64, top: Option<(u64, Option<Kept>)>) -> u32 {
        let at = address.wrapping_sub(self.structures.va);
        let now = self.frame.load(Relaxed);
        self.notes("built", at, built.flags.into());
        let mut taken = self.taken();
        let Some(t) = taken.get_mut(&at) else { return NOWHERE };
        let serves = |have: u64| have >= beside && have <= 2 * beside.next_multiple_of(4096);
        if let Some((place, bytes)) = t.beside.filter(|&(_, bytes)| beside == 0 || !serves(bytes)) {
            self.pool.leave(place, bytes, now);
            t.beside = None;
        }
        if t.beside.is_none() && beside != 0 {
            let bytes = if top.is_some() { beside + beside / 4 } else { beside };
            t.beside = self.pool.take(bytes).ok().map(|place| (place, bytes));
        }
        t.built = Some(built);
        if let Some((list, kept)) = top {
            let mut tops = self.tops();
            let top = tops.built.entry(at).or_default();
            let mut left = Left::default();
            top.look(&mut left);
            left.kept.extend(top.next.replace((now, handed::of(list), kept)).and_then(|n| n.2));
            self.leave(left, now);
        } else {
            self.forgets(at, now);
        }
        let place = t.beside.map(|(place, _)| place as u32);
        // (No instance can be of a structure of instances. One that is still said to be of what lay here before is left out: with it the card's builder
        // made a structure no ray hit anything in.)
        self.places.put((at / ALIGN) as u32, if top.is_some() { NOWHERE } else { place.unwrap_or(UNKEPT) });
        place.unwrap_or(NOWHERE)
    }

    /// A structure was made smaller: what is kept beside it goes along. (The first one's lists still find it where it was.)
    pub(super) fn made_small(&self, from: u64, to: u64) {
        let [from, to] = [from, to].map(|a| a.wrapping_sub(self.structures.va));
        self.notes("made smaller at", from, self.structures.va + to);
        let mut taken = self.taken();
        let Some(&source) = taken.get(&from) else { return };
        if !taken.contains_key(&to) {
            return;
        }
        if let Some(t) = taken.get_mut(&from) {
            t.beside = None;
        }
        if let Some(t) = taken.get_mut(&to) {
            if let Some((place, bytes)) = t.beside.take() {
                self.pool.leave(place, bytes, self.frame.load(Relaxed));
            }
            (t.built, t.beside) = (source.built.map(|b| Built { small: true, ..b }), source.beside);
        }
        self.places.put((to / ALIGN) as u32, source.beside.map_or(UNKEPT, |(place, _)| place as u32));
    }

    /// For a structure of instances: where in the pool it is said where each one's triangles are.
    pub(super) fn beside(&self, address: u64) -> Option<u64> {
        self.taken().get(&address.wrapping_sub(self.structures.va))?.beside.map(|(place, _)| place)
    }

    /// The buffer builds on the graphics queue work in, with room for one that needs `bytes`, for the open list `list`. It is that list's until it
    /// ends. The next one asks again: there may be a larger one.
    pub(super) fn bench(&self, bytes: u64, list: u64) -> Result<Bench, String> {
        let mut shared = self.bench.lock().unwrap_or_else(|e| e.into_inner());
        let mut lists = self.at_bench.lock().unwrap_or_else(|e| e.into_inner());
        let given = match shared.as_ref().filter(|b| bytes <= b.bytes) {
            Some(there) => there.clone(),
            None => {
                let made = self.larger_bench(shared.clone(), bytes.max(BENCH), lists.iter().map(|(_, l)| l.clone()).collect())?;
                lists.clear();
                *shared = Some(made.clone());
                made
            }
        };
        lists.retain(|(_, l)| l.is_open());
        if !lists.iter().any(|&(n, _)| n == list) {
            lists.push((list, handed::of(list)));
        }
        Ok(given)
    }

    /// One of at least `bytes` bytes in the place of `old`, which goes when no list uses it any more. (`lists`: those that were given it and may still be open.)
    pub(super) fn larger_bench(&self, old: Option<Bench>, bytes: u64, lists: Vec<Handed>) -> Result<Bench, String> {
        let bytes = bytes.next_power_of_two();
        // SAFETY: a plain query.
        let made = own_buffer(&self.device, bytes).map(|buffer| Bench { va: unsafe { buffer.GetGPUVirtualAddress() }, buffer, bytes })?;
        self.counts.bench_bytes.fetch_add(bytes, Relaxed);
        if let Some(old) = old {
            self.counts.bench_bytes.fetch_sub(old.bytes, Relaxed);
            self.no_longer(old.buffer, lists);
        } else {
            self.counts.benches.fetch_add(1, Relaxed);
        }
        Ok(made)
    }

    /// A buffer the lists sent so far still use, and `lists`, which may be sent much later.
    fn no_longer(&self, buffer: ID3D12Resource, lists: Vec<Handed>) {
        self.old.lock().unwrap_or_else(|e| e.into_inner()).push((self.frame.load(Relaxed), buffer, lists));
    }

    /// How full the engine's own lists for rays were in a frame ([`Counts`]).
    pub(super) fn full(&self, materials: u64, files: [u64; 2], bytes: [u64; 2]) {
        let c = &self.counts;
        c.materials.fetch_max(materials, Relaxed);
        c.files_new.fetch_max(files[0], Relaxed);
        c.files_full.fetch_add(u64::from(files[0] != 0 && files[0] >= files[1]), Relaxed);
        c.counted.fetch_max(bytes[0], Relaxed);
        c.allowed.store(bytes[1], Relaxed);
    }

    pub(super) fn frame(&self) {
        let now = self.frame.fetch_add(1, Relaxed) + 1;
        // (Before the memory is anybody's again. Where something was built since, the entry is that one's.)
        {
            let taken = self.taken();
            self.fading().retain(|&(since, at, _)| {
                let stays = since + super::field::FRAMES > now;
                if !stays && taken.get(&at).is_none_or(|t| t.built.is_none()) {
                    self.places.put((at / ALIGN) as u32, NOWHERE);
                }
                stays
            });
        }
        self.settle(now);
        {
            let mut names = self.names();
            while let Some((_, name)) = next_if(&mut names.leaving, |n| n.0 + super::field::FRAMES <= now) {
                names.free.push(name);
            }
        }
        self.structures.frame(now);
        self.pool.frame(now);
        let old: Vec<_> = {
            let mut old = self.old.lock().unwrap_or_else(|e| e.into_inner());
            // (The frames count from when the last list that has it was sent.)
            old.iter_mut().filter(|(.., lists)| lists.iter().any(Handed::is_open)).for_each(|(since, ..)| *since = now);
            old.extract_if(.., |(since, ..)| *since + super::field::FRAMES <= now).collect()
        };
        super::away::goes(old.into_iter().map(|(_, buffer, _)| buffer));
    }

    /// The buffers programs look a hit's triangle up in, for files: what their names end in, and the bytes that are used.
    pub(super) fn all(&self) -> [(&'static str, &ID3D12Resource, u64); 2] {
        [("-corners.bin", self.pool.resource(), self.pool.end()), ("-places.bin", &self.places.resource, self.places.bytes)]
    }

    /// Every structure in a line: its address, how much memory it has, what it was built as, and what is kept beside it.
    pub(super) fn text(&self) -> String {
        let mut lines: Vec<(u64, Taken)> = self.taken().iter().map(|(&at, &t)| (at, t)).collect();
        lines.sort_unstable_by_key(|(at, _)| *at);
        let mut text = format!("from {:#x}\n", self.structures.va);
        for (at, t) in lines {
            let built = t.built.map_or("not built".into(), |b| format!("flags {:#x}{}", b.flags, if b.small { " made smaller" } else { "" }));
            let beside = t.beside.map_or("nothing beside".into(), |(place, bytes)| format!("beside {place:#x}+{bytes:#x}"));
            let (lies, bytes) = t.lies.map_or((at, t.len), |l| (l.at, l.bytes));
            text.push_str(&format!("{:#x} {bytes:#x} {built} {beside} at {:#x}\n", self.structures.va + at, self.structures.va + lies));
        }
        text
    }

    /// The counters in one line.
    pub(crate) fn line(&self) -> String {
        let c = &self.counts;
        let n = |v: &AtomicU64| v.load(Relaxed);
        let (mut alive, mut pieces, mut built) = (0u64, 0u64, 0u64);
        for t in self.taken().values() {
            alive += 1;
            pieces += if t.dealt { t.len } else { 0 };
            built += u64::from(t.built.is_some());
        }
        let stretch: u64 = self.dealt.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|s| s.1).sum();
        let ((taken, memory), (kept, pool)) = (self.structures.bytes(), self.pool.bytes());
        format!(
            "structures: {} built ({} of the game's files, {} in place of an update), {} brought up to date, {} of instances ({} instances), {} made smaller; {} buffers unpacked, \
             {} triangles kept; {alive} there ({built} built), {} MiB in pieces of the engine's {} MiB, {} MiB in all with {} MiB of memory, triangles beside them {} of {} MiB; \
             {} sizes asked, {} taken, {} given back, {} without memory; {} of files copied to where they stay, {} MiB less, {} times there was no room for that, at most {} MiB of old places waited and {} MiB more did not, {} of instances built again by us; {} times one was named before it was built; at most in a frame since the last line: \
             {} materials (16384 fit), {} new of files; {} frames with as many new ones as may be; {} of the engine's {} MiB counted; \
             the builds work in {} buffers of {} MiB",
            n(&c.built),
            n(&c.of_files),
            n(&c.anew),
            n(&c.updated),
            n(&c.of_instances),
            n(&c.instances),
            n(&c.made_small),
            n(&c.unpacked),
            n(&c.triangles),
            pieces >> 20,
            stretch >> 20,
            taken >> 20,
            memory >> 20,
            kept >> 20,
            pool >> 20,
            n(&c.asked),
            n(&c.taken),
            n(&c.given_back),
            n(&c.refused),
            n(&c.files_small),
            n(&c.files_less) >> 20,
            n(&c.no_room),
            n(&c.old_most) >> 20,
            n(&c.old_too_many).div_ceil(1 << 20),
            n(&c.of_ours),
            n(&c.early),
            c.materials.swap(0, Relaxed),
            c.files_new.swap(0, Relaxed),
            n(&c.files_full),
            c.counted.swap(0, Relaxed) >> 20,
            n(&c.allowed) >> 20,
            n(&c.benches),
            n(&c.bench_bytes) >> 20
        )
    }
}

/// The engine's memory never begins at or above this (`system/memory.rs`).
const ENGINES: u64 = 1 << 40;

/// A range of the processor's addresses with nothing behind it, which Windows gives to nobody else.
struct Numbers(usize);

impl Numbers {
    fn keep(at: u64, bytes: u64) -> Option<Numbers> {
        // SAFETY: a reservation at a place of our choice. It fails where anything lies already.
        let got = unsafe { VirtualAlloc(Some(at as *const _), bytes as usize, MEM_RESERVE, PAGE_NOACCESS) } as usize;
        (got != 0).then_some(Numbers(got))
    }
}

impl Drop for Numbers {
    fn drop(&mut self) {
        // SAFETY: our own reservation, with nothing committed in it.
        let _ = unsafe { VirtualFree(self.0 as *mut _, 0, MEM_RELEASE) };
    }
}

/// The structures' memory, at numbers the engine's own memory does not have.
///
/// The engine keeps both kinds of address in the same places: a structure of one of the game's files is named by where the file lies until there
/// is one of ours ([`Rays::holds`] tells them apart). The card counts its addresses by itself, from low numbers on like Windows does, so without
/// this a file can lie at the number of a structure. It then passes for one that is ours, gets no memory, and is never built.
fn apart(mut make: impl FnMut() -> Result<Field, String>) -> Result<(Field, Option<Numbers>), String> {
    // (Those that did not serve stay until there is one that does: the next would be made at the same place.)
    let mut others = Vec::new();
    loop {
        let field = make()?;
        let numbers = if field.va < ENGINES { Numbers::keep(field.va, SPAN) } else { None };
        let (alone, tries) = (numbers.is_some() || field.va >= ENGINES, others.len());
        if alone || tries == 7 {
            tracing::info!("PC renderer: structures for rays lie at {:#x}, {tries} places were taken{}", field.va, if alone { "" } else { ", and so is this one" });
            return Ok((field, numbers));
        }
        others.push(field);
    }
}

/// Whether the card is one of NVIDIA's. (Its driver may stop for good where a structure that can be made smaller is brought up to date as one.)
fn of_nvidia(device: &ID3D12Device) -> bool {
    // SAFETY: plain queries.
    unsafe {
        let of = |f: IDXGIFactory4| f.EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid())?.GetDesc1();
        CreateDXGIFactory1().and_then(of).is_ok_and(|d| d.VendorId == 0x10DE)
    }
}

/// What a structure takes on a card that builds none: the engine keeps memory for it, and nobody ever fills or reads it.
const NOBODY: u64 = 1024;

/// Builds a structure without instances, and waits for it: its address.
fn empty(device: &ID3D12Device, own: &ID3D12Device5, queue: &ID3D12CommandQueue, structures: &Field, mapper: &Mapper) -> Result<u64, String> {
    let of = inputs(TOP, FAST_TRACE, 0, 0, &[]);
    let [bytes, notes, _] = ask(own, &of);
    let at = structures.va + structures.take(bytes)?;
    let scratch = own_buffer(device, notes)?;
    // SAFETY: a list of our own with one build into memory of ours, run to its end before anything of it goes.
    unsafe {
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(err("an allocator"))?;
        let list: ID3D12GraphicsCommandList7 = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).map_err(err("a list"))?;
        let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
            DestAccelerationStructureData: at,
            Inputs: of,
            SourceAccelerationStructureData: 0,
            ScratchAccelerationStructureData: scratch.GetGPUVirtualAddress(),
        };
        list.BuildRaytracingAccelerationStructure(&desc, None);
        list.Close().map_err(err("the empty structure's list"))?;
        mapper.before(queue)?;
        queue.ExecuteCommandLists(&[Some(list.cast().map_err(err("a list"))?)]);
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err("a fence"))?;
        queue.Signal(&fence, 1).map_err(err("a signal"))?;
        fence.SetEventOnCompletion(1, Default::default()).map_err(err("a wait"))?;
        device.GetDeviceRemovedReason().map_err(err("the card, after an empty structure"))?;
    }
    Ok(at)
}

#[cfg(test)]
#[path = "rays_tests.rs"]
mod tests;
