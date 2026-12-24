//! DLSS Frame Generation and Reflex through NVIDIA Streamline: the second
//! frame generation backend, ported from Darner (`darner-gpu::streamline`,
//! its Linux/NVIDIA fork "ultimate"), where it is the path that shows
//! generated frames under Proton.
//!
//! `DARNER_FG_BACKEND` picks the backend of DLSS frame generation:
//!
//! - `streamline` (the built-in default when its runtime is complete):
//!   Streamline's `sl.interposer.dll`
//!   and its plugins (`sl.dlss_g.dll`, `sl.reflex.dll`, `sl.pcl.dll`,
//!   `sl.common.dll`, `nvngx_dlssg.dll`) are loaded from a folder
//!   ([`dir`]) when the host device is made; the direct queue is made through
//!   Streamline's device proxy and the swap chain through its DXGI factory
//!   proxy, so the swap chain is Streamline's and DLSS-G generates and paces
//!   the frames itself at each of our presents. Every present is tagged with
//!   the copies of the frame's depth and motion vectors that
//!   [`crate::dlssfg`] takes at the title's upscaler dispatch, and with
//!   constants made from the same camera. Reflex's sleep and PCL markers
//!   ([`crate::reflex`]) go through Streamline (DLSS-G needs them).
//! - `ngx` (the default when Streamline is incomplete, on Windows and under
//!   Wine alike): darner's own path, NGX's frame generation
//!   evaluated by the layer and paced by its own thread ([`crate::dlssfg`]).
//!
//! `DARNER_STREAMLINE_DIR` names the folder; without it the first of
//! `<exe>\streamline`, `<exe>\dlss`, `DARNER_DLSS_PATH` and the folder
//! `darner get-dlss` filled (`crate::fetched`) that holds `sl.interposer.dll`. `DARNER_STREAMLINE_VERIFY=0` skips the
//! signature check of the interposer. `DARNER_STREAMLINE_LOG=<folder>`:
//! Streamline's own verbose log there. `DARNER_SL_BUFFERS` (2..8, default 4):
//! back buffers of the swap chain while Streamline owns it.
//!
//! How many frames are generated follows the layer's frame generation
//! setting (its menu: 2x to 6x), within what DLSS-G says this card gives.
//! Anything missing leaves our plain present as it was, with a warning.
//!
//! With MFG Unlocker asked for (`DARNER_MFG_UNLOCKER`), `DARNER_FG_BACKEND` not
//! set and Streamline's files found ([`find_runtime`]), `darner run` picks
//! this backend itself ([`prefer`]): the unlocker lets DLSS frame generation
//! through only once Streamline has started (`slInit`, `slSetD3DDevice`),
//! and refuses every creation on the `ngx` path (`0xBAD00001`).
//!
//! Without a complete Streamline runtime (or with `DARNER_FG_BACKEND=ngx`)
//! nothing of this module runs: [`init`] is not called, nothing is loaded,
//! and every hook in `crate::host`, `crate::dlssfg` and `crate::reflex` sees
//! it as off.

#![allow(clippy::not_unsafe_ptr_arg_deref)]

pub(crate) mod abi;

use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

const INTERPOSER: &str = "sl.interposer.dll";
/// The project id NGX is given (engine "custom", no NVIDIA application id).
const PROJECT_ID: &CStr = c"4e1b7a3c-52d9-4f60-8c2e-91a7d3b5f04c";
const ENGINE_VERSION: &CStr = c"darner 0.1";
/// Frame generation wants viewport 0.
const VIEWPORT_FG: u32 = 0;
/// `D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE`: the state of rest of
/// the input copies of `crate::dlssfg`.
const INPUT_STATE: u32 = 0x40;

macro_rules! once {
    ($level:ident, $($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::$level!($($arg)*));
    }};
}

/// Whether DLSS frame generation goes through Streamline.
///
/// Built-in default: when `DARNER_FG_BACKEND` is not set, Streamline is used
/// if its runtime is complete; otherwise Darner's NGX path. An explicit
/// `DARNER_FG_BACKEND=ngx` still selects NGX, and a missing Streamline
/// runtime falls back to NGX instead of leaving frame generation off.
pub fn backend_streamline() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let asked = std::env::var_os("DARNER_FG_BACKEND");
        let wanted = wants_streamline(asked.as_deref(), PREFERRED.load(Acquire));
        let available = find_runtime().is_ok();
        let on = wanted && available;
        if on {
            tracing::info!("frame generation: Streamline backend (built-in default or DARNER_FG_BACKEND=streamline)");
        } else if wanted {
            tracing::warn!("frame generation: Streamline runtime is incomplete; falling back to NGX");
        }
        on
    })
}

/// Whether the current settings and runtime would select Streamline.
/// Supersampling checks this before the device, without caching the result.
pub fn streamline_asked_now() -> bool {
    let asked = std::env::var_os("DARNER_FG_BACKEND");
    wants_streamline(asked.as_deref(), PREFERRED.load(Acquire)) && find_runtime().is_ok()
}

/// Unset, Streamline on Windows; under Wine (Proton) Darner's own NGX path stays the default,
/// as Streamline there is untried.
fn wants_streamline(value: Option<&std::ffi::OsStr>, preferred: bool) -> bool {
    (value.is_none() && !crate::host::on_wine() && !OWN_PREFERRED.load(Acquire)) || asks_streamline(value) || preferred
}

/// [`prefer_own`] was called.
static OWN_PREFERRED: AtomicBool = AtomicBool::new(false);

/// Picks Darner's own path where `DARNER_FG_BACKEND` names none: `darner run` does for the built-in
/// MFG unlocker on an RTX 40. That lifts the check `nvngx_dlssg.dll` makes of each evaluation's
/// `DLSSG.MultiFrameCount`; Streamline has a limit of its own, of what the card said before, and
/// refuses more than one generated frame ("invalid state") whatever the unlocker did. Call
/// before the host device is made.
pub fn prefer_own() {
    OWN_PREFERRED.store(true, Release);
}

/// `DARNER_FG_BACKEND` names Streamline (`streamline` or `sl`), as
/// [`darner_core::switch::word`] reads it.
fn asks_streamline(value: Option<&std::ffi::OsStr>) -> bool {
    let backends = ["ngx", "streamline", "sl"];
    let backend = darner_core::switch::word_in("DARNER_FG_BACKEND", value, &backends);
    matches!(backend, Some("streamline" | "sl"))
}

/// Whether Darner's own path was asked for by name (`DARNER_FG_BACKEND=ngx`, F1's pick too):
/// not where it runs because Streamline's files are missing.
pub(crate) fn own_path_picked() -> bool {
    static PICKED: OnceLock<bool> = OnceLock::new();
    *PICKED.get_or_init(|| names_own_path(std::env::var_os("DARNER_FG_BACKEND").as_deref()))
}

fn names_own_path(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v.to_string_lossy().trim().eq_ignore_ascii_case("ngx"))
}

/// [`prefer`] was called.
static PREFERRED: AtomicBool = AtomicBool::new(false);

/// Picks the Streamline backend without `DARNER_FG_BACKEND`: `darner run` does
/// when MFG Unlocker is asked for, the variable is not set and
/// [`find_runtime`] found Streamline (the unlocker lets DLSS frame
/// generation through only after Streamline's start). Call before the host
/// device is made; later it changes nothing.
pub fn prefer() {
    PREFERRED.store(true, Release);
}

struct Library(windows_sys::Win32::Foundation::HMODULE);

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: this owns the reference LoadLibraryExW took.
        unsafe { windows_sys::Win32::Foundation::FreeLibrary(self.0) };
    }
}

// SAFETY: a module handle.
unsafe impl Send for Library {}
// SAFETY: as above.
unsafe impl Sync for Library {}

