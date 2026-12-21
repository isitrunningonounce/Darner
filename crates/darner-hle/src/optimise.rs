//! F1's benchmark: the settings advisor's "Test" (`settings::look::studio`) runs Darner's own
//! benchmark instead of asking the player to play a demanding scene.
//!
//! The run, across restarts:
//! 1. In the player's profile the advisor's plan page (`settings::look::studio`) shows what the
//!    run will test and how long it should take; Start backs up the shared settings file (and
//!    the menu's own file) into `<data>\optimise`, writes the job ([`Job`]: goal, console
//!    profile, the steps, the flights so far, the profile to go back to), writes the console
//!    profile and the baseline's start-time rows into the menu's file and starts the game again
//!    as the hidden Benchmark profile ([`crate::profiles::BENCHMARK`]).
//! 2. At that start (`apps/darner` `profile_pick`, before the title reads its storage)
//!    [`at_start`] writes the built-in save ([`SAVE_FILES`]) into the Benchmark profile's own
//!    `saves` folder, every time, and nowhere else. The settings run (`settings::bench_run`)
//!    answers the start screen, stands the character up, waits for the pipelines to settle,
//!    then flies the built-in city route (`darner_gpu::route::drive`) once per flight
//!    ([`Job::next`]): the baseline (every step at its best), each step's lower values one at a
//!    time, then a check of the picked settings ([`Job::choose`]) over the route's whole fast
//!    part. A flight whose start-time rows differ from the running ones writes them to the
//!    menu's file and the game restarts into the Benchmark profile again.
//! 3. At the end the winner ([`Job::winner`]) is saved as a named settings slot
//!    (`GraphicsProfiles\profile-N.ini`, menu value `profile_name_N`, [`slot_name`],
//!    [`pick_slot`]), the settings file and the menu's file are put back byte for byte, the job
//!    goes, and the game starts again as the player's profile, which opens the results screen
//!    ([`take_results`], [`take_note`]).
//!
//! A start that finds a job but is not the Benchmark profile (the run was cut off: a crash, the
//! game closed) puts the player's settings back and says so. Nothing here ever writes into a
//! player's own saves or profile folder.

use crate::profiles::{self, BENCHMARK};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// One file of the built-in save, relative to the profile's `saves` folder.
macro_rules! saved {
    ($p:literal) => {
        (
            $p,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tools/bench-kit/save/bench-base/saves/",
                $p
            )) as &[u8],
        )
    };
}

/// The benchmark save (`tools/bench-kit/save`, the owner's save, shipped by his decision): it
/// loads with the character seated at the beach bar.
pub const SAVE_FILES: &[(&str, &[u8])] = &[
    saved!("0009000000000001/00000000-0000-0000-0000-00007952987a/Player~333dc56ddffd8ea0/v36/0"),
    saved!("0009000000000001/00000000-0000-0000-0000-00007952987a/Player~333dc56ddffd8ea0/v36/1"),
    saved!(
        "0009000000000001/00000000-0000-0000-0000-00007952987a/Player~333dc56ddffd8ea0/v36/manifest"
    ),
    saved!("0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0000~f3a9b4e1a0576c96/v1/0"),
    saved!("0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0000~f3a9b4e1a0576c96/v1/1"),
    saved!(
        "0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0000~f3a9b4e1a0576c96/v1/manifest"
    ),
    saved!("0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0001~f3a9b5e1a0576e49/v1/0"),
    saved!("0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0001~f3a9b5e1a0576e49/v1/1"),
    saved!(
        "0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0001~f3a9b5e1a0576e49/v1/manifest"
    ),
    saved!("0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0002~f3a9b2e1a0576930/v1/0"),
    saved!("0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0002~f3a9b2e1a0576930/v1/1"),
    saved!(
        "0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0002~f3a9b2e1a0576930/v1/manifest"
    ),
    saved!(
        "0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0015~f3ad35e1a05a7da0/v244/0"
    ),
    saved!(
        "0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0015~f3ad35e1a05a7da0/v244/1"
    ),
    saved!(
        "0009000000000001/00000000-0000-0000-0000-00007952987a/SARC0015~f3ad35e1a05a7da0/v244/manifest"
    ),
    saved!(
        "0009000000000001/00000000-0000-0000-0000-00007952987a/SettingsProfileSettings~0b4e25fca06268d0/v9/0"
    ),
    saved!(
        "0009000000000001/00000000-0000-0000-0000-00007952987a/SettingsProfileSettings~0b4e25fca06268d0/v9/1"
    ),
    saved!(
        "0009000000000001/00000000-0000-0000-0000-00007952987a/SettingsProfileSettings~0b4e25fca06268d0/v9/manifest"
    ),
];


/// The goals as the advisor lists them (`studio::GOALS`); with the console profile and the
/// ray tracing choice they name the settings slot the result is saved as ([`slot_name`]).
pub const GOAL_NAMES: [&str; 7] = [
    "Stable 30",
    "Best FPS",
    "Balanced",
    "Max quality",
    "Native",
    "Low latency",
    "Stable 60",
];

/// The name a run's result is saved as: the goal, the console profile, the resolution and the
/// ray tracing chosen (`None`: the run did not set it) it was tuned for, so a Series S result
/// never replaces a Series X one, nor a 1080p or RT off result a 1440p or RT on one.
pub fn slot_name(goal: usize, series_s: bool, resolution: Option<&str>, rays: Option<bool>) -> String {
    let mut name = format!(
        "{} - {}",
        GOAL_NAMES[goal.min(GOAL_NAMES.len() - 1)],
        if series_s { "Series S" } else { "Series X" }
    );
    if let Some(size) = resolution {
        name += " - ";
        name += size;
    }
    if let Some(on) = rays {
        name += if on { " - RT on" } else { " - RT off" };
    }
    name
}

/// How a goal judges a set of settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aim {
    /// The best picture whose numbers pass [`passes`] for this goal.
    Reach(usize),
    /// The highest average FPS: a lower value is kept when it gives 3% or more.
    MostFps,
    /// The lowest 99th-percentile frame time: a lower value is kept when it takes 3% or more off.
    LeastP99,
}

/// Each goal's [`Aim`]. Native keeps the upscaler off and then aims for Max quality's 30 FPS.
pub fn aim(goal: usize) -> Aim {
    match goal {
        1 => Aim::MostFps,
        5 => Aim::LeastP99,
        4 => Aim::Reach(3),
        6 => Aim::Reach(6),
        g => Aim::Reach(g.min(3)),
    }
}

/// The run's files: `<data>\optimise\`.
pub fn dir(data: &Path) -> PathBuf {
    data.join("optimise")
}
pub fn job_file(data: &Path) -> PathBuf {
    dir(data).join("job.ini")
}
/// The player's settings file as it was, byte for byte.
pub fn settings_backup(data: &Path) -> PathBuf {
    dir(data).join("settings.ini.bak")
}
/// The menu's own file as it was (absent: there was none).
pub fn menu_backup(data: &Path) -> PathBuf {
    dir(data).join("menu_style.ini.bak")
}
/// What the player's profile says once it is back.
pub fn note_file(data: &Path) -> PathBuf {
    dir(data).join("result.txt")
}
/// The results screen's rows (`label<TAB>value` lines), for the player's profile.
pub fn results_file(data: &Path) -> PathBuf {
    dir(data).join("results.txt")
}
/// The shared settings file and the menu's file beside it (`settings::menu_path`).
pub fn settings_file(data: &Path) -> PathBuf {
    data.join("settings.ini")
}
pub fn menu_file(data: &Path) -> PathBuf {
    data.join("menu_style.ini")
}
/// The DLSS 5 rows' own file, beside the settings file.
pub fn dlss5_file(data: &Path) -> PathBuf {
    data.join("dlss5.ini")
}
fn dlss5_backup(data: &Path) -> PathBuf {
    dir(data).join("dlss5.ini.bak")
}
/// Marks a run begun with no DLSS 5 file: the end removes the one the run wrote.
fn dlss5_none(data: &Path) -> PathBuf {
    dir(data).join("dlss5.ini.none")
}
/// The fixed key of a run's DLSS 5 choice (`on` / `off`): neither a setting of the settings
/// file nor a start row, but DLSS 5's own file ([`dlss5_file`]), backed up like the others.
pub const DLSS5_KEY: &str = "~dlss5";

