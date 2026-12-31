//! The Windows cursor stays in the game's window while the game is in front.
//!
//! For the mouse look a host pins the cursor to the window's centre, but menus and the map need it
//! free, and both the plug-in (menus) and the host (the map) used to free it by taking the clip
//! away altogether. With a second monitor beside the window the mouse then left the game: a drag on
//! the map stopped at the edge, and a click out there took the focus away.
//!
//! Here the clip is looked at with every message the window gets, and one that reaches outside the
//! window's client area is replaced by the client area, whoever set it. A host's pin is inside, so
//! it stays, except while a menu is up. The clip is let go when the window loses the focus, and
//! while the window's frame is in use (moving, sizing, its menu and buttons).

/// Left, top, right, bottom (the last two just outside), in screen pixels.
pub type Rect = [i32; 4];

/// Activation may deliver WM_ACTIVATE and WM_SETFOCUS for the same return. Snapshot held
/// buttons only once: a new click after that return must still work.
#[derive(Default)]
struct Refocus {
    away: bool,
    blocked: u8,
    pull_inside: bool,
    overlay_key: Option<u16>,
    overlay_tap: bool,
}

impl Refocus {
    const fn new() -> Self {
        Self { away: false, blocked: 0, pull_inside: false, overlay_key: None, overlay_tap: false }
    }

    fn leave(&mut self) {
        self.away = true;
        self.overlay_tap = false;
        self.pull_inside = false;
        self.blocked = 0;
    }

    fn enter(&mut self, held: u8, confine: bool) {
        if self.away {
            self.away = false;
            self.pull_inside = confine;
            self.blocked = if confine { held } else { 0 };
        }
    }

    fn watch_overlay(&mut self, key: Option<u16>) {
        if self.overlay_key != key {
            self.overlay_key = key;
            self.overlay_tap = false;
        }
    }

    // Match only the configured control. No other message enters the game's input queue.
    fn overlay_message(&mut self, msg: u32, w: usize, l: isize) {
        let Some(key) = self.overlay_key else { return };
        if self.away || self.overlay_tap {
            return;
        }
        let matches = if crate::config::is_mouse_button(key) {
            self.blocked & (1 << key) == 0 && match msg {
                0x0201 | 0x0203 => key == 1, // left down or double click
                0x0204 | 0x0206 => key == 2,
                0x0207 | 0x0209 => key == 4,
                0x020B | 0x020D => matches!((key, (w >> 16) & 0xFFFF), (5, 1) | (6, 2)),
                _ => false,
            }
        } else {
            // WM_KEYDOWN / WM_SYSKEYDOWN. Ignore repeats and distinguish left and right modifiers.
            matches!(msg, 0x0100 | 0x0104) && l & (1 << 30) == 0 && match w {
                0x10 => matches!((key, (l >> 16) & 0xFF), (0xA0, 0x2A) | (0xA1, 0x36)),
                0x11 => key == 0xA2 + ((l >> 24) & 1) as u16,
                0x12 => key == 0xA4 + ((l >> 24) & 1) as u16,
                _ => w == usize::from(key),
            }
        };
        self.overlay_tap = matches;
    }

    // Block only the buttons still down on the first game sample. A new click
    // on any button already up is allowed on the very next frame.
    fn game_button(&mut self, vk: u16, down: bool, resumed: bool) -> bool {
        if resumed && down {
            self.blocked |= 1 << vk;
        }
        self.button(vk, down)
    }

    fn take_overlay_tap(&mut self, key: Option<u16>) -> bool {
        core::mem::take(&mut self.overlay_tap) && !self.away && key == self.overlay_key
    }

    fn button(&mut self, vk: u16, down: bool) -> bool {
        let bit = 1u8 << vk;
        if !down {
            self.blocked &= !bit;
        }
        down && !self.away && self.blocked & bit == 0
    }
}

/// A pin: a clip a few pixels wide, as hosts set for the mouse look.
pub fn pinned(r: Rect) -> bool {
    r[2] - r[0] <= 4 || r[3] - r[1] <= 4
}

/// A 1x1 clip rectangle at the centre of `client`, keeping an unpinned cursor away from edges.
pub fn center_pin(client: Rect) -> Rect {
    let x = client[0] + (client[2] - client[0]) / 2;
    let y = client[1] + (client[3] - client[1]) / 2;
    [x, y, x + 1, y + 1]
}

