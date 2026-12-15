//! F1's benchmark run (`crate::optimise` has the job, the save and the scoring): started from
//! the settings advisor in the player's profile ([`begin`]), stepped at every pad poll in the
//! Benchmark profile ([`tick`], from `menu::input_with_state`).
//!
//! In the Benchmark profile, one step after another:
//! 1. Boot: the start screen is answered (`gameinput`'s start press, on while
//!    `optimise::running_here`) until the world is shown (`darner_gpu::world_since`: the first
//!    frame of 500 draws or more); given up after 5 minutes.
//! 2. Stand: the save loads with the character seated. The left stick is pushed forward for
//!    2 s at 46 s after the first poll (the kit's live stand-up time) but never sooner than 10 s
//!    after the world is shown, and once more 6 s later.
//! 3. Settle: no pipeline queued or being made for 5 s (2 minutes at most).
//! 4. Candidate: its settings are given live (`menu::temporary`, the file untouched); one that
//!    only takes effect at a start is written to the settings file and the game restarts into
//!    the Benchmark profile, where the job resumes at the same candidate.
//! 5. Fly: the built-in city route with the dev camera (`darner_gpu::route::drive`), up to the
//!    end of its "fast" part; the title Presents inside that part are measured. The first
//!    flight of each start is a warm-up, not measured (pipelines along the route).
//! 6. The result goes into the job; the next candidate, or the end: the winner saved as a
//!    named settings slot, the settings file put back, and the game back in the player's
//!    profile.
//!
//! F1 or Esc (or the pad's menu chord, or Back) during the run cancels it: the player's
//! settings go back and the game returns to the player's profile.

use super::look::Item;
use super::look::studio;
use super::{State, extra, menu};
use crate::optimise::{self, Job, Outcome};
use darner_game::settings::When;
use darner_gpu::overlay::display;
use darner_gpu::route;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const WORLD_WAIT: Duration = Duration::from_secs(300);
const STAND_AFTER_START: Duration = Duration::from_secs(46);
const STAND_AFTER_WORLD: Duration = Duration::from_secs(10);
const QUIET: Duration = Duration::from_secs(5);
const SETTLE_MOST: Duration = Duration::from_secs(120);
const FLIGHT_MOST: Duration = Duration::from_secs(300);
const TOAST_EVERY: Duration = Duration::from_secs(4);
/// The player is held this far over the dev camera (the kit's cam-hover height).
const CHAR_Z: f64 = 90.0;

enum Step {
    Boot,
    Stand {
        at: Instant,
    },
    Settle {
        from: Instant,
        quiet: Option<Instant>,
    },
    Fly {
        warm: bool,
        since: Instant,
    },
    Over,
}

struct Live {
    data: PathBuf,
    job: Job,
    step: Step,
    first: Instant,
    warmed: bool,
    toast_at: Option<Instant>,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);

/// The player's profile has looked for a result to show.
static NOTE_LOOKED: AtomicBool = AtomicBool::new(false);

/// The trainer's Invincible switch as the player had it before the run turned it on
/// (`None`: the run has not touched it in this process).
static GOD_BEFORE: Mutex<Option<bool>> = Mutex::new(None);

/// Keeps the character alive for the whole run (each flight ends with a fall that killed
/// him): the trainer's Invincible switch on, in memory only, so `trainer.ini` is never
/// written. `false` puts the player's own choice back.
fn god_mode(on: bool) {
    let Some(i) = crate::trainer::action_index("invincible") else { return };
    let mut before = GOD_BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    if on {
        if before.is_none() {
            *before = Some(crate::trainer::is_on(i));
            println!("benchmark      trainer Invincible on for the run (trainer ready: {})", crate::trainer::ready());
        }
        crate::trainer::set_on(i, true);
    } else if let Some(was) = before.take() {
        crate::trainer::set_on(i, was);
    }
}

/// The shared data folder: the settings file's.
fn data_of(s: &State) -> Option<PathBuf> {
    s.path.parent().map(std::path::Path::to_path_buf)
}