/// One value of a step: a label for the screens and the settings it gives, as the settings
/// file's `key = value`s; a key starting with `+` is a row of the menu's own file that only
/// takes effect at a start (`settings::extra::STARTS`).
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub label: String,
    pub settings: Vec<(String, String)>,
}

/// One setting the run tunes: its values from the best picture (index 0) down, and how much
/// picture a step down costs (the pick prefers the most FPS per cost).
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub key: String,
    pub label: String,
    pub weight: f32,
    pub values: Vec<Candidate>,
}

impl Step {
    /// Whether its values are rows that take effect at a start (a restart per value).
    pub fn restarts(&self) -> bool {
        self.values
            .iter()
            .any(|v| v.settings.iter().any(|(k, _)| k.starts_with('+')))
    }
}

/// One measured flight of the run.
#[derive(Clone, Debug, PartialEq)]
pub enum Trial {
    /// Every step at its best value.
    Base,
    /// Step `.0` at its value `.1`, every other step at its best.
    Step(usize, usize),
    /// The picked value of each step, flown over the whole fast part of the route.
    Check(Vec<usize>),
}

/// One flight's numbers: average FPS of the title's own Presents, their 99th percentile and
/// worst frame time in ms, and how many frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measure {
    pub fps: f32,
    pub p99: f32,
    pub worst: f32,
    pub frames: usize,
}

/// A flight's result.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Measured(Measure),
    Failed(String),
}

/// Seconds the estimate starts from before the run has timed its own steps: one measured
/// step without a restart (shaders settle, a 25 s flight), one with a restart (the boot, the
/// stand-up, a warm-up flight, then the step's flight), and what the final check adds (its
/// flight over the whole fast part, and a warm-up of all of it when the start has not flown
/// it yet).
pub const LIVE_SECS: f32 = 45.0;
pub const RESTART_SECS: f32 = 180.0;
pub const CHECK_EXTRA_SECS: f32 = 110.0;

/// The run between restarts: `<data>\optimise\job.ini`.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub goal: usize,
    /// The console profile the run tunes for (Series S: true).
    pub series_s: bool,
    /// The profile the run goes back to.
    pub back_to: String,
    /// Settings every flight has (frame rate uncapped, no generated frames: the numbers say
    /// what the card renders).
    pub fixed: Vec<(String, String)>,
    /// Settings the saved profile gets on top (the goal's own, such as the 30 FPS cap).
    pub keep: Vec<(String, String)>,
    pub steps: Vec<Step>,
    /// The flights so far, in order.
    pub done: Vec<(Trial, Outcome)>,
    /// The count of [`Job::done`] a restart was made at (its settings take effect at a start);
    /// a second restart for the same flight is not made.
    pub restarted_for: Option<usize>,
    /// The `+` rows this start runs with (written before the restart).
    pub started: Vec<(String, String)>,
    /// The slot the player chose to replace when all six were in use and none had the
    /// result's name (asked when the run was started).
    pub replace: Option<usize>,
    /// The run's own timings, for the estimate ([`LIVE_SECS`], [`RESTART_SECS`]).
    pub live_secs: f32,
    pub restart_secs: f32,
    /// When the last restart was asked for (Unix seconds): its time is measured to the
    /// first result after it.
    pub restart_began: Option<u64>,
}

/// Text in the job file: no line breaks, no separators of ours.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '|' | ',' | '=') {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn render_pairs(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}:{}", clean(k), clean(v)))
        .collect::<Vec<_>>()
        .join(",")
}

fn parse_pairs(text: &str) -> Option<Vec<(String, String)>> {
    text.split(',')
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            p.split_once(':')
                .map(|(a, b)| (a.trim().to_owned(), b.trim().to_owned()))
        })
        .collect()
}

fn render_outcome(o: &Outcome) -> String {
    match o {
        Outcome::Measured(m) => format!("{:.2} {:.2} {:.2} {}", m.fps, m.p99, m.worst, m.frames),
        Outcome::Failed(why) => format!("failed {}", clean(why)),
    }
}

fn parse_outcome(text: &str) -> Option<Outcome> {
    if let Some(why) = text.strip_prefix("failed") {
        return Some(Outcome::Failed(why.trim().to_owned()));
    }
    let w: Vec<&str> = text.split_whitespace().collect();
    let [fps, p99, worst, frames] = w[..] else {
        return None;
    };
    Some(Outcome::Measured(Measure {
        fps: fps.parse().ok()?,
        p99: p99.parse().ok()?,
        worst: worst.parse().ok()?,
        frames: frames.parse().ok()?,
    }))
}

fn render_trial(t: &Trial) -> String {
    match t {
        Trial::Base => "base".into(),
        Trial::Step(s, v) => format!("step {s} {v}"),
        Trial::Check(p) => format!(
            "check {}",
            p.iter().map(usize::to_string).collect::<Vec<_>>().join(" ")
        ),
    }
}

fn parse_trial(text: &str) -> Option<Trial> {
    let mut w = text.split_whitespace();
    match w.next()? {
        "base" => Some(Trial::Base),
        "step" => Some(Trial::Step(w.next()?.parse().ok()?, w.next()?.parse().ok()?)),
        "check" => Some(Trial::Check(
            w.map(|x| x.parse().ok()).collect::<Option<Vec<usize>>>()?,
        )),
        _ => None,
    }
}

/// The `+` rows of `pairs`, sorted: what a start has to run with.
pub fn start_rows(pairs: &[(String, String)]) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = pairs
        .iter()
        .filter(|(k, _)| k.starts_with('+'))
        .cloned()
        .collect();
    rows.sort();
    rows
}

impl Job {
    pub fn new(
        goal: usize,
        series_s: bool,
        back_to: &str,
        fixed: Vec<(String, String)>,
        keep: Vec<(String, String)>,
        steps: Vec<Step>,
    ) -> Job {
        let mut job = Job {
            goal,
            series_s,
            back_to: back_to.to_owned(),
            fixed,
            keep,
            steps,
            done: Vec::new(),
            restarted_for: None,
            started: Vec::new(),
            replace: None,
            live_secs: LIVE_SECS,
            restart_secs: RESTART_SECS,
            restart_began: None,
        };
        job.started = start_rows(&job.settings_for(&job.picks_of(&Trial::Base)));
        job
    }

    /// The ray tracing the player chose for the run (a fixed `+ray_tracing` row; `None`:
    /// the run leaves it as it is).
    pub fn rays(&self) -> Option<bool> {
        self.fixed
            .iter()
            .find(|(k, _)| k == "+ray_tracing")
            .map(|(_, v)| v != "off")
    }

    /// The resolution the player chose for the run (a fixed `resolution`).
    pub fn resolution(&self) -> Option<&str> {
        self.fixed.iter().find(|(k, _)| k == "resolution").map(|(_, v)| v.as_str())
    }

    /// DLSS 5 as the player chose it for the run (a fixed [`DLSS5_KEY`]).
    pub fn dlss5(&self) -> Option<bool> {
        self.fixed.iter().find(|(k, _)| k == DLSS5_KEY).map(|(_, v)| v == "on")
    }

    /// The name the result is saved as ([`slot_name`]).
    pub fn name(&self) -> String {
        slot_name(self.goal, self.series_s, self.resolution(), self.rays())
    }

    /// Each step's value index for flight `t`.
    pub fn picks_of(&self, t: &Trial) -> Vec<usize> {
        let mut picks = vec![0; self.steps.len()];
        match t {
            Trial::Base => {}
            Trial::Step(s, v) => {
                if let Some(p) = picks.get_mut(*s) {
                    *p = *v;
                }
            }
            Trial::Check(p) => {
                for (slot, v) in picks.iter_mut().zip(p) {
                    *slot = *v;
                }
            }
        }
        picks
    }

