//! The window that fetches what Darner needs beside itself, in the manner of the installers of the old scene: a list to pick from, a bar, a
//! page of information, rolling credits and a tune made in code. It knows nothing of what is fetched: [`run`] is given the items and a way to
//! get each, and says how the player left it. Nothing is fetched before the player presses the button.
#![cfg(windows)]

mod canvas;
mod scene;
mod sound;
pub mod tune;

use scene::{BANDS, Hit, Now, Page, Scene};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// It is there already.
    Ready,
    Missing,
    /// Picked, and another one is being fetched.
    Waiting,
    /// 0 to 1.
    Working(f32),
    Done,
    Failed(String),
    /// Nobody offers it for download: the player brings the file ([`Item::put`]).
    ByHand,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    /// Where it comes from.
    pub from: String,
    /// What has to be downloaded.
    pub bytes: u64,
    pub state: State,
    pub picked: bool,
    /// It comes with this other one (its number): picked, fetched and done with it.
    pub with: Option<usize>,
    /// Where a file the player has goes, name and all: a click on the row asks for the file and copies it there.
    pub put: Option<PathBuf>,
}

/// A text of the window in the player's language, in the letters of the old scene.
fn say(key: &str) -> String {
    style(darner_core::i18n::text(key))
}

fn style(text: &str) -> String {
    text.to_uppercase().replace('I', "i")
}

/// How the player left the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// All that was picked is there.
    Done,
    /// They went on without.
    Skipped,
    /// They closed it: no answer.
    Closed,
}

/// Fetches the item of that number; tells how many bytes of how many are there, and stops when that answers `false`.
pub type Get = Arc<dyn Fn(usize, &dyn Fn(u64, u64) -> bool) -> Result<(), String> + Send + Sync>;

/// How long the window stays once all is there, in seconds, if nobody presses the button: then the game starts by itself.
const STAYS: f32 = 15.0;
const FILM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/art.bin"));

/// What the window and the thread that fetches both have.
struct Shared {
    items: Mutex<Vec<Item>>,
    stop: AtomicBool,
    busy: AtomicBool,
    /// Bytes there and in all, of the item being fetched, and when it began.
    bytes: Mutex<(u64, u64, Instant)>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn fetch_all(shared: &Shared, get: &Get) {
    let picked: Vec<usize> = {
        let mut items = lock(&shared.items);
        let wanted = |i: &Item| i.with.is_none() && i.picked && matches!(i.state, State::Missing | State::Failed(_));
        let picked = (0..items.len()).filter(|&n| wanted(&items[n])).collect();
        items.iter_mut().filter(|i| wanted(i)).for_each(|i| i.state = State::Waiting);
        picked
    };
    for n in picked {
        if shared.stop.load(Relaxed) {
            break;
        }
        lock(&shared.items)[n].state = State::Working(0.0);
        *lock(&shared.bytes) = (0, 0, Instant::now());
        let done = get(n, &|there, all| {
            let far = if all == 0 { 0.0 } else { (there as f32 / all as f32).min(1.0) };
            let mut bytes = lock(&shared.bytes);
            (bytes.0, bytes.1) = (there, all);
            drop(bytes);
            lock(&shared.items)[n].state = State::Working(far);
            !shared.stop.load(Relaxed)
        });
        lock(&shared.items)[n].state = match done {
            Ok(()) => State::Done,
            Err(why) => State::Failed(why),
        };
    }
    shared.busy.store(false, Relaxed);
}

/// How far everything the player picked is, 0 to 1.
fn far(items: &[Item]) -> f32 {
    let (mut there, mut all) = (0.0, 0.0);
    for i in items.iter().filter(|i| i.picked && i.with.is_none()) {
        let part = match i.state {
            State::Done => 1.0,
            State::Working(f) => f,
            State::Missing | State::Waiting | State::Failed(_) => 0.0,
            State::Ready | State::ByHand => continue,
        };
        all += i.bytes.max(1) as f32;
        there += part * i.bytes.max(1) as f32;
    }
    if all == 0.0 { 1.0 } else { there / all }
}

/// What the first button does just now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Go {
    Install,
    /// Nothing is left to fetch: on to the game.
    Play,
    Again,
    Busy,
}

