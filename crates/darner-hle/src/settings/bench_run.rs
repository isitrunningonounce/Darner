//! F1's benchmark run (`crate::optimise` has the job, the save, the pick and the scoring):
//! started from the advisor's plan page in the player's profile ([`begin`]), stepped at every
//! pad poll in the Benchmark profile ([`tick`], from `menu::input_with_state`).
//!
//! In the Benchmark profile, one step after another:
//! 1. Boot: the start screen is answered (`gameinput`'s start press, on while
//!    `optimise::running_here`) until the world is shown (`darner_gpu::world_since`: the first
//!    frame of 500 draws or more); given up after 5 minutes.
//! 2. Stand: the save loads with the character seated. The left stick is pushed forward for
//!    2 s at 46 s after the first poll (the kit's live stand-up time) but never sooner than 10 s
//!    after the world is shown, and once more 6 s later.
//! 3. Settle: no pipeline queued or being made for 5 s (2 minutes at most).
//! 4. Flight: the job's next flight ([`optimise::Job::next`]) gets its settings live
//!    (`menu::temporary`, the file untouched). One whose rows only take effect at a start
//!    (distant RT shadows, a setting of the title's taken at a start) writes them and the game restarts
//!    into the Benchmark profile, where the job resumes at the same flight.
//! 5. Fly: the built-in city route with the dev camera (`darner_gpu::route::drive`). A step's
//!    flight measures [`STEP_SECS`] of the route's "fast" part, the final check all of it. The
//!    first flight of each start is a warm-up over the same stretch, not measured (pipelines
//!    along the route).
//! 6. The result goes into the job, with the flight's time for the estimate; the next flight,
//!    or the end: the winner saved as a named settings slot, the results screen's rows kept,
//!    the settings files put back, and the game back in the player's profile, which opens the
//!    results screen.
//!
//! F1 or Esc (or the pad's menu chord, or Back) during the run cancels it: the player's
//! settings go back and the game returns to the player's profile.

use super::look::Item;
use super::look::studio;
use super::{State, extra, menu};
use crate::optimise::{self, Job, Measure, Outcome, Trial};
use darner_game::settings::When;
use darner_gpu::overlay::display;
use darner_gpu::route;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const WORLD_WAIT: Duration = Duration::from_secs(300);
const STAND_AFTER_START: Duration = Duration::from_secs(46);
const STAND_AFTER_WORLD: Duration = Duration::from_secs(10);
const QUIET: Duration = Duration::from_secs(5);
const SETTLE_MOST: Duration = Duration::from_secs(120);
const FLIGHT_MOST: Duration = Duration::from_secs(300);
const TOAST_EVERY: Duration = Duration::from_secs(4);
/// How long the last toast (the result, and that the game now restarts into the player's
/// profile) shows before that restart, so it is not taken for a crash.
const LEAVE_AFTER: Duration = Duration::from_secs(5);
/// The player is held this far over the dev camera (the kit's cam-hover height).
const CHAR_Z: f64 = 90.0;
/// Route seconds a step's flight measures, from the start of the fast part.
pub(super) const STEP_SECS: f64 = 25.0;

fn tr(key: &str) -> &str {
    darner_core::i18n::text(key)
}

fn fmt(key: &str, args: &[&dyn std::fmt::Display]) -> String {
    darner_core::i18n::format(key, args)
}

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
    /// The whole fast part has been flown in this start (the check needs all of it warm).
    warmed_full: bool,
    toast_at: Option<Instant>,
    /// The flight under way, and when its settle began (its time, for the estimate).
    trial: Option<Trial>,
    trial_from: Instant,
    /// The flight under way was flown again after the character left the route ([`HELD_MIN`]).
    reflown: bool,
}

/// The least share of a measured flight (thousandths) the character must hold the route for
/// its numbers to count: off the route the title draws far less (a reading of 23 FPS became
/// 210 at 375‰), so such a flight is flown once more, then fails.
const HELD_MIN: u32 = 900;

static LIVE: Mutex<Option<Live>> = Mutex::new(None);

/// The player's profile has looked for a result to show.
static NOTE_LOOKED: AtomicBool = AtomicBool::new(false);
/// The run is over: when to restart into which profile ([`conclude`], then [`tick`]).
static LEAVING: Mutex<Option<(Instant, String, String)>> = Mutex::new(None);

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

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The shared data folder: the settings file's.
fn data_of(s: &State) -> Option<PathBuf> {
    s.path.parent().map(std::path::Path::to_path_buf)
}

