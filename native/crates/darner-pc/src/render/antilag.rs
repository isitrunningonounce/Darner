//! AMD Radeon Anti-Lag 2 (`DARNER_ANTILAG2=1`, or the F1 menu toggle; off by default): asks the AMD driver
//! (`amdxc64.dll`, `AmdExtD3DCreateInterface`) to pace each frame's game tick right before the title reads input.
//!
//! Uses `IAmdExtAntiLagApi` (`44085fbe-e839-40c5-bf38-0ebc5ab4d0a6`) from AMD's `ffx_antilag2_dx12.h`, requiring no
//! extra DLLs on AMD drivers. Strictly gated to `card::radeon().is_some()` and never runs when XeLL or NVIDIA Reflex
//! is active.
//!
//! Because Darner Native presents generated frames with its own pacer (`NO_SWAPCHAIN_CONTEXT_NOTIFY`), Anti-Lag 2
//! pauses automatically while frame generation is active unless `DARNER_ANTILAG2_FG=1` is set (pairing `delay()` with
//! a non-proxy FG pacer can cause ~200 ms stalls on RX 9070 XT). When paired via `DARNER_ANTILAG2_FG=1`, only
//! `SIGNAL_END_OF_FRAME` is sent before present.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use windows::core::{GUID, HRESULT, Interface};

/// `IAmdExtAntiLagApi` (`44085fbe-e839-40c5-bf38-0ebc5ab4d0a6`).
const IID_ANTI_LAG: GUID = GUID::from_u128(0x44085fbe_e839_40c5_bf38_0ebc5ab4d0a6);

/// SDK `APIData_v1`: 32 bytes. Sets the mode (and optional frame cap).
#[repr(C)]
struct ApiDataV1 {
    size: u32,
    version: u32,
    mode: u32,
    control: *const u8,
    control_len: u32,
    max_fps: u32,
}
const _: () = assert!(size_of::<ApiDataV1>() == 32);

/// SDK `APIData_v2`: 176 bytes. Frame generation signals.
#[repr(C)]
struct ApiDataV2 {
    size: u32,
    version: u32,
    flags: u32,
    frame_index: u64,
    reserved: [u64; 19],
}
const _: () = assert!(size_of::<ApiDataV2>() == 176);
const _: () = assert!(std::mem::offset_of!(ApiDataV2, frame_index) == 16);

const SIGNAL_END_OF_FRAME: u32 = 1 << 5;

const MODE_ON: u32 = 1;
const MODE_OFF: u32 = 2;
const NONE: u32 = u32::MAX;

impl ApiDataV1 {
    fn mode(mode: u32) -> ApiDataV1 {
        ApiDataV1 { size: 32, version: 1, mode, control: std::ptr::null(), control_len: 0, max_fps: 0 }
    }
}

impl ApiDataV2 {
    fn flags(flags: u32) -> ApiDataV2 {
        ApiDataV2 { size: 176, version: 2, flags, frame_index: 0, reserved: [0; 19] }
    }
}

/// `IUnknown` + `UpdateAntiLagState`.
#[repr(C)]
struct Vtbl {
    _query: usize,
    _add_ref: usize,
    release: unsafe extern "system" fn(this: *mut c_void) -> u32,
    update: unsafe extern "system" fn(this: *mut c_void, data: *mut c_void) -> HRESULT,
}

struct Api(*mut c_void);

// SAFETY: driver interface called across update/present threads; mode changes serialize on `GIVING`.
unsafe impl Send for Api {}
// SAFETY: shared through `OnceLock`; see `Send`.
unsafe impl Sync for Api {}

impl Api {
    fn call(&self, data: *mut c_void) -> HRESULT {
        // SAFETY: live interface returned by AmdExtD3DCreateInterface; `data` is null or valid for the call.
        unsafe {
            let vtbl = *(self.0 as *const *const Vtbl);
            ((*vtbl).update)(self.0, data)
        }
    }

    fn set_mode(&self, mode: u32) -> HRESULT {
        let mut data = ApiDataV1::mode(mode);
        self.call((&raw mut data).cast())
    }

    fn delay(&self) -> HRESULT {
        let hr = self.call(std::ptr::null_mut());
        // `S_FALSE` (1) is treated as success per the Anti-Lag 2 SDK.
        if hr.0 == 1 { HRESULT(0) } else { hr }
    }

    fn signal(&self, flags: u32) -> HRESULT {
        let mut data = ApiDataV2::flags(flags);
        self.call((&raw mut data).cast())
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        // SAFETY: owns the single reference returned by AmdExtD3DCreateInterface.
        unsafe {
            let vtbl = *(self.0 as *const *const Vtbl);
            ((*vtbl).release)(self.0);
        }
    }
}

