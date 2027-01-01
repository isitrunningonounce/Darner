//! How warm the card is, for a line of the whole panel (`DARNER_PANEL_GPU_TEMP`, not there by itself), and what it does, for the log
//! ([`for_the_log`]): a card that is slow because it runs at its lowest clock, or with too little power, looks like a heavy scene in every other
//! line there. Darner's (its `host/temps.rs`).
//!
//! NVIDIA's cards only: the driver's own `nvml.dll` is asked, on a thread of its own, once a second while the panel wants it, and every five for the log. It is only asked: nothing
//! is set on the card. Any other card, a PC without that library, two cards alike and Wine have no line, for a value might be wrong.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Once, OnceLock};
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

/// Whether the log wants to know too ([`for_the_log`]).
static LOGGED: AtomicBool = AtomicBool::new(false);
/// The reader's rounds between two looks at the card for the log, and the looks of a line.
const LOOK_ROUNDS: u32 = 5;
const LOOKS: usize = 6;

/// The lanes of a card that has too few of them ([`narrow`]) as it was last seen at work, 0 if it has enough.
static NARROW: AtomicU32 = AtomicU32::new(0);
/// So few are no slot a card for this game is made for: x8 is usual, on laptops above all, and costs little.
const FEW_LANES: u32 = 4;

/// The lanes of a card that has few of them while it works. At rest it says nothing: a card may save power there.
fn narrow(looks: &[Look]) -> Option<u32> {
    let at_work = looks.iter().filter(|l| l.state == Some(0) && l.busy.is_some_and(|busy| busy >= 50));
    let lanes: Vec<u32> = at_work.filter_map(|l| l.link).map(|(_, lanes)| lanes).collect();
    let most = lanes.iter().copied().max()?;
    (lanes.len() >= LOOKS / 2 && (1..=FEW_LANES).contains(&most)).then_some(most)
}

/// Whether a card that works has its way to the PC at the slowest speed there is (PCIe 1), each time it was looked at. At rest that is usual: it saves
/// power. Of 9237 players' logs two had it at work: 6 fps on a PC where the same card had made 35 an hour before, and 17 to 27 on a laptop.
fn crawls(looks: &[Look]) -> bool {
    let at_work = looks.iter().filter(|l| l.state == Some(0) && l.busy.is_some_and(|busy| busy >= 50));
    let speeds: Vec<u32> = at_work.filter_map(|l| l.link).map(|(generation, _)| generation).collect();
    speeds.len() >= LOOKS / 2 && speeds.iter().all(|&generation| generation == 1)
}

/// Says once that it [`crawls`], in the log and to the player.
fn speed_seen(looks: &[Look]) {
    static SAID: Once = Once::new();
    if crawls(looks) {
        SAID.call_once(|| {
            tracing::warn!(
                "the card itself: its way to the PC is at the slowest speed while it works (PCIe 1): everything a frame sends to it takes many times as long. \
                 Shut the PC down, take it off the mains for a minute and start it again; if it stays so, the card, its slot or a riser needs a look"
            );
            crate::panels::notice("Graphics card", "Its link to the PC runs at the slowest speed (PCIe 1), so the game is slow. Shut the PC down fully, then start it again.");
        });
    }
}

/// Keeps what [`narrow`] says of the last looks for F3, and has the log say it once.
fn lanes_seen(looks: &[Look]) {
    static SAID: Once = Once::new();
    let few = narrow(looks);
    NARROW.store(few.unwrap_or(0), Ordering::Relaxed);
    if let Some(lanes) = few {
        SAID.call_once(|| {
            tracing::warn!(
                "the card itself: only {lanes} PCIe lanes at work, where a card has 8 or 16: what every frame sends to it takes far longer. Is it in the \
                 slot nearest to the processor, all the way in, without a riser, and does an SSD share its lanes?"
            );
        });
    }
}

/// The lanes of our card, if they are too few.
pub(super) fn few_lanes() -> Option<u32> {
    Some(NARROW.load(Ordering::Relaxed)).filter(|&lanes| lanes > 0)
}

