//! Optional NGX neural rendering. The regular DLSS paths retain their original
//! inputs unless a separate NR evaluation completes successfully.
use super::*;
use crate::host::transition;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const ID: i32 = 18;

/// The DLL's own NGX API, loaded directly to bypass the NGX core's hardware gate. Each call
/// goes through the forwarder, the one caller the DLL answers. It has no parameter maps of
/// its own: they are the core's.
struct DirectNr {
    create: CreateFeature,
    evaluate: EvaluateFeature,
    release: ReleaseFeature,
    forward_create: unsafe extern "C" fn(CreateFeature, *mut c_void, i32, *mut Params, *mut *mut c_void) -> u32,
    forward_evaluate: unsafe extern "C" fn(EvaluateFeature, *mut c_void, *const c_void, *const Params, *const c_void) -> u32,
    forward_release: unsafe extern "C" fn(ReleaseFeature, *mut c_void) -> u32,
}

/// `forward/nvngx.rs`, compiled by `build.rs`.
const FORWARDER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/darner_nvngx.dll"));

/// The forwarder, written into `folder` and loaded from there.
fn load_forwarder(folder: &std::path::Path) -> Option<usize> {
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    let path = folder.join("darner_nvngx.dll");
    if std::fs::read(&path).ok().as_deref() != Some(FORWARDER) {
        if let Err(error) = std::fs::write(&path, FORWARDER) {
            tracing::info!(%error, "DLSS 5 direct: darner_nvngx.dll could not be written");
            return None;
        }
    }
    let w: Vec<u16> = path.to_string_lossy().encode_utf16().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated full path, to the bytes checked or written above.
    let module = unsafe { LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        tracing::info!("DLSS 5 direct: darner_nvngx.dll could not be loaded");
        return None;
    }
    Some(module as usize)
}

static DIRECT_NR: std::sync::OnceLock<Option<DirectNr>> = std::sync::OnceLock::new();

fn load_direct_nr(device: &ID3D12Device) -> Option<DirectNr> {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    // Only the explicitly installed, pinned compatibility model belongs here.
    // The signed runtime stays under NGX control even after a refusal.
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt};
    let Some(path) = compat_runtime() else {
        tracing::info!("DLSS 5 direct: no {LIBRARY} of {COMPAT_SIZE} bytes beside darner.exe or in dlss5-compat");
        return None;
    };
    let folder = path.parent()?.to_path_buf();
    let mut file = std::fs::OpenOptions::new().read(true).share_mode(1).open(&path).ok()?;
    if file.metadata().ok()?.len() != COMPAT_SIZE {
        tracing::warn!("DLSS 5: unexpected compatibility runtime size");
        return None;
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes).ok()?;
    if !manager_runtime(&bytes) {
        tracing::warn!("DLSS 5: unrecognized compatibility runtime");
        return None;
    }
    drop(bytes);
    let w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // Load from its own folder and System32 only, never the current folder.
    // SAFETY: a NUL-terminated full path.
    let module = unsafe { LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        tracing::info!(path = %path.display(), "DLSS 5 direct: could not load {LIBRARY}");
        return None;
    }
    let forwarder = load_forwarder(&folder)?;
    macro_rules! sym {
        ($module:expr, $name:literal) => {{
            let n = concat!($name, "\0");
            // SAFETY: a loaded module and a NUL-terminated name; the export is of the
            // signature its field or call below declares.
            match unsafe { GetProcAddress($module as _, n.as_ptr().cast()) } {
                Some(f) => unsafe { std::mem::transmute(f) },
                None => {
                    tracing::info!("DLSS 5 direct: no export {}", $name);
                    return None;
                }
            }
        }};
    }
    // The library's init takes the version before the parameters (the core's takes them the
    // other way round).
    type DirectInit = unsafe extern "C" fn(u64, *const u16, *mut c_void, u32, *const c_void) -> u32;
    type ForwardInit = unsafe extern "C" fn(DirectInit, u64, *const u16, *mut c_void, u32, *const c_void) -> u32;
    let init: DirectInit = sym!(module, "NVSDK_NGX_D3D12_Init_Ext");
    let forward_init: ForwardInit = sym!(forwarder, "darner_nr_init");
    let direct = DirectNr {
        create: sym!(module, "NVSDK_NGX_D3D12_CreateFeature"),
        evaluate: sym!(module, "NVSDK_NGX_D3D12_EvaluateFeature"),
        release: sym!(module, "NVSDK_NGX_D3D12_ReleaseFeature"),
        forward_create: sym!(forwarder, "darner_nr_create"),
        forward_evaluate: sym!(forwarder, "darner_nr_evaluate"),
        forward_release: sym!(forwarder, "darner_nr_release"),
    };
    let data: Vec<u16> = std::env::temp_dir().to_string_lossy().encode_utf16().chain(Some(0)).collect();
    let _guard = lock();
    // SAFETY: device is live; data and the null parameters are valid for the call.
    let result = unsafe { forward_init(init, 0, data.as_ptr(), device.as_raw(), NGX_VERSION_API, std::ptr::null()) };
    if !succeeded(result) {
        tracing::info!("DLSS 5 direct: {LIBRARY} init refused ({})", result_text(result));
        return None;
    }
    tracing::info!(path = %path.display(), "DLSS 5 direct: {LIBRARY} loaded");
    Some(direct)
}

// Pin the exact local DLSS 5 Manager model. Its digest identifies the
// selected file but does not authenticate its publisher.
fn manager_runtime(bytes: &[u8]) -> bool {
    use windows_sys::Win32::Security::Cryptography::CryptHashCertificate2;
    const EXPECTED: [u8; 32] = [
        0xcd, 0xfa, 0x6c, 0x1e, 0xc7, 0x84, 0x86, 0x71, 0x82, 0x16, 0x4c, 0x78, 0x36, 0xf3, 0x24, 0xf0,
        0x87, 0xb5, 0xc9, 0xf3, 0x74, 0xd0, 0xc9, 0xfe, 0x46, 0xf5, 0x49, 0x99, 0xfe, 0xab, 0xf3, 0xed,
    ];
    let mut hash = [0u8; 32];
    let mut size = hash.len() as u32;
    let Ok(length) = u32::try_from(bytes.len()) else { return false };
    let algorithm: Vec<u16> = "SHA256".encode_utf16().chain(Some(0)).collect();
    // SAFETY: the terminated algorithm name and both buffers live through the call.
    let ok = unsafe {
        CryptHashCertificate2(algorithm.as_ptr(), 0, std::ptr::null(), bytes.as_ptr(),
            length, hash.as_mut_ptr(), &mut size)
    };
    ok != 0 && size == 32 && hash == EXPECTED
}

#[test]
fn reject_unrecognized_neural_model() {
    assert!(!manager_runtime(b"unknown model"));
}

#[test]
fn hdr_picture_requires_10_bits() {
    let hdr = picture(DXGI_FORMAT_R10G10B10A2_TYPELESS, true).expect("a 10-bit HDR10 picture");
    assert_eq!((hdr.view, hdr.store, hdr.hdr), (DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, true));
    assert_eq!(picture(DXGI_FORMAT_R8G8B8A8_UNORM, true), None);
    let sdr = picture(DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, false).expect("an SDR sRGB picture");
    assert_eq!((sdr.view, sdr.store, sdr.srgb_view), (DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, DXGI_FORMAT_R8G8B8A8_UNORM, true));
}

