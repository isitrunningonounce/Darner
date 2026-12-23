//! One log line when the sound work of ours falls behind, so that a player's
//! log tells which part of it did when sound crackles: the XMA decoder's
//! rounds, how long a voice with input waited for its next block with an empty
//! output ring, how long an Opus packet took from the title's call to its
//! result, or the reverb (which runs inside the title's call).
//!
//! At most one line in [`EVERY_MS`], and none while everything is in time.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

const EVERY_MS: u64 = 30_000;

/// What is timed, with how long one may take before it counts as late.
#[derive(Clone, Copy)]
pub(super) enum Part {
    /// One round of the decoder thread: at most one 256-byte output block for
    /// each voice, which lasts 2.7 ms at 48 kHz mono; a ring holds several.
    Xma,
    /// A voice's output ring empty (just enabled, or all of it read) until its
    /// next block is there, with input to decode all along.
    Refill,
    /// One packet for the Opus decoder, from the title's call to its result.
    Opus,
    /// One block of 1024 samples through the reverb.
    Reverb,
}

impl Part {
    const fn late_us(self) -> u64 {
        match self {
            Self::Xma => 4_000,
            Self::Refill | Self::Opus => 8_000,
            Self::Reverb => 2_000,
        }
    }
}

struct Count {
    worst_us: AtomicU64,
    late: AtomicU64,
}

impl Count {
    const fn new() -> Self {
        Self { worst_us: AtomicU64::new(0), late: AtomicU64::new(0) }
    }

    /// Whether `us` was late; counted if so.
    fn add(&self, us: u64, late_us: u64) -> bool {
        self.worst_us.fetch_max(us, Relaxed);
        let late = us >= late_us;
        if late {
            self.late.fetch_add(1, Relaxed);
        }
        late
    }

    /// The late ones and the longest in ms since the last call.
    fn take(&self) -> (u64, f64) {
        (self.late.swap(0, Relaxed), self.worst_us.swap(0, Relaxed) as f64 / 1000.0)
    }
}

static COUNTS: [Count; 4] = [const { Count::new() }; 4];

/// `part` took `took`.
pub(super) fn spent(part: Part, took: Duration) {
    if COUNTS[part as usize].add(took.as_micros() as u64, part.late_us()) {
        report();
    }
}

/// Whether a line is due at `now` ms, and if so none for [`EVERY_MS`] after.
fn due(next: &AtomicU64, now: u64) -> bool {
    let at = next.load(Relaxed);
    now >= at && next.compare_exchange(at, now + EVERY_MS, Relaxed, Relaxed).is_ok()
}

fn report() {
    static SINCE: OnceLock<Instant> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(EVERY_MS);
    let now = SINCE.get_or_init(Instant::now).elapsed().as_millis() as u64;
    if !due(&NEXT, now) {
        return;
    }
    let [(xma_late, xma_ms), (refill_late, refill_ms), (opus_late, opus_ms), (reverb_late, reverb_ms)] =
        COUNTS.each_ref().map(Count::take);
    tracing::info!(
        xma_late,
        xma_ms,
        refill_late,
        refill_ms,
        opus_late,
        opus_ms,
        reverb_late,
        reverb_ms,
        "sound work fell behind since the last such line (late counts and longest times)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_late_work_is_counted_and_taking_starts_over() {
        let count = Count::new();
        assert!(!count.add(1_999, 2_000));
        assert!(count.add(2_000, 2_000));
        assert!(count.add(5_500, 2_000));
        assert_eq!(count.take(), (2, 5.5));
        assert_eq!(count.take(), (0, 0.0));
    }

    #[test]
    fn a_line_is_due_once_in_an_interval() {
        let next = AtomicU64::new(EVERY_MS);
        assert!(!due(&next, EVERY_MS - 1));
        assert!(due(&next, EVERY_MS));
        assert!(!due(&next, EVERY_MS + 1));
        assert!(due(&next, 2 * EVERY_MS));
    }
}
