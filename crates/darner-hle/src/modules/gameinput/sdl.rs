//! Host pads through SDL3's gamepad API: XInput's pads, and those XInput
//! does not see, the DualShock 4 and the DualSense over USB and Bluetooth.
//! `SDL3.dll` is loaded at run time from the folder `DARNER_SDL_PATH` names,
//! else from beside the executable; without it, or when SDL's gamepads do
//! not start, the pads come from XInput (`super::host`). The keyboard is
//! read as with XInput (`host::keys`).
//!
//! One thread owns SDL. It starts it, then every [`TICK`] updates the pads,
//! opens those that came and closes those that went, writes each slot's
//! state into a snapshot, and applies the motor speeds the title asked for.
//! [`Sdl::pad`] reads the snapshot and never calls SDL. Pads take the lowest
//! free slot in the order SDL lists them (the order they connected); a slot
//! is free again when its pad goes. A pad beyond the slots gets one when
//! one is free.
//!
//! SDL has no packet number: the thread counts the changes of each pad's
//! state it sees, and that count stands in for XInput's in the counters and
//! the edge lines ([`super::Packets`]): it rises by more than one between
//! two polls when the pad changed more than once between them.
//!
//! SDL's video subsystem is not started, so SDL makes no window to show;
//! its joystick code makes message-only windows, which no enumeration of
//! windows lists.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::mpsc::{RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

use super::{
    A, B, DOWN, KeyState, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PADS, Packets, PadState, RIGHT,
    RIGHT_SHOULDER, RIGHT_STICK, Rumbler, Source, UP, VIEW, X, Y, host, lock,
};
use super::hotkeys::{CREATE, GUIDE, MISC, PADDLE_L1, PADDLE_L2, PADDLE_R1, PADDLE_R2, TOUCHPAD};

/// `SDL_GamepadType`s of the PlayStation pads whose Back is Create/Share
/// (PS4, PS5): ours there (`super::hotkeys::CREATE`), the touchpad is Select.
const SDL_GAMEPAD_TYPE_PS4: c_int = 5;
const SDL_GAMEPAD_TYPE_PS5: c_int = 6;

fn create_back(kind: c_int) -> bool {
    matches!(kind, SDL_GAMEPAD_TYPE_PS4 | SDL_GAMEPAD_TYPE_PS5)
}

/// The bits of one reading: on PlayStation pads Back (Create) is ours, View
/// only with `DARNER_PS_CREATE_SELECT=1`; the touchpad click also sets its bit.
fn pad_bits(buttons: u32, back: bool, touchpad: bool, sony: bool) -> u32 {
    let mut bits = buttons;
    if touchpad {
        bits |= VIEW | TOUCHPAD;
    }
    if back {
        if sony {
            bits |= CREATE;
            if super::hotkeys::create_is_select() {
                bits |= VIEW;
            }
        } else {
            bits |= VIEW;
        }
    }
    bits
}

/// The thread's period. XInput is read at each poll (`super::POLL`, 8 ms);
/// a snapshot is at most this much older than SDL's state when a poll
/// reads it.
const TICK: Duration = Duration::from_millis(1);
/// How long the hub's start waits for SDL to start before it gives up on it.
const START_WAIT: Duration = Duration::from_secs(10);
/// SDL runs a rumble for a duration; the title, as XInput, sets a speed
/// that holds until the next. A speed is sent for this long and sent again
/// after [`RUMBLE_RESEND`] (SDL then only moves its end), so it holds until
/// the title changes it, and ends by itself should this thread stop.
const RUMBLE_HOLD_MS: u32 = 2000;
const RUMBLE_RESEND: Duration = Duration::from_secs(1);
/// A trigger at least this far down (of 32767) counts as down in the edge
/// lines: half way, as XInput's 128 of 255.
const TRIGGER_DOWN: i16 = 16384;

const SDL_INIT_GAMEPAD: u32 = 0x2000;

