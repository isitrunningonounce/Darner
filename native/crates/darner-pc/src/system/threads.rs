//! The game's threads and the process they run in (docs/PC_SYSTEM.md, "Threads").
//!
//! The engine lays its threads out for the console: each on one of fourteen processors, some of them far above the rest. Windows knows better
//! where they run on a PC, so its wishes for places are not passed on. What its arithmetic counts on is kept: numbers next to nothing are nothing.
use std::ffi::c_void;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Media::timeBeginPeriod;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::SystemInformation::GROUP_AFFINITY;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

use super::imports::Ours;
use super::tasks::lock;

pub(super) fn imports() -> Vec<Ours> {
    const THREADS: &str = "api-ms-win-core-processthreads-l1-1-0.dll";
    vec![
        (THREADS, "CreateThread", create as *const () as usize),
        (THREADS, "SetThreadPriority", priority as *const () as usize),
        ("api-ms-win-core-processthreads-l1-1-2.dll", "SetProcessPriorityBoost", boost as *const () as usize),
        ("api-ms-win-core-processtopology-l1-1-0.dll", "SetThreadGroupAffinity", place as *const () as usize),
    ]
}

/// Windows does not save power on this process in that way.
fn never(what: u32) -> bool {
    let state = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: what, StateMask: 0 };
    let bytes = size_of_val(&state) as u32;
    // SAFETY: a plain setting of this process, which outlives the call.
    unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const state).cast(), bytes) != 0 }
}

/// For a process without a window that somebody waits for: Windows may otherwise keep it on a processor's slow cores. One that works behind
/// everything else (idle priority) is left as it is. Whether it was asked for.
pub(crate) fn somebody_waits() -> bool {
    // SAFETY: a plain question about this process.
    unsafe { GetPriorityClass(GetCurrentProcess()) != IDLE_PRIORITY_CLASS && never(PROCESS_POWER_THROTTLING_EXECUTION_SPEED) }
}

/// What the process asks of Windows for as long as the game runs. On its first thread, before there is a window.
pub(super) fn process() {
    // SAFETY: plain settings of this process and this thread.
    unsafe {
        // It counts in the screen's own pixels.
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // The engine paces itself with waits of a few milliseconds, which take up to sixteen unless one asks. And it is not slowed down when its
        // window is behind another. (Each by itself: older versions of Windows know only the first.)
        for what in [PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION] {
            never(what);
        }
        timeBeginPeriod(1);
    }
    near_nothing_is_nothing();
}

/// On this thread numbers too small to be written in the usual way count as zero, as in every thread of the game's on the console.
fn near_nothing_is_nothing() {
    const RESULTS: u32 = 0x8000;
    const OPERANDS: u32 = 0x0040;
    let mut control = 0u32;
    // SAFETY: the thread's own control word for such arithmetic.
    unsafe {
        std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut control, options(nostack));
        control |= RESULTS | OPERANDS;
        std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const control, options(nostack));
    }
}

struct Begins {
    routine: LPTHREAD_START_ROUTINE,
    own: *mut c_void,
}

unsafe extern "system" fn begins(at: *mut c_void) -> u32 {
    // SAFETY: made by `create` for this thread alone.
    let Begins { routine, own } = *unsafe { Box::from_raw(at.cast::<Begins>()) };
    near_nothing_is_nothing();
    // SAFETY: the engine's routine, with what it wants to have there.
    routine.map_or(0, |routine| unsafe { routine(own) })
}

