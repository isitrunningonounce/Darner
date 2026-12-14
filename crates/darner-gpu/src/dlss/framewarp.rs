//! NVIDIA Reflex Frame Warp: just before the picture is shown it is warped to where the
//! camera points now, so a turn of the mouse shows in the frame already drawn instead of the
//! next one. Off unless asked for (F1 > Picture > NVIDIA Frame Warp, `DARNER_FRAME_WARP`).
//!
//! The warp is NVIDIA's, NGX feature 15 in its own runtime, `nvngx_latewarp.dll`. That file
//! is in no NVIDIA SDK or driver yet and Darner may not hand it out: the player puts their own
//! copy in the DLSS model folder (or in `dlss\` beside `darner.exe`, from where it is copied
//! there once, as for DLSS 5). NGX's core loads it from there and checks NVIDIA's signature;
//! Darner takes only a file of the runtime's version 310, whose parameters are the ones set
//! below ([`RUNTIME_MAJOR`]).
//!
//! The pass runs where the DLSS 5 pass runs, at the present on the picture as shown
//! (`crate::host`), and takes the same inputs frame generation keeps of each frame
//! (`crate::dlssfg::warp_inputs`): the depth copied at the upscaler's dispatch and the camera
//! read there. The camera to warp to is that camera turned by the mouse motion the title has
//! not taken yet ([`set_look_source`], given by the direct mouse camera in `darner-hle`, which
//! knows the exact radians a count turns): the heading about the world's up axis, the pitch
//! about the camera's own right axis, both about the camera's position. Motion the title has
//! already taken for a frame still on its way to the screen is not counted, so the warp falls
//! short of the newest aim rather than past it.
//!
//! With Darner's own frame generation every picture shown is warped as frame generation puts
//! it in the window ([`at_show`], from `crate::dlssfg`): the title's own from its camera, a
//! generated one from the camera at its step between the two frames it was made from, each with
//! the depth of the title's last frame, all to the newest aim. NVIDIA's own pairing of the two
//! is not there; a generated picture's depth is the later frame's, so near things that move
//! across a step may shift a little. Streamline's frame generation makes and presents its
//! pictures in its own swap chain, out of reach: the warp stands aside for it.
//!
//! With a pad there are no counts: the title's own turn at its last look is carried on for
//! the time since, by how far the stick stands now against then (`darner-hle` `mousehook`), so
//! a stick let go turns no further.
//!
//! It also stands aside while neither turns the camera (menus, a weapon wheel), and on a present with no new frame of the title. The interface,
//! where it is in the picture, moves with a turn by as much as the warp (a few pixels for a
//! flick); planes the title lays over its picture are put on after the warp.

use super::*;
use windows::Win32::Graphics::Direct3D12::*;

/// NGX's feature number of the runtime.
const ID: i32 = 15;
/// The runtime's file.
pub const LIBRARY: &str = "nvngx_latewarp.dll";
/// The runtime's major version whose parameters are known.
const RUNTIME_MAJOR: u16 = 310;
/// The most the camera is turned, each way, radians (about 6 degrees): beyond it the edges
/// the warp has no picture for grow wide.
const MOST_TURN: f32 = 0.1;

static ASKED: AtomicBool = AtomicBool::new(false);
/// Whether the warp ran at the last present ([`running`]).
static RUNNING: AtomicBool = AtomicBool::new(false);
static STATUS: Mutex<String> = Mutex::new(String::new());
/// Reads the mouse motion the title has not taken yet, as (heading, pitch) radians: heading
/// counter-clockwise about the world's up axis, pitch up. `None` while the mouse does not turn
/// the camera directly.
static LOOK: OnceLock<fn() -> Option<[f32; 2]>> = OnceLock::new();
/// The frame's inputs for the present that comes ([`frame_inputs`]).
static INPUTS: Mutex<Option<crate::dlssfg::WarpInputs>> = Mutex::new(None);