#[test]
fn neural_bridge_shader_compiles() {
    crate::host::compile(SHADER, windows::core::s!("main"), windows::core::s!("cs_5_1"))
        .expect("neural HDR bridge shader must compile");
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static STATUS: Mutex<String> = Mutex::new(String::new());
static EPOCH: AtomicU64 = AtomicU64::new(0);
/// Whether the pass ran at the last present it was asked at ([`running`]).
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Whether the neural pass is on and ran on the picture last shown: the F3 panel then
/// names the upscaler DLSS 5.
pub fn running() -> bool {
    ENABLED.load(Relaxed) && RUNNING.load(Relaxed)
}

fn enable(on: bool) {
    if ENABLED.swap(on, Relaxed) != on {
        EPOCH.fetch_add(1, Relaxed);
        *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
    }
}
pub fn status() -> String {
    if !ENABLED.load(Relaxed) {
        return "DLSS 5 is off".into();
    }
    if !delivered() {
        return "Select DLSS under Picture > Upscaler to use DLSS 5, or turn on frame generation with FSR or DittoSR".into();
    }
    let s = STATUS.lock().unwrap_or_else(|e| e.into_inner());
    if s.is_empty() {
        "DLSS 5: waiting for an upscaled frame".into()
    } else if s.starts_with("DLSS 5") {
        s.clone()
    } else {
        format!("DLSS 5: {s}")
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Options {
    pub enabled: bool,
    pub preset: u32,
    pub style: u32,
    pub intensity: f32,
    pub tone: f32,
    pub structure: f32,
    pub skin: f32,
    pub mask: bool,
    pub ui: bool,
}
pub const DEFAULTS: Options = Options {
    enabled: false,
    preset: 0,
    style: 1,
    intensity: 1.,
    tone: 1.,
    structure: 1.,
    skin: -1.,
    mask: false,
    ui: false,
};
static OPTIONS: Mutex<Options> = Mutex::new(DEFAULTS);
pub fn configure(options: Options) {
    enable(options.enabled);
    *OPTIONS.lock().unwrap_or_else(|e| e.into_inner()) = options;
}

fn dimensions(map: &Map, [w, h]: [u32; 2], preset: u32) {
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    for k in [
        c"Width",
        c"OutWidth",
        c"DLSSNR.Width",
        c"DLSSNR.InputWidth",
        c"DLSSNR.OutputWidth",
        c"DLSSNR.Output.Width",
    ] {
        map.set_u32(k, w)
    }
    for k in [
        c"Height",
        c"OutHeight",
        c"DLSSNR.Height",
        c"DLSSNR.InputHeight",
        c"DLSSNR.OutputHeight",
        c"DLSSNR.Output.Height",
    ] {
        map.set_u32(k, h)
    }
    map.set_u32(c"DLSSNR.Upscaling", 0);
    map.set_f32(c"DLSSNR.Scale", 1.);
    map.set_f32(c"DLSSNR.ScalingRatio", 1.);
    map.set_u32(c"DLSSNR.Hint.Render.Preset", preset);
}

/// The library's file.
const LIBRARY: &str = "nvngx_dlssnr.dll";

/// The compatibility runtime's size (its digest is pinned in `manager_runtime`).
const COMPAT_SIZE: u64 = 276_162_560;

/// The DLSS 5 compatibility runtime, handed out beside darner.exe since it left the
/// executable: there first, then `dlss5-compat\` (where earlier releases wrote it out).
/// Only a file of its size counts (NVIDIA's own runtime has the same name).
fn compat_runtime() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join(LIBRARY), dir.join("dlss5-compat").join(LIBRARY)]
        .into_iter()
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == COMPAT_SIZE))
}

/// The library where NGX looks for it: a start that wrote it to `dlss\` beside the program
/// while the model folder was not there yet (its fetch finished later in the same start)
/// has it in a folder NGX does not search. Copied into the model folder once, before the
/// feature is first made.
fn library_in_place() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Some(folder) = super::model_folder().map(std::path::PathBuf::from) else { return };
        let there = folder.join(LIBRARY);
        if there.is_file() {
            return;
        }
        let Some(beside) = crate::fetched::beside_exe("dlss").map(|d| d.join(LIBRARY)).filter(|f| f.is_file()) else {
            tracing::warn!("DLSS 5: {LIBRARY} is not in the DLSS model folder");
            return;
        };
        match std::fs::copy(&beside, &there) {
            Ok(_) => tracing::info!("DLSS 5: {LIBRARY} copied into the DLSS model folder"),
            Err(error) => tracing::warn!(%error, "DLSS 5: {LIBRARY} could not be copied into the DLSS model folder"),
        }
    });
}

/// Why the feature could not be made, as NGX's capabilities say it: an older driver than it
/// needs, the library's file missing where NGX looks, or a card or driver that does not
/// offer it. `result` is the creation's.
fn why_not(ngx: &Ngx, result: String) -> String {
    let _held = lock();
    let mut caps = std::ptr::null_mut();
    // SAFETY: NGX writes its capability map to a live out parameter; the map is the core's.
    let asked = unsafe { (ngx.capability)(&mut caps) };
    let map = (succeeded(asked) && !caps.is_null()).then_some(Map { params: caps, layout: ngx.layout });
    let read = |name: &std::ffi::CStr| map.as_ref().and_then(|m| m.get_i32(name));
    let needs_driver = read(c"DLSSNR.NeedsUpdatedDriver").unwrap_or(0) != 0;
    let driver = (
        map.as_ref().and_then(|m| m.get_u32(c"DLSSNR.MinDriverVersionMajor")).unwrap_or(0),
        map.as_ref().and_then(|m| m.get_u32(c"DLSSNR.MinDriverVersionMinor")).unwrap_or(0),
    );
    let available = read(c"DLSSNR.Available");
    let init = read(c"DLSSNR.FeatureInitResult");
    if !caps.is_null() {
        // SAFETY: a map from the capability call, which its caller destroys.
        unsafe { (ngx.destroy)(caps) };
    }
    let file = super::model_folder().is_some_and(|folder| std::path::Path::new(&folder).join(LIBRARY).is_file());
    tracing::warn!(?available, ?init, needs_driver, ?driver, file, %result, "DLSS 5: the feature could not be made");
    if needs_driver {
        return if driver.0 != 0 {
            format!("it needs NVIDIA driver {}.{:02} or newer", driver.0, driver.1)
        } else {
            "it needs a newer NVIDIA driver".to_owned()
        };
    }
    if compat_runtime().is_none() {
        return format!("the DLSS 5 file {LIBRARY} from the release page is not beside darner.exe; put it there and start the game again");
    }
    if !file {
        return format!("{LIBRARY} is not in the DLSS model folder; start the game again, and if it stays, fetch DLSS again in F1");
    }
    if available == Some(0) {
        // On Windows' own D3D12 runtime NGX refuses it the same way (issue #1136).
        if !agility_runtime() {
            return "it needs the D3D12 folder from the release beside darner.exe (Windows' own D3D12 runtime is in use)".to_owned();
        }
        return "this card or driver does not support it".to_owned();
    }
    format!("NGX refused it ({result})")
}

/// Whether the loaded D3D12 core is the Agility runtime (from beside the exe), not
/// Windows' own from the system folder.
fn agility_runtime() -> bool {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let name: Vec<u16> = "D3D12Core.dll".encode_utf16().chain(Some(0)).collect();
    // SAFETY: a terminated name.
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return true;
    }
    let mut path = [0u16; 1024];
    // SAFETY: a module's handle and a buffer of the length given.
    let length = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
    let Some(path) = path.get(..length).filter(|p| !p.is_empty() && p.len() < 1024) else {
        return true;
    };
    let path = std::ffi::OsString::from_wide(path).to_string_lossy().to_ascii_lowercase();
    !path.contains("\\system32\\") && !path.contains("\\syswow64\\")
}