struct Sl {
    _library: Library,
    init: abi::SlInit,
    is_feature_supported: abi::SlIsFeatureSupported,
    set_tag_for_frame: abi::SlSetTagForFrame,
    get_feature_requirements: abi::SlGetFeatureRequirements,
    get_feature_version: abi::SlGetFeatureVersion,
    upgrade_interface: abi::SlUpgradeInterface,
    set_constants: abi::SlSetConstants,
    get_native_interface: abi::SlGetNativeInterface,
    get_feature_function: abi::SlGetFeatureFunction,
    get_new_frame_token: abi::SlGetNewFrameToken,
    set_d3d_device: abi::SlSetD3DDevice,
}

static SL: OnceLock<Sl> = OnceLock::new();

#[derive(Default)]
struct Functions {
    dlssg_set_options: Option<abi::SlDlssgSetOptions>,
    dlssg_get_state: Option<abi::SlDlssgGetState>,
    reflex_set_options: Option<abi::SlReflexSetOptions>,
    reflex_sleep: Option<abi::SlReflexSleep>,
    pcl_set_marker: Option<abi::SlPclSetMarker>,
}

static FUNCTIONS: OnceLock<Functions> = OnceLock::new();
/// slInit said DLSS-G and Reflex are supported on this adapter.
static SUPPORTED: AtomicBool = AtomicBool::new(false);
/// The device was handed over and the functions found.
static FG_READY: AtomicBool = AtomicBool::new(false);
static REFLEX_READY: AtomicBool = AtomicBool::new(false);
/// Our swap chain is Streamline's proxy.
static SWAP_CHAIN_PROXIED: AtomicBool = AtomicBool::new(false);
/// Why Streamline is not in, for the menu's status.
static WHY_NOT: OnceLock<String> = OnceLock::new();
/// The card Streamline's support was checked on ([`default_adapter`]).
static CHECKED_ON: OnceLock<windows::Win32::Foundation::LUID> = OnceLock::new();

struct Proxies {
    _device: ID3D12Device,
    queue: ID3D12CommandQueue,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Proxies {}
// SAFETY: as above.
unsafe impl Sync for Proxies {}

static PROXIES: OnceLock<Proxies> = OnceLock::new();

/// Frame generation through Streamline can run: device and swap chain are
/// its proxies.
pub fn live() -> bool {
    FG_READY.load(Acquire) && SWAP_CHAIN_PROXIED.load(Acquire)
}

/// The device was handed to Streamline for frame generation (its swap chain
/// is made through it when the presenter is made).
pub(crate) fn ready() -> bool {
    FG_READY.load(Acquire)
}

/// Reflex goes through Streamline ([`crate::reflex`]).
pub(crate) fn reflex_ready() -> bool {
    REFLEX_READY.load(Acquire)
}

/// The back buffers of a swap chain Streamline owns.
pub(crate) fn buffers() -> u32 {
    static N: OnceLock<u32> = OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("DARNER_SL_BUFFERS").ok().and_then(|v| v.trim().parse::<u32>().ok()).filter(|n| (2..=8).contains(n)).unwrap_or(4)
    })
}

/// The folder Streamline is loaded from: `DARNER_STREAMLINE_DIR`, else the
/// first of the usual places that holds the interposer.
pub fn dir() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("DARNER_STREAMLINE_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    usual_dirs().into_iter().find(|d| d.join(INTERPOSER).is_file())
}

/// The usual places of Streamline's folder, in the order they are tried.
fn usual_dirs() -> Vec<PathBuf> {
    usual_dirs_from(
        std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).as_deref(),
        std::env::var_os("DARNER_DLSS_PATH").filter(|v| !v.is_empty()).map(PathBuf::from),
        crate::fetched::nvidia(),
    )
}

/// [`usual_dirs`] of `darner.exe`'s folder, `DARNER_DLSS_PATH`'s folder and the folder
/// `darner get-dlss` filled (given only once its fetch finished, `crate::fetched`). The
/// fetched folder is last: a folder of the player's own that holds the interposer is one
/// put there for Streamline, and wins.
fn usual_dirs_from(exe_dir: Option<&Path>, dlss_path: Option<PathBuf>, fetched: Option<PathBuf>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(exe_dir) = exe_dir {
        candidates.push(exe_dir.join("streamline"));
        candidates.push(exe_dir.join("dlss"));
    }
    candidates.extend(dlss_path);
    candidates.extend(fetched);
    candidates
}

#[cfg(test)]
#[test]
fn streamline_is_looked_for_beside_the_exe_then_in_the_model_folder_then_in_the_download() {
    let exe = Path::new(r"C:\Darner");
    let dirs = usual_dirs_from(Some(exe), Some(PathBuf::from(r"D:\dlss")), Some(PathBuf::from(r"E:\fetched")));
    assert_eq!(
        dirs,
        [exe.join("streamline"), exe.join("dlss"), PathBuf::from(r"D:\dlss"), PathBuf::from(r"E:\fetched")]
    );
    assert_eq!(usual_dirs_from(None, None, None), Vec::<PathBuf>::new());
}

/// What Streamline loads from its folder for frame generation, besides the
/// interposer: the plugins of the features [`init`] asks for.
const PLUGINS: [&str; 4] = ["sl.common.dll", "sl.dlss_g.dll", "sl.reflex.dll", "sl.pcl.dll"];

/// A file of Streamline's that is not there, and the folders it was looked
/// for in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingFile {
    pub file: &'static str,
    pub searched: Vec<PathBuf>,
}

/// The folder [`dir`] gives if the interposer and every plugin of frame
/// generation are in it, else the first file missing. Nothing is loaded or
/// verified here: [`init`] does both.
pub fn find_runtime() -> Result<PathBuf, MissingFile> {
    let Some(dir) = dir().filter(|d| d.join(INTERPOSER).is_file()) else {
        let searched = match std::env::var_os("DARNER_STREAMLINE_DIR").filter(|v| !v.is_empty()) {
            Some(v) => vec![PathBuf::from(v)],
            None => usual_dirs(),
        };
        return Err(MissingFile { file: INTERPOSER, searched });
    };
    match PLUGINS.iter().find(|file| !dir.join(file).is_file()) {
        Some(&file) => Err(MissingFile { file, searched: vec![dir] }),
        None => Ok(dir),
    }
}

/// Loads Streamline and asks for DLSS-G, Reflex and PCL; call once, before
/// the host device is made, and only with [`backend_streamline`] (the
/// caller checks; this checks again). Fails soft: logged, and the plain
/// present stays.
pub(crate) fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if !backend_streamline() {
            return;
        }
        match load_and_init() {
            Ok(()) => {}
            Err(why) => {
                tracing::warn!("Streamline frame generation (DARNER_FG_BACKEND=streamline): {why}; darner's own present stays");
                let _ = WHY_NOT.set(why);
            }
        }
    });
}

