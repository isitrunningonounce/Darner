//! NVIDIA's low latency mode, "Reflex" (`docs/PC_RENDER.md`, "Reflex").
//!
//! The driver holds the engine's thread at the start of a tick of the game until the card can take the frame that tick makes, so what the player
//! does is read as late as it can be. For that it is called there, and it is told where a frame's simulation, its lists and its present begin and end,
//! each time with the frame's number. While we make pictures between the engine's, the driver takes each present for a frame and never holds a tick: how long
//! one waits is our own reckoning then ([`lead`]), and beside parallel compute it always is ([`always`]). The number is given at the tick and goes along with the frame:
//!
//! * the tick's thread turns the frame heaps once the frame is built ([`frame_built`]);
//! * the engine's thread that draws takes it from there as it begins ([`posting`]), and puts it into a queue;
//! * the thread that feeds the card takes the oldest as its frame begins ([`submit_begin`]), and the present after that carries it.
//!
//! A frame no tick built (the loading screen) gets a number of its own. The driver is not loaded before the mode is on, and on a card that is not
//! NVIDIA's nothing happens but one line in the log. From Darner's `reflex.rs` (GPL-3.0-or-later).
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use darner_game::hooks::Hooks;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIFactory4};
use windows::core::Interface;

use super::driver_profile::{Driver, NVIDIA};
use super::lead;
use super::streamline;
use super::xess::Latency;

const SET_SLEEP_MODE: u32 = 0xac1c_a9e0;
const SLEEP: u32 = 0x852c_d1d2;
const SET_LATENCY_MARKER: u32 = 0xd998_4c05;

/// `NV_SET_SLEEP_MODE_PARAMS_V1`.
#[repr(C)]
struct SleepMode {
    version: u32,
    low_latency: u8,
    boost: u8,
    /// The shortest frame it allows; 0: no limit.
    least_us: u32,
    markers: u8,
    least_queue_time: u8,
    rest: [u8; 30],
}

/// `NV_LATENCY_MARKER_PARAMS_V1`.
#[repr(C)]
struct Marker {
    version: u32,
    frame: u64,
    kind: u32,
    rest: [u64; 8],
}

const _: () = assert!(size_of::<SleepMode>() == 44 && size_of::<Marker>() == 88);

const fn version<T>() -> u32 {
    size_of::<T>() as u32 | 1 << 16
}

/// `NV_LATENCY_MARKER_TYPE`.
#[derive(Clone, Copy)]
#[repr(u32)]
enum Kind {
    SimulationStart = 0,
    SimulationEnd = 1,
    SubmitStart = 2,
    SubmitEnd = 3,
    PresentStart = 4,
    PresentEnd = 5,
}

struct Api {
    /// (It lives as long as the process.)
    device: usize,
    set_sleep_mode: unsafe extern "C" fn(*mut c_void, *mut SleepMode) -> i32,
    sleep: unsafe extern "C" fn(*mut c_void) -> i32,
    marker: unsafe extern "C" fn(*mut c_void, *mut Marker) -> i32,
}

const OFF: u8 = 0;
const ON: u8 = 1;
const BOOST: u8 = 2;
/// With one of them: a tick waits by our own reckoning, and the driver's low latency mode is off.
const OURS: u8 = 4;
/// The driver has not been told anything yet.
const NOTHING: u8 = u8::MAX;

/// Looked for when the mode is first to be on.
static API: OnceLock<Result<Api, String>> = OnceLock::new();
/// Who holds the threads and is told of the frames: the driver itself, or Streamline in front of it.
enum Way {
    Driver(&'static Api),
    Streamline,
    /// Intel's library, while XeSS makes the pictures between the engine's.
    Intel(Arc<Latency>),
}

/// The mode was given by way of Streamline.
static BY_STREAMLINE: AtomicBool = AtomicBool::new(false);
static WANTED: AtomicU8 = AtomicU8::new(ON);
static GIVEN: AtomicU8 = AtomicU8::new(NOTHING);
/// We make pictures between the engine's.
static GENERATES: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Intel's frame generation comes with its own low latency ([`super::xess`]) and needs it on: that is told of the frames then, and holds the ticks. Two that
/// hold frames back would wait for each other, so the driver's mode is off meanwhile, whatever the setting says.
static INTELS: Mutex<Option<Arc<Latency>>> = Mutex::new(None);
/// There is one.
static RESTS: AtomicBool = AtomicBool::new(false);

/// Intel's low latency, as long as XeSS has the window's buffers.
pub(super) fn by_intel(latency: Option<&Arc<Latency>>) {
    let mut held = INTELS.lock().unwrap_or_else(PoisonError::into_inner);
    let same = match (&*held, latency) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    };
    if same {
        return;
    }
    *held = latency.cloned();
    let on = latency.is_some();
    drop(held);
    forget();
    if RESTS.swap(on, Relaxed) != on {
        tracing::info!("Reflex: {}", if on { "rests while XeSS makes pictures, whose own low latency holds the frames back" } else { "goes on as the setting says" });
    }
}

