//! Sharpening of the upscaled picture, one strength for whichever upscaler
//! answers the title's (the layer's settings, [`ask`]): FSR sharpens with
//! its own RCAS, given the strength in its dispatch (`crate::fsr`); DLSS
//! has no sharpening of its own, so an NVIDIA Image Scaling pass of ours in
//! its sharpen-only mode runs on DLSS's output, in the title's list where
//! the dispatch stands. With the title's own upscaler nothing is sharpened.
//!
//! The title sharpens neither: its FidelityFX dispatch asks for none (the
//! FSR object's sharpness, 0 from its constructor), and its own sharpening
//! pass runs only below upscaler mode 2, so never with TAA2 (6) or
//! FidelityFX (7). Off
//! by default, as on the console.
//!
//! # The pass ([`record`])
//!
//! NVIDIA's sources (Image Scaling SDK 1.0.3, MIT: `nis/LICENSE.txt`),
//! unchanged, `NVSharpen` with the options NVIDIA's `NISOptimizer` gives
//! sharpening alone on its own cards (DLSS runs on no other), compiled by
//! `D3DCompile` at the first pass (`crate::host::compile`, cs_5_1; NIS's
//! HLSL 5 path takes both compilers it may be, Microsoft's and Wine's
//! vkd3d-shader). NIS reads one texture and writes another; DLSS wrote the
//! title's output, so the output's first subresource is copied into a
//! texture of ours (made for its size and format, again when they change)
//! and NIS writes from that back into the output. The output stands in the
//! unordered access layout the title hands it in (`crate::dlss` `output`):
//! it is taken to the copy's layout and back around the copy, and NIS
//! writes it there. Our texture rests in the common layout, which holds
//! the shader's read, and is taken to the copy's layout and back around
//! the copy; those barriers order the copy after the previous pass's read
//! and before this one's. With `DARNER_SHARPEN_DIRECT` (on) Super Resolution is
//! given that texture of ours as its output instead ([`aim`]) and there is
//! no copy: the sharpener reads what DLSS wrote and writes the title's
//! output ([`record_aimed`]). Root
//! signature, pipeline and the shader-visible heap of the two views are
//! ours; the title's next draw or dispatch sets its own again
//! (`crate::draw::State::after_foreign`, as after NGX).
//!
//! The mode follows the context's FFX_HDR. With it the upscaler's output
//! is linear and scene-referred (the title's tone mapping comes after it):
//! NIS's linear HDR mode, which sharpens the square root of the luminance
//! and scales the colour by the change, never below 0, and with no clamp
//! (its clamp, at 12.5, would cut the highlights the tone mapping has yet
//! to compress). Without it the input is in [0, 1], as FSR takes it: the
//! SDR mode, which adds the change to each channel, clamped to [0, 1].
//! Not known: where the title's unexposed values lie against the scale
//! NIS's linear mode is tuned for (1.0 is 80 nits, 12.5 is 1000); its edge
//! threshold and its luminance ramp are absolute, its correction relative.
//!
//! A failure (the compiler, the host's objects, a format the host cannot
//! sample or store) is said once and gives the pass up for the run: the
//! picture stays as DLSS made it.
//!
//! # CAS (Darner's F1 SHARPENER row, `DARNER_SHARPENER=cas`)
//!
//! AMD's Contrast Adaptive Sharpening (`sharpen/cas.hlsl`, MIT) in NIS's
//! place, in the same pass (the copy, the two views, the root signature:
//! CAS reads its three constants from the front of NIS's 28), one thread
//! for each pixel in groups of 8 by 8. CAS sharpens fine texture too, where
//! NIS follows edges. Darner runs it on the presented 8-bit picture; here
//! it runs where NIS does, on DLSS's picture: in SDR mode as Darner's (the
//! colour taken as gamma 2.0), in linear HDR mode on the colour taken into
//! [0, 1) by `c / (1 + max(c))` and back. Its weight follows the strength
//! as Darner's does ([`cas_peak`]). Read at the start, changed by the menu
//! at once ([`set_sharpener`]).
//!
//! # RCAS (the same row, `DARNER_SHARPENER=rcas`)
//!
//! AMD's Robust Contrast Adaptive Sharpening, FSR 1's sharpening pass
//! (`sharpen/rcas.hlsl`, MIT), in the same place and the same way as CAS:
//! its three constants at the front of NIS's, groups of 8 by 8, linear HDR
//! through the same reversible tone map. RCAS sharpens each channel by the
//! most its four neighbours allow without leaving [0, 1], so it rings and
//! halos least of the three, and it holds back on a lone bright or dark
//! pixel, the noise ray tracing leaves. Its lobe is the strength's share of
//! RCAS's most; at 1 it sharpens as FSR does at its strongest.
//!
//! # Where it runs (`DARNER_SHARPEN_AT`)
//!
//! `DARNER_SHARPEN_AT=present|dlss` (read once; unset: [`DEFAULT_AT`], the
//! present) names the place, [`place`] decides it for each present:
//! - At the present ([`at_present`], from `crate::host`'s `present`): the
//!   title presents two planes (Series S: the scene, then the interface), the
//!   scene plane is 8-bit display colour (R8G8B8A8_UNORM, after the title's
//!   tone mapping), DLSS evaluated in the last two seconds and no movie is
//!   shown ([`crate::moviegate`]). The scene as the title handed it, before
//!   the picture's exposure adjustment and before the interface goes over
//!   it, is sharpened (NIS in its SDR mode, or CAS with the colour taken as
//!   gamma 2.0) into a texture of ours of the same size, which takes the
//!   scene's place for the rest of the present: the planes are laid over it,
//!   and frame generation (`crate::dlssfg`, which copies the scene and the
//!   planes; with Streamline's the back buffer) is given it. The pass is
//!   sent as a flight of its own ahead of the present's list, which reads
//!   the texture.
//! - After DLSS ([`record`]) in every other case: one plane (Series X, the
//!   interface already drawn into it), a scene plane of any other format
//!   (HDR output, float), `DARNER_SHARPEN_AT=dlss`.
//!
//! Never both on one frame: the present says that it sharpens
//! ([`WANT_PRESENT`]) and [`record`] then leaves DLSS's output alone. The
//! first present that takes the place over has the frame's pass after DLSS
//! behind it, and is not sharpened again. FSR's own sharpening is not
//! touched.
//!
//! Each place has an output-size texture. One the settings leave without a
//! use ([`needed`]) is freed once it has not been used for [`IDLE_MS`]
//! ([`give_back`], at each present), so that a strength dragged through 0
//! does not free and make it in turns. A movie or a pause frees nothing.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::barriers::{ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, LAYOUT_COMMON, LAYOUT_UNORDERED_ACCESS};
use crate::host::HostList;

/// Where the sharpening runs (module comment).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// On the scene plane at the present, before the interface goes over it.
    Present,
    /// On DLSS's output, in the title's list right after the evaluation.
    AfterDlss,
}

/// The place with `DARNER_SHARPEN_AT` unset: one line to make it opt-in
/// (`Place::AfterDlss`, the switch's `present` then asks for the new place).
pub(crate) const DEFAULT_AT: Place = Place::Present;