fn load_and_init() -> Result<(), String> {
    let dir = dir().ok_or_else(|| {
        format!("no {INTERPOSER} found (DARNER_STREAMLINE_DIR, <exe>\\streamline, <exe>\\dlss, DARNER_DLSS_PATH, the download of `darner get-dlss`)")
    })?;
    let path = std::path::absolute(dir.join(INTERPOSER)).map_err(|e| e.to_string())?;
    if !path.is_file() {
        return Err(format!("no {INTERPOSER} in {}", dir.display()));
    }
    if std::env::var("DARNER_STREAMLINE_VERIFY").is_ok_and(|v| v.trim() == "0") {
        tracing::warn!("Streamline: the interposer's signature is not checked (DARNER_STREAMLINE_VERIFY=0)");
    } else {
        verify_signature(&path)?;
    }
    let loaded = load(&path)?;
    let _ = SL.set(loaded);
    let sl = SL.get().ok_or("Streamline was loaded twice")?;
    let dlss_dir = crate::dlss::model_folder().map(PathBuf::from).filter(|d| d.is_dir());
    let search_dirs = plugin_search_paths(&dir, dlss_dir.as_deref());
    let wide_dirs: Vec<Vec<u16>> = search_dirs.iter().map(|p| wide(p)).collect();
    let paths: Vec<*const u16> = wide_dirs.iter().map(|w| w.as_ptr()).collect();
    let log_dir = std::env::var_os("DARNER_STREAMLINE_LOG").filter(|v| !v.is_empty() && v != "0").map(PathBuf::from);
    let log_wide = log_dir.as_deref().map(wide);
    let features = [abi::FEATURE_DLSS_G, abi::FEATURE_REFLEX, abi::FEATURE_PCL];
    let preferences = abi::Preferences {
        base: abi::BaseStructure::new(abi::PREFERENCES, 1),
        show_console: false,
        log_level: if log_dir.is_some() { abi::LOG_VERBOSE } else { abi::LOG_DEFAULT },
        paths_to_plugins: paths.as_ptr(),
        num_paths_to_plugins: paths.len() as u32,
        path_to_logs_and_data: log_wide.as_ref().map_or(std::ptr::null(), |w| w.as_ptr()),
        allocate_callback: std::ptr::null(),
        release_callback: std::ptr::null(),
        log_message_callback: Some(log_message),
        // No downloads (OTA): only what is in the folder runs.
        flags: abi::DISABLE_CL_STATE_TRACKING
            | abi::DISABLE_DEBUG_TEXT
            | abi::USE_MANUAL_HOOKING
            | abi::USE_DXGI_FACTORY_PROXY
            | abi::USE_FRAME_BASED_RESOURCE_TAGGING,
        features_to_load: features.as_ptr(),
        num_features_to_load: features.len() as u32,
        application_id: 0,
        engine: abi::ENGINE_CUSTOM,
        engine_version: ENGINE_VERSION.as_ptr(),
        project_id: PROJECT_ID.as_ptr(),
        render_api: abi::RENDER_API_D3D12,
    };
    // SAFETY: a filled preferences structure; the library copies what it keeps.
    let code = unsafe { (sl.init)(&preferences, abi::SDK_VERSION) };
    if code != 0 {
        return Err(format!("slInit failed: {} ({code})", abi::result_name(code)));
    }
    let adapter = default_adapter();
    let luid = adapter.as_ref().map(|a| a.1);
    if let Some(luid) = luid {
        let _ = CHECKED_ON.set(luid);
    }
    let supported = |feature: u32, name: &str| -> bool {
        let Some(luid) = luid else { return false };
        let info = abi::AdapterInfo {
            base: abi::BaseStructure::new(abi::ADAPTER_INFO, 1),
            device_luid: std::ptr::from_ref(&luid).cast(),
            device_luid_size: size_of_val(&luid) as u32,
            vk_physical_device: std::ptr::null_mut(),
        };
        // SAFETY: an adapter description that lives through the call.
        let code = unsafe { (sl.is_feature_supported)(feature, &info) };
        let needs = requirements(sl, feature);
        if code == abi::RESULT_OK {
            tracing::info!(requirements = needs, "Streamline: {name} is supported on this GPU");
            true
        } else {
            tracing::warn!(requirements = needs, "Streamline: {name} is not supported here: {} ({code})", abi::result_name(code));
            false
        }
    };
    let framegen = supported(abi::FEATURE_DLSS_G, "DLSS Frame Generation");
    let reflex = supported(abi::FEATURE_REFLEX, "Reflex");
    tracing::info!(
        library = %path.display(),
        adapter = adapter.as_ref().map_or("?", |a| a.0.as_str()),
        framegen,
        reflex,
        "Streamline loaded (manual hooking, no downloads)"
    );
    if !(framegen && reflex) {
        return Err("DLSS Frame Generation or Reflex is not supported on this adapter (see above)".into());
    }
    SUPPORTED.store(true, Release);
    Ok(())
}

fn requirements(sl: &Sl, feature: u32) -> String {
    // SAFETY: plain data; pointers null, counts zero.
    let mut r: abi::FeatureRequirements = unsafe { std::mem::zeroed() };
    r.base = abi::BaseStructure::new(abi::FEATURE_REQUIREMENTS, 2);
    // SAFETY: a structure to fill.
    if unsafe { (sl.get_feature_requirements)(feature, &mut r) } != 0 {
        return "?".into();
    }
    format!(
        "OS {} (needs {}), driver {} (needs {}){}{}",
        r.os_version_detected,
        r.os_version_required,
        r.driver_version_detected,
        r.driver_version_required,
        if r.flags & abi::REQUIRES_HARDWARE_SCHEDULING != 0 { ", hardware GPU scheduling" } else { "" },
        if r.flags & abi::REQUIRES_VSYNC_OFF != 0 { ", v-sync off" } else { "" },
    )
}

/// The card the host device is made on first (`host::create_host_device`,
/// #852): the first hardware card of DXGI's high-performance order, else
/// DXGI's first card. On a hybrid laptop DXGI's first card is often the
/// integrated GPU, which Streamline was asked about before (#617).
fn default_adapter() -> Option<(String, windows::Win32::Foundation::LUID)> {
    // SAFETY: plain factory and adapter queries.
    unsafe {
        let mut listed = Vec::new();
        if let Ok(factory) = CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0)) {
            // As in create_host_device: the order ends at the first error.
            while let Ok(adapter) = factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                listed.len() as u32,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            ) {
                listed.push(adapter.GetDesc1().ok());
            }
        }
        let desc = match first_tried(&listed) {
            // A card without a description is tried there too; it has no
            // LUID to check here.
            Some(at) => listed[at]?,
            None => CreateDXGIFactory1::<IDXGIFactory1>()
                .ok()?
                .EnumAdapters1(0)
                .ok()?
                .GetDesc1()
                .ok()?,
        };
        let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
        Some((String::from_utf16_lossy(&desc.Description[..len]), desc.AdapterLuid))
    }
}

/// The place of the first card of `listed` that `create_host_device` tries:
/// not a software adapter (a card without a description is tried too).
fn first_tried(listed: &[Option<DXGI_ADAPTER_DESC1>]) -> Option<usize> {
    listed.iter().position(|desc| {
        desc.is_none_or(|desc| desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) == 0)
    })
}

