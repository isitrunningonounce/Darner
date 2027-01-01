//! NVIDIA's neural rendering (DLSS 5) on the finished picture, before the interface and the panels come over it.
//!
//! The model wants the picture as it is shown (display colours), and the depth and movements of the frame, which the engine names when it has its
//! picture made as large as the screen and may write again before that is shown: they are copied there ([`copied`]) and wait until the list they
//! belong to goes to the card ([`ran`]). At the present ([`over`]) the model's answer goes into a texture of ours, which is shown in the picture's
//! place; the engine's own stays as it is. Where the model works at a part of the size, or the picture is made for a screen in HDR, it sees a
//! smaller one of eight bits, and its change is laid on the picture (`shaders/neural.hlsl`). It can go over the picture several times, each on what
//! the one before gave: every pass has a model of its own, since a model goes by what it made of the frames before.
//!
//! It is called through the driver's part of NGX ([`super::dlss`]), which looks for `nvngx_dlssnr.dll` in the folders it was given at the start and
//! has the say whether file, card and driver will do. Nothing of it is in this program. From Darner's `dlss/neural.rs` (GPL-3.0-or-later). The file
//! of Darner's releases NGX refuses; [`super::neural_direct`] can call it past NGX, if asked to.
use std::any::Any;
use std::ffi::{CStr, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::decode::typeless;
use super::dlss::{GetParams, Map, Ngx, ONE, held, slot, well};
use super::generate::{self, Copies, Lie, Said, plain, texture, turn};
use super::neural_direct::{self, Direct};
use super::neural_time::Timer;
use super::nvidia_files::{NEURAL as LIBRARY, folders};
use super::textures::Tex;
use crate::d3d::err;

const FEATURE: i32 = 18;
const SHADER: &[u8] = include_bytes!("../../shaders/neural.dxil");
/// What the model reads and writes when it does not get the picture itself.
const PROXY: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
/// HDR10: the most a pixel's light is raised by the model's change.
const MOST: f32 = 2.0;
/// So long without a frame it can work on, and its memory on the card is let go.
const IDLE: Duration = Duration::from_secs(60);
/// After such a gap the model's own past is of no use.
const GAP: Duration = Duration::from_millis(250);
/// How long a state in which it only waits must last before the log hears of it.
const TOLD_AFTER: Duration = Duration::from_secs(2);

// ---- What is wanted -----------------------------------------------------------------------------------------------------------------------

static ASKED: AtomicBool = AtomicBool::new(false);
/// How much of the picture's width and height the model works at (bits of a float).
static PART: AtomicU32 = AtomicU32::new(1f32.to_bits());
/// Counts how often it was switched: what was refused before is tried again.
static EPOCH: AtomicU64 = AtomicU64::new(0);
/// It takes no frame as things are (refused, or no NGX): nothing is copied for it.
static NO_USE: AtomicBool = AtomicBool::new(false);

/// The player switches it on or off; it counts from the next frame on.
pub(crate) fn ask(on: bool) {
    if ASKED.swap(on, Relaxed) != on {
        EPOCH.fetch_add(1, Relaxed);
        WORKED.store(false, Relaxed);
        NO_USE.store(false, Relaxed);
    }
}

pub(crate) fn ask_part(part: f32) {
    PART.store(part.clamp(0.25, 1.0).to_bits(), Relaxed);
}

/// The model has worked since it was switched on.
static WORKED: AtomicBool = AtomicBool::new(false);

/// The card's device is gone. If the model had a part in this session, the next start is without it, unless the report names something else.
pub(super) fn lost() {
    if ASKED.load(Relaxed) && WORKED.load(Relaxed) && !super::crash::blamed() {
        crate::settings::off_after_loss(&["neural_rendering"], false);
    }
}

/// How the model works, as Darner's menu has it (`skin` below nought: as the model likes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Options {
    pub(crate) preset: u32,
    pub(crate) style: u32,
    pub(crate) intensity: f32,
    pub(crate) tone: f32,
    /// How much of its change in colour counts. (The library has no such say: our own pass does it.)
    pub(crate) color: f32,
    /// What is bright keeps its brightness. (Our own pass does it, too.)
    pub(crate) lights: bool,
    pub(crate) structure: f32,
    pub(crate) skin: f32,
    pub(crate) mask: bool,
    pub(crate) ui: bool,
    /// How often it goes over a picture, 1 to [`MOST_PASSES`].
    pub(crate) passes: u32,
}

pub(crate) const MOST_PASSES: u32 = 10;

pub(crate) const DEFAULTS: Options = Options { preset: 0, style: 1, intensity: 1.0, tone: 1.0, color: 1.0, lights: false, structure: 1.0, skin: -1.0, mask: false, ui: false, passes: 1 };
static OPTIONS: Mutex<Options> = Mutex::new(DEFAULTS);

/// They count from the next frame on. (With another preset or number of passes the model is made anew.)
pub(crate) fn configure(options: Options) {
    let before = std::mem::replace(&mut *held(&OPTIONS), options);
    if (before.preset, before.passes) != (options.preset, options.passes) {
        EPOCH.fetch_add(1, Relaxed);
        NO_USE.store(false, Relaxed);
    }
}

