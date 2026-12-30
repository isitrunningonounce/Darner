//! All pads through SDL3's gamepad API, if there is an `SDL3.dll`: Xbox pads, Switch, 8BitDo, Stadia and generic ones, with their motors and the
//! buttons no Xbox pad has. Looked for in `DARNER_SDL_PATH`'s folder, beside the program, in the folder above and where `darner setup` puts it (`sdl3` in the Darner folder). Without it the pads come from
//! [`crate::xinput`], [`crate::generic`] and [`crate::stadia`]. (Darner's `gameinput/sdl.rs`, GPL-3.0-or-later.)
//!
//! One thread owns SDL: every [`TICK`] it updates the pads, opens those that came and closes those that went, writes what each reads into a
//! snapshot, and turns the motors. The game's thread only reads the snapshot. SDL's video part is not started, so it shows no window.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::{Acquire, Release}};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

use crate::feedback::Motors;
use crate::pad::{
    A, B, CREATE, DOWN, GUIDE, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, MISC, PADDLE_L1, PADDLE_L2, PADDLE_R1, PADDLE_R2, PADS, PadState, RIGHT,
    RIGHT_SHOULDER, RIGHT_STICK, TOUCHPAD, UP, VIEW, X, Y,
};
use crate::pads;
use crate::playstation;

/// `SDL_GamepadType`s of the PlayStation pads whose Back is Create/Share
/// (PS4, PS5): ours there ([`CREATE`]), the touchpad is Select.
const SDL_GAMEPAD_TYPE_PS4: c_int = 5;
const SDL_GAMEPAD_TYPE_PS5: c_int = 6;
/// `SDL_GamepadType`s of Nintendo's Switch Pro Controller and a combined
/// pair of Joy-Cons: their face labels are Nintendo's.
const SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_PRO: c_int = 7;
const SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_PAIR: c_int = 10;

fn create_back(kind: c_int) -> bool {
    matches!(kind, SDL_GAMEPAD_TYPE_PS4 | SDL_GAMEPAD_TYPE_PS5)
}

fn nintendo_kind(kind: c_int) -> bool {
    matches!(
        kind,
        SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_PRO | SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_PAIR
    )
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
            if create_is_select() {
                bits |= VIEW;
            }
        } else {
            bits |= VIEW;
        }
    }
    bits
}

/// Whether Create gives the game's View as well (`DARNER_PS_CREATE_SELECT=1`).
fn create_is_select() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("DARNER_PS_CREATE_SELECT").is_ok_and(|v| v.trim() == "1"));
    *ON
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The thread's period: a snapshot is at most this much older than SDL's state.
const TICK: Duration = Duration::from_millis(1);
/// SDL runs a rumble for a duration; the title, as XInput, sets a speed
/// that holds until the next. A speed is sent for this long and sent again
/// after [`RUMBLE_RESEND`] (SDL then only moves its end), so it holds until
/// the title changes it, and ends by itself should this thread stop.
const RUMBLE_HOLD_MS: u32 = 2000;
const RUMBLE_RESEND: Duration = Duration::from_secs(1);
const SDL_INIT_GAMEPAD: u32 = 0x2000;

/// `SDL_GamepadButton` by position (south: Xbox A, PlayStation cross), and
/// our bit for it. Touchpad click (20) maps to `VIEW` alongside Back (4),
/// matching native PlayStation HID ([`playstation`]). Guide, misc and
/// the four paddles are read as ours ([`crate::pad::EXTRA`]), for the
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

/// With our own PlayStation reader on: SDL's own drivers for the DualShock 4
/// and DualSense stay off, so that SDL neither opens them nor sends them its own
/// light bar and motor reports; Darner's reader keeps their adaptive triggers,
/// light bar and haptics, which SDL would not give.
const PLAYSTATION_HINTS: [(&CStr, &CStr); 2] = [(c"SDL_JOYSTICK_HIDAPI_PS4", c"0"), (c"SDL_JOYSTICK_HIDAPI_PS5", c"0")];