unsafe extern "C" fn log_message(kind: u32, message: *const c_char) {
    if message.is_null() {
        return;
    }
    // SAFETY: a NUL-terminated message for the call.
    let text = unsafe { CStr::from_ptr(message) }.to_string_lossy();
    let text = text.trim_end();
    // (Every plugin in the folder that was not asked for says so.)
    if text.contains("since it is was not requested by the host") {
        return;
    }
    static SAID: AtomicU64 = AtomicU64::new(0);
    match kind {
        abi::LOG_ERROR | abi::LOG_WARN => {
            // A bound: Streamline repeats itself every frame when unhappy.
            let n = SAID.fetch_add(1, Relaxed);
            if n < 200 || n.is_multiple_of(1000) {
                if kind == abi::LOG_ERROR {
                    tracing::error!(target: "streamline", "{text}");
                } else {
                    tracing::warn!(target: "streamline", "{text}");
                }
            }
        }
        _ => tracing::debug!(target: "streamline", "{text}"),
    }
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// Plugin and NGX feature search folders passed to `slInit`: Streamline's own
/// folder always comes first (so Streamline loads its plugins from there),
/// followed by the DLSS model folder (`DARNER_DLSS_PATH` / `<exe>\dlss`) when
/// distinct. Streamline's `sl.common` forwards all `paths_to_plugins` entries
/// to `NVSDK_NGX_FeatureCommonInfo::PathListInfo` on `slSetD3DDevice`, so
/// omitting the DLSS folder causes darner's subsequent NGX DLSS Super Resolution
/// init to fail with `0xBAD00004` (`FeatureNotFound`) unless `nvngx_dlss.dll`
/// is duplicated into `<exe>\streamline` (issue #1080).
fn plugin_search_paths(streamline_dir: &Path, dlss_dir: Option<&Path>) -> Vec<PathBuf> {
    let primary = std::path::absolute(streamline_dir).unwrap_or_else(|_| streamline_dir.to_path_buf());
    let mut dirs = vec![primary.clone()];
    if let Some(dlss) = dlss_dir {
        let secondary = std::path::absolute(dlss).unwrap_or_else(|_| dlss.to_path_buf());
        if !same_path(&primary, &secondary) {
            dirs.push(secondary);
        }
    }
    dirs
}

fn same_path(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        return ca == cb;
    }
    let norm = |p: &Path| {
        p.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

/// The interposer is NVIDIA's, by its Authenticode signature.
fn verify_signature(path: &Path) -> Result<(), String> {
    use windows_sys::Win32::Security::WinTrust::*;
    let file = wide(path);
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: file.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: filled structures that live through both calls.
    let code = unsafe { WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast()) };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: as above; closes the state the first call opened.
    unsafe { WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast()) };
    if code == 0 {
        Ok(())
    } else {
        Err(format!(
            "{} is not validly signed ({:#x}; DARNER_STREAMLINE_VERIFY=0 skips the check)",
            path.display(),
            code as u32
        ))
    }
}

fn load(path: &Path) -> Result<Sl, String> {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    let file = wide(path);
    // Its own folder and System32 only, never the current folder.
    // SAFETY: a NUL-terminated full path.
    let module =
        unsafe { LoadLibraryExW(file.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return Err(format!("{INTERPOSER} did not load ({})", std::io::Error::last_os_error()));
    }
    let library = Library(module);
    let find = |name: &CStr| {
        // SAFETY: a loaded module and a NUL-terminated name.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }
            .map(|f| f as *const c_void)
            .ok_or_else(|| format!("{INTERPOSER} has no {}", name.to_string_lossy()))
    };
    macro_rules! get {
        ($name:literal, $t:ty) => {
            // SAFETY: the export of that name has the header's signature.
            unsafe { std::mem::transmute::<*const c_void, $t>(find($name)?) }
        };
    }
    Ok(Sl {
        init: get!(c"slInit", abi::SlInit),
        is_feature_supported: get!(c"slIsFeatureSupported", abi::SlIsFeatureSupported),
        set_tag_for_frame: get!(c"slSetTagForFrame", abi::SlSetTagForFrame),
        get_feature_requirements: get!(c"slGetFeatureRequirements", abi::SlGetFeatureRequirements),
        get_feature_version: get!(c"slGetFeatureVersion", abi::SlGetFeatureVersion),
        upgrade_interface: get!(c"slUpgradeInterface", abi::SlUpgradeInterface),
        set_constants: get!(c"slSetConstants", abi::SlSetConstants),
        get_native_interface: get!(c"slGetNativeInterface", abi::SlGetNativeInterface),
        get_feature_function: get!(c"slGetFeatureFunction", abi::SlGetFeatureFunction),
        get_new_frame_token: get!(c"slGetNewFrameToken", abi::SlGetNewFrameToken),
        set_d3d_device: get!(c"slSetD3DDevice", abi::SlSetD3DDevice),
        _library: library,
    })
}

fn log_version(sl: &Sl, feature: u32, name: &str) {
    let mut version = abi::FeatureVersion {
        base: abi::BaseStructure::new(abi::FEATURE_VERSION, 1),
        version_sl: abi::Version::default(),
        version_ngx: abi::Version::default(),
    };
    // SAFETY: a structure to fill.
    let code = unsafe { (sl.get_feature_version)(feature, &mut version) };
    if code == 0 {
        tracing::info!(streamline = %version.version_sl, ngx = %version.version_ngx, "Streamline: {name} loaded");
    }
}

/// Why Streamline stays out: the host device was made on another card than
/// its support was checked on (that card could not make the device the
/// layer needs, and `create_host_device` went on to the next one).
fn another_card(
    checked: Option<windows::Win32::Foundation::LUID>,
    made: windows::Win32::Foundation::LUID,
) -> Option<String> {
    let checked = checked?;
    (checked != made)
        .then(|| "the device was made on a different card from the one checked".to_owned())
}

#[cfg(test)]
mod card_tests {
    use super::{another_card, first_tried};
    use windows::Win32::Foundation::LUID;
    use windows::Win32::Graphics::Dxgi::{DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE};

    fn luid(low: u32) -> LUID {
        LUID {
            LowPart: low,
            HighPart: 0,
        }
    }

    fn card(low: u32, software: bool) -> DXGI_ADAPTER_DESC1 {
        DXGI_ADAPTER_DESC1 {
            AdapterLuid: luid(low),
            Flags: if software {
                DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32
            } else {
                0
            },
            ..Default::default()
        }
    }

    /// #617: checked on the integrated GPU, device made on the dedicated one.
    #[test]
    fn streamline_stays_out_when_the_device_is_on_another_card() {
        assert_eq!(another_card(Some(luid(1)), luid(1)), None);
        assert_eq!(another_card(None, luid(1)), None);
        assert!(
            another_card(Some(luid(2)), luid(1)).is_some_and(|why| why.contains("different card"))
        );
    }

    #[test]
    fn the_first_hardware_card_of_the_order_is_checked() {
        let order = [
            Some(card(9, true)),
            Some(card(1, false)),
            Some(card(2, false)),
        ];
        assert_eq!(first_tried(&order), Some(1));
        // A card without a description is tried, as create_host_device does.
        assert_eq!(first_tried(&[Some(card(9, true)), None]), Some(1));
        assert_eq!(first_tried(&[Some(card(9, true))]), None);
        assert_eq!(first_tried(&[]), None);
    }
}

/// The host device is made: it is handed to Streamline, and the direct
/// queue is made through Streamline's device proxy. The native queue behind
/// that proxy is returned for the host's own submissions (the swap chain is
/// made on the proxy, [`swap_chain_factory`]); `None`: the host makes its
/// queue as before.
pub(crate) fn device_made(device: &ID3D12Device) -> Option<ID3D12CommandQueue> {
    if !SUPPORTED.load(Acquire) {
        return None;
    }
    // SAFETY: a plain query of the device.
    let made = unsafe { device.GetAdapterLuid() };
    if let Some(why) = another_card(CHECKED_ON.get().copied(), made) {
        SUPPORTED.store(false, Release);
        tracing::warn!("Streamline frame generation: {why}; darner's own present stays");
        let _ = WHY_NOT.set(why);
        return None;
    }
    let sl = SL.get()?;
    // SAFETY: the native device.
    let code = unsafe { (sl.set_d3d_device)(device.as_raw()) };
    if code != 0 {
        tracing::warn!("Streamline: slSetD3DDevice failed: {} ({code}); frame generation through it stays off", abi::result_name(code));
        return None;
    }
    let function = |feature: u32, name: &CStr| -> Option<*mut c_void> {
        let mut f = std::ptr::null_mut();
        // SAFETY: a NUL-terminated name and an out pointer.
        let code = unsafe { (sl.get_feature_function)(feature, name.as_ptr(), &mut f) };
        if code != 0 || f.is_null() {
            tracing::warn!("Streamline: no {} ({}, {code})", name.to_string_lossy(), abi::result_name(code));
            return None;
        }
        Some(f)
    };
    macro_rules! f {
        ($feature:expr, $name:literal, $t:ty) => {
            // SAFETY: the function of that name has the header's signature.
            function($feature, $name).map(|f| unsafe { std::mem::transmute::<*mut c_void, $t>(f) })
        };
    }
    let functions = Functions {
        dlssg_set_options: f!(abi::FEATURE_DLSS_G, c"slDLSSGSetOptions", abi::SlDlssgSetOptions),
        dlssg_get_state: f!(abi::FEATURE_DLSS_G, c"slDLSSGGetState", abi::SlDlssgGetState),
        reflex_set_options: f!(abi::FEATURE_REFLEX, c"slReflexSetOptions", abi::SlReflexSetOptions),
        reflex_sleep: f!(abi::FEATURE_REFLEX, c"slReflexSleep", abi::SlReflexSleep),
        pcl_set_marker: f!(abi::FEATURE_PCL, c"slPCLSetMarker", abi::SlPclSetMarker),
    };
    log_version(sl, abi::FEATURE_DLSS_G, "DLSS Frame Generation");
    log_version(sl, abi::FEATURE_REFLEX, "Reflex");
    let reflex = functions.reflex_set_options.is_some() && functions.reflex_sleep.is_some() && functions.pcl_set_marker.is_some();
    let have = reflex && functions.dlssg_set_options.is_some() && functions.dlssg_get_state.is_some();
    let _ = FUNCTIONS.set(functions);
    REFLEX_READY.store(reflex, Release);
    let queue = if have { proxied_queue(sl, device) } else { None };
    FG_READY.store(queue.is_some(), Release);
    if queue.is_none() {
        tracing::warn!("Streamline: DLSS Frame Generation stays off: the device hand-over did not complete");
    }
    queue
}

fn proxied_queue(sl: &Sl, device: &ID3D12Device) -> Option<ID3D12CommandQueue> {
    let mut raw = device.as_raw();
    // SAFETY: an owned reference of ours; on success `raw` is a new proxy
    // that holds its own reference to the device.
    let code = unsafe { (sl.upgrade_interface)(&mut raw) };
    if code != 0 || raw.is_null() || raw == device.as_raw() {
        tracing::warn!("Streamline: the device was not upgraded: {} ({code})", abi::result_name(code));
        return None;
    }
    // SAFETY: the proxy's one reference, now ours.
    let proxy_device = unsafe { ID3D12Device::from_raw(raw) };
    let desc = D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() };
    // SAFETY: plain queue creation through the proxy.
    let proxy_queue: ID3D12CommandQueue = match unsafe { proxy_device.CreateCommandQueue(&desc) } {
        Ok(q) => q,
        Err(e) => {
            tracing::warn!(error = %e, "Streamline: no queue from the device proxy");
            return None;
        }
    };
    let mut native = std::ptr::null_mut();
    // SAFETY: a proxy queue; the native one comes back with a reference.
    let code = unsafe { (sl.get_native_interface)(proxy_queue.as_raw(), &mut native) };
    if code != 0 || native.is_null() {
        tracing::warn!("Streamline: no native queue behind the proxy: {} ({code})", abi::result_name(code));
        return None;
    }
    // SAFETY: the reference slGetNativeInterface added.
    let native = unsafe { ID3D12CommandQueue::from_raw(native) };
    tracing::info!("Streamline: the direct queue was made through the device proxy (frame generation)");
    let _ = PROXIES.set(Proxies { _device: proxy_device, queue: proxy_queue });
    Some(native)
}

