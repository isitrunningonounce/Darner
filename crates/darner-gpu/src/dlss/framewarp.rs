//! NVIDIA Reflex 2 Frame Warp: just before a picture is shown it is turned to where the
//! camera will point by then, so a turn of the mouse or the stick shows in the frame already
//! drawn instead of the next one. Off unless asked for (F1 > Picture > NVIDIA Frame Warp,
//! `DARNER_FRAME_WARP`).
//!
//! The warp is NVIDIA's, NGX feature 15 in its own runtime, `nvngx_latewarp.dll`. That file
//! is in no NVIDIA SDK or driver package and Darner may not hand it out: the player puts
//! their own copy in `dlss\` beside `darner.exe` (copied from there into the DLSS model
//! folder once) or in the model folder itself. NGX's core loads it from there and checks
//! NVIDIA's signature; Darner takes only a file of runtime version 310, whose parameters
//! are the ones set below ([`RUNTIME_MAJOR`]).
//!
//! How far to turn is foretold ([`predict`]): only the motion after the input the frame's
//! camera took, from the mouse's counts or the stick's hold, set to the even time from input
//! to warp, faded out below a turn the eye cannot see, smoothed, and kept within the reach
//! (F1 > Picture > Frame Warp reach, 1.9 degrees unless set) by a soft knee. Above about 2
//! degrees NVIDIA's runtime leaves its clean single-pass kernel for one with holes and
//! dither, so the reach goes past that only when asked. The turn is about the eye
//! (`DARNER_FRAME_WARP_ORBIT=0`): nothing within the picture is uncovered.
//!
//! The picture and its depth are mirrored 96 pixels out at each edge before the warp and
//! cropped after ([`margin`], `DARNER_FRAME_WARP_EDGE_PAD`), so the edges a turn brings in
//! show a reflection instead of one smeared row.
//!
//! Without frame generation the warp runs at the present on the picture as shown (after the
//! DLSS 5 pass), with the depth and camera frame generation keeps of each frame
//! (`crate::dlssfg::warp_inputs`). With Darner's own DLSS frame generation the title's
//! picture is warped before the generation, and the generation is given the bidirectional
//! distortion field of the turn ([`field`]), so the frames between match the warped picture
//! to the unwarped depth and motion vectors (`DARNER_FRAME_WARP_WITH_FG`,
//! `DARNER_FRAME_WARP_FG_FIELD`). A refused field stops the warp under generation until the
//! window's size changes. FSR, DittoSR and motion-vector generation take no field: the warp
//! stands aside for them. Streamline's frame generation presents in a swap chain of its own:
//! the picture is warped at the present as without generation, about the eye, and the same
//! field is tagged for its generation (`kBufferTypeBidirectionalDistortionField`,
//! `crate::slfg::before_present`), where the picture fills the back buffer.
//!
//! The interface, where it is in the picture, moves with the turn (a few pixels at most);
//! planes the title lays over its picture are put on after the warp.

use super::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};

use std::sync::atomic::AtomicU8;

use crate::dlssfg::View;

pub(crate) mod field;
mod margin;
mod predict;

pub(crate) use predict::ConsumedInput;
use predict::{CameraTuning, now_ns, orbit_view, pose};

/// NGX's feature number of the runtime.
const ID: i32 = 15;
/// The runtime's file.
pub const LIBRARY: &str = "nvngx_latewarp.dll";
/// The runtime's major version whose parameters are known.
const RUNTIME_MAJOR: u16 = 310;

static ASKED: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------------------------------
// Settings and tuning
// ---------------------------------------------------------------------------------------

/// The reach unless set: below the 2 degrees where the runtime leaves its clean kernel.
pub const DEFAULT_REACH_DEG: f32 = 1.9;
static REACH_BITS: AtomicU32 = AtomicU32::new(DEFAULT_REACH_DEG.to_bits());

/// A reach in degrees as `DARNER_FRAME_WARP_MAX_DEG` or the settings file gives it: a
/// finite number, held to 0.5 to 15.
pub fn parse_reach(text: &str) -> Option<f32> {
    text.trim().trim_end_matches('°').trim().parse::<f32>().ok().filter(|d| d.is_finite()).map(|d| d.clamp(0.5, 15.0))
}

/// The most the warp turns a frame (degrees, before the camera's, frame rate's and zoom's
/// shares): a valid `DARNER_FRAME_WARP_MAX_DEG` wins, then the setting, then 1.9.
fn resolve_reach(env: Option<&str>, setting: Option<f32>) -> f32 {
    env.and_then(parse_reach).or(setting.filter(|d| d.is_finite())).unwrap_or(DEFAULT_REACH_DEG).clamp(0.5, 15.0)
}

/// The reach from the settings (`None`: 1.9 degrees), from any thread at any time.
pub fn set_reach(degrees: Option<f32>) {
    let env = std::env::var("DARNER_FRAME_WARP_MAX_DEG").ok();
    let reach = resolve_reach(env.as_deref(), degrees);
    if REACH_BITS.swap(reach.to_bits(), Relaxed) != reach.to_bits() {
        tracing::info!(degrees = reach, "Frame Warp: reach changed");
    }
}

fn reach_degrees() -> f64 {
    f64::from(f32::from_bits(REACH_BITS.load(Relaxed)))
}

/// An on/off variable: `0|off|false|no` and `1|on|true|yes`; anything else keeps `default`.
fn switch(value: Option<&str>, default: bool) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if matches!(v.as_str(), "0" | "off" | "false" | "no") => false,
        Some(v) if matches!(v.as_str(), "1" | "on" | "true" | "yes") => true,
        _ => default,
    }
}

/// The mirrored margin unless set, output pixels an edge.
const DEFAULT_EDGE_PAD: u32 = 96;

/// `DARNER_FRAME_WARP_EDGE_PAD`: pixels an edge (96 unless a whole number is given; 0 none),
/// to whole compute groups of 8, at most 256.
fn margin_pixels(value: Option<&str>) -> u32 {
    value.and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(DEFAULT_EDGE_PAD).min(256) / 8 * 8
}

/// What the environment sets, read once (`DARNER_FRAME_WARP_*`).
struct Tuning {
    camera: CameraTuning,
    with_fg: bool,
    fg_field: bool,
    edge_pad: u32,
    delay_ns: u64,
    trace: bool,
}

fn tuning() -> &'static Tuning {
    static TUNING: OnceLock<Tuning> = OnceLock::new();
    TUNING.get_or_init(|| {
        let var = |name: &str| std::env::var(name).ok();
        let delay_ms = var("DARNER_FRAME_WARP_INPUT_DELAY_MS")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .map_or(0.0, |v| v.clamp(0.0, 50.0));
        let t = Tuning {
            camera: CameraTuning::parse(var("DARNER_FRAME_WARP_ORBIT").as_deref(), var("DARNER_FRAME_WARP_PITCH").as_deref()),
            with_fg: switch(var("DARNER_FRAME_WARP_WITH_FG").as_deref(), true),
            fg_field: switch(var("DARNER_FRAME_WARP_FG_FIELD").as_deref(), true),
            edge_pad: margin_pixels(var("DARNER_FRAME_WARP_EDGE_PAD").as_deref()),
            delay_ns: (delay_ms * 1e6) as u64,
            trace: var("DARNER_FRAME_WARP_TRACE").as_deref() == Some("1"),
        };
        tracing::info!(
            with_fg = t.with_fg,
            fg_field = t.fg_field,
            orbit = t.camera.orbit,
            stick_pitch = t.camera.stick_pitch,
            edge_pad = t.edge_pad,
            input_delay_ms = delay_ms,
            reach_degrees = reach_degrees(),
            "Frame Warp: effective tuning (DARNER_FRAME_WARP_* applied)"
        );
        t
    })
}

