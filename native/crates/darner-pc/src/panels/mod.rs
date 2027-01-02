//! Panels of ours over the picture (`docs/PC_RENDER.md`, "Panels"): how the game runs (F3, F9: [`overlay`]) and the player's settings (F1, or F10).
//!
//! A thread of its own has them. The settings are Darner's menu ([`f1`]). The thread hears the keys from the window, reads the pads, does what the
//! player wants, and paints a panel anew when something on it has changed. The renderer asks with every picture what lies over it: a look at one number as long as nothing does.
pub(crate) mod awards;
mod awards_glyphs;
pub(crate) mod building;
mod f1;
pub(crate) use f1::base::console;
pub(crate) use f1::{benchmark_goes_on, changed_settings, follow_monitor, menu_says, picture_settings, set_by_rows, small_card};
pub(crate) use f1::base::folders::home as darner_folder;
pub(crate) use f1::base::rig::{on_wine, windows_build};
mod figures;
pub(crate) mod launcher;
mod limits;
mod load;
mod notice;
mod overlay;
/// Has the log say what the card itself does (`overlay/temps.rs`).
pub(crate) use overlay::memory_left;
pub(crate) use overlay::temps::for_the_log as card_in_the_log;
pub(crate) use overlay::memory_line;
mod page;
mod paint;
pub(crate) mod waiting;

/// The sizes of the driver's shader heap there are to choose from, in MiB (512: what the driver has where nothing is set).
pub(crate) const HEAP_SIZES: [u32; 4] = [512, 768, 1024, 2048];

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::*};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use darner_input::{Asked, OwnKey, mnk, own_keys, pad};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, VK_CONTROL, VK_SHIFT};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, HTCLIENT, IDC_ARROW, LoadCursorW, SetCursor, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_SETCURSOR, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::{bug_bundle, render, rows, screenshot, settings};
use crate::achievements::page::{self as awards_page, Go};
use figures::Figures;
use load::Load;
use notice::Notices;
pub(crate) use notice::{Said, brief, brief_said as brief_notice_said, lasting as lasting_notice, lasting_said as lasting_notice_said, made as notice_made, show as notice, show_said as notice_said};
use page::Page;

/// Other programs hold so many GB of the card's memory.
pub(crate) fn others_hold(gigabytes: &str) {
    use f1::i18n;
    lasting_notice(i18n::text("card.others.head"), i18n::format("card.others.text", &[&gigabytes]));
}

/// The game was started without mods, and these loaders of mods are in it all the same: they lie in the folder `native`, where Windows loads them.
pub(crate) fn mods_stay(loaders: &str) {
    use f1::i18n;
    lasting_notice(i18n::text("mods.stay.head"), i18n::format("mods.stay.text", &[&loaders]));
}

/// A panel as it lies over a picture.
pub(crate) struct Pane {
    /// Its upper left corner in the picture.
    pub(crate) at: [u32; 2],
    pub(crate) size: [u32; 2],
    /// Row by row: blue in the lowest byte, green, red, and how much it covers. The colours are multiplied by that.
    pub(crate) texels: Vec<u32>,
    /// It comes by itself and goes again ([`notice`]): nobody wants it in a picture of the game.
    pub(crate) passing: bool,
}

/// What of these lies over the picture in a frame. `taken`: a picture is taken of that one, for a file.
pub(crate) fn in_frame(mut panes: Vec<Arc<Pane>>, taken: bool) -> Vec<Arc<Pane>> {
    panes.retain(|pane| !(taken && pane.passing));
    panes
}

/// The menu is open, or what closed it is still held.
static OPEN: AtomicBool = AtomicBool::new(false);
/// How much there is of the figures: none, how fast the game runs, all.
static FIGURES: AtomicU8 = AtomicU8::new(0);
/// The size of the pictures the panels lie over: width, height.
static PICTURE: AtomicU64 = AtomicU64::new(0);
/// Something lies over them.
static ANY: AtomicBool = AtomicBool::new(false);
static PANES: Mutex<Vec<Arc<Pane>>> = Mutex::new(Vec::new());
static THREAD: OnceLock<Sender<Event>> = OnceLock::new();

/// What the thread hears of.
enum Event {
    /// The menu was opened or closed, there are more or fewer figures, or the picture has another size.
    Changed,
    /// A key went down or up.
    Key { vk: u8, down: bool },
    /// The player's input method has finished these words.
    Text(String),
    /// A pad asks for the menu, or to have it closed.
    Menu,
    /// The window is no longer in front: no key is held any more as far as it hears.
    Away,
    /// The achievements' page is to be looked at again.
    Page,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

fn tell(event: Event) {
    if let Some(thread) = THREAD.get() {
        let _ = thread.send(event);
    }
}

/// Something that a panel shows was turned on or off elsewhere.
pub(crate) fn changed() {
    tell(Event::Changed);
}

/// Begins the thread that has the panels. Without it there are none, and the game runs as well.
pub fn install() {
    let (say, heard) = channel();
    match std::thread::Builder::new().name("pc-panels".into()).spawn(move || Panels::default().run(&heard)) {
        Ok(_) => _ = THREAD.set(say),
        Err(e) => tracing::warn!("panels: there are none: {e}"),
    }
    let begins = std::env::var("DARNER_PERF_OVERLAY").unwrap_or_default();
    let figures = overlay::size_named(&begins);
    FIGURES.store(figures, Relaxed);
    if figures > 0 || rows::limits() || rows::fps_line() || notice::waits() {
        tell(Event::Changed);
    }
}

/// What this PC is, in a line for the log.
pub(crate) fn pc() -> String {
    let mut memory = windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX { dwLength: 64, ..Default::default() };
    // SAFETY: a structure of the size it says.
    unsafe { windows_sys::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut memory) };
    let gib = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    let windows = f1::base::rig::windows_build().map_or("?".into(), |build| build.to_string());
    let (all, free, kept) = (gib(memory.ullTotalPhys), gib(memory.ullAvailPhys), gib(memory.ullTotalPageFile));
    format!("{}; {all:.1} GiB of memory, {free:.1} free, {kept:.1} with the page file; Windows build {windows}", overlay::pc())
}

