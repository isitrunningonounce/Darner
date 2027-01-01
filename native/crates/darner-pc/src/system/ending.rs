//! The end of the game (docs/PC_SYSTEM.md, "The end").
//!
//! The player closes the window, the game ends itself or begins anew, or something in it breaks. In each case what it wants kept has to be on
//! disk and what the gamepads do has to stop; then the process goes at once, with all of its threads as they are: nothing of theirs is
//! taken down, for they run until the last moment.
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessId, TerminateProcess, WaitForSingleObject};

use super::imports::Ours;
use super::tasks::lock;
use super::{saves, text};

/// How long the engine may take to put itself aside, and how long the saves may. (They wait for others: [`super::patience`].)
const ASIDE: Duration = Duration::from_secs(1);
const SAVES: Duration = Duration::from_secs(8);

pub(super) fn imports() -> Vec<Ours> {
    const NOTICES: [&str; 2] = ["api-ms-win-core-psm-appnotify-l1-1-0.dll", "api-ms-win-core-psm-appnotify-l1-1-1.dll"];
    const RUNTIME: &str = "api-ms-win-crt-runtime-l1-1-0.dll";
    const DEBUG: &str = "api-ms-win-core-debug-l1-1-0.dll";
    vec![
        (NOTICES[0], "RegisterAppStateChangeNotification", when_put_aside as *const () as usize),
        (NOTICES[0], "UnregisterAppStateChangeNotification", no_longer as *const () as usize),
        (NOTICES[1], "RegisterAppConstrainedChangeNotification", never as *const () as usize),
        (NOTICES[1], "UnregisterAppConstrainedChangeNotification", no_longer as *const () as usize),
        (RUNTIME, "exit", leave as *const () as usize),
        (RUNTIME, "abort", given_up as *const () as usize),
        (RUNTIME, "terminate", given_up as *const () as usize),
        ("api-ms-win-core-processthreads-l1-1-0.dll", "TerminateProcess", terminate as *const () as usize),
        ("api-ms-win-core-errorhandling-l1-1-0.dll", "SetUnhandledExceptionFilter", filter as *const () as usize),
        (DEBUG, "OutputDebugStringA", said as *const () as usize),
    ]
}

/// Where the engine writes to address nought on purpose, to end itself: when it has made no progress for half a minute ([`super::window`]). The first
/// is a routine that the thread with the clock calls before it would do so itself, at the next two. Parts of the engine that take long put routines of
/// their own in its place: the last four.
const STOOD_STILL: [usize; 7] = [0x23C_F683, 0x221_5C35, 0x221_5DA9, 0x258_B000, 0x29E_0880, 0x390_E0C0, 0x402_AC70];

/// Where the engine stops the game itself (int3), and why, as far as that is known. The launcher says the same if it was at the start.
const KNOWN_ENDS: [(usize, &str); 4] = [
    (0x247_3E88, "the picture needs more room at one time than there is; a lower DLSS mode or lower quality options need less"),
    (0x3_1F50, "a frame's memory was full"),
    (0x1CE_6E13, "a file of the game is damaged, or not the original one"),
    (0x4DA_6315, "what a file of the game holds could not be unpacked; it may be damaged"),
];

/// Those of [`KNOWN_ENDS`] that are about a file of the game.
const OF_A_FILE: [usize; 2] = [0x1CE_6E13, 0x4DA_6315];

