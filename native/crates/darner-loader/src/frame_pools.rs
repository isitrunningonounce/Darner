//! A thread asks a frame pool for room before the pools are set up (`+0x31f50`, build 1.0.2.1).
//!
//! The pools the game takes each frame's memory from keep what they have left in a word each. The start writes the words on one thread, while others
//! begin already: one that asks first reads 0, no pool at all, and the game stops itself with `int3`. The word is written moments later, so the thread
//! waits here for it and goes on behind the game's read with the word as it is then. A pool that is set up and full is left to the game, and after ten
//! seconds without a word so is this. (Darner's `pool_not_set_up_yet`, GPL-3.0-or-later.)

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{EXCEPTION_BREAKPOINT, GetLastError, SetLastError};
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD};

use crate::script_null::read;

/// The pools' words.
const WORDS: usize = 0x77a_e340;
const POOLS: u64 = 6;

/// The game's read of the word: `lea rax,[words]`, `mov r14,[rax+r12*8]`. Behind it a test of a flag that was set on the way to the stop.
const LOOK: usize = 0x3_1ee0;
const LOOK_CODE: [u8; 11] = [0x48, 0x8d, 0x05, 0x59, 0xc4, 0x77, 0x07, 0x4e, 0x8b, 0x34, 0xe0];
/// Behind that test.
const GOES_ON: usize = 0x3_1ef4;
const STOP: usize = 0x3_1f50;
const STOP_CODE: [u8; 5] = [0xcc, 0x48, 0x89, 0xe9, 0xe8];

const MOST: Duration = Duration::from_secs(10);
/// The log names so many.
const TOLD: u32 = 8;

static GUARDED_BASE: AtomicUsize = AtomicUsize::new(0);
static COUNT: AtomicU32 = AtomicU32::new(0);

/// Has it answered in the program mapped at `base`, if its code is the known one; whether it does. Call before any of its code runs.
pub fn wait_for_pools(base: usize) -> bool {
    let on = known(base);
    GUARDED_BASE.store(if on { base } else { 0 }, Relaxed);
    on
}

fn known(base: usize) -> bool {
    base != 0 && base.checked_add(LOOK).and_then(read) == Some(LOOK_CODE) && base.checked_add(STOP).and_then(read) == Some(STOP_CODE)
}

/// For the exception handler: `true` if `ctx` now goes on behind the game's read. `false` leaves everything as it was.
pub(crate) fn recover(fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let base = GUARDED_BASE.load(Relaxed);
    if base == 0 {
        return false;
    }
    // SAFETY: this thread's last error, which the game's code may ask for next.
    let last = unsafe { GetLastError() };
    let pool = ctx.R12;
    let waited = recover_for(base, fault, ctx, MOST, || std::thread::sleep(Duration::from_millis(1)));
    if let Some(waited) = waited {
        let times = COUNT.fetch_add(1, Relaxed) + 1;
        if times <= TOLD {
            tracing::warn!("a frame pool ({pool}) was asked before it was set up; waited {:.1} ms for it ({times} times)", waited.as_secs_f64() * 1e3);
        }
    }
    // SAFETY: as above.
    unsafe { SetLastError(last) };
    waited.is_some()
}

/// How long it waited. `ctx` is changed only for an answer.
fn recover_for(base: usize, fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT, most: Duration, mut pause: impl FnMut()) -> Option<Duration> {
    // (Windows says the `int3` or the byte behind it.)
    let stops = |at: usize| matches!(at.checked_sub(base), Some(rva) if rva == STOP || rva == STOP + 1);
    if fault.ExceptionCode != EXCEPTION_BREAKPOINT
        || fault.ExceptionFlags != 0
        || !stops(fault.ExceptionAddress as usize)
        || !stops(ctx.Rip as usize)
        // A word that was there is a pool with no room.
        || ctx.R14 != 0
        || ctx.R12 >= POOLS
        || !known(base)
    {
        return None;
    }
    let at = base.checked_add(WORDS + ctx.R12 as usize * 8)?;
    let began = Instant::now();
    loop {
        let word = u64::from_le_bytes(read(at)?);
        if word != 0 {
            (ctx.R14, ctx.Rip) = (word, (base + GOES_ON) as u64);
            return Some(began.elapsed());
        }
        if began.elapsed() >= most {
            return None;
        }
        pause();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_code_leads_to_these_places() {
        let word = i32::from_le_bytes(LOOK_CODE[3..7].try_into().unwrap()) as isize;
        assert_eq!((LOOK + 7).wrapping_add_signed(word), WORDS);
        // The test of the flag and its jump take 9 bytes.
        assert_eq!(LOOK + LOOK_CODE.len() + 9, GOES_ON);
    }

    #[test]
    fn a_thread_waits_for_the_pools_to_be_set_up_and_goes_on_with_its_word() {
        let mut image = vec![0u8; WORDS + 8 * POOLS as usize];
        let base = image.as_mut_ptr() as usize;
        image[LOOK..LOOK + LOOK_CODE.len()].copy_from_slice(&LOOK_CODE);
        assert!(!known(base) && !known(0));
        image[STOP..STOP + STOP_CODE.len()].copy_from_slice(&STOP_CODE);
        assert!(known(base));

        // SAFETY: plain data.
        let (mut ctx, mut fault): (CONTEXT, EXCEPTION_RECORD) = unsafe { std::mem::zeroed() };
        let stop = base + STOP;
        ctx.Rip = stop as u64;
        ctx.R12 = 1;
        fault.ExceptionCode = EXCEPTION_BREAKPOINT;
        fault.ExceptionAddress = stop as *mut _;
        let none = || panic!("no wait here");
        // Nobody sets it up: the crash report's.
        assert!(recover_for(base, &fault, &mut ctx, Duration::ZERO, none).is_none());
        assert_eq!((ctx.Rip, ctx.R14), (stop as u64, 0));

        const WORD: u64 = 0x0040_0000_0000_0000;
        let mut pauses = 0;
        let waited = recover_for(base, &fault, &mut ctx, MOST, || {
            pauses += 1;
            // Another pool's word first.
            let pool = if pauses == 3 { 1 } else { 2 };
            // SAFETY: inside the image, which nothing else uses meanwhile.
            unsafe { ((base + WORDS + pool * 8) as *mut u64).write_unaligned(WORD) };
        });
        assert!(waited.is_some());
        assert_eq!((pauses, ctx.Rip, ctx.R14), (3, (base + GOES_ON) as u64, WORD));

        // A pool that was there and is full, a number there is no pool of, another exception there.
        ctx.Rip = stop as u64;
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        (ctx.R14, ctx.R12) = (0, POOLS);
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        ctx.R12 = 1;
        fault.ExceptionFlags = 1;
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        fault.ExceptionFlags = 0;
        fault.ExceptionAddress = (stop - 1) as *mut _;
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        fault.ExceptionAddress = (stop + 1) as *mut _;
        ctx.Rip = stop as u64 + 1;

        // Through the handler of exceptions.
        assert!(wait_for_pools(base));
        let mut info = windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS { ExceptionRecord: &mut fault, ContextRecord: &mut ctx };
        // SAFETY: both records live here.
        assert_eq!(unsafe { crate::crash::handler(&mut info) }, -1);
        assert_eq!((ctx.Rip, ctx.R14), ((base + GOES_ON) as u64, WORD));
        image[STOP] = 0x90;
        assert!(!wait_for_pools(base));
        assert!(!recover(&fault, &mut ctx));
    }
}
