//! AMD's frame generation, the second generator of [`super::super::generate`], through the library [`super`] loads: its part for this is
//! `amd_fidelityfx_framegeneration_dx12.dll` beside the loader (`ffx_framegeneration.h`). It makes one picture between two of the engine's.
//!
//! AMD's own swap chain is not used: every call is told so (`NO_SWAPCHAIN_CONTEXT_NOTIFY`), and the window shows the pictures as it shows DLSS's. A
//! frame is given to the library in three calls, all recorded in one list: what is wanted; the frame's depth, movements and camera; and its picture,
//! with the place for the one before it. The three bear one number, which has to be one more than the last frame's.
//!
//! The library changes the picture's and the place's states by barriers of the older kind. Between those and ours a texture has to be at home, or
//! Direct3D's debug layer complains: so all of them are given to it, and taken back, by the older kind here ([`old`]). From Darner's `fsrfg.rs`
//! (GPL-3.0-or-later).
use std::sync::LazyLock;

use super::super::dlssg::For;
use super::super::generate::{Inputs, Said, View};
use super::*;

/// How many it makes to a frame.
pub(super) const MOST: u32 = 1;
pub(super) const PART: &str = "amd_fidelityfx_framegeneration_dx12.dll";

pub(super) const CREATE: u64 = 0x2_0001;
const CONFIGURE: u64 = 0x2_0002;
const GENERATE: u64 = 0x2_0003;
const MEMORY: u64 = 0x2_0007;
const PREPARE: u64 = 0x2_000C;
const VERSION: u64 = 0x2_000E;
/// The headers these descriptions are from: 4.0.2.
const HEADERS: u32 = 4 << 22 | 2;

// What a context is made for.
const VECTORS_AT_OUTPUT: u32 = 1 << 1;
const VECTORS_JITTERED: u32 = 1 << 2;
const DEPTH_INVERTED: u32 = 1 << 3;
const HDR: u32 = 1 << 5;

const NO_SWAP_CHAIN: u32 = 1 << 3;

// How a picture's colours are kept.
const SRGB: u32 = 0;
const PQ: u32 = 1;
const SCRGB: u32 = 2;

#[repr(C)]
struct Create {
    header: Header,
    flags: u32,
    display: [u32; 2],
    render: [u32; 2],
    format: u32,
}

#[repr(C)]
struct Configure {
    header: Header,
    swap_chain: *mut c_void,
    /// Two functions of the caller's, each with what it is called with: none.
    calls: [*mut c_void; 4],
    enabled: bool,
    aside: bool,
    without_interface: Named,
    flags: u32,
    only_generated: bool,
    part: [i32; 4],
    frame: u64,
}

#[repr(C)]
struct Prepare {
    header: Header,
    frame: u64,
    flags: u32,
    list: *mut c_void,
    render: [u32; 2],
    jitter: [f32; 2],
    vectors_scale: [f32; 2],
    milliseconds: f32,
    reset: bool,
    planes: [f32; 2],
    fov: f32,
    meters: f32,
    depth: Named,
    vectors: Named,
    at: [f32; 3],
    up: [f32; 3],
    right: [f32; 3],
    forward: [f32; 3],
}

#[repr(C)]
struct Generate {
    header: Header,
    list: *mut c_void,
    picture: Named,
    into: [Named; 4],
    count: u32,
    reset: bool,
    colours: u32,
    nits: [f32; 2],
    part: [i32; 4],
    frame: u64,
}

#[repr(C)]
struct Memory {
    header: Header,
    /// All of it, and what of that could be shared.
    bytes: *mut [u64; 2],
}

const _: () = assert!(size_of::<Create>() == 40 && size_of::<Configure>() == 144 && size_of::<Prepare>() == 232 && size_of::<Generate>() == 312);

/// How the picture's colours are kept, and from how dark to how bright they go in nits. `bright`: it is made for a screen in HDR.
fn colours(format: DXGI_FORMAT, bright: bool) -> (u32, [f32; 2]) {
    match format {
        // (1.0 is 80 nits there: so the numbers stay as they are.)
        DXGI_FORMAT_R16G16B16A16_FLOAT => (SCRGB, [0.0, 80.0]),
        DXGI_FORMAT_R10G10B10A2_UNORM if bright => (PQ, [0.0, 10_000.0]),
        _ => (SRGB, [0.0; 2]),
    }
}

/// What a context has to be made for besides sizes and format.
pub(in super::super) fn marks(said: &Said, format: DXGI_FORMAT, bright: bool) -> u32 {
    [
        // (Movements as large as the output are never as large as what was drawn, unless that is the output's size too.)
        (said.vectors_size != said.render, VECTORS_AT_OUTPUT),
        (said.vectors_jittered, VECTORS_JITTERED),
        (said.inverted, DEPTH_INVERTED),
        (colours(format, bright).0 != SRGB, HDR),
    ]
    .iter()
    .map(|&(on, mark)| if on { mark } else { 0 })
    .sum()
}

