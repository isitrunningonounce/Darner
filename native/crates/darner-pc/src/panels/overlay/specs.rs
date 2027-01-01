//! What this PC is made of, as Darner's panel says it (its `host/specs.rs`): the processor, how fast it goes and its threads, the memory, the card.
use std::sync::OnceLock;

use windows_sys::Win32::System::Performance::*;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};

use crate::render;
use darner_core::i18n::format as tf;

/// What does not change.
struct Fixed {
    processor: String,
    megahertz: u32,
    threads: usize,
    /// How fast the memory is (millions of transfers a second), and of how many sticks.
    memory: Option<(u32, u32)>,
}

fn fixed() -> &'static Fixed {
    static FIXED: OnceLock<Fixed> = OnceLock::new();
    FIXED.get_or_init(|| Fixed {
        processor: registry_text("ProcessorNameString").map_or("unknown".into(), |name| processor(&name)),
        megahertz: registry_number("~MHz").unwrap_or(0),
        threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
        memory: firmware().and_then(|tables| sticks(tables.get(8..)?)),
    })
}

/// The processor and the memory in a line, for the log.
pub(super) fn line() -> String {
    let fixed = fixed();
    let memory = fixed.memory.map_or(String::new(), |(fast, sticks)| format!(" ({sticks} sticks, {fast} MT/s)"));
    format!("{}, {} threads, {} MHz{memory}", fixed.processor.to_uppercase(), fixed.threads, fixed.megahertz)
}

/// A processor's name without the words that every one has.
fn processor(name: &str) -> String {
    let mut name = name.to_owned();
    for word in ["(R)", "(TM)", " CPU", " Processor", " with Radeon Graphics", " w/ Radeon Graphics"] {
        name = name.replace(word, "");
    }
    plain(name.split(" @ ").next().unwrap_or_default())
}

fn card(name: &str) -> String {
    plain(&["NVIDIA ", "AMD ", "(R)", "(TM)"].iter().fold(name.to_owned(), |name, word| name.replace(word, "")))
}

fn plain(name: &str) -> String {
    let kept: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || ".-/()+,_:%".contains(c) { c } else { ' ' }).collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

const PROCESSOR: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";

fn ends(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn registry_text(value: &str) -> Option<String> {
    let (key, value, mut text, mut bytes) = (ends(PROCESSOR), ends(value), [0u16; 256], 512);
    // SAFETY: texts with an end, and room for so many bytes.
    let said = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut bytes) };
    (said == 0).then(|| String::from_utf16_lossy(text.split(|&c| c == 0).next().unwrap_or_default()))
}

fn registry_number(value: &str) -> Option<u32> {
    let (key, value, mut number, mut bytes) = (ends(PROCESSOR), ends(value), 0u32, 4);
    // SAFETY: as above.
    let said = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&raw mut number).cast(), &mut bytes) };
    (said == 0).then_some(number)
}

/// The firmware's tables (SMBIOS), with a head of eight bytes.
fn firmware() -> Option<Vec<u8>> {
    // SAFETY: how large they are, then room for as much.
    unsafe {
        let mut tables = vec![0u8; GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) as usize];
        let got = GetSystemFirmwareTable(RSMB, 0, tables.as_mut_ptr(), tables.len() as u32) as usize;
        tables.truncate(got);
        (tables.len() > 8).then_some(tables)
    }
}

/// The memory's sticks (records of type 17) in those tables: how fast, how many.
fn sticks(tables: &[u8]) -> Option<(u32, u32)> {
    let word = |s: &[u8], at: usize| s.get(at..at + 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])));
    let (mut at, mut fast, mut n) = (0, 0, 0);
    while let Some(&[kind, length]) = tables.get(at..at + 2) {
        let Some(record) = tables.get(at..at + usize::from(length)).filter(|r| r.len() >= 4) else { break };
        // (An empty place has no size.)
        if kind == 17 && !matches!(word(record, 0x0C), 0 | 0xFFFF) {
            n += 1;
            // As fast as it is set to be, or as it can be.
            let known = [word(record, 0x20), word(record, 0x15)].into_iter().find(|v| !matches!(v, 0 | 0xFFFF));
            fast = fast.max(known.unwrap_or(0));
        }
        if kind == 127 {
            break;
        }
        // (Its texts follow, up to two noughts.)
        let texts = &tables[at + record.len()..];
        let Some(end) = texts.windows(2).position(|w| w == [0, 0]) else { break };
        at += record.len() + end + 2;
    }
    (n > 0).then_some((fast, n))
}

/// One of Windows' counters, with a question of its own: an answer is the average since the question before.
struct Counter([usize; 2]);

impl Counter {
    fn of(path: &str) -> Option<Counter> {
        let (mut query, mut counter) = (std::ptr::null_mut(), std::ptr::null_mut());
        let path = ends(path);
        // SAFETY: room for both, and a text with an end.
        let good = unsafe {
            PdhOpenQueryW(std::ptr::null(), 0, &mut query) == 0
                && PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) == 0
                && PdhCollectQueryData(query) == 0
        };
        good.then_some(Counter([query as usize, counter as usize]))
    }

    fn next(&self) -> Option<f64> {
        let [query, counter] = self.0;
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: the counter made above, which stays; one thread asks it.
        unsafe {
            let good = PdhCollectQueryData(query as _) == 0 && PdhGetFormattedCounterValue(counter as _, PDH_FMT_DOUBLE, std::ptr::null_mut(), &mut value) == 0;
            (good && value.CStatus <= 1).then(|| value.Anonymous.doubleValue)
        }
    }
}