/// The advisor's "Run benchmark" for `goal`: the settings backed up, the job written, and the
/// game restarted as the Benchmark profile. `Err` with what to say when it did not start.
pub(super) fn begin(s: &mut State, goal: usize, replace: Option<usize>) -> Result<(), String> {
    if optimise::running_here() {
        return Err("A benchmark is already running.".into());
    }
    let data = data_of(s).ok_or("No settings folder: no benchmark.")?;
    if !optimise::settings_file(&data).is_file() || s.path != optimise::settings_file(&data) {
        return Err("The settings file is not in the title's data folder: no benchmark.".into());
    }
    if route::city().is_none() {
        return Err("The benchmark route is missing from this build.".into());
    }
    let candidates = studio::candidates(s, goal);
    if candidates.iter().all(|c| c.settings.is_empty()) {
        return Err("This build has none of the settings this goal tests (check locks).".into());
    }
    let back_to =
        crate::profiles::active().map_or_else(|| crate::profiles::MAIN.to_owned(), |p| p.id);
    let mut job = Job::new(goal, &back_to, candidates);
    job.replace = replace;
    optimise::begin(&data, &job).map_err(|e| format!("Benchmark not started: {e}"))?;
    println!(
        "benchmark      {}: {} candidates; back to profile {back_to} after; restarting as the Benchmark profile",
        optimise::GOAL_NAMES[goal],
        job.candidates.len()
    );
    menu::close(s);
    display::toast("Benchmark • Restarting into the Benchmark profile");
    if !extra::restart_as_profile(crate::profiles::BENCHMARK) {
        let _ = optimise::end(&data, None, "");
        let _ = optimise::take_note(&data);
        return Err("Benchmark not started: the game could not restart.".into());
    }
    Ok(())
}

/// One pad poll. True when the poll's input was taken (the run was cancelled).
pub(super) fn tick(s: &mut State, fresh_keys: &[u8], fresh_actions: u32) -> bool {
    if !optimise::running_here() {
        player_note(s);
        return false;
    }
    let mut guard = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        let Some(data) = data_of(s) else { return false };
        let Some(job) = Job::load(&data) else {
            return false;
        };
        println!(
            "benchmark      {}: candidate {} of {}",
            optimise::GOAL_NAMES[job.goal],
            job.index + 1,
            job.candidates.len()
        );
        *guard = Some(Live {
            data,
            job,
            step: Step::Boot,
            first: Instant::now(),
            warmed: false,
            toast_at: None,
        });
        display::toast("Benchmark • Loading the benchmark save. F1 or Esc cancels.");
    }
    let Some(live) = guard.as_mut() else {
        return false;
    };
    if matches!(live.step, Step::Over) {
        return false;
    }
    let cancel = fresh_keys.iter().any(|k| matches!(k, 0x70 | 0x1B))
        || fresh_actions & (menu::TOGGLE | menu::BACK) != 0;
    if cancel {
        println!("benchmark      cancelled by the player");
        conclude(
            s,
            live,
            None,
            "Benchmark cancelled • your settings were restored",
        );
        return true;
    }
    advance(s, live, Instant::now());
    false
}

/// In the player's profile, once the world is shown: the last run's result, if any.
fn player_note(s: &mut State) {
    if darner_gpu::world_since().is_none() || NOTE_LOOKED.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Some(note) = data_of(s).and_then(|d| optimise::take_note(&d)) {
        println!("benchmark      {note}");
        studio::set_result(s, &note);
        display::toast(&note);
    }
}

fn advance(s: &mut State, live: &mut Live, now: Instant) {
    match live.step {
        Step::Boot => {
            if let Some(world) = darner_gpu::world_since() {
                god_mode(true);
                let at = (live.first + STAND_AFTER_START).max(world + STAND_AFTER_WORLD);
                live.step = Step::Stand { at };
                display::toast("Benchmark • World loaded, standing up");
            } else if now.duration_since(live.first) > WORLD_WAIT {
                println!("benchmark      the world was not shown within 5 minutes");
                conclude(
                    s,
                    live,
                    None,
                    "Benchmark stopped: the benchmark save did not load. Your settings were restored.",
                );
            }
        }
        Step::Stand { at } => {
            let Some(d) = now.checked_duration_since(at) else {
                return;
            };
            let secs = d.as_secs_f32();
            optimise::set_standing_push(secs < 2.0 || (6.0..8.0).contains(&secs));
            if secs >= 9.0 {
                optimise::set_standing_push(false);
                live.step = Step::Settle {
                    from: now,
                    quiet: None,
                };
                display::toast("Benchmark • Waiting for shaders to settle");
            }
        }
        Step::Settle { from, quiet } => {
            let quiet = if route::pipelines_busy() {
                None
            } else {
                Some(quiet.unwrap_or(now))
            };
            live.step = Step::Settle { from, quiet };
            if quiet.is_some_and(|q| now.duration_since(q) >= QUIET)
                || now.duration_since(from) >= SETTLE_MOST
            {
                next_candidate(s, live, now);
            }
        }
        Step::Fly { warm, since } => {
            progress(live, now, warm);
            if let Some(flight) = route::take_flight() {
                landed(s, live, now, warm, flight);
            } else if now.duration_since(since) > FLIGHT_MOST {
                route::stop_driven();
                println!("benchmark      the flight did not end in 5 minutes");
                live.job
                    .record(Outcome::Failed("the flight did not end".into()));
                saved(live);
                after_result(s, live, now);
            }
        }
        Step::Over => {}
    }
}