/// Asks for the warp or for none, from any thread at any time.
pub fn ask(on: bool) {
    if ASKED.swap(on, Relaxed) != on {
        STATUS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Whether the card offers it: NGX is ready (an NVIDIA RTX card with a driver that runs
/// DLSS). The F1 row is shown only then.
pub fn offered() -> bool {
    super::ngx().is_some()
}

/// Sets what reads the mouse motion the title has not taken yet ([`LOOK`]).
pub fn set_look_source(source: fn() -> Option<[f32; 2]>) {
    let _ = LOOK.set(source);
}

/// Whether Streamline's frame generation generates now, which the warp stands aside for: it
/// makes and presents its pictures inside its own swap chain, out of the layer's reach.
/// Darner's own frame generation is warped picture by picture ([`at_show`]).
fn generating() -> bool {
    crate::slfg::live() && crate::dlssfg::asked_count() != 0
}

/// Whether the warp is asked for and can run: the frame's depth is then kept for the present
/// (`crate::dlssfg::dispatched`).
pub(crate) fn wanted() -> bool {
    ASKED.load(Relaxed) && offered() && !generating()
}

/// Whether the warp ran on the picture last shown, for the F3 panel.
pub fn running() -> bool {
    ASKED.load(Relaxed) && RUNNING.load(Relaxed)
}

/// Whether it is asked for, for the F3 panel.
pub fn asked() -> bool {
    ASKED.load(Relaxed)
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
    if generating() {
        return text("status.frame_warp_frame_generation").to_owned();
    }
    let s = STATUS.lock().unwrap_or_else(|e| e.into_inner());
    if s.is_empty() { text("status.frame_warp_waiting").to_owned() } else { format("status.frame_warp_said", &[&*s]) }
}

/// Says `text` in the menu's status, and in the log when it changes.
fn say(text: String) {
    let mut status = STATUS.lock().unwrap_or_else(|e| e.into_inner());
    if *status != text {
        tracing::info!("Frame Warp: {text}");
        *status = text;
    }
}

/// Says why a picture was not warped (in the menu's status and, when it changes, the log).
pub(crate) fn not_warped(why: &str) {
    RUNNING.store(false, Relaxed);
    say(why.to_owned());
}

/// Before the present hands the frame on: the frame's inputs are read while they are there.
pub(crate) fn frame_inputs() {
    if !ASKED.load(Relaxed) {
        return;
    }
    *INPUTS.lock().unwrap_or_else(|e| e.into_inner()) = crate::dlssfg::warp_inputs();
}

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
                    None => return Some(format!("{LIBRARY} is not in {}", folder.display())),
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
        Some(v) => Some(format!(
            "{LIBRARY} is version {}.{}.{}.{}; Darner knows version {RUNTIME_MAJOR}",
            v[0], v[1], v[2], v[3]
        )),
        None => Some(format!("{LIBRARY} has no version")),
    }
}

/// The feature, made for a picture of one size.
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

static SESSION: Mutex<Session> = Mutex::new(Session { pass: None, refused: None, frames: 0, serial: 0 });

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
fn floats(m: &[[f64; 4]; 4]) -> [f32; 16] {
    std::array::from_fn(|i| m[i / 4][i % 4] as f32)
}

/// The inverse of a camera-to-world matrix (a rotation and a translation): the world to the
/// camera.
fn from_world(to_world: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let axis = |i: usize| [to_world[i][0], to_world[i][1], to_world[i][2]];
    let (right, up, back, at) = (axis(0), axis(1), axis(2), axis(3));
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    [
        [right[0], up[0], back[0], 0.0],
        [right[1], up[1], back[1], 0.0],
        [right[2], up[2], back[2], 0.0],
        [-dot(at, right), -dot(at, up), -dot(at, back), 1.0],
    ]
}

/// `v` turned by `angle` radians about the unit axis `k` (counter-clockwise looking down `k`).
fn turned(v: [f64; 3], k: [f64; 3], angle: f64) -> [f64; 3] {
    let (s, c) = angle.sin_cos();
    let cross = [k[1] * v[2] - k[2] * v[1], k[2] * v[0] - k[0] * v[2], k[0] * v[1] - k[1] * v[0]];
    let along = k[0] * v[0] + k[1] * v[1] + k[2] * v[2];
    std::array::from_fn(|i| v[i] * c + cross[i] * s + k[i] * along * (1.0 - c))
}

/// The camera `to_world` turned by `heading` radians about the world's up axis (Z) and then by
/// `pitch` radians about its own right axis, both about its position.
fn turned_camera(to_world: &[[f64; 4]; 4], heading: f32, pitch: f32) -> [[f64; 4]; 4] {
    const UP: [f64; 3] = [0.0, 0.0, 1.0];
    let axis = |i: usize| [to_world[i][0], to_world[i][1], to_world[i][2]];
    let (heading, pitch) = (f64::from(heading), f64::from(pitch));
    let right = turned(axis(0), UP, heading);
    let up = turned(turned(axis(1), UP, heading), right, pitch);
    let back = turned(turned(axis(2), UP, heading), right, pitch);
    let row = |a: [f64; 3], w: f64| [a[0], a[1], a[2], w];
    [row(right, 0.0), row(up, 0.0), row(back, 0.0), to_world[3]]
}

/// The turn to warp by: the motion the title has not taken, at most [`MOST_TURN`] each way;
/// `None` for motion that is not a number.
fn clamped_turn(look: [f32; 2]) -> Option<[f32; 2]> {
    look.iter().all(|v| v.is_finite()).then(|| look.map(|v| v.clamp(-MOST_TURN, MOST_TURN)))
}

/// The camera a picture was drawn with, and its depth's size and kind.
#[derive(Clone, Copy)]
pub(crate) struct Drawn {
    pub(crate) render: [u32; 2],
    pub(crate) depth_inverted: bool,
    /// Camera space to the world, and camera space to clip space (rows are vectors).
    pub(crate) to_world: [[f64; 4]; 4],
    pub(crate) to_clip: [[f64; 4]; 4],
}

/// Records the warp of `color` (of `size`, where shaders read it) into the pass's output, with
/// `depth` (of `camera.render`, where shaders read it), from `camera` to it turned by `turn`.
/// NGX's result.
#[allow(clippy::too_many_arguments)]
fn evaluate(
    ngx: &Ngx,
    list: &ID3D12GraphicsCommandList,
    pass: &Pass,
    color: &ID3D12Resource,
    depth: &ID3D12Resource,
    size: [u32; 2],
    camera: &Drawn,
    turn: [f32; 2],
    frame: u32,
) -> u32 {
    // The two cameras, as the runtime reads them: the one the picture was drawn with and the
    // one to warp to. Alive through the evaluation, which copies them.
    let rendered_view = floats(&from_world(&camera.to_world));
    let target_view = floats(&from_world(&turned_camera(&camera.to_world, turn[0], turn[1])));
    let clip = floats(&camera.to_clip);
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
    map.set_resource(c"MotionVectors", std::ptr::null_mut());
    // The interface is in the colour: no separate interface layer, no mask.
    map.set_resource(c"Latewarp.Backbuffer", std::ptr::null_mut());
    map.set_resource(c"Latewarp.UIColorAlpha", std::ptr::null_mut());
    map.set_resource(c"Latewarp.NoWarpMask", std::ptr::null_mut());
    map.set_pointer(c"Latewarp.MatrixBuffer", std::ptr::null());
    subrect("Latewarp.HudlessColor", size);
    subrect("Latewarp.Depth", camera.render);
    subrect("Latewarp.Output", size);
    subrect("Latewarp.Backbuffer", size);
    subrect("Latewarp.UIColorAlpha", size);
    subrect("Latewarp.NoWarpMask", [0, 0]);
    map.set_pointer(c"Latewarp.WorldToViewMatrix", target_view.as_ptr().cast());
    map.set_pointer(c"Latewarp.ViewToClipMatrix", clip.as_ptr().cast());
    map.set_pointer(c"Latewarp.PrevRenderedWorldToViewMatrix", rendered_view.as_ptr().cast());
    map.set_pointer(c"Latewarp.PrevRenderedViewToClipMatrix", clip.as_ptr().cast());
    map.set_u32(c"Latewarp.DepthInverted", camera.depth_inverted.into());
    map.set_u32(c"Latewarp.EvalFlags", 0);
    map.set_u32(c"Latewarp.UsePremultiplyUIAlpha", 0);
    map.set_u32(c"Latewarp.IsRenderedFrame", 0);
    map.set_u32(c"Latewarp.FrameID", frame);
    // SAFETY: the caller's open list and textures, live until the list has run; the matrices
    // live through the call.
    unsafe { (ngx.evaluate)(list.as_raw(), pass.feature.handle as *const c_void, map.params, std::ptr::null()) }
}

/// The pass of `session` for a picture of `size` and `format`, made anew where it was made
/// for another; `None` where it could not be made (said) or was refused for this one.
fn pass_for(
    session: &mut Session,
    host: &crate::host::Host,
    ngx: &Ngx,
    list: &ID3D12GraphicsCommandList,
    size: [u32; 2],
    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    keep: impl FnOnce(Arc<Pass>),
) -> Option<Arc<Pass>> {
    let key: Key = (size, format.0);
    if session.refused == Some(key) {
        return None;
    }
    if session.pass.as_ref().is_none_or(|p| p.key != key) {
        if let Some(pass) = session.pass.take() {
            keep(pass);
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
                RUNNING.store(false, Relaxed);
                tracing::warn!(%reason, "Frame Warp unavailable, the picture is shown as it is");
                say(reason);
                return None;
            }
        }
    }
    session.pass.clone()
}

