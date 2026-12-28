//! Intel's XeSS in the place of the engine's upscaler: a call of the engine's ([`super::dlss`]) passed on to `libxess.dll`, which the player has.
//!
//! It takes what DLSS takes: the picture, depth, movements in pixels, where the picture was moved to within a pixel. It wants what it reads and writes as
//! FSR does ([`super::fsr`]), and nothing of it is loaded before it is chosen. One of its contexts is made for a size and for what it is given, at the
//! first picture; a change of either is another one, and the old one goes when the card is through with it.
//!
//! What its values mean, from VODKA's `larp-gpu/src/xess.rs` (GPL-3.0-or-later). The structures are those of Intel's `xess.h` and `xess_d3d12.h`, SDK 3.0.
use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
use windows::core::{HSTRING, Interface, PCSTR};

use super::fsr::files;

pub(super) const LIBRARY: &str = "libxess.dll";

type Handle = *mut c_void;

// What a context is made for.
const VECTORS_AT_OUTPUT: u32 = 1 << 0;
const DEPTH_INVERTED: u32 = 1 << 1;
const EXPOSURE: u32 = 1 << 2;
const MASK: u32 = 1 << 3;
const NOT_HDR: u32 = 1 << 6;
const VECTORS_JITTERED: u32 = 1 << 7;
const AUTO_EXPOSURE: u32 = 1 << 8;

/// Its settings, from all of the picture to the least; each takes sizes of a range of its own.
const SETTINGS: [i32; 7] = [106, 105, 104, 103, 102, 101, 100];

#[repr(C)]
struct Init {
    output: [u32; 2],
    setting: i32,
    marks: u32,
    nodes: [u32; 2],
    /// Memory and pipelines of the caller's: none, it has its own.
    buffers: *mut c_void,
    buffers_at: u64,
    textures: *mut c_void,
    textures_at: u64,
    pipelines: *mut c_void,
}

#[repr(C)]
struct Told {
    color: *mut c_void,
    vectors: *mut c_void,
    depth: *mut c_void,
    exposure: *mut c_void,
    mask: *mut c_void,
    out: *mut c_void,
    jitter: [f32; 2],
    exposure_scale: f32,
    reset: u32,
    render: [u32; 2],
    /// Where in each texture its picture begins.
    bases: [[u32; 2]; 6],
    heap: *mut c_void,
    heap_at: u32,
}

const _: () = {
    assert!(size_of::<Init>() == 64 && size_of::<Told>() == 136);
    assert!(std::mem::offset_of!(Told, jitter) == 48 && std::mem::offset_of!(Told, render) == 64 && std::mem::offset_of!(Told, heap) == 120);
};

type Say = unsafe extern "C" fn(*const c_char, i32);

struct Api {
    create: unsafe extern "C" fn(*mut c_void, *mut Handle) -> i32,
    destroy: unsafe extern "C" fn(Handle) -> i32,
    init: unsafe extern "C" fn(Handle, *const Init) -> i32,
    execute: unsafe extern "C" fn(Handle, *mut c_void, *const Told) -> i32,
    /// The best size for an output with a setting, and the least and the most.
    sizes: unsafe extern "C" fn(Handle, *const [u32; 2], i32, *mut [u32; 2], *mut [u32; 2], *mut [u32; 2]) -> i32,
    vectors_scale: unsafe extern "C" fn(Handle, f32, f32) -> i32,
    exposure_by: unsafe extern "C" fn(Handle, f32) -> i32,
    says: unsafe extern "C" fn(Handle, i32, Option<Say>) -> i32,
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();
/// It was tried and does not work here.
static FAILED: AtomicBool = AtomicBool::new(false);

/// Where the player has it, or where it was looked for.
fn folder() -> &'static Result<PathBuf, String> {
    static FOLDER: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    FOLDER.get_or_init(|| files::first(&files::places_of_intels_upscaler(files::home().as_deref())).map(|(folder, _)| folder))
}

/// Whether it is to be had, as far as is known: before it is chosen, whether its file is there.
pub(super) fn there() -> bool {
    folder().is_ok() && !FAILED.load(Relaxed)
}

pub(super) fn is_file_missing() -> bool {
    folder().is_err()
}

/// Whether the player lacks Intel's file and it can be fetched for them from the menu.
pub(crate) fn to_fetch() -> bool {
    folder().is_err() && super::xess::fetcher().is_some()
}

/// It does not work here: from the next reset on another one does it.
pub(super) fn failed(why: &str) {
    if !FAILED.swap(true, Relaxed) {
        tracing::warn!("XeSS: not used until the next start: {why}");
    }
}

