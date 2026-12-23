//! NVIDIA's DLSS in the place of the engine's upscaler.
//!
//! The engine can hand its picture to an upscaler that is not its own: it asks which one to use (7: AMD's of the console), how large to draw for it,
//! and calls four functions of a library of AMD's (their descriptions are public: `ffx_api.h`, `ffx_upscale.h`). Those four are here and are answered by
//! DLSS, which is recorded in a list of ours where the engine's call stands ([`Recorder::aside`]). The library with NVIDIA's part of it comes with the
//! driver and is called through its exports (`nvsdk_ngx.h`); nothing of it is in this program. From Darner's `dlss.rs` (GPL-3.0-or-later).
use std::collections::HashMap;
use std::ffi::{CStr, c_void};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use larp_game::hooks::Hooks;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::recorder::Recorder;
use super::textures::Tex;

type Params = c_void;
type Init = unsafe extern "C" fn(*const u8, i32, *const u8, *const u16, *mut c_void, u32, *const Info) -> u32;
type GetParams = unsafe extern "C" fn(*mut *mut Params) -> u32;
type Destroy = unsafe extern "C" fn(*mut Params) -> u32;
type Create = unsafe extern "C" fn(*mut c_void, i32, *mut Params, *mut *mut c_void) -> u32;
type Evaluate = unsafe extern "C" fn(*mut c_void, *const c_void, *const Params, *const c_void) -> u32;
type Release = unsafe extern "C" fn(*mut c_void) -> u32;

/// `NVSDK_NGX_FeatureCommonInfo`.
#[repr(C)]
struct Info {
    paths: *const *const u16,
    count: u32,
    internal: *mut c_void,
    log: usize,
    level: u32,
    alone: bool,
}

/// Places in the table of `NVSDK_NGX_Parameter`: the compiler puts functions of one name in the reverse order.
mod slot {
    pub(super) const SET_RESOURCE: usize = 1;
    pub(super) const SET_I32: usize = 3;
    pub(super) const SET_U32: usize = 4;
    pub(super) const SET_F32: usize = 6;
    pub(super) const GET_I32: usize = 11;
    pub(super) const GET_U32: usize = 12;
}

#[derive(Clone, Copy)]
struct Map(*mut Params);

impl Map {
    fn at(self, slot: usize) -> usize {
        // SAFETY: a live object of the library's, its table first; the table has 17 places.
        unsafe { (*(self.0 as *const *const usize)).add(slot).read() }
    }

    fn u32(self, name: &CStr, value: u32) {
        // SAFETY: the table's function for this kind of value, by the library's header; a text with an end.
        unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut Params, *const i8, u32)>(self.at(slot::SET_U32))(self.0, name.as_ptr(), value) }
    }

    fn i32(self, name: &CStr, value: i32) {
        // SAFETY: as above.
        unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut Params, *const i8, i32)>(self.at(slot::SET_I32))(self.0, name.as_ptr(), value) }
    }

    fn f32(self, name: &CStr, value: f32) {
        // SAFETY: as above.
        unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut Params, *const i8, f32)>(self.at(slot::SET_F32))(self.0, name.as_ptr(), value) }
    }

    fn resource(self, name: &CStr, value: *mut c_void) {
        // SAFETY: as above.
        unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*mut Params, *const i8, *mut c_void)>(self.at(slot::SET_RESOURCE))(self.0, name.as_ptr(), value) }
    }

    fn get(self, slot: usize, name: &CStr) -> Option<u32> {
        let mut out = 0u64;
        // SAFETY: as above; no kind of value has more than eight bytes.
        let said = unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(*const Params, *const i8, *mut u64) -> u32>(self.at(slot))(self.0, name.as_ptr(), &mut out) };
        well(said).then_some(out as u32)
    }
}

/// Failures are 0xBAD0_0000 and on.
fn well(said: u32) -> bool {
    said & 0xFFF0_0000 != 0xBAD0_0000
}

struct Ngx {
    allocate: GetParams,
    destroy: Destroy,
    create: Create,
    evaluate: Evaluate,
    release: Release,
}