fn create(
    ngx: &Ngx,
    list: &ID3D12GraphicsCommandList,
    size: [u32; 2],
    preset: u32,
) -> Result<Feature, String> {
    let _guard = lock();
    let mut params = std::ptr::null_mut();
    // SAFETY: NGX owns the map and writes it to a live out parameter.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        return Err(format!("parameter map {}", result_text(result)));
    }
    let map = Map {
        params,
        layout: ngx.layout,
    };
    dimensions(&map, size, preset);
    let mut handle = std::ptr::null_mut();
    // SAFETY: Darner's initialized NGX core, an open list and its own parameter map.
    let result = unsafe { (ngx.create)(list.as_raw(), ID, params, &mut handle) };
    if !succeeded(result) || handle.is_null() {
        // SAFETY: no feature retained this map.
        unsafe { (ngx.destroy)(params) };
        return Err(format!("NGX feature 18 {}", result_text(result)));
    }
    CREATED.fetch_add(1, Relaxed);
    Ok(Feature {
        params: params as usize,
        handle: handle as usize,
        history: History::default(),
        render: size,
        output: size,
        auto_exposure: false,
        roughness_packed: false,
    })
}

/// Like [`create`] but through the direct DLL path, on a parameter map of the core's.
fn create_direct(ngx: &Ngx, d: &DirectNr, list: &ID3D12GraphicsCommandList, size: [u32; 2], preset: u32) -> Result<Feature, String> {
    let _guard = lock();
    let mut params = std::ptr::null_mut();
    // SAFETY: NGX owns the map and writes it to a live out parameter.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        return Err(format!("parameter map {}", result_text(result)));
    }
    dimensions(&Map { params, layout: ngx.layout }, size, preset);
    let mut handle = std::ptr::null_mut();
    // SAFETY: the library's create, an open list and a live map.
    let result = unsafe { (d.forward_create)(d.create, list.as_raw(), ID, params, &mut handle) };
    if !succeeded(result) || handle.is_null() {
        // SAFETY: no feature retained this map.
        unsafe { (ngx.destroy)(params) };
        return Err(format!("direct NGX feature 18 {}", result_text(result)));
    }
    CREATED.fetch_add(1, Relaxed);
    Ok(Feature {
        params: params as usize,
        handle: handle as usize,
        history: History::default(),
        render: size,
        output: size,
        auto_exposure: false,
        roughness_packed: false,
    })
}

#[cfg(test)]
#[test]
#[ignore = "needs an NVIDIA D3D12 adapter, NGX driver and DARNER_DLSS_PATH"]
fn hardware_create_neural_feature_direct() {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    // SAFETY: normal device creation and command recording on a local device.
    unsafe {
        let mut device: Option<ID3D12Device> = None;
        D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
        let device = device.unwrap();
        eprintln!("{}", super::prepare_device(&device).unwrap());
        let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
        let direct = load_direct_nr(&device).expect("the library's init");
        let result = create_direct(ngx().unwrap(), &direct, &list, [1280, 720], 0);
        list.Close().unwrap();
        match result {
            // Left alive: its release goes through the forwarder, not Feature's drop.
            Ok(feature) => std::mem::forget(feature),
            Err(reason) => panic!("{reason}"),
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "needs an NVIDIA D3D12 adapter and NGX driver"]
fn hardware_create_neural_feature() {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    // SAFETY: normal device creation and command recording on a local device.
    unsafe {
        let mut device: Option<ID3D12Device> = None;
        D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
        let device = device.unwrap();
        eprintln!("{}", super::prepare_device(&device).unwrap());
        let alloc: ID3D12CommandAllocator = device
            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
            .unwrap();
        let list: ID3D12GraphicsCommandList = device
            .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
            .unwrap();
        let result = create(ngx().unwrap(), &list, [1280, 720], 0);
        list.Close().unwrap();
        drop(list);
        if let Err(reason) = result {
            panic!("{reason}")
        }
    }
}

/// How the HDR10 bridge reads and writes the title's picture (ported from
/// another DLSS 5 neural rendering path; credited in NOTICE.md).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Picture {
    /// HDR10: PQ over BT.2020.
    hdr: bool,
    /// The format our passes view the picture in.
    view: DXGI_FORMAT,
    /// That view decodes sRGB itself.
    srgb_view: bool,
    /// The resolved picture's format: the view's without sRGB (an
    /// unordered access view cannot be sRGB), and one a copy takes to the picture.
    store: DXGI_FORMAT,
}

/// The picture's resource format as our passes take it: 8- or 10-bit channels,
/// and HDR10 (`hdr`, the swap chain's colour space) only in 10 bits.
fn picture(resource: DXGI_FORMAT, hdr: bool) -> Option<Picture> {
    let (view, srgb_view) = match resource.0 {
        27 | 28 => (28, false),
        29 => (29, true),
        87 | 90 => (87, false),
        91 => (91, true),
        23 | 24 => (24, false),
        _ => return None,
    };
    if hdr && view != 24 {
        return None;
    }
    let store = match view {
        29 => 28,
        91 => 87,
        v => v,
    };
    Some(Picture {
        hdr,
        view: DXGI_FORMAT(view),
        srgb_view,
        store: DXGI_FORMAT(store),
    })
}

const PROXY_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
/// HDR10: the most a pixel's light is raised by the model's change.
const MAX_RATIO: f32 = 2.0;

const SHADER: &str = include_str!("neural.hlsl");

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct BridgeConstants {
    mode: u32,
    hdr: u32,
    src_srgb: u32,
    same_size: u32,
    src: [u32; 2],
    work: [u32; 2],
    white: f32,
    max_ratio: f32,
    pad: [f32; 2],
}
const CONSTANT_WORDS: u32 = (size_of::<BridgeConstants>() / 4) as u32;
const _: () = assert!(CONSTANT_WORDS == 12);

/// Descriptors a frame takes: three SRVs and one UAV for each of the two passes.
const VIEWS_PER_FRAME: u32 = 8;
/// Frames whose descriptors are kept before they are written again.
const VIEW_RING: u32 = 32;

/// The encode/resolve compute pipeline and its descriptor ring for the HDR10 bridge.
struct Bridge {
    device: ID3D12Device,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
}

// SAFETY: D3D12 objects are free-threaded; `next` is atomic.
unsafe impl Send for Bridge {}
// SAFETY: as above.
unsafe impl Sync for Bridge {}

fn bridge(device: &ID3D12Device) -> Result<&'static Bridge, String> {
    static BRIDGE: OnceLock<Result<Bridge, String>> = OnceLock::new();
    BRIDGE.get_or_init(|| Bridge::new(device)).as_ref().map_err(Clone::clone)
}

