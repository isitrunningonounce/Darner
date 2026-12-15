//! Frame generation paused while the title plays a movie (`DARNER_MOVIE_GATE=1`,
//! F1 > Frame generation > Frame gen paused in movies; Darner's movie gate). Off
//! by default, as in Darner: in the world the title works its Bink player about
//! once a present (194 Bink signs in five seconds, two movies left open, RTX
//! 5080), so on it may hold frame generation off for long stretches.
//!
//! Frame generation interpolates the still letterbox edges of a video and makes
//! the black borders flicker, so it is held off for the presents classed as a
//! movie only; the upscaler and the frame generation choice are untouched. The
//! title's Bink player (`darner-hle`'s `bink`) tells us when a movie opens,
//! closes and is worked on ([`bink_movie_opened`], [`bink_movie_closed`],
//! [`note_bink_movie`]); each sign renews a lease counted in presents, with a
//! wall-clock cap on the idle part. The class is decided once at the title's
//! present ([`take`]) and read by both frame generation paths there
//! ([`held_now`]).
//!
//! A present whose 3D scene was upscaled lately ([`scene_upscaled`]) is play,
//! not a full-screen movie, whatever Bink handles are open: a looping in-world
//! video (a television, a screen behind the menu) decodes every frame and held
//! frame generation off for whole sessions in Darner (#1579, #1600).
//! `DARNER_MOVIE_GATE_SCENE=0`: the gate ignores the scene.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::time::{Duration, Instant};

/// How many title presents after the last sign of a movie frame generation
/// stays off. A movie decoder can hold a plane for several presents.
const HOLD_PRESENTS: u64 = 4;
/// A Bink handle can stay open long after its last frame. Every Bink sign
/// extends this lease; quiet handles stop holding frame generation off. The
/// present part keeps the class steady at high rates (the menu presents at
/// 250 a second), the wall-clock part caps the tail at 5 s from the last sign
/// at the world's low rates (12 a second).
const IDLE_PRESENTS: u64 = 1200;
const IDLE_MS: u64 = 5000;
/// How recent an upscaling of the scene keeps the gate open: a few frames at
/// the slowest rates the title plays at.
const SCENE_UPSCALED_MS: u64 = 250;

/// The title's presents classed so far.
static PRESENTS: AtomicU64 = AtomicU64::new(0);
/// The lease the Bink signs keep.
static LEASE: Lease = Lease::new();
/// Movies open (counted for the log only: the gate goes by the lease).
static OPEN: AtomicUsize = AtomicUsize::new(0);
static TAKES: AtomicU64 = AtomicU64::new(0);
/// Whether the title says a cutscene is playing (`darner-hle`'s trainer asks it
/// a few times a second while `DARNER_CUTSCENE_GATE` is on).
static CUTSCENE: AtomicBool = AtomicBool::new(false);
/// The class of the last present ([`held_now`]).
static HELD: AtomicBool = AtomicBool::new(false);
/// When the scene was last upscaled.
static UPSCALED: Mutex<Option<Instant>> = Mutex::new(None);

/// Milliseconds since the first call, for the leases.
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// `DARNER_CUTSCENE_GATE=1` (F1 > Frame generation > Frame gen paused in cutscenes):
/// frame generation is held off while the title's own cutscene check says one plays.
/// Unlike the movie gate it does not go by the Bink player, which the world works on
/// nearly every frame, so it pauses only real cutscenes. Needs the trainer's script
/// functions (build 1.0.2.1).
pub fn cutscene_gate_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = darner_core::switch::on("DARNER_CUTSCENE_GATE");
        if on {
            tracing::info!("frame generation pauses during cutscenes (DARNER_CUTSCENE_GATE=1)");
        }
        on
    })
}

/// The title's cutscene check, as last asked.
pub fn set_cutscene(playing: bool) {
    if CUTSCENE.swap(playing, AcqRel) != playing {
        tracing::info!(playing, "cutscene gate: frame generation {}", if playing { "paused" } else { "back" });
    }
}

/// `DARNER_MOVIE_GATE=1`: frame generation is held off for presents classed as a movie.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = darner_core::switch::on("DARNER_MOVIE_GATE");
        if on {
            tracing::info!("frame generation pauses while the title plays a movie (DARNER_MOVIE_GATE=1)");
        }
        on
    })
}

/// Until when presents are a movie's: the last sign's present plus
/// [`HOLD_PRESENTS`], and the idle tail's present and time.
struct Lease {
    until: AtomicU64,
    idle_until: AtomicU64,
    idle_until_ms: AtomicU64,
}

impl Lease {
    const fn new() -> Lease {
        Lease { until: AtomicU64::new(0), idle_until: AtomicU64::new(0), idle_until_ms: AtomicU64::new(0) }
    }