static NGX: OnceLock<Ngx> = OnceLock::new();
/// The library is for one thread at a time.
static ONE: Mutex<()> = Mutex::new(());
/// How much of the output's width and height the engine draws (bits of a float).
static SCALE: AtomicU32 = AtomicU32::new(0);

/// Whether DLSS makes the picture as large as the screen.
pub fn answers() -> bool {
    NGX.get().is_some()
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Where the driver says its part is.
fn cores() -> Vec<String> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let keys = [
        (r"SYSTEM\CurrentControlSet\Services\nvlddmkm\Parameters\NGXCore", "NGXPath"),
        (r"SYSTEM\CurrentControlSet\Services\nvlddmkm\NGXCore", "NGXPath"),
        (r"SOFTWARE\NVIDIA Corporation\Global\NGXCore", "FullPath"),
    ];
    let read = |(key, value): (&str, &str)| {
        let (key, value, mut text, mut bytes) = (wide(key), wide(value), vec![0u16; 1024], 2048u32);
        // SAFETY: texts with an end, and room for so many bytes.
        let said = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut bytes) };
        let end = text.iter().position(|&c| c == 0)?;
        (said == 0).then(|| format!(r"{}\_nvngx.dll", String::from_utf16_lossy(&text[..end]).trim_end_matches('\\')))
    };
    keys.into_iter().filter_map(read).collect()
}

