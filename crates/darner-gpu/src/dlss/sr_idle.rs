//! Super Resolution's feature given back while Ray Reconstruction draws every frame.
//!
//! The title's upscaler dispatch makes Super Resolution's feature first, and Ray Reconstruction's
//! once its guides are there. From then on Super Resolution's only stands by, with its textures on
//! the card. It is released once Ray Reconstruction drew [`CLEAN`] dispatches in a row over
//! [`GRACE`], where the card is not large or has no room ([`room`]). Needed again within
//! [`AGAIN`], it stays from then on.
//!
//! Follows `release_idle` and `SrIdle` of Vodka 0.8.1 (skuza, GPL-3.0-or-later).

use std::sync::Mutex;
use std::time::{Duration, Instant};

const CLEAN: u32 = 4;
const GRACE: Duration = Duration::from_secs(3);
const AGAIN: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct SrIdle {
    last: u64,
    clean: u32,
    since: Option<Instant>,
    released: Option<Instant>,
    /// Released once too early: it stays.
    keep: bool,
}

/// One for all contexts: a changed setting makes a new context, not a new title.
pub(super) static IDLE: Mutex<SrIdle> = Mutex::new(SrIdle { last: 0, clean: 0, since: None, released: None, keep: false });

impl SrIdle {
    /// Ray Reconstruction drew `dispatch`: whether Super Resolution's feature goes now. `room` is
    /// asked at most once per [`GRACE`].
    pub(super) fn drew(&mut self, dispatch: u64, now: Instant, room: impl FnOnce() -> bool) -> bool {
        if self.last.checked_add(1) != Some(dispatch) {
            self.clean = 0;
            self.since = None;
        }
        self.last = dispatch;
        self.clean = self.clean.saturating_add(1);
        let since = *self.since.get_or_insert(now);
        if self.keep || self.clean < CLEAN || now.duration_since(since) < GRACE {
            return false;
        }
        self.clean = 0;
        self.since = None;
        !room()
    }

    pub(super) fn released(&mut self, now: Instant) {
        self.released = Some(now);
    }

    /// Super Resolution's feature is made.
    pub(super) fn made(&mut self, now: Instant) {
        if self.released.take().is_some_and(|at| now.duration_since(at) < AGAIN) {
            self.keep = true;
            tracing::info!("DLSS: Super Resolution was needed again soon after its release, it stays loaded from here on");
        }
    }
}

/// Whether a card with `budget` bytes for us, `used` of them in use, has room for a feature that
/// only stands by.
pub(super) fn room(budget: u64, used: u64) -> bool {
    budget >= 10 << 30 && budget.saturating_sub(used) >= 1 << 30
}

/// `DARNER_DLSS_KEEP_SR=1` (off): the feature always stays.
pub(super) fn always() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("DARNER_DLSS_KEEP_SR").is_ok_and(|v| v.trim() == "1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_after_a_steady_while_without_room() {
        let (mut idle, t) = (SrIdle::default(), Instant::now());
        for n in 1..=10 {
            assert!(!idle.drew(n, t, || false));
        }
        assert!(idle.drew(11, t + GRACE, || false));
        // With room it stays, and is asked again a while later.
        let t = t + GRACE;
        for n in 12..=20 {
            assert!(!idle.drew(n, t, || unreachable!()));
        }
        assert!(!idle.drew(21, t + GRACE, || true));
        assert!(!idle.drew(22, t + GRACE, || unreachable!()));
    }

    #[test]
    fn a_dispatch_without_ray_reconstruction_starts_over() {
        let (mut idle, t) = (SrIdle::default(), Instant::now());
        for n in 1..=10 {
            idle.drew(n, t, || false);
        }
        assert!(!idle.drew(12, t + GRACE, || unreachable!()));
    }

    #[test]
    fn needed_again_soon_it_stays() {
        let t = Instant::now();
        for (after, stays) in [(Duration::from_secs(1), true), (AGAIN, false)] {
            let mut idle = SrIdle::default();
            idle.released(t);
            idle.made(t + after);
            for n in 1..=9 {
                idle.drew(n, t, || false);
            }
            assert_eq!(!idle.drew(10, t + GRACE, || false), stays);
        }
    }

    #[test]
    fn only_a_large_card_with_free_memory_has_room() {
        assert!(room(12 << 30, 10 << 30));
        assert!(!room(12 << 30, (11 << 30) + 1));
        assert!(!room(8 << 30, 1 << 30));
    }
}