/// What it does now, for the menu.
pub(crate) fn status() -> String {
    if !ASKED.load(Relaxed) {
        return darner_core::i18n::text("look.basic.dlss5_off").into();
    }
    match held(&SESSION).told.last.as_str() {
        "" => darner_core::i18n::text("look.basic.dlss5_waits").into(),
        state => format!("DLSS 5: {state}"),
    }
}

/// The last model that was made is called past NGX ([`super::neural_direct`]).
static PAST_NGX: AtomicBool = AtomicBool::new(false);

/// Whether and how it works on the pictures, for the report of a lost card.
pub(super) fn on_now() -> Option<String> {
    let passes = held(&OPTIONS).passes;
    let way = if PAST_NGX.load(Relaxed) { "past NGX" } else { "by NGX" };
    (ASKED.load(Relaxed) && WORKED.load(Relaxed)).then(|| format!("on, {passes} passes, {way}"))
}

/// Whether it works on the pictures now, for the panel: on, seen to work since, and not refused.
pub(super) fn works() -> bool {
    ASKED.load(Relaxed) && WORKED.load(Relaxed) && !NO_USE.load(Relaxed)
}

/// The driver's part of NGX, whether or not that has an upscaler for this card, and its function that says what it can do.
static CORE: OnceLock<(Ngx, GetParams)> = OnceLock::new();

pub(super) fn core_is(ngx: &Ngx, able: GetParams) {
    let _ = CORE.set((*ngx, able));
}

// ---- What a frame gives --------------------------------------------------------------------------------------------------------------------

pub(super) struct Inputs {
    copies: Arc<Copies>,
    said: Said,
}

/// What was gathered, on its way to a present.
struct Way {
    /// By the number of the list it was recorded in.
    pending: Vec<(u64, Inputs)>,
    /// Its list went to the card, and no present took it yet.
    ran: Option<Inputs>,
}

static WAY: Mutex<Way> = Mutex::new(Way { pending: Vec::new(), ran: None });
/// Something is pending.
static ANY: AtomicBool = AtomicBool::new(false);

impl Way {
    fn recorded(&mut self, list: u64, inputs: Inputs) {
        // (Lists that never go to the card leave theirs here.)
        if self.pending.len() >= 8 {
            self.pending.remove(0);
        }
        self.pending.push((list, inputs));
    }

    fn ran(&mut self, list: u64) {
        let Some(i) = self.pending.iter().position(|&(of, _)| of == list) else { return };
        let mut inputs = self.pending.remove(i).1;
        // (Nobody showed the one before: that the picture has nothing before it still counts.)
        inputs.said.reset |= self.ran.as_ref().is_some_and(|before| before.said.reset);
        self.ran = Some(inputs);
    }

    /// Nobody wants them any more.
    fn let_go(&mut self) {
        self.pending.clear();
        self.ran = None;
        generate::copies_go();
    }
}

/// An upscaler's work is in `list`, which is open: the frame's depth and movements are copied behind it. Nothing, if nobody wants them.
/// `there`: the generator of pictures between the frames had them copied already. [`recorded`] has to follow. (Whoever makes the engine's picture as large as the screen calls both.)
pub(super) fn copied(list: &ID3D12GraphicsCommandList7, depth: &Tex, vectors: &Tex, said: Said, there: Option<&Arc<Copies>>) -> Option<Inputs> {
    if !ASKED.load(Relaxed) || NO_USE.load(Relaxed) {
        return None;
    }
    let copies = match there.map_or_else(|| generate::copy(list, depth, vectors), |there| Ok(there.clone())) {
        Ok(copies) => copies,
        Err(why) => {
            NO_USE.store(true, Relaxed);
            tracing::warn!("neural rendering: not until it is switched off and on: {why}");
            return None;
        }
    };
    Some(Inputs { copies, said })
}

/// They were recorded in the list of this number.
pub(super) fn recorded(list: u64, inputs: Inputs) {
    let mut way = held(&WAY);
    way.recorded(list, inputs);
    ANY.store(true, Release);
}

/// The list of this number goes to the card.
#[inline]
pub(super) fn ran(list: u64) {
    if ANY.load(Acquire) {
        let mut way = held(&WAY);
        way.ran(list);
        ANY.store(!way.pending.is_empty(), Release);
    }
}

fn written(device: &ID3D12Device, size: [u32; 2], format: DXGI_FORMAT) -> Result<ID3D12Resource, String> {
    texture(device, &plain(size, format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))
}

// ---- Our passes around the model -------------------------------------------------------------------------------------------------------------

/// The constants of `shaders/neural.hlsl`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Constants {
    resolve: u32,
    hdr: u32,
    first: u32,
    same_size: u32,
    size: [u32; 2],
    work: [u32; 2],
    white: f32,
    most: f32,
    colour: f32,
    lights: f32,
}
/// So much of a light's own brightness stays at least, where that is asked for.
const LIGHT_KEPT: f32 = 0.95;
const WORDS: u32 = (size_of::<Constants>() / 4) as u32;

/// Three views a pass reads through and one it writes through.
const VIEWS: u32 = 4;
/// Passes until a view is written again: two a present, and more presents than are ever on their way.
const PASSES: u32 = 64;

struct Bridge {
    device: ID3D12Device,
    signature: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    next: AtomicU32,
}

