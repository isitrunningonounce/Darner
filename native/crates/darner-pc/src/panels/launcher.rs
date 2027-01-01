//! The launcher: a window before the game, with every setting the F1 menu has on a screen of its own (`f1::overlay::dmenu::sheet`, with words of its
//! own: [`words`]), a switch "Show launcher on startup", buttons that fetch the makers' files and the latest release, and one that begins the game.
//!
//! `darner.exe` starts this program once more for it ([`ASKS`]), and hears on our standard output what came of it ([`answer`]). Nothing of the engine runs
//! here and no card is opened. The settings are painted as for a game whose picture is the middle of the window ([`super::over`]); what it would do to a
//! running game (begin it again, end it) is an answer here ([`plays`], [`quits`]).
//!
//! Nothing is asked of the net by itself: only a button that fetches something does, by way of `darner.exe`.
use std::ffi::c_void;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use darner_core::i18n::{format, text as tr};
use darner_input::{mnk, pad};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, HDC, InvalidateRect, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, PAINTSTRUCT, ScreenToClient};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::f1;
use super::f1::overlay::dfont::{Canvas, Face, Rgb, mix, theme};
use super::{Pane, lock};

mod words;

/// Set by `darner.exe`: this process is the launcher. Which of the makers' files are here (NVIDIA's, AMD's, Intel's), `1` or `0` each.
const ASKS: &str = "HUSTLER_LAUNCHER";
/// Before each line for `darner.exe` (`apps/darner/src/native/launcher.rs`).
const SAYS: &str = "DARNER-LAUNCHER ";
/// Before each line of its `update` (`apps/darner/src/update.rs`).
const UPDATE_SAYS: &str = "DARNER-UPDATE ";
/// The row of the menu that is the switch.
const ROW: &str = "launcher";

static ON: AtomicBool = AtomicBool::new(false);

/// Whether this process is the launcher, where no game runs.
pub(crate) fn on() -> bool {
    ON.load(Relaxed)
}

/// Whether `darner.exe` wants it. Nobody we start gets to hear of that.
pub(crate) fn asked() -> bool {
    let Ok(here) = std::env::var(ASKS) else { return false };
    // SAFETY: Windows has a lock of its own for these.
    unsafe { std::env::remove_var(ASKS) };
    let mut all = here.chars();
    jobs().here = [(); 3].map(|()| all.next() == Some('1'));
    ON.store(true, Relaxed);
    darner_core::i18n::say_instead(words::of);
    true
}

// ---- What comes of it ----------------------------------------------------------------------------------------------------------------------

/// The last word: this process is gone with it.
fn answer(word: &str, with: &[(String, String)]) -> ! {
    // (What the menu is writing is written first.)
    let _still = f1::at_rest();
    let mut out = std::io::stdout().lock();
    for (name, value) in with.iter().filter(|(name, value)| !format!("{name}{value}").contains(['\r', '\n'])) {
        let _ = writeln!(out, "{SAYS}env {name}={value}");
    }
    let _ = writeln!(out, "{SAYS}{word}");
    let _ = out.flush();
    tracing::info!("the launcher: {word}");
    crate::system::gone(0)
}

/// What the player asked for; the window's thread says it, when nobody has the menu.
static ANSWER: Mutex<Option<(&str, Vec<(String, String)>)>> = Mutex::new(None);

/// The game begins, with these variables. (A restart of the menu's comes to this here.)
pub(crate) fn plays(with: Vec<(String, String)>) {
    lock(&ANSWER).get_or_insert(("play", with));
}

/// No game begins.
pub(crate) fn quits() {
    lock(&ANSWER).get_or_insert(("quit", Vec::new()));
}

// ---- What is fetched -----------------------------------------------------------------------------------------------------------------------

/// What a button has `darner.exe` do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Job {
    Update,
    /// The window that installs NVIDIA's, AMD's and Intel's files (`crates/darner-setup`).
    Setup,
}

/// What NVIDIA's, AMD's and Intel's files bring.
const FILES: [&str; 3] = ["DLSS + Ray Reconstruction + Frame Generation", "FSR + Frame Generation", "XeSS + Frame Generation"];
/// The class of that window.
const SETUP: &str = "DarnerSetup";
/// Before its one line, which files are here after it (`apps/darner/src/sdk_offer/window.rs`).
const SETUP_SAYS: &str = "DARNER-SETUP ";

struct Jobs {
    here: [bool; 3],
    now: Option<Job>,
    /// How many percent of it are here, if that is known.
    percent: Option<u32>,
    /// What came of the last one, and whether that is good news.
    said: Option<(String, bool)>,
}

static JOBS: Mutex<Jobs> = Mutex::new(Jobs { here: [false; 3], now: None, percent: None, said: None });
/// Another number whenever a line of them is another one.
static TOLD: AtomicU64 = AtomicU64::new(0);

fn jobs() -> MutexGuard<'static, Jobs> {
    JOBS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn begin(job: Job) {
    {
        let mut all = jobs();
        if all.now.is_some() {
            if all.now == Some(Job::Setup) {
                to_the_front();
            }
            return;
        }
        (all.now, all.percent, all.said) = (Some(job), None, None);
    }
    TOLD.fetch_add(1, Relaxed);
    let work = move || {
        let exe = crate::render::fetcher().ok_or_else(|| "darner.exe was not found".to_owned());
        let (said, good, again) = match (job, exe) {
            (Job::Update, Ok(exe)) => match update(&exe) {
                Ok(said) => said,
                Err(why) => (format("launcher.update.failed", &[&why]), false, false),
            },
            (Job::Setup, exe) => match exe.and_then(|exe| setup(&exe)) {
                Ok(here) => {
                    let before = std::mem::replace(&mut jobs().here, here);
                    (new_ones(before, here), true, false)
                }
                Err(why) => (format("launcher.files.failed", &[&"DLSS, FSR, XeSS", &why]), false, false),
            },
            (Job::Update, Err(why)) => (format("launcher.update.failed", &[&why]), false, false),
        };
        tracing::info!("the launcher: {job:?}: {said}");
        {
            let mut all = jobs();
            (all.now, all.percent, all.said) = (None, None, Some((said, good)));
        }
        TOLD.fetch_add(1, Relaxed);
        if again {
            // (Long enough to be read.)
            std::thread::sleep(Duration::from_millis(1500));
            lock(&ANSWER).get_or_insert(("again", Vec::new()));
        }
    };
    if std::thread::Builder::new().name("launcher: fetches".into()).spawn(work).is_err() {
        jobs().now = None;
    }
}