    /// The settings of `picks`: the fixed ones, then each step's value (a later key replaces
    /// an earlier one).
    pub fn settings_for(&self, picks: &[usize]) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut put = |(k, v): &(String, String)| {
            if let Some(x) = out.iter_mut().find(|x| x.0 == *k) {
                x.1 = v.clone();
            } else {
                out.push((k.clone(), v.clone()));
            }
        };
        self.fixed.iter().for_each(&mut put);
        for (step, &p) in self.steps.iter().zip(picks) {
            if let Some(v) = step.values.get(p).or(step.values.first()) {
                v.settings.iter().for_each(&mut put);
            }
        }
        out
    }

    /// Whether flight `t` needs a start other than the one running.
    pub fn needs_restart(&self, t: &Trial) -> bool {
        start_rows(&self.settings_for(&self.picks_of(t))) != self.started
    }

    fn measured(&self, want: &Trial) -> Option<Measure> {
        self.done.iter().find_map(|(t, o)| match o {
            Outcome::Measured(m) if t == want => Some(*m),
            _ => None,
        })
    }

    fn tried(&self, want: &Trial) -> bool {
        self.done.iter().any(|(t, _)| t == want)
    }

    /// The baseline: every step at its best.
    pub fn base(&self) -> Option<Measure> {
        self.measured(&Trial::Base)
    }

    /// Step `s` at value `v` against the baseline: (FPS, p99, worst) as factors. Value 0 is
    /// the baseline itself; `None` for a value not measured.
    pub fn ratio(&self, s: usize, v: usize) -> Option<(f32, f32, f32)> {
        if v == 0 {
            return Some((1.0, 1.0, 1.0));
        }
        let base = self.base()?;
        let m = self.measured(&Trial::Step(s, v))?;
        Some((
            m.fps / base.fps.max(0.001),
            m.p99 / base.p99.max(0.001),
            m.worst / base.worst.max(0.001),
        ))
    }

    /// What `picks` should measure, from the baseline and each step's own factor (the
    /// steps are taken as independent).
    pub fn predict(&self, picks: &[usize]) -> Option<Measure> {
        let base = self.base()?;
        let (mut f, mut p, mut w) = (1.0, 1.0, 1.0);
        for (s, &v) in picks.iter().enumerate() {
            let (a, b, c) = self.ratio(s, v)?;
            f *= a;
            p *= b;
            w *= c;
        }
        Some(Measure {
            fps: base.fps * f,
            p99: base.p99 * p,
            worst: base.worst * w,
            frames: base.frames,
        })
    }

    /// What a step's value gains as the goal counts it (above 1: better).
    fn gain(&self, s: usize, v: usize) -> Option<f32> {
        let (f, p, _) = self.ratio(s, v)?;
        Some(match aim(self.goal) {
            Aim::LeastP99 => 1.0 / p.max(0.001),
            _ => f,
        })
    }

    /// The value of each step the measurements pick (`extra`: that many more steps down after
    /// the goal is reached on paper, for a final check that fell short).
    ///
    /// - Reach: from the best picture, the step down with the most FPS per picture cost
    ///   (`ln(gain) / (weight x levels)`, 1% gain at least) is taken until the prediction
    ///   passes the goal.
    /// - Most FPS / Least p99: per step, each lower value that gains 3% or more over the one
    ///   kept so far.
    pub fn choose(&self, extra: usize) -> Vec<usize> {
        let n = self.steps.len();
        let mut c = vec![0; n];
        if self.base().is_none() {
            return c;
        }
        match aim(self.goal) {
            Aim::Reach(goal) => {
                let mut extra = extra;
                loop {
                    let Some(pred) = self.predict(&c) else { break };
                    if passes(goal, &pred) {
                        if extra == 0 {
                            break;
                        }
                        extra -= 1;
                    }
                    let mut best: Option<(f32, usize, usize)> = None;
                    for s in 0..n {
                        let Some(now) = self.gain(s, c[s]) else { continue };
                        for v in c[s] + 1..self.steps[s].values.len() {
                            let Some(g) = self.gain(s, v) else { continue };
                            let g = g / now;
                            if g > 1.01 {
                                let cost = self.steps[s].weight.max(0.05) * (v - c[s]) as f32;
                                let e = g.ln() / cost;
                                if best.is_none_or(|b| e > b.0) {
                                    best = Some((e, s, v));
                                }
                            }
                        }
                    }
                    let Some((_, s, v)) = best else { break };
                    c[s] = v;
                }
            }
            Aim::MostFps | Aim::LeastP99 => {
                for (s, pick) in c.iter_mut().enumerate() {
                    let mut kept = 1.0;
                    for v in 1..self.steps[s].values.len() {
                        if let Some(g) = self.gain(s, v)
                            && g >= kept * 1.03
                        {
                            *pick = v;
                            kept = g;
                        }
                    }
                }
            }
        }
        c
    }

    /// Whether step `s`'s value `v` is left out: a step that needs no restart stops going
    /// down once a value measured under 2% gain; its lower values are not flown (a value
    /// whose flight failed says nothing, so the next one is still flown).
    fn skipped(&self, s: usize, v: usize) -> bool {
        v >= 2 && !self.steps[s].restarts() && self.gain(s, v - 1).is_some_and(|g| g < 1.02)
    }

    /// Whether the baseline already meets a Reach goal: no step is flown, only the check.
    fn base_is_enough(&self) -> bool {
        match (aim(self.goal), self.base()) {
            (Aim::Reach(goal), Some(b)) => passes(goal, &b),
            _ => false,
        }
    }

    /// The flight to make next; `None`: the run is over.
    pub fn next(&self) -> Option<Trial> {
        if self.base().is_none() {
            let failed = self.done.iter().filter(|(t, _)| *t == Trial::Base).count();
            return (failed < 2).then_some(Trial::Base);
        }
        if !self.base_is_enough() {
            for s in 0..self.steps.len() {
                for v in 1..self.steps[s].values.len() {
                    let t = Trial::Step(s, v);
                    if !self.tried(&t) && !self.skipped(s, v) {
                        return Some(t);
                    }
                }
            }
        }
        let checks: Vec<&(Trial, Outcome)> = self
            .done
            .iter()
            .filter(|(t, _)| matches!(t, Trial::Check(_)))
            .collect();
        match checks.last() {
            None => Some(Trial::Check(self.choose(0))),
            Some((Trial::Check(p), Outcome::Measured(m))) => match aim(self.goal) {
                Aim::Reach(goal) if !passes(goal, m) && checks.len() < 3 => {
                    let more = self.choose(checks.len());
                    (more != *p).then_some(Trial::Check(more))
                }
                _ => None,
            },
            _ => None,
        }
    }

    pub fn finished(&self) -> bool {
        self.next().is_none()
    }

    /// The flights still to come as they stand now: every step value not yet flown nor left
    /// out, then the check (and its restart, when the picks need one).
    pub fn remaining(&self) -> Vec<Trial> {
        let mut out = Vec::new();
        if self.base().is_none() {
            out.push(Trial::Base);
        }
        let enough = self.base_is_enough();
        if !enough {
            for s in 0..self.steps.len() {
                for v in 1..self.steps[s].values.len() {
                    let t = Trial::Step(s, v);
                    if !self.tried(&t) && !self.skipped(s, v) {
                        out.push(t);
                    }
                }
            }
        }
        let checked = self.done.iter().any(|(t, _)| matches!(t, Trial::Check(_)));
        if !checked {
            out.push(Trial::Check(self.choose(0)));
        } else if let Some(t @ Trial::Check(_)) = self.next() {
            out.push(t);
        }
        out
    }

    /// Seconds still to go (the flight under way included), from the run's own timings. With
    /// a restart under way ([`Job::restart_began`]) the next flight carries its boot.
    pub fn estimate_secs(&self) -> f32 {
        let mut started = self.started.clone();
        let mut booting = self.restart_began.is_some();
        let mut secs = 0.0;
        for t in self.remaining() {
            let rows = start_rows(&self.settings_for(&self.picks_of(&t)));
            let boot = std::mem::take(&mut booting);
            secs += if rows != started || boot {
                started = rows;
                self.restart_secs
            } else {
                self.live_secs
            };
            if matches!(t, Trial::Check(_)) {
                secs += CHECK_EXTRA_SECS;
            }
        }
        secs
    }

    /// The flights of the whole run as it stands (done and to come).
    pub fn total(&self) -> usize {
        self.done.len() + self.remaining().len()
    }

    /// Takes flight `t`'s outcome.
    pub fn record(&mut self, t: Trial, outcome: Outcome) {
        self.done.push((t, outcome));
        self.restarted_for = None;
    }

    /// A timing of the run's own: a step without (`restart` false) or with a restart.
    pub fn timed(&mut self, restart: bool, secs: f32) {
        let (slot, low, high) = if restart {
            (&mut self.restart_secs, 60.0, 900.0)
        } else {
            (&mut self.live_secs, 20.0, 300.0)
        };
        *slot = 0.5 * *slot + 0.5 * secs.clamp(low, high);
    }

    /// The settings the run found and the check's numbers: the check that passed the goal,
    /// else (but for Stable 30, where nothing is kept) the check with the most FPS.
    pub fn winner(&self) -> Option<(Vec<usize>, Measure)> {
        let checks: Vec<(Vec<usize>, Measure)> = self
            .done
            .iter()
            .filter_map(|(t, o)| match (t, o) {
                (Trial::Check(p), Outcome::Measured(m)) => Some((self.picks_of(&Trial::Check(p.clone())), *m)),
                _ => None,
            })
            .collect();
        match aim(self.goal) {
            Aim::Reach(goal) => {
                if let Some(w) = checks.iter().find(|(_, m)| passes(goal, m)) {
                    return Some(w.clone());
                }
                if is_stable(self.goal) {
                    return None;
                }
                checks
                    .into_iter()
                    .max_by(|a, b| a.1.fps.total_cmp(&b.1.fps))
            }
            _ => checks.into_iter().last(),
        }
    }

    /// The best check (by FPS), else the best flight, for the note when nothing is kept.
    pub fn best_measure(&self) -> Option<Measure> {
        let best = |check: bool| {
            self.done
                .iter()
                .filter(|(t, _)| matches!(t, Trial::Check(_)) == check)
                .filter_map(|(_, o)| match o {
                    Outcome::Measured(m) => Some(*m),
                    Outcome::Failed(_) => None,
                })
                .max_by(|a, b| a.fps.total_cmp(&b.fps))
        };
        best(true).or_else(|| best(false))
    }

    /// Whether the run ended without a baseline: it could not be flown (twice).
    pub fn base_failed(&self) -> bool {
        self.base().is_none() && self.done.iter().any(|(t, _)| *t == Trial::Base)
    }

    /// The best FPS any flight measured (for the note when nothing is kept).
    pub fn best_fps(&self) -> Option<f32> {
        self.done
            .iter()
            .filter_map(|(_, o)| match o {
                Outcome::Measured(m) => Some(m.fps),
                Outcome::Failed(_) => None,
            })
            .fold(None, |a: Option<f32>, f| Some(a.map_or(f, |a| a.max(f))))
    }

    pub fn render(&self) -> String {
        let mut out =
            String::from("; Darner's F1 benchmark in progress. Deleted when it ends.\n[job]\n");
        out += &format!(
            "goal = {}\nseries_s = {}\nback_to = {}\n",
            self.goal,
            u8::from(self.series_s),
            clean(&self.back_to),
        );
        out += &format!("fixed = {}\nkeep = {}\nstarted = {}\n", render_pairs(&self.fixed), render_pairs(&self.keep), render_pairs(&self.started));
        out += &format!("live_secs = {:.1}\nrestart_secs = {:.1}\n", self.live_secs, self.restart_secs);
        if let Some(r) = self.restarted_for {
            out += &format!("restarted_for = {r}\n");
        }
        if let Some(r) = self.replace {
            out += &format!("replace = {r}\n");
        }
        if let Some(r) = self.restart_began {
            out += &format!("restart_began = {r}\n");
        }
        for (i, s) in self.steps.iter().enumerate() {
            out += &format!("step.{i} = {}|{}|{:.2}\n", clean(&s.key), clean(&s.label), s.weight);
            for (j, v) in s.values.iter().enumerate() {
                out += &format!("value.{i}.{j} = {}|{}\n", clean(&v.label), render_pairs(&v.settings));
            }
        }
        for (i, (t, o)) in self.done.iter().enumerate() {
            out += &format!("trial.{i} = {}|{}\n", render_trial(t), render_outcome(o));
        }
        out
    }

    pub fn parse(text: &str) -> Option<Job> {
        let mut goal = None;
        let mut series_s = false;
        let mut back_to = None;
        let mut fixed = Vec::new();
        let mut keep = Vec::new();
        let mut started = Vec::new();
        let mut live_secs = LIVE_SECS;
        let mut restart_secs = RESTART_SECS;
        let mut restarted_for = None;
        let mut replace = None;
        let mut restart_began = None;
        let mut steps: Vec<(usize, Step)> = Vec::new();
        let mut values: Vec<(usize, usize, Candidate)> = Vec::new();
        let mut trials: Vec<(usize, Trial, Outcome)> = Vec::new();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            if let Some(n) = k.strip_prefix("step.").and_then(|n| n.parse::<usize>().ok()) {
                let mut w = v.split('|');
                let (key, label, weight) = (w.next()?, w.next()?, w.next()?);
                steps.push((
                    n,
                    Step {
                        key: key.trim().to_owned(),
                        label: label.trim().to_owned(),
                        weight: weight.trim().parse().ok()?,
                        values: Vec::new(),
                    },
                ));
            } else if let Some(rest) = k.strip_prefix("value.") {
                let (a, b) = rest.split_once('.')?;
                let (label, pairs) = v.split_once('|')?;
                values.push((
                    a.parse().ok()?,
                    b.parse().ok()?,
                    Candidate {
                        label: label.trim().to_owned(),
                        settings: parse_pairs(pairs)?,
                    },
                ));
            } else if let Some(n) = k.strip_prefix("trial.").and_then(|n| n.parse::<usize>().ok()) {
                let (t, o) = v.split_once('|')?;
                trials.push((n, parse_trial(t)?, parse_outcome(o.trim())?));
            } else {
                match k {
                    "goal" => goal = v.parse::<usize>().ok().filter(|g| *g < GOAL_NAMES.len()),
                    "series_s" => series_s = v == "1",
                    "back_to" => back_to = Some(v.to_owned()),
                    "fixed" => fixed = parse_pairs(v)?,
                    "keep" => keep = parse_pairs(v)?,
                    "started" => started = parse_pairs(v)?,
                    "live_secs" => live_secs = v.parse().unwrap_or(LIVE_SECS),
                    "restart_secs" => restart_secs = v.parse().unwrap_or(RESTART_SECS),
                    "restarted_for" => restarted_for = v.parse().ok(),
                    "replace" => replace = v.parse::<usize>().ok().filter(|r| *r < 6),
                    "restart_began" => restart_began = v.parse().ok(),
                    _ => {}
                }
            }
        }
        steps.sort_by_key(|s| s.0);
        if steps.iter().enumerate().any(|(i, s)| s.0 != i) {
            return None;
        }
        let mut steps: Vec<Step> = steps.into_iter().map(|s| s.1).collect();
        values.sort_by_key(|v| (v.0, v.1));
        for (a, b, c) in values {
            let step = steps.get_mut(a)?;
            if step.values.len() != b {
                return None;
            }
            step.values.push(c);
        }
        if steps.iter().any(|s| s.values.is_empty()) {
            return None;
        }
        trials.sort_by_key(|t| t.0);
        if trials.iter().enumerate().any(|(i, t)| t.0 != i) {
            return None;
        }
        for (_, t, _) in &trials {
            let ok = match t {
                Trial::Base => true,
                Trial::Step(s, v) => steps.get(*s).is_some_and(|x| *v < x.values.len()),
                Trial::Check(p) => p.len() == steps.len() && p.iter().zip(&steps).all(|(v, s)| *v < s.values.len()),
            };
            if !ok {
                return None;
            }
        }
        let back_to = back_to.filter(|b| !b.is_empty() && b != BENCHMARK)?;
        Some(Job {
            goal: goal?,
            series_s,
            back_to,
            fixed,
            keep,
            steps,
            done: trials.into_iter().map(|(_, t, o)| (t, o)).collect(),
            restarted_for,
            started,
            replace,
            live_secs,
            restart_secs,
            restart_began,
        })
    }

    pub fn load(data: &Path) -> Option<Job> {
        Job::parse(&std::fs::read_to_string(job_file(data)).ok()?)
    }

    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        write_whole(&job_file(data), self.render().as_bytes())
    }
}
/// A file written whole: a new file renamed over the old one.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new);
    std::fs::write(&new, bytes)?;
    std::fs::rename(&new, path)
}

