//! Windows' pointer over the picture, for whoever plays with a pad: hidden from the pad's first use until the mouse is moved or clicked. Without
//! this only the look with the mouse hides it ([`crate::mnk`]), and it stays in the picture where keyboard and mouse are off. The rule is Darner's
//! (crates/darner-hle/src/modules/gameinput/mouse.rs, GPL-3.0-or-later).
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

use crate::keys;
use crate::pad::{LastInput, last_input};

/// The mouse was moved or clicked since the pad was last used.
static WANTED: AtomicBool = AtomicBool::new(true);
/// Where the last move had it.
static AT: AtomicIsize = AtomicIsize::new(NOWHERE);
const NOWHERE: isize = isize::MIN;

/// Whether a move from `before` to `now` (as `WM_MOUSEMOVE` gives them) is the player's: more than 4 pixels. Windows sends moves of its own, to
/// where the pointer is.
fn moved(before: isize, now: isize) -> bool {
    let at = |l: isize| (i32::from(l as i16), i32::from((l >> 16) as i16));
    let ((x0, y0), (x1, y1)) = (at(before), at(now));
    before != NOWHERE && ((x1 - x0).abs() > 4 || (y1 - y0).abs() > 4)
}

/// Whether the pointer is hidden: not over a panel of ours (`out`), which is clicked.
fn hides(out: bool, wanted: bool, last: Option<LastInput>) -> bool {
    !out && !wanted && matches!(last, Some(LastInput::Pad | LastInput::PlayStationPad))
}

/// Whether Windows has to ask for the pointer again in this frame, for it does so by itself only when the mouse moves: the pad was used after the
/// mouse, or a panel of ours was closed.
fn asks_again(out: bool, was_out: bool, wanted: bool, pad_used: bool) -> bool {
    !out && if pad_used { wanted || was_out } else { was_out && !wanted }
}

/// A frame of the game's, with what was in front in the one before and whether a pad did something.
pub(crate) fn frame(window: Option<HWND>, out: bool, was_out: bool, pad_used: bool) {
    let again = asks_again(out, was_out, WANTED.load(Relaxed), pad_used);
    if !out && pad_used {
        WANTED.store(false, Relaxed);
    }
    if let Some(window) = window.filter(|_| again) {
        let over = wm::HTCLIENT as isize | (wm::WM_MOUSEMOVE as isize) << 16;
        // SAFETY: a message for our own window; its thread answers it when it comes to it.
        unsafe { wm::PostMessageW(window, wm::WM_SETCURSOR, window as usize, over) };
    }
}

/// The window's messages about the pointer. Whether it was hidden for this one.
pub(crate) fn window_message(message: u32, lparam: isize) -> bool {
    match message {
        wm::WM_MOUSEMOVE if moved(AT.swap(lparam, Relaxed), lparam) => WANTED.store(true, Relaxed),
        wm::WM_LBUTTONDOWN | wm::WM_RBUTTONDOWN | wm::WM_MBUTTONDOWN | wm::WM_XBUTTONDOWN => WANTED.store(true, Relaxed),
        wm::WM_SETCURSOR if lparam as u16 == wm::HTCLIENT as u16 && hides(crate::held_out(), WANTED.load(Relaxed), last_input()) && keys::window().is_some() => {
            // SAFETY: a plain call on the window's thread.
            unsafe { wm::SetCursor(std::ptr::null_mut()) };
            return true;
        }
        _ => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_players_moves_count() {
        let at = |x: i16, y: i16| x as u16 as isize | (y as u16 as isize) << 16;
        assert!(!moved(NOWHERE, at(500, 500)) && !moved(at(500, 500), at(500, 500)) && !moved(at(500, 500), at(503, 498)));
        assert!(moved(at(500, 500), at(510, 500)) && moved(at(-20, 5), at(-20, 30)));
    }

    #[test]
    fn the_pad_hides_the_pointer_until_the_mouse_is_used() {
        assert!(hides(false, false, Some(LastInput::Pad)) && hides(false, false, Some(LastInput::PlayStationPad)));
        assert!(!hides(false, true, Some(LastInput::Pad)), "the mouse was moved");
        assert!(!hides(false, false, Some(LastInput::KeyboardMouse)) && !hides(false, false, None));
        assert!(!hides(true, false, Some(LastInput::Pad)), "a panel of ours is clicked");
    }

    #[test]
    fn windows_is_asked_once_and_not_in_every_frame() {
        assert!(asks_again(false, false, true, true), "the pad after the mouse");
        assert!(!asks_again(false, false, false, true) && !asks_again(false, false, false, false) && !asks_again(false, false, true, false));
        assert!(asks_again(false, true, false, false), "a panel was closed with the pad");
        assert!(!asks_again(false, true, true, false), "and with the mouse");
        assert!(!asks_again(true, false, true, true) && !asks_again(true, true, false, false));
    }
}