/// Gets the driver's part ready. `models`: folders with `nvngx_dlss.dll`. An error says why DLSS is not to be had.
fn prepare(device: &ID3D12Device, models: &[std::path::PathBuf]) -> Result<String, String> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
    // SAFETY: texts with an end; the driver's own library.
    let found = cores().into_iter().find_map(|path| {
        let library = unsafe { LoadLibraryExW(wide(&path).as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        (!library.is_null()).then_some((library, path))
    });
    let (library, path) = found.ok_or("the driver has no part for it")?;
    let export = |name: &CStr| {
        // SAFETY: a library that stays, a text with an end.
        unsafe { GetProcAddress(library, name.as_ptr().cast()) }.map(|f| f as usize).ok_or_else(|| format!("the driver's part has no {}", name.to_string_lossy()))
    };
    // SAFETY: the exports by their header.
    let (init, able, ngx) = unsafe {
        (
            std::mem::transmute::<usize, Init>(export(c"NVSDK_NGX_D3D12_Init_ProjectID")?),
            std::mem::transmute::<usize, GetParams>(export(c"NVSDK_NGX_D3D12_GetCapabilityParameters")?),
            Ngx {
                allocate: std::mem::transmute::<usize, GetParams>(export(c"NVSDK_NGX_D3D12_AllocateParameters")?),
                destroy: std::mem::transmute::<usize, Destroy>(export(c"NVSDK_NGX_D3D12_DestroyParameters")?),
                create: std::mem::transmute::<usize, Create>(export(c"NVSDK_NGX_D3D12_CreateFeature")?),
                evaluate: std::mem::transmute::<usize, Evaluate>(export(c"NVSDK_NGX_D3D12_EvaluateFeature")?),
                release: std::mem::transmute::<usize, Release>(export(c"NVSDK_NGX_D3D12_ReleaseFeature")?),
            },
        )
    };
    // (It may look into these at any time.)
    let folders: Vec<*const u16> = models.iter().map(|m| wide(&m.to_string_lossy()).leak().as_ptr()).collect();
    let folders = folders.leak();
    let info = Box::leak(Box::new(Info { paths: folders.as_ptr(), count: folders.len() as u32, internal: std::ptr::null_mut(), log: 0, level: 0, alone: false }));
    let data = wide(&std::env::temp_dir().to_string_lossy());
    // SAFETY: texts with an end, a live device, and what stays for good.
    let said = unsafe { init(c"6e0c1f52-5b0a-4c1e-9d63-2f1a7c9b4d10".as_ptr().cast(), 0, c"1.0".as_ptr().cast(), data.as_ptr(), device.as_raw(), 0x15, info) };
    if !well(said) {
        return Err(format!("it does not begin ({said:#x})"));
    }
    let mut can = std::ptr::null_mut();
    // SAFETY: a place for the answer.
    let said = unsafe { able(&mut can) };
    if !well(said) || can.is_null() {
        return Err(format!("it does not say what it can do ({said:#x})"));
    }
    let map = Map(can);
    // (Whether its table is the one we think it is.)
    map.u32(c"hustler.try", 0x1234_5678);
    if map.get(slot::GET_U32, c"hustler.try") != Some(0x1234_5678) {
        return Err("its parameters are laid out in a way we do not know".into());
    }
    let there = map.get(slot::GET_I32, c"SuperSampling.Available");
    let why = map.get(slot::GET_I32, c"SuperSampling.FeatureInitResult");
    // SAFETY: what it made for us.
    unsafe { (ngx.destroy)(can) };
    if there != Some(1) {
        return Err(format!("this card or driver has none ({why:x?})"));
    }
    let _ = NGX.set(ngx);
    Ok(path)
}

/// The engine's functions this takes the place of.
static PICK: AtomicUsize = AtomicUsize::new(0);
static SIZE: AtomicUsize = AtomicUsize::new(0);
static ABLE: AtomicUsize = AtomicUsize::new(0);

/// Who makes the picture as large as the screen: 7, whose calls come to us, instead of the engine's own (6).
extern "system" fn pick() -> u32 {
    // SAFETY: the function whose place this took.
    let engine: extern "system" fn() -> u32 = unsafe { std::mem::transmute(PICK.load(Acquire)) };
    let picked = engine();
    // SAFETY: a byte of the engine's, which its function has just filled: what the device can do.
    let able = unsafe { (ABLE.load(Relaxed) as *const u8).read_volatile() };
    if picked == 6 && able & 0x40 != 0 { 7 } else { picked }
}

/// The engine draws in multiples of 8 this way.
const GRID: i32 = 8;

fn drawn(output: i32, scale: f32) -> i32 {
    let steps = (f64::from(output) * f64::from(scale) / f64::from(GRID) + 0.5).floor() as i32;
    steps.min(output / GRID).max(1) * GRID
}

extern "system" fn size(fsr: usize, width: *mut i32, height: *mut i32, of_width: i32, of_height: i32) -> i32 {
    // SAFETY: the function whose place this took, called as it was.
    let engine: extern "system" fn(usize, *mut i32, *mut i32, i32, i32) -> i32 = unsafe { std::mem::transmute(SIZE.load(Acquire)) };
    engine(fsr, width, height, of_width, of_height);
    let scale = f32::from_bits(SCALE.load(Relaxed));
    let (w, h) = (drawn(of_width, scale), drawn(of_height, scale));
    // SAFETY: the two answers the engine's function has just written.
    unsafe {
        width.write(w);
        height.write(h);
    }
    h
}

/// Gets DLSS ready and has the engine use it. `Ok(false)`: it is not to be had, and the engine's own upscaler stays.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub unsafe fn install(base: usize, hooks: &'static Hooks, scale: f32) -> Result<bool, String> {
    let Some(card) = super::card::get() else { return Ok(false) };
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("dlss")));
    let named = std::env::var_os("LARP_DLSS_PATH").filter(|p| !p.is_empty()).map(Into::into);
    let models: Vec<std::path::PathBuf> = named.into_iter().chain(beside).filter(|p: &std::path::PathBuf| p.is_dir()).collect();
    match prepare(&card.device, &models) {
        Ok(path) => tracing::info!("DLSS: ready ({path}; models: {models:?}), the engine draws at {scale} of the output's width and height"),
        Err(why) => {
            tracing::warn!("DLSS: not used, the engine's own upscaler stays: {why}");
            return Ok(false);
        }
    }
    SCALE.store(scale.to_bits(), Relaxed);
    let mode = hooks.upscaler_mode.as_ref().ok_or("the engine: the choice of the upscaler is not in the table for this build")?;
    ABLE.store(base + mode.caps, Relaxed);
    for (f, ours, original, what) in [
        (&mode.render_size, size as *const () as usize, &SIZE, "the size drawn for an upscaler"),
        (&mode.pick, pick as *const () as usize, &PICK, "the choice of the upscaler"),
    ] {
        // SAFETY: by contract; the bytes are compared.
        unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, ours, original) }.map_err(|e| format!("the engine: {what} at +{:#x}: {e}", f.rva))?;
    }
    Ok(true)
}