/// `SDL_GamepadButton` by position (south: Xbox A, PlayStation cross), and
/// our bit for it. Touchpad click (20) maps to `VIEW` alongside Back (4),
/// matching native PlayStation HID (`super::playstation`). Guide, misc and
/// the four paddles are read as ours (`super::hotkeys::EXTRA`), for the
/// controller bindings only: never given to the title.
const BUTTONS: [(c_int, u32); 19] = [
    (0, A), // south
    (1, B), // east
    (2, X), // west
    (3, Y), // north
    (6, MENU), // start
    (7, LEFT_STICK),
    (8, RIGHT_STICK),
    (9, LEFT_SHOULDER),
    (10, RIGHT_SHOULDER),
    (11, UP),
    (12, DOWN),
    (13, LEFT),
    (14, RIGHT),
    (5, GUIDE),
    // SDL_GAMEPAD_BUTTON_MISC1: Xbox Series Share, DualSense mute, Switch capture.
    (15, MISC),
    // SDL_GAMEPAD_BUTTON_RIGHT_PADDLE1, LEFT_PADDLE1, RIGHT_PADDLE2, LEFT_PADDLE2.
    (16, PADDLE_R1),
    (17, PADDLE_L1),
    (18, PADDLE_R2),
    (19, PADDLE_L2),
];
/// Back (Xbox View, PlayStation Create) and the touchpad click: [`pad_bits`].
const BACK: c_int = 4;
const TOUCHPAD_CLICK: c_int = 20;
/// `SDL_GamepadAxis`: left x and y, right x and y, left and right trigger.
const AXES: usize = 6;

/// SDL's hints for a process that is not SDL's app, set before it starts
/// (`SDL_hints.h`).
const HINTS: [(&CStr, &CStr); 3] = [
    // SDL would set the system timer to 1 ms for the process: the title's
    // timing would then differ with SDL3.dll there or not.
    (c"SDL_TIMER_RESOLUTION", c"0"),
    // SDL would turn SIGINT and SIGTERM into a quit event nobody here reads
    // (documented for POSIX; set wherever).
    (c"SDL_NO_SIGNAL_HANDLERS", c"1"),
    // The pads are read whatever window has focus, as XInput reads them;
    // focus is the layer's to judge (the keyboard's).
    (c"SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", c"1"),
];

/// With Darner's own PlayStation reader on: SDL's own drivers for the DualShock 4
/// and DualSense stay off, so that SDL neither opens them nor sends them its own
/// light bar and motor reports; Darner's reader keeps their adaptive triggers,
/// light bar and haptics, which SDL would not give.
const PLAYSTATION_HINTS: [(&CStr, &CStr); 2] = [(c"SDL_JOYSTICK_HIDAPI_PS4", c"0"), (c"SDL_JOYSTICK_HIDAPI_PS5", c"0")];

/// Whether Darner reads the DualSense and DualShock 4 itself (`DARNER_DUALSENSE`
/// not `0`): then SDL leaves them out and they fill the slots SDL leaves empty,
/// as where XInput reads the pads.
fn native_playstation() -> bool {
    super::playstation::mode() != super::playstation::Mode::Off
}

type Gamepad = *mut c_void;
type Export = unsafe extern "system" fn() -> isize;

/// The SDL functions used, with their signatures from SDL 3.4's headers.
macro_rules! api {
    ($($field:ident: $name:literal => $ty:ty,)*) => {
        struct Api {
            $($field: $ty,)*
        }

        impl Api {
            fn bind(find: impl Fn(&CStr) -> Result<Export, String>) -> Result<Api, String> {
                Ok(Api {
                    $($field: {
                        let f = find($name)?;
                        // SAFETY: SDL's export of that name, of that signature.
                        unsafe { std::mem::transmute::<Export, $ty>(f) }
                    },)*
                })
            }
        }
    };
}