fn inside(r: Rect, of: Rect) -> bool {
    r[0] >= of[0] && r[1] >= of[1] && r[2] <= of[2] && r[3] <= of[3]
}

/// How long to wait before asking again for a clip Windows didn't give (ms).
const RETRY_MS: u64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Keep,
    /// Clip to this rectangle.
    Clip(Rect),
    /// No clip at all (a menu, with `confine_cursor = false`).
    Open,
}

/// The clip the plug-in set, and what it knows of the host's.
#[derive(Clone, Copy, Debug)]
pub struct Confine {
    /// The client area the clip was set for, and the clip Windows then reported.
    ours: Option<(Rect, Option<Rect>)>,
    /// The host's own clip, when last seen, was a pin.
    host_pin: bool,
    retry_at: u64,
}

impl Confine {
    pub const fn new() -> Self {
        Confine { ours: None, host_pin: false, retry_at: 0 }
    }

    /// What to do about the clip as it is now. `free`: a menu wants the cursor to move. After
    /// anything but `Keep`, call [`Confine::set`].
    pub fn step(&mut self, now: u64, clip: Option<Rect>, client: Rect, free: bool, confine: bool) -> Act {
        let is_pin = clip.is_some_and(pinned);
        let ours = self.ours.filter(|&(_, got)| got == clip);
        if ours.is_none() {
            self.host_pin = is_pin;
        }
        if !confine {
            return if free && is_pin { Act::Open } else { Act::Keep };
        }
        let fits = clip.is_some_and(|c| inside(c, client));
        match ours {
            // Set for where the window still is: nothing more to do, or Windows didn't take it.
            Some((at, _)) if at == client => {
                if fits || now < self.retry_at {
                    Act::Keep
                } else {
                    Act::Clip(client)
                }
            }
            // The window moved or changed its size.
            Some(_) => Act::Clip(client),
            None if fits && !(free && is_pin) => Act::Keep,
            None => Act::Clip(client),
        }
    }

    /// What to do about the clip while in active gameplay (not a menu or the map). Pins an
    /// unpinned cursor to the centre of `client` so it cannot drift to borders and trigger a
    /// visible Windows cursor; leaves a host's own pin inside `client` alone.
    pub fn step_play(&mut self, now: u64, clip: Option<Rect>, client: Rect, confine: bool) -> Act {
        let is_pin = clip.is_some_and(pinned);
        let fits = clip.is_some_and(|c| inside(c, client));
        let ours = self.ours.filter(|&(_, got)| got == clip);
        if ours.is_none() {
            self.host_pin = is_pin;
        }
        if !confine {
            return Act::Keep;
        }
        let pin = center_pin(client);
        match ours {
            Some((at, _)) if at == pin => {
                if (is_pin && fits) || now < self.retry_at {
                    Act::Keep
                } else {
                    Act::Clip(pin)
                }
            }
            Some(_) => Act::Clip(pin),
            None if is_pin && fits => Act::Keep,
            None => Act::Clip(pin),
        }
    }

    /// The clip was set for `client`; Windows now reports `got`.
    pub fn set(&mut self, now: u64, client: Rect, got: Option<Rect>) {
        self.ours = Some((client, got));
        self.retry_at = now + RETRY_MS;
    }

    /// Forgets the clip. Whether it is still in place (and so is the plug-in's to take away).
    pub fn let_go(&mut self, clip: Option<Rect>) -> bool {
        self.host_pin = false;
        self.ours.take().is_some_and(|(_, got)| got == clip)
    }

    /// The menu closed: whether the host had the cursor pinned, and so wants it pinned again.
    pub fn take_pin(&mut self) -> bool {
        let pin = core::mem::take(&mut self.host_pin);
        if pin {
            self.ours = None;
        }
        pin
    }
}

#[cfg(not(test))]
pub use window::*;

/// On the window's thread (which owns the cursor's show count).
#[cfg(not(test))]
mod window {
    use super::*;
    use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
    use host::os::{self, Hwnd};