fn camera_tuning() -> &'static CameraTuning {
    &tuning().camera
}

// ---------------------------------------------------------------------------------------
// State and status
// ---------------------------------------------------------------------------------------

/// Why the warp did or did not warp the last picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum WarpState {
    /// Armed: nothing to warp at the last picture (a still camera, a reset).
    Ready = 0,
    /// The last picture was warped.
    Active = 1,
    /// NGX or the feature failed: off for the run (the log says why).
    NgxFailed = 2,
    /// A frame generator that takes no warp, or `DARNER_FRAME_WARP_WITH_FG=0`.
    BlockedByFg = 3,
    /// The frame generation refused the distortion field (until a resize).
    FieldRefused = 4,
    /// The mouse turns the camera and its scale is still being learned.
    CalibratingMouse = 5,
    /// No frame with depth and a camera came to the present.
    NoFrame = 6,
}

impl WarpState {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Active,
            2 => Self::NgxFailed,
            3 => Self::BlockedByFg,
            4 => Self::FieldRefused,
            5 => Self::CalibratingMouse,
            6 => Self::NoFrame,
            _ => Self::Ready,
        }
    }
}

static STATE: AtomicU8 = AtomicU8::new(WarpState::Ready as u8);
/// NGX refused the feature or an evaluation on the plain path: for the run.
static NGX_FAILED: AtomicBool = AtomicBool::new(false);
static LAST_AGE_MS_X10: AtomicU32 = AtomicU32::new(0);
static LAST_WARP_DEG_X100: AtomicU32 = AtomicU32::new(0);

/// Notes why the last picture was (not) warped; nothing while the warp is off.
pub(crate) fn note(state: WarpState) {
    if ASKED.load(Relaxed) {
        STATE.store(state as u8, Relaxed);
    }
}

/// A resize clears a refused field; the next frame says its own reason.
pub(crate) fn clear_field_refused() {
    let _ = STATE.compare_exchange(WarpState::FieldRefused as u8, WarpState::Ready as u8, Relaxed, Relaxed);
}

/// Asks for the warp or for none, from any thread at any time.
pub fn ask(on: bool) {
    if ASKED.swap(on, Relaxed) != on {
        let _ = tuning();
        GENERATION.fetch_add(1, Relaxed);
        STATE.store(WarpState::Ready as u8, Relaxed);
        LAST_AGE_MS_X10.store(0, Relaxed);
        LAST_WARP_DEG_X100.store(0, Relaxed);
        tracing::info!(on, "Frame Warp: asked");
    }
}

/// Whether it is asked for, for the F3 panel.
pub fn asked() -> bool {
    ASKED.load(Relaxed)
}

/// Whether the card offers it: NGX is ready (an NVIDIA RTX card with a driver that runs
/// DLSS). The F1 row is shown only then.
pub fn offered() -> bool {
    super::ngx().is_some()
}

/// Whether Streamline's frame generation generates now: it presents in its own swap chain.
fn streamline_generating() -> bool {
    crate::slfg::live() && crate::dlssfg::asked_count() != 0
}

/// Whether Streamline's frame generation generates now and the warp stands aside for it:
/// it goes with Streamline only with the turn's distortion field, tagged for its generation
/// ([`streamline_field`]), which `DARNER_FRAME_WARP_WITH_FG=0` or `DARNER_FRAME_WARP_FG_FIELD=0`
/// turn off.
fn streamline_blocks() -> bool {
    streamline_generating() && !(tuning().with_fg && tuning().fg_field)
}

/// Whether the warp is asked for and can run: the frame's depth and camera are then kept
/// for the present (`crate::dlssfg::dispatched`).
pub(crate) fn wanted() -> bool {
    ASKED.load(Relaxed) && offered() && !streamline_blocks()
}

/// Whether the warp ran on the picture last shown, for the F3 panel.
pub fn running() -> bool {
    ASKED.load(Relaxed) && WarpState::from_u8(STATE.load(Relaxed)) == WarpState::Active
}

/// The F3 panel's row: its value and whether it runs; `None` on a card that does not offer
/// it while it is not asked for.
pub fn panel() -> Option<(&'static str, bool)> {
    use darner_core::i18n::text;
    let asked = ASKED.load(Relaxed);
    if !asked {
        return offered().then(|| (text("perf.off"), false));
    }
    // Without the runtime the warp never runs: say so, not that it stands aside (which
    // reads as frame generation holding it).
    if offered() && runtime_refusal().is_some() {
        return Some((text("perf.frame_warp.no_runtime"), false));
    }
    Some(match current_state() {
        Some(WarpState::Active) => (text("perf.on"), true),
        Some(WarpState::Ready) => (text("perf.frame_warp.ready"), true),
        Some(WarpState::CalibratingMouse) => (text("perf.frame_warp.calibrating"), false),
        _ => (text("perf.frame_warp.aside"), false),
    })
}

/// The state with what holds whatever the last picture did; `None` where a status text of
/// its own says it ([`status`]).
fn current_state() -> Option<WarpState> {
    if !offered() || runtime_refusal().is_some() {
        return None;
    }
    if NGX_FAILED.load(Relaxed) {
        return Some(WarpState::NgxFailed);
    }
    if streamline_blocks() {
        return Some(WarpState::BlockedByFg);
    }
    Some(WarpState::from_u8(STATE.load(Relaxed)))
}

/// For the settings menu: how the warp stands now.
pub fn status() -> String {
    use darner_core::i18n::{format, text};
    if !ASKED.load(Relaxed) {
        return String::new();
    }
    if !offered() {
        return text("status.frame_warp_no_card").to_owned();
    }
    if let Some(why) = runtime_refusal() {
        return format("status.frame_warp_said", &[&why]);
    }
    let Some(state) = current_state() else { return String::new() };
    match state {
        WarpState::Active => {
            let age = f64::from(LAST_AGE_MS_X10.load(Relaxed)) / 10.0;
            let degrees = f64::from(LAST_WARP_DEG_X100.load(Relaxed)) / 100.0;
            format("status.frame_warp_active", &[&format_args!("{age:.1}"), &format_args!("{degrees:.2}")])
        }
        WarpState::Ready => text("status.frame_warp_ready").to_owned(),
        WarpState::CalibratingMouse => text("status.frame_warp_calibrating").to_owned(),
        WarpState::NgxFailed => text("status.frame_warp_ngx_failed").to_owned(),
        WarpState::BlockedByFg if streamline_generating() => text("status.frame_warp_frame_generation").to_owned(),
        WarpState::BlockedByFg if !tuning().with_fg => text("status.frame_warp_with_fg_off").to_owned(),
        WarpState::BlockedByFg => text("status.frame_warp_other_generator").to_owned(),
        WarpState::FieldRefused => text("status.frame_warp_field_refused").to_owned(),
        WarpState::NoFrame => text("status.frame_warp_no_frame").to_owned(),
    }
}

// ---------------------------------------------------------------------------------------
// Input, from `darner-hle`
// ---------------------------------------------------------------------------------------

/// Counts look locks, menus and view switches: a frame of another generation is not
/// compared with this one's.
static GENERATION: AtomicU64 = AtomicU64::new(1);
static FIRST_PERSON: AtomicBool = AtomicBool::new(false);
static VEHICLE: AtomicBool = AtomicBool::new(false);
/// Whether the player looks through the camera now (`darner-hle`: the look hook asks for
/// the camera, no wheel or menu is open); none: always.
static LOOK: OnceLock<fn() -> bool> = OnceLock::new();
static LOCKED: AtomicBool = AtomicBool::new(false);

/// Sets what says whether the player looks through the camera now ([`LOOK`]).
pub fn set_look_source(source: fn() -> bool) {
    let _ = LOOK.set(source);
}