/// The least a flight must have: about 20 s of frames (a step's flight measures 25 s of the
/// route, the final check its whole fast part, about 69 s).
const LEAST_MS: f32 = 19_900.0;

/// A flight's frame times (ms) as numbers; `None` for too little or broken data.
pub fn measure(mut samples: Vec<f32>) -> Option<Measure> {
    if samples.len() < 2 || samples.iter().any(|ms| !ms.is_finite() || *ms <= 0.0) {
        return None;
    }
    let total: f32 = samples.iter().sum();
    if total < LEAST_MS {
        return None;
    }
    let fps = 1000.0 * samples.len() as f32 / total;
    samples.sort_unstable_by(f32::total_cmp);
    let p99 = samples[(samples.len() * 99).div_ceil(100) - 1];
    let worst = samples[samples.len() - 1];
    Some(Measure {
        fps,
        p99,
        worst,
        frames: samples.len(),
    })
}

/// What every goal's limit allows on top: 2% (a flight that measures 29.8 FPS for a 30 FPS
/// goal is noise, not a miss).
pub const SLACK: f32 = 1.02;

/// A goal's limits before [`SLACK`]: least FPS, most p99 and most worst frame time (ms).
/// Whether `goal` is a Stable one (30 or 60): it keeps nothing when no check holds it.
pub fn is_stable(goal: usize) -> bool {
    matches!(goal, 0 | 6)
}