fn go(items: &[Item], busy: bool) -> Go {
    let own = || items.iter().filter(|i| i.with.is_none());
    if busy {
        Go::Busy
    } else if own().any(|i| i.picked && matches!(i.state, State::Failed(_))) {
        Go::Again
    } else if own().any(|i| i.picked && i.state == State::Missing) {
        Go::Install
    } else {
        Go::Play
    }
}

struct Window {
    scene: Scene,
    shared: Arc<Shared>,
    get: Get,
    /// The game starts after this window.
    game: bool,
    /// The row whose file the player is to be asked for, once no message is being answered.
    bring: Option<usize>,
    worker: Option<std::thread::JoinHandle<()>>,
    sound: Option<sound::Sound>,
    began: Instant,
    page: Page,
    paged: Instant,
    nfo_at: i32,
    over: Option<Hit>,
    down: Option<Hit>,
    levels: [f32; BANDS],
    /// Since when everything picked in this window is there.
    done: Option<Instant>,
    end: Option<End>,
}

impl Window {
    fn open(items: Vec<Item>, get: Get, music: bool, game: bool) -> Option<Window> {
        let shared = Shared { items: Mutex::new(items), stop: AtomicBool::new(false), busy: AtomicBool::new(false), bytes: Mutex::new((0, 0, Instant::now())) };
        let now = Instant::now();
        Some(Window { scene: Scene::new(FILM)?, shared: Arc::new(shared), get, game, bring: None, worker: None, sound: sound::Sound::start(music), began: now, page: Page::Art, paged: now, nfo_at: 0, over: None, down: None, levels: [0.0; BANDS], done: None, end: None })
    }

    fn press(&mut self, what: Hit) {
        match what {
            Hit::Go => {
                let busy = self.shared.busy.load(Relaxed);
                let next = go(&lock(&self.shared.items), busy);
                match next {
                    Go::Busy => {}
                    Go::Play => self.end = Some(End::Done),
                    Go::Install | Go::Again => {
                        self.shared.busy.store(true, Relaxed);
                        let (shared, get) = (self.shared.clone(), self.get.clone());
                        self.worker = Some(std::thread::spawn(move || fetch_all(&shared, &get)));
                    }
                }
            }
            Hit::Music => {
                if let Some(sound) = &mut self.sound {
                    sound.turn();
                }
            }
            Hit::Nfo => self.turn_to(Page::Nfo),
            Hit::About => self.turn_to(Page::About),
            Hit::Art if self.page != Page::Art => self.turn_to(self.page),
            Hit::Exit => self.end = Some(End::Skipped),
            Hit::Row(n) if !self.shared.busy.load(Relaxed) => {
                let mut items = lock(&self.shared.items);
                let n = items.get(n).and_then(|i| i.with).unwrap_or(n);
                if let Some(item) = items.get_mut(n)
                    && item.put.is_none()
                    && matches!(item.state, State::Missing | State::Failed(_))
                {
                    item.picked = !item.picked;
                } else if items.get(n).is_some_and(|i| i.put.is_some() && matches!(i.state, State::ByHand | State::Failed(_))) {
                    self.bring = Some(n);
                }
            }
            _ => {}
        }
    }

    /// The file the player picked for that row goes where it belongs.
    fn brought(&mut self, n: usize, from: &Path) {
        let mut items = lock(&self.shared.items);
        if let Some(item) = items.get_mut(n)
            && let Some(to) = &item.put
        {
            item.state = match copy(from, to) {
                Ok(()) => State::Ready,
                Err(why) => State::Failed(why),
            };
        }
    }

    /// To that page, or from it back to the picture.
    fn turn_to(&mut self, page: Page) {
        self.page = if self.page == page { Page::Art } else { page };
        self.paged = Instant::now();
        self.nfo_at = 0;
    }

    fn roll(&mut self, by: i32) {
        if self.page == Page::Nfo {
            self.nfo_at = (self.nfo_at + by).clamp(0, self.scene.nfo_most().max(0));
        }
    }

