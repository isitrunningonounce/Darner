//! `DARNER_RECORD_SIDE` (off by default; `1` or `on` turns it on): the title's render thread and recording threads run at its
//! job pools' level, highest, and are held there. A child of `placement`,
//! whose `CreateThread` and `SetThreadPriority` call this.
//!
//! What the title asks without it: the recording threads at normal, the
//! render thread above normal, the job pools at highest (main and submit
//! time critical). Ten job threads at highest that spin while they wait
//! then take the processors from the threads whose work a frame waits on.
//! With it, the render and recording threads get highest before they first
//! run, and a later call of the title on them asking another level is
//! counted and given highest instead. Highest goes through the same rules
//! as the title's own asks (`DARNER_TITLE_PRIORITY_MAX` caps it, as it caps
//! the job pools). Processors are not touched.
//!
//! How a thread is told apart: every frame thread of the title is made by
//! one function that hands `CreateThread` the same start (a trampoline) and
//! a block whose first word is the thread's entry, which names it (render,
//! recording). A thread with another start or another entry is left as the
//! title asks.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Mutex, OnceLock};

use crate::modules::files::host;

/// Whether the switch is on (read once). Off unless asked (`1`/`on`): held at
/// highest, the render and recording threads took the processors from the
/// title's sound threads in busy scenes, and a player heard crackling from
/// the release that turned it on, gone with it off (2026-12-17).
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| asked(std::env::var_os("DARNER_RECORD_SIDE").as_deref()))
}

/// Whether a value of the switch asks it on: `1` or `on`, nothing else.
fn asked(value: Option<&std::ffi::OsStr>) -> bool {
    value.and_then(|v| v.to_str()).map(str::trim).is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("on"))
}

/// A thread the switch holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Class {
    Render,
    Recorder,
}

impl Class {
    fn name(self) -> &'static str {
        match self {
            Class::Render => "render",
            Class::Recorder => "recording",
        }
    }
}

/// `THREAD_PRIORITY_HIGHEST`: the job pools' level.
pub(super) const HIGHEST: i32 = 2;

// The title's addresses, as offsets from its image.
/// The start every thread of the title's thread maker gets.
const TRAMPOLINE: usize = 0x2215ea0;
/// Its first bytes: push rsi; sub rsp, 0x20; mov rdx, gs:[0x58]; mov rsi, rcx; mov rax, [rcx + 0x10].
const TRAMPOLINE_BYTES: [u8; 21] = [
    0x56, 0x48, 0x83, 0xec, 0x20, 0x65, 0x48, 0x8b, 0x14, 0x25, 0x58, 0x00, 0x00, 0x00, 0x48, 0x89, 0xce, 0x48, 0x8b, 0x41,
    0x10,
];
const RENDER: usize = 0x23cefb0;
const RECORDER: usize = 0x43c4140;

/// `n` bytes of this process at `at`, or `None` where they cannot be read.
fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    if at == 0 {
        return None;
    }
    let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
    let rpm = host!("kernel32.dll", "ReadProcessMemory": extern "system" fn(*mut c_void, *const c_void, *mut c_void, usize, *mut usize) -> i32);
    let mut buf = [0u8; N];
    let mut got = 0usize;
    (rpm(process, at as *const c_void, buf.as_mut_ptr().cast(), N, &mut got) != 0 && got == N).then_some(buf)
}

/// Whether `bytes` are the trampoline's: as in the exe, or with its TLS load
/// (bytes 5 to 13) redirected by the loader (`call thunk; nop4`).
fn trampoline_bytes_known(bytes: &[u8; 21]) -> bool {
    let tls_patched = bytes[..5] == TRAMPOLINE_BYTES[..5]
        && bytes[5] == 0xE8
        && bytes[10..14] == [0x0F, 0x1F, 0x40, 0x00]
        && bytes[14..] == TRAMPOLINE_BYTES[14..];
    *bytes == TRAMPOLINE_BYTES || tls_patched
}