/// Numbers of before are not to come up when frames are told of anew.
fn forget() {
    BUILT.store(0, Relaxed);
    FRAME.store(0, Relaxed);
    *submitting() = Submitting::new();
}

/// Whether anybody is told of the frames.
fn counts() -> bool {
    ACTIVE.load(Relaxed) || RESTS.load(Relaxed)
}

/// What the setting says: 0 off, 1 on, 2 on with the card at its highest clock; none: on. Any thread, any time: the engine's next thread that comes by
/// tells the driver.
pub(crate) fn set(value: Option<f64>) {
    WANTED.store(mode(value), Relaxed);
}

/// What [`now`] says while XeSS makes pictures: its own low latency holds the frames back, whatever the setting says.
pub(crate) const RESTING: u8 = 3;

/// The mode the driver is in, by the same numbers, or [`RESTING`].
pub(super) fn now() -> u8 {
    if RESTS.load(Relaxed) {
        return RESTING;
    }
    if ACTIVE.load(Relaxed) { GIVEN.load(Relaxed) & !OURS } else { OFF }
}

/// Whether XeLL is currently resting Reflex.
pub(super) fn resting() -> bool {
    RESTS.load(Relaxed)
}

/// Whether we make pictures between the engine's from here on.
pub(super) fn generates(ours: bool) {
    GENERATES.store(ours, Relaxed);
    super::antilag::generates(ours);
}

/// Beside the title's async compute ticks wait by our own reckoning whoever makes pictures between the engine's, or nobody. With the driver's or
/// Streamline's wait it makes frames shorter, but mostly takes longer from a tick until the card is through (`docs/PC_RENDER.md`, "Reflex").
fn always() -> bool {
    crate::engine::threads::parallel_compute()
}

/// The driver behind Streamline was told to hold nobody, and does.
static HOLDS_NOBODY: AtomicBool = AtomicBool::new(false);

/// Whether ticks wait by our own reckoning.
pub(super) fn ours() -> bool {
    ACTIVE.load(Relaxed) && leads(GIVEN.load(Relaxed), BY_STREAMLINE.load(Relaxed), HOLDS_NOBODY.load(Relaxed))
}

/// The same, for a mode that is on. Behind Streamline only once the driver there holds nobody: else a tick would wait twice.
fn leads(given: u8, by_streamline: bool, holds_nobody: bool) -> bool {
    given & OURS != 0 && (!by_streamline || holds_nobody)
}

fn mode(value: Option<f64>) -> u8 {
    match value {
        None => ON,
        Some(v) if v >= 1.5 => BOOST,
        Some(v) if v >= 0.5 => ON,
        Some(_) => OFF,
    }
}

/// Streamline is left alone: the driver is told the mode by us from here on.
pub(super) fn anew() {
    GIVEN.store(NOTHING, Release);
}

/// What Streamline generates needs the mode on, whatever the setting says; the setting counts again once nothing is wanted of it.
fn meant(wanted: u8, needed: bool) -> u8 {
    if needed { wanted.max(ON) } else { wanted }
}

/// Whether `DARNER_REFLEX_LEAD=1` opts in to our own lead-based wait (`lead.rs`) for Reflex `On` without frame generation (off by default).
pub(super) fn lead_always() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("DARNER_REFLEX_LEAD")
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on"))
    })
}