/// `DARNER_SHARPEN_AT=present|dlss`: the place asked for; anything else
/// (and unset) is [`DEFAULT_AT`].
pub(crate) const SHARPEN_AT: &str = "DARNER_SHARPEN_AT";

fn parse_at(value: Option<&str>) -> Place {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("present") => Place::Present,
        Some("dlss") => Place::AfterDlss,
        _ => DEFAULT_AT,
    }
}

/// The place asked for, read once.
fn asked_at() -> Place {
    static AT: OnceLock<Place> = OnceLock::new();
    *AT.get_or_init(|| parse_at(std::env::var(SHARPEN_AT).ok().as_deref()))
}

/// What [`place`] decides from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Facts {
    pub strength: f32,
    pub asked: Place,
    /// Planes the title presents (the scene and those laid over it).
    pub planes: usize,
    /// The scene plane is 8-bit display colour (R8G8B8A8_UNORM).
    pub scene_8bit: bool,
    /// DLSS evaluated in the last two seconds.
    pub dlss_lately: bool,
    /// A movie is shown.
    pub movie: bool,
}

/// The place the frame is sharpened at, `None` for off. The one decision:
/// the present for the place asked for, two planes or more, an 8-bit scene,
/// DLSS lately and no movie; every other case with a strength is after DLSS.
pub(crate) fn place(f: &Facts) -> Option<Place> {
    if f.strength.is_nan() || f.strength <= 0.0 {
        return None;
    }
    let at_present = f.asked == Place::Present && f.planes >= 2 && f.scene_8bit && f.dlss_lately && !f.movie;
    Some(if at_present { Place::Present } else { Place::AfterDlss })
}

/// Whether the present takes the sharpening over from the pass after DLSS,
/// and whether it sharpens the frame it presents. A pause or a loading
/// screen, with no DLSS for a while, leaves its frames as they are but the
/// place where it is: the first DLSS frame after it would else run the pass
/// after DLSS once, and make that pass's texture for it.
fn at_the_present(f: &Facts) -> (bool, bool) {
    let takes = place(&Facts { dlss_lately: true, ..*f }) == Some(Place::Present);
    (takes, takes && f.dlss_lately)
}

/// Which of our textures the settings and the presented planes have a use
/// for: the one of the pass after DLSS, and the sharpened scene. None at
/// strength 0 or with another upscaler than DLSS (`dlss`), whose picture
/// neither pass sharpens, else that of the place. A movie, or no DLSS lately (a pause,
/// a loading screen), only holds the present's place off for a while, and
/// is no reason to free its texture.
fn needed(f: &Facts, dlss: bool) -> [bool; 2] {
    if !dlss {
        return [false, false];
    }
    match place(&Facts { dlss_lately: true, movie: false, ..*f }) {
        None => [false, false],
        Some(Place::AfterDlss) => [true, false],
        Some(Place::Present) => [false, true],
    }
}

/// How long one of our textures stays after its last use once it is not
/// [`needed`].
const IDLE_MS: u64 = 10_000;

/// Whether a texture last used at `used` ([`now_ms`]) is freed at `now`.
fn idle(needed: bool, used: u64, now: u64) -> bool {
    !needed && now.saturating_sub(used) >= IDLE_MS
}

/// When the pass after DLSS and the present last used their texture
/// ([`now_ms`]); each is written under the lock of its texture.
static COPY_USED_MS: AtomicU64 = AtomicU64::new(0);
static SCENE_USED_MS: AtomicU64 = AtomicU64::new(0);

/// `DARNER_SHARPEN_DIRECT` (on by default; `0`, `off`, `false` or `no` turns
/// it off): DLSS writes our texture and the sharpener the title's output,
/// with no copy between them ([`aim`]). Goes once measured.
///
/// DLSS does not miss the picture it wrote before: NVIDIA's public guide (31
/// March 2026) has an earlier output only as an optional input of its own,
/// which this layer never sets, so no documented route reads what the output
/// texture held. It may therefore be another texture from one frame to the
/// next, as when the strength leaves 0.
const SHARPEN_DIRECT: &str = "DARNER_SHARPEN_DIRECT";

fn parse_direct(value: Option<&str>) -> bool {
    !matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("0" | "off" | "false" | "no"))
}

/// [`SHARPEN_DIRECT`], read once.
fn direct() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| parse_direct(std::env::var(SHARPEN_DIRECT).ok().as_deref()))
}

/// Whether an upscaler that writes `upscale` pixels fills an output of
/// `desc`: a plain texture of exactly that size and one level. In a larger
/// one the title's pixels outside the picture have to stay, and only the
/// copy brings them along.
fn filled(desc: &D3D12_RESOURCE_DESC, upscale: [u32; 2]) -> bool {
    desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.DepthOrArraySize == 1
        && desc.MipLevels == 1
        && desc.SampleDesc.Count == 1
        && desc.Width == u64::from(upscale[0])
        && desc.Height == upscale[1]
}

/// Milliseconds since the first call.
fn now_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

/// How long after a DLSS evaluation the scene counts as upscaled.
const LATELY_MS: u64 = 2000;

/// When DLSS last evaluated ([`now_ms`] + 1; 0: never).
static LAST_DLSS_MS: AtomicU64 = AtomicU64::new(0);
/// The last present sharpened (or would have): [`record`] leaves DLSS's output alone.
static WANT_PRESENT: AtomicBool = AtomicBool::new(false);
/// [`record`] sharpened DLSS's output since the last present.
static AFTER_DLSS_DONE: AtomicBool = AtomicBool::new(false);
/// Presents sharpened.
static AT_PRESENT: AtomicU64 = AtomicU64::new(0);

/// The strength asked for, 0 (off) to 1, as an `f32`'s bits.
static ASKED: AtomicU32 = AtomicU32::new(0);

/// Asks for a strength, 0 (off) to 1; taken at the next dispatch.
pub fn ask(strength: f64) {
    let s = if strength.is_finite() { strength.clamp(0.0, 1.0) as f32 } else { 0.0 };
    ASKED.store(s.to_bits(), Relaxed);
}

/// The strength asked for, 0 (off) to 1.
pub fn strength() -> f32 {
    f32::from_bits(ASKED.load(Relaxed))
}

/// Which sharpener: `cas`, `rcas`, or NIS (anything else).
pub const SHARPENER: &str = "DARNER_SHARPENER";

/// AMD's CAS and RCAS (module comment).
const CAS: &str = include_str!("sharpen/cas.hlsl");
const RCAS: &str = include_str!("sharpen/rcas.hlsl");

/// Pixels of a thread group of CAS and of RCAS (width and height).
const CAS_GROUP: u32 = 8;

/// What sharpens DLSS's picture (Darner's F1 SHARPENER row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharpener {
    /// NVIDIA Image Scaling, sharpen-only: follows edges.
    Nis = 0,
    /// AMD CAS: fine texture too.
    Cas = 1,
    /// AMD RCAS: no ringing, holds back on noise.
    Rcas = 2,
}

