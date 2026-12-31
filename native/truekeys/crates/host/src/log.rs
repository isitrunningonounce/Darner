//! The runtime's log: `truekeys.log` in the game's folder, each line stamped with milliseconds since
//! start-up. Lines are formatted into a fixed buffer (no allocator) and written with one `WriteFile`
//! each.
//!
//! File and debugger output wait for `log = on` in truekeys.ini. Until the settings are read
//! ([`set_enabled`]) lines are kept in memory (the first 8 KiB), then written to the file (on) or
//! dropped (off, and a `truekeys.log` from an earlier run is deleted). When the runtime stays off
//! without reading the settings, or panics, it switches the log on itself so the reason is written.
//! The folder is a first guess ([`open`]) until [`settle`] has the game's.

use core::fmt::Write;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use crate::win;

static HANDLE: AtomicUsize = AtomicUsize::new(usize::MAX);
static T0: AtomicU64 = AtomicU64::new(0);

const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 1;
const CREATE_ALWAYS: u32 = 2;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
const INVALID: usize = usize::MAX;

/// The first lines (written into the file when it is opened): 8 KiB.
static EARLY: crate::lock::Lock<Early> = crate::lock::Lock::new(Early { b: [0; 8192], n: 0 });

struct Early {
    b: [u8; 8192],
    n: usize,
}

/// Whether truekeys.ini wants the log: 0 not read yet, 1 on, 2 off.
static WANTED: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

fn create(path: *const u16) -> usize {
    let create = win::CREATE_FILE_W.get();
    if create == 0 {
        return INVALID;
    }
    // SAFETY: CreateFileW's documented signature; a null-terminated path.
    let h = unsafe {
        core::mem::transmute::<usize, extern "system" fn(*const u16, u32, u32, usize, u32, u32, usize) -> usize>(create)(
            path,
            GENERIC_WRITE,
            FILE_SHARE_READ,
            0,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            0,
        )
    };
    if h == 0 { INVALID } else { h }
}

fn write(h: usize, b: &[u8]) {
    let wf = win::WRITE_FILE.get();
    if h == INVALID || wf == 0 || b.is_empty() {
        return;
    }
    let mut done = 0u32;
    // SAFETY: WriteFile's documented signature; the buffer lives for the call.
    unsafe {
        core::mem::transmute::<usize, extern "system" fn(usize, *const u8, u32, *mut u32, usize) -> i32>(wf)(h, b.as_ptr(), b.len() as u32, &mut done, 0);
    }
}

/// The path the log goes to (units without the terminating 0, length): the guess, then the
/// game's folder.
static PATH: crate::lock::Lock<([u16; 600], usize)> = crate::lock::Lock::new(([0; 600], 0));

/// Sets the log's path to `dir` (with its separator) + `truekeys.log`; false when too long.
fn set_path(dir: &[u16]) -> bool {
    let name = "truekeys.log";
    if dir.len() + name.len() + 1 > 600 {
        return false;
    }
    let mut p = PATH.lock();
    p.0[..dir.len()].copy_from_slice(dir);
    for (i, c) in name.encode_utf16().enumerate() {
        p.0[dir.len() + i] = c;
    }
    p.0[dir.len() + name.len()] = 0;
    p.1 = dir.len() + name.len();
    true
}

/// Opens the file at the current path (replacing it) with the first lines in it, and closes the
/// one open before.
fn reopen() {
    let path = *PATH.lock();
    if path.1 == 0 {
        return;
    }
    let h = create(path.0.as_ptr());
    if h == INVALID {
        return;
    }
    {
        let early = EARLY.lock();
        write(h, &early.b[..early.n]);
    }
    close(HANDLE.swap(h, Ordering::AcqRel));
}

fn close(h: usize) {
    let close = win::CLOSE_HANDLE.get();
    if h != INVALID && close != 0 {
        // SAFETY: CloseHandle on a handle this module opened.
        unsafe { core::mem::transmute::<usize, extern "system" fn(usize) -> i32>(close)(h) };
    }
}

/// The game's folder `dir` (with its separator), once known: the first guess may be a folder the
/// host can't write, or not the game's. An open log moves there.
pub fn settle(dir: &[u16]) {
    let same = {
        let p = PATH.lock();
        p.1 == dir.len() + "truekeys.log".len() && p.0[..dir.len()] == *dir
    };
    if same || !set_path(dir) {
        return;
    }
    if WANTED.load(Ordering::Acquire) == 1 {
        reopen();
    }
}