/// Our function for one of the library's names.
pub(crate) fn function(name: &str) -> Option<usize> {
    let ours = match name {
        "ffxCreateContext" => create as *const () as usize,
        "ffxDestroyContext" => destroy as *const () as usize,
        "ffxQuery" => query as *const () as usize,
        "ffxDispatch" => dispatch as *const () as usize,
        _ => return None,
    };
    answers().then_some(ours)
}

const DONE: u32 = 0;
const FAILED: u32 = 1;
const UNKNOWN: u32 = 2;
const WRONG: u32 = 6;

// How the engine describes its upscaler.
const HDR: u32 = 1;
const VECTORS_AT_OUTPUT: u32 = 1 << 1;
const VECTORS_JITTERED: u32 = 1 << 2;
const DEPTH_INVERTED: u32 = 1 << 3;
const AUTO_EXPOSURE: u32 = 1 << 5;

struct Feature {
    handle: usize,
    params: usize,
    render: [u32; 2],
    output: [u32; 2],
    auto_exposure: bool,
}

#[derive(Default)]
struct Asked {
    flags: u32,
    most: [u32; 2],
    feature: Option<Feature>,
    refused: Option<([u32; 2], [u32; 2])>,
    /// The next picture has nothing before it.
    fresh: bool,
}

static CONTEXTS: Mutex<Option<HashMap<usize, Asked>>> = Mutex::new(None);
/// Features nobody records with any more, which lists on their way may still use.
static LEFT: Mutex<Vec<(Instant, usize, usize)>> = Mutex::new(Vec::new());
static NEXT: AtomicUsize = AtomicUsize::new(1);
static MADE: AtomicU64 = AtomicU64::new(0);

