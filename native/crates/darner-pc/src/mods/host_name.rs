//! Ported from Darner's `host_name.rs`.
//!
//! `DARNER_HOST_NAME=<file name>`: the name the process' main module goes by
//! while mods load.
//!
//! Some proxy DLLs and mods only start in a host program they know: in
//! `DllMain` they read their host's file name (`GetModuleFileNameW(NULL)`)
//! and stay inactive in any other process. Windows takes that name from the
//! loader's entry for the main module (`PEB.Ldr`, the entry whose base is
//! `PEB.ImageBaseAddress`). While `mods::load_mods` loads a `winmm.dll`
//! proxy and `mods\`, that entry's `FullDllName` and `BaseDllName` carry the
//! configured file name, in the same folder; afterwards they are put back,
//! so later uses of the program's path see the real one.
//! Unset (the default), the name stays.
//!
//! The folder is `darner.exe`'s in any case: this program lies in `native`
//! below it, and a mod that keeps something beside its host has it there.

use std::path::Path;

/// The configured file name, if it is a usable one.
pub(super) fn configured() -> Option<String> {
    let value = std::env::var("DARNER_HOST_NAME").ok()?;
    let name = value.trim();
    if name.is_empty() {
        return None;
    }
    if !valid(name) {
        tracing::warn!(
            value = name,
            "DARNER_HOST_NAME is not a plain file name (e.g. `host.exe`): ignored"
        );
        return None;
    }
    Some(name.to_owned())
}

/// A file name only: no folder, drive or stream part, at most 200 UTF-16
/// units, and not `.`/`..`.
pub(super) fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.encode_utf16().count() <= 200
        && name != "."
        && name != ".."
        && !name.chars().any(|c| {
            matches!(
                c,
                '\\' | '/' | ':' | '\0' | '<' | '>' | '"' | '|' | '?' | '*'
            )
        })
}

/// The folder part of `full` (up to and with its last separator) followed by `name`.
pub(super) fn with_file_name(full: &[u16], name: &str) -> Vec<u16> {
    let cut = full
        .iter()
        .rposition(|&c| c == u16::from(b'\\') || c == u16::from(b'/'))
        .map_or(0, |i| i + 1);
    let mut out = full[..cut].to_vec();
    out.extend(name.encode_utf16());
    out
}

#[cfg(windows)]
use imp::rename_main_module;
#[cfg(windows)]
pub(crate) use imp::list_size;

#[cfg(not(windows))]
fn rename_main_module(_folder: Option<&Path>, _name: &str) -> Option<()> {
    None
}

/// Keeps the main module under `DARNER_HOST_NAME` until dropped (see `apply`).
pub(super) struct Guard {
    /// Held for its drop, which restores the main module's name.
    #[cfg(windows)]
    _renamed: Option<imp::Renamed>,
}