/// The pass for the pictures frame generation shows ([`at_show`]): their own, kept apart from
/// the present's, whose textures pass through other barriers.
static SHOW_SESSION: Mutex<Session> = Mutex::new(Session { pass: None, refused: None, frames: 0, serial: 0 });

/// One of the pictures Darner's frame generation shows (the title's own or a generated one),
/// in `list` (a list of frame generation's that then puts it in the window): `picture` (of
/// `size` and `format`, in state `rest` before and after) warped from `camera`, the camera it
/// shows (for a generated picture, between the two frames it was made from), to the newest
/// aim, with `depth`, the depth of the title's last frame (where shaders read it). The result
/// is copied back into `picture`. What the list names, to keep until it has run; `None` where
/// nothing was recorded (the warp off or standing aside).
#[allow(clippy::too_many_arguments)]
pub(crate) fn at_show(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    picture: &ID3D12Resource,
    rest: D3D12_RESOURCE_STATES,
    size: [u32; 2],
    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    depth: &ID3D12Resource,
    camera: &Drawn,
) -> Option<Box<dyn std::any::Any + Send>> {
    if !ASKED.load(Relaxed) {
        RUNNING.store(false, Relaxed);
        return None;
    }
    let Some(ngx) = super::ngx() else {
        not_warped(darner_core::i18n::text("status.frame_warp_no_card"));
        return None;
    };
    if generating() {
        not_warped(darner_core::i18n::text("status.frame_warp_frame_generation"));
        return None;
    }
    if let Some(why) = runtime_refusal() {
        RUNNING.store(false, Relaxed);
        say(why);
        return None;
    }
    let Some(turn) = LOOK.get().and_then(|read| read()).and_then(clamped_turn) else {
        RUNNING.store(false, Relaxed);
        say(darner_core::i18n::text("status.frame_warp_no_mouse").to_owned());
        return None;
    };
    let mut session = SHOW_SESSION.lock().unwrap_or_else(|e| e.into_inner());
    let mut dropped = None;
    let pass = pass_for(&mut session, host, ngx, list, size, format, |old| dropped = Some(old))?;
    session.frames = session.frames.wrapping_add(1);
    let frame = session.frames;
    let barrier = |resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES| {
        if before != after {
            // SAFETY: an open list and a live resource in `before`.
            unsafe { list.ResourceBarrier(&[crate::host::transition(resource, before, after)]) };
        }
    };
    const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    barrier(picture, rest, READ);
    let result = evaluate(ngx, list, &pass, picture, depth, size, camera, turn, frame);
    if !succeeded(result) {
        barrier(picture, READ, rest);
        session.refused = Some((size, format.0));
        let gone = session.pass.take();
        RUNNING.store(false, Relaxed);
        let reason = result_text(result);
        tracing::warn!(%reason, "Frame Warp: the evaluation failed, the picture is shown as it is");
        say(reason);
        return Some(Box::new((pass, gone, dropped)));
    }
    // The result into the picture, which frame generation then puts in the window.
    barrier(picture, READ, D3D12_RESOURCE_STATE_COPY_DEST);
    barrier(&pass.output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    // SAFETY: two live textures of one size and of formats a copy takes one for the other.
    unsafe { list.CopyResource(picture, &pass.output) };
    barrier(&pass.output, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    barrier(picture, D3D12_RESOURCE_STATE_COPY_DEST, rest);
    drop(session);
    RUNNING.store(true, Relaxed);
    say(darner_core::i18n::text("status.frame_warp_running").to_owned());
    Some(Box::new((pass, dropped)))
}

/// At the present, in `list` (a list of the layer's that runs before the picture is copied to
/// the window), after the DLSS 5 pass: the warp of `shown`, the title's picture as shown (of
/// `size`), with the frame's depth and camera (`frame_inputs`), its result copied back into
/// `shown`. Nothing where the warp is off or stands aside: the picture stays as it is.
pub(crate) fn at_present(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    shown: &crate::resource::HostTexture,
    size: [u32; 2],
) {
    let inputs = INPUTS.lock().unwrap_or_else(|e| e.into_inner()).take();
    if !wanted() {
        RUNNING.store(false, Relaxed);
        let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pass) = session.pass.take() {
            crate::host::retire(pass);
        }
        return;
    }
    let stand_aside = |text: &str| {
        RUNNING.store(false, Relaxed);
        say(darner_core::i18n::text(text).to_owned());
    };
    let Some(ngx) = super::ngx() else { return stand_aside("status.frame_warp_no_card") };
    if let Some(why) = runtime_refusal() {
        RUNNING.store(false, Relaxed);
        return say(why);
    }
    let Some(inputs) = inputs else { return stand_aside("status.frame_warp_no_frame") };
    let Some(turn) = LOOK.get().and_then(|read| read()).and_then(clamped_turn) else {
        return stand_aside("status.frame_warp_no_mouse");
    };
    let Ok(list7) = list.cast::<ID3D12GraphicsCommandList7>() else { return };
    // SAFETY: a live texture.
    let desc = unsafe { shown.texture.GetDesc() };
    if desc.Width != u64::from(size[0]) || desc.Height != size[1] || desc.SampleDesc.Count != 1 {
        RUNNING.store(false, Relaxed);
        return;
    }
    let key: Key = (size, desc.Format.0);
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if session.refused == Some(key) {
        return;
    }
    // A present with no new frame (a menu, a movie): left as it is.
    if inputs.serial == session.serial {
        return;
    }
    let Some(pass) = pass_for(&mut session, host, ngx, list, size, desc.Format, crate::host::retire) else { return };
    // Held until the list has run.
    crate::host::retire(pass.clone());
    crate::host::retire(inputs.copies.clone());
    session.frames = session.frames.wrapping_add(1);
    let frame = session.frames;
    let (read, unread) = crate::barriers::bracket(shown, crate::barriers::ACCESS_SHADER_RESOURCE);
    crate::barriers::record_known(&list7, &read);
    let camera = Drawn { render: inputs.render, depth_inverted: inputs.depth_inverted, to_world: inputs.to_world, to_clip: inputs.to_clip };
    let result = evaluate(ngx, list, &pass, &shown.texture, inputs.copies.textures().0, size, &camera, turn, frame);
    crate::barriers::record_known(&list7, &unread);
    if !succeeded(result) {
        session.refused = Some(key);
        if let Some(pass) = session.pass.take() {
            crate::host::retire(pass);
        }
        RUNNING.store(false, Relaxed);
        let reason = result_text(result);
        tracing::warn!(%reason, "Frame Warp: the evaluation failed, the picture is shown as it is");
        return say(reason);
    }
    session.serial = inputs.serial;
    // The result into the picture, so that the present's copy and the planes over it take it.
    let (write, unwrite) = crate::barriers::bracket(shown, crate::barriers::ACCESS_COPY_DEST);
    let [to_source, to_written] = crate::barriers::around(
        &pass.output,
        crate::barriers::WHOLE,
        crate::barriers::LAYOUT_UNORDERED_ACCESS,
        crate::barriers::ACCESS_COPY_SOURCE,
    );
    crate::barriers::record_known(&list7, &write);
    crate::barriers::record_known(&list7, &[to_source]);
    // SAFETY: two live textures of one size and of formats a copy takes one for the other.
    unsafe { list.CopyResource(&shown.texture, &pass.output) };
    crate::barriers::record_known(&list7, &[to_written]);
    crate::barriers::record_known(&list7, &unwrite);
    drop(session);
    RUNNING.store(true, Relaxed);
    say(darner_core::i18n::text("status.frame_warp_running").to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera at (1, 2, 3) looking along +Y (its back axis -Y), Z up.
    const CAMERA: [[f64; 4]; 4] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [1.0, 2.0, 3.0, 1.0],
    ];

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
    }

    #[test]
    fn no_turn_leaves_the_camera_as_it_is() {
        assert_eq!(turned_camera(&CAMERA, 0.0, 0.0), CAMERA);
    }

    #[test]
    fn a_heading_turns_counter_clockwise_about_world_up_at_the_camera() {
        let quarter = std::f32::consts::FRAC_PI_2;
        let m = turned_camera(&CAMERA, quarter, 0.0);
        // Forward (-back) from +Y to -X; the position stays.
        let forward = [-m[2][0], -m[2][1], -m[2][2]];
        assert!(close(forward, [-1.0, 0.0, 0.0]), "{forward:?}");
        assert!(close([m[1][0], m[1][1], m[1][2]], [0.0, 0.0, 1.0]));
        assert_eq!(m[3], CAMERA[3]);
    }

    #[test]
    fn a_pitch_raises_the_view() {
        let m = turned_camera(&CAMERA, 0.0, 0.2);
        let forward_z = -m[2][2];
        assert!(forward_z > 0.19 && forward_z < 0.2, "{forward_z}");
        // Right stays level.
        assert!(close([m[0][0], m[0][1], m[0][2]], [1.0, 0.0, 0.0]));
    }

    #[test]
    fn from_world_undoes_the_camera() {
        let back = from_world(&CAMERA);
        let mut product = [[0.0; 4]; 4];
        for i in 0..4 {
            for j in 0..4 {
                product[i][j] = (0..4).map(|k| CAMERA[i][k] * back[k][j]).sum();
            }
        }
        for (i, row) in product.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                assert!((v - f64::from(u8::from(i == j))).abs() < 1e-9, "{product:?}");
            }
        }
    }

    #[test]
    fn floats_are_row_by_row() {
        let f = floats(&CAMERA);
        assert_eq!(&f[8..12], &[0.0, -1.0, 0.0, 0.0]);
        assert_eq!(&f[12..16], &[1.0, 2.0, 3.0, 1.0]);
    }

    #[test]
    fn a_turn_is_clamped_and_not_a_number_is_none() {
        assert_eq!(clamped_turn([0.05, -0.5]), Some([0.05, -MOST_TURN]));
        assert_eq!(clamped_turn([f32::NAN, 0.0]), None);
    }

    #[test]
    fn only_the_known_runtime_version_is_taken() {
        assert_eq!(version_refusal(Some([310, 7, 0, 0])), None);
        assert!(version_refusal(Some([311, 0, 0, 0])).is_some_and(|why| why.contains("311.0.0.0")));
        assert!(version_refusal(None).is_some());
    }

    #[test]
    fn it_is_off_until_asked() {
        assert!(!running());
        assert!(status().is_empty());
    }
}
