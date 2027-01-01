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
use std::sync::{LazyLock, Mutex};

use super::super::dlssg::For;
use super::super::generate::{self, Copies, Inputs, Said, View};
use super::super::passes::{self, Is, Pass};
use super::*;

/// How many it makes to a frame.
pub(super) const MOST: u32 = 1;
pub(super) const PART: &str = "amd_fidelityfx_framegeneration_dx12.dll";

pub(super) const CREATE: u64 = 0x2_0001;
const CONFIGURE: u64 = 0x2_0002;
const GENERATE: u64 = 0x2_0003;
const MEMORY: u64 = 0x2_0007;
const REGISTER_DISTORTION: u64 = 0x2_0008;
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
struct RegisterDistortion {
    header: Header,
    resource: Named,
}

#[repr(C)]
struct Memory {
    header: Header,
    /// All of it, and what of that could be shared.
    bytes: *mut [u64; 2],
}

const _: () = assert!(
    size_of::<Create>() == 40
        && size_of::<Configure>() == 144
        && size_of::<RegisterDistortion>() == 64
        && std::mem::offset_of!(RegisterDistortion, resource) == 16
        && size_of::<Prepare>() == 232
        && size_of::<Generate>() == 312
);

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
pub(in crate::render) unsafe fn old(list: &ID3D12GraphicsCommandList7, textures: &[&ID3D12Resource], from: D3D12_RESOURCE_STATES, to: D3D12_RESOURCE_STATES) {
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
    inverted: bool,
    /// Which AMD passes were swapped for patched builds (`fgcar::swap`).
    patched: super::super::fgcar::swap::Passes,
    /// The next frame's number.
    next: AtomicU64,
    distances: Mutex<Distances>,
    car_mask: Mutex<CarMask>,
    /// None: its pictures are given as they are (HDR).
    rim: Option<Mutex<Rim>>,
}

#[derive(Default)]
struct CarMask {
    mask: Option<super::super::fgcar::mask::Mask>,
    broken: bool,
}

/// Whether upstream's `earlier_depth.hlsl` pass should run (shadow-vector hack + previous-camera depth).
/// Defaults to on when `fgcar`'s car fix is inactive, and off when `fgcar` handles cars/shadows directly.
/// Set `DARNER_FSR_EARLIER=1` or `=0` to override.
fn earlier_enabled(fgcar_active: bool) -> bool {
    match std::env::var("DARNER_FSR_EARLIER").ok().as_deref().map(str::trim) {
        Some("1" | "on" | "true" | "yes") => true,
        Some("0" | "off" | "false" | "no") => false,
        _ => !fgcar_active,
    }
}

/// A frame's depth as the camera of the frame before saw it, which is what the library takes it for (`shaders/earlier_depth.hlsl`): with a frame's
/// own, the back of a car that drives on is drawn once more on the road that has just come out from under it.
#[derive(Default)]
struct Distances {
    pass: Option<Pass>,
    /// Depth and movements, one pair for each size there was: a list on its way may still use one of another.
    depths: Vec<([u32; 2], [ID3D12Resource; 2])>,
    /// The picture of the frame before, by size and format, and whether the last frame left one.
    pictures: Vec<([u32; 2], DXGI_FORMAT, ID3D12Resource)>,
    left: Option<usize>,
    /// None are to be had.
    broken: bool,
}

/// The darker rim the engine gives the picture, measured and kept out of what the library gets: what drives by leaves the picture at its sides, there
/// the library has the older of two pictures alone, in which it was nearer to the middle and lighter; so a frame of light stood around the picture.
#[derive(Default)]
struct Rim {
    passes: Option<[Pass; 4]>,
    /// What the places say, and the curve through that: now and before.
    told: Option<ID3D12Resource>,
    curves: Vec<ID3D12Resource>,
    now: usize,
    /// Nothing is known any more: after a cut.
    anew: bool,
    /// The picture without it and what the library makes of that, by size.
    plain: Vec<([u32; 2], [ID3D12Resource; 2])>,
}

/// In what the library gets its pictures without a rim: finer than the window's, as they are darker.
const FINER: DXGI_FORMAT = DXGI_FORMAT_R10G10B10A2_UNORM;

