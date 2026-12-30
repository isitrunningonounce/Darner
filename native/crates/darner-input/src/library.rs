//! The console's controller library, for mods.
//!
//! The engine does not ask it any more ([`crate::engine`]). Mods do: they read the pad for their menus with it, put a function of their own into its
//! tables to keep from the game what they take, or put a whole library of their own in its place, which asks this one (a mod that brings its own
//! keyboard and mouse). So there is one, with two devices, both always there: a gamepad, which all pads of this PC are together, and a keyboard. Once
//! somebody asked for it, the game gets what comes out at its other end ([`through`]). While a panel of ours is open both are at rest.
//!
//! (From Darner's `gameinput.rs`, GPL-3.0-or-later.)

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::Ordering::{AcqRel, Relaxed};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, MAPVK_VK_TO_VSC_EX, MapVirtualKeyW};

use crate::keys::{self, Keys};
use crate::pad::PadState;

const OK: i32 = 0;
const NO_INTERFACE: i32 = 0x8000_4002_u32 as i32;
const NOT_MADE: i32 = 0x8000_4001_u32 as i32;
const INVALID: i32 = 0x8007_0057_u32 as i32;
const NO_DEVICE: i32 = 0x838A_0002_u32 as i32;
const NO_READING: i32 = 0x838A_0003_u32 as i32;
const TOO_OLD: i32 = 0x838A_0004_u32 as i32;

const KEYBOARD_KIND: u32 = 0x10;
const GAMEPAD_KIND: u32 = 0x4_0000;
const CONNECTED: u32 = 3;
/// A listener is told of the devices later, not before its registration returns.
const LATER: u32 = 2;

const PAD: usize = 0;
const KEYBOARD: usize = 1;
/// Readings of a device that can still be asked for.
const KEPT: usize = 64;

/// One key that is down: its scan code (0xE0xx for an extended one), its character (none here), the key.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct KeyState {
    scan_code: u32,
    code_point: u32,
    virtual_key: u8,
    dead_key: bool,
}
const _: () = assert!(size_of::<KeyState>() == 12 && size_of::<PadState>() == 28);

#[repr(transparent)]
struct Table<const N: usize>([*const (); N]);
// SAFETY: addresses of functions.
unsafe impl<const N: usize> Sync for Table<N> {}

#[repr(C)]
struct Object {
    table: &'static Table<22>,
}

/// What a device says of itself, as the library's own header has it; zero where there is nothing to say.
#[repr(C)]
#[derive(Default)]
struct Info {
    size: u32,
    vendor: u16,
    product: u16,
    revision: u16,
    interface: u8,
    collection: u8,
    usage: [u16; 2],
    versions: [u16; 8],
    id: [u8; 32],
    root_id: [u8; 32],
    family: i32,
    capabilities: u32,
    supported_input: u32,
    motors: u32,
    rest: [u64; 26],
}
const _: () = assert!(std::mem::offset_of!(Info, id) == 0x20);

#[repr(C)]
struct Device {
    table: &'static Table<21>,
    info: Info,
}

const fn kind(index: usize) -> u32 {
    if index == PAD { GAMEPAD_KIND } else { KEYBOARD_KIND }
}

impl Device {
    fn new(index: usize) -> Self {
        let mut id = [0; 32];
        id[..6].copy_from_slice(b"darner");
        id[31] = index as u8 + 1;
        let motors = if index == PAD { 3 } else { 0 };
        Self { table: &DEVICE, info: Info { size: size_of::<Info>() as u32, id, root_id: id, supported_input: kind(index), motors, ..Default::default() } }
    }
}

struct Library {
    object: Object,
    devices: [Device; 2],
    state: Mutex<State>,
}
static LIBRARY: LazyLock<Library> =
    LazyLock::new(|| Library { object: Object { table: &INPUT }, devices: [Device::new(PAD), Device::new(KEYBOARD)], state: Mutex::default() });

#[derive(Clone, PartialEq)]
enum Value {
    Pad(PadState),
    Keys(Vec<KeyState>),
}

