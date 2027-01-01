//! A game of the player's own on the game's televisions (docs/PC_SYSTEM.md, "Televisions").
//!
//! It is one they have in Steam, chosen in F1, that runs, a program of its own beside this one: nothing of it comes with Darner, and nothing of it is
//! changed or read. Windows gives us the picture of its window, as it gives it to any program that records one, and it takes the place of the film a
//! television plays ([`picture`]), or of the menu on the screen of a console beside one ([`console`]).
//!
//! While its window is the one in front, keys and mouse are its own by themselves. The pads are too then ([`has_the_input`]), and our window stays
//! above it, or there would be no television to look at.
mod capture;
pub(crate) mod console;
pub(crate) mod copy;
mod picture;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, WAIT_OBJECT_0};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, INPUT as Input, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, MOD_CONTROL, MOD_NOREPEAT, MOUSEEVENTF_MOVE, MOUSEINPUT, RegisterHotKey, SendInput,
    UnregisterHotKey, VK_F24,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, HWND_NOTOPMOST, HWND_TOPMOST, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos, WM_HOTKEY,
};

pub(crate) use picture::{decoded, over, registered};

static WANTED: AtomicBool = AtomicBool::new(false);
/// Its window is in front, and a television shows it.
static INPUT: AtomicBool = AtomicBool::new(false);
/// When a television last took a picture, or would have, in milliseconds of [`clock`]; 0: never.
static LOOKED: AtomicU64 = AtomicU64::new(0);
static WATCHER: OnceLock<std::thread::Thread> = OnceLock::new();
static BEGUN: Mutex<bool> = Mutex::new(false);

/// A television is on for so long after its last picture: between two films there is a moment without one.
const STAYS_ON: u64 = 2_500;
/// So long both sticks are pressed for the pad to change sides.
const PRESSED: Duration = Duration::from_millis(800);
/// And so long for it to close the other game, once they have left it.
const HELD_ON: Duration = Duration::from_millis(3_000);
/// So long the other game may take to come up, and so long its launcher is kept from taking its place then.
const COMES_UP: Duration = Duration::from_secs(90);
const PATIENT: Duration = Duration::from_secs(45);
const SETTLES: Duration = Duration::from_secs(10);
/// So long until its window is brought to the front once more, if something kept it from there.
const AGAIN: Duration = Duration::from_millis(500);
const LOOKS: u32 = 50;
const T: u32 = 0x54;

