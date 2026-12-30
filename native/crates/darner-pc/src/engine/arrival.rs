//! The camera's flight over the place before the player may move, left out once a saved game has loaded (F1's "Skip camera flight").
//!
//! While the loading picture is still up, the game's script asks which scenes there are for coming back at this place
//! (`_GET_ALL_RESPAWN_ANIM_SCENES_FOR_TYPE`), makes one of them (`CREATE_ANIM_SCENE`) and plays it. The picture goes, the camera flies for about eight
//! seconds, and only at the scene's end may the player move.
//!
//! No step of that is passed over. The scene is only told that it lasts a thousandth of a second: it is at its end as soon as it plays, and the script
//! goes on the way it does at every scene's end. (Not nought: the engine's own question how far a scene is answers 0 for one without a length.) What the
//! game waits for behind the loading picture, the place itself and its pauses after that, stays as it is.
//!
//! It has to be a scene the script made while it chose one for coming back, by its name, and the loading picture has to be up. So the scenes after a
//! death, of missions and of the story keep their length.
//!
//! Two calls inside the two commands go through here; the commands' own beginnings stay as they are, for mods that look for them. Everything that is
//! called or read is compared first, and if one byte is another, neither call is changed and the flight stays. With the row off, as it comes, both calls go
//! straight on: nothing is noted, asked or written.
//!
//! From Faster Startup by Zlizz3R (MIT, `github.com/Zlizz3R/faster-startup`; NOTICE.md).
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Mutex, PoisonError};

use crate::title::{get, put};

/// In the command that asks for the scenes: the call that finds them, `(type, where to) -> how many`.
const ASKS: usize = 0x03C1_9177;
const ASKS_IS: [u8; 5] = [0xE8, 0x34, 0x72, 0, 0];
const FINDS: usize = 0x03C2_03B0;
/// In the command that makes a scene: the call that does it, `(answer, name, list, flags, two more) -> answer`.
const MAKES: usize = 0x04BF_3167;
const MAKES_IS: [u8; 5] = [0xE8, 0x14, 0x9F, 0x01, 0];
const MADE: usize = 0x04C0_D080;

/// Whether the loading picture is up: `cmp dword [rip + ..], 0; setne al; ret`, all of it.
const LOADING: usize = 0x04F8_62D0;
const LOADING_IS: [u8; 11] = [0x83, 0x3D, 0xF9, 0xDB, 0x4C, 0x02, 0, 0x0F, 0x95, 0xC0, 0xC3];
/// Puts the scene that plays, or nothing, where it is told to: `(where to)`.
const PLAYING: usize = 0x051B_4150;
const PLAYING_IS: [u8; 14] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCE, 0xE8, 0x32, 0xF4, 0xBE, 0xFF];

/// A scene's name and how long it lasts, in seconds.
const NAME: usize = 0x5C;
const LASTS: usize = 0x480;
/// Where the engine reads the two itself: how far a scene is, `[+0x460] / [+0x480]` if that is above 0, and a scene compared by its name.
const HOW_FAR: usize = 0x01FF_F223;
const HOW_FAR_IS: [u8; 30] = [
    0xC5, 0xFA, 0x10, 0x86, 0x80, 0x04, 0, 0, 0xC5, 0xC8, 0x57, 0xF6, 0xC5, 0xF8, 0x2E, 0xC6, 0x76, 0x0C, 0xC5, 0xFA, 0x10, 0x8E, 0x60, 0x04, 0, 0, 0xC5, 0xF2, 0x5E,
    0xF0,
];
const BY_NAME: usize = 0x0024_9941;
const BY_NAME_IS: [u8; 9] = [0x8B, 0x4E, 0x5C, 0x81, 0xF9, 0x08, 0x2C, 0x76, 0x52];

const COMPARED: [(usize, &[u8]); 6] =
    [(ASKS, &ASKS_IS), (MAKES, &MAKES_IS), (LOADING, &LOADING_IS), (PLAYING, &PLAYING_IS), (HOW_FAR, &HOW_FAR_IS), (BY_NAME, &BY_NAME_IS)];

/// So long a flight lasts now.
const AT_ONCE: f32 = 0.001;
/// A scene that says it lasts shorter or longer than this is none of these flights, or not read in yet.
const FLIGHTS: std::ops::Range<f32> = 0.5..60.0;

// ---- Which scene it is ----------------------------------------------------------------------------------------------------------------------------

/// What the script has made since it asked for the scenes for coming back.
struct Arrival {
    names: [u32; 8],
    made: usize,
}

impl Arrival {
    const NEW: Self = Self { names: [0; 8], made: 0 };

