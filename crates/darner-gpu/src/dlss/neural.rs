//! Optional NGX neural rendering. The regular DLSS paths retain their original
//! inputs unless a separate NR evaluation completes successfully.
use super::*;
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
    use windows_sys::Win32::Security::WinTrust::*;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    let folder = super::model_folder()?;
    let path = format!(r"{}\{}", folder.trim_end_matches('\\'), LIBRARY);
    let w: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    // Check the DLL's Authenticode signature before loading it (same as the Streamline path).
    // DARNER_STREAMLINE_VERIFY=0 opts out (consistent with that variable's meaning).
    if std::env::var("DARNER_STREAMLINE_VERIFY").is_ok_and(|v| v.trim() == "0") {
        tracing::warn!("DLSS 5 direct: {LIBRARY} signature not checked (DARNER_STREAMLINE_VERIFY=0)");
    } else {
        let mut info = WINTRUST_FILE_INFO {
            cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: w.as_ptr(),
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
        // SAFETY: closes the state the first call opened.
        unsafe { WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast()) };
        if code != 0 {
            tracing::info!(
                "DLSS 5 direct: {LIBRARY} is not validly signed ({:#x}); not loading it",
                code as u32
            );
            return None;
        }
    }
    // Load from its own folder and System32 only, never the current folder.
    // SAFETY: a NUL-terminated full path.
    let module = unsafe { LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        tracing::info!("DLSS 5 direct: could not load {LIBRARY} from the model folder");
        return None;
    }
    let forwarder = load_forwarder(std::path::Path::new(&folder))?;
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
    tracing::info!("DLSS 5 direct: {LIBRARY} loaded from the model folder");
    // Patch the architecture gate inside the loaded DLL so non-Blackwell cards can proceed.
    // The check at CreateFeature reads the GPU architecture from an NGX internal vtable and
    // returns 0xbad00001 for anything other than 0x1b0 (Blackwell). We redirect the bad-path
    // log stub to the success path, with edi set to 0x1b0 so internal arch-dependent code
    // treats the card as Blackwell. NVIDIA's on-disk file is not changed.
    patch_nr_arch_gate(module);
    patch_nr_arch_gate2(module);
    Some(direct)
}