/// A mode that is on, and who sees to the wait. While generating frames, both `On` and `On + Boost` use our wait; when opted in via
/// `DARNER_REFLEX_LEAD=1` without frame generation, only `On` uses our wait so `On + Boost` keeps the driver's clock boost.
fn waited(mode: u8, generates: bool, lead_on: bool) -> u8 {
    let ours = match mode {
        ON => generates || lead_on,
        BOOST => generates,
        _ => false,
    };
    if ours { mode | OURS } else { mode }
}

/// Whether the driver is asked for the card's highest clock. Not beside our own wait: asked for it with the low latency mode off, it held pictures back
/// at 3x on an RTX 40, for a minute or two after each menu (v2026.12.26.01; with the mode "on" it did not).
fn boosted(mode: u8, ours: bool) -> bool {
    mode == BOOST && !ours
}

fn api() -> Option<Way> {
    let wanted = if RESTS.load(Relaxed) {
        OFF
    } else {
        waited(meant(WANTED.load(Relaxed), streamline::needs_reflex()), GENERATES.load(Relaxed) || always(), lead_always())
    };
    if GIVEN.load(Acquire) != wanted {
        give(wanted);
    }
    if RESTS.load(Relaxed) {
        return INTELS.lock().unwrap_or_else(PoisonError::into_inner).clone().map(Way::Intel);
    }
    if !ACTIVE.load(Relaxed) {
        return None;
    }
    if BY_STREAMLINE.load(Relaxed) { Some(Way::Streamline) } else { Some(Way::Driver(API.get()?.as_ref().ok()?)) }
}

#[cold]
fn give(wanted: u8) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    if GIVEN.load(Relaxed) == wanted {
        return;
    }
    let given = wanted;
    let (wanted, ours) = (given & !OURS, given & OURS != 0);
    let on = wanted != OFF;
    let through = streamline::has_reflex();
    let api = match through {
        true => None,
        false if on => Some(API.get_or_init(load)),
        false => API.get(),
    };
    let active = match api {
        None if through => {
            let answer = streamline::reflex_set(wanted.into());
            let raised = if wanted > WANTED.load(Relaxed) { " (its generated pictures need it, so it is on although the setting says off)" } else { "" };
            tracing::info!("Reflex by Streamline: low latency mode {}{raised}, answer {answer}", ["off", "on", "on, with boost"][usize::from(wanted.min(BOOST))]);
            let on = on && answer == 0;
            HOLDS_NOBODY.store(on && ours && always() && holds_nobody(wanted == BOOST), Relaxed);
            on
        }
        None => false,
        Some(Err(why)) => {
            if on {
                tracing::info!("Reflex: not there: {why}");
            }
            false
        }
        Some(Ok(api)) => {
            let boost = boosted(wanted, ours);
            let mut mode = SleepMode {
                version: version::<SleepMode>(),
                // (Its own way to wait would only come on top of ours.)
                low_latency: (on && !ours).into(),
                boost: boost.into(),
                least_us: 0,
                markers: 1,
                least_queue_time: 0,
                rest: [0; 30],
            };
            // SAFETY: the renderer's device, and a structure of the version it names.
            let answer = unsafe { (api.set_sleep_mode)(api.device as *mut c_void, &mut mode) };
            if answer != 0 {
                tracing::warn!("Reflex: the driver refuses the low latency mode: {answer}");
            } else {
                tracing::info!("Reflex: low latency mode {}{}", if boost { "on, with boost" } else if on { "on" } else { "off" }, match (ours, wanted == BOOST) {
                    (true, true) => ", and the wait is ours; boost rests as long",
                    (true, false) => ", and the wait is ours",
                    _ => "",
                });
            }
            on && answer == 0
        }
    };
    if !active {
        forget();
    }
    BY_STREAMLINE.store(through, Relaxed);
    lead::anew();
    ACTIVE.store(active, Relaxed);
    GIVEN.store(given, Release);
}