/// Whether the rim is kept out of pictures of a format. Not while passes of the library's are swapped for ours (`fgcar`): one of them sees to the
/// picture's sides itself, and with the other the pictures before, by which the rim is measured, are not kept.
fn without_rim(format: DXGI_FORMAT, bright: bool, swapped: super::super::fgcar::swap::Wanted) -> bool {
    !swapped.any() && colours(format, bright).0 == SRGB && matches!(format, DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_R10G10B10A2_UNORM)
}

impl Rim {
    fn made(&mut self, device: &ID3D12Device) -> Result<(), String> {
        if self.passes.is_none() {
            let lay = include_bytes!("../../shaders/rim_lay.dxil");
            self.passes = Some([
                Pass::new(device, include_bytes!("../../shaders/rim_measure.dxil"), EARLIER_DEPTH_WORDS as u32, 4, 1)?,
                Pass::new(device, include_bytes!("../../shaders/rim_solve.dxil"), 1, 2, 1)?,
                Pass::new(device, lay, 3, 2, 1)?,
                Pass::new(device, lay, 3, 2, 1)?,
            ]);
            self.told = Some(passes::texture(device, [64, 36], DXGI_FORMAT_R32G32B32A32_FLOAT)?);
            for _ in 0..2 {
                self.curves.push(passes::texture(device, [1, 1], DXGI_FORMAT_R32G32B32A32_FLOAT)?);
            }
        }
        Ok(())
    }

    /// Records a look at two pictures: what [`Distances::record`] has, in the state programs read it in.
    fn measure(&mut self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, words: &[u32], seen: &[Option<passes::Seen>]) -> Result<(), String> {
        self.made(device)?;
        let (Some([measure, solve, ..]), Some(told)) = (&mut self.passes, &self.told) else { return Err("no program for it".into()) };
        let four = DXGI_FORMAT_R32G32B32A32_FLOAT;
        let (last, next) = (&self.curves[self.now], &self.curves[1 - self.now]);
        passes::turn(list, told, Is::Home, Is::Written);
        measure.run(device, list, words, seen, &[(told, four)], [8, 5]);
        passes::turn(list, told, Is::Written, Is::Read);
        passes::turn(list, last, Is::Home, Is::Read);
        passes::turn(list, next, Is::Home, Is::Written);
        solve.run(device, list, &[u32::from(self.anew)], &[Some((told, four)), Some((last, four))], &[(next, four)], [1, 1]);
        passes::turn(list, next, Is::Written, Is::Home);
        passes::turn(list, last, Is::Read, Is::Home);
        passes::turn(list, told, Is::Read, Is::Home);
        self.now = 1 - self.now;
        self.anew = false;
        Ok(())
    }

    /// Records `from` without the rim into `to`, or with it (`back`). All at home, before it and behind it.
    fn lay(&mut self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, from: (&ID3D12Resource, DXGI_FORMAT), to: (&ID3D12Resource, DXGI_FORMAT), size: [u32; 2], back: bool) {
        let (Some(passes), curve) = (&mut self.passes, &self.curves[self.now]) else { return };
        let way = if self.anew { 0.0f32 } else if back { 1.0 } else { -1.0 };
        [from.0, curve].iter().for_each(|t| passes::turn(list, t, Is::Home, Is::Read));
        passes::turn(list, to.0, Is::Home, Is::Written);
        let words = [size[0], size[1], way.to_bits()];
        passes[2 + usize::from(back)].run(device, list, &words, &[Some(from), Some((curve, DXGI_FORMAT_R32G32B32A32_FLOAT))], &[to], size.map(|n| n.div_ceil(8)));
        passes::turn(list, to.0, Is::Written, Is::Home);
        [from.0, curve].iter().for_each(|t| passes::turn(list, t, Is::Read, Is::Home));
    }

    /// The two pictures of a size the library works with.
    fn plain(&mut self, device: &ID3D12Device, size: [u32; 2]) -> Result<[ID3D12Resource; 2], String> {
        self.made(device)?;
        if let Some((_, both)) = self.plain.iter().find(|(of, _)| *of == size) {
            return Ok(both.clone());
        }
        let both = [passes::texture(device, size, FINER)?, passes::texture(device, size, FINER)?];
        self.plain.push((size, both.clone()));
        Ok(both)
    }
}