unsafe extern "system" fn create(
    security: *const SECURITY_ATTRIBUTES,
    stack: usize,
    routine: LPTHREAD_START_ROUTINE,
    own: *mut c_void,
    flags: u32,
    number: *mut u32,
) -> HANDLE {
    let at = Box::into_raw(Box::new(Begins { routine, own }));
    // SAFETY: as the engine asked, with ours in front.
    unsafe {
        let thread = CreateThread(security, stack, Some(begins), at.cast(), flags, number);
        if thread.is_null() {
            drop(Box::from_raw(at));
        } else if HOLDS.load(Relaxed) || one_step_up() {
            // (A number that was another thread's before is no longer that one's.)
            let (which, draws) = (GetThreadId(thread), super::base() != 0 && draws(super::base(), routine.map_or(0, |r| r as usize), own as usize, purposes()));
            let mut held = lock(&HELD);
            let held = held.get_or_insert_default();
            if draws && held.insert(which) {
                let done = SetThreadPriority(thread, at_most(held_rank(THREAD_PRIORITY_NORMAL), processors())) != 0;
                if one_step_up() {
                    tracing::info!(done, rank = GetThreadPriority(thread), "threads: a key one ({which}) stands one step up (DARNER_TEST_KEY_THREADS_UP=1)");
                } else {
                    tracing::info!("threads: one that draws ({which}) stands as high as the game's other workers");
                }
            } else if !draws {
                held.remove(&which);
            }
        }
        thread
    }
}

/// The engine's threads that draw and record are to stand as high as its workers, which spin while they wait.
static HOLDS: AtomicBool = AtomicBool::new(false);
static HELD: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

/// Before the engine makes its threads. From Darner's `recordside.rs` (GPL-3.0-or-later).
pub(crate) fn hold_render_threads(on: bool) {
    HOLDS.store(on, Relaxed);
}

/// What the engine's threads that draw and record are for, and the one of the world's turn.
const DRAWS: usize = 0x23C_EFB0;
const RECORDS: usize = 0x43C_4140;
const UPDATES: usize = 0x259_2C40;

/// Measuring only (`DARNER_TEST_KEY_THREADS_UP=1`): the threads that draw, record and turn the world stand one step above normal, whatever else runs
/// on the PC. Only these, never higher.
fn one_step_up() -> bool {
    static UP: OnceLock<bool> = OnceLock::new();
    *UP.get_or_init(|| {
        let up = std::env::var("DARNER_TEST_KEY_THREADS_UP").is_ok_and(|v| v.trim() == "1");
        if up {
            tracing::info!("threads: measuring: those that draw, record and turn the world stand one step above normal (DARNER_TEST_KEY_THREADS_UP=1)");
        }
        up
    })
}

fn purposes() -> &'static [usize] {
    if one_step_up() { &[DRAWS, RECORDS, UPDATES] } else { &[DRAWS, RECORDS] }
}

/// Where one of them stands when the engine wishes for `wish`.
fn held_rank(wish: i32) -> i32 {
    if one_step_up() { up(wish) } else { THREAD_PRIORITY_HIGHEST }
}

/// One step above normal at least. Who is to stand higher by the engine's own wish does.
fn up(wish: i32) -> i32 {
    wish.max(THREAD_PRIORITY_ABOVE_NORMAL)
}

/// Whether a thread that begins at `routine` with `own` is one of those: the engine begins all of its threads at one place, with a block whose first
/// word is what the thread is for.
///
/// # Safety
/// `base`: the program of the build this is for; `own`: what it gives the thread.
unsafe fn draws(base: usize, routine: usize, own: usize, purposes: &[usize]) -> bool {
    const BEGINS: usize = 0x221_5EA0;
    // SAFETY: by contract; what begins there reads the same word.
    routine == base + BEGINS && own != 0 && purposes.contains(&unsafe { (own as *const usize).read_unaligned() }.wrapping_sub(base))
}

fn processors() -> usize {
    static PROCESSORS: OnceLock<usize> = OnceLock::new();
    *PROCESSORS.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
}

/// How high a thread may stand where there are few processors: the engine's many threads far above the rest would leave the driver's none.
fn at_most(wish: i32, processors: usize) -> i32 {
    const FEW: usize = 12;
    if processors <= FEW && (THREAD_PRIORITY_ABOVE_NORMAL + 1..THREAD_PRIORITY_TIME_CRITICAL).contains(&wish) {
        THREAD_PRIORITY_ABOVE_NORMAL
    } else {
        wish
    }
}

