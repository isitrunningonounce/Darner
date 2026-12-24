//! Darner's own addition: what the program that TrueKeys is linked into gives it. Its files lie in that program's folder, not in the game's; the
//! mouse and the keys are left alone while a panel of that program is open; and what it writes goes into that program's log as well.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::lock::Lock;

static FOLDER: Lock<Option<Vec<u16>>> = Lock::new(None);
static HELD_OUT: AtomicUsize = AtomicUsize::new(0);
static SAYS: AtomicUsize = AtomicUsize::new(0);

/// Before anything else of TrueKeys. `folder` ends with a backslash.
pub fn set(folder: Vec<u16>, held_out: fn() -> bool, says: fn(&str)) {
    *FOLDER.lock() = Some(folder);
    HELD_OUT.store(held_out as usize, Ordering::Release);
    SAYS.store(says as usize, Ordering::Release);
}

pub(crate) fn folder() -> Option<Vec<u16>> {
    FOLDER.lock().clone()
}

/// A panel of the program has the mouse and the keys.
pub fn held_out() -> bool {
    let f = HELD_OUT.load(Ordering::Acquire);
    // SAFETY: only ever a `fn() -> bool` ([`set`]).
    f != 0 && unsafe { core::mem::transmute::<usize, fn() -> bool>(f)() }
}

pub fn says(line: &str) {
    let f = SAYS.load(Ordering::Acquire);
    if f != 0 {
        // SAFETY: only ever a `fn(&str)` ([`set`]).
        unsafe { core::mem::transmute::<usize, fn(&str)>(f)(line) }
    }
}
