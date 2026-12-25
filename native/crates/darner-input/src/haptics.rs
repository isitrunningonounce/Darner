//! DualSense haptics (`DARNER_DS_HAPTICS`, default on when a PlayStation
//! controller is detected; `0` disables): the PS5 build's haptic sounds,
//! played on the controller's actuators. Ported from lobomfz/VIctory-xmem#273
//! (`crates/victory-loader/src/haptics.rs`, f9b5585), Windows only.
//!
//! Sounds meant for the pad's actuators carry effect route 7, which both
//! builds' mixers send to the `PadHaptics` mix group. A mix group is one of
//! the title's software submixes: per channel, a buffer of 256 floats each
//! mixer frame (pointers at group+0x670, channel count at group+0x7d0). The
//! PS5 build hands that stereo submix to its pad's haptics port; the Xbox
//! build makes the same group but gives it no output (no sends, nothing at
//! group+0x7b0), so it reaches no speaker.
//!
//! A hook in front of the mixer's per-group output step (`0x144e59960`, run
//! on the title's mixer thread once per frame for each live group) copies
//! that group's two channels into a ring; a thread of ours plays the ring on
//! channels 3 and 4 (the actuators) of the controller's 4-channel USB audio
//! endpoint, "Speakers (DualSense Wireless Controller)", through WASAPI in
//! shared mode. Channel 2, the pad's speaker, has the phone and the police
//! radio ([`speaker`]); channel 1 stays silent. When the
//! group has nothing to play the title skips it, and the endpoint plays
//! silence.
//!
//! What the actuators get is not the mix as it is: [`felt`]. What else the
//! PS5 build does in another way for its pad, the haptics' level among it, is
//! done here too while such a pad plays them: [`ps5`].
//!
//! Gain: `DARNER_HAPTICS_GAIN_DB` and the F1 row, [`DEFAULT_GAIN_DB`] unless
//! changed. That one is the PS5's level as it is, and the others are as much
//! louder or quieter as they are from it. (The numbers are from when the mix
//! had the Xbox build's level, so that what a player chose stays that much
//! stronger or weaker. If the PS5's level is not to be had, they count as
//! they are.)

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

use crate::{playstation, speaker};

pub(super) mod felt;
pub(super) mod motors;
pub(super) mod ps5;

/// The mixer's per-group output step (title offset) and its first 17 bytes
/// (`push rsi; push rdi; push rbx; sub rsp, 0xa0; mov rsi, [rcx+0x7b0]`, all
/// position independent).
const OUTPUT_STEP: usize = 0x4e5_9960;
const OUTPUT_PROLOGUE: [u8; 17] = [
    0x56, 0x57, 0x53, 0x48, 0x81, 0xec, 0xa0, 0x00, 0x00, 0x00, 0x48, 0x8b, 0xb1, 0xb0, 0x07, 0x00,
    0x00,
];
/// The mix group manager (a pointer, title offset) and the `PadHaptics`
/// group's index (u16, a field of the audio engine object at 0x14aa31d00).
pub(super) const MANAGER: usize = 0xa92_4088;
const PAD_HAPTICS_ID: usize = 0xaa3_6944;
/// In the manager: group count (u32) and the groups (pointer).
pub(super) const GROUP_COUNT: usize = 0x14;
pub(super) const GROUPS: usize = 0x18;
pub(super) const GROUP_SIZE: usize = 0x820;
/// In a group: channel buffer pointers, channel count.
pub(super) const GROUP_BUFFERS: usize = 0x670;
pub(super) const GROUP_CHANNELS: usize = 0x7d0;

/// Samples per channel in a mixer frame.
pub(super) const FRAME: usize = 256;
/// The mixer's and the controller's rate.
const RATE: u32 = 48_000;
/// Ring capacity in stereo frames (~85 ms); older audio is dropped beyond it.
const RING: usize = 4096;
const DEFAULT_GAIN_DB: f32 = 8.0;

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);
static PLAYER_STARTED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static STOPPING: AtomicBool = AtomicBool::new(false);
/// The game's haptic sounds are not wanted; the hook and the player are there for the pad's speaker.
static SPEAKER_ALONE: AtomicBool = AtomicBool::new(false);
/// Linear gain, as f32 bits.
static GAIN: AtomicU32 = AtomicU32::new(0);
/// The game gives the haptics the PS5's level ([`ps5`]).
static PS5_LEVEL: AtomicBool = AtomicBool::new(false);
/// See [`carries`]: the connection's id and one more, or nought.
static CARRIER: AtomicU64 = AtomicU64::new(0);

/// Whether the pad of connection `id` plays the haptics now, so that the game's rumble is to be part of them ([`motors::ask`]) and its motors are not
/// to be told of it, which would silence them.
pub(super) fn carries(id: u64) -> bool {
    ACTIVE.load(Ordering::Relaxed) && CARRIER.load(Ordering::Acquire) == id + 1
}

/// The pad that plays them from now on.
fn carry(id: Option<u64>) {
    let now = id.map_or(0, |id| id + 1);
    if CARRIER.swap(now, Ordering::AcqRel) != now && ACTIVE.load(Ordering::Relaxed) {
        let how = if id.is_some() { "part of the haptics" } else { "the motors', which silence the haptics" };
        tracing::info!("haptics: the game's rumble is {how} from now on");
    }
}

/// Whether the haptics go to the pad that the player has in hand: the PS5's ways that go with them ([`ps5`]) are for such a pad alone.
fn playing() -> bool {
    let another = crate::pad::last_input() == Some(crate::pad::LastInput::Pad);
    ACTIVE.load(Ordering::Relaxed) && CARRIER.load(Ordering::Relaxed) != 0 && !another
}