fn held<T>(lock: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

fn leave(feature: Option<Feature>) {
    if let Some(f) = feature {
        held(&LEFT).push((Instant::now(), f.handle, f.params));
    }
}

/// Lets go of features left long ago. The library is ours meanwhile.
fn sweep(ngx: &Ngx) {
    held(&LEFT).retain(|&(since, handle, params)| {
        let stays = since.elapsed() < Duration::from_secs(5);
        if !stays {
            // SAFETY: made by the library for us; the card is long through with what used them.
            unsafe {
                (ngx.release)(handle as *mut c_void);
                (ngx.destroy)(params as *mut Params);
            }
        }
        stays
    });
}

/// # Safety
/// `desc` is one of the engine's descriptions, which has a `T` there.
unsafe fn field<T: Copy>(desc: *const u8, at: usize) -> T {
    // SAFETY: by contract.
    unsafe { desc.add(at).cast::<T>().read_unaligned() }
}

extern "system" fn create(context: *mut usize, desc: *const u8, _memory: usize) -> u32 {
    if context.is_null() || desc.is_null() {
        return WRONG;
    }
    // SAFETY: a description of the engine's, by its kind, and its place for the answer.
    unsafe {
        if field::<u64>(desc, 0) != 0x1_0000 {
            return UNKNOWN;
        }
        let asked = Asked { flags: field(desc, 0x10), most: [field(desc, 0x14), field(desc, 0x18)], fresh: true, ..Asked::default() };
        tracing::info!("DLSS: the engine begins with it: at most {:?}, to {:?}, marks {:#x}", asked.most, [field::<u32>(desc, 0x1C), field::<u32>(desc, 0x20)], asked.flags);
        let name = NEXT.fetch_add(1, Relaxed);
        held(&CONTEXTS).get_or_insert_default().insert(name, asked);
        context.write(name);
    }
    DONE
}

extern "system" fn destroy(context: *mut usize, _memory: usize) -> u32 {
    if context.is_null() {
        return WRONG;
    }
    // SAFETY: the engine's place for what `create` gave it.
    let name = unsafe { context.replace(0) };
    match held(&CONTEXTS).get_or_insert_default().remove(&name) {
        Some(asked) => leave(asked.feature),
        None => return WRONG,
    }
    DONE
}

/// The Halton sequence, by which the picture is moved by parts of a pixel.
fn halton(mut index: i32, base: i32) -> f32 {
    let (mut part, mut sum) = (1.0f32, 0.0f32);
    while index > 0 {
        part /= base as f32;
        sum += part * (index % base) as f32;
        index /= base;
    }
    sum
}

/// How many such places there are for a width drawn and a width shown.
fn phases(render: u32, output: u32) -> i32 {
    (8 * u128::from(output).pow(2)).div_ceil(u128::from(render.max(1)).pow(2)).min(i32::MAX as u128) as i32
}

extern "system" fn query(_context: *mut usize, desc: *mut u8) -> u32 {
    if desc.is_null() {
        return WRONG;
    }
    let desc = desc.cast_const();
    // SAFETY: a description of the engine's, by its kind, with places for the answers.
    unsafe {
        match field::<u64>(desc, 0) {
            0x1_0004 => {
                let out = field::<*mut i32>(desc, 0x18);
                if out.is_null() {
                    return WRONG;
                }
                out.write(phases(field(desc, 0x10), field(desc, 0x14)));
            }
            0x1_0005 => {
                let (index, count) = (field::<i32>(desc, 0x10), field::<i32>(desc, 0x14));
                let (x, y) = (field::<*mut f32>(desc, 0x18), field::<*mut f32>(desc, 0x20));
                if count <= 0 || x.is_null() || y.is_null() {
                    return WRONG;
                }
                let index = index.rem_euclid(count) + 1;
                x.write(halton(index, 2) - 0.5);
                y.write(halton(index, 3) - 0.5);
            }
            0x1_0008 => {
                let out = field::<*mut [u64; 2]>(desc, 0x10);
                if out.is_null() {
                    return WRONG;
                }
                out.write_unaligned([0; 2]);
            }
            _ => return UNKNOWN,
        }
    }
    DONE
}

/// What the library calls a part of the output's size.
fn quality(part: f32) -> i32 {
    match part {
        p if p >= 0.98 => 5,
        p if p >= 0.65 => 2,
        p if p >= 0.57 => 1,
        p if p >= 0.49 => 0,
        _ => 3,
    }
}

const PRESET_K: u32 = 11;
const PRESET_M: u32 = 13;

/// The library is ours, and `list` is open.
fn feature(ngx: &Ngx, flags: u32, list: *mut c_void, render: [u32; 2], output: [u32; 2], auto_exposure: bool) -> Result<Feature, String> {
    let mut params = std::ptr::null_mut();
    // SAFETY: a place for the answer.
    let said = unsafe { (ngx.allocate)(&mut params) };
    if !well(said) || params.is_null() {
        return Err(format!("no parameters ({said:#x})"));
    }
    let map = Map(params);
    let marks = [(flags & HDR != 0, 1), (flags & VECTORS_AT_OUTPUT == 0, 2), (flags & VECTORS_JITTERED != 0, 4), (flags & DEPTH_INVERTED != 0, 8), (auto_exposure, 64)];
    for (name, value) in [(c"CreationNodeMask", 1), (c"VisibilityNodeMask", 1), (c"Width", render[0]), (c"Height", render[1]), (c"OutWidth", output[0]), (c"OutHeight", output[1])] {
        map.u32(name, value);
    }
    map.i32(c"PerfQualityValue", quality(render[0] as f32 / output[0].max(1) as f32));
    map.i32(c"DLSS.Feature.Create.Flags", marks.iter().map(|&(on, bit)| if on { bit } else { 0 }).sum());
    map.i32(c"DLSS.Enable.Output.Subrects", 0);
    map.i32(c"FreeMemOnReleaseFeature", 1);
    map.u32(c"DLSS.Hint.Render.Preset.DLAA", PRESET_K);
    for name in [c"DLSS.Hint.Render.Preset.Quality", c"DLSS.Hint.Render.Preset.Balanced", c"DLSS.Hint.Render.Preset.Performance", c"DLSS.Hint.Render.Preset.UltraPerformance"] {
        map.u32(name, PRESET_M);
    }
    let mut handle = std::ptr::null_mut();
    // SAFETY: an open list of ours, the parameters just filled, a place for the answer.
    let said = unsafe { (ngx.create)(list, 1, params, &mut handle) };
    if !well(said) || handle.is_null() {
        // SAFETY: made just now.
        unsafe { (ngx.destroy)(params) };
        return Err(format!("{render:?} to {output:?} is refused ({said:#x})"));
    }
    tracing::info!("DLSS: made for {render:?} to {output:?}, number {}", MADE.fetch_add(1, Relaxed) + 1);
    Ok(Feature { handle: handle as usize, params: params as usize, render, output, auto_exposure })
}

/// From home to where shaders write, or back.
fn turn(list: &ID3D12GraphicsCommandList7, tex: &Tex, writes: bool) {
    let home = (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_ACCESS_COMMON, D3D12_BARRIER_LAYOUT_COMMON);
    let written = (D3D12_BARRIER_SYNC_COMPUTE_SHADING, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS, D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS);
    let (from, to) = if writes { (home, written) } else { (written, home) };
    let barrier = D3D12_TEXTURE_BARRIER {
        SyncBefore: from.0,
        SyncAfter: to.0,
        AccessBefore: from.1,
        AccessAfter: to.1,
        LayoutBefore: from.2,
        LayoutAfter: to.2,
        // SAFETY: the texture is there for the call; nobody counts it.
        pResource: unsafe { std::mem::transmute_copy(&tex.resource) },
        Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: u32::MAX, ..Default::default() },
        Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
    };
    let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_TEXTURE, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: &barrier } };
    // SAFETY: an open list of ours; everything named is there for the call.
    unsafe { list.Barrier(&[group]) };
}