/// Streamline's proxy of `factory` and its proxy of the direct queue, for
/// the swap chain; `None` where frame generation through it is not ready.
pub(crate) fn swap_chain_factory(factory: &IDXGIFactory2) -> Option<(IDXGIFactory2, ID3D12CommandQueue)> {
    if !FG_READY.load(Acquire) {
        return None;
    }
    let sl = SL.get()?;
    let queue = PROXIES.get()?.queue.clone();
    let mut raw = factory.as_raw();
    // SAFETY: as for the device: a new proxy with its own reference.
    let code = unsafe { (sl.upgrade_interface)(&mut raw) };
    if code != 0 || raw.is_null() || raw == factory.as_raw() {
        tracing::warn!("Streamline: the DXGI factory was not upgraded: {} ({code})", abi::result_name(code));
        FG_READY.store(false, Release);
        return None;
    }
    // SAFETY: the proxy's reference, now ours.
    Some((unsafe { IDXGIFactory2::from_raw(raw) }, queue))
}

pub(crate) fn swap_chain_made(proxied: bool, error: Option<&windows::core::Error>) {
    SWAP_CHAIN_PROXIED.store(proxied, Release);
    if proxied {
        tracing::info!(buffers = buffers(), "Streamline: our swap chain is Streamline's proxy; DLSS Frame Generation runs on its presents");
    } else {
        FG_READY.store(false, Release);
        tracing::warn!(
            error = error.map(|e| e.to_string()).unwrap_or_default(),
            "Streamline: the swap chain could not be made through the proxy; made as before, frame generation off"
        );
    }
}

fn frame_token(sl: &Sl, index: u32) -> Option<*mut abi::FrameToken> {
    let mut token = std::ptr::null_mut();
    // SAFETY: an out pointer and an index.
    let code = unsafe { (sl.get_new_frame_token)(&mut token, &index) };
    (code == 0 && !token.is_null()).then_some(token)
}

/// Frame numbers given to Streamline are 32-bit and never 0.
fn index(frame: u64) -> u32 {
    (frame as u32).max(1)
}

// Reflex through Streamline, for `crate::reflex` (same frame numbers, same
// marker kinds: SL's PCL markers are NVAPI's).

/// `slReflexSetOptions`: 0 off, 1 low latency, 2 with boost. The SL result.
pub(crate) fn reflex_set(mode: u32) -> i32 {
    let Some(set) = FUNCTIONS.get().and_then(|f| f.reflex_set_options) else { return -1 };
    let options = abi::ReflexOptions {
        base: abi::BaseStructure::new(abi::REFLEX_OPTIONS, 1),
        mode,
        frame_limit_us: 0,
        use_markers_to_optimize: false,
        virtual_key: 0,
        id_thread: 0,
    };
    // SAFETY: filled options.
    unsafe { set(&options) }
}

/// `slReflexSleep` for frame `frame`.
pub(crate) fn reflex_sleep(frame: u64) -> i32 {
    let (Some(sl), Some(sleep)) = (SL.get(), FUNCTIONS.get().and_then(|f| f.reflex_sleep)) else { return -1 };
    let Some(token) = frame_token(sl, index(frame)) else { return -1 };
    // SAFETY: a live frame token.
    unsafe { sleep(token) }
}

/// `slPCLSetMarker` of `kind` (NVAPI's numbering) for frame `frame`.
pub(crate) fn pcl_marker(frame: u64, kind: u32) -> i32 {
    let (Some(sl), Some(marker)) = (SL.get(), FUNCTIONS.get().and_then(|f| f.pcl_set_marker)) else { return -1 };
    let Some(token) = frame_token(sl, index(frame)) else { return -1 };
    // SAFETY: a live frame token.
    unsafe { marker(kind, token) }
}

// Frame generation at the present.

/// Holds Streamline frame generation off while another window owns foreground focus,
/// requiring two consecutive foreground presents before re-arming so Alt-Tab transitions
/// cannot flicker or chatter. Retains DLSS-G allocations across in-game menus, and allows
/// Streamline to reclaim them on a background pause after a prior `RESULT_WARN_OUT_OF_VRAM`.
#[derive(Default)]
struct FocusGate {
    held: bool,
    returning: bool,
    pressure: bool,
}

impl FocusGate {
    fn update(&mut self, foreground: bool) -> bool {
        if !foreground {
            self.held = true;
            self.returning = false;
        } else if self.held {
            self.held = !self.returning;
            self.returning = self.held;
        }
        self.held
    }

