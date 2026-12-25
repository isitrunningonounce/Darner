//! Sharper textures than the engine would load (F1's "Sharper textures"), where the console left some out for the sake of its disk and memory.
//!
//! Which levels of a texture the engine loads goes by how large the thing is in the picture *as it is drawn*. Under an upscaler that is smaller than
//! the screen, while the samplers read finer levels for it (the bias the upscaler sets, `mip_bias` in [`darner_game::mips::Mips`]): those are not
//! there then. The engine has a scale for just that (`exp2(-bias)`, `scales[2]`), but every quality of its texture streaming turns it off, and it
//! takes 1 in its place ([`SCALE`]). That 1 becomes a number of ours: how much larger the screen is than what is drawn, at most one level's worth.
//!
//! And from 28 m/s on (about 100 km/h) it holds back every texture that would get finer: things of less than 7 m stay at their coarsest, the rest
//! at the second or third count of levels. The comparison for that ([`SPEED`]) reads a number of ours, too: the engine's own, or one nobody reaches.
//! (What else goes by that speed, the order things are loaded in among it, reads the engine's as before.)
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*};

/// `vmovss xmm0, [1.0]` in what the engine does once a frame for its scales, the only place that takes this 1 for the textures.
const SCALE: usize = 0xB1_8F8C;
const CODE: [u8; 8] = [0xc5, 0xfa, 0x10, 0x05, 0x44, 0xdf, 0x4a, 0x05];
/// `vucomiss xmm0, [the speed]` in the function that holds back a texture which would get finer.
const SPEED: usize = 0x4FC_AB68;
const SPEED_CODE: [u8; 8] = [0xc5, 0xf8, 0x2e, 0x05, 0xc0, 0xcc, 0x90, 0x04];
/// The engine's own number for it, in metres a second, which it writes at its start.
const ITS_SPEED: usize = 0x98D_7830;
const _: () = assert!(SPEED + 8 + 0x490_ccc0 == ITS_SPEED);
const NOBODY_S: f32 = 1.0e9;
/// One level finer has twice the texels in each direction. (More would ask four times and more of the memory of cards that draw little for want of it.)
const MOST: f32 = 2.0;

static WANTED: AtomicBool = AtomicBool::new(false);
/// The number in the 1's place, the one in the speed's, and the engine's speed, as addresses (0: the code is another).
static OURS: AtomicUsize = AtomicUsize::new(0);
static FROM: AtomicUsize = AtomicUsize::new(0);
static ITS: AtomicUsize = AtomicUsize::new(0);

/// From the next frame on.
pub fn want(on: bool) {
    WANTED.store(on, Relaxed);
}

/// The number for so large a part of the screen's width that is drawn.
fn scale(on: bool, part: f32) -> f32 {
    if on && part > 0.0 { (1.0 / part).clamp(1.0, MOST) } else { 1.0 }
}

/// Once a frame, on the thread that looks after the engine's settings.
pub(crate) fn frame() {
    let on = WANTED.load(Relaxed);
    let [ours, from, its] = [&OURS, &FROM, &ITS].map(|a| a.load(Acquire));
    if ours == 0 || from == 0 || its == 0 {
        return;
    }
    // SAFETY: two numbers of ours and one of the engine's, four bytes at an address of four's multiple each, there as long as the program is.
    let [ours, from, its] = [ours, from, its].map(|at| unsafe { &*(at as *const AtomicU32) });
    let new = scale(on, crate::render::upscaler::drawn_part());
    let was = f32::from_bits(ours.swap(new.to_bits(), Relaxed));
    from.store(if on { NOBODY_S.to_bits() } else { its.load(Relaxed) }, Relaxed);
    static WAS: AtomicBool = AtomicBool::new(false);
    if WAS.swap(on, Relaxed) != on || was != new {
        tracing::info!(
            "the engine: textures are loaded for a picture {new:.2} times as wide as the one it draws, and {} at speed",
            if on { "not held back" } else { "held back" }
        );
    }
}

#[cfg(test)]
pub(crate) fn is_in(image: &[u8]) -> bool {
    image[SCALE..].starts_with(&CODE) && image[SPEED..].starts_with(&SPEED_CODE)
}

/// Has the instruction at `at`, eight bytes whose last four say where its number is, read one of ours instead, `first` until it is changed. Where
/// that is.
///
/// # Safety
/// `at` is in the program's code, and nothing of it runs yet.
unsafe fn read_ours(at: usize, code: &[u8; 8], first: f32) -> Result<usize, darner_loader::DetourError> {
    let number = darner_loader::near_data(at, 4)?;
    // SAFETY: four bytes of ours, which nobody else has yet.
    unsafe { (number as *mut f32).write(first) };
    let mut new = *code;
    new[4..].copy_from_slice(&(number.wrapping_sub(at + code.len()) as i32).to_le_bytes());
    // SAFETY: by contract; the bytes are compared, and the instruction reads four bytes as before, near enough for it.
    unsafe { darner_loader::patch(at, code, &new) }?;
    Ok(number)
}

/// Puts numbers of ours in the places of the 1 and of the speed.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) {
    // SAFETY: by contract. (The speed is the engine's from the first frame on; until then no texture is held back, and nobody drives.)
    let done = unsafe { read_ours(base + SCALE, &CODE, 1.0).and_then(|one| Ok((one, read_ours(base + SPEED, &SPEED_CODE, NOBODY_S)?))) };
    match done {
        Ok((ours, from)) => {
            ITS.store(base + ITS_SPEED, Release);
            FROM.store(from, Release);
            OURS.store(ours, Release);
        }
        Err(e) => tracing::warn!("the engine: textures are loaded as it does it, \"Sharper textures\" does nothing: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_much_finer_as_the_screen_is_larger_and_never_more_than_a_level() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} {b}");
        near(scale(true, 2.0 / 3.0), 1.5);
        near(scale(true, 0.5), 2.0);
        near(scale(true, 1.0 / 3.0), MOST);
        for part in [1.0, 1.5, 0.0, f32::NAN] {
            assert_eq!(scale(true, part), 1.0, "{part}");
        }
        assert_eq!(scale(false, 0.5), 1.0);
    }

    /// The two instructions as they are in the program, somewhere of our own.
    #[test]
    fn an_instruction_reads_our_number() {
        for code in [CODE, SPEED_CODE] {
            let place = Box::leak(Box::new([0u64; 1]));
            place[0] = u64::from_le_bytes(code);
            let at = place.as_ptr() as usize;
            // SAFETY: eight bytes nobody runs.
            let number = unsafe { read_ours(at, &code, 28.0) }.unwrap();
            // SAFETY: the same, and the number that was made for them.
            let (now, value) = unsafe { ((at as *const [u8; 8]).read_volatile(), (number as *const f32).read_volatile()) };
            assert_eq!(now[..4], code[..4], "the same instruction");
            let away = i32::from_le_bytes(now[4..].try_into().unwrap());
            assert_eq!((at + 8).wrapping_add_signed(away as isize), number);
            assert_eq!((value, number % 4), (28.0, 0));
            // SAFETY: the same.
            assert!(unsafe { read_ours(at, &code, 1.0) }.is_err(), "it is another instruction now");
        }
    }
}