/// Whether the look is locked (a menu, a wheel, a cutscene): a change starts a generation.
fn look_locked() -> bool {
    let locked = LOOK.get().is_some_and(|looks| !looks());
    if LOCKED.swap(locked, Relaxed) != locked {
        GENERATION.fetch_add(1, Relaxed);
    }
    locked
}

/// The view is first person or not.
pub fn set_first_person(on: bool) {
    FIRST_PERSON.store(on, Relaxed);
}

/// The player sits in a vehicle or not.
pub fn set_vehicle(on: bool) {
    VEHICLE.store(on, Relaxed);
}

/// Raw mouse counts, from the look hook's input thread, while the mouse is captured.
pub fn record_mouse_counts(dx: i32, dy: i32) {
    if !ASKED.load(Relaxed) || (dx == 0 && dy == 0) || look_locked() {
        return;
    }
    let mut tracker = pose();
    let (x, y) = tracker.live_mouse;
    tracker.push_mouse(now_ns(), x + i64::from(dx), y + i64::from(dy));
}

/// The title took the mouse's counts so far; `scale` is the radians a count turns now
/// (right, up).
pub fn mark_input_consumed(scale: [f32; 2]) {
    if ASKED.load(Relaxed) {
        let mut tracker = pose();
        tracker.consumed.scale = scale.map(f64::from);
        tracker.consume_mouse(now_ns());
    }
}

/// Counts the title will never take (the mouse let go, a wheel open): dropped, and a new
/// generation starts.
pub fn discard_mouse() {
    if ASKED.load(Relaxed) {
        let mut tracker = pose();
        if tracker.live_mouse != (tracker.consumed.mouse_x, tracker.consumed.mouse_y) {
            tracker.consume_mouse(now_ns());
            GENERATION.fetch_add(1, Relaxed);
        }
    }
}

/// The first pad's right stick (`-1..=1`, up positive), from every poll of the pads.
pub fn record_stick(rx: f32, ry: f32) {
    if !ASKED.load(Relaxed) || look_locked() {
        return;
    }
    let ts = now_ns();
    let mut tracker = pose();
    let (sx, sy) = tracker.integrate_stick(ts, rx, ry);
    tracker.consumed.stick_x = sx;
    tracker.consumed.stick_y = sy;
    tracker.consumed.stick_ts = ts;
}

/// What the title had taken of both devices, beside a frame's camera (`crate::dlssfg`).
pub(crate) fn snapshot_consumed() -> ConsumedInput {
    if !ASKED.load(Relaxed) {
        return ConsumedInput::default();
    }
    let tracker = pose();
    ConsumedInput {
        generation: GENERATION.load(Relaxed),
        first: FIRST_PERSON.load(Relaxed),
        vehicle: VEHICLE.load(Relaxed),
        frame_ns: now_ns(),
        ..tracker.consumed
    }
}

/// The newest camera the render thread read (none after a cut), with its input snapshot.
pub(crate) fn publish_view(view: Option<View>, consumed: ConsumedInput) {
    if ASKED.load(Relaxed) {
        pose().latest = view.map(|v| (v, consumed));
    }
}

/// A frame came to the present without its depth or camera: nothing learned carries on.
pub(crate) fn missed_present() {
    if ASKED.load(Relaxed) {
        pose().missed_present();
    }
}

// ---------------------------------------------------------------------------------------
// NVIDIA's runtime
// ---------------------------------------------------------------------------------------

/// Why the runtime may not be used, if it may not: missing from the model folder (after the
/// copy from `dlss\` beside the program), unreadable, or of another version than the one whose
/// parameters are known.
fn runtime_refusal() -> Option<String> {
    static CHECKED: OnceLock<Option<String>> = OnceLock::new();
    CHECKED
        .get_or_init(|| {
            let Some(folder) = super::model_folder().map(std::path::PathBuf::from) else {
                return Some(format!("no DLSS model folder for {LIBRARY}"));
            };
            let there = folder.join(LIBRARY);
            if !there.is_file() {
                // `dlss\` beside the program, or `dlss5-compat\` where a test build that carries
                // the runtime writes it out (`DARNER_EMBED_LATEWARP`).
                let beside = ["dlss", "dlss5-compat"]
                    .into_iter()
                    .filter_map(|name| crate::fetched::beside_exe(name).map(|d| d.join(LIBRARY)))
                    .find(|f| f.is_file());
                match beside.map(|from| std::fs::copy(from, &there)) {
                    Some(Ok(_)) => tracing::info!("Frame Warp: {LIBRARY} copied into the DLSS model folder"),
                    Some(Err(error)) => return Some(format!("{LIBRARY} could not be copied into {}: {error}", folder.display())),
                    None => return Some(format!("{LIBRARY} is not in dlss\\ beside darner.exe nor in {}", folder.display())),
                }
            }
            let bytes = match std::fs::read(&there) {
                Ok(bytes) => bytes,
                Err(error) => return Some(format!("{LIBRARY} could not be read: {error}")),
            };
            version_refusal(crate::dlssfg::file_version(&bytes))
        })
        .clone()
}

/// Why a runtime of `version` may not be used, if it may not.
fn version_refusal(version: Option<[u16; 4]>) -> Option<String> {
    match version {
        Some(v) if v[0] == RUNTIME_MAJOR => {
            tracing::info!(version = ?v, "Frame Warp: {LIBRARY} accepted");
            None
        }
        Some(v) => Some(format!("{LIBRARY} is version {}.{}.{}.{}; Darner knows version {RUNTIME_MAJOR}", v[0], v[1], v[2], v[3])),
        None => Some(format!("{LIBRARY} has no version")),
    }
}

/// The feature, made for a picture of one size, and its output.
struct Pass {
    feature: Feature,
    output: ID3D12Resource,
    key: Key,
}

/// What a pass is made for: the picture's size and format.
type Key = ([u32; 2], i32);

struct Session {
    pass: Option<Arc<Pass>>,
    refused: Option<Key>,
    /// Evaluations made, the runtime's frame number.
    frames: u32,
    /// The inputs' serial the pass last ran with.
    serial: u64,
}

impl Session {
    const fn new() -> Self {
        Self { pass: None, refused: None, frames: 0, serial: 0 }
    }
}

/// The present's warp, and the one before frame generation (whose textures pass through
/// other barriers).
static SESSION: Mutex<Session> = Mutex::new(Session::new());
static GEN_SESSION: Mutex<Session> = Mutex::new(Session::new());

/// What the present's list names for the warp, and passes let go of ([`left`]).
static LEAVING: Mutex<neural::Leaving> = Mutex::new(neural::Leaving::NEW);

/// What [`at_present`] left to be dropped once the list it recorded into has run, for whoever
/// sent that list, after it is sent: before that `crate::host::retire` knows nothing of it.
/// `None` if nothing.
pub(crate) fn left() -> Option<Box<dyn std::any::Any + Send>> {
    LEAVING.lock().unwrap_or_else(|e| e.into_inner()).left()
}

/// Holds `thing` until the present's list has run ([`left`]).
fn hold<T: Send + 'static>(thing: T) {
    LEAVING.lock().unwrap_or_else(|e| e.into_inner()).hold(thing);
}

/// The generation's list did not run after all: a feature it was to make was never made on
/// the card, so the pass goes and the next frame makes another.
pub(crate) fn not_run() {
    let mut session = GEN_SESSION.lock().unwrap_or_else(|e| e.into_inner());
    LEAVING.lock().unwrap_or_else(|e| e.into_inner()).take(&mut session.pass);
}