const EARLIER_DEPTH: &[u8] = include_bytes!("../../shaders/earlier_depth.dxil");
const EARLIER_DEPTH_WORDS: usize = 24;

/// What the program is told of the way from `view` to the camera before it; none: that is nowhere to be reckoned with.
fn distance_words(said: &Said, view: &View, earlier: &View) -> Option<[u32; EARLIER_DEPTH_WORDS]> {
    let to_earlier = generate::single(&view.to(earlier));
    if !to_earlier.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    let mut words = [0; EARLIER_DEPTH_WORDS];
    words.iter_mut().zip(to_earlier.iter().flatten()).for_each(|(w, v)| *w = v.to_bits());
    words[16..18].copy_from_slice(&said.render);
    words[18..20].copy_from_slice(&said.vectors_size);
    words[20..22].copy_from_slice(&scale(said).map(f32::to_bits));
    Some(words)
}

/// What makes pixels of a movement.
fn scale(said: &Said) -> [f32; 2] {
    said.vectors_scale.map(|v| if v == 0.0 { 1.0 } else { v })
}

impl Distances {
    /// Records both. All is at home, before it and behind it.
    fn record(&mut self, list: &ID3D12GraphicsCommandList7, copies: &Copies, picture: &ID3D12Resource, words: &[u32], render: [u32; 2], rim: Option<&mut Rim>) -> Result<[ID3D12Resource; 2], String> {
        let reads = [&copies.depth, &copies.vectors];
        // SAFETY: plain questions.
        let descs = reads.map(|t| unsafe { t.GetDesc() });
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain question.
        unsafe { copies.depth.GetDevice(&mut device) }.map_err(crate::d3d::err("the card of a texture"))?;
        let device = device.ok_or("a texture without a card")?;
        let size = [descs[0].Width as u32, descs[0].Height];
        if self.pass.is_none() {
            self.pass = Some(Pass::new(&device, EARLIER_DEPTH, EARLIER_DEPTH_WORDS as u32, 4, 2)?);
        }
        if !self.depths.iter().any(|(of, _)| *of == size) {
            self.depths.push((size, [passes::texture(&device, size, DXGI_FORMAT_R32_FLOAT)?, passes::texture(&device, size, DXGI_FORMAT_R16G16_FLOAT)?]));
        }
        // SAFETY: a plain question.
        let shown = unsafe { picture.GetDesc() };
        let of = ([shown.Width as u32, shown.Height], shown.Format);
        let before = self.left.take().map(|i| &self.pictures[i]).filter(|p| (p.0, p.1) == of);
        let mut words = words.to_vec();
        if before.is_some() {
            words[22..].copy_from_slice(&of.0);
        }
        let pictures: Vec<_> = std::iter::once(picture).chain(before.map(|p| &p.2)).collect();
        let (Some(pass), Some((_, into))) = (&mut self.pass, self.depths.iter().find(|(of, _)| *of == size)) else { return Err("no texture for it".into()) };
        let [a, b] = [0, 1].map(|i| Some((reads[i], passes::plain(descs[i].Format))));
        let seen = [a, b, Some((picture, passes::plain(of.1))), before.map(|p| (&p.2, passes::plain(of.1)))];
        reads.iter().chain(&pictures).for_each(|t| passes::turn(list, t, Is::Home, Is::Read));
        into.iter().for_each(|t| passes::turn(list, t, Is::Home, Is::Written));
        pass.run(&device, list, &words, &seen, &[(&into[0], DXGI_FORMAT_R32_FLOAT), (&into[1], DXGI_FORMAT_R16G16_FLOAT)], render.map(|n| n.div_ceil(8)));
        let looked = rim.filter(|_| before.is_some()).map_or(Ok(()), |rim| rim.measure(&device, list, &words, &seen));
        into.iter().for_each(|t| passes::turn(list, t, Is::Written, Is::Home));
        reads.iter().chain(&pictures).for_each(|t| passes::turn(list, t, Is::Read, Is::Home));
        looked?;
        Ok(into.clone())
    }

