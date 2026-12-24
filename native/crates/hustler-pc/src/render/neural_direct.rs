//! The library of Darner's releases for neural rendering, called past NGX, which refuses it: nobody signed it. From Darner's `dlss/neural.rs`
//! (GPL-3.0-or-later).
//!
//! Asked where NGX has nothing that works; `LARP_DLSS5_DIRECT=0` leaves it out. In Darner's own renderer the card's device was lost with it within half
//! a minute unless Streamline presented the frames. Here, on an RTX 5070, it worked on 10,847 pictures of 2560x1440 in 75 s without that
//! (`neural_tests.rs`). If the device is lost all the same, the next start has neural rendering off (`neural::lost`). The file is the player's, is never
//! changed, and counts only if it is exactly the one Darner knows. It answers only a caller of a certain name, so the calls go through a small library of
//! ours (`forward/nvngx.rs`), which is in the program and is written beside it.
use std::ffi::{CStr, c_void};
use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::core::Interface;

use super::dlss::{ONE, held, well};

const FORWARDER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hustler_nvngx.dll"));
pub(super) const SIZE: u64 = 276_162_560;
const SHA256: [u8; 32] = [
    0xcd, 0xfa, 0x6c, 0x1e, 0xc7, 0x84, 0x86, 0x71, 0x82, 0x16, 0x4c, 0x78, 0x36, 0xf3, 0x24, 0xf0, 0x87, 0xb5, 0xc9, 0xf3, 0x74, 0xd0, 0xc9, 0xfe, 0x46,
    0xf5, 0x49, 0x99, 0xfe, 0xab, 0xf3, 0xed,
];

type Create = unsafe extern "C" fn(usize, *mut c_void, i32, *mut c_void, *mut *mut c_void) -> u32;
type Evaluate = unsafe extern "C" fn(usize, *mut c_void, *const c_void, *const c_void, *const c_void) -> u32;
type Release = unsafe extern "C" fn(usize, *mut c_void) -> u32;
/// (The library takes the version before the parameters, NGX the other way round.)
type Init = unsafe extern "C" fn(usize, u64, *const u16, *mut c_void, u32, *const c_void) -> u32;

/// The library's functions, and ours that call them.
pub(super) struct Direct {
    create: (Create, usize),
    evaluate: (Evaluate, usize),
    release: (Release, usize),
}

impl Direct {
    /// # Safety
    /// As for NGX's own: an open list, parameters of NGX's, a place for the answer.
    pub(super) unsafe fn create(&self, list: *mut c_void, feature: i32, params: *mut c_void, handle: *mut *mut c_void) -> u32 {
        // SAFETY: the caller's.
        unsafe { self.create.0(self.create.1, list, feature, params, handle) }
    }

    /// # Safety
    /// An open list, a handle of [`Direct::create`]'s, and parameters of NGX's.
    pub(super) unsafe fn evaluate(&self, list: *mut c_void, handle: *const c_void, params: *const c_void) -> u32 {
        // SAFETY: the caller's.
        unsafe { self.evaluate.0(self.evaluate.1, list, handle, params, std::ptr::null()) }
    }

    /// # Safety
    /// A handle of [`Direct::create`]'s that no list on its way uses.
    pub(super) unsafe fn release(&self, handle: *mut c_void) {
        // SAFETY: the caller's.
        unsafe { self.release.0(self.release.1, handle) };
    }
}

pub(super) fn wanted() -> bool {
    static WANTED: OnceLock<bool> = OnceLock::new();
    *WANTED.get_or_init(|| std::env::var_os("LARP_DLSS5_DIRECT").is_none_or(|v| v != "0"))
}

/// Loaded once, from `file`, or why not.
pub(super) fn get(device: &ID3D12Device, file: Option<PathBuf>) -> Result<&'static Direct, String> {
    static DIRECT: OnceLock<Result<Direct, String>> = OnceLock::new();
    DIRECT.get_or_init(|| load(device, &file.ok_or("Darner's file is not there")?)).as_ref().map_err(Clone::clone)
}

fn load(device: &ID3D12Device, file: &Path) -> Result<Direct, String> {
    let say = |what: &str| format!("{}: {what}", file.display());
    // (Nobody else writes it between the look and the load.)
    let mut open = std::fs::OpenOptions::new().read(true).share_mode(1).open(file).map_err(|e| say(&e.to_string()))?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut open, &mut bytes).map_err(|e| say(&e.to_string()))?;
    if !known(&bytes) {
        return Err(say("it is not the file Darner knows"));
    }
    drop(bytes);
    // (Beside this program: the player's folder with the file stays as it is.)
    let ours = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("hustler_nvngx.dll");
    if std::fs::read(&ours).ok().as_deref() != Some(FORWARDER) {
        std::fs::write(&ours, FORWARDER).map_err(|e| format!("{} is not written: {e}", ours.display()))?;
    }
    let (library, ours) = (module(file)?, module(&ours)?);
    // SAFETY: the exports by their declarations, here and in `forward/nvngx.rs`.
    let (init, direct) = unsafe {
        (
            std::mem::transmute::<usize, Init>(export(ours, c"hustler_nr_init")?),
            Direct {
                create: (std::mem::transmute::<usize, Create>(export(ours, c"hustler_nr_create")?), export(library, c"NVSDK_NGX_D3D12_CreateFeature")?),
                evaluate: (std::mem::transmute::<usize, Evaluate>(export(ours, c"hustler_nr_evaluate")?), export(library, c"NVSDK_NGX_D3D12_EvaluateFeature")?),
                release: (std::mem::transmute::<usize, Release>(export(ours, c"hustler_nr_release")?), export(library, c"NVSDK_NGX_D3D12_ReleaseFeature")?),
            },
        )
    };
    let begin = export(library, c"NVSDK_NGX_D3D12_Init_Ext")?;
    let data = wide(&std::env::temp_dir());
    let _one = held(&ONE);
    // SAFETY: a live device, a text with an end.
    let said = unsafe { init(begin, 0, data.as_ptr(), device.as_raw(), 0x15, std::ptr::null()) };
    if !well(said) {
        return Err(say(&format!("it does not begin ({said:#x})")));
    }
    tracing::info!("neural rendering: {} is called past NGX", file.display());
    Ok(direct)
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// A library that stays, with what it needs from its own folder and Windows' only.
fn module(path: &Path) -> Result<usize, String> {
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    // SAFETY: a full path with an end.
    let module = unsafe { LoadLibraryExW(wide(path).as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() { Err(format!("{} is not loaded: {}", path.display(), std::io::Error::last_os_error())) } else { Ok(module as usize) }
}

fn export(module: usize, name: &CStr) -> Result<usize, String> {
    // SAFETY: a library that stays, a text with an end.
    let found = unsafe { windows_sys::Win32::System::LibraryLoader::GetProcAddress(module as _, name.as_ptr().cast()) };
    found.map(|f| f as usize).ok_or_else(|| format!("there is no {}", name.to_string_lossy()))
}

fn known(bytes: &[u8]) -> bool {
    use windows_sys::Win32::Security::Cryptography::CryptHashCertificate2;
    if bytes.len() as u64 != SIZE {
        return false;
    }
    let algorithm: Vec<u16> = "SHA256\0".encode_utf16().collect();
    let (mut hash, mut size) = ([0u8; 32], 32);
    // SAFETY: a text with an end; both places live through the call.
    let done = unsafe { CryptHashCertificate2(algorithm.as_ptr(), 0, std::ptr::null(), bytes.as_ptr(), bytes.len() as u32, hash.as_mut_ptr(), &mut size) };
    done != 0 && size == 32 && hash == SHA256
}