/// Whether what is played on the pad's sound output is felt at the volume Windows has for it, in dB: from there down the motors keep the rumble.
fn is_felt(volume: f32) -> bool {
    volume >= -12.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HapticsSetting {
    Off,
    Auto,
    ForceOn,
}

fn parse_haptics_setting(raw: Option<&str>) -> HapticsSetting {
    let Some(val) = raw.map(str::trim) else {
        return HapticsSetting::Auto;
    };
    if val.is_empty() {
        return HapticsSetting::Auto;
    }
    if val == "0"
        || val.eq_ignore_ascii_case("off")
        || val.eq_ignore_ascii_case("false")
        || val.eq_ignore_ascii_case("no")
    {
        return HapticsSetting::Off;
    }
    if val == "1"
        || val.eq_ignore_ascii_case("on")
        || val.eq_ignore_ascii_case("true")
        || val.eq_ignore_ascii_case("yes")
    {
        return HapticsSetting::ForceOn;
    }
    HapticsSetting::Auto
}

/// Stereo frames from the mixer to the player.
struct Ring {
    data: Box<[[f32; 2]]>,
    start: usize,
    len: usize,
}

impl Ring {
    fn new(capacity: usize) -> Self {
        Self {
            data: vec![[0.0; 2]; capacity].into_boxed_slice(),
            start: 0,
            len: 0,
        }
    }

    fn push(&mut self, left: &[f32], right: &[f32]) {
        let cap = self.data.len();
        for (&l, &r) in left.iter().zip(right) {
            if self.len == cap {
                self.start = (self.start + 1) % cap;
                self.len -= 1;
            }
            self.data[(self.start + self.len) % cap] = [l, r];
            self.len += 1;
        }
    }

    /// Takes up to `out.len()` frames; returns how many.
    fn pop_into(&mut self, out: &mut [[f32; 2]]) -> usize {
        let n = out.len().min(self.len);
        let cap = self.data.len();
        for (i, o) in out[..n].iter_mut().enumerate() {
            *o = self.data[(self.start + i) % cap];
        }
        self.start = (self.start + n) % cap;
        self.len -= n;
        n
    }

    /// Drops the oldest frames beyond `max`, so latency stays bounded when
    /// the mixer runs a little faster than the controller.
    fn trim(&mut self, max: usize) {
        if self.len > max {
            let extra = self.len - max;
            self.start = (self.start + extra) % self.data.len();
            self.len = max;
        }
    }

    fn clear(&mut self) {
        self.start = 0;
        self.len = 0;
    }
}

static RING_STATE: Mutex<Option<Ring>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<Ring>> {
    RING_STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes `frames` (stereo, before gain) into `out`, an interleaved buffer of
/// `channels` channels, on channels 3 and 4; every other channel is zero.
fn interleave(frames: &[[f32; 2]], gain: f32, channels: usize, out: &mut [f32]) {
    out.fill(0.0);
    if channels < 4 {
        return;
    }
    for (frame, o) in frames.iter().zip(out.chunks_exact_mut(channels)) {
        o[2] = (frame[0] * gain).clamp(-1.0, 1.0);
        o[3] = (frame[1] * gain).clamp(-1.0, 1.0);
    }
}

/// The actuator gain's range in dB.
const GAIN_DB_RANGE: std::ops::RangeInclusive<f32> = -24.0..=24.0;

/// The linear actuator gain for `db`, clamped to [`GAIN_DB_RANGE`], on top of
/// the PS5's level (`ps5`) or of none; `None` for NaN or an infinity.
fn linear_gain(db: f32, ps5: bool) -> Option<f32> {
    let from = if ps5 { DEFAULT_GAIN_DB } else { 0.0 };
    db.is_finite().then(|| 10f32.powf((db.clamp(*GAIN_DB_RANGE.start(), *GAIN_DB_RANGE.end()) - from) / 20.0))
}

/// How strong the haptics are from now on, in dB: [`DEFAULT_GAIN_DB`] is the PS5's level.
pub fn set_gain_db(db: f32) {
    if let Some(gain) = linear_gain(db, PS5_LEVEL.load(Ordering::Relaxed)) {
        GAIN.store(gain.to_bits(), Ordering::Relaxed);
    }
}

/// The start gain from `DARNER_HAPTICS_GAIN_DB`'s text: [`DEFAULT_GAIN_DB`]
/// when it is unset or not a number, and clamped, so a
/// value such as `40` cannot turn every effect into a clipped full-strength
/// buzz.
fn gain_from_text(text: Option<&str>, ps5: bool) -> f32 {
    let db = text.and_then(|v| v.trim().parse::<f32>().ok()).filter(|db| db.is_finite());
    if let Some(db) = db.filter(|db| !GAIN_DB_RANGE.contains(db)) {
        tracing::warn!(db, "DARNER_HAPTICS_GAIN_DB is outside -24..+24 dB; clamped");
    }
    linear_gain(db.unwrap_or(DEFAULT_GAIN_DB), ps5).unwrap_or(1.0)
}

fn gain_from_env() -> f32 {
    gain_from_text(std::env::var("DARNER_HAPTICS_GAIN_DB").ok().as_deref(), PS5_LEVEL.load(Ordering::Relaxed))
}

/// The `PadHaptics` group, once the title has made it.
///
/// # Safety
/// The title's image is mapped at `base`.
unsafe fn pad_haptics_group(base: usize) -> Option<usize> {
    // SAFETY: globals of the mapped image; the manager and its groups are the
    // title's, alive while its mixer runs.
    unsafe {
        let manager = std::ptr::read_volatile((base + MANAGER) as *const usize);
        if manager == 0 {
            return None;
        }
        let id = std::ptr::read_volatile((base + PAD_HAPTICS_ID) as *const u16);
        let count = std::ptr::read_volatile((manager + GROUP_COUNT) as *const u32);
        let groups = std::ptr::read_volatile((manager + GROUPS) as *const usize);
        (id != 0xffff && u32::from(id) < count && groups != 0)
            .then(|| groups + usize::from(id) * GROUP_SIZE)
    }
}

/// In front of the mixer's per-group output step.
unsafe extern "system" fn output_step(group: usize) -> usize {
    let feedback = crate::Feedback::current();
    if feedback.enabled() && ACTIVE.load(Ordering::Relaxed) {
        let base = IMAGE.load(Ordering::Relaxed);
        // SAFETY: the title's group, on its mixer thread, after the frame's mix and effects.
        unsafe {
            if pad_haptics_group(base) == Some(group) {
                take(group, feedback);
            }
        }
    }
    if speaker::armed() {
        // SAFETY: as above, before any other group reads this one.
        unsafe {
            if speaker::is_pad(group) {
                speaker::take(group);
            } else if let Some(bus) = speaker::bus(IMAGE.load(Ordering::Relaxed), group) {
                speaker::take_bus(group, bus);
            }
        }
    }
    let original = TRAMPOLINE.load(Ordering::Relaxed);
    // SAFETY: our trampoline executes the displaced prologue and jumps back.
    unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(usize) -> usize>(original)(group) }
}

/// What came of the game's haptic sounds, for the log: a pad says nothing of what it plays, and it plays none while its motors turn.
#[derive(Default)]
struct Heard {
    frames: u32,
    /// Those with anything to feel, and those of them that came while a motor was to turn.
    felt: u32,
    under_motors: u32,
    peak: f32,
}

impl Heard {
    /// So many of the mixer's frames to a line: two minutes.
    const LINE: u32 = 120 * RATE / FRAME as u32;
    /// Quieter than this nothing is felt.
    const FELT: f32 = 0.005;

    /// What to say, when it is time.
    fn note(&mut self, left: &[f32], right: &[f32], motors: impl FnOnce() -> bool) -> Option<String> {
        let peak = left.iter().chain(right).fold(0.0f32, |most, v| most.max(v.abs()));
        self.frames += 1;
        if peak > Self::FELT {
            self.felt += 1;
            self.under_motors += u32::from(motors());
            self.peak = self.peak.max(peak);
        }
        if self.frames < Self::LINE && !(self.felt == 1 && peak > Self::FELT) {
            return None;
        }
        let said = format!(
            "haptics: of {} frames of the game's haptic sound {} had something to feel (loudest {:.3}), {} of those while the motors turned, which silences it",
            self.frames, self.felt, self.peak, self.under_motors
        );
        if self.frames >= Self::LINE {
            *self = Self::default();
        }
        Some(said)
    }
}

/// Copies the group's frame into the ring.
///
/// # Safety
/// `group` is the title's `PadHaptics` group, during its output step.
unsafe fn take(group: usize, feedback: crate::Feedback) {
    // SAFETY: fields of the title's group; its buffers hold FRAME floats each.
    unsafe {
        let channels = std::ptr::read_volatile((group + GROUP_CHANNELS) as *const u32) as usize;
        let buffers = (group + GROUP_BUFFERS) as *const *const f32;
        if channels == 0 {
            return;
        }
        let left = *buffers;
        let right = if channels >= 2 { *buffers.add(1) } else { left };
        if left.is_null() || right.is_null() {
            return;
        }
        let left = std::slice::from_raw_parts(left, FRAME);
        let right = std::slice::from_raw_parts(right, FRAME);
        if let Some(ring) = lock().as_mut()
            && feedback.allows()
        {
            ring.push(left, right);
        }
        static HEARD: Mutex<Option<Heard>> = Mutex::new(None);
        let mut heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
        let turning = || CARRIER.load(Ordering::Relaxed) == 0 && crate::rumble::wanted_speeds() != (0, 0);
        if let Some(said) = heard.get_or_insert_default().note(left, right, turning) {
            tracing::info!("{said}");
        }
    }
}

/// Starts the WASAPI player thread and enables ring capture once (at startup
/// when a PlayStation pad is present or `DARNER_DS_HAPTICS=1`, or later when a
/// PlayStation pad connects after launch).
fn start_player() {
    if STOPPING.load(Ordering::Acquire) || PLAYER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    *lock() = Some(Ring::new(RING));
    ACTIVE.store(!SPEAKER_ALONE.load(Ordering::Acquire), Ordering::Release);
    if let Err(e) = std::thread::Builder::new()
        .name("input: haptics".into())
        .spawn(player::run)
    {
        ACTIVE.store(false, Ordering::Release);
        PLAYER_STARTED.store(false, Ordering::Release);
        tracing::warn!(error = %e, "haptics: the player thread did not start");
        return;
    }
    tracing::info!(
        gain_db = format_args!(
            "{:.1}",
            20.0 * f32::from_bits(GAIN.load(Ordering::Relaxed)).log10()
        ),
        ps5_level = PS5_LEVEL.load(Ordering::Relaxed),
        "haptics: the PadHaptics submix goes to the DualSense's actuators (DARNER_DS_HAPTICS, DARNER_HAPTICS_GAIN_DB)"
    );
}

static WAKE_SEQ: Mutex<u64> = Mutex::new(0);
static WAKE: Condvar = Condvar::new();

fn wake_seq() -> u64 {
    *WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn wake_player() {
    let mut seq = WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *seq = seq.wrapping_add(1);
    WAKE.notify_all();
}

fn wait_for_retry(since_seq: u64, timeout: std::time::Duration) {
    let guard = WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _ = WAKE.wait_timeout_while(guard, timeout, |seq| {
        *seq == since_seq && !STOPPING.load(Ordering::Acquire)
    });
}

/// Called by [`playstation`] when a PlayStation pad connects after
/// launch so USB PadHaptics starts automatically even if the pad was asleep or
/// unplugged at startup, and wakes an already-running player thread immediately
/// on USB replug instead of waiting out the 3-second retry sleep.
pub(super) fn on_playstation_connected() {
    if HOOKED.load(Ordering::Acquire) && !STOPPING.load(Ordering::Acquire) {
        start_player();
        wake_player();
    }
}

/// Drop mixed audio without tearing down the controller or overriding the
/// user's choice of haptics backend.
pub(super) fn clear_pending() {
    if let Some(ring) = lock().as_mut() {
        ring.clear();
    }
}

/// Stops ring capture and signals the WASAPI player thread to stop on exit.
/// Safe and idempotent when called repeatedly or when haptics was never started.
pub(super) fn stop() {
    STOPPING.store(true, Ordering::Release);
    ACTIVE.store(false, Ordering::Release);
    clear_pending();
    wake_player();
}

#[cfg(test)]
pub(super) fn player_started_for_test() -> bool {
    PLAYER_STARTED.load(Ordering::Acquire)
}

/// As if a pad of ours played the haptics, or none did.
#[cfg(test)]
pub(super) fn plays_for_test(on: bool) {
    ACTIVE.store(on, Ordering::Release);
    carry(on.then_some(0));
}

#[cfg(test)]
pub(super) fn reset_for_test() {
    STOPPING.store(false, Ordering::Release);
    ACTIVE.store(false, Ordering::Release);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HookDisabledBy {
    Haptics,
    DualSense,
}

// Only Auto consults the HID setting. Explicit haptics can use USB audio
// independently of HID.
fn hook_disabled_by(
    setting: HapticsSetting,
    mode: impl FnOnce() -> playstation::Mode,
) -> Option<HookDisabledBy> {
    match setting {
        HapticsSetting::Off => Some(HookDisabledBy::Haptics),
        HapticsSetting::Auto if mode() == playstation::Mode::Off => {
            Some(HookDisabledBy::DualSense)
        }
        HapticsSetting::Auto | HapticsSetting::ForceOn => None,
    }
}

/// Puts the hook in front of the mixer's output step and starts the player
/// when enabled (on by default when a PlayStation controller is detected or
/// connects later; `DARNER_DS_HAPTICS=0` disables it).
///
/// # Safety
/// `base` is where the title's image of `size` bytes is mapped, and nothing of it runs yet.
pub(super) unsafe fn install(base: usize, size: usize) {
    let setting = parse_haptics_setting(std::env::var("DARNER_DS_HAPTICS").ok().as_deref());
    match hook_disabled_by(setting, playstation::mode) {
        Some(HookDisabledBy::Haptics) if playstation::mode() == playstation::Mode::Off => return,
        Some(HookDisabledBy::Haptics) => {
            tracing::debug!("haptics: disabled by DARNER_DS_HAPTICS=0");
            SPEAKER_ALONE.store(true, Ordering::Release);
        }
        Some(HookDisabledBy::DualSense) => {
            tracing::debug!("haptics: skipped because DARNER_DUALSENSE=0");
            return;
        }
        None => {}
    }
    IMAGE.store(base, Ordering::Relaxed);
    let ours: unsafe extern "system" fn(usize) -> usize = output_step;
    // SAFETY: whole instructions of a function in mapped code, none relative; the hook has its signature.
    let placed = unsafe { darner_loader::detour(base + OUTPUT_STEP, &OUTPUT_PROLOGUE, &[], ours as usize, &TRAMPOLINE) };
    if let Err(error) = placed {
        tracing::warn!(%error, "haptics: none, the mixer's output step is not as expected");
        return;
    }
    if !SPEAKER_ALONE.load(Ordering::Acquire) {
        // SAFETY: the caller's. Every place is compared before any is changed.
        match unsafe { ps5::install(base, size) } {
            Ok(()) => PS5_LEVEL.store(true, Ordering::Relaxed),
            Err(error) => tracing::warn!(%error, "haptics: as the Xbox's program has them"),
        }
    }
    GAIN.store(gain_from_env().to_bits(), Ordering::Relaxed);
    // SAFETY: as above.
    if let Err(error) = unsafe { speaker::install(base, size) } {
        tracing::warn!(%error, "controller speaker: none; its sounds stay on the main output");
    }
    HOOKED.store(true, Ordering::Release);
    if setting == HapticsSetting::ForceOn || playstation::present() {
        start_player();
    } else {
        tracing::info!(
            "haptics: mixer hook ready in standby (will start automatically when a PlayStation pad connects; DARNER_DS_HAPTICS=0 disables)"
        );
    }
}

/// A sound's way to the pad, the haptics' or the speaker's: it starts once
/// this much of it is there (the mixer comes in bursts of [`FRAME`]), or its
/// first part has waited as long, and ends after [`Voice::QUIET`] with
/// nothing from it.
#[derive(Default)]
struct Voice {
    playing: bool,
    waiting: Option<std::time::Instant>,
    quiet: usize,
}

impl Voice {
    const START: usize = 768;
    /// 50 ms.
    const QUIET: usize = 2400;

    /// Whether to take its frames now, with `queued` of them waiting.
    fn ready(&mut self, queued: usize) -> bool {
        self.ready_from(queued, Self::START)
    }

    /// The same for who needs `start` of them to begin with.
    fn ready_from(&mut self, queued: usize, start: usize) -> bool {
        if self.playing {
            return true;
        }
        if queued == 0 {
            self.waiting = None;
            return false;
        }
        let since = *self.waiting.get_or_insert_with(std::time::Instant::now);
        if queued < start && since.elapsed() < std::time::Duration::from_secs(start as u64) / RATE {
            return false;
        }
        *self = Self { playing: true, ..Self::default() };
        true
    }

    /// After `n` frames went out, `real` of them its own.
    fn played(&mut self, n: usize, real: usize) {
        self.quiet = if real > 0 { 0 } else { self.quiet + n };
        self.playing = self.quiet < Self::QUIET;
    }
}

/// The oldest frames of a sound to drop when `queued` and the endpoint's
/// `padding` pass 60 ms (the mixer's clock is ahead of the pad's).
fn excess(queued: usize, padding: u32) -> usize {
    let total = queued + padding as usize;
    if total > 2880 { (total - Voice::START).min(queued) } else { 0 }
}

/// Plays the ring on the controller's audio endpoint.
mod player {
    use super::felt::Band;
    use super::{GAIN, RATE, STOPPING, Voice, excess, interleave, lock};
    use crate::endpoint::{Container, container};
    use crate::{Feedback, speaker};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE, IAudioClient, IAudioRenderClient, IMMDevice,
        IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        STGM_READ,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::core::GUID;

    /// `PKEY_Device_FriendlyName`.
    const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    /// Buffer asked of WASAPI and how full we keep it (100 ns units / frames).
    const BUFFER_HNS: i64 = 400_000;
    const TARGET_FRAMES: u32 = RATE / 1000 * 25;
    /// While anything plays, the endpoint is kept above this (3 ms) with silence, by so much more.
    const LOW: u32 = 144;
    const TOP_UP: u32 = 96;
    /// Motors alone, and a haptic sound's end, keep this much ahead: more than Windows takes at once (10 ms). With haptic sound coming in, that does.
    const ALONE: u32 = RATE / 1000 * 15;
    const COMING: Duration = Duration::from_millis(20);
    /// `WAVE_FORMAT_IEEE_FLOAT` and `WAVE_FORMAT_EXTENSIBLE`.
    const FLOAT_TAG: u16 = 3;
    const EXTENSIBLE_TAG: u16 = 0xfffe;
    /// `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`.
    const FLOAT_SUBTYPE: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

    pub fn run() {
        // SAFETY: COM on this thread of ours.
        if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
            tracing::warn!(error = %e, "haptics: no COM; not played");
            return;
        }
        let mut announced = false;
        while !STOPPING.load(Ordering::Acquire) {
            let before_probe = super::wake_seq();
            // SAFETY: COM calls with parameters built here.
            match unsafe { find() } {
                Ok(Some((device, name))) => {
                    announced = false;
                    // SAFETY: as above.
                    let played = unsafe { play(&device, &name, container(&device)) };
                    super::carry(None);
                    speaker::route(None);
                    if let Err(e) = played
                        && !STOPPING.load(Ordering::Acquire)
                    {
                        tracing::warn!(error = %e, "haptics: playback stopped; looking for the controller again");
                    }
                }
                Ok(None) if crate::playstation::bluetooth_haptics_pad().is_some() => {
                    announced = false;
                    super::bluetooth::play();
                    super::carry(None);
                    speaker::route(None);
                }
                Ok(None) if !announced => {
                    tracing::warn!(
                        "haptics: no DualSense to play on (no 4-channel USB audio endpoint, no DualSense over Bluetooth); looking again every few seconds"
                    );
                    announced = true;
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "haptics: could not list audio endpoints"),
            }
            if let Some(ring) = lock().as_mut() {
                ring.clear();
            }
            if STOPPING.load(Ordering::Acquire) {
                break;
            }
            super::wait_for_retry(before_probe, Duration::from_secs(3));
        }
    }

    /// Whether an endpoint name is the controller's.
    pub(super) fn is_dualsense(name: &str) -> bool {
        name.contains("DualSense") || name.contains("Wireless Controller")
    }

    /// Picks the first matching DualSense candidate whose probed channel count
    /// is 4, skipping non-DualSense endpoints and any candidate whose probe
    /// fails (e.g. a stale or asleep Bluetooth "Wireless Controller" endpoint).
    pub(super) fn select_endpoint<D, E, I, F>(candidates: I, mut probe_channels: F) -> Option<(D, String)>
    where
        I: IntoIterator<Item = (D, String)>,
        F: FnMut(&D, &str) -> Result<u16, E>,
        E: std::fmt::Display,
    {
        for (device, name) in candidates {
            if !is_dualsense(&name) {
                continue;
            }
            match probe_channels(&device, &name) {
                Ok(4) => return Some((device, name)),
                Ok(channels) => {
                    tracing::debug!(name, channels, "haptics: skipping non-4-channel controller endpoint");
                }
                Err(error) => {
                    tracing::debug!(name, %error, "haptics: skipping unavailable controller endpoint");
                }
            }
        }
        None
    }

    /// The controller's endpoint: a render endpoint by its name, with 4 channels.
    unsafe fn find() -> windows::core::Result<Option<(IMMDevice, String)>> {
        // SAFETY: COM calls with parameters built here; the property and the
        // mix format are read, then freed.
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let count = list.GetCount()?;
            let mut candidates = Vec::with_capacity(count as usize);
            for i in 0..count {
                let Ok(device) = list.Item(i) else {
                    continue;
                };
                let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
                    continue;
                };
                let Ok(mut value) = store.GetValue(&FRIENDLY_NAME) else {
                    continue;
                };
                let inner = &value.Anonymous.Anonymous;
                let name = if inner.vt == VT_LPWSTR && !inner.Anonymous.pwszVal.is_null() {
                    inner.Anonymous.pwszVal.to_string().unwrap_or_default()
                } else {
                    String::new()
                };
                let _ = PropVariantClear(&mut value);
                candidates.push((device, name));
            }
            Ok(select_endpoint(candidates, |device, _| {
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let format = client.GetMixFormat()?;
                if format.is_null() {
                    return Ok(0);
                }
                let channels = (*format).nChannels;
                CoTaskMemFree(Some(format as *const _));
                Ok::<u16, windows::core::Error>(channels)
            }))
        }
    }

    /// The volume Windows has for the actuators' channels of the output, in dB; nothing it says: full.
    unsafe fn volume(of: Option<&IAudioEndpointVolume>) -> f32 {
        let read = |of: &IAudioEndpointVolume| {
            // SAFETY: plain queries of a live interface.
            unsafe {
                if of.GetMute()?.as_bool() {
                    return Ok(f32::NEG_INFINITY);
                }
                Ok::<f32, windows::core::Error>(of.GetChannelVolumeLevel(2)?.min(of.GetChannelVolumeLevel(3)?))
            }
        };
        of.and_then(|of| read(of).ok()).unwrap_or(0.0)
    }

    unsafe fn play(device: &IMMDevice, name: &str, container: Option<Container>) -> windows::core::Result<()> {
        // SAFETY: COM calls with parameters built here; the render buffer is
        // written only between `GetBuffer` and `ReleaseBuffer`.
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            if format.is_null() {
                tracing::warn!(name, "haptics: controller returned null mix format; retrying");
                return Ok(());
            }
            let f = *format;
            let float = f.wFormatTag == FLOAT_TAG
                || (f.wFormatTag == EXTENSIBLE_TAG && f.cbSize >= 22 && {
                    // WAVEFORMATEXTENSIBLE: SubFormat after the 18-byte header and 6 more bytes.
                    let sub = (format as *const u8)
                        .add(24)
                        .cast::<GUID>()
                        .read_unaligned();
                    sub == FLOAT_SUBTYPE
                });
            let channels = usize::from(f.nChannels);
            let rate = f.nSamplesPerSec;
            let bits = f.wBitsPerSample;
            let result =
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, BUFFER_HNS, 0, format, None);
            CoTaskMemFree(Some(format as *const _));
            result?;
            if !(float && bits == 32 || !float && bits == 16) {
                tracing::warn!(
                    bits,
                    float,
                    "haptics: the controller's mix format is not 32-bit float or 16-bit; not played"
                );
                return Ok(());
            }
            if rate != RATE {
                tracing::warn!(
                    rate,
                    "haptics: the controller's rate is not 48 kHz; haptics will play off pitch"
                );
            }
            let size = client.GetBufferSize()?;
            let render: IAudioRenderClient = client.GetService()?;
            client.Start()?;
            let mut runs = true;
            let mut applied = Feedback::default();
            let (mut haptic, mut voice) = (Voice::default(), Voice::default());
            let mut band = Band::new();
            let (mut came, mut looked) = (None::<Instant>, Instant::now());
            let endpoint: Option<IAudioEndpointVolume> = device.Activate(CLSCTX_ALL, None).ok();
            let mut loud = volume(endpoint.as_ref());
            tracing::info!(
                name,
                channels,
                rate,
                bits,
                buffer = size,
                speaker = container.is_some(),
                volume_db = loud,
                "haptics: playing on the controller's channels 3 and 4, its speaker on channel 2"
            );
            let target = TARGET_FRAMES.min(size);
            let mut frames = vec![[0f32; 2]; size as usize];
            let mut spoken = vec![0f32; size as usize];
            let mut mixed = vec![0f32; size as usize * channels];
            while !STOPPING.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(3));
                if STOPPING.load(Ordering::Acquire) {
                    break;
                }
                // Each time: the pad's reader, or the title's group, may come after its output.
                let owner = container.and_then(speaker::usb_owner);
                speaker::route(owner);
                if looked.elapsed() > Duration::from_secs(1) {
                    looked = Instant::now();
                    let now = volume(endpoint.as_ref());
                    if super::is_felt(now) != super::is_felt(loud) {
                        tracing::info!(volume_db = now, "haptics: Windows' volume for the controller's sound output was changed");
                    }
                    loud = now;
                }
                super::carry(owner.filter(|_| super::is_felt(loud)));
                speaker::tell_first_sounds();
                // Reset the dedicated controller stream to discard samples
                // already submitted to WASAPI, including a fast mute/unmute.
                // The speaker is not the vibration's: it plays on while that is off.
                let now = Feedback::current();
                let wanted = now.enabled() || speaker::armed();
                if now != applied || wanted != runs {
                    if runs {
                        client.Stop()?;
                        client.Reset()?;
                        (haptic, band) = (Voice::default(), Band::new());
                    }
                    if wanted {
                        client.Start()?;
                    }
                    (applied, runs) = (now, wanted);
                }
                if !runs {
                    continue;
                }
                let padding = client.GetCurrentPadding()?;
                let voiced = if voice.ready(speaker::queued()) {
                    speaker::drop_oldest(excess(speaker::queued(), padding));
                    speaker::queued()
                } else {
                    0
                };
                if padding >= target {
                    continue;
                }
                let room = (target - padding) as usize;
                let (want, got) = {
                    let mut guard = lock();
                    let Some(ring) = guard.as_mut() else {
                        return Ok(());
                    };
                    let felt = if haptic.ready(ring.len) {
                        ring.trim(ring.len - excess(ring.len, padding));
                        ring.len
                    } else {
                        0
                    };
                    let feels = haptic.playing || band.rumbling();
                    // Both together, as far as both are there; between a word and the next
                    // a little silence, so that the endpoint does not run dry, and what the
                    // haptics' filter still has is played out.
                    let want = match speaker::together(felt, voiced).min(room) {
                        0 if feels && padding < ALONE && came.is_none_or(|at| at.elapsed() > COMING) => ((ALONE - padding) as usize).min(room),
                        0 if (voice.playing || feels) && padding < LOW => ((LOW + TOP_UP - padding) as usize).min(room),
                        n => n,
                    };
                    (want, if haptic.playing { ring.pop_into(&mut frames[..want]) } else { 0 })
                };
                if got > 0 {
                    came = Some(Instant::now());
                }
                frames[got..want].fill([0.0; 2]);
                let said = if voice.playing && want > 0 {
                    let said = speaker::drain_into(&mut spoken[..want]);
                    voice.played(want, said);
                    said
                } else {
                    0
                };
                // Nothing to play: let the endpoint run dry (it plays silence)
                // rather than add latency ahead of the next haptic sound.
                if want > 0 {
                    let data = render.GetBuffer(want as u32)?;
                    let gain = if applied.allows() { f32::from_bits(GAIN.load(Ordering::Relaxed)) * crate::vibration::haptics_scale() } else { 0.0 };
                    let out = &mut mixed[..want * channels];
                    if haptic.playing || band.rumbling() {
                        band.play(&mut frames[..want], gain);
                        if haptic.playing {
                            haptic.played(want, got);
                        }
                        if !haptic.playing && !band.rumbling() {
                            band = Band::new();
                        }
                    }
                    interleave(&frames[..want], 1.0, channels, out);
                    speaker::interleave(&spoken[..said], channels, out);
                    if float {
                        std::ptr::copy_nonoverlapping(out.as_ptr(), data.cast::<f32>(), out.len());
                    } else {
                        let data = std::slice::from_raw_parts_mut(data.cast::<i16>(), out.len());
                        for (d, &s) in data.iter_mut().zip(out.iter()) {
                            *d = (s * 32767.0) as i16;
                        }
                    }
                    render.ReleaseBuffer(want as u32, 0)?;
                }
            }
            let _ = client.Stop();
            Ok(())
        }
    }
}