/// Whether the trampoline in the running image is the one these offsets
/// were read from (checked once, said once): another build of the title
/// gets nothing held.
fn trampoline_ok(base: usize) -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| {
        let found = read::<21>(base + TRAMPOLINE);
        let ok = found.as_ref().is_some_and(trampoline_bytes_known);
        if ok {
            tracing::info!("record side: the title's thread trampoline at title+{TRAMPOLINE:#x} is the known one");
        } else {
            tracing::warn!(
                found = found.map_or("unreadable".to_string(), |b| b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")),
                "record side: the title's thread trampoline at title+{TRAMPOLINE:#x} has other bytes; no thread is held \
                 (DARNER_RECORD_SIDE does nothing in this build of the title)"
            );
        }
        ok
    })
}

/// The class of a thread a title image creates with `start` and
/// `parameter`, if the switch holds it.
pub(super) fn title_class(start: usize, parameter: usize) -> Option<Class> {
    let base = crate::runtime::main_image()?;
    classify(base, start, parameter, trampoline_ok, |at| read::<8>(at).map(usize::from_le_bytes))
}

/// [`title_class`] with the image's checks and reads given.
fn classify(
    base: usize,
    start: usize,
    parameter: usize,
    trampoline_ok: impl Fn(usize) -> bool,
    read_word: impl Fn(usize) -> Option<usize>,
) -> Option<Class> {
    if start != base.wrapping_add(TRAMPOLINE) || !trampoline_ok(base) {
        return None;
    }
    match read_word(parameter)?.wrapping_sub(base) {
        RENDER => Some(Class::Render),
        RECORDER => Some(Class::Recorder),
        _ => None,
    }
}

/// A thread held.
struct Held {
    class: Class,
    /// The title's call at its creation (its thread maker sets the priority
    /// right after `CreateThread`) is yet to come: it does not count as
    /// asking another level.
    creation_call: bool,
}

/// The threads held, by id.
static THREADS: Mutex<Option<HashMap<u32, Held>>> = Mutex::new(None);

/// Threads held (render, recording); the title's later calls on them
/// asking another level; priority sets the host refused.
static SORTED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static WOULD_UNDO: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);

fn thread_id(thread: *mut c_void) -> u32 {
    host!("kernel32.dll", "GetThreadId": extern "system" fn(*mut c_void) -> u32)(thread)
}

fn set_priority(thread: *mut c_void, priority: i32) -> i32 {
    let done = host!("kernel32.dll", "SetThreadPriority": extern "system" fn(*mut c_void, i32) -> i32)(thread, priority);
    if done == 0 {
        REFUSED.fetch_add(1, Relaxed);
    }
    done
}

/// A title image's new thread, before it runs: held at `level` if of
/// `class`; any thread the title makes with an id once held is dropped
/// from the set (ids are reused).
pub(super) fn created(thread: *mut c_void, class: Option<Class>, level: i32) {
    let id = thread_id(thread);
    if id == 0 {
        return;
    }
    let mut threads = THREADS.lock().unwrap_or_else(|e| e.into_inner());
    let threads = threads.get_or_insert_with(HashMap::new);
    let Some(class) = class else {
        threads.remove(&id);
        return;
    };
    threads.insert(id, Held { class, creation_call: true });
    let n = SORTED[class as usize].fetch_add(1, Relaxed);
    set_priority(thread, level);
    if n == 0 {
        tracing::info!(level, "record side: the title's first {} thread is held at the job pools' level", class.name());
    }
}

/// The title's `SetThreadPriority` on `thread` asking `asked`: `Some` (the
/// host's answer) where the thread is held, which gets `level` instead;
/// `None` where it is not, which the caller passes on as it does.
pub(super) fn title_priority(thread: *mut c_void, asked: i32, level: i32) -> Option<i32> {
    // (Background mode begin/end is no level: as asked.)
    if matches!(asked, 0x10000 | 0x20000) {
        return None;
    }
    let id = thread_id(thread);
    let (class, creation) = {
        let mut threads = THREADS.lock().unwrap_or_else(|e| e.into_inner());
        let held = threads.as_mut()?.get_mut(&id)?;
        (held.class, std::mem::replace(&mut held.creation_call, false))
    };
    if asked != HIGHEST && !creation && WOULD_UNDO.fetch_add(1, Relaxed) == 0 {
        tracing::info!(
            asked,
            level,
            "record side: the title asks another level for a held {} thread; it keeps the job pools' level",
            class.name()
        );
    }
    Some(set_priority(thread, level))
}