fn clock() -> u64 {
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    BEGAN.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Whether televisions show it; it changes at once. Nothing runs for it until it is wanted.
pub(crate) fn switch(on: bool) {
    WANTED.store(on, Release);
    // (The launcher has no television in it.)
    if crate::panels::launcher::on() {
        return;
    }
    let mut begun = BEGUN.lock().unwrap_or_else(|e| e.into_inner());
    if on && !*begun {
        *begun = std::thread::Builder::new().name("television".into()).spawn(watch).is_ok();
    }
    if let Some(watcher) = WATCHER.get() {
        watcher.unpark();
    }
}

pub(crate) fn wanted() -> bool {
    WANTED.load(Relaxed)
}

/// The pads are the other game's.
pub(crate) fn has_the_input() -> bool {
    INPUT.load(Relaxed)
}

fn is_on(now: u64, looked: u64) -> bool {
    looked != 0 && now.saturating_sub(looked) < STAYS_ON
}

/// A game shows a new picture all the time. When none comes, Windows was asked for them too early, while the window was being made: it says yes, and
/// never gives one. So it is asked again, sooner at first.
struct Silence {
    since: Instant,
    bears: Duration,
}

impl Silence {
    const FIRST: Duration = Duration::from_millis(1_500);
    const LONGEST: Duration = Duration::from_secs(12);

    fn new(now: Instant) -> Self {
        Self { since: now, bears: Self::FIRST }
    }

    /// Whether to ask again now.
    fn lasts(&mut self, came: bool, now: Instant) -> bool {
        if came {
            *self = Self::new(now);
            return false;
        }
        let long = now.duration_since(self.since) >= self.bears;
        if long {
            *self = Self { since: now, bears: (self.bears * 2).min(Self::LONGEST) };
        }
        long
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asks {
    /// The other game's turn, or this one's again.
    Change,
    /// Still held on, after they left the other one: it is to close.
    Close,
}

/// Both sticks pressed for a while: each thing is asked once for each time.
#[derive(Default)]
struct Sticks {
    since: Option<Instant>,
    changed: bool,
    closed: bool,
}

impl Sticks {
    /// `heard`: one of the two games is in front, with a television on. (That is asked no more once they have changed sides: neither is, for a moment.)
    fn ask(&mut self, pressed: bool, heard: bool, now: Instant) -> Option<Asks> {
        if !pressed || !(heard || self.changed) {
            *self = Self::default();
            return None;
        }
        let long = now.duration_since(*self.since.get_or_insert(now));
        if long >= PRESSED && !std::mem::replace(&mut self.changed, true) {
            return Some(Asks::Change);
        }
        (long >= HELD_ON && !std::mem::replace(&mut self.closed, true)).then_some(Asks::Close)
    }
}

/// The other game was asked for, and is on its way. Steam and its launcher show windows meanwhile, again and again, which would take the pad and the
/// television's place.
struct Starting {
    since: Instant,
    /// Its own window, and since when. (It makes a small one first, and another in its place.)
    there: Option<(Instant, isize)>,
    /// The one of its windows that has been in front: until its newest was, it is brought there, whoever is in front meanwhile or keeps it from that.
    had: Option<isize>,
}

/// What is in front while it starts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Front {
    Ours,
    Its,
    Launchers,
    Others,
}

#[derive(Debug, PartialEq, Eq)]
enum Turn {
    Nothing,
    ToUs,
    ToIt,
}

impl Starting {
    fn new(now: Instant) -> Self {
        Self { since: now, there: None, had: None }
    }

    fn is_over(&self, now: Instant) -> bool {
        now.duration_since(self.since) >= COMES_UP || self.there.is_some_and(|(at, window)| self.had == Some(window) && now.duration_since(at) >= SETTLES)
    }

    /// Whether the pad is nobody's: what its player presses to get on with the other game must not choose something here. Not for ever, should it never come.
    fn holds_the_pad(&self, now: Instant) -> bool {
        self.there.is_some() || now.duration_since(self.since) < PATIENT
    }

    /// Who comes to the front now, and whether our window stays above all others.
    fn turn(&mut self, front: Front, its: Option<isize>, now: Instant) -> (Turn, bool) {
        let there = its.is_some();
        if let Some(window) = its.filter(|&its| self.there.is_none_or(|(_, before)| before != its)) {
            self.there = Some((now, window));
        }
        let first = there && self.had != its;
        if front == Front::Its {
            self.had = its;
        }
        match front {
            Front::Ours if first => (Turn::ToIt, true),
            Front::Ours | Front::Its => (Turn::Nothing, true),
            Front::Launchers if there => (Turn::ToIt, true),
            // (Its window goes for a moment as it takes its size.)
            Front::Launchers if self.there.is_some() => (Turn::Nothing, true),
            Front::Launchers if now.duration_since(self.since) < PATIENT => (Turn::ToUs, true),
            // They have been at it for long: they want something, a password perhaps.
            Front::Launchers | Front::Others => (Turn::Nothing, false),
        }
    }
}

/// Ctrl+T is ours while there is something for it to do, and every other program's otherwise.
struct HotKey(bool);

impl HotKey {
    fn set(&mut self, on: bool) {
        if on != self.0 {
            // SAFETY: a key of this thread's own.
            self.0 = unsafe {
                if on {
                    RegisterHotKey(None, 1, MOD_CONTROL | MOD_NOREPEAT, T).is_ok()
                } else {
                    let _ = UnregisterHotKey(None, 1);
                    false
                }
            };
        }
    }

    fn pressed() -> bool {
        let (mut message, mut any) = (MSG::default(), false);
        // SAFETY: this thread's own messages.
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            any |= message.message == WM_HOTKEY && message.wParam.0 == 1;
        }
        any
    }
}

fn watch() {
    let _ = WATCHER.set(std::thread::current());
    // SAFETY: this thread has used nothing of Windows' yet.
    let _ = unsafe { windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED) };
    let (mut sticks, mut key) = (Sticks::default(), HotKey(false));
    let mut capture: Option<(isize, capture::Capture)> = None;
    let mut refused: Option<Instant> = None;
    let mut silence = Silence::new(Instant::now());
    let mut above = false;
    let mut starting: Option<Starting> = None;
    let mut brought: Option<Instant> = None;
    let (mut its_turn, mut was_on) = (false, false);
    // They left the other game with the press that still lasts.
    let mut left = false;
    loop {
        let ours = crate::system::window::handle().map(|window| HWND(window as _));
        let on = wanted() && is_on(clock(), LOOKED.load(Relaxed));
        if std::mem::replace(&mut was_on, on) != on {
            tracing::info!("television: one is {}{}", if on { "on" } else { "off" }, if console::is_on() { ", a console's" } else { "" });
        }
        let its = if wanted() { copy::window() } else { None };
        // SAFETY: a plain question.
        let front = unsafe { GetForegroundWindow() };
        let (it_is, we_are) = (its.is_some_and(|its| its == front), ours.is_some_and(|ours| ours == front));

        let (mut stays, mut held) = (on && it_is, false);
        if starting.as_ref().is_some_and(|s| !on || s.is_over(Instant::now())) {
            starting = None;
        }
        if let Some(starting) = &mut starting {
            let who = match front {
                _ if we_are => Front::Ours,
                _ if it_is => Front::Its,
                _ if copy::is_a_launchers(front) => Front::Launchers,
                _ => Front::Others,
            };
            let (turn, above) = starting.turn(who, its.map(|its| its.0 as isize), Instant::now());
            stays = above;
            held = above && starting.holds_the_pad(Instant::now());
            match (turn, ours, its) {
                (Turn::ToUs, Some(ours), _) => _ = to_front(ours),
                (Turn::ToIt, _, Some(its)) if brought.is_none_or(|at| at.elapsed() >= AGAIN) => {
                    brought = Some(Instant::now());
                    _ = to_front(its);
                }
                _ => {}
            }
        }
        if above != stays
            && let Some(ours) = ours
        {
            above = stays;
            stays_above(ours, above);
        }
        // (Its television went off, with the player still at it: a mission ended, or somebody shot the thing.)
        if !on && it_is && wanted() && LOOKED.swap(0, Relaxed) != 0 {
            tracing::info!("television: it went off, and the other game is left");
            ours.inspect(|&ours| _ = to_front(ours));
        }

        key.set(on && (it_is || we_are));
        let pad = darner_input::pads_now().buttons & BOTH_STICKS == BOTH_STICKS;
        let asked = sticks.ask(pad, on && (it_is || we_are), Instant::now());
        // (Until they are let go they are not this game's either: it would take them for a press of its own.)
        INPUT.store(on && (it_is || held) || pad && sticks.changed, Relaxed);
        // (Windows asks what the pointer looks like only once it moves, and it lies in the middle of the television by then.)
        if std::mem::replace(&mut its_turn, on && it_is) != (on && it_is) {
            tracing::info!("television: {}", if on && it_is { "the other game has the pad" } else { "the pad is the game's again" });
            moves_the_pointer_nowhere();
        }
        if (HotKey::pressed() || asked == Some(Asks::Change)) && on {
            left = it_is && asked.is_some();
            if it_is {
                // (Whoever goes back has the pad here at once.)
                starting = None;
            }
            match its {
                _ if it_is => {
                    ours.inspect(|&ours| _ = to_front(ours));
                    if left {
                        crate::panels::brief(darner_core::i18n::text("television.back"));
                    }
                }
                Some(its) => _ = to_front(its),
                None => {
                    let (comes, says) = copy::starts();
                    crate::panels::brief(says);
                    if comes && starting.is_none() {
                        starting = Some(Starting::new(Instant::now()));
                    }
                }
            }
        }
        if asked == Some(Asks::Close) && left {
            its.inspect(|&its| copy::closes(its));
        }

        // The picture.
        let same = capture.as_ref().map(|(of, _)| *of) == its.map(|its| its.0 as isize);
        if !on || !same {
            capture = None;
        }
        if on
            && capture.is_none()
            && let Some(its) = its
            && refused.is_none_or(|at| at.elapsed() > Duration::from_secs(2))
        {
            match capture::Capture::of(its) {
                Ok(new) => {
                    tracing::info!("television: the other game's window is shown");
                    (capture, refused) = (Some((its.0 as isize, new)), None);
                    silence = Silence::new(Instant::now());
                }
                Err(e) => {
                    refused = Some(Instant::now());
                    tracing::warn!("television: Windows does not give the window's picture: {e}");
                }
            }
        }
        if let Some((_, one)) = &mut capture {
            match one.newest() {
                Ok(came) if silence.lasts(came, Instant::now()) => {
                    tracing::info!("television: no picture came of the window, and Windows is asked again");
                    // (What was shown last stays until there is a newer one.)
                    if let Some(its) = its
                        && let Ok(new) = capture::Capture::of(its)
                    {
                        *one = new;
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!("television: the window's picture is lost, and asked for anew: {e}");
                    (capture, refused) = (None, Some(Instant::now()));
                }
            }
        }
        if capture.is_none() {
            picture::forget();
            console::forget();
        }

        if !wanted() && !above {
            key.set(false);
            capture = None;
            // (The pad is the game's, also when this was switched off with both sticks still held.)
            INPUT.store(false, Relaxed);
            std::thread::park();
            continue;
        }
        let arrives: Vec<_> = capture.iter().map(|(_, one)| one.arrives()).collect();
        // SAFETY: an event of the capture's, which lives until after this.
        let woken = unsafe { MsgWaitForMultipleObjects(Some(&arrives), false, LOOKS, QS_ALLINPUT) };
        debug_assert!(woken.0 >= WAIT_OBJECT_0.0);
    }
}

const BOTH_STICKS: u32 = darner_input::pad::LEFT_STICK | darner_input::pad::RIGHT_STICK;

fn stays_above(ours: HWND, above: bool) {
    let after = if above { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: the game's window, asked of its own thread; it is not waited for.
    if let Err(e) = unsafe { SetWindowPos(ours, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) } {
        tracing::warn!("television: the game's window does not stay above the other: {e}");
    }
}

/// Whether `window` comes to the front: Windows says yes some time before it is there.
fn is_front(window: HWND) -> bool {
    (0..20).any(|_| {
        // SAFETY: a plain question.
        let there = unsafe { GetForegroundWindow() } == window;
        if !there {
            std::thread::sleep(Duration::from_millis(5));
        }
        there
    })
}

/// `window` is to be the one in front. Whether it is.
fn to_front(window: HWND) -> bool {
    // SAFETY: a window there is or was.
    let asks = || unsafe { SetForegroundWindow(window) }.as_bool() && is_front(window);
    // Windows lets the program in front say who is next, or the one that heard the last key. For somebody with a pad neither is us, so we have a key
    // of our own pressed, which no keyboard has any more and nobody else hears.
    let there = asks() || heard_a_key() && asks();
    if !there {
        tracing::info!("television: Windows kept the other window in front");
    }
    there
}

fn moves_the_pointer_nowhere() {
    let still = Input { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_MOVE, ..Default::default() } } };
    // SAFETY: a plain message.
    unsafe { SendInput(&[still], size_of::<Input>() as i32) };
}