    fn makes(&mut self, name: u32) {
        if name != 0 && self.made < self.names.len() && !self.has(name) {
            self.names[self.made] = name;
            self.made += 1;
        }
    }

    fn has(&self, name: u32) -> bool {
        self.names[..self.made].contains(&name)
    }

    /// Whether a scene of this name and length is the flight.
    fn is_flight(&self, name: u32, lasts: f32) -> bool {
        self.has(name) && FLIGHTS.contains(&lasts)
    }
}

static ARRIVAL: Mutex<Arrival> = Mutex::new(Arrival::NEW);
/// The script has asked, and the flight has not come yet.
static OPEN: AtomicBool = AtomicBool::new(false);
/// The player wants it left out (off as it comes).
static WANTED: AtomicBool = AtomicBool::new(false);
/// Where the program is (0: the flight stays).
static BASE: AtomicUsize = AtomicUsize::new(0);

/// Whether the flight is left out, from the next saved game on that is loaded.
pub fn leave_out(on: bool) {
    WANTED.store(on, Relaxed);
    if !on {
        OPEN.store(false, Release);
    }
}

#[cfg(test)]
pub(crate) fn left_out() -> bool {
    WANTED.load(Relaxed)
}

/// The script asks which scenes there are for coming back.
fn asked(loading: impl FnOnce() -> bool) {
    // (Asked again before the flight has come, what was made since the first time still counts.)
    if WANTED.load(Relaxed) && !OPEN.load(Acquire) && loading() {
        *ARRIVAL.lock().unwrap_or_else(PoisonError::into_inner) = Arrival::NEW;
        OPEN.store(true, Release);
    }
}

/// The script makes a scene.
fn made(name: u32, loading: impl FnOnce() -> bool) {
    if OPEN.load(Acquire) && loading() {
        ARRIVAL.lock().unwrap_or_else(PoisonError::into_inner).makes(name);
    }
}

/// Looks for the flight among what plays, and makes it short: how long it was. `scene`: the one that plays, or 0.
///
/// # Safety
/// `scene` is 0 or one of the engine's scenes, which stays while this runs.
unsafe fn look(loading: impl FnOnce() -> bool, scene: impl FnOnce() -> usize) -> Option<f32> {
    if !OPEN.load(Acquire) {
        return None;
    }
    if !loading() {
        // (The picture went without a flight.)
        OPEN.store(false, Release);
        return None;
    }
    let scene = scene();
    if scene == 0 {
        return None;
    }
    // SAFETY: by contract. The script that made the scene is the one that takes it away, and this runs on the script's thread, behind its update; whoever
    // reads the length meanwhile gets the old one or the new one, for it is written whole.
    unsafe {
        let lasts = get::<f32>(scene + LASTS);
        if !ARRIVAL.lock().unwrap_or_else(PoisonError::into_inner).is_flight(get(scene + NAME), lasts) {
            return None;
        }
        put(scene + LASTS, AT_ONCE);
        OPEN.store(false, Release);
        Some(lasts)
    }
}

// ---- In the engine's places -----------------------------------------------------------------------------------------------------------------------

/// Whether the loading picture is up.
fn loading(base: usize) -> bool {
    // SAFETY: the engine's function, compared as this went in; it reads one number of the program's.
    unsafe { std::mem::transmute::<usize, extern "win64" fn() -> bool>(base + LOADING)() }
}

extern "win64" fn finds(kind: u32, to: usize) -> u32 {
    let base = BASE.load(Acquire);
    asked(|| loading(base));
    // SAFETY: the function the call went to.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(u32, usize) -> u32>(base + FINDS)(kind, to) }
}

extern "win64" fn makes(answer: usize, name: u32, list: usize, flags: u32, e: usize, f: usize) -> usize {
    let base = BASE.load(Acquire);
    made(name, || loading(base));
    // SAFETY: the function the call went to; of the last two it reads a byte each, which are handed on as they came.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, u32, usize, u32, usize, usize) -> usize>(base + MADE)(answer, name, list, flags, e, f) }
}

/// Behind each update of the game's scripts, on their thread ([`crate::scripthook`]).
pub(crate) fn turn() {
    let base = BASE.load(Acquire);
    let playing = || {
        let mut scene = 0usize;
        // SAFETY: the engine's function, compared as this went in, on a thread that asks it such things itself.
        unsafe { std::mem::transmute::<usize, extern "win64" fn(*mut usize) -> usize>(base + PLAYING)(&mut scene) };
        scene
    };
    // SAFETY: the scene the engine names, or 0.
    if let Some(lasted) = unsafe { look(|| loading(base), playing) } {
        tracing::info!("the engine: the camera's flight before the player may move is left out ({lasted:.1} s)");
    }
}

