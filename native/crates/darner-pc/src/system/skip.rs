//! Films the player does not want to see (docs/PC_SYSTEM.md, "Films"): the one before the menu, and the moving pictures of the menu.
//!
//! The library opens a film as ever. One that is left out is put on its last picture before its first one is shown, and none of it is unpacked: the
//! engine sees that it is over and goes on. Only the functions the engine calls for an open film are ours, and all of them take the film first and
//! three plain arguments at the most, so four are handed on as they are. Once the world is there every film plays: a mission waits for its own.
//!
//! The one before the menu is the first of a run. While a saved game loads, before the world is drawn, the televisions in it open films of their own
//! that play once as well. Left out, those were never unpacked, and their screens showed what nothing looks like: green.
//! From Darner's `bink.rs` by C-GDev (GPL-3.0-or-later).
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering::*};

use super::tasks::lock;

/// 0: all play; 1: the first is left out, if it plays once; 2: those that begin again as well.
static WHICH: AtomicU8 = AtomicU8::new(0);

pub(crate) fn skip_films(which: u8) {
    WHICH.store(which, Relaxed);
}

/// How the library's description of an open film begins.
#[repr(C)]
struct Film {
    width: u32,
    height: u32,
    pictures: u32,
    /// The one it shows, from 1; and the one before.
    now: u32,
    last: u32,
    _rate: [u32; 2],
    _error: u32,
    flags: u32,
}
const _: () = assert!(std::mem::offset_of!(Film, flags) == 0x20);
/// It begins again after its last picture.
const AGAIN: u32 = 0x80;

type Call = extern "system" fn(*mut Film, usize, usize, usize) -> usize;

/// The library's functions, ours in their place, and theirs.
const NAMES: [&str; 10] = [
    "BinkClose",
    "BinkWait",
    "BinkShouldSkip",
    "BinkDoFrame",
    "BinkDoFrameAsync",
    "BinkDoFrameAsyncMulti",
    "BinkDoFrameAsyncWait",
    "BinkNextFrame",
    "BinkGoto",
    "BinkRegisterFrameBuffers",
];
// (There is no picture to wait for, to pass over or to go to; and what is begun is done.)
const OURS: [Call; 10] = [close, of::<1, 0>, of::<2, 0>, unpacks::<3, 0>, of::<4, 1>, of::<5, 1>, unpacks::<6, 1>, of::<7, 0>, of::<8, 0>, registers];
static THEIRS: [AtomicUsize; 10] = [const { AtomicUsize::new(0) }; 10];

/// Whoever is to be called for the library's function `name`, which is at `at`.
pub(super) fn instead(name: &str, at: usize) -> usize {
    let Some(i) = NAMES.iter().position(|&n| n == name) else { return at };
    THEIRS[i].store(at, Release);
    OURS[i] as usize
}

/// The open films that were looked at, and whether each is left out.
static OPEN: Mutex<Option<HashMap<usize, bool>>> = Mutex::new(None);
/// One was looked at in this run.
static SEEN: AtomicBool = AtomicBool::new(false);

fn left_out(which: u8, again: bool, pictures: u32, in_the_world: bool, first: bool) -> bool {
    pictures > 0 && !in_the_world && if again { which == 2 } else { which != 0 && first }
}

fn is_left_out(film: *mut Film) -> bool {
    if film.is_null() {
        return false;
    }
    let mut open = lock(&OPEN);
    let out = *open.get_or_insert_default().entry(film as usize).or_insert_with(|| {
        // SAFETY: the film the library opened for the engine.
        let Film { width, height, pictures, flags, .. } = unsafe { film.read_unaligned() };
        let again = flags & AGAIN != 0;
        // (Other tests of this process draw worlds of theirs.)
        let in_the_world = !cfg!(test) && crate::render::frames::world_drawn();
        let out = left_out(WHICH.load(Relaxed), again, pictures, in_the_world, !SEEN.swap(true, Relaxed));
        let what = if out { "left out" } else { "played" };
        tracing::info!("films: one of {width}x{height} with {pictures} pictures{} is {what}", if again { ", over and over," } else { "" });
        out
    });
    if out {
        // SAFETY: as above; the engine reads these, and the library does nothing with this film any more but close it.
        unsafe { ((*film).now, (*film).last) = ((*film).pictures, (*film).pictures) };
    }
    out
}