/// The game's large files and how many bytes each has, in the one build this is for.
const LARGE: [(&str, u64); 22] = [
    ("anim.rpf", 4_407_626_384),
    ("appdata0.rpf", 8_880),
    ("audio.rpf", 28_543_454_672),
    ("common.rpf", 6_642_192),
    ("data.rpf", 481_544_304),
    ("levels.rpf", 76_155_065_056),
    ("movies.rpf", 8_832_481_776),
    ("navmeshes.rpf", 6_707_512_496),
    ("packs.rpf", 4_798_213_264),
    ("script.rpf", 4_358_960),
    ("shaders.rpf", 411_695_600),
    ("textures.rpf", 192_585_024),
    ("pack/core_bvh4/core_bvh4.rpf", 8_297_921_520),
    ("pack/core_licenses/core_licenses_data.rpf", 13_536),
    ("pack/core_restofworld/core_restofworld.rpf", 1_295_760_752),
    ("pack/core_restofworld001/core_restofworld001.rpf", 791_984),
    ("pack/shared_minigame000/shared_minigame000.rpf", 810_581_008),
    ("pack/shared_minigame000_bvh4/shared_minigame000_bvh4.rpf", 61_987_040),
    ("pack/story000/story000.rpf", 20_022_508_672),
    ("pack/story000/story000_script.rpf", 78_023_728),
    ("pack/story000_bvh4/story000_bvh4.rpf", 5_632),
    ("pack/story000_restofworld/story000_restofworld.rpf", 198_354_992),
];

/// Where the game's files are.
static FOLDER: OnceLock<PathBuf> = OnceLock::new();

/// Which of `large` in `folder` are not as long as they should be, in words. Nothing if all are, or if none is there at all: then it is no folder of the
/// game's. (One of the right length may be damaged all the same.)
fn unlike(folder: &Path, large: &[(&str, u64)]) -> String {
    let there: Vec<_> = large.iter().map(|&(name, bytes)| (name, bytes, std::fs::metadata(folder.join(name)).ok().map(|its| its.len()))).collect();
    if there.iter().all(|(.., its)| its.is_none()) {
        return String::new();
    }
    let said = there.iter().filter(|(_, bytes, its)| *its != Some(*bytes)).map(|(name, bytes, its)| match its {
        Some(its) => format!("{name} has {its} bytes, not the {bytes} of the original"),
        None => format!("{name} is not there"),
    });
    said.map(|said| format!("; {said}")).collect()
}

/// What the log says of an end at `at`: why, if that is known, and where.
fn ends_here(at: usize, base: usize) -> String {
    let place = at.wrapping_sub(base);
    match KNOWN_ENDS.iter().find(|stop| stop.0 == place) {
        Some((_, why)) => {
            let files = FOLDER.get().filter(|_| OF_A_FILE.contains(&place)).map_or_else(String::new, |folder| unlike(folder, &LARGE));
            format!("the game ends here: {why}{files} (it stops itself at +{place:x})")
        }
        None => format!("the game ends here: a crash at {}", darner_loader::locate(at)),
    }
}

/// Ours has its say when the game ends without being asked.
pub(super) fn install(folder: &Path) {
    let _ = FOLDER.set(folder.to_owned());
    #[cfg(darner_profile_train)]
    super::training::begin();
    darner_loader::before_a_crash_ends_it(crashed);
}

/// The process is about to end, for the code at `at` crashed. What was handed in to be saved still goes to disk, and nothing goes on shaking.
fn crashed(at: usize) {
    // (The thread that ends the game only looks at the clock. What the others wait for is what one wants to know.)
    if STOOD_STILL.contains(&at.wrapping_sub(super::base())) {
        within(Duration::from_secs(4), stood_still);
    } else {
        within(Duration::from_secs(4), move || tracing::error!("{}", ends_here(at, super::base())));
        if let Some(pipeline) = crate::render::being_set() {
            // SAFETY: this thread waits here, in its crash. (Should that take too long, the process is over soon after.)
            within(Duration::from_secs(4), move || tracing::error!("this thread was setting a pipeline in a list: {}", unsafe { pipeline.words() }));
        }
        // (Whole, for a player may send this log alone, or an empty `crashes.log` with it.)
        within(Duration::from_secs(4), || {
            if let Some(report) = darner_loader::last_report() {
                if let Some(why) = &report.unwritten {
                    tracing::error!("crashes.log could not be written: {why}");
                }
                tracing::error!("what was reported of it:\n{}", report.text.trim_end());
            }
        });
    }
    within(Duration::from_secs(4), darner_core::logging::written);
    within(Duration::from_secs(4), last_things);
}

