//! The game's window (docs/PC_SYSTEM.md, "The window"): an ordinary one, or one that covers the screen it is on.
//!
//! The engine makes one window as it starts and asks Windows for its messages once a frame, on the same thread; its own procedure only hands them
//! on to Windows. So the window is made here, in the way the player wants it, and what comes for it is looked at here first: a wish to close it
//! ends the game, Alt+Enter changes its way, keys and the mouse are the input side's, and the rest is Windows'.
use std::ffi::c_void;
use std::sync::atomic::Ordering::{Acquire, Release};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MONITORINFOEXW, MonitorFromRect, MonitorFromWindow,
};
use windows_sys::Win32::UI::Input::Ime::{
    CFS_POINT, COMPOSITIONFORM, GCS_RESULTSTR, IACE_DEFAULT, ImmAssociateContextEx, ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCompositionWindow,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC_EX, MapVirtualKeyW, VK_F10};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::imports::Ours;
use super::tasks::lock;

/// What the input side does with a message; an answer: it was for it, and nobody else sees it.
pub type Messages = fn(window: *mut c_void, message: u32, wparam: usize, lparam: isize) -> Option<isize>;
static MESSAGES: OnceLock<Messages> = OnceLock::new();

/// The game's window, once there is one.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// It is to cover the screen when it comes.
static BEGINS_WHOLE: AtomicBool = AtomicBool::new(true);
/// It covers its screen; which that is, and where that lay when the window was put over it.
static WHOLE: AtomicBool = AtomicBool::new(false);
static SCREEN: Mutex<(isize, [i32; 4])> = Mutex::new((0, [0; 4]));
/// The size of the pictures it shows: width, height.
static PICTURE: AtomicU64 = AtomicU64::new(0);
/// Where it was as an ordinary window.
static BEFORE: Mutex<Option<RECT>> = Mutex::new(None);

const ORDINARY: u32 = WS_OVERLAPPEDWINDOW;
const BARE: u32 = WS_POPUP;

pub(super) fn imports() -> Vec<Ours> {
    const WINDOWS: &str = "ext-ms-win-rtcore-ntuser-window-ansi-l1-1-0.dll";
    vec![
        (WINDOWS, "CreateWindowExA", create as *const () as usize),
        (WINDOWS, "DefWindowProcA", procedure as *const () as usize),
        ("ext-ms-win-rtcore-ntuser-window-l1-1-0.dll", "ShowWindow", show as *const () as usize),
    ]
}

/// Who gets the messages for keys and the mouse. Before the game runs.
pub(super) fn tell(messages: Messages) {
    let _ = MESSAGES.set(messages);
}

/// What the engine calls once a frame to say that its first thread goes on. When nobody has for half a minute, another thread of its own ends the game.
static GOES_ON: OnceLock<extern "C" fn()> = OnceLock::new();

/// # Safety
/// `base` is where the build all of this is for is mapped.
pub(super) unsafe fn watched(base: usize) {
    const SAYS_SO: usize = 0x221_59F0;
    // SAFETY: a function of the engine's without arguments, by contract.
    let _ = GOES_ON.set(unsafe { std::mem::transmute::<usize, extern "C" fn()>(base + SAYS_SO) });
}

fn ours() -> Option<HWND> {
    let window = WINDOW.load(Acquire);
    (window != 0).then_some(window as HWND)
}

// ---- Where it stands ---------------------------------------------------------------------------------------------------------------------

/// Whether it is to cover the screen or to be an ordinary one: when it comes, or from now on. (The player's setting.)
pub(crate) fn covers(whole: bool) {
    BEGINS_WHOLE.store(whole, Release);
    if let Some(window) = ours() {
        // (Its own thread changes it.)
        // SAFETY: a message for the game's window, without anything that would have to live until it comes.
        unsafe { PostMessageA(window, COVERS, 0, 0) };
    }
}

/// A message of ours: it is to be as [`covers`] says.
const COVERS: u32 = WM_APP + 0x850;

/// Text is typed into a panel from now on, or no longer: only then does the player's input method (Chinese, Japanese, Korean) get the keys.
pub(crate) fn takes_text(does: bool) {
    if let Some(window) = ours() {
        // (Its own thread changes it.)
        // SAFETY: as in [`covers`].
        unsafe { PostMessageA(window, TAKES_TEXT, does.into(), 0) };
    }
}