    /// The lease taken from present `at`, never shortened: several threads can
    /// note a sign for the same or an older present.
    fn note(&self, at: u64, ms: u64) {
        self.until.fetch_max(at.saturating_add(HOLD_PRESENTS), AcqRel);
        self.idle_until.fetch_max(at.saturating_add(IDLE_PRESENTS), AcqRel);
        self.idle_until_ms.fetch_max(ms.saturating_add(IDLE_MS), AcqRel);
    }

    /// Whether present `at` (at `ms`) is a movie's.
    fn movie(&self, at: u64, ms: u64) -> bool {
        at <= self.until.load(Acquire) || (at <= self.idle_until.load(Acquire) && ms <= self.idle_until_ms.load(Acquire))
    }
}

/// The title's Bink player worked on a movie frame (or holds a skipped one).
pub fn note_bink_movie() {
    LEASE.note(PRESENTS.load(Acquire), now_ms());
}

/// The title opened a Bink movie.
pub fn bink_movie_opened() {
    OPEN.fetch_add(1, Relaxed);
    note_bink_movie();
}

/// The title closed a Bink movie: a short lease more, so that its last frame
/// still shown is classed as a movie.
pub fn bink_movie_closed() {
    let _ = OPEN.fetch_update(AcqRel, Acquire, |n| n.checked_sub(1));
    note_bink_movie();
}

/// The title's 3D scene was upscaled by ours now (`crate::dlssfg::dispatched`).
pub(crate) fn scene_upscaled() {
    if on() {
        *UPSCALED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }
}

fn scene_upscaled_lately() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("DARNER_MOVIE_GATE_SCENE").is_none_or(|v| v != "0")) {
        return false;
    }
    let last = *UPSCALED.lock().unwrap_or_else(|e| e.into_inner());
    last.is_some_and(|at| at.elapsed() <= Duration::from_millis(SCENE_UPSCALED_MS))
}

/// At the title's present, once each: whether frame generation is held off for
/// it. Always `false` without `DARNER_MOVIE_GATE=1`.
pub(crate) fn take() -> bool {
    let at = PRESENTS.fetch_add(1, AcqRel) + 1;
    let cutscene = CUTSCENE.load(Acquire) && cutscene_gate_on();
    let movie = on() && LEASE.movie(at, now_ms()) && !scene_upscaled_lately();
    let held = movie || cutscene;
    if movie {
        let n = TAKES.fetch_add(1, Relaxed) + 1;
        if n == 1 || n.is_power_of_two() && n >= 1024 {
            tracing::info!(presents = n, open = OPEN.load(Relaxed), "frame generation held off for a movie (DARNER_MOVIE_GATE)");
        }
    }
    HELD.store(held, Relaxed);
    held
}

/// The class [`take`] gave the present being made.
pub(crate) fn held_now() -> bool {
    HELD.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sign holds the next presents, an older sign does not shorten a longer
    /// lease, and the idle part ends at its time or at its count.
    #[test]
    fn a_sign_holds_a_few_presents_and_the_idle_tail_runs_out() {
        let lease = Lease::new();
        let base = 10_000;
        assert!(!lease.movie(base, 0) || base <= HOLD_PRESENTS);
        lease.note(base, 1_000);
        assert!(lease.movie(base + HOLD_PRESENTS, 1_000));
        assert!(lease.movie(base + HOLD_PRESENTS + 1, 1_000 + IDLE_MS));
        assert!(!lease.movie(base + HOLD_PRESENTS + 1, 1_000 + IDLE_MS + 1));
        assert!(!lease.movie(base + IDLE_PRESENTS + 1, 1_000));
        lease.note(base - 100, 0);
        assert!(lease.movie(base + HOLD_PRESENTS, 1_000));
        assert!(!lease.movie(base + HOLD_PRESENTS + 1, 1_000 + IDLE_MS + 1));
    }

    /// Signs noted from many threads at once keep the longest lease.
    #[test]
    fn signs_from_many_threads_keep_the_longest_lease() {
        let lease = Lease::new();
        std::thread::scope(|s| {
            for t in 0..8u64 {
                let lease = &lease;
                s.spawn(move || {
                    for i in 0..1000 {
                        lease.note(t * 1000 + i, i);
                    }
                });
            }
        });
        assert_eq!(lease.until.load(Acquire), 7999 + HOLD_PRESENTS);
        assert_eq!(lease.idle_until_ms.load(Acquire), 999 + IDLE_MS);
        assert!(lease.movie(7999 + HOLD_PRESENTS, 0));
        assert!(!lease.movie(7999 + IDLE_PRESENTS + 1, 0));
    }
}