impl Bridge {
    fn new(device: &ID3D12Device) -> Result<Bridge, String> {
        let parameters = [D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER1_0 { Constants: D3D12_ROOT_CONSTANTS { Num32BitValues: WORDS, ..Default::default() } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        }];
        let stretch = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            MaxLOD: D3D12_FLOAT32_MAX,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
            Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
            Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                    NumParameters: 1,
                    pParameters: parameters.as_ptr(),
                    NumStaticSamplers: 1,
                    pStaticSamplers: &stretch,
                    Flags: D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED,
                },
            },
        };
        // SAFETY: descriptions that live for the calls, with a program of ours.
        unsafe {
            let mut blob = None;
            D3D12SerializeVersionedRootSignature(&desc, &mut blob, None).map_err(err("a root signature"))?;
            let blob: ID3DBlob = blob.ok_or("no root signature")?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let signature: ID3D12RootSignature = device.CreateRootSignature(0, bytes).map_err(err("a root signature"))?;
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                // (Borrowed for the call.)
                pRootSignature: std::mem::transmute_copy(&signature),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: SHADER.as_ptr().cast(), BytecodeLength: SHADER.len() },
                ..Default::default()
            };
            let heap = D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: VIEWS * PASSES,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                ..Default::default()
            };
            Ok(Bridge {
                device: device.clone(),
                pipeline: device.CreateComputePipelineState(&desc).map_err(err("a pipeline"))?,
                views: device.CreateDescriptorHeap(&heap).map_err(err("room for views"))?,
                signature,
                next: AtomicU32::new(0),
            })
        }
    }

    /// Records one pass over `over` texels of `into`.
    ///
    /// # Safety
    /// An open list; what is read is at home, `into` lies [`Lie::Written`], and all live until it has run.
    unsafe fn pass(&self, list: &ID3D12GraphicsCommandList7, read: &[(&ID3D12Resource, DXGI_FORMAT)], into: (&ID3D12Resource, DXGI_FORMAT), over: [u32; 2], constants: Constants) {
        let first = self.next.fetch_add(1, Relaxed) % PASSES * VIEWS;
        // SAFETY: the caller's; the views are this pass's alone until the ring comes round.
        unsafe {
            let start = self.views.GetCPUDescriptorHandleForHeapStart().ptr;
            let step = self.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let place = |i: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + step * (first + i) as usize };
            for (i, &(texture, format)) in read.iter().enumerate() {
                let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
                };
                self.device.CreateShaderResourceView(texture, Some(&desc), place(i as u32));
            }
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: into.1, ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D, ..Default::default() };
            self.device.CreateUnorderedAccessView(into.0, None, Some(&desc), place(VIEWS - 1));
            let constants = Constants { first, ..constants };
            list.SetDescriptorHeaps(&[Some(self.views.clone())]);
            list.SetComputeRootSignature(&self.signature);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRoot32BitConstants(0, WORDS, (&raw const constants).cast(), 0);
            list.Dispatch(over[0].div_ceil(8), over[1].div_ceil(8), 1);
        }
    }
}

// ---- The model -----------------------------------------------------------------------------------------------------------------------------

/// The library's names for a texture and the part of it that counts.
macro_rules! names {
    ($name:literal) => {
        names!(@ $name, "", "SubrectBaseX", "SubrectBaseY", "SubrectWidth", "SubrectHeight")
    };
    (@ $name:literal, $($tail:literal),*) => {
        [$(match CStr::from_bytes_with_nul(concat!("DLSSNR.", $name, $tail, "\0").as_bytes()) {
            Ok(name) => name,
            Err(_) => unreachable!(),
        }),*]
    };
}
/// Made by the library for one picture; let go of once no list that names it is on its way (each keeps a share).
struct Feature {
    ngx: Ngx,
    /// The library itself, where it is called past NGX.
    direct: Option<&'static Direct>,
    handle: usize,
    params: usize,
}

impl Drop for Feature {
    fn drop(&mut self) {
        let _one = held(&ONE);
        // SAFETY: made by the library for us; every list that used it has run.
        unsafe {
            match self.direct {
                Some(direct) => direct.release(self.handle as *mut c_void),
                None => _ = (self.ngx.release)(self.handle as *mut c_void),
            }
            (self.ngx.destroy)(self.params as *mut c_void);
        }
    }
}

impl Feature {
    fn new(ngx: Ngx, direct: Option<&'static Direct>, list: &ID3D12GraphicsCommandList7, [width, height]: [u32; 2]) -> Result<Feature, String> {
        PAST_NGX.store(direct.is_some(), Relaxed);
        let _one = held(&ONE);
        let mut params = std::ptr::null_mut();
        // SAFETY: a place for the answer.
        let said = unsafe { (ngx.allocate)(&mut params) };
        if !well(said) || params.is_null() {
            return Err(format!("no parameters ({said:#x})"));
        }
        let map = Map(params);
        let preset = held(&OPTIONS).preset;
        for name in [c"Width", c"OutWidth", c"DLSSNR.Width", c"DLSSNR.InputWidth", c"DLSSNR.OutputWidth", c"DLSSNR.Output.Width"] {
            map.u32(name, width);
        }
        for name in [c"Height", c"OutHeight", c"DLSSNR.Height", c"DLSSNR.InputHeight", c"DLSSNR.OutputHeight", c"DLSSNR.Output.Height"] {
            map.u32(name, height);
        }
        for (name, value) in [(c"CreationNodeMask", 1), (c"VisibilityNodeMask", 1), (c"DLSSNR.Upscaling", 0), (c"DLSSNR.Hint.Render.Preset", preset)] {
            map.u32(name, value);
        }
        map.f32(c"DLSSNR.Scale", 1.0);
        map.f32(c"DLSSNR.ScalingRatio", 1.0);
        let mut handle = std::ptr::null_mut();
        // SAFETY: an open list of ours, the parameters just filled, a place for the answer.
        let said = unsafe {
            match direct {
                Some(direct) => direct.create(list.as_raw(), FEATURE, params, &mut handle),
                None => (ngx.create)(list.as_raw(), FEATURE, params, &mut handle),
            }
        };
        if !well(said) || handle.is_null() {
            // SAFETY: made just now.
            unsafe { (ngx.destroy)(params) };
            return Err(format!("{said:#x}"));
        }
        Ok(Feature { ngx, direct, handle: handle as usize, params: params as usize })
    }