    fn news(&self, items: &[Item], next: Go) -> [String; 2] {
        if next == Go::Busy {
            let name = items.iter().find(|i| matches!(i.state, State::Working(_))).map_or("", |i| &i.name);
            let (there, all, since) = *lock(&self.shared.bytes);
            let second = if all > 0 && there >= all {
                darner_core::i18n::text("setup.checking").into()
            } else {
                let speed = there as f64 / since.elapsed().as_secs_f64().max(0.5) / 1e6;
                darner_core::i18n::format("setup.speed", &[&format!("{:.1}", there as f64 / 1e6), &format!("{:.1}", all as f64 / 1e6), &format!("{speed:.1}")])
            };
            return [darner_core::i18n::format("setup.getting", &[&name]), second];
        }
        if let Some(State::Failed(why)) = items.iter().map(|i| &i.state).find(|s| matches!(s, State::Failed(_))) {
            return [darner_core::i18n::text("setup.sorry").into(), why.chars().take(150).collect()];
        }
        if let Some(done) = self.done {
            let left = (STAYS - done.elapsed().as_secs_f32()).max(0.0).ceil();
            let second = if self.game && self.page == Page::Art { darner_core::i18n::format("setup.starts", &[&left]) } else { String::new() };
            return [darner_core::i18n::text("setup.set").into(), second];
        }
        if next == Go::Install {
            let bytes = items.iter().filter(|i| i.with.is_none() && i.picked && i.state == State::Missing).map(|i| i.bytes).sum();
            return [darner_core::i18n::text("setup.pick").into(), darner_core::i18n::format("setup.size", &[&scene::size(bytes)])];
        }
        // (Opened to choose from, with no game waiting: what is not ticked is still on offer.)
        let open = items.iter().any(|i| i.with.is_none() && i.state == State::Missing);
        [darner_core::i18n::text(if self.game { "setup.nothing" } else if open { "setup.pick" } else { "setup.set" }).into(), String::new()]
    }

    /// One picture at that moment.
    fn draw(&mut self, time: f32) {
        let busy = self.shared.busy.load(Relaxed);
        let items = lock(&self.shared.items).clone();
        let next = go(&items, busy);
        // (Only what was fetched here lets the window go by itself, never a list that was full from the start.)
        let all = next == Go::Play && items.iter().any(|i| i.state == State::Done);
        // (Who reads the NFO or the credits reads them to the end: the time runs from when they are back at the picture.)
        self.done = match self.page {
            _ if !all => None,
            Page::Art => self.done.or(Some(Instant::now())),
            _ => Some(Instant::now()),
        };
        if self.game && self.done.is_some_and(|d| d.elapsed().as_secs_f32() >= STAYS) {
            self.end = self.end.or(Some(End::Done));
        }
        let heard = self.sound.as_ref().map(sound::Sound::bands).unwrap_or([0.0; BANDS]);
        for (level, new) in self.levels.iter_mut().zip(heard) {
            *level = new.max(*level - 0.045);
        }
        let news = self.news(&items, next);
        let label = match next {
            Go::Busy => "setup.working",
            Go::Play => "setup.ready",
            Go::Again => "setup.failed",
            Go::Install => "setup.waiting",
        };
        self.scene.draw(&Now {
            time,
            page_time: self.paged.elapsed().as_secs_f32(),
            page: self.page,
            nfo_at: self.nfo_at,
            over: self.over,
            down: self.down.is_some() && self.down == self.over,
            music: self.sound.as_ref().map(sound::Sound::is_on),
            bands: self.levels,
            items: &items,
            news,
            label: say(label),
            far: far(&items),
            go: say(match next {
                Go::Install => "setup.install",
                Go::Play if self.game => "setup.play",
                Go::Play => "setup.done",
                Go::Again => "setup.again",
                Go::Busy => "setup.working",
            }),
            exit: say(if self.game { "setup.skip" } else { "look.close.label" }),
            busy,
        });
    }
}