/// The haptics of a DualSense over Bluetooth, which has no audio endpoint there: the
/// actuators take 3 kHz stereo 8-bit audio in output reports (`playstation::bt_haptics_report`,
/// 32 frames each), so of what they would get on the cable ([`felt`]) every sixteenth frame is
/// sent, as the pad takes them there, one report each 10.67 ms on a handle of our own. `DARNER_BT_HAPTICS_FORMAT=u8` sends the
/// samples unsigned (offset 128) in place of signed.
mod bluetooth {
    use super::felt::{Band, DOWN};
    use super::{FRAME, GAIN, STOPPING, Voice, lock};
    use crate::playstation::{
        BT_HAPTICS_PCM, BT_OPUS, bluetooth_haptics_pad, bt_haptics_report, bt_speaker_report, close_writer, open_writer, write_report,
    };
    use crate::{Feedback, speaker};
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    /// Frames in a report.
    const FRAMES: usize = BT_HAPTICS_PCM / 2;
    /// A report's length in time: 32 frames at 3 kHz.
    const PERIOD: Duration = Duration::from_nanos(1_000_000_000 * FRAMES as u64 / 3000);

    /// The report's samples from [`BLOCK`] filtered frames: the last of each [`DOWN`], in 8 bits, left then right.
    pub(super) fn samples(frames: &[[f32; 2]], unsigned: bool) -> [u8; BT_HAPTICS_PCM] {
        let mut out = [0u8; BT_HAPTICS_PCM];
        for (both, taken) in out.chunks_exact_mut(2).zip(frames.chunks_exact(DOWN)) {
            for (out, x) in both.iter_mut().zip(taken[DOWN - 1]) {
                let v = (x * 127.0).round().clamp(-127.0, 127.0) as i8;
                *out = if unsigned { (i16::from(v) + 128) as u8 } else { v as u8 };
            }
        }
        out
    }