/// The frame rate a Stable goal holds (its results' text), 0 for the others.
pub fn stable_fps(goal: usize) -> u32 {
    match goal {
        0 => 30,
        6 => 60,
        _ => 0,
    }
}

pub fn limits(goal: usize) -> Option<(f32, f32, f32)> {
    match goal {
        0 => Some((30.0, 36.0, 50.0)),
        2 => Some((45.0, 33.4, f32::INFINITY)),
        3 => Some((30.0, 50.0, f32::INFINITY)),
        6 => Some((60.0, 20.0, 33.4)),
        _ => None,
    }
}

/// Whether a flight meets its goal, each limit with [`SLACK`]:
///
/// - Stable 30: 30 FPS or more, p99 at most 36 ms, worst at most 50 ms (the advisor's live
///   test).
/// - Best FPS and Low latency: p99 at most 2x (Best FPS) or 1.5x (Low latency) the average
///   frame time: no stutter hidden behind a high average.
/// - Balanced: 45 FPS or more with p99 at most 33.4 ms (never below 30 in the slow frames).
/// - Max quality: 30 FPS or more with p99 at most 50 ms.
/// - Native: any measured flight.
/// - Stable 60: 60 FPS or more, p99 at most 20 ms, worst at most 33.4 ms (never a frame
///   below 30).
pub fn passes(goal: usize, m: &Measure) -> bool {
    let mean = 1000.0 / m.fps.max(0.001);
    if let Some((fps, p99, worst)) = limits(goal) {
        return m.fps * SLACK >= fps && m.p99 <= p99 * SLACK && m.worst <= worst * SLACK;
    }
    match goal {
        1 => m.p99 <= 2.0 * SLACK * mean,
        4 => true,
        _ => m.p99 <= 1.5 * SLACK * mean,
    }
}

/// The settings slot (0-based of six) a result named `name` goes to: a slot already called
/// that (the same test's earlier result is replaced), else the first slot with no file, else
/// none (nothing of the player's is overwritten). `names` are the slots' own names (`None`:
/// never named), `used` whether each has a file.
pub fn pick_slot(names: &[Option<String>; 6], used: &[bool; 6], name: &str) -> Option<usize> {
    let same = |n: &Option<String>| {
        n.as_deref()
            .is_some_and(|n| n.trim().eq_ignore_ascii_case(name.trim()))
    };
    names
        .iter()
        .position(same)
        .or_else(|| used.iter().position(|u| !u))
}

/// [`pick_slot`], else the slot the player chose to replace (`replace`, asked at the start
/// when all six were in use).
pub fn slot_for(names: &[Option<String>; 6], used: &[bool; 6], name: &str, replace: Option<usize>) -> Option<usize> {
    pick_slot(names, used, name).or(replace.filter(|r| *r < 6))
}

/// The menu's file text with `key = value` set: the line replaced where it is, else added.
pub fn with_menu_value(text: &str, key: &str, value: &str) -> String {
    let mut out = String::new();
    let mut done = false;
    for line in text.lines() {
        if line.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
            if !done {
                out += &format!("{key} = {value}\n");
                done = true;
            }
        } else {
            out += line;
            out.push('\n');
        }
    }
    if !done {
        out += &format!("{key} = {value}\n");
    }
    out
}

/// Writes the built-in save into the Benchmark profile's `saves` folder: that folder is emptied
/// first (it is the Benchmark profile's alone), then every file is written. Returns the folder.
pub fn write_save(data: &Path) -> std::io::Result<PathBuf> {
    let saves = profiles::folder(data, BENCHMARK).join("saves");
    // Never anything but `<data>\profiles\benchmark\saves`.
    let tail: Vec<_> = saves
        .components()
        .rev()
        .take(3)
        .map(|c| c.as_os_str().to_owned())
        .collect();
    if tail != ["saves", BENCHMARK, "profiles"]
        || saves.parent().and_then(Path::parent).and_then(Path::parent) != Some(data)
    {
        return Err(std::io::Error::other(
            "not the Benchmark profile's saves folder",
        ));
    }
    if saves.exists() {
        std::fs::remove_dir_all(&saves)?;
    }
    for (name, bytes) in SAVE_FILES {
        let path = saves.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, bytes)?;
    }
    Ok(saves)
}

/// Starts a run from the player's profile: the settings file, the menu's file and DLSS 5's
/// file backed up, the job written. The caller restarts as the Benchmark profile.
pub fn begin(data: &Path, job: &Job) -> std::io::Result<()> {
    let settings = std::fs::read(settings_file(data))?;
    std::fs::create_dir_all(dir(data))?;
    write_whole(&settings_backup(data), &settings)?;
    match std::fs::read(menu_file(data)) {
        Ok(menu) => write_whole(&menu_backup(data), &menu)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let _ = std::fs::remove_file(menu_backup(data));
        }
        Err(e) => return Err(e),
    }
    let _ = std::fs::remove_file(dlss5_none(data));
    match std::fs::read(dlss5_file(data)) {
        Ok(bytes) => write_whole(&dlss5_backup(data), &bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let _ = std::fs::remove_file(dlss5_backup(data));
            write_whole(&dlss5_none(data), b"")?;
        }
        Err(e) => return Err(e),
    }
    let _ = std::fs::remove_file(note_file(data));
    let _ = std::fs::remove_file(results_file(data));
    job.save(data)
}

/// The value the player's own settings file (its backup, while a run is on) has for `key`:
/// `default` when it has none.
pub fn backup_value(data: &Path, key: &str) -> String {
    let text = std::fs::read(settings_backup(data))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    value_in(&text, key)
}