/// Shows the installer and waits until it is closed: which files are here then.
fn setup(exe: &Path) -> Result<[bool; 3], String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut other = Command::new(exe);
    // (In the language the menu has now.)
    other.args(["--lang", darner_core::i18n::language(), "setup"]);
    let out = other.stdin(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW).output().map_err(|e| format!("{}: {e}", exe.display()))?;
    here_of(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| out.status.to_string())
}

fn here_of(said: &str) -> Option<[bool; 3]> {
    let here = said.lines().find_map(|line| line.strip_prefix(SETUP_SAYS))?.trim().as_bytes();
    <[u8; 3]>::try_from(here).ok().map(|here| here.map(|one| one == b'1'))
}

/// Says what was not here before.
fn new_ones(before: [bool; 3], here: [bool; 3]) -> String {
    let new: Vec<&str> = (0..3).filter(|&i| here[i] && !before[i]).map(|i| FILES[i]).collect();
    if new.is_empty() { String::new() } else { format("launcher.files.done", &[&new.join(", ")]) }
}

/// The installer may lie behind this window, or be put away.
fn to_the_front() {
    // SAFETY: plain calls with a name that has an end; a window that is gone meanwhile is refused.
    unsafe {
        let window = FindWindowW(wide(SETUP).as_ptr(), std::ptr::null());
        if !window.is_null() {
            ShowWindow(window, if IsIconic(window) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(window);
        }
    }
}

/// What came of `darner.exe`'s `update`: what to say, whether it is good news, and whether there is a new `darner.exe` to begin.
fn update(exe: &Path) -> Result<(String, bool, bool), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut other = Command::new(exe);
    other.arg("update").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    let mut other = other.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
    let mut end = None;
    for line in other.stdout.take().into_iter().flat_map(|out| BufReader::new(out).lines().map_while(Result::ok)) {
        let Some(line) = line.strip_prefix(UPDATE_SAYS) else { continue };
        match line.trim().parse::<u32>() {
            Ok(percent) => {
                jobs().percent = Some(percent.min(100));
                TOLD.fetch_add(1, Relaxed);
            }
            Err(_) => end = Some(line.trim().to_owned()),
        }
    }
    let ended = other.wait().map_err(|e| e.to_string())?;
    said_of(end.as_deref()).unwrap_or_else(|| Err(ended.to_string()))
}

fn said_of(end: Option<&str>) -> Option<Result<(String, bool, bool), String>> {
    let end = end?;
    if let Some(why) = end.strip_prefix('!') {
        return Some(Err(why.trim().to_owned()));
    }
    let mut words = end.strip_prefix('=')?.trim().split('|');
    Some(Ok(match (words.next()?, words.next()?, words.next()) {
        ("newest", name, _) => (format("launcher.update.newest", &[&name]), true, false),
        ("ahead", ours, Some(theirs)) => (format("launcher.update.ahead", &[&ours, &theirs]), true, false),
        ("done", name, _) => (format("launcher.update.done", &[&name]), true, true),
        _ => return None,
    }))
}

// ---- Where everything is -------------------------------------------------------------------------------------------------------------------

/// A box: left, top, width, height, in pixels of the window's inside.
type Box4 = [i32; 4];

fn holds([x, y, w, h]: Box4, [px, py]: [i32; 2]) -> bool {
    (x..x + w).contains(&px) && (y..y + h).contains(&py)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Switch,
    Do(Job),
    Quit,
    Play,
}

const SPOTS: [Spot; 5] = [Spot::Switch, Spot::Do(Job::Update), Spot::Do(Job::Setup), Spot::Quit, Spot::Play];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    size: [i32; 2],
    /// Requested DPI and actual control scale, in percent.
    dpi: i32,
    scale: i32,
    /// The menu's picture.
    menu: Box4,
    /// As [`SPOTS`].
    spots: [Box4; 5],
    /// Header space for download progress and results.
    line: Box4,
}

/// The window's inside at 100 %: what it begins with, and the least there is room for.
const USUAL: [i32; 2] = [1360, 900];
const LEAST: [i32; 2] = [1080, 700];

impl Layout {
    fn of(size: [i32; 2], dpi: i32) -> Layout {
        let [w, h] = size.map(|n| n.max(1));
        // Windows may cap the minimum at the work area on a high-DPI monitor.
        // Keep the requested DPI for later resizes, but fit these controls to the client.
        // Reserve the default F1 height (700 * 95 / 117) before padding the two bars.
        let spare = (h - 568).max(1);
        let scale = dpi.min(w * 100 / LEAST[0]).min(h * 100 / LEAST[1]).min((spare * 100 / 112).max(70)).max(1);
        let s = |n: i32| (n * scale / 100).max(1);
        let chrome = spare.clamp(s(112), s(156));
        let head = (chrome - s(12)) / 2;
        let foot = chrome - head;
        let (edge, gap) = (s(24), s(10));
        let inset = s(12);
        let menu = [inset, head, (w - 2 * inset).max(1), (h - head - foot).max(1)];
        let (top, high) = (h - (foot + s(56)) / 2, s(56));
        let mut spots = [[0; 4]; 5];
        let wide = s(376).min(w / 2);
        spots[0] = [w - edge - wide, (head - s(48)) / 2, wide, s(48)];
        let mut x = edge;
        let extra = ((w - s(1080)) / 6).clamp(0, s(40));
        for (spot, width) in spots[1..3].iter_mut().zip([184, 290]) {
            let width = s(width) + extra;
            *spot = [x, top, width, high];
            x += width + gap;
        }
        let play = s(218) + extra;
        spots[4] = [w - edge - play, top, play, high];
        spots[3] = [spots[4][0] - gap - s(106), top, s(106), high];
        // Status takes the build label's place, so downloads never reflow the controls.
        let line = [s(252), (head - s(26)) / 2, (spots[0][0] - s(252) - gap).max(1), s(22)];
        Layout { size: [w, h], dpi, scale, menu, spots, line }
    }

    fn spot(&self, at: [i32; 2]) -> Option<Spot> {
        self.spots.iter().position(|&spot| holds(spot, at)).map(|i| SPOTS[i])
    }
}

/// Where the menu's picture lies in the window.
static MENU: Mutex<Option<Box4>> = Mutex::new(None);

/// The part of our window that is the menu's: a place of the mouse in it is counted from there. Nothing: all of it, as in the game.
pub(super) fn area() -> Option<Box4> {
    *lock(&MENU)
}

// ---- The window ----------------------------------------------------------------------------------------------------------------------------