fn theirs(i: usize) -> Call {
    // SAFETY: ours is called only where `instead` put it, and that has theirs from then on.
    unsafe { std::mem::transmute::<usize, Call>(THEIRS[i].load(Acquire)) }
}

/// The function `I`, which answers `DONE` for a film that is left out.
extern "system" fn of<const I: usize, const DONE: usize>(film: *mut Film, a: usize, b: usize, c: usize) -> usize {
    if is_left_out(film) { DONE } else { theirs(I)(film, a, b, c) }
}

/// The same for the two after which a picture is unpacked, one of them only if it says so: a television may show another one in its place.
extern "system" fn unpacks<const I: usize, const DONE: usize>(film: *mut Film, a: usize, b: usize, c: usize) -> usize {
    if is_left_out(film) {
        return DONE;
    }
    let done = theirs(I)(film, a, b, c);
    // (These answer in 32 bits; whether a picture was passed over is all the first one says.)
    if !film.is_null() && (DONE == 0 || done as u32 != 0) {
        // SAFETY: the film the library opened for the engine, which hears of the picture only after this.
        unsafe {
            let Film { width, height, flags, .. } = film.read_unaligned();
            crate::television::decoded(film as usize, [width, height], flags);
        }
    }
    done
}

/// The engine says which planes of its own a film is unpacked into.
extern "system" fn registers(film: *mut Film, buffers: usize, b: usize, c: usize) -> usize {
    crate::television::registered(film as usize, buffers);
    theirs(9)(film, buffers, b, c)
}

extern "system" fn close(film: *mut Film, a: usize, b: usize, c: usize) -> usize {
    crate::television::over(film as usize);
    // (Another film may lie in its place.)
    if let Some(open) = lock(&OPEN).as_mut() {
        open.remove(&(film as usize));
    }
    theirs(0)(film, a, b, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn films_are_left_out_only_before_the_world() {
        assert_eq!([0, 1, 2].map(|which| left_out(which, false, 300, false, true)), [false, true, true]);
        assert_eq!([0, 1, 2].map(|which| left_out(which, true, 300, false, true)), [false, false, true]);
        assert!(!left_out(2, false, 300, true, true) && !left_out(2, false, 0, false, true));
    }

    /// A television's, while the saved game it stands in loads.
    #[test]
    fn only_the_first_of_those_that_play_once_is_left_out() {
        assert_eq!([0, 1, 2].map(|which| left_out(which, false, 987, false, false)), [false; 3]);
        assert!(left_out(2, true, 502, false, false), "the menu's own is not the first");
    }

    #[test]
    fn a_film_left_out_is_on_its_last_picture_and_the_others_are_the_librarys() {
        extern "system" fn library(_: *mut Film, a: usize, _: usize, c: usize) -> usize {
            a + c
        }
        let call = |name: &str| -> Call {
            // SAFETY: a function of this kind on both sides.
            unsafe { std::mem::transmute::<usize, Call>(instead(name, library as *const () as usize)) }
        };
        let [wait, begin, next, close] = ["BinkWait", "BinkDoFrameAsync", "BinkNextFrame", "BinkClose"].map(call);
        assert_eq!(instead("BinkOpen", 7), 7);
        let film = |flags| Film { width: 3840, height: 2160, pictures: 450, now: 1, last: 0, _rate: [30, 1], _error: 0, flags };
        let (mut once, mut over, mut later) = (film(0), film(AGAIN), film(0));
        skip_films(1);
        assert_eq!((wait(&mut once, 40, 0, 2), begin(&mut once, 40, 0, 2), next(&mut once, 0, 0, 0)), (0, 1, 0));
        assert_eq!((once.now, once.last), (450, 450));
        assert_eq!((wait(&mut over, 40, 0, 2), over.now), (42, 1));
        assert_eq!((wait(&mut later, 40, 0, 2), begin(&mut later, 40, 0, 2), later.now), (42, 42, 1));
        // A film that is open stays as it was looked at; the next one in its place is looked at anew.
        skip_films(0);
        assert_eq!(wait(&mut once, 40, 0, 2), 0);
        assert_eq!(close(&mut once, 40, 0, 2), 42);
        assert_eq!(wait(&mut once, 40, 0, 2), 42);
        close(&mut once, 0, 0, 0);
        close(&mut over, 0, 0, 0);
        close(&mut later, 0, 0, 0);
    }
}