impl Sharpener {
    /// The sharpener `value` names (`DARNER_SHARPENER`, the menu's value):
    /// `cas` or `rcas` in any case, NIS for anything else.
    fn named(value: &str) -> Sharpener {
        match value.trim().to_ascii_lowercase().as_str() {
            "cas" => Sharpener::Cas,
            "rcas" => Sharpener::Rcas,
            _ => Sharpener::Nis,
        }
    }

    fn of(n: u8) -> Sharpener {
        match n {
            1 => Sharpener::Cas,
            2 => Sharpener::Rcas,
            _ => Sharpener::Nis,
        }
    }
}

fn sharpener_cell() -> &'static AtomicU8 {
    static CELL: OnceLock<AtomicU8> = OnceLock::new();
    CELL.get_or_init(|| AtomicU8::new(std::env::var(SHARPENER).map_or(Sharpener::Nis, |v| Sharpener::named(&v)) as u8))
}

/// The sharpener asked (the value set at the start or by the menu).
pub fn sharpener() -> Sharpener {
    Sharpener::of(sharpener_cell().load(Relaxed))
}

/// The F1 menu changed the sharpener to `value` (from the next pass on).
pub fn set_sharpener(value: &str) {
    sharpener_cell().store(Sharpener::named(value) as u8, Relaxed);
}

/// CAS's weight at `strength` (0 to 1): that much of AMD's most, 1/5.
fn cas_peak(strength: f32) -> f32 {
    -0.2 * strength.clamp(0.0, 1.0)
}

/// CAS's source in linear HDR mode (`hdr`) or SDR.
fn cas_source(hdr: bool) -> String {
    format!("#define CAS_HDR {}\n{CAS}", u8::from(hdr))
}

/// RCAS's source in linear HDR mode (`hdr`) or SDR.
fn rcas_source(hdr: bool) -> String {
    format!("#define RCAS_HDR {}\n{RCAS}", u8::from(hdr))
}

/// A pipeline's place in [`Pass::pipelines`]: NIS SDR, NIS HDR linear, CAS
/// SDR, CAS HDR linear, RCAS SDR, RCAS HDR linear.
fn kind(sharpener: Sharpener, hdr: bool) -> usize {
    sharpener as usize * 2 + usize::from(hdr)
}

/// The first of the three constants CAS and RCAS read (`sharpen/cas.hlsl`,
/// `sharpen/rcas.hlsl`) at `strength`: CAS's weight, RCAS's share.
fn first_constant(sharpener: Sharpener, strength: f32) -> f32 {
    match sharpener {
        Sharpener::Cas => cas_peak(strength),
        Sharpener::Rcas | Sharpener::Nis => strength.clamp(0.0, 1.0),
    }
}

const NIS_MAIN: &str = include_str!("nis/NIS_Main.hlsl");
const NIS_SCALER: &str = include_str!("nis/NIS_Scaler.h");

/// `NISOptimizer` (`NIS_Config.h`) for sharpening alone on NVIDIA's cards:
/// 32 by 32 pixels to a group of 128 threads.
const BLOCK: u32 = 32;
const THREADS: u32 = 128;

/// Views in our heap, used as a ring: a pass writes two (our texture's
/// shader view, the output's unordered access view), which last until its
/// list has run.
const VIEWS: u32 = 64;

/// The first subresource, as a barrier's range.
const FIRST: [u32; 6] = [0; 6];

/// Why the pass was given up for the run.
static GIVEN_UP: OnceLock<String> = OnceLock::new();
/// The frame of the last DLSS evaluation ([`record`]; 0: none yet) and
/// whether it was HDR.
static LAST_DLSS: AtomicU64 = AtomicU64::new(0);
static HDR: AtomicBool = AtomicBool::new(false);
/// Passes recorded since the last report; copies of the output made since
/// the start.
static PASSES: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("sharpening: NVIDIA Image Scaling given up for the run; DLSS's picture is not sharpened: {why}");
    }
}

/// `NISConfig` (`NIS_Config.h`), the shader's constants in their order
/// (read by the shader alone, from the bytes).
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct Config {
    detect_ratio: f32,
    detect_thres: f32,
    min_contrast_ratio: f32,
    ratio_norm: f32,
    contrast_boost: f32,
    eps: f32,
    sharp_start_y: f32,
    sharp_scale_y: f32,
    sharp_strength_min: f32,
    sharp_strength_scale: f32,
    sharp_limit_min: f32,
    sharp_limit_scale: f32,
    scale: [f32; 2],
    dst_norm: [f32; 2],
    src_norm: [f32; 2],
    input_viewport: [u32; 4],
    output_viewport: [u32; 4],
    reserved: [f32; 2],
}

/// The constants' 32-bit values.
const CONSTANTS: u32 = (size_of::<Config>() / 4) as u32;
const _: () = assert!(CONSTANTS == 28);

/// `NVSharpenUpdateConfig` (`NIS_Config.h`) for the whole of a `width` x
/// `height` texture, sharpness `sharpness`, linear HDR (`hdr`) or SDR.
fn config(sharpness: f32, width: u32, height: u32, hdr: bool) -> Config {
    let slider = sharpness.clamp(0.0, 1.0) - 0.5;
    // Different scales below and above the middle: 0 sharpens nothing, 1
    // not too much.
    let (max_scale, min_scale, limit_scale) = if slider >= 0.0 { (1.25, 1.25, 1.25) } else { (1.75, 1.0, 1.0) };
    let (detect_thres, min_contrast, max_contrast, start_y, end_y) =
        if hdr { (32.0 / 1024.0, 1.5, 5.0, 0.3, 0.5) } else { (64.0 / 1024.0, 2.0, 10.0, 0.45, 0.9) };
    let (strength_min, strength_max, limit_min, limit_max) = if hdr {
        (
            (0.4 + slider * min_scale * 1.1f32).max(0.0),
            2.2 + slider * max_scale * 1.8,
            (0.10 + slider * limit_scale * 0.28f32).max(0.06),
            0.6 + slider * limit_scale * 0.6,
        )
    } else {
        (
            (0.4 + slider * min_scale * 1.2f32).max(0.0),
            1.6 + slider * max_scale * 1.8,
            (0.14 + slider * limit_scale * 0.32f32).max(0.1),
            0.5 + slider * limit_scale * 0.6,
        )
    };
    let norm = [1.0 / width as f32, 1.0 / height as f32];
    Config {
        detect_ratio: 2.0 * 1127.0 / 1024.0,
        detect_thres,
        min_contrast_ratio: min_contrast,
        ratio_norm: 1.0 / (max_contrast - min_contrast),
        contrast_boost: 1.0,
        eps: 1.0 / 255.0,
        sharp_start_y: start_y,
        sharp_scale_y: 1.0 / (end_y - start_y),
        sharp_strength_min: strength_min,
        sharp_strength_scale: strength_max - strength_min,
        sharp_limit_min: limit_min,
        sharp_limit_scale: limit_max - limit_min,
        scale: [1.0, 1.0],
        dst_norm: norm,
        src_norm: norm,
        input_viewport: [0, 0, width, height],
        output_viewport: [0, 0, width, height],
        reserved: [0.0; 2],
    }
}

