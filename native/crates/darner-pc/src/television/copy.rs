//! The player's own game: which of Steam's they chose, how it is started, and its window.
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClientRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_SHOWNORMAL};
use windows::core::{BOOL, HSTRING, PWSTR, w};

/// A game Steam has installed here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Game {
    /// Its number in Steam's shop.
    number: u32,
    pub(crate) name: String,
    folder: PathBuf,
}

static CHOSEN: Mutex<Option<Game>> = Mutex::new(None);
/// Its window as last found, and when windows were last gone through.
static KNOWN: Mutex<(isize, Option<Instant>)> = Mutex::new((0, None));

pub(crate) fn chosen() -> Option<Game> {
    CHOSEN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The game that `path` belongs to is the one from now on; none with none, or when Steam has no such game.
pub(crate) fn choose(path: Option<&Path>) -> Option<Game> {
    let game = path.and_then(game_of);
    CHOSEN.lock().unwrap_or_else(|e| e.into_inner()).clone_from(&game);
    *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = (0, None);
    game
}

/// A value of one of Steam's notes: `"name"    "Something"`.
fn said<'a>(note: &'a str, key: &str) -> Option<&'a str> {
    note.lines().find_map(|line| line.trim().strip_prefix('"')?.strip_prefix(key)?.strip_prefix('"')?.trim().strip_prefix('"')?.strip_suffix('"'))
}

/// The game a file is of: Steam keeps each in a folder of `steamapps/common`, and a note about it beside that.
fn game_of(path: &Path) -> Option<Game> {
    // (Steam's games are on this PC. Only to look at a path to another one would ask that one.)
    if matches!(path.components().next(), Some(Component::Prefix(p)) if !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))) {
        return None;
    }
    let is = |at: Option<&Path>, name: &str| at.and_then(Path::file_name).is_some_and(|n| n.eq_ignore_ascii_case(name));
    let folder = path.ancestors().find(|at| is(at.parent(), "common") && is(at.parent().and_then(Path::parent), "steamapps"))?;
    let notes = folder.parent()?.parent()?;
    std::fs::read_dir(notes).ok()?.flatten().find_map(|file| {
        let name = file.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.starts_with("appmanifest_") || !name.ends_with(".acf") {
            return None;
        }
        let note = std::fs::read_to_string(file.path()).ok()?;
        if !folder.file_name()?.eq_ignore_ascii_case(said(&note, "installdir")?) {
            return None;
        }
        Some(Game { number: said(&note, "appid")?.parse().ok()?, name: said(&note, "name")?.to_owned(), folder: folder.to_owned() })
    })
}

/// Whether Steam has a game that `path` belongs to.
pub(crate) fn is_a_game(path: &Path) -> bool {
    game_of(path).is_some()
}

/// Where somebody looks for a game first: beside the one they have, or where Steam keeps them.
pub(crate) fn looks_in() -> Option<PathBuf> {
    let beside = chosen().and_then(|game| Some(game.folder.parent()?.to_owned()));
    beside.or_else(|| steam().map(|steam| steam.join("steamapps").join("common"))).filter(|at| at.is_dir()).map(|at| at.components().collect())
}

/// Steam's folder, as Steam wrote it down.
fn steam() -> Option<PathBuf> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let mut text = [0u16; 512];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: room for as much as is said.
    let said = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), w!("SteamPath"), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut bytes)) };
    said.ok().ok()?;
    let long = text.iter().position(|&c| c == 0)?;
    Some(PathBuf::from(String::from_utf16_lossy(&text[..long])))
}

/// Has Steam start it, and says what comes of that; whether it is on its way.
pub(super) fn starts() -> (bool, &'static str) {
    static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
    let Some(game) = chosen() else {
        return (false, darner_core::i18n::text("television.none"));
    };
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    // (It takes its time, and a second one is of no use.)
    if asked.is_none_or(|at| at.elapsed() > Duration::from_secs(30)) {
        *asked = Some(Instant::now());
        let asks = HSTRING::from(format!("steam://rungameid/{}", game.number));
        // SAFETY: plain texts; Steam is asked as a link on a page of its shop would ask it.
        unsafe { ShellExecuteW(None, w!("open"), &asks, None, None, SW_SHOWNORMAL) };
        tracing::info!("television: Steam is asked to start game {}", game.number);
    }
    (true, darner_core::i18n::text("television.starts"))
}

