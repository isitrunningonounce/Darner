//! Handing a window message on, when another program's hook sits on the same window.
//!
//! A hook that finds another one above it may put itself on top again. It then hands on to us, and we still hand
//! on to it, from when it was below: the same message goes round until the stack is full, and the game ends. So a
//! message that comes back to us while we are handing it on goes to the window's own procedure (its class's), and
//! so do all later ones: the other hook has had them before us.
use truekeys_host as host;

use core::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicUsize, Ordering::Relaxed};

/// The message being handed on. Only the window's own thread runs its procedure.
static HANDING: AtomicBool = AtomicBool::new(false);
static MSG: AtomicU32 = AtomicU32::new(0);
static WPARAM: AtomicUsize = AtomicUsize::new(0);
static LPARAM: AtomicIsize = AtomicIsize::new(0);

type Message = (u32, usize, isize);

fn handing() -> Option<Message> {
    HANDING.load(Relaxed).then(|| (MSG.load(Relaxed), WPARAM.load(Relaxed), LPARAM.load(Relaxed)))
}

fn hand(m: Option<Message>) {
    if let Some((msg, wparam, lparam)) = m {
        MSG.store(msg, Relaxed);
        WPARAM.store(wparam, Relaxed);
        LPARAM.store(lparam, Relaxed);
    }
    HANDING.store(m.is_some(), Relaxed);
}

/// Hands the message to `before`, the procedure that was there before `ours`, or round a loop to the window's own.
///
/// # Safety
/// Called by `ours`, the procedure put on `hwnd`, on the window's thread.
pub unsafe fn on(ours: isize, before: &AtomicIsize, hwnd: host::os::Hwnd, message: Message) -> isize {
    let (msg, wparam, lparam) = message;
    let outer = handing();
    if outer == Some(message) && host::os::get_window_long_ptr(hwnd, host::os::GWLP_WNDPROC) != ours {
        let own = host::os::get_class_long_ptr(hwnd, host::os::GCLP_WNDPROC);
        if own != 0 && own != ours {
            before.store(own, Relaxed);
        }
    }
    hand(Some(message));
    let r = host::os::call_window_proc(before.load(Relaxed), hwnd, msg, wparam, lparam);
    hand(outer);
    r
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use truekeys_host::os::{self, Hwnd};

    static OURS_BEFORE: AtomicIsize = AtomicIsize::new(0);
    static OTHERS_BEFORE: AtomicIsize = AtomicIsize::new(0);
    static OWN: AtomicU32 = AtomicU32::new(0);
    static OURS: AtomicU32 = AtomicU32::new(0);
    static OTHERS: AtomicU32 = AtomicU32::new(0);
    const ASK: u32 = 0x8123;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(name: *const u8) -> usize;
    }

    unsafe extern "system" fn own(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
        if msg == ASK {
            OWN.fetch_add(1, Relaxed);
            return 7;
        }
        os::def_window_proc(hwnd, msg, wparam, lparam)
    }

    unsafe extern "system" fn ours(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
        assert!(OURS.fetch_add(1, Relaxed) < 1000, "round and round");
        on(ours as *const () as isize, &OURS_BEFORE, hwnd, (msg, wparam, lparam))
    }

    unsafe extern "system" fn others(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
        OTHERS.fetch_add(1, Relaxed);
        os::call_window_proc(OTHERS_BEFORE.load(Relaxed), hwnd, msg, wparam, lparam)
    }

    /// What one message gives, and how often each procedure had it: the window's own, ours, the other's.
    unsafe fn ask(hwnd: Hwnd) -> (isize, u32, u32, u32) {
        for n in [&OWN, &OURS, &OTHERS] {
            n.store(0, Relaxed);
        }
        let r = os::call_window_proc(os::get_window_long_ptr(hwnd, os::GWLP_WNDPROC), hwnd, ASK, 1, 2);
        (r, OWN.load(Relaxed), OURS.load(Relaxed), OTHERS.load(Relaxed))
    }

    #[test]
    fn a_hook_that_goes_on_top_again_makes_no_endless_round() {
        let name: Vec<u16> = "truekeys chain test\0".encode_utf16().collect();
        // SAFETY: a window of this thread's own, and procedures that stay.
        unsafe {
            assert_ne!(LoadLibraryA(c"user32.dll".as_ptr().cast()), 0);
            let class = os::WndClassExW {
                cb_size: size_of::<os::WndClassExW>() as u32,
                style: 0,
                lpfn_wnd_proc: own,
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: os::current_module_handle(),
                h_icon: 0,
                h_cursor: 0,
                hbr_background: 0,
                lpsz_menu_name: core::ptr::null(),
                lpsz_class_name: name.as_ptr(),
                h_icon_sm: 0,
            };
            assert_ne!(os::register_class_ex_w(&class), 0);
            let hwnd = os::create_message_window(name.as_ptr(), class.h_instance);
            assert!(!hwnd.is_null());
            let top = |proc: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize, before: &AtomicIsize| {
                before.store(os::get_window_long_ptr(hwnd, os::GWLP_WNDPROC), Relaxed);
                os::set_window_long_ptr(hwnd, os::GWLP_WNDPROC, proc as *const () as isize);
            };
            top(others, &OTHERS_BEFORE);
            top(ours, &OURS_BEFORE);
            assert_eq!(ask(hwnd), (7, 1, 1, 1), "one above the other, as ever");
            top(others, &OTHERS_BEFORE);
            assert_eq!(ask(hwnd), (7, 1, 2, 2), "it comes round once, then ends at the window's own");
            assert_eq!(ask(hwnd), (7, 1, 1, 1), "from then on each has it once");
        }
    }
}