/// In-memory patch for the Blackwell-only architecture gate in a loaded `nvngx_dlssnr.dll`.
///
/// Scans executable sections for the 15-byte signature:
///   `cmp eax, 0x140`         (3D 40 01 00 00)
///   `jge short +disp`        (7D ??)
///   `mov [rsp+28h], 0x1b0`   (C7 44 24 28 B0 01 00 00)
///
/// Replaces the `mov [rsp+28h], 0x1b0` with:
///   `mov edi, 0x1b0`         (BF B0 01 00 00) — spoof: tell the DLL we are Blackwell
///   `jmp short <success>`    (EB ??)          — skip the error log and 0xbad00001 return
///   `nop`                    (90)
///
/// The displacement for the new jmp is derived from the existing jge displacement so the
/// patch stays correct even if surrounding code is reordered in a DLL update (the sig scan
/// finds it regardless of RVA).
fn patch_nr_arch_gate(module: *mut std::ffi::c_void) {
    use windows_sys::Win32::System::Memory::{VirtualProtect, PAGE_EXECUTE_READWRITE};
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let base = module as usize;
    // Validate DOS/NT headers.
    // SAFETY: module is a valid loaded image; every dereference stays inside the mapped range
    // that the OS guarantees for a successfully loaded DLL (we check each header magic first).
    if base == 0 { return; }
    let dos_magic = unsafe { *(base as *const u16) };
    if dos_magic != 0x5A4D { return; }
    let nt_offset = unsafe { *((base + 0x3C) as *const u32) } as usize;
    let nt = base + nt_offset;
    let pe_sig = unsafe { *(nt as *const u32) };
    if pe_sig != 0x0000_4550 { return; }
    let machine = unsafe { *((nt + 4) as *const u16) };
    if machine != 0x8664 { return; } // AMD64 only
    let section_count = unsafe { *((nt + 6) as *const u16) } as usize;
    let opt_size = unsafe { *((nt + 20) as *const u16) } as usize;
    let sections_ptr = nt + 24 + opt_size;

    // The 7-byte prefix we validate before the patch point.
    // cmp eax, 0x140 (5) + jge short ?? (2); the jge displacement byte is kept flexible.
    const PREFIX: [u8; 5] = [0x3D, 0x40, 0x01, 0x00, 0x00];
    const JGE_OPCODE: u8 = 0x7D;
    // The 8-byte target we scan for: `mov dword ptr [rsp+28h], 0x1b0`
    const TARGET: [u8; 8] = [0xC7, 0x44, 0x24, 0x28, 0xB0, 0x01, 0x00, 0x00];
    // Already-patched head (first 2 bytes of our patch)
    const PATCHED: [u8; 2] = [0xBF, 0xB0];

    const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
    for i in 0..section_count {
        let sec = sections_ptr + i * 40;
        let characteristics = unsafe { *((sec + 36) as *const u32) };
        if (characteristics & IMAGE_SCN_MEM_EXECUTE) == 0 { continue; }
        let virt_size = unsafe { *((sec + 8) as *const u32) } as usize;
        let virt_addr = unsafe { *((sec + 12) as *const u32) } as usize;
        if virt_size < TARGET.len() + 7 { continue; }
        let sec_va = base + virt_addr;
        // SAFETY: virt_size bytes starting at sec_va are readable mapped memory for a loaded image.
        let sec_bytes = unsafe { std::slice::from_raw_parts(sec_va as *const u8, virt_size) };
        // Scan for TARGET; check 7 bytes before it for the prefix + jge.
        for j in 7..(sec_bytes.len().saturating_sub(TARGET.len())) {
            if sec_bytes[j..j + TARGET.len()] != TARGET { continue; }
            // Check already-patched (idempotent).
            if sec_bytes[j..j + 2] == PATCHED { return; }
            // Validate prefix: cmp eax, 0x140 at j-7, jge opcode at j-2.
            if sec_bytes[j - 7..j - 2] != PREFIX { continue; }
            if sec_bytes[j - 2] != JGE_OPCODE { continue; }
            // jge displacement byte at j-1; success path VA = (sec_va+j) + disp.
            let jge_disp = sec_bytes[j - 1] as usize;
            if jge_disp < 7 { continue; } // sanity
            // Our jmp short from (patch+5): disp = jge_disp - 7.
            let jmp_disp = (jge_disp - 7) as u8;
            let patch: [u8; 8] = [
                0xBF, 0xB0, 0x01, 0x00, 0x00, // mov edi, 0x1b0  (Blackwell arch code)
                0xEB, jmp_disp,                 // jmp short <success path>
                0x90,                           // nop
            ];
            let patch_va = sec_va + j;
            let mut old_prot = 0u32;
            // SAFETY: patch_va is in a valid executable section of a loaded module.
            if unsafe { VirtualProtect(patch_va as *mut _, 8, PAGE_EXECUTE_READWRITE, &mut old_prot) } == 0 {
                tracing::warn!("DLSS 5 direct: arch gate found but VirtualProtect failed");
                return;
            }
            unsafe { std::ptr::copy_nonoverlapping(patch.as_ptr(), patch_va as *mut u8, 8) };
            unsafe { VirtualProtect(patch_va as *mut _, 8, old_prot, &mut old_prot) };
            unsafe { FlushInstructionCache(GetCurrentProcess(), patch_va as *const _, 8) };
            tracing::info!("DLSS 5 direct: arch gate patched (all cards enabled)");
            return;
        }
    }
    tracing::warn!("DLSS 5 direct: arch gate not found (DLL version changed?)");
}