fn heard_a_key() -> bool {
    const OURS: i32 = 2;
    let key = |up| Input {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_F24, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() } },
    };
    // SAFETY: a key of this thread's own, for as long as this lasts, and this thread's own messages.
    unsafe {
        if RegisterHotKey(None, OURS, HOT_KEY_MODIFIERS(0), VK_F24.0.into()).is_err() {
            return false;
        }
        SendInput(&[key(false), key(true)], size_of::<Input>() as i32);
        let heard = (0..40).any(|_| {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, WM_HOTKEY, WM_HOTKEY, PM_REMOVE).as_bool() {
                if message.wParam.0 == OURS as usize {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
            false
        });
        let _ = UnregisterHotKey(None, OURS);
        heard
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_television_stays_on_between_two_films_and_no_longer() {
        assert!(!is_on(10_000, 0), "none was ever on");
        assert!(is_on(10_000, 10_000) && is_on(10_000, 10_000 - STAYS_ON + 1) && !is_on(10_000, 10_000 - STAYS_ON));
    }

    #[test]
    fn both_sticks_ask_once_until_they_are_let_go() {
        let (mut sticks, begins) = (Sticks::default(), Instant::now());
        let mut at = |after: Duration, pressed, heard| sticks.ask(pressed, heard, begins + after);
        assert_eq!([at(Duration::ZERO, true, true), at(PRESSED / 2, true, true)], [None; 2]);
        assert_eq!([at(PRESSED, true, true), at(PRESSED * 2, true, true)], [Some(Asks::Change), None]);
        // Neither window is in front while they change places, and the press goes on: it does not ask for the way back.
        assert_eq!([at(PRESSED * 2, true, false), at(PRESSED * 3, true, true)], [None; 2]);
        assert_eq!([at(HELD_ON, true, true), at(HELD_ON * 2, true, true)], [Some(Asks::Close), None]);
        assert_eq!([at(HELD_ON * 2, false, true), at(HELD_ON * 3, true, true)], [None; 2], "a new press begins anew");
        assert_eq!(at(HELD_ON * 3 + PRESSED, true, true), Some(Asks::Change));
    }

    #[test]
    fn windows_is_asked_again_when_no_picture_comes() {
        let begins = Instant::now();
        let after = |ms| begins + Duration::from_millis(ms);
        let mut silence = Silence::new(begins);
        assert!(!silence.lasts(false, after(1_499)) && silence.lasts(false, after(1_500)));
        // Then less often: 3 seconds, 6, 12 and no longer than that.
        for (not_yet, now) in [(4_499, 4_500), (10_499, 10_500), (22_499, 22_500), (34_499, 34_500)] {
            assert!(!silence.lasts(false, after(not_yet)) && silence.lasts(false, after(now)), "{now}");
        }
        // One came, and it is as at the beginning.
        assert!(!silence.lasts(true, after(40_000)));
        assert!(!silence.lasts(false, after(41_499)) && silence.lasts(false, after(41_500)));
    }

    #[test]
    fn a_press_somewhere_else_asks_for_nothing() {
        let (mut sticks, begins) = (Sticks::default(), Instant::now());
        assert_eq!([0, 1, 2].map(|n| sticks.ask(true, false, begins + HELD_ON * n)), [None; 3]);
        // The television goes on with both still held: it counts from there.
        assert_eq!(sticks.ask(true, true, begins + HELD_ON * 3), None);
    }

    #[test]
    fn a_launcher_takes_neither_the_place_nor_the_pad_while_the_other_game_starts() {
        let begins = Instant::now();
        let after = |seconds| begins + Duration::from_secs(seconds);
        let mut starting = Starting::new(begins);
        assert_eq!(starting.turn(Front::Ours, None, begins), (Turn::Nothing, true));
        // Steam's window, then its launcher's, which comes back whenever it has something new to show.
        for seconds in [1, 3, 6, 7, 20] {
            assert_eq!(starting.turn(Front::Launchers, None, after(seconds)), (Turn::ToUs, true), "{seconds}");
        }
        assert_eq!(starting.turn(Front::Others, None, after(10)), (Turn::Nothing, false), "they went to a window of their own");
        // The game's own window comes behind ours, and gets its turn once.
        assert_eq!(starting.turn(Front::Ours, Some(1), after(20)), (Turn::ToIt, true));
        assert_eq!(starting.turn(Front::Launchers, Some(1), after(21)), (Turn::ToIt, true));
        assert_eq!(starting.turn(Front::Launchers, None, after(21)), (Turn::Nothing, true), "its window takes another size");
        assert_eq!(starting.turn(Front::Its, Some(1), after(21)), (Turn::Nothing, true));
        assert_eq!(starting.turn(Front::Ours, Some(1), after(22)), (Turn::Nothing, true), "they went back themselves");
        // It closes that window and opens its real one, and has not had its turn with that.
        assert_eq!(starting.turn(Front::Ours, None, after(23)), (Turn::Nothing, true));
        assert_eq!(starting.turn(Front::Ours, Some(2), after(24)), (Turn::ToIt, true), "another window");
        assert!(!starting.is_over(after(60)), "it was never in front, and what is pressed is not for this game");
        assert_eq!(starting.turn(Front::Its, Some(2), after(25)), (Turn::Nothing, true));
        assert_eq!(starting.turn(Front::Ours, Some(2), after(25)), (Turn::Nothing, true));
        assert!(!starting.is_over(after(33)) && starting.is_over(after(34)), "counted from its real window");
        // Another program is in front for a moment, just as the real window comes: that has its turn once ours is there again.
        let mut starting = Starting::new(begins);
        assert_eq!(starting.turn(Front::Its, Some(1), after(30)), (Turn::Nothing, true));
        assert_eq!(starting.turn(Front::Others, None, after(31)), (Turn::Nothing, false));
        assert_eq!(starting.turn(Front::Others, Some(2), after(31)), (Turn::Nothing, false));
        assert_eq!(starting.turn(Front::Ours, Some(2), after(32)), (Turn::ToIt, true));
        assert_eq!(starting.turn(Front::Ours, Some(2), after(33)), (Turn::ToIt, true), "Windows kept it from there");
        assert_eq!(starting.turn(Front::Its, Some(2), after(34)), (Turn::Nothing, true));
        assert_eq!(starting.turn(Front::Ours, Some(2), after(35)), (Turn::Nothing, true), "they went back themselves");
        let mut waits = Starting::new(begins);
        assert!(waits.holds_the_pad(begins) && !waits.holds_the_pad(begins + PATIENT), "it does not come, and the pad is needed");
        assert!(starting.holds_the_pad(begins + PATIENT), "it is there");
        assert_eq!(waits.turn(Front::Launchers, None, begins + PATIENT), (Turn::Nothing, false), "it asks for a password");
        assert!(waits.is_over(begins + COMES_UP), "it never came");
    }

    /// Another program is in front, and nobody touched a key for us: ours comes there all the same.
    #[test]
    #[ignore = "takes the place in front for a moment, with another program there"]
    fn a_window_comes_to_the_front_without_a_key_of_its_players() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_CAPTION, WS_VISIBLE};
        use windows::core::w;
        // SAFETY: a window of this thread's own, and the one there was before gets its place back.
        unsafe {
            let before = GetForegroundWindow();
            let window = CreateWindowExW(Default::default(), w!("STATIC"), w!("Darner"), WS_CAPTION | WS_VISIBLE, 60, 60, 320, 200, None, None, None, None).unwrap();
            SetForegroundWindow(before).as_bool();
            std::thread::sleep(Duration::from_millis(300));
            let first = GetForegroundWindow() != window;
            println!("without the key it comes: {}", SetForegroundWindow(window).as_bool() && is_front(window));
            let there = to_front(window);
            let _ = SetForegroundWindow(before);
            DestroyWindow(window).unwrap();
            assert!(first && there, "another was in front: {first}, and ours came: {there}");
        }
    }
}