    /// The step wants the cursor out (a menu, `[mouse] menu_cursor`).
    pub static WANT_OUT: AtomicBool = AtomicBool::new(false);
    /// The game is in play (not a menu or the map): no cursor over the picture. Hosts with a mouse
    /// look of their own hide it anyway; VODKA with its keyboard mode off doesn't.
    pub static PLAY: AtomicBool = AtomicBool::new(false);
    /// `[mouse] confine_cursor`.
    pub static CONFINE: AtomicBool = AtomicBool::new(true);

    /// Window message posted from the game thread when cursor state transitions (`PLAY` / `WANT_OUT`)
    /// so the window thread updates `ShowCursor` / `ClipCursor` immediately without waiting for mouse motion.
    pub const WM_APP_SYNC_CURSOR: u32 = os::WM_APP + 0x174B;

    static STATE: host::lock::Lock<Confine> = host::lock::Lock::new(Confine::new());
    static OUT: AtomicBool = AtomicBool::new(false);
    /// Whether `os::cursor_hide()` was applied by us for active play.
    static PLAY_HIDDEN: AtomicBool = AtomicBool::new(false);
    /// Periodic watchdog timestamp (ms) for catching external cursor unhide/unpin in play.
    static LAST_WATCH_MS: AtomicU64 = AtomicU64::new(0);
    /// The window is being moved or sized, or its menu is open.
    static MODAL: AtomicBool = AtomicBool::new(false);
    /// The mouse pressed the window's frame: free until it is back over the game's picture.
    static FRAME: AtomicBool = AtomicBool::new(false);
    static LAST_INPUT: AtomicU64 = AtomicU64::new(0);
    static FOCUS: host::lock::Lock<Refocus> = host::lock::Lock::new(Refocus::new());

    /// Updates `PLAY` and `WANT_OUT` from the game thread and wakes the window thread immediately
    /// on transitions (or if Windows/an overlay made the cursor visible again mid-play).
    pub fn sync_state(hwnd: Option<Hwnd>, play: bool, want_out: bool, now_ms: u64) {
        let prev_play = PLAY.swap(play, Relaxed);
        let prev_want = WANT_OUT.swap(want_out, Relaxed);
        if host::native::on() {
            return;
        }
        let Some(h) = hwnd else { return };
        let mut wake = prev_play != play || prev_want != want_out;
        if !wake && play && !want_out && !FRAME.load(Relaxed) && !MODAL.load(Relaxed) {
            let last = LAST_WATCH_MS.load(Relaxed);
            if now_ms.saturating_sub(last) >= 250 {
                LAST_WATCH_MS.store(now_ms, Relaxed);
                if os::cursor_showing() || (CONFINE.load(Relaxed) && !os::cursor_pinned()) {
                    wake = true;
                }
            }
        }
        if wake {
            let _ = os::post_message_w(h, WM_APP_SYNC_CURSOR, 0, 0);
        }
    }

    const WM_ACTIVATE: u32 = 0x0006;
    const WM_SETFOCUS: u32 = 0x0007;
    const WM_ACTIVATEAPP: u32 = 0x001C;
    const WM_KILLFOCUS: u32 = 0x0008;
    const WM_MOUSEACTIVATE: u32 = 0x0021;
    const WM_NCLBUTTONDOWN: u32 = 0x00A1;
    const WM_INPUT: u32 = 0x00FF;
    const WM_ENTERMENULOOP: u32 = 0x0211;
    const WM_EXITMENULOOP: u32 = 0x0212;
    const WM_ENTERSIZEMOVE: u32 = 0x0231;
    const WM_EXITSIZEMOVE: u32 = 0x0232;
    const HTCLIENT: isize = 1;

    pub fn game_button(vk: u16, pressed: bool, resumed: bool) -> bool {
        let down = os::async_key_down(i32::from(vk)) || pressed;
        FOCUS.lock().game_button(vk, down, resumed)
    }

    pub fn watch_overlay(key: Option<u16>) {
        FOCUS.lock().watch_overlay(key);
    }

    pub fn take_overlay_tap(key: Option<u16>) -> bool {
        FOCUS.lock().take_overlay_tap(key)
    }

    pub fn overlay_message(msg: u32, wparam: usize, lparam: isize) {
        FOCUS.lock().overlay_message(msg, wparam, lparam);
    }