/// A start row's index and its value's, for a job's `+key` and value.
fn start_row(key: &str, value: &str) -> Option<(usize, usize)> {
    let i = extra::start(key)?;
    let n = extra::STARTS[i].values.iter().position(|(v, _)| *v == value)?;
    Some((i, n))
}

/// The job's pairs as settings of this build: options with their picks and start rows with
/// their values; those this build does not have are left out (and said so).
fn resolve(s: &State, pairs: &[(String, String)]) -> (Vec<(usize, super::Pick)>, Vec<(usize, usize)>) {
    let (mut opts, mut starts) = (Vec::new(), Vec::new());
    for (k, v) in pairs {
        if k.starts_with('~') {
            // DLSS 5's own file, set once at the start (`begin`).
        } else if let Some(key) = k.strip_prefix('+') {
            match start_row(key, v) {
                Some(x) => starts.push(x),
                None => println!("benchmark      {key} = {v}: not a row of this build, left out"),
            }
        } else {
            match studio::option(s, k, v) {
                Some((Item::Opt(o), n)) => opts.push((o, menu::pick(n))),
                _ => println!("benchmark      {k} = {v}: not a setting of this build, left out"),
            }
        }
    }
    (opts, starts)
}

/// The plan page's Start for `goal` on the console profile `series_s` with the player's other
/// choices (`c`: resolution, ray tracing, Ray Reconstruction, DLSS 5): the settings backed up,
/// the job written, the console profile, the baseline's start rows and start-time settings
/// (the resolution) and DLSS 5 put into their files, and the game restarted as the Benchmark
/// profile. `Err` with what to say when it did not start.
pub(super) fn begin(
    s: &mut State,
    goal: usize,
    series_s: bool,
    c: &studio::Choices,
    replace: Option<usize>,
) -> Result<(), String> {
    if optimise::running_here() {
        return Err(tr("bench.err.running").into());
    }
    let data = data_of(s).ok_or_else(|| tr("bench.err.no_folder").to_owned())?;
    if !optimise::settings_file(&data).is_file() || s.path != optimise::settings_file(&data) {
        return Err(tr("bench.err.no_folder").into());
    }
    if route::city().is_none() {
        return Err(tr("bench.err.no_route").into());
    }
    let back_to =
        crate::profiles::active().map_or_else(|| crate::profiles::MAIN.to_owned(), |p| p.id);
    let mut job = studio::bench_job(s, goal, series_s, c, &back_to);
    if job.steps.is_empty() {
        return Err(tr("bench.err.no_settings").into());
    }
    job.replace = replace;
    job.restart_began = Some(unix_now());
    optimise::begin(&data, &job).map_err(|e| fmt("bench.err.not_started", &[&e]))?;
    // The menu's file is backed up: the first start runs with the baseline's rows and the
    // console profile chosen; `optimise::end` puts the file back.
    let (_, starts) = resolve(s, &job.started);
    for (i, n) in starts {
        extra::set(s, i, n);
    }
    let (opts, _) = resolve(s, &job.settings_for(&job.picks_of(&Trial::Base)));
    for (o, pick) in opts {
        if matches!(s.opts[o].when(s.live), When::Start(_)) {
            menu::change(s, o, pick);
        }
    }
    if let Some(on) = job.dlss5()
        && let Err(e) = super::neural::set(&s.path, "enabled", Some(on as usize))
    {
        println!("benchmark      DLSS 5 not set: {e}");
    }
    if !menu::console_fixed() {
        menu::set_value(s, "console", Some(if series_s { "series-s" } else { "series-x" }));
    }
    println!(
        "benchmark      {}: {} steps, about {:.0} min; back to profile {back_to} after; restarting as the Benchmark profile",
        job.name(),
        job.steps.len(),
        job.estimate_secs() / 60.0
    );
    menu::close(s);
    display::toast(tr("bench.run.restarting"));
    if !extra::restart_as_profile(crate::profiles::BENCHMARK) {
        let _ = optimise::end(&data, None, "", "");
        let _ = optimise::take_note(&data);
        return Err(tr("bench.err.no_restart").into());
    }
    Ok(())
}