/// Shows the window until the player is through with it: how they left it, and the items as they are then. `None`: no window could be made, and
/// nobody was asked. `game`: the game starts after it.
pub fn run(items: Vec<Item>, get: Get, music: bool, game: bool) -> Option<(End, Vec<Item>)> {
    let class: Vec<u16> = "DarnerSetup\0".encode_utf16().collect();
    let title: Vec<u16> = "Darner\0".encode_utf16().collect();
    // SAFETY: the window lives inside this call; `state` outlives it, and only this thread's messages reach it.
    unsafe {
        let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(std::ptr::null());
        let made = WNDCLASSW { lpfnWndProc: Some(messages), hInstance: instance, hIcon: LoadIconW(instance, 1 as _), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..Default::default() };
        RegisterClassW(&made);
        let mut state = Window::open(items, get, music, game)?;
        // As big as the screen lets it be, up to twice.
        let mut room = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut room).cast(), 0);
        let (rw, rh) = (room.right - room.left, room.bottom - room.top);
        let scale = (rw as f32 * 0.8 / scene::W as f32).min(rh as f32 * 0.8 / scene::H as f32).clamp(0.4, 2.0);
        // (Where it nearly fits as it is, it is shown as it is: that is the sharpest.)
        let scale = if (0.8..1.15).contains(&scale) && rw >= scene::W as i32 && rh >= scene::H as i32 { 1.0 } else { scale };
        let (w, h) = ((scene::W as f32 * scale) as i32, (scene::H as f32 * scale) as i32);
        let window = CreateWindowExW(WS_EX_APPWINDOW, class.as_ptr(), title.as_ptr(), WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU, room.left + (rw - w) / 2, room.top + (rh - h) / 2, w, h, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null());
        if window.is_null() {
            return None;
        }
        SetWindowLongPtrW(window, GWLP_USERDATA, (&raw mut state) as isize);
        state.draw(0.0);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        while state.end.is_none() {
            let begun = Instant::now();
            let mut message = MSG::default();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            if let Some(n) = state.bring.take() {
                let name = lock(&state.shared.items)[n].put.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
                if let Some(from) = name.and_then(|name| ask_for(window, &name)) {
                    state.brought(n, &from);
                }
            }
            if IsIconic(window) == 0 {
                let time = state.began.elapsed().as_secs_f32();
                state.draw(time);
                let dc = GetDC(window);
                state.scene.canvas.show(dc, w, h);
                ReleaseDC(window, dc);
            }
            // (Thirty pictures a second; a message does not have to wait for the next.)
            let left = Duration::from_millis(33).saturating_sub(begun.elapsed()).as_millis() as u32;
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, left.max(1), QS_ALLINPUT);
        }
        SetWindowLongPtrW(window, GWLP_USERDATA, 0);
        DestroyWindow(window);
        UnregisterClassW(class.as_ptr(), instance);
        SetThreadDpiAwarenessContext(before);
        // What is still being fetched stops at its next piece, and is left as if it had not begun.
        state.shared.stop.store(true, Relaxed);
        // (One that waits for a server that says nothing is not waited for.)
        let since = Instant::now();
        while state.worker.as_ref().is_some_and(|w| !w.is_finished()) && since.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let items = lock(&state.shared.items).clone();
        state.end.map(|end| (end, items))
    }
}

/// Copies a library to its place, which has it whole or not at all.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let run = || {
        if from.file_name().map(|n| n.to_ascii_lowercase()) != to.file_name().map(|n| n.to_ascii_lowercase()) {
            return Err(std::io::Error::other(format!("{} is not the file", from.display())));
        }
        let mut head = [0; 2];
        std::io::Read::read_exact(&mut std::fs::File::open(from)?, &mut head)?;
        if head != *b"MZ" {
            return Err(std::io::Error::other(format!("{} is no library", from.display())));
        }
        std::fs::create_dir_all(to.parent().unwrap_or(Path::new(".")))?;
        let part = to.with_extension("part");
        std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, to)).inspect_err(|_| drop(std::fs::remove_file(&part)))
    };
    run().map_err(|e: std::io::Error| e.to_string())
}