/// A message of ours: as [`takes_text`] says.
const TAKES_TEXT: u32 = WM_APP + 0x851;

/// Gives a window of this thread the input method or takes it away. With it every letter comes as "in the making" and not as its key, and its list
/// of words opens over the game.
fn input_method(window: HWND, on: bool) {
    // SAFETY: a window of this thread, and what Windows has for it, which is let go again.
    unsafe {
        ImmAssociateContextEx(window, std::ptr::null_mut(), if on { IACE_DEFAULT } else { 0 });
        let context = ImmGetContext(window);
        if on && !context.is_null() {
            // (What is being written stands in the picture and not in its corner.)
            let mut inside = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(window, &mut inside);
            let at = POINT { x: inside.right / 3, y: inside.bottom / 8 };
            ImmSetCompositionWindow(context, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: at, rcArea: inside });
        }
        if !context.is_null() {
            ImmReleaseContext(window, context);
        }
    }
}

/// The words the input method has finished. (Asked for as they are: the window's own letters are those of one language.)
fn finished(window: HWND) -> Option<String> {
    // SAFETY: as in [`input_method`]; the letters go into a buffer of the size that is told.
    unsafe {
        let context = ImmGetContext(window);
        if context.is_null() {
            return None;
        }
        let bytes = ImmGetCompositionStringW(context, GCS_RESULTSTR, std::ptr::null_mut(), 0).clamp(0, 4096) as u32;
        let mut letters = vec![0u16; bytes as usize / 2];
        let got = ImmGetCompositionStringW(context, GCS_RESULTSTR, letters.as_mut_ptr().cast(), letters.len() as u32 * 2);
        ImmReleaseContext(window, context);
        letters.truncate(got.max(0) as usize / 2);
        Some(String::from_utf16_lossy(&letters)).filter(|text| !text.is_empty())
    }
}

/// Presses a key and lets it go, the way Windows tells the window of it. (For scenes.)
pub(crate) fn press(vk: u8) {
    const GONE_UP: isize = 0b11 << 30;
    let Some(window) = ours() else { return };
    // SAFETY: a plain question, and messages for the game's window.
    unsafe {
        let scan = MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC_EX);
        // (Asked for a key the number pad has as well, it answers with the number pad's.)
        let extended = scan >> 8 != 0 || matches!(vk, 0x21..=0x28 | 0x2d | 0x2e);
        let key = 1 | (scan as isize & 0xff) << 16 | isize::from(extended) << 24;
        // (F10 is one of the system's keys, as those are that go down with Alt.)
        let (down, up) = if vk == VK_F10 as u8 { (WM_SYSKEYDOWN, WM_SYSKEYUP) } else { (WM_KEYDOWN, WM_KEYUP) };
        PostMessageA(window, down, vk.into(), key);
        PostMessageA(window, up, vk.into(), key | GONE_UP);
    }
}

fn size(r: &RECT) -> [i32; 2] {
    [r.right - r.left, r.bottom - r.top]
}

/// `[width, height]` made smaller to lie in `room`, its shape kept.
fn within(size: [i32; 2], room: [i32; 2]) -> [i32; 2] {
    let [w, h] = size.map(|n| i64::from(n.max(1)));
    let [across, down] = room.map(|n| i64::from(n.max(1)));
    if w <= across && h <= down {
        return size;
    }
    let made = if w * down > h * across { [across, h * across / w] } else { [w * down / h, down] };
    made.map(|n| n.max(1) as i32)
}

/// Where an ordinary window stands whose inside is as large as the pictures, or as large as `work` (what the taskbar leaves of the screen) has
/// room for: in the middle. `frame`: what its edges and its title take.
fn place(picture: [i32; 2], work: &RECT, frame: [i32; 2]) -> RECT {
    let room = size(work);
    let inside = within(picture, [room[0] - frame[0], room[1] - frame[1]]);
    let [w, h] = [inside[0] + frame[0], inside[1] + frame[1]];
    let (left, top) = (work.left + (room[0] - w) / 2, work.top + (room[1] - h) / 2);
    RECT { left, top, right: left + w, bottom: top + h }
}