fn create(ngx: &Ngx, list: &ID3D12GraphicsCommandList, size: [u32; 2]) -> Result<Feature, String> {
    let _guard = lock();
    let mut params = std::ptr::null_mut();
    // SAFETY: NGX owns the map and writes it to a live out parameter.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        return Err(format!("parameter map {}", result_text(result)));
    }
    let map = Map { params, layout: ngx.layout };
    map.set_u32(c"Latewarp.Output.Width", size[0]);
    map.set_u32(c"Latewarp.Output.Height", size[1]);
    let mut handle = std::ptr::null_mut();
    // SAFETY: Darner's initialized NGX core, an open list and its own parameter map.
    let result = unsafe { (ngx.create)(list.as_raw(), ID, params, &mut handle) };
    if !succeeded(result) || handle.is_null() {
        // SAFETY: no feature retained this map.
        unsafe { (ngx.destroy)(params) };
        return Err(format!("NGX feature {ID} {}", result_text(result)));
    }
    CREATED.fetch_add(1, Relaxed);
    Ok(Feature {
        params: params as usize,
        handle: handle as usize,
        history: History::default(),
        render: size,
        output: size,
        auto_exposure: false,
        roughness_packed: false,
    })
}

/// A matrix as the runtime reads it: sixteen floats, row by row.
pub(crate) fn floats(m: &[[f64; 4]; 4]) -> [f32; 16] {
    std::array::from_fn(|i| m[i / 4][i % 4] as f32)
}

/// Records the warp of `color` (of `size`, where shaders read it) into the pass's output,
/// with `depth` (of `depth_size`, where shaders read it), from camera `rendered` to `target`.
/// NGX's result.
#[allow(clippy::too_many_arguments)]
fn evaluate(
    ngx: &Ngx,
    list: &ID3D12GraphicsCommandList,
    pass: &Pass,
    color: &ID3D12Resource,
    depth: &ID3D12Resource,
    size: [u32; 2],
    depth_size: [u32; 2],
    depth_inverted: bool,
    rendered: &View,
    target: &View,
    frame: u32,
) -> u32 {
    // The four matrices, alive through the evaluation, which copies them. With no matrix
    // buffer the runtime takes its clean single-pass gather for turns under 2 degrees.
    let target_view = floats(&target.from_world);
    let target_clip = floats(&target.to_clip);
    let rendered_view = floats(&rendered.from_world);
    let rendered_clip = floats(&rendered.to_clip);
    let map = Map { params: pass.feature.params as *mut Params, layout: ngx.layout };
    let _guard = lock();
    let subrect = |name: &str, [w, h]: [u32; 2]| {
        for (tail, value) in [(".Subrect.Base.X", 0), (".Subrect.Base.Y", 0), (".Subrect.Width", w), (".Subrect.Height", h)] {
            let key = std::ffi::CString::new(format!("{name}{tail}")).expect("no NUL in a key");
            map.set_u32(&key, value);
        }
    };
    map.set_resource(c"Latewarp.HudlessColor", color.as_raw());
    map.set_resource(c"Depth", depth.as_raw());
    map.set_resource(c"Output", pass.output.as_raw());
    // The interface is in the colour: no separate interface layer, no mask.
    map.set_resource(c"Latewarp.Backbuffer", std::ptr::null_mut());
    map.set_resource(c"Latewarp.UIColorAlpha", std::ptr::null_mut());
    map.set_resource(c"MotionVectors", std::ptr::null_mut());
    map.set_resource(c"Latewarp.NoWarpMask", std::ptr::null_mut());
    map.set_resource(c"Latewarp.MatrixBuffer", std::ptr::null_mut());
    map.set_pointer(c"Latewarp.WorldToViewMatrix", target_view.as_ptr().cast());
    map.set_pointer(c"Latewarp.ViewToClipMatrix", target_clip.as_ptr().cast());
    map.set_pointer(c"Latewarp.PrevRenderedWorldToViewMatrix", rendered_view.as_ptr().cast());
    map.set_pointer(c"Latewarp.PrevRenderedViewToClipMatrix", rendered_clip.as_ptr().cast());
    subrect("Latewarp.HudlessColor", size);
    subrect("Latewarp.Output", size);
    subrect("Latewarp.Depth", depth_size);
    map.set_i32(c"Latewarp.DepthInverted", i32::from(depth_inverted));
    map.set_i32(c"Latewarp.IsRenderedFrame", 0);
    map.set_u32(c"Latewarp.EvalFlags", 0);
    map.set_u32(c"Latewarp.UsePremultiplyUIAlpha", 0);
    map.set_u32(c"Latewarp.FrameID", frame);
    // SAFETY: the caller's open list and textures, live until the list has run; the matrices
    // live through the call.
    unsafe { (ngx.evaluate)(list.as_raw(), pass.feature.handle as *const c_void, map.params, std::ptr::null()) }
}

/// The pass of `session` for a picture of `size` and `format`, made anew where it was made
/// for another; the old one goes to `keep`. `Err` where it could not be made.
fn pass_for(
    session: &mut Session,
    host: &crate::host::Host,
    ngx: &Ngx,
    list: &ID3D12GraphicsCommandList,
    size: [u32; 2],
    format: DXGI_FORMAT,
    keep: &mut Vec<Box<dyn std::any::Any + Send>>,
) -> Result<Arc<Pass>, String> {
    let key: Key = (size, format.0);
    if session.refused == Some(key) {
        return Err("refused before".to_owned());
    }
    if session.pass.as_ref().is_none_or(|p| p.key != key) {
        if let Some(pass) = session.pass.take() {
            keep.push(Box::new(pass));
        }
        let made = neural::surface(&host.device, size, neural::written_format(format))
            .and_then(|output| create(ngx, list, size).map(|feature| Pass { feature, output, key }));
        match made {
            Ok(pass) => {
                tracing::info!(?size, format = format.0, "Frame Warp: the pass is made");
                session.pass = Some(Arc::new(pass));
                session.refused = None;
            }
            Err(reason) => {
                session.refused = Some(key);
                return Err(reason);
            }
        }
    }
    session.pass.clone().ok_or_else(|| "no pass".to_owned())
}

// ---------------------------------------------------------------------------------------
// The warp
// ---------------------------------------------------------------------------------------

/// A title frame as the warp takes it.
pub(crate) struct Frame<'a> {
    /// Its depth, where shaders read it, and the part of it the frame uses.
    pub(crate) depth: &'a ID3D12Resource,
    pub(crate) depth_size: [u32; 2],
    pub(crate) depth_inverted: bool,
    pub(crate) reset: bool,
    /// The camera it was drawn with.
    pub(crate) view: View,
    pub(crate) consumed: ConsumedInput,
}

/// How the picture the warp turns goes on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WarpPath {
    /// Shown at once.
    Direct,
    /// Given to DLSS frame generation without a field.
    FrameGeneration,
    /// Given to DLSS frame generation with the rotation's field: a turn about the eye only.
    RotationField,
}

impl WarpPath {
    fn for_generation(field: bool, refused: bool) -> Option<Self> {
        match (field, refused) {
            (false, _) => Some(Self::FrameGeneration),
            (true, false) => Some(Self::RotationField),
            (true, true) => None,
        }
    }

    fn radius(self, radius: f64) -> f64 {
        if self == Self::RotationField { 0.0 } else { radius }
    }
}

/// How the warp at the present goes on, for a picture of `size` copied to a back buffer of
/// `back`: shown at once, or under Streamline's frame generation (`streamline`) about the eye
/// with the field tagged, where the picture fills the back buffer; `None`: it stands aside.
fn present_path(streamline: bool, size: [u32; 2], back: [u32; 2]) -> Option<WarpPath> {
    match (streamline, size == back) {
        (false, _) => Some(WarpPath::Direct),
        (true, true) => Some(WarpPath::RotationField),
        (true, false) => None,
    }
}

