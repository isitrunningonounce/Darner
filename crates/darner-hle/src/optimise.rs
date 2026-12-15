//! F1's benchmark: the settings advisor's "Test" (`settings::look::studio`) runs Darner's own
//! benchmark instead of asking the player to play a demanding scene.
//!
//! The run, across restarts:
//! 1. In the player's profile the advisor backs up the shared settings file (and the menu's own
//!    file) into `<data>\optimise`, writes the job ([`Job`]: goal, candidates, results so far,
//!    the profile to go back to) and starts the game again as the hidden Benchmark profile
//!    ([`crate::profiles::BENCHMARK`]).
//! 2. At that start (`apps/darner` `profile_pick`, before the title reads its storage)
//!    [`at_start`] writes the built-in save ([`SAVE_FILES`]) into the Benchmark profile's own
//!    `saves` folder, every time, and nowhere else. The settings run (`settings::bench_run`)
//!    answers the start screen, stands the character up, waits for the pipelines to settle,
//!    then flies the built-in city route (`darner_gpu::route::drive`) once per candidate and
//!    writes each result into the job. A candidate that only takes effect at a start is written
//!    to the settings file and the game restarts into the Benchmark profile again.
//! 3. At the end the winner ([`winner`]) is saved as a named settings slot
//!    (`GraphicsProfiles\profile-N.ini`, menu value `profile_name_N`, [`pick_slot`]), the
//!    settings file is put back byte for byte, the job goes, and the game starts again as the
//!    player's profile, which shows the result ([`take_note`]).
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

/// The goals as the advisor lists them (`studio::GOALS`), and the name each winner is saved as.
pub const GOAL_NAMES: [&str; 6] = [
    "Stable 30",
    "Best FPS",
    "Balanced",
    "Max quality",
    "Native",
    "Low latency",
];

/// The upscaler modes the advisor knows, best quality first (`studio::MODES`).
pub const MODES: [&str; 6] = [
    "native",
    "ultra quality",
    "quality",
    "balanced",
    "performance",
    "ultra performance",
];

/// The modes (indexes of [`MODES`]) each goal tries, in the order they are flown.
///
/// - Stable 30: best quality first, the first that holds 30 wins ([`stops_at_first_pass`]).
/// - Best FPS: the fastest first; all are flown, the highest average wins.
/// - Balanced: quality to performance, the first smooth enough wins.
/// - Max quality: native to quality, the first playable wins.
/// - Native: only native (the upscaler off), measured and saved.
/// - Low latency: quality to performance; all are flown, the lowest p99 wins.
pub fn modes(goal: usize) -> &'static [usize] {
    match goal {
        0 => &[0, 1, 2, 3, 4, 5],
        1 => &[5, 4, 3],
        2 => &[2, 3, 4],
        3 => &[0, 1, 2],
        4 => &[0],
        _ => &[2, 3, 4],
    }
}

/// Whether a goal stops at its first candidate that passes (its candidates go from the best
/// picture down, so the first that passes is the one wanted).
pub fn stops_at_first_pass(goal: usize) -> bool {
    matches!(goal, 0 | 2 | 3 | 4)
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
/// The shared settings file and the menu's file beside it (`settings::menu_path`).
pub fn settings_file(data: &Path) -> PathBuf {
    data.join("settings.ini")
}
pub fn menu_file(data: &Path) -> PathBuf {
    data.join("menu_style.ini")
}

/// One set of settings to fly: a label for the toasts and the settings file's `key = value`s.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub label: String,
    pub settings: Vec<(String, String)>,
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

/// A candidate's result.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Measured(Measure),
    Failed(String),
}

/// The run between restarts: `<data>\optimise\job.ini`.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub goal: usize,
    /// The profile the run goes back to.
    pub back_to: String,
    pub candidates: Vec<Candidate>,
    /// The candidate flown next.
    pub index: usize,
    pub results: Vec<Option<Outcome>>,
    /// The candidate a restart was made for (its settings take effect at a start); a second
    /// restart for it is not made.
    pub restarted_for: Option<usize>,
    /// The slot the player chose to replace when all six were in use and none had the
    /// result's name (asked when the run was started).
    pub replace: Option<usize>,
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

impl Job {
    pub fn new(goal: usize, back_to: &str, candidates: Vec<Candidate>) -> Job {
        let results = vec![None; candidates.len()];
        Job {
            goal,
            back_to: back_to.to_owned(),
            candidates,
            index: 0,
            results,
            restarted_for: None,
            replace: None,
        }
    }

