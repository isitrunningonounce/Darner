//! Whether a mod has a hand in what is read from files.
//!
//! Such a mod puts a function of its own where `kernelbase.dll` keeps the address of `NtReadFile`, through which every `ReadFile` goes, and
//! changes what was read before it returns. It can do that only to a read that has ended by then: a file opened for overlapped reads mostly
//! answers that it will end later. So with one there, the game's files are read otherwise (`system/files.rs`), and textures kept from a start
//! without it, or with it, are left alone (`system/mod.rs`).

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::core::w;

static CHANGED: AtomicBool = AtomicBool::new(false);

/// A mod changes what is read ([`look`]).
pub(crate) fn changed() -> bool {
    CHANGED.load(Relaxed)
}

/// Looks for one, once the mods are loaded.
pub(super) fn look() {
    // SAFETY: plain questions; the slot is one of a library that stays loaded.
    let changed = unsafe {
        let Some(slot) = slot() else { return };
        GetProcAddress(GetModuleHandleW(w!("ntdll.dll")), c"NtReadFile".as_ptr().cast()).is_some_and(|own| slot.read() != own as usize)
    };
    CHANGED.store(changed, Relaxed);
    if changed {
        tracing::info!("mods: one of them changes what is read from files: each read ends before it goes on, and no unpacked textures are kept or taken from before");
    }
}

/// Where `kernelbase.dll` keeps the address of `NtReadFile`.
pub(crate) fn slot() -> Option<*mut usize> {
    // SAFETY: a library of Windows' that is loaded for good, whose headers and import table say what is in it.
    unsafe {
        let base = GetModuleHandleW(w!("kernelbase.dll")) as usize;
        if base == 0 {
            return None;
        }
        let word = |at: usize| ((base + at) as *const u32).read_unaligned() as usize;
        let text = |at: usize| std::ffi::CStr::from_ptr((base + at) as *const _).to_bytes();
        // (A 64-bit header's second directory; entries of five words: the names, two we do not need, the library's name, the addresses.)
        let mut entry = word(word(0x3C) + 0x90);
        while entry != 0 && word(entry + 12) != 0 {
            let (names, places) = (word(entry), word(entry + 16));
            if names != 0 && text(word(entry + 12)).eq_ignore_ascii_case(b"ntdll.dll") {
                for i in 0.. {
                    let name = ((base + names) as *const u64).add(i).read_unaligned();
                    if name == 0 {
                        break;
                    }
                    // (By name, not by number; the name stands behind two bytes.)
                    if name >> 63 == 0 && text(name as usize + 2) == b"NtReadFile" {
                        return Some(((base + places) as *mut usize).add(i));
                    }
                }
            }
            entry += 20;
        }
        None
    }
}