api! {
    get_version: c"SDL_GetVersion" => unsafe extern "C" fn() -> c_int,
    set_main_ready: c"SDL_SetMainReady" => unsafe extern "C" fn(),
    set_hint: c"SDL_SetHint" => unsafe extern "C" fn(*const c_char, *const c_char) -> bool,
    init: c"SDL_Init" => unsafe extern "C" fn(u32) -> bool,
    quit: c"SDL_Quit" => unsafe extern "C" fn(),
    get_error: c"SDL_GetError" => unsafe extern "C" fn() -> *const c_char,
    free: c"SDL_free" => unsafe extern "C" fn(*mut c_void),
    set_joystick_events_enabled: c"SDL_SetJoystickEventsEnabled" => unsafe extern "C" fn(bool),
    set_gamepad_events_enabled: c"SDL_SetGamepadEventsEnabled" => unsafe extern "C" fn(bool),
    update_gamepads: c"SDL_UpdateGamepads" => unsafe extern "C" fn(),
    get_gamepads: c"SDL_GetGamepads" => unsafe extern "C" fn(*mut c_int) -> *mut u32,
    open_gamepad: c"SDL_OpenGamepad" => unsafe extern "C" fn(u32) -> Gamepad,
    close_gamepad: c"SDL_CloseGamepad" => unsafe extern "C" fn(Gamepad),
    gamepad_connected: c"SDL_GamepadConnected" => unsafe extern "C" fn(Gamepad) -> bool,
    get_gamepad_name: c"SDL_GetGamepadName" => unsafe extern "C" fn(Gamepad) -> *const c_char,
    get_gamepad_button: c"SDL_GetGamepadButton" => unsafe extern "C" fn(Gamepad, c_int) -> bool,
    get_gamepad_axis: c"SDL_GetGamepadAxis" => unsafe extern "C" fn(Gamepad, c_int) -> i16,
    rumble_gamepad: c"SDL_RumbleGamepad" => unsafe extern "C" fn(Gamepad, u16, u16, u32) -> bool,
    get_gamepad_type_for_id: c"SDL_GetGamepadTypeForID" => unsafe extern "C" fn(u32) -> c_int,
    get_gamepad_vendor_for_id: c"SDL_GetGamepadVendorForID" => unsafe extern "C" fn(u32) -> u16,
    get_gamepad_product_for_id: c"SDL_GetGamepadProductForID" => unsafe extern "C" fn(u32) -> u16,
}

/// Why a pad SDL lists is left out, if it is: F1 > Controls' STADIA
/// CONTROLLER (`DARNER_HID_PADS=0`) and OTHER CONTROLLERS
/// (`DARNER_GENERIC_PADS=0`), as where XInput reads the pads
/// (`super::stadia`, `super::generic`). `kind` is SDL's `SDL_GamepadType`:
/// 2 and 3 the Xbox pads, 4 to 6 the PlayStation ones; any other is an
/// other controller.
fn left_out(kind: c_int, vendor: u16, product: u16, generic: bool, stadia: bool, playstation: bool) -> Option<&'static str> {
    if playstation && super::playstation::Sony::of(vendor, product).is_some() {
        return Some("read by Darner's own PlayStation reader");
    }
    if super::stadia::is_stadia_ids(vendor, product) {
        return (!stadia).then_some("DARNER_HID_PADS=0");
    }
    (!generic && !(2..=6).contains(&kind)).then_some("DARNER_GENERIC_PADS=0")
}