    /// The model works on `color`, of `size`, into `out`.
    ///
    /// # Safety
    /// An open list; `color` and the frame's copies are at home, `out` lies [`Lie::Written`], and all live until it has run, as does this.
    unsafe fn evaluate(&self, list: &ID3D12GraphicsCommandList7, color: &ID3D12Resource, out: &ID3D12Resource, size: [u32; 2], inputs: &Inputs, reset: bool) -> Result<(), String> {
        let _one = held(&ONE);
        let map = Map(self.params as *mut c_void);
        let said = &inputs.said;
        // (The library's names are those of frame generation: the picture as shown is its back buffer. As its colour it gets the same one.)
        let parts: [(&ID3D12Resource, [u32; 2], [&CStr; 5]); 5] = [
            (color, size, names!("Backbuffer")),
            (color, size, names!("Color")),
            (out, size, names!("Output")),
            (&inputs.copies.depth, said.render, names!("Depth")),
            (&inputs.copies.vectors, said.vectors_size, names!("MVec")),
        ];
        for (texture, [width, height], [name, x, y, w, h]) in parts {
            map.resource(name, texture.as_raw());
            for (name, value) in [(x, 0), (y, 0), (w, width), (h, height)] {
                map.u32(name, value);
            }
        }
        let how = *held(&OPTIONS);
        let or_one = |v: f32| if v == 0.0 { 1.0 } else { v };
        for (name, value) in [
            (c"DLSSNR.MVecScaleX", or_one(said.vectors_scale[0])),
            (c"DLSSNR.MVecScaleY", or_one(said.vectors_scale[1])),
            (c"DLSSNR.ScalingRatio", size[0] as f32 / said.render[0].max(1) as f32),
            (c"DLSSNR.Intensity", how.intensity),
            (c"DLSSNR.LocalToneStrength", how.tone),
            (c"DLSSNR.LocalStructureStrength", how.structure),
            (c"DLSSNR.SkinStructureStrength", how.skin),
        ] {
            map.f32(name, value);
        }
        for (name, value) in [
            (c"DLSSNR.Enabled", 1),
            (c"DLSSNR.Reset", reset.into()),
            (c"DLSSNR.DepthInverted", said.inverted.into()),
            (c"DLSSNR.Style", how.style),
            (c"DLSSNR.UseAutoMask", how.mask.into()),
            (c"DLSSNR.UICorrection", how.ui.into()),
        ] {
            map.u32(name, value);
        }
        // SAFETY: the caller's.
        let said = unsafe {
            match self.direct {
                Some(direct) => direct.evaluate(list.as_raw(), self.handle as *const c_void, map.0),
                None => (self.ngx.evaluate)(list.as_raw(), self.handle as *const c_void, map.0, std::ptr::null()),
            }
        };
        if well(said) { Ok(()) } else { Err(format!("the library refuses a picture ({said:#x})")) }
    }
}

/// The file Darner's releases come with, where Darner looks for it. It has the library's name but another size than NVIDIA's own, and Darner calls
/// it past NGX.
fn beside(program: &Path) -> Option<PathBuf> {
    [program.join(LIBRARY), program.join("dlss5-compat").join(LIBRARY)].into_iter().find(|p| darner_s(p))
}

fn darner_s(file: &Path) -> bool {
    std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.len() == neural_direct::SIZE)
}

/// Where players put it: beside `darner.exe`, which lies in the game's folder, or this program, which has one of its own there.
fn homes() -> impl Iterator<Item = PathBuf> {
    let program = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from));
    [std::env::var_os("DARNER_GAME_DIR").map(PathBuf::from), program].into_iter().flatten()
}

/// It, wherever it is found.
fn darners() -> Option<PathBuf> {
    folders().into_iter().map(|folder| folder.join(LIBRARY)).find(|f| darner_s(f)).or_else(|| homes().find_map(|at| beside(&at)))
}

/// What a player has to do who has no file of Darner's: `there` are those with its name where it would be, and their sizes. (A download that broke off
/// leaves one of nothing.)
fn missing(there: &[(PathBuf, u64)]) -> String {
    let size = neural_direct::SIZE;
    match there.first() {
        Some((file, has)) => format!("{} has {has} bytes, Darner's DLSS 5 file has {size}: get it again and put it there", file.display()),
        None => format!("Darner's DLSS 5 file is missing: {LIBRARY} of {size} bytes belongs beside darner.exe"),
    }
}

