//! The card's temperature for the stats panel (F3, `DARNER_PANEL_GPU_TEMP`, off by default).
//!
//! NVIDIA cards only: the driver's own NVML (`nvml.dll`, which the driver installs; loaded here
//! at run time, never shipped), asked on a thread of its own about once a second while the panel
//! wants it, so that a frame only reads an atomic. No admin rights are needed. Any other card, a
//! PC without NVML, more than one card NVML cannot tell apart, and Wine show no row: nothing
//! rather than a value that may be wrong. (AMD's driver libraries need their SDK's layouts and
//! sensor numbers, which could not be checked on an AMD card here; left out until they can be.)
//!
//! The same thread takes a [`Sample`] of the card every ten seconds for the log's heartbeat
//! ([`since_last`]): heat, clocks, power and what holds the clock back. A session that gets
//! slower at the same work is then told apart from one whose card runs slower.
//!
//! There is no CPU temperature: Windows offers none that a program without admin rights or a
//! kernel driver can read, and the ACPI thermal zones it does offer (WMI, or the Thermal Zone
//! counters) are the board's sensors, not the CPU's.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

/// NVIDIA's PCI vendor id.
const NVIDIA: u32 = 0x10de;
/// [`CELSIUS`] before the first reading, and once there is no source.
const WAITING: u32 = u32::MAX;
const NONE: u32 = u32::MAX - 1;
/// How long after the panel last asked the reader keeps reading.
const ASKED_WITHIN: Duration = Duration::from_secs(3);
/// The time between two readings.
const EVERY: Duration = Duration::from_secs(1);
/// Failed readings in a row after which the reader gives up (the row goes).
const GIVE_UP_AFTER: u32 = 5;

/// The last reading in °C, or [`WAITING`] or [`NONE`].
static CELSIUS: AtomicU32 = AtomicU32::new(WAITING);
/// When the panel last asked, in milliseconds after [`epoch`] (plus one: 0 is never).
static ASKED: AtomicU64 = AtomicU64::new(0);
static STARTED: Once = Once::new();

/// Whether the heartbeat has asked for [`Sample`]s.
static LOGGED: AtomicBool = AtomicBool::new(false);
/// The samples since the heartbeat's last line.
static SAMPLES: Mutex<Vec<Sample>> = Mutex::new(Vec::new());
/// The reader's rounds between two samples, and the samples kept at most.
const SAMPLE_ROUNDS: u32 = 10;
const SAMPLES_KEPT: usize = 360;

/// One look at the card for the log; what NVML does not answer is left out.
#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    celsius: Option<u32>,
    core_mhz: Option<u32>,
    memory_mhz: Option<u32>,
    milliwatts: Option<u32>,
    /// NVML's clock event reasons ([`HOLDS`]).
    held: Option<u64>,
}

/// NVML's `nvmlClocksEventReason*` bits that mean a card slower than it could be.
const HOLDS: &[(u64, &str)] = &[
    (0x04, "power limit"),
    (0x08, "hardware slowdown"),
    (0x20, "heat (driver)"),
    (0x40, "heat (hardware)"),
    (0x80, "power brake"),
];

/// NVML's bit for the card's own protection from heat, which halves the clock
/// or worse at once. (The driver's milder one is common on a warm card.)
const EMERGENCY: u64 = 0x40;
/// Samples in a row that had [`EMERGENCY`].
static EMERGENCIES: AtomicU32 = AtomicU32::new(0);

/// The samples in a row after one more, from `before`.
fn emergencies(before: u32, sample: &Sample) -> u32 {
    if sample.held.is_some_and(|h| h & EMERGENCY != 0) { before.saturating_add(1) } else { 0 }
}

/// Whether the card slows itself down hard against heat: two samples in a row,
/// so for ten seconds. Never on a card that gives no samples.
pub(crate) fn overheated() -> bool {
    EMERGENCIES.load(Ordering::Relaxed) >= 2
}

/// The heartbeat's line on the card since its last one; `None` without samples (the first
/// call starts the reader; no NVIDIA card, no line).
pub(crate) fn since_last() -> Option<String> {
    LOGGED.store(true, Ordering::Relaxed);
    STARTED.call_once(start);
    let samples = std::mem::take(&mut *SAMPLES.lock().unwrap_or_else(|e| e.into_inner()));
    card_line(&samples)
}