impl Api {
    /// `SDL3.dll` from `DARNER_SDL_PATH`'s folder or the executable's, and its
    /// path.
    fn load() -> Result<(Api, PathBuf), String> {
        let folder = match std::env::var_os("DARNER_SDL_PATH").filter(|p| !p.is_empty()) {
            Some(folder) => PathBuf::from(folder),
            None => std::env::current_exe()
                .map_err(|e| format!("no SDL3.dll: the executable's folder is not known ({e})"))?
                .parent()
                .map(PathBuf::from)
                .unwrap_or_default(),
        };
        let path = folder.join("SDL3.dll");
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a terminated path.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return Err(format!(
                "SDL3.dll not loaded from {} ({}; DARNER_SDL_PATH names its folder)",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
        let api = Api::bind(|name| {
            // SAFETY: a loaded module and a terminated name.
            unsafe { GetProcAddress(module, name.as_ptr().cast()) }
                .ok_or_else(|| format!("{} has no {}", path.display(), name.to_string_lossy()))
        })?;
        Ok((api, path))
    }

    /// SDL's message for the last error on this thread.
    fn error(&self) -> String {
        // SAFETY: SDL's own string, valid until its next call on this thread.
        unsafe { text((self.get_error)()) }
    }

    /// The pads SDL lists now, in the order they connected; `None` when SDL
    /// fails to say.
    fn gamepads(&self) -> Option<Vec<u32>> {
        let mut count = 0;
        // SAFETY: room for the count.
        let list = unsafe { (self.get_gamepads)(&mut count) };
        if list.is_null() {
            return None;
        }
        // SAFETY: SDL's array of `count` ids, freed with SDL_free.
        let ids = unsafe { std::slice::from_raw_parts(list, count.max(0) as usize) }.to_vec();
        // SAFETY: as above.
        unsafe { (self.free)(list.cast()) };
        Some(ids)
    }
}

/// A C string of SDL's, or "" for none.
///
/// # Safety
/// `s` is null or a terminated string.
unsafe fn text(s: *const c_char) -> String {
    if s.is_null() {
        String::new()
    } else {
        // SAFETY: the caller's.
        unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
    }
}

/// A slot's pad as the poll reads it.
#[derive(Clone, Copy)]
struct Snapshot {
    sony: bool,
    state: PadState,
    /// What is down, in [`Packets`]' layout.
    down: u32,
    /// The changes of the slot's state the thread has seen.
    changes: u32,
}

/// Between the thread and the source.
struct Shared {
    pads: Mutex<[Option<Snapshot>; PADS]>,
    /// The motor speeds the title asked for last per slot (low, high) that
    /// the thread has not sent yet.
    rumble: Mutex<[Option<(u16, u16)>; PADS]>,
}

/// The source: SDL's pads, the keyboard as with XInput.
pub(super) struct Sdl {
    shared: Arc<Shared>,
    packets: Packets,
    /// The native PlayStation pads, read at slot 0's poll.
    playstation: Vec<(u64, PadState)>,
}

impl Source for Sdl {
    fn pad(&mut self, slot: usize) -> Option<PadState> {
        if slot == 0 {
            if native_playstation() {
                super::playstation::pads_into(&mut self.playstation);
            } else {
                self.playstation.clear();
            }
        }
        let pads = *lock(&self.shared.pads);
        if let Some(pad) = pads[slot] {
            host::ps_slot(slot, u64::MAX);
            self.packets.read(slot, pad.changes, pad.down, &pad.state);
            return Some(pad.state);
        }
        self.packets.gone(slot);
        // Then the native PlayStation pads, in the slots SDL leaves empty.
        let empty_before = pads[..slot].iter().filter(|p| p.is_none()).count();
        if let Some(&(id, pad)) = self.playstation.get(empty_before) {
            host::ps_slot(slot, id);
            super::ACTIVITY.observe(slot, &pad, super::now());
            if pad.pressed() {
                super::note_input(super::LastInput::PlayStationPad);
            }
            return Some(pad);
        }
        host::ps_slot(slot, u64::MAX);
        None
    }

    fn keys(&mut self) -> Vec<KeyState> {
        host::keys()
    }

    /// Leaves the speeds for the thread, which owns SDL.
    fn rumbler(&self) -> Rumbler {
        let shared = self.shared.clone();
        Box::new(move |slot, low, high| {
            let id = host::ps_slot_id(slot);
            if id == u64::MAX {
                lock(&shared.rumble)[slot] = Some((low, high));
            } else {
                super::playstation::rumble(id, low, high);
            }
        })
    }
}

/// Starts SDL on a thread of its own and, once its gamepads run and the pads
/// there are open, the source over them; why not, when it does not start.
pub(super) fn start() -> Result<Box<dyn Source>, String> {
    Ok(Box::new(Sdl { shared: shared_pads()?, packets: Packets::default(), playstation: Vec::new() }))
}

// The startup picker and title must never run competing SDL event pumps.
#[cfg(windows)]
pub(super) fn picker_input(pad: &mut super::MenuPad) {
    static SDL: std::sync::OnceLock<Option<Arc<Shared>>> = std::sync::OnceLock::new();
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let _ = std::thread::Builder::new().name("picker SDL".into()).spawn(|| {
            let _ = SDL.set(shared_pads().ok());
        });
    });
    if let Some(Some(shared)) = SDL.get() {
        for snapshot in lock(&shared.pads).iter().flatten() {
            pad.playstation |= snapshot.sony;
            let state = snapshot.state;
            super::menu_pad_from(state.buttons, state.left_x, state.left_y, pad);
        }
    }
}