/// One pad poll. True when the poll's input was taken (the run was cancelled).
pub(super) fn tick(s: &mut State, fresh_keys: &[u8], fresh_actions: u32) -> bool {
    if leave(s) {
        return false;
    }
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
            "benchmark      {}: flight {} of about {}",
            job.name(),
            job.done.len() + 1,
            job.total()
        );
        let now = Instant::now();
        *guard = Some(Live {
            data,
            job,
            step: Step::Boot,
            first: now,
            warmed: false,
            warmed_full: false,
            toast_at: None,
            trial: None,
            trial_from: now,
            reflown: false,
        });
        display::toast(tr("bench.run.loading"));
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
        conclude(s, live, None, tr("bench.run.cancelled"), "");
        return true;
    }
    advance(s, live, Instant::now());
    false
}

/// In the player's profile, once the world is shown: the last run's result, if any, with the
/// results screen opened.
fn player_note(s: &mut State) {
    if darner_gpu::world_since().is_none() || NOTE_LOOKED.swap(true, Ordering::Relaxed) {
        return;
    }
    let Some(data) = data_of(s) else { return };
    let results = optimise::take_results(&data);
    if let Some(note) = optimise::take_note(&data) {
        println!("benchmark      {note}");
        studio::set_result(s, &note);
        display::toast(&note);
    }
    if let Some(rows) = results {
        studio::show_results(s, &rows);
        display::toast(tr("bench.results.ready"));
    }
}

fn advance(s: &mut State, live: &mut Live, now: Instant) {
    match live.step {
        Step::Boot => {
            if let Some(world) = darner_gpu::world_since() {
                god_mode(true);
                let at = (live.first + STAND_AFTER_START).max(world + STAND_AFTER_WORLD);
                live.step = Step::Stand { at };
                display::toast(tr("bench.run.world"));
            } else if now.duration_since(live.first) > WORLD_WAIT {
                println!("benchmark      the world was not shown within 5 minutes");
                conclude(s, live, None, tr("bench.run.no_world"), "");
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
                display::toast(tr("bench.run.settle"));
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
                next_flight(s, live, now);
            }
        }
        Step::Fly { warm, since } => {
            progress(live, now, warm);
            if let Some(flight) = route::take_flight() {
                landed(s, live, now, warm, flight);
            } else if now.duration_since(since) > FLIGHT_MOST {
                route::stop_driven();
                println!("benchmark      the flight did not end in 5 minutes");
                record(live, now, Outcome::Failed("the flight did not end".into()));
                after_result(s, live, now);
            }
        }
        Step::Over => {}
    }
}

/// A flight's name for the toasts and the log.
fn trial_label(job: &Job, t: &Trial) -> String {
    match t {
        Trial::Base => tr("bench.trial.base").to_owned(),
        Trial::Step(s, v) => {
            let step = &job.steps[*s];
            format!("{}: {}", step.label, step.values[*v].label)
        }
        Trial::Check(_) => tr("bench.trial.check").to_owned(),
    }
}

/// Whole minutes left, at least one.
fn minutes(secs: f32) -> u32 {
    ((secs.max(0.0) / 60.0).ceil() as u32).max(1)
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
    let Some(t) = &live.trial else { return };
    // A flight right after a restart counts from the restart (its boot is in the estimate).
    let spent = match job.restart_began {
        Some(began) => unix_now().saturating_sub(began) as f32,
        None => now.duration_since(live.trial_from).as_secs_f32(),
    };
    let left = job.estimate_secs() - spent;
    let mut text = fmt(
        "bench.run.progress",
        &[&(job.done.len() + 1), &job.total(), &trial_label(job, t), &minutes(left)],
    );
    if warm {
        text = format!("{text} • {}", tr("bench.run.warming"));
    }
    display::toast(&text);
}

fn saved(live: &Live) {
    if let Err(e) = live.job.save(&live.data) {
        println!("benchmark      the job file was not written ({e})");
    }
}