/// The shader's source: NIS's options ahead of its main file, its header
/// in the place the main file includes it.
fn source(hdr: bool) -> String {
    let options = format!(
        "#define NIS_SCALER 0\n#define NIS_HDR_MODE {}\n#define NIS_CLAMP_OUTPUT {}\n#define NIS_BLOCK_WIDTH {BLOCK}\n\
         #define NIS_BLOCK_HEIGHT {BLOCK}\n#define NIS_THREAD_GROUP_SIZE {THREADS}\n",
        u8::from(hdr),
        u8::from(!hdr)
    );
    options + &NIS_MAIN.replacen("#include \"NIS_Scaler.h\"", NIS_SCALER, 1)
}

/// What the pass records with: the heap of its views, the root signature,
/// a pipeline for each mode (SDR, linear HDR; made at its first pass, None
/// if it could not be), and our texture.
struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    pipelines: [OnceLock<Option<ID3D12PipelineState>>; 6],
    copy: Mutex<Option<ID3D12Resource>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

static PASS: OnceLock<Option<Pass>> = OnceLock::new();

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    PASS.get_or_init(|| Pass::new(device).map_err(|e| give_up(format!("its heap or root signature ({e})"))).ok())
        .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = |kind, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        // t0, then u0.
        let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1)];
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        // s0: NIS's `samplerLinearClamp`.
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at the live parameters, ranges and
        // sampler; the blob's bytes are used before it is dropped; plain
        // heap creation and queries.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
                root,
                pipelines: [const { OnceLock::new() }; 6],
                copy: Mutex::new(None),
            })
        }
    }

    /// The pipeline of `sharpener` in the linear HDR mode (`hdr`) or the SDR
    /// one. CAS or RCAS that cannot be made is said once, and NIS runs.
    fn pipeline(&self, device: &ID3D12Device, sharpener: Sharpener, hdr: bool) -> Option<&ID3D12PipelineState> {
        self.pipelines[kind(sharpener, hdr)]
            .get_or_init(|| {
                let made = self.make(device, sharpener, hdr);
                made.map_err(|e| {
                    if sharpener != Sharpener::Nis {
                        tracing::warn!("sharpening: {sharpener:?} could not be made (HDR {hdr}): {e}; NIS runs in its place");
                    } else {
                        give_up(format!("its pipeline, HDR {hdr} ({e})"));
                    }
                })
                .ok()
            })
            .as_ref()
    }

    fn make(&self, device: &ID3D12Device, sharpener: Sharpener, hdr: bool) -> windows::core::Result<ID3D12PipelineState> {
        use windows::core::s;
        let source = match sharpener {
            Sharpener::Nis => source(hdr),
            Sharpener::Cas => cas_source(hdr),
            Sharpener::Rcas => rcas_source(hdr),
        };
        let code = crate::host::compile(&source, s!("main"), s!("cs_5_1"))?;
        // SAFETY: the description points at the live code and root
        // signature through the call.
        unsafe {
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })
        }
    }

    /// Our texture for an output of `desc`: the one there is if it has the
    /// output's size and format, else a new one in the common layout.
    /// `written`: DLSS writes it itself ([`aim`]), so it has to allow
    /// unordered access; one that does serves the copy too.
    fn copy(&self, device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC, hdr: bool, written: bool) -> Option<ID3D12Resource> {
        let mut copy = self.copy.lock().unwrap_or_else(|e| e.into_inner());
        COPY_USED_MS.store(now_ms(), Relaxed);
        if let Some(c) = copy.as_ref() {
            // SAFETY: a live resource.
            let d = unsafe { c.GetDesc() };
            let writable = d.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0 != 0;
            if (d.Width, d.Height, d.Format) == (desc.Width, desc.Height, desc.Format) && (writable || !written) {
                return Some(c.clone());
            }
        }
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.DepthOrArraySize != 1 || desc.SampleDesc.Count != 1 {
            give_up(format!("the output is no plain 2D texture ({desc:?})"));
            return None;
        }
        if !usable(device, desc.Format) {
            give_up(format!("the output's format {} cannot be sampled and stored by shaders on this host", desc.Format.0));
            return None;
        }
        let made_desc = D3D12_RESOURCE_DESC {
            MipLevels: 1,
            Alignment: 0,
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: if written { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE },
            ..*desc
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a texture; the common state is the
        // common layout.
        let result = unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &made_desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut made,
            )
        };
        let made = match (result, made) {
            (Ok(()), Some(t)) => t,
            (result, _) => {
                give_up(format!("a copy of the output ({}x{}, format {}: {result:?})", desc.Width, desc.Height, desc.Format.0));
                return None;
            }
        };
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
        crate::residency::set_resource(device, &made, crate::residency::Priority::Critical);
        MADE.fetch_add(1, Relaxed);
        tracing::info!(
            size = format_args!("{}x{}", desc.Width, desc.Height),
            format = desc.Format.0,
            mode = if hdr { "linear HDR" } else { "SDR" },
            strength = strength(),
            sharpener = ?sharpener(),
            written_by_dlss = written,
            "sharpening: the sharpener on DLSS's picture; a copy of the output made for its size and format"
        );
        *copy = Some(made.clone());
        Some(made)
    }
}

/// Whether shaders on the host can sample `format` and store to it through
/// a typed unordered access view.
fn usable(device: &ID3D12Device, format: DXGI_FORMAT) -> bool {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: format, ..Default::default() };
    // SAFETY: a plain query into a struct of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut support).cast(), size_of_val(&support) as u32)
    };
    asked.is_ok()
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE.0 != 0
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW.0 != 0
        && support.Support2.0 & D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE.0 != 0
}

/// What the pass after DLSS runs with.
struct Chosen {
    pass: &'static Pass,
    pipeline: &'static ID3D12PipelineState,
    /// The sharpener `pipeline` is: NIS where the one asked could not be made.
    sharpener: Sharpener,
    strength: f32,
}

/// What the pass after DLSS runs with now, `None` where it does not run: no
/// strength, given up, or the present sharpens the scene instead
/// ([`at_present`]).
fn chosen(device: &ID3D12Device, hdr: bool) -> Option<Chosen> {
    let strength = strength();
    if strength <= 0.0 || GIVEN_UP.get().is_some() || WANT_PRESENT.load(Relaxed) {
        return None;
    }
    let pass = pass(device)?;
    // CAS or RCAS where it is asked and made (F1 > Picture > Sharpener), else NIS.
    let asked = sharpener();
    let amd = if asked != Sharpener::Nis { pass.pipeline(device, asked, hdr) } else { None };
    let (pipeline, sharpener) = match amd {
        Some(pipeline) => (pipeline, asked),
        None => (pass.pipeline(device, Sharpener::Nis, hdr)?, Sharpener::Nis),
    };
    Some(Chosen { pass, pipeline, sharpener, strength })
}

/// DLSS evaluated: what [`place`] and the menu's status go by.
fn evaluated(hdr: bool) {
    LAST_DLSS.store(crate::frame::current().max(1), Relaxed);
    LAST_DLSS_MS.store(now_ms() + 1, Relaxed);
    HDR.store(hdr, Relaxed);
}