fn once(why: &str) {
    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut said = held(&SAID);
    if said.len() < 40 && !said.iter().any(|s| s == why) {
        tracing::warn!("DLSS: a picture without it: {why}");
        said.push(why.to_owned());
    }
}

extern "system" fn dispatch(context: *mut usize, desc: *const u8) -> u32 {
    if context.is_null() || desc.is_null() {
        return WRONG;
    }
    // SAFETY: a description of the engine's.
    if unsafe { field::<u64>(desc, 0) } != 0x1_0001 {
        return UNKNOWN;
    }
    // SAFETY: as above.
    let (name, token) = unsafe { (context.read(), field::<usize>(desc, 0x10)) };
    let mut done = Err("no list of the engine's was found for it".to_owned());
    super::hooks::recording(token, |r| {
        // SAFETY: this thread records into the context; the description is there for the call.
        done = unsafe { evaluate(r, name, desc) };
    });
    match done {
        Ok(()) => DONE,
        Err(why) => {
            once(&why);
            FAILED
        }
    }
}

/// # Safety
/// The recorder's context is this thread's, and `desc` is the engine's description of a picture.
unsafe fn evaluate(r: &mut Recorder, name: usize, desc: *const u8) -> Result<(), String> {
    let ngx = NGX.get().ok_or("it is not there")?;
    let renderer = r.renderer();
    // SAFETY: fields of the description, by its header.
    let at = |offset: usize| unsafe { field::<usize>(desc, offset) };
    // SAFETY: as above.
    let pair = |offset: usize| unsafe { field::<[u32; 2]>(desc, offset) };
    // SAFETY: as above.
    let number = |offset: usize| unsafe { field::<f32>(desc, offset) };
    let texture = |offset: usize, what: &str| renderer.texture(at(offset), offset == 0x138).ok_or_else(|| format!("there is no {what} (object {:#x})", at(offset)));
    let (color, depth, vectors, out) = (texture(0x18, "picture")?, texture(0x48, "depth")?, texture(0x78, "movement")?, texture(0x138, "place for it")?);
    let exposure = renderer.textures.get(at(0xA8));
    let (render, output) = (pair(0x178), pair(0x180));
    // SAFETY: as above.
    let reset = unsafe { field::<u8>(desc, 0x198) } != 0;
    let mut all = held(&CONTEXTS);
    let asked = all.as_mut().and_then(|all| all.get_mut(&name)).ok_or("the engine did not begin with it")?;
    let auto_exposure = asked.flags & AUTO_EXPOSURE != 0 || exposure.is_none();
    let fits = |f: &Feature| f.output == output && render[0] <= f.render[0] && render[1] <= f.render[1] && (f.auto_exposure || !auto_exposure);
    if !asked.feature.as_ref().is_some_and(fits) {
        leave(asked.feature.take());
        asked.fresh = true;
    }
    if asked.feature.is_none() && asked.refused == Some((render, output)) {
        return Err("it was refused for this size".into());
    }
    let used: Vec<_> = [&color, &depth, &vectors, &out].into_iter().chain(&exposure).cloned().collect();
    let mut done = Err("no list to be had".to_owned());
    let record = |list: &ID3D12GraphicsCommandList7| {
        let _one = held(&ONE);
        sweep(ngx);
        turn(list, &out, true);
        done = (|| {
            if asked.feature.is_none() {
                let most = [asked.most[0].max(render[0]), asked.most[1].max(render[1])];
                match feature(ngx, asked.flags, list.as_raw(), most, output, auto_exposure) {
                    Ok(f) => asked.feature = Some(f),
                    Err(why) => {
                        asked.refused = Some((render, output));
                        return Err(why);
                    }
                }
            }
            let f = asked.feature.as_ref().ok_or("it is not made")?;
            let map = Map(f.params as *mut Params);
            map.resource(c"Color", color.resource.as_raw());
            map.resource(c"Output", out.resource.as_raw());
            map.resource(c"Depth", depth.resource.as_raw());
            map.resource(c"MotionVectors", vectors.resource.as_raw());
            map.resource(c"ExposureTexture", exposure.as_ref().map_or(std::ptr::null_mut(), |t| t.resource.as_raw()));
            let or_one = |v: f32| if v == 0.0 { 1.0 } else { v };
            for (name, value) in [
                (c"Jitter.Offset.X", number(0x168)),
                (c"Jitter.Offset.Y", number(0x16C)),
                (c"MV.Scale.X", or_one(number(0x170))),
                (c"MV.Scale.Y", or_one(number(0x174))),
                (c"Sharpness", 0.0),
                (c"DLSS.Pre.Exposure", or_one(number(0x194))),
                (c"DLSS.Exposure.Scale", 1.0),
                (c"FrameTimeDeltaInMsec", number(0x190)),
            ] {
                map.f32(name, value);
            }
            map.i32(c"Reset", i32::from(reset || asked.fresh));
            map.u32(c"DLSS.Render.Subrect.Dimensions.Width", render[0]);
            map.u32(c"DLSS.Render.Subrect.Dimensions.Height", render[1]);
            // SAFETY: an open list of ours; the feature and the textures stay for as long as the card needs them.
            let said = unsafe { (ngx.evaluate)(list.as_raw(), f.handle as *const c_void, map.0, std::ptr::null()) };
            asked.fresh = !well(said);
            if well(said) { Ok(()) } else { Err(format!("the library refuses a picture ({said:#x})")) }
        })();
        turn(list, &out, false);
    };
    // SAFETY: the caller's.
    unsafe { r.aside(&used, record) };
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_in_steps_of_eight_and_never_more_than_the_output() {
        assert_eq!((drawn(2560, 1.0), drawn(1440, 1.0)), (2560, 1440));
        assert_eq!((drawn(2560, 2.0 / 3.0), drawn(1440, 2.0 / 3.0)), (1704, 960));
        assert_eq!((drawn(1080, 1.0), drawn(4, 0.5)), (1080, 8));
    }

    #[test]
    fn places_within_a_pixel_are_as_many_as_the_guide_says() {
        assert_eq!([phases(2560, 2560), phases(1280, 2560), phases(1707, 2560)], [8, 32, 18]);
        let all: Vec<[f32; 2]> = (1..=8).map(|i| [halton(i, 2) - 0.5, halton(i, 3) - 0.5]).collect();
        assert!(all.iter().flatten().all(|v| (-0.5..0.5).contains(v)));
        assert_eq!(all[0][0], 0.0);
    }

    #[test]
    fn the_engine_s_questions_are_answered() {
        let mut count = 0i32;
        let mut desc = [0u64; 4];
        desc[0] = 0x1_0004;
        desc[2] = 1280 | 2560 << 32;
        desc[3] = &raw mut count as u64;
        assert_eq!((query(std::ptr::null_mut(), desc.as_mut_ptr().cast()), count), (DONE, 32));
        desc[0] = 5;
        assert_eq!(query(std::ptr::null_mut(), desc.as_mut_ptr().cast()), UNKNOWN);
    }
}