/// Files that have its name and lie where it would, but are not it.
fn others() -> Vec<(PathBuf, u64)> {
    let named = homes().flat_map(|at| [at.join(LIBRARY), at.join("dlss5-compat").join(LIBRARY)]);
    named.filter_map(|f| std::fs::metadata(&f).ok().filter(|m| m.is_file()).map(|m| (f, m.len()))).collect()
}

/// Why the library made nothing, as NGX and the folders have it; `said`: its answer.
fn why_not(able: GetParams, ngx: Ngx, said: &str) -> String {
    let (mut old, mut there) = (None, None);
    {
        let _one = held(&ONE);
        let mut can = std::ptr::null_mut();
        // SAFETY: a place for the answer, and what it made for us is given back.
        unsafe {
            if well(able(&mut can)) && !can.is_null() {
                let map = Map(can);
                if map.get(slot::GET_I32, c"DLSSNR.NeedsUpdatedDriver").is_some_and(|v| v != 0) {
                    old = Some([c"DLSSNR.MinDriverVersionMajor", c"DLSSNR.MinDriverVersionMinor"].map(|name| map.get(slot::GET_U32, name).unwrap_or(0)));
                }
                there = map.get(slot::GET_I32, c"DLSSNR.Available");
                (ngx.destroy)(can);
            }
        }
    }
    let file = folders().into_iter().map(|folder| folder.join(LIBRARY)).any(|f| f.is_file() && !darner_s(&f));
    reason(said, file, darners(), old, there == Some(0))
}

fn reason(said: &str, file: bool, other: Option<PathBuf>, old: Option<[u32; 2]>, none: bool) -> String {
    match (old, file, other) {
        (Some([major, minor]), ..) if major != 0 => format!("it needs NVIDIA's driver {major}.{minor:02} or a newer one ({said})"),
        (Some(_), ..) => format!("it needs a newer driver of NVIDIA's ({said})"),
        (None, false, Some(other)) => {
            format!("NVIDIA's own {LIBRARY} is not in the dlss folder or beside the program; {} is Darner's, which NGX refuses ({said})", other.display())
        }
        (None, false, None) => format!("{LIBRARY} is not in the dlss folder or beside the program ({said})"),
        (None, true, _) if none => format!("this card or driver does not take it, or not this {LIBRARY} ({said})"),
        (None, true, _) => format!("NGX refuses it ({said})"),
    }
}

// ---- At the present ------------------------------------------------------------------------------------------------------------------------

/// A picture it can work on: the format it is seen in and the answer's. (What lies in the texture is what the screen is given, `screen.rs`.)
fn seen_as(format: u32, hdr: bool) -> Option<DXGI_FORMAT> {
    let plain = match format {
        27..=29 => DXGI_FORMAT_R8G8B8A8_UNORM,
        87 | 90 | 91 => DXGI_FORMAT_B8G8R8A8_UNORM,
        23 | 24 => DXGI_FORMAT_R10G10B10A2_UNORM,
        _ => return None,
    };
    (!hdr || plain == DXGI_FORMAT_R10G10B10A2_UNORM).then_some(plain)
}

/// The size the model works at: even numbers.
fn worked_at(size: [u32; 2], part: f32) -> [u32; 2] {
    if part >= 1.0 { size } else { size.map(|n| ((n as f32 * part / 2.0).round() as u32 * 2).clamp(2, n.max(2))) }
}

/// What it is made for. Anything else, and it is made anew.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Key {
    epoch: u64,
    size: [u32; 2],
    work: [u32; 2],
    format: u32,
    hdr: bool,
    passes: u32,
    /// Our own pass lays its answer on the picture, for the sake of the colours or the lights.
    laid: bool,
}

impl Key {
    /// Why it is made anew, after it was made for `before`. (Each time costs a frame of about a tenth of a second, and the log did not say whose doing
    /// it was: with somebody at its rows it came forty times in a minute.)
    fn why_anew(&self, before: Option<Key>) -> String {
        let Some(before) = before else { return "for the first time, or after a pause".into() };
        let changed = [
            (self.size != before.size, "the picture's size"),
            (self.format != before.format || self.hdr != before.hdr, "the picture's format"),
            (self.work != before.work, "the size it works at"),
            (self.passes != before.passes, "its passes"),
            (self.laid != before.laid, "its colours or lights"),
            // (Passes count there as well.)
            (self.epoch != before.epoch && self.passes == before.passes, "its preset"),
        ];
        let names: Vec<&str> = changed.iter().filter(|c| c.0).map(|c| c.1).collect();
        if names.is_empty() { "for the same as before".into() } else { format!("{} changed", names.join(", ")) }
    }
}

struct Made {
    key: Key,
    /// One a pass, in their order.
    features: Vec<Feature>,
    /// Where there are several: what every other pass gives, for the next.
    aside: Option<ID3D12Resource>,
    /// What the model is shown and what it gives, where that is not the picture itself.
    between: Option<[ID3D12Resource; 2]>,
    out: ID3D12Resource,
    /// How long the card is at it, for the log.
    timer: Option<Timer>,
}

enum Frame {
    Worked { reset: bool },
    NoInputs,
    Failed,
}

#[derive(Default)]
struct Counts {
    processed: u32,
    missing: u32,
    failed: u32,
    resets: u32,
    transitions: u32,
    short: u32,
}

struct Summary {
    since: Instant,
    skipping: Option<Instant>,
    counts: Counts,
}