/// Streamline has the mode on, without which it generates nothing; the driver behind it is told to hold nobody, since we do. Its sleep then ends at once.
/// (`boost` rests as long, see [`boosted`].) `false`: it does not, and Streamline's sleep stays the one that waits.
#[cold]
fn holds_nobody(boost: bool) -> bool {
    let Ok(api) = API.get_or_init(load).as_ref().inspect_err(|why| tracing::warn!("Reflex: the wait stays Streamline's: {why}")) else { return false };
    let mut mode = SleepMode { version: version::<SleepMode>(), low_latency: 0, boost: 0, least_us: 0, markers: 1, least_queue_time: 0, rest: [0; 30] };
    // SAFETY: the renderer's device, and a structure of the version it names.
    let answer = unsafe { (api.set_sleep_mode)(api.device as *mut c_void, &mut mode) };
    if answer == 0 {
        tracing::info!("Reflex: the wait is ours, and the driver holds nobody behind Streamline{}", if boost { "; boost rests as long" } else { "" });
    } else {
        tracing::warn!("Reflex: the wait stays Streamline's: the driver refuses to hold nobody: {answer}");
    }
    answer == 0
}

fn load() -> Result<Api, String> {
    let device = &super::card::get().ok_or("there is no device")?.device;
    // SAFETY: plain queries about the card the device is of.
    let vendor = unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(|e| format!("which card it is: {e}"))?;
        let card: IDXGIAdapter1 = factory.EnumAdapterByLuid(device.GetAdapterLuid()).map_err(|e| format!("which card it is: {e}"))?;
        card.GetDesc1().map_err(|e| format!("which card it is: {e}"))?.VendorId
    };
    if vendor != NVIDIA {
        return Err("the card is not NVIDIA's".into());
    }
    let driver = Driver::load().map_err(|why| why.0)?;
    // SAFETY: the driver's functions of these numbers, with their signatures from `nvapi.h`.
    unsafe {
        Ok(Api {
            device: device.as_raw() as usize,
            set_sleep_mode: driver.get(SET_SLEEP_MODE).map_err(|why| why.0)?,
            sleep: driver.get(SLEEP).map_err(|why| why.0)?,
            marker: driver.get(SET_LATENCY_MARKER).map_err(|why| why.0)?,
        })
    }
}

// ---- The frames' numbers ------------------------------------------------------------------------------------------------------------------

/// The last number given; the first is 1.
static LAST: AtomicU64 = AtomicU64::new(0);

fn number() -> u64 {
    LAST.fetch_add(1, Relaxed) + 1
}

/// The tick that runs, the last one that turned the heaps, and the frame that is built and that nobody draws yet (0: none).
static TICK: AtomicU64 = AtomicU64::new(0);
static TURNED: AtomicU64 = AtomicU64::new(0);
static BUILT: AtomicU64 = AtomicU64::new(0);
/// See [`frame`].
static FRAME: AtomicU64 = AtomicU64::new(0);

/// The number of the frame the card is being fed with now, which is the one in the markers of its present; it stays until the next frame begins.
/// 0: the mode is off, or not there.
#[allow(dead_code)]
pub(crate) fn frame() -> u64 {
    if counts() { FRAME.load(Relaxed) } else { 0 }
}

/// So many frames wait at the most; more are of items that never came.
const POSTED: usize = 4;

/// Numbers, and whether a tick gave them.
struct Submitting {
    posted: VecDeque<(u64, bool)>,
    current: Option<(u64, bool)>,
}

impl Submitting {
    const fn new() -> Submitting {
        Submitting { posted: VecDeque::new(), current: None }
    }

    /// The frame with number `built` is drawn from here on (0: nobody built it).
    fn post(&mut self, built: u64) {
        self.posted.push_back(if built != 0 { (built, true) } else { (number(), false) });
        while self.posted.len() > POSTED {
            self.posted.pop_front();
        }
    }

    fn begin(&mut self) -> u64 {
        let next = self.posted.pop_front().unwrap_or_else(|| (number(), false));
        self.current = Some(next);
        next.0
    }

    /// The number of the present that comes, and whether its frame has begun before.
    fn next(&mut self) -> (u64, bool) {
        let begun = self.current.is_some();
        (self.current.get_or_insert_with(|| (number(), false)).0, begun)
    }

    fn present(&mut self) -> (u64, bool) {
        self.current.take().unwrap_or_else(|| (number(), false))
    }
}

static SUBMITTING: Mutex<Submitting> = Mutex::new(Submitting::new());

fn submitting() -> MutexGuard<'static, Submitting> {
    SUBMITTING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Since the last line: sleeps, their microseconds, the longest; presents with a tick's number, and with one of their own; calls refused.
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// How long a tick was held back lately, in microseconds: each new one counts for a sixteenth.
static LATELY: AtomicU64 = AtomicU64::new(0);