/// Whether Darner reads the DualSense and DualShock 4 itself (`DARNER_DUALSENSE`
/// not `0`): then SDL leaves them out and they fill the slots SDL leaves empty,
/// as where XInput reads the pads.
fn native_playstation() -> bool {
    playstation::mode() != playstation::Mode::Off
}

pub(crate) mod gyro;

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
    set_sensor: c"SDL_SetGamepadSensorEnabled" => unsafe extern "C" fn(Gamepad, c_int, bool) -> bool,
    sensor_data: c"SDL_GetGamepadSensorData" => unsafe extern "C" fn(Gamepad, c_int, *mut f32, c_int) -> bool,
    get_gamepad_path: c"SDL_GetGamepadPath" => unsafe extern "C" fn(Gamepad) -> *const c_char,
    get_gamepad_name: c"SDL_GetGamepadName" => unsafe extern "C" fn(Gamepad) -> *const c_char,
    get_gamepad_button: c"SDL_GetGamepadButton" => unsafe extern "C" fn(Gamepad, c_int) -> bool,
    get_gamepad_axis: c"SDL_GetGamepadAxis" => unsafe extern "C" fn(Gamepad, c_int) -> i16,
    rumble_gamepad: c"SDL_RumbleGamepad" => unsafe extern "C" fn(Gamepad, u16, u16, u32) -> bool,
    get_gamepad_type_for_id: c"SDL_GetGamepadTypeForID" => unsafe extern "C" fn(u32) -> c_int,
    get_gamepad_vendor_for_id: c"SDL_GetGamepadVendorForID" => unsafe extern "C" fn(u32) -> u16,
    get_gamepad_product_for_id: c"SDL_GetGamepadProductForID" => unsafe extern "C" fn(u32) -> u16,
    get_joysticks: c"SDL_GetJoysticks" => unsafe extern "C" fn(*mut c_int) -> *mut u32,
    get_joystick_name_for_id: c"SDL_GetJoystickNameForID" => unsafe extern "C" fn(u32) -> *const c_char,
    get_joystick_vendor_for_id: c"SDL_GetJoystickVendorForID" => unsafe extern "C" fn(u32) -> u16,
    get_joystick_product_for_id: c"SDL_GetJoystickProductForID" => unsafe extern "C" fn(u32) -> u16,
}

/// Why a pad SDL lists is left out, if it is: F1 > Controls' STADIA
/// CONTROLLER (`DARNER_HID_PADS=0`) and OTHER CONTROLLERS
/// (`DARNER_GENERIC_PADS=0`), as where XInput reads the pads
/// ([`crate::stadia`], [`crate::generic`]). `kind` is SDL's `SDL_GamepadType`:
/// 2 and 3 the Xbox pads, 4 to 6 the PlayStation ones; any other is an
/// other controller.
fn left_out(kind: c_int, vendor: u16, product: u16, generic: bool, stadia: bool, playstation: bool) -> Option<&'static str> {
    if playstation && playstation::Sony::of(vendor, product).is_some() {
        return Some("read by our own PlayStation reader");
    }
    if crate::stadia::is_stadia_ids(vendor, product) {
        return (!stadia).then_some("DARNER_HID_PADS=0");
    }
    (!generic && !(2..=6).contains(&kind)).then_some("DARNER_GENERIC_PADS=0")
}