/// Says the mode, and has a line said at exit. Called once from
/// `placement::start`, before title code runs.
pub(super) fn start(level: i32) {
    if !on() {
        tracing::info!("record side off (the default; DARNER_RECORD_SIDE=1 holds render and recording threads at highest): the title's thread priorities as it asks");
        return;
    }
    tracing::info!(
        level,
        "record side (DARNER_RECORD_SIDE=1, priority only): render and recording threads at the job pools' level \
         (highest), held there; processors as they are"
    );
    unsafe extern "C" {
        fn atexit(f: extern "C" fn()) -> i32;
    }
    extern "C" fn at_crt_exit() {
        let _ = std::panic::catch_unwind(|| {
            tracing::info!(
                render = SORTED[Class::Render as usize].load(Relaxed),
                recording = SORTED[Class::Recorder as usize].load(Relaxed),
                calls_held = WOULD_UNDO.load(Relaxed),
                refused = REFUSED.load(Relaxed),
                "record side (at exit): threads held, the title's later calls asking another level, priority sets \
                 the host refused"
            )
        });
    }
    // SAFETY: registers a function of ours with the C runtime.
    unsafe { atexit(at_crt_exit) };
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: usize = 0x1_4000_0000;

    fn class_of(start: usize, entry: Option<usize>, known: bool) -> Option<Class> {
        classify(BASE, start, 0x1000, |_| known, |at| if at == 0x1000 { entry } else { None })
    }

    #[test]
    fn off_unless_asked_on() {
        use std::ffi::OsStr;
        assert!(!super::asked(None));
        for v in ["0", "off", "", "yes"] {
            assert!(!super::asked(Some(OsStr::new(v))), "{v:?}");
        }
        for v in ["1", " on ", "ON"] {
            assert!(super::asked(Some(OsStr::new(v))), "{v:?}");
        }
    }

    #[test]
    fn render_and_recording_threads_are_told_by_their_entry() {
        let start = BASE + TRAMPOLINE;
        assert_eq!(class_of(start, Some(BASE + RENDER), true), Some(Class::Render));
        assert_eq!(class_of(start, Some(BASE + RECORDER), true), Some(Class::Recorder));
        // A job worker, another entry, an unreadable block.
        assert_eq!(class_of(start, Some(BASE + 0x221c1f0), true), None);
        assert_eq!(class_of(start, None, true), None);
    }

    #[test]
    fn other_starts_and_unknown_trampolines_hold_nothing() {
        assert_eq!(class_of(BASE + 0x1234, Some(BASE + RENDER), true), None);
        assert_eq!(class_of(BASE + TRAMPOLINE, Some(BASE + RENDER), false), None);
    }

    #[test]
    fn trampoline_bytes_as_in_the_exe_or_tls_redirected() {
        assert!(trampoline_bytes_known(&TRAMPOLINE_BYTES));
        let mut patched = TRAMPOLINE_BYTES;
        patched[5] = 0xE8;
        patched[6..10].copy_from_slice(&[1, 2, 3, 4]);
        patched[10..14].copy_from_slice(&[0x0F, 0x1F, 0x40, 0x00]);
        assert!(trampoline_bytes_known(&patched));
        let mut other = TRAMPOLINE_BYTES;
        other[0] = 0x55;
        assert!(!trampoline_bytes_known(&other));
    }

    #[test]
    fn a_held_thread_keeps_its_level_and_others_pass() {
        // A thread of ours stands in for a title thread.
        let thread = std::thread::spawn(|| {
            let me = host!("kernel32.dll", "GetCurrentThread": extern "system" fn() -> *mut c_void)();
            let get = host!("kernel32.dll", "GetThreadPriority": extern "system" fn(*mut c_void) -> i32);
            assert_eq!(title_priority(me, 0, HIGHEST), None, "not held: passed on by the caller");
            created(me, Some(Class::Recorder), HIGHEST);
            assert_eq!(get(me), HIGHEST);
            // The creation call, then a later one asking normal.
            assert!(title_priority(me, 0, HIGHEST).is_some_and(|done| done != 0));
            assert!(title_priority(me, 0, HIGHEST).is_some());
            assert_eq!(get(me), HIGHEST);
            assert_eq!(title_priority(me, 0x10000, HIGHEST), None, "background mode is no level");
            // Made again under the same id as another thread: no longer held.
            created(me, None, HIGHEST);
            assert_eq!(title_priority(me, 0, HIGHEST), None);
        });
        thread.join().unwrap();
    }
}