/// The place `to` that somebody pulls the window to by its `edge` (`WMSZ_`), with the inside in the shape of the pictures: black beside them is
/// for nobody, and Streamline makes no pictures where there is some.
fn in_shape(to: &RECT, edge: u32, picture: [i32; 2], frame: [i32; 2]) -> RECT {
    let [w, h] = picture.map(|n| i64::from(n.max(1)));
    let [across, down] = [size(to)[0] - frame[0], size(to)[1] - frame[1]].map(|n| i64::from(n.max(1)));
    // (An edge says one of the two; a corner takes the larger one.)
    let by_width = match edge {
        WMSZ_LEFT | WMSZ_RIGHT => true,
        WMSZ_TOP | WMSZ_BOTTOM => false,
        _ => across * h >= down * w,
    };
    let [across, down] = if by_width { [across, (across * h / w).max(1)] } else { [(down * w / h).max(1), down] };
    let [across, down] = [across as i32 + frame[0], down as i32 + frame[1]];
    let mut r = *to;
    match edge {
        WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT => r.left = r.right - across,
        _ => r.right = r.left + across,
    }
    match edge {
        WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT => r.top = r.bottom - down,
        _ => r.bottom = r.top + down,
    }
    r
}

/// What the edges and the title of the window take, as it is now.
fn frame_of(window: HWND) -> Option<[i32; 2]> {
    let nothing = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let (mut all, mut inside) = (nothing, nothing);
    // SAFETY: plain questions about the game's window.
    let known = unsafe { GetWindowRect(window, &mut all) != 0 && GetClientRect(window, &mut inside) != 0 };
    known.then(|| [size(&all)[0] - size(&inside)[0], size(&all)[1] - size(&inside)[1]])
}

