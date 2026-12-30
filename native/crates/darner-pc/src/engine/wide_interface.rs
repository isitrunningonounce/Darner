//! The interface on a picture that is wider than 16:9.
//!
//! The engine can draw its interface into a picture as wide as the output ([`super::budget`] makes the room, the settings ask for it). Two things of it still
//! go by 16:9:
//!
//! - It lays the interface into the middle 16:9 of its picture, and what stands beside something in the world ends up too close to the middle: at 32:9
//!   at half the distance it should have. (It works out such places for the whole picture.) Now all of its picture is the interface's.
//! - Its full-screen films, the pictures of the loading screen among them, are made for 16:9 and fill what they are given: on a wide picture they are
//!   enlarged until their top and bottom are gone. Now they are shown whole in the middle, and nothing of them beside it.
//!
//! Both were found by the makers of VI-Ultrawide, and brought to this program by LooN.
//!
//! Boxes that ask something (whether a save is overwritten) have been seen twice as wide as they should be at 32:9: most likely films made for 16:9 that
//! are pulled to the shape of their place. Which films are is told once each ([`tell`]); `DARNER_WIDE_BOXES=1` shows them as they were made, for trying.
//!
//! A picture narrower than 16:9 can have an interface of its shape as well. The engine gives that all of its picture by itself; only what fills the
//! whole of it would lose its sides, and is shown whole too.
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::Acquire;

use darner_game::hooks::Function;

/// Where the engine passes over the narrowing if the interface's picture is no wider than 16:9: `jbe`, and where it goes stays.
const NARROWS: usize = 0x032B_E289;

/// Lays a film out in the place it was given.
const LAYS_OUT: Function = Function {
    rva: 0x013C_C090,
    entry: &[
        0x56, 0x57, 0x55, 0x53, // push rsi, rdi, rbp, rbx
        0x48, 0x81, 0xEC, 0xC8, 0, 0, 0, // sub rsp, 0C8h
    ],
    rip_relative: &[],
};
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

/// A film's place in the picture and the part of it that is drawn at all, each left, top, width and height; whether that part counts; and how the film
/// is fitted into its place.
const PLACE: usize = 0xB0;
const PART: usize = 0xC0;
const FLAGS: usize = 0xD0;
const FIT: usize = 0xF0;
/// Of the flags: only [`PART`] is drawn.
const IN_PART: u32 = 4;
/// Of the ways to fit: all of the film is seen; all of the place is filled.
const WHOLE: u32 = 1;
/// The film is pulled to its place's shape.
const PULLED: u32 = 2;
const FILLS: u32 = 3;

/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet; the interface's picture is as wide as the output's.
pub(crate) unsafe fn install(base: usize) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared. The hook takes what the function takes, a film.
    unsafe {
        super::change(base, NARROWS, &[0x76, 0x2C], &[0xEB, 0x2C], "the interface's part of a wide picture")?;
        super::before(base, &LAYS_OUT, lays_out as *const () as usize, &ORIGINAL, "the films of a wide picture")?;
    }
    tracing::info!("the engine: its interface has all of the wide picture");
    Ok(())
}

/// Before [`LAYS_OUT`].
extern "system" fn lays_out(film: *mut u8) {
    // SAFETY: the engine's own film, which it is about to lay out on this thread, with its fields where the function itself has them; the original is
    // there before anything of the engine's runs.
    unsafe {
        let original: extern "system" fn(*mut u8) = std::mem::transmute(ORIGINAL.load(Acquire));
        tell(film.add(PLACE).cast::<[i32; 4]>().read(), film.add(FIT).cast::<u32>().read());
        fit(film, super::budget::narrow(), as_made(), |film| original(film));
    }
}

/// Whether films that are pulled to a wide place are shown as they were made (`DARNER_WIDE_BOXES=1`).
fn as_made() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("DARNER_WIDE_BOXES").is_ok_and(|v| v.trim() == "1"))
}

/// Says once for each wide place how a film is fitted into it, for the first thirty-two.
fn tell(place: [i32; 4], how: u32) {
    static TOLD: std::sync::Mutex<Vec<([i32; 4], u32)>> = std::sync::Mutex::new(Vec::new());
    if middle(place, None).is_none() {
        return;
    }
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    if told.len() < 32 && !told.contains(&(place, how)) {
        told.push((place, how));
        let [left, top, width, height] = place;
        let how = ["as large as it is", "shown whole", "pulled to its shape", "filling it"].get(how as usize).copied().unwrap_or("in a way of its own");
        tracing::info!("the engine: a film in {width}x{height} at {left}, {top} is {how}");
    }
}

