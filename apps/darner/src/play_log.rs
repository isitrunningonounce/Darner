//! The play log: what a game run writes to its console window, kept in
//! `<home>\logs\darner-play-<date>-<time>-<pid>.log` (the ten newest
//! kept), where F1's ZIP LOGS and `darner zip-logs` find it.
//!
//! The game runs in this process, so the process's standard output and
//! error are pointed at a pipe, and a thread of ours copies what comes
//! through it to the console as before and to the file, colour codes left
//! out of the file. Our `println!` and the tracing lines both go through
//! Rust's standard streams, which ask Windows for the handle at every
//! write, so both reach the pipe. `DARNER_PLAY_LOG=0` turns it off.
//!
//! While something is selected in a console window (one click into it is
//! enough), Windows lets nobody write there. So the console is written by a
//! thread of its own ([`beside`]), and nothing else ever waits for it.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The start of the play logs' names (old Darner's name, so zips and
/// players' habits find them where they did).
const PREFIX: &str = "darner-play-";
/// How many play logs are kept. (A native start writes two, and one more for each restart from its menu.)
const KEEP: usize = 24;

/// Starts the play log: the file's path, or why there is none, for the start's lines.
/// Under `<home>\logs`, else in a `logs` folder beside the exe.
///
/// # Safety
/// Swaps the standard handles: call before any other thread writes to them.
pub(crate) unsafe fn start() -> Result<PathBuf, String> {
    if std::env::var("DARNER_PLAY_LOG").is_ok_and(|v| v.trim() == "0") {
        return Err("off (DARNER_PLAY_LOG=0)".into());
    }
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|d| d.join("logs")));
    let places: Vec<PathBuf> = darner_core::folders::home().map(|h| h.join("logs")).into_iter().chain(beside).collect();
    let (path, file) = open_first(&places)?;
    // SAFETY: the caller's.
    if unsafe { tee(file) } { Ok(path) } else { Err("the console's output could not be taken".into()) }
}