impl Bridge {
    fn new(device: &ID3D12Device) -> Result<Bridge, String> {
        let ranges = [
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                NumDescriptors: 3,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 0,
            },
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
                NumDescriptors: 1,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 3,
            },
        ];
        let params = [
            crate::host::root_param_constants(0, CONSTANT_WORDS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let code = crate::host::compile(SHADER, windows::core::s!("main"), windows::core::s!("cs_5_1"))
            .map_err(|e| format!("neural HDR bridge shader did not compile ({e})"))?;
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // SAFETY: the descriptions point at live parameters, ranges, sampler and code;
        // the root blob's bytes are used before it is dropped.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)
                .map_err(|e| format!("neural HDR bridge root signature was refused ({e})"))?;
            let blob = blob.ok_or("no neural HDR bridge root signature blob")?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device
                .CreateRootSignature(0, bytes)
                .map_err(|e| format!("neural HDR bridge root signature was not made ({e})"))?;
            let pipeline: ID3D12PipelineState = device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                })
                .map_err(|e| format!("neural HDR bridge pipeline was not made ({e})"))?;
            let views: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: VIEWS_PER_FRAME * VIEW_RING,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(|e| format!("neural HDR bridge descriptor heap was not made ({e})"))?;
            Ok(Bridge {
                device: device.clone(),
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                root,
                pipeline,
                views,
                next: AtomicU32::new(0),
            })
        }
    }

    /// Records one bridge dispatch into `list`: `read` as t0..t2, `target` as u0.
    /// `slot` is the first descriptor slot of this dispatch's 4-slot group.
    ///
    /// SAFETY: an open list; resources are live and in the states the views ask for.
    unsafe fn dispatch(
        &self,
        list: &ID3D12GraphicsCommandList,
        slot: u32,
        read: [Option<(&ID3D12Resource, DXGI_FORMAT)>; 3],
        target: (&ID3D12Resource, DXGI_FORMAT),
        constants: &BridgeConstants,
        groups_of: [u32; 2],
    ) {
        // SAFETY: the caller guarantees an open list and live resources in the
        // states these views and commands require.
        unsafe {
            let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.cpu + ((slot + at) * self.step) as usize };
            let srv = |format: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
                },
            };
            for (at, view) in read.iter().enumerate() {
                let at = cpu(at as u32);
                match view {
                    Some((resource, format)) => self.device.CreateShaderResourceView(*resource, Some(&srv(*format)), at),
                    None => self.device.CreateShaderResourceView(None::<&ID3D12Resource>, Some(&srv(PROXY_FORMAT)), at),
                }
            }
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: target.1,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 },
                },
            };
            self.device.CreateUnorderedAccessView(target.0, None::<&ID3D12Resource>, Some(&uav), cpu(3));
            list.SetDescriptorHeaps(&[Some(self.views.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRoot32BitConstants(0, CONSTANT_WORDS, (constants as *const BridgeConstants).cast(), 0);
            list.SetComputeRootDescriptorTable(
                1,
                D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.gpu + u64::from(slot * self.step) },
            );
            list.Dispatch(groups_of[0].div_ceil(8), groups_of[1].div_ceil(8), 1);
        }
    }
}

/// The pass as made for one picture: the feature and the texture it writes.
struct Pass {
    feature: std::mem::ManuallyDrop<Feature>,
    output: ID3D12Resource,
    /// HDR10 bridge: the 8-bit proxy shown to the model and its 8-bit output.
    proxy: Option<ID3D12Resource>,
    model: Option<ID3D12Resource>,
    key: Key,
    /// Set when the feature was created through the direct DLL path (not the NGX core).
    direct: Option<&'static DirectNr>,
}

impl Drop for Pass {
    fn drop(&mut self) {
        match self.direct.take() {
            None => {
                // SAFETY: Feature has not been dropped; we drop it now through its own Drop.
                unsafe { std::mem::ManuallyDrop::drop(&mut self.feature) };
            }
            Some(d) => {
                let _held = lock();
                // Not Feature's drop, which releases through the core a handle of the library's.
                // SAFETY: the library's handle and the map it was made with, used by nothing
                // still to run.
                unsafe {
                    (d.forward_release)(d.release, self.feature.handle as *mut c_void);
                    if let Some(ngx) = super::ngx() {
                        (ngx.destroy)(self.feature.params as *mut Params);
                    }
                }
            }
        }
    }
}
/// What a pass is made for: the switch's epoch, the picture's size and format, the preset,
/// and whether the HDR10 bridge is in use.
type Key = (u64, [u32; 2], i32, u32, bool);
struct Session {
    pass: Option<Arc<Pass>>,
    /// What it was refused for, and the status that says why.
    refused: Option<(Key, String)>,
    /// NGX's core refused the feature for this key.
    core_refused: Option<CoreRefusal>,
    /// Since when the pass could not run, while it cannot ([`rested`]).
    idle_since: Option<Instant>,
    report: Report,
    /// What the list of this present names, and passes let go of ([`left`]).
    leaving: Leaving,
    /// Presents the pass ran at, for its history.
    frames: u64,
    /// The inputs' serial the pass last ran with (`crate::dlssfg::neural_inputs`).
    serial: u64,
}
static SESSION: Mutex<Session> = Mutex::new(Session::NEW);

/// What [`at_present`] left to be dropped once the list it recorded into has run, for whoever
/// sent that list: only they know its fence (frame generation's lists are no submission that
/// `crate::host::retire` counts). `None` if nothing.
pub(crate) fn left() -> Option<Box<dyn std::any::Any + Send>> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner()).leaving.left()
}

/// The list [`at_present`] recorded into did not run after all: a feature it was to make was
/// never made on the card, so the pass goes and the next frame makes another.
pub(crate) fn not_run() {
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if session.let_go() {
        RUNNING.store(false, Relaxed);
    }
}

/// What a present's list names or its maker let go of, kept for whoever sends that list.
pub(crate) struct Leaving(Vec<Box<dyn std::any::Any + Send>>);

impl Leaving {
    pub(crate) const NEW: Leaving = Leaving(Vec::new());

    pub(crate) fn hold<T: Send + 'static>(&mut self, thing: T) {
        self.0.push(Box::new(thing));
    }

    /// Takes what `from` holds, if anything; whether it held something.
    pub(crate) fn take<T: Send + 'static>(&mut self, from: &mut Option<T>) -> bool {
        from.take().map(|thing| self.hold(thing)).is_some()
    }

    /// All of it, once. `None` if nothing.
    pub(crate) fn left(&mut self) -> Option<Box<dyn std::any::Any + Send>> {
        let left = std::mem::take(&mut self.0);
        if left.is_empty() { None } else { Some(Box::new(left)) }
    }
}

/// NGX's core refused the feature.
struct CoreRefusal {
    key: Key,
    /// What it answered.
    why: String,
    /// The library's own API is there to try instead ([`direct_there`]).
    direct: bool,
}

/// What a present does with the pass ([`Session::step`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Nothing hands it frames ([`delivered`]).
    NotDelivered,
    /// It was refused for this very key: not asked again until the key changes (the switch
    /// off and on is a new epoch).
    Refused,
    /// Only the library's own API has it, which needs Streamline's device and swap chain.
    NeedsStreamline,
    /// The picture has several samples a pixel; the pass takes one.
    Multisampled,
    /// No depth and motion vectors of a new frame: a menu, a movie, a loading screen.
    NoInputs,
    Run,
}

impl Step {
    /// Whether the pass could take a frame, were there one. A frame without inputs says
    /// nothing against it: menus and movies let go of nothing.
    fn can_run(self) -> bool {
        matches!(self, Step::NoInputs | Step::Run)
    }
}

impl Session {
    const NEW: Session = Session {
        pass: None,
        refused: None,
        core_refused: None,
        idle_since: None,
        report: Report { logged: None, pending: None },
        leaving: Leaving::NEW,
        frames: 0,
        serial: 0,
    };

    /// The pass goes to [`Session::leaving`]; whether there was one.
    fn let_go(&mut self) -> bool {
        self.leaving.take(&mut self.pass)
    }

    /// What a present does with the pass for `key`: whether frames are handed to it at all
    /// (`delivered`, [`delivered()`]), whether the library's own API may run (`streamline`), whether the picture is one the
    /// pass takes (`fits`: one sample a pixel; its size is the output's by what the caller hands in), and the serial of the inputs that came, if any. Nothing is made before it says [`Step::Run`].
    fn step(&self, key: Key, delivered: bool, streamline: bool, fits: bool, inputs: Option<u64>) -> Step {
        if !delivered {
            Step::NotDelivered
        } else if self.refused.as_ref().is_some_and(|(refused, _)| *refused == key) {
            Step::Refused
        } else if !streamline && self.core_refused.as_ref().is_some_and(|c| c.key == key && c.direct) {
            Step::NeedsStreamline
        } else if !fits {
            Step::Multisampled
        } else if inputs.is_none_or(|serial| serial == self.serial) {
            Step::NoInputs
        } else {
            Step::Run
        }
    }
}

/// How long the pass must have been unable to run before its card memory is let go.
const IDLE_REST: Duration = Duration::from_secs(10);

