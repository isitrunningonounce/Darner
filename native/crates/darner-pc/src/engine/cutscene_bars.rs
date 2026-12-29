//! The engine's black bars above and below its cutscenes, left out if the player wants (`DARNER_CUTSCENE_BARS=0`, F1's "Black bars in cutscenes").
//! From Darner's `mousehook.rs`.
//!
//! Its update of the bars (+0x1914670) says whether they are drawn: `seta al`, `vucomiss xmm1, xmm9` (how far they are in, against 0), `seta cl`,
//! `or al, bl`, `and al, cl`. That flag decides two things only: whether they are drawn, and whether the passes leave out the scene under them.
//! Scripts, the HUD and the camera read how far the bars are in, which stays as it is.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

const SHOWN: usize = 0x191_488c;
const CODE: [u8; 17] = [0x0f, 0x97, 0xc0, 0xc4, 0xc1, 0x78, 0x2e, 0xc9, 0x0f, 0x97, 0xc1, 0x08, 0xd8, 0x20, 0xc8, 0x89, 0xf1];
/// The byte that makes `seta cl` (0x97) `setl cl` (0x9c), never true after a `vucomiss`. One byte, so it can change while the game runs.
const AT: usize = 9;
const BY_THE_ENGINE: u8 = 0x97;
const NEVER: u8 = 0x9c;
const _: () = assert!(CODE[AT] == BY_THE_ENGINE && CODE[AT - 1] == 0x0f);

/// `vmovss xmm1, [rip + there]`, just before it: how far the bars are in. They are for cutscenes and for the cinematic camera alike.
const HOW_FAR: usize = 0x191_4876;
const READS: [u8; 4] = [0xc5, 0xfa, 0x10, 0x0d];
/// Where that number is (0: the code is another).
static AMOUNT: AtomicUsize = AtomicUsize::new(0);

/// Whether the bars are in, drawn or not: a cutscene plays, or the camera is the cinematic one.
pub(crate) fn are_in() -> bool {
    let at = AMOUNT.load(Acquire);
    // SAFETY: a number among the program's own, which stay mapped; the engine writes it whole.
    at != 0 && unsafe { (at as *const f32).read_volatile() } > 0.0
}

/// Where that byte is (0: the code is another).
static BYTE: AtomicUsize = AtomicUsize::new(0);
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// Whether the bars are drawn.
#[allow(dead_code)]
pub fn shown() -> bool {
    !HIDDEN.load(Relaxed)
}

/// Has them drawn or not, from the next frame on. `false`: that cannot be changed here.
pub fn show(on: bool) -> bool {
    let at = BYTE.load(Acquire);
    if at == 0 {
        return false;
    }
    if HIDDEN.load(Relaxed) != on {
        return true;
    }
    let byte = if on { BY_THE_ENGINE } else { NEVER };
    // SAFETY: one byte of the engine's code, compared at the start; either value makes a whole instruction. The call makes the page writable for
    // the write and flushes the code.
    let done = unsafe {
        use windows_sys::Win32::System::{Diagnostics::Debug::WriteProcessMemory, Threading::GetCurrentProcess};
        WriteProcessMemory(GetCurrentProcess(), at as _, (&raw const byte).cast(), 1, std::ptr::null_mut()) != 0
    };
    if done {
        HIDDEN.store(!on, Relaxed);
        tracing::info!("the engine: its bars in cutscenes are {}", if on { "drawn" } else { "left out" });
    } else {
        tracing::warn!("the engine: its bars in cutscenes stay as they are, their code could not be changed");
    }
    done
}

#[cfg(test)]
pub(crate) fn is_in(image: &[u8]) -> bool {
    image[SHOWN..].starts_with(&CODE)
}

/// Finds the code in the program mapped at `base`.
pub(super) fn install(base: usize) {
    // SAFETY: in the program's code, which is mapped.
    let code = unsafe { std::slice::from_raw_parts((base + SHOWN) as *const u8, CODE.len()) };
    if code != CODE {
        tracing::warn!("the engine: its bars in cutscenes are not where they were; they stay");
        return;
    }
    BYTE.store(base + SHOWN + AT, Release);
    // SAFETY: as above, a few bytes before it.
    let reads = unsafe { std::slice::from_raw_parts((base + HOW_FAR) as *const u8, 8) };
    if let Some(there) = reads.strip_prefix(&READS) {
        let there = i32::from_le_bytes([there[0], there[1], there[2], there[3]]);
        AMOUNT.store((base + HOW_FAR + 8).wrapping_add_signed(there as isize), Release);
    } else {
        tracing::warn!("the engine: how far its bars are in is not read where it was; the cinematic camera is not noticed");
    }
    if std::env::var("DARNER_CUTSCENE_BARS").is_ok_and(|v| v.trim() == "0") {
        show(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_byte_changes_and_comes_back() {
        assert!(!show(false), "not found yet");
        let mut image = vec![0u8; SHOWN + CODE.len()];
        image[SHOWN..].copy_from_slice(&CODE);
        // (The number lies 0xfe before what reads it here.)
        let number = HOW_FAR + 8 - 0xfe;
        image[HOW_FAR..HOW_FAR + 4].copy_from_slice(&READS);
        image[HOW_FAR + 4..HOW_FAR + 8].copy_from_slice(&(-0xfei32).to_le_bytes());
        assert!(!are_in(), "not found yet");
        install(image.as_ptr() as usize);
        let now = || (0..CODE.len()).map(|i| unsafe { (image.as_ptr().add(SHOWN + i)).read_volatile() }).collect::<Vec<_>>();
        assert!(shown() && now() == CODE);
        for far in [0.0f32, 0.3, 1.0, 0.0] {
            unsafe { image.as_ptr().add(number).cast_mut().cast::<f32>().write_unaligned(far) };
            assert_eq!(are_in(), far > 0.0);
        }
        assert!(show(false) && !shown());
        let mut without = CODE;
        without[AT] = NEVER;
        assert_eq!(now(), without);
        assert!(show(true) && shown() && now() == CODE);
        BYTE.store(0, Release);
        AMOUNT.store(0, Release);
    }
}
