//! Darner's own addition: what the program that TrueKeys is linked into gives it. Its files lie in that program's folder, not in the game's; the
//! mouse and the keys are left alone while a panel of that program is open; and what it writes goes into that program's log as well.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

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

/// Whom to tell what turns the camera (Darner's Frame Warp foretells from it where the player will look).
pub struct Camera {
    /// The game's look ran on this input block, at this time of the engine's (milliseconds).
    pub looked: fn(usize, u32),
    /// The mouse moved by so many counts (right, down) while they are the camera's.
    pub counts: fn(i32, i32),
    /// The camera took all of them so far; by so many radians (right, up) one turns it now.
    pub taken: fn([f32; 2]),
    /// Those it did not take are lost.
    pub dropped: fn(),
}

static CAMERA: AtomicPtr<Camera> = AtomicPtr::new(core::ptr::null_mut());

pub fn tell_of_camera(to: &'static Camera) {
    CAMERA.store(core::ptr::from_ref(to).cast_mut(), Ordering::Release);
}

pub fn camera() -> Option<&'static Camera> {
    // SAFETY: null, or what [`tell_of_camera`] was given, which stays and is never changed.
    unsafe { CAMERA.load(Ordering::Acquire).as_ref() }
}

/// A panel of the program has the mouse and the keys.
pub fn held_out() -> bool {
    let f = HELD_OUT.load(Ordering::Acquire);
    // SAFETY: only ever a `fn() -> bool` ([`set`]).
    f != 0 && unsafe { core::mem::transmute::<usize, fn() -> bool>(f)() }
}

/// The program gives the game its pads whichever window is in front, but for a panel of its own.
pub fn pads_behind_windows() -> bool {
    HELD_OUT.load(Ordering::Acquire) != 0 && !held_out()
}

static DRONE: AtomicUsize = AtomicUsize::new(0);

/// Who knows whether the vehicle the player is in is a drone, which is a helicopter by its kind. Asked on the game's input thread.
pub fn ask_for_drones(of: fn() -> bool) {
    DRONE.store(of as usize, Ordering::Release);
}

pub fn in_a_drone() -> bool {
    let f = DRONE.load(Ordering::Acquire);
    // SAFETY: only ever a `fn() -> bool` ([`ask_for_drones`]).
    f != 0 && unsafe { core::mem::transmute::<usize, fn() -> bool>(f)() }
}

pub fn says(line: &str) {
    let f = SAYS.load(Ordering::Acquire);
    if f != 0 {
        // SAFETY: only ever a `fn(&str)` ([`set`]).
        unsafe { core::mem::transmute::<usize, fn(&str)>(f)(line) }
    }
}