/// Explicit setting from F1 menu or startup env (`DARNER_ANTILAG2=1`).
/// `0` = unset (read env once), `1` = off, `2` = on (pause in FG), `3` = on (with FG).
static WANTED: AtomicU32 = AtomicU32::new(0);
static GIVEN: AtomicU32 = AtomicU32::new(NONE);
static GENERATES: AtomicBool = AtomicBool::new(false);
static GIVING: Mutex<()> = Mutex::new(());
static API: OnceLock<Result<Api, String>> = OnceLock::new();

// Counters since the last periodic log line.
static TICKS: AtomicU64 = AtomicU64::new(0);
static TOTAL_US: AtomicU64 = AtomicU64::new(0);
static MAX_US: AtomicU64 = AtomicU64::new(0);
static ENDS: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);

/// Whether the renderer is running on an AMD Radeon GPU (for F1 menu visibility).
pub(crate) fn offered() -> bool {
    super::card::radeon().is_some()
}

/// Sets Anti-Lag 2 mode from any thread (F1 menu or startup config):
/// `0` = off, `1` = on (pause with FG), `2` = on (with FG).
pub(crate) fn set_mode(mode: u32) {
    WANTED.store(mode.min(2) + 1, Relaxed);
}

/// Called when frame generation turns on or off.
pub(super) fn generates(on: bool) {
    GENERATES.store(on, Relaxed);
}

fn wanted_raw() -> bool {
    match WANTED.load(Relaxed) {
        2 | 3 => true,
        1 => false,
        _ => {
            let env_mode = match std::env::var("DARNER_ANTILAG2").ok().as_deref().map(str::trim) {
                Some("2") => 3,
                Some("1" | "on" | "ON" | "true" | "TRUE") => {
                    if env_pairing() { 3 } else { 2 }
                }
                _ => 1,
            };
            let _ = WANTED.compare_exchange(0, env_mode, Relaxed, Relaxed);
            env_mode >= 2
        }
    }
}

fn env_pairing() -> bool {
    matches!(
        std::env::var("DARNER_ANTILAG2_FG").ok().as_deref().map(str::trim),
        Some("1" | "on" | "ON" | "true" | "TRUE" | "yes" | "YES")
    )
}

fn pairing_allowed() -> bool {
    match WANTED.load(Relaxed) {
        3 => true,
        1 | 2 => false,
        _ => env_pairing(),
    }
}

fn wanted() -> bool {
    if super::card::radeon().is_none() || super::reflex::resting() {
        return false;
    }
    wanted_raw()
}

pub(crate) fn mode_for(wanted: bool, generating: bool, paired: bool) -> u32 {
    if wanted && (!generating || paired) { MODE_ON } else { MODE_OFF }
}

/// Short human-readable state for the F9 overlay (`None` when not on Radeon or not enabled).
pub(super) fn overlay_state() -> Option<&'static str> {
    if super::card::radeon().is_none() || super::reflex::resting() {
        return None;
    }
    if !wanted_raw() {
        return Some("Off");
    }
    if let Some(Err(_)) = API.get() {
        return Some("Unavailable");
    }
    if GENERATES.load(Relaxed) && !pairing_allowed() {
        return Some("Paused (FG)");
    }
    if GIVEN.load(Relaxed) == MODE_ON {
        Some("On")
    } else {
        Some("Waiting")
    }
}

/// Short human-readable status for the F1 menu notes.
pub(crate) fn status() -> Option<String> {
    if super::card::radeon().is_none() {
        return None;
    }
    if super::reflex::resting() {
        return Some("Anti-Lag 2: resting while XeLL is active".into());
    }
    if !wanted_raw() {
        return None;
    }
    if let Some(Err(why)) = API.get() {
        return Some(format!("Anti-Lag 2: unavailable ({why})"));
    }
    if GENERATES.load(Relaxed) && !pairing_allowed() {
        return Some("Anti-Lag 2: paused while frame generation is active".into());
    }
    match API.get() {
        Some(Ok(_)) if GIVEN.load(Relaxed) == MODE_ON => Some("Anti-Lag 2: active".into()),
        _ => Some("Anti-Lag 2: waiting for next game tick".into()),
    }
}

fn api(make: bool) -> Option<&'static Api> {
    let loaded = if make {
        API.get_or_init(|| {
            let made = super::card::get()
                .ok_or_else(|| "no renderer device".to_owned())
                .and_then(|card| create(&card.device));
            match &made {
                Ok(_) => tracing::info!("Anti-Lag 2: active (AMD Radeon driver extension)"),
                Err(why) => tracing::info!("Anti-Lag 2: requested but unavailable ({why}); falling back"),
            }
            made
        })
    } else {
        API.get()?
    };
    loaded.as_ref().ok()
}