/// How Darner's own DLSS frame generation takes the warp, where it does (`refused`: the field
/// was refused since the last resize).
pub(crate) fn generation_path(refused: bool) -> Option<WarpPath> {
    if !wanted() || !tuning().with_fg {
        return None;
    }
    WarpPath::for_generation(tuning().fg_field, refused)
}

/// The camera to warp `frame` to, foretold now; `None` where the turn is too small to see.
fn foretell(frame: &Frame, path: WarpPath) -> Option<View> {
    let c = frame.consumed;
    let pred = {
        let mut tracker = pose();
        let reset = frame.reset
            || look_locked()
            || c.generation != GENERATION.load(Relaxed)
            || c.first != FIRST_PERSON.load(Relaxed)
            || c.vehicle != VEHICLE.load(Relaxed);
        tracker.predict(&frame.view, c, now_ns(), tuning().delay_ns, reset, reach_degrees())
    };
    note(if NGX_FAILED.load(Relaxed) {
        WarpState::NgxFailed
    } else if pred.calibrating {
        WarpState::CalibratingMouse
    } else {
        WarpState::Ready
    });
    let [yaw, pitch] = pred.turn;
    let degrees = yaw.hypot(pitch).to_degrees();
    LAST_AGE_MS_X10.store((pred.age_ms * 10.0).round() as u32, Relaxed);
    LAST_WARP_DEG_X100.store((degrees * 100.0).round() as u32, Relaxed);
    if tuning().trace {
        tracing::info!(
            frame_ns = c.frame_ns,
            mouse_ns = c.mouse_ts,
            pad_ns = c.stick_ts,
            first = c.first,
            vehicle = c.vehicle,
            observed = ?pred.observed,
            raw = ?pred.raw,
            applied = ?pred.turn,
            next_frame_residual = ?pred.error,
            radius = path.radius(pred.radius),
            newer = pred.newer,
            trusted = pred.trusted,
            age_ms = pred.age_ms,
            "Frame Warp: camera trace (radians)"
        );
    }
    (degrees >= 0.02).then(|| orbit_view(&frame.view, yaw, pitch, path.radius(pred.radius)))
}

/// Records the warp of `picture` (of `size` and `format`, where shaders read it, left so)
/// from `frame`'s camera to `target`, in `session`. On success `copy_into` is given the
/// result (in copy-source state) and the box of it to copy into the picture. What the list
/// names, to keep until it has run, with whether the warp was recorded.
#[allow(clippy::too_many_arguments)]
fn record(
    session: &mut Session,
    host: &crate::host::Host,
    ngx: &Ngx,
    list: &ID3D12GraphicsCommandList,
    picture: &ID3D12Resource,
    size: [u32; 2],
    format: DXGI_FORMAT,
    frame: &Frame,
    target: &View,
    copy_into: impl FnOnce(&ID3D12Resource, Option<D3D12_BOX>),
) -> (Vec<Box<dyn std::any::Any + Send>>, bool) {
    let mut keep: Vec<Box<dyn std::any::Any + Send>> = Vec::new();
    // The mirrored margin, where the picture and the depth allow it.
    let pad = tuning().edge_pad;
    let mut mirrored = None;
    if pad != 0 {
        let output = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: neural::written_format(format),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        // SAFETY: live textures.
        let (color_desc, depth_desc) = unsafe { (picture.GetDesc(), frame.depth.GetDesc()) };
        if let Some(layout) = margin::Layout::new(&color_desc, &depth_desc, &output, frame.depth_size, pad) {
            let mut margin = margin::MARGIN.lock().unwrap_or_else(|e| e.into_inner());
            mirrored = margin
                .get_or_insert_with(margin::Margin::default)
                .record(&host.device, list, picture, frame.depth, layout)
                .map(|m| (m, layout));
        }
    }
    let (pass_size, pass_format) = match &mirrored {
        Some((_, layout)) => (layout.wide(), layout.format),
        None => (size, format),
    };
    let pass = match pass_for(session, host, ngx, list, pass_size, pass_format, &mut keep) {
        Ok(pass) => pass,
        Err(reason) => {
            let was_mirrored = mirrored.is_some();
            if let Some((m, _)) = mirrored {
                keep.push(Box::new(m.hold));
            }
            fail(&reason, was_mirrored);
            return (keep, false);
        }
    };
    keep.push(Box::new(pass.clone()));
    session.frames = session.frames.wrapping_add(1);
    let frame_id = session.frames;
    let (result, crop) = match &mirrored {
        Some((m, layout)) => (
            evaluate(
                ngx,
                list,
                &pass,
                &m.targets.color,
                &m.targets.depth,
                layout.wide(),
                layout.wide_depth(),
                frame.depth_inverted,
                &layout.camera(&frame.view),
                &layout.camera(target),
                frame_id,
            ),
            Some(layout.crop()),
        ),
        None => (
            evaluate(ngx, list, &pass, picture, frame.depth, size, frame.depth_size, frame.depth_inverted, &frame.view, target, frame_id),
            None,
        ),
    };
    let was_mirrored = mirrored.is_some();
    if let Some((m, _)) = mirrored {
        keep.push(Box::new(m.hold));
    }
    if !succeeded(result) {
        session.refused = Some(pass.key);
        if let Some(gone) = session.pass.take() {
            keep.push(Box::new(gone));
        }
        fail(&format!("the evaluation returned {}", result_text(result)), was_mirrored);
        return (keep, false);
    }
    let barrier = |before, after| {
        // SAFETY: an open list and our live output in `before`.
        unsafe { list.ResourceBarrier(&[crate::host::transition(&pass.output, before, after)]) };
    };
    barrier(D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    copy_into(&pass.output, crop);
    barrier(D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    note(WarpState::Active);
    static LAST_LOG: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST_LOG.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_none_or(|t| t.elapsed() >= Duration::from_secs(5)) {
        *last = Some(Instant::now());
        tracing::info!(
            age_ms = f64::from(LAST_AGE_MS_X10.load(Relaxed)) / 10.0,
            degrees = f64::from(LAST_WARP_DEG_X100.load(Relaxed)) / 100.0,
            mirrored = was_mirrored,
            "Frame Warp: telemetry"
        );
    }
    (keep, true)
}

/// A warp that failed: a mirrored one falls back to the plain warp from the next picture,
/// a plain one stays off for the run.
fn fail(reason: &str, mirrored: bool) {
    if mirrored {
        tracing::warn!(%reason, "Frame Warp: the mirrored warp failed; the plain warp runs from the next picture");
        if let Some(m) = margin::MARGIN.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            m.disable();
        }
    } else {
        tracing::warn!(%reason, "Frame Warp unavailable for this run, the picture is shown as it is");
        NGX_FAILED.store(true, Relaxed);
        note(WarpState::NgxFailed);
    }
}

/// The frame's inputs for the present that comes ([`frame_inputs`]).
static INPUTS: Mutex<Option<crate::dlssfg::WarpInputs>> = Mutex::new(None);

/// Before the present hands the frame on: the frame's inputs are read while they are there.
pub(crate) fn frame_inputs() {
    if !ASKED.load(Relaxed) {
        return;
    }
    *INPUTS.lock().unwrap_or_else(|e| e.into_inner()) = crate::dlssfg::warp_inputs();
}

/// NGX, where the warp may record now.
fn may_run() -> Option<&'static Ngx> {
    if !ASKED.load(Relaxed) || NGX_FAILED.load(Relaxed) {
        return None;
    }
    let ngx = super::ngx()?;
    runtime_refusal().is_none().then_some(ngx)
}