fn shared_pads() -> Result<Arc<Shared>, String> {
    static SHARED: std::sync::OnceLock<Arc<Shared>> = std::sync::OnceLock::new();
    static START: Mutex<()> = Mutex::new(());
    let _guard = lock(&START);
    if let Some(shared) = SHARED.get() {
        return Ok(shared.clone());
    }
    let shared = Arc::new(Shared {
        pads: Mutex::new([None; PADS]),
        rumble: Mutex::new([None; PADS]),
    });
    // Unbuffered: a thread that starts after the wait gave up finds no one
    // to tell, and stops SDL.
    let (ready, started) = std::sync::mpsc::sync_channel(0);
    let theirs = shared.clone();
    std::thread::spawn(move || {
        darner_tracy::thread_name("gameinput: sdl");
        run(ready, &theirs);
    });
    match started.recv_timeout(START_WAIT) {
        Ok(Ok(what)) => {
            tracing::info!("host pads: from {what}");
            let _ = SHARED.set(shared.clone());
            Ok(shared)
        }
        Ok(Err(why)) => Err(why),
        Err(RecvTimeoutError::Timeout) => Err(format!(
            "SDL's gamepads did not start within {} s",
            START_WAIT.as_secs()
        )),
        Err(RecvTimeoutError::Disconnected) => Err("SDL's thread ended before SDL started".into()),
    }
}

/// SDL loaded, its hints set and its gamepads started.
fn sdl() -> Result<(Api, String), String> {
    let (api, path) = Api::load()?;
    // SAFETY: SDL's functions, called on the one thread that calls SDL, with
    // terminated strings.
    unsafe {
        // SDL_Init refuses a process whose entry point is not SDL's without it.
        (api.set_main_ready)();
        for (name, value) in HINTS {
            (api.set_hint)(name.as_ptr(), value.as_ptr());
        }
        if native_playstation() {
            for (name, value) in PLAYSTATION_HINTS {
                (api.set_hint)(name.as_ptr(), value.as_ptr());
            }
        }
        if !(api.init)(SDL_INIT_GAMEPAD) {
            let why = api.error();
            (api.quit)();
            return Err(format!("SDL's gamepads did not start: {why}"));
        }
        // Nothing reads SDL's events here: the state is read from the pads.
        (api.set_joystick_events_enabled)(false);
        (api.set_gamepad_events_enabled)(false);
    }
    // SAFETY: as above.
    let version = unsafe { (api.get_version)() };
    let what = format!(
        "SDL {}.{}.{} ({})",
        version / 1_000_000,
        version / 1000 % 1000,
        version % 1000,
        path.display()
    );
    Ok((api, what))
}

/// A pad SDL opened, in a slot.
struct Pad {
    id: u32,
    gamepad: Gamepad,
    name: String,
    /// A PlayStation pad: its Back is Create ([`create_back`]).
    sony: bool,
    raw: Raw,
    /// The speeds being held, and when they were last sent.
    rumble: Option<((u16, u16), Instant)>,
}

/// A pad's state as SDL gives it: our button bits, the axes.
#[derive(Clone, Copy, Default, PartialEq)]
struct Raw {
    buttons: u32,
    axes: [i16; AXES],
}

fn buttons_from(mut pressed: impl FnMut(c_int) -> bool) -> u32 {
    BUTTONS
        .iter()
        .filter(|&&(button, _)| pressed(button))
        .fold(0, |all, (_, bit)| all | bit)
}

impl Raw {
    fn read(api: &Api, gamepad: Gamepad, sony: bool) -> Raw {
        // SAFETY: an open gamepad and SDL's button and axis numbers.
        unsafe {
            let down = |button| (api.get_gamepad_button)(gamepad, button);
            Raw {
                buttons: pad_bits(buttons_from(down), down(BACK), down(TOUCHPAD_CLICK), sony),
                axes: std::array::from_fn(|axis| (api.get_gamepad_axis)(gamepad, axis as c_int)),
            }
        }
    }

    /// Raw values, no dead zone, as XInput's (`host::convert`): sticks -1
    /// to 1 with up positive (SDL's y is positive down), triggers 0 to 1.
    fn state(&self) -> PadState {
        let [
            left_x,
            left_y,
            right_x,
            right_y,
            left_trigger,
            right_trigger,
        ] = self.axes.map(f32::from);
        let stick = |v: f32| (v / 32767.0).clamp(-1.0, 1.0);
        let trigger = |v: f32| (v / 32767.0).clamp(0.0, 1.0);
        PadState {
            buttons: self.buttons,
            left_trigger: trigger(left_trigger),
            right_trigger: trigger(right_trigger),
            left_x: stick(left_x),
            left_y: stick(-left_y),
            right_x: stick(right_x),
            right_y: stick(-right_y),
        }
    }