/// A screen: all of it, and what the taskbar leaves of it (`None` if Windows has none to report).
fn screen(of: HWND, otherwise: u32) -> Option<(HMONITOR, RECT, RECT)> {
    // SAFETY: plain questions; the answer goes into a structure that says its size.
    unsafe {
        let monitor = MonitorFromWindow(of, otherwise);
        if monitor.is_null() {
            return None;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        (GetMonitorInfoW(monitor, &mut info) != 0).then_some((monitor, info.rcMonitor, info.rcWork))
    }
}

/// The screen it opens on, and what the taskbar leaves of that.
fn begins_on() -> (RECT, RECT) {
    super::screens::first().map_or_else(
        || {
            screen(std::ptr::null_mut(), MONITOR_DEFAULTTOPRIMARY)
                .map_or_else(|| { let z = RECT { left: 0, top: 0, right: 0, bottom: 0 }; (z, z) }, |s| (s.1, s.2))
        },
        |s| (s.all, s.free),
    )
}

fn picture() -> [i32; 2] {
    let packed = PICTURE.load(Acquire);
    [(packed >> 32) as i32, packed as u32 as i32]
}

fn ordinary_place(of: HWND) -> RECT {
    let mut frame = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: a plain question.
    unsafe { AdjustWindowRectEx(&mut frame, ORDINARY, 0, 0) };
    let free = if of.is_null() { None } else { screen(of, MONITOR_DEFAULTTOPRIMARY).map(|s| s.2) }.unwrap_or_else(|| begins_on().1);
    place(picture(), &free, size(&frame))
}

fn move_to(window: HWND, r: &RECT, more: SET_WINDOW_POS_FLAGS) {
    let [w, h] = size(r);
    // SAFETY: the game's window, on its thread or asked of it.
    unsafe { SetWindowPos(window, std::ptr::null_mut(), r.left, r.top, w, h, SWP_NOZORDER | SWP_NOOWNERZORDER | more) };
}

/// The screen it is on, and where that lies.
fn its_screen(window: HWND) -> Option<(isize, [i32; 4])> {
    let (monitor, r, _) = screen(window, MONITOR_DEFAULTTONEAREST)?;
    Some((monitor as isize, [r.left, r.top, r.right, r.bottom]))
}

/// Lets it cover the screen it is on. Keeps the last known screen if Windows reports none.
fn cover(window: HWND, more: SET_WINDOW_POS_FLAGS) {
    let Some(on) = its_screen(window) else { return };
    // (Before it moves: that brings messages which ask for it.)
    *lock(&SCREEN) = on;
    let [left, top, right, bottom] = on.1;
    move_to(window, &RECT { left, top, right, bottom }, more);
}

/// The highest rate the screen called `name` (as Windows gives it) has at `[w, h]`, 0 if it names none.
fn most_hertz(name: &[u16; 32], [w, h]: [u32; 2]) -> u32 {
    // SAFETY: plain questions about a name that ends in a zero, one mode after another until there is none.
    let modes = (0..).map_while(|at| unsafe {
        let mut mode: DEVMODEW = std::mem::zeroed();
        mode.dmSize = size_of::<DEVMODEW>() as u16;
        (EnumDisplaySettingsW(name.as_ptr(), at, &mut mode) != 0).then_some(mode)
    });
    modes.filter(|m| [m.dmPelsWidth, m.dmPelsHeight] == [w, h]).map(|m| m.dmDisplayFrequency).max().unwrap_or(0)
}

/// What the log says of a screen that runs slower than it can. (59 and 60 are one rate to Windows. A screen left at 120 Hz, and at 60 after a while, held
/// all pictures at half of that, generated ones too; at its own 165 it was gone, and nothing in our menu had changed it.)
fn below_its_rate(now: u32, most: u32) -> Option<String> {
    (now > 1 && most > now + 1).then(|| format!("window: this screen runs at {now} Hz and has {most} Hz at this size: Windows' settings, System, Display, Advanced display"))
}

/// The screen the window is on, as Windows calls it; empty before there is one.
static SCREEN_NAME: Mutex<String> = Mutex::new(String::new());

/// [`SCREEN_NAME`].
pub(crate) fn screen_name() -> String {
    lock(&SCREEN_NAME).clone()
}

/// Says in the log which screen the window is on and how that runs, if it is not as was said last.
fn says_screen(window: HWND) {
    static SAID: Mutex<String> = Mutex::new(String::new());
    // SAFETY: plain questions; the answers go into structures that say their size.
    let (known, mode, at, screens) = unsafe {
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let known = GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), (&raw mut info).cast()) != 0;
        let mut mode: DEVMODEW = std::mem::zeroed();
        mode.dmSize = size_of::<DEVMODEW>() as u16;
        let known = known && EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0;
        let mut at = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(window, &mut at);
        (known.then_some(info), mode, at, GetSystemMetrics(SM_CMONITORS))
    };
    let Some(info) = known else { return };
    crate::render::frames::screen_shows(mode.dmDisplayFrequency);
    /// (Windows' own name for it.)
    const MAIN: u32 = 1;
    let name = String::from_utf16_lossy(&info.szDevice).trim_end_matches('\0').to_owned();
    lock(&SCREEN_NAME).clone_from(&name);
    let ([w, h], r) = (size(&at), info.monitorInfo.rcMonitor);
    let line = format!(
        "window: {w}x{h} at {},{} on the screen {name}{}: {}x{} at {},{}, {} Hz, {} bits; screens: {screens}",
        at.left, at.top,
        if info.monitorInfo.dwFlags & MAIN != 0 { " (the main one)" } else { "" },
        mode.dmPelsWidth, mode.dmPelsHeight, r.left, r.top, mode.dmDisplayFrequency, mode.dmBitsPerPel
    );
    let mut said = lock(&SAID);
    if *said != line {
        tracing::info!("{line}");
        if let Some(slow) = below_its_rate(mode.dmDisplayFrequency, most_hertz(&info.szDevice, [mode.dmPelsWidth, mode.dmPelsHeight])) {
            tracing::warn!("{slow}");
        }
        *said = line;
    }
}

/// (Nothing can be done about where it stands then: Windows brings it back as it was.)
fn is_small(window: HWND) -> bool {
    // SAFETY: a plain question.
    unsafe { IsIconic(window) != 0 }
}

/// Whether some of a place is on a screen there is.
fn on_a_screen(r: &RECT) -> bool {
    // SAFETY: a plain question.
    unsafe { !MonitorFromRect(r, MONITOR_DEFAULTTONULL).is_null() }
}

