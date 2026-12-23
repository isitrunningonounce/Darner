//! The heartbeat: every [`every`] (60 s, `DARNER_HEARTBEAT_S`), one info
//! line with the frames of that stretch, from the times between presents:
//! the average rate, the 1% low (the slowest hundredth of the frames, their
//! mean time as a rate, as the performance panel has it), the frames over
//! 50 ms and the longest; then the card's memory as last looked at
//! (`crate::cardmem::last_figures`, no new look) and the process's private
//! bytes (`crate::host::private_bytes`, one counter read). A second line has the
//! PC's memory: what of the process is in it, what is free, the commit left, and
//! what Windows read back from disk in the stretch ([`pages_read`]). A third, on NVIDIA
//! cards, has the card's heat, clocks and power (`crate::host::temps::since_last`).
//! A last one, from a thread of its own, has Windows' count of the process's card memory and
//! what of it lies in the PC's memory, and what other programs leave of the card ([`windows_count`]).
//!
//! Diagnostic only: nothing else reads it. Fed by the frame meter at each
//! present ([`presented`]): an uncontended lock and a push; the figures are
//! made once per line. `DARNER_HEARTBEAT_S=0` writes no line.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A long frame, µs.
const LONG_US: u32 = 50_000;
/// Gaps kept for one line, at most (at 1000 frames a second, 5 minutes).
const KEPT: usize = 300_000;

struct Beat {
    since: Instant,
    /// The times between presents since `since`, µs.
    gaps: Vec<u32>,
}

static BEAT: Mutex<Option<Beat>> = Mutex::new(None);

/// The stretch a line covers (`DARNER_HEARTBEAT_S`, whole seconds, default
/// 60); `None` with `0`: no line.
fn every() -> Option<Duration> {
    static EVERY: OnceLock<Option<Duration>> = OnceLock::new();
    *EVERY.get_or_init(|| {
        let every = every_from(std::env::var("DARNER_HEARTBEAT_S").ok().as_deref());
        match every {
            Some(d) => tracing::info!("heartbeat: a line every {} s (DARNER_HEARTBEAT_S)", d.as_secs()),
            None => tracing::info!("heartbeat: off (DARNER_HEARTBEAT_S=0)"),
        }
        every
    })
}

/// [`every`] from the variable's value (`None`: unset, or not a number: 60 s).
fn every_from(value: Option<&str>) -> Option<Duration> {
    match value.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(0) => None,
        Some(s) => Some(Duration::from_secs(s)),
        None => Some(Duration::from_secs(60)),
    }
}

/// The present at `now` came `gap` after the one before. Called by the
/// frame meter.
pub(crate) fn presented(now: Instant, gap: Duration) {
    let Some(every) = every() else { return };
    let mut guard = BEAT.lock().unwrap_or_else(|e| e.into_inner());
    let b = guard.get_or_insert_with(|| Beat { since: now, gaps: Vec::new() });
    if b.gaps.len() < KEPT {
        b.gaps.push(gap.as_micros().min(u128::from(u32::MAX)) as u32);
    }
    let took = now.saturating_duration_since(b.since);
    if took < every {
        return;
    }
    let mut gaps = std::mem::take(&mut b.gaps);
    b.since = now;
    drop(guard);
    let memory = crate::cardmem::last_figures().map(|f| (f.used, f.budget));
    let private = crate::host::private_bytes();
    tracing::info!("{}", line(&mut gaps, took, memory, private));
    if let Some(f) = crate::memguard::figures_now() {
        static READ: Mutex<Option<u32>> = Mutex::new(None);
        let read = pages_read();
        let before = std::mem::replace(&mut *READ.lock().unwrap_or_else(|e| e.into_inner()), read);
        let read = before.zip(read).map(|(before, now)| now.wrapping_sub(before));
        tracing::info!("{}", memory_line(crate::ramtrim::working_set(), f.free_physical, f.physical, f.free_commit, read));
    }
    if let Some(card) = crate::host::temps::since_last() {
        tracing::info!("{card}");
    }
    overlays();
    windows_count();
}

/// Says where Windows has the process's card memory now, from a thread of its own (the
/// counters take a while to load). Windows moves memory off a full card without a word to
/// the process: the frame rate falls and no other line here shows why.
fn windows_count() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    let started = std::thread::Builder::new().name("darner-card-count".to_owned()).spawn(|| {
        if let Some(host) = crate::host::host() {
            // SAFETY: a plain query of a live device.
            let luid = unsafe { host.device.GetAdapterLuid() };
            if let (Some(there), Some([_, shared])) = (crate::host::specs::process_card_memory(luid), host.video_memory_groups()) {
                let whole = crate::host::specs::card(host).map_or(0, |(_, bytes)| bytes);
                tracing::info!("{}", windows_line(there, shared[1], whole));
            }
        }
        BUSY.store(false, Ordering::Relaxed);
    });
    if started.is_err() {
        BUSY.store(false, Ordering::Relaxed);
    }
}

