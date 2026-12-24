//! Two things around the game the player may want otherwise (docs/PC_SYSTEM.md, "The window"): whether the screen stays on, and whether the window's
//! title bar is dark. Both change while the game runs, from any thread. From Darner's `awake.rs` and `theme.rs` (GPL-3.0-or-later).
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::System::Power::{PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT};
use windows_sys::core::w;

use super::tasks::lock;
use super::window;

/// What asks Windows to keep the screen on; nought: nothing does.
static AWAKE: Mutex<usize> = Mutex::new(0);

/// The screen stays on and the PC awake, or both go by the player's power plan. (Somebody with a gamepad touches neither keys nor mouse.)
pub(crate) fn keep_awake(on: bool) {
    let mut held = lock(&AWAKE);
    match (on, *held) {
        (true, 0) => match asks_for_it() {
            Ok(request) => *held = request as usize,
            Err(e) => tracing::warn!("the screen may go off while the game runs: {e}"),
        },
        (false, request) if request != 0 => {
            // SAFETY: the handle made below, once. What it asked for goes with it.
            unsafe { CloseHandle(request as HANDLE) };
            *held = 0;
            tracing::info!("the screen goes off as the power plan has it");
        }
        _ => {}
    }
}

fn asks_for_it() -> std::io::Result<HANDLE> {
    // (`powercfg /requests` shows this.)
    let mut reason: Vec<u16> = "The game is running".encode_utf16().chain([0]).collect();
    let mut context = REASON_CONTEXT { Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING, ..Default::default() };
    context.Reason.SimpleReasonString = reason.as_mut_ptr();
    // SAFETY: a structure of the size Windows knows, with a text that lives for the call; then the handle it gave.
    unsafe {
        let request = PowerCreateRequest(&context);
        if request.is_null() || request == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        for what in [PowerRequestDisplayRequired, PowerRequestSystemRequired] {
            if PowerSetRequest(request, what) == 0 {
                let why = std::io::Error::last_os_error();
                CloseHandle(request);
                return Err(why);
            }
        }
        Ok(request)
    }
}

const AS_WINDOWS: u8 = 2;
static DARK: AtomicU8 = AtomicU8::new(AS_WINDOWS);

/// The title bar is dark, or bright; nothing: as Windows has its apps.
pub(crate) fn dark_title(dark: Option<bool>) {
    DARK.store(dark.map_or(AS_WINDOWS, u8::from), Relaxed);
    if let Some(window) = window::handle() {
        dress(window as HWND);
    }
}

/// Gives the window the title bar that is wanted: when it comes, when that changes, and when Windows' own colours do.
pub(super) fn dress(window: HWND) {
    let dark = match DARK.load(Relaxed) {
        AS_WINDOWS => windows_is_dark(),
        wish => wish != 0,
    };
    let on = i32::from(dark);
    // SAFETY: a whole number, as this attribute wants it. (An older Windows does not know it, and keeps its bar.)
    unsafe { DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&raw const on).cast(), size_of_val(&on) as u32) };
}

fn windows_is_dark() -> bool {
    let (mut bright, mut bytes) = (1u32, 4u32);
    // SAFETY: a question for a number, with room for it.
    let answer = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut bright).cast(),
            &mut bytes,
        )
    };
    answer == 0 && bright == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_is_kept_on_once_and_let_go() {
        keep_awake(true);
        let held = *lock(&AWAKE);
        keep_awake(true);
        assert!(held != 0 && *lock(&AWAKE) == held);
        keep_awake(false);
        keep_awake(false);
        assert_eq!(*lock(&AWAKE), 0);
    }
}