/// Asks the player for the file of that name.
fn ask_for(window: HWND, name: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let filter: Vec<u16> = format!("{name}\0{name}\0\0").encode_utf16().collect();
    let mut file = [0_u16; 1024];
    let mut ask = OPENFILENAMEW { lStructSize: size_of::<OPENFILENAMEW>() as u32, hwndOwner: window, lpstrFilter: filter.as_ptr(), lpstrFile: file.as_mut_ptr(), nMaxFile: file.len() as u32, Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY, ..Default::default() };
    // SAFETY: every text ends with a nul and outlives the call, and the room for the answer is as long as it says.
    let picked = unsafe { GetOpenFileNameW(&mut ask) } != 0;
    let long = file.iter().position(|c| *c == 0)?;
    picked.then(|| std::ffi::OsString::from_wide(&file[..long]).into())
}

unsafe extern "system" fn messages(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: `run` put its own state there, and takes it away before the state ends.
    unsafe {
        let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Window;
        let Some(state) = state.as_mut() else { return DefWindowProcW(window, message, w, l) };
        let place = |state: &Window| {
            let mut size = RECT::default();
            GetClientRect(window, &mut size);
            let (x, y) = ((l & 0xffff) as i16 as i32, (l >> 16 & 0xffff) as i16 as i32);
            let rows = lock(&state.shared.items).len();
            scene::hit(x * scene::W as i32 / size.right.max(1), y * scene::H as i32 / size.bottom.max(1), rows)
        };
        match message {
            WM_MOUSEMOVE => state.over = place(state),
            WM_LBUTTONDOWN => {
                let at = place(state);
                (state.over, state.down) = (at, at);
                if at == Some(Hit::Head) {
                    state.down = None;
                    ReleaseCapture();
                    SendMessageW(window, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                } else {
                    SetCapture(window);
                }
            }
            WM_LBUTTONUP => {
                let at = place(state);
                let down = state.down.take();
                ReleaseCapture();
                if let (Some(at), true) = (at, at == down) {
                    state.press(at);
                }
            }
            WM_MOUSEWHEEL => state.roll(-((w >> 16) as i16 as i32) * 90 / 120),
            WM_KEYDOWN => match w as u16 {
                VK_RETURN if l >> 30 & 1 == 0 => state.press(Hit::Go),
                VK_ESCAPE if state.page != Page::Art => state.turn_to(state.page),
                VK_ESCAPE => state.end = Some(End::Closed),
                VK_DOWN => state.roll(36),
                VK_UP => state.roll(-36),
                VK_NEXT => state.roll(500),
                VK_PRIOR => state.roll(-500),
                0x4D => state.press(Hit::Music),
                0x4E => state.press(Hit::Nfo),
                0x43 => state.press(Hit::About),
                _ => {}
            },
            WM_CLOSE => state.end = Some(End::Closed),
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(window, &mut paint);
                let mut size = RECT::default();
                GetClientRect(window, &mut size);
                state.scene.canvas.show(dc, size.right, size.bottom);
                EndPaint(window, &paint);
            }
            _ => return DefWindowProcW(window, message, w, l),
        }
        0
    }
}

