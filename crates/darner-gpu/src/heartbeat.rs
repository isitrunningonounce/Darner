//! The heartbeat: every [`every`] (60 s, `DARNER_HEARTBEAT_S`), one info
//! line with the frames of that stretch, from the times between presents:
//! the average rate, the 1% low (the slowest hundredth of the frames, their
//! mean time as a rate, as the performance panel has it), the frames over
//! 50 ms and the longest; then the card's memory as last looked at
//! (`crate::cardmem::last_figures`, no new look) and the process's private
//! bytes (`crate::host::private_bytes`, one counter read).
//!
//! Diagnostic only: nothing else reads it. Fed by the frame meter at each
//! present ([`presented`]): an uncontended lock and a push; the figures are
//! made once per line. `DARNER_HEARTBEAT_S=0` writes no line.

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