    fn retain(&self, enabling: bool) -> bool {
        enabling || !self.held || !self.pressure
    }
}

pub(crate) fn process_has_foreground() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    if crate::host::on_wine() {
        return true;
    }
    let mut pid = 0u32;
    // SAFETY: queries only the foreground window's owning process id into a live stack u32.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid == std::process::id()
}

#[derive(Default)]
struct State {
    focus: FocusGate,
    /// True while Streamline holds DLSS-G allocations (active or retained across an off switch).
    retained: bool,
    /// Frame generation on, and the frames generated to each it was asked.
    on: bool,
    generated: u32,
    /// The most the card generates natively, as DLSS-G reported (0 not asked yet).
    native_most: u32,
    /// The most the card generates, within DLSS-G and MFG unlocker limits (0 not asked yet).
    most: u32,
    /// True after `slDLSSGSetOptions` stepped down from a rejected higher count.
    stepped_down: bool,
    /// What the last presents tagged, an entry each ([`keep_last`]): the input copies, and
    /// Frame Warp's field where there was one.
    kept: Vec<Box<dyn std::any::Any + Send>>,
    /// Render, motion-vector and output sizes of the last usable present.
    previous_sizes: Option<[[u32; 2]; 3]>,
    /// Frame Warp's distortion field was tagged at the last present.
    field_tagged: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static FG_PER: AtomicU32 = AtomicU32::new(1);
static FG_STATUS: AtomicU32 = AtomicU32::new(0);
static TAGGED: AtomicU64 = AtomicU64::new(0);
static UNTAGGED: AtomicU64 = AtomicU64::new(0);
static SHOWN: AtomicU64 = AtomicU64::new(0);
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// Before the present of frame `frame` (its Reflex number) of a picture of
/// `size` (the back buffer's): the frame's constants and tags, and frame
/// generation switched as the layer's setting asks. Call only on a swap
/// chain that is Streamline's ([`live`]).
pub(crate) fn before_present(frame: u64, size: [u32; 2]) {
    if !live() {
        return;
    }
    let (Some(sl), Some(functions)) = (SL.get(), FUNCTIONS.get()) else { return };
    PRESENTS.fetch_add(1, Relaxed);
    // Held off while backgrounded, for a movie, or by the idle power saver.
    let requested = crate::dlssfg::asked_count();
    let front = requested == 0 || process_has_foreground();
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = state.get_or_insert_with(State::default);
    let was_held = state.focus.held;
    let held = state.focus.update(front);
    if held != was_held {
        tracing::info!(held, pressure = state.focus.pressure, "Streamline: focus guard");
    }
    let wanted = if held || crate::moviegate::held_now() || crate::pauseidle::active() { 0 } else { requested };
    let inputs = crate::dlssfg::for_streamline(wanted != 0 && frame != 0);
    let previous_sizes = state.previous_sizes.take();
    if frame == 0 {
        // Reflex is not active: no frame number, no markers, no generation.
        if wanted != 0 {
            once!(warn, "Streamline: a present without a Reflex frame number (Reflex refused?): frame generation needs Reflex");
        }
        switch(functions, state, false, [wanted, requested], size);
        return;
    }
    let Some(token) = frame_token(sl, index(frame)) else {
        once!(warn, frame, "Streamline: no frame token");
        switch(functions, state, false, [wanted, requested], size);
        return;
    };
    let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
    // Frame Warp's distortion field of this picture's turn (`crate::dlss::framewarp`), if it
    // was warped.
    let field = crate::dlss::framewarp::streamline_field();
    let sizes = inputs.as_ref().map(|f| [f.render, f.vectors_size, size]);
    let tagged = inputs.as_ref().is_some_and(|f| {
        let constants = f.constants(previous_sizes != sizes);
        // SAFETY: constants for this frame and viewport.
        let code = unsafe { (sl.set_constants)(&constants, token, &viewport) };
        if code != 0 {
            once!(warn, "Streamline: slSetConstants: {} ({code})", abi::result_name(code));
            return false;
        }
        let mut depth = abi::Resource::texture(f.depth.as_raw(), INPUT_STATE);
        let mut vectors = abi::Resource::texture(f.vectors.as_raw(), INPUT_STATE);
        let mut warp = field.as_ref().map(|(texture, _)| abi::Resource::texture(texture.as_raw(), FIELD_STATE));
        let mut tags = vec![
            abi::ResourceTag::new(&mut depth, abi::BUFFER_DEPTH, abi::VALID_UNTIL_PRESENT, abi::Extent::sized(f.render)),
            abi::ResourceTag::new(&mut vectors, abi::BUFFER_MOTION_VECTORS, abi::VALID_UNTIL_PRESENT, abi::Extent::sized(f.vectors_size)),
        ];
        // The field of a warped picture; a null tag clears the last one.
        if let Some(tag) = field_tag(warp.as_mut(), field.as_ref().map(|f| f.1), state.field_tagged, size) {
            tags.push(tag);
        }
        // SAFETY: tags of live textures of ours in their state of rest;
        // the lists that wrote them were submitted before this present.
        let code = unsafe { (sl.set_tag_for_frame)(token, &viewport, tags.as_ptr(), tags.len() as u32, std::ptr::null_mut()) };
        if code != 0 {
            once!(warn, "Streamline: slSetTagForFrame: {} ({code})", abi::result_name(code));
            return false;
        }
        if warp.is_some() {
            once!(info, "Streamline: the first frame with Frame Warp's distortion field tagged");
        }
        once!(
            info,
            render = ?f.render,
            motion_vectors = ?f.vectors_size,
            back_buffer = ?size,
            camera = f.has_camera(),
            near = constants.camera_near,
            far = constants.camera_far,
            fov = constants.camera_fov,
            depth_inverted = constants.depth_inverted,
            jitter = ?constants.jitter_offset,
            mvec_scale = ?constants.mvec_scale,
            "Streamline: the first frame with depth and motion vectors tagged"
        );
        true
    });
    if !tagged && state.on {
        // A menu, load or rejected input invalidates the previous tags.
        let tags = [abi::BUFFER_DEPTH, abi::BUFFER_MOTION_VECTORS, abi::BUFFER_BIDIRECTIONAL_DISTORTION_FIELD]
            .map(|kind| abi::ResourceTag::new(std::ptr::null_mut(), kind, abi::VALID_UNTIL_PRESENT, abi::Extent::sized(size)));
        // SAFETY: null tags.
        unsafe { (sl.set_tag_for_frame)(token, &viewport, tags.as_ptr(), tags.len() as u32, std::ptr::null_mut()) };
    }
    if tagged { &TAGGED } else { &UNTAGGED }.fetch_add(1, Relaxed);
    state.field_tagged = tagged && field.is_some();
    // Held past the present Streamline may read them at.
    if field.is_some() || inputs.is_some() {
        keep_last(&mut state.kept, Box::new((field, inputs.map(|f| f.keep))));
    }
    switch(functions, state, tagged, [wanted, requested], size);
    if tagged && state.on {
        state.previous_sizes = sizes;
    }
}

/// The presents whose tagged textures are kept.
const KEPT_PRESENTS: usize = 4;

/// Keeps `present`, what one present tagged, and lets go of what is older than the last
/// [`KEPT_PRESENTS`]: by presents, however many textures each tagged.
fn keep_last<T>(kept: &mut Vec<T>, present: T) {
    kept.push(present);
    let over = kept.len().saturating_sub(KEPT_PRESENTS);
    kept.drain(..over);
}

/// The state Frame Warp's distortion field rests in (`crate::dlss::framewarp::field::REST`).
const FIELD_STATE: u32 = crate::dlss::framewarp::field::REST.0 as u32;

/// The tag of Frame Warp's distortion field for a present: `resource` (of `field_size`) where
/// the picture was warped, a null tag where the last present had one and this has none (a
/// field is never left over from an earlier turn), else none. A null tag covers `size`.
fn field_tag(resource: Option<&mut abi::Resource>, field_size: Option<[u32; 2]>, tagged_last: bool, size: [u32; 2]) -> Option<abi::ResourceTag> {
    let kind = abi::BUFFER_BIDIRECTIONAL_DISTORTION_FIELD;
    match (resource, field_size) {
        (Some(resource), Some(field_size)) => {
            Some(abi::ResourceTag::new(resource, kind, abi::VALID_UNTIL_PRESENT, abi::Extent::sized(field_size)))
        }
        _ if tagged_last => Some(abi::ResourceTag::new(std::ptr::null_mut(), kind, abi::VALID_UNTIL_PRESENT, abi::Extent::sized(size))),
        _ => None,
    }
}

/// Switches frame generation. `wanted` is what this present may have (none while it is held
/// off), `requested` what the setting asks.
fn switch(functions: &Functions, state: &mut State, on: bool, [wanted, requested]: [u32; 2], size: [u32; 2]) {
    let Some(set_options) = functions.dlssg_set_options else { return };
    let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
    let on = on && wanted != 0;
    if on && state.native_most == 0 {
        crate::mfg::try_unlock_loaded_providers();
        let mut options = abi::DlssgOptions::new(abi::DLSSG_ON);
        options.num_back_buffers = buffers();
        options.color_width = size[0];
        options.color_height = size[1];
        // Ask for the estimate of the memory DLSS-G will take (logged once; nothing else changes).
        options.flags = abi::DLSSG_REQUEST_VRAM_ESTIMATE;
        let mut s = abi::DlssgState::default();
        // SAFETY: a structure to fill, options informing the estimate.
        let code = functions.dlssg_get_state.map_or(-1, |get| unsafe { get(&viewport, &mut s, &options) });
        crate::mfg::try_unlock_loaded_providers();
        let native_most = if code == 0 { s.num_frames_to_generate_max.clamp(1, 5) } else { 1 };
        state.native_most = native_most;
        state.most = crate::mfg::effective_max_generated(native_most).clamp(1, 5);
        tracing::info!(most = state.most, native_most, code, "Streamline: DLSS Frame Generation: most frames generated to each on this card");
        tracing::info!(
            estimated_vram_mb = s.estimated_vram_usage_in_bytes >> 20,
            width = size[0],
            height = size[1],
            "Streamline: DLSS Frame Generation: memory estimate (0 when the runtime gave none)"
        );
    } else if on && state.native_most != 0 && !state.stepped_down {
        let refreshed = crate::mfg::effective_max_generated(state.native_most).clamp(1, 5);
        if refreshed != state.most {
            state.most = refreshed;
        }
    }
    let generated = if on { wanted.min(state.most.max(1)) } else { 0 };
    // Retain allocations across normal menus; after a VRAM warning, let Streamline
    // reclaim them on a background off transition (even if already off from a menu).
    // Turned off by the player (none asked), it keeps nothing; held off for a movie, a pause
    // or the background, the setting still asks.
    let retain = state.focus.retain(on) && (on || requested != 0);
    let release_now = !on && !retain && state.retained;
    if on == state.on && generated == state.generated && !release_now {
        return;
    }
    if on {
        crate::mfg::try_unlock_loaded_providers();
    }
    let try_set = |enable: bool, gen_count: u32| -> i32 {
        let mut options = abi::DlssgOptions::new(if enable { abi::DLSSG_ON } else { abi::DLSSG_OFF });
        options.num_frames_to_generate = gen_count.max(1);
        options.flags = if retain { abi::DLSSG_RETAIN_RESOURCES_WHEN_OFF } else { 0 };
        options.num_back_buffers = buffers();
        options.color_width = size[0];
        options.color_height = size[1];
        options.on_error_callback = Some(present_error);
        // SAFETY: filled options for viewport 0, on the presenting thread.
        unsafe { set_options(&viewport, &options) }
    };
    let was_on = state.on;
    let code = try_set(on, generated);
    if !on && !retain {
        // Asked once, whatever the answer: not again at every present.
        state.retained = false;
    }
    if !on && !retain && code == abi::RESULT_OK {
        state.focus.pressure = false;
        tracing::info!("Streamline: DLSS Frame Generation off without keeping its memory (turned off, or in the background after a memory warning)");
    }
    state.focus.pressure |= code == abi::RESULT_WARN_OUT_OF_VRAM;
    tracing::info!(on, times = if on { generated + 1 } else { 1 }, code, result = abi::result_name(code), "Streamline: DLSS Frame Generation switched");
    if code == abi::RESULT_OK || code == abi::RESULT_WARN_OUT_OF_VRAM {
        if on && !was_on {
            crate::mfg::try_unlock_loaded_providers();
        }
        state.on = on;
        state.generated = generated;
        if on || retain {
            state.retained = true;
        }
        if on && !crate::mfg::gate_patched() {
            crate::mfg::try_unlock_loaded_providers();
            let unlocked = crate::mfg::effective_max_generated(state.native_most.max(1)).clamp(1, 5);
            if unlocked > state.most {
                state.most = unlocked;
                tracing::info!(most = state.most, "Streamline: DLSS Frame Generation: Ada MFG gate unlocked after provider load");
            }
        }
        if !on {
            FG_PER.store(1, Relaxed);
        }
        return;
    }
    if on && generated > 1 {
        let mut fallbacks = Vec::with_capacity(2);
        let native = state.native_most.clamp(1, 5);
        if generated > native {
            fallbacks.push(native);
        }
        let last = fallbacks.last().copied().unwrap_or(generated);
        if last > 1 {
            fallbacks.push(1);
        }
        for fallback in fallbacks {
            let code = try_set(true, fallback);
            state.focus.pressure |= code == abi::RESULT_WARN_OUT_OF_VRAM;
            tracing::warn!(
                requested_times = generated + 1,
                fallback_times = fallback + 1,
                code,
                result = abi::result_name(code),
                "Streamline: slDLSSGSetOptions stepped down generated frames"
            );
            if code == abi::RESULT_OK || code == abi::RESULT_WARN_OUT_OF_VRAM {
                state.on = true;
                state.retained = true;
                state.generated = fallback;
                state.most = state.most.min(fallback);
                state.stepped_down = true;
                return;
            }
        }
    }
}

unsafe extern "C" fn present_error(error: *const i32) {
    // SAFETY: the error for the call.
    let code = unsafe { error.as_ref() }.copied().unwrap_or(0);
    once!(warn, hresult = format_args!("{:#x}", code as u32), "Streamline: DLSS Frame Generation: a present failed");
}

/// After the present: what DLSS-G says it showed.
pub(crate) fn after_present() {
    if !live() {
        return;
    }
    let Some(get_state) = FUNCTIONS.get().and_then(|f| f.dlssg_get_state) else { return };
    let on = STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.on);
    if !on {
        return;
    }
    let mut state = abi::DlssgState::default();
    let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
    // SAFETY: a structure to fill, no options.
    let code = unsafe { get_state(&viewport, &mut state, std::ptr::null()) };
    if code != 0 {
        return;
    }
    FG_PER.store(state.num_frames_actually_presented.max(1), Relaxed);
    SHOWN.fetch_add(u64::from(state.num_frames_actually_presented), Relaxed);
    let before = FG_STATUS.swap(state.status, Relaxed);
    if state.status != before {
        tracing::warn!(
            status = format_args!("{:#x}", state.status),
            "Streamline: DLSS Frame Generation status changed (0 ok, 1 output too small, 2 Reflex not seen, 4 HDR format, 8 constants invalid, 16 back buffer index not asked)"
        );
    }
}