/// Whether the pass has been unable to run for [`IDLE_REST`] at `now`; `since` keeps from
/// when on, and starts anew once it can run.
fn rested(since: &mut Option<Instant>, can_run: bool, now: Instant) -> bool {
    if can_run {
        *since = None;
        return false;
    }
    now.saturating_duration_since(*since.get_or_insert(now)) >= IDLE_REST
}

/// How the text of every state in which the pass runs begins.
const RUNS: &str = "running";

/// How long a state that is not running must last before it is told: a single present
/// without a frame of its own is no stop.
const TOLD_AFTER: Duration = Duration::from_secs(1);

/// The state last told, in the log and as the status, and the one that may follow it.
struct Report {
    logged: Option<String>,
    pending: Option<(String, Instant)>,
}

impl Report {
    /// The pass is in `state` at `now`: the line to log, if it is to be told now. Running,
    /// and what is `sure`, are told at once.
    fn settle(&mut self, state: &str, sure: bool, now: Instant) -> Option<String> {
        if self.logged.as_deref() == Some(state) {
            self.pending = None;
            return None;
        }
        if !sure && !state.starts_with(RUNS) {
            match &self.pending {
                Some((was, since)) if was == state => {
                    if now.saturating_duration_since(*since) < TOLD_AFTER {
                        return None;
                    }
                }
                _ => {
                    self.pending = Some((state.to_owned(), now));
                    return None;
                }
            }
        }
        self.pending = None;
        let ran = self.logged.replace(state.to_owned()).is_some_and(|was| was.starts_with(RUNS));
        Some(if ran && !state.starts_with(RUNS) { format!("stopped: {state}") } else { state.to_owned() })
    }

    /// The pass was switched off: the line to log, once.
    fn off(&mut self) -> Option<&'static str> {
        self.pending = None;
        let was = self.logged.take()?;
        Some(if was.starts_with(RUNS) { "stopped: switched off" } else { "switched off" })
    }
}

/// Tells `state` in the log where it is new ([`Report::settle`]), and keeps the state told
/// last as the status.
fn say(session: &mut Session, state: &str, sure: bool) {
    if let Some(line) = session.report.settle(state, sure, Instant::now()) {
        // (A refusal's text names it already.)
        tracing::info!("DLSS 5: {}", line.strip_prefix("DLSS 5 ").unwrap_or(&line));
    }
    if let Some(told) = &session.report.logged {
        let mut status = STATUS.lock().unwrap_or_else(|e| e.into_inner());
        if *status != *told {
            status.clone_from(told);
        }
    }
}

/// Whether the library's own API is there to try: loaded, or not tried yet and its file is
/// in place.
fn direct_there() -> bool {
    DIRECT_NR.get().map_or_else(|| compat_runtime().is_some(), Option::is_some)
}

/// What the card's time in the pass goes under (`crate::cardzones`): the model, our two
/// passes around it with HDR10, and the copy of its result into the picture.
pub(crate) const CARD_NEURAL: &str = "layer: DLSS 5";

/// The card's time from here on goes under [`CARD_NEURAL`], and from its end on under its
/// list's own name again. `mark` is given the name, or none for the list's own.
struct Timed<'a>(&'a dyn Fn(Option<&'static str>));

impl<'a> Timed<'a> {
    fn begin(mark: &'a dyn Fn(Option<&'static str>)) -> Self {
        mark(Some(CARD_NEURAL));
        Timed(mark)
    }
}

impl Drop for Timed<'_> {
    fn drop(&mut self) {
        (self.0)(None);
    }
}

/// The frame's depth and motion vectors for the present that comes (`frame_inputs`).
static INPUTS: Mutex<Option<crate::dlssfg::NeuralInputs>> = Mutex::new(None);

/// Set while the pass can take no frame, whatever inputs it is given ([`Step::can_run`]):
/// no copies of the depth and motion vectors are taken for it then.
static NO_USE: AtomicBool = AtomicBool::new(false);

/// Whether the pass is asked for and can take a frame (the frame's depth and motion vectors
/// are then kept for the present, as for frame generation: `crate::dlssfg::dispatched`).
/// After a refusal that is so again once what it was refused for has changed, which the
/// next present sees ([`at_present`]).
pub(crate) fn enabled() -> bool {
    ENABLED.load(Relaxed) && super::upscaler() == super::DLSS && !NO_USE.load(Relaxed)
}

/// Whether the depth and motion vectors of the title's frames reach the pass
/// (`crate::dlssfg::dispatched`): with DLSS they are copied for it; with another upscaler of
/// ours it takes the copies made for frame generation or Frame Warp. By what is on and not by
/// what came: a menu's present has no frame either way.
fn delivered() -> bool {
    delivered_with(super::upscaler(), crate::dlssfg::copies_for_others())
}

/// [`delivered`] for an upscaler and whether others have the copies made.
fn delivered_with(upscaler: u32, for_others: bool) -> bool {
    upscaler == super::DLSS || (upscaler != super::OWN && for_others)
}

/// Before the present hands the frame on: the frame's depth and motion vectors are read
/// while they are there (frame generation's present takes them).
pub(crate) fn frame_inputs() {
    if !ENABLED.load(Relaxed) {
        return;
    }
    *INPUTS.lock().unwrap_or_else(|e| e.into_inner()) = crate::dlssfg::neural_inputs();
}

fn surface_with_state(
    device: &ID3D12Device,
    [w, h]: [u32; 2],
    format: DXGI_FORMAT,
    state: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource, String> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: w.into(),
        Height: h,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut result = None;
    // SAFETY: a new, single-subresource UAV. The list retains its owning Pass.
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            state,
            None,
            &mut result,
        )
    }
    .map_err(|e| format!("neural output allocation: {e}"))?;
    let result = result.ok_or("no neural output")?;
    crate::hostmem::committed(crate::hostmem::Pool::Textures, &heap, &result);
    Ok(result)
}

pub(super) fn surface(device: &ID3D12Device, size: [u32; 2], format: DXGI_FORMAT) -> Result<ID3D12Resource, String> {
    surface_with_state(device, size, format, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)
}

/// The evaluation's inputs: the picture as shown (`resources[0]`, of `size`) as the colour
/// and the back buffer, the texture written, and the frame's depth (of `render`) and motion
/// vectors (of `mv`).
#[allow(clippy::too_many_arguments)]
fn bind(
    map: &Map,
    resources: [&ID3D12Resource; 4],
    size: [u32; 2],
    render: [u32; 2],
    mv: [u32; 2],
    scale: [f32; 2],
    inverted: bool,
    reset: bool,
    o: Options,
) {
    macro_rules! resource {
        ($name:literal,$res:expr,$extent:expr) => {{
            let [w, h] = $extent;
            macro_rules! key {
                ($tail:literal) => {
                    std::ffi::CStr::from_bytes_with_nul(
                        concat!("DLSSNR.", $name, $tail, "\0").as_bytes(),
                    )
                    .unwrap()
                };
            }
            map.set_resource(key!(""), $res.as_raw());
            map.set_u32(key!("SubrectBaseX"), 0);
            map.set_u32(key!("SubrectBaseY"), 0);
            map.set_u32(key!("SubrectWidth"), w);
            map.set_u32(key!("SubrectHeight"), h);
        }};
    }
    // The library's names follow frame generation's: the picture as shown is its back
    // buffer. Its colour is given the same picture (the interface is in it).
    resource!("Backbuffer", resources[0], size);
    resource!("Color", resources[0], size);
    resource!("Output", resources[1], size);
    resource!("Depth", resources[2], render);
    resource!("MVec", resources[3], mv);
    map.set_f32(c"DLSSNR.MVecScaleX", if scale[0] == 0. { 1. } else { scale[0] });
    map.set_f32(c"DLSSNR.MVecScaleY", if scale[1] == 0. { 1. } else { scale[1] });
    map.set_f32(c"DLSSNR.ScalingRatio", size[0] as f32 / render[0].max(1) as f32);
    map.set_u32(c"DLSSNR.Enabled", 1);
    map.set_u32(c"DLSSNR.Reset", reset.into());
    map.set_u32(c"DLSSNR.DepthInverted", inverted.into());
    map.set_u32(c"DLSSNR.Style", o.style);
    map.set_f32(c"DLSSNR.Intensity", o.intensity);
    map.set_f32(c"DLSSNR.LocalToneStrength", o.tone);
    map.set_f32(c"DLSSNR.LocalStructureStrength", o.structure);
    map.set_f32(c"DLSSNR.SkinStructureStrength", o.skin);
    map.set_u32(c"DLSSNR.UseAutoMask", o.mask.into());
    map.set_u32(c"DLSSNR.UICorrection", o.ui.into());
}

