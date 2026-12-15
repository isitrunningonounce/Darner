//! The idle power saver (`DARNER_PAUSE_IDLE_SECS` / `DARNER_PAUSE_IDLE_FPS`, F1 >
//! Display and info > Idle power saver; Darner's pause-menu idle power-saver).
//!
//! With `DARNER_PAUSE_IDLE_SECS=<n>` (`n > 0`), once the title stays on its pause
//! menu or map (or the F1 menu is open) with no input for `n` seconds, the
//! title's presents are paced to `DARNER_PAUSE_IDLE_FPS` (5 by default, 1 to 30)
//! and frame generation is held off, so the PC is quiet while nobody plays. Any
//! pad, keyboard or mouse input ([`note_input`]), or leaving the menu, brings full
//! speed back at once. Off by default, as in Darner.
//!
//! What is a pause menu is `darner-hle`'s to say ([`set_probe`]): it reads the
//! title's own flags (`mousehook`), only on the build whose offsets it knows.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

static PROBE: OnceLock<fn() -> bool> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Config {
    after: Duration,
    interval: Duration,
    fps: u32,
}

fn parse_config(secs: Option<&str>, fps: Option<&str>) -> Option<Config> {
    let secs = secs?.trim().parse::<u64>().ok()?;
    if secs == 0 {
        return None;
    }
    let fps = fps.and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(5).clamp(1, 30);
    Some(Config { after: Duration::from_secs(secs), interval: Duration::from_micros(1_000_000 / u64::from(fps)), fps })
}

fn config() -> Option<Config> {
    static CFG: darner_core::live::Live<Option<Config>> = darner_core::live::Live::new(|| {
        let secs = std::env::var("DARNER_PAUSE_IDLE_SECS").ok();
        let fps = std::env::var("DARNER_PAUSE_IDLE_FPS").ok();
        let cfg = parse_config(secs.as_deref(), fps.as_deref());
        if let Some(cfg) = cfg {
            tracing::info!(
                after_secs = cfg.after.as_secs(),
                target_fps = cfg.fps,
                "pause-menu idle power-saver enabled (DARNER_PAUSE_IDLE_SECS=0 disables)"
            );
        }
        cfg
    });
    CFG.get()
}

#[derive(Default)]
struct State {
    paused_since: Option<Instant>,
    last_input: Option<Instant>,
    last_present: Option<Instant>,
    active: bool,
    entered_at: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Normal,
    Resumed(&'static str, Duration),
    Throttle { entered: bool, deadline: Instant },
}

impl State {
    fn wake(&mut self, now: Instant) -> Duration {
        self.active = false;
        self.entered_at.take().map_or(Duration::ZERO, |t| now.saturating_duration_since(t))
    }

    fn note_input(&mut self, now: Instant) -> Option<Duration> {
        self.last_input = Some(now);
        self.last_present = None;
        self.active.then(|| self.wake(now))
    }

    fn evaluate(&mut self, paused: bool, now: Instant, cfg: Config) -> Step {
        if !paused {
            self.paused_since = None;
            self.last_present = None;
            return if self.active { Step::Resumed("unpaused", self.wake(now)) } else { Step::Normal };
        }
        let since = *self.paused_since.get_or_insert(now);
        let idle_from = self.last_input.map_or(since, |input| input.max(since));
        if now.saturating_duration_since(idle_from) < cfg.after {
            self.last_present = None;
            return if self.active { Step::Resumed("input", self.wake(now)) } else { Step::Normal };
        }
        let entered = !self.active;
        if entered {
            self.active = true;
            self.entered_at = Some(now);
        }
        Step::Throttle { entered, deadline: self.last_present.unwrap_or(now) + cfg.interval }
    }
}

struct Gate {
    state: Mutex<State>,
    wake: Condvar,
}

fn gate() -> &'static Gate {
    static GATE: OnceLock<Gate> = OnceLock::new();
    GATE.get_or_init(|| Gate { state: Mutex::new(State::default()), wake: Condvar::new() })
}

/// The title's pause-menu probe (`darner-hle`'s, read-only).
pub fn set_probe(probe: fn() -> bool) {
    let _ = PROBE.set(probe);
}

/// Whether the saver holds the title's frames back now (frame generation is
/// held off meanwhile).
pub(crate) fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

/// Fresh input from the player (pad, keyboard or mouse): the idle time starts
/// over, and a held frame is let go at once.
pub fn note_input() {
    if config().is_none() {
        return;
    }
    let g = gate();
    let mut s = g.state.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slept) = s.note_input(Instant::now()) {
        ACTIVE.store(false, Ordering::Release);
        drop(s);
        g.wake.notify_all();
        tracing::info!(slept_s = slept.as_secs(), reason = "input", "pause-menu idle power-saver resumed");
    }
}