fn progress(live: &mut Live, now: Instant, warm: bool) {
    if live
        .toast_at
        .is_some_and(|at| now.duration_since(at) < TOAST_EVERY)
    {
        return;
    }
    live.toast_at = Some(now);
    let job = &live.job;
    let label = job
        .candidates
        .get(job.index)
        .map_or("", |c| c.label.as_str());
    display::toast(&format!(
        "Benchmark {}/{} • {} • Testing {label}{}",
        job.index + 1,
        job.candidates.len(),
        optimise::GOAL_NAMES[job.goal],
        if warm { " • warming up" } else { "" }
    ));
}

fn saved(live: &Live) {
    if let Err(e) = live.job.save(&live.data) {
        println!("benchmark      the job file was not written ({e})");
    }
}

/// Gives the title the next candidate's settings and starts its flight, or ends the run.
fn next_candidate(s: &mut State, live: &mut Live, now: Instant) {
    if live.job.finished() {
        finish(s, live);
        return;
    }
    let index = live.job.index;
    let candidate = live.job.candidates[index].clone();
    let mut picks: Vec<(usize, Option<usize>)> = Vec::new();
    for (k, v) in &candidate.settings {
        match studio::option(s, k, v) {
            Some((Item::Opt(o), n)) => picks.push((o, menu::pick(n))),
            _ => println!("benchmark      {k} = {v}: not a setting of this build, left out"),
        }
    }
    let needs_start = picks.iter().any(|&(o, pick)| {
        matches!(s.opts[o].when(s.live), When::Start(_)) && s.opts[o].running != pick
    });
    if needs_start {
        if live.job.restarted_for == Some(index) {
            println!(
                "benchmark      {}: its settings did not take effect after a restart",
                candidate.label
            );
            live.job.record(Outcome::Failed(
                "its settings did not take effect after a restart".into(),
            ));
            saved(live);
            after_result(s, live, now);
            return;
        }
        for &(o, pick) in &picks {
            menu::change(s, o, pick);
        }
        live.job.restarted_for = Some(index);
        saved(live);
        println!(
            "benchmark      {} takes effect at a start: restarting",
            candidate.label
        );
        display::toast(&format!("Benchmark • Restarting for {}", candidate.label));
        live.step = Step::Over;
        if !extra::restart_as_profile(crate::profiles::BENCHMARK) {
            conclude(
                s,
                live,
                None,
                "Benchmark stopped: the game could not restart. Your settings were restored.",
            );
        }
        return;
    }
    for &(o, pick) in &picks {
        menu::temporary(s, o, pick);
    }
    let warm = !live.warmed;
    fly(s, live, now, warm);
}

/// Starts the route: a warm-up flight or the measured one.
fn fly(s: &mut State, live: &mut Live, now: Instant, warm: bool) {
    let Some(city) = route::city() else {
        conclude(
            s,
            live,
            None,
            "Benchmark stopped: no route in this build. Your settings were restored.",
        );
        return;
    };
    let window = city.part("fast").unwrap_or((5.0, city.end()));
    let how = route::Drive {
        camera: true,
        char_z: CHAR_Z,
        measure: (!warm).then_some(window),
        stop_at: Some(window.1),
        hold_last: 1.0,
    };
    if !route::drive(city.clone(), how) {
        route::stop_driven();
        route::drive(city, how);
    }
    live.toast_at = None;
    live.step = Step::Fly { warm, since: now };
}

fn landed(s: &mut State, live: &mut Live, now: Instant, warm: bool, flight: route::Flight) {
    if flight.phase == route::GAVE_UP {
        println!(
            "benchmark      the route could not be flown (the dev camera or the player was not found)"
        );
        conclude(
            s,
            live,
            None,
            "Benchmark stopped: the route could not be flown here. Your settings were restored.",
        );
        return;
    }
    if warm {
        live.warmed = true;
        fly(s, live, now, false);
        return;
    }
    let label = live.job.candidates[live.job.index].label.clone();
    let outcome = match optimise::measure(flight.samples) {
        Some(m) => {
            println!(
                "benchmark      {label}: {:.1} FPS, p99 {:.1} ms, worst {:.1} ms, {} frames (player held {}‰)",
                m.fps, m.p99, m.worst, m.frames, flight.body_permille
            );
            Outcome::Measured(m)
        }
        None => {
            println!("benchmark      {label}: too few frames measured");
            Outcome::Failed("too few frames".into())
        }
    };
    live.job.record(outcome);
    saved(live);
    after_result(s, live, now);
}

