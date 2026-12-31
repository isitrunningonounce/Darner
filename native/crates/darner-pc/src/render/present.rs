//! The end of a frame: which of the engine's contexts ends it, and whether it is time to say something in the log. (What the window shows then:
//! [`super::screen`].)
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::title::get;

/// And no sooner than this after the last: at 120 fps they would come every 2.5 s.
const APART: Duration = Duration::from_secs(5);

/// The graphics context, in the engine's thread-local data.
const CONTEXT: usize = 0x12a8;

pub(super) struct FrameEnd {
    frames: AtomicU64,
    /// Lines in the log every so many frames, and so long after the last ones.
    every: u64,
    apart: Duration,
    began: Instant,
    /// The frame that had the last ones, and when (milliseconds since the beginning).
    last: [AtomicU64; 2],
}

impl FrameEnd {
    pub(super) fn new() -> FrameEnd {
        let every = std::env::var("DARNER_PC_RENDER_EVERY").ok().and_then(|v| v.trim().parse().ok());
        // (Who asks for a number of frames gets that.)
        let apart = if every.is_some() { Duration::ZERO } else { APART };
        FrameEnd { frames: AtomicU64::new(0), every: u64::max(every.unwrap_or(300), 1), apart, began: Instant::now(), last: Default::default() }
    }

    /// The graphics context of the calling thread.
    pub(super) fn context(&self) -> usize {
        match crate::engine::thread_block() {
            0 => 0,
            // SAFETY: the engine's data of a thread that draws.
            block => unsafe { get::<usize>(block + CONTEXT) },
        }
    }

    /// Whether this frame is one to say something after.
    pub(super) fn says(&self) -> bool {
        self.says_at(self.began.elapsed())
    }

    fn says_at(&self, now: Duration) -> bool {
        let (frame, now) = (self.frames.fetch_add(1, Relaxed) + 1, now.as_millis() as u64);
        let [last, then] = [0, 1].map(|i| self.last[i].load(Relaxed));
        let says = frame - last >= self.every && now.saturating_sub(then) >= self.apart.as_millis() as u64;
        if says {
            self.last[0].store(frame, Relaxed);
            self.last[1].store(now, Relaxed);
        }
        says
    }

    pub(super) fn line(&self) -> String {
        let frames = self.frames.load(Relaxed);
        format!("{frames} frames, {:.0} s", self.began.elapsed().as_secs_f64())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frames that say something, of 3000 that each take `ms`.
    fn those(apart: Duration, ms: u64) -> Vec<u64> {
        let end = FrameEnd { frames: AtomicU64::new(0), every: 300, apart, began: Instant::now(), last: Default::default() };
        (1..=3000).filter(|n| end.says_at(Duration::from_millis(n * ms))).collect()
    }

    #[test]
    fn lines_come_every_300_frames_but_not_within_five_seconds() {
        let every = |n: u64| (1..=3000 / n).map(|i| i * n).collect::<Vec<_>>();
        assert_eq!(those(APART, 25), every(300));
        assert_eq!(those(APART, 5), every(1000));
        assert_eq!(those(Duration::ZERO, 5), every(300));
    }
}