struct Window {
    layout: Layout,
    panes: Vec<Arc<Pane>>,
    canvas: Option<Canvas>,
    backdrop: std::sync::OnceLock<Vec<u8>>,
    over: Option<Spot>,
    /// Where the button of the mouse went down.
    down: Option<Spot>,
    told: u64,
    switch: bool,
    pad: u32,
}

// SAFETY: its canvas has pointers of Windows' drawing, which any one thread may use at a time; the lock sees to that.
unsafe impl Send for Window {}

/// Only the window's own thread has it: never while it asks Windows for something that comes back with a message.
static WINDOW: Mutex<Option<Window>> = Mutex::new(None);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Darner's own, from `darner.exe`.
fn icon(module: *mut c_void) -> *mut c_void {
    let Some(exe) = crate::render::fetcher() else { return std::ptr::null_mut() };
    // SAFETY: a path that has an end; what comes back stays as long as this process.
    let icon = unsafe { windows_sys::Win32::UI::Shell::ExtractIconW(module, wide(&exe.to_string_lossy()).as_ptr(), 0) };
    // (1: the file is no program.)
    if icon as usize == 1 { std::ptr::null_mut() } else { icon }
}

/// Shows it until the player has said what is to be done. Comes back only if there can be no window.
pub(crate) fn run() -> Result<(), String> {
    super::install();
    darner_input::begin_beside();
    let scale = (unsafe { GetDpiForSystem() } as i32 * 100 / 96).clamp(100, 400);
    let name = wide("DarnerLauncher");
    let title = wide("Darner");
    // SAFETY: Windows' own calls, with texts that have an end and structures of ours that live through them.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(heard),
            hInstance: module,
            hIcon: icon(module),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: name.as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&class) == 0 {
            return Err(format!("the launcher's window: {}", std::io::Error::last_os_error()));
        }
        let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        GetMonitorInfoW(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY), &mut monitor);
        let free = monitor.rcWork;
        let mut outer = RECT { left: 0, top: 0, right: USUAL[0] * scale / 100, bottom: USUAL[1] * scale / 100 };
        AdjustWindowRect(&mut outer, WS_OVERLAPPEDWINDOW, 0);
        let (w, h) = ((outer.right - outer.left).min(free.right - free.left), (outer.bottom - outer.top).min(free.bottom - free.top));
        let (x, y) = (free.left + (free.right - free.left - w) / 2, free.top + (free.bottom - free.top - h) / 2);
        let layout = Layout::of([w, h], scale);
        *lock(&WINDOW) = Some(Window { layout, panes: Vec::new(), canvas: None, backdrop: Default::default(), over: None, down: None, told: 0, switch: f1::row_is_on(ROW), pad: !0 });
        let window = CreateWindowExW(0, name.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW, x, y, w, h, std::ptr::null_mut(), std::ptr::null_mut(), module, std::ptr::null());
        if window.is_null() {
            return Err(format!("the launcher's window: {}", std::io::Error::last_os_error()));
        }
        // (A test's is where nobody sees it, and takes nobody's keys.)
        if cfg!(test) {
            SetWindowPos(window, std::ptr::null_mut(), -20000, 0, USUAL[0], USUAL[1], SWP_NOZORDER | SWP_NOACTIVATE);
            ShowWindow(window, SW_SHOWNOACTIVATE);
        } else {
            ShowWindow(window, SW_SHOWNORMAL);
            SetForegroundWindow(window);
        }
        SetTimer(window, 1, 15, None);
        tracing::info!("the launcher is shown");
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    answer("quit", &[])
}

fn press(spot: Spot) {
    match spot {
        Spot::Switch => f1::turn_row(ROW, !f1::row_is_on(ROW)),
        Spot::Do(job) => begin(job),
        Spot::Quit => {
            f1::keep_all();
            quits();
        }
        Spot::Play if jobs().now == Some(Job::Update) => {}
        // (The game would begin with half of them: the installer comes to the front instead.)
        Spot::Play if jobs().now == Some(Job::Setup) => to_the_front(),
        Spot::Play => {
            // (A preset that is only looked at counts, as with the menu's own restart.)
            f1::keep_all();
            plays(Vec::new());
        }
    }
}

/// What is looked after all the time: the menu stays open, pads are read, and what changed is painted.
fn turn(window: HWND) {
    if let Some((word, with)) = lock(&ANSWER).take() {
        answer(word, &with);
    }
    f1::stays_open();
    // SAFETY: a plain question.
    let front = unsafe { GetForegroundWindow() } == window;
    let pad = darner_input::read_beside(front).buttons;
    let mut all = lock(&WINDOW);
    let Some(own) = all.as_mut() else { return };
    let fresh = pad & !std::mem::replace(&mut own.pad, pad);
    let panes = super::over([own.layout.menu[2] as u32, own.layout.menu[3] as u32]);
    let same = panes.len() == own.panes.len() && panes.iter().zip(&own.panes).all(|(a, b)| Arc::ptr_eq(a, b));
    let (told, switch) = (TOLD.load(Relaxed), f1::row_is_on(ROW));
    let changed = !same || told != own.told || switch != own.switch;
    (own.panes, own.told, own.switch) = (panes, told, switch);
    drop(all);
    if changed {
        // SAFETY: our window.
        unsafe { InvalidateRect(window, std::ptr::null(), 0) };
    }
    if fresh & pad::MENU != 0 && !f1::takes_text() && !mnk::capturing_rebind() {
        press(Spot::Play);
    }
}

/// The pixels of a message's mouse.
fn place(lparam: LPARAM) -> [i32; 2] {
    [i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16)]
}