/// The flight under way gets `outcome`, its time goes into the estimate, the job is written.
fn record(live: &mut Live, now: Instant, outcome: Outcome) {
    let Some(t) = live.trial.take() else { return };
    let check = matches!(t, Trial::Check(_));
    match live.job.restart_began.take() {
        // The first result after a restart: the boot and the warm-up count.
        Some(began) => live.job.timed(true, unix_now().saturating_sub(began) as f32),
        None if !check => live.job.timed(false, now.duration_since(live.trial_from).as_secs_f32()),
        None => {}
    }
    live.job.record(t, outcome);
    saved(live);
}

/// Gives the title the next flight's settings and starts it, or ends the run.
fn next_flight(s: &mut State, live: &mut Live, now: Instant) {
    let Some(t) = live.job.next() else {
        finish(s, live);
        return;
    };
    live.trial = Some(t.clone());
    live.trial_from = now;
    live.reflown = false;
    let label = trial_label(&live.job, &t);
    let pairs = live.job.settings_for(&live.job.picks_of(&t));
    let (opts, starts) = resolve(s, &pairs);
    let rows = optimise::start_rows(&pairs);
    let needs_start = rows != live.job.started
        || opts.iter().any(|&(o, pick)| {
            matches!(s.opts[o].when(s.live), When::Start(_)) && s.opts[o].running != pick
        });
    if needs_start {
        if live.job.restarted_for == Some(live.job.done.len()) {
            println!("benchmark      {label}: its settings did not take effect after a restart");
            record(live, now, Outcome::Failed("its settings did not take effect after a restart".into()));
            after_result(s, live, now);
            return;
        }
        for &(o, pick) in &opts {
            menu::change(s, o, pick);
        }
        for &(i, n) in &starts {
            extra::set(s, i, n);
        }
        live.job.started = rows;
        live.job.restarted_for = Some(live.job.done.len());
        live.job.restart_began = Some(unix_now());
        saved(live);
        println!("benchmark      {label} takes effect at a start: restarting");
        display::toast(&fmt(
            "bench.run.restart_for",
            &[&label, &minutes(live.job.estimate_secs())],
        ));
        live.step = Step::Over;
        if !extra::restart_as_profile(crate::profiles::BENCHMARK) {
            conclude(s, live, None, tr("bench.run.no_restart"), "");
        }
        return;
    }
    for &(o, pick) in &opts {
        menu::temporary(s, o, pick);
    }
    println!("benchmark      flying {label}");
    let warm = if matches!(t, Trial::Check(_)) { !live.warmed_full } else { !live.warmed };
    fly(s, live, now, warm);
}

/// Starts the route: a warm-up flight (not measured) or the measured one, over the stretch the
/// flight measures (a step: the fast part's first [`STEP_SECS`]; the check: all of it).
fn fly(s: &mut State, live: &mut Live, now: Instant, warm: bool) {
    let Some(city) = route::city() else {
        conclude(s, live, None, tr("bench.run.no_route"), "");
        return;
    };
    let fast = city.part("fast").unwrap_or((5.0, city.end()));
    let check = matches!(live.trial, Some(Trial::Check(_)));
    let window = if check {
        fast
    } else {
        (fast.0, (fast.0 + STEP_SECS).min(fast.1))
    };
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
        // Mostly a game too slow at these settings for the character to hold the route's
        // first point (2 FPS at 4K over the card's memory): this flight fails, the run goes
        // on (the baseline gets one more try, a lower value may fly).
        let label = live.trial.as_ref().map(|t| trial_label(&live.job, t)).unwrap_or_default();
        println!("benchmark      {label}: the route could not start (the character never held its first point)");
        record(live, now, Outcome::Failed("the route could not start".into()));
        after_result(s, live, now);
        return;
    }
    let check = matches!(live.trial, Some(Trial::Check(_)));
    live.warmed = true;
    live.warmed_full |= check;
    if warm {
        fly(s, live, now, false);
        return;
    }
    let label = live.trial.as_ref().map(|t| trial_label(&live.job, t)).unwrap_or_default();
    if flight.body_permille < HELD_MIN {
        if !live.reflown {
            live.reflown = true;
            println!("benchmark      {label}: the character held the route only {}‰ of the flight, flying it again", flight.body_permille);
            fly(s, live, now, true);
            return;
        }
        println!("benchmark      {label}: the character held the route only {}‰ of the flight again, not counted", flight.body_permille);
        record(live, now, Outcome::Failed("the character left the route".into()));
        after_result(s, live, now);
        return;
    }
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
    record(live, now, outcome);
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