/// Who waits for whom, and whether it is the card.
fn stood_still() {
    tracing::error!("the game has stood still for half a minute and ends itself; {}; this is where its threads are:", crate::render::how_far());
    darner_loader::dump_stacks();
}

/// Has a thread of its own do it, and waits so long for that at the most: whoever crashed may hold what it needs. Whether it was done.
fn within(time: Duration, f: impl FnOnce() + Send + 'static) -> bool {
    let (done, ready) = mpsc::channel();
    let f = move || {
        f();
        let _ = done.send(());
    };
    std::thread::Builder::new().name("pc-end".into()).spawn(f).is_ok() && ready.recv_timeout(time).is_ok()
}

/// What else is to stop at the end: gamepads that shake.
static STOPS: OnceLock<fn()> = OnceLock::new();
pub(super) fn stops(stop: fn()) {
    let _ = STOPS.set(stop);
}

// ---- The engine's side -------------------------------------------------------------------------------------------------------------------

/// The engine's routine for the console's notice that a game is put aside (1) or goes on (0).
type Routine = extern "system" fn(aside: u8, context: usize);
static ROUTINES: Mutex<Vec<(u64, Routine, usize)>> = Mutex::new(Vec::new());
static NUMBER: AtomicU64 = AtomicU64::new(1);

extern "system" fn when_put_aside(routine: Option<Routine>, context: usize, out: *mut u64) -> u32 {
    const REFUSED: u32 = 87;
    let (Some(routine), false) = (routine, out.is_null()) else { return REFUSED };
    let number = NUMBER.fetch_add(1, Relaxed);
    lock(&ROUTINES).push((number, routine, context));
    // SAFETY: the engine's place for it.
    unsafe { out.write(number) };
    0
}

/// (A PC takes nothing away from a game that is not in front.)
extern "system" fn never(_: usize, _: usize, out: *mut u64) -> u32 {
    if !out.is_null() {
        // SAFETY: as above.
        unsafe { out.write(NUMBER.fetch_add(1, Relaxed)) };
    }
    0
}

extern "system" fn no_longer(number: u64) {
    lock(&ROUTINES).retain(|routine| routine.0 != number);
}

// ---- The end -----------------------------------------------------------------------------------------------------------------------------

static ENDS: AtomicBool = AtomicBool::new(false);

/// Somebody wants the game to end: no more pictures are to be expected.
pub(crate) fn under_way() -> bool {
    ENDS.load(Acquire)
}

/// Ends the game: it is told, its saves go to disk, and the process ends. Returns at once; a second wish changes nothing.
pub fn end(why: &str) {
    end_then(why, || {});
}

/// The same, and `then` right before the process is gone.
fn end_then(why: &str, then: impl FnOnce() + Send + 'static) {
    if crate::panels::launcher::on() {
        return crate::panels::launcher::quits();
    }
    if ENDS.swap(true, AcqRel) {
        return;
    }
    tracing::info!("the game ends: {why}");
    crate::render::streamline::ended_in_good_order();
    // (Not on the thread that asks: the engine may wait for that one while it puts itself aside.)
    let end = move || {
        let routines = lock(&ROUTINES).clone();
        let (done, ready) = mpsc::channel();
        let told = move || {
            for (_, routine, context) in routines {
                routine(1, context);
            }
            let _ = done.send(());
        };
        if std::thread::Builder::new().name("pc-aside".into()).spawn(told).is_ok() && ready.recv_timeout(ASIDE).is_err() {
            tracing::info!("the engine did not put itself aside in time");
        }
        last_things();
        then();
        gone(0);
    };
    if std::thread::Builder::new().name("pc-end".into()).spawn(end).is_err() {
        gone(1);
    }
}

fn last_things() {
    crate::render::sum_up::ends();
    if !saves::settle(SAVES) {
        tracing::warn!("saves: not everything handed in is on disk yet, and the game ends");
    }
    #[cfg(darner_profile_train)]
    super::training::write();
    if let Some(stop) = STOPS.get() {
        stop();
    }
}