#[repr(C)]
struct Reading {
    table: &'static Table<25>,
    held: AtomicU32,
    device: usize,
    number: u64,
    at: u64,
    value: Value,
}

/// One hold on a reading. Whoever asked for it has another.
struct Held(*const Reading);
// SAFETY: a reading does not change, and its holds are counted atomically.
unsafe impl Send for Held {}

impl std::ops::Deref for Held {
    type Target = Reading;
    fn deref(&self) -> &Reading {
        // SAFETY: held by this.
        unsafe { &*self.0 }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: the hold this was.
        unsafe { reading_release(self.0) };
    }
}

type OnDevice = unsafe extern "system" fn(u64, *mut c_void, *const Device, u64, u32, u32);

#[derive(Clone, Copy)]
struct Listener {
    token: u64,
    /// The one device it wants, or none for all.
    device: Option<usize>,
    kind: u32,
    status: u32,
    context: usize,
    tell: OnDevice,
}

impl Listener {
    fn wants(&self, index: usize) -> bool {
        self.kind & kind(index) != 0 && self.status & CONNECTED != 0 && self.device.is_none_or(|device| device == index)
    }

    /// (With nothing of ours locked: it asks us back.)
    fn hears_of(&self, index: usize) {
        // SAFETY: the function the mod registered, with what it registered.
        unsafe { (self.tell)(self.token, self.context as *mut c_void, &LIBRARY.devices[index], now(), CONNECTED, 0) };
    }
}

#[derive(Default)]
struct State {
    keys_read: Option<Instant>,
    readings: [VecDeque<Held>; 2],
    numbers: [u64; 2],
    /// Who is still to be told of a device.
    waiting: Vec<(Listener, usize)>,
}

impl State {
    /// The device reads this now.
    fn read(&mut self, index: usize, value: Value) {
        if self.readings[index].back().is_some_and(|last| last.value == value) {
            return;
        }
        self.numbers[index] += 1;
        let reading = Reading { table: &READING, held: AtomicU32::new(1), device: index, number: self.numbers[index], at: now(), value };
        self.readings[index].push_back(Held(Box::into_raw(Box::new(reading))));
        if self.readings[index].len() > KEPT {
            self.readings[index].pop_front();
        }
    }

    /// The keyboard as it is this moment: a mod compares it with what Windows says is down.
    fn read_keys(&mut self) {
        const OFTEN: Duration = Duration::from_millis(2);
        if self.keys_read.is_some_and(|at| at.elapsed() < OFTEN) {
            return;
        }
        self.has_keys(keys_now());
    }

    fn has_keys(&mut self, keys: Keys) {
        self.keys_read = Some(Instant::now());
        // SAFETY: a plain query.
        let scan_code = |vk: u8| unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC_EX) };
        self.read(KEYBOARD, Value::Keys(keys.iter().map(|vk| KeyState { scan_code: scan_code(vk), virtual_key: vk, ..Default::default() }).collect()));
    }
}

fn state() -> MutexGuard<'static, State> {
    LIBRARY.state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Microseconds, the library's time.
fn now() -> u64 {
    static BEGAN: LazyLock<Instant> = LazyLock::new(Instant::now);
    BEGAN.elapsed().as_micros() as u64 + 1
}

/// The keys the game would have now.
fn keys_now() -> Keys {
    if keys::window().is_none() || crate::held_out() || !crate::ways::on("game_keyboard") {
        return Keys::default();
    }
    // SAFETY: a plain query.
    keys::GAME_KEYS.without(keys::MOUSE).iter().filter(|&vk| unsafe { GetAsyncKeyState(vk.into()) } < 0).collect()
}

/// Somebody asked for the library: from then on it follows the pads.
static ASKED: AtomicBool = AtomicBool::new(false);

/// The library's one function.
pub(crate) extern "system" fn create(out: *mut *const c_void) -> i32 {
    if out.is_null() {
        return INVALID;
    }
    let first = !ASKED.swap(true, Relaxed);
    note_who();
    if first {
        // (Before the first frame too there is a pad, at rest.)
        state().read(PAD, Value::Pad(PadState::REST));
    }
    // SAFETY: the caller's place for the library's object, which stays for good.
    unsafe { out.write(ours() as *const c_void) };
    OK
}