    pub fn key_down(vk: u16) -> bool {
        key_down_or(vk, false)
    }

    /// [`key_down`], or `pressed`: a press since the last step that was let go again before it.
    pub fn key_down_or(vk: u16, pressed: bool) -> bool {
        let down = os::async_key_down(i32::from(vk)) || pressed;
        if crate::config::is_mouse_button(vk) { FOCUS.lock().button(vk, down) } else { down }
    }

    /// Keep a host's decision not to activate, and leave the title bar and borders to Windows.
    pub fn activation_result(msg: u32, lparam: isize, result: isize) -> isize {
        if CONFINE.load(Relaxed) && msg == WM_MOUSEACTIVATE && lparam & 0xFFFF == HTCLIENT && result == 1 {
            2 // MA_ACTIVATEANDEAT
        } else {
            result
        }
    }

    /// Before the host's and the game's own handling of a message.
    pub fn before(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) {
        match msg {
            WM_KILLFOCUS | WM_ACTIVATEAPP | WM_ACTIVATE
                if msg == WM_KILLFOCUS || wparam & 0xFFFF == 0 => {
                    FOCUS.lock().leave();
                    let_go();
                }
            WM_SETFOCUS | WM_ACTIVATE => {
                if msg == WM_ACTIVATE && wparam & 0xFFFF == 1 {
                    // Keyboard activation (Alt+Tab), even if the last click was on a border.
                    FRAME.store(false, Relaxed);
                }
                let mut held = 0;
                for vk in [1, 2, 4, 5, 6] {
                    if os::async_key_down(vk) { held |= 1 << vk; }
                }
                FOCUS.lock().enter(held, CONFINE.load(Relaxed));
                check(hwnd);
            }
            // The window was clicked to the front by its title bar or an edge: pulling the cursor
            // off it would make it impossible to move or close the window.
            WM_MOUSEACTIVATE => FRAME.store(lparam & 0xFFFF != HTCLIENT, Relaxed),
            // Catch a release and a fresh press between two game frames.
            0x0202 | 0x0205 | 0x0208 | 0x020C => {
                let vk = match msg {
                    0x0202 => 1, // WM_LBUTTONUP
                    0x0205 => 2, // WM_RBUTTONUP
                    0x0208 => 4, // WM_MBUTTONUP
                    _ if wparam >> 16 == 1 => 5, // WM_XBUTTONUP
                    _ => 6,
                };
                FOCUS.lock().button(vk, false);
            }
            WM_NCLBUTTONDOWN => {
                FRAME.store(true, Relaxed);
                let_go();
            }
            WM_ENTERSIZEMOVE | WM_ENTERMENULOOP => {
                MODAL.store(true, Relaxed);
                let_go();
            }
            WM_EXITSIZEMOVE | WM_EXITMENULOOP => MODAL.store(false, Relaxed),
            // Mice send up to 8000 of these a second: one look a millisecond is plenty.
            WM_INPUT => {
                let now = host::sys::now_ms();
                if LAST_INPUT.swap(now, Relaxed) != now {
                    check(hwnd);
                }
            }
            _ => {}
        }
    }

    /// `WM_SETCURSOR` over the game's picture: the arrow while a menu wants it out, none in play.
    /// `true`: handled (the window procedure returns 1).
    pub fn set_cursor(hwnd: Hwnd, lparam: isize) -> bool {
        if lparam & 0xFFFF != HTCLIENT {
            return false;
        }
        if host::darner::held_out() {
            return false;
        }
        if WANT_OUT.load(Relaxed) {
            os::cursor_arrow();
        } else if PLAY.load(Relaxed) && !FRAME.load(Relaxed) && !MODAL.load(Relaxed) && os::in_front(hwnd) {
            PLAY_HIDDEN.store(true, Relaxed);
            os::cursor_hide();
        } else {
            return false;
        }
        true
    }

    /// After it: whatever the host did to the clip is put right at once.
    pub fn after(hwnd: Hwnd, msg: u32) {
        if msg != WM_INPUT {
            check(hwnd);
        }
    }

    fn let_go() {
        if PLAY_HIDDEN.swap(false, Relaxed) {
            os::cursor_unhide();
        }
        let clip = os::clip_now();
        let ours = STATE.lock().let_go(clip);
        if ours {
            os::set_clip(None);
        }
    }