/// One look at the card for the log; what the driver does not answer is left out.
#[derive(Clone, Copy, Debug, Default)]
struct Look {
    celsius: Option<u32>,
    core_mhz: Option<u32>,
    memory_mhz: Option<u32>,
    milliwatts: Option<u32>,
    /// Of a hundred parts of the time, those in which it had something to do.
    busy: Option<u32>,
    /// 0 is the fastest, 15 the slowest.
    state: Option<u32>,
    /// Its way to the PC: the generation and the lanes.
    link: Option<(u32, u32)>,
    /// NVML's reasons for the clock it has ([`HOLDS`]).
    held: Option<u64>,
}

/// NVML's `nvmlClocksEventReason*` bits that say why a card is no faster.
const HOLDS: &[(u64, &str)] = &[
    (0x01, "nothing to do"),
    (0x02, "a clock somebody set"),
    (0x04, "power limit"),
    (0x08, "hardware slowdown"),
    (0x20, "heat (driver)"),
    (0x40, "heat (hardware)"),
    (0x80, "power brake"),
    (0x100, "the screen's clock"),
];

/// Has the log say every half a minute, from now on, what the card does and how fast the processor goes. (There is a card by now, or it has no line.)
pub(crate) fn for_the_log() {
    static PROCESSOR: Once = Once::new();
    LOGGED.store(true, Ordering::Relaxed);
    STARTED.call_once(start);
    if !super::super::f1::base::rig::on_wine() {
        PROCESSOR.call_once(super::specs::for_the_log);
    }
}

/// The log's line of some looks: none where nothing was answered. `battery`: whether the PC runs on one, if that is known.
fn line_of(looks: &[Look], battery: Option<bool>) -> Option<String> {
    let part = |of: fn(&Look) -> Option<u32>, scale: u32, unit: &str| {
        let all: Vec<u32> = looks.iter().filter_map(of).map(|x| x / scale).collect();
        let mean = all.iter().map(|&x| u64::from(x)).sum::<u64>() / (all.len() as u64).max(1);
        Some(format!("{mean} {unit} ({} to {})", all.iter().min()?, all.iter().max()?))
    };
    let parts: Vec<String> = [
        part(|l| l.core_mhz, 1, "MHz").map(|t| format!("clock {t}")),
        part(|l| l.memory_mhz, 1, "MHz").map(|t| format!("memory clock {t}")),
        part(|l| l.milliwatts, 1000, "W"),
        part(|l| l.celsius, 1, "C"),
        part(|l| l.busy, 1, "% busy"),
        looks.iter().filter_map(|l| l.state).max().map(|state| format!("state P{state} at the slowest")),
        looks.iter().filter_map(|l| l.link).min().map(|(generation, lanes)| format!("PCIe {generation} x{lanes} at the least")),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        return None;
    }
    let asked = looks.iter().filter(|l| l.held.is_some()).count();
    let held = HOLDS.iter().filter_map(|&(bit, name)| {
        let n = looks.iter().filter(|l| l.held.is_some_and(|h| h & bit != 0)).count();
        (n > 0).then(|| format!("{name} {n} of {asked}"))
    });
    // (A reason it has no name for yet: newer drivers give more of them, and "nothing" would be wrong.)
    let others = looks.iter().filter_map(|l| l.held).fold(0, |all, h| all | h) & !HOLDS.iter().fold(0, |all, (bit, _)| all | bit);
    let held = held.chain((others != 0).then(|| format!("reasons without a name here ({others:#x})")));
    let held = match (asked, held.collect::<Vec<_>>()) {
        (0, _) => "not known".to_owned(),
        (_, held) if held.is_empty() => "nothing".to_owned(),
        (_, held) => held.join(", "),
    };
    let battery = if battery == Some(true) { "; the PC runs on its battery" } else { "" };
    Some(format!("the card itself: {}; its clock is held by: {held}{battery}", parts.join(", ")))
}