fn load(folder: &Path) -> Result<Api, String> {
    let file = std::path::absolute(folder.join(LIBRARY)).map_err(|e| e.to_string())?;
    // SAFETY: the player's own file; what it needs is looked for beside it.
    let library = unsafe { LoadLibraryExW(&HSTRING::from(file.as_os_str()), None, LOAD_WITH_ALTERED_SEARCH_PATH) }.map_err(|e| format!("{}: {e}", file.display()))?;
    macro_rules! f {
        ($name:literal) => {
            // SAFETY: a library that is there for good; the function of this name, with the field's signature in Intel's headers.
            unsafe {
                let found = GetProcAddress(library, PCSTR(($name as &CStr).as_ptr().cast())).ok_or_else(|| format!("{LIBRARY} has no {}", $name.to_string_lossy()))?;
                std::mem::transmute::<usize, _>(found as usize)
            }
        };
    }
    let version: unsafe extern "C" fn(*mut [u16; 4]) -> i32 = f!(c"xessGetVersion");
    let mut v = [0u16; 4];
    // SAFETY: a place for the answer.
    unsafe { version(&mut v) };
    tracing::info!("XeSS: {}.{}.{}, from {}", v[0], v[1], v[2], file.display());
    Ok(Api {
        create: f!(c"xessD3D12CreateContext"),
        destroy: f!(c"xessDestroyContext"),
        init: f!(c"xessD3D12Init"),
        execute: f!(c"xessD3D12Execute"),
        sizes: f!(c"xessGetOptimalInputResolution"),
        vectors_scale: f!(c"xessSetVelocityScale"),
        exposure_by: f!(c"xessSetExposureMultiplier"),
        says: f!(c"xessSetLoggingCallback"),
    })
}

unsafe extern "C" fn says(text: *const c_char, level: i32) {
    /// (It may say the same at every picture.)
    static LINES: AtomicU32 = AtomicU32::new(0);
    if text.is_null() || LINES.fetch_add(1, Relaxed) >= 40 {
        return;
    }
    // SAFETY: a text that ends in nought, for the call.
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    tracing::warn!("XeSS says ({}): {}", if level >= 3 { "an error" } else { "a warning" }, text.trim());
}

fn well(what: &str, code: i32) -> Result<(), String> {
    // (Above nought are warnings.)
    if code >= 0 { Ok(()) } else { Err(format!("{what} ({code})")) }
}

/// How the engine describes its upscaler, as `dlss.rs` has it, and what it gives with a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Kind {
    pub(super) render: [u32; 2],
    pub(super) output: [u32; 2],
    pub(super) hdr: bool,
    pub(super) vectors_at_output: bool,
    pub(super) vectors_jittered: bool,
    pub(super) depth_inverted: bool,
    /// There is a texture with it, and the engine does not leave it to the upscaler.
    pub(super) exposure: bool,
    /// There is a mask of what changes too fast to be kept.
    pub(super) mask: bool,
}

impl Kind {
    fn marks(&self) -> u32 {
        [
            (self.vectors_at_output, VECTORS_AT_OUTPUT),
            (self.depth_inverted, DEPTH_INVERTED),
            (self.exposure, EXPOSURE),
            (!self.exposure, AUTO_EXPOSURE),
            (self.mask, MASK),
            (!self.hdr, NOT_HDR),
            (self.vectors_jittered, VECTORS_JITTERED),
        ]
        .into_iter()
        .map(|(on, mark)| if on { mark } else { 0 })
        .sum()
    }
}

/// A picture for it. The textures are at [`super::passes::Is::Read`], `out` at [`super::passes::Is::Written`]; they are left so.
pub(super) struct Picture<'a> {
    pub(super) color: &'a ID3D12Resource,
    pub(super) depth: &'a ID3D12Resource,
    pub(super) vectors: &'a ID3D12Resource,
    pub(super) exposure: Option<&'a ID3D12Resource>,
    pub(super) mask: Option<&'a ID3D12Resource>,
    pub(super) out: &'a ID3D12Resource,
    pub(super) jitter: [f32; 2],
    pub(super) vectors_scale: [f32; 2],
    /// What the picture was multiplied by already.
    pub(super) pre_exposure: f32,
    pub(super) reset: bool,
}

/// The setting for a size: that whose range holds it and whose best size is nearest; `None`: none takes it.
fn setting_for(render: [u32; 2], ranges: &[(i32, [[u32; 2]; 3])]) -> Option<i32> {
    let holds = |[_, least, most]: &[[u32; 2]; 3]| (0..2).all(|n| (least[n]..=most[n]).contains(&render[n]));
    ranges.iter().filter(|(_, range)| holds(range)).min_by_key(|(_, range)| range[0][0].abs_diff(render[0])).map(|(setting, _)| *setting)
}

pub(super) struct Context {
    api: &'static Api,
    made: Handle,
    kind: Kind,
    vectors_scale: [f32; 2],
    exposure_by: f32,
    /// The picture right before the next one was made by it.
    last: bool,
}