/// `key`'s value in a settings file's text (`default` when it has none).
pub fn value_in(text: &str, key: &str) -> String {
    text.lines()
        .filter(|l| !l.trim_start().starts_with([';', '#', '[']))
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim() == key)
        .map_or_else(|| "default".to_owned(), |(_, v)| v.trim().to_owned())
}

/// Ends a run: the settings file put back byte for byte, the menu's file as it was with
/// `slot_name` (`profile_name_N`, name) set, `note` and the results screen's rows (`results`,
/// `label<TAB>value` lines; empty: none) kept for the player's profile, the job and the
/// backups gone. An error leaves the job and the backups where they are.
pub fn end(data: &Path, slot_name: Option<(usize, &str)>, note: &str, results: &str) -> std::io::Result<()> {
    let settings = std::fs::read(settings_backup(data))?;
    write_whole(&settings_file(data), &settings)?;
    let menu = match std::fs::read(menu_backup(data)) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    match (menu, slot_name) {
        (Some(bytes), None) => write_whole(&menu_file(data), &bytes)?,
        (menu, Some((n, name))) => {
            let text = menu
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            write_whole(
                &menu_file(data),
                with_menu_value(&text, &format!("profile_name_{n}"), &clean(name)).as_bytes(),
            )?;
        }
        (None, None) => {}
    }
    match std::fs::read(dlss5_backup(data)) {
        Ok(bytes) => write_whole(&dlss5_file(data), &bytes)?,
        Err(_) if dlss5_none(data).is_file() => {
            let _ = std::fs::remove_file(dlss5_file(data));
        }
        Err(_) => {}
    }
    write_whole(&note_file(data), note.as_bytes())?;
    if results.trim().is_empty() {
        let _ = std::fs::remove_file(results_file(data));
    } else {
        write_whole(&results_file(data), results.as_bytes())?;
    }
    for file in [job_file(data), settings_backup(data), menu_backup(data), dlss5_backup(data), dlss5_none(data)] {
        let _ = std::fs::remove_file(file);
    }
    Ok(())
}

/// The results screen's rows kept for the player's profile, taken (shown once; take them
/// before [`take_note`], which removes the run's folder).
pub fn take_results(data: &Path) -> Option<String> {
    let path = results_file(data);
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    Some(text).filter(|t| !t.trim().is_empty())
}

/// The result kept for the player's profile, taken (shown once).
pub fn take_note(data: &Path) -> Option<String> {
    let path = note_file(data);
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(dir(data));
    Some(text.trim().to_owned()).filter(|t| !t.is_empty())
}

/// This run is the benchmark's ([`at_start`]).
static HERE: AtomicBool = AtomicBool::new(false);

/// Whether this run is a benchmark run (the Benchmark profile with a job).
pub fn running_here() -> bool {
    HERE.load(Ordering::Relaxed)
}

/// The stand-up push: the left stick held forward on every pad the title sees.
static STAND: AtomicBool = AtomicBool::new(false);

pub fn standing_push() -> bool {
    STAND.load(Ordering::Relaxed)
}

pub fn set_standing_push(on: bool) {
    STAND.store(on, Ordering::Relaxed);
}

/// At the start, before the title reads its storage (`apps/darner` `profile_pick`): whether
/// this run plays as the Benchmark profile. `asked` is `DARNER_PROFILE`.
///
/// - The Benchmark profile asked and a job there: the built-in save is written into its
///   folder and this run is the benchmark's (true). If the save cannot be written, the run is
///   ended as cut off (false).
/// - A job there but another profile (the run was cut off): the player's settings go back.
/// - The Benchmark profile asked without a job: false (the caller plays as the first profile).
pub fn at_start(data: &Path, asked: Option<&str>) -> bool {
    let benchmark = asked.is_some_and(|a| a.trim() == BENCHMARK);
    let job = job_file(data).is_file();
    match (benchmark, job) {
        (true, true) => match write_save(data) {
            Ok(saves) => {
                println!(
                    "benchmark      the built-in save written to {}",
                    saves.display()
                );
                HERE.store(true, Ordering::Relaxed);
                true
            }
            Err(e) => {
                println!("benchmark      the save was not written ({e}): the run ends");
                cut_off(
                    data,
                    "Benchmark not started: its save could not be written. Your settings were kept.",
                );
                false
            }
        },
        (false, true) => {
            cut_off(data, "Benchmark interrupted • your settings were restored");
            false
        }
        _ => false,
    }
}

