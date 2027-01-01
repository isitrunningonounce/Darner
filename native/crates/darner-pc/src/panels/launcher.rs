//! The launcher: a window before the game, with the F1 menu as it is in the game (every row, its search, keys, mouse and pads), a switch "Show launcher
//! on startup", buttons that fetch the makers' files and the latest release, and one that begins the game.
//!
//! `darner.exe` starts this program once more for it ([`ASKS`]), and hears on our standard output what came of it ([`answer`]). Nothing of the engine runs
//! here and no card is opened. The menu is painted as for a game whose picture is the middle of the window ([`super::over`]); what it would do to a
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
use super::f1::overlay::dfont::{Canvas, Face, Rgb, theme};
use super::{Pane, lock};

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
    /// NVIDIA's, AMD's or Intel's files.
    Files(usize),
}

/// The buttons' names, `darner.exe`'s word for each, and what comes with it.
const FILES: [(&str, &str, &str); 3] =
    [("DLSS", "get-dlss", "DLSS + Ray Reconstruction + Frame Generation"), ("FSR", "get-fsr", "FSR + Frame Generation"), ("XeSS", "get-xess", "XeSS + Frame Generation")];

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
            return;
        }
        if let Job::Files(i) = job
            && all.here[i]
        {
            all.said = Some((format("launcher.files.here", &[&FILES[i].2]), true));
            TOLD.fetch_add(1, Relaxed);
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
            (Job::Files(i), exe) => match exe.and_then(|exe| crate::render::fetched_by(&exe, FILES[i].1)) {
                Ok(()) => {
                    jobs().here[i] = true;
                    (format("launcher.files.done", &[&FILES[i].2]), true, false)
                }
                Err(why) => (format("launcher.files.failed", &[&FILES[i].0, &why]), false, false),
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

const SPOTS: [Spot; 7] = [Spot::Switch, Spot::Do(Job::Update), Spot::Do(Job::Files(0)), Spot::Do(Job::Files(1)), Spot::Do(Job::Files(2)), Spot::Quit, Spot::Play];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    size: [i32; 2],
    /// Of 100.
    scale: i32,
    /// The menu's picture.
    menu: Box4,
    /// As [`SPOTS`].
    spots: [Box4; 7],
    /// The line that says what is being fetched, and what came of it.
    line: Box4,
}

/// The window's inside at 100 %: what it begins with, and the least there is room for.
const USUAL: [i32; 2] = [1360, 900];
const LEAST: [i32; 2] = [1080, 700];

impl Layout {
    fn of(size: [i32; 2], scale: i32) -> Layout {
        let s = |n: i32| n * scale / 100;
        let (head, foot, edge, gap) = (s(84), s(104), s(24), s(10));
        let [w, h] = [size[0].max(1), size[1].max(1)];
        let menu = [0, head, w, (h - head - foot).max(1)];
        let (top, high) = (h - foot + s(40), s(48));
        let mut spots = [[0; 4]; 7];
        // The whole of it is the switch: its words too.
        let wide = s(440).min(w / 2);
        spots[0] = [w - edge - wide, s(12), wide, s(60)];
        let mut x = edge;
        for (spot, wide) in spots[1..5].iter_mut().zip([190, 160, 160, 160]) {
            *spot = [x, top, s(wide), high];
            x += s(wide) + gap;
        }
        spots[6] = [w - edge - s(210), top, s(210), high];
        spots[5] = [spots[6][0] - gap - s(110), top, s(110), high];
        Layout { size: [w, h], scale, menu, spots, line: [edge, h - foot + s(8), w - 2 * edge, s(26)] }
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
        *lock(&WINDOW) = Some(Window { layout, panes: Vec::new(), canvas: None, over: None, down: None, told: 0, switch: f1::row_is_on(ROW), pad: !0 });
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
        Spot::Quit => quits(),
        Spot::Play if jobs().now == Some(Job::Update) => {}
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
                    own.layout = Layout::of(size, own.layout.scale);
                    *lock(&MENU) = Some(own.layout.menu);
                    own.canvas = None;
                }
                again();
            }
        }
        WM_DPICHANGED => {
            if let Some(own) = lock(&WINDOW).as_mut() {
                own.layout.scale = ((wparam & 0xffff) as i32 * 100 / 96).clamp(100, 400);
            }
            // SAFETY: Windows hands the place it would have the window at.
            unsafe {
                let to = &*(lparam as *const RECT);
                SetWindowPos(window, std::ptr::null_mut(), to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        WM_GETMINMAXINFO => {
            let scale = lock(&WINDOW).as_ref().map_or(100, |own| own.layout.scale);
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

fn draw(c: &mut Canvas, own: &Window) {
    let layout = &own.layout;
    let s = |n: i32| n * layout.scale / 100;
    let px = |n: i32| s(n) as u32;
    let [w, _] = layout.size;
    let menu = layout.menu;
    c.clear(GROUND);
    c.fill_rect(0, 0, w as u32, menu[1] as u32, theme::BG);
    c.fill_rect(0, (menu[1] + menu[3]) as u32, w as u32, layout.size[1] as u32, theme::BG);
    let edge = menu[1] as f32;
    c.round_rect((0.0, edge - s(2) as f32, w as f32, edge), 0.0, theme::PINK, theme::CYAN, 1.0, None);
    // Who this is.
    let wide = c.text_mid(s(24), s(42), "DARNER", Face::ui(px(34), true), theme::WHITE, false);
    let build = f1::base::gpu::build_name();
    c.text_mid(s(24) + wide + s(16), s(46), build, Face::ui(px(17), false), theme::MUTED, false);
    // The switch, large, and its words.
    let [x, y, wide, high] = layout.spots[0];
    let over = own.over == Some(Spot::Switch);
    let (sw, sh) = (s(92), s(46));
    let (left, top) = ((x + wide - sw) as f32, (y + (high - sh) / 2) as f32);
    let (from, until) = if own.switch { (theme::PINK, theme::CYAN) } else { (theme::BORDER, theme::BORDER) };
    c.round_rect((left, top, left + sw as f32, top + sh as f32), sh as f32 / 2.0, from, until, if over { 1.0 } else { 0.88 }, None);
    let (knob, rim) = ((sh - s(10)) as f32, s(5) as f32);
    let at = if own.switch { left + sw as f32 - rim - knob } else { left + rim };
    c.round_rect((at, top + rim, at + knob, top + rim + knob), knob / 2.0, theme::WHITE, theme::WHITE, 1.0, None);
    let words = tr("launcher.show");
    let face = fitting(c, words, px(20), true, wide - sw - s(16));
    c.text_mid(x + wide - sw - s(16), y + high / 2, words, face, if over { theme::WHITE } else { theme::TEXT }, true);
    // The menu, and whatever else lies over the picture of a game.
    for pane in &own.panes {
        c.pane([menu[0], menu[1]], [menu[2], menu[3]], pane.at, pane.size, &pane.texels);
    }
    // The line over the buttons.
    let all = jobs();
    let [x, y, wide, high] = layout.line;
    let (said, colour) = match (all.now, &all.said) {
        (Some(Job::Update), _) => match all.percent {
            Some(percent) => (format("launcher.update.getting", &[&percent]), theme::CYAN),
            None => (tr("launcher.update.looking").to_owned(), theme::CYAN),
        },
        (Some(Job::Files(i)), _) => (format("launcher.files.getting", &[&FILES[i].2]), theme::CYAN),
        (None, Some((said, good))) => (said.clone(), if *good { theme::MINT } else { theme::CORAL }),
        (None, None) => (String::new(), theme::TEXT),
    };
    let face = Face::ui(px(17), false);
    let line = said.lines().next().unwrap_or_default();
    let fits = c.fitted(line, face, wide).to_owned();
    c.text_mid(x, y + high / 2, &fits, face, colour, false);
    if let (Some(Job::Update), Some(percent)) = (all.now, all.percent) {
        let [x, y, wide, high] = [x, y + high, wide, s(4)].map(|n| n as f32);
        c.round_rect((x, y, x + wide, y + high), high / 2.0, theme::DIVIDER, theme::DIVIDER, 1.0, None);
        c.round_rect((x, y, x + wide * percent as f32 / 100.0, y + high), high / 2.0, theme::PINK, theme::CYAN, 1.0, None);
    }
    for (&spot, &at) in SPOTS.iter().zip(&layout.spots).skip(1) {
        let (words, rests, here) = match spot {
            Spot::Do(Job::Update) => (tr("launcher.update").to_owned(), all.now.is_some(), false),
            Spot::Do(Job::Files(i)) if all.here[i] => (format!("{} \u{2713}", FILES[i].0), false, true),
            Spot::Do(Job::Files(i)) => (format("launcher.files.get", &[&FILES[i].0]), all.now.is_some(), false),
            Spot::Quit => (tr("launcher.quit").to_owned(), false, false),
            _ => (tr("launcher.play").to_owned(), all.now == Some(Job::Update), false),
        };
        button(c, at, &words, spot == Spot::Play, own.over == Some(spot) && !rests, rests, here, layout.scale);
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

#[allow(clippy::too_many_arguments)]
fn button(c: &mut Canvas, [x, y, w, h]: Box4, words: &str, first: bool, over: bool, rests: bool, here: bool, scale: i32) {
    let s = |n: i32| n * scale / 100;
    let all = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
    let round = s(10) as f32;
    let strength = if rests { 0.35 } else { 1.0 };
    if first {
        c.round_rect(all, round, theme::PINK, theme::CYAN, strength * if over { 1.0 } else { 0.9 }, None);
    } else {
        let ground = if over { theme::BORDER } else { theme::ROW_HI };
        c.round_rect(all, round, ground, ground, strength, None);
        c.round_rect(all, round, theme::BORDER, theme::BORDER, 1.0, Some(s(1).max(1) as f32));
    }
    let face = fitting(c, words, s(if first { 24 } else { 18 }) as u32, first, w - s(16));
    let colour = match () {
        () if first => theme::BG,
        () if rests => theme::MUTED,
        () if here => theme::MINT,
        () => theme::TEXT,
    };
    let wide = c.text_width(words, face);
    c.text_mid(x + (w - wide) / 2, y + h / 2, words, face, colour, false);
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
            click(Spot::Do(Job::Files(0)));
            after(400);
            assert!(!f1::row_is_on(ROW) && jobs().said.as_ref().is_some_and(|(_, good)| *good) && jobs().now.is_none());
            picture("2.png");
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
        let window = Window { layout, panes: vec![pane], canvas: None, over: None, down: None, told: 0, switch: true, pad: 0 };
        let mut c = Canvas::new(USUAL[0] as u32, USUAL[1] as u32).unwrap();
        draw(&mut c, &window);
        assert_eq!(c.pixel(101, layout.menu[1] as u32 + 51), (0, 255, 0));
        assert_eq!(c.pixel(300, layout.menu[1] as u32 + 200), GROUND);
        let [x, y, _, h] = layout.spots[6];
        assert_ne!(c.pixel((x + 12) as u32, (y + h / 2) as u32), theme::BG);
    }
}