/// From the one way to the other. On the window's thread.
fn change(window: HWND, whole: bool) {
    let style = |style: u32| {
        // SAFETY: the game's window, on its own thread.
        unsafe { SetWindowLongPtrA(window, GWL_STYLE, (style | WS_VISIBLE) as isize) };
    };
    WHOLE.store(whole, Release);
    if whole {
        let mut now = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: as above.
        let known = unsafe { IsZoomed(window) == 0 && IsIconic(window) == 0 && GetWindowRect(window, &mut now) != 0 };
        *lock(&BEFORE) = known.then_some(now);
        style(BARE);
        cover(window, SWP_FRAMECHANGED);
    } else {
        // (The screen it was on may have gone since.)
        let before = lock(&BEFORE).take().filter(on_a_screen);
        style(ORDINARY);
        move_to(window, &before.unwrap_or_else(|| ordinary_place(window)), SWP_FRAMECHANGED);
    }
    tracing::info!("window: {}", if whole { "it covers its screen" } else { "an ordinary one" });
    says_screen(window);
}

// ---- What the engine calls ---------------------------------------------------------------------------------------------------------------

/// The engine asks for a window as large as its pictures.
extern "system" fn create(
    more: u32,
    class: *const u8,
    name: *const u8,
    _style: u32,
    _x: i32,
    _y: i32,
    width: i32,
    height: i32,
    _parent: HWND,
    _menu: HMENU,
    instance: *mut c_void,
    _own: *const c_void,
) -> HWND {
    shows(crate::render::meant_for([width as u32, height as u32]));
    let whole = BEGINS_WHOLE.load(Acquire);
    let at = if whole { begins_on().0 } else { ordinary_place(std::ptr::null_mut()) };
    let [w, h] = size(&at);
    let style = if whole { BARE } else { ORDINARY };
    let none = std::ptr::null_mut();
    // SAFETY: the engine's class and name; a window of the thread that asks for it.
    let window = unsafe { CreateWindowExA(more, class, name, style, at.left, at.top, w, h, none, none, instance, std::ptr::null()) };
    if !window.is_null() {
        WHOLE.store(whole, Release);
        if let Some(on) = its_screen(window) {
            *lock(&SCREEN) = on;
        }
        WINDOW.store(window as isize, Release);
        super::comfort::dress(window);
        super::iconed(window);
        input_method(window, false);
        tracing::info!("window: {w}x{h} at {},{} for pictures of {width}x{height}; {}", at.left, at.top, if whole { "it covers its screen" } else { "an ordinary one" });
        says_screen(window);
    }
    window
}

/// (It is shown, and comes to the front, however the engine wishes to show it.)
extern "system" fn show(window: HWND, _how: i32) -> i32 {
    // SAFETY: the engine's window.
    unsafe {
        let was = ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        crate::panels::waiting::over();
        was
    }
}

/// All messages for windows of the engine's.
extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let answer = if ours() == Some(window) { looked_at(window, message, wparam, lparam) } else { None };
    // SAFETY: as Windows gave them.
    answer.unwrap_or_else(|| unsafe { DefWindowProcA(window, message, wparam, lparam) })
}

/// What a message asks for that Windows would not do, or not so.
#[derive(Debug, PartialEq)]
enum Wish {
    End,
    /// Alt+Enter, and what else comes of that key while it is down.
    Change,
    /// It would do harm: Alt or F10 alone, or a click on the title's right or left end, opens a menu and holds the thread until something closes it. The
    /// engine takes a thread that is held for half a minute for a dead one ([`GOES_ON`]).
    Nothing,
}

/// In what comes with a key: it was down already.
const STILL_DOWN: isize = 1 << 30;
/// The key for looking through the eyes of the person played.
const F7: usize = 0x76;
/// The name of a timer.
const HELD: usize = 0x850;