/// What to write down every few seconds: only when it stopped, began again or lost its history meanwhile, as a state that lasts is told once
/// ([`Told`]). A skip spanning two intervals is kept until the frame that ends it.
fn summarize(
    summary: &mut Option<Summary>,
    now: Instant,
    frame: Frame,
    hdr: bool,
    color: f32,
) -> Option<String> {
    let skipped = !matches!(frame, Frame::Worked { .. });
    let s = summary.get_or_insert_with(|| Summary {
        since: now,
        skipping: skipped.then_some(now),
        counts: Counts::default(),
    });
    let c = &mut s.counts;
    if skipped != s.skipping.is_some() {
        c.transitions += 1;
        if let Some(start) = s.skipping {
            c.short += u32::from(now.duration_since(start) < TOLD_AFTER);
        }
        s.skipping = skipped.then_some(now);
    }
    match frame {
        Frame::Worked { reset } => {
            c.processed += 1;
            c.resets += u32::from(reset);
        }
        Frame::NoInputs => c.missing += 1,
        Frame::Failed => c.failed += 1,
    }
    if now.duration_since(s.since) < Duration::from_secs(5) {
        return None;
    }
    s.since = now;
    let Counts {
        processed,
        missing,
        failed,
        resets,
        transitions,
        short,
    } = std::mem::take(c);
    if transitions == 0 && resets == 0 {
        return None;
    }
    let mode = if hdr { "HDR10" } else { "SDR" };
    let skipped = missing + failed;
    Some(format!(
        "{mode} color_tone={color} processed={processed} skipped={skipped} \
         no_depth_motion={missing} failed_or_refused={failed} resets={resets} \
         transitions={transitions} short_pauses={short}"
    ))
}

struct Session {
    made: Option<Arc<Made>>,
    refused: Option<Key>,
    /// When the model last worked.
    last: Option<Instant>,
    told: Told,
    summary: Option<Summary>,
    #[cfg(test)]
    worked: u32,
}

static SESSION: Mutex<Session> = Mutex::new(Session {
    made: None,
    refused: None,
    last: None,
    summary: None,
    told: Told {
        last: String::new(),
        waits: None,
    },
    #[cfg(test)]
    worked: 0,
});

/// What the log has heard: each state once, when it begins.
struct Told {
    last: String,
    waits: Option<(String, Instant)>,
}

impl Told {
    /// Whether to say `state` now. `sure`: it is not one that a single frame without anything makes.
    fn says(&mut self, state: &str, sure: bool, now: Instant) -> bool {
        if self.last == state {
            self.waits = None;
            return false;
        }
        if !sure {
            match &self.waits {
                Some((was, since)) if was == state => {
                    if now.saturating_duration_since(*since) < TOLD_AFTER {
                        return false;
                    }
                }
                _ => {
                    self.waits = Some((state.to_owned(), now));
                    return false;
                }
            }
        }
        self.waits = None;
        state.clone_into(&mut self.last);
        true
    }
}

impl Session {
    fn count(&mut self, frame: Frame, hdr: bool, color: f32) {
        if let Some(line) = summarize(&mut self.summary, Instant::now(), frame, hdr, color) {
            tracing::info!("neural rendering: {line}");
        }
    }

    fn say(&mut self, state: &str, sure: bool) {
        if self.told.says(state, sure, Instant::now()) {
            tracing::info!("neural rendering: {state}");
        }
    }

    fn refuse(&mut self, key: Key, why: &str) {
        (self.made, self.refused, self.last) = (None, Some(key), None);
        NO_USE.store(true, Relaxed);
        self.say(&format!("not used, the picture stays as it is: {why}"), true);
    }

    fn make(&mut self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, key: Key, seen: DXGI_FORMAT) -> Result<Arc<Made>, String> {
        let &(ngx, able) = CORE.get().ok_or("there is no NGX")?;
        // (NGX has no views in a typeless texture's own format.)
        let between = if key.hdr || key.laid || key.work != key.size || typeless(key.format) {
            Some([written(device, key.work, PROXY)?, written(device, key.work, PROXY)?])
        } else {
            None
        };
        let out = written(device, key.size, seen)?;
        let mut features = Vec::with_capacity(key.passes as usize);
        features.push(Feature::new(ngx, None, list, key.work).or_else(|said| {
            if !neural_direct::wanted() {
                return Err(why_not(able, ngx, &said));
            }
            let Some(ours) = darners() else { return Err(format!("{} (NVIDIA's way: {})", missing(&others()), why_not(able, ngx, &said))) };
            let direct = neural_direct::get(device, &ours).and_then(|direct| Feature::new(ngx, Some(direct), list, key.work));
            direct.map_err(|why| format!("{}; past NGX: {why}", why_not(able, ngx, &said)))
        })?);
        let direct = features[0].direct;
        let mut aside = None;
        if key.passes > 1 {
            // (What the card has no more room for is left out: those before it work.)
            let more = written(device, if between.is_some() { key.work } else { key.size }, if between.is_some() { PROXY } else { seen }).and_then(|made| {
                aside = Some(made);
                (1..key.passes).try_for_each(|_| Feature::new(ngx, direct, list, key.work).map(|feature| features.push(feature)))
            });
            if let Err(why) = more {
                tracing::warn!("neural rendering: {} of {} passes, no more could be made: {why}", features.len(), key.passes);
            }
        }
        WORKED.store(true, Relaxed);
        let timer = Timer::new(device).inspect_err(|why| tracing::warn!("neural rendering: its time is not measured: {why}")).ok();
        let made = Arc::new(Made { key, features, aside, between, out, timer });
        self.made = Some(made.clone());
        (self.refused, self.last) = (None, None);
        let passes = made.features.len();
        tracing::info!("neural rendering: made for a picture of {:?} (format {}{}), the model works at {:?}, {passes} pass(es)", key.size, key.format, if key.hdr { ", HDR10" } else { "" }, key.work);
        Ok(made)
    }
}