/// Closes it as its window's cross does: it may still ask, and nothing is taken from it by force.
pub(super) fn closes(window: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    // SAFETY: a message that carries nothing.
    let asked = unsafe { PostMessageW(Some(window), WM_CLOSE, Default::default(), Default::default()) };
    tracing::info!("television: the other game is asked to close: {asked:?}");
}

/// Whether a window is one of those that come first when it starts: Steam's or its launcher's, not the game's.
pub(super) fn is_a_launchers(window: HWND) -> bool {
    program_of(window).is_some_and(|path| starts_it(&path))
}

fn starts_it(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let name = path.rsplit('\\').next().unwrap_or_default();
    // (What a game's folder has beside the game: what starts it, sets it up, or tells of its end.)
    ["steam.exe", "steamwebhelper.exe"].contains(&name)
        || ["playgta", "playrdr"].iter().any(|begins| name.starts_with(begins))
        || ["launcher", "setup", "redist", "crashreport", "crashhandler"].iter().any(|part| name.contains(part))
        || ["\\rockstar games\\launcher\\", "\\ea desktop\\", "\\ubisoft game launcher\\"].iter().any(|part| path.contains(part))
}

/// Whether a program is the game itself: one out of its folder, and none of those that only start it.
fn is_its_program(path: &str, folder: &Path) -> bool {
    let (path_is, folder_is) = (path.to_lowercase().replace('/', "\\"), folder.to_string_lossy().to_lowercase().replace('/', "\\"));
    path_is.strip_prefix(folder_is.trim_end_matches('\\')).is_some_and(|rest| rest.starts_with('\\')) && !starts_it(path)
}

/// Whether a window is the game's own, which can be seen. (Never one of this program's, wherever it lies.)
fn is_its(window: HWND, folder: &Path) -> bool {
    let mut process = 0;
    // SAFETY: a plain question.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process != std::process::id() && is_shown(window) && program_of(window).is_some_and(|path| is_its_program(&path, folder))
}

fn program_of(window: HWND) -> Option<String> {
    let mut process = 0;
    let (mut text, mut long) = ([0u16; 1024], 1024);
    // SAFETY: plain questions about whatever window that is; the handle is closed again.
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut process));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let said = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut long);
        let _ = CloseHandle(process);
        said.ok()?;
    }
    Some(String::from_utf16_lossy(&text[..long as usize]))
}

/// Whether a picture can be had of it now.
fn is_shown(window: HWND) -> bool {
    let mut inside = RECT::default();
    // SAFETY: plain questions.
    unsafe {
        IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() && GetClientRect(window, &mut inside).is_ok() && inside.right >= 320 && inside.bottom >= 240
    }
}