    /// What is down, in [`Packets`]' layout: XInput's button bits, the
    /// triggers past half way above them.
    fn down(&self) -> u32 {
        u32::from(host::xinput_buttons(self.buttons))
            | u32::from(self.axes[4] >= TRIGGER_DOWN) << 16
            | u32::from(self.axes[5] >= TRIGGER_DOWN) << 17
    }
}

/// What the thread keeps across ticks.
struct Thread<'a> {
    api: Api,
    shared: &'a Shared,
    pads: [Option<Pad>; PADS],
    /// Per slot, the changes of its state seen, a pad coming counting as
    /// one: it only rises, whichever pad is in the slot.
    changes: [u32; PADS],
    /// Pads SDL did not open, not tried again while it lists them.
    refused: Vec<u32>,
    /// The `darner_core::live` generation `refused` was decided at: F1's
    /// OTHER CONTROLLERS and STADIA CONTROLLER decide again when it moves.
    decided_at: u64,
    /// SDL refused a rumble (said once).
    rumble_refused: bool,
}

/// The thread that owns SDL: starts it, tells `ready` how it went, then
/// ticks for as long as the process runs.
fn run(ready: SyncSender<Result<String, String>>, shared: &Shared) {
    let (api, what) = match sdl() {
        Ok(started) => started,
        Err(why) => {
            let _ = ready.send(Err(why));
            return;
        }
    };
    let mut thread = Thread {
        api,
        shared,
        pads: [const { None }; PADS],
        changes: [0; PADS],
        refused: Vec::new(),
        decided_at: darner_core::live::generation(),
        rumble_refused: false,
    };
    // The first poll sees the pads there are.
    thread.tick();
    if ready.send(Ok(what)).is_err() {
        thread.stop();
        return;
    }
    loop {
        std::thread::sleep(TICK);
        thread.tick();
    }
}

