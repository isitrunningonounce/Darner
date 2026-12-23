//! What the player wants of the finished picture (`docs/PC_RENDER.md`, "Present"): the present's draw goes by it ([`super::screen`]).
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// In EV, the bits of it.
static EXPOSURE: AtomicU32 = AtomicU32::new(0);

/// The picture under the interface is brighter by so many EV (0: as the engine made it).
pub(crate) fn set_exposure(ev: f32) {
    EXPOSURE.store(if ev.is_finite() { ev.clamp(-2.0, 2.0) } else { 0.0 }.to_bits(), Relaxed);
}

/// All of it, as it is for one present.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Wanted {
    /// EV.
    pub(super) exposure: f32,
}

impl Wanted {
    pub(super) fn now() -> Wanted {
        Wanted { exposure: f32::from_bits(EXPOSURE.load(Relaxed)) }
    }

    /// What light is multiplied by; exactly 1: nothing is done to it.
    pub(super) fn times(&self) -> f32 {
        self.exposure.exp2()
    }
}