/// Before the swap chain's buffers are made again: frame generation off
/// (asked on again at the next present).
pub(crate) fn resizing() {
    if !live() {
        return;
    }
    let Some(set_options) = FUNCTIONS.get().and_then(|f| f.dlssg_set_options) else { return };
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = state.as_mut().filter(|s| s.on) {
        let options = abi::DlssgOptions::new(abi::DLSSG_OFF);
        let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
        // SAFETY: filled options.
        unsafe { set_options(&viewport, &options) };
        s.on = false;
        s.generated = 0;
        s.previous_sizes = None;
        FG_PER.store(1, Relaxed);
    }
}

/// Frames shown for each of the title's, as DLSS-G last said (1: none
/// generated).
pub fn shown_per_frame() -> u32 {
    if live() { FG_PER.load(Relaxed) } else { 1 }
}

/// Frames shown for each of the title's as asked of DLSS-G (1: it is off): what the overlay
/// says where DLSS-G does not say what it showed (its count stays 1 on some cards and drivers,
/// 2026-12-10 an RTX 5070 Ti, and the overlay said frame generation was off while it ran).
pub fn asked_per_frame() -> u32 {
    if !live() {
        return 1;
    }
    STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|s| s.on).map_or(1, |s| s.generated + 1)
}

/// For the layer's menu: what Streamline does, or why it does not.
pub(crate) fn status() -> Option<String> {
    if !backend_streamline() {
        return None;
    }
    if let Some(why) = WHY_NOT.get() {
        return Some(format!("Streamline: {why}."));
    }
    if !live() {
        return Some("Streamline: not in (see the log).".to_owned());
    }
    let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut said = match state.as_ref() {
        Some(s) if s.on => format!("DLSS-G through Streamline: {}x (shown {}x).", s.generated + 1, FG_PER.load(Relaxed)),
        _ => "DLSS-G through Streamline: off (on at the next frame with the upscaler's inputs).".to_owned(),
    };
    drop(state);
    if let Some(note) = crate::mfg::status_note() {
        said.push(' ');
        said.push_str(&note);
    }
    Some(said)
}