    /// Darner: a panel of its own is open.
    static PANEL: AtomicBool = AtomicBool::new(false);

    fn held_buttons() -> u8 {
        [1, 2, 4, 5, 6].into_iter().filter(|&vk| os::async_key_down(vk)).fold(0, |held, vk| held | 1 << vk)
    }

    fn check(hwnd: Hwnd) {
        // Darner: the panel has the pointer, free and visible; the click that closed it is not the game's.
        if host::darner::held_out() {
            if !PANEL.swap(true, Relaxed) {
                FOCUS.lock().leave();
            }
            let_go();
            return;
        }
        if PANEL.load(Relaxed) && os::in_front(hwnd) {
            PANEL.store(false, Relaxed);
            let held = held_buttons();
            FOCUS.lock().enter(held, CONFINE.load(Relaxed));
        }
        if FOCUS.lock().away || !os::in_front(hwnd) || MODAL.load(Relaxed) {
            return;
        }
        let play = PLAY.load(Relaxed);
        let want = WANT_OUT.load(Relaxed);
        let hide_play = play && !want;
        if !want && OUT.swap(false, Relaxed) {
            // The menu closed: hidden again, and pinned to the centre if the host had it there.
            let pin = STATE.lock().take_pin();
            os::cursor_back(hwnd, pin);
        }
        let Some(client) = os::client_on_screen(hwnd) else { return };
        if FRAME.load(Relaxed) {
            let over = os::cursor_pos().is_some_and(|[x, y]| x >= client[0] && x < client[2] && y >= client[1] && y < client[3]);
            if !over || os::async_key_down(1) {
                return;
            }
            FRAME.store(false, Relaxed);
        }
        let now = host::sys::now_ms();
        let clip = os::clip_now();
        let confine = CONFINE.load(Relaxed);
        if hide_play {
            if !PLAY_HIDDEN.swap(true, Relaxed) || os::cursor_showing() {
                os::cursor_hide();
            }
            let act = STATE.lock().step_play(now, clip, client, confine);
            if let Act::Clip(pin) = act {
                os::set_cursor_pos(pin[0], pin[1]);
                os::set_clip(Some(pin));
                let got = os::clip_now();
                STATE.lock().set(now, pin, got);
            }
            // Clear any pending refocus pull once we've pinned inside the window.
            let _ = core::mem::take(&mut FOCUS.lock().pull_inside);
            return;
        }
        if PLAY_HIDDEN.swap(false, Relaxed) {
            os::cursor_unhide();
            os::cursor_arrow();
        }
        let unpins = want && clip.is_some_and(pinned);
        // Not held across the Windows calls: they may send this window a message.
        let act = STATE.lock().step(now, clip, client, want, confine);
        match act {
            Act::Keep => {}
            Act::Clip(_) | Act::Open => {
                os::set_clip(if let Act::Clip(r) = act { Some(r) } else { None });
                let got = os::clip_now();
                STATE.lock().set(now, client, got);
            }
        }
        // Windows sometimes delays a new clip on activation. Put an outside cursor back
        // inside once, without waiting for a mouse move or a click on the other monitor.
        let pull_inside = core::mem::take(&mut FOCUS.lock().pull_inside);
        if pull_inside && confine && os::in_front(hwnd) {
            if let Some([x, y]) = os::cursor_pos() {
                if x < client[0] || x >= client[2] || y < client[1] || y >= client[3] {
                    os::set_cursor_pos((client[0] + client[2]) / 2, (client[1] + client[3]) / 2);
                }
            }
        }
        // Shown once per menu, and again when the host pinned (and hid) it meanwhile.
        if want && (!OUT.swap(true, Relaxed) || unpins) {
            os::cursor_show();
            // Not only at the next mouse move: the arrow may have been taken away in play.
            os::cursor_arrow();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_with_buttons_down_requires_a_release_per_button() {
        let mut focus = Refocus::new();
        focus.leave();
        assert!(!focus.button(1, true));
        focus.enter((1 << 1) | (1 << 2), true);
        assert!(focus.pull_inside);
        assert!(!focus.button(2, true));
        assert!(!focus.button(1, false));
        focus.enter(1 << 1, true); // duplicate activation
        assert!(focus.button(1, true));
        assert!(!focus.button(2, true));
        focus.leave();
        focus.enter(1 << 1, false);
        assert!(!focus.pull_inside);
        assert!(focus.button(1, true));
    }

    #[test]
    fn only_the_overlay_exit_key_can_leave_one_short_tap() {
        use crate::config::key_code;
        let mut f = Refocus::new();
        for (name, msg, w, l) in [
            ("Mouse1", 0x0201, 0, 0), ("Mouse1", 0x0203, 0, 0),
            ("Mouse2", 0x0204, 0, 0), ("Mouse3", 0x0207, 0, 0),
            ("Mouse4", 0x020B, 1 << 16, 0), ("Mouse5", 0x020D, 2 << 16, 0),
            ("F6", 0x100, 0x75, 0), ("RCtrl", 0x100, 0x11, 1 << 24),
            ("RAlt", 0x104, 0x12, 1 << 24), ("LShift", 0x100, 0x10, 0x2A << 16),
        ] {
            let key = key_code(name);
            f.watch_overlay(key);
            f.overlay_message(0x0202, 0, 0);
            f.overlay_message(0x020A, 0, 0);
            f.overlay_message(0x100, 0x78, 0);
            assert!(!f.take_overlay_tap(key));
            f.overlay_message(msg, w, l);
            f.overlay_message(msg, w, l);
            assert!(f.take_overlay_tap(key), "{name}");
            assert!(!f.take_overlay_tap(key));
        }
        f.watch_overlay(key_code("F6"));
        f.overlay_message(0x100, 0x75, 1 << 30);
        assert!(!f.take_overlay_tap(key_code("F6")));
    }

    #[test]
    fn overlay_taps_do_not_survive_focus_loss_or_remapping() {
        let mut f = Refocus::new();
        let key = crate::config::key_code("Mouse1");
        f.overlay_message(0x0201, 0, 0);
        f.watch_overlay(key);
        assert!(!f.take_overlay_tap(key));
        f.overlay_message(0x0201, 0, 0);
        f.leave();
        f.overlay_message(0x0201, 0, 0);
        f.enter(1 << 1, true);
        f.overlay_message(0x0201, 0, 0);
        assert!(!f.take_overlay_tap(key));
        f.button(1, false);
        f.overlay_message(0x0201, 0, 0);
        assert!(!f.take_overlay_tap(crate::config::key_code("Mouse2")));
        f.overlay_message(0x0201, 0, 0);
        f.watch_overlay(None);
        assert!(!f.take_overlay_tap(key));
        assert!(!f.game_button(2, true, true));
        assert!(!f.game_button(2, true, false));
        assert!(!f.game_button(2, false, false));
        assert!(f.game_button(2, true, false));
        assert!(!f.game_button(1, false, true));
        assert!(f.game_button(1, true, false));
    }

    /// Two monitors, the second to the left of the main one.
    const DESKTOP: Rect = [-1920, 0, 2560, 1440];
    const LEFT: Rect = [-1920, 0, 0, 1080];
    const MAIN: Rect = [0, 0, 2560, 1440];
    const PIN: Rect = [-960, 540, -959, 541];

    /// One check; the clip afterwards, as Windows would have it.
    fn run(c: &mut Confine, now: u64, clip: Rect, client: Rect, free: bool) -> Rect {
        match c.step(now, Some(clip), client, free, true) {
            Act::Keep => clip,
            Act::Clip(r) => {
                c.set(now, client, Some(r));
                r
            }
            Act::Open => unreachable!(),
        }
    }

    #[test]
    fn a_free_cursor_is_kept_in_the_window() {
        for client in [LEFT, MAIN, [-1500, 200, -220, 920], [-400, 100, 880, 820]] {
            let mut c = Confine::new();
            // The host let it go for the map, again and again.
            for now in 0..5 {
                assert_eq!(run(&mut c, now, DESKTOP, client, false), client);
                assert_eq!(run(&mut c, now, client, client, false), client);
            }
        }
    }

    #[test]
    fn a_pin_stays_in_play_and_goes_in_a_menu() {
        let mut c = Confine::new();
        assert_eq!(run(&mut c, 0, PIN, LEFT, false), PIN);
        assert_eq!(run(&mut c, 1, PIN, LEFT, true), LEFT);
        assert_eq!(run(&mut c, 2, LEFT, LEFT, true), LEFT);
        assert!(c.take_pin(), "the host wants its pin back");
        assert_eq!(run(&mut c, 3, PIN, LEFT, false), PIN);
    }

    #[test]
    fn no_pin_back_when_the_host_let_go_meanwhile() {
        let mut c = Confine::new();
        run(&mut c, 0, PIN, LEFT, true);
        // Pause menu to map: the host opens the clip.
        assert_eq!(run(&mut c, 1, DESKTOP, LEFT, true), LEFT);
        assert!(!c.take_pin());
        assert_eq!(run(&mut c, 2, LEFT, LEFT, false), LEFT);
    }

    #[test]
    fn follows_the_window() {
        let mut c = Confine::new();
        let small = [-1500, 200, -220, 920];
        assert_eq!(run(&mut c, 0, DESKTOP, small, false), small);
        // Larger around the old clip (windowed to borderless), then on the other monitor.
        assert_eq!(run(&mut c, 1, small, LEFT, false), LEFT);
        assert_eq!(run(&mut c, 2, LEFT, MAIN, false), MAIN);
        // A host's pin left behind on the other monitor isn't in the window.
        assert_eq!(run(&mut c, 3, PIN, MAIN, false), MAIN);
    }

    #[test]
    fn a_refused_clip_is_asked_for_again_but_not_at_once() {
        let mut c = Confine::new();
        assert_eq!(c.step(0, Some(DESKTOP), LEFT, false, true), Act::Clip(LEFT));
        c.set(0, LEFT, Some(DESKTOP));
        assert_eq!(c.step(1, Some(DESKTOP), LEFT, false, true), Act::Keep);
        assert_eq!(c.step(RETRY_MS, Some(DESKTOP), LEFT, false, true), Act::Clip(LEFT));
    }

    #[test]
    fn only_its_own_clip_is_taken_away() {
        let mut c = Confine::new();
        assert!(!c.let_go(Some(PIN)));
        run(&mut c, 0, DESKTOP, LEFT, false);
        assert!(!c.let_go(Some(PIN)));
        run(&mut c, 0, DESKTOP, LEFT, false);
        assert!(c.let_go(Some(LEFT)));
        assert!(!c.let_go(Some(LEFT)));
    }

    #[test]
    fn switched_off_it_only_unpins_for_menus() {
        let mut c = Confine::new();
        assert_eq!(c.step(0, Some(DESKTOP), LEFT, false, false), Act::Keep);
        assert_eq!(c.step(0, Some(PIN), LEFT, false, false), Act::Keep);
        assert_eq!(c.step(0, Some(PIN), LEFT, true, false), Act::Open);
        c.set(0, LEFT, Some(DESKTOP));
        assert_eq!(c.step(1, Some(DESKTOP), LEFT, true, false), Act::Keep);
        assert!(c.take_pin());
    }

    #[test]
    fn play_pins_unpinned_cursor_and_unpins_for_map_or_menu() {
        let mut c = Confine::new();
        let pin = center_pin(MAIN);
        assert_eq!(c.step_play(0, Some(DESKTOP), MAIN, true), Act::Clip(pin));
        c.set(0, pin, Some(pin));
        assert_eq!(c.step_play(1, Some(pin), MAIN, true), Act::Keep);
        // Entering the world map (free = false) still unpins our play-pin to the client area.
        assert_eq!(c.step(2, Some(pin), MAIN, false, true), Act::Clip(MAIN));
        c.set(2, MAIN, Some(MAIN));
        // Back to play: re-pins to centre immediately.
        assert_eq!(c.step_play(3, Some(MAIN), MAIN, true), Act::Clip(pin));
        c.set(3, pin, Some(pin));
        // Focus loss releases our play-pin.
        assert!(c.let_go(Some(pin)));
    }

    #[test]
    fn play_leaves_host_pin_alone() {
        let mut c = Confine::new();
        assert_eq!(c.step_play(0, Some(PIN), LEFT, true), Act::Keep);
        assert!(!c.let_go(Some(PIN)));
    }
}