fn lately(before: u64, slept: u64) -> u64 {
    (before * 15 + slept) / 16
}

/// So many milliseconds each frame waits lately before it begins, while the mode is on. That is where the processor waits for the card then: a
/// frame that has begun finds the card free. (With a limit of frames a second it waits for that too.)
pub(crate) fn holds() -> Option<f32> {
    ACTIVE.load(Relaxed).then(|| LATELY.load(Relaxed) as f32 / 1000.0)
}

fn mark(way: &Way, frame: u64, kind: Kind) {
    let answer = match way {
        Way::Streamline => streamline::mark(frame, kind as u32),
        Way::Intel(latency) => latency.mark(frame, kind as u32),
        Way::Driver(api) => {
            let mut marker = Marker { version: version::<Marker>(), frame, kind: kind as u32, rest: [0; 8] };
            // SAFETY: the renderer's device, and a structure of the version it names.
            unsafe { (api.marker)(api.device as *mut c_void, &mut marker) }
        }
    };
    COUNTS[5].fetch_add((answer != 0).into(), Relaxed);
}

fn tick_begins() {
    super::antilag::tick_start();
    let Some(way) = api() else { return };
    let began = Instant::now();
    let (answer, frame) = match &way {
        Way::Intel(latency) => {
            let frame = number();
            (latency.sleep(frame), frame)
        }
        // (Its sleep is told which frame it is for.)
        Way::Streamline => {
            let frame = number();
            if ours() {
                lead::waits(frame);
            }
            (streamline::reflex_sleep(frame), frame)
        }
        Way::Driver(_) if ours() => {
            let frame = number();
            lead::waits(frame);
            (0, frame)
        }
        // SAFETY: the renderer's device.
        Way::Driver(api) => (unsafe { (api.sleep)(api.device as *mut c_void) }, number()),
    };
    let slept = began.elapsed().as_micros() as u64;
    COUNTS[0].fetch_add(1, Relaxed);
    COUNTS[1].fetch_add(slept, Relaxed);
    COUNTS[2].fetch_max(slept, Relaxed);
    LATELY.store(lately(LATELY.load(Relaxed), slept), Relaxed);
    COUNTS[5].fetch_add((answer != 0).into(), Relaxed);
    TICK.store(frame, Relaxed);
    lead::begins(frame);
    mark(&way, frame, Kind::SimulationStart);
}

fn tick_ends() {
    let frame = TICK.swap(0, Relaxed);
    if let Some(api) = api().filter(|_| frame != 0) {
        mark(&api, frame, Kind::SimulationEnd);
    }
}

/// Intel's library wants every part of each frame, also of one that no tick made.
fn untold(way: &Way, frame: u64) {
    if let Way::Intel(latency) = way {
        latency.sleep(frame);
        mark(way, frame, Kind::SimulationStart);
        mark(way, frame, Kind::SimulationEnd);
    }
}

/// The frame heaps turn: the tick has built its frame. (Outside of a tick, and at its second turn, nothing.)
pub(super) fn frame_built() {
    let frame = TICK.load(Relaxed);
    if frame != 0 && TURNED.swap(frame, Relaxed) != frame {
        lead::built(frame);
        BUILT.store(frame, Relaxed);
    }
}

/// The thread that feeds the card begins a frame.
pub(super) fn submit_begin() {
    let Some(api) = api() else { return };
    let (frame, ticked) = {
        let mut s = submitting();
        (s.begin(), s.current.is_some_and(|(_, ticked)| ticked))
    };
    FRAME.store(frame, Relaxed);
    if !ticked {
        untold(&api, frame);
    }
    mark(&api, frame, Kind::SubmitStart);
}

/// The number the next present will have, for who is told of its frame before it (0: nobody is told of any).
pub(super) fn next_present() -> u64 {
    let Some(way) = api() else { return 0 };
    let (frame, begun) = submitting().next();
    if !begun {
        untold(&way, frame);
        mark(&way, frame, Kind::SubmitStart);
    }
    frame
}