    /// Keeps the picture for the next frame.
    fn keep(&mut self, list: &ID3D12GraphicsCommandList7, picture: &ID3D12Resource) -> Result<(), String> {
        // SAFETY: a plain question.
        let shown = unsafe { picture.GetDesc() };
        let of = ([shown.Width as u32, shown.Height], shown.Format);
        let there = self.pictures.iter().position(|p| (p.0, p.1) == of);
        let i = match there {
            Some(i) => i,
            None => {
                let mut device: Option<ID3D12Device> = None;
                // SAFETY: a plain question.
                unsafe { picture.GetDevice(&mut device) }.map_err(crate::d3d::err("the card of a texture"))?;
                let made = generate::texture(&device.ok_or("a texture without a card")?, &generate::plain(of.0, of.1, D3D12_RESOURCE_FLAG_NONE))?;
                self.pictures.push((of.0, of.1, made));
                self.pictures.len() - 1
            }
        };
        let kept = &self.pictures[i].2;
        // SAFETY: an open list; both are at home, where copies read, and live until the list has run.
        unsafe {
            // (The library's barriers for the picture are of the older kind: so is this one.)
            old(list, &[picture], D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE);
            generate::turn(list, &[kept], generate::Lie::Home, generate::Lie::CopiedInto);
            list.CopyResource(kept, picture);
            generate::turn(list, &[kept], generate::Lie::CopiedInto, generate::Lie::Home);
            old(list, &[picture], D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
        }
        self.left = Some(i);
        Ok(())
    }
}

impl Drop for Generation {
    fn drop(&mut self) {
        let mut context = self.context as *mut c_void;
        // SAFETY: made by the library, and no list uses it any more.
        let said = unsafe { (self.library.destroy)(&mut context, std::ptr::null()) };
        if said != 0 {
            tracing::warn!("frame generation: FSR's does not go ({said})");
        }
        VERSION_THERE.gone();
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

static VERSION_THERE: super::Runs = super::Runs::none();

/// The version that runs, as the library calls it; none while nothing is made.
pub(super) fn active_version() -> Option<String> {
    VERSION_THERE.now()
}

/// What one frame's picture is made of.
pub(in super::super) struct Work<'a> {
    pub(in super::super) swap_chain: *mut c_void,
    /// The engine's picture without the interface, and where the generated ones go.
    pub(in super::super) picture: &'a ID3D12Resource,
    pub(in super::super) into: &'a [ID3D12Resource],
    pub(in super::super) inputs: &'a Inputs,
    pub(in super::super) view: &'a View,
    /// The camera of the frame before; none: this one begins anew.
    pub(in super::super) earlier: Option<&'a View>,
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
        let inverted = marks & DEPTH_INVERTED != 0;
        let wanted = super::super::fgcar::wanted();
        // (Marks say HDR by the format and the screen alike.)
        let rimless = without_rim(of.format, marks & HDR != 0, wanted);
        let make = || {
            let mut backend = Backend { header: alone(BACKEND), device: device.as_raw() };
            let mut version = Version { header: Header { kind: VERSION, next: &mut backend.header }, version: HEADERS };
            let mut create =
                Create { header: Header { kind: CREATE, next: &mut version.header }, flags: marks, display: of.size, render: of.render, format: number(if rimless { FINER } else { of.format }) };
            let mut context = std::ptr::null_mut();
            // SAFETY: a chain of our descriptions, there for the call.
            let said = unsafe { (library.create)(&mut context, &mut create.header, std::ptr::null()) };
            (said, context)
        };
        let ((said, mut context), swapped) = if wanted.any() {
            super::super::fgcar::swap::creating(device, inverted, wanted, make)
        } else {
            (make(), Default::default())
        };
        if said != 0 || context.is_null() {
            return Err(format!("FSR refuses {of:?}, marks {marks:#x} ({said})"));
        }
        let made = Generation {
            library,
            context: context as usize,
            format: of.format,
            size: of.size,
            inverted,
            patched: swapped,
            next: AtomicU64::new(0),
            distances: Mutex::default(),
            car_mask: Mutex::default(),
            rim: rimless.then(Mutex::default),
        };
        let (mut provider, mut bytes) = (Provider { header: alone(PROVIDER), id: 0, name: std::ptr::null() }, [0u64; 2]);
        let mut memory = Memory { header: alone(MEMORY), bytes: &mut bytes };
        // SAFETY: the context just made, and places for the answers.
        let named = unsafe {
            (library.query)(&mut context, &mut memory.header);
            (library.query)(&mut context, &mut provider.header) == 0
        };
        let name = text(if named { provider.name } else { std::ptr::null() });
        VERSION_THERE.made((named && name != "?").then(|| name.clone()));
        if wanted.any() {
            use super::super::fgcar::swap::Outcome;
            match super::super::fgcar::swap::outcome(wanted, swapped) {
                Outcome::Active => {
                    tracing::info!(provider = %name, ?wanted, "FSR frame generation fixes: active, AMD's passes swapped for ours");
                }
                Outcome::CarOff { missing } => tracing::warn!(
                    provider = %name,
                    ?wanted,
                    ?swapped,
                    edge = wanted.edge && swapped.interpolation,
                    "FSR frame generation fixes: car fix off, AMD's {} pass was not swapped and the car mask needs both",
                    missing.name()
                ),
                Outcome::NotFound => {
                    tracing::warn!(provider = %name, ?wanted, ?swapped, "FSR frame generation fixes: AMD's passes not found; off");
                }
            }
        }
        tracing::info!("frame generation: FSR's is made for {of:?}, marks {marks:#x}: {name}, {} MB of the card's memory", bytes[0] >> 20);
        Ok(made)
    }