fn create(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device) -> Result<Api, String> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows::core::s;
    type Create = unsafe extern "system" fn(
        outer: *mut c_void,
        riid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT;
    // SAFETY: queries already-loaded AMD D3D12 user-mode driver DLL.
    let module = unsafe { GetModuleHandleA(s!("amdxc64.dll")) }
        .map_err(|_| "amdxc64.dll not loaded".to_owned())?;
    // SAFETY: resolves documented AMD extension factory export.
    let proc = unsafe { GetProcAddress(module, s!("AmdExtD3DCreateInterface")) }
        .ok_or_else(|| "driver does not export AmdExtD3DCreateInterface".to_owned())?;
    // SAFETY: matches AMD Anti-Lag 2 SDK factory signature.
    let create_fn: Create = unsafe { std::mem::transmute(proc) };
    let mut out = std::ptr::null_mut();
    // SAFETY: host D3D12 device passed as outer IUnknown; out is stack storage.
    let hr = unsafe { create_fn(device.as_raw(), &IID_ANTI_LAG, &mut out) };
    if hr.is_err() || out.is_null() {
        return Err(format!("driver returned no IAmdExtAntiLagApi ({hr:?})"));
    }
    let api = Api(out);
    let hr = api.set_mode(MODE_OFF);
    if hr.is_err() {
        return Err(format!("driver refused Anti-Lag 2 initialization ({hr:?})"));
    }
    Ok(api)
}

/// Called at the start of a game tick, before the engine reads input.
pub(super) fn tick_start() {
    let want = wanted();
    if !want && GIVEN.load(Relaxed) != MODE_ON {
        return;
    }
    let generating = GENERATES.load(Relaxed);
    let paired = pairing_allowed();
    let mode = mode_for(want, generating, paired);
    {
        let _one = GIVING.lock().unwrap_or_else(PoisonError::into_inner);
        let given = GIVEN.load(Relaxed);
        let Some(api) = api(want) else {
            return;
        };
        if given != mode {
            let hr = api.set_mode(mode);
            if hr.is_err() {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| tracing::warn!(?hr, mode, "Anti-Lag 2: driver refused mode change (said once)"));
                return;
            }
            if mode == MODE_ON {
                tracing::info!(generating, paired, "Anti-Lag 2: on");
            } else if generating && !paired && want {
                tracing::info!("Anti-Lag 2: paused while frame generation is active (set DARNER_ANTILAG2_FG=1 to pair)");
            } else if given != NONE {
                tracing::info!("Anti-Lag 2: off");
            }
            GIVEN.store(mode, Relaxed);
        }
    }
    if mode != MODE_ON {
        return;
    }
    if let Some(api) = api(false) {
        let t0 = Instant::now();
        let hr = api.delay();
        let waited_us = t0.elapsed().as_micros() as u64;
        TICKS.fetch_add(1, Relaxed);
        TOTAL_US.fetch_add(waited_us, Relaxed);
        MAX_US.fetch_max(waited_us, Relaxed);
        if hr.is_err() {
            REFUSED.fetch_add(1, Relaxed);
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!(?hr, "Anti-Lag 2: driver refused tick delay (said once)"));
        }
    }
}

/// Signals end-of-frame rendering when paired with frame generation (`DARNER_ANTILAG2_FG=1`).
pub(super) fn end_of_frame() {
    if !pairing_allowed() || !GENERATES.load(Relaxed) || GIVEN.load(Relaxed) != MODE_ON || super::reflex::resting() {
        return;
    }
    if let Some(api) = api(false) {
        let hr = api.signal(SIGNAL_END_OF_FRAME);
        if hr.is_ok() {
            ENDS.fetch_add(1, Relaxed);
        } else {
            REFUSED.fetch_add(1, Relaxed);
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!(?hr, "Anti-Lag 2: driver refused end-of-frame signal (said once)"));
        }
    }
}

/// Periodic log summary (matches `reflex::line()`).
pub(super) fn line() -> Option<String> {
    if GIVEN.load(Relaxed) != MODE_ON {
        return None;
    }
    let [ticks, total_us, max_us, ends, refused] =
        [&TICKS, &TOTAL_US, &MAX_US, &ENDS, &REFUSED].map(|c| c.swap(0, Relaxed));
    if ticks == 0 && ends == 0 && refused == 0 {
        return None;
    }
    let avg_ms = total_us as f64 / ticks.max(1) as f64 / 1000.0;
    let max_ms = max_us as f64 / 1000.0;
    Some(format!(
        "Anti-Lag 2: {ticks} ticks, {avg_ms:.2} ms avg delay, {max_ms:.2} ms max; {ends} frame ends; {refused} refused"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antilag2_mode_yields_to_frame_generation_unless_paired() {
        assert_eq!(mode_for(true, false, false), MODE_ON);
        assert_eq!(mode_for(true, true, false), MODE_OFF);
        assert_eq!(mode_for(true, true, true), MODE_ON);
        assert_eq!(mode_for(false, false, true), MODE_OFF);
        assert_eq!(mode_for(false, true, true), MODE_OFF);
    }

    #[test]
    fn antilag2_structs_match_sdk_layout() {
        assert_eq!(size_of::<ApiDataV1>(), 32);
        assert_eq!(size_of::<ApiDataV2>(), 176);
        assert_eq!(std::mem::offset_of!(ApiDataV2, frame_index), 16);
    }
}