/// Right before the window's present: the frame's number for [`present_end`] (0: the mode is off).
pub(super) fn present_begin() -> u64 {
    super::antilag::end_of_frame();
    let Some(api) = api() else { return 0 };
    let (frame, ticked) = submitting().present();
    FRAME.store(frame, Relaxed);
    COUNTS[if ticked { 3 } else { 4 }].fetch_add(1, Relaxed);
    mark(&api, frame, Kind::SubmitEnd);
    mark(&api, frame, Kind::PresentStart);
    frame
}

pub(super) fn present_end(frame: u64) {
    if let Some(api) = api().filter(|_| frame != 0) {
        mark(&api, frame, Kind::PresentEnd);
    }
}

/// What was counted since the last line; none while the mode is off.
pub(super) fn line() -> Option<String> {
    let [sleeps, slept, longest, ticked, own, refused] = COUNTS.each_ref().map(|c| c.swap(0, Relaxed));
    counts().then(|| {
        let who = if RESTS.load(Relaxed) { "XeLL" } else { "Reflex" };
        let each = slept as f64 / 1000.0 / sleeps.max(1) as f64;
        format!(
            "{who}: {sleeps} sleeps before a tick, {each:.1} ms each, the longest {:.1} ms; {ticked} presents with a tick's number, {own} with one of their own; {refused} calls refused",
            longest as f64 / 1000.0
        )
    })
}

// ---- What the engine calls ----------------------------------------------------------------------------------------------------------------

static TICKING: AtomicUsize = AtomicUsize::new(0);
static POSTING: AtomicUsize = AtomicUsize::new(0);

/// In place of the engine's tick of the game in play, which reads the pads, moves the world and builds the frame.
extern "system" fn ticking(state: usize) -> usize {
    // SAFETY: what the detour left there: the engine's function, with this signature.
    let original: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(TICKING.load(Acquire)) };
    tick_begins();
    let done = super::tick::timed(|| original(state));
    tick_ends();
    done
}

/// In place of the engine's function by which the thread that draws begins a frame. `token`: 0 for a new one; one that is shown again has its own, and no
/// beginning on the thread that feeds the card. (The upscaler asks for its resets here: a function's place can be taken once.)
extern "system" fn posting(token: u64) -> u64 {
    // SAFETY: as above.
    let original: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(POSTING.load(Acquire)) };
    super::upscaler::frame_begins();
    let built = BUILT.swap(0, Relaxed);
    if token == 0 && counts() {
        lead::drawn(built);
        submitting().post(built);
    }
    original(token)
}

/// Without the first there is no sleep, without the second frames have numbers of their own: the game runs either way.
///
/// # Safety
/// `base` is where the program of `hooks` is mapped; nothing of it runs yet.
pub unsafe fn install(base: usize, hooks: &'static Hooks) {
    for (f, ours, original, what) in [
        (&hooks.ingame_tick, ticking as *const () as usize, &TICKING, "the tick of the game"),
        (&hooks.post_frame_token, posting as *const () as usize, &POSTING, "the beginning of a frame that is drawn"),
    ] {
        let Some(f) = f else {
            tracing::warn!("Reflex: {what} is not in the table for this build");
            continue;
        };
        // SAFETY: by contract; the bytes are compared.
        if let Err(e) = unsafe { darner_loader::detour(base + f.rva, f.entry, f.rip_relative, ours, original) } {
            tracing::warn!("Reflex: {what} at +{:#x}: {e}", f.rva);
        }
    }
}

/// A tick as the engine has them, whose frame begins to be drawn if `drawn`.
#[cfg(test)]
pub(super) fn a_tick(drawn: bool) {
    a_tick_posts(drawn, || {});
    if drawn && counts() {
        submit_begin();
    }
}

/// The same on the tick's own thread, with `work` in it: another thread draws its frame, which begins with [`a_frame_begins`].
#[cfg(test)]
pub(super) fn a_tick_posts(drawn: bool, work: impl FnOnce()) {
    tick_begins();
    work();
    frame_built();
    tick_ends();
    let built = BUILT.swap(0, Relaxed);
    if drawn && counts() {
        submitting().post(built);
    }
}