/// Says which files ask, each once: a player with several mods sees which of them read the pad here.
#[inline(never)]
fn note_who() {
    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static LOOKED: AtomicU32 = AtomicU32::new(0);
    // (Some ask in every frame.)
    if LOOKED.load(Relaxed) >= 64 {
        return;
    }
    LOOKED.fetch_add(1, Relaxed);
    let mut frames = [std::ptr::null_mut(); 8];
    // SAFETY: walks this thread's own stack into the array it is given. (Without this function and the library's own.)
    let n = unsafe { windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(2, frames.len() as u32, frames.as_mut_ptr(), std::ptr::null_mut()) };
    let mut files: Vec<String> = Vec::new();
    for at in &frames[..usize::from(n)] {
        let file = darner_loader::locate(*at as usize).split('+').next().unwrap_or_default().to_owned();
        if !files.contains(&file) {
            files.push(file);
        }
    }
    let who = files.join(" < ");
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    if !said.contains(&who) {
        tracing::info!("input: a mod asks for the console's controller library and gets ours: a pad and the keyboard (asked by {who})");
        said.push(who);
    }
}

fn ours() -> usize {
    (&raw const LIBRARY.object) as usize
}

// ---- Whose controls. ----

/// A mod brings its own keyboard and mouse.
static CONTROLS: AtomicBool = AtomicBool::new(false);

/// Looks once the mods are loaded and before anything of ours is in the program: whoever brings keyboard and mouse has both the camera's turning and
/// the update of the game's input by then. Two such cannot be in one game: each needs these places, and Windows gives the mouse's movement to one.
///
/// # Safety
/// `base` is where the program is mapped.
pub(crate) unsafe fn look_for_controls(base: usize) {
    let taken = |(place, entry): (usize, &[u8])| {
        // SAFETY: code of the program.
        unsafe { std::slice::from_raw_parts((base + place) as *const u8, entry.len()) != entry }
    };
    if taken(crate::mouselook::camera()) && taken(crate::native_actions::update()) {
        CONTROLS.store(true, Relaxed);
        tracing::info!("input: a mod brings its own keyboard and mouse: TrueKeys and Darner's own controls stay off, and the button pictures are the mod's");
    }
}

/// Whether the keyboard, the mouse and the button pictures are a mod's.
pub(crate) fn controls_are_a_mods() -> bool {
    CONTROLS.load(Relaxed) || somebody_elses()
}

/// Whether a mod in the program has them, not only the player's word for it.
pub(crate) fn a_mod_brought_controls() -> bool {
    CONTROLS.load(Relaxed)
}

/// The player says so (`DARNER_PC_CONTROLS=external`): for what is not found by itself, a program beside the game or a mod that comes later.
fn somebody_elses() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let external = is_external(std::env::var("DARNER_PC_CONTROLS").ok().as_deref());
        if external {
            tracing::info!("input: external keyboard and mouse (DARNER_PC_CONTROLS=external): TrueKeys and Darner's own controls stay off");
        }
        external
    })
}

fn is_external(asked: Option<&str>) -> bool {
    asked.is_some_and(|asked| asked.trim().eq_ignore_ascii_case("external"))
}

// ---- What the game gets. ----

/// Where the program keeps the address of the library's function. 0: not known.
static SLOT: AtomicUsize = AtomicUsize::new(0);
/// The library a mod put in the place of ours, once it was made.
static THEIRS: AtomicUsize = AtomicUsize::new(0);

/// `slot` is where the program has the address of the library's function.
pub(crate) fn begin(slot: usize) {
    SLOT.store(slot, Relaxed);
}

/// The pad and the keys the game has in this frame go into the library, if anybody asked for it. The answer is what comes out: the mods between may
/// have changed it. On the game's thread, once a frame.
pub(crate) fn through(pad: PadState, keys: Keys) -> Option<(PadState, Keys)> {
    let object = theirs().or_else(|| ASKED.load(Relaxed).then(ours))?;
    // (A mod's library looks at the keyboard whenever it likes, and compares it with what Windows says that moment.)
    show(pad, (object == ours()).then_some(keys));
    // SAFETY: a library's object, ours or the mod's, both with the methods the library has.
    unsafe { Some((pad_of(object).unwrap_or(pad), keys_of(object).unwrap_or(keys))) }
}

