//! The game goes slowly while nobody plays (`docs/PC_RENDER.md`, "Pace"): paused and not touched for as long as the player set, it begins only a few
//! frames a second, until something is touched or it goes on. All this does is wait: the card's clocks and Windows' power plan are nobody's business
//! here. From Darner's `pauseidle.rs` (GPL-3.0-or-later).
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// So many frames a second it makes then.
pub(super) const RATE: u32 = 5;
/// Seconds; nought: never.
static AFTER: AtomicU64 = AtomicU64::new(0);
static RESTS: AtomicBool = AtomicBool::new(false);

pub(crate) fn set(after: Duration) {
    AFTER.store(after.as_secs(), Relaxed);
}

/// `itself`: F1's benchmark plays. (It holds the keys and pads as an open panel does, and nobody touches them.)
fn would_rest(itself: bool, after: u64, untouched: Option<Duration>, paused: impl FnOnce() -> bool) -> bool {
    !itself && after > 0 && untouched.is_some_and(|time| time.as_secs() >= after) && paused()
}

/// Whether it rests now.
pub(super) fn rests() -> bool {
    let after = AFTER.load(Relaxed);
    if after == 0 && !RESTS.load(Relaxed) {
        return false;
    }
    let paused = || super::frames::world_drawn() && (crate::panels::open() || darner_input::paused());
    let now = would_rest(crate::scene::bench::runs(), after, darner_input::untouched_for(), paused);
    if RESTS.swap(now, Relaxed) != now {
        tracing::info!("the game {}", if now { "is paused and nobody touches it: 5 frames a second" } else { "goes on at its own pace" });
    }
    now
}

/// Somebody touches a pad, a key or the mouse. (Asked while it waits: at so few frames a second a press may be over before the next one.)
pub(super) fn stirs() -> bool {
    RESTS.load(Relaxed) && darner_input::stirs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_rests_only_when_paused_and_left_alone_for_long_enough() {
        let after = |s| Some(Duration::from_secs(s));
        assert!(would_rest(false, 60, after(60), || true));
        assert!(!would_rest(true, 60, after(60), || true), "the benchmark measures");
        assert!(!would_rest(false, 60, after(59), || true) && !would_rest(false, 60, after(90), || false));
        // (Nothing touched yet: nobody has paused it either.)
        assert!(!would_rest(false, 60, None, || true));
        assert!(!would_rest(false, 0, after(9999), || unreachable!()));
    }
}