/// Where `darner setup` puts `SDL3.dll`: `sdl3` in the Darner folder (`DARNER_HOME`, else `%LOCALAPPDATA%\darner`).
fn fetched(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let of = |name| var(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    Some(of("DARNER_HOME").or_else(|| Some(of("LOCALAPPDATA")?.join("darner")))?.join("sdl3"))
}

impl Api {
    /// The first `SDL3.dll` there is ([`self`]), and its path.
    fn load() -> Result<(Api, PathBuf), String> {
        let named = std::env::var_os("DARNER_SDL_PATH").filter(|p| !p.is_empty()).map(PathBuf::from);
        let exe = std::env::current_exe().unwrap_or_default();
        let beside = exe.ancestors().skip(1).take(2).map(PathBuf::from);
        let path = named.into_iter().chain(beside).chain(fetched(|name| std::env::var_os(name))).map(|folder| folder.join("SDL3.dll")).find(|path| path.is_file());
        let path = path.ok_or("there is no SDL3.dll beside the program")?;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a terminated path.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return Err(format!("{} was not loaded: {}", path.display(), std::io::Error::last_os_error()));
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
        self.ids(self.get_gamepads)
    }

    /// Everything SDL sees that has sticks or buttons, the pads among them.
    fn joysticks(&self) -> Option<Vec<u32>> {
        self.ids(self.get_joysticks)
    }

    fn ids(&self, of: unsafe extern "C" fn(*mut c_int) -> *mut u32) -> Option<Vec<u32>> {
        let mut count = 0;
        // SAFETY: one of SDL's two lists, and room for the count.
        let list = unsafe { of(&mut count) };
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

/// What SDL sees now but does not know as a pad, and `named` lacks: nobody reads these. `named` keeps those still there.
fn unknown(seen: &[u32], pads: &[u32], named: &mut Vec<u32>) -> Vec<u32> {
    named.retain(|id| seen.contains(id) && !pads.contains(id));
    let new: Vec<u32> = seen.iter().copied().filter(|id| !pads.contains(id) && !named.contains(id)).collect();
    named.extend(&new);
    new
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

/// The pads' states and controller families, by their places.
#[derive(Clone, Copy)]
struct Slots {
    pads: [Option<PadState>; PADS],
    nintendo: [bool; PADS],
}

/// Between SDL's thread and the others.
struct Shared {
    pads: Mutex<Slots>,
    /// The motors asked for last, by place, until the thread has told the pad.
    rumble: Mutex<[Option<Motors>; PADS]>,
    /// SDL runs: the pads are its.
    active: AtomicBool,
}

static SHARED: Shared = Shared {
    pads: Mutex::new(Slots { pads: [None; PADS], nintendo: [false; PADS] }),
    rumble: Mutex::new([None; PADS]),
    active: AtomicBool::new(false),
};

/// Whether the pads are read here.
pub(crate) fn active() -> bool {
    SHARED.active.load(Acquire)
}

/// What the pads read now, by their places.
pub(crate) fn pads() -> [Option<PadState>; PADS] {
    lock(&SHARED.pads).pads
}

/// What the pads read now and which are Nintendo's Switch Pro or paired
/// Joy-Con, by their places.
pub(crate) fn read() -> ([Option<PadState>; PADS], [bool; PADS]) {
    let slots = lock(&SHARED.pads);
    (slots.pads, slots.nintendo)
}

/// Leaves the motors of a place for the thread, which owns SDL.
pub(crate) fn rumble(place: usize, motors: Motors) {
    lock(&SHARED.rumble)[place] = Some(motors);
}

/// Waits a quarter of a second at most until the pads were told what [`rumble`] left.
pub(crate) fn told() {
    let until = Instant::now() + Duration::from_millis(250);
    while active() && lock(&SHARED.rumble).iter().any(Option::is_some) && Instant::now() < until {
        std::thread::sleep(TICK);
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
    /// How a Steam Controller of 2026 is turned.
    motion: Option<gyro::Motion>,
    name: String,
    /// A PlayStation pad: its Back is Create ([`create_back`]).
    sony: bool,
    /// A Switch Pro or paired Joy-Con ([`nintendo_kind`]).
    nintendo: bool,
    /// It gave input since it was connected.
    used: bool,
    /// SDL took a rumble for it (said once).
    shook: bool,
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

    /// Raw values, no dead zone, as XInput's: sticks -1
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
}

/// What the thread keeps across ticks.
struct Thread {
    api: Api,
    shared: &'static Shared,
    pads: [Option<Pad>; PADS],
    /// Pads SDL did not open, not tried again while it lists them.
    refused: Vec<u32>,
    /// What SDL sees and does not know as a pad ([`unknown`]), named in the log.
    unknown: Vec<u32>,
    /// The [`pads::generation`] `refused` was decided at: F1's
    /// OTHER CONTROLLERS and STADIA CONTROLLER decide again when it moves.
    decided_at: u64,
    /// SDL refused a rumble (said once).
    rumble_refused: bool,
}

/// Starts SDL and, if that goes well, serves its pads on this thread for as long as the program runs. Else why not.
pub(crate) fn run() -> String {
    let (api, what) = match sdl() {
        Ok(started) => started,
        Err(why) => return why,
    };
    darner_grips::begin(crate::playstation::touchpad_vibration);
    let mut thread = Thread {
        api,
        shared: &SHARED,
        pads: [const { None }; PADS],
        refused: Vec::new(),
        unknown: Vec::new(),
        decided_at: pads::generation(),
        rumble_refused: false,
    };
    // The first frame that asks sees the pads there are.
    thread.tick();
    SHARED.active.store(true, Release);
    tracing::info!("pads: read by {what}");
    loop {
        std::thread::sleep(TICK);
        thread.tick();
    }
}

impl Thread {
    fn tick(&mut self) {
        pump();
        // SAFETY: SDL's call, on its thread.
        unsafe { (self.api.update_gamepads)() };
        self.plug();
        self.read();
        self.rumble();
    }

    /// Names what SDL sees and does not know as a pad: a player whose controller does nothing finds it in the log.
    fn name_unknown(&mut self, pads: &[u32]) {
        let Some(seen) = self.api.joysticks() else {
            return;
        };
        for id in unknown(&seen, pads, &mut self.unknown) {
            // SAFETY: an id SDL listed; plain queries, and a name of SDL's or null.
            let (vendor, product, name) = unsafe {
                (
                    (self.api.get_joystick_vendor_for_id)(id),
                    (self.api.get_joystick_product_for_id)(id),
                    text((self.api.get_joystick_name_for_id)(id)),
                )
            };
            tracing::warn!(id, "pads: {vendor:04X}:{product:04X} is there, but SDL does not know it as a pad, so it is not read: {name}");
        }
    }

    /// Closes the pads that went, opens those that came.
    fn plug(&mut self) {
        let Some(listed) = self.api.gamepads() else {
            return;
        };
        self.name_unknown(&listed);
        let now = pads::generation();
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
                left_out(kind, vendor, product, pads::generic(), pads::stadia(), native_playstation())
            } else {
                None
            };
            if connected && dropped.is_none() {
                continue;
            }
            match dropped {
                Some(why) => {
                    tracing::info!(slot, "pads: let go ({why}): {}", pad.name);
                    self.refused.push(pad.id);
                }
                None => tracing::info!(slot, "pads: disconnected: {}", pad.name),
            }
            darner_grips::closed(pad.gamepad as usize);
            crate::haptics::follow_grips();
            // SAFETY: an open gamepad, closed once.
            unsafe { (self.api.close_gamepad)(pad.gamepad) };
            self.pads[slot] = None;
            let mut slots = lock(&self.shared.pads);
            slots.pads[slot] = None;
            slots.nintendo[slot] = false;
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
            if let Some(why) = left_out(kind, vendor, product, pads::generic(), pads::stadia(), native_playstation()) {
                tracing::info!(id, "pads: {vendor:04X}:{product:04X} left out ({why})");
                self.refused.push(id);
                continue;
            }
            // SAFETY: an id SDL listed.
            let gamepad = unsafe { (self.api.open_gamepad)(id) };
            if gamepad.is_null() {
                tracing::warn!(
                    id,
                    "pads: SDL did not open a pad, it is left out: {}",
                    self.api.error()
                );
                self.refused.push(id);
                continue;
            }
            // SAFETY: an open gamepad; its name or null.
            let name = unsafe { text((self.api.get_gamepad_name)(gamepad)) };
            let nintendo = nintendo_kind(kind);
            tracing::info!(slot, nintendo, "pads: connected: {name}");
            let sony = create_back(kind);
            let raw = Raw::read(&self.api, gamepad, sony);
            let motion = darner_grips::is_one(vendor, product).then(|| {
                // SAFETY: an open gamepad, and SDL's own text of where it is.
                let path = unsafe {
                    let path = (self.api.get_gamepad_path)(gamepad);
                    (!path.is_null()).then(|| text(path))
                };
                darner_grips::opened(gamepad as usize, vendor, product, path);
                crate::haptics::follow_grips();
                gyro::Motion::new()
            });
            self.pads[slot] = Some(Pad {
                id,
                gamepad,
                motion,
                name,
                sony,
                nintendo,
                used: false,
                shook: false,
                raw,
                rumble: None,
            });
            let mut slots = lock(&self.shared.pads);
            slots.pads[slot] = Some(raw.state());
            slots.nintendo[slot] = nintendo;
        }
    }

    /// The open pads' states into the snapshot.
    fn read(&mut self) {
        let mut snapshot = lock(&self.shared.pads);
        for slot in 0..PADS {
            let Some(pad) = &mut self.pads[slot] else {
                continue;
            };
            snapshot.nintendo[slot] = pad.nintendo;
            let raw = Raw::read(&self.api, pad.gamepad, pad.sony);
            if let Some(motion) = &mut pad.motion {
                darner_grips::trigger_positions(pad.gamepad as usize, [raw.axes[4], raw.axes[5]]);
                motion.read(&self.api, pad.gamepad, raw.axes[4]);
            }
            if raw != pad.raw {
                pad.raw = raw;
                let state = raw.state();
                // (A pad that is connected and never comes to this line gives SDL nothing, whatever the game does with pads.)
                if !pad.used && state.pressed() {
                    pad.used = true;
                    tracing::info!(slot, "pads: the first input of {}", pad.name);
                }
                snapshot.pads[slot] = Some(state);
            }
        }
    }

    /// Sends the speeds the title asked for, and again those held (a request
    /// for an empty slot is dropped, as XInput's fails); 0, 0 stops.
    fn rumble(&mut self) {
        let asked = *lock(&self.shared.rumble);
        for (slot, pad) in self.pads.iter_mut().enumerate() {
            let Some(pad) = pad else {
                continue;
            };
            let held = pad
                .rumble
                .filter(|(_, sent)| sent.elapsed() >= RUMBLE_RESEND)
                .map(|(speeds, _)| speeds);
            let Some(speeds @ (low, high)) = asked[slot].map(Motors::speeds).or(held) else {
                continue;
            };
            let stop = speeds == (0, 0);
            let hold = if stop { 0 } else { RUMBLE_HOLD_MS };
            // (A Steam Controller whose grips play has its rumble in that.)
            let sdls = match darner_grips::rumble(pad.gamepad as usize, low, high, hold) {
                darner_grips::Rumble::Pass => Some((low, high, hold)),
                darner_grips::Rumble::StopOnce => Some((0, 0, 0)),
                darner_grips::Rumble::Withhold => None,
            };
            // SAFETY: an open gamepad.
            let sent = sdls.is_none_or(|(low, high, hold)| unsafe { (self.api.rumble_gamepad)(pad.gamepad, low, high, hold) });
            if !sent && !self.rumble_refused {
                self.rumble_refused = true;
                tracing::warn!(
                    slot,
                    "pads: SDL refused a rumble, the pad stays still: {}",
                    self.api.error()
                );
            }
            // (With this line in a log and a pad that stays still, what was sent is lost behind us: another program holds the pad, or its link.)
            if sent && !stop && sdls.is_some() && !pad.shook {
                pad.shook = true;
                tracing::info!(slot, "pads: the first rumble was sent to {}", pad.name);
            }
            pad.rumble = (!stop).then(|| (speeds, Instant::now()));
        }
        for (left, told) in lock(&self.shared.rumble).iter_mut().zip(asked) {
            // (What was asked for meanwhile stays for the next time.)
            if *left == told {
                *left = None;
            }
        }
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
    fn sony_pads_are_left_to_our_own_reader_when_it_is_on() {
        // DualSense and DualShock 4: Darner's reader, unless DARNER_DUALSENSE=0.
        for (product, kind) in [(0x0CE6, 6), (0x0DF2, 6), (0x09CC, 5)] {
            assert_eq!(left_out(kind, 0x054C, product, true, true, true), Some("read by our own PlayStation reader"));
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
        assert_eq!(bits & !crate::pad::OURS, 0, "none reaches the title");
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
    }

    #[test]
    fn nintendo_prompts_accept_switch_pro_and_paired_joycons_only() {
        for kind in [SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_PRO, SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_JOYCON_PAIR] {
            assert!(nintendo_kind(kind));
        }
        // Individual Joy-Cons (8/9) and GameCube (11) have different layouts.
        for kind in [-1, 0, 1, 2, 3, 4, 5, 6, 8, 9, 11, 12, 255, c_int::MAX] {
            assert!(!nintendo_kind(kind), "SDL type {kind}");
        }
    }

    #[test]
    fn unmapped_sdl_buttons_do_not_leak_bits() {
        // Misc2+ (21..=25) are not read; Guide (5), Misc1 (15) and the paddles
        // (16..=19) only as ours (`hotkeys::EXTRA`), never as the title's.
        assert_eq!(buttons_from(|b| matches!(b, 21..=25)), 0);
        assert_eq!(buttons_from(|b| matches!(b, 5 | 15..=19)) & !crate::pad::OURS, 0);
        assert_eq!(buttons_from(|b| b == 0 || b == 6 || b == 4 || b == 20), A | MENU, "Back and the touchpad: pad_bits");
    }

    #[test]
    fn what_is_no_pad_is_named_once_for_as_long_as_it_is_there() {
        let mut named = Vec::new();
        assert_eq!(unknown(&[1, 2, 3], &[2], &mut named), [1, 3]);
        assert!(unknown(&[1, 2, 3], &[2], &mut named).is_empty());
        // One goes, the other becomes a pad: neither is kept.
        assert!(unknown(&[3], &[3], &mut named).is_empty());
        assert!(named.is_empty());
        assert_eq!(unknown(&[1], &[], &mut named), [1]);
    }

    #[test]
    fn the_library_the_setup_window_fetched_is_looked_for_where_it_puts_it() {
        let only = |name: &'static str, value: &'static str| fetched(move |asked| (asked == name).then(|| value.into()));
        assert_eq!(only("DARNER_HOME", "D:/d"), Some(PathBuf::from("D:/d").join("sdl3")));
        assert_eq!(only("LOCALAPPDATA", "C:/l"), Some(PathBuf::from("C:/l").join("darner").join("sdl3")));
        assert_eq!(only("DARNER_HOME", ""), None);
    }

    /// With `DARNER_SDL_PATH` naming the folder of an `SDL3.dll`. Turns no motor.
    #[test]
    #[ignore = "needs SDL3.dll"]
    fn sdl_starts_and_lists_the_pads() {
        std::thread::spawn(|| println!("SDL does not run: {}", run()));
        let until = Instant::now() + Duration::from_secs(10);
        while !active() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(active());
        std::thread::sleep(Duration::from_secs(2));
        println!("{:?}", pads());
        rumble(3, Motors::NONE);
        told();
        assert!(lock(&SHARED.rumble).iter().all(Option::is_none), "the thread took it");
    }
}