/// The mod's library, if the program's slot has another function than ours.
fn theirs() -> Option<usize> {
    let slot = SLOT.load(Relaxed);
    if slot == 0 {
        return None;
    }
    // SAFETY: a word of the program's own, for good.
    let function = unsafe { (slot as *const usize).read_volatile() };
    // (Until the program's functions are bound it has a number there and no address.)
    if function == create as *const () as usize || function <= u32::MAX as usize || function >> 47 != 0 {
        return None;
    }
    let made = THEIRS.load(Relaxed);
    if made != 0 {
        return (made != usize::MAX).then_some(made);
    }
    let mut object: *const c_void = std::ptr::null();
    // SAFETY: whoever put it there put the library's function there, which has this form.
    let answer = unsafe { std::mem::transmute::<usize, extern "system" fn(*mut *const c_void) -> i32>(function)(&mut object) };
    if answer < 0 || object.is_null() {
        tracing::warn!("input: a mod has its own controller library in place of ours, which gives nothing ({answer:#x}): the game's input stays ours");
        THEIRS.store(usize::MAX, Relaxed);
        return None;
    }
    tracing::info!("input: a mod has its own controller library in place of ours: the game gets that one's pad and keys");
    THEIRS.store(object as usize, Relaxed);
    Some(object as usize)
}

/// Methods by their place in the tables.
mod slot {
    pub(super) const RELEASE: usize = 2;
    pub(super) const CURRENT: usize = 4;
    pub(super) const KEY_COUNT: usize = 14;
    pub(super) const KEYS: usize = 15;
    pub(super) const PAD: usize = 22;
}

/// Method `slot` of the object at `object`.
///
/// # Safety
/// It is one with that method, of the form `F`.
unsafe fn method<F: Copy>(object: usize, slot: usize) -> F {
    const { assert!(size_of::<F>() == size_of::<usize>()) }
    // SAFETY: the caller's.
    unsafe {
        let table = *(object as *const *const usize);
        std::mem::transmute_copy(&table.add(slot).read_volatile())
    }
}

/// What `take` finds in the current reading of a kind.
///
/// # Safety
/// `object` is a library's.
unsafe fn current_of<T>(object: usize, kind: u32, take: impl FnOnce(usize) -> Option<T>) -> Option<T> {
    let mut reading = 0_usize;
    // SAFETY: the caller's; the reading is held for us until it is released, once.
    unsafe {
        let current: extern "system" fn(usize, u32, usize, *mut usize) -> i32 = method(object, slot::CURRENT);
        if current(object, kind, 0, &mut reading) < 0 || reading == 0 {
            return None;
        }
        let found = take(reading);
        method::<extern "system" fn(usize) -> u32>(reading, slot::RELEASE)(reading);
        found
    }
}

/// # Safety
/// `object` is a library's.
unsafe fn pad_of(object: usize) -> Option<PadState> {
    let take = |reading| {
        let mut pad = PadState::REST;
        // SAFETY: a reading that is held, and room for a pad's.
        let there = unsafe { method::<extern "system" fn(usize, *mut PadState) -> bool>(reading, slot::PAD)(reading, &mut pad) };
        there.then(|| sound(pad))
    };
    // SAFETY: the caller's.
    unsafe { current_of(object, GAMEPAD_KIND, take) }
}

/// (The engine is not to get what no pad reads.)
fn sound(pad: PadState) -> PadState {
    let within = |v: f32, least: f32| if v.is_finite() { v.clamp(least, 1.0) } else { 0.0 };
    PadState {
        buttons: pad.buttons,
        left_trigger: within(pad.left_trigger, 0.0),
        right_trigger: within(pad.right_trigger, 0.0),
        left_x: within(pad.left_x, -1.0),
        left_y: within(pad.left_y, -1.0),
        right_x: within(pad.right_x, -1.0),
        right_y: within(pad.right_y, -1.0),
    }
}

