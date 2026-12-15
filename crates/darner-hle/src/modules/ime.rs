//! Darner's ENGLISH KEYBOARD (F1 > Controls, `DARNER_IME_ENGLISH=1`, off by
//! default): the game window gets an English (US) keyboard layout when it is
//! made and whenever it gets the focus, so another language's input method
//! or layout does not take the keys (WASD, Shift) while playing. The input
//! method is detached from the window as well (`lifecycle`'s `detach_ime`,
//! which is on by default anyway; with this on, even with
//! `DARNER_IME_DETACH=0`). Only a layout already installed on the PC is
//! used: with no English (US) one, nothing changes.

use std::ffi::c_void;
use std::sync::OnceLock;

/// The English (US) layout's handle: language 0x0409, layout 0x0409.
const ENGLISH_US: usize = 0x0409_0409;

/// `DARNER_IME_ENGLISH`: on only when `1`; read again when F1 changes it
/// (`darner_core::live`).
pub(crate) fn wanted() -> bool {
    static ON: darner_core::live::Live<bool> =
        darner_core::live::Live::new(|| is_on(std::env::var("DARNER_IME_ENGLISH").ok().as_deref()));
    ON.get()
}

/// The layout the window had before English (US) replaced it, to go back to
/// when F1 turns ENGLISH KEYBOARD off (0: none replaced).
static BEFORE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// F1 changed ENGLISH KEYBOARD: the whole process takes English (US) at once,
/// or the layout it had before goes back.
pub(crate) fn changed() {
    #[cfg(windows)]
    {
        use std::sync::atomic::Ordering;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse as kb;
        let to = if wanted() { english() } else { BEFORE.swap(0, Ordering::Relaxed) };
        if to != 0 {
            // SAFETY: an installed layout's handle; for the whole process, so any
            // thread may ask it.
            unsafe { kb::ActivateKeyboardLayout(to as kb::HKL, kb::KLF_SETFORPROCESS) };
        }
    }
}

/// The installed English (US) layout's handle (0: none installed).
#[cfg(windows)]
fn english() -> usize {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse as kb;
    static ENGLISH: OnceLock<usize> = OnceLock::new();
    *ENGLISH.get_or_init(|| {
        // SAFETY: a count query, then the list read into room for it.
        unsafe {
            let n = kb::GetKeyboardLayoutList(0, std::ptr::null_mut()).max(0) as usize;
            let mut list = vec![std::ptr::null_mut(); n];
            let got = kb::GetKeyboardLayoutList(list.len() as i32, list.as_mut_ptr()).max(0) as usize;
            let handles: Vec<usize> = list.iter().take(got).map(|&h| h as usize).collect();
            match english_of(&handles) {
                Some(h) => h,
                None => {
                    tracing::warn!("english keyboard: no English (US) layout is installed, the layout is left as it is");
                    0
                }
            }
        }
    })
}

fn is_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// The English (US) layout among those installed, if any (as a handle's
/// low 32 bits say: language and layout).
fn english_of(layouts: &[usize]) -> Option<usize> {
    layouts.iter().copied().find(|&h| h & 0xffff_ffff == ENGLISH_US)
}

/// Switches the calling thread's input (the window's: called from its
/// procedure or as it is made) to the English (US) layout, when asked for
/// and installed.
pub(crate) fn english_layout(hwnd: *mut c_void) {
    if hwnd.is_null() || !wanted() {
        return;
    }
    use windows_sys::Win32::UI::Input::KeyboardAndMouse as kb;
    let layout = english();
    if layout != 0 {
        // SAFETY: the calling thread's own layout, then an installed layout's handle.
        let before = unsafe { kb::GetKeyboardLayout(0) } as usize;
        if before != layout {
            BEFORE.store(before, std::sync::atomic::Ordering::Relaxed);
        }
        // SAFETY: an installed layout's handle.
        unsafe { kb::ActivateKeyboardLayout(layout as kb::HKL, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_only_with_1() {
        assert!(is_on(Some("1")));
        assert!(is_on(Some(" 1 ")));
        assert!(!is_on(Some("0")));
        assert!(!is_on(Some("")));
        assert!(!is_on(None));
    }

    #[test]
    fn finds_english_us_among_the_layouts() {
        // German, then English (US) with a high word in the handle.
        assert_eq!(english_of(&[0x0407_0407, 0xffff_ffff_0409_0409]), Some(0xffff_ffff_0409_0409));
        // English (UK) and an English (US) language with another layout are not it.
        assert_eq!(english_of(&[0x0809_0809, 0xf002_0409]), None);
        assert_eq!(english_of(&[]), None);
    }
}