/// How low a thread may stand: the engine's "idle" and "lowest" ones, the one that loads the streamed world among them, are "below normal". On the
/// console they have what the rest of the game leaves of its processors. On a PC other programs and the driver's compiler stand there as well, and
/// with all processors busy such a thread stood ready for seconds and did not run. Below normal is still under every thread that works on a frame.
/// The rule is Darner's (`darner-hle` `placement.rs`, `title_priority`), as is `DARNER_TITLE_PRIORITIES=0`, which passes the wish on (`lowest`: none).
fn at_least(wish: i32, lowest: Option<i32>) -> i32 {
    lowest.filter(|_| (THREAD_PRIORITY_IDLE..=THREAD_PRIORITY_LOWEST).contains(&wish)).unwrap_or(wish)
}

/// What `DARNER_TITLE_PRIORITIES` says. (`normal` is a test: whether the world comes late because the thread that loads it gets no processor.)
fn lowest_of(said: Option<&str>) -> Option<i32> {
    match said.map(str::trim) {
        Some("0") => None,
        Some("normal") => Some(THREAD_PRIORITY_NORMAL),
        _ => Some(THREAD_PRIORITY_BELOW_NORMAL),
    }
}

fn lowest() -> Option<i32> {
    static LOWEST: OnceLock<Option<i32>> = OnceLock::new();
    *LOWEST.get_or_init(|| {
        let lowest = lowest_of(std::env::var("DARNER_TITLE_PRIORITIES").ok().as_deref());
        let stand = match lowest {
            None => "as it asks",
            Some(THREAD_PRIORITY_NORMAL) => "at normal",
            Some(_) => "below normal",
        };
        tracing::info!("threads: the game's idle and lowest ones stand {stand} (DARNER_TITLE_PRIORITIES=0: as it asks; =normal: at normal)");
        lowest
    })
}

/// How high those of the game's stand that load the streamed world.
pub(super) fn behind() -> i32 {
    lowest().unwrap_or(THREAD_PRIORITY_IDLE)
}

extern "system" fn priority(thread: HANDLE, wish: i32) -> i32 {
    // SAFETY: the engine's thread.
    unsafe {
        let held = (HOLDS.load(Relaxed) || one_step_up()) && lock(&HELD).as_ref().is_some_and(|held| held.contains(&GetThreadId(thread)));
        let wish = if held { held_rank(wish) } else { at_least(wish, lowest()) };
        SetThreadPriority(thread, at_most(wish, processors()))
    }
}

/// (Windows lifts a thread that was just woken a little. The console's games do without.)
extern "system" fn boost(_process: HANDLE, _off: i32) -> i32 {
    1
}

