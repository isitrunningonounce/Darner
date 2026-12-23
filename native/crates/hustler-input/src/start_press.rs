//! The start screen answered for the player (`LARP_SKIP_START=1`, F1's "Skip start screen"): where the game waits for A before it loads anything, A is
//! pressed for a moment every two seconds until the world is drawn, not while a panel of ours is open. From Darner's `gameinput.rs`.
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::pad::{A, PadState};

const EVERY: Duration = Duration::from_secs(2);
/// At the end of each period, so the first frame never has a button down already.
const HELD: Duration = Duration::from_millis(200);

/// 0: the environment has not been asked; 1: no; 2: yes.
static WANTED: AtomicU8 = AtomicU8::new(0);

/// From the menu, for this run.
pub fn want(on: bool) {
    WANTED.store(1 + u8::from(on), Relaxed);
}

fn wanted() -> bool {
    if WANTED.load(Relaxed) == 0 {
        let on = std::env::var("LARP_SKIP_START").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("input: the start screen is answered for the player, A every 2 s until the world is drawn");
        }
        want(on);
    }
    WANTED.load(Relaxed) == 2
}

fn down(since: Duration, world: bool, out: bool) -> bool {
    !world && !out && since.as_millis() % EVERY.as_millis() >= (EVERY - HELD).as_millis()
}

pub(crate) fn over(pad: PadState, world: bool, out: bool) -> PadState {
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    if world || !wanted() || !down(BEGAN.get_or_init(Instant::now).elapsed(), world, out) {
        return pad;
    }
    PadState { buttons: pad.buttons | A, ..pad }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_every_two_seconds_until_the_world_is_there() {
        let at = |ms, world, out| down(Duration::from_millis(ms), world, out);
        assert!(!at(0, false, false) && !at(1799, false, false) && at(1800, false, false) && at(1999, false, false) && !at(2000, false, false));
        assert!(at(3900, false, false) && !at(3900, true, false) && !at(3900, false, true));
    }
}