/// `lay` is told to show a film whole that would fill a place wider than 16:9, or all of an interface of the size `narrow`; and, if they are to be
/// shown `as_made`, one that is pulled to a wide place, with what it has beside its own edges.
///
/// # Safety
/// `film` has the fields above, and nobody else writes them now.
unsafe fn fit(film: *mut u8, narrow: Option<(u32, u32)>, as_made: bool, lay: impl Fn(*mut u8)) {
    // SAFETY: by contract.
    unsafe {
        let (how, flags) = (film.add(FIT).cast::<u32>(), film.add(FLAGS).cast::<u32>());
        if as_made && how.read() == PULLED && middle(film.add(PLACE).cast::<[i32; 4]>().read(), None).is_some() {
            how.write(WHOLE);
            lay(film);
            return how.write(PULLED);
        }
        let middle = if how.read() == FILLS { middle(film.add(PLACE).cast::<[i32; 4]>().read(), narrow) } else { None };
        let Some(middle) = middle else { return lay(film) };
        film.add(PART).cast::<[i32; 4]>().write(middle);
        flags.write(flags.read() | IN_PART);
        how.write(WHOLE);
        lay(film);
        how.write(FILLS);
    }
}

/// The 16:9 in the middle of a place, if that is wider (1366x768 and its like are 16:9 but for a pixel) or all of an interface of the size `narrow`,
/// which is narrower. (A small place in the interface may be narrow on purpose.)
fn middle([left, top, width, height]: [i32; 4], narrow: Option<(u32, u32)>) -> Option<[i32; 4]> {
    if narrow.is_some_and(|(w, h)| (i64::from(width), i64::from(height)) == (i64::from(w), i64::from(h))) {
        let low = i32::try_from(i64::from(width) * 9 / 16).ok()?;
        return Some([left, top + (height - low) / 2, width, low]);
    }
    let across = i32::try_from(i64::from(height) * 16 / 9).ok()?;
    (height > 0 && i64::from(across) * 101 < i64::from(width) * 100).then(|| [left + (width - across) / 2, top, across, height])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_that_fills_a_wide_place_is_shown_whole_in_its_middle() {
        assert_eq!(middle([0, 0, 7680, 2160], None), Some([1920, 0, 3840, 2160]));
        assert_eq!(middle([100, 20, 5160, 2160], None), Some([760, 20, 3840, 2160]));
        // An interface that is narrower: what has all of it, and nothing else that is as narrow.
        assert_eq!(middle([0, 0, 3840, 2400], Some((3840, 2400))), Some([0, 120, 3840, 2160]));
        assert_eq!(middle([0, 0, 3840, 2880], Some((3840, 2880))), Some([0, 360, 3840, 2160]));
        for not in [[0, 0, 3840, 2160], [0, 0, 1920, 1200], [40, 40, 300, 600]] {
            assert_eq!(middle(not, Some((3840, 2400))), None, "{not:?}");
        }
        for not in [[0, 0, 3840, 2160], [0, 0, 1366, 768], [0, 0, 2560, 1600], [0, 0, 0, 0], [0, 0, 1920, -1], [0, 0, i32::MAX, i32::MAX]] {
            assert_eq!(middle(not, None), None, "{not:?}");
        }
        // (place, how it is fitted) to (the part, the flags, how it is fitted while it is laid out)
        for (place, narrow, as_made, how, part, flags, during) in [
            ([0, 0, 7680, 2160], None, false, FILLS, [1920, 0, 3840, 2160], 9 | IN_PART, WHOLE),
            ([0, 0, 7680, 2160], None, true, FILLS, [1920, 0, 3840, 2160], 9 | IN_PART, WHOLE),
            ([0, 0, 3840, 2160], None, false, FILLS, [0; 4], 9, FILLS),
            ([0, 0, 7680, 2160], None, true, 0, [0; 4], 9, 0),
            ([0, 0, 7680, 2160], None, false, PULLED, [0; 4], 9, PULLED),
            // (Only where it is asked for, and only in a wide place.)
            ([0, 0, 7680, 2160], None, true, PULLED, [0; 4], 9, WHOLE),
            ([0, 0, 3840, 2160], None, true, PULLED, [0; 4], 9, PULLED),
            ([0, 0, 3840, 2400], Some((3840, 2400)), false, FILLS, [0, 120, 3840, 2160], 9 | IN_PART, WHOLE),
        ] {
            let mut film = [0u32; 64];
            film[PLACE / 4..PLACE / 4 + 4].copy_from_slice(&place.map(|v: i32| v as u32));
            (film[FLAGS / 4], film[FIT / 4]) = (9, how);
            let before = film;
            let seen = std::cell::Cell::new(None);
            // SAFETY: a film of the test's own, large enough for every field.
            unsafe { fit(film.as_mut_ptr().cast(), narrow, as_made, |f| seen.set(Some(f.add(FIT).cast::<u32>().read()))) };
            assert_eq!(seen.get(), Some(during));
            assert_eq!(film[PART / 4..PART / 4 + 4], part.map(|v: i32| v as u32));
            assert_eq!((film[FLAGS / 4], film[FIT / 4]), (flags, how));
            for i in (0..film.len()).filter(|i| !(PART / 4..=FLAGS / 4).contains(i)) {
                assert_eq!(film[i], before[i], "{i}");
            }
        }
    }
}