/// Its window, while it is there to be seen. Windows are gone through once a second at the most.
pub(super) fn window() -> Option<HWND> {
    let game = chosen()?;
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let window = HWND(known.0 as _);
    // (Asked in full each time: Windows gives a number out again, and a game may hide its first window for good and show another.)
    if known.0 != 0 && is_its(window, &game.folder) {
        return Some(window);
    }
    if known.1.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
        return None;
    }
    extern "system" fn each(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: what is kept below until the search is over, by this thread alone.
        let (folder, found) = unsafe { &mut *(search.0 as *mut (&Path, isize)) };
        let its = is_its(window, folder);
        if its {
            *found = window.0 as isize;
        }
        (!its).into()
    }
    let mut search = (game.folder.as_path(), 0isize);
    // SAFETY: the answer's place lives until this returns. (Windows calls it a failure when the search ends early.)
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut search as isize)) };
    let found = search.1;
    *known = (found, Some(Instant::now()));
    (found != 0).then_some(HWND(found as _))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_is_known_by_any_file_of_its_folder() {
        let library = std::env::temp_dir().join(format!("darner-television-{}", std::process::id()));
        let notes = library.join("SteamApps");
        let game = notes.join("common").join("A Game");
        std::fs::create_dir_all(game.join("bin")).unwrap();
        std::fs::create_dir_all(notes.join("common").join("Copied Here")).unwrap();
        let note = |number, name, folder| format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{number}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"{folder}\"\n}}\n");
        std::fs::write(notes.join("appmanifest_6.acf"), note("6", "Another", "Another")).unwrap();
        std::fs::write(notes.join("appmanifest_7.acf"), note("7", "A Game: The Second", "a game")).unwrap();
        let found = game_of(&game.join("bin").join("game.exe")).unwrap();
        assert_eq!((found.number, found.name.as_str(), &found.folder), (7, "A Game: The Second", &game));
        assert_eq!(game_of(&game.join("start.exe")), Some(found));
        // A folder Steam knows nothing of, a file in no folder of its own, and one from somewhere else.
        for other in [notes.join("common/Copied Here/x.exe"), notes.join("common"), library.join("x.exe")] {
            assert_eq!(game_of(&other), None, "{}", other.display());
        }
        // One on another PC is not even looked at.
        for other in [r"\\server\share\steamapps\common\A Game\start.exe", r"\\?\UNC\server\share\steamapps\common\A Game\start.exe"] {
            assert_eq!(game_of(Path::new(other)), None);
        }
        // What is no number is not handed to Steam.
        std::fs::write(notes.join("appmanifest_7.acf"), note("7/x", "A Game", "A Game")).unwrap();
        assert_eq!(game_of(&game.join("start.exe")), None);
        std::fs::remove_dir_all(&library).unwrap();
    }

    #[test]
    fn its_program_is_one_out_of_its_folder_that_does_not_only_start_it() {
        let folder = Path::new(r"F:\Steam\steamapps\common\A Game");
        for path in [r"f:\steam\steamapps\common\a game\game.exe", r"F:\Steam\steamapps\common\A Game\Binaries\Win64\Game.exe"] {
            assert!(is_its_program(path, folder), "{path}");
        }
        for path in [r"F:\Steam\steamapps\common\A Game 2\game.exe", r"F:\Steam\steamapps\common\A Game\PlayGTAGame.exe", r"F:\Steam\steamapps\common\A Game\Launcher.exe", r"D:\game.exe"] {
            assert!(!is_its_program(path, folder), "{path}");
        }
    }

    /// Whoever keeps this program in that game's folder does not see it on its own television, nor close it.
    #[test]
    fn a_window_of_our_own_is_never_the_other_games() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP, WS_VISIBLE};
        // SAFETY: a window of a kind Windows has, on this thread, which goes at the end.
        let ours = unsafe { CreateWindowExW(Default::default(), w!("STATIC"), w!("x"), WS_POPUP | WS_VISIBLE, -2000, -2000, 640, 480, None, None, None, None) }.unwrap();
        let folder = std::env::current_exe().unwrap().parent().unwrap().to_owned();
        assert!(is_shown(ours) && program_of(ours).is_some_and(|path| is_its_program(&path, &folder)));
        assert!(!is_its(ours, &folder));
        // SAFETY: as above.
        unsafe { DestroyWindow(ours) }.unwrap();
    }

    #[test]
    fn only_what_starts_it_is_put_behind_the_television() {
        for path in [r"F:\Steam\A Game\PlayGTAGame.exe", r"C:\Program Files\Rockstar Games\Launcher\Launcher.exe", r"C:\Program Files (x86)\Steam\steam.exe"] {
            assert!(starts_it(path), "{path}");
        }
        for path in [r"F:\Steam\A Game\Binaries\Win64\Game.exe", r"C:\Windows\explorer.exe"] {
            assert!(!starts_it(path), "{path}");
        }
    }
}