/// The thread stays where Windows puts it.
extern "system" fn place(thread: HANDLE, _wish: *const GROUP_AFFINITY, before: *mut GROUP_AFFINITY) -> i32 {
    // SAFETY: the engine's thread, and its room for the answer.
    if before.is_null() { 1 } else { unsafe { GetThreadGroupAffinity(thread, before) } }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control() -> u32 {
        let mut control = 0u32;
        // SAFETY: as above.
        unsafe { std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut control, options(nostack)) };
        control & 0x8040
    }

    #[test]
    fn a_thread_of_the_games_begins_with_its_arithmetic() {
        unsafe extern "system" fn routine(own: *mut c_void) -> u32 {
            // SAFETY: the test's own number.
            unsafe { own.cast::<u32>().write(control()) };
            41
        }
        let mut seen = 0u32;
        // SAFETY: a thread that is waited for.
        unsafe {
            let thread = create(std::ptr::null(), 0, Some(routine), (&raw mut seen).cast(), 0, std::ptr::null_mut());
            assert!(!thread.is_null());
            WaitForSingleObject(thread, INFINITE);
            let mut code = 0;
            assert!(GetExitCodeThread(thread, &mut code) != 0 && code == 41);
        }
        assert_eq!((seen, control()), (0x8040, 0));
    }

    #[test]
    fn the_threads_that_draw_are_known_by_what_they_are_for() {
        const BASE: usize = 0x1_4000_0000;
        let is = |begins: usize, what: usize, purposes: &[usize]| {
            let own = [BASE + what, 0];
            // SAFETY: a block of the test's.
            unsafe { draws(BASE, BASE + begins, own.as_ptr() as usize, purposes) }
        };
        let of = |begins, what| is(begins, what, &[DRAWS, RECORDS]);
        assert!(is(0x221_5EA0, UPDATES, &[DRAWS, RECORDS, UPDATES]) && !of(0x221_5EA0, UPDATES));
        assert!(of(0x221_5EA0, 0x23C_EFB0) && of(0x221_5EA0, 0x43C_4140));
        assert!(!of(0x221_5EA0, 0x221_C1F0) && !of(0x1234, 0x23C_EFB0));
    }

    #[test]
    fn few_processors_hold_priorities_down() {
        let all = [-15, -1, 0, 1, 2, 15];
        assert_eq!(all.map(|wish| at_most(wish, 8)), [-15, -1, 0, 1, 1, 15]);
        assert_eq!(all.map(|wish| at_most(wish, 16)), all);
    }

    #[test]
    fn a_key_thread_stands_one_step_up_and_never_lower_than_it_asks() {
        let all = [-15, -2, -1, 0, 1, 2, 15];
        assert_eq!(all.map(up), [1, 1, 1, 1, 1, 2, 15]);
        assert_eq!(all.map(|wish| at_most(up(wish), 12)), [1, 1, 1, 1, 1, 1, 15]);
    }

    #[test]
    fn a_thread_that_asks_for_idle_stands_below_normal() {
        let all = [-15, -2, -1, 0, 1, 2, 15];
        assert_eq!(all.map(|wish| at_least(wish, lowest_of(None))), [-1, -1, -1, 0, 1, 2, 15]);
        assert_eq!(all.map(|wish| at_least(wish, lowest_of(Some("normal")))), [0, 0, -1, 0, 1, 2, 15]);
        assert_eq!(all.map(|wish| at_least(wish, lowest_of(Some("0")))), all);
        assert_eq!(lowest_of(Some("1")), lowest_of(None));
        // What Windows is told, on a thread of the test's.
        let stands = |wish| {
            std::thread::spawn(move || {
                // SAFETY: the thread's own handle.
                unsafe {
                    assert!(priority(GetCurrentThread(), wish) != 0);
                    GetThreadPriority(GetCurrentThread())
                }
            })
            .join()
            .unwrap()
        };
        assert_eq!([THREAD_PRIORITY_IDLE, THREAD_PRIORITY_LOWEST, THREAD_PRIORITY_NORMAL].map(stands), [-1, -1, 0]);
    }

    #[test]
    fn places_are_asked_for_and_not_taken() {
        // SAFETY: this thread, and room for the answer.
        unsafe {
            let (mut now, mut before): (GROUP_AFFINITY, GROUP_AFFINITY) = (std::mem::zeroed(), std::mem::zeroed());
            let wish = GROUP_AFFINITY { Mask: 1, Group: 0, Reserved: [0; 3] };
            assert_eq!(place(GetCurrentThread(), &wish, &mut before), 1);
            assert!(GetThreadGroupAffinity(GetCurrentThread(), &mut now) != 0);
            assert!(before.Mask == now.Mask && now.Mask.count_ones() > 1);
        }
    }

    #[test]
    fn a_process_somebody_waits_for_is_not_slowed_down() {
        // SAFETY: a plain question about this process.
        let behind_everything = unsafe { GetPriorityClass(GetCurrentProcess()) } == IDLE_PRIORITY_CLASS;
        // (The tests may run at that priority themselves: then nothing is asked for.)
        assert_eq!(somebody_waits(), !behind_everything);
        assert!(never(PROCESS_POWER_THROTTLING_EXECUTION_SPEED));
        let mut state = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: 0, StateMask: 0 };
        let bytes = size_of_val(&state) as u32;
        // SAFETY: a plain question about this process.
        let said = unsafe { GetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw mut state).cast(), bytes) };
        assert!(said != 0 && state.ControlMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0);
        assert_eq!(state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0);
    }
}