fn bridge(device: &ID3D12Device) -> Result<&'static Bridge, String> {
    static BRIDGE: OnceLock<Result<Bridge, String>> = OnceLock::new();
    BRIDGE.get_or_init(|| Bridge::new(device)).as_ref().map_err(Clone::clone)
}

/// Whether [`over`] may do something with a picture.
pub(super) fn asked() -> bool {
    ASKED.load(Relaxed)
}

/// The list [`over`] recorded into does not go to the card: what was made in it never was.
pub(super) fn not_run() {
    held(&SESSION).made = None;
}

/// A frame is shown, by `list`, which is open: the model works on `picture`. `white`: the picture is HDR10, and white is so many nits. What to show in
/// its place, at home when the list has run, and the format to see it in; none: the picture itself. `keeps`: what has to live until then.
///
/// # Safety
/// `picture` is in `COMMON` ([`super::layouts::lay_open`]) and lives until the list has run.
pub(super) unsafe fn over(
    device: &ID3D12Device,
    list: &ID3D12GraphicsCommandList7,
    picture: &ID3D12Resource,
    white: Option<f32>,
    keeps: &mut Vec<Box<dyn Any + Send>>,
) -> Option<(ID3D12Resource, DXGI_FORMAT)> {
    let mut s = held(&SESSION);
    if !ASKED.load(Relaxed) {
        s.summary = None;
        if s.made.take().is_some() || !s.told.last.is_empty() {
            held(&WAY).let_go();
            (s.refused, s.last) = (None, None);
            s.told = Told { last: String::new(), waits: None };
            tracing::info!("neural rendering: switched off");
        }
        return None;
    }
    let inputs = held(&WAY).ran.take();
    if CORE.get().is_none() {
        NO_USE.store(true, Relaxed);
        let color = held(&OPTIONS).color;
        s.count(Frame::Failed, white.is_some(), color);
        s.say("not used, the picture stays as it is: the driver's part of DLSS is not there or was not asked for", true);
        return None;
    }
    // SAFETY: a plain question about a live texture.
    let desc = unsafe { picture.GetDesc() };
    let size = [desc.Width as u32, desc.Height];
    let Options { passes, color, lights, .. } = *held(&OPTIONS);
    let key = Key {
        epoch: EPOCH.load(Relaxed),
        size,
        work: worked_at(size, f32::from_bits(PART.load(Relaxed))),
        format: desc.Format.0 as u32,
        hdr: white.is_some(),
        passes: passes.clamp(1, MOST_PASSES),
        laid: color < 1.0 || lights,
    };
    if s.refused == Some(key) {
        s.count(Frame::Failed, key.hdr, color);
        return None;
    }
    NO_USE.store(false, Relaxed);
    let Some(seen) = seen_as(key.format, key.hdr).filter(|_| desc.SampleDesc.Count == 1) else {
        s.count(Frame::Failed, key.hdr, color);
        s.refuse(key, &format!("it does not take a picture of format {}", key.format));
        return None;
    };
    let Some(inputs) = inputs else {
        // (A menu, a film, a load; or the engine's own upscaler, which names neither.)
        if s.last.is_some_and(|last| last.elapsed() > IDLE) {
            (s.made, s.last) = (None, None);
        }
        s.count(Frame::NoInputs, key.hdr, color);
        s.say("waits for a frame with depth and movements (they come with DLSS or FSR as the upscaler)", false);
        return None;
    };
    let made = match s.made.clone().filter(|made| made.key == key) {
        Some(made) => Ok(made),
        None => {
            // (Lists on their way keep the old one.)
            let why = key.why_anew(s.made.take().map(|made| made.key));
            let made = s.make(device, list, key, seen);
            if made.is_ok() {
                tracing::info!("neural rendering: made anew: {why}");
            }
            made
        }
    };
    let done = made.and_then(|made| {
        keeps.push(Box::new(made.clone()));
        keeps.push(Box::new(inputs.copies.clone()));
        let reset = inputs.said.reset || s.last.is_none_or(|last| last.elapsed() > GAP);
        // SAFETY: the caller's; what is ours is kept with the list, and lies at home between presents.
        let work = || unsafe { made.work(device, list, picture, seen, white, &inputs, reset) };
        match &made.timer {
            // SAFETY: the caller's list; the timer is kept with the model.
            Some(timer) => {
                let done = unsafe { timer.around(list, work) };
                if let Some(line) = timer.says() {
                    tracing::info!("{line}");
                }
                done?;
            }
            None => work()?,
        }
        Ok((made.out.clone(), made.features.len(), reset))
    });
    match done {
        Ok((out, passes, reset)) => {
            s.last = Some(Instant::now());
            s.count(Frame::Worked { reset }, key.hdr, color);
            #[cfg(test)]
            {
                s.worked += 1;
            }
            match passes {
                1 => s.say("it works on the picture as shown", true),
                n if n < key.passes as usize => s.say(&format!("it works on the picture as shown, {n} passes of the {} asked for (no more could be made)", key.passes), true),
                n => s.say(&format!("it works on the picture as shown, {n} passes"), true),
            }
            Some((out, seen))
        }
        Err(why) => {
            s.count(Frame::Failed, key.hdr, color);
            s.refuse(key, &why);
            None
        }
    }
}