/// The output goes through our pipe.
static TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Before the program ends: what was said last gets to the console and the log. The thread that copies it ends with the program, so a start that said
/// why it goes no further (the game is running already, nobody was chosen) and ended at once said it to nobody.
pub(crate) fn finish() {
    if TAKEN.load(std::sync::atomic::Ordering::Relaxed) {
        let _ = std::io::stdout().flush();
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// From here on a crash of this program says where it was, as the log's last line. (One that ended without a word after the first lines could have been
/// at any step, and only Windows' own event told the file.)
#[cfg(windows)]
pub(crate) fn say_where_it_crashes() {
    use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
    unsafe extern "system" fn crashed(all: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows' own description of the crash.
        let (code, at) = unsafe { ((*(*all).ExceptionRecord).ExceptionCode as u32, (*(*all).ExceptionRecord).ExceptionAddress as usize) };
        let _ = writeln!(std::io::stdout(), "darner         darner.exe itself crashed ({code:#010x}) in {}", darner_loader::locate(at));
        finish();
        // (Windows writes it down as it does any other.)
        0
    }
    // SAFETY: a function that is always there.
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
}

/// The first of `places` a new log could be made in: its path and file, or why none could.
fn open_first(places: &[PathBuf]) -> Result<(PathBuf, std::fs::File), String> {
    let mut why = Vec::new();
    for logs in places {
        match new_log(logs).and_then(|path| std::fs::File::create(&path).map(|f| (path, f))) {
            Ok(made) => return Ok(made),
            Err(e) => why.push(format!("{}: {e}", logs.display())),
        }
    }
    if why.is_empty() {
        return Err("no folder for it (no home folder, no exe path)".into());
    }
    Err(format!("could not be made ({})", why.join("; ")))
}

/// A new log's path under `logs`, the older ones beyond the newest
/// [`KEEP`] - 1 removed (the new one makes [`KEEP`]).
fn new_log(logs: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(logs)?;
    let mut old: Vec<PathBuf> = std::fs::read_dir(logs)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(".log")))
        .collect();
    // `<date>-<time>` sorts as text.
    old.sort();
    let gone = old.len().saturating_sub(KEEP - 1);
    for p in &old[..gone] {
        let _ = std::fs::remove_file(p);
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    Ok(logs.join(format!("{PREFIX}{}-{}.log", stamp(now), std::process::id())))
}

/// `YYYYMMDD-HHMMSS` (UTC) of `seconds` since 1970.
fn stamp(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Howard Hinnant's civil-from-days.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}-{:02}{:02}{:02}", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// `text` without ANSI escape sequences (`ESC [ ... letter`).
fn plain(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == 0x1b && text.get(i + 1) == Some(&b'[') {
            i += 2;
            while i < text.len() && !text[i].is_ascii_alphabetic() {
                i += 1;
            }
            i += 1;
        } else {
            out.push(text[i]);
            i += 1;
        }
    }
    out
}

/// So many pieces wait for a console that takes none. What comes then is in the log only.
const WAITING: usize = 1024;

/// A thread that hands `show` what is sent to it. Whoever sends with `try_send` never waits for it. `None`: there is no thread.
fn beside(mut show: impl FnMut(Vec<u8>) + Send + 'static) -> Option<std::sync::mpsc::SyncSender<Vec<u8>>> {
    let (to, from) = std::sync::mpsc::sync_channel::<Vec<u8>>(WAITING);
    let work = move || from.into_iter().for_each(&mut show);
    std::thread::Builder::new().name("darner-console".into()).spawn(work).ok().map(|_| to)
}

#[cfg(windows)]
unsafe fn tee(file: std::fs::File) -> bool {
    use std::os::windows::io::FromRawHandle;
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle, WriteConsoleW,
    };
    use windows_sys::Win32::System::Pipes::CreatePipe;

    // SAFETY: plain queries and a pipe of ours.
    unsafe {
        let console = GetStdHandle(STD_OUTPUT_HANDLE);
        let (mut read, mut write): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
        if CreatePipe(&mut read, &mut write, std::ptr::null(), 1 << 16) == 0 {
            return false;
        }
        let mut mode = 0;
        let is_console = !console.is_null() && console != INVALID_HANDLE_VALUE && GetConsoleMode(console, &mut mode) != 0;
        let has_out = !console.is_null() && console != INVALID_HANDLE_VALUE;
        let console_at = console as usize;
        let mut pipe = std::fs::File::from_raw_handle(read);
        let log = Arc::new(Mutex::new(file));
        let copy_to = Arc::clone(&log);
        // Bytes of a UTF-8 sequence cut at a read's end, for the console.
        let mut held: Vec<u8> = Vec::new();
        let shown = is_console.then(|| beside(move |chunk| {
            let console = console_at as HANDLE;
            held.extend_from_slice(&chunk);
            let upto = match std::str::from_utf8(&held) {
                Ok(_) => held.len(),
                Err(e) if e.error_len().is_none() => e.valid_up_to(),
                Err(_) => held.len(),
            };
            let text = String::from_utf8_lossy(&held[..upto]);
            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut at = 0;
            while at < wide.len() {
                let mut wrote = 0u32;
                let len = (wide.len() - at).min(8192) as u32;
                // SAFETY: the console's handle, which stays open, and text that is there.
                if unsafe { WriteConsoleW(console, wide[at..].as_ptr().cast(), len, &mut wrote, std::ptr::null()) } == 0 || wrote == 0 {
                    break;
                }
                at += wrote as usize;
            }
            held.drain(..upto);
        })).flatten();
        let started = std::thread::Builder::new().name("darner-play-log".into()).spawn(move || {
            let mut buf = vec![0u8; 1 << 16];
            let mut mask = darner_core::masked::Mask::new();
            loop {
                let n = match pipe.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let chunk = &buf[..n];
                {
                    let mut file = copy_to.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = file.write_all(&mask.next(&plain(chunk)));
                    let _ = file.flush();
                }
                if let Some(shown) = &shown {
                    let _ = shown.try_send(chunk.to_vec());
                } else if has_out && !is_console {
                    // A file or a pipe someone redirected the output to: the bytes as they came.
                    let mut out = std::mem::ManuallyDrop::new(std::fs::File::from_raw_handle(console_at as HANDLE));
                    let _ = out.write_all(chunk);
                }
            }
            let _ = copy_to.lock().unwrap_or_else(|e| e.into_inner()).write_all(&mask.rest());
        });
        if started.is_err() {
            return false;
        }
        if is_console {
            // The questions at the start (NVIDIA's files, F1's settings for this PC) still reach
            // the console window: say so before the output is a pipe.
            darner_core::console::output_was_console();
        }
        SetStdHandle(STD_OUTPUT_HANDLE, write);
        SetStdHandle(STD_ERROR_HANDLE, write);
        darner_core::logging::register_play_log(log);
        TAKEN.store(true, std::sync::atomic::Ordering::Relaxed);
        true
    }
}