/// Our texture standing in for the title's output through one evaluation
/// ([`aim`]), in the unordered access layout, with the pass that follows.
/// The settings may change on another thread during the evaluation; what
/// was chosen before it holds, as only the pass fills the title's output.
/// Ends in [`record_aimed`] or [`Aimed::let_go`], which take the texture
/// back to its layout of rest.
pub(crate) struct Aimed {
    ours: ID3D12Resource,
    back: crate::barriers::Texture,
    desc: D3D12_RESOURCE_DESC,
    chosen: Chosen,
}

impl Aimed {
    /// The texture DLSS is given as its output.
    pub(crate) fn raw(&self) -> *mut c_void {
        self.ours.as_raw()
    }

    /// The evaluation failed: nothing is sharpened, and the title's output
    /// keeps what it had.
    pub(crate) fn let_go(self, list: &HostList) {
        crate::barriers::record_known(&list.list7, &[self.back]);
    }
}

/// Before an evaluation of Super Resolution into `output` (the host texture
/// of the title's output) of `upscale` pixels: our texture for DLSS to write
/// in its place, where the pass after DLSS will run and DLSS fills the
/// output ([`filled`]). `None`: DLSS writes `output`, and [`record`] follows.
pub(crate) fn aim(list: &HostList, output: &ID3D12Resource, upscale: [u32; 2], hdr: bool) -> Option<Aimed> {
    if !direct() {
        return None;
    }
    // SAFETY: a live resource.
    let desc = unsafe { output.GetDesc() };
    if !filled(&desc, upscale) {
        return None;
    }
    let host = crate::host::host()?;
    let chosen = chosen(&host.device, hdr)?;
    let ours = chosen.pass.copy(&host.device, &desc, hdr, true)?;
    let [there, back] = crate::barriers::around_foreign_write(ours.as_raw());
    list.keep(&ours);
    crate::barriers::record_known(&list.list7, &[there]);
    Some(Aimed { ours, back, desc, chosen })
}

/// [`record`] for an evaluation that wrote our texture ([`aim`]): the
/// sharpener reads it and writes `output`.
pub(crate) fn record_aimed(list: &HostList, state: &mut crate::draw::State, aimed: Aimed, output: &ID3D12Resource, hdr: bool) {
    evaluated(hdr);
    // (There was a host in [`aim`].)
    let Some(host) = crate::host::host() else { return };
    sharpen(list, state, &host.device, &aimed.chosen, &aimed.desc, &aimed.ours, output, Some(aimed.back), hdr);
}

/// A DLSS evaluation was recorded into `list` (`crate::dlss` `dispatch`),
/// writing `output` (the host texture of the title's output) in linear HDR
/// (`hdr`, the context's FFX_HDR) or not: where a strength is asked, the
/// pass is recorded behind it (module comment), and the title's state is
/// set again by its next draw or dispatch.
pub(crate) fn record(list: &HostList, state: &mut crate::draw::State, output: *mut c_void, hdr: bool) {
    evaluated(hdr);
    // SAFETY: the host texture of the title's output, alive while the
    // title's resource is, through this call.
    let Some(output) = (unsafe { ID3D12Resource::from_raw_borrowed(&output) }) else { return };
    let Some(host) = crate::host::host() else { return };
    let Some(chosen) = chosen(&host.device, hdr) else { return };
    // SAFETY: a live resource.
    let desc = unsafe { output.GetDesc() };
    let Some(copy) = chosen.pass.copy(&host.device, &desc, hdr, false) else { return };
    sharpen(list, state, &host.device, &chosen, &desc, &copy, output, None, hdr);
}

/// Records the pass of `chosen` from `copy`, our texture, into `output`, the
/// title's, both of `desc`'s size and format. `written`: DLSS wrote `copy`,
/// and this barrier takes it back to its layout of rest; with `None` DLSS
/// wrote `output`, which is copied into `copy` first.
#[allow(clippy::too_many_arguments)]
fn sharpen(
    list: &HostList,
    state: &mut crate::draw::State,
    device: &ID3D12Device,
    chosen: &Chosen,
    desc: &D3D12_RESOURCE_DESC,
    copy: &ID3D12Resource,
    output: &ID3D12Resource,
    written: Option<crate::barriers::Texture>,
    hdr: bool,
) {
    let Chosen { pass, pipeline, sharpener, strength } = *chosen;
    let amd = sharpener != Sharpener::Nis;
    let (width, height) = (desc.Width as u32, desc.Height);
    let constants = config(strength, width, height, hdr);
    // CAS's and RCAS's three constants: its weight or share, and the size, at the front.
    let mut words = [0u32; CONSTANTS as usize];
    if amd {
        words[0] = first_constant(sharpener, strength).to_bits();
        words[1] = width;
        words[2] = height;
    }
    let slot = pass.next.fetch_add(1, Relaxed) % (VIEWS / 2) * 2;
    let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((slot + at) * pass.step) as usize };
    let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let write = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
    };
    let location = |texture: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer the location never releases.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    crate::cardzones::own(list, "layer: NIS sharpening of DLSS's picture");
    #[cfg(feature = "diagnostics")]
    list.note_op(|| {
        if written.is_some() {
            "NIS sharpening (ours): DLSS's picture, written into our texture, sharpened into the output".to_owned()
        } else {
            "NIS sharpening (ours): DLSS's output copied, sharpened back into it".to_owned()
        }
    });
    let l = &list.list;
    // SAFETY: an open list; slots of our heap; the output, live, and our
    // texture, which the list keeps; our heap, root signature and pipeline,
    // live as long as the process; constants of the root signature's count.
    unsafe {
        device.CreateShaderResourceView(copy, Some(&read), cpu(0));
        crate::shows::wrote(cpu(0), Some(copy), "as NIS's view of its copy of the upscaled picture");
        device.CreateUnorderedAccessView(output, None::<&ID3D12Resource>, Some(&write), cpu(1));
        crate::shows::wrote(cpu(1), Some(output), "as NIS's view of the upscaled picture");
        if let Some(back) = written {
            // The title's output is in the unordered access layout already
            // and nothing has touched it in this list since it was put there.
            crate::barriers::record_known(&list.list7, &[back]);
        } else {
            let [output_there, output_back] =
                crate::barriers::around(output, FIRST, LAYOUT_UNORDERED_ACCESS, ACCESS_COPY_SOURCE);
            let [copy_there, copy_back] = crate::barriers::around(copy, FIRST, LAYOUT_COMMON, ACCESS_COPY_DEST);
            crate::barriers::record_known(&list.list7, &[output_there, copy_there]);
            l.CopyTextureRegion(&location(copy), 0, 0, 0, &location(output), None);
            crate::barriers::record_known(&list.list7, &[output_back, copy_back]);
        }
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(pipeline);
        if amd {
            l.SetComputeRoot32BitConstants(0, CONSTANTS, words.as_ptr().cast(), 0);
        } else {
            l.SetComputeRoot32BitConstants(0, CONSTANTS, (&raw const constants).cast(), 0);
        }
        l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) });
        if amd {
            l.Dispatch(width.div_ceil(CAS_GROUP), height.div_ceil(CAS_GROUP), 1);
        } else {
            l.Dispatch(width.div_ceil(BLOCK), height.div_ceil(BLOCK), 1);
        }
    }
    list.keep(copy);
    state.after_foreign(list);
    PASSES.fetch_add(1, Relaxed);
    AFTER_DLSS_DONE.store(true, Relaxed);
}

