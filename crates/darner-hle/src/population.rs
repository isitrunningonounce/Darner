//! The crowd and traffic densities (the `crowd_density` and `traffic_density`
//! options, `darner_game::settings::Target::CrowdDensity` and `TrafficDensity`):
//! how many people and vehicles the title spawns, as a share of its own.
//!
//! The title's population code asks small getters for density multipliers
//! (`darner_game::hooks::Population`), each returned as an `f32` in `xmm0`.
//! `apps/darner` `hooks.rs` `population` detours them: the getter runs as it
//! was and its return is multiplied by a scale this module keeps. The
//! detours read the scale from statics of their own crate (one RIP-relative
//! `vmulss` each, no call), which [`set_hook_targets`] hands over; every
//! change here is written through to them at once, so a change in the menu
//! reaches the next spawn decision while the title runs.
//!
//! People are three getters (the pool share, walkers and scenario people)
//! and vehicles two (on the road and parked). A group whose detours were not
//! all placed stays at the title's own 1.0: half a group scaled would skew
//! one kind of spawn against the other.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// The most a density may be: half again the title's own. More than that
/// asks the title's pools for more than they were sized for.
const MOST: f32 = 1.5;

/// The detours' own scales (`apps/darner` `hooks.rs`), as `f32` bits.
struct Targets {
    crowd_cap: &'static AtomicU32,
    crowd: &'static AtomicU32,
    traffic: &'static AtomicU32,
}

/// What was asked and which groups are hooked.
struct Population {
    crowd: AtomicU32,
    traffic: AtomicU32,
    crowd_hooked: AtomicBool,
    traffic_hooked: AtomicBool,
    targets: OnceLock<Targets>,
}

static STATE: Population = Population::new();

/// A density as asked (`None`: the title's own) made one the detours take:
/// 0 to [`MOST`], and 1 for what is not a number.
fn clamp(scale: Option<f32>) -> f32 {
    match scale {
        Some(v) if v.is_finite() => v.clamp(0.0, MOST),
        _ => 1.0,
    }
}

/// The scale of the people pool's share for a crowd density: never above 1,
/// so a density above 100% adds walkers and scenario people but never asks
/// the pool for more than it holds.
fn pool_share(crowd: f32) -> f32 {
    crowd.min(1.0)
}

impl Population {
    const fn new() -> Self {
        Self {
            crowd: AtomicU32::new(1.0_f32.to_bits()),
            traffic: AtomicU32::new(1.0_f32.to_bits()),
            crowd_hooked: AtomicBool::new(false),
            traffic_hooked: AtomicBool::new(false),
            targets: OnceLock::new(),
        }
    }

    fn crowd(&self) -> f32 {
        f32::from_bits(self.crowd.load(Ordering::Acquire))
    }

    fn traffic(&self) -> f32 {
        f32::from_bits(self.traffic.load(Ordering::Acquire))
    }

    /// What the detours multiply by: the asked densities for a hooked
    /// group, 1.0 for one that is not.
    fn effective(&self) -> (f32, f32, f32) {
        let crowd = if self.crowd_hooked.load(Ordering::Acquire) {
            self.crowd()
        } else {
            1.0
        };
        let traffic = if self.traffic_hooked.load(Ordering::Acquire) {
            self.traffic()
        } else {
            1.0
        };
        (pool_share(crowd), crowd, traffic)
    }

    /// Writes [`Self::effective`] through to the detours, once they are known.
    fn sync(&self) {
        if let Some(t) = self.targets.get() {
            let (cap, crowd, traffic) = self.effective();
            t.crowd_cap.store(cap.to_bits(), Ordering::Release);
            t.crowd.store(crowd.to_bits(), Ordering::Release);
            t.traffic.store(traffic.to_bits(), Ordering::Release);
        }
    }

    fn set_hook_targets(
        &self,
        crowd_cap: &'static AtomicU32,
        crowd: &'static AtomicU32,
        traffic: &'static AtomicU32,
    ) {
        let _ = self.targets.set(Targets {
            crowd_cap,
            crowd,
            traffic,
        });
        self.sync();
    }

    fn mark_hooked(&self, crowd: bool, traffic: bool) {
        self.crowd_hooked.store(crowd, Ordering::Release);
        self.traffic_hooked.store(traffic, Ordering::Release);
        self.sync();
    }

