//! How long reads wait for a worker, in every build: which waits are too
//! long ([`is_old`]), and a line in the log when there were any ([`report`]).
//! It names no file.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// The first class of the title's high-priority queues (high, real-time).
pub(super) const HIGH_CLASS: usize = 2;
/// A read has waited too long from here on, in a queue of low or normal
/// priority and in a high-priority one. Ported from another fork (NOTICE.md).
const OLD: Duration = Duration::from_millis(25);
const OLD_HIGH: Duration = Duration::from_millis(8);

/// Whether a read of a queue of `class` that `waited` from its Submit to a
/// worker has waited too long.
pub(super) fn is_old(class: usize, waited: Duration) -> bool {
    waited >= if class >= HIGH_CLASS { OLD_HIGH } else { OLD }
}

/// Reads started, those of them that were old, and the longest wait in
/// microseconds, since the last report.
static STARTED: AtomicU64 = AtomicU64::new(0);
static WAITED_LONG: AtomicU64 = AtomicU64::new(0);
static LONGEST_US: AtomicU64 = AtomicU64::new(0);

/// A worker takes a read that `waited`.
pub(super) fn started(old: bool, waited: Duration) {
    STARTED.fetch_add(1, Relaxed);
    if old {
        WAITED_LONG.fetch_add(1, Relaxed);
        LONGEST_US.fetch_max(waited.as_micros() as u64, Relaxed);
    }
}

/// The line, with the GPU side's report every five seconds
/// (`darner_gpu::on_every_report`): only when a read waited too long.
pub(super) fn report() {
    let [started, old, longest_us] = [&STARTED, &WAITED_LONG, &LONGEST_US].map(|n| n.swap(0, Relaxed));
    if let Some(line) = line(started, old, longest_us) {
        tracing::info!("{line}");
    }
}

fn line(started: u64, old: u64, longest_us: u64) -> Option<String> {
    (old != 0).then(|| {
        format!(
            "dstorage waits: of {started} reads started since the last report, {old} had waited {} ms or more \
             ({} ms in a high-priority queue); the longest wait {:.1} ms",
            OLD.as_millis(),
            OLD_HIGH.as_millis(),
            longest_us as f64 / 1e3
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_is_old_sooner_in_a_high_priority_queue() {
        for (class, ms, old) in
            [(0, 24, false), (0, 25, true), (1, 24, false), (1, 25, true), (2, 7, false), (2, 8, true), (3, 7, false), (3, 8, true)]
        {
            assert_eq!(is_old(class, Duration::from_millis(ms)), old, "class {class}, {ms} ms");
        }
    }

    #[test]
    fn the_line_is_written_only_when_a_read_waited_long() {
        assert_eq!(line(400, 0, 0), None);
        assert_eq!(
            line(412, 37, 143_260).as_deref(),
            Some(
                "dstorage waits: of 412 reads started since the last report, 37 had waited 25 ms or more \
                 (8 ms in a high-priority queue); the longest wait 143.3 ms"
            )
        );
    }
}