/// Our texture the scene plane is sharpened into, and the lists that record
/// the pass (a list is used again once its flight has finished).
struct Scene {
    key: (u64, u32, i32),
    texture: std::sync::Arc<crate::resource::HostTexture>,
    /// The list, its flight, and whether it last recorded for a texture before this one, which
    /// it keeps until it is reset or released.
    lists: Vec<(HostList, u64, bool)>,
}

// SAFETY: the list's D3D12 objects are free-threaded; the list is used only
// under the mutex, by the thread that presents, as the present's own are.
unsafe impl Send for Scene {}

static SCENE: Mutex<Option<Scene>> = Mutex::new(None);

/// Scenes a new one took the place of ([`left`]).
static LEAVING: Mutex<crate::dlss::neural::Leaving> = Mutex::new(crate::dlss::neural::Leaving::NEW);

/// The sharpened scene a present's list may still read although [`at_present`] made another,
/// for whoever sends this present's list: that one runs behind it. `None` if nothing.
pub(crate) fn left() -> Option<Box<dyn std::any::Any + Send>> {
    LEAVING.lock().unwrap_or_else(|e| e.into_inner()).left()
}

/// Frees each of our textures that is not `needed` ([`needed`]) and has not
/// been used for [`IDLE_MS`]. A list that names one holds it until it is
/// reset; what is let go here waits for the submissions running now.
fn give_back(needed: [bool; 2]) {
    let now = now_ms();
    if idle(needed[0], COPY_USED_MS.load(Relaxed), now)
        && let Some(pass) = PASS.get().and_then(Option::as_ref)
    {
        let mut copy = pass.copy.lock().unwrap_or_else(|e| e.into_inner());
        // Asked again under the lock: a title thread may have just taken it.
        let old = if idle(needed[0], COPY_USED_MS.load(Relaxed), now) { copy.take() } else { None };
        drop(copy);
        if let Some(old) = old {
            crate::host::retire(old);
            tracing::info!("sharpening: the texture of the pass after DLSS freed, unused at this place and strength");
        }
    }
    if idle(needed[1], SCENE_USED_MS.load(Relaxed), now) {
        let finished = crate::host::finished();
        let mut scene = SCENE.lock().unwrap_or_else(|e| e.into_inner());
        // Its lists go with it, so all of them have to have run.
        let ran = scene.as_ref().is_some_and(|s| s.lists.iter().all(|(_, flown, _)| *flown <= finished));
        let old = if ran { scene.take() } else { None };
        drop(scene);
        if let Some(old) = old {
            crate::host::retire(old);
            tracing::info!("sharpening: the texture of the sharpened scene freed, unused at this place and strength");
        }
    }
}

/// At the present of `shown` (the scene plane's host texture) with `planes`
/// laid over it: the sharpening there, when [`place`] says so. The texture of
/// ours it was sharpened into, to take the scene's place in the present
/// (the pass is sent already, ahead of the present's own list), or `None`.
/// `read_now`: the present's list is waited for, so is this one.
pub(crate) fn at_present(
    host: &crate::host::Host,
    shown: &crate::resource::HostTexture,
    over: usize,
    read_now: bool,
) -> Option<std::sync::Arc<crate::resource::HostTexture>> {
    let strength = strength();
    // Whether the pass after DLSS ran for the frame being presented.
    let done = AFTER_DLSS_DONE.swap(false, Relaxed);
    if strength <= 0.0 {
        WANT_PRESENT.store(false, Relaxed);
        give_back([false, false]);
        return None;
    }
    // SAFETY: a live resource.
    let desc = unsafe { shown.texture.GetDesc() };
    let last = LAST_DLSS_MS.load(Relaxed);
    let facts = Facts {
        strength,
        asked: asked_at(),
        planes: over + 1,
        scene_8bit: desc.Format == DXGI_FORMAT_R8G8B8A8_UNORM
            && desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && desc.DepthOrArraySize == 1
            && desc.MipLevels == 1
            && desc.SampleDesc.Count == 1,
        dlss_lately: last != 0 && now_ms() + 1 - last <= LATELY_MS,
        movie: crate::moviegate::held_now(),
    };
    let (takes, sharpens) = at_the_present(&facts);
    let given_up = GIVEN_UP.get().is_some();
    WANT_PRESENT.store(takes && !given_up, Relaxed);
    give_back(needed(&facts, crate::dlss::upscaler() == crate::dlss::DLSS));
    // The frame's pass after DLSS ran already: this present is not sharpened
    // again; the next ones are, and DLSS's output is left alone.
    if !sharpens || given_up || done {
        return None;
    }
    let pass = pass(&host.device)?;
    // CAS or RCAS where it is asked and made, else NIS; each in its SDR mode.
    let asked = sharpener();
    let amd_pipeline = if asked != Sharpener::Nis { pass.pipeline(&host.device, asked, false) } else { None };
    let amd = amd_pipeline.is_some();
    let pipeline = amd_pipeline.or_else(|| pass.pipeline(&host.device, Sharpener::Nis, false))?;
    let (width, height) = (desc.Width as u32, desc.Height);
    let mut slot = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    SCENE_USED_MS.store(now_ms(), Relaxed);
    let key = (desc.Width, desc.Height, desc.Format.0);
    if slot.as_ref().is_none_or(|s| s.key != key) {
        if !usable(&host.device, desc.Format) {
            give_up(format!("the scene plane's format {} cannot be sampled and stored by shaders on this host", desc.Format.0));
            return None;
        }
        let made_desc = D3D12_RESOURCE_DESC {
            Alignment: 0,
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..desc
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a texture, in the common state.
        let result = unsafe {
            host.device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &made_desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut made,
            )
        };
        let Some(made) = made.filter(|_| result.is_ok()) else {
            give_up(format!("a texture for the sharpened scene ({width}x{height}: {result:?})"));
            return None;
        };
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
        crate::residency::set_resource(&host.device, &made, crate::residency::Priority::Critical);
        MADE.fetch_add(1, Relaxed);
        tracing::info!(
            size = format_args!("{width}x{height}"),
            strength,
            sharpener = if amd { if asked == Sharpener::Rcas { "RCAS" } else { "CAS" } } else { "NIS" },
            "sharpening: at the present, on the scene plane before the interface goes over it (DARNER_SHARPEN_AT); a texture made for it"
        );
        // The lists of the old texture (if any) keep it until their flights have run; the
        // present's own list or frame generation's, which read it, do not.
        let lists = slot.take().map_or_else(Vec::new, |old| {
            LEAVING.lock().unwrap_or_else(|e| e.into_inner()).hold(old.texture);
            old.lists.into_iter().map(|(list, flown, _)| (list, flown, true)).collect()
        });
        *slot = Some(Scene { key, texture: std::sync::Arc::new(crate::resource::HostTexture::ours(made)), lists });
    }
    let scene = slot.as_mut()?;
    let finished = crate::host::finished();
    // A list seldom used would keep the texture before this one until its next turn.
    for (list, _, old) in scene.lists.iter_mut().filter(|(_, flown, old)| *old && *flown <= finished) {
        list.release();
        *old = false;
    }
    let index = match scene.lists.iter().position(|(_, flown, _)| *flown <= finished) {
        Some(i) => i,
        None => {
            let list = host.new_list().ok()?;
            list.close();
            scene.lists.push((list, 0, false));
            scene.lists.len() - 1
        }
    };
    let list = &scene.lists[index].0;
    list.reset();
    list.keep(&shown.texture);
    list.keep(&scene.texture.texture);
    let out = &scene.texture.texture;
    let constants = config(strength, width, height, false);
    let mut words = [0u32; CONSTANTS as usize];
    if amd {
        words[0] = first_constant(asked, strength).to_bits();
        words[1] = width;
        words[2] = height;
    }
    let first = pass.next.fetch_add(1, Relaxed) % (VIEWS / 2) * 2;
    let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((first + at) * pass.step) as usize };
    let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let write = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
    };
    // The title's texture is read in a layout that holds a shader's read
    // (taken there and back if it is not in one); ours is written in the
    // unordered access layout and rests in the common one.
    let (read_there, read_back) = crate::barriers::bracket(shown, crate::barriers::ACCESS_SHADER_RESOURCE);
    let [write_there, write_back] = crate::barriers::around_write(out);
    let l = &list.list;
    // SAFETY: an open list; slots of our heap; the title's texture, live
    // (the list keeps it), and our texture; our heap, root signature and
    // pipeline, live as long as the process; constants of the root
    // signature's count.
    unsafe {
        crate::barriers::record_textures(l, &read_there);
        crate::barriers::record_textures(l, &[write_there]);
        host.device.CreateShaderResourceView(&shown.texture, Some(&read), cpu(0));
        crate::shows::wrote(cpu(0), Some(&shown.texture), "as the sharpening's view of the scene plane");
        host.device.CreateUnorderedAccessView(out, None::<&ID3D12Resource>, Some(&write), cpu(1));
        crate::shows::wrote(cpu(1), Some(out), "as the sharpening's view of the sharpened scene");
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(pipeline);
        if amd {
            l.SetComputeRoot32BitConstants(0, CONSTANTS, words.as_ptr().cast(), 0);
            l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(first * pass.step) });
            l.Dispatch(width.div_ceil(CAS_GROUP), height.div_ceil(CAS_GROUP), 1);
        } else {
            l.SetComputeRoot32BitConstants(0, CONSTANTS, (&raw const constants).cast(), 0);
            l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(first * pass.step) });
            l.Dispatch(width.div_ceil(BLOCK), height.div_ceil(BLOCK), 1);
        }
        crate::barriers::record_textures(l, &[write_back]);
        crate::barriers::record_textures(l, &read_back);
    }
    list.close();
    let flown = if crate::host::late() && !read_now {
        host.execute_own(list, [std::ptr::from_ref(shown) as usize])
    } else {
        host.execute(&[list]);
        0
    };
    scene.lists[index].1 = flown;
    if AT_PRESENT.fetch_add(1, Relaxed) == 0 {
        tracing::info!(strength, "sharpening: first present sharpened at the present");
    }
    Some(scene.texture.clone())
}