/// At the present, in `list` (a list of the layer's that runs before the picture is copied
/// to the window), after the DLSS 5 pass: the warp of `shown`, the title's picture as shown
/// (of `size`, copied to a back buffer of `back`), with the frame's depth and camera
/// (`frame_inputs`), its result copied back into `shown`. Nothing where the warp is off or
/// stands aside: the picture stays as it is.
///
/// Under Streamline's frame generation the turn is about the eye and its distortion field is
/// recorded for the present's tags ([`streamline_field`]), as Darner's own generation takes
/// it; only where the picture fills the back buffer, since the field maps the whole of it.
pub(crate) fn at_present(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    shown: &crate::resource::HostTexture,
    size: [u32; 2],
    back: [u32; 2],
) {
    let inputs = INPUTS.lock().unwrap_or_else(|e| e.into_inner()).take();
    if !wanted() {
        let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pass) = session.pass.take() {
            hold(pass);
        }
        return;
    }
    let Some(ngx) = may_run() else { return };
    let Some(inputs) = inputs else {
        missed_present();
        return note(WarpState::NoFrame);
    };
    let Ok(list7) = list.cast::<ID3D12GraphicsCommandList7>() else { return };
    // SAFETY: a live texture.
    let desc = unsafe { shown.texture.GetDesc() };
    if desc.Width != u64::from(size[0]) || desc.Height != size[1] || desc.SampleDesc.Count != 1 {
        return;
    }
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    // A present with no new frame (a menu, a movie): left as it is.
    if inputs.serial == session.serial {
        return;
    }
    session.serial = inputs.serial;
    let frame = Frame {
        depth: inputs.copies.textures().0,
        depth_size: inputs.render,
        depth_inverted: inputs.depth_inverted,
        reset: inputs.reset,
        view: inputs.view,
        consumed: inputs.consumed,
    };
    let streamline = streamline_generating();
    let Some(path) = present_path(streamline, size, back) else {
        return note(WarpState::BlockedByFg);
    };
    let Some(target) = foretell(&frame, path) else {
        // Once there is a field, a still frame gets a zero one: never the turn before.
        if streamline && streamline_field_made() {
            record_streamline_field(host, list, size, &frame.view, &frame.view);
        }
        return;
    };
    // Held until the list has run.
    hold(inputs.copies.clone());
    let (read, unread) = crate::barriers::bracket(shown, crate::barriers::ACCESS_SHADER_RESOURCE);
    crate::barriers::record_known(&list7, &read);
    let mut unread = Some(unread);
    let (keep, _) = record(&mut session, host, ngx, list, &shown.texture, size, desc.Format, &frame, &target, |output, crop| {
        if let Some(unread) = unread.take() {
            crate::barriers::record_known(&list7, &unread);
        }
        // The result into the picture, so that the present's copy and the planes over it take it.
        let (write, unwrite) = crate::barriers::bracket(shown, crate::barriers::ACCESS_COPY_DEST);
        crate::barriers::record_known(&list7, &write);
        copy(list, &shown.texture, output, crop);
        crate::barriers::record_known(&list7, &unwrite);
        if streamline {
            record_streamline_field(host, list, size, &frame.view, &target);
        }
    });
    if let Some(unread) = unread {
        crate::barriers::record_known(&list7, &unread);
    }
    hold(keep);
}

/// Fields kept in turn for Streamline's frame generation: it may still read the one tagged a
/// present or two before while the next is written.
const STREAMLINE_FIELDS: usize = 3;

/// Frame Warp's distortion fields for Streamline's frame generation, and the one recorded for
/// the present that comes.
struct StreamlineFields {
    ring: [Option<field::Field>; STREAMLINE_FIELDS],
    next: usize,
    ready: Option<field::Field>,
}

static SL_FIELDS: Mutex<StreamlineFields> = Mutex::new(StreamlineFields { ring: [None, None, None], next: 0, ready: None });

/// Whether a field was made for Streamline's generation since the last resize.
fn streamline_field_made() -> bool {
    SL_FIELDS.lock().unwrap_or_else(|e| e.into_inner()).ring.iter().any(Option::is_some)
}

/// Records the distortion field of the turn of the picture (of `size`) from `view` to
/// `target` in `list`, for the present's tags; whether it was recorded.
fn record_streamline_field(host: &crate::host::Host, list: &ID3D12GraphicsCommandList, size: [u32; 2], view: &View, target: &View) -> bool {
    let mut fields = SL_FIELDS.lock().unwrap_or_else(|e| e.into_inner());
    let index = fields.next;
    if let Err(error) = field::Field::ensure(&mut fields.ring[index], &host.device, size) {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(%error, "Frame Warp: no distortion field for Streamline's frame generation");
        }
        return false;
    }
    let Some(made) = fields.ring[index].clone() else { return false };
    if !made.record(list, view, target, [1.0; 2]) {
        return false;
    }
    // Held until the list has run.
    hold(made.clone());
    fields.next = (index + 1) % STREAMLINE_FIELDS;
    fields.ready = Some(made);
    true
}

/// For the present's tags of Streamline's frame generation (`crate::slfg`): the distortion
/// field recorded for this present, in [`field::REST`], and its size; `None` where this
/// picture was not warped. Taken once.
pub(crate) fn streamline_field() -> Option<(ID3D12Resource, [u32; 2])> {
    SL_FIELDS.lock().unwrap_or_else(|e| e.into_inner()).ready.take().map(|f| (f.texture, f.size))
}

/// Copies `output` (or its box) into `picture`, both in their copy states.
fn copy(list: &ID3D12GraphicsCommandList, picture: &ID3D12Resource, output: &ID3D12Resource, crop: Option<D3D12_BOX>) {
    // SAFETY: two live textures of formats a copy takes one for the other; the box lies in
    // `output` and is the size of `picture`.
    unsafe {
        match crop {
            None => list.CopyResource(picture, output),
            Some(crop) => {
                let location = |r: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(r),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                list.CopyTextureRegion(&location(picture), 0, 0, 0, &location(output), Some(&crop));
            }
        }
    }
}

/// Before Darner's own DLSS frame generation evaluates, in its `list`: the warp of `picture`
/// (the title's picture it generates from, of `size` and `format`, in the state shaders read,
/// left so) along `path`. `tag` is given the camera warped to once the warp is made, before
/// the picture takes it (the distortion field is recorded there): false leaves the picture
/// as it was. Whether the picture was warped, and what the list names.
#[allow(clippy::too_many_arguments)]
pub(crate) fn for_generation(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    picture: &ID3D12Resource,
    size: [u32; 2],
    format: DXGI_FORMAT,
    frame: &Frame,
    path: WarpPath,
    tag: impl FnOnce(&View) -> bool,
) -> (bool, Vec<Box<dyn std::any::Any + Send>>) {
    let Some(ngx) = may_run() else { return (false, Vec::new()) };
    let Some(target) = foretell(frame, path) else { return (false, Vec::new()) };
    let mut session = GEN_SESSION.lock().unwrap_or_else(|e| e.into_inner());
    let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    let mut copied = false;
    let (keep, _) = record(&mut session, host, ngx, list, picture, size, format, frame, &target, |output, crop| {
        if !tag(&target) {
            return;
        }
        // SAFETY: an open list and the caller's picture in `read`, put back there.
        unsafe { list.ResourceBarrier(&[crate::host::transition(picture, read, D3D12_RESOURCE_STATE_COPY_DEST)]) };
        copy(list, picture, output, crop);
        // SAFETY: as above.
        unsafe { list.ResourceBarrier(&[crate::host::transition(picture, D3D12_RESOURCE_STATE_COPY_DEST, read)]) };
        copied = true;
    });
    if !copied && WarpState::from_u8(STATE.load(Relaxed)) == WarpState::Active {
        note(WarpState::Ready);
    }
    (copied, keep)
}