    /// Records a frame.
    ///
    /// # Safety
    /// `list` is open; the textures are at home, where they are left, and live, as does this, until the list has run.
    pub(in super::super) unsafe fn record(&self, list: &ID3D12GraphicsCommandList7, work: &Work) -> Result<(), String> {
        let earlier = if earlier_enabled(self.patched.car()) { self.distances(list, work) } else { None };
        let copies = &work.inputs.copies;
        let [depth, vectors] = earlier.as_ref().map_or([&copies.depth, &copies.vectors], |[depth, vectors]| [depth, vectors]);
        let (home, read, written) = (D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        let mut rim = self.rim.as_ref().map(|r| r.lock().unwrap_or_else(|e| e.into_inner()));
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain question.
        unsafe { work.picture.GetDevice(&mut device) }.map_err(crate::d3d::err("the card of a texture"))?;
        let device = device.ok_or("a texture without a card")?;
        let plain = rim.as_mut().map(|rim| rim.plain(&device, self.size)).transpose()?;
        if let (Some(rim), Some([without, _])) = (&mut rim, &plain) {
            rim.lay(&device, list, (work.picture, passes::plain(self.format)), (without, FINER), self.size, false);
        }
        let (picture, made) = plain.as_ref().map_or((work.picture, work.into), |[without, made]| (without, std::slice::from_ref(made)));
        let mut reads = vec![picture, depth, vectors];
        if earlier.is_some() && self.patched.car() {
            reads.push(&copies.depth);
            reads.push(&copies.vectors);
        }
        let writes: Vec<_> = made.iter().collect();
        // SAFETY: the caller's.
        unsafe {
            old(list, &reads, home, read);
            old(list, &writes, home, written);
            let distortion = self.car_distortion(list, work);
            let done = self.calls(list, work, picture, made, depth, vectors, distortion.as_ref());
            old(list, &writes, written, home);
            old(list, &reads, read, home);
            if let (Some(rim), Some([_, made]), Some(into)) = (&mut rim, &plain, work.into.first()) {
                rim.lay(&device, list, (made, FINER), (into, passes::plain(self.format)), self.size, true);
            }
            done
        }
    }

    /// Records the car/foot distortion field from `copies.depth` (with stencil) and `copies.vectors`,
    /// which must already be in `NON_PIXEL_SHADER_RESOURCE`.
    fn car_distortion(&self, list: &ID3D12GraphicsCommandList7, work: &Work) -> Option<ID3D12Resource> {
        if !self.patched.car() {
            return None;
        }
        let mut state = self.car_mask.lock().unwrap_or_else(|e| e.into_inner());
        if state.broken {
            return None;
        }
        let (said, copies) = (&work.inputs.said, &work.inputs.copies);
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain query about a live committed texture.
        if let Err(e) = unsafe { copies.depth.GetDevice(&mut device) } {
            state.broken = true;
            tracing::warn!("FSR frame generation car mask: disabled ({e})");
            return None;
        }
        let Some(device) = device else {
            state.broken = true;
            tracing::warn!("FSR frame generation car mask: disabled (depth has no device)");
            return None;
        };
        if state.mask.as_ref().is_none_or(|m| m.size() != said.render) {
            match super::super::fgcar::mask::Mask::new(&device, said.render) {
                Ok(mask) => state.mask = Some(mask),
                Err(why) => {
                    state.broken = true;
                    tracing::warn!("FSR frame generation car mask: disabled ({why})");
                    return None;
                }
            }
        }
        let inputs = super::super::fgcar::mask::Inputs {
            depth: &copies.depth,
            vectors: &copies.vectors,
            render: said.render,
            vectors_size: said.vectors_size,
            vectors_scale: scale(said),
            depth_inverted: self.inverted,
            reset: work.reset,
            fov: said.fov,
        };
        match state.mask.as_mut().unwrap().record(&device, list, &inputs) {
            Ok(field) => Some(field),
            Err(why) => {
                if let Some(m) = state.mask.as_mut() {
                    m.reset_history();
                }
                state.broken = true;
                tracing::warn!("FSR frame generation car mask: disabled ({why})");
                None
            }
        }
    }

    /// Records the frame's depth as it was for the camera before, and its movements with those of shadows, at home. None: there was no such camera, or
    /// they are not to be had.
    fn distances(&self, list: &ID3D12GraphicsCommandList7, work: &Work) -> Option<[ID3D12Resource; 2]> {
        let (said, copies) = (&work.inputs.said, &work.inputs.copies);
        let mut distances = self.distances.lock().unwrap_or_else(|e| e.into_inner());
        if distances.broken {
            return None;
        }
        let words = work.earlier.filter(|_| !work.reset).and_then(|earlier| distance_words(said, work.view, earlier));
        if words.is_none() {
            distances.left = None;
        }
        let mut rim = self.rim.as_ref().map(|r| r.lock().unwrap_or_else(|e| e.into_inner()));
        // (A cut, or no camera to compare with: what was known of the rim is of another picture.)
        if let Some(rim) = rim.as_mut().filter(|_| words.is_none()) {
            rim.anew = true;
        }
        let made = words.map(|words| distances.record(list, copies, work.picture, &words, said.render, rim.as_deref_mut())).transpose();
        let made = made.and_then(|made| distances.keep(list, work.picture).map(|()| made));
        distances.broken = made.is_err();
        made.inspect_err(|why| tracing::warn!("frame generation: FSR gets each frame's depth and movements as they are from now on: {why}")).ok().flatten()
    }

    /// The three calls.
    ///
    /// # Safety
    /// As [`Self::record`], but what the library reads is there for compute programs to read, and what it writes for them to write.
    unsafe fn calls(&self, list: &ID3D12GraphicsCommandList7, work: &Work, picture: &ID3D12Resource, made: &[ID3D12Resource], depth: &ID3D12Resource, vectors: &ID3D12Resource, distortion: Option<&ID3D12Resource>) -> Result<(), String> {
        let said = &work.inputs.said;
        let frame = self.next.fetch_add(1, Relaxed);
        let part = part(self.size);
        let mut context = self.context as *mut c_void;
        let well = |what: &str, said: u32| if said == 0 { Ok(()) } else { Err(format!("FSR refuses {what} ({said})")) };
        let mut register_distortion = distortion.map(|field| RegisterDistortion {
            header: alone(REGISTER_DISTORTION),
            resource: describe(field, READ),
        });
        let mut configure = Configure {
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
        if let Some(d) = &mut register_distortion {
            configure.header.next = &mut d.header;
        }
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
            vectors_scale: scale(said),
            milliseconds: work.milliseconds,
            reset: work.reset,
            planes: said.planes,
            fov: said.fov,
            // (The library's own.)
            meters: 0.0,
            depth: describe(depth, READ),
            vectors: describe(vectors, READ),
            at,
            up,
            right,
            forward,
        };
        // SAFETY: as above; the list and the textures are the caller's.
        well("a frame's depth and movements", unsafe { (self.library.dispatch)(&mut context, &prepare.header) })?;
        let mut into = [NONE; 4];
        into.iter_mut().zip(made).for_each(|(named, texture)| *named = describe(texture, WRITTEN));
        let (colours, nits) = colours(self.format, work.bright);
        let generate = Generate {
            header: alone(GENERATE),
            list: list.as_raw(),
            picture: describe(picture, READ),
            into,
            count: made.len().min(4) as u32,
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