fn wish(message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<Wish> {
    const ALT: isize = 1 << 29;
    const ENTER: usize = 13;
    const SC_SCREENSAVE: u32 = 0xF140;
    /// (Windows' own name for what a click on the taskbar asks for.)
    const WM_POPUPSYSTEMMENU: u32 = 0x0313;
    match message {
        WM_CLOSE | WM_DESTROY => Some(Wish::End),
        WM_SYSCOMMAND => match (wparam & 0xFFF0) as u32 {
            SC_CLOSE => Some(Wish::End),
            SC_KEYMENU | SC_MOUSEMENU | SC_SCREENSAVE | SC_MONITORPOWER => Some(Wish::Nothing),
            _ => None,
        },
        // (Two clicks on the icon close a window; one opens that menu.)
        WM_NCLBUTTONDOWN if wparam as u32 == HTSYSMENU => Some(Wish::Nothing),
        WM_NCRBUTTONDOWN | WM_NCRBUTTONUP | WM_POPUPSYSTEMMENU => Some(Wish::Nothing),
        WM_SYSKEYDOWN if wparam == ENTER && lparam & (ALT | STILL_DOWN) == ALT => Some(Wish::Change),
        WM_SYSKEYDOWN | WM_SYSCHAR if wparam == ENTER && lparam & ALT != 0 => Some(Wish::Nothing),
        _ => None,
    }
}

fn looked_at(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    match wish(message, wparam, lparam) {
        Some(Wish::End) => {
            super::ending::end("the window was closed");
            return Some(0);
        }
        Some(Wish::Change) => {
            let whole = !WHOLE.load(Acquire);
            change(window, whole);
            crate::settings::window_covers(whole);
            return Some(0);
        }
        Some(Wish::Nothing) => return Some(0),
        None => {}
    }
    if message == COVERS {
        let whole = BEGINS_WHOLE.load(Acquire);
        if whole != WHOLE.load(Acquire) {
            change(window, whole);
        }
        return Some(0);
    }
    if message == TAKES_TEXT {
        input_method(window, wparam != 0);
        return Some(0);
    }
    // (Windows then sends the same once more letter by letter, which goes nowhere.)
    if message == WM_IME_COMPOSITION
        && lparam as u32 & GCS_RESULTSTR != 0
        && let Some(text) = finished(window)
    {
        crate::panels::typed(text);
    }
    crate::panels::pointer(window, message, wparam, lparam);
    if crate::panels::message(message, wparam, lparam) {
        return Some(0);
    }
    if message == WM_KEYDOWN && wparam == F7 && lparam & STILL_DOWN == 0 && crate::settings::f7_counts() {
        crate::settings::change_first_person();
    }
    // (The pointer is the other game's while a television shows that, and it has nothing to point at here.)
    if message == WM_SETCURSOR && crate::television::has_the_input() && lparam as u16 == HTCLIENT as u16 {
        // SAFETY: no pointer is one too.
        unsafe { SetCursor(std::ptr::null_mut()) };
        return Some(1);
    }
    if let Some(answer) = MESSAGES.get().and_then(|messages| messages(window, message, wparam, lparam)) {
        return Some(answer);
    }
    let whole = WHOLE.load(Acquire);
    match message {
        // (It lies above the other game while a television shows that: a click is meant for what is on it.)
        WM_MOUSEACTIVATE if crate::television::has_the_input() => return Some(MA_NOACTIVATEANDEAT as LRESULT),
        // (All of it is painted anew with every frame.)
        WM_ERASEBKGND => return Some(1),
        // (Windows' own colours may be others now.)
        WM_SETTINGCHANGE => super::comfort::dress(window),
        WM_DISPLAYCHANGE | WM_DPICHANGED if whole && !is_small(window) => {
            cover(window, SWP_NOACTIVATE);
            says_screen(window);
        }
        WM_DISPLAYCHANGE if !is_small(window) => says_screen(window),
        // SAFETY: Windows sends the place it proposes along.
        WM_DPICHANGED if !whole && lparam != 0 => move_to(window, unsafe { &*(lparam as *const RECT) }, SWP_NOACTIVATE),
        // Somebody moved it to another screen; or it comes back, and its screen is as large as that no longer.
        WM_WINDOWPOSCHANGED if whole && !is_small(window) => {
            let before = *lock(&SCREEN);
            if its_screen(window).is_some_and(|on| on != before) {
                cover(window, SWP_NOACTIVATE);
                says_screen(window);
            }
        }
        WM_SIZING if !whole && lparam != 0 && !crate::render::stretches() && !picture().contains(&0) => {
            let frame = frame_of(window)?;
            // SAFETY: Windows sends the place it proposes along, to be changed.
            let to = unsafe { &mut *(lparam as *mut RECT) };
            *to = in_shape(to, wparam as u32, picture(), frame);
            return Some(1);
        }
        // Windows holds this thread for as long as somebody moves an ordinary window or pulls at its edge. Meanwhile it says that it goes on.
        // SAFETY: plain calls for the game's window, on its own thread.
        WM_ENTERSIZEMOVE => _ = unsafe { SetTimer(window, HELD, 1000, None) },
        WM_EXITSIZEMOVE => {
            // SAFETY: as above.
            unsafe { KillTimer(window, HELD) };
            says_screen(window);
        }
        WM_TIMER if wparam == HELD => {
            GOES_ON.get().inspect(|says| says());
            return Some(0);
        }
        _ => {}
    }
    None
}

// ---- What the renderer asks --------------------------------------------------------------------------------------------------------------

/// The game's window, if there is one yet.
pub(crate) fn handle() -> Option<usize> {
    ours().map(|window| window as usize)
}

/// Whether the game's window is minimized.
pub(crate) fn minimized() -> bool {
    // SAFETY: a plain question about a window.
    ours().is_some_and(|window| unsafe { IsIconic(window) != 0 })
}

pub(crate) fn lives(window: usize) -> bool {
    // SAFETY: Windows takes any number for a window.
    unsafe { IsWindow(window as HWND) != 0 }
}

/// How large it is inside its frame, while it is on the screen.
pub(crate) fn inside() -> Option<[u32; 2]> {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: a plain question about the engine's window.
    let known = unsafe { GetClientRect(ours()?, &mut r) } != 0;
    Some(size(&r).map(|n| n.max(0) as u32)).filter(|size| known && !size.contains(&0))
}

/// It shows pictures of this size from here on.
pub(crate) fn shows([width, height]: [u32; 2]) {
    PICTURE.store(u64::from(width) << 32 | u64::from(height), Release);
}

/// How large the screen is it is on.
pub(crate) fn screens_size() -> Option<[u32; 2]> {
    let size = size(&screen(ours()?, MONITOR_DEFAULTTONEAREST)?.1).map(|n| n.max(0) as u32);
    (!size.contains(&0)).then_some(size)
}

/// Whether pictures of this size are larger than its screen. (Windows then has to make them smaller itself.)
pub(crate) fn larger_than_screen([width, height]: [u32; 2]) -> bool {
    screens_size().is_some_and(|[w, h]| width > w || height > h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn a_screen_below_its_own_rate_is_named() {
        assert!(below_its_rate(60, 165).is_some_and(|t| t.contains("runs at 60 Hz and has 165 Hz")));
        // At its rate, 59.94 beside 60, a rate Windows does not know (0 and 1: "the hardware's own"), and a screen that names no modes.
        for (now, most) in [(165, 165), (59, 60), (0, 165), (1, 165), (60, 0)] {
            assert_eq!(below_its_rate(now, most), None, "{now} of {most}");
        }
        assert_eq!(most_hertz(&[0; 32], [1, 1]), 0, "no screen has one point");
    }

    #[test]
    fn an_ordinary_window_has_room_for_the_picture_or_for_as_much_as_there_is() {
        assert_eq!(within([1280, 720], [2560, 1440]), [1280, 720]);
        assert_eq!(within([3840, 2160], [2560, 1400]), [2488, 1400]);
        assert_eq!(within([3840, 2160], [1000, 1400]), [1000, 562]);
        assert_eq!(within([0, 0], [100, 100]), [0, 0]);
        let at = |r: RECT| [r.left, r.top, r.right, r.bottom];
        // In the middle of what the taskbar leaves; the frame comes on top of the picture.
        assert_eq!(at(place([1280, 720], &rect(0, 0, 2560, 1400), [16, 40])), [632, 320, 1928, 1080]);
        // As large as the screen: smaller, with its shape kept.
        assert_eq!(at(place([2560, 1440], &rect(100, 0, 2660, 1400), [16, 40])), [163, 0, 2596, 1400]);
    }

    #[test]
    fn a_window_pulled_at_an_edge_keeps_the_shape_of_the_picture() {
        let of = |edge, l, t, r, b| {
            let r = in_shape(&rect(l, t, r, b), edge, [2560, 1440], [16, 40]);
            [r.left, r.top, r.right, r.bottom]
        };
        // An edge says one length, the other follows; the other sides stay.
        assert_eq!(of(WMSZ_RIGHT, 100, 100, 1396, 500), [100, 100, 1396, 860]);
        assert_eq!(of(WMSZ_LEFT, 100, 100, 1396, 500), [100, 100, 1396, 860]);
        assert_eq!(of(WMSZ_BOTTOM, 100, 100, 500, 860), [100, 100, 1396, 860]);
        assert_eq!(of(WMSZ_TOP, 100, 100, 500, 860), [100, 100, 1396, 860]);
        // A corner: the larger one, and the corner across stays.
        assert_eq!(of(WMSZ_BOTTOMRIGHT, 100, 100, 1396, 500), [100, 100, 1396, 860]);
        assert_eq!(of(WMSZ_TOPLEFT, 100, 100, 1396, 500), [100, -260, 1396, 500]);
        // Pulled to nothing.
        let r = in_shape(&rect(0, 0, 10, 10), WMSZ_BOTTOMRIGHT, [2560, 1440], [16, 40]);
        assert!(size(&r)[0] > 16 && size(&r)[1] > 40);
    }

    #[test]
    fn a_place_no_screen_shows_is_none_to_go_back_to() {
        let all = screen(std::ptr::null_mut(), MONITOR_DEFAULTTOPRIMARY).unwrap().1;
        assert!(on_a_screen(&rect(all.left + 10, all.top + 10, all.left + 700, all.top + 500)));
        assert!(!on_a_screen(&rect(-30_000, -30_000, -29_000, -29_500)));
    }

    #[test]
    fn a_missing_screen_is_none_instead_of_zero_rects() {
        assert!(screen(std::ptr::null_mut(), MONITOR_DEFAULTTONULL).is_none());
    }

    #[test]
    fn the_input_method_is_there_only_while_text_is_typed() {
        // SAFETY: a window of this thread, never shown, of a kind Windows has itself.
        let window = unsafe {
            let none = std::ptr::null_mut();
            CreateWindowExA(0, c"STATIC".as_ptr().cast(), c"".as_ptr().cast(), WS_POPUP, 0, 0, 640, 360, none, none, none, std::ptr::null())
        };
        assert!(!window.is_null());
        let has = || {
            // SAFETY: as above.
            unsafe {
                let context = ImmGetContext(window);
                !context.is_null() && ImmReleaseContext(window, context) != 0
            }
        };
        let at_first = has();
        input_method(window, false);
        assert!(!has());
        assert_eq!(finished(window), None);
        input_method(window, true);
        // (A session without a desktop may have none to give.)
        assert_eq!(has(), at_first);
        assert_eq!(finished(window), None, "nothing was written");
        // SAFETY: as above.
        unsafe { DestroyWindow(window) };
    }

    #[test]
    fn messages_are_told_apart() {
        const ALT: isize = 1 << 29;
        let of = |message, wparam: u32, lparam| wish(message, wparam as usize, lparam);
        assert_eq!(of(WM_CLOSE, 0, 0), Some(Wish::End));
        // (Windows uses the lowest four bits itself.)
        assert_eq!(of(WM_SYSCOMMAND, SC_CLOSE | 3, 0), Some(Wish::End));
        assert_eq!(of(WM_SYSCOMMAND, SC_KEYMENU, 0), Some(Wish::Nothing));
        assert_eq!(of(WM_SYSCOMMAND, SC_MINIMIZE, 0), None);
        // What holds the thread until a key or a click ends it.
        assert_eq!(of(WM_SYSCOMMAND, SC_MOUSEMENU | 3, 0), Some(Wish::Nothing));
        assert_eq!((of(WM_NCRBUTTONUP, HTCAPTION, 0), of(WM_NCLBUTTONDOWN, HTSYSMENU, 0)), (Some(Wish::Nothing), Some(Wish::Nothing)));
        assert_eq!((of(WM_NCLBUTTONDOWN, HTCAPTION, 0), of(WM_NCLBUTTONDOWN, HTCLOSE, 0)), (None, None));
        assert_eq!(of(WM_SYSKEYDOWN, 13, ALT), Some(Wish::Change));
        assert_eq!(of(WM_SYSKEYDOWN, 13, ALT | 1 << 30), Some(Wish::Nothing));
        assert_eq!(of(WM_SYSCHAR, 13, ALT), Some(Wish::Nothing));
        assert_eq!(of(WM_SYSKEYDOWN, 13, 0), None);
        assert_eq!(of(WM_KEYDOWN, 13, ALT), None);
    }
}