/// The swap chain's buffers are about to be made again: size-bound textures of the warp go,
/// and a refused field may be tried again.
pub(crate) fn before_resize() {
    if let Some(m) = margin::MARGIN.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        m.before_resize();
    }
    clear_field_refused();
    // Streamline's fields are made again at the new size.
    let mut fields = SL_FIELDS.lock().unwrap_or_else(|e| e.into_inner());
    fields.ready = None;
    for slot in &mut fields.ring {
        if let Some(gone) = slot.take() {
            crate::host::retire(gone);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::predict::*;
    use super::*;

    #[test]
    fn streamline_takes_the_warp_about_the_eye_only_where_the_picture_fills_the_back_buffer() {
        assert_eq!(present_path(false, [2560, 1440], [2560, 1440]), Some(WarpPath::Direct));
        assert_eq!(present_path(false, [1920, 1080], [2560, 1440]), Some(WarpPath::Direct));
        // Under Streamline the field is tagged with the picture: a turn about the eye, whose
        // field holds at any depth.
        assert_eq!(present_path(true, [2560, 1440], [2560, 1440]), Some(WarpPath::RotationField));
        assert_eq!(WarpPath::RotationField.radius(0.4), 0.0);
        // The field maps the whole back buffer: a picture with bars stands aside.
        assert_eq!(present_path(true, [1920, 1080], [2560, 1440]), None);
    }

    pub(crate) fn test_view(pos: [f64; 3], yaw_right: f64, pitch_up: f64) -> View {
        let base = View {
            to_world: [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [pos[0], pos[1], pos[2], 1.0]],
            from_world: [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [-pos[0], -pos[2], pos[1], 1.0]],
            to_clip: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.777_777_8, 0.0, 0.0], [0.0, 0.0, 0.0001, -1.0], [0.0, 0.0, 0.1, 0.0]],
            from_clip: [[1.0, 0.0, 0.0, 0.0], [0.0, 0.5625, 0.0, 0.0], [0.0, 0.0, 0.0, 10.0], [0.0, 0.0, -1.0, 0.001]],
            near: 0.1,
            far: 1000.0,
            fov: 1.0,
            aspect: 16.0 / 9.0,
        };
        if yaw_right == 0.0 && pitch_up == 0.0 { base } else { build_target_view(&base, yaw_right, pitch_up) }
    }

    #[test]
    fn generation_paths_and_the_edge_margin_default() {
        assert_eq!(WarpPath::for_generation(false, false), Some(WarpPath::FrameGeneration));
        assert_eq!(WarpPath::for_generation(true, false), Some(WarpPath::RotationField));
        assert_eq!(WarpPath::for_generation(true, true), None);
        assert_eq!(WarpPath::Direct.radius(2.0), 2.0);
        assert_eq!(WarpPath::RotationField.radius(2.0), 0.0);
        for value in [None, Some(""), Some("-96"), Some("NaN"), Some("bad")] {
            assert_eq!(margin_pixels(value), 96, "{value:?}");
        }
        for value in [Some("0"), Some(" 0 "), Some("1"), Some("7")] {
            assert_eq!(margin_pixels(value), 0, "{value:?}");
        }
        assert_eq!(margin_pixels(Some(" 96 ")), 96);
        assert_eq!(margin_pixels(Some("99")), 96);
        assert_eq!(margin_pixels(Some("1024")), 256);
    }

    #[test]
    fn switches_are_on_unless_turned_off() {
        assert!(switch(None, true));
        for off in ["0", "off", " FALSE ", "no"] {
            assert!(!switch(Some(off), true), "{off}");
        }
        for on in ["1", "on", "True", "yes"] {
            assert!(switch(Some(on), false), "{on}");
        }
        for other in ["", "2", "maybe"] {
            assert!(switch(Some(other), true) && !switch(Some(other), false), "{other}");
        }
    }

    #[test]
    fn reach_prefers_a_valid_variable_then_the_setting_then_1_9() {
        assert_eq!(resolve_reach(None, None), 1.9);
        assert_eq!(resolve_reach(None, Some(3.0)), 3.0);
        assert_eq!(resolve_reach(Some(" 2.5 "), Some(3.0)), 2.5);
        assert_eq!(resolve_reach(Some("bad"), Some(3.0)), 3.0);
        assert_eq!(resolve_reach(Some("NaN"), None), 1.9);
        assert_eq!(resolve_reach(None, Some(f32::INFINITY)), 1.9);
        assert_eq!(resolve_reach(None, Some(0.1)), 0.5);
        assert_eq!(resolve_reach(Some("40"), None), 15.0);
        assert_eq!(parse_reach("2.5°"), Some(2.5));
    }

    #[test]
    fn slow_fade_suppresses_invisible_leads_and_keeps_visible_ones() {
        let deg = |d: f64| d.to_radians();
        assert_eq!(slow_fade(0.0), 0.0);
        assert_eq!(slow_fade(deg(1.0)), 0.0);
        assert!((slow_fade(deg(2.5)) - 0.5).abs() < 1e-9);
        assert_eq!(slow_fade(deg(4.0)), 1.0);
        assert_eq!(slow_fade(-deg(90.0)), 0.0, "callers pass a magnitude");
        let mut last = 0.0;
        for d in 0..=50 {
            let f = slow_fade(deg(f64::from(d) * 0.1));
            assert!(f >= last);
            last = f;
        }
    }

    #[test]
    fn calibrator_weight_eases_up_and_down_without_jumps() {
        let mut cal = AxisCalibrator::new(6.0, 4000.0, 2e-5);
        let scale = 0.001;
        let mut last = 0.0;
        let mut steps = 0;
        for _ in 0..40 {
            cal.measure(20.0, 20.0 * scale);
            let w = cal.weighted_scale() / scale;
            assert!(w >= last - 1e-12 && w - last <= 0.35 + 1e-9, "{last} -> {w}");
            if w > 0.0 && w < 0.95 {
                steps += 1;
            }
            last = w;
        }
        assert!(cal.is_trusted() && last > 0.99 && steps >= 4, "{last} after {steps} steps");
        let mut fell = false;
        for _ in 0..24 {
            cal.measure(20.0, -20.0 * scale);
            let w = cal.weighted_scale() / scale;
            assert!(w >= 0.5 * last - 1e-12, "{last} -> {w}");
            fell |= w < last;
            last = w;
        }
        assert!(fell && last < 0.01, "{last}");
        cal.reset();
        assert_eq!(cal.eased, 0.0);
    }

    #[test]
    fn axis_calibrator_learns_scale_and_gates_trust() {
        let mut cal = AxisCalibrator::new(6.0, 4000.0, 2e-5);
        assert!(!cal.is_trusted());
        let true_scale = 0.0018_f64;
        for _ in 0..20 {
            cal.measure(20.0, 20.0 * true_scale);
        }
        assert!(cal.is_trusted());
        assert!((cal.per_unit() - true_scale).abs() < 1e-6);
        for _ in 0..5 {
            cal.measure(20.0, 20.0 * true_scale * 2.5);
        }
        assert!(!cal.is_trusted());
    }

    #[test]
    fn a_told_scale_is_used_at_once_and_a_new_one_restarts() {
        let mut a = AxisCalibrator::new(6.0, 4000.0, 2e-5);
        a.observe_mouse(10.0, 0.01, 0.001, 0.0);
        assert!(a.weighted_scale() > 0.0 && a.weighted_scale() < 0.001);
        a.observe_mouse(10.0, -0.005, -0.0005, 0.001);
        assert!(a.weighted_scale() < 0.0 && a.weighted_scale() > -0.0005);
    }

    #[test]
    fn target_view_rotation_matches_observed_delta() {
        let v0 = test_view([10.0, 20.0, 1.8], 0.0, 0.0);
        let v1 = build_target_view(&v0, 0.03, 0.015);
        let (dyaw, dpitch, pos_jump) = observed_camera_delta(&v0, &v1);
        assert!((dyaw - 0.03).abs() < 1e-5, "dyaw={dyaw}");
        assert!((dpitch - 0.015).abs() < 1e-5, "dpitch={dpitch}");
        assert!(pos_jump < 1e-9);
    }

    #[test]
    fn a_turn_right_is_clockwise_seen_from_above() {
        // Looking along +Y with Z up, a turn right faces toward +X.
        let v = build_target_view(&test_view([0.0; 3], 0.0, 0.0), 0.1, 0.0);
        assert!(-v.to_world[2][0] > 0.09, "{:?}", v.to_world[2]);
    }

    #[test]
    fn diagonal_turn_respects_radial_limit() {
        let limit = 1.9_f64.to_radians();
        let [x, y] = radial_clamp([0.2, -0.1], limit);
        assert!(x.hypot(y) < limit && x.hypot(y) > 0.95 * limit);
        assert!((x + 2.0 * y).abs() < 1e-10);
        assert_eq!(radial_clamp([f64::NAN, 0.0], limit), [0.0; 2]);
    }

    #[test]
    fn orbit_preserves_pivot_and_rejects_unrelated_translation() {
        let mut v = test_view([15.0, 10.0, 2.0], 0.0, 0.0);
        let mut orbit = Orbit::default();
        for _ in 0..12 {
            let next = orbit_view(&v, 0.01, 0.003, 3.0);
            for i in 0..3 {
                let pivot = |v: &View| v.to_world[3][i] - 3.0 * v.to_world[2][i];
                assert!((pivot(&v) - pivot(&next)).abs() < 1e-9);
                assert!((dot3(axis(&next, 3), axis(&next, i)) + next.from_world[3][i]).abs() < 1e-9);
            }
            orbit.observe(&v, &next, true);
            v = next;
        }
        assert!((orbit.effective() - 3.0).abs() < 1e-8);
        let mut bad = orbit_view(&v, 0.01, 0.0, 0.0);
        bad.to_world[3][2] += 0.5;
        for _ in 0..3 {
            orbit.observe(&v, &bad, true);
        }
        assert_eq!(orbit.effective(), 0.0);
        let far = orbit_view(&v, 0.2, 0.1, 5.5);
        assert!(observed_camera_delta(&v, &far).2 <= 0.050001);
    }

    #[test]
    fn steep_pitch_and_yaw_wrap_use_world_z() {
        let v = test_view([0.0; 3], 3.13, -1.16);
        let next = build_target_view(&v, 0.04, -0.01);
        let (yaw, pitch, _) = observed_camera_delta(&v, &next);
        assert!((yaw - 0.04).abs() < 1e-8 && (pitch + 0.01).abs() < 1e-8);
    }

    #[test]
    fn delayed_input_never_rewinds_past_the_consumed_packet() {
        let mut t = PoseTracker::new(CameraTuning::parse(None, None));
        t.push_mouse(10, 3, 5);
        t.consume_mouse(11);
        let base = t.consumed;
        t.push_mouse(12, 10, 20);
        t.push_mouse(13, 20, 30);
        assert_eq!(t.live_mouse_at(5, base), (3, 5));
        assert_eq!(t.live_mouse_at(12, base), (10, 20));
        assert_eq!(t.live_mouse_at(14, base), (20, 30));
        assert_eq!((t.consumed.mouse_x, t.consumed.mouse_y), (3, 5));
    }

    #[test]
    fn missed_present_discards_prediction_even_within_the_camera_time_limit() {
        let mut tracker = PoseTracker::new(CameraTuning::parse(None, None));
        let v = test_view([0.0; 3], 0.0, 0.0);
        let c = ConsumedInput { first: true, frame_ns: 10_000_000, ..Default::default() };
        tracker.predict(&v, c, c.frame_ns, 0, false, 1.9);
        tracker.correction = [0.01, -0.02];
        tracker.latest = Some((v, c));
        tracker.cam_rate = [0.4, -0.1];
        tracker.cam_rate_ns = c.frame_ns;
        tracker.stick_mean = [0.5, 0.2];
        tracker.frame_s = 0.02;
        tracker.span = 0.008;
        tracker.missed_present();
        assert!(tracker.prev_view.is_none() && tracker.prev_consumed.is_none() && tracker.latest.is_none());
        assert_eq!(tracker.correction, [0.0; 2]);
        assert_eq!((tracker.cam_rate, tracker.cam_rate_ns), ([0.0; 2], 0));
        assert_eq!((tracker.stick_mean, tracker.frame_s, tracker.span), ([0.0; 2], 0.0, 0.0));
        let c2 = ConsumedInput { frame_ns: 30_000_000, mouse_x: 10, ..c };
        let p = tracker.predict(&build_target_view(&v, 0.01, 0.0), c2, c2.frame_ns, 0, false, 1.9);
        assert_eq!(p.observed, [0.0; 2]);
        assert_eq!(p.turn, [0.0; 2]);
        assert_eq!(tracker.prev_consumed.unwrap().frame_ns, c2.frame_ns);
    }

    #[test]
    fn newer_view_consumes_its_input_once_and_cuts_clear_prediction() {
        let mut tracker = PoseTracker::new(CameraTuning::parse(None, None));
        let v = test_view([0.0; 3], 0.0, 0.0);
        let c = ConsumedInput { first: true, frame_ns: 10_000_000, mouse_ts: 9_000_000, scale: [0.001, -0.001], ..Default::default() };
        tracker.predict(&v, c, c.frame_ns, 0, false, 1.9);
        let c2 = ConsumedInput { frame_ns: 30_000_000, mouse_ts: 29_000_000, mouse_x: 10, ..c };
        let c3 = ConsumedInput { frame_ns: 50_000_000, mouse_ts: 49_000_000, mouse_x: 20, ..c };
        tracker.latest = Some((build_target_view(&v, 0.02, 0.0), c3));
        tracker.push_mouse(48_000_000, 20, 0);
        let pred = tracker.predict(&build_target_view(&v, 0.01, 0.0), c2, 51_000_000, 0, false, 1.9);
        assert!(pred.newer && (pred.raw[0] - 0.01).abs() < 1e-8);
        assert!(pred.turn[0] > 0.0 && pred.radius == 0.0);
        assert_eq!(tracker.predict(&v, c3, 52_000_000, 0, true, 1.9).turn, [0.0; 2]);
    }

    #[test]
    fn soft_clamp_stays_below_the_clean_kernel_limit() {
        let lim = 1.9_f64.to_radians();
        assert!((soft_clamp(0.01, lim) - 0.01).abs() < 1e-9);
        assert!(soft_clamp(0.5, lim) < lim);
        assert!(soft_clamp(-0.5, lim) > -lim);
    }

    #[test]
    fn floats_are_row_by_row() {
        let v = test_view([1.0, 2.0, 3.0], 0.0, 0.0);
        let f = floats(&v.to_world);
        assert_eq!(&f[8..12], &[0.0, -1.0, 0.0, 0.0]);
        assert_eq!(&f[12..16], &[1.0, 2.0, 3.0, 1.0]);
    }

    #[test]
    fn only_the_known_runtime_version_is_taken() {
        assert_eq!(version_refusal(Some([310, 7, 0, 0])), None);
        assert!(version_refusal(Some([311, 0, 0, 0])).is_some_and(|why| why.contains("311.0.0.0")));
        assert!(version_refusal(None).is_some());
    }

    #[test]
    fn it_is_off_until_asked_and_notes_are_dropped_while_off() {
        assert!(!asked() && !running());
        assert!(status().is_empty());
        note(WarpState::FieldRefused);
        assert_ne!(WarpState::from_u8(STATE.load(Relaxed)), WarpState::FieldRefused);
        for v in 0..=7 {
            let state = WarpState::from_u8(v);
            assert_eq!(state as u8, if v == 7 { 0 } else { v });
        }
    }
}