impl Made {
    /// # Safety
    /// As for [`over`]; this and the frame's copies live until the list has run.
    #[allow(clippy::too_many_arguments)]
    unsafe fn work(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList7,
        picture: &ID3D12Resource,
        seen: DXGI_FORMAT,
        white: Option<f32>,
        inputs: &Inputs,
        reset: bool,
    ) -> Result<(), String> {
        let Key { size, work, .. } = self.key;
        let Some([shown, given]) = &self.between else {
            // SAFETY: the caller's.
            return unsafe { passes(&self.features, list, picture, [&self.out, self.aside.as_ref().unwrap_or(&self.out)], size, inputs, reset) };
        };
        let bridge = bridge(device)?;
        // SAFETY: the caller's; each is turned before it is written and back before it is read.
        unsafe {
            encode(bridge, list, (picture, seen), shown, self.key, white);
            passes(&self.features, list, shown, [given, self.aside.as_ref().unwrap_or(given)], work, inputs, reset)?;
            let Options { color, lights, .. } = *held(&OPTIONS);
            resolve(bridge, list, (picture, seen), [shown, given], &self.out, self.key, white, color, if lights { LIGHT_KEPT } else { 0.0 });
        }
        Ok(())
    }
}

/// What the marks of a lost card call them ([`super::trail`]).
const PASS_NAMES: [&str; 4] = ["neural rendering, pass 1", "neural rendering, pass 2", "neural rendering, pass 3", "neural rendering, a pass after the third"];

/// Whether pass `n` of `of` gives its answer to the last texture, not to the one aside: by turns, and the last one always.
fn gives_last(n: usize, of: usize) -> bool {
    (of - 1 - n) % 2 == 0
}

/// The models one after the other: the first on `picture`, each other on what the one before gave. The last one's answer is in `last`; `aside` is
/// another texture where there are several.
///
/// # Safety
/// As for [`Feature::evaluate`]; `last` and `aside` are at home, and are again behind this.
unsafe fn passes(features: &[Feature], list: &ID3D12GraphicsCommandList7, picture: &ID3D12Resource, [last, aside]: [&ID3D12Resource; 2], size: [u32; 2], inputs: &Inputs, reset: bool) -> Result<(), String> {
    let mut from = picture;
    for (n, feature) in features.iter().enumerate() {
        let into = if gives_last(n, features.len()) { last } else { aside };
        // SAFETY: the caller's; each is turned before it is written and back before it is read.
        unsafe {
            super::crash::step(list);
            let step = super::trail::begins(list, PASS_NAMES[n.min(PASS_NAMES.len() - 1)]);
            turn(list, &[into], Lie::Home, Lie::Written);
            let done = feature.evaluate(list, from, into, size, inputs, reset);
            turn(list, &[into], Lie::Written, Lie::Home);
            super::trail::ends(list, step);
            done?;
        }
        from = into;
    }
    super::crash::step(list);
    Ok(())
}

fn constants(key: Key, white: Option<f32>, resolve: bool, colour: f32, lights: f32) -> Constants {
    Constants {
        resolve: resolve.into(),
        hdr: key.hdr.into(),
        first: 0,
        same_size: (key.size == key.work).into(),
        size: key.size,
        work: key.work,
        white: white.unwrap_or(1.0).max(80.0),
        most: MOST,
        colour: colour.clamp(0.0, 1.0),
        lights,
    }
}

/// What the model is shown, made of the picture.
///
/// # Safety
/// An open list; both are at home and live until it has run.
unsafe fn encode(bridge: &Bridge, list: &ID3D12GraphicsCommandList7, picture: (&ID3D12Resource, DXGI_FORMAT), shown: &ID3D12Resource, key: Key, white: Option<f32>) {
    // SAFETY: the caller's.
    unsafe {
        turn(list, &[shown], Lie::Home, Lie::Written);
        bridge.pass(list, &[picture], (shown, PROXY), key.work, constants(key, white, false, 1.0, 0.0));
        turn(list, &[shown], Lie::Written, Lie::Home);
    }
}

/// The model's change, laid on the picture; `colour`: how much of what it does to the colours counts; `lights`: the least of a light's own brightness
/// that stays.
///
/// # Safety
/// As for [`encode`].
#[allow(clippy::too_many_arguments)]
unsafe fn resolve(bridge: &Bridge, list: &ID3D12GraphicsCommandList7, picture: (&ID3D12Resource, DXGI_FORMAT), [shown, given]: [&ID3D12Resource; 2], out: &ID3D12Resource, key: Key, white: Option<f32>, colour: f32, lights: f32) {
    // SAFETY: the caller's.
    unsafe {
        turn(list, &[out], Lie::Home, Lie::Written);
        bridge.pass(list, &[picture, (shown, PROXY), (given, PROXY)], (out, picture.1), key.size, constants(key, white, true, colour, lights));
        turn(list, &[out], Lie::Written, Lie::Home);
    }
}

#[cfg(test)]
#[path = "neural_tests.rs"]
pub(super) mod tests;