/// The line for Windows' count (bytes of the game on the card, in the PC's memory, and of
/// all programs on the card) beside `asked`, what the process put in the PC's memory itself,
/// and the card's `whole` memory. What the others leave can be less than the budget Windows
/// names: in two logged runs memory went out where the use reached it, under that budget.
fn windows_line([card, pc, all]: [u64; 3], asked: u64, whole: u64) -> String {
    let others = all.saturating_sub(card);
    format!(
        "heartbeat card memory by Windows' count: {} MB on the card, {} MB in the PC's memory, {} MB more there than the game \
         put there itself; other programs have {} MB of the card's {}, which leaves the game {} MB",
        card >> 20,
        pc >> 20,
        pc.saturating_sub(asked) >> 20,
        others >> 20,
        whole >> 20,
        whole.saturating_sub(others) >> 20,
    )
}

/// The heartbeat's second line: the PC's memory (bytes) and the pages `read` back from disk
/// since the last line, if known.
fn memory_line(working: u64, free: u64, all: u64, commit: u64, read: Option<u32>) -> String {
    let read = read.map_or_else(|| "not known yet".to_owned(), |pages| format!("{} MB", (u64::from(pages) * 4096) >> 20));
    format!(
        "heartbeat memory: {} MB of the process in the PC's memory, {} of {} MB free, {} MB of commit left; read back from disk by Windows, all programs: {read}",
        working >> 20,
        free >> 20,
        all >> 20,
        commit >> 20,
    )
}

/// The pages Windows has read from disk because a program touched them (hard faults; mapped
/// files and the page file, all programs, since the PC started; wraps around). The process's
/// own count is not to be had without a look at every process. `None` where the call fails.
#[cfg(windows)]
fn pages_read() -> Option<u32> {
    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: i32, info: *mut core::ffi::c_void, len: u32, wrote: *mut u32) -> i32;
    }
    /// `SystemPerformanceInformation`, and `PageReadCount` in its answer, in words (looked up
    /// on Windows 11 against the counter "Memory: Pages Input").
    const CLASS: i32 = 2;
    const PAGE_READ_COUNT: usize = 20;
    // (Newer versions of Windows answer with more fields behind the older ones.)
    let mut info = [0u64; 128];
    let mut wrote = 0u32;
    // SAFETY: a buffer of the size said, larger than any version's answer.
    let status = unsafe {
        NtQuerySystemInformation(CLASS, info.as_mut_ptr().cast(), size_of_val(&info) as u32, &mut wrote)
    };
    let word = info.get(PAGE_READ_COUNT / 2)?;
    (status >= 0 && wrote as usize > PAGE_READ_COUNT * 4).then_some(*word as u32)
}

#[cfg(not(windows))]
fn pages_read() -> Option<u32> {
    None
}

/// Overlay programs whose libraries hook the presents from inside the process, by the
/// library's file name: what support asks about first when frames stutter or the frame
/// rate is lower than it should be.
const OVERLAYS: &[(&str, &str)] = &[
    ("GameOverlayRenderer64.dll", "Steam overlay"),
    ("DiscordHook64.dll", "Discord overlay"),
    ("RTSSHooks64.dll", "RivaTuner Statistics Server"),
    ("graphics-hook64.dll", "OBS game capture"),
    ("nvspcap64.dll", "NVIDIA overlay (ShadowPlay)"),
];

/// At each heartbeat: says which [`OVERLAYS`] are loaded, when that differs from the last
/// line (one line at the first heartbeat if any is, none while it stays the same).
fn overlays() {
    static LAST: Mutex<Option<Vec<&'static str>>> = Mutex::new(None);
    let now: Vec<&'static str> = OVERLAYS.iter().filter(|(file, _)| loaded(file)).map(|&(_, name)| name).collect();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(text) = overlays_line(last.as_deref(), &now) {
        tracing::info!("{text}");
    }
    *last = Some(now);
}

/// The line for overlays `now`, after `last` (`None`: the first look), if one is due.
fn overlays_line(last: Option<&[&str]>, now: &[&str]) -> Option<String> {
    if last.map_or(now.is_empty(), |l| l == now) {
        return None;
    }
    Some(if now.is_empty() {
        "overlays: none hooked into the game now".to_owned()
    } else {
        format!("overlays: hooked into the game: {}", now.join(", "))
    })
}

#[cfg(windows)]
fn loaded(file: &str) -> bool {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    let wide: Vec<u16> = file.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: a NUL-terminated name; the handle is only tested, not kept.
    !unsafe { GetModuleHandleW(wide.as_ptr()) }.is_null()
}

#[cfg(not(windows))]
fn loaded(_: &str) -> bool {
    false
}