/// For the settings menu: which sharpener runs, or why none.
pub fn status() -> String {
    if strength() <= 0.0 {
        return darner_core::i18n::text("status.sharpen_off").to_owned();
    }
    if let Some(why) = GIVEN_UP.get() {
        return darner_core::i18n::format("status.sharpen_nis_failed", &[why]);
    }
    match crate::dlss::upscaler() {
        crate::dlss::DLSS if LAST_DLSS.load(Relaxed) != 0 => {
            let mode = if HDR.load(Relaxed) {
                darner_core::i18n::text("status.sharpen_mode_hdr")
            } else {
                "SDR"
            };
            let key = match sharpener() {
                Sharpener::Nis => "status.sharpen_nis_mode",
                Sharpener::Cas => "status.sharpen_cas_mode",
                Sharpener::Rcas => "status.sharpen_rcas_mode",
            };
            darner_core::i18n::format(key, &[&mode])
        }
        crate::dlss::DLSS => darner_core::i18n::text("status.sharpen_nis").to_owned(),
        crate::dlss::FSR => darner_core::i18n::text("status.sharpen_fsr").to_owned(),
        _ => darner_core::i18n::text("status.sharpen_title_unsupported").to_owned(),
    }
}

/// The report's line (diagnostics builds), once DLSS has evaluated.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    if LAST_DLSS.load(Relaxed) == 0 {
        return;
    }
    tracing::debug!(
        "  sharpening (NIS on DLSS's picture) per frame: {:.2} passes; strength {:.2}; since the start {} copies of the \
         output made{}",
        PASSES.swap(0, Relaxed) as f64 / frames,
        strength(),
        MADE.load(Relaxed),
        GIVEN_UP.get().map_or(String::new(), |why| format!("; given up: {why}")),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `DARNER_SHARPENER` names CAS or RCAS, else NIS; CAS's weight grows
    /// evenly to AMD's most, 1/5, and no further, RCAS's share is the
    /// strength held to 0..=1; each pipeline has a place of its own.
    #[test]
    fn the_sharpener_is_asked_by_name_and_its_constant_follows_the_strength() {
        assert_eq!(Sharpener::named("cas"), Sharpener::Cas);
        assert_eq!(Sharpener::named(" CAS "), Sharpener::Cas);
        assert_eq!(Sharpener::named("rcas"), Sharpener::Rcas);
        assert_eq!(Sharpener::named(" RCAS "), Sharpener::Rcas);
        assert_eq!(Sharpener::named("nis"), Sharpener::Nis);
        assert_eq!(Sharpener::named(""), Sharpener::Nis);
        for s in [Sharpener::Nis, Sharpener::Cas, Sharpener::Rcas] {
            assert_eq!(Sharpener::of(s as u8), s);
        }
        assert_eq!(cas_peak(0.0), 0.0);
        assert!((cas_peak(0.5) + 0.1).abs() < 1e-6);
        assert!((cas_peak(1.0) + 0.2).abs() < 1e-6);
        assert_eq!(cas_peak(3.0), cas_peak(1.0));
        assert_eq!(first_constant(Sharpener::Cas, 0.5), cas_peak(0.5));
        assert_eq!(first_constant(Sharpener::Rcas, 0.5), 0.5);
        assert_eq!(first_constant(Sharpener::Rcas, 3.0), 1.0);
        assert_eq!(first_constant(Sharpener::Rcas, -1.0), 0.0);
        let kinds = [Sharpener::Nis, Sharpener::Cas, Sharpener::Rcas].map(|s| [kind(s, false), kind(s, true)]);
        assert_eq!(kinds, [[0, 1], [2, 3], [4, 5]]);
        assert!(cas_source(true).starts_with("#define CAS_HDR 1\n"));
        assert!(cas_source(false).starts_with("#define CAS_HDR 0\n"));
        assert!(rcas_source(true).starts_with("#define RCAS_HDR 1\n"));
        assert!(rcas_source(false).starts_with("#define RCAS_HDR 0\n"));
    }

    fn facts() -> Facts {
        Facts { strength: 0.5, asked: Place::Present, planes: 2, scene_8bit: true, dlss_lately: true, movie: false }
    }

    /// Two 8-bit planes with DLSS lately: the present. Every other case with
    /// a strength: after DLSS. No strength: nothing.
    #[test]
    fn the_place_follows_planes_format_switch_and_state() {
        assert_eq!(place(&facts()), Some(Place::Present));
        assert_eq!(place(&Facts { planes: 3, ..facts() }), Some(Place::Present));
        // One plane (Series X).
        assert_eq!(place(&Facts { planes: 1, ..facts() }), Some(Place::AfterDlss));
        // DARNER_SHARPEN_AT=dlss.
        assert_eq!(place(&Facts { asked: Place::AfterDlss, ..facts() }), Some(Place::AfterDlss));
        // A scene that is not 8-bit display colour (HDR output, float).
        assert_eq!(place(&Facts { scene_8bit: false, ..facts() }), Some(Place::AfterDlss));
        // No DLSS evaluation lately, or a movie: not at the present.
        assert_eq!(place(&Facts { dlss_lately: false, ..facts() }), Some(Place::AfterDlss));
        assert_eq!(place(&Facts { movie: true, ..facts() }), Some(Place::AfterDlss));
        // Off.
        assert_eq!(place(&Facts { strength: 0.0, ..facts() }), None);
        assert_eq!(place(&Facts { strength: f32::NAN, ..facts() }), None);
    }

    /// Playing, a pause of more than two seconds, playing again: the place
    /// stays the present's all along, so the first DLSS frame after the
    /// pause is left to its present, and only the pause's own frames are not
    /// sharpened.
    #[test]
    fn a_pause_does_not_move_the_sharpening() {
        let paused = Facts { dlss_lately: false, ..facts() };
        let frames = [facts(), paused, paused, facts()].map(|f| at_the_present(&f));
        assert_eq!(frames, [(true, true), (true, false), (true, false), (true, true)]);
        // Where the place is not the present's, a pause does not make it so.
        for f in [
            Facts { strength: 0.0, ..paused },
            Facts { planes: 1, ..paused },
            Facts { scene_8bit: false, ..paused },
            Facts { asked: Place::AfterDlss, ..paused },
            Facts { movie: true, ..paused },
        ] {
            assert_eq!(at_the_present(&f), (false, false), "{f:?}");
        }
    }

    /// Strength 0 needs neither texture, each place its own; a movie or a
    /// pause in the present's place still needs the scene's.
    #[test]
    fn a_held_place_keeps_its_texture_and_a_changed_one_does_not() {
        assert_eq!(needed(&Facts { strength: 0.0, ..facts() }, true), [false, false]);
        assert_eq!(needed(&facts(), true), [false, true]);
        assert_eq!(needed(&Facts { movie: true, ..facts() }, true), [false, true]);
        assert_eq!(needed(&Facts { dlss_lately: false, ..facts() }, true), [false, true]);
        assert_eq!(needed(&Facts { planes: 1, ..facts() }, true), [true, false]);
        assert_eq!(needed(&Facts { asked: Place::AfterDlss, ..facts() }, true), [true, false]);
        assert_eq!(needed(&Facts { planes: 1, movie: true, dlss_lately: false, ..facts() }, true), [true, false]);
        // FSR or the title's own upscaler: neither.
        assert_eq!(needed(&facts(), false), [false, false]);
        assert_eq!(needed(&Facts { planes: 1, ..facts() }, false), [false, false]);
    }

    /// A strength dragged through 0 and back, a present every 16 ms: the
    /// texture is used at every strength above 0 and never freed; left at 0
    /// it is freed once [`IDLE_MS`] have passed.
    #[test]
    fn a_dragged_strength_frees_nothing_until_it_rests_at_zero() {
        let mut used = 0;
        let mut now = 0;
        for step in 0..2000u64 {
            now = step * 16;
            let strength = if step / 30 % 2 == 0 { 0.5 } else { 0.0 };
            let needed = needed(&Facts { strength, planes: 1, ..facts() }, true)[0];
            if needed {
                used = now;
            }
            assert!(!idle(needed, used, now), "freed at step {step}");
        }
        assert!(!idle(false, used, used + IDLE_MS - 1));
        assert!(idle(false, used, used + IDLE_MS));
        assert!(!idle(true, used, now + 10 * IDLE_MS));
        // Used by another thread after the present read the clock.
        assert!(!idle(false, now + 5, now));
    }

    /// DLSS is given our texture only for an output it fills.
    #[test]
    fn only_an_output_the_upscaler_fills_is_written_directly() {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 3840,
            Height: 2160,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        assert!(filled(&desc, [3840, 2160]));
        assert!(!filled(&desc, [2560, 1440]));
        assert!(!filled(&desc, [3840, 2159]));
        assert!(!filled(&D3D12_RESOURCE_DESC { MipLevels: 2, ..desc }, [3840, 2160]));
        assert!(!filled(&D3D12_RESOURCE_DESC { DepthOrArraySize: 2, ..desc }, [3840, 2160]));
        assert!(!filled(&D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..desc }, [3840, 2160]));
    }

    /// `DARNER_SHARPEN_DIRECT` is on unless an off word.
    #[test]
    fn the_direct_output_is_on_unless_switched_off() {
        assert!(parse_direct(None));
        assert!(parse_direct(Some("1")));
        for off in ["0", "off", " OFF ", "false", "no"] {
            assert!(!parse_direct(Some(off)), "{off}");
        }
    }

    /// `DARNER_SHARPEN_AT` names `present` or `dlss`; else the default place.
    #[test]
    fn the_switch_names_the_place() {
        assert_eq!(parse_at(Some("dlss")), Place::AfterDlss);
        assert_eq!(parse_at(Some(" DLSS ")), Place::AfterDlss);
        assert_eq!(parse_at(Some("present")), Place::Present);
        assert_eq!(parse_at(None), DEFAULT_AT);
        assert_eq!(parse_at(Some("x")), DEFAULT_AT);
        assert_eq!(DEFAULT_AT, Place::Present);
    }

    /// The menu's choice is taken at once.
    #[test]
    fn the_menu_switches_the_sharpener_live() {
        let before = sharpener();
        set_sharpener("cas");
        assert_eq!(sharpener(), Sharpener::Cas);
        set_sharpener("rcas");
        assert_eq!(sharpener(), Sharpener::Rcas);
        set_sharpener("");
        assert_eq!(sharpener(), Sharpener::Nis);
        sharpener_cell().store(before as u8, Relaxed);
    }

    /// CAS and RCAS compile with the system's compiler, in both modes.
    #[test]
    fn cas_and_rcas_compile() {
        use windows::core::s;
        for hdr in [false, true] {
            for (name, source) in [("CAS", cas_source(hdr)), ("RCAS", rcas_source(hdr))] {
                let code = crate::host::compile(&source, s!("main"), s!("cs_5_1"));
                assert!(code.is_ok_and(|c| !c.is_empty()), "{name} HDR {hdr}");
            }
        }
    }
}
