//! The mouse's raw input on a thread of our own.
//!
//! The picture is shown in the title's window, whose messages the title takes once a frame.
//! `WM_INPUT` sent there waits for that moment, which falls before or after the look camera's
//! update as the frame goes: now and then one update finds no motion and the next one twice as
//! much, and the camera jerks at even frames (Direct mouse aim; the stick path smooths it
//! away). Here a message-only window takes the reports as they come (`RIDEV_INPUTSINK`), after
//! Vodka's raw-input thread (NOTICE.md).
//!
//! The title's window still learns that the mouse moved, by a message of ours ([`NUDGE`], one
//! at a time) handled as a `WM_INPUT` without motion: the capture is let go for menus and the
//! map, and taken again, there as before. Where the thread cannot start, or with
//! `DARNER_MOUSE_THREAD=0`, the reports go to the title's window.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

/// Posted to the title's window when the mouse moved. Beside `darner_gpu::host`'s private
/// messages (`WM_APP + 0x4C`, `+ 0x4D`).
pub(super) const NUDGE: u32 = 0x8000 + 0x4E;
/// A nudge not answered in this long is taken for lost.
const NUDGE_LOST_MS: u64 = 100;

/// When the nudge under way was posted (ms since the system started; 0: none is).
static NUDGED_AT: AtomicU64 = AtomicU64::new(0);

/// Whether another nudge goes out at `now`, the last one posted at `at`.
fn nudge_due(at: u64, now: u64) -> bool {
    at == 0 || now.saturating_sub(at) > NUDGE_LOST_MS
}

/// The title's window took the nudge.
pub(super) fn nudged() {
    NUDGED_AT.store(0, Ordering::Release);
}

/// The window that takes the mouse's reports, its thread started at the first call; `None`
/// when it is off or could not start.
pub(super) fn sink() -> Option<HWND> {
    static SINK: OnceLock<usize> = OnceLock::new();
    let hwnd = *SINK.get_or_init(|| {
        if std::env::var("DARNER_MOUSE_THREAD").is_ok_and(|v| v.trim() == "0") {
            return 0;
        }
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let started = std::thread::Builder::new().name("darner-mouse".into()).spawn(move || run(&sender));
        let hwnd = started.ok().and_then(|_| receiver.recv_timeout(Duration::from_millis(500)).ok()).unwrap_or(0);
        if hwnd == 0 {
            tracing::warn!("mouse: no input thread of our own; the title's window takes the mouse");
        } else {
            tracing::info!("mouse: reports taken on a thread of our own (DARNER_MOUSE_THREAD=0: by the title's window)");
        }
        hwnd
    });
    (hwnd != 0).then_some(hwnd as HWND)
}

fn run(made: &std::sync::mpsc::SyncSender<usize>) {
    let class: Vec<u16> = "DarnerMouseInput\0".encode_utf16().collect();
    // SAFETY: a class and a message-only window of this thread; the names end in NUL and
    // outlive the calls. A failed registration makes the window's creation fail.
    let hwnd = unsafe {
        // Above our raised frame threads (above normal), so that no report waits for one of them.
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let instance = GetModuleHandleW(std::ptr::null());
        let mut wc: wm::WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = size_of::<wm::WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(sink_proc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        wm::RegisterClassExW(&wc);
        wm::CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            wm::HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if made.send(hwnd as usize).is_err() || hwnd.is_null() {
        return;
    }
    // SAFETY: the plain message loop of this thread's window.
    unsafe {
        let mut message: wm::MSG = std::mem::zeroed();
        while wm::GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            wm::DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn sink_proc(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    if message == wm::WM_INPUT {
        report(lparam);
    }
    // SAFETY: the default handling, which frees the input's buffer.
    unsafe { wm::DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// A mouse report: its motion taken while a window of ours has the focus and the mouse is
/// captured, and that window told.
fn report(lparam: isize) {
    // The sink hears the mouse in other programs too.
    // SAFETY: plain queries.
    let ours = unsafe {
        let mut process = 0;
        wm::GetWindowThreadProcessId(wm::GetForegroundWindow(), &mut process);
        process == GetCurrentProcessId()
    };
    if !ours {
        return;
    }
    let captured = super::capture_hwnd();
    if captured != 0 && super::takes_motion() {
        super::take_raw_motion(lparam);
    }
    let target = if captured != 0 { captured } else { super::raw_input_hwnd() };
    // SAFETY: a plain query.
    let now = unsafe { GetTickCount64() };
    if target == 0 || !nudge_due(NUDGED_AT.load(Ordering::Acquire), now) {
        return;
    }
    NUDGED_AT.store(now, Ordering::Release);
    // SAFETY: a post to a window handle; one gone by now only fails.
    if unsafe { wm::PostMessageW(target as HWND, NUDGE, 0, 0) } == 0 {
        nudged();
    }
}

#[cfg(test)]
mod tests {
    use super::{NUDGE_LOST_MS, nudge_due};

    #[test]
    fn one_nudge_at_a_time_and_a_lost_one_is_sent_again() {
        assert!(nudge_due(0, 5_000));
        assert!(!nudge_due(5_000, 5_000));
        assert!(!nudge_due(5_000, 5_000 + NUDGE_LOST_MS));
        assert!(nudge_due(5_000, 5_001 + NUDGE_LOST_MS));
    }
}