    /// An Opus frame's samples. The pad plays one with each report's worth of haptics
    /// ([`BLOCK`] mixer frames), so each holds that many of ours.
    const OPUS_FRAME: usize = 480;
    const BLOCK: usize = FRAMES * DOWN;
    /// The speaker's buffer in the pad: the usual one, a deeper one for a link that
    /// stalls, and after that no speaker there.
    const BUFFERS: [u8; 2] = [0x3C, 0x50];
    /// Reports with silence after the last sound (2 s), so that a pause in speech does
    /// not change the kind of report.
    const TAIL: u32 = 95;
    /// So many late or failed reports within ten seconds, and the link has a step less.
    const MOST_TROUBLE: u32 = 6;

    /// The speaker's encoder.
    pub(super) struct Encoder(opus_pure::OpusEncoder);

    impl Encoder {
        pub(super) fn new() -> Option<Self> {
            let mut encoder = opus_pure::OpusEncoder::new(48_000, 2, opus_pure::Application::RestrictedLowDelay).ok()?;
            encoder.bitrate_bps = (BT_OPUS * 8 * 100) as i32;
            encoder.rate_control = opus_pure::RateControl::Cbr;
            encoder.complexity = 5;
            Some(Self(encoder))
        }

        /// [`BLOCK`] samples as a frame, squeezed between neighbours.
        pub(super) fn encode(&mut self, samples: &[f32]) -> Option<[u8; BT_OPUS]> {
            let mut pcm = [0.0f32; OPUS_FRAME * 2];
            for (i, both) in pcm.chunks_exact_mut(2).enumerate() {
                let (whole, part) = (i * BLOCK / OPUS_FRAME, (i * BLOCK % OPUS_FRAME) as f32 / OPUS_FRAME as f32);
                let (a, b) = (samples[whole], samples[(whole + 1).min(BLOCK - 1)]);
                both.fill(a + (b - a) * part);
            }
            let mut out = [0; BT_OPUS];
            matches!(self.0.encode(&pcm, OPUS_FRAME, &mut out), Ok(BT_OPUS)).then_some(out)
        }
    }