#[cfg(not(windows))]
unsafe fn tee(_file: std::fs::File) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::{KEEP, PREFIX, new_log, plain, stamp};

    #[cfg(windows)]
    #[test]
    fn startup_failure_is_in_the_play_log_after_immediate_exit() {
        const CHILD_LOG: &str = "DARNER_TEST_STARTUP_FAILURE_LOG";
        const MESSAGE: &str = "host device: synthetic startup refusal";
        if let Some(path) = std::env::var_os(CHILD_LOG) {
            let file = std::fs::File::create(path).unwrap();
            // The test subprocess runs only this fixture.
            assert!(unsafe { super::tee(file) });
            darner_core::logging::init();
            darner_core::logging::keep_startup_failure(MESSAGE);
            tracing::error!("{MESSAGE}");
            std::process::exit(78);
        }

        let exe = std::env::current_exe().unwrap();
        let mut recorded = 0;
        for attempt in 0..6 {
            let path = std::env::temp_dir().join(format!(
                "darner-refusal-test-{}-{attempt}.log",
                std::process::id()
            ));
            let output = std::process::Command::new(&exe)
                .args(["--exact", "play_log::tests::startup_failure_is_in_the_play_log_after_immediate_exit", "--nocapture"])
                .env(CHILD_LOG, &path)
                .env("DARNER_LOG", "error")
                .output()
                .unwrap();
            let log = std::fs::read_to_string(&path).unwrap();
            std::fs::remove_file(path).unwrap();
            assert_eq!(output.status.code(), Some(78), "{output:?}");
            recorded += usize::from(log.contains(MESSAGE));
        }
        assert_eq!(recorded, 6);
    }

    #[cfg(windows)]
    #[test]
    fn a_crash_of_this_program_is_in_the_log() {
        const CHILD_LOG: &str = "DARNER_TEST_CRASH_LOG";
        if let Some(path) = std::env::var_os(CHILD_LOG) {
            let file = std::fs::File::create(path).unwrap();
            // The test subprocess runs only this fixture.
            assert!(unsafe { super::tee(file) });
            super::say_where_it_crashes();
            // SAFETY: none, on purpose.
            unsafe { std::ptr::without_provenance::<u32>(16).read_volatile() };
        }
        let path = std::env::temp_dir().join(format!("darner-crash-test-{}.log", std::process::id()));
        let ended = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "play_log::tests::a_crash_of_this_program_is_in_the_log", "--nocapture"])
            .env(CHILD_LOG, &path)
            .output()
            .unwrap();
        let log = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        // (Windows' own code stays, for whoever asks for it.)
        assert_eq!(ended.status.code(), Some(0xc000_0005_u32 as i32));
        assert!(log.contains("darner.exe itself crashed (0xc0000005) in ") && log.contains(".exe+0x"), "{log:?}");
    }

    #[cfg(windows)]
    #[test]
    fn what_a_start_says_last_is_in_the_log() {
        const CHILD_LOG: &str = "DARNER_TEST_LAST_WORDS_LOG";
        if let Some(path) = std::env::var_os(CHILD_LOG) {
            let file = std::fs::File::create(path).unwrap();
            // The test subprocess runs only this fixture.
            assert!(unsafe { super::tee(file) });
            use std::io::Write;
            // (Not `println!`, which a test's harness may keep.)
            writeln!(std::io::stdout(), "the game is running already").unwrap();
            super::finish();
            std::process::exit(0);
        }
        for attempt in 0..6 {
            let path = std::env::temp_dir().join(format!("darner-last-words-test-{}-{attempt}.log", std::process::id()));
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "play_log::tests::what_a_start_says_last_is_in_the_log", "--nocapture"])
                .env(CHILD_LOG, &path)
                .output()
                .unwrap();
            let log = std::fs::read_to_string(&path).unwrap();
            std::fs::remove_file(path).unwrap();
            assert!(log.contains("the game is running already"), "{log:?}");
        }
    }

    /// A console with something selected takes nothing: who writes goes on, and what there was room for comes when it is let go.
    #[test]
    fn nobody_waits_for_a_console_that_stands_still() {
        let (let_go, held) = std::sync::mpsc::channel::<()>();
        let (says, said) = std::sync::mpsc::channel();
        let to = super::beside(move |chunk| {
            let _ = held.recv();
            let _ = says.send(chunk);
        })
        .unwrap();
        let began = std::time::Instant::now();
        let sent = (0..5000u32).filter(|n| to.try_send(n.to_le_bytes().to_vec()).is_ok()).count();
        assert!(began.elapsed().as_secs() < 5 && (super::WAITING..=super::WAITING + 1).contains(&sent), "{sent}");
        drop(let_go);
        drop(to);
        let all: Vec<Vec<u8>> = said.iter().collect();
        assert_eq!(all.len(), sent);
        assert!(all.iter().take(super::WAITING).enumerate().all(|(n, chunk)| chunk[..] == (n as u32).to_le_bytes()));
    }

    #[test]
    fn colour_codes_are_left_out() {
        assert_eq!(plain(b"\x1b[2m2026\x1b[0m \x1b[32m INFO\x1b[0m darner: x"), b"2026  INFO darner: x");
        assert_eq!(plain("caf\u{e9} \x1b[1mbold\x1b[22m".as_bytes()), "caf\u{e9} bold".as_bytes());
    }

    #[test]
    fn stamps_are_utc_dates_and_times() {
        assert_eq!(stamp(0), "19700101-000000");
        assert_eq!(stamp(20_797 * 86_400 + 3_723), "20261210-010203");
    }

    #[test]
    fn the_newest_are_kept_and_other_files_left_alone() {
        let dir = std::env::temp_dir().join(format!("darner-play-log-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for day in 1..=30 {
            std::fs::write(dir.join(format!("{PREFIX}202612{day:02}-000000-1.log")), "x").unwrap();
        }
        std::fs::write(dir.join("darner-preload-20261201-000000-1.log"), "kept").unwrap();
        let new = new_log(&dir).unwrap();
        assert!(new.file_name().unwrap().to_string_lossy().starts_with(PREFIX));
        let left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left.iter().filter(|n| n.starts_with(PREFIX)).count(), KEEP - 1);
        assert!(left.contains(&format!("{PREFIX}20261224-000000-1.log")));
        assert!(!left.contains(&format!("{PREFIX}20261207-000000-1.log")));
        assert!(left.contains(&"darner-preload-20261201-000000-1.log".to_owned()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod start_tests {
    #[test]
    fn the_log_goes_to_the_next_place_when_the_first_cannot_be_made() {
        let root = std::env::temp_dir().join(format!("darner-play-log-places-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // A file where the first folder should be: it cannot be made.
        let blocked = root.join("blocked");
        std::fs::write(&blocked, b"x").unwrap();
        let good = root.join("good");
        let (path, _file) = super::open_first(&[blocked.clone(), good.clone()]).unwrap();
        assert!(path.starts_with(&good));
        let err = super::open_first(&[blocked]).unwrap_err();
        assert!(err.starts_with("could not be made"), "{err}");
        assert!(super::open_first(&[]).unwrap_err().starts_with("no folder"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