/// Pictures of the window as files (`.bmp`), for looking at them without one: each a name, a page and a moment.
#[doc(hidden)]
pub fn pictures(items: Vec<Item>, folder: &std::path::Path, busy: bool, which: &[(&str, u8, f32)]) {
    let mut state = Window::open(items, Arc::new(|_, _| Ok(())), false, true).expect("a picture in memory");
    state.shared.busy.store(busy, Relaxed);
    *lock(&state.shared.bytes) = (91_300_000, 276_016_170, Instant::now() - Duration::from_secs(4));
    let music = tune::make();
    for &(name, page, time) in which {
        state.page = [Page::Art, Page::Nfo, Page::About][usize::from(page)];
        state.paged = Instant::now() - Duration::from_secs_f32(time);
        state.levels = tune::bands(&music, (time * 44_100.0) as usize % tune::FRAMES);
        let begun = Instant::now();
        state.draw(time);
        println!("{name}: {:?}", begun.elapsed());
        let bytes: Vec<u8> = state.scene.canvas.px().iter().flat_map(|p| p.to_le_bytes()).collect();
        let mut file = b"BM".to_vec();
        for v in [54 + bytes.len() as u32, 0, 54, 40, scene::W as u32, (-(scene::H as i32)) as u32, 1 | 32 << 16, 0, bytes.len() as u32, 0, 0, 0, 0] {
            file.extend(v.to_le_bytes());
        }
        file.extend(bytes);
        std::fs::write(folder.join(name).with_extension("bmp"), file).expect("writing it");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(state: State, picked: bool) -> Item {
        Item { name: "a".into(), from: "b".into(), bytes: 100, state, picked, with: None, put: None }
    }

    fn shared(items: Vec<Item>) -> Shared {
        Shared { items: Mutex::new(items), stop: AtomicBool::new(false), busy: AtomicBool::new(true), bytes: Mutex::new((0, 0, Instant::now())) }
    }

    #[test]
    fn the_credits_roll_on_when_all_is_there_and_the_game_waits_for_them() {
        let long_ago = || Instant::now().checked_sub(Duration::from_secs_f32(STAYS + 1.0));
        let mut window = Window::open(vec![item(State::Done, true)], Arc::new(|_, _| Ok(())), false, true).expect("a picture in memory");
        window.press(Hit::About);
        for _ in 0..2 {
            window.draw(1.0);
            assert!(window.page == Page::About && window.end.is_none());
            window.done = long_ago();
        }
        // Back at the picture the whole time runs, and only then the game starts.
        window.draw(1.0);
        window.press(Hit::About);
        window.draw(1.0);
        assert!(window.page == Page::Art && window.end.is_none());
        window.done = long_ago();
        window.draw(1.0);
        assert_eq!(window.end, Some(End::Done));
    }

    #[test]
    fn only_what_is_missing_and_picked_is_fetched_and_a_failure_does_not_stop_the_rest() {
        let s = shared(vec![item(State::Ready, true), item(State::Missing, true), item(State::Missing, false), item(State::ByHand, true), item(State::Missing, true)]);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let to = asked.clone();
        let get: Get = Arc::new(move |n, far| {
            lock(&to).push(n);
            assert!(far(50, 100));
            if n == 1 { Err("no network".into()) } else { Ok(()) }
        });
        fetch_all(&s, &get);
        assert_eq!(*lock(&asked), [1, 4]);
        let states: Vec<State> = lock(&s.items).iter().map(|i| i.state.clone()).collect();
        assert_eq!(states, [State::Ready, State::Failed("no network".into()), State::Missing, State::ByHand, State::Done]);
        assert!(!s.busy.load(Relaxed));
        // Once more fetches the one that failed alone.
        assert_eq!(go(&lock(&s.items), false), Go::Again);
        fetch_all(&s, &get);
        assert_eq!(*lock(&asked), [1, 4, 1]);
    }

    #[test]
    fn closing_the_window_stops_the_one_under_way_and_begins_no_other() {
        let s = Arc::new(shared(vec![item(State::Missing, true), item(State::Missing, true)]));
        let to = s.clone();
        let get: Get = Arc::new(move |_, far| {
            assert!(far(1, 100));
            to.stop.store(true, Relaxed);
            if far(2, 100) { Ok(()) } else { Err("stopped".into()) }
        });
        fetch_all(&s, &get);
        let items = lock(&s.items);
        assert_eq!((&items[0].state, &items[1].state), (&State::Failed("stopped".into()), &State::Waiting));
    }

    #[test]
    fn the_first_button_says_what_is_left_to_do() {
        let of = |items: &[Item]| go(items, false);
        assert_eq!(of(&[item(State::Missing, true)]), Go::Install);
        assert_eq!(of(&[item(State::Missing, false)]), Go::Play);
        assert_eq!(of(&[item(State::Ready, true), item(State::ByHand, false)]), Go::Play);
        assert_eq!(of(&[item(State::Failed(String::new()), true), item(State::Missing, true)]), Go::Again);
        // One that failed and was then taken off the list holds nobody up.
        assert_eq!(of(&[item(State::Failed(String::new()), false)]), Go::Play);
        assert_eq!(go(&[item(State::Missing, true)], true), Go::Busy);
    }

    #[test]
    fn what_comes_with_another_is_fetched_once_with_it() {
        let mut second = item(State::Missing, true);
        second.with = Some(0);
        let s = shared(vec![item(State::Missing, true), second]);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let to = asked.clone();
        fetch_all(&s, &(Arc::new(move |n, _: &dyn Fn(u64, u64) -> bool| {
            lock(&to).push(n);
            Ok(())
        }) as Get));
        assert_eq!(*lock(&asked), [0_usize]);
        assert_eq!(go(&lock(&s.items), false), Go::Play);
        assert_eq!(far(&lock(&s.items)), 1.0);
    }

    #[test]
    fn a_file_the_player_brings_goes_to_its_place_and_a_wrong_one_does_not() {
        darner_core::i18n::initialize(None);
        let root = std::env::temp_dir().join(format!("darner-setup-bring-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let (good, other) = (root.join("a.dll"), root.join("b.dll"));
        std::fs::write(&good, b"not a library").unwrap();
        std::fs::write(&other, b"MZ other").unwrap();
        let to = root.join("dlss").join("A.dll");
        let mut row = item(State::ByHand, false);
        row.put = Some(to.clone());
        let mut w = Window::open(vec![row], Arc::new(|_, _| Ok(())), false, true).unwrap();
        w.press(Hit::Row(0));
        assert_eq!(w.bring.take(), Some(0));
        for wrong in [&good, &other] {
            w.brought(0, wrong);
            assert!(matches!(lock(&w.shared.items)[0].state, State::Failed(_)) && !to.exists());
        }
        // After a wrong one the row can be pressed again, and the game is not held up by it.
        assert_eq!(go(&lock(&w.shared.items), false), Go::Play);
        w.press(Hit::Row(0));
        assert_eq!(w.bring.take(), Some(0));
        std::fs::write(&good, b"MZ right").unwrap();
        w.brought(0, &good);
        assert_eq!((lock(&w.shared.items)[0].state.clone(), std::fs::read(&to).unwrap()), (State::Ready, b"MZ right".to_vec()));
        w.press(Hit::Row(0));
        assert_eq!(w.bring, None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn once_all_is_fetched_the_window_says_so_and_only_then_goes_by_itself() {
        darner_core::i18n::initialize(None);
        let window = |state, game| Window::open(vec![item(state, true)], Arc::new(|_, _| Ok(())), false, game).unwrap();
        let mut w = window(State::Done, true);
        w.draw(0.0);
        assert!(w.done.is_some() && w.end.is_none() && w.page == Page::Art);
        w.done = Some(Instant::now() - Duration::from_secs_f32(STAYS));
        w.draw(0.0);
        assert_eq!(w.end, Some(End::Done));
        // With no game after it, and with nothing fetched in it, it stays until it is closed.
        let mut w = window(State::Done, false);
        w.done = Some(Instant::now() - Duration::from_secs(60));
        w.draw(0.0);
        assert_eq!(w.end, None);
        let mut w = window(State::Ready, true);
        w.draw(0.0);
        assert_eq!((w.done, w.end), (None, None));
        // Nothing ticked is not everything installed.
        let news = |state| window(State::Ready, false).news(&[item(State::Ready, false), item(state, false)], Go::Play)[0].clone();
        assert_eq!([news(State::Missing), news(State::Ready)], ["setup.pick", "setup.set"].map(darner_core::i18n::text));
    }

    #[test]
    fn the_bar_goes_by_size_and_leaves_out_what_was_there() {
        let mut big = item(State::Working(0.5), true);
        big.bytes = 300;
        let items = [item(State::Ready, true), big, item(State::Done, true), item(State::Missing, false)];
        assert!((far(&items) - 250.0 / 400.0).abs() < 1e-6);
        assert_eq!(far(&[item(State::Ready, true)]), 1.0);
    }
}