/// Shows the main module as `DARNER_HOST_NAME` when that is set and usable,
/// and in `darners`, the folder of `darner.exe`, if it lies elsewhere.
///
/// (A proxy reads its host's name once, when it loads.)
pub(super) fn apply(darners: Option<&Path>) -> Guard {
    let own = std::env::current_exe().ok();
    let folder = darners.filter(|&folder| own.as_deref().and_then(Path::parent) != Some(folder));
    let named = configured();
    let own_name = || Some(own.as_deref()?.file_name()?.to_str()?.to_owned());
    let Some(name) = named.clone().or_else(|| folder.and_then(|_| own_name())) else {
        return Guard {
            #[cfg(windows)]
            _renamed: None,
        };
    };
    let renamed = rename_main_module(folder, &name);
    if renamed.is_some() && named.is_none() {
        tracing::info!("mods: they see this program in darner.exe's folder while they load");
    } else if renamed.is_some() {
        tracing::info!(name = %name, "main module shown under DARNER_HOST_NAME until the mods are loaded");
    } else {
        tracing::warn!(name = %name, "mods: main module entry not found, its name and folder stay as they are");
    }
    Guard {
        #[cfg(windows)]
        _renamed: renamed,
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::Path;

    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    /// `UNICODE_STRING`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *mut u16,
    }

    // x64 layouts (stable since Windows XP x64, and Wine's).
    const PEB_IMAGE_BASE: usize = 0x10;
    const PEB_LDR: usize = 0x18;
    const LDR_IN_LOAD_ORDER: usize = 0x10;
    const ENTRY_DLL_BASE: usize = 0x30;
    const ENTRY_SIZE: usize = 0x40;
    const ENTRY_FULL_NAME: usize = 0x48;
    const ENTRY_BASE_NAME: usize = 0x58;

    type LockFn = unsafe extern "system" fn(u32, *mut u32, *mut usize) -> i32;
    type UnlockFn = unsafe extern "system" fn(u32, usize) -> i32;

    /// The loader lock, held while the entry's names are swapped, so that no
    /// other thread's loader call reads a half-written pair.
    struct LoaderLock {
        unlock: UnlockFn,
        cookie: usize,
    }

    impl LoaderLock {
        fn take() -> Option<Self> {
            let ntdll: Vec<u16> = "ntdll.dll".encode_utf16().chain(Some(0)).collect();
            // SAFETY: NUL-terminated name; ntdll is in every process.
            let module = unsafe { GetModuleHandleW(ntdll.as_ptr()) };
            if module.is_null() {
                return None;
            }
            // SAFETY: exported by ntdll with these signatures.
            let (lock, unlock) = unsafe {
                (
                    GetProcAddress(module, c"LdrLockLoaderLock".as_ptr().cast())?,
                    GetProcAddress(module, c"LdrUnlockLoaderLock".as_ptr().cast())?,
                )
            };
            // SAFETY: the two have the signatures above.
            let (lock, unlock): (LockFn, UnlockFn) =
                unsafe { (std::mem::transmute(lock), std::mem::transmute(unlock)) };
            let mut cookie = 0usize;
            // SAFETY: flags 0 (wait, return status), no state out.
            let status = unsafe { lock(0, std::ptr::null_mut(), &mut cookie) };
            (status >= 0).then_some(Self { unlock, cookie })
        }
    }

    impl Drop for LoaderLock {
        fn drop(&mut self) {
            // SAFETY: the cookie of our own lock.
            unsafe { (self.unlock)(0, self.cookie) };
        }
    }

    fn peb() -> *const u8 {
        let peb: *const u8;
        // SAFETY: on x64 Windows `gs:[0x60]` is the current PEB.
        unsafe {
            core::arch::asm!("mov {}, gs:[0x60]", out(reg) peb, options(nostack, readonly, preserves_flags))
        };
        peb
    }

    /// The loader entry of the main module. Called with the loader lock held.
    unsafe fn main_entry() -> Option<*mut u8> {
        // SAFETY: the PEB is the process' own; the lock is the caller's.
        unsafe { entry_of(*(peb().add(PEB_IMAGE_BASE) as *const usize)) }
    }

    /// The loader entry of the module at `base`. Called with the loader lock held.
    unsafe fn entry_of(base: usize) -> Option<*mut u8> {
        let peb = peb();
        // SAFETY: the PEB is the process' own; its fields are pointers.
        unsafe {
            let ldr = *(peb.add(PEB_LDR) as *const *mut u8);
            if ldr.is_null() {
                return None;
            }
            let head = ldr.add(LDR_IN_LOAD_ORDER);
            let mut link = *(head as *const *mut u8);
            while !link.is_null() && link != head {
                if *(link.add(ENTRY_DLL_BASE) as *const usize) == base {
                    return Some(link);
                }
                link = *(link as *const *mut u8);
            }
        }
        None
    }

    /// Gives the module at `base` the size `size` in Windows' list of modules, which `GetModuleInformation` and the module snapshots read, and says
    /// what it had there.
    pub(crate) fn list_size(base: usize, size: u32) -> Option<u32> {
        let _lock = LoaderLock::take()?;
        // SAFETY: the loader lock is held; the field is the entry's own.
        unsafe { entry_of(base).map(|entry| (entry.add(ENTRY_SIZE) as *mut u32).replace(size)) }
    }

    fn leaked(text: Vec<u16>) -> UnicodeString {
        let length = (text.len() * 2) as u16;
        let mut text = text;
        text.push(0);
        let buffer = Box::leak(text.into_boxed_slice()).as_mut_ptr();
        UnicodeString {
            length,
            maximum_length: length + 2,
            buffer,
        }
    }

    /// The main module under another file name, until this is dropped.
    pub struct Renamed {
        entry: *mut u8,
        full: UnicodeString,
        base: UnicodeString,
    }

    /// Shows the main module as `name` in `folder` (`None`: in its own).
    /// `None` when its loader entry is not found.
    pub fn rename_main_module(folder: Option<&Path>, name: &str) -> Option<Renamed> {
        let _lock = LoaderLock::take()?;
        // SAFETY: the loader lock is held; the entry's strings are its own
        // UNICODE_STRINGs. The new buffers are leaked, so a reader that kept
        // a pointer to one never sees freed memory.
        unsafe {
            let entry = main_entry()?;
            let full_at = entry.add(ENTRY_FULL_NAME) as *mut UnicodeString;
            let base_at = entry.add(ENTRY_BASE_NAME) as *mut UnicodeString;
            let full = *full_at;
            let base = *base_at;
            let old: &[u16] = if full.buffer.is_null() {
                &[]
            } else {
                std::slice::from_raw_parts(full.buffer, usize::from(full.length / 2))
            };
            let shown = match folder {
                Some(folder) => folder.join(name).as_os_str().encode_wide().collect(),
                None => super::with_file_name(old, name),
            };
            full_at.write(leaked(shown));
            base_at.write(leaked(name.encode_utf16().collect()));
            Some(Renamed { entry, full, base })
        }
    }

    impl Drop for Renamed {
        fn drop(&mut self) {
            let lock = LoaderLock::take();
            if lock.is_none() {
                tracing::warn!("loader lock not taken; restoring the main module's name anyway");
            }
            // SAFETY: the entry found by `rename_main_module`; loader entries
            // of the main module live for the whole process.
            unsafe {
                (self.entry.add(ENTRY_FULL_NAME) as *mut UnicodeString).write(self.full);
                (self.entry.add(ENTRY_BASE_NAME) as *mut UnicodeString).write(self.base);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_file_names_only() {
        assert!(valid("host.exe"));
        assert!(valid("my host.exe"));
        assert!(!valid(""));
        assert!(!valid(".."));
        assert!(!valid("a\\b.exe"));
        assert!(!valid("a/b.exe"));
        assert!(!valid("C:b.exe"));
        assert!(!valid("b.exe:stream"));
        assert!(!valid(&"x".repeat(201)));
    }

    #[test]
    fn keeps_the_folder() {
        let full: Vec<u16> = "C:\\games\\darner\\bin\\darner.exe".encode_utf16().collect();
        let out = String::from_utf16(&with_file_name(&full, "host.exe")).unwrap();
        assert_eq!(out, "C:\\games\\darner\\bin\\host.exe");
        let bare: Vec<u16> = "darner.exe".encode_utf16().collect();
        assert_eq!(
            String::from_utf16(&with_file_name(&bare, "host.exe")).unwrap(),
            "host.exe"
        );
    }

    #[cfg(windows)]
    fn module_file_name() -> String {
        use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
        let mut buf = [0u16; 1024];
        // SAFETY: our own buffer and its length.
        let n =
            unsafe { GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) };
        String::from_utf16_lossy(&buf[..n as usize])
    }

    /// What a mod reads in `DllMain`, while renamed and after.
    #[cfg(windows)]
    #[test]
    fn module_file_name_follows_and_comes_back() {
        // In a process of its own: other tests ask for this program's path meanwhile.
        const ALONE: &str = "DARNER_TEST_HOST_NAME_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let test = "mods::host_name::tests::module_file_name_follows_and_comes_back";
            let ended = std::process::Command::new(std::env::current_exe().unwrap()).args([test, "--exact", "--nocapture"]).env(ALONE, "1").output().unwrap();
            let said = String::from_utf8_lossy(&ended.stdout);
            assert!(ended.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ended.stderr));
            return;
        }
        let before = module_file_name();
        let folder = &before[..before.rfind('\\').map_or(0, |i| i + 1)];
        {
            let _renamed = rename_main_module(None, "darner-host-test.exe").expect("main module entry");
            assert_eq!(module_file_name(), format!("{folder}darner-host-test.exe"));
        }
        {
            // In the folder of `darner.exe`, one up.
            let _renamed = apply(Some(Path::new(r"C:\Games\Darner")));
            let name = &before[folder.len()..];
            assert_eq!(module_file_name(), format!(r"C:\Games\Darner\{name}"));
        }
        assert_eq!(module_file_name(), before);
    }
}