    /// How far down [`BUFFERS`] a connection is.
    static STEP: Mutex<(Option<u64>, usize)> = Mutex::new((None, 0));

    fn step(id: u64, down: bool) -> usize {
        let mut step = STEP.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if step.0 != Some(id) {
            *step = (Some(id), 0);
        }
        step.1 += usize::from(down);
        step.1
    }

    /// Sends the haptics and the speaker's sounds to the DualSense over Bluetooth until it goes away, a write
    /// fails or haptics stop.
    pub(super) fn play() {
        let Some((id, path)) = bluetooth_haptics_pad() else { return };
        let Some(writer) = open_writer(&path) else {
            tracing::warn!("haptics: the DualSense over Bluetooth could not be opened for its haptics");
            std::thread::sleep(Duration::from_secs(3));
            return;
        };
        let unsigned = std::env::var("DARNER_BT_HAPTICS_FORMAT").is_ok_and(|v| v.trim().eq_ignore_ascii_case("u8"));
        tracing::info!(format = if unsigned { "u8" } else { "s8" }, "haptics: playing on the DualSense over Bluetooth (3 kHz in its output reports)");
        let mut frames = vec![[0f32; 2]; 2 * BLOCK];
        let mut spoken = [0f32; 2 * BLOCK];
        let mut encoder = Encoder::new();
        let (mut haptic, mut band) = (Voice::default(), Band::new());
        // Reports left with the speaker in them, and since when a sound waits.
        let (mut heard, mut since) = (0u32, None::<Instant>);
        let (mut trouble, mut window) = (0u32, Instant::now());
        let mut counter = 0u8;
        let mut next = Instant::now();
        let mut sent = 0u64;
        while !STOPPING.load(Ordering::Acquire) && bluetooth_haptics_pad().is_some_and(|(open, _)| open == id) {
            let buffer = BUFFERS.get(step(id, false)).copied().filter(|_| encoder.is_some());
            speaker::route(buffer.map(|_| id));
            super::carry(Some(id));
            speaker::tell_first_sounds();
            let queued = speaker::queued();
            if heard == 0 {
                // It begins with enough there for its first report, or once no more comes.
                let waits = |at: Instant| at.elapsed() >= Duration::from_millis(32);
                if queued == 0 || speaker::silent(1e-4) {
                    speaker::drop_oldest(queued);
                    since = None;
                } else if queued >= 2 * BLOCK + 256 || waits(*since.get_or_insert_with(Instant::now)) {
                    (heard, since) = (TAIL, None);
                }
            }
            let voice = buffer.filter(|_| heard > 0);
            let blocks = if voice.is_some() { 2 } else { 1 };
            frames.iter_mut().for_each(|f| *f = [0.0; 2]);
            // (The game's own slider at nought: the pad gets silence, and what waited is not played later.)
            if !Feedback::current().enabled() {
                super::clear_pending();
            }
            // It begins with more there than a report takes, for the mixer comes in bursts: no hole inside a sound.
            let need = blocks * BLOCK;
            let enough = need + 2 * FRAME;
            let got = match lock().as_mut() {
                Some(ring) if haptic.ready_from(ring.len, enough) => {
                    // The mixer's clock is ahead of the pad's: the oldest go.
                    if ring.len > need + 1536 {
                        ring.trim(enough);
                    }
                    ring.pop_into(&mut frames[..need])
                }
                _ => 0,
            };
            if haptic.playing || band.rumbling() {
                // VIBRATION (F1): the grips' strength, none with Game rumble off.
                let gain = f32::from_bits(GAIN.load(Ordering::Relaxed)) * crate::vibration::haptics_scale();
                band.play(&mut frames[..need], gain);
                if haptic.playing {
                    haptic.played(need, got);
                }
                if !haptic.playing && !band.rumbling() {
                    band = Band::new();
                }
            }
            let felt = |n: usize| samples(&frames[n * BLOCK..(n + 1) * BLOCK], unsigned);
            let went = if let Some(buffer) = voice {
                // More than a little ahead of the pad: the oldest go.
                if queued > 2 * BLOCK + 1536 {
                    speaker::drop_oldest(queued - 2 * BLOCK - 256);
                }
                speaker::drain_into(&mut spoken);
                heard = if spoken.iter().any(|s| s.abs() > 1e-4) { TAIL } else { heard - 1 };
                let encoded = encoder.as_mut().and_then(|e| Some([e.encode(&spoken[..BLOCK])?, e.encode(&spoken[BLOCK..])?]));
                let Some(opus) = encoded else {
                    tracing::warn!("controller speaker: a sound could not be packed for Bluetooth; it stays on the main output");
                    encoder = None;
                    heard = 0;
                    continue;
                };
                write_report(writer, &bt_speaker_report(counter, &[felt(0), felt(1)], &opus, buffer))
            } else {
                write_report(writer, &bt_haptics_report(counter, &felt(0)))
            };
            if !went && voice.is_none() {
                tracing::warn!(sent, "haptics: a report to the DualSense over Bluetooth did not go out; looking for the controller again");
                break;
            }
            sent += 1;
            counter = counter.wrapping_add(1);
            next += PERIOD * blocks as u32;
            let now = Instant::now();
            let mut late = false;
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > Duration::from_millis(100) {
                // Far behind (the machine was busy): start the clock again.
                next = now;
                late = true;
            }
            if voice.is_some() {
                trouble += u32::from(late || !went);
                if trouble >= MOST_TROUBLE {
                    let step = step(id, true);
                    tracing::info!(speaker = step < BUFFERS.len(), "controller speaker: this Bluetooth link struggles with it; a step down");
                    (trouble, heard) = (0, 0);
                }
            }
            if window.elapsed() >= Duration::from_secs(10) {
                (trouble, window) = (0, Instant::now());
            }
        }
        close_writer(writer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rumble_goes_with_the_haptics_of_the_pad_that_plays_them_alone() {
        if !crate::alone(concat!(module_path!(), "::the_rumble_goes_with_the_haptics_of_the_pad_that_plays_them_alone"), &[]) {
            return;
        }
        ACTIVE.store(true, Ordering::Release);
        assert!(!carries(0) && !carries(4));
        carry(Some(0));
        assert!(carries(0) && !carries(4));
        // (With the haptics switched off the thread plays for the pad's speaker alone.)
        ACTIVE.store(false, Ordering::Release);
        assert!(!carries(0));
        ACTIVE.store(true, Ordering::Release);
        carry(None);
        assert!(!carries(0));
        assert!(is_felt(0.0) && is_felt(-6.0) && !is_felt(-20.0) && !is_felt(f32::NEG_INFINITY));
    }

    #[test]
    fn bluetooth_takes_every_sixteenth_frame_in_eight_bits() {
        let mut frames = vec![[0.0f32; 2]; 512];
        (frames[15], frames[16], frames[31]) = ([0.5, -1.0], [0.25, 0.25], [2.0, 0.0]);
        let s = super::bluetooth::samples(&frames, false);
        assert_eq!(s[..4], [64, (-127i8) as u8, 127, 0]);
        assert!(s[4..].iter().all(|&b| b == 0));
        let u = super::bluetooth::samples(&frames, true);
        assert_eq!(u[..4], [192, 1, 255, 128]);
        assert_eq!(u[4], 128);
    }

    #[test]
    fn a_voice_comes_back_out_of_its_bluetooth_frames() {
        const BLOCK: usize = 512;
        let tone = |n: usize| (n as f32 * 1000.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5;
        let mut encoder = super::bluetooth::Encoder::new().unwrap();
        let mut decoder = opus_pure::OpusDecoder::new(48_000, 2).unwrap();
        let mut out = Vec::new();
        for block in 0..50 {
            let samples: Vec<f32> = (0..BLOCK).map(|i| tone(block * BLOCK + i)).collect();
            let mut pcm = vec![0f32; 960];
            assert_eq!(decoder.decode(&encoder.encode(&samples).unwrap(), 480, &mut pcm).unwrap(), 480);
            out.extend(pcm.chunks_exact(2).map(|f| f[1]));
        }
        // 512 of ours in the time of 480: 1 kHz is 1066.7 Hz there. Past the start.
        let settled = &out[4800..];
        let (mut s, mut c) = (0f64, 0f64);
        for (i, &x) in settled.iter().enumerate() {
            let a = i as f64 * (16_000.0 / 15.0) * std::f64::consts::TAU / 48_000.0;
            (s, c) = (s + f64::from(x) * a.sin(), c + f64::from(x) * a.cos());
        }
        let level = 2.0 * s.hypot(c) / settled.len() as f64;
        assert!((0.47..0.53).contains(&level), "{level}");
    }

    #[test]
    fn the_speaker_starts_with_enough_and_ends_after_silence() {
        let mut voice = Voice::default();
        assert!(!voice.ready(0) && !voice.ready(256) && voice.ready(768));
        assert!(voice.ready_from(0, 1536), "once it plays, however little there is");
        // One too short to reach that has waited as long as the rest would take to come.
        let mut short = Voice::default();
        assert!(!short.ready_from(1024, 1536));
        std::thread::sleep(std::time::Duration::from_millis(33));
        assert!(short.ready_from(1024, 1536));
        voice.played(1000, 0);
        voice.played(1000, 5);
        voice.played(2399, 0);
        assert!(voice.playing);
        voice.played(1, 0);
        assert!(!voice.playing);
        assert_eq!((excess(2000, 880), excess(2001, 880), excess(3000, 0)), (0, 2001, 2232));
    }

    #[test]
    fn title_slider_mutes_all_feedback_and_discards_pending_data() {
        use crate::Feedback;
        use crate::feedback::set_strength as apply;

        // The settings, the audio ring and the triggers' gate are the process's. This opens no pad.
        if !crate::alone(concat!(module_path!(), "::title_slider_mutes_all_feedback_and_discards_pending_data"), &[("DARNER_DS_TRIGGERS", &"1")]) {
            return;
        }

        apply(10);
        let original = Feedback::current();
        let motors = original.motors(10, 20);
        assert_eq!(motors.speeds(), (10, 20));
        let mut ring = Ring::new(8);
        ring.push(&[1.0], &[1.0]);
        *lock() = Some(ring);
        let active = playstation::Triggers { left: [0x21; 11], right: [0; 11] };
        playstation::keep(original, active);
        assert_eq!(playstation::triggers(), active);

        apply(0);
        assert_eq!(motors.speeds(), (0, 0));
        assert_eq!(lock().as_ref().unwrap().len, 0);
        assert_eq!(playstation::triggers(), playstation::Triggers::default());
        playstation::keep(Feedback::current(), active);
        apply(1);
        // A late event from before the mute must also stay silent.
        playstation::keep(original, active);
        assert_eq!(playstation::triggers(), playstation::Triggers::default());
        assert_eq!(motors.speeds(), (0, 0));
        let resumed = Feedback::current();
        assert_eq!(resumed.motors(10, 20).speeds(), (10, 20));
        playstation::keep(resumed, active);
        assert_eq!(playstation::triggers(), active);
    }

    #[test]
    fn the_log_says_once_that_there_is_something_to_feel_and_then_every_two_minutes() {
        let (mut heard, quiet, loud) = (super::Heard::default(), [0.0f32; 4], [0.0, -0.5, 0.25, 0.0]);
        assert_eq!(heard.note(&quiet, &quiet, || true), None);
        assert!(heard.note(&quiet, &loud, || true).unwrap().contains("of 2 frames of the game's haptic sound 1 had something to feel (loudest 0.500), 1 of those"));
        assert_eq!(heard.note(&loud, &loud, || false), None);
        let lines: Vec<_> = (0..super::Heard::LINE).filter_map(|_| heard.note(&quiet, &quiet, || true)).collect();
        assert!(lines.len() == 1 && lines[0].contains(" 2 had something") && lines[0].contains(" 1 of those"), "{lines:?}");
    }

    #[test]
    fn ring_keeps_order_and_drops_oldest() {
        let mut r = Ring::new(4);
        r.push(&[1.0, 2.0, 3.0], &[-1.0, -2.0, -3.0]);
        r.push(&[4.0, 5.0], &[-4.0, -5.0]);
        let mut out = [[0.0; 2]; 8];
        assert_eq!(r.pop_into(&mut out), 4);
        assert_eq!(
            out[..4],
            [[2.0, -2.0], [3.0, -3.0], [4.0, -4.0], [5.0, -5.0]]
        );
        assert_eq!(r.pop_into(&mut out), 0);
        r.push(&[1.0, 2.0, 3.0], &[0.0; 3]);
        r.trim(1);
        assert_eq!(r.pop_into(&mut out), 1);
        assert_eq!(out[0], [3.0, 0.0]);
    }

    #[test]
    fn interleaves_on_channels_3_and_4() {
        let mut out = [9.0f32; 8];
        interleave(&[[0.1, -0.2], [0.5, 0.9]], 2.0, 4, &mut out);
        assert_eq!(out, [0.0, 0.0, 0.2, -0.4, 0.0, 0.0, 1.0, 1.0]);
        // Fewer than 4 channels: nothing is played.
        let mut out = [9.0f32; 4];
        interleave(&[[0.1, 0.2], [0.3, 0.4]], 1.0, 2, &mut out);
        assert_eq!(out, [0.0; 4]);
    }

    #[test]
    fn endpoint_names() {
        assert!(player::is_dualsense(
            "Speakers (DualSense Wireless Controller)"
        ));
        assert!(player::is_dualsense("Speakers (Wireless Controller)"));
        assert!(!player::is_dualsense("Speakers (Realtek(R) Audio)"));
    }

    #[test]
    fn endpoint_selection_skips_failing_and_stereo_endpoints_to_reach_usb_4ch() {
        let candidates = vec![
            (0u32, "Speakers (Realtek(R) Audio)".to_owned()),
            (1u32, "Speakers (Wireless Controller)".to_owned()),
            (2u32, "Headset (Wireless Controller)".to_owned()),
            (3u32, "Speakers (DualSense Wireless Controller)".to_owned()),
        ];
        let picked = player::select_endpoint(candidates, |&id, _| match id {
            1 => Err("AUDCLNT_E_DEVICE_INVALIDATED"),
            2 => Ok(2),
            3 => Ok(4),
            other => panic!("non-DualSense endpoint {other} should not be probed"),
        });
        assert_eq!(
            picked,
            Some((3u32, "Speakers (DualSense Wireless Controller)".to_owned()))
        );

        // When every matching candidate fails or is non-4-channel, returns None cleanly.
        let none = player::select_endpoint(
            vec![
                (10u32, "Speakers (Wireless Controller)".to_owned()),
                (11u32, "Headset (DualSense Wireless Controller)".to_owned()),
            ],
            |&id, _| if id == 10 { Err("unavailable") } else { Ok(2) },
        );
        assert_eq!(none, None);
    }

    #[test]
    fn wake_player_interrupts_reconnect_wait_promptly() {
        use std::time::{Duration, Instant};

        let seq = wake_seq();
        let waker = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            wake_player();
        });
        let started = Instant::now();
        wait_for_retry(seq, Duration::from_secs(3));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "retry wait should wake promptly on USB reconnect or shutdown"
        );
        waker.join().unwrap();
    }