/// A line for the frame-rate report.
#[allow(dead_code)]
pub(crate) fn line(frames: f64) {
    if !live() {
        return;
    }
    let presents = PRESENTS.swap(0, Relaxed);
    if presents == 0 {
        return;
    }
    tracing::debug!(
        "  Streamline frame generation: {presents} presents ({:.2} per title frame), {} tagged, {} without inputs, {} frames shown by DLSS-G, status {:#x}",
        presents as f64 / frames.max(1.0),
        TAGGED.swap(0, Relaxed),
        UNTAGGED.swap(0, Relaxed),
        SHOWN.swap(0, Relaxed),
        FG_STATUS.load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_present_keeps_its_textures_for_four_presents_however_many_it_tagged() {
        let alive = std::sync::Arc::new(());
        let mut kept: Vec<Vec<std::sync::Arc<()>>> = Vec::new();
        // Presents with the inputs alone and with a warp's field beside them.
        for present in 0..20usize {
            keep_last(&mut kept, vec![alive.clone(); 1 + present % 2]);
            assert_eq!(kept.len(), (present + 1).min(KEPT_PRESENTS));
        }
        assert_eq!(std::sync::Arc::strong_count(&alive), 1 + 6);
        let mut order = Vec::new();
        for present in 0..6 {
            keep_last(&mut order, present);
        }
        assert_eq!(order, [2, 3, 4, 5]);
    }

    #[test]
    fn frame_warp_field_is_tagged_as_streamlines_distortion_field_and_cleared_after() {
        // `sl::kBufferTypeBidirectionalDistortionField` in sl_core_types.h (2.14.16).
        assert_eq!(abi::BUFFER_BIDIRECTIONAL_DISTORTION_FIELD, 50);
        assert_eq!(FIELD_STATE, 0x40);
        let mut resource = abi::Resource::texture(std::ptr::null_mut(), FIELD_STATE);
        let tag = field_tag(Some(&mut resource), Some([1280, 720]), false, [2560, 1440]).expect("a warped picture's field");
        assert_eq!(tag.kind, abi::BUFFER_BIDIRECTIONAL_DISTORTION_FIELD);
        assert_eq!(tag.lifecycle, abi::VALID_UNTIL_PRESENT);
        assert_eq!(tag.extent, abi::Extent::sized([1280, 720]));
        assert!(!tag.resource.is_null());
        // The next present without a warp clears it; then nothing more is tagged.
        let cleared = field_tag(None, None, true, [2560, 1440]).expect("a null tag");
        assert!(cleared.resource.is_null());
        assert_eq!(cleared.kind, abi::BUFFER_BIDIRECTIONAL_DISTORTION_FIELD);
        assert!(field_tag(None, None, false, [2560, 1440]).is_none());
    }

    #[test]
    fn focus_gate_debounces_return_and_releases_only_after_vram_pressure() {
        let mut gate = FocusGate::default();
        assert!(!gate.update(true));
        // Backgrounding holds FG immediately; without VRAM pressure allocations stay retained.
        assert!(gate.update(false));
        assert!(gate.retain(false));
        // Under VRAM pressure, background off releases allocations while menus in foreground retain them.
        gate.pressure = true;
        assert!(!gate.retain(false));
        // One foreground present starts re-arming but keeps FG held to avoid Alt-Tab chatter.
        assert!(gate.update(true));
        // Bouncing back to background resets the 2-frame return debounce.
        assert!(gate.update(false));
        assert!(gate.update(true));
        // Second consecutive foreground present releases the hold; menu off retains allocations again.
        assert!(!gate.update(true));
        assert!(gate.retain(true));
        assert!(gate.retain(false));
        assert!(gate.update(false));
    }

    /// Unset is not `ngx`: on Windows it is Streamline, so a menu row that shows Darner's
    /// path has to hand `ngx` over.
    #[test]
    fn darners_path_has_to_be_named() {
        let ngx = Some(std::ffi::OsStr::new("ngx"));
        assert!(!wants_streamline(ngx, false));
        assert_eq!(wants_streamline(None, false), !crate::host::on_wine());
        assert!(names_own_path(ngx));
        assert!(!names_own_path(None));
        assert!(!names_own_path(Some(std::ffi::OsStr::new("streamline"))));
    }

    #[test]
    fn backend_variable_asks_streamline_only_by_its_names() {
        let asks = |v: &str| asks_streamline(Some(std::ffi::OsStr::new(v)));
        assert!(asks("streamline"));
        assert!(asks("sl"));
        assert!(asks("SL"));
        assert!(asks(" Streamline\r"));
        assert!(!asks_streamline(None), "unset");
        for v in ["ngx", "NGX", "", "streamlin", "1"] {
            assert!(!asks(v), "{v:?}");
        }
    }

    #[test]
    fn plugin_search_paths_includes_distinct_dlss_folder_second() {
        let sl = Path::new(r"C:\Darner\bin\streamline");
        let dlss = Path::new(r"C:\Darner\bin\dlss");
        let paths = plugin_search_paths(sl, Some(dlss));
        assert_eq!(paths.len(), 2);
        assert!(same_path(&paths[0], sl));
        assert!(same_path(&paths[1], dlss));
    }

    #[test]
    fn plugin_search_paths_deduplicates_same_folder_and_omits_none() {
        let sl = Path::new(r"C:\Darner\bin\streamline");
        let sl_variant = Path::new(r"c:/darner/bin/streamline/");
        assert_eq!(plugin_search_paths(sl, Some(sl_variant)).len(), 1);
        assert_eq!(plugin_search_paths(sl, None).len(), 1);
    }
}