unsafe extern "system" fn heard(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    const F4: usize = 0x73;
    const F5: usize = 0x74;
    let again = || {
        // SAFETY: our window.
        unsafe { InvalidateRect(window, std::ptr::null(), 0) };
    };
    // (Alt + F4 is Windows' affair.)
    let closes = matches!(message, WM_SYSKEYDOWN | WM_SYSKEYUP) && wparam == F4;
    if message == WM_KEYDOWN && wparam == F5 && !f1::takes_text() && !mnk::capturing_rebind() {
        press(Spot::Play);
        return 0;
    }
    if !closes && matches!(message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP | WM_CHAR | WM_SYSCHAR | WM_KILLFOCUS) && super::message(message, wparam, lparam) {
        return 0;
    }
    match message {
        WM_TIMER => turn(window),
        WM_PAINT => {
            // SAFETY: between the two calls the context is ours to draw into.
            unsafe {
                let mut job: PAINTSTRUCT = std::mem::zeroed();
                let to = BeginPaint(window, &mut job);
                paint(to);
                EndPaint(window, &job);
            }
        }
        WM_ERASEBKGND => return 1,
        WM_SIZE => {
            let size = place(lparam);
            if size[0] > 0 && size[1] > 0 {
                if let Some(own) = lock(&WINDOW).as_mut() {
                    own.layout = Layout::of(size, own.layout.dpi);
                    *lock(&MENU) = Some(own.layout.menu);
                    own.canvas = None;
                    own.backdrop.take();
                }
                again();
            }
        }
        WM_DPICHANGED => {
            if let Some(own) = lock(&WINDOW).as_mut() {
                own.layout.dpi = ((wparam & 0xffff) as i32 * 100 / 96).clamp(100, 400);
            }
            // SAFETY: Windows hands the place it would have the window at.
            unsafe {
                let to = &*(lparam as *const RECT);
                SetWindowPos(window, std::ptr::null_mut(), to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        WM_GETMINMAXINFO => {
            let scale = lock(&WINDOW).as_ref().map_or(100, |own| own.layout.dpi);
            // SAFETY: Windows' structure, for us to fill in.
            unsafe {
                let limits = &mut *(lparam as *mut MINMAXINFO);
                let mut least = RECT { left: 0, top: 0, right: LEAST[0] * scale / 100, bottom: LEAST[1] * scale / 100 };
                AdjustWindowRect(&mut least, WS_OVERLAPPEDWINDOW, 0);
                // (Never more than the screen has.)
                let most = [limits.ptMaxSize.x, limits.ptMaxSize.y];
                limits.ptMinTrackSize = POINT { x: (least.right - least.left).min(most[0]), y: (least.bottom - least.top).min(most[1]) };
            }
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => {
            let at = place(lparam);
            let mut all = lock(&WINDOW);
            let Some(own) = all.as_mut() else { return 0 };
            let (spot, menu) = (own.layout.spot(at), own.layout.menu);
            let moved = std::mem::replace(&mut own.over, spot) != spot;
            let mut pressed = None;
            match message {
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => own.down = spot,
                WM_LBUTTONUP => pressed = own.down.take().filter(|down| Some(*down) == spot),
                _ => {}
            }
            drop(all);
            if matches!(message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) && spot.is_none() && holds(menu, at) {
                f1::base::mouse::clicked(((at[0] - menu[0], at[1] - menu[1]), (menu[2], menu[3])));
            }
            if let Some(spot) = pressed {
                press(spot);
            }
            if moved || message != WM_MOUSEMOVE {
                again();
            }
        }
        WM_MOUSEWHEEL => {
            let mut at = POINT { x: place(lparam)[0], y: place(lparam)[1] };
            // SAFETY: our window.
            unsafe { ScreenToClient(window, &mut at) };
            if area().is_some_and(|menu| holds(menu, [at.x, at.y])) {
                super::pointer(window, message, wparam, lparam);
            }
        }
        WM_CLOSE => quits(),
        // (Windows is shut down, or the player is signed out.)
        WM_ENDSESSION if wparam != 0 => answer("quit", &[]),
        // SAFETY: what is not ours goes to Windows, as it came.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

fn paint(to: HDC) {
    let mut all = lock(&WINDOW);
    let Some(own) = all.as_mut() else { return };
    let [w, h] = own.layout.size.map(|n| n as u32);
    if own.canvas.is_none() {
        own.canvas = Canvas::new(w, h);
    }
    let Some(mut canvas) = own.canvas.take() else { return };
    draw(&mut canvas, own);
    canvas.shown(to as *mut c_void);
    own.canvas = Some(canvas);
}

const GROUND: Rgb = (12, 9, 20);

/// Paint a fixed dusk skyline in the margins. The middle stays quiet under translucent menus.
/// The seed is local so repainting or resizing never changes the lights.
fn backdrop(c: &mut Canvas, layout: &Layout) {
    let [w, h] = layout.size;
    let top = layout.menu[1];
    let bottom = layout.menu[1] + layout.menu[3];
    let height = (bottom - top).max(1);
    let horizon = top + height * 72 / 100;
    let u = (height as f32 / 700.0).max(0.25);
    let px = |n: i32| (n as f32 * u).round().max(1.0) as i32;
    let mut seed = 713u32;
    let mut pick = |n: i32| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed >> 8) % n.max(1) as u32) as i32
    };
    c.clear(GROUND);
    c.shade((0.0, 0.0, w as f32, top as f32), (31, 19, 45), (15, 14, 29), 1.0, 1.0);
    c.fill_rect(0, bottom.max(0) as u32, w as u32, h as u32, theme::BG);
    for right in [false, true] {
        let tint = if right { theme::CYAN } else { theme::PINK };
        let haze = if right { (57, 116, 186) } else { (205, 69, 138) };
        let span = (w / 2 - px(462)).max(w / 7).max(1);
        let edge = if right { w - span } else { 0 };
        let rect = |c: &mut Canvas, x: i32, y: i32, width: i32, high: i32, colour| {
            c.fill_rect((edge + x).max(0) as u32, y.max(top) as u32, (edge + (x + width).min(span)).max(0) as u32, (y + high).min(bottom).max(0) as u32, colour);
        };
        for y in top..bottom {
            let z = (y - top) as f32 / height as f32;
            let colour = if z < 0.72 {
                mix((17, 13, 37), haze, (z / 0.72).powi(2))
            } else {
                mix(mix((18, 15, 41), tint, 0.12), GROUND, (z - 0.72) / 0.26)
            };
            rect(c, 0, y, span, 1, colour);
        }
        for _ in 0..120 {
            let (x, y) = (pick(span), top + pick(height / 2));
            rect(c, x, y, px(1), px(1), mix((43, 37, 81), theme::TEXT, pick(70) as f32 / 100.0));
        }
        if !right {
            let radius = px(61).min(span * 3 / 10);
            let center = (span * 2 / 5).min(px(156));
            // A soft aureole behind the striped disc.
            let cy = (top + height * 37 / 100) as f32;
            for i in (1..=10).rev() {
                let r = radius as f32 * (1.0 + i as f32 * 0.10);
                let x = center as f32;
                c.round_rect((x - r, cy - r, x + r, cy + r), r, tint, tint, 0.022, None);
            }
            for dy in -radius..radius {
                let t = (dy + radius) as f32 / (2 * radius) as f32;
                let half = ((radius * radius - dy * dy) as f32).sqrt().round() as i32;
                if t < 0.46 || (dy + radius) % px(9) >= (t * t * px(7) as f32) as i32 {
                    rect(c, center - half, top + height * 37 / 100 + dy, 2 * half, 1, mix((255, 195, 142), (254, 65, 153), t));
                }
            }
        }
        // Distant silhouettes, lit towers and a low waterfront.
        for (depth, base, rise, breadth) in [(0, 55, 114, 17), (1, 95, 138, 36), (2, 12, 63, 24)] {
            let mut x = -px(8);
            while x < span {
                let width = px(breadth + pick(breadth));
                let spire = if right && depth == 1 && x < span - px(60) && x + width >= span - px(60) { 170 } else { 0 };
                let tall = px(base + pick(rise) + spire);
                let roof = horizon - tall;
                let wall = mix((13, 10, 30), haze, [0.46, 0.13, 0.02][depth]);
                let light = mix(tint, theme::WHITE, pick(45) as f32 / 100.0);
                rect(c, x, roof, width, tall, wall);
                rect(c, x, roof, width / 3, tall, mix(wall, GROUND, 0.45));
                if depth == 1 {
                    rect(c, x + width / 4, roof - px(9), width / 2, px(9), wall);
                    if spire > 0 {
                        for n in 1..=3 {
                            rect(c, x + px(n * 3), roof - px(n * 7), width - px(n * 6), px(7), wall);
                            rect(c, x + px(n * 3), roof - px(n * 7), width - px(n * 6), px(1), light);
                        }
                    }
                    rect(c, x + width / 2, roof - px(31), px(1), px(31), wall);
                    rect(c, x + width / 2, roof - px(32), px(2), px(2), theme::PINK);
                    rect(c, x, roof, width, px(2), light);
                    rect(c, x + width - px(3), roof, px(2), tall, mix(wall, light, 0.63));
                }
                for y in (roof + px(6)..horizon).step_by(px(7) as usize) {
                    for dx in (px(3)..width - px(4)).step_by(px(6) as usize) {
                        if pick(3) == 0 {
                            rect(c, x + dx, y, px(3), px(2), mix(wall, light, pick(65) as f32 / 100.0));
                        }
                    }
                }
                for _ in 0..30 {
                    let dy = pick((bottom - horizon).max(1));
                    let strength = (1.0 - dy as f32 / (bottom - horizon).max(1) as f32) * pick(70) as f32 / 100.0;
                    rect(c, x + pick(width) - px(6), horizon + dy, px(3 + pick(20)), px(1), mix(GROUND, light, strength));
                }
                x += width + pick(px(6));
            }
        }
        let fade = (span / 3).min(px(100));
        let start = if right { edge } else { span - fade };
        let (a, b) = if right { (1.0, 0.05) } else { (0.05, 1.0) };
        c.shade((start as f32, top as f32, (start + fade) as f32, bottom as f32), GROUND, GROUND, a, b);
    }
    for y in [top, bottom] {
        c.shade((0.0, y as f32, w as f32, (y + 1) as f32), theme::PINK, theme::CYAN, 0.36, 0.36);
    }
}

fn branding(c: &mut Canvas, layout: &Layout, show_build: bool) {
    let s = |n: i32| n * layout.scale / 100;
    let mid = layout.menu[1] / 2;
    let x = layout.spots[0][0];
    // The same four tapered wings as the settings menu, sized for the header.
    let u = layout.scale as f32 / 100.0;
    let axis = s(50) as f32;
    for (side, ink) in [(-1.0, theme::PINK), (1.0, theme::CYAN)] {
        for i in 0..22 {
            let d = i as f32;
            let x = axis + side * (3.0 + d) * u;
            let half = (d / 22.0 * std::f32::consts::PI).sin() * 3.5 * u;
            for offset in [-4.0 - d * 0.46, -2.0 + d * 0.21] {
                let y = mid as f32 + offset * u;
                c.shade((x, y - half, x + 1.2 * u, y + half + 0.5), ink, ink, 1.0, 1.0);
            }
        }
    }
    for i in 0..6 {
        let y = mid as f32 + (i as f32 * 4.8 - 8.0) * u;
        c.round_rect((axis - 1.5 * u, y, axis + 2.5 * u, y + 4.0 * u), 1.5 * u, theme::PINK, theme::CYAN, 1.0, None);
    }
    let mut left = s(90);
    for ch in ["D", "A", "R", "N", "E", "R"] {
        left += c.text_mid(left, mid, ch, Face::ui(s(30) as u32, true), theme::WHITE, false) + s(4);
    }
    if !show_build {
        return;
    }
    let face = Face::mono(s(15) as u32, false);
    let build = c.fitted(f1::base::gpu::build_name(), face, x - left - s(44));
    if !build.is_empty() {
        let end = left + s(30) + c.text_width(build, face);
        let badge = ((left + s(10)) as f32, (mid - s(13)) as f32, end as f32, (mid + s(13)) as f32);
        c.round_rect(badge, s(6) as f32, (46, 34, 69), (38, 32, 60), 1.0, None);
        c.text_mid(left + s(20), mid, build, face, (208, 192, 242), false);
    }
}

fn startup_switch(c: &mut Canvas, own: &Window) {
    let s = |n: i32| n * own.layout.scale / 100;
    let [x, y, w, h] = own.layout.spots[0];
    let over = own.over == Some(Spot::Switch);
    let (sw, sh) = (s(58), s(32));
    let (left, top) = (x + w - sw, y + (h - sh) / 2);
    let track = (left as f32, top as f32, (x + w) as f32, (top + sh) as f32);
    let (from, to) = if own.switch { ((126, 100, 250), (58, 207, 243)) } else { ((60, 52, 80), (70, 62, 91)) };
    c.round_rect(track, sh as f32 / 2.0, from, to, 1.0, None);
    if over {
        c.round_rect(track, sh as f32 / 2.0, theme::WHITE, theme::WHITE, 0.9, Some(s(2) as f32));
    }
    let rim = s(4);
    let knob = sh - 2 * rim;
    let at = if own.switch { left + sw - rim - knob } else { left + rim };
    let ball = (at as f32, (top + rim) as f32, (at + knob) as f32, (top + rim + knob) as f32);
    c.round_rect(ball, knob as f32 / 2.0, theme::WHITE, theme::TEXT, 1.0, None);
    let words = tr("launcher.show");
    let face = fitting(c, words, s(18) as u32, false, w - sw - s(14));
    c.text_mid(left - s(14), y + h / 2, words, face, if over { theme::WHITE } else { theme::TEXT }, true);
}

fn draw(c: &mut Canvas, own: &Window) {
    let layout = &own.layout;
    let s = |n: i32| n * layout.scale / 100;
    let px = |n: i32| s(n) as u32;
    let menu = layout.menu;
    if let Some(pixels) = own.backdrop.get() {
        c.fill_bgr(pixels);
    } else {
        backdrop(c, layout);
        let pixels = c.pixels().chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let _ = own.backdrop.set(pixels);
    }
    startup_switch(c, own);
    // The menu, and whatever else lies over the picture of a game.
    for pane in &own.panes {
        c.pane([menu[0], menu[1]], [menu[2], menu[3]], pane.at, pane.size, &pane.texels);
    }
    // Status in the header, between the wordmark and the startup switch.
    let all = jobs();
    let [x, y, wide, high] = layout.line;
    let (said, colour) = match (all.now, &all.said) {
        (Some(Job::Update), _) => match all.percent {
            Some(percent) => (format("launcher.update.getting", &[&percent]), theme::CYAN),
            None => (tr("launcher.update.looking").to_owned(), theme::CYAN),
        },
        (Some(Job::Setup), _) => (tr("launcher.setup.open").to_owned(), theme::CYAN),
        (None, Some((said, good))) => (said.clone(), if *good { theme::MINT } else { theme::CORAL }),
        (None, None) => (String::new(), theme::TEXT),
    };
    branding(c, layout, said.is_empty());
    let line = said.lines().next().unwrap_or_default();
    let face = fitting(c, line, px(16), false, wide);
    let fits = c.fitted(line, face, wide);
    c.text_mid(x, y + high / 2, fits, face, colour, false);
    if let (Some(Job::Update), Some(percent)) = (all.now, all.percent) {
        let [x, y, wide, high] = [x, y + high, wide, s(4)].map(|n| n as f32);
        c.round_rect((x, y, x + wide, y + high), high / 2.0, theme::DIVIDER, theme::DIVIDER, 1.0, None);
        c.round_rect((x, y, x + wide * percent as f32 / 100.0, y + high), high / 2.0, theme::PINK, theme::CYAN, 1.0, None);
    }
    for (&spot, &at) in SPOTS.iter().zip(&layout.spots).skip(1) {
        let (words, rests, here) = match spot {
            Spot::Do(Job::Update) => (tr("launcher.update").to_owned(), all.now.is_some(), false),
            Spot::Do(Job::Setup) => (tr("launcher.setup").to_owned(), all.now == Some(Job::Update), all.here == [true; 3]),
            Spot::Quit => (tr("launcher.quit").to_owned(), false, false),
            _ => (tr("launcher.play").to_owned(), all.now.is_some(), false),
        };
        button(c, own, at, spot, &words, rests, here);
    }
}

/// The largest letters up to `px` with which the words are no wider than `room`.
fn fitting(c: &mut Canvas, words: &str, px: u32, bold: bool, room: i32) -> Face {
    let mut face = Face::ui(px, bold);
    while face.px > px / 2 && c.text_width(words, face) > room {
        face.px -= 1;
    }
    face
}

fn button(c: &mut Canvas, own: &Window, [x, y, w, h]: Box4, spot: Spot, words: &str, rests: bool, here: bool) {
    let s = |n: i32| n * own.layout.scale / 100;
    let over = own.over == Some(spot) && !rests;
    let down = over && own.down == Some(spot);
    let mid = y + h / 2 + if down { s(1) } else { 0 };
    let bounds = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
    let round = s(11) as f32;
    let play = spot == Spot::Play;
    let fill = match (spot, rests, over) {
        (Spot::Play, false, true) => ((157, 244, 255), (194, 167, 255)),
        (Spot::Play, false, false) => ((91, 229, 255), (164, 140, 255)),
        (_, true, _) => ((29, 24, 43), (29, 24, 43)),
        (Spot::Quit, _, true) => ((82, 32, 60), (66, 30, 54)),
        (_, _, true) => ((57, 43, 88), (47, 41, 77)),
        (Spot::Do(Job::Update), _, _) => ((54, 35, 76), (39, 31, 63)),
        (Spot::Quit, _, _) => (theme::BG, theme::BG),
        _ => ((33, 27, 49), (30, 26, 46)),
    };
    c.round_rect(bounds, round, fill.0, fill.1, if down { 0.75 } else { 1.0 }, None);
    let stroke = if over { if spot == Spot::Quit { theme::CORAL } else { theme::WHITE } }
        else if rests { theme::DIVIDER } else if play { (179, 223, 255) }
        else if spot == Spot::Do(Job::Update) { (123, 83, 166) } else { (66, 55, 90) };
    c.round_rect(bounds, round, stroke, stroke, 1.0, Some(s(if over { 2 } else { 1 }).max(1) as f32));

    let colour = if rests { theme::MUTED } else if play { (19, 16, 42) } else if over { theme::WHITE } else { theme::TEXT };
    if spot == Spot::Do(Job::Setup) {
        let label = "NVIDIA  AMD  INTEL";
        let left = x + s(14);
        c.text_mid(left, mid - s(11), label, Face::mono(s(13) as u32, true), if rests { theme::MUTED } else { theme::LABEL }, false);
        let face = fitting(c, words, s(17) as u32, true, w - s(24));
        c.text_mid(left, mid + s(9), words, face, colour, false);
        let (cx, cy) = ((x + w - s(18)) as f32, (mid - s(11)) as f32);
        let u = h as f32 / 56.0;
        let ink = if rests { theme::MUTED } else if here { theme::MINT } else { theme::CYAN };
        let stroke = |c: &mut Canvas, x: f32, y: f32, w: f32, h: f32| {
            c.shade((cx + x * u, cy + y * u, cx + (x + w) * u, cy + (y + h) * u), ink, ink, 1.0, 1.0);
        };
        if !here {
            stroke(c, -1.0, -6.0, 2.0, 8.0);
            stroke(c, -6.0, 5.0, 12.0, 1.5);
        }
        for i in -6i32..=6 {
            let x = i as f32;
            let y = if here { 2.0 - (x + 2.0).abs() } else { 1.5 - x.abs() };
            if here || i.abs() <= 4 {
                stroke(c, x - 0.5, y, 1.0, 2.5);
            }
        }
        return;
    }

    let room = w - s(if play { 94 } else { 20 });
    let face = fitting(c, words, s(if play { 23 } else { 18 }) as u32, spot != Spot::Quit, room);
    let width = c.text_width(words, face);
    let left = x + (w - width) / 2;
    if play {
        let radius = s(10).max(1);
        let tip = left - s(22);
        for dy in -radius..radius {
            let span = 1.6 * (radius as f32 - (dy as f32 + 0.5).abs());
            let (x, y) = ((tip - s(16)) as f32, (mid + dy) as f32);
            c.shade((x, y, x + span, y + 1.0), colour, colour, 1.0, 1.0);
        }
        let key = left + width + s(8);
        let cap = (key as f32, (mid - s(11)) as f32, (key + s(30)) as f32, (mid + s(11)) as f32);
        c.round_rect(cap, s(5) as f32, colour, colour, 0.55, Some(s(1).max(1) as f32));
        c.text_mid(key + s(7), mid, "F5", Face::mono(s(15) as u32, true), colour, false);
    }
    c.text_mid(left - if play { s(10) } else { 0 }, mid, words, face, colour, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_of_it_lies_over_anything_else() {
        for scale in [100, 125, 150, 200, 300] {
            for size in [LEAST, USUAL, [2560, 1300]] {
                let size = size.map(|n| n * scale / 100);
                let layout = Layout::of(size, scale);
                let all: Vec<_> = layout.spots.iter().copied().chain([layout.menu, layout.line]).collect();
                for (i, a) in all.iter().enumerate() {
                    assert!(a[0] >= 0 && a[1] >= 0 && a[2] > 0 && a[3] > 0 && a[0] + a[2] <= size[0] && a[1] + a[3] <= size[1], "{size:?} {scale}: {a:?}");
                    for b in &all[i + 1..] {
                        let apart = a[0] + a[2] <= b[0] || b[0] + b[2] <= a[0] || a[1] + a[3] <= b[1] || b[1] + b[3] <= a[1];
                        assert!(apart, "{size:?} {scale}: {a:?} {b:?}");
                    }
                }
                // The switch is at the top right, and every button is found where it lies.
                let [x, y, w, h] = layout.spots[0];
                assert!(x + w / 2 > size[0] / 2 && y + h < layout.menu[1] && size[0] - (x + w) < 30 * scale / 100);
                for (spot, [x, y, w, h]) in SPOTS.into_iter().zip(layout.spots) {
                    assert_eq!(layout.spot([x + w / 2, y + h / 2]), Some(spot));
                }
            }
        }
    }

    #[test]
    fn controls_fit_when_the_monitor_caps_the_window_below_the_scaled_minimum() {
        for (size, scale) in [([1280, 680], 150), ([1536, 790], 175), ([1920, 980], 200), ([2560, 1370], 300), ([1024, 650], 100)] {
            let layout = Layout::of(size, scale);
            assert!(layout.menu[3] >= 568);
            let mut right = 0;
            for (spot, [x, y, w, h]) in SPOTS.into_iter().zip(layout.spots).skip(1) {
                assert!(x > right && x + w <= size[0], "{size:?} {scale} {spot:?}: {x} follows {right}");
                assert!(y >= layout.line[1] + layout.line[3] && y + h <= size[1]);
                assert_eq!(layout.spot([x + w / 2, y + h / 2]), Some(spot));
                right = x + w;
            }
        }
    }

    #[test]
    fn what_the_installer_says_is_told() {
        assert_eq!(here_of("folders  x\nDARNER-SETUP 101\r\n"), Some([true, false, true]));
        assert_eq!((here_of("DARNER-SETUP 1"), here_of("folders  x")), (None, None));
        assert!(new_ones([true, false, false], [true, false, false]).is_empty());
        let said = new_ones([true, false, false], [true, true, false]);
        assert!(said.contains(FILES[1]) && !said.contains(FILES[0]), "{said}");
    }

    #[test]
    fn what_an_update_says_is_told() {
        let of = |end| said_of(Some(end)).map(|said| said.map(|(said, good, again)| (said.contains("v2027.01.02.01"), good, again)));
        assert_eq!(of("= done|v2027.01.02.01"), Some(Ok((true, true, true))));
        assert_eq!(of("= newest|v2027.01.02.01"), Some(Ok((true, true, false))));
        assert_eq!(of("= ahead|v2027.01.03.01|v2027.01.02.01"), Some(Ok((true, true, false))));
        assert_eq!(of("! the download broke off"), Some(Err("the download broke off".into())));
        assert_eq!((of("= x"), said_of(None).is_none()), (None, true));
    }

    /// The window as it is, in a process of its own: the switch, the menu's keys and the button that plays. With `DARNER_TEST_LAUNCHER=<folder>` the
    /// pictures of it are kept there.
    #[test]
    fn it_is_shown_and_heard() {
        const CHILD: &str = "LAUNCHER_TEST_FOLDER";
        if let Ok(folder) = std::env::var(CHILD) {
            return child(Path::new(&folder));
        }
        let folder = std::env::temp_dir().join(format!("darner-launcher-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut own = Command::new(std::env::current_exe().unwrap());
        own.args(["--exact", "panels::launcher::tests::it_is_shown_and_heard", "--nocapture", "--test-threads=1"]);
        let out = own.env(CHILD, &folder).env(ASKS, "101").env("DARNER_HOME", &folder).env_remove("DARNER_LAUNCHER").output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        let kept = std::fs::read_to_string(folder.join("menu_style.ini")).unwrap_or_default();
        std::fs::remove_dir_all(&folder).unwrap();
        // (The test's own name may stand before it on the line.)
        assert!(out.status.success() && said.lines().any(|line| line.ends_with("DARNER-LAUNCHER play")), "{said}\n{}", String::from_utf8_lossy(&out.stderr));
        assert!(kept.contains("launcher = 0"), "{kept}");
    }

    fn child(folder: &Path) {
        assert!(asked() && on() && std::env::var_os(ASKS).is_none());
        assert_eq!(jobs().here, [true, false, true]);
        // Saves can be taken in and given out here too, and one that waits for the game's start goes on waiting.
        std::fs::create_dir_all(folder.join("import-pending/saves")).unwrap();
        crate::player::looks(folder, folder);
        assert!(crate::player::save_share::share().is_some_and(|share| share == folder.join("Saves")) && folder.join("import-pending/saves").is_dir());
        let file = folder.join("settings.ini");
        crate::settings::load(file.clone());
        crate::rows::begins(0, 0);
        super::super::load(file);
        std::thread::spawn(|| {
            let after = |ms| std::thread::sleep(Duration::from_millis(ms));
            let window = || unsafe { FindWindowW(wide("DarnerLauncher").as_ptr(), std::ptr::null()) } as usize;
            while window() == 0 {
                after(20);
            }
            let window = window();
            let send = |message, wparam, lparam| unsafe { PostMessageW(window as HWND, message, wparam, lparam) };
            let click = |spot| {
                let layout = lock(&WINDOW).as_ref().unwrap().layout;
                let [x, y, w, h] = layout.spots[SPOTS.iter().position(|s| *s == spot).unwrap()];
                let at = ((y + h / 2) << 16 | (x + w / 2)) as isize;
                send(WM_LBUTTONDOWN, 1, at);
                send(WM_LBUTTONUP, 0, at);
            };
            let picture = |name: &str| {
                let Some(to) = std::env::var_os("DARNER_TEST_LAUNCHER") else { return };
                let all = lock(&WINDOW);
                let own = all.as_ref().unwrap();
                let [w, h] = own.layout.size.map(|n| n as u32);
                let mut canvas = Canvas::new(w, h).unwrap();
                draw(&mut canvas, own);
                let texels = canvas.pixels().chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect();
                f1::tests::png(&Path::new(&to).join(name), [w, h], &Pane { at: [0, 0], size: [w, h], texels, passing: false });
            };
            after(1200);
            assert!(f1::menu_open() && !lock(&WINDOW).as_ref().unwrap().panes.is_empty());
            let check_settings = || {
                use super::super::f1::overlay::dmenu::{self, Hit};
                // The menu is repainted asynchronously when the window changes size.
                for _ in 0..100 {
                    let all = lock(&WINDOW);
                    let own = all.as_ref().unwrap();
                    let [_, _, w, h] = own.layout.menu.map(|n| n as u32);
                    if own.panes.iter().any(|p| p.at == [0, 0] && p.size == [w, h])
                        && dmenu::painted_output() == Some((w, h))
                        && dmenu::place_of(Hit::Expert).is_some_and(|[x0, y0, x1, y1]| x1 <= w && dmenu::hit_at(((x0 + x1) / 2, (y0 + y1) / 2)) == Some(Hit::Expert))
                    {
                        return;
                    }
                    drop(all);
                    after(20);
                }
                eprintln!("The settings panel or its expert switch did not follow the launcher size");
                std::process::exit(8);
            };
            check_settings();
            picture("1.png");
            // Back closes the menu in the game; here it is there again.
            for key in [0x1b, b'E' as usize, b'E' as usize] {
                send(WM_KEYDOWN, key, 0);
                after(80);
                send(WM_KEYUP, key, 0);
                after(250);
            }
            assert!(f1::menu_open());
            click(Spot::Switch);
            after(400);
            assert!(!f1::row_is_on(ROW) && jobs().now.is_none());
            picture("2.png");
            // Exercise a short client where the status moves into the header.
            send(WM_SIZE, 0, (680 << 16) | 1280);
            after(600);
            let layout = lock(&WINDOW).as_ref().unwrap().layout;
            assert!(layout.line[1] < layout.menu[1] && layout.menu[3] >= 568);
            check_settings();
            picture("compact.png");
            if std::env::var_os("DARNER_TEST_LAUNCHER").is_some() {
                for (width, height, name) in [(1920, 1080, "wide.png"), (1080, 1050, "tall.png")] {
                    send(WM_SIZE, 0, (height << 16) | width);
                    after(200);
                    check_settings();
                    picture(name);
                }
            }
            // Every page, by a click on its name; and nothing but the settings: no graph, no save, no close.
            if std::env::var_os("DARNER_TEST_LAUNCHER").is_some() {
                use super::super::f1::overlay::dmenu::{self, Hit};
                send(WM_SIZE, 0, (USUAL[1] as isize) << 16 | USUAL[0] as isize);
                after(300);
                let press = |hit: Hit| {
                    let Some([x0, y0, x1, y1]) = dmenu::place_of(hit) else { return false };
                    let menu = lock(&WINDOW).as_ref().unwrap().layout.menu;
                    let at = (menu[1] + (y0 + y1) as i32 / 2) << 16 | (menu[0] + (x0 + x1) as i32 / 2);
                    send(WM_LBUTTONDOWN, 1, at as isize);
                    send(WM_LBUTTONUP, 0, at as isize);
                    after(450);
                    true
                };
                for expert in [false, true] {
                    for page in 0..20 {
                        if !press(Hit::Tab(page)) {
                            break;
                        }
                        picture(&format!("{}{page:02}.png", if expert { "all" } else { "page" }));
                    }
                    press(Hit::Bar(dmenu::BarSpot::Menu(1)));
                    picture(if expert { "all-menu.png" } else { "page-menu.png" });
                    press(Hit::Bar(dmenu::BarSpot::Menu(1)));
                    press(Hit::Search);
                    let key = |key: usize| {
                        send(WM_KEYDOWN, key, 0);
                        after(60);
                        send(WM_KEYUP, key, 0);
                        after(120);
                    };
                    b"SHADOW".iter().for_each(|&letter| key(letter.into()));
                    after(1200);
                    picture(if expert { "all-search.png" } else { "page-search.png" });
                    key(0x1b);
                    if expert {
                        press(Hit::Tab(13));
                        key(0x0d);
                        after(300);
                        picture("bench.png");
                        key(0x1b);
                        // A folder's row with its long path, and a row with a box to type in.
                        press(Hit::Tab(13));
                        (0..6).for_each(|_| key(0x28));
                        after(600);
                        picture("folder.png");
                        press(Hit::Tab(12));
                        (0..3).for_each(|_| key(0x28));
                        key(0x0d);
                        after(800);
                        picture("box.png");
                        key(0x1b);
                    }
                    press(Hit::Expert);
                }
            }
            click(Spot::Play);
            after(5000);
            std::process::exit(7);
        });
        run().unwrap();
    }

    #[test]
    fn it_is_painted() {
        let layout = Layout::of(USUAL, 100);
        let pane = Arc::new(Pane { at: [100, 50], size: [2, 2], texels: vec![0xff00_ff00; 4], passing: false });
        let window = Window { layout, panes: vec![pane], canvas: None, backdrop: Default::default(), over: None, down: None, told: 0, switch: true, pad: 0 };
        let mut c = Canvas::new(USUAL[0] as u32, USUAL[1] as u32).unwrap();
        draw(&mut c, &window);
        assert_eq!(c.pixel(layout.menu[0] as u32 + 101, layout.menu[1] as u32 + 51), (0, 255, 0));
        assert_eq!(c.pixel(300, layout.menu[1] as u32 + 200), GROUND);
        let [x, y, _, h] = layout.spots[4];
        assert_ne!(c.pixel((x + 12) as u32, (y + h / 2) as u32), theme::BG);
    }
}