/// # Safety
/// `object` is a library's.
unsafe fn keys_of(object: usize) -> Option<Keys> {
    let take = |reading| {
        // SAFETY: a reading that is held, and room for as many keys as are asked for.
        unsafe {
            let count = method::<extern "system" fn(usize) -> u32>(reading, slot::KEY_COUNT)(reading).min(256);
            let mut keys = vec![KeyState::default(); count as usize];
            let got = method::<extern "system" fn(usize, u32, *mut KeyState) -> u32>(reading, slot::KEYS)(reading, count, keys.as_mut_ptr());
            Some(keys.iter().take(got as usize).map(|key| key.virtual_key).collect())
        }
    };
    // SAFETY: the caller's.
    unsafe { current_of(object, KEYBOARD_KIND, take) }
}

/// The devices read this now, and whoever waits hears that they are there.
fn show(pad: PadState, keys: Option<Keys>) {
    let waiting = {
        let mut state = state();
        state.read(PAD, Value::Pad(pad));
        if let Some(keys) = keys {
            state.has_keys(keys);
        }
        std::mem::take(&mut state.waiting)
    };
    waiting.into_iter().for_each(|(listener, index)| listener.hears_of(index));
}

// ---- The library's object. ----

/// Nothing in `out`, and the error.
fn none(out: *mut *const c_void, why: i32) -> i32 {
    if !out.is_null() {
        // SAFETY: the caller's place for an address.
        unsafe { out.write(std::ptr::null()) };
    }
    why
}

fn give(out: *mut *const c_void, reading: Option<&Held>) -> i32 {
    match reading {
        _ if out.is_null() => INVALID,
        None => none(out, NO_READING),
        Some(reading) => {
            reading.held.fetch_add(1, Relaxed);
            // SAFETY: the caller's place for an address.
            unsafe { out.write(reading.0.cast()) };
            OK
        }
    }
}

/// Which device of ours; `None`: not one of ours.
fn index_of(device: *const Device) -> Option<usize> {
    LIBRARY.devices.iter().position(|ours| std::ptr::eq(ours, device))
}

extern "system" fn no_interface(_: usize, _: *const c_void, out: *mut *const c_void) -> i32 {
    none(out, NO_INTERFACE)
}

/// The object and its devices stay for good.
extern "system" fn stays(_: usize) -> u32 {
    1
}

extern "system" fn time(_: usize) -> u64 {
    now()
}

extern "system" fn current_reading(_: usize, kinds: u32, device: *const Device, out: *mut *const c_void) -> i32 {
    let mut state = state();
    let wanted = index_of(device);
    if wanted.is_none() && !device.is_null() {
        return none(out, INVALID);
    }
    if kinds & KEYBOARD_KIND != 0 {
        state.read_keys();
    }
    let of = |index: usize| state.readings[index].back().filter(|_| kinds & kind(index) != 0);
    let newest = match wanted {
        Some(index) => of(index),
        None => [PAD, KEYBOARD].into_iter().filter_map(of).max_by_key(|reading| reading.at),
    };
    give(out, newest)
}

/// The reading after or before another one of its device.
fn beside(reference: *const Reading, kinds: u32, device: *const Device, out: *mut *const c_void, after: bool) -> i32 {
    if reference.is_null() {
        return none(out, INVALID);
    }
    // SAFETY: a reading of ours that the caller holds.
    let (index, number) = unsafe { ((*reference).device, (*reference).number) };
    if !device.is_null() && index_of(device) != Some(index) {
        return none(out, INVALID);
    }
    let state = state();
    let readings = &state.readings[index];
    if readings.front().is_none_or(|oldest| number < oldest.number) {
        return none(out, TOO_OLD);
    }
    let found = if after { readings.iter().find(|r| r.number > number) } else { readings.iter().rev().find(|r| r.number < number) };
    give(out, found.filter(|_| kinds & kind(index) != 0))
}

extern "system" fn next_reading(_: usize, reference: *const Reading, kinds: u32, device: *const Device, out: *mut *const c_void) -> i32 {
    beside(reference, kinds, device, out, true)
}