// SAFETY: the library's name for something, used by one thread at a time (whoever holds the engine's contexts).
unsafe impl Send for Context {}

impl Drop for Context {
    /// (Only when the card is through with all it recorded.)
    fn drop(&mut self) {
        // SAFETY: made by the library, and nobody uses it any more.
        let code = unsafe { (self.api.destroy)(self.made) };
        if code != 0 {
            tracing::warn!("XeSS: a context does not go ({code})");
        }
    }
}

impl Context {
    pub(super) fn new(device: &ID3D12Device, kind: Kind) -> Result<Context, String> {
        let api = API.get_or_init(|| load(folder().as_ref().map_err(|looked| format!("{LIBRARY} is not there; looked in {looked}"))?));
        Self::of(api.as_ref().map_err(String::clone)?, device, kind)
    }

    fn of(api: &'static Api, device: &ID3D12Device, kind: Kind) -> Result<Context, String> {
        let mut made = null_mut();
        // SAFETY: a device, a place for the answer.
        well("this card or driver has none", unsafe { (api.create)(device.as_raw(), &mut made) })?;
        let context = Context { api, made, kind, vectors_scale: [f32::NAN; 2], exposure_by: f32::NAN, last: false };
        // SAFETY: a context just made; a function that stays.
        unsafe { (api.says)(made, 2, Some(says)) };
        let ranges = context.ranges(kind.output);
        let setting = setting_for(kind.render, &ranges).ok_or_else(|| format!("it takes no picture of {:?} for {:?}", kind.render, kind.output))?;
        let init = Init {
            output: kind.output,
            setting,
            marks: kind.marks(),
            nodes: [1; 2],
            buffers: null_mut(),
            buffers_at: 0,
            textures: null_mut(),
            textures_at: 0,
            pipelines: null_mut(),
        };
        let since = std::time::Instant::now();
        // SAFETY: a description there for the call.
        well("it is not made", unsafe { (api.init)(made, &init) })?;
        tracing::info!("XeSS: made for {:?} to {:?}, setting {setting}, marks {:#x}, in {} ms", kind.render, kind.output, init.marks, since.elapsed().as_millis());
        Ok(context)
    }

    /// What each setting takes for `output`: the best size, the least, the most.
    fn ranges(&self, output: [u32; 2]) -> Vec<(i32, [[u32; 2]; 3])> {
        let of = |setting: i32| {
            let [mut best, mut least, mut most] = [[0; 2]; 3];
            // SAFETY: places for the answers.
            let code = unsafe { (self.api.sizes)(self.made, &output, setting, &mut best, &mut least, &mut most) };
            (code >= 0).then_some((setting, [best, least, most]))
        };
        SETTINGS.into_iter().filter_map(of).collect()
    }

    pub(super) fn is_for(&self, kind: Kind) -> bool {
        self.kind == kind
    }

    /// Records a picture.
    ///
    /// # Safety
    /// `list` is open and ours, and what is named stays until the card is through with it.
    pub(super) unsafe fn record(&mut self, list: &ID3D12GraphicsCommandList7, picture: &Picture) -> Result<(), String> {
        let last = std::mem::take(&mut self.last);
        if self.vectors_scale != picture.vectors_scale {
            let [x, y] = picture.vectors_scale;
            // SAFETY: a context of the library's.
            well("it does not take the movements' scale", unsafe { (self.api.vectors_scale)(self.made, x, y) })?;
            self.vectors_scale = picture.vectors_scale;
        }
        let by = if picture.pre_exposure > 0.0 { 1.0 / picture.pre_exposure } else { 1.0 };
        if self.exposure_by != by {
            // SAFETY: as above.
            well("it does not take the exposure", unsafe { (self.api.exposure_by)(self.made, by) })?;
            self.exposure_by = by;
        }
        let raw = |t: Option<&ID3D12Resource>, wanted: bool| t.filter(|_| wanted).map_or(null_mut(), |t| t.as_raw());
        let told = Told {
            color: picture.color.as_raw(),
            vectors: picture.vectors.as_raw(),
            depth: picture.depth.as_raw(),
            exposure: raw(picture.exposure, self.kind.exposure),
            mask: raw(picture.mask, self.kind.mask),
            out: picture.out.as_raw(),
            jitter: picture.jitter.map(|j| j.clamp(-0.5, 0.5)),
            exposure_scale: 1.0,
            reset: u32::from(picture.reset || !last),
            render: self.kind.render,
            bases: [[0; 2]; 6],
            heap: null_mut(),
            heap_at: 0,
        };
        // SAFETY: by contract.
        well("the library refuses a picture", unsafe { (self.api.execute)(self.made, list.as_raw(), &told) })?;
        self.last = true;
        Ok(())
    }
}

#[cfg(test)]
#[path = "xess_scaled_tests.rs"]
mod tests;