/// A run cut off: the player's settings back (when there is a backup), else the job alone goes.
fn cut_off(data: &Path, note: &str) {
    if settings_backup(data).is_file() {
        match end(data, None, note, "") {
            Ok(()) => println!("benchmark      a run was cut off: the settings file was put back"),
            Err(e) => println!(
                "benchmark      a run was cut off; the settings file was not put back ({e}); the backup is in {}",
                dir(data).display()
            ),
        }
    } else {
        let _ = std::fs::remove_file(job_file(data));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_for(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("darner-optimise-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// A step over `key` with `values` (best first); `start`: a row taken at a start.
    fn step(key: &str, values: &[&str], start: bool) -> Step {
        let k = if start { format!("+{key}") } else { key.to_owned() };
        Step {
            key: key.into(),
            label: key.into(),
            weight: 1.0,
            values: values
                .iter()
                .map(|v| Candidate {
                    label: (*v).into(),
                    settings: vec![(k.clone(), (*v).into())],
                })
                .collect(),
        }
    }

    fn m(fps: f32, p99: f32, worst: f32) -> Outcome {
        Outcome::Measured(Measure {
            fps,
            p99,
            worst,
            frames: 1000,
        })
    }

    /// A Balanced job (45 FPS, p99 33.4 ms): upscaler, textures, ray tracing (a start row).
    fn balanced() -> Job {
        Job::new(
            2,
            true,
            "p2",
            vec![("frame_rate".into(), "unlimited".into())],
            vec![],
            vec![
                step("upscaler_mode", &["quality", "balanced", "performance"], false),
                step("texture_detail", &["full", "1 level down", "2 levels down"], false),
                step("ray_tracing", &["hardware", "software", "off"], true),
            ],
        )
    }

    /// Flies the job with `fps` for each flight as its settings stand.
    fn fly(job: &mut Job, fps: impl Fn(&[usize]) -> f32) -> Vec<Trial> {
        let mut flown = Vec::new();
        while let Some(t) = job.next() {
            let f = fps(&job.picks_of(&t));
            job.record(t.clone(), m(f, 1000.0 / f * 1.3, 1000.0 / f * 1.6));
            flown.push(t);
            assert!(flown.len() < 50, "the run ends");
        }
        flown
    }

    #[test]
    fn a_job_round_trips_and_resumes_where_it_was() {
        let data = folder_for("job");
        let mut job = balanced();
        job.replace = Some(4);
        job.restart_began = Some(1_765_000_000);
        job.record(Trial::Base, m(30.0, 40.0, 55.0));
        job.record(Trial::Step(0, 1), Outcome::Failed("route: given up".into()));
        job.restarted_for = Some(2);
        job.timed(false, 55.0);
        job.save(&data).unwrap();
        let back = Job::load(&data).unwrap();
        assert_eq!(back, job);
        assert!(back.series_s);
        assert_eq!(back.started, vec![("+ray_tracing".to_owned(), "hardware".to_owned())]);
        assert_eq!(back.next(), Some(Trial::Step(0, 2)), "a failed value does not stop the step");
        assert_eq!(back.live_secs, 50.0);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn broken_jobs_are_not_read() {
        assert_eq!(Job::parse(""), None);
        let ok = balanced().render();
        assert!(Job::parse(&ok).is_some());
        assert_eq!(Job::parse(&ok.replace("goal = 2", "goal = 9")), None, "no such goal");
        assert_eq!(Job::parse(&ok.replace("back_to = p2", "back_to = benchmark")), None);
        assert_eq!(Job::parse(&ok.replace("value.1.1 ", "value.1.4 ")), None, "a gap in the values");
        assert_eq!(Job::parse(&format!("{ok}trial.0 = step 7 1|failed x\n")), None, "no such step");
        assert_eq!(Job::parse(&format!("{ok}trial.1 = base|failed x\n")), None, "a gap in the flights");
    }

    #[test]
    fn the_run_measures_every_step_then_checks_the_cheapest_picks() {
        // Each step down: upscaler +20% a level, textures nothing, ray tracing +35% / +60%.
        let fps = |p: &[usize]| {
            let up = [1.0, 1.2, 1.4][p[0]];
            let rt = [1.0, 1.35, 1.6][p[2]];
            30.0 * up * rt
        };
        let mut job = balanced();
        let flown = fly(&mut job, fps);
        assert_eq!(
            flown[..6],
            [
                Trial::Base,
                Trial::Step(0, 1),
                Trial::Step(0, 2),
                Trial::Step(1, 1),
                Trial::Step(2, 1),
                Trial::Step(2, 2),
            ],
            "textures gained nothing: their second level is left out"
        );
        // 45 FPS from 30: ray tracing software (x1.35, cost 1) then the upscaler one level.
        let (picks, measure) = job.winner().unwrap();
        assert_eq!(picks, vec![1, 0, 1]);
        assert!(passes(2, &measure));
        assert_eq!(flown.len(), 7);
        assert!(job.finished());
    }

    #[test]
    fn a_check_that_falls_short_goes_one_step_further() {
        let mut job = balanced();
        // The steps alone say 45 FPS; together they measure less, so the check fails once.
        let fps = |p: &[usize]| {
            let up = [1.0, 1.2, 1.4][p[0]];
            let rt = [1.0, 1.35, 1.6][p[2]];
            let both = if p[0] > 0 && p[2] > 0 { 0.9 } else { 1.0 };
            30.0 * up * rt * both
        };
        let flown = fly(&mut job, fps);
        let checks: Vec<&Trial> = flown.iter().filter(|t| matches!(t, Trial::Check(_))).collect();
        assert!(checks.len() >= 2 && checks.len() <= 3);
        let (picks, m) = job.winner().unwrap();
        assert!(passes(2, &m), "{picks:?} {m:?}");
    }

    #[test]
    fn a_baseline_that_meets_the_goal_is_only_checked() {
        let mut job = balanced();
        let flown = fly(&mut job, |_| 90.0);
        assert_eq!(flown, vec![Trial::Base, Trial::Check(vec![0, 0, 0])]);
        assert_eq!(job.winner().unwrap().0, vec![0, 0, 0]);
    }

    #[test]
    fn best_fps_keeps_each_value_that_gives_three_percent() {
        let mut job = balanced();
        job.goal = 1;
        let fps = |p: &[usize]| {
            let up = [1.0, 1.2, 1.4][p[0]];
            let tex = [1.0, 1.01, 1.02][p[1]];
            let rt = [1.0, 1.02, 1.5][p[2]];
            60.0 * up * tex * rt
        };
        fly(&mut job, fps);
        assert_eq!(job.winner().unwrap().0, vec![2, 0, 2]);
    }

    #[test]
    fn stable_60_keeps_nothing_when_no_check_holds_60() {
        let mut job = balanced();
        job.goal = 6;
        assert_eq!(aim(6), Aim::Reach(6));
        fly(&mut job, |p| 40.0 + p.iter().sum::<usize>() as f32);
        assert_eq!(job.winner(), None);
        assert!(job.name().starts_with("Stable 60"));
        assert_eq!((stable_fps(0), stable_fps(6), stable_fps(2)), (30, 60, 0));
    }

    #[test]
    fn stable_30_keeps_nothing_when_no_check_holds_30() {
        let mut job = balanced();
        job.goal = 0;
        fly(&mut job, |p| 12.0 + p.iter().sum::<usize>() as f32);
        assert_eq!(job.winner(), None);
        assert!(job.best_fps().is_some_and(|f| f > 12.0));
        // two failed baselines end the run
        let mut job = balanced();
        job.record(Trial::Base, Outcome::Failed("x".into()));
        assert_eq!(job.next(), Some(Trial::Base));
        job.record(Trial::Base, Outcome::Failed("x".into()));
        assert_eq!(job.next(), None);
        assert_eq!(job.winner(), None);
        assert!(job.base_failed() && !balanced().base_failed());
    }

    #[test]
    fn the_estimate_counts_restarts_and_shrinks_as_steps_are_left_out() {
        let job = balanced();
        // The baseline runs in the first start (its rows are written before it).
        assert!(!job.needs_restart(&Trial::Base));
        assert!(job.needs_restart(&Trial::Step(2, 1)));
        let first = job.estimate_secs();
        // base + 4 live values + 2 restarts + check (back to hardware: a restart)
        let want = LIVE_SECS * 5.0 + RESTART_SECS * 3.0 + CHECK_EXTRA_SECS;
        assert!((first - want).abs() < 0.5, "{first} vs {want}");
        assert_eq!(job.total(), 8);
        let mut job = job;
        job.record(Trial::Base, m(30.0, 40.0, 50.0));
        job.record(Trial::Step(0, 1), m(30.1, 40.0, 50.0));
        assert!(job.estimate_secs() < first - LIVE_SECS * 2.0 + 1.0, "upscaler's last level left out");
        job.timed(true, 400.0);
        assert_eq!(job.restart_secs, (RESTART_SECS + 400.0) / 2.0);
    }

    #[test]
    fn settings_put_each_step_on_the_fixed_ones() {
        let job = balanced();
        let pairs = job.settings_for(&[2, 0, 1]);
        assert_eq!(
            pairs,
            [
                ("frame_rate", "unlimited"),
                ("upscaler_mode", "performance"),
                ("texture_detail", "full"),
                ("+ray_tracing", "software"),
            ]
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
        );
        assert_eq!(slot_name(2, true, None, None), "Balanced - Series S");
        assert_eq!(slot_name(0, false, None, Some(true)), "Stable 30 - Series X - RT on");
        assert_eq!(
            slot_name(1, true, Some("1920x1080"), Some(false)),
            "Best FPS - Series S - 1920x1080 - RT off"
        );
        let mut chosen = balanced();
        assert_eq!((chosen.rays(), chosen.resolution(), chosen.dlss5()), (None, None, None));
        chosen.fixed.push(("+ray_tracing".into(), "off".into()));
        chosen.fixed.push(("resolution".into(), "2560x1440".into()));
        chosen.fixed.push((DLSS5_KEY.into(), "on".into()));
        assert_eq!(chosen.name(), "Balanced - Series S - 2560x1440 - RT off");
        assert_eq!(chosen.dlss5(), Some(true));
        assert_eq!(value_in("[s]\n; c\nframe_rate = 60\n", "frame_rate"), "60");
        assert_eq!(value_in("a = 1\n", "frame_rate"), "default");
        assert_eq!(aim(4), Aim::Reach(3));
    }

    #[test]
    fn scoring_per_goal() {
        assert!(measure(vec![33.333; 600]).is_some_and(|m| passes(0, &m)));
        assert!(!measure(vec![35.0; 600]).is_some_and(|m| passes(0, &m)));
        let mut spike = vec![33.333; 600];
        spike[100] = 65.0;
        assert!(!passes(0, &measure(spike).unwrap()));
        // 2% slack: 29.8 FPS holds a 30 FPS goal, 29 does not
        let at = |fps: f32, p99: f32, worst: f32| Measure { fps, p99, worst, frames: 2000 };
        assert!(passes(0, &at(29.8, 36.5, 50.9)));
        assert!(!passes(0, &at(29.0, 34.0, 40.0)));
        assert!(!passes(0, &at(29.8, 38.6, 104.4)), "the slow frames still count");
        assert!(passes(2, &at(44.2, 34.0, 90.0)) && !passes(2, &at(43.9, 30.0, 40.0)));
        assert!(passes(6, &at(59.0, 20.3, 34.0)), "60 within the 2% slack");
        assert!(!passes(6, &at(57.0, 18.0, 25.0)) && !passes(6, &at(61.0, 22.0, 30.0)));
        assert!(!passes(6, &at(61.0, 19.0, 40.0)), "a frame under 30 fails it");
        assert_eq!(measure(vec![]), None);
        assert_eq!(measure(vec![33.3; 10]), None, "too short");
        assert_eq!(measure(vec![f32::NAN; 1000]), None);
        let hundred = measure(vec![10.0; 3000]).unwrap();
        assert_eq!(
            (hundred.fps.round(), hundred.p99, hundred.worst, hundred.frames),
            (100.0, 10.0, 10.0, 3000)
        );
        // a 25 s step flight is enough
        assert!(measure(vec![16.7; 1500]).is_some());
        let steady = Measure { fps: 100.0, p99: 15.0, worst: 30.0, frames: 1 };
        let stutter = Measure { fps: 120.0, p99: 20.0, worst: 60.0, frames: 1 };
        assert!(passes(1, &steady) && !passes(1, &stutter));
        assert!(passes(5, &steady) && !passes(5, &stutter));
        assert!(passes(2, &Measure { fps: 50.0, p99: 30.0, worst: 40.0, frames: 1 }));
        assert!(!passes(2, &Measure { fps: 44.0, p99: 25.0, worst: 30.0, frames: 1 }));
        assert!(passes(3, &Measure { fps: 31.0, p99: 45.0, worst: 80.0, frames: 1 }));
    }

    #[test]
    fn a_full_set_of_slots_uses_the_one_the_player_chose_and_the_job_keeps_it() {
        let names: [Option<String>; 6] = std::array::from_fn(|i| Some(format!("Mine {i}")));
        assert_eq!(slot_for(&names, &[true; 6], "Best FPS", None), None);
        assert_eq!(slot_for(&names, &[true; 6], "Best FPS", Some(4)), Some(4));
        assert_eq!(slot_for(&names, &[true; 6], "Best FPS", Some(9)), None);
        // A same-named slot or a free one still wins over the choice.
        let mut named = names.clone();
        named[2] = Some("Best FPS".into());
        assert_eq!(slot_for(&named, &[true; 6], "Best FPS", Some(4)), Some(2));
        let mut job = Job::new(1, false, "main", vec![], vec![], vec![step("k", &["v"], false)]);
        job.replace = Some(3);
        assert_eq!(Job::parse(&job.render()).unwrap().replace, Some(3));
        job.replace = None;
        assert_eq!(Job::parse(&job.render()).unwrap().replace, None);
    }

    #[test]
    fn the_winner_takes_the_same_named_slot_else_the_first_free_one() {
        let none: [Option<String>; 6] = Default::default();
        assert_eq!(
            pick_slot(&none, &[true, true, false, false, true, false], "Stable 30"),
            Some(2)
        );
        let mut names = none.clone();
        names[4] = Some(" stable 30 ".into());
        assert_eq!(
            pick_slot(
                &names,
                &[true, true, false, false, true, false],
                "Stable 30"
            ),
            Some(4),
            "replaces its earlier result"
        );
        assert_eq!(
            pick_slot(&none, &[true; 6], "Best FPS"),
            None,
            "full: nothing of the player's is overwritten"
        );
        names[0] = Some("Best FPS".into());
        assert_eq!(pick_slot(&names, &[true; 6], "Best FPS"), Some(0));
        assert_eq!(
            with_menu_value(
                "a = 1\nprofile_name_2 = Old\n",
                "profile_name_2",
                "Stable 30"
            ),
            "a = 1\nprofile_name_2 = Stable 30\n"
        );
        assert_eq!(
            with_menu_value("a = 1", "profile_name_0", "Best FPS"),
            "a = 1\nprofile_name_0 = Best FPS\n"
        );
    }

    #[test]
    fn the_save_goes_only_into_the_benchmark_folder() {
        let data = folder_for("save");
        let mine = data.join("saves").join("0009000000000001");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(mine.join("slot"), b"the player's").unwrap();
        let p2 = profiles::folder(&data, "p2").join("saves");
        std::fs::create_dir_all(&p2).unwrap();
        std::fs::write(p2.join("slot"), b"p2's").unwrap();
        // an old run's leftover in the benchmark folder goes
        let old = profiles::folder(&data, BENCHMARK)
            .join("saves")
            .join("stale");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"x").unwrap();
        let saves = write_save(&data).unwrap();
        assert_eq!(saves, data.join("profiles").join("benchmark").join("saves"));
        assert!(!old.exists());
        assert_eq!(SAVE_FILES.len(), 18);
        for (name, bytes) in SAVE_FILES {
            assert_eq!(&std::fs::read(saves.join(name)).unwrap(), bytes);
        }
        let total: usize = SAVE_FILES.iter().map(|f| f.1.len()).sum();
        assert_eq!(total, 1_190_715, "the save's bytes as shipped");
        assert_eq!(std::fs::read(mine.join("slot")).unwrap(), b"the player's");
        assert_eq!(std::fs::read(p2.join("slot")).unwrap(), b"p2's");
        assert!(
            !profiles::load(&data).iter().any(|p| p.id == BENCHMARK),
            "never a listed profile"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_run_restores_the_settings_byte_for_byte() {
        let data = folder_for("restore");
        let original = b"; mine\r\nframe_rate = 60\r\n\xEF\xBB\xBFodd bytes \xFF\n".to_vec();
        std::fs::write(settings_file(&data), &original).unwrap();
        std::fs::write(
            menu_file(&data),
            "menu_scale = 100\nprofile_name_0 = Mine\n",
        )
        .unwrap();
        let job = Job::new(1, false, "main", vec![], vec![], vec![step("upscaler_mode", &["quality", "performance"], false)]);
        begin(&data, &job).unwrap();
        assert!(at_start(&data, Some(BENCHMARK)), "the benchmark plays");
        assert!(running_here());
        // the run changes the settings file (a candidate that needs a start) and writes a
        // DLSS 5 file the player had none of
        std::fs::write(settings_file(&data), "frame_rate = unlimited\n").unwrap();
        std::fs::write(dlss5_file(&data), "enabled = On\n").unwrap();
        end(&data, Some((3, "Best FPS")), "Best FPS saved as profile 4", "Goal\tBest FPS\n").unwrap();
        assert_eq!(std::fs::read(settings_file(&data)).unwrap(), original);
        assert!(!dlss5_file(&data).exists(), "the DLSS 5 file the run wrote is gone");
        assert_eq!(
            std::fs::read_to_string(menu_file(&data)).unwrap(),
            "menu_scale = 100\nprofile_name_0 = Mine\nprofile_name_3 = Best FPS\n"
        );
        assert!(!job_file(&data).exists() && !settings_backup(&data).exists());
        assert_eq!(take_results(&data).as_deref(), Some("Goal\tBest FPS\n"));
        assert_eq!(take_results(&data), None, "shown once");
        assert_eq!(
            take_note(&data).as_deref(),
            Some("Best FPS saved as profile 4")
        );
        assert_eq!(take_note(&data), None, "shown once");
        // a run cut off: the next start as the player's profile puts the settings back, the
        // player's own DLSS 5 file too
        std::fs::write(dlss5_file(&data), "enabled = Off\n").unwrap();
        begin(&data, &job).unwrap();
        std::fs::write(settings_file(&data), "frame_rate = 30\n").unwrap();
        std::fs::write(dlss5_file(&data), "enabled = On\n").unwrap();
        assert!(!at_start(&data, Some("main")));
        assert_eq!(std::fs::read(settings_file(&data)).unwrap(), original);
        assert_eq!(std::fs::read_to_string(dlss5_file(&data)).unwrap(), "enabled = Off\n");
        assert_eq!(
            std::fs::read_to_string(menu_file(&data)).unwrap(),
            "menu_scale = 100\nprofile_name_0 = Mine\nprofile_name_3 = Best FPS\n"
        );
        assert!(take_note(&data).is_some_and(|n| n.contains("interrupted")));
        // the Benchmark profile without a job is no benchmark
        assert!(!at_start(&data, Some(BENCHMARK)));
        let _ = std::fs::remove_dir_all(&data);
    }
}