/// The process ends at once. (In good order the drivers in it would clean up first: that takes seconds, is of no use to anybody, and may fail.)
pub(crate) fn gone(code: u32) -> ! {
    darner_core::logging::written();
    // SAFETY: this process; nothing runs on after it.
    unsafe { TerminateProcess(GetCurrentProcess(), code) };
    unreachable!("the process has ended")
}

/// The game ends itself.
extern "system" fn leave(code: i32) -> ! {
    tracing::info!("the game ends itself ({code}), asked at {}", from());
    last_things();
    gone(code as u32)
}

extern "system" fn terminate(process: HANDLE, code: u32) -> i32 {
    // SAFETY: plain questions about a handle of the game's.
    let own = unsafe { GetProcessId(process) } == std::process::id();
    if own {
        leave(code as i32);
    }
    // SAFETY: as the game wants it.
    unsafe { TerminateProcess(process, code) }
}

/// The game or a library of it cannot go on.
extern "system" fn given_up() -> ! {
    const ABORTED: u32 = 3;
    darner_loader::log_crash(&format!("the game gave up, at {}", from()));
    last_things();
    gone(ABORTED)
}

/// The card stopped answering: what is known of that is written down, and the game ends.
pub(crate) fn lost(what: &str) -> ! {
    const REMOVED: u32 = 0x887A_0005;
    tracing::error!("{}: {what}", crate::session::LOST);
    darner_loader::log_crash(&format!("darner: host GPU failure: {what}"));
    last_things();
    gone(REMOVED)
}

/// Who called whoever calls this, in the log's words.
fn from() -> String {
    let mut up = [std::ptr::null_mut::<c_void>(); 4];
    // SAFETY: room for as many as asked for.
    let n = unsafe { windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(2, 4, up.as_mut_ptr(), std::ptr::null_mut()) };
    up[..usize::from(n)].iter().map(|&at| darner_loader::locate(at as usize)).collect::<Vec<_>>().join(" < ")
}

/// The game's own reporter of crashes would send them somewhere: it is kept, and never called. (Ours writes them down.)
extern "system" fn filter(theirs: usize) -> usize {
    static THEIRS: AtomicUsize = AtomicUsize::new(0);
    THEIRS.swap(theirs, AcqRel)
}

/// What the game tells a debugger is kept for the report of a crash.
extern "system" fn said(line: *const c_char) {
    if let Some(line) = text(line) {
        darner_loader::note_title_output(&line);
    }
}

// ---- Anew --------------------------------------------------------------------------------------------------------------------------------

/// For the new process: a handle of the one before it, which has to be gone first.
const AFTER: &str = "HUSTLER_AFTER";

/// The first name after this one's that no log has: `x.log`, `x-again2.log`, `x-again3.log`.
fn next_log(log: &std::path::Path) -> Option<std::path::PathBuf> {
    let stem = log.file_stem()?.to_str()?;
    let first = stem.rsplit_once("-again").filter(|(_, n)| n.parse::<u32>().is_ok()).map_or(stem, |(first, _)| first);
    (2..1000).map(|n| log.with_file_name(format!("{first}-again{n}.log"))).find(|next| !next.exists())
}

/// A name no log has yet, for a process that works for this one beside it: `x-pipelines.log`, `x-pipelines2.log`. (Every process begins its log anew:
/// with this one's name it would take away what this one has said by then.)
pub(crate) fn log_beside(what: &str) -> Option<std::path::PathBuf> {
    free_name(std::path::Path::new(&std::env::var_os("DARNER_LOG_FILE")?), what)
}

fn free_name(log: &std::path::Path, what: &str) -> Option<std::path::PathBuf> {
    let stem = log.file_stem()?.to_str()?;
    let name = |n: u32| if n == 1 { format!("{stem}-{what}.log") } else { format!("{stem}-{what}{n}.log") };
    (1..100).map(|n| log.with_file_name(name(n))).find(|free| !free.exists())
}