    fn set_crowd(&self, scale: Option<f32>) {
        self.crowd.store(clamp(scale).to_bits(), Ordering::Release);
        self.sync();
    }

    fn set_traffic(&self, scale: Option<f32>) {
        self.traffic
            .store(clamp(scale).to_bits(), Ordering::Release);
        self.sync();
    }
}

/// The detours' scales (statics of `apps/darner`): written from here on at
/// every change. Once, before the title runs.
pub fn set_hook_targets(
    crowd_cap: &'static AtomicU32,
    crowd: &'static AtomicU32,
    traffic: &'static AtomicU32,
) {
    STATE.set_hook_targets(crowd_cap, crowd, traffic);
}

/// Whether every detour of the people group (pool share, walkers, scenario
/// people) and of the vehicle group (road, parked) was placed. A group not
/// whole stays at the title's own density.
pub fn mark_hooked(crowd: bool, traffic: bool) {
    STATE.mark_hooked(crowd, traffic);
}

/// The crowd density asked (`None`: the title's own, 100%), 0 to 1.5; at once.
pub fn set_crowd(scale: Option<f32>) {
    STATE.set_crowd(scale);
}

/// The traffic density asked (`None`: the title's own, 100%), 0 to 1.5; at once.
pub fn set_traffic(scale: Option<f32>) {
    STATE.set_traffic(scale);
}

/// The crowd density asked.
pub fn crowd() -> f32 {
    STATE.crowd()
}

/// The traffic density asked.
pub fn traffic() -> f32 {
    STATE.traffic()
}

/// For the menu: why the crowd density does nothing in this run, or nothing.
pub fn crowd_status() -> String {
    if STATE.crowd_hooked.load(Ordering::Acquire) {
        String::new()
    } else {
        darner_core::i18n::text("status.population_crowd_unhooked").to_owned()
    }
}

/// For the menu: why the traffic density does nothing in this run, or nothing.
pub fn traffic_status() -> String {
    if STATE.traffic_hooked.load(Ordering::Acquire) {
        String::new()
    } else {
        darner_core::i18n::text("status.population_traffic_unhooked").to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A density is held to 0..=1.5, and what is no number is the title's
    /// own; the pool share never goes above 1.
    #[test]
    fn densities_are_held_in_range_and_the_pool_share_at_one() {
        assert_eq!(clamp(None), 1.0);
        assert_eq!(clamp(Some(-0.5)), 0.0);
        assert_eq!(clamp(Some(0.4)), 0.4);
        assert_eq!(clamp(Some(2.5)), 1.5);
        assert_eq!(clamp(Some(f32::NAN)), 1.0);
        assert_eq!(clamp(Some(f32::INFINITY)), 1.0);
        assert_eq!(pool_share(0.25), 0.25);
        assert_eq!(pool_share(1.0), 1.0);
        assert_eq!(pool_share(1.5), 1.0);
    }

    /// The detours get the asked densities only for a group that is whole;
    /// before it is (and for one that is not) they stay at 1.0.
    #[test]
    fn a_group_not_hooked_stays_at_the_titles_own() {
        static CAP: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
        static CROWD: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
        static TRAFFIC: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
        let bits = |a: &AtomicU32| f32::from_bits(a.load(Ordering::Acquire));

        let state = Population::new();
        state.set_crowd(Some(1.25));
        state.set_traffic(Some(0.5));
        state.set_hook_targets(&CAP, &CROWD, &TRAFFIC);
        assert_eq!((bits(&CAP), bits(&CROWD), bits(&TRAFFIC)), (1.0, 1.0, 1.0));

        state.mark_hooked(false, true);
        assert_eq!((bits(&CAP), bits(&CROWD), bits(&TRAFFIC)), (1.0, 1.0, 0.5));

        state.mark_hooked(true, true);
        assert_eq!((bits(&CAP), bits(&CROWD), bits(&TRAFFIC)), (1.0, 1.25, 0.5));

        // A change reaches the detours at once.
        state.set_crowd(Some(0.1));
        state.set_traffic(None);
        assert_eq!((bits(&CAP), bits(&CROWD), bits(&TRAFFIC)), (0.1, 0.1, 1.0));
    }
}
