//! A frame's jobs find no context free (`+0x8f67e7`, build 1.0.2.1).
//!
//! The game keeps a few contexts for the jobs of its frames in a pool. Where none is free it stops itself with `int3`: that happens when a frame took
//! so long that the ones before still hold all of them. They come back when those jobs end, so the thread waits here and then takes one the game's own
//! way, at its own look at the list of free ones; who else waits still goes through the game's compare-and-swap. After five seconds without one it is
//! left to the crash report.
//!
//! From VODKA 0.9.1 (`crates/larp-loader/src/frame_batch_take.rs`, GPL-3.0-or-later): the recovery by switchboy (#1428), brought there by
//! BigBungus1234 (#3402).

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{EXCEPTION_BREAKPOINT, GetLastError, SetLastError};
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD};

use crate::script_null::read;

/// The program's pointer to the pool, and in the pool the head of its free list: the first free one's number in the [`NUMBER`] bits, [`NONE`] there
/// when none is.
const POOL: usize = 0x99a_ad38;
const HEAD: usize = 0x20;
const NUMBER: u64 = 0x1_ffff;
const NONE: u64 = 0x1_fffe;

/// The game's look at the head: `mov rcx,[pool]`, `mov rax,[rcx+0x20]`, `cmp eax,NONE`, `je` to the `int3`.
const LOOK: usize = 0x8f_6607;
const LOOK_CODE: [u8; 22] =
    [0x48, 0x8b, 0x0d, 0x2a, 0x47, 0x0b, 0x09, 0x48, 0x8b, 0x41, 0x20, 0x3d, 0xfe, 0xff, 0x01, 0x00, 0x0f, 0x84, 0xca, 0x01, 0x00, 0x00];
const STOP: usize = 0x8f_67e7;
/// `rsi` on the way from there. The other jump to the same `int3` (no memory, after one was taken) has 0 and is left alone.
const FROM_LOOK: u64 = 0xffff_ffff_0000_0000;

const MOST: Duration = Duration::from_secs(5);
/// The log names so many.
const TOLD: u32 = 8;

static GUARDED_BASE: AtomicUsize = AtomicUsize::new(0);
static COUNT: AtomicU32 = AtomicU32::new(0);

/// Has it answered in the program mapped at `base`, if its code is the known one; whether it does. Call before any of its code runs.
pub fn wait_for_contexts(base: usize) -> bool {
    let on = known(base);
    GUARDED_BASE.store(if on { base } else { 0 }, Relaxed);
    on
}

fn known(base: usize) -> bool {
    base != 0 && base.checked_add(LOOK).and_then(read) == Some(LOOK_CODE) && base.checked_add(STOP).and_then(read) == Some([0xcc])
}

/// Whether one is free; nothing if there is no pool to read.
fn free(base: usize) -> Option<bool> {
    let pool = usize::from_le_bytes(read(base.checked_add(POOL)?)?);
    if pool == 0 {
        return None;
    }
    let head = u64::from_le_bytes(read(pool.checked_add(HEAD)?)?);
    Some(head & NUMBER != NONE)
}

/// For the exception handler: `true` if `ctx` now goes on at the game's look. `false` leaves everything as it was.
pub(crate) fn recover(fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let base = GUARDED_BASE.load(Relaxed);
    if base == 0 {
        return false;
    }
    // SAFETY: this thread's last error, which the game's code may ask for next.
    let last = unsafe { GetLastError() };
    let waited = recover_for(base, fault, ctx, MOST, || std::thread::sleep(Duration::from_millis(1)));
    if let Some(waited) = waited {
        let times = COUNT.fetch_add(1, Relaxed) + 1;
        if times <= TOLD {
            tracing::warn!("a frame's jobs found no context free and waited {:.1} ms for one ({times} times)", waited.as_secs_f64() * 1e3);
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
        || ctx.Rax as u32 != NONE as u32
        || ctx.Rsi != FROM_LOOK
        || !known(base)
    {
        return None;
    }
    let began = Instant::now();
    while !free(base)? {
        if began.elapsed() >= most {
            return None;
        }
        pause();
    }
    ctx.Rip = (base + LOOK) as u64;
    Some(began.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_code_leads_to_these_places() {
        let word = |at: usize| i32::from_le_bytes(LOOK_CODE[at..at + 4].try_into().unwrap()) as isize;
        assert_eq!((LOOK + 7).wrapping_add_signed(word(3)), POOL);
        assert_eq!(LOOK_CODE[10] as usize, HEAD);
        assert_eq!(word(12) as u64, NONE);
        assert_eq!((LOOK + LOOK_CODE.len()).wrapping_add_signed(word(18)), STOP);
    }

    #[test]
    fn a_thread_waits_for_a_context_and_takes_it_the_games_way() {
        let mut image = vec![0u8; POOL + size_of::<usize>()];
        let base = image.as_mut_ptr() as usize;
        image[LOOK..LOOK + LOOK_CODE.len()].copy_from_slice(&LOOK_CODE);
        assert!(!known(base) && !known(0));
        image[STOP] = 0xcc;
        assert!(known(base));

        // SAFETY: plain data.
        let (mut ctx, mut fault): (CONTEXT, EXCEPTION_RECORD) = unsafe { std::mem::zeroed() };
        let stop = base + STOP;
        ctx.Rip = stop as u64;
        ctx.Rax = NONE | 0x1234_5678_0000_0000;
        ctx.Rsi = FROM_LOOK;
        fault.ExceptionCode = EXCEPTION_BREAKPOINT;
        fault.ExceptionAddress = stop as *mut _;
        let none = || panic!("no wait here");
        // No pool, and one that cannot be read.
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        image[POOL..].copy_from_slice(&1usize.to_le_bytes());
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());

        let pool = [const { std::sync::atomic::AtomicU64::new(0) }; HEAD / 8 + 1];
        let head = &pool[HEAD / 8];
        image[POOL..].copy_from_slice(&(pool.as_ptr() as usize).to_le_bytes());
        head.store(NONE | 0x1234_0000_0000, Relaxed);
        // Nobody gives one back: the crash report's.
        assert!(recover_for(base, &fault, &mut ctx, Duration::ZERO, none).is_none());
        assert_eq!(ctx.Rip, stop as u64);
        let mut pauses = 0;
        let waited = recover_for(base, &fault, &mut ctx, MOST, || {
            pauses += 1;
            if pauses == 3 {
                head.store(2, Relaxed);
            }
        });
        assert!(waited.is_some());
        assert_eq!((pauses, ctx.Rip), (3, (base + LOOK) as u64));

        // The same `int3` by its other jump, and another exception there.
        ctx.Rip = stop as u64;
        ctx.Rsi = 0;
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        ctx.Rsi = FROM_LOOK;
        fault.ExceptionFlags = 1;
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        fault.ExceptionFlags = 0;
        fault.ExceptionAddress = (stop - 1) as *mut _;
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        fault.ExceptionAddress = (stop + 1) as *mut _;
        ctx.Rip = stop as u64 + 1;

        // Through the handler of exceptions.
        assert!(wait_for_contexts(base));
        let mut info = windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS { ExceptionRecord: &mut fault, ContextRecord: &mut ctx };
        // SAFETY: both records live here.
        assert_eq!(unsafe { crate::crash::handler(&mut info) }, -1);
        assert_eq!(ctx.Rip, (base + LOOK) as u64);
        image[STOP] = 0x90;
        assert!(!wait_for_contexts(base));
        assert!(!recover(&fault, &mut ctx));
    }
}