/// `new` begins once this process is gone: the two must not have the same files.
pub(crate) fn waits_for_us(new: &mut std::process::Command) {
    let mut this: HANDLE = std::ptr::null_mut();
    // SAFETY: a handle of this process that the new one inherits.
    let handed = unsafe {
        let own = GetCurrentProcess();
        DuplicateHandle(own, own, own, &mut this, 0, 1, DUPLICATE_SAME_ACCESS) != 0
    };
    // (Its log would be written over this one's, which may be the one that matters.)
    if let Some(log) = std::env::var_os("DARNER_LOG_FILE").and_then(|log| next_log(std::path::Path::new(&log))) {
        new.env("DARNER_LOG_FILE", log);
    }
    if handed {
        // (Darner has another name for it, and would hand ours on to a process that has no such handle.)
        let own = std::env::current_exe().is_ok_and(|own| own == std::path::Path::new(new.get_program()));
        new.env_remove(AFTER).env(if own { AFTER } else { "DARNER_RESTARTED_FROM" }, (this as usize).to_string());
    }
}

/// The game ends and begins anew with other arguments. (The program is the one that runs, whatever the console's name for it.)
pub(super) fn anew(_program: &str, arguments: &str) {
    use std::os::windows::process::CommandExt;
    let arguments = arguments.to_owned();
    begin_anew("it begins anew", move |new| {
        new.raw_arg(&arguments);
    });
}