/// A measure as the results screen shows it.
fn numbers(m: &Measure) -> String {
    fmt(
        "bench.results.numbers",
        &[&format!("{:.1}", m.fps), &format!("{:.1}", m.p99), &format!("{:.1}", m.worst)],
    )
}

/// The results screen's rows (`label<TAB>value` lines; a first `#slot N` line names the slot
/// saved to): the goal and console, where it was saved, the check's and the baseline's numbers,
/// then each step's pick with what it gained.
fn results_text(job: &Job, picks: &[usize], m: &Measure, slot: Option<usize>, saved_as: &str) -> String {
    let mut rows = Vec::new();
    if let Some(n) = slot {
        rows.push(format!("#slot {n}"));
    }
    rows.push(format!("{}\t{}", tr("bench.results.goal"), job.name()));
    rows.push(format!("{}\t{saved_as}", tr("bench.results.saved_as")));
    rows.push(format!("{}\t{}", tr("bench.results.measured"), numbers(m)));
    if let Some(b) = job.base() {
        rows.push(format!(
            "{}\t{}",
            tr("bench.results.baseline"),
            fmt("bench.results.baseline_value", &[&format!("{:.1}", b.fps)])
        ));
    }
    for (i, (step, &p)) in job.steps.iter().zip(picks).enumerate() {
        let value = &step.values[p].label;
        let text = if p == 0 {
            fmt("bench.results.best", &[value])
        } else {
            match job.ratio(i, p) {
                Some((f, _, _)) => fmt(
                    "bench.results.gain",
                    &[value, &format!("{:+.0}%", (f - 1.0) * 100.0)],
                ),
                None => value.clone(),
            }
        };
        rows.push(format!("{}\t{text}", step.label));
    }
    rows.join("\n") + "\n"
}

/// The run's end: the winner as a named slot, then [`conclude`].
fn finish(s: &mut State, live: &mut Live) {
    let job = live.job.clone();
    let name = job.name();
    let Some((picks, m)) = job.winner() else {
        let note = match (job.goal, job.best_measure()) {
            _ if job.base_failed() => fmt("bench.results.too_slow", &[&name]),
            (g, Some(m)) if crate::optimise::is_stable(g) => fmt(
                "bench.results.stable_fail",
                &[
                    &format!("{:.1}", m.fps),
                    &format!("{:.1}", m.p99),
                    &format!("{:.1}", m.worst),
                    &crate::optimise::stable_fps(g),
                ],
            ),
            _ => fmt("bench.results.no_result", &[&name]),
        };
        conclude(s, live, None, &note, "");
        return;
    };
    // The slot gets the player's settings with the run's picks and the goal's own on top: a
    // setting fixed for measuring only (the uncapped frame rate) gets the player's value back.
    let mut pairs = job.settings_for(&picks);
    for (k, _) in &job.fixed {
        let in_step = job
            .steps
            .iter()
            .any(|st| st.values.iter().any(|v| v.settings.iter().any(|x| x.0 == *k)));
        if !in_step
            && !k.starts_with(['+', '~'])
            && !job.keep.iter().any(|x| x.0 == *k)
            && let Some(x) = pairs.iter_mut().find(|x| x.0 == *k)
        {
            x.1 = optimise::backup_value(&live.data, k);
        }
    }
    for (k, v) in &job.keep {
        match pairs.iter_mut().find(|x| x.0 == *k) {
            Some(x) => x.1 = v.clone(),
            None => pairs.push((k.clone(), v.clone())),
        }
    }
    let (opts, starts) = resolve(s, &pairs);
    for (o, pick) in opts {
        menu::temporary(s, o, pick);
    }
    for (i, n) in starts {
        extra::set(s, i, n);
    }
    if !menu::console_fixed() {
        menu::set_value(s, "console", Some(if job.series_s { "series-s" } else { "series-x" }));
    }
    let text = studio::profile(s);
    let names: [Option<String>; 6] =
        std::array::from_fn(|i| menu::value(s, &format!("profile_name_{i}")));
    let used: [bool; 6] = std::array::from_fn(|i| studio::slot(s, i).is_file());
    let summary = fmt("bench.results.fps", &[&format!("{:.1}", m.fps), &format!("{:.0}", m.p99)]);
    let replaced = optimise::pick_slot(&names, &used, &name)
        .is_none()
        .then(|| job.replace.and_then(|r| names[r].clone()))
        .flatten();
    let (slot, note, saved_as) = match optimise::slot_for(&names, &used, &name, job.replace) {
        Some(n) => match studio::write(s, studio::slot(s, n), &text) {
            Ok(()) => (
                Some(n),
                match &replaced {
                    Some(old) => fmt("bench.results.replaced", &[&name, &(n + 1), old, &summary]),
                    None => fmt("bench.results.saved", &[&name, &(n + 1), &summary]),
                },
                fmt("bench.results.slot", &[&(n + 1), &name]),
            ),
            Err(e) => (
                None,
                fmt("bench.results.not_saved", &[&name, &summary, &e]),
                fmt("bench.results.not_saved_short", &[&e]),
            ),
        },
        None => (
            None,
            fmt("bench.results.full", &[&name, &summary]),
            tr("bench.results.full_short").to_owned(),
        ),
    };
    let rows = results_text(&job, &picks, &m, slot, &saved_as);
    conclude(s, live, slot.map(|n| (n, name.as_str())), &note, &rows);
}