fn after_result(s: &mut State, live: &mut Live, now: Instant) {
    if live.job.finished() {
        finish(s, live);
    } else {
        live.step = Step::Settle {
            from: now,
            quiet: None,
        };
    }
}

/// The run's end: the winner as a named slot, then [`conclude`].
fn finish(s: &mut State, live: &mut Live) {
    let job = live.job.clone();
    let name = optimise::GOAL_NAMES[job.goal];
    let Some(w) = optimise::winner(job.goal, &job.results) else {
        let best = job
            .results
            .iter()
            .filter_map(|r| match r {
                Some(Outcome::Measured(m)) => Some(m.fps),
                _ => None,
            })
            .fold(None, |a: Option<f32>, f| Some(a.map_or(f, |a| a.max(f))));
        let note = match (job.goal, best) {
            (0, Some(fps)) => {
                format!("Stable 30: no tier held 30 FPS (best {fps:.1} FPS) • nothing saved")
            }
            _ => format!("{name}: no result from the benchmark • nothing saved"),
        };
        conclude(s, live, None, &note);
        return;
    };
    let winner = &job.candidates[w];
    let Some(Outcome::Measured(m)) = job.results[w].clone() else {
        conclude(
            s,
            live,
            None,
            &format!("{name}: no result from the benchmark • nothing saved"),
        );
        return;
    };
    // The slot gets the player's settings with the winner's on top.
    for (k, v) in &winner.settings {
        if let Some((Item::Opt(o), n)) = studio::option(s, k, v) {
            menu::temporary(s, o, menu::pick(n));
        }
    }
    let text = studio::profile(s);
    let names: [Option<String>; 6] =
        std::array::from_fn(|i| menu::value(s, &format!("profile_name_{i}")));
    let used: [bool; 6] = std::array::from_fn(|i| studio::slot(s, i).is_file());
    let numbers = format!("{} • {:.1} FPS, p99 {:.0} ms", winner.label, m.fps, m.p99);
    let replaced = optimise::pick_slot(&names, &used, name)
        .is_none()
        .then(|| job.replace.and_then(|r| names[r].clone()))
        .flatten();
    let (slot, note) = match optimise::slot_for(&names, &used, name, job.replace) {
        Some(n) => match studio::write(s, studio::slot(s, n), &text) {
            Ok(()) => (
                Some(n),
                match &replaced {
                    Some(old) => format!("{name} saved as profile {} (replaced {old}): {numbers}", n + 1),
                    None => format!("{name} saved as profile {}: {numbers}", n + 1),
                },
            ),
            Err(e) => (None, format!("{name}: {numbers} • not saved ({e})")),
        },
        None => (
            None,
            format!("{name}: {numbers} • not saved: all six settings slots are in use"),
        ),
    };
    conclude(s, live, slot.map(|n| (n, name)), &note);
}

/// Puts the player's settings back, keeps `note` for the player's profile and restarts into it.
fn conclude(s: &mut State, live: &mut Live, slot: Option<(usize, &str)>, note: &str) {
    route::stop_driven();
    optimise::set_standing_push(false);
    god_mode(false);
    live.step = Step::Over;
    match optimise::end(&live.data, slot, note) {
        Ok(()) => println!("benchmark      ended: {note}; the settings file was put back"),
        Err(e) => println!(
            "benchmark      ended: {note}; the settings file was NOT put back ({e}): the next start tries again"
        ),
    }
    display::toast(note);
    let back = live.job.back_to.clone();
    if !extra::restart_as_profile(&back) {
        s.menu.note = Some(format!(
            "{note} • Restart the game to return to your profile."
        ));
        display::toast(&format!(
            "{note} • Restart the game to return to your profile."
        ));
    }
}

#[cfg(test)]
mod god_tests {
    #[test]
    fn god_mode_turns_invincible_on_and_puts_the_players_choice_back() {
        let i = crate::trainer::action_index("invincible").expect("the trainer has Invincible");
        crate::trainer::set_on(i, false);
        super::god_mode(true);
        assert!(crate::trainer::is_on(i));
        super::god_mode(true);
        super::god_mode(false);
        assert!(!crate::trainer::is_on(i), "the player had it off");
        crate::trainer::set_on(i, true);
        super::god_mode(true);
        super::god_mode(false);
        assert!(crate::trainer::is_on(i), "the player had it on");
        crate::trainer::set_on(i, false);
    }
}