const PERFORMANCE: &str = r"\Processor Information(_Total)\% Processor Performance";

/// Has the log say every half a minute how fast the processor goes: one that is held back by its power or its heat makes everything take longer, and no
/// other line there tells that from a program with more to do.
pub(super) fn for_the_log() {
    let looks_on = || {
        let usual = f64::from(fixed().megahertz) / 1000.0;
        let Some(counter) = Counter::of(PERFORMANCE).filter(|_| usual > 0.0) else { return };
        loop {
            let looks: Vec<f64> = (0..6)
                .filter_map(|_| {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    counter.next()
                })
                .collect();
            if let Some(line) = speed(&looks, usual) {
                tracing::info!("{line}");
                // (A game nobody looks at may well let the processor rest.)
                if !crate::system::window::minimized() {
                    crate::advice::processor_goes(looks.iter().sum::<f64>() / looks.len() as f64);
                }
            }
        }
    };
    let _ = std::thread::Builder::new().name("pc-clock-log".into()).spawn(looks_on);
}

/// The log's line of some looks, in percent of the `usual` clock (GHz).
fn speed(looks: &[f64], usual: f64) -> Option<String> {
    let least = looks.iter().copied().reduce(f64::min)?;
    let mean = looks.iter().sum::<f64>() / looks.len() as f64;
    let clock = |percent: f64| usual * percent / 100.0;
    Some(format!("the processor itself: {:.2} GHz where it worked, {:.2} at the slowest ({usual:.2} stand on it)", clock(mean), clock(least)))
}

/// How fast the processor goes now, in percent of what stands on it. The first question only begins the counting, on a thread of its own: Windows takes
/// its time to load its counters.
fn performance() -> Option<f64> {
    static COUNTER: OnceLock<Option<Counter>> = OnceLock::new();
    static BEGUN: OnceLock<()> = OnceLock::new();
    BEGUN.get_or_init(|| {
        let begin = || {
            let _ = COUNTER.set(Counter::of(PERFORMANCE));
        };
        let _ = std::thread::Builder::new().name("pc-clock".into()).spawn(begin);
    });
    COUNTER.get()?.as_ref()?.next()
}

/// The panel's lines; `memory`: the PC's, in bytes.
pub(super) fn lines(memory: u64) -> Vec<String> {
    let (f, gigabytes) = (fixed(), |bytes: u64| bytes as f64 / f64::from(1 << 30));
    let clock = match (performance(), f64::from(f.megahertz) / 1000.0) {
        (_, 0.0) => String::new(),
        (Some(percent), usual) => format!("{:.2} GHz  ", usual * percent / 100.0),
        (None, usual) => format!("{}  ", tf("panel.base_clock", &[&format_args!("{usual:.2}")])),
    };
    let sticks = match f.memory {
        Some((0, n)) => format!("  {}", tf("panel.sticks", &[&n])),
        Some((fast, n)) => format!("  {fast} MT/s  {}", tf("panel.sticks", &[&n])),
        None => String::new(),
    };
    let mut lines = vec![format!("CPU {}", f.processor), format!("CPU {clock}{}", tf("panel.threads", &[&f.threads])), format!("RAM {:.0} GB{sticks}", gigabytes(memory))];
    lines.extend(render::card_name().map(|name| format!("GPU {}  {:.0} GB", card(&name), gigabytes(render::card_memory()))));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_says_how_fast_the_processor_goes() {
        assert_eq!(speed(&[200.0, 100.0, 60.0], 2.0).unwrap(), "the processor itself: 2.40 GHz where it worked, 1.20 at the slowest (2.00 stand on it)");
        assert_eq!(speed(&[], 2.0), None);
        // This PC's own, after some work.
        let counter = Counter::of(PERFORMANCE).expect("Windows' counter");
        let began = std::time::Instant::now();
        while began.elapsed().as_millis() < 1200 {
            std::hint::spin_loop();
        }
        let percent = counter.next().expect("an answer");
        assert!((5.0..1000.0).contains(&percent), "{percent}");
    }

    #[test]
    fn names_are_short() {
        assert_eq!(processor("AMD Ryzen 7 7800X3D 8-Core Processor           "), "AMD Ryzen 7 7800X3D 8-Core");
        assert_eq!(processor("Intel(R) Core(TM) i9-14900K CPU @ 3.20GHz"), "Intel Core i9-14900K");
        assert_eq!(card("NVIDIA GeForce RTX 5090 [x]"), "GeForce RTX 5090 x");
    }

    #[test]
    fn the_firmware_knows_the_sticks() {
        // Two sticks with an empty place between them, and the end.
        let mut tables = Vec::new();
        for size in [16384u16, 0, 16384] {
            let mut record = vec![0u8; 0x28];
            (record[0], record[1]) = (17, 0x28);
            record[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
            record[0x15..0x17].copy_from_slice(&6000u16.to_le_bytes());
            record[0x20..0x22].copy_from_slice(&5600u16.to_le_bytes());
            tables.extend(record);
            tables.extend([b'A', 0, 0]);
        }
        tables.extend([127, 4, 0, 0, 0, 0]);
        assert_eq!(sticks(&tables), Some((5600, 2)));
        assert_eq!((sticks(&tables[..30]), sticks(&[])), (None, None));
        assert!(lines(32 << 30)[2].starts_with("RAM 32 GB"));
    }
}