    pub fn render(&self) -> String {
        let mut out =
            String::from("; Darner's F1 benchmark in progress. Deleted when it ends.\n[job]\n");
        out += &format!(
            "goal = {}\nback_to = {}\nindex = {}\n",
            self.goal,
            clean(&self.back_to),
            self.index
        );
        if let Some(r) = self.restarted_for {
            out += &format!("restarted_for = {r}\n");
        }
        if let Some(r) = self.replace {
            out += &format!("replace = {r}\n");
        }
        for (i, c) in self.candidates.iter().enumerate() {
            let pairs: Vec<String> = c
                .settings
                .iter()
                .map(|(k, v)| format!("{}:{}", clean(k), clean(v)))
                .collect();
            out += &format!("candidate.{i} = {}|{}\n", clean(&c.label), pairs.join(","));
        }
        for (i, r) in self.results.iter().enumerate() {
            match r {
                Some(Outcome::Measured(m)) => {
                    out += &format!(
                        "result.{i} = {:.2} {:.2} {:.2} {}\n",
                        m.fps, m.p99, m.worst, m.frames
                    )
                }
                Some(Outcome::Failed(why)) => {
                    out += &format!("result.{i} = failed {}\n", clean(why))
                }
                None => {}
            }
        }
        out
    }

    pub fn parse(text: &str) -> Option<Job> {
        let mut goal = None;
        let mut back_to = None;
        let mut index = 0;
        let mut restarted_for = None;
        let mut replace = None;
        let mut candidates: Vec<(usize, Candidate)> = Vec::new();
        let mut results: Vec<(usize, Outcome)> = Vec::new();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            if let Some(n) = k
                .strip_prefix("candidate.")
                .and_then(|n| n.parse::<usize>().ok())
            {
                let (label, pairs) = v.split_once('|')?;
                let settings = pairs
                    .split(',')
                    .filter(|p| !p.trim().is_empty())
                    .map(|p| {
                        p.split_once(':')
                            .map(|(a, b)| (a.trim().to_owned(), b.trim().to_owned()))
                    })
                    .collect::<Option<Vec<_>>>()?;
                candidates.push((
                    n,
                    Candidate {
                        label: label.trim().to_owned(),
                        settings,
                    },
                ));
            } else if let Some(n) = k
                .strip_prefix("result.")
                .and_then(|n| n.parse::<usize>().ok())
            {
                let outcome = if let Some(why) = v.strip_prefix("failed") {
                    Outcome::Failed(why.trim().to_owned())
                } else {
                    let w: Vec<&str> = v.split_whitespace().collect();
                    let [fps, p99, worst, frames] = w[..] else {
                        return None;
                    };
                    Outcome::Measured(Measure {
                        fps: fps.parse().ok()?,
                        p99: p99.parse().ok()?,
                        worst: worst.parse().ok()?,
                        frames: frames.parse().ok()?,
                    })
                };
                results.push((n, outcome));
            } else {
                match k {
                    "goal" => goal = v.parse::<usize>().ok().filter(|g| *g < GOAL_NAMES.len()),
                    "back_to" => back_to = Some(v.to_owned()),
                    "index" => index = v.parse().ok()?,
                    "restarted_for" => restarted_for = v.parse().ok(),
                    "replace" => replace = v.parse::<usize>().ok().filter(|r| *r < 6),
                    _ => {}
                }
            }
        }
        candidates.sort_by_key(|c| c.0);
        if candidates.is_empty() || candidates.iter().enumerate().any(|(i, c)| c.0 != i) {
            return None;
        }
        let candidates: Vec<Candidate> = candidates.into_iter().map(|c| c.1).collect();
        let mut out = vec![None; candidates.len()];
        for (n, r) in results {
            *out.get_mut(n)? = Some(r);
        }
        let back_to = back_to.filter(|b| !b.is_empty() && b != BENCHMARK)?;
        Some(Job {
            goal: goal?,
            back_to,
            index: index.min(candidates.len()),
            candidates,
            results: out,
            restarted_for,
            replace,
        })
    }

    pub fn load(data: &Path) -> Option<Job> {
        Job::parse(&std::fs::read_to_string(job_file(data)).ok()?)
    }

    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        write_whole(&job_file(data), self.render().as_bytes())
    }

    /// Takes candidate `index`'s outcome and moves on.
    pub fn record(&mut self, outcome: Outcome) {
        if let Some(slot) = self.results.get_mut(self.index) {
            *slot = Some(outcome);
        }
        self.index += 1;
        self.restarted_for = None;
    }

    /// Whether every candidate wanted has been flown: all of them, or (for a goal that stops at
    /// its first pass) one passed.
    pub fn finished(&self) -> bool {
        if self.index >= self.candidates.len() {
            return true;
        }
        stops_at_first_pass(self.goal)
            && self
                .results
                .iter()
                .any(|r| matches!(r, Some(Outcome::Measured(m)) if passes(self.goal, m)))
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

/// The least a flight must have: about 20 s of frames (the route's fast part is about 69 s).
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

/// Whether a flight meets its goal:
///
/// - Stable 30: 29.7 FPS or more, p99 at most 36 ms, worst at most 50 ms (the advisor's live
///   test as it was).
/// - Best FPS and Low latency: p99 at most 2x (Best FPS) or 1.5x (Low latency) the average
///   frame time: no stutter hidden behind a high average.
/// - Balanced: 45 FPS or more with p99 at most 33.4 ms (never below 30 in the slow frames).
/// - Max quality: 30 FPS or more with p99 at most 50 ms.
/// - Native: any measured flight.
pub fn passes(goal: usize, m: &Measure) -> bool {
    let mean = 1000.0 / m.fps.max(0.001);
    match goal {
        0 => m.fps >= 29.7 && m.p99 <= 36.0 && m.worst <= 50.0,
        1 => m.p99 <= 2.0 * mean,
        2 => m.fps >= 45.0 && m.p99 <= 33.4,
        3 => m.fps >= 30.0 && m.p99 <= 50.0,
        4 => true,
        _ => m.p99 <= 1.5 * mean,
    }
}

/// The candidate that wins `goal`, if any:
///
/// - Stable 30: the first (best picture) that passes; none passing, none wins.
/// - Balanced, Max quality, Native: the first that passes; none passing, the highest FPS.
/// - Best FPS: the highest FPS of those that pass, else of all.
/// - Low latency: the lowest p99 of those that pass, else of all.
pub fn winner(goal: usize, results: &[Option<Outcome>]) -> Option<usize> {
    let measured: Vec<(usize, &Measure)> = results
        .iter()
        .enumerate()
        .filter_map(|(i, r)| match r {
            Some(Outcome::Measured(m)) => Some((i, m)),
            _ => None,
        })
        .collect();
    let passing: Vec<(usize, &Measure)> = measured
        .iter()
        .copied()
        .filter(|(_, m)| passes(goal, m))
        .collect();
    let fastest = |list: &[(usize, &Measure)]| {
        list.iter()
            .max_by(|a, b| a.1.fps.total_cmp(&b.1.fps))
            .map(|x| x.0)
    };
    let steadiest = |list: &[(usize, &Measure)]| {
        list.iter()
            .min_by(|a, b| a.1.p99.total_cmp(&b.1.p99))
            .map(|x| x.0)
    };
    match goal {
        0 => passing.first().map(|x| x.0),
        1 => fastest(&passing).or_else(|| fastest(&measured)),
        5 => steadiest(&passing).or_else(|| steadiest(&measured)),
        _ => passing.first().map(|x| x.0).or_else(|| fastest(&measured)),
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

/// Starts a run from the player's profile: the settings file and the menu's file backed up,
/// the job written. The caller restarts as the Benchmark profile.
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
    let _ = std::fs::remove_file(note_file(data));
    job.save(data)
}

/// Ends a run: the settings file put back byte for byte, the menu's file as it was with
/// `slot_name` (`profile_name_N`, name) set, `note` kept for the player's profile, the job and
/// the backups gone. An error leaves the job and the backups where they are.
pub fn end(data: &Path, slot_name: Option<(usize, &str)>, note: &str) -> std::io::Result<()> {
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
    write_whole(&note_file(data), note.as_bytes())?;
    for file in [job_file(data), settings_backup(data), menu_backup(data)] {
        let _ = std::fs::remove_file(file);
    }
    Ok(())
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
        match end(data, None, note) {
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

    fn candidate(label: &str, mode: &str) -> Candidate {
        Candidate {
            label: label.into(),
            settings: vec![
                ("frame_rate".into(), "30".into()),
                ("upscaler_mode".into(), mode.into()),
            ],
        }
    }

    fn m(fps: f32, p99: f32, worst: f32) -> Option<Outcome> {
        Some(Outcome::Measured(Measure {
            fps,
            p99,
            worst,
            frames: 100,
        }))
    }

    #[test]
    fn a_job_round_trips_and_resumes_where_it_was() {
        let data = folder_for("job");
        let mut job = Job::new(
            0,
            "p2",
            vec![
                candidate("native", "native"),
                candidate("ultra quality", "ultra quality"),
                candidate("quality", "quality"),
            ],
        );
        job.record(Outcome::Measured(Measure {
            fps: 27.5,
            p99: 41.25,
            worst: 60.0,
            frames: 1900,
        }));
        job.restarted_for = Some(1);
        job.save(&data).unwrap();
        let back = Job::load(&data).unwrap();
        assert_eq!(back, job);
        assert_eq!((back.index, back.back_to.as_str()), (1, "p2"));
        assert_eq!(
            back.candidates[1].settings[1],
            ("upscaler_mode".to_owned(), "ultra quality".to_owned())
        );
        // resumed: the next flight records candidate 1 and clears the restart mark
        let mut resumed = back;
        resumed.record(Outcome::Failed("route: given up".into()));
        assert_eq!((resumed.index, resumed.restarted_for), (2, None));
        resumed.save(&data).unwrap();
        let again = Job::load(&data).unwrap();
        assert!(matches!(&again.results[1], Some(Outcome::Failed(w)) if w.contains("given up")));
        assert!(!again.finished());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn broken_jobs_are_not_read() {
        assert_eq!(Job::parse(""), None);
        assert_eq!(
            Job::parse("goal = 0\nback_to = main\n"),
            None,
            "no candidates"
        );
        assert_eq!(
            Job::parse("goal = 9\nback_to = main\ncandidate.0 = a|k:v\n"),
            None,
            "no such goal"
        );
        assert_eq!(
            Job::parse("goal = 0\nback_to = benchmark\ncandidate.0 = a|k:v\n"),
            None,
            "never back to the benchmark"
        );
        assert_eq!(
            Job::parse("goal = 0\nback_to = main\ncandidate.1 = a|k:v\n"),
            None,
            "a gap"
        );
        assert_eq!(
            Job::parse("goal = 0\nback_to = main\ncandidate.0 = a|k:v\nresult.4 = 1 2 3 4\n"),
            None
        );
        let ok = Job::parse("goal = 1\nback_to = main\nindex = 7\ncandidate.0 = a|\n").unwrap();
        assert_eq!((ok.index, ok.candidates[0].settings.len()), (1, 0));
    }

    #[test]
    fn candidates_go_in_the_goal_order() {
        assert_eq!(
            modes(0).iter().map(|&i| MODES[i]).collect::<Vec<_>>(),
            MODES
        );
        assert_eq!(
            modes(1).iter().map(|&i| MODES[i]).collect::<Vec<_>>(),
            ["ultra performance", "performance", "balanced"]
        );
        assert_eq!(modes(3).first(), Some(&0));
        assert_eq!(modes(4), &[0]);
        for g in 0..GOAL_NAMES.len() {
            assert!(!modes(g).is_empty());
        }
        // Stable 30 stops at the first tier that holds; Best FPS flies every one.
        let mut job = Job::new(
            0,
            "main",
            (0..6).map(|i| candidate(MODES[i], MODES[i])).collect(),
        );
        job.record(Outcome::Measured(Measure {
            fps: 25.0,
            p99: 45.0,
            worst: 60.0,
            frames: 900,
        }));
        assert!(!job.finished());
        job.record(Outcome::Measured(Measure {
            fps: 30.0,
            p99: 34.0,
            worst: 40.0,
            frames: 900,
        }));
        assert!(job.finished());
        let mut fps = Job::new(
            1,
            "main",
            (0..3).map(|i| candidate(MODES[i], MODES[i])).collect(),
        );
        fps.record(Outcome::Measured(Measure {
            fps: 80.0,
            p99: 15.0,
            worst: 20.0,
            frames: 900,
        }));
        assert!(!fps.finished());
        fps.record(Outcome::Failed("x".into()));
        fps.record(Outcome::Failed("x".into()));
        assert!(fps.finished());
    }

    #[test]
    fn scoring_per_goal() {
        assert!(measure(vec![33.333; 600]).is_some_and(|m| passes(0, &m)));
        assert!(!measure(vec![35.0; 600]).is_some_and(|m| passes(0, &m)));
        let mut spike = vec![33.333; 600];
        spike[100] = 65.0;
        assert!(!passes(0, &measure(spike).unwrap()));
        assert_eq!(measure(vec![]), None);
        assert_eq!(measure(vec![33.3; 10]), None, "too short");
        assert_eq!(measure(vec![f32::NAN; 1000]), None);
        let hundred = measure(vec![10.0; 3000]).unwrap();
        assert_eq!(
            (
                hundred.fps.round(),
                hundred.p99,
                hundred.worst,
                hundred.frames
            ),
            (100.0, 10.0, 10.0, 3000)
        );
        // Best FPS: stutter at twice the average fails
        let steady = Measure {
            fps: 100.0,
            p99: 15.0,
            worst: 30.0,
            frames: 1,
        };
        let stutter = Measure {
            fps: 120.0,
            p99: 20.0,
            worst: 60.0,
            frames: 1,
        };
        assert!(passes(1, &steady) && !passes(1, &stutter));
        assert!(passes(5, &steady) && !passes(5, &stutter));
        assert!(passes(
            2,
            &Measure {
                fps: 50.0,
                p99: 30.0,
                worst: 40.0,
                frames: 1
            }
        ));
        assert!(!passes(
            2,
            &Measure {
                fps: 44.0,
                p99: 25.0,
                worst: 30.0,
                frames: 1
            }
        ));
        assert!(passes(
            3,
            &Measure {
                fps: 31.0,
                p99: 45.0,
                worst: 80.0,
                frames: 1
            }
        ));
        assert!(passes(
            4,
            &Measure {
                fps: 5.0,
                p99: 400.0,
                worst: 900.0,
                frames: 1
            }
        ));
        // winners
        let r = [
            m(25.0, 45.0, 60.0),
            m(31.0, 34.0, 40.0),
            m(45.0, 25.0, 30.0),
        ];
        assert_eq!(winner(0, &r), Some(1), "the best picture that holds 30");
        assert_eq!(
            winner(0, &[m(25.0, 45.0, 60.0)]),
            None,
            "none held 30: nothing is saved"
        );
        let r = [
            m(140.0, 30.0, 50.0),
            m(110.0, 12.0, 20.0),
            Some(Outcome::Failed("x".into())),
            m(90.0, 11.5, 15.0),
        ];
        assert_eq!(winner(1, &r), Some(1), "the fastest without stutter");
        assert_eq!(winner(5, &r), Some(3), "the lowest p99");
        assert_eq!(
            winner(1, &[m(140.0, 30.0, 50.0), m(120.0, 30.0, 50.0)]),
            Some(0),
            "all stutter: the fastest"
        );
        assert_eq!(
            winner(2, &[m(40.0, 30.0, 40.0), m(44.0, 30.0, 40.0)]),
            Some(1),
            "none smooth: the fastest"
        );
        assert_eq!(
            winner(3, &[m(29.0, 40.0, 40.0), m(33.0, 40.0, 40.0)]),
            Some(1)
        );
        assert_eq!(winner(4, &[m(20.0, 70.0, 90.0)]), Some(0));
        assert_eq!(winner(1, &[None, Some(Outcome::Failed("x".into()))]), None);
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
        let mut job = Job::new(1, "main", vec![Candidate { label: "a".into(), settings: vec![("k".into(), "v".into())] }]);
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
        let job = Job::new(1, "main", vec![candidate("performance", "performance")]);
        begin(&data, &job).unwrap();
        assert!(at_start(&data, Some(BENCHMARK)), "the benchmark plays");
        assert!(running_here());
        // the run changes the settings file (a candidate that needs a start)
        std::fs::write(settings_file(&data), "frame_rate = unlimited\n").unwrap();
        end(&data, Some((3, "Best FPS")), "Best FPS saved as profile 4").unwrap();
        assert_eq!(std::fs::read(settings_file(&data)).unwrap(), original);
        assert_eq!(
            std::fs::read_to_string(menu_file(&data)).unwrap(),
            "menu_scale = 100\nprofile_name_0 = Mine\nprofile_name_3 = Best FPS\n"
        );
        assert!(!job_file(&data).exists() && !settings_backup(&data).exists());
        assert_eq!(
            take_note(&data).as_deref(),
            Some("Best FPS saved as profile 4")
        );
        assert_eq!(take_note(&data), None, "shown once");
        // a run cut off: the next start as the player's profile puts the settings back
        begin(&data, &job).unwrap();
        std::fs::write(settings_file(&data), "frame_rate = 30\n").unwrap();
        assert!(!at_start(&data, Some("main")));
        assert_eq!(std::fs::read(settings_file(&data)).unwrap(), original);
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