/// The heartbeat's text for the gaps of a stretch of `took`, with the
/// card's memory (used, budget) if looked at, and the private bytes.
fn line(gaps: &mut [u32], took: Duration, memory: Option<(u64, u64)>, private: u64) -> String {
    let (low, long, longest) = frames(gaps);
    format!(
        "heartbeat: last {} s: {:.1} fps average, 1% low {:.1} fps, {long} frames over 50 ms (longest {} ms); {}; private {} MB",
        took.as_secs(),
        gaps.len() as f64 / took.as_secs_f64().max(1e-9),
        low,
        longest / 1000,
        match memory {
            Some((used, budget)) => format!("card memory {} of {} MB", used >> 20, budget >> 20),
            None => "card memory not looked at yet".to_owned(),
        },
        private >> 20,
    )
}

/// Of frame gaps (µs, reordered): the 1% low as a rate (the mean of the
/// slowest hundredth), the count over [`LONG_US`] and the longest.
fn frames(gaps: &mut [u32]) -> (f64, usize, u32) {
    if gaps.is_empty() {
        return (0.0, 0, 0);
    }
    let long = gaps.iter().filter(|&&g| g > LONG_US).count();
    let k = gaps.len().div_ceil(100);
    gaps.select_nth_unstable_by(k - 1, |a, b| b.cmp(a));
    let slowest = &gaps[..k];
    let mean = slowest.iter().map(|&g| u64::from(g)).sum::<u64>() as f64 / k as f64;
    let longest = slowest.iter().copied().max().unwrap_or(0);
    (if mean > 0.0 { 1e6 / mean } else { 0.0 }, long, longest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slowest_hundredth_and_long_frames() {
        let mut gaps: Vec<u32> = std::iter::repeat_n(10_000, 198).chain([60_000, 100_000]).collect();
        let (low, long, longest) = frames(&mut gaps);
        assert_eq!((long, longest), (2, 100_000));
        assert!((low - 1e6 / 80_000.0).abs() < 1e-6, "{low}");
        assert_eq!(frames(&mut []), (0.0, 0, 0));
    }

    #[test]
    fn the_interval_is_60_s_unless_set_and_0_is_off() {
        assert_eq!(every_from(None), Some(Duration::from_secs(60)));
        assert_eq!(every_from(Some("x")), Some(Duration::from_secs(60)));
        assert_eq!(every_from(Some(" 20 ")), Some(Duration::from_secs(20)));
        assert_eq!(every_from(Some("0")), None);
    }

    #[test]
    fn overlays_are_said_once_and_on_change() {
        assert_eq!(overlays_line(None, &[]), None, "none at the first look: no line");
        assert_eq!(overlays_line(None, &["Steam overlay"]).as_deref(), Some("overlays: hooked into the game: Steam overlay"));
        assert_eq!(overlays_line(Some(&["Steam overlay"]), &["Steam overlay"]), None, "unchanged: no line");
        assert_eq!(overlays_line(Some(&["Steam overlay"]), &[]).as_deref(), Some("overlays: none hooked into the game now"));
    }

    #[test]
    fn the_memory_line_says_what_was_read_back() {
        let text = memory_line(4 << 30, 2 << 30, 16 << 30, 6 << 30, Some(512));
        assert_eq!(
            text,
            "heartbeat memory: 4096 MB of the process in the PC's memory, 2048 of 16384 MB free, 6144 MB of commit left; \
             read back from disk by Windows, all programs: 2 MB"
        );
        assert!(memory_line(0, 0, 0, 0, None).ends_with("not known yet"));
    }

    #[test]
    fn the_windows_count_says_what_was_moved_out() {
        assert_eq!(
            windows_line([8723 << 20, 2147 << 20, 11_130 << 20], 1333 << 20, 11_943 << 20),
            "heartbeat card memory by Windows' count: 8723 MB on the card, 2147 MB in the PC's memory, 814 MB more there \
             than the game put there itself; other programs have 2407 MB of the card's 11943, which leaves the game 9536 MB"
        );
        assert!(windows_line([0, 1 << 20, 0], 2 << 20, 0).contains(" 0 MB more"));
    }

    #[test]
    fn the_line_says_what_it_has() {
        let mut gaps = vec![20_000u32; 100];
        let text = line(&mut gaps, Duration::from_secs(2), Some((3 << 30, 8 << 30)), 5 << 30);
        assert_eq!(
            text,
            "heartbeat: last 2 s: 50.0 fps average, 1% low 50.0 fps, 0 frames over 50 ms (longest 20 ms); card memory \
             3072 of 8192 MB; private 5120 MB"
        );
        let text = line(&mut [], Duration::from_secs(2), None, 0);
        assert!(text.contains("card memory not looked at yet"), "{text}");
    }
}