/// In-memory patch for the second arch gate in a loaded `nvngx_dlssnr.dll`.
///
/// On toggle (feature re-create after release) the feature-creation cache function at
/// RVA 0x21000 loads the real GPU arch code from a stack parameter into both ESI and R14D.
/// ESI is stored into the feature struct; R14D is later loaded into ESI again before being
/// passed as a pointer to an ntdll sync primitive, causing an access violation at [arch+0xf].
///
/// Signature (13 bytes, unique in the DLL):
///   `mov esi,  [rbp+138h]`  (8B B5 38 01 00 00)
///   `mov r14d, [rbp+130h]`  (44 8B B5 30 01 00 00)
///
/// Replaces all 13 bytes:
///   `mov esi,  0x1b0`  (BE B0 01 00 00)      — Blackwell arch code
///   `nop`              (90)                   — pad to 6 bytes
///   `mov r14d, 0x1b0`  (41 BE B0 01 00 00)   — also force R14D
///   `nop`              (90)                   — pad to 7 bytes
fn patch_nr_arch_gate2(module: *mut std::ffi::c_void) {
    use windows_sys::Win32::System::Memory::{VirtualProtect, PAGE_EXECUTE_READWRITE};
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let base = module as usize;
    if base == 0 { return; }
    // SAFETY: module is a valid loaded image.
    let dos_magic = unsafe { *(base as *const u16) };
    if dos_magic != 0x5A4D { return; }
    let nt_offset = unsafe { *((base + 0x3C) as *const u32) } as usize;
    let nt = base + nt_offset;
    let pe_sig = unsafe { *(nt as *const u32) };
    if pe_sig != 0x0000_4550 { return; }
    let machine = unsafe { *((nt + 4) as *const u16) };
    if machine != 0x8664 { return; }
    let section_count = unsafe { *((nt + 6) as *const u16) } as usize;
    let opt_size = unsafe { *((nt + 20) as *const u16) } as usize;
    let sections_ptr = nt + 24 + opt_size;

    // 13-byte unique signature: mov esi,[rbp+138h] + mov r14d,[rbp+130h]
    const SIG: [u8; 13] = [
        0x8B, 0xB5, 0x38, 0x01, 0x00, 0x00, // mov esi, [rbp+0x138]
        0x44, 0x8B, 0xB5, 0x30, 0x01, 0x00, 0x00, // mov r14d, [rbp+0x130]
    ];
    // Already-patched head
    const PATCHED: [u8; 2] = [0xBE, 0xB0];
    // All 13 bytes: mov esi,0x1b0 + nop + mov r14d,0x1b0 + nop
    const PATCH: [u8; 13] = [
        0xBE, 0xB0, 0x01, 0x00, 0x00, // mov esi, 0x1b0
        0x90,                           // nop
        0x41, 0xBE, 0xB0, 0x01, 0x00, 0x00, // mov r14d, 0x1b0
        0x90,                           // nop
    ];

    const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
    for i in 0..section_count {
        let sec = sections_ptr + i * 40;
        let characteristics = unsafe { *((sec + 36) as *const u32) };
        if (characteristics & IMAGE_SCN_MEM_EXECUTE) == 0 { continue; }
        let virt_size = unsafe { *((sec + 8) as *const u32) } as usize;
        let virt_addr = unsafe { *((sec + 12) as *const u32) } as usize;
        if virt_size < SIG.len() { continue; }
        let sec_va = base + virt_addr;
        // SAFETY: virt_size bytes starting at sec_va are readable mapped memory.
        let sec_bytes = unsafe { std::slice::from_raw_parts(sec_va as *const u8, virt_size) };
        for j in 0..(sec_bytes.len().saturating_sub(SIG.len())) {
            if sec_bytes[j..j + SIG.len()] != SIG { continue; }
            if sec_bytes[j..j + 2] == PATCHED { return; }
            let patch_va = sec_va + j;
            let mut old_prot = 0u32;
            // SAFETY: patch_va is in a valid executable section of a loaded module.
            if unsafe { VirtualProtect(patch_va as *mut _, 13, PAGE_EXECUTE_READWRITE, &mut old_prot) } == 0 {
                tracing::warn!("DLSS 5 direct: arch gate 2 found but VirtualProtect failed");
                return;
            }
            unsafe { std::ptr::copy_nonoverlapping(PATCH.as_ptr(), patch_va as *mut u8, 13) };
            unsafe { VirtualProtect(patch_va as *mut _, 13, old_prot, &mut old_prot) };
            unsafe { FlushInstructionCache(GetCurrentProcess(), patch_va as *const _, 13) };
            tracing::info!("DLSS 5 direct: arch gate 2 patched (toggle crash fixed)");
            return;
        }
    }
    tracing::warn!("DLSS 5 direct: arch gate 2 not found (DLL version changed?)");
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
    if super::upscaler() != super::DLSS {
        return "Select DLSS under Picture > Upscaler to use DLSS 5".into();
    }
    let s = STATUS.lock().unwrap_or_else(|e| e.into_inner());
    if s.is_empty() {
        "DLSS 5: waiting for a DLSS frame".into()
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
    if !file {
        return format!("{LIBRARY} is not in the DLSS model folder; start the game again, and if it stays, fetch DLSS again in F1");
    }
    if available == Some(0) {
        return "this card or driver does not support it".to_owned();
    }
    format!("NGX refused it ({result})")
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

/// The pass as made for one picture: the feature and the texture it writes.
struct Pass {
    feature: std::mem::ManuallyDrop<Feature>,
    output: ID3D12Resource,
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
/// What a pass is made for: the switch's epoch, the picture's size and format, the preset.
type Key = (u64, [u32; 2], i32, u32);
#[derive(Default)]
struct Session {
    pass: Option<Arc<Pass>>,
    refused: Option<Key>,
    /// Presents the pass ran at, for its history.
    frames: u64,
    /// The inputs' serial the pass last ran with (`crate::dlssfg::neural_inputs`).
    serial: u64,
}
static SESSION: Mutex<Session> = Mutex::new(Session { pass: None, refused: None, frames: 0, serial: 0 });
/// The frame's depth and motion vectors for the present that comes (`frame_inputs`).
static INPUTS: Mutex<Option<crate::dlssfg::NeuralInputs>> = Mutex::new(None);

/// Whether the pass is asked for (the frame's depth and motion vectors are then kept for
/// the present, as for frame generation: `crate::dlssfg::dispatched`).
pub(crate) fn enabled() -> bool {
    ENABLED.load(Relaxed) && super::upscaler() == super::DLSS
}

/// Before the present hands the frame on: the frame's depth and motion vectors are read
/// while they are there (frame generation's present takes them).
pub(crate) fn frame_inputs() {
    if !ENABLED.load(Relaxed) {
        return;
    }
    *INPUTS.lock().unwrap_or_else(|e| e.into_inner()) = crate::dlssfg::neural_inputs();
}

fn surface(device: &ID3D12Device, [w, h]: [u32; 2], format: DXGI_FORMAT) -> Result<ID3D12Resource, String> {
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
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            None,
            &mut result,
        )
    }
    .map_err(|e| format!("neural output allocation: {e}"))?;
    let result = result.ok_or("no neural output")?;
    crate::hostmem::committed(crate::hostmem::Pool::Textures, &heap, &result);
    Ok(result)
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

/// The format a texture of ours has for a picture of `format`: the same, the plain one of
/// an sRGB format (one cannot be written through an unordered access view; a copy between
/// the two is allowed).
fn written_format(format: DXGI_FORMAT) -> DXGI_FORMAT {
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
/// off, has no inputs of this frame, or was refused: the picture stays as it is.
///
/// It ran in the upscaler's dispatch at first, on the scene's colour before tone mapping,
/// which the library takes for display colour: a picture in rainbow colours.
pub(crate) fn at_present(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    shown: &crate::resource::HostTexture,
    size: [u32; 2],
) {
    if !ENABLED.load(Relaxed) {
        RUNNING.store(false, Relaxed);
        let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pass) = session.pass.take() {
            crate::host::retire(pass);
        }
        return;
    }
    let say = |text: String| {
        let mut status = STATUS.lock().unwrap_or_else(|e| e.into_inner());
        if *status != text {
            tracing::info!("DLSS 5: {text}");
            *status = text;
        }
    };
    let Some(ngx) = super::ngx() else { return say("waiting for DLSS to be ready".into()) };
    let Some(inputs) = INPUTS.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return say("waiting for a DLSS frame (no depth and motion vectors yet)".into());
    };
    let Ok(list7) = list.cast::<ID3D12GraphicsCommandList7>() else { return };
    // SAFETY: a live texture.
    let desc = unsafe { shown.texture.GetDesc() };
    if desc.Width != u64::from(size[0]) || desc.Height != size[1] || desc.SampleDesc.Count != 1 {
        return say(format!("the picture is {}x{}, not the output's {}x{}; left as it is", desc.Width, desc.Height, size[0], size[1]));
    }
    let o = *OPTIONS.lock().unwrap_or_else(|e| e.into_inner());
    let key: Key = (EPOCH.load(Relaxed), size, desc.Format.0, o.preset);
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if session.refused == Some(key) {
        return;
    }
    // A frame with no new depth and motion vectors (a menu, a movie): left as it is.
    if inputs.serial == session.serial {
        return;
    }
    let fail = |s: &mut Session, reason: String| {
        s.refused = Some(key);
        RUNNING.store(false, Relaxed);
        if let Some(pass) = s.pass.take() {
            crate::host::retire(pass);
        }
        tracing::warn!(%reason, "DLSS 5 unavailable, the picture is shown as it is");
        *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = format!("DLSS 5 unavailable: {reason}");
    };
    if session.pass.as_ref().is_none_or(|p| p.key != key) {
        if let Some(pass) = session.pass.take() {
            crate::host::retire(pass);
        }
        library_in_place();
        // Before the feature: a failure after it would have to know who made it.
        let output = match surface(&host.device, size, written_format(desc.Format)) {
            Ok(r) => r,
            Err(e) => return fail(&mut session, e),
        };
        // The NGX core first. Where it refuses, the library's own API.
        let (feature, direct) = match create(ngx, list, size, o.preset) {
            Ok(f) => (f, None),
            Err(core_err) => {
                let Some(d) = DIRECT_NR.get_or_init(|| load_direct_nr(&host.device)).as_ref() else {
                    return fail(&mut session, why_not(ngx, core_err));
                };
                match create_direct(ngx, d, list, size, o.preset) {
                    Ok(f) => (f, Some(d)),
                    Err(direct_err) => {
                        tracing::warn!(%direct_err, "DLSS 5 direct: refused");
                        return fail(&mut session, why_not(ngx, core_err));
                    }
                }
            }
        };
        let via = if direct.is_some() { "direct DLL" } else { "NGX core" };
        tracing::info!(?size, format = desc.Format.0, render = ?inputs.render, %via, "DLSS 5: the pass is made for the picture as shown");
        session.pass = Some(Arc::new(Pass { feature: std::mem::ManuallyDrop::new(feature), output, key, direct }));
        session.refused = None;
        session.frames = 0;
    }
    let Some(pass) = session.pass.clone() else { return };
    // Held until the list has run.
    crate::host::retire(pass.clone());
    crate::host::retire(inputs.copies.clone());
    let f = &pass.feature;
    let map = Map { params: f.params as *mut Params, layout: ngx.layout };
    session.frames += 1;
    let frame = session.frames;
    // The picture where a shader of the library's reads it.
    let (read, unread) = crate::barriers::bracket(shown, crate::barriers::ACCESS_SHADER_RESOURCE);
    crate::barriers::record_known(&list7, &read);
    let result = {
        let _guard = lock();
        let (depth, vectors) = inputs.copies.textures();
        bind(
            &map,
            [&shown.texture, &pass.output, depth, vectors],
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
        // through unordered access; all live until the list has run (retired above).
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
    crate::barriers::record_known(&list7, &unread);
    if !succeeded(result) {
        return fail(&mut session, result_text(result));
    }
    session.serial = inputs.serial;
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
    drop(session);
    RUNNING.store(true, Relaxed);
    say("running on the picture as shown".into());
}