fn card_line(samples: &[Sample]) -> Option<String> {
    let part = |of: fn(&Sample) -> Option<u32>, scale: u32, unit: &str| {
        let v: Vec<u32> = samples.iter().filter_map(of).map(|x| x / scale).collect();
        let mean = v.iter().map(|&x| u64::from(x)).sum::<u64>() / (v.len() as u64).max(1);
        Some(format!("{mean} {unit} ({} to {})", v.iter().min()?, v.iter().max()?))
    };
    let parts: Vec<String> = [
        part(|s| s.celsius, 1, "C"),
        part(|s| s.core_mhz, 1, "MHz").map(|t| format!("clock {t}")),
        part(|s| s.memory_mhz, 1, "MHz").map(|t| format!("memory clock {t}")),
        part(|s| s.milliwatts, 1000, "W"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        return None;
    }
    let looks = samples.iter().filter(|s| s.held.is_some()).count();
    let held: Vec<String> = HOLDS
        .iter()
        .filter_map(|&(bit, name)| {
            let n = samples.iter().filter(|s| s.held.is_some_and(|h| h & bit != 0)).count();
            (n > 0).then(|| format!("{name} {n} of {looks}"))
        })
        .collect();
    let held = match (looks, held.is_empty()) {
        (0, _) => "not known".to_owned(),
        (_, true) => "nothing".to_owned(),
        _ => held.join(", "),
    };
    Some(format!("heartbeat card: {}; clock held back by: {held}", parts.join(", ")))
}

/// The card's temperature as the panel tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reading {
    /// A source, not read yet (or its last reading failed).
    Waiting,
    /// No source on this PC: the row is left out.
    None,
    Celsius(u32),
}

fn reading_of(raw: u32) -> Reading {
    match raw {
        WAITING => Reading::Waiting,
        NONE => Reading::None,
        c => Reading::Celsius(c),
    }
}

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn millis() -> u64 {
    epoch().elapsed().as_millis() as u64 + 1
}

/// The card's temperature, as last read on the reader's thread; the first call starts the
/// reader. Reads only atomics after that: made for the panel's refresh.
pub(crate) fn gpu() -> Reading {
    ASKED.store(millis(), Ordering::Relaxed);
    STARTED.call_once(start);
    reading_of(CELSIUS.load(Ordering::Relaxed))
}

/// How hot the row looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Heat {
    Waiting,
    Normal,
    Hot,
}

/// From this many °C up the row is in the warning colour (most cards slow themselves down
/// a little above it).
const HOT: u32 = 85;

/// The row's value for `reading` (`degree`: with the degree sign, which the painted panel's
/// font has and the plain text panel's has not), or none for no row.
pub(crate) fn row(reading: Reading, degree: bool) -> Option<(String, Heat)> {
    match reading {
        Reading::None => None,
        Reading::Waiting => Some(("-".to_owned(), Heat::Waiting)),
        Reading::Celsius(c) => {
            let text = if degree { format!("{c} °C") } else { format!("{c} C") };
            Some((text, if c >= HOT { Heat::Hot } else { Heat::Normal }))
        }
    }
}

/// A die temperature as NVML gives it, if it can be one: 0 and anything past what a card
/// survives are a failed sensor or a misread, not a temperature to show.
fn plausible(celsius: u32) -> Option<u32> {
    (1..=125).contains(&celsius).then_some(celsius)
}

/// Of NVML's cards (each its PCI device id, `device << 16 | vendor`, and subsystem id), the one
/// that is ours (`vendor`, `device`, `subsystem` as DXGI tells them): the only one that
/// matches, or none when none or several do (two cards alike could not be told apart).
fn pick(cards: &[(u32, u32)], (vendor, device, subsystem): (u32, u32, u32)) -> Option<usize> {
    let want = device << 16 | vendor;
    let mut matches = cards.iter().enumerate().filter(|&(_, &(id, sub))| id == want && (subsystem == 0 || sub == 0 || sub == subsystem));
    let first = matches.next()?.0;
    matches.next().is_none().then_some(first)
}

fn give_up(why: &str) {
    CELSIUS.store(NONE, Ordering::Relaxed);
    EMERGENCIES.store(0, Ordering::Relaxed);
    tracing::info!("panel: no GPU temperature ({why})");
}

fn start() {
    if crate::host::on_wine() {
        return give_up("Wine");
    }
    let Some(card) = crate::host::host().and_then(card_ids) else { return give_up("no card") };
    if card.0 != NVIDIA {
        return give_up("not an NVIDIA card");
    }
    if std::thread::Builder::new().name("darner-temps".into()).spawn(move || run(card)).is_err() {
        give_up("no thread");
    }
}