/// The first place that is not as it was found, if one is not.
fn another(is: impl Fn(usize, &[u8]) -> bool) -> Option<usize> {
    COMPARED.iter().find(|(at, bytes)| !is(*at, bytes)).map(|(at, _)| *at)
}

#[cfg(test)]
pub(crate) fn is_in(image: &[u8]) -> bool {
    another(|at, bytes| image[at..].starts_with(bytes)).is_none()
}

/// Both calls go through here, or neither: where something, a mod perhaps, has changed one of the six places before us, or a call cannot be aimed here,
/// all stay as they were, and so does the flight. `Err`: a call could not even be put back.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    // SAFETY: by contract these are code of the program.
    if let Some(at) = another(|at, bytes| unsafe { std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) } == bytes) {
        tracing::warn!("the engine: something, a mod perhaps, has changed the place at +{at:#x} before us; the camera's flight after loading stays");
        return Ok(());
    }
    BASE.store(base, Release);
    let calls = [(ASKS, &ASKS_IS, finds as *const () as usize), (MAKES, &MAKES_IS, makes as *const () as usize)];
    for (i, (at, is, ours)) in calls.iter().enumerate() {
        // SAFETY: by contract; ours has the signature of what was called, and hands on to it.
        let Err(e) = (unsafe { darner_loader::call_site(base + at, is, *ours) }) else { continue };
        tracing::warn!("the engine: the call at +{at:#x} cannot be aimed at us ({e}); the camera's flight after loading stays");
        for (at, is, _) in &calls[..i] {
            // SAFETY: as above: the call as it was, over the one just written.
            unsafe { darner_loader::patch(base + at, &std::ptr::read((base + at) as *const [u8; 5]), *is) }
                .map_err(|e| format!("the engine: the call at +{at:#x} cannot be put back: {e}"))?;
        }
        BASE.store(0, Release);
        break;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// They share what this module keeps.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// A scene as the engine has it, as far as it is looked at.
    struct Scene(Vec<u8>);

    impl Scene {
        fn new(name: u32, lasts: f32) -> Self {
            let mut all = vec![0u8; LASTS + 4];
            all[NAME..NAME + 4].copy_from_slice(&name.to_le_bytes());
            all[LASTS..].copy_from_slice(&lasts.to_le_bytes());
            Self(all)
        }

        fn lasts(&self) -> f32 {
            f32::from_le_bytes(self.0[LASTS..].try_into().unwrap())
        }

        /// One turn of the scripts while it plays.
        fn plays(&mut self, loading: bool) -> Option<f32> {
            let at = self.0.as_mut_ptr() as usize;
            // SAFETY: a scene of our own.
            unsafe { look(|| loading, || at) }
        }
    }

    const FLIGHT: u32 = 0x1234_5678;
    const STORY: u32 = 0x8765_4321;

    #[test]
    fn the_calls_go_where_they_are_said_to() {
        for (at, is, to) in [(ASKS, ASKS_IS, FINDS), (MAKES, MAKES_IS, MADE)] {
            let by = i32::from_le_bytes(is[1..].try_into().unwrap());
            assert_eq!((is[0], (at + 5).wrapping_add_signed(by as isize)), (0xE8, to), "{at:#x}");
        }
        // What the engine reads is what is read and written here.
        let field = |code: &[u8]| u32::from_le_bytes(code[4..8].try_into().unwrap()) as usize;
        assert_eq!((field(&HOW_FAR_IS), usize::from(BY_NAME_IS[2])), (LASTS, NAME));
    }

    #[test]
    fn the_flight_is_at_its_end_at_once_and_only_once() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        leave_out(true);
        asked(|| true);
        made(FLIGHT, || true);
        asked(|| true);
        let mut flight = Scene::new(FLIGHT, 8.1);
        // SAFETY: nothing plays.
        assert_eq!(unsafe { look(|| true, || 0) }, None, "it does not play yet");
        assert_eq!((flight.plays(true), flight.lasts()), (Some(8.1), AT_ONCE));
        // The same scene again, in the same loading: the script did not ask anew.
        let mut again = Scene::new(FLIGHT, 8.1);
        assert!(!OPEN.load(Relaxed), "the turns have nothing more to do");
        made(FLIGHT, || true);
        assert_eq!((again.plays(true), again.lasts(), flight.lasts()), (None, 8.1, AT_ONCE));
        // The next saved game that is loaded, at another place.
        asked(|| true);
        made(STORY, || true);
        assert_eq!(again.plays(true), None, "that was the last one's");
        assert_eq!(Scene::new(STORY, 7.0).plays(true), Some(7.0));
    }

    #[test]
    fn other_scenes_keep_their_length() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        leave_out(true);
        // After a death: no loading picture.
        asked(|| false);
        made(FLIGHT, || false);
        assert!(!OPEN.load(Relaxed));
        // A scene of the story, made before the script asked, plays while the picture is up.
        made(STORY, || true);
        asked(|| true);
        made(FLIGHT, || true);
        let mut story = Scene::new(STORY, 40.0);
        assert_eq!((story.plays(true), story.lasts()), (None, 40.0));
        // One that is not read in yet waits for its turn, and one without an end stays.
        for lasts in [0.0, f32::NAN, 3600.0] {
            assert_eq!(Scene::new(FLIGHT, lasts).plays(true), None);
        }
        assert_eq!(Scene::new(FLIGHT, 8.0).plays(true), Some(8.0));
        // The picture went before the flight came: whatever plays from then on is let be.
        asked(|| true);
        made(FLIGHT, || true);
        let mut late = Scene::new(FLIGHT, 8.0);
        assert_eq!((late.plays(false), late.lasts(), OPEN.load(Relaxed)), (None, 8.0, false));
    }

    #[test]
    fn switched_off_it_stays_also_in_the_middle_of_loading() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        leave_out(true);
        asked(|| true);
        made(FLIGHT, || true);
        leave_out(false);
        assert!(!OPEN.load(Relaxed));
        // With the row off nothing is noted, the engine is not even asked, and the flight keeps its length.
        asked(|| panic!("not to be asked"));
        made(FLIGHT, || panic!("not to be asked"));
        assert!(!OPEN.load(Relaxed));
        let mut flight = Scene::new(FLIGHT, 8.0);
        assert_eq!((flight.plays(true), flight.lasts()), (None, 8.0));
        // On again while the same saved game loads: it counts from the script's next question on, with what is made from there.
        leave_out(true);
        made(STORY, || true);
        assert!(!OPEN.load(Relaxed));
        asked(|| true);
        assert_eq!(Scene::new(FLIGHT, 8.0).plays(true), None);
        made(FLIGHT, || true);
        assert_eq!(Scene::new(FLIGHT, 8.0).plays(true), Some(8.0));
    }

    #[test]
    fn there_is_room_for_a_few_and_each_counts_once() {
        let mut arrival = Arrival::NEW;
        for name in [0, 5, 5, 6].into_iter().chain(10..30) {
            arrival.makes(name);
        }
        assert!(!arrival.has(0) && arrival.has(5) && arrival.has(6) && arrival.has(15) && !arrival.has(16));
    }

    /// A program with nothing in it but the six places.
    fn program() -> Vec<u8> {
        let mut image = vec![0u8; PLAYING + 0x1000];
        for (at, bytes) in COMPARED {
            image[at..at + bytes.len()].copy_from_slice(bytes);
        }
        image
    }

    /// Which of the six places are as the game has them, after [`install`].
    fn installed(image: &mut [u8]) -> [bool; 6] {
        // SAFETY: a program of our own that never runs.
        unsafe { install(image.as_mut_ptr() as usize) }.unwrap();
        COMPARED.map(|(at, bytes)| image[at..].starts_with(bytes))
    }

    #[test]
    fn both_calls_are_aimed_here_or_neither() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        // All six match: the two calls go through here, still as calls, and what is only read stays.
        let mut image = program();
        assert_eq!(installed(&mut image), [false, false, true, true, true, true]);
        assert_eq!((image[ASKS], image[MAKES], BASE.swap(0, Relaxed)), (0xE8, 0xE8, image.as_ptr() as usize));
        // One place differs, whichever and in whichever byte: neither is written, that place stays as somebody made it.
        let mut image = program();
        for (i, (at, bytes)) in COMPARED.into_iter().enumerate() {
            for other in [at, at + bytes.len() - 1] {
                image[other] ^= 0x40;
                assert_eq!(installed(&mut image), std::array::from_fn(|k| k != i), "+{other:#x}");
                assert_eq!(BASE.load(Relaxed), 0);
                image[other] ^= 0x40;
            }
        }
    }

    #[test]
    fn one_other_byte_and_nothing_is_changed() {
        let is = |at: usize, bytes: &[u8]| COMPARED.contains(&(at, bytes));
        assert_eq!(COMPARED.map(|(at, _)| at), [ASKS, MAKES, LOADING, PLAYING, HOW_FAR, BY_NAME], "all that is called, changed or read");
        assert_eq!(another(is), None);
        for (changed, _) in COMPARED {
            assert_eq!(another(|at, bytes| at != changed && is(at, bytes)), Some(changed));
        }
    }
}