/// The menu or the achievements' page is open: pads, keys and the mouse are its own.
pub fn open() -> bool {
    OPEN.load(Relaxed) || awards_page::is_open()
}

/// Whether there is anybody to paint panels and to close them again.
pub(crate) fn there_are_any() -> bool {
    THREAD.get().is_some()
}

/// Opens the menu.
pub(crate) fn open_menu() {
    if there_are_any() {
        // (The thread opens it, as for the pad's combination.)
        if !OPEN.load(Relaxed) {
            tell(Event::Menu);
        }
    }
}

/// The achievements' page was opened, or shows something else.
pub(crate) fn page_changed() {
    tell(Event::Page);
}

fn more_figures() {
    FIGURES.store(overlay::next_size(FIGURES.load(Relaxed)), Relaxed);
    tell(Event::Changed);
}

/// What an option of the trainer's did that a key or a pad's buttons asked for, over the picture.
pub(crate) fn trainer_ran(what: &str) {
    brief_notice(what);
}

/// What a key just did, over the picture: at once and for less than two seconds.
pub(crate) fn brief_notice(what: &str) {
    notice::brief(what);
}

/// Does what the player asked with a pad.
pub(crate) fn asked(what: Asked) {
    match what {
        // (Without the thread nobody would close it again.)
        Asked::Menu if THREAD.get().is_some() => tell(Event::Menu),
        Asked::Figures => more_figures(),
        Asked::FirstPerson => settings::change_first_person(),
        Asked::Screenshot => screenshot::take(),
        Asked::Trainer(name) if crate::trainer::action_index(name).is_some() => {
            crate::trainer::action_index(name).into_iter().for_each(|i| trainer_ran(&crate::trainer::rows::run(i)));
        }
        Asked::Menu | Asked::Trainer(_) => tracing::warn!("panels: {what:?} was asked for, which is not here"),
    }
}

/// What lies over a picture of this size.
pub(crate) fn over(size: [u32; 2]) -> Vec<Arc<Pane>> {
    let picture = u64::from(size[0]) << 32 | u64::from(size[1]);
    if PICTURE.load(Relaxed) != picture {
        PICTURE.store(picture, Relaxed);
        tell(Event::Changed);
    }
    if ANY.load(Acquire) { lock(&PANES).clone() } else { Vec::new() }
}

/// The menu reads what the player chose in it. (`settings`: the file they are in, which has been read.)
pub fn load(settings: std::path::PathBuf) {
    f1::load(settings);
}

/// Whether F1 to F4 are ours: a mod may want them for itself. F10 opens the menu either way, and in the menu every key is the menu's.
static PANEL_KEYS: AtomicBool = AtomicBool::new(true);

pub(crate) fn let_panel_keys(on: bool) {
    PANEL_KEYS.store(on, Relaxed);
}

/// Whether F10 opens the menu as F1 does. A program beside the game may have it for something else.
static F10_OPENS: AtomicBool = AtomicBool::new(true);

pub(crate) fn let_f10(on: bool) {
    F10_OPENS.store(on, Relaxed);
}

/// The keys that open the menu now: those of `controls.ini`, F10 when no key at all is set (one must open it), and F10 while
/// F1 to F4 are left to mods.
fn menu_keys() -> Vec<u8> {
    menu_keys_for(own_keys(OwnKey::Menu), PANEL_KEYS.load(Relaxed))
}

/// [`menu_keys`] with the file's keys given: F10 is added when none is set, or while F1 to F4 are left to mods.
fn menu_keys_for(mut keys: Vec<u8>, panel_keys: bool) -> Vec<u8> {
    if (keys.is_empty() || !panel_keys) && !keys.contains(&0x79) {
        keys.push(0x79);
    }
    keys
}

/// Whether F10 opens the menu: the player's choice, or always when `show_menu` has no key at all.
fn f10_opens(no_menu_key: bool, opens: bool) -> bool {
    no_menu_key || opens
}

/// Which of Darner's own keys besides the menu `key` is, with the bindings the caller gives.
fn own_key(key: usize, keys: impl Fn(OwnKey) -> Vec<u8>) -> Option<OwnKey> {
    [OwnKey::Limits, OwnKey::Stats, OwnKey::Fps, OwnKey::Panels]
        .into_iter()
        .find(|&which| keys(which).iter().any(|&vk| usize::from(vk) == key))
}

/// Whether `key` is a character a text box takes: space, letters, digits, the number pad's and the punctuation keys.
fn text_key(key: usize) -> bool {
    u8::try_from(key).is_ok_and(f1::typing_key)
}

/// Which of Darner's own keys besides the menu `key` is, or none while a text box is typing and `key` is text.
fn own_key_for(key: usize, keys: impl Fn(OwnKey) -> Vec<u8>, typing: bool) -> Option<OwnKey> {
    if typing && text_key(key) { None } else { own_key(key, keys) }
}