impl Thread<'_> {
    fn tick(&mut self) {
        pump();
        // SAFETY: SDL's call, on its thread.
        unsafe { (self.api.update_gamepads)() };
        self.plug();
        self.read();
        self.rumble();
    }

    /// Closes the pads that went, opens those that came.
    fn plug(&mut self) {
        let Some(listed) = self.api.gamepads() else {
            return;
        };
        let now = darner_core::live::generation();
        let redecide = now != self.decided_at;
        if redecide {
            self.decided_at = now;
            self.refused.clear();
        }
        for slot in 0..PADS {
            let Some(pad) = &self.pads[slot] else {
                continue;
            };
            // SAFETY: an open gamepad.
            let connected = listed.contains(&pad.id) && unsafe { (self.api.gamepad_connected)(pad.gamepad) };
            let dropped = if redecide && connected {
                let id = pad.id;
                // SAFETY: an id SDL listed; plain queries.
                let (kind, vendor, product) = unsafe {
                    (
                        (self.api.get_gamepad_type_for_id)(id),
                        (self.api.get_gamepad_vendor_for_id)(id),
                        (self.api.get_gamepad_product_for_id)(id),
                    )
                };
                left_out(kind, vendor, product, super::generic::enabled(), super::stadia::wanted(), native_playstation())
            } else {
                None
            };
            if connected && dropped.is_none() {
                continue;
            }
            match dropped {
                Some(why) => {
                    tracing::info!(slot, "host pads: let go ({why}): {}", pad.name);
                    self.refused.push(pad.id);
                }
                None => tracing::info!(slot, "host pads: disconnected: {}", pad.name),
            }
            // SAFETY: an open gamepad, closed once.
            unsafe { (self.api.close_gamepad)(pad.gamepad) };
            self.pads[slot] = None;
            lock(&self.shared.pads)[slot] = None;
        }
        self.refused.retain(|id| listed.contains(id));
        for id in listed {
            if self.refused.contains(&id) || self.pads.iter().flatten().any(|p| p.id == id) {
                continue;
            }
            let Some(slot) = self.pads.iter().position(Option::is_none) else {
                return;
            };
            // SAFETY: an id SDL listed; plain queries.
            let (kind, vendor, product) = unsafe {
                (
                    (self.api.get_gamepad_type_for_id)(id),
                    (self.api.get_gamepad_vendor_for_id)(id),
                    (self.api.get_gamepad_product_for_id)(id),
                )
            };
            if let Some(why) = left_out(kind, vendor, product, super::generic::enabled(), super::stadia::wanted(), native_playstation()) {
                tracing::info!(id, "host pads: {vendor:04X}:{product:04X} left out ({why})");
                self.refused.push(id);
                continue;
            }
            // SAFETY: an id SDL listed.
            let gamepad = unsafe { (self.api.open_gamepad)(id) };
            if gamepad.is_null() {
                tracing::warn!(
                    id,
                    "host pads: SDL did not open a pad, it is left out: {}",
                    self.api.error()
                );
                self.refused.push(id);
                continue;
            }
            // SAFETY: an open gamepad; its name or null.
            let name = unsafe { text((self.api.get_gamepad_name)(gamepad)) };
            tracing::info!(slot, "host pads: connected: {name}");
            let sony = create_back(kind);
            let raw = Raw::read(&self.api, gamepad, sony);
            self.pads[slot] = Some(Pad {
                id,
                gamepad,
                name,
                sony,
                raw,
                rumble: None,
            });
            self.changes[slot] = self.changes[slot].wrapping_add(1);
            lock(&self.shared.pads)[slot] = Some(Snapshot {
                sony,
                state: raw.state(),
                down: raw.down(),
                changes: self.changes[slot],
            });
        }
    }

    /// The open pads' states into the snapshot.
    fn read(&mut self) {
        let mut changed = [None; PADS];
        for (slot, pad) in self.pads.iter_mut().enumerate() {
            let Some(pad) = pad else {
                continue;
            };
            let raw = Raw::read(&self.api, pad.gamepad, pad.sony);
            if raw != pad.raw {
                pad.raw = raw;
                self.changes[slot] = self.changes[slot].wrapping_add(1);
                changed[slot] = Some(Snapshot {
                    sony: pad.sony,
                    state: raw.state(),
                    down: raw.down(),
                    changes: self.changes[slot],
                });
            }
        }
        if changed.iter().any(Option::is_some) {
            let mut snapshot = lock(&self.shared.pads);
            for (slot, pad) in changed.into_iter().enumerate() {
                if pad.is_some() {
                    snapshot[slot] = pad;
                }
            }
        }
    }

    /// Sends the speeds the title asked for, and again those held (a request
    /// for an empty slot is dropped, as XInput's fails); 0, 0 stops.
    fn rumble(&mut self) {
        let asked = std::mem::take(&mut *lock(&self.shared.rumble));
        for (slot, pad) in self.pads.iter_mut().enumerate() {
            let Some(pad) = pad else {
                continue;
            };
            let held = pad
                .rumble
                .filter(|(_, sent)| sent.elapsed() >= RUMBLE_RESEND)
                .map(|(speeds, _)| speeds);
            let Some(speeds @ (low, high)) = asked[slot].or(held) else {
                continue;
            };
            let stop = speeds == (0, 0);
            // SAFETY: an open gamepad.
            let sent = unsafe {
                (self.api.rumble_gamepad)(
                    pad.gamepad,
                    low,
                    high,
                    if stop { 0 } else { RUMBLE_HOLD_MS },
                )
            };
            if !sent && !self.rumble_refused {
                self.rumble_refused = true;
                tracing::warn!(
                    slot,
                    "host pads: SDL refused a rumble, the pad stays still: {}",
                    self.api.error()
                );
            }
            pad.rumble = (!stop).then(|| (speeds, Instant::now()));
        }
    }

    /// Closes the pads and stops SDL.
    fn stop(&mut self) {
        for pad in self.pads.iter_mut().filter_map(Option::take) {
            // SAFETY: an open gamepad, closed once.
            unsafe { (self.api.close_gamepad)(pad.gamepad) };
        }
        // SAFETY: SDL's call, on the thread that started it.
        unsafe { (self.api.quit)() };
    }
}