/// Puts the player's settings back, keeps `note` and the results screen's `rows` for the
/// player's profile and restarts into it.
fn conclude(s: &mut State, live: &mut Live, slot: Option<(usize, &str)>, note: &str, rows: &str) {
    route::stop_driven();
    optimise::set_standing_push(false);
    god_mode(false);
    live.step = Step::Over;
    match optimise::end(&live.data, slot, note, rows) {
        Ok(()) => println!("benchmark      ended: {note}; the settings file was put back"),
        Err(e) => println!(
            "benchmark      ended: {note}; the settings file was NOT put back ({e}): the next start tries again"
        ),
    }
    // The restart back is announced and waits a moment: players took it for a crash.
    display::toast(&format!("{note} • {}", tr("bench.run.restarting_back")));
    *LEAVING.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((Instant::now() + LEAVE_AFTER, live.job.back_to.clone(), note.to_owned()));
}

/// Once the run is over ([`LEAVING`]): true until the game restarts into the player's
/// profile ([`LEAVE_AFTER`] after the last toast), so nothing else runs meanwhile.
fn leave(s: &mut State) -> bool {
    let mut guard = LEAVING.lock().unwrap_or_else(|e| e.into_inner());
    let Some((at, back, note)) = guard.as_ref() else { return false };
    if Instant::now() < *at {
        return true;
    }
    if !extra::restart_as_profile(back) {
        let more = format!("{note} • {}", tr("bench.run.restart_yourself"));
        s.menu.note = Some(more.clone());
        display::toast(&more);
    }
    *guard = None;
    true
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

    #[test]
    fn the_results_screen_lists_each_pick_with_its_gain() {
        use crate::optimise::{Candidate, Job, Measure, Outcome, Step, Trial};
        let step = |key: &str, values: &[&str]| Step {
            key: key.into(),
            label: key.into(),
            weight: 1.0,
            values: values
                .iter()
                .map(|v| Candidate { label: (*v).into(), settings: vec![(key.into(), (*v).into())] })
                .collect(),
        };
        let mut job = Job::new(1, true, "main", vec![], vec![], vec![step("a", &["hi", "lo"]), step("b", &["hi", "lo"])]);
        let m = |fps: f32| Outcome::Measured(Measure { fps, p99: 20.0, worst: 30.0, frames: 900 });
        job.record(Trial::Base, m(40.0));
        job.record(Trial::Step(0, 1), m(50.0));
        let check = Measure { fps: 49.5, p99: 21.0, worst: 30.0, frames: 2000 };
        let text = super::results_text(&job, &[1, 0], &check, Some(2), "Profile 3");
        let rows: Vec<&str> = text.lines().collect();
        assert_eq!(rows[0], "#slot 2");
        assert!(rows[1].ends_with("\tBest FPS - Series S"), "{text}");
        assert!(rows.iter().any(|r| r.starts_with("a\t") && r.contains("lo") && r.contains("+25%")), "{text}");
        assert!(rows.iter().any(|r| r.starts_with("b\t") && r.contains("hi")), "{text}");
        assert!(text.contains("49.5"));
    }
}