/// Whether the PC runs on a battery now.
fn on_battery() -> Option<bool> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    // SAFETY: a structure of numbers alone.
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: a plain question, with room for the answer.
    let answered = unsafe { GetSystemPowerStatus(&mut status) } != 0;
    match status.ACLineStatus {
        0 if answered => Some(true),
        1 if answered => Some(false),
        _ => None,
    }
}

/// The card's temperature as the panel tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reading {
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
pub(super) fn gpu() -> Reading {
    ASKED.store(millis(), Ordering::Relaxed);
    STARTED.call_once(start);
    reading_of(CELSIUS.load(Ordering::Relaxed))
}

/// How hot the row looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Heat {
    Waiting,
    Normal,
    Hot,
}

/// From this many °C up the row is in the warning colour (most cards slow themselves down
/// a little above it).
const HOT: u32 = 85;

/// The row's value for `reading`, or none for no row.
pub(super) fn row(reading: Reading) -> Option<(String, Heat)> {
    match reading {
        Reading::None => None,
        Reading::Waiting => Some(("-".to_owned(), Heat::Waiting)),
        Reading::Celsius(c) => {
            Some((format!("{c} °C"), if c >= HOT { Heat::Hot } else { Heat::Normal }))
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
    tracing::info!("panel: no GPU temperature ({why})");
}

fn start() {
    if super::super::f1::base::rig::on_wine() {
        return give_up("Wine");
    }
    let Some(card) = crate::render::figures::card_ids() else { return give_up("no card") };
    if card.0 != NVIDIA {
        return give_up("not an NVIDIA card");
    }
    if std::thread::Builder::new().name("pc-temperature".into()).spawn(move || run(card)).is_err() {
        give_up("no thread");
    }
}

fn run(card: (u32, u32, u32)) {
    let Some(nvml) = Nvml::load() else { return give_up("nvml.dll not found") };
    let Some(device) = nvml.device(card) else { return give_up("the card is not NVML's, or not only one of its cards") };
    tracing::info!("panel: GPU temperature from NVML");
    let mut failed = 0;
    let (mut round, mut looks) = (0u32, Vec::with_capacity(LOOKS));
    loop {
        round = round.wrapping_add(1);
        if LOGGED.load(Ordering::Relaxed) && round.is_multiple_of(LOOK_ROUNDS) {
            looks.push(nvml.look(device));
            if looks.len() >= LOOKS {
                if let Some(line) = line_of(&looks, on_battery()) {
                    tracing::info!("{line}");
                }
                lanes_seen(&looks);
                speed_seen(&looks);
                crate::render::says_refresh();
                looks.clear();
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
type ByKind = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type Number = unsafe extern "C" fn(Device, *mut u32) -> i32;
type Held = unsafe extern "C" fn(Device, *mut u64) -> i32;
type Busy = unsafe extern "C" fn(Device, *mut [u32; 2]) -> i32;

/// NVML's `NVML_SUCCESS` and `NVML_TEMPERATURE_GPU` (the die's sensor).
const SUCCESS: i32 = 0;
const SENSOR_GPU: u32 = 0;
/// NVML's `NVML_CLOCK_GRAPHICS` and `NVML_CLOCK_MEM`.
const CLOCK_GRAPHICS: u32 = 0;
const CLOCK_MEM: u32 = 2;
/// The slowest of NVML's performance states; 32 is one it does not know.
const SLOWEST: u32 = 15;

/// The parts of NVML the reader calls, from the driver's library, kept loaded for the process's
/// life (and initialised once; never shut down while the reader may call it).
struct Nvml {
    count: Count,
    by_index: ByIndex,
    pci: Pci,
    temperature: Temperature,
    /// For the log alone; a driver without one leaves that part out.
    clock: Option<ByKind>,
    power: Option<Number>,
    held: Option<Held>,
    busy: Option<Busy>,
    state: Option<Number>,
    generation: Option<Number>,
    lanes: Option<Number>,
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
            let clock = get(c"nvmlDeviceGetClockInfo").map(|f| std::mem::transmute::<_, ByKind>(f));
            let number = |name| get(name).map(|f| std::mem::transmute::<_, Number>(f));
            let power = number(c"nvmlDeviceGetPowerUsage");
            // (The older of its two names, which every driver has.)
            let held = get(c"nvmlDeviceGetCurrentClocksThrottleReasons").map(|f| std::mem::transmute::<_, Held>(f));
            let busy = get(c"nvmlDeviceGetUtilizationRates").map(|f| std::mem::transmute::<_, Busy>(f));
            let state = number(c"nvmlDeviceGetPerformanceState");
            let (generation, lanes) = (number(c"nvmlDeviceGetCurrPcieLinkGeneration"), number(c"nvmlDeviceGetCurrPcieLinkWidth"));
            (init() == SUCCESS).then_some(Nvml { count, by_index, pci, temperature, clock, power, held, busy, state, generation, lanes })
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

    fn look(&self, device: Device) -> Look {
        let number = |of: Option<Number>| {
            let mut said = 0u32;
            // SAFETY: a handle NVML gave; room for the answer.
            (unsafe { of?(device, &mut said) } == SUCCESS).then_some(said)
        };
        let clock = |which| {
            let mut mhz = 0u32;
            // SAFETY: as above.
            (unsafe { self.clock?(device, which, &mut mhz) } == SUCCESS).then_some(mhz)
        };
        let held = || {
            let mut reasons = 0u64;
            // SAFETY: as above.
            (unsafe { self.held?(device, &mut reasons) } == SUCCESS).then_some(reasons)
        };
        let busy = || {
            // (Its own, and its memory's.)
            let mut said = [0u32; 2];
            // SAFETY: as above; the structure is two numbers.
            (unsafe { self.busy?(device, &mut said) } == SUCCESS).then_some(said[0])
        };
        Look {
            celsius: self.temperature(device).and_then(plausible),
            core_mhz: clock(CLOCK_GRAPHICS),
            memory_mhz: clock(CLOCK_MEM),
            milliwatts: number(self.power),
            busy: busy(),
            state: number(self.state).filter(|&state| state <= SLOWEST),
            link: number(self.generation).zip(number(self.lanes)),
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
    fn the_log_says_what_was_answered_and_what_holds_the_clock() {
        assert_eq!(line_of(&[], None), None);
        assert_eq!(line_of(&[Look::default()], Some(true)), None, "nothing was answered");
        let a = Look {
            celsius: Some(70),
            core_mhz: Some(2600),
            memory_mhz: Some(10_500),
            milliwatts: Some(250_400),
            busy: Some(98),
            state: Some(0),
            link: Some((4, 16)),
            held: Some(0),
        };
        let b = Look { celsius: Some(74), core_mhz: Some(200), state: Some(8), link: Some((1, 16)), held: Some(0x24), ..a };
        assert_eq!(
            line_of(&[a, b], Some(false)).as_deref(),
            Some(
                "the card itself: clock 1400 MHz (200 to 2600), memory clock 10500 MHz (10500 to 10500), 250 W (250 to 250), 72 C (70 to 74), \
                 98 % busy (98 to 98), state P8 at the slowest, PCIe 1 x16 at the least; its clock is held by: power limit 1 of 2, heat (driver) 1 of 2"
            )
        );
        assert!(line_of(&[a], None).unwrap().ends_with("held by: nothing"));
        assert!(line_of(&[Look { held: Some(0x400), ..a }], None).unwrap().ends_with("held by: reasons without a name here (0x400)"));
        assert!(line_of(&[Look { held: None, ..a }], Some(true)).unwrap().ends_with("held by: not known; the PC runs on its battery"));
    }

    #[test]
    fn few_lanes_are_told_only_of_a_card_at_work() {
        let at = |lanes, state, busy| Look { link: Some((4, lanes)), state: Some(state), busy: Some(busy), ..Look::default() };
        assert_eq!(narrow(&[at(2, 0, 88); LOOKS]), Some(2));
        assert_eq!(narrow(&[at(4, 0, 50); LOOKS]), Some(4));
        assert_eq!(narrow(&[at(8, 0, 88); LOOKS]), None, "usual on laptops");
        assert_eq!(narrow(&[at(2, 0, 17); LOOKS]), None, "at rest");
        assert_eq!(narrow(&[at(2, 8, 88); LOOKS]), None, "slowed down to save power");
        assert_eq!(narrow(&[at(2, 0, 88), at(2, 0, 88), at(2, 0, 17), at(2, 0, 17)]), None, "seen too seldom");
        assert_eq!(narrow(&[at(2, 0, 88), at(2, 0, 88), at(2, 0, 88), at(16, 0, 88)]), None, "it had them all once");
        assert_eq!(narrow(&[Look { link: None, ..at(2, 0, 88) }; LOOKS]), None, "not answered");
        assert_eq!(narrow(&[]), None);
    }

    #[test]
    fn a_slow_way_to_the_pc_is_told_only_of_a_card_at_work() {
        let at = |generation, state, busy| Look { link: Some((generation, 16)), state: Some(state), busy: Some(busy), ..Look::default() };
        assert!(crawls(&[at(1, 0, 92); LOOKS]));
        assert!(!crawls(&[at(3, 0, 92); LOOKS]), "an older board");
        assert!(!crawls(&[at(1, 0, 20); LOOKS]), "at rest");
        assert!(!crawls(&[at(1, 8, 92); LOOKS]), "slowed down to save power");
        assert!(!crawls(&[at(1, 0, 92), at(1, 0, 92), at(1, 0, 20), at(1, 0, 20)]), "seen too seldom");
        assert!(!crawls(&[at(1, 0, 92), at(1, 0, 92), at(1, 0, 92), at(4, 0, 92)]), "on its way up");
        assert!(!crawls(&[Look { link: None, ..at(1, 0, 92) }; LOOKS]) && !crawls(&[]));
    }

    /// The first card NVML has here, whichever it is: only asked.
    #[test]
    fn a_card_answers_with_its_clock_and_its_link() {
        let Some(nvml) = Nvml::load() else { return };
        let mut device: Device = std::ptr::null_mut();
        // SAFETY: NVML is ready; room for the answer.
        if unsafe { (nvml.by_index)(0, &mut device) } != SUCCESS {
            return;
        }
        let look = nvml.look(device);
        println!("{}", line_of(&[look], on_battery()).expect("a card that answers"));
        assert!(look.core_mhz.is_some_and(|mhz| (1..10_000).contains(&mhz)), "{look:?}");
        assert!(look.busy.is_none_or(|busy| busy <= 100), "{look:?}");
        assert!(look.link.is_none_or(|(generation, lanes)| (1..=8).contains(&generation) && (1..=32).contains(&lanes)), "{look:?}");
    }

    #[test]
    fn the_raw_reading_tells_waiting_none_and_degrees_apart() {
        assert_eq!(reading_of(WAITING), Reading::Waiting);
        assert_eq!(reading_of(NONE), Reading::None);
        assert_eq!(reading_of(64), Reading::Celsius(64));
    }

    #[test]
    fn the_row_says_degrees_celsius_and_warns_when_hot() {
        assert_eq!(row(Reading::Celsius(64)), Some(("64 °C".to_owned(), Heat::Normal)));
        assert_eq!(row(Reading::Celsius(84)).map(|r| r.1), Some(Heat::Normal));
        assert_eq!(row(Reading::Celsius(85)).map(|r| r.1), Some(Heat::Hot));
    }

    #[test]
    fn no_source_means_no_row_and_a_source_not_read_yet_a_dash() {
        assert_eq!(row(Reading::None), None);
        assert_eq!(row(Reading::Waiting), Some(("-".to_owned(), Heat::Waiting)));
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

    #[test]
    fn the_pci_info_has_nvml_s_layout() {
        assert_eq!(size_of::<PciInfo>(), 68);
        assert_eq!(std::mem::offset_of!(PciInfo, pci_device_id), 28);
        assert_eq!(std::mem::offset_of!(PciInfo, bus_id), 36);
    }
}