/// What truekeys.ini says about the log (each time it is read): on opens the file with the lines
/// so far; off closes it and deletes it, so no truekeys.log is left in the game's folder.
pub fn set_enabled(on: bool) {
    let (was, n) = {
        let mut early = EARLY.lock();
        let was = WANTED.swap(if on { 1 } else { 2 }, Ordering::AcqRel);
        if !on {
            // A later live reload must not replay lines from an earlier session.
            early.n = 0;
        }
        (was, early.n)
    };
    if on && was != 1 {
        reopen();
        if was == 0 && n != 0 {
            debug_startup(n);
        }
    } else if !on && was != 2 {
        close(HANDLE.swap(INVALID, Ordering::AcqRel));
        let path = *PATH.lock();
        if path.1 != 0 {
            let _ = crate::sys::delete_file(&crate::sys::WidePath::from_units(&path.0[..path.1]));
        }
    }
}

/// Starts the clock and takes a first guess of the game's folder ([`settle`] moves it); nothing is
/// written until [`set_enabled`].
pub fn open() {
    T0.store(win::now_ms(), Ordering::Relaxed);
    let gmfn = win::GET_MODULE_FILE_NAME_W.get();
    if gmfn == 0 {
        return;
    }
    let mut path = [0u16; 600];
    // The game image's path, else the process's (as sys::exe_dir; no allocator here yet).
    let get = unsafe { core::mem::transmute::<usize, extern "system" fn(usize, *mut u16, u32) -> u32>(gmfn) };
    let mut n = 0usize;
    for module in [crate::hooks::game_base(), 0] {
        // SAFETY: GetModuleFileNameW(module, buf, len); a null module is the process's.
        n = get(module, path.as_mut_ptr(), 520) as usize;
        if n != 0 && n < 520 {
            break;
        }
    }
    if n == 0 || n >= 520 {
        return;
    }
    let cut = path[..n].iter().rposition(|&c| c == b'\\' as u16 || c == b'/' as u16).map_or(0, |i| i + 1);
    set_path(&path[..cut]);
}

struct Buf {
    b: [u8; 512],
    n: usize,
}

impl Write for Buf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &c in s.as_bytes() {
            if self.n < self.b.len() - 1 {
                self.b[self.n] = c;
                self.n += 1;
            }
        }
        Ok(())
    }
}

/// Writes one line (also to the debugger output, which some hosts show in their log).
pub fn line(args: core::fmt::Arguments<'_>) {
    if WANTED.load(Ordering::Acquire) == 2 {
        return;
    }
    let mut buf = Buf { b: [0; 512], n: 0 };
    let t = win::now_ms().saturating_sub(T0.load(Ordering::Relaxed));
    let _ = write!(buf, "{:>6}.{:03} ", t / 1000, t % 1000);
    let from = buf.n;
    let _ = buf.write_fmt(args);
    if let Ok(said) = core::str::from_utf8(&buf.b[from..buf.n]) {
        crate::darner::says(said);
    }
    let _ = buf.write_str("\n");
    {
        let mut early = EARLY.lock();
        let mode = WANTED.load(Ordering::Acquire);
        if mode == 2 {
            return;
        }
        let n = early.n;
        let take = buf.n.min(early.b.len() - n);
        early.b[n..n + take].copy_from_slice(&buf.b[..take]);
        early.n += take;
        if mode == 0 {
            return;
        }
    }
    write(HANDLE.load(Ordering::Acquire), &buf.b[..buf.n]);
    debug(&buf.b);
}

// Only at initial opt-in. Do not call a debugger with the spin lock held.
#[inline(never)]
fn debug_startup(n: usize) {
    let mut snapshot = [0; 8193];
    snapshot[..n].copy_from_slice(&EARLY.lock().b[..n]);
    debug(&snapshot);
}

fn debug(z: &[u8]) {
    let ods = win::OUTPUT_DEBUG_STRING_A.get();
    if ods != 0 && z.last() == Some(&0) {
        // SAFETY: OutputDebugStringA takes a null-terminated string.
        unsafe { core::mem::transmute::<usize, extern "system" fn(*const u8)>(ods)(z.as_ptr()) };
    }
}

#[cfg(test)]
mod logging_tests {
    #[test]
    fn disabled_logging_does_not_buffer_or_format_messages() {
        struct MustNotFormat;
        impl core::fmt::Display for MustNotFormat {
            fn fmt(&self, _: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                panic!("disabled log formatted a message");
            }
        }
        use core::sync::atomic::Ordering;
        let previous = super::WANTED.swap(0, Ordering::AcqRel);
        super::line(format_args!("before the settings"));
        assert!(super::EARLY.lock().n > 0);
        super::set_enabled(false);
        super::line(format_args!("{}", MustNotFormat));
        assert_eq!(super::EARLY.lock().n, 0);
        super::WANTED.store(previous, Ordering::Release);
    }
}