/// The held keys as the menu's own actions see them: a text box's keys are the box's, not the menu's.
fn keys_for_menu(keys: &[u8], typing: bool) -> Vec<u8> {
    if !typing { return keys.to_vec(); }
    keys.iter().copied().filter(|&vk| !f1::typing_key(vk)).collect()
}

/// Whether F10 does nothing now: F10 is not one of the menu's keys, or the player turned it off. It is swallowed either
/// way so that Windows does not open the window's own menu and the game stands still. While F1 is left to mods F10 opens the menu.
/// A key chosen for another of Darner's own actions is not swallowed (`own`).
fn f10_rests(key: usize, open: bool, panel_keys: bool, opens: bool, bound: bool, own: bool) -> bool {
    key == 0x79 && !open && panel_keys && (!opens || !bound) && !own
}

fn left_alone(key: usize, open: bool, ours: bool) -> bool {
    !ours && !open && (0x70..=0x73).contains(&key)
}

const END: u8 = 0x23;

/// Whether that press is for VIPT: End (not the number pad's), which neither Darner nor either of its keyboard controls uses by itself. Only for who has had
/// VIPT on since the start, and not while the player has the key for something else.
fn for_vipt(key: usize, lparam: isize, seen: bool, taken: impl FnOnce(u8) -> bool) -> bool {
    const EXTENDED: isize = 1 << 24;
    seen && key == END.into() && lparam & EXTENDED != 0 && !taken(END)
}

/// (Of the trainer's hotkeys any with that key counts, whatever is held with it: with Ctrl + End on one of them, End alone stays the player's too.)
fn has_other_use(key: u8) -> bool {
    darner_input::key_is_taken(key) || in_hotkeys(key, (0..crate::trainer::ACTIONS.len()).map(crate::trainer::key))
}

fn in_hotkeys(key: u8, mut hotkeys: impl Iterator<Item = u16>) -> bool {
    hotkeys.any(|hotkey| hotkey & 0xff == u16::from(key))
}

/// Whether [`for_vipt`] would take End.
pub(crate) fn end_is_free() -> bool {
    !has_other_use(END)
}