/// Our card's vendor, device and subsystem ids.
fn card_ids(host: &super::Host) -> Option<(u32, u32, u32)> {
    let adapter = host.adapter.as_ref()?;
    // SAFETY: a plain query.
    let desc = unsafe { adapter.GetDesc1() }.ok()?;
    Some((desc.VendorId, desc.DeviceId, desc.SubSysId))
}

fn run(card: (u32, u32, u32)) {
    let Some(nvml) = Nvml::load() else { return give_up("nvml.dll not found") };
    let Some(device) = nvml.device(card) else { return give_up("the card is not NVML's, or not only one of its cards") };
    tracing::info!("panel: GPU temperature from NVML");
    let mut failed = 0;
    let mut round = 0u32;
    loop {
        round = round.wrapping_add(1);
        if LOGGED.load(Ordering::Relaxed) && round.is_multiple_of(SAMPLE_ROUNDS) {
            let sample = nvml.sample(device);
            EMERGENCIES.store(emergencies(EMERGENCIES.load(Ordering::Relaxed), &sample), Ordering::Relaxed);
            let mut samples = SAMPLES.lock().unwrap_or_else(|e| e.into_inner());
            if samples.len() < SAMPLES_KEPT {
                samples.push(sample);
            }
        }
        let asked = ASKED.load(Ordering::Relaxed);
        if millis().saturating_sub(asked) <= ASKED_WITHIN.as_millis() as u64 {
            match nvml.temperature(device).and_then(plausible) {
                Some(c) => {
                    CELSIUS.store(c, Ordering::Relaxed);
                    failed = 0;
                }
                None => {
                    failed += 1;
                    if failed >= GIVE_UP_AFTER {
                        return give_up("NVML stopped answering");
                    }
                    CELSIUS.store(WAITING, Ordering::Relaxed);
                }
            }
        }
        std::thread::sleep(EVERY);
    }
}

/// NVML's `nvmlPciInfo_t`.
#[repr(C)]
struct PciInfo {
    bus_id_legacy: [u8; 16],
    domain: u32,
    bus: u32,
    device: u32,
    pci_device_id: u32,
    pci_subsystem_id: u32,
    bus_id: [u8; 32],
}

type Device = *mut c_void;
type Init = unsafe extern "C" fn() -> i32;
type Count = unsafe extern "C" fn(*mut u32) -> i32;
type ByIndex = unsafe extern "C" fn(u32, *mut Device) -> i32;
type Pci = unsafe extern "C" fn(Device, *mut PciInfo) -> i32;
type Temperature = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type Clock = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type Power = unsafe extern "C" fn(Device, *mut u32) -> i32;
type Held = unsafe extern "C" fn(Device, *mut u64) -> i32;

/// NVML's `NVML_SUCCESS` and `NVML_TEMPERATURE_GPU` (the die's sensor).
const SUCCESS: i32 = 0;
const SENSOR_GPU: u32 = 0;
/// NVML's `NVML_CLOCK_GRAPHICS` and `NVML_CLOCK_MEM`.
const CLOCK_GRAPHICS: u32 = 0;
const CLOCK_MEM: u32 = 2;

/// The parts of NVML the reader calls, from the driver's library, kept loaded for the process's
/// life (and initialised once; never shut down while the reader may call it).
struct Nvml {
    count: Count,
    by_index: ByIndex,
    pci: Pci,
    temperature: Temperature,
    /// For the log only; a driver without one leaves that part out.
    clock: Option<Clock>,
    power: Option<Power>,
    held: Option<Held>,
}