#[cfg(test)]
pub(super) fn a_frame_begins() {
    if counts() {
        submit_begin();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_has_three_values_and_is_on_by_itself() {
        assert_eq!([None, Some(0.0), Some(1.0), Some(2.0)].map(mode), [ON, OFF, ON, BOOST]);
    }

    #[test]
    fn generated_pictures_of_streamlines_need_the_mode_and_leave_boost() {
        assert_eq!([OFF, ON, BOOST].map(|m| meant(m, true)), [ON, ON, BOOST]);
        assert_eq!([OFF, ON, BOOST].map(|m| meant(m, false)), [OFF, ON, BOOST]);
    }

    #[test]
    fn the_wait_is_ours_while_we_make_pictures_and_the_mode_is_on() {
        assert_eq!([OFF, ON, BOOST].map(|m| waited(m, false, false)), [OFF, ON, BOOST]);
        assert_eq!([OFF, ON, BOOST].map(|m| waited(m, true, false)), [OFF, ON | OURS, BOOST | OURS]);
        assert_eq!([OFF, ON, BOOST].map(|m| waited(m, false, true)), [OFF, ON | OURS, BOOST]);
        assert_eq!([OFF, ON, BOOST].map(|m| waited(m, true, true)), [OFF, ON | OURS, BOOST | OURS]);
        assert_eq!([OFF, ON, BOOST].map(|m| boosted(m, false)), [false, false, true]);
        assert_eq!([OFF, ON, BOOST].map(|m| boosted(m, true)), [false; 3]);
    }

    #[test]
    fn behind_streamline_the_wait_is_ours_only_once_the_driver_holds_nobody() {
        let given = waited(ON, true, false);
        assert!(leads(given, false, false) && leads(given, false, true));
        assert!(!leads(given, true, false) && leads(given, true, true));
        // The setting is off, but what Streamline generates needs the mode: that wait is ours as well.
        assert!(leads(waited(meant(OFF, true), true, false), true, true));
        // Off, or the driver's own: nobody waits by our reckoning.
        for given in [waited(OFF, true, true), waited(ON, false, false), waited(BOOST, false, true)] {
            assert!(!leads(given, false, true) && !leads(given, true, true));
        }
    }

    #[test]
    fn structures_say_their_size_and_lie_as_the_driver_has_them() {
        assert_eq!((version::<SleepMode>(), version::<Marker>()), (0x1_002c, 0x1_0058));
        assert_eq!((std::mem::offset_of!(SleepMode, least_us), std::mem::offset_of!(SleepMode, markers)), (8, 12));
        assert_eq!((std::mem::offset_of!(Marker, frame), std::mem::offset_of!(Marker, kind)), (8, 16));
    }

    #[test]
    fn a_ticks_number_arrives_at_its_present() {
        let mut s = Submitting::new();
        // Two frames on their way: the older one is first.
        s.post(1001);
        s.post(1002);
        assert_eq!((s.begin(), s.present()), (1001, (1001, true)));
        assert_eq!((s.begin(), s.present()), (1002, (1002, true)));
        // Nobody built it, or it never began: a number of its own, each time another.
        s.post(0);
        let own = s.begin();
        assert_eq!(s.present(), (own, false));
        assert!(s.present().0 > own);
        // Who asks for the number before the present gets the one the present has.
        let (next, begun) = s.next();
        assert_eq!((begun, s.next(), s.present()), (false, (next, true), (next, false)));
        // Items that never came are dropped, the oldest first.
        (1..=6).for_each(|n| s.post(2000 + n));
        assert_eq!((s.posted.len(), s.begin()), (POSTED, 2003));
    }

    #[test]
    fn how_long_a_tick_waits_is_known_after_a_while() {
        let after = |frames: usize| (0..frames).fold(0, |before, _| lately(before, 37_000));
        assert!((2_000..3_000).contains(&after(1)) && after(100) > 35_000 && after(1000) <= 37_000);
    }

    #[test]
    fn heaps_that_turn_outside_of_a_tick_build_nothing() {
        frame_built();
        assert_eq!(BUILT.load(Relaxed), 0);
        TICK.store(7, Relaxed);
        frame_built();
        assert_eq!(BUILT.swap(0, Relaxed), 7);
        frame_built();
        assert_eq!(BUILT.load(Relaxed), 0, "its second turn");
        TICK.store(0, Relaxed);
        assert_eq!(frame(), 0, "the mode is off");
    }
}