/// Whether `DARNER_DLSS5_UPSCALED=1` asks for the pass through the library's own API without
/// Streamline's device too.
fn upscaled_asked() -> bool {
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| std::env::var("DARNER_DLSS5_UPSCALED").is_ok_and(|v| v == "1"))
}

/// The format a texture of ours has for a picture of `format`: the same, the plain one of
/// an sRGB format (one cannot be written through an unordered access view; a copy between
/// the two is allowed).
pub(super) fn written_format(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => DXGI_FORMAT_B8G8R8A8_UNORM,
        other => other,
    }
}

/// At the present, in `list` (a list of the layer's that runs before the picture is
/// copied or handed to frame generation): the neural pass on `shown`, the title's picture
/// as it is shown (display colour, of `size`), with the frame's depth and motion vectors
/// (`frame_inputs`), and its result copied back into `shown`. Nothing where the pass is
/// off, has no inputs of this frame, or was refused: the picture stays as it is. `mark`
/// tells the card's time in `list` apart ([`Timed`]).
///
/// It ran in the upscaler's dispatch at first, on the scene's colour before tone mapping,
/// which the library takes for display colour: a picture in rainbow colours.
pub(crate) fn at_present(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    shown: &crate::resource::HostTexture,
    size: [u32; 2],
    mark: &dyn Fn(Option<&'static str>),
) {
    // Taken whatever becomes of the pass: they hold the copies.
    let inputs = INPUTS.lock().unwrap_or_else(|e| e.into_inner()).take();
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if !ENABLED.load(Relaxed) {
        RUNNING.store(false, Relaxed);
        session.idle_since = None;
        if let Some(line) = session.report.off() {
            tracing::info!("DLSS 5: {line}");
        }
        session.let_go();
        return;
    }
    let Some(ngx) = super::ngx() else { return say(&mut session, "waiting for DLSS to be ready", false) };
    let Ok(list7) = list.cast::<ID3D12GraphicsCommandList7>() else { return };
    // SAFETY: a live texture.
    let desc = unsafe { shown.texture.GetDesc() };
    let o = *OPTIONS.lock().unwrap_or_else(|e| e.into_inner());
    let hdr = crate::hdr::hdr_active();
    let key: Key = (EPOCH.load(Relaxed), size, desc.Format.0, o.preset, hdr);
    // Through the library's own API the pass loses the device within half a minute unless
    // the device and swap chain are Streamline's (its frame generation backend): with them
    // it ran for hours at the output's size and for minutes below it; without them it was
    // lost below the output's size in every run and at it in one of two. So there it waits
    // for that backend. `DARNER_DLSS5_UPSCALED=1` runs it all the same (for work on it).
    let streamline = crate::slfg::live() || upscaled_asked();
    let fits = desc.Width == u64::from(size[0]) && desc.Height == size[1] && desc.SampleDesc.Count == 1;
    let step = session.step(key, delivered(), streamline, fits, inputs.as_ref().map(|i| i.serial));
    NO_USE.store(!step.can_run(), Relaxed);
    if !step.can_run() {
        RUNNING.store(false, Relaxed);
    }
    if rested(&mut session.idle_since, step.can_run(), Instant::now())
        && session.let_go()
    {
        tracing::info!("DLSS 5: it cannot run now; its card memory is let go until it can");
    }
    match step {
        Step::NotDelivered => return say(&mut session, "neither DLSS nor frame generation hands it frames", false),
        // Its reason stays the status.
        Step::Refused => {
            if let Some((_, why)) = session.refused.clone() {
                say(&mut session, &why, true);
            }
            return;
        }
        Step::NeedsStreamline => return say(&mut session, needs_streamline(crate::slfg::own_path_picked()), false),
        Step::Multisampled => {
            let text = format!("the picture has {} samples a pixel and the pass takes one; left as it is", desc.SampleDesc.Count);
            return say(&mut session, &text, false);
        }
        Step::NoInputs => {
            return say(&mut session, "waiting for an upscaled frame (no depth and motion vectors yet)", false);
        }
        Step::Run => {}
    }
    let Some(inputs) = inputs else { return };
    let fail = |s: &mut Session, reason: String| {
        NO_USE.store(true, Relaxed);
        RUNNING.store(false, Relaxed);
        s.let_go();
        let reason = if short_of_memory(&reason) { format!("{reason}; {MAY_PASS}") } else { reason };
        tracing::warn!(%reason, "DLSS 5 unavailable, the picture is shown as it is");
        // (Told by the warning.)
        let text = format!("DLSS 5 unavailable: {reason}");
        s.report = Report { logged: Some(text.clone()), pending: None };
        s.refused = Some((key, text.clone()));
        *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = text;
    };
    // HDR10 uses the bridge: encode the PQ/BT.2020 picture into an 8-bit proxy,
    // run the model on that proxy, then resolve the model's colour change back into
    // the title's HDR10 texture. SDR keeps the original direct path.
    let hdr_kind = if hdr {
        match picture(desc.Format, true) {
            Some(kind) if kind.hdr => Some(kind),
            _ => {
                return fail(
                    &mut session,
                    format!("HDR10 picture format {} is not 10-bit R10G10B10A2; left as it is", desc.Format.0),
                );
            }
        }
    } else {
        None
    };
    let hdr_pass = hdr_kind.is_some();
    let _timed = Timed::begin(mark);
    if session.pass.as_ref().is_none_or(|p| p.key != key) {
        session.let_go();
        library_in_place();
        if hdr_pass {
            if let Err(e) = bridge(&host.device) {
                return fail(&mut session, e);
            }
        }
        // Before the feature: a failure after it would have to know who made it.
        let output_format = hdr_kind.map_or_else(|| written_format(desc.Format), |kind| kind.store);
        let output = match surface(&host.device, size, output_format) {
            Ok(r) => r,
            Err(e) => return fail(&mut session, e),
        };
        let (proxy, model) = if hdr_pass {
            let proxy = match surface_with_state(
                &host.device,
                size,
                PROXY_FORMAT,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            ) {
                Ok(r) => r,
                Err(e) => return fail(&mut session, e),
            };
            let model = match surface(&host.device, size, PROXY_FORMAT) {
                Ok(r) => r,
                Err(e) => return fail(&mut session, e),
            };
            (Some(proxy), Some(model))
        } else {
            (None, None)
        };
        // The NGX core first. Where it refuses, the library's own API.
        let known = session.core_refused.as_ref().filter(|c| c.key == key).map(|c| c.why.clone());
        let (feature, direct) = match known.map_or_else(|| create(ngx, list, size, o.preset), Err) {
            Ok(f) => (f, None),
            Err(core_err) => {
                let there = direct_there();
                session.core_refused = Some(CoreRefusal { key, why: core_err.clone(), direct: there });
                // Not made for a backend it cannot run with.
                if there && !streamline {
                    NO_USE.store(true, Relaxed);
                    RUNNING.store(false, Relaxed);
                    return say(&mut session, needs_streamline(crate::slfg::own_path_picked()), false);
                }
                let Some(d) = DIRECT_NR.get_or_init(|| load_direct_nr(&host.device)).as_ref() else {
                    let why = if short_of_memory(&core_err) { core_err } else { why_not(ngx, core_err) };
                    return fail(&mut session, why);
                };
                match create_direct(ngx, d, list, size, o.preset) {
                    Ok(f) => (f, Some(d)),
                    Err(direct_err) => {
                        tracing::warn!(%direct_err, "DLSS 5 direct: refused");
                        // Memory was short: neither the card nor a file is to blame.
                        let short = [&direct_err, &core_err].into_iter().find(|e| short_of_memory(e)).cloned();
                        return fail(&mut session, short.unwrap_or_else(|| why_not(ngx, core_err)));
                    }
                }
            }
        };
        let via = if direct.is_some() { "direct DLL" } else { "NGX core" };
        tracing::info!(
            ?size,
            format = desc.Format.0,
            render = ?inputs.render,
            hdr10 = hdr_pass,
            %via,
            "DLSS 5: the pass is made for the picture as shown"
        );
        session.pass = Some(Arc::new(Pass {
            feature: std::mem::ManuallyDrop::new(feature),
            output,
            proxy,
            model,
            key,
            direct,
        }));
        session.refused = None;
        session.frames = 0;
    }
    let Some(pass) = session.pass.clone() else { return };
    let bridge_state = match (hdr_kind, pass.proxy.as_ref(), pass.model.as_ref()) {
        (Some(kind), Some(proxy), Some(model)) => Some((kind, proxy, model)),
        (None, None, None) => None,
        _ => return fail(&mut session, "HDR10 bridge resources are incomplete".into()),
    };
    // Held until the list has run ([`left`]).
    session.leaving.hold(pass.clone());
    session.leaving.hold(inputs.copies.clone());
    let f = &pass.feature;
    let map = Map { params: f.params as *mut Params, layout: ngx.layout };
    session.frames += 1;
    let frame = session.frames;
    // The picture where a shader of the library's reads it.
    let (read, unread) = crate::barriers::bracket(shown, crate::barriers::ACCESS_SHADER_RESOURCE);
    crate::barriers::record_known(&list7, &read);
    let bridge_slot = if let Some((kind, proxy, _)) = bridge_state {
        let bridge = match bridge(&host.device) {
            Ok(bridge) => bridge,
            Err(e) => {
                crate::barriers::record_known(&list7, &unread);
                return fail(&mut session, e);
            }
        };
        let slot = (bridge.next.fetch_add(1, Relaxed) % VIEW_RING) * VIEWS_PER_FRAME;
        let constants = BridgeConstants {
            mode: 0,
            hdr: 1,
            src_srgb: u32::from(kind.srgb_view),
            same_size: 1,
            src: size,
            work: size,
            white: crate::hdr::paper_white(),
            max_ratio: MAX_RATIO,
            pad: [0.0; 2],
        };
        // SAFETY: shown is bracketed for shader reads, proxy is live and at its rest
        // state, and all three resources live until the list has run.
        unsafe {
            list.ResourceBarrier(&[transition(
                proxy,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            )]);
            bridge.dispatch(
                list,
                slot,
                [Some((&shown.texture, kind.view)), None, None],
                (proxy, PROXY_FORMAT),
                &constants,
                size,
            );
            list.ResourceBarrier(&[transition(
                proxy,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);
        }
        Some((bridge, slot, constants))
    } else {
        None
    };
    let result = {
        let _guard = lock();
        let (depth, vectors) = inputs.copies.textures();
        let (color, output) = match (&pass.proxy, &pass.model) {
            (Some(proxy), Some(model)) => (proxy, model),
            _ => (&shown.texture, &pass.output),
        };
        bind(
            &map,
            [color, output, depth, vectors],
            size,
            inputs.render,
            inputs.vectors_size,
            inputs.vectors_scale,
            inputs.depth_inverted,
            f.history.needs_reset(frame, inputs.reset),
            o,
        );
        // SAFETY: the picture in a layout shaders read, frame generation's copies of the
        // depth and motion vectors at rest (read by shaders), and our texture, written
        // through unordered access; all live until the list has run (held above).
        let r = unsafe {
            let (list, handle) = (list.as_raw(), f.handle as *const c_void);
            match pass.direct {
                None => (ngx.evaluate)(list, handle, map.params, std::ptr::null()),
                Some(d) => (d.forward_evaluate)(d.evaluate, list, handle, map.params, std::ptr::null()),
            }
        };
        f.history.evaluated(frame, r);
        r
    };
    if !succeeded(result) {
        crate::barriers::record_known(&list7, &unread);
        return fail(&mut session, result_text(result));
    }
    session.serial = inputs.serial;
    if let (Some((bridge, slot, constants)), Some((kind, proxy, model))) = (bridge_slot, bridge_state) {
        // SAFETY: model is in its UAV rest state after NGX writes it; all resources
        // live until the list has run. The resolve pass reads shown/proxy/model and
        // writes pass.output, which rest in unordered-access state between frames.
        unsafe {
            list.ResourceBarrier(&[transition(
                model,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);
            bridge.dispatch(
                list,
                slot + 4,
                [
                    Some((&shown.texture, kind.view)),
                    Some((proxy, PROXY_FORMAT)),
                    Some((model, PROXY_FORMAT)),
                ],
                (&pass.output, kind.store),
                &BridgeConstants { mode: 1, ..constants },
                size,
            );
            list.ResourceBarrier(&[transition(
                model,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            )]);
        }
    }
    crate::barriers::record_known(&list7, &unread);
    // The result into the picture, so that the present's copy, the planes over it and
    // frame generation all take it.
    let (write, unwrite) = crate::barriers::bracket(shown, crate::barriers::ACCESS_COPY_DEST);
    let [to_source, to_written] = crate::barriers::around(
        &pass.output,
        crate::barriers::WHOLE,
        crate::barriers::LAYOUT_UNORDERED_ACCESS,
        crate::barriers::ACCESS_COPY_SOURCE,
    );
    crate::barriers::record_known(&list7, &write);
    crate::barriers::record_known(&list7, &[to_source]);
    // SAFETY: two live textures of one size and of formats a copy takes one for the other.
    unsafe { list.CopyResource(&shown.texture, &pass.output) };
    crate::barriers::record_known(&list7, &[to_written]);
    crate::barriers::record_known(&list7, &unwrite);
    RUNNING.store(true, Relaxed);
    let state = if hdr_pass { "running on the picture as shown (HDR10 bridge)" } else { "running on the picture as shown" };
    say(&mut session, state, true);
}

/// Whether `reason`, a refusal's, says that memory was short: NGX's result by its name
/// ([`result_text`]), or `E_OUTOFMEMORY` of a texture of ours.
fn short_of_memory(reason: &str) -> bool {
    reason.contains("OutOfGPUMemory") || reason.to_ascii_lowercase().contains("0x8007000e")
}

/// What a refusal for want of memory adds.
const MAY_PASS: &str = "memory was short, which may pass: switch DLSS 5 off and on to try again";

/// Why the pass waits where only the library's own API has it.
const NEEDS_STREAMLINE: &str = "on this card it needs Streamline to present the frames (F1 > Frame generation pacing: \
     Streamline; its files come with `darner get-dlss`); left as it is";
/// The same where the player picked Darner's own path.
const OWN_PATH_PICKED: &str = "on this card it needs Streamline to present the frames, and F1 > Frame generation pacing \
     is set to Darner's own: pick automatic or Streamline there and start the game again; left as it is";

fn needs_streamline(own_path_picked: bool) -> &'static str {
    if own_path_picked { OWN_PATH_PICKED } else { NEEDS_STREAMLINE }
}

#[cfg(test)]
mod when_tests {
    use super::*;

    const KEY: Key = (1, [2560, 1440], 28, 0, false);

    fn core_refused(direct: bool) -> Option<CoreRefusal> {
        Some(CoreRefusal { key: KEY, why: "refused".into(), direct })
    }

    #[test]
    fn a_refusal_outlasts_frames_without_inputs_until_the_switch_goes_off_and_on() {
        let refused = Session { refused: Some((KEY, "no file".into())), ..Session::NEW };
        // With and without a frame's inputs: refused either way, and no copies are taken.
        for inputs in [None, Some(7)] {
            let step = refused.step(KEY, true, true, true, inputs);
            assert_eq!(step, Step::Refused);
            assert!(!step.can_run());
        }
        // Off and on again (a new epoch), another preset, another size: asked again. The
        // copies come first, then the frame that has them.
        for key in [(2, KEY.1, KEY.2, KEY.3, KEY.4), (1, KEY.1, KEY.2, 1, KEY.4), (1, [3840, 2160], KEY.2, KEY.3, KEY.4)] {
            assert!(refused.step(key, true, true, true, None).can_run());
            assert_eq!(refused.step(key, true, true, true, Some(7)), Step::Run);
        }
    }

    #[test]
    fn the_status_names_the_pick_that_keeps_streamline_out() {
        assert!(needs_streamline(true).contains("is set to Darner's own"));
        assert!(needs_streamline(false).contains("darner get-dlss"));
    }

    #[test]
    fn nothing_is_made_where_the_pass_cannot_run() {
        assert_eq!(Session::NEW.step(KEY, false, true, true, Some(7)), Step::NotDelivered);
        assert!(!Step::NotDelivered.can_run());
        let waits = Session { core_refused: core_refused(true), ..Session::NEW };
        assert_eq!(waits.step(KEY, true, false, true, Some(7)), Step::NeedsStreamline);
        // Streamline there after all: made.
        assert_eq!(waits.step(KEY, true, true, true, Some(7)), Step::Run);
        // No library to try instead: on to the refusal, which says what is missing.
        let none = Session { core_refused: core_refused(false), ..Session::NEW };
        assert_eq!(none.step(KEY, true, false, true, Some(7)), Step::Run);
    }

    #[test]
    fn it_runs_with_another_upscaler_while_frame_generation_has_the_copies_made() {
        use super::super::{DITTO, DLSS, FSR, OWN};
        for (upscaler, for_others, delivered) in [
            (DLSS, false, true),
            (DLSS, true, true),
            (FSR, true, true),
            (DITTO, true, true),
            (FSR, false, false),
            (DITTO, false, false),
            // The title's own upscaler is no dispatch of ours: no copies.
            (OWN, true, false),
            (OWN, false, false),
        ] {
            assert_eq!(delivered_with(upscaler, for_others), delivered, "{upscaler} {for_others}");
            let step = Session::NEW.step(KEY, delivered_with(upscaler, for_others), true, true, Some(7));
            assert_eq!(step, if delivered { Step::Run } else { Step::NotDelivered });
        }
    }

    #[test]
    fn what_is_let_go_waits_for_the_lists_sender_and_is_handed_over_once() {
        let mut leaving = Leaving::NEW;
        assert!(leaving.left().is_none());
        let pass = Arc::new(7u32);
        let mut held = Some(pass.clone());
        assert!(leaving.take(&mut held));
        assert!(held.is_none());
        assert!(!leaving.take(&mut held));
        // Not dropped yet: the list that names it may still have to be sent.
        assert_eq!(Arc::strong_count(&pass), 2);
        let left = leaving.left().expect("the pass let go");
        assert!(leaving.left().is_none());
        assert_eq!(Arc::strong_count(&pass), 2);
        drop(left);
        assert_eq!(Arc::strong_count(&pass), 1);
    }

    #[test]
    fn a_multisampled_picture_cannot_run_but_a_refusal_keeps_its_reason() {
        let step = Session::NEW.step(KEY, true, true, false, Some(7));
        assert_eq!(step, Step::Multisampled);
        assert!(!step.can_run());
        assert_eq!(Session::NEW.step(KEY, true, true, false, None), Step::Multisampled);
        let refused = Session { refused: Some((KEY, "no file".into())), ..Session::NEW };
        assert_eq!(refused.step(KEY, true, true, false, Some(7)), Step::Refused);
    }

    #[test]
    fn only_a_want_of_memory_may_pass() {
        assert!(short_of_memory(&format!("NGX feature 18 {}", result_text(0xBAD0_000D))));
        let error = windows::core::Error::from_hresult(windows::Win32::Foundation::E_OUTOFMEMORY);
        assert!(short_of_memory(&format!("neural output allocation: {error}")));
        assert!(!short_of_memory(&format!("NGX feature 18 {}", result_text(0xBAD0_0001))));
        assert!(!short_of_memory("this card or driver does not support it"));
    }

    #[test]
    fn a_frame_is_taken_once_and_a_menu_is_no_reason_to_let_go() {
        let ran = Session { serial: 7, ..Session::NEW };
        assert_eq!(ran.step(KEY, true, true, true, Some(7)), Step::NoInputs);
        assert_eq!(ran.step(KEY, true, true, true, None), Step::NoInputs);
        assert!(Step::NoInputs.can_run());
        assert_eq!(ran.step(KEY, true, true, true, Some(8)), Step::Run);
    }

    #[test]
    fn memory_goes_only_after_a_rest_that_a_frame_starts_anew() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut since = None;
        assert!(!rested(&mut since, false, at(0)));
        assert!(!rested(&mut since, false, at(9)));
        // Able to run in between: the rest begins again.
        assert!(!rested(&mut since, true, at(9)));
        assert!(!rested(&mut since, false, at(11)));
        assert!(!rested(&mut since, false, at(20)));
        assert!(rested(&mut since, false, at(21)));
        // A long time able to run lets nothing go.
        assert!(!rested(&mut since, true, at(500)));
    }

    #[test]
    fn a_stop_is_told_once_with_its_reason_and_a_start_once() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut r = Report { logged: None, pending: None };
        assert_eq!(r.settle("running here", true, at(0)).as_deref(), Some("running here"));
        assert_eq!(r.settle("running here", true, at(16)), None);
        // One present without a frame, then frames: neither a stop nor a start.
        assert_eq!(r.settle("waiting", false, at(32)), None);
        assert_eq!(r.settle("running here", true, at(48)), None);
        // A menu: told after a second, counted from its own first present.
        assert_eq!(r.settle("waiting", false, at(1100)), None);
        assert_eq!(r.settle("waiting", false, at(2000)), None);
        assert_eq!(r.settle("waiting", false, at(2100)).as_deref(), Some("stopped: waiting"));
        assert_eq!(r.settle("waiting", false, at(9000)), None);
        assert_eq!(r.settle("running here", true, at(9100)).as_deref(), Some("running here"));
        assert_eq!(r.off(), Some("stopped: switched off"));
        assert_eq!(r.off(), None);
        // On again.
        assert_eq!(r.settle("running here", true, at(9200)).as_deref(), Some("running here"));
    }

    #[test]
    fn the_cards_time_goes_back_to_the_lists_own_name_however_the_pass_ends() {
        let names = std::cell::RefCell::new(Vec::new());
        let mark = |name: Option<&'static str>| names.borrow_mut().push(name);
        let early = || {
            let _timed = Timed::begin(&mark);
        };
        early();
        assert_eq!(*names.borrow(), [Some(CARD_NEURAL), None]);
    }
}