impl Nvml {
    fn load() -> Option<Nvml> {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // The driver puts it in System32; older drivers in NVSMI under Program Files. Both by
        // their full place, never from the game's folder.
        let nvsmi = std::env::var("ProgramW6432").or_else(|_| std::env::var("ProgramFiles")).ok().map(|p| format!("{p}\\NVIDIA Corporation\\NVSMI\\nvml.dll"));
        // SAFETY: NUL-terminated names; System32 alone searched for the bare name.
        let mut module = unsafe { LoadLibraryExW(wide("nvml.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null()
            && let Some(path) = nvsmi.filter(|p| std::path::Path::new(p).is_file())
        {
            // SAFETY: a NUL-terminated full path.
            module = unsafe { LoadLibraryExW(wide(&path).as_ptr(), std::ptr::null_mut(), 0) };
        }
        if module.is_null() {
            return None;
        }
        // SAFETY: names of NVML's exports, each cast to its declared signature (nvml.h).
        unsafe {
            let get = |name: &std::ffi::CStr| GetProcAddress(module, name.as_ptr().cast());
            let init: Init = std::mem::transmute(get(c"nvmlInit_v2")?);
            let count: Count = std::mem::transmute(get(c"nvmlDeviceGetCount_v2")?);
            let by_index: ByIndex = std::mem::transmute(get(c"nvmlDeviceGetHandleByIndex_v2")?);
            let pci: Pci = std::mem::transmute(get(c"nvmlDeviceGetPciInfo_v3").or_else(|| get(c"nvmlDeviceGetPciInfo_v2"))?);
            let temperature: Temperature = std::mem::transmute(get(c"nvmlDeviceGetTemperature")?);
            let clock = get(c"nvmlDeviceGetClockInfo").map(|f| std::mem::transmute::<_, Clock>(f));
            let power = get(c"nvmlDeviceGetPowerUsage").map(|f| std::mem::transmute::<_, Power>(f));
            // (The older of its two names, which every driver has.)
            let held = get(c"nvmlDeviceGetCurrentClocksThrottleReasons").map(|f| std::mem::transmute::<_, Held>(f));
            (init() == SUCCESS).then_some(Nvml { count, by_index, pci, temperature, clock, power, held })
        }
    }

    /// Our card among NVML's ([`pick`]).
    fn device(&self, card: (u32, u32, u32)) -> Option<Device> {
        let mut n = 0u32;
        // SAFETY: NVML initialised; room for the answer.
        if unsafe { (self.count)(&mut n) } != SUCCESS {
            return None;
        }
        let mut handles = Vec::new();
        let mut cards = Vec::new();
        for i in 0..n.min(64) {
            let mut handle: Device = std::ptr::null_mut();
            let mut info = PciInfo { bus_id_legacy: [0; 16], domain: 0, bus: 0, device: 0, pci_device_id: 0, pci_subsystem_id: 0, bus_id: [0; 32] };
            // SAFETY: an index below NVML's count; room for the answers.
            let ok = unsafe { (self.by_index)(i, &mut handle) == SUCCESS && (self.pci)(handle, &mut info) == SUCCESS };
            if ok {
                handles.push(handle);
                cards.push((info.pci_device_id, info.pci_subsystem_id));
            }
        }
        pick(&cards, card).map(|i| handles[i])
    }

    fn sample(&self, device: Device) -> Sample {
        let clock = |which| {
            let mut mhz = 0u32;
            // SAFETY: a handle NVML gave; room for the answer.
            (unsafe { self.clock?(device, which, &mut mhz) } == SUCCESS).then_some(mhz)
        };
        let power = || {
            let mut milliwatts = 0u32;
            // SAFETY: as above.
            (unsafe { self.power?(device, &mut milliwatts) } == SUCCESS).then_some(milliwatts)
        };
        let held = || {
            let mut reasons = 0u64;
            // SAFETY: as above.
            (unsafe { self.held?(device, &mut reasons) } == SUCCESS).then_some(reasons)
        };
        Sample {
            celsius: self.temperature(device).and_then(plausible),
            core_mhz: clock(CLOCK_GRAPHICS),
            memory_mhz: clock(CLOCK_MEM),
            milliwatts: power(),
            held: held(),
        }
    }

    /// The die's temperature in °C.
    fn temperature(&self, device: Device) -> Option<u32> {
        let mut celsius = 0u32;
        // SAFETY: a handle NVML gave; room for the answer.
        (unsafe { (self.temperature)(device, SENSOR_GPU, &mut celsius) } == SUCCESS).then_some(celsius)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_line_has_what_was_answered_and_what_held_the_clock() {
        assert_eq!(card_line(&[]), None);
        assert_eq!(card_line(&[Sample::default()]), None, "nothing answered: no line");
        let a = Sample { celsius: Some(70), core_mhz: Some(2600), memory_mhz: Some(10_500), milliwatts: Some(250_400), held: Some(0) };
        let b = Sample { celsius: Some(74), core_mhz: Some(2400), held: Some(0x24), ..a };
        assert_eq!(
            card_line(&[a, b]).as_deref(),
            Some(
                "heartbeat card: 72 C (70 to 74), clock 2500 MHz (2400 to 2600), memory clock 10500 MHz (10500 to 10500), \
                 250 W (250 to 250); clock held back by: power limit 1 of 2, heat (driver) 1 of 2"
            )
        );
        assert!(card_line(&[a]).unwrap().ends_with("held back by: nothing"));
        assert!(card_line(&[Sample { held: None, ..a }]).unwrap().ends_with("held back by: not known"));
    }

    #[test]
    fn only_the_hardware_s_heat_protection_counts_as_an_emergency() {
        let held = |held| Sample { held, ..Sample::default() };
        assert_eq!(emergencies(0, &held(Some(0x40))), 1);
        assert_eq!(emergencies(1, &held(Some(0x48))), 2);
        assert_eq!(emergencies(2, &held(Some(0x24))), 0, "the power limit and the driver's own");
        assert_eq!(emergencies(2, &held(None)), 0);
    }

    #[test]
    fn the_raw_reading_tells_waiting_none_and_degrees_apart() {
        assert_eq!(reading_of(WAITING), Reading::Waiting);
        assert_eq!(reading_of(NONE), Reading::None);
        assert_eq!(reading_of(64), Reading::Celsius(64));
    }

    #[test]
    fn the_row_says_degrees_celsius_and_warns_when_hot() {
        assert_eq!(row(Reading::Celsius(64), true), Some(("64 °C".to_owned(), Heat::Normal)));
        assert_eq!(row(Reading::Celsius(64), false), Some(("64 C".to_owned(), Heat::Normal)));
        assert_eq!(row(Reading::Celsius(84), true).map(|r| r.1), Some(Heat::Normal));
        assert_eq!(row(Reading::Celsius(85), true).map(|r| r.1), Some(Heat::Hot));
    }

    #[test]
    fn no_source_means_no_row_and_a_source_not_read_yet_a_dash() {
        assert_eq!(row(Reading::None, true), None);
        assert_eq!(row(Reading::Waiting, true), Some(("-".to_owned(), Heat::Waiting)));
    }

    #[test]
    fn only_readings_a_card_can_have_are_shown() {
        assert_eq!(plausible(0), None);
        assert_eq!(plausible(1), Some(1));
        assert_eq!(plausible(72), Some(72));
        assert_eq!(plausible(125), Some(125));
        assert_eq!(plausible(126), None);
        assert_eq!(plausible(u32::MAX), None);
    }

    #[test]
    fn our_card_is_the_one_nvml_card_with_its_ids() {
        let rtx = (0x2c05 << 16 | NVIDIA, 0x1234_10de);
        let other = (0x2684 << 16 | NVIDIA, 0x5678_10de);
        // The one with our device id, among others.
        assert_eq!(pick(&[other, rtx], (NVIDIA, 0x2c05, 0x1234_10de)), Some(1));
        // A subsystem id either side does not know does not stand in the way.
        assert_eq!(pick(&[rtx], (NVIDIA, 0x2c05, 0)), Some(0));
        assert_eq!(pick(&[(rtx.0, 0)], (NVIDIA, 0x2c05, 0x1234_10de)), Some(0));
        // A different subsystem: another card of the same chip.
        assert_eq!(pick(&[rtx], (NVIDIA, 0x2c05, 0x9999_10de)), None);
        // Not there, or twice alike: none, rather than perhaps the wrong card.
        assert_eq!(pick(&[other], (NVIDIA, 0x2c05, 0x1234_10de)), None);
        assert_eq!(pick(&[rtx, rtx], (NVIDIA, 0x2c05, 0x1234_10de)), None);
        assert_eq!(pick(&[], (NVIDIA, 0x2c05, 0)), None);
    }

    /// `cargo test -p darner-gpu -- --ignored nvml_reads_this_pc --nocapture`: on a PC with an
    /// NVIDIA card, NVML loads, knows the card by DXGI's ids and gives a temperature.
    #[test]
    #[ignore]
    fn nvml_reads_this_pc() {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
        let nvml = Nvml::load().expect("nvml.dll");
        // SAFETY: plain DXGI queries.
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.expect("factory");
        let mut i = 0;
        // SAFETY: as above.
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(i) } {
            i += 1;
            // SAFETY: as above.
            let d = unsafe { adapter.GetDesc1() }.expect("desc");
            if d.VendorId != NVIDIA {
                continue;
            }
            let device = nvml.device((d.VendorId, d.DeviceId, d.SubSysId)).expect("the card among NVML's");
            let c = nvml.temperature(device).and_then(plausible).expect("a temperature");
            println!("{:04x}:{:04x} {:08x}: {:?}", d.VendorId, d.DeviceId, d.SubSysId, row(Reading::Celsius(c), true));
            return;
        }
        panic!("no NVIDIA card");
    }

    #[test]
    fn the_pci_info_has_nvml_s_layout() {
        assert_eq!(size_of::<PciInfo>(), 68);
        assert_eq!(std::mem::offset_of!(PciInfo, pci_device_id), 28);
        assert_eq!(std::mem::offset_of!(PciInfo, bus_id), 36);
    }
}