extern "system" fn reading_before(_: usize, reference: *const Reading, kinds: u32, device: *const Device, out: *mut *const c_void) -> i32 {
    beside(reference, kinds, device, out, false)
}

extern "system" fn reading_at(_: usize, at: u64, device: *const Device, out: *mut *const c_void) -> i32 {
    let Some(index) = index_of(device) else { return none(out, INVALID) };
    give(out, state().readings[index].iter().rev().find(|reading| reading.at <= at))
}

fn token(out: *mut u64) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let token = NEXT.fetch_add(1, Relaxed);
    if !out.is_null() {
        // SAFETY: the caller's place for it.
        unsafe { out.write(token) };
    }
    token
}

/// (Never called back: whoever wants readings asks for them.)
extern "system" fn on_reading(_: usize, _: *const Device, _: u32, _: f32, _: *mut c_void, _: *const c_void, out: *mut u64) -> i32 {
    token(out);
    OK
}

#[allow(clippy::too_many_arguments)]
extern "system" fn on_device(_: usize, device: *const Device, kinds: u32, status: u32, enumerate: u32, context: *mut c_void, tell_it: Option<OnDevice>, out: *mut u64) -> i32 {
    let Some(tell_it) = tell_it else { return INVALID };
    let device = if device.is_null() {
        None
    } else {
        let Some(index) = index_of(device) else { return INVALID };
        Some(index)
    };
    let listener = Listener { token: token(out), device, kind: kinds, status, context: context as usize, tell: tell_it };
    let wanted = [PAD, KEYBOARD].into_iter().filter(|&index| enumerate != 0 && listener.wants(index));
    if enumerate == LATER {
        state().waiting.extend(wanted.map(|index| (listener, index)));
    } else {
        wanted.for_each(|index| listener.hears_of(index));
    }
    OK
}

/// (The guide button and the keyboard's layout: neither changes.)
extern "system" fn on_other(_: usize, _: *const Device, _: *mut c_void, _: *const c_void, out: *mut u64) -> i32 {
    token(out);
    OK
}

extern "system" fn stop_telling(_: usize, token: u64) {
    state().waiting.retain(|(listener, _)| listener.token != token);
}

extern "system" fn unregister(this: usize, token: u64, _most: u64) -> bool {
    stop_telling(this, token);
    true
}

extern "system" fn not_made(_: usize, out: *mut *const c_void) -> i32 {
    none(out, NOT_MADE)
}

extern "system" fn no_aggregate(_: usize, _: u32, out: *mut *const c_void) -> i32 {
    none(out, NOT_MADE)
}

extern "system" fn device_by_name(_: usize, id: *const [u8; 32], out: *mut *const c_void) -> i32 {
    if id.is_null() || out.is_null() {
        return none(out, INVALID);
    }
    // SAFETY: the caller's name of a device.
    let id = unsafe { &*id };
    let Some(device) = LIBRARY.devices.iter().find(|device| device.info.id == *id) else { return none(out, NO_DEVICE) };
    // SAFETY: the caller's place for an address.
    unsafe { out.write((&raw const *device).cast()) };
    OK
}

extern "system" fn no_such_device(_: usize, _: *const c_void, out: *mut *const c_void) -> i32 {
    none(out, NO_DEVICE)
}

extern "system" fn fine(_: usize, _: u16, _: u16, _: u8, _: u8) -> i32 {
    OK
}

extern "system" fn ignored(_: usize, _: u32) {}

static INPUT: Table<22> = Table([
    no_interface as *const (),
    stays as *const (),
    stays as *const (),
    time as *const (),
    current_reading as *const (), // 0x20
    next_reading as *const (),
    reading_before as *const (),
    reading_at as *const (),
    on_reading as *const (), // 0x40
    on_device as *const (),
    on_other as *const (),
    on_other as *const (),
    stop_telling as *const (), // 0x60
    unregister as *const (),
    not_made as *const (),
    no_aggregate as *const (),
    device_by_name as *const (), // 0x80
    no_such_device as *const (),
    no_such_device as *const (),
    no_such_device as *const (),
    fine as *const (), // 0xA0
    ignored as *const (),
]);

