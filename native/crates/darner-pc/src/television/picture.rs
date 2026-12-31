//! The other game's picture in the place of a film's.
//!
//! The library that plays films unpacks each picture into planes of the engine's own: one of brightness, and two of colour, half as wide and half as
//! high. The engine is told once they are full, so whatever stands there by then is what the television shows, with its glass, its glow and the light it
//! throws into the room.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex};

/// The library's description of the planes it unpacks into (`darner_game`'s `VideoPlanes` has the same places in the engine's player).
#[repr(C)]
pub(crate) struct Buffers {
    sets: i32,
    luma: [u32; 2],
    chroma: [u32; 2],
    /// The set the last picture was unpacked into.
    now: u32,
    planes: [[Plane; 5]; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Plane {
    at: *mut u8,
    there: i32,
    pitch: u32,
}
const _: () = assert!(std::mem::offset_of!(Buffers, now) == 0x14 && std::mem::offset_of!(Buffers, planes) == 0x18 && size_of::<[Plane; 5]>() == 80);

/// Where the brightness, the red and the blue are among a set's planes.
const LUMA: usize = 0;
const RED: usize = 1;
const BLUE: usize = 2;

/// A film with a plane for what is seen through: something of the interface's.
const SEEN_THROUGH: u32 = 0x10_0000;

/// A picture of the other game's, as large as the film.
pub(super) struct Picture {
    pub(super) size: [u32; 2],
    /// Row by row, nothing between the rows.
    pub(super) luma: Vec<u8>,
    /// Half as wide and high: blue and red of a place side by side.
    pub(super) chroma: Vec<u8>,
}

static NEWEST: Mutex<Option<Arc<Picture>>> = Mutex::new(None);
/// How large the television's film is: width, height.
static SIZE: AtomicU64 = AtomicU64::new(0);
/// When a television last took a picture ([`super::clock`]).
static PLAYED: AtomicU64 = AtomicU64::new(0);
/// The planes of the films that are open.
static OPEN: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);

fn lock<T>(of: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn size() -> Option<[u32; 2]> {
    let size = SIZE.load(Relaxed);
    (size != 0 && super::is_on(super::clock(), PLAYED.load(Relaxed))).then_some([(size >> 32) as u32, size as u32])
}

pub(super) fn shows(picture: Picture) {
    *lock(&NEWEST) = Some(Arc::new(picture));
}

#[cfg(test)]
pub(super) fn newest() -> Option<Arc<Picture>> {
    lock(&NEWEST).clone()
}

#[cfg(test)]
pub(super) fn tells_size([width, height]: [u32; 2]) {
    SIZE.store(u64::from(width) << 32 | u64::from(height), Relaxed);
    PLAYED.store(super::clock(), Relaxed);
}

pub(super) fn forget() {
    *lock(&NEWEST) = None;
}

/// The engine told the library which planes `film` is unpacked into.
pub(crate) fn registered(film: usize, buffers: usize) {
    lock(&OPEN).get_or_insert_default().insert(film, buffers);
}

/// The film is closed: another may lie in its place.
pub(crate) fn over(film: usize) {
    if let Some(open) = lock(&OPEN).as_mut() {
        open.remove(&film);
    }
}

/// Whether a film is one a television plays: as wide as those are and nothing seen through it, in the world.
fn is_a_televisions([width, height]: [u32; 2], flags: u32) -> bool {
    let wide = width * 100 / height.max(1);
    flags & SEEN_THROUGH == 0 && (640..=1920).contains(&width) && height >= 360 && (165..=190).contains(&wide)
}

/// A picture of `film` was unpacked, and the engine has not been told yet.
///
/// # Safety
/// The planes `film` was registered with are the engine's, and nobody else writes them now.
pub(crate) unsafe fn decoded(film: usize, size: [u32; 2], flags: u32) {
    if !super::wanted() || !crate::render::frames::world_drawn() || !is_a_televisions(size, flags) {
        return;
    }
    let Some(buffers) = lock(&OPEN).as_ref().and_then(|open| open.get(&film).copied()) else { return };
    SIZE.store(u64::from(size[0]) << 32 | u64::from(size[1]), Relaxed);
    let now = super::clock();
    PLAYED.store(now, Relaxed);
    super::LOOKED.store(now, Relaxed);
    let newest = lock(&NEWEST).clone();
    if let Some(picture) = newest.filter(|picture| picture.size == size) {
        // SAFETY: by contract.
        unsafe { paint(&*(buffers as *const Buffers), &picture) };
    }
}

/// # Safety
/// The planes `buffers` names can be written, each as large as it says.
unsafe fn paint(buffers: &Buffers, picture: &Picture) {
    let [w, h] = picture.size.map(|n| n as usize);
    let half = [w.div_ceil(2), h.div_ceil(2)];
    let Some(set) = buffers.planes.get(buffers.now as usize).filter(|_| (buffers.now as i32) < buffers.sets) else { return };
    let fits = |plane: &Plane, room: [u32; 2], size: [usize; 2]| {
        !plane.at.is_null() && plane.there != 0 && plane.pitch as usize >= size[0] && room[0] as usize >= size[0] && room[1] as usize >= size[1]
    };
    if !fits(&set[LUMA], buffers.luma, [w, h]) || !fits(&set[RED], buffers.chroma, half) || !fits(&set[BLUE], buffers.chroma, half) {
        static TOLD: std::sync::Once = std::sync::Once::new();
        return TOLD.call_once(|| tracing::warn!("television: the film's planes are not as they are known, and it plays as ever"));
    }
    // SAFETY: by contract, and each row lies within its plane.
    let row = |plane: &Plane, y: usize, long: usize| unsafe { std::slice::from_raw_parts_mut(plane.at.add(y * plane.pitch as usize), long) };
    for (y, from) in picture.luma.chunks_exact(w).take(h).enumerate() {
        row(&set[LUMA], y, w).copy_from_slice(from);
    }
    for (y, from) in picture.chroma.chunks_exact(half[0] * 2).take(half[1]).enumerate() {
        let (blue, red) = (row(&set[BLUE], y, half[0]), row(&set[RED], y, half[0]));
        for ((from, blue), red) in from.chunks_exact(2).zip(blue).zip(red) {
            (*blue, *red) = (from[0], from[1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_a_television_plays_is_replaced() {
        assert!(is_a_televisions([1920, 1080], 0) && is_a_televisions([1280, 720], 0x80));
        assert!(!is_a_televisions([3840, 2160], 0), "the film before the menu");
        assert!(!is_a_televisions([1920, 1080], SEEN_THROUGH) && !is_a_televisions([512, 512], 0) && !is_a_televisions([2048, 468], 0) && !is_a_televisions([0, 0], 0));
    }

    /// Two sets of planes with room beside and below the picture.
    fn planes(memory: &mut [u8], now: u32) -> Buffers {
        let none = Plane { at: std::ptr::null_mut(), there: 0, pitch: 0 };
        let mut planes = [[none; 5]; 3];
        for (i, set) in planes.iter_mut().take(2).enumerate() {
            for (p, plane) in set.iter_mut().take(3).enumerate() {
                // SAFETY: within the test's memory: 64 bytes for each.
                *plane = Plane { at: unsafe { memory.as_mut_ptr().add((i * 3 + p) * 64) }, there: 1, pitch: 8 };
            }
        }
        Buffers { sets: 2, luma: [6, 5], chroma: [3, 3], now, planes }
    }

    #[test]
    fn the_picture_goes_into_the_set_that_was_unpacked_and_nowhere_else() {
        let picture = Picture { size: [4, 2], luma: vec![1, 2, 3, 4, 5, 6, 7, 8], chroma: vec![0xB0, 0xC0, 0xB1, 0xC1] };
        let mut memory = [0xEEu8; 64 * 6];
        let buffers = planes(&mut memory, 1);
        // SAFETY: planes of the test's own.
        unsafe { paint(&buffers, &picture) };
        let mut expected = [0xEEu8; 64 * 6];
        expected[192..196].copy_from_slice(&[1, 2, 3, 4]);
        expected[200..204].copy_from_slice(&[5, 6, 7, 8]);
        expected[256..258].copy_from_slice(&[0xC0, 0xC1]);
        expected[320..322].copy_from_slice(&[0xB0, 0xB1]);
        assert_eq!(memory, expected);
    }

    /// Another film may lie where one was closed, with planes of its own or none yet.
    #[test]
    fn a_film_is_forgotten_when_it_closes_and_the_next_in_its_place_has_its_own_planes() {
        let planes_of = |film| lock(&OPEN).as_ref().and_then(|open| open.get(&film).copied());
        let film = 0x7E1E_0000;
        registered(film, 1);
        registered(film, 2);
        assert_eq!(planes_of(film), Some(2), "the engine gave it others");
        over(film);
        assert_eq!(planes_of(film), None);
        registered(film, 3);
        assert_eq!(planes_of(film), Some(3));
        over(film);
    }

    #[test]
    fn planes_that_are_too_small_or_not_there_are_left_alone() {
        let picture = Picture { size: [4, 2], luma: vec![1; 8], chroma: vec![1; 4] };
        let mut memory = [0xEEu8; 64 * 6];
        let mut small = planes(&mut memory, 0);
        small.luma = [2, 2];
        let mut gone = planes(&mut memory, 0);
        gone.planes[0][RED].there = 0;
        let beyond = planes(&mut memory, 2);
        for buffers in [small, gone, beyond] {
            // SAFETY: as above.
            unsafe { paint(&buffers, &picture) };
        }
        assert!(memory.iter().all(|&b| b == 0xEE));
    }
}