    #[test]
    fn mixer_hook_respects_haptics_and_dualsense_modes() {
        use playstation::Mode;

        for mode in [Mode::Off, Mode::Auto, Mode::Both, Mode::Native] {
            let blocker = |raw| hook_disabled_by(parse_haptics_setting(raw), || mode);
            assert_eq!(blocker(Some("0")), Some(HookDisabledBy::Haptics));
            assert_eq!(blocker(Some("1")), None);
            for raw in [None, Some("auto")] {
                assert_eq!(
                    blocker(raw),
                    (mode == Mode::Off).then_some(HookDisabledBy::DualSense)
                );
            }
        }
    }

    #[test]
    fn explicit_haptics_skips_dualsense_mode_lookup() {
        let mode = || -> playstation::Mode {
            panic!("only Auto should consult DARNER_DUALSENSE")
        };
        assert_eq!(
            hook_disabled_by(HapticsSetting::Off, mode),
            Some(HookDisabledBy::Haptics)
        );
        assert_eq!(hook_disabled_by(HapticsSetting::ForceOn, mode), None);
    }

    #[test]
    fn haptics_env_parser_trims_whitespace() {
        assert_eq!(parse_haptics_setting(None), HapticsSetting::Auto);
        assert_eq!(parse_haptics_setting(Some("")), HapticsSetting::Auto);
        assert_eq!(parse_haptics_setting(Some("   ")), HapticsSetting::Auto);
        assert_eq!(parse_haptics_setting(Some("0")), HapticsSetting::Off);
        // Windows cmd `set DARNER_DS_HAPTICS=0 && ...` leaves a trailing space.
        assert_eq!(parse_haptics_setting(Some("0 ")), HapticsSetting::Off);
        assert_eq!(parse_haptics_setting(Some(" off ")), HapticsSetting::Off);
        assert_eq!(parse_haptics_setting(Some("FALSE")), HapticsSetting::Off);
        assert_eq!(parse_haptics_setting(Some("1")), HapticsSetting::ForceOn);
        assert_eq!(parse_haptics_setting(Some("1 ")), HapticsSetting::ForceOn);
        assert_eq!(parse_haptics_setting(Some(" true ")), HapticsSetting::ForceOn);
    }

    #[test]
    fn the_gain_is_clamped() {
        let db = |db: f32| 10f32.powf(db / 20.0);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        // Alone, and from the PS5's level, which the default is.
        for (ps5, from) in [(false, 0.0), (true, 8.0)] {
            assert!(close(gain_from_text(Some("40"), ps5), db(24.0 - from)));
            assert!(close(gain_from_text(Some("-100"), ps5), db(-24.0 - from)));
            assert!(close(gain_from_text(Some(" 12 "), ps5), db(12.0 - from)));
            assert!(close(gain_from_text(Some("0"), ps5), db(-from)));
            for junk in [None, Some(""), Some("x"), Some("NaN"), Some("inf")] {
                assert!(close(gain_from_text(junk, ps5), db(DEFAULT_GAIN_DB - from)), "{junk:?}");
            }
        }
    }
}