// ---- A device. ----

extern "system" fn device_info(this: *const Device) -> *const Info {
    // SAFETY: a device of ours.
    unsafe { &raw const (*this).info }
}

extern "system" fn device_status(_: *const Device) -> u32 {
    CONNECTED
}

/// (A mod's library hands on what the game asks of its pad. Here the game asks ours itself, so there is nothing to do; and no mod shakes the pads.)
extern "system" fn shake(_: *const Device, _: *const [f32; 4]) {}

extern "system" fn device_cannot(_: usize) -> i32 {
    NOT_MADE
}

static DEVICE: Table<21> = Table({
    let mut table = [device_cannot as *const (); 21];
    table[0] = no_interface as *const ();
    table[1] = stays as *const ();
    table[2] = stays as *const ();
    table[3] = device_info as *const ();
    table[4] = device_status as *const ();
    table[10] = shake as *const (); // 0x50
    table
});

// ---- A reading. ----

unsafe extern "system" fn reading_hold(this: *const Reading) -> u32 {
    // SAFETY: a reading of ours that the caller holds; so in all of these.
    unsafe { (*this).held.fetch_add(1, Relaxed) + 1 }
}

unsafe extern "system" fn reading_release(this: *const Reading) -> u32 {
    // SAFETY: as above, and the last hold ends it.
    unsafe {
        let left = (*this).held.fetch_sub(1, AcqRel) - 1;
        if left == 0 {
            drop(Box::from_raw(this.cast_mut()));
        }
        left
    }
}

unsafe extern "system" fn reading_kind(this: *const Reading) -> u32 {
    // SAFETY: as above.
    unsafe { kind((*this).device) }
}

unsafe extern "system" fn reading_number(this: *const Reading, kinds: u32) -> u64 {
    // SAFETY: as above.
    unsafe { if kinds & kind((*this).device) != 0 { (*this).number } else { 0 } }
}

unsafe extern "system" fn reading_time(this: *const Reading) -> u64 {
    // SAFETY: as above.
    unsafe { (*this).at }
}

unsafe extern "system" fn reading_device(this: *const Reading, out: *mut *const Device) {
    if !out.is_null() {
        // SAFETY: as above, and the caller's place for an address.
        unsafe { out.write(&LIBRARY.devices[(*this).device]) };
    }
}

unsafe extern "system" fn key_count(this: *const Reading) -> u32 {
    // SAFETY: as above.
    match unsafe { &(*this).value } {
        Value::Keys(keys) => keys.len() as u32,
        Value::Pad(_) => 0,
    }
}

unsafe extern "system" fn key_states(this: *const Reading, count: u32, out: *mut KeyState) -> u32 {
    // SAFETY: as above, and the caller's room for so many keys.
    unsafe {
        let Value::Keys(keys) = &(*this).value else { return 0 };
        if out.is_null() {
            return 0;
        }
        let n = keys.len().min(count as usize);
        std::ptr::copy_nonoverlapping(keys.as_ptr(), out, n);
        n as u32
    }
}

unsafe extern "system" fn pad_state(this: *const Reading, out: *mut PadState) -> bool {
    // SAFETY: as above, and the caller's room for a pad's state.
    unsafe {
        let Value::Pad(pad) = &(*this).value else { return false };
        if out.is_null() {
            return false;
        }
        out.write(*pad);
        true
    }
}

/// What neither of the devices has: none of it, and nothing read.
extern "system" fn has_none(_: usize) -> usize {
    0
}

static READING: Table<25> = Table({
    let mut table = [has_none as *const (); 25];
    table[0] = no_interface as *const ();
    table[1] = reading_hold as *const ();
    table[slot::RELEASE] = reading_release as *const ();
    table[3] = reading_kind as *const ();
    table[4] = reading_number as *const ();
    table[5] = reading_time as *const ();
    table[6] = reading_device as *const ();
    table[slot::KEY_COUNT] = key_count as *const ();
    table[slot::KEYS] = key_states as *const ();
    table[slot::PAD] = pad_state as *const ();
    table
});

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;