/// After the title's present: held to the saver's rate while it is on.
pub(crate) fn pace() {
    let Some(cfg) = config() else { return };
    let Some(&probe) = PROBE.get() else { return };
    let paused = probe();
    let g = gate();
    let mut s = g.state.lock().unwrap_or_else(|e| e.into_inner());
    match s.evaluate(paused, Instant::now(), cfg) {
        Step::Normal => ACTIVE.store(false, Ordering::Release),
        Step::Resumed(reason, slept) => {
            ACTIVE.store(false, Ordering::Release);
            drop(s);
            tracing::info!(slept_s = slept.as_secs(), reason, "pause-menu idle power-saver resumed");
        }
        Step::Throttle { entered, deadline } => {
            ACTIVE.store(true, Ordering::Release);
            if entered {
                tracing::info!(
                    after_secs = cfg.after.as_secs(),
                    target_fps = cfg.fps,
                    "pause-menu idle power-saver engaged (DARNER_PAUSE_IDLE_SECS=0 disables)"
                );
            }
            while s.active {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                let slice = (deadline - now).min(Duration::from_millis(50));
                let (guard, _) = g.wake.wait_timeout(s, slice).unwrap_or_else(|e| e.into_inner());
                s = guard;
                if !s.active {
                    return;
                }
                if !probe() {
                    s.paused_since = None;
                    s.last_present = None;
                    let slept = s.wake(Instant::now());
                    ACTIVE.store(false, Ordering::Release);
                    drop(s);
                    tracing::info!(slept_s = slept.as_secs(), reason = "unpaused", "pause-menu idle power-saver resumed");
                    return;
                }
            }
            if s.active {
                s.last_present = Some(Instant::now());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_is_off_unless_seconds_are_given() {
        assert_eq!(parse_config(None, None), None);
        assert_eq!(parse_config(Some("0"), Some("5")), None);
        assert_eq!(parse_config(Some("x"), None), None);
        let c = parse_config(Some(" 60 "), None).expect("on");
        assert_eq!((c.after, c.fps, c.interval), (Duration::from_secs(60), 5, Duration::from_millis(200)));
        assert_eq!(parse_config(Some("300"), Some("100")).map(|c| c.fps), Some(30));
        assert_eq!(parse_config(Some("300"), Some("0")).map(|c| c.fps), Some(1));
    }

    #[test]
    fn it_throttles_only_after_idle_seconds_and_wakes_on_input_or_unpause() {
        let cfg = parse_config(Some("60"), Some("5")).expect("on");
        let t0 = Instant::now();
        let mut s = State::default();
        assert_eq!(s.evaluate(false, t0, cfg), Step::Normal);
        assert_eq!(s.evaluate(true, t0, cfg), Step::Normal);
        assert_eq!(s.evaluate(true, t0 + Duration::from_secs(59), cfg), Step::Normal);
        let at = t0 + Duration::from_secs(60);
        assert_eq!(s.evaluate(true, at, cfg), Step::Throttle { entered: true, deadline: at + cfg.interval });
        assert!(matches!(s.evaluate(true, at + Duration::from_secs(1), cfg), Step::Throttle { entered: false, .. }));
        // Input wakes it and starts the idle time over.
        assert_eq!(s.note_input(at + Duration::from_secs(2)), Some(Duration::from_secs(2)));
        assert_eq!(s.evaluate(true, at + Duration::from_secs(3), cfg), Step::Normal);
        assert!(matches!(s.evaluate(true, at + Duration::from_secs(62), cfg), Step::Throttle { entered: true, .. }));
        // Leaving the menu wakes it.
        assert!(matches!(s.evaluate(false, at + Duration::from_secs(63), cfg), Step::Resumed("unpaused", _)));
        assert_eq!(s.note_input(at + Duration::from_secs(64)), None);
    }

    /// Input from other threads while the presenting thread sleeps wakes it at
    /// once and the state stays whole.
    #[test]
    fn input_from_another_thread_wakes_a_throttled_present() {
        let cfg = parse_config(Some("1"), Some("1")).expect("on");
        let gate = Gate { state: Mutex::new(State::default()), wake: Condvar::new() };
        let t0 = Instant::now() - Duration::from_secs(5);
        {
            let mut s = gate.state.lock().unwrap();
            s.evaluate(true, t0, cfg);
            assert!(matches!(s.evaluate(true, Instant::now(), cfg), Step::Throttle { entered: true, .. }));
        }
        let began = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(20));
                let mut s = gate.state.lock().unwrap();
                assert!(s.note_input(Instant::now()).is_some());
                drop(s);
                gate.wake.notify_all();
            });
            let mut s = gate.state.lock().unwrap();
            while s.active {
                let (guard, _) = gate.wake.wait_timeout(s, Duration::from_millis(50)).unwrap();
                s = guard;
            }
        });
        // Woken well before the 1 s frame of 1 fps.
        assert!(began.elapsed() < Duration::from_millis(900));
    }
}