/// The messages of this thread's windows: any window SDL made on it gets
/// them here, as an app's event loop would give them.
fn pump() {
    // SAFETY: room for a message; a message taken is handed on as is.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f1_leaves_out_other_controllers_and_the_stadia_controller() {
        // Xbox 360, Xbox One, PS3, PS4, PS5: never left out.
        for kind in 2..=6 {
            assert_eq!(left_out(kind, 0x045E, 0x0B13, false, false, false), None);
        }
        // Unknown, standard, Switch Pro: other controllers.
        for kind in [0, 1, 7] {
            assert_eq!(left_out(kind, 0x057E, 0x2009, true, false, false), None);
            assert_eq!(left_out(kind, 0x057E, 0x2009, false, true, false), Some("DARNER_GENERIC_PADS=0"));
        }
        // The Stadia controller follows its own row, whatever the other.
        assert_eq!(left_out(1, 0x18D1, 0x9400, false, true, false), None);
        assert_eq!(left_out(1, 0x18D1, 0x9400, true, false, false), Some("DARNER_HID_PADS=0"));
    }

    #[test]
    fn sony_pads_are_left_to_darner_s_own_reader_when_it_is_on() {
        // DualSense and DualShock 4: Darner's reader, unless DARNER_DUALSENSE=0.
        for (product, kind) in [(0x0CE6, 6), (0x0DF2, 6), (0x09CC, 5)] {
            assert_eq!(left_out(kind, 0x054C, product, true, true, true), Some("read by Darner's own PlayStation reader"));
            assert_eq!(left_out(kind, 0x054C, product, true, true, false), None);
        }
        // A PS-type pad of another maker, or a DualShock 3, stays with SDL.
        assert_eq!(left_out(5, 0x0F0D, 0x00EE, true, true, true), None);
        assert_eq!(left_out(4, 0x054C, 0x0268, true, true, true), None);
    }

    #[test]
    fn guide_misc_and_the_paddles_are_read_as_ours_and_leave_no_xinput_bits() {
        // SDL_GamepadButton: guide 5, misc1 15, right/left paddle1 16/17, right/left paddle2 18/19.
        let bits = buttons_from(|b| matches!(b, 5 | 15 | 16 | 17 | 18 | 19));
        assert_eq!(bits, GUIDE | MISC | PADDLE_R1 | PADDLE_L1 | PADDLE_R2 | PADDLE_L2);
        assert_eq!(bits & !super::super::hotkeys::OURS, 0, "none reaches the title");
        let raw = Raw { buttons: bits, axes: [0; AXES] };
        assert_eq!(raw.down(), 0);
    }

    #[test]
    fn xbox_back_is_view_playstation_back_is_create_and_the_touchpad_is_select() {
        // Xbox (not Sony): Back is View; the touchpad never comes.
        assert_eq!(pad_bits(0, true, false, false), VIEW);
        // PlayStation: Create is ours, not the title's View.
        assert_eq!(pad_bits(0, true, false, true), CREATE);
        // The touchpad click is Select, with its own bit for hotkeys.
        assert_eq!(pad_bits(0, false, true, true), VIEW | TOUCHPAD);
        assert_eq!(pad_bits(A, true, true, true), A | CREATE | VIEW | TOUCHPAD);
        assert!(create_back(SDL_GAMEPAD_TYPE_PS5) && create_back(SDL_GAMEPAD_TYPE_PS4));
        assert!(!create_back(2) && !create_back(3), "Xbox 360 and Xbox One");

        let raw = Raw { buttons: pad_bits(0, false, true, true), axes: [0; AXES] };
        assert_eq!(raw.state().buttons & VIEW, VIEW);
        // XINPUT_GAMEPAD_BACK (0x0020) is reflected in edge-line `down()`; ours leave nothing.
        assert_eq!(raw.down(), 0x0020);
        let create_only = Raw { buttons: pad_bits(0, true, false, true), axes: [0; AXES] };
        assert_eq!(create_only.down(), 0);
    }

    #[test]
    fn unmapped_sdl_buttons_do_not_leak_bits() {
        // Misc2+ (21..=25) are not read; Guide (5), Misc1 (15) and the paddles
        // (16..=19) only as ours (`hotkeys::EXTRA`), never as the title's.
        assert_eq!(buttons_from(|b| matches!(b, 21..=25)), 0);
        assert_eq!(buttons_from(|b| matches!(b, 5 | 15..=19)) & !super::super::hotkeys::OURS, 0);
        assert_eq!(buttons_from(|b| b == 0 || b == 6 || b == 4 || b == 20), A | MENU, "Back and the touchpad: pad_bits");
    }
}