/// A message for the game's window. True: it was for a panel, and Windows has nothing more to do with it.
pub(crate) fn message(message: u32, wparam: usize, lparam: isize) -> bool {
    const F10: usize = 0x79;
    const STILL_DOWN: isize = 1 << 30;
    const IN_THE_MAKING: usize = 0xE5;
    if THREAD.get().is_none() {
        return false;
    }
    // (The input method has the key: what comes of it is [`typed`]. When it goes up it is an ordinary one.)
    if message == WM_KEYDOWN && wparam == IN_THE_MAKING {
        return open();
    }
    let again = lparam & STILL_DOWN != 0;
    let ctrl = || unsafe { GetKeyState(VK_CONTROL.into()) } < 0;
    let shift = || unsafe { GetKeyState(VK_SHIFT.into()) } < 0;
    let bundle = bundle_chord(wparam, ctrl, again);
    let key = |down| tell(Event::Key { vk: which(wparam, lparam), down });
    // (While the menu waits for a key, any may be it.)
    let ours = !mnk::capturing_rebind();
    let key_message = matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP);
    let typing = key_message && f1::takes_text();
    let configured = if key_message { own_keys(OwnKey::Menu) } else { Vec::new() };
    let no_menu_key = configured.is_empty();
    let menu = if key_message { menu_keys_for(configured, PANEL_KEYS.load(Relaxed)) } else { Vec::new() };
    let is_menu = |key: usize| menu.iter().any(|&vk| usize::from(vk) == key);
    let own = if key_message { own_key_for(wparam, own_keys, typing) } else { None };
    if key_message && left_alone(wparam, open(), PANEL_KEYS.load(Relaxed)) {
        return false;
    }
    // (Windows is not to have it either: F10 opens a window's own menu there, and the game would stand still.)
    if key_message && f10_rests(wparam, open(), PANEL_KEYS.load(Relaxed), f10_opens(no_menu_key, F10_OPENS.load(Relaxed)), is_menu(F10), own.is_some()) {
        return true;
    }
    match message {
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && own == Some(OwnKey::Limits) => {
            if !again {
                rows::turn_limits();
            }
            true
        }
        // (With Alt it closes the window, which is Windows' affair.)
        WM_KEYDOWN if ours && own == Some(OwnKey::Fps) => {
            if !again {
                rows::turn_fps_line();
            }
            true
        }
        WM_KEYDOWN if ours && own.is_none() && !open() && for_vipt(wparam, lparam, render::vipt::seen(), has_other_use) => {
            match shift() {
                _ if again => {}
                false => rows::turn_vipt(),
                true => rows::turn_vipt_split(),
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && own == Some(OwnKey::Panels) => {
            if !again {
                more_figures();
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && own == Some(OwnKey::Stats) => {
            if !again {
                FIGURES.store(overlay::shown_or_not(FIGURES.load(Relaxed)), Relaxed);
                tell(Event::Changed);
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && bundle.is_some() => {
            if bundle == Some(Chord::Pressed) {
                bug_bundle::take();
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && screenshot::is_key(wparam) => {
            if !again {
                screenshot::take();
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if open() || is_menu(wparam) => {
            if !again {
                f1::textbox::window_has_a_key();
                key(true);
            }
            true
        }
        WM_KEYUP if own == Some(OwnKey::Fps) => {
            key(false);
            true
        }
        WM_KEYUP | WM_SYSKEYUP if open() || is_menu(wparam) || matches!(own, Some(OwnKey::Limits | OwnKey::Stats | OwnKey::Panels)) => {
            key(false);
            true
        }
        WM_CHAR | WM_SYSCHAR => open(),
        // (The game has its cursor hidden. The low half says what part of the window the mouse is over.)
        WM_SETCURSOR if open() && lparam as u16 == HTCLIENT as u16 => {
            // SAFETY: Windows' own arrow, on the window's thread.
            unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_ARROW)) };
            true
        }
        WM_KILLFOCUS => {
            tell(Event::Away);
            false
        }
        _ => false,
    }
}

#[derive(Debug, PartialEq)]
enum Chord {
    Pressed,
    Held,
}

fn bundle_chord(vk: usize, ctrl: impl FnOnce() -> bool, again: bool) -> Option<Chord> {
    const F12: usize = 0x7B;
    (vk == F12 && ctrl()).then_some(if again { Chord::Held } else { Chord::Pressed })
}

/// Words the player's input method has finished, for the box that takes text.
pub(crate) fn typed(text: String) {
    if open() {
        tell(Event::Text(text));
    }
}

/// The mouse over the game's window: its clicks and its wheel are the menu's while that is open.
pub(crate) fn pointer(window: HWND, message: u32, wparam: usize, lparam: isize) {
    if !open() {
        return;
    }
    use f1::base::mouse;
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let at = (i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16));
            let mut inside = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            // SAFETY: a plain question about the window whose message this is.
            if unsafe { GetClientRect(window, &mut inside) } != 0 {
                mouse::clicked((at, (inside.right, inside.bottom)));
            }
        }
        WM_MOUSEWHEEL => mouse::wheel(i32::from((wparam >> 16) as u16 as i16)),
        _ => {}
    }
}

/// The key that went down: of those there are two of, which one.
fn which(wparam: usize, lparam: isize) -> u8 {
    const EXTENDED: isize = 1 << 24;
    const SHIFT: usize = 0x10;
    const CONTROL: usize = 0x11;
    const ALT: usize = 0x12;
    let right = lparam & EXTENDED != 0;
    match wparam {
        // SAFETY: a plain question.
        SHIFT => match unsafe { MapVirtualKeyW((lparam >> 16 & 0xff) as u32, MAPVK_VSC_TO_VK_EX) } {
            0xa1 => 0xa1,
            _ => 0xa0,
        },
        CONTROL => 0xa2 + u8::from(right),
        ALT => 0xa4 + u8::from(right),
        other => other as u8,
    }
}

/// What the menu is asked by the keys that are held, as Darner has them.
fn wanted(keys: &[u8]) -> u32 {
    wanted_with(&menu_keys(), keys)
}

fn wanted_with(menu: &[u8], keys: &[u8]) -> u32 {
    let of = |&vk: &u8| match vk {
        vk if menu.contains(&vk) => f1::TOGGLE,
        0x26 => f1::UP,
        0x28 => f1::DOWN,
        0x25 => f1::LEFT,
        0x27 => f1::RIGHT,
        0x0d => f1::CONFIRM,
        0x1b => f1::BACK,
        0x21 | b'Q' => f1::PREV_PAGE,
        0x22 | 0x09 | b'E' => f1::NEXT_PAGE,
        b' ' => f1::RESET,
        b'F' => f1::RESET_ALL,
        _ => 0,
    };
    keys.iter().map(of).fold(0, |all, one| all | one)
}

/// ... and by a pad.
fn wanted_of_pad(now: &pad::PadState) -> u32 {
    let held = now.buttons;
    let far = |v: f32, less: u32, more: u32| match v {
        ..=-0.5 => less,
        0.5.. => more,
        _ => 0,
    };
    let of = [
        (pad::UP, f1::UP),
        (pad::DOWN, f1::DOWN),
        (pad::LEFT, f1::LEFT),
        (pad::RIGHT, f1::RIGHT),
        (pad::A, f1::CONFIRM),
        (pad::B, f1::BACK),
        (pad::X, f1::RESET),
        (pad::Y, f1::RESET_ALL),
        (pad::LEFT_SHOULDER, f1::PREV_PAGE),
        (pad::RIGHT_SHOULDER, f1::NEXT_PAGE),
    ];
    let buttons = of.iter().filter(|(button, _)| held & button != 0).fold(0, |all, (_, what)| all | what);
    buttons | far(now.left_y, f1::DOWN, f1::UP) | far(now.left_x, f1::LEFT, f1::RIGHT)
}

/// What a wish for the menu means on the achievements' page.
fn there(what: u32) -> Option<Go> {
    let of = [
        (f1::UP, Go::Up),
        (f1::DOWN, Go::Down),
        (f1::LEFT, Go::PageBefore),
        (f1::RIGHT, Go::PageAfter),
        (f1::CONFIRM, Go::Pin),
        (f1::BACK, Go::Back),
        (f1::PREV_PAGE, Go::TabBefore),
        (f1::NEXT_PAGE, Go::TabAfter),
        (f1::RESET, Go::Order),
    ];
    of.into_iter().find(|&(bit, _)| what & bit != 0).map(|(_, go)| go)
}

/// What the thread has.
#[derive(Default)]
struct Panels {
    /// The keys that are held, and the pad's buttons as they were.
    keys: Vec<u8>,
    pad: u32,
    /// A box in the menu takes text, and the window was told.
    typing: bool,
    /// What the menu was when it was painted last ([`f1::overlay::changed`]).
    menu: u64,
    /// The achievements' page as it was painted last.
    awards: Option<awards::HubView>,
    /// What the pad held there.
    held: u32,
    /// When a direction that is held on a pad counts again on that page.
    again: Option<Instant>,
    /// The figures: how much of them is painted, and when they are painted anew.
    figures: u8,
    load: Option<Load>,
    overlay: overlay::Overlay,
    next: Option<Instant>,
    notices: Notices,
    /// What limits the frames is painted.
    limits: bool,
    /// The frame rate is, while there are no figures.
    rate: Option<overlay::line::Line>,
    /// The panels as they were painted last: the menu, the figures, a notice, what limits the frames, the achievements' page or the frame rate.
    painted: [Option<Arc<Pane>>; 6],
    /// The size of the picture they were painted for.
    picture: [u32; 2],
    /// Where the mouse was over the achievements' page: only a move chooses a row.
    pointed: Option<(u32, u32)>,
    failed: bool,
}

impl Panels {
    /// How often the menu looks at pads and the mouse while it is open, and at pads that might open it.
    const OPEN: Duration = Duration::from_millis(10);
    const CLOSED: Duration = Duration::from_millis(50);
    /// How often there are new figures.
    const FIGURES: Duration = overlay::EVERY;

    fn run(mut self, heard: &Receiver<Event>) {
        loop {
            let look = if open() { Self::OPEN } else { Self::CLOSED };
            let next = self.next.into_iter().chain(self.notices.until()).min();
            let wait = next.map_or(look, |next| next.saturating_duration_since(Instant::now()).min(look));
            let event = heard.recv_timeout(wait);
            let event = match event {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            self.turn(event, Instant::now());
        }
    }

    fn turn(&mut self, event: Option<Event>, now: Instant) {
        let packed = PICTURE.load(Relaxed);
        let picture = [(packed >> 32) as u32, packed as u32];
        let another = std::mem::replace(&mut self.picture, picture) != picture;
        // (In the launcher there are no frames to tell of.)
        let plays = !launcher::on();
        let figures = if plays { FIGURES.load(Relaxed) } else { 0 };
        let asked = matches!(event, Some(Event::Menu));
        let of_page = matches!(event, Some(Event::Page));
        let event_key = match event {
            Some(Event::Key { vk, down: true }) => Some((vk, self.keys.contains(&vk))),
            _ => None,
        };
        match event {
            Some(Event::Key { vk, down }) => {
                self.keys.retain(|&held| held != vk);
                if down {
                    self.keys.push(vk);
                }
            }
            Some(Event::Away) => self.keys.clear(),
            Some(Event::Text(text)) => f1::typed(&text),
            _ => {}
        }
        let limits = plays && rows::limits();
        let rate = plays && figures == 0 && rows::fps_line();
        let another_kind = figures != self.figures || limits != self.limits || rate != self.rate.is_some();
        let figures_due = (figures > 0 || limits || rate) && (another || another_kind || self.next.is_none_or(|next| now >= next));
        if awards_page::is_open() && !OPEN.load(Relaxed) {
            self.ask_awards(event_key, now);
        } else {
            self.ask_menu(asked);
        }
        // (Its pictures come later than the page.)
        let awards = awards_page::shown();
        let awards_changed = awards != self.awards || (awards.is_some() && (another || of_page));
        self.awards = awards;
        let menu = f1::overlay::changed();
        let menu_changed = std::mem::replace(&mut self.menu, menu) != menu || another && open();
        // (Without a picture nobody would see it: it waits.)
        let notice_changed = picture[0] != 0 && (self.notices.turn(now) || another);
        if !menu_changed && !awards_changed && !figures_due && !notice_changed && !another_kind {
            return;
        }
        (self.figures, self.limits) = (figures, limits);
        if rate != self.rate.is_some() {
            (self.rate, self.painted[5]) = (rate.then(Default::default), None);
        }
        if picture[0] == 0 {
            return;
        }
        if menu_changed {
            let began = Instant::now();
            self.painted[0] = f1::overlay::painted((picture[0], picture[1])).map(Arc::new);
            tracing::debug!("panels: the menu is painted in {:.1} ms", began.elapsed().as_secs_f32() * 1000.0);
        }
        if awards_changed {
            self.painted[4] = self.awards.as_ref().and_then(|view| awards::paint(view, picture)).map(Arc::new);
        }
        if notice_changed {
            self.painted[2] = self.notices.page().and_then(|page| self.paint(&page, 1.0, for_notices(OPEN.load(Relaxed)), true));
        }
        if figures == 0 {
            (self.painted[1], self.overlay) = (None, Default::default());
        }
        if !limits {
            self.painted[3] = None;
        }
        if figures < overlay::MEDIUM && !limits {
            self.load = None;
        }
        if figures == 0 && !limits && !rate {
            self.next = None;
        } else if figures_due {
            self.next = Some(now + Self::FIGURES);
            let more = figures >= overlay::MEDIUM;
            let mut numbers = Figures::of_frames(&render::frames::last_minute());
            numbers.shown = render::frames::with_generated();
            numbers.less = render::streamline::less();
            if more || limits {
                self.load.get_or_insert_with(Load::default).fill(&mut numbers, now);
            }
            if let Some(line) = &mut self.rate {
                self.painted[5] = line.pane(numbers.frame, numbers.shown, picture);
            }
            let [place, other] = if settings::panel_left() { [Place::Left, Place::Right] } else { [Place::Right, Place::Left] };
            if figures > 0 {
                // (The plain panel stands in where Darner's cannot be painted.)
                let own = self.overlay.pane(&numbers, figures, picture, now);
                self.painted[1] = own.or_else(|| self.paint(&numbers.page(more), settings::panel_scale(), &[place], false));
            }
            if limits {
                // (In the middle it covers neither health nor money. It makes way for the figures.)
                self.painted[3] = self.paint(&limits::page(&numbers, &limits::Also::now()), settings::panel_scale(), &[Place::Top, other, place], false);
            }
        }
        let panes: Vec<_> = self.painted.iter().rev().flatten().cloned().collect();
        let any = !panes.is_empty();
        *lock(&PANES) = panes;
        ANY.store(any, Release);
    }

    /// The menu gets what is held, and does what comes of it.
    fn ask_menu(&mut self, by_pad: bool) {
        let pads = darner_input::pads_now();
        // (The combination of buttons for it never comes here: `darner_input` hears it, and keeps it from everyone else.)
        let held = wanted(&keys_for_menu(&self.keys, f1::takes_text())) | wanted_of_pad(&pads) | if by_pad { f1::TOGGLE } else { 0 };
        let new = pads.buttons & !self.pad;
        self.pad = pads.buttons;
        if !self.keys.is_empty() || new != 0 || by_pad {
            f1::from_pad(self.keys.is_empty());
        }
        OPEN.store(f1::input_with_state(held, pads.buttons, &self.keys), Relaxed);
        let typing = f1::takes_text();
        if std::mem::replace(&mut self.typing, typing) != typing {
            crate::system::window::takes_text(typing);
        }
    }

    /// The keys and pads on the achievements' page. `key`: one that went down, and whether it was down already.
    fn ask_awards(&mut self, key: Option<(u8, bool)>, now: Instant) {
        const AROUND: u32 = f1::UP | f1::DOWN | f1::LEFT | f1::RIGHT;
        if let Some((vk, again)) = key
            && let Some(what) = there(if vk == 0x08 { f1::BACK } else { wanted(&[vk]) })
            && (!again || wanted(&[vk]) & AROUND != 0)
        {
            awards_page::go(what, false);
        }
        let pads = darner_input::pads_now();
        let held = wanted_of_pad(&pads);
        // (What was held while the page opened was meant for the game.)
        let before = if self.awards.is_none() { held } else { self.held };
        self.held = held;
        self.pad = pads.buttons;
        let mut what = held & !before;
        if what & AROUND != 0 {
            self.again = Some(now + Duration::from_millis(350));
        } else if held & AROUND == 0 {
            self.again = None;
        } else if self.again.is_some_and(|at| now >= at) {
            self.again = Some(now + Duration::from_millis(90));
            what |= held & AROUND;
        }
        if let Some(what) = there(what) {
            awards_page::go(what, true);
        }
        self.point_at_awards();
    }

    /// The mouse on the achievements' page: the row it moves over is chosen, a click pins that or opens a tab, the wheel goes up and down.
    fn point_at_awards(&mut self) {
        use f1::base::mouse;
        let (clicks, notches) = (mouse::take_menu_clicks(), mouse::take_menu_wheel());
        let output = (self.picture[0], self.picture[1]);
        let point = f1::cursor_on(output);
        let moved = std::mem::replace(&mut self.pointed, point) != point;
        // (What came before the page was painted was meant for what lay there then, and a mouse at rest under it chooses nothing.)
        let Some(view) = self.awards.as_ref().filter(|_| awards_page::is_open()) else { return };
        let spot = |at| awards::spot(view, self.picture, at);
        // (The first click that lands on something: the next one was aimed at a page that may be another by now.)
        match clicks.into_iter().filter_map(|(at, size)| f1::client_to_output(at, size, output)).find_map(spot) {
            Some(awards::Spot::Row(row)) => {
                awards_page::go(Go::Row(row), false);
                awards_page::go(Go::Pin, false);
            }
            Some(awards::Spot::Tab(tab)) => awards_page::go(Go::Tab(tab), false),
            None => {
                if moved && let Some(awards::Spot::Row(row)) = point.and_then(spot) {
                    awards_page::go(Go::Row(row), false);
                }
                let step = if notches > 0 { Go::Up } else { Go::Down };
                (0..notches.unsigned_abs().min(8)).for_each(|_| awards_page::go(step, false));
            }
        }
    }

    /// A panel for the picture as it is; `scale`: of the usual size of its text.
    /// `places`: the first of them where it does not cover the figures, or the first. `notice`: it is one, which makes way for the box of F2 too and is not
    /// in a picture the player takes.
    fn paint(&mut self, page: &Page, scale: f32, places: &[Place], notice: bool) -> Option<Arc<Pane>> {
        let [width, height] = self.picture.map(|n| n as f32);
        // Text is a little over a sixtieth of the picture high, and smaller where the panel would not fit.
        let em = (height / 64.0 * scale).min(0.94 * width / page.size[0]).min(0.94 * height / page.size[1]).max(6.0);
        match paint::paint(page, em) {
            Ok((size, texels)) => {
                let figures: Vec<_> = [1, 5, 3].into_iter().take(if notice { 3 } else { 2 }).filter_map(|n| self.painted[n].as_ref()).map(|pane| (pane.at, pane.size)).collect();
                let at = beside(places, self.picture, size, em.round() as u32, &figures);
                Some(Arc::new(Pane { at, size, texels, passing: notice }))
            }
            Err(why) => {
                if !std::mem::replace(&mut self.failed, true) {
                    tracing::warn!("panels: {why}");
                }
                None
            }
        }
    }
}

/// Where a notice may be. The game has its subtitles near the lower edge, in the middle, so none is there but over the game's still picture: the menu is
/// `open`, which would cover the upper edge.
fn for_notices(open: bool) -> &'static [Place] {
    if open { &[Place::Below] } else { &[Place::Top, Place::Right, Place::Left] }
}

/// Where something of this size lies in the picture: at the first of `places` where it covers none of `others` (where each begins, and its size), or
/// at the first.
fn beside(places: &[Place], picture: [u32; 2], size: [u32; 2], margin: u32, others: &[([u32; 2], [u32; 2])]) -> [u32; 2] {
    let free = [0, 1].map(|i| picture[i].saturating_sub(size[i]));
    let at = |place: &Place| match place {
        Place::Below => [free[0] / 2, free[1].saturating_sub(4 * margin)],
        Place::Top => [free[0] / 2, margin.min(free[1])],
        Place::Left => free.map(|n| margin.min(n)),
        Place::Right => [free[0].saturating_sub(margin), margin.min(free[1])],
    };
    let covers = |at: &[u32; 2]| others.iter().any(|(its, much)| (0..2).all(|i| at[i] < its[i] + much[i] && its[i] < at[i] + size[i]));
    places.iter().map(at).find(|at| !covers(at)).unwrap_or_else(|| at(&places[0]))
}

#[derive(Clone, Copy)]
enum Place {
    /// In the middle, near the lower edge.
    Below,
    Left,
    Right,
    /// In the middle, at the upper edge.
    Top,
}

pub(crate) use f1::in_front;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Pane, Place, beside, in_frame};

    #[test]
    fn a_notice_is_not_in_a_picture_that_is_taken() {
        let pane = |n, passing| Arc::new(Pane { at: [n, 0], size: [1, 1], texels: vec![0], passing });
        let left = |taken| in_frame(vec![pane(1, false), pane(2, true), pane(3, false)], taken).iter().map(|p| p.at[0]).collect::<Vec<_>>();
        assert_eq!((left(false), left(true)), (vec![1, 2, 3], vec![1, 3]));
    }

    #[test]
    fn the_box_of_f2_is_in_the_middle_and_makes_way_for_the_figures() {
        let places = [Place::Top, Place::Left, Place::Right];
        let at = |others: &[([u32; 2], [u32; 2])]| beside(&places, [1920, 1080], [600, 200], 20, others);
        assert_eq!(at(&[]), [660, 20]);
        // Figures in a corner leave the middle free; wide ones, or ones in the middle themselves, do not.
        assert_eq!(at(&[([1600, 20], [300, 400])]), [660, 20]);
        assert_eq!(at(&[([1200, 20], [700, 400])]), [20, 20]);
        assert_eq!(at(&[([800, 20], [300, 40])]), [20, 20]);
        assert_eq!(at(&[([20, 20], [700, 400])]), [1300, 20]);
        // One that ends where the other begins does not cover it.
        assert_eq!(at(&[([1260, 20], [600, 400])]), [660, 20]);
        // Room nowhere: where it would be anyhow.
        assert_eq!(at(&[([0, 0], [1920, 1080])]), [660, 20]);
        assert_eq!(beside(&[Place::Below], [1920, 1080], [600, 200], 20, &[]), [660, 800]);
    }

    #[test]
    fn a_notice_covers_no_subtitles() {
        let at = |open, others: &[([u32; 2], [u32; 2])]| beside(super::for_notices(open), [1920, 1080], [400, 70], 17, others);
        // Subtitles take the lower quarter of the picture at the most.
        let boxes = [([1500, 17], [400, 300]), ([700, 17], [500, 300]), ([17, 17], [400, 300])];
        for others in [&boxes[..0], &boxes[..1], &boxes[..2], &boxes[1..]] {
            assert!(at(false, others)[1] + 70 < 810, "{others:?}");
        }
        // The box of F2 in the middle: beside it.
        assert_eq!((at(false, &[]), at(false, &boxes[1..2]), at(false, &boxes[..2])), ([760, 17], [1503, 17], [17, 17]));
        // Over the open menu as before.
        assert_eq!(at(true, &[]), [760, 942]);
    }

    #[test]
    fn the_first_four_keys_can_be_left_to_mods() {
        let free = |open, ours| (0x70..=0x7b).filter(|&key| super::left_alone(key, open, ours)).collect::<Vec<usize>>();
        assert_eq!(free(false, false), [0x70, 0x71, 0x72, 0x73], "F10 opens the menu still");
        assert!(free(false, true).is_empty() && free(true, false).is_empty() && free(true, true).is_empty());
    }

    #[test]
    fn f10_can_rest_as_long_as_f1_opens_the_menu() {
        let rests = |open, panel_keys, opens, bound, own| {
            (0x70..=0x7b).filter(|&key| super::f10_rests(key, open, panel_keys, opens, bound, own)).collect::<Vec<usize>>()
        };
        assert_eq!(rests(false, true, false, true, false), [0x79]);
        assert!(rests(false, false, false, true, false).is_empty(), "with F1 left to mods F10 is the only way in");
        assert_eq!(rests(false, true, true, false, false), [0x79], "not a key of the menu: swallowed, so Windows' own menu stays shut");
        assert!(rests(false, true, true, true, true).is_empty(), "chosen for another of Darner's actions");
        assert!(rests(true, true, false, true, false).is_empty() && rests(false, true, true, true, false).is_empty());
    }

    #[test]
    fn chosen_keys_do_what_the_usual_ones_did() {
        let said = |which| match which {
            OwnKey::Limits => vec![0x78],
            OwnKey::Stats => vec![0x75],
            OwnKey::Fps => vec![0x76],
            OwnKey::Panels => vec![0x77],
            OwnKey::Menu => vec![0x70],
        };
        assert_eq!(
            [0x78, 0x75, 0x76, 0x77, 0x70].map(|key| super::own_key(key, said)),
            [Some(OwnKey::Limits), Some(OwnKey::Stats), Some(OwnKey::Fps), Some(OwnKey::Panels), None]
        );
        assert_eq!(super::wanted_with(&[0x78], &[0x78]), f1::TOGGLE);
        assert_eq!(super::wanted_with(&[0x78], &[0x70]), 0, "F1 is no longer the menu");
        assert_eq!(super::menu_keys_for(vec![], true), vec![0x79], "no key at all: F10 stays the way in");
        assert_eq!(super::menu_keys_for(vec![], false), vec![0x79]);
        assert_eq!(super::menu_keys_for(vec![0x78], true), vec![0x78]);
        assert_eq!(super::menu_keys_for(vec![0x78], false), vec![0x78, 0x79]);
        assert!(super::f10_opens(true, false) && super::f10_opens(false, true) && !super::f10_opens(false, false));
        assert_eq!(super::wanted_with(&[0x78], &[0x26, 0x78]), f1::UP | f1::TOGGLE);
    }

    #[test]
    fn typing_in_a_text_box_keeps_letters_and_numbers_for_the_box() {
        let said = |which| if which == OwnKey::Fps { vec![b'P'] } else { Vec::new() };
        assert_eq!(super::own_key(b'P' as usize, said), Some(OwnKey::Fps));
        assert_eq!(super::own_key_for(b'P' as usize, said, true), None);
        assert_eq!(super::own_key_for(0x71, |_| vec![0x71], true), Some(OwnKey::Limits), "function keys still act");
        assert_eq!(super::wanted_with(&[b'P'], &super::keys_for_menu(&[b'P'], true)), 0);
        assert_eq!(super::wanted_with(&[b'P'], &super::keys_for_menu(&[b'P'], false)), f1::TOGGLE);
        assert_eq!(super::wanted_with(&[b'P'], &super::keys_for_menu(&[b'P', 0x26], true)), f1::UP, "arrows still move");
    }

    use super::*;

    #[test]
    fn keys_and_pads_ask_the_menu() {
        assert_eq!((wanted(&[0x70]), wanted(&[0x26, 0x0d]), wanted(b"W")), (f1::TOGGLE, f1::UP | f1::CONFIRM, 0));
        const RIGHT: isize = 1 << 24;
        assert_eq!([which(0x11, 0), which(0x11, RIGHT), which(0x12, RIGHT), which(b'Q'.into(), RIGHT)], [0xa2, 0xa3, 0xa5, b'Q']);
        // (The left and the right one have places of their own on every keyboard.)
        assert_eq!([which(0x10, 0x2a << 16), which(0x10, 0x36 << 16)], [0xa0, 0xa1]);
        // Without the thread nobody would close it again.
        assert!([0x70, 0x79].iter().all(|&key| !message(WM_KEYDOWN, key, 0)) && !open());
        asked(Asked::Menu);
        assert!(!open());
    }

    #[test]
    fn end_is_for_vipt_unless_something_else_has_it() {
        const RIGHT: isize = 1 << 24;
        let free = |_| false;
        let keys = |seen, lparam| (0..=0xff).filter(|&key| for_vipt(key, lparam, seen, free)).collect::<Vec<usize>>();
        assert_eq!(keys(true, RIGHT), [0x23]);
        assert!(keys(false, RIGHT).is_empty(), "who never had it on has no use for it");
        assert!(keys(true, 0).is_empty(), "1 on the number pad, without its lock");
        assert!(!for_vipt(0x23, RIGHT, true, |_| true), "the player's own choice goes first");
        // A hotkey of the trainer's with Ctrl held is such a choice; one without a key is none.
        let hotkeys = |k: u16| in_hotkeys(END, [0, 0x24, k].into_iter());
        assert!(hotkeys(0x23) && hotkeys(0x23 | crate::trainer::CTRL) && hotkeys(0x23 | crate::trainer::SHIFT) && !hotkeys(0) && !hotkeys(0x24));
        // And it opens or closes nothing of Darner's.
        assert_eq!(wanted(&[0x23]), 0);
        assert!(!left_alone(0x23, false, false) && !screenshot::is_key(0x23));
    }

    #[test]
    fn ctrl_f12_makes_a_bundle_once_and_f12_alone_stays_the_screenshot() {
        const F12: usize = 0x7B;
        assert_eq!(bundle_chord(F12, || true, false), Some(Chord::Pressed));
        assert_eq!(bundle_chord(F12, || true, true), Some(Chord::Held), "held: still ours, and nothing more is made");
        assert_eq!(bundle_chord(F12, || false, false), None);
        assert!(screenshot::is_key(F12));
        assert_eq!(bundle_chord(0x70, || true, false), None);
    }

    #[test]
    fn a_pad_goes_through_the_menu() {
        let of = |buttons, left_x, left_y| wanted_of_pad(&pad::PadState { buttons, left_x, left_y, ..Default::default() });
        assert_eq!([of(pad::A, 0.0, 0.9), of(0, -0.7, 0.3)], [f1::CONFIRM | f1::UP, f1::LEFT]);
    }
}