/// Textures go from one state to another by the older kind of barriers.
///
/// # Safety
/// An open list; the textures are in `from`, and live until it has run.
pub(super) unsafe fn old(list: &ID3D12GraphicsCommandList7, textures: &[&ID3D12Resource], from: D3D12_RESOURCE_STATES, to: D3D12_RESOURCE_STATES) {
    let one = |texture: &&ID3D12Resource| D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer the barrier never releases.
                pResource: unsafe { std::mem::transmute_copy(*texture) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: from,
                StateAfter: to,
            }),
        },
    };
    let all: Vec<_> = textures.iter().map(one).collect();
    // SAFETY: the caller's.
    unsafe { list.ResourceBarrier(&all) };
}

/// Goes when the last list that used it has run: whoever records with it keeps it until then. Used by one thread at a time, whoever has the window.
pub(in super::super) struct Generation {
    library: &'static Library,
    context: usize,
    format: DXGI_FORMAT,
    size: [u32; 2],
    /// The next frame's number.
    next: AtomicU64,
}

impl Drop for Generation {
    fn drop(&mut self) {
        let mut context = self.context as *mut c_void;
        // SAFETY: made by the library, and no list uses it any more.
        let said = unsafe { (self.library.destroy)(&mut context, std::ptr::null()) };
        if said != 0 {
            tracing::warn!("frame generation: FSR's does not go ({said})");
        }
    }
}

/// Where on the picture new ones are made: left, top, width, height. All of it, or between the rows `DARNER_FG_RECT` names
/// (`<top>,<bottom>`, each in pixels or `%` of the height), for a picture with bars.
fn part(size: [u32; 2]) -> [i32; 4] {
    static BETWEEN: LazyLock<Option<[Edge; 2]>> = LazyLock::new(|| {
        let said = std::env::var("DARNER_FG_RECT").ok()?;
        between(&said).unwrap_or_else(|| {
            tracing::warn!("frame generation: DARNER_FG_RECT is not <top>,<bottom>: \"{said}\"; it takes the whole picture");
            None
        })
    });
    rows(*BETWEEN, size)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Edge {
    Row(u32),
    Percent(f32),
}

/// None: it says nothing that is known; `Some(None)`: the whole picture.
fn between(said: &str) -> Option<Option<[Edge; 2]>> {
    let edge = |text: &str| match text.trim().strip_suffix('%') {
        Some(n) => n.trim().parse().ok().filter(|n| (0.0..=100.0).contains(n)).map(Edge::Percent),
        None => text.trim().parse().ok().map(Edge::Row),
    };
    let said = said.trim();
    if said.is_empty() || said == "0" || said.eq_ignore_ascii_case("off") {
        return Some(None);
    }
    let (top, bottom) = said.split_once(',')?;
    Some(Some([edge(top)?, edge(bottom)?]))
}

fn rows(between: Option<[Edge; 2]>, [wide, high]: [u32; 2]) -> [i32; 4] {
    let row = |edge| match edge {
        Edge::Row(n) => high.min(n),
        Edge::Percent(n) => (n / 100.0 * high as f32).round() as u32,
    };
    let [top, bottom] = between.map(|edges| edges.map(row)).filter(|[top, bottom]| top < bottom).unwrap_or([0, high]);
    [0, top as i32, wide as i32, (bottom - top) as i32]
}

/// What one frame's picture is made of.
pub(in super::super) struct Work<'a> {
    pub(in super::super) swap_chain: *mut c_void,
    /// The engine's picture without the interface, and where the generated ones go.
    pub(in super::super) picture: &'a ID3D12Resource,
    pub(in super::super) into: &'a [ID3D12Resource],
    pub(in super::super) inputs: &'a Inputs,
    pub(in super::super) view: &'a View,
    /// Since the engine's last frame.
    pub(in super::super) milliseconds: f32,
    pub(in super::super) reset: bool,
    pub(in super::super) bright: bool,
}

impl Generation {
    pub(in super::super) fn new(device: &ID3D12Device, of: For, marks: u32) -> Result<Generation, String> {
        Generation::of(FSR.get().ok_or("AMD's library is not there")?, device, of, marks)
    }