/// The player wants the game to begin again, as it was started, but with these variables and without those.
pub(crate) fn again(with: Vec<(&'static str, String)>, without: Vec<String>) {
    if crate::panels::launcher::on() {
        return crate::panels::launcher::plays(with.into_iter().map(|(name, value)| (name.to_owned(), value)).collect());
    }
    begin_anew("the player has it begin again", move |new| {
        new.args(std::env::args_os().skip(1));
        without.iter().for_each(|name| {
            new.env_remove(name);
        });
        new.envs(with);
    });
}

fn begin_anew(why: &str, with: impl FnOnce(&mut std::process::Command) + Send + 'static) {
    end_then(why, move || {
        let begun = std::env::current_exe().and_then(|exe| {
            let mut new = std::process::Command::new(exe);
            // (What the menu's rows set is read from its file again; left there, it would count as the player's own.)
            crate::panels::set_by_rows().into_iter().for_each(|name| _ = new.env_remove(name));
            with(&mut new);
            waits_for_us(&mut new);
            new.spawn()
        });
        if let Err(e) = begun {
            tracing::error!("the game could not begin anew: {e}");
        }
    });
}

/// In a game begun anew: waits until the one before is gone, for the two must not have the same files.
pub fn after_the_one_before() {
    const AT_MOST: u32 = 30_000;
    let Some(before) = std::env::var(AFTER).ok().and_then(|handle| handle.parse::<usize>().ok()) else { return };
    // SAFETY: the process has one thread yet; the handle was inherited for this.
    unsafe {
        std::env::remove_var(AFTER);
        WaitForSingleObject(before as HANDLE, AT_MOST);
        CloseHandle(before as HANDLE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What crashed may never let go of a lock.
    #[test]
    fn the_end_waits_for_a_while_only() {
        let held = std::sync::Arc::new(Mutex::new(false));
        let mine = held.lock().unwrap();
        let theirs = held.clone();
        let began = std::time::Instant::now();
        assert!(!within(Duration::from_millis(60), move || *theirs.lock().unwrap() = true));
        assert!(began.elapsed() < Duration::from_secs(5) && !*mine);
        drop(mine);
        assert!(within(Duration::from_secs(20), || ()));
    }

    /// A crash has the address of the code that wrote, not of who called that.
    #[test]
    #[ignore = "needs the game's program (HUSTLER_TEST_PROGRAM)"]
    fn the_game_ends_itself_where_it_is_looked_for() {
        const WRITES_TO_NOUGHT: [u8; 7] = [0xC7, 0x04, 0x25, 0, 0, 0, 0];
        let file = std::fs::read(std::env::var("HUSTLER_TEST_PROGRAM").unwrap()).unwrap();
        let info = darner_pe::ImageInfo::parse(&file).unwrap();
        for place in STOOD_STILL {
            let at = info.rva_to_file_offset(place as u32).unwrap() as usize;
            assert_eq!(file[at..at + 7], WRITES_TO_NOUGHT, "+{place:#x}");
        }
        // Nor is there another.
        assert_eq!(file.windows(7).filter(|w| *w == WRITES_TO_NOUGHT).count(), STOOD_STILL.len());
        for (place, why) in KNOWN_ENDS {
            assert_eq!(file[info.rva_to_file_offset(place as u32).unwrap() as usize], 0xCC, "+{place:#x}: {why}");
        }
    }

    #[test]
    fn an_end_says_where_and_why() {
        assert!(ends_here(0x1_4247_3E88, 0x1_4000_0000).ends_with("lower quality options need less (it stops itself at +2473e88)"));
        // Elsewhere, the library and the place in it.
        let ours = ends_here as *const () as usize;
        let said = ends_here(ours, 0x1_4000_0000);
        assert!(said.starts_with("the game ends here: a crash at ") && said.contains("+0x"), "{said}");
    }

    #[test]
    fn a_file_of_another_length_is_named() {
        const LARGE: [(&str, u64); 3] = [("a.rpf", 3), ("pack/b/b.rpf", 5), ("c.rpf", 2)];
        let folder = std::env::temp_dir().join(format!("darner-lengths-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("pack/b")).unwrap();
        assert_eq!(unlike(&folder, &LARGE), "");
        std::fs::write(folder.join("a.rpf"), "abc").unwrap();
        std::fs::write(folder.join("pack/b/b.rpf"), "abcdefg").unwrap();
        assert_eq!(unlike(&folder, &LARGE), "; pack/b/b.rpf has 7 bytes, not the 5 of the original; c.rpf is not there");
        std::fs::write(folder.join("pack/b/b.rpf"), "abcde").unwrap();
        std::fs::write(folder.join("c.rpf"), "ab").unwrap();
        assert_eq!(unlike(&folder, &LARGE), "");
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(OF_A_FILE.iter().all(|place| KNOWN_ENDS.iter().any(|end| end.0 == *place)));
    }

    #[test]
    fn a_process_beside_this_one_has_a_log_of_its_own() {
        let folder = std::env::temp_dir().join(format!("darner-log-beside-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let log = folder.join("play-native.log");
        let names: Vec<_> = (0..3)
            .map(|_| {
                let free = free_name(&log, "pipelines").unwrap();
                std::fs::write(&free, "said").unwrap();
                free.file_name().unwrap().to_str().unwrap().to_owned()
            })
            .collect();
        assert_eq!(names, ["play-native-pipelines.log", "play-native-pipelines2.log", "play-native-pipelines3.log"]);
        assert_eq!(free_name(std::path::Path::new(""), "pipelines"), None);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_engines_routines_are_kept_until_it_takes_them_back() {
        extern "system" fn routine(_: u8, _: usize) {}
        let mut number = 0;
        assert_eq!(when_put_aside(None, 0, &mut number), 87);
        assert_eq!(when_put_aside(Some(routine), 7, std::ptr::null_mut()), 87);
        assert_eq!(when_put_aside(Some(routine), 7, &mut number), 0);
        assert!(number != 0 && lock(&ROUTINES).iter().any(|r| r.0 == number && r.2 == 7));
        no_longer(number);
        assert!(!lock(&ROUTINES).iter().any(|r| r.0 == number));
        let mut other = 0;
        assert_eq!(never(1, 2, &mut other), 0);
        assert!(other > number);
    }

    #[test]
    fn the_games_reporter_is_kept_and_given_back() {
        assert_eq!(filter(5), 0);
        assert_eq!(filter(6), 5);
        assert_eq!(filter(0), 6);
    }

    #[test]
    fn who_asked_can_be_said() {
        assert!(!from().is_empty());
    }
}