    pub(super) fn of(library: &'static Library, device: &ID3D12Device, of: For, marks: u32) -> Result<Generation, String> {
        let mut backend = Backend { header: alone(BACKEND), device: device.as_raw() };
        let mut version = Version { header: Header { kind: VERSION, next: &mut backend.header }, version: HEADERS };
        let mut create =
            Create { header: Header { kind: CREATE, next: &mut version.header }, flags: marks, display: of.size, render: of.render, format: number(of.format) };
        let mut context = std::ptr::null_mut();
        // SAFETY: a chain of our descriptions, there for the call.
        let said = unsafe { (library.create)(&mut context, &mut create.header, std::ptr::null()) };
        if said != 0 || context.is_null() {
            return Err(format!("FSR refuses {of:?}, marks {marks:#x} ({said})"));
        }
        let made = Generation { library, context: context as usize, format: of.format, size: of.size, next: AtomicU64::new(0) };
        let (mut provider, mut bytes) = (Provider { header: alone(PROVIDER), id: 0, name: std::ptr::null() }, [0u64; 2]);
        let mut memory = Memory { header: alone(MEMORY), bytes: &mut bytes };
        // SAFETY: the context just made, and places for the answers.
        let named = unsafe {
            (library.query)(&mut context, &mut memory.header);
            (library.query)(&mut context, &mut provider.header) == 0
        };
        let name = text(if named { provider.name } else { std::ptr::null() });
        tracing::info!("frame generation: FSR's is made for {of:?}, marks {marks:#x}: {name}, {} MB of the card's memory", bytes[0] >> 20);
        Ok(made)
    }

    /// Records a frame.
    ///
    /// # Safety
    /// `list` is open; the textures are at home, where they are left, and live, as does this, until the list has run.
    pub(in super::super) unsafe fn record(&self, list: &ID3D12GraphicsCommandList7, work: &Work) -> Result<(), String> {
        let (home, read, written) = (D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        let reads = [work.picture, &work.inputs.copies.depth, &work.inputs.copies.vectors];
        let writes: Vec<_> = work.into.iter().collect();
        // SAFETY: the caller's.
        unsafe {
            old(list, &reads, home, read);
            old(list, &writes, home, written);
            let done = self.calls(list, work);
            old(list, &writes, written, home);
            old(list, &reads, read, home);
            done
        }
    }

    /// The three calls.
    ///
    /// # Safety
    /// As [`Self::record`], but what the library reads is there for compute programs to read, and what it writes for them to write.
    unsafe fn calls(&self, list: &ID3D12GraphicsCommandList7, work: &Work) -> Result<(), String> {
        let (said, copies) = (&work.inputs.said, &work.inputs.copies);
        let frame = self.next.fetch_add(1, Relaxed);
        let part = part(self.size);
        let mut context = self.context as *mut c_void;
        let well = |what: &str, said: u32| if said == 0 { Ok(()) } else { Err(format!("FSR refuses {what} ({said})")) };
        let configure = Configure {
            header: alone(CONFIGURE),
            swap_chain: work.swap_chain,
            calls: [std::ptr::null_mut(); 4],
            enabled: true,
            aside: false,
            // (The picture has no interface in it: that is laid over it afterwards.)
            without_interface: NONE,
            flags: NO_SWAP_CHAIN,
            only_generated: false,
            part,
            frame,
        };
        // SAFETY: a context of the library's, a description that is there for the call.
        well("what is wanted of a picture", unsafe { (self.library.configure)(&mut context, &configure.header) })?;
        let [right, up, forward, at] = work.view.axes();
        let prepare = Prepare {
            header: alone(PREPARE),
            frame,
            flags: NO_SWAP_CHAIN,
            list: list.as_raw(),
            render: said.render,
            jitter: said.jitter,
            vectors_scale: said.vectors_scale.map(|v| if v == 0.0 { 1.0 } else { v }),
            milliseconds: work.milliseconds,
            reset: work.reset,
            planes: said.planes,
            fov: said.fov,
            // (The library's own.)
            meters: 0.0,
            depth: describe(&copies.depth, READ),
            vectors: describe(&copies.vectors, READ),
            at,
            up,
            right,
            forward,
        };
        // SAFETY: as above; the list and the textures are the caller's.
        well("a frame's depth and movements", unsafe { (self.library.dispatch)(&mut context, &prepare.header) })?;
        let mut into = [NONE; 4];
        into.iter_mut().zip(work.into).for_each(|(named, texture)| *named = describe(texture, WRITTEN));
        let (colours, nits) = colours(self.format, work.bright);
        let generate = Generate {
            header: alone(GENERATE),
            list: list.as_raw(),
            picture: describe(work.picture, READ),
            into,
            count: work.into.len().min(4) as u32,
            reset: work.reset,
            colours,
            nits,
            part,
            frame,
        };
        // SAFETY: as above.
        well("a picture", unsafe { (self.library.dispatch)(&mut context, &generate.header) })
    }
}

#[cfg(test)]
#[path = "fsr_generated_tests.rs"]
mod tests;
