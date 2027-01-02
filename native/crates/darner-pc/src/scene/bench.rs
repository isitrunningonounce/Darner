//! The benchmark of the menu's advisor: finds the settings that reach a goal on this PC. A scene that goes on by what it measures.
//!
//! From Darner's `optimise.rs` and `bench_run.rs`: the goals, their limits, the values tried and how one is picked are its. It flies a camera along a
//! route; here the player stands at [`STOPS`] on that route, put there as in any scene, and every value is measured at each of them.
//!
//! `DARNER_BENCHMARK=<goal>` runs it instead of a scene, and only with a data folder that is a copy: [`ready`] makes that and says how the game has to be
//! started. The settings are tried out, none is written. What came of it is in `benchmark.txt` there, as lines for `settings.ini` ([`results`]).
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use darner_core::i18n;

use super::go::{Height, Stop};
use super::Step;

/// By their place in the menu's list.
pub(crate) const GOALS: [&str; 7] = ["Stable 30", "Best FPS", "Balanced", "Max quality", "Native", "Low latency", "Stable 60"];
/// The goals as the plan page names them, in the same order.
const GOAL_KEYS: [&str; 7] = [
    "studio.goal.quality30",
    "studio.goal.fps",
    "studio.goal.balanced",
    "studio.goal.quality",
    "studio.goal.native",
    "studio.goal.latency",
    "studio.goal.quality60",
];
const MOST_FPS: usize = 1;
const MAX_QUALITY: usize = 3;
const NATIVE: usize = 4;
const LOW_LATENCY: usize = 5;

/// Places on Darner's route through the city: x, y, which way (degrees; 0 is north). The height is found by falling.
const STOPS: [(f32, f32, f32); 3] = [(-668.0, 125.0, 180.0), (-666.0, -93.0, 180.0), (-440.3, -431.1, 0.0)];
/// The data folder's copy, beside the player's.
const FOLDER: &str = "benchmark";
const RESULTS: &str = "benchmark.txt";
/// Says that the folder is a copy of ours.
const COPY: &str = "this is a copy.txt";
/// After a change, before it is measured; how long each value is; the check of what was picked.
const SETTLES: u128 = 6_000;
const MEASURES: u128 = 10_000;
const CHECKS: u128 = 20_000;
/// What a value takes beside that, and a place: until every pipeline is there, and until the world is.
const BETWEEN: u128 = 2_000;
const TRAVELS: u128 = 10_000;

type Value = &'static [(&'static str, &'static str)];

/// Something that is tuned: its values from the best picture down, and what a step down costs the picture.
#[derive(Clone, Copy)]
struct Tuned {
    weight: f32,
    values: &'static [Value],
}

const MODES: Tuned = Tuned {
    weight: 1.0,
    values: &[&[("upscaler_mode", "quality")], &[("upscaler_mode", "balanced")], &[("upscaler_mode", "performance")], &[("upscaler_mode", "ultra performance")]],
};
const BEST_MODES: Tuned = Tuned {
    weight: 1.0,
    values: &[&[("upscaler_mode", "native")], &[("upscaler_mode", "quality")], &[("upscaler_mode", "balanced")], &[("upscaler_mode", "performance")]],
};
const OTHERS: [Tuned; 3] = [
    Tuned { weight: 0.8, values: &[&[("texture_detail", "full")], &[("texture_detail", "1 level down")], &[("texture_detail", "2 levels down")]] },
    Tuned { weight: 0.7, values: &[&[("draw_distance", "100%")], &[("draw_distance", "80%")], &[("draw_distance", "60%")]] },
    Tuned {
        weight: 0.6,
        values: &[
            &[("crowd_density", "100%"), ("traffic_density", "100%")],
            &[("crowd_density", "65%"), ("traffic_density", "65%")],
            &[("crowd_density", "40%"), ("traffic_density", "40%")],
        ],
    },
];

/// How far a run is, for the player to read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Told {
    /// The measure that comes now, from one on, and how many there are.
    pub(crate) nth: usize,
    pub(crate) of: usize,
    /// The values it tries in the place of the first ones; none: those.
    pub(crate) tries: Vec<(&'static str, &'static str)>,
    /// What was picked is checked.
    pub(crate) checks: bool,
    /// How long all of it still takes, about.
    pub(crate) left_ms: u128,
}

/// What the frames of one value were like: how many a second, and in milliseconds the slowest hundredth's fastest and the slowest.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Measure {
    fps: f32,
    p99: f32,
    worst: f32,
}

impl Measure {
    fn of(times: &[f32]) -> Option<Measure> {
        let mut sorted: Vec<f32> = times.iter().copied().filter(|t| t.is_finite() && *t > 0.0).collect();
        if sorted.len() < 100 {
            return None;
        }
        sorted.sort_unstable_by(f32::total_cmp);
        let n = sorted.len();
        Some(Measure { fps: 1000.0 * n as f32 / sorted.iter().sum::<f32>(), p99: sorted[(n * 99).div_ceil(100) - 1], worst: sorted[n - 1] })
    }

    /// Whether that is good enough for a goal. (Two hundredths are noise.)
    fn passes(&self, goal: usize) -> bool {
        const SLACK: f32 = 1.02;
        let within = |fps: f32, p99: f32, worst: f32| self.fps * SLACK >= fps && self.p99 <= p99 * SLACK && self.worst <= worst * SLACK;
        match goal {
            0 => within(30.0, 36.0, 50.0),
            2 => within(45.0, 33.4, f32::INFINITY),
            // (With the upscaler off it wants the same.)
            MAX_QUALITY | NATIVE => within(30.0, 50.0, f32::INFINITY),
            6 => within(60.0, 20.0, 33.4),
            MOST_FPS => self.p99 <= 2.0 * SLACK * 1000.0 / self.fps,
            _ => self.p99 <= 1.5 * SLACK * 1000.0 / self.fps,
        }
    }
}

/// A run: what was measured of the first values together, of each other one in the place of its first, and of what was picked.
pub(super) struct Bench {
    goal: usize,
    tuned: Vec<Tuned>,
    fixed: Vec<(&'static str, &'static str)>,
    times: Vec<((usize, usize), Vec<f32>)>,
    checks: Vec<f32>,
    picks: Option<Vec<usize>>,
    file: PathBuf,
}

impl Bench {
    /// `can`: whether an option of this program can be changed here.
    fn new(goal: usize, file: PathBuf, can: impl Fn(&str) -> bool) -> Bench {
        let modes = match goal {
            NATIVE => None,
            MAX_QUALITY => Some(BEST_MODES),
            _ => Some(MODES),
        };
        let tuned: Vec<_> = modes.into_iter().chain(OTHERS).filter(|t| t.values[0].iter().all(|(key, _)| can(key))).collect();
        let mut fixed = vec![("frame_rate", "unlimited"), ("frame_generation", "off")];
        match goal {
            NATIVE => fixed.push(("upscaler_mode", "native")),
            LOW_LATENCY => fixed.push(("reflex", "on")),
            _ => {}
        }
        fixed.retain(|(key, _)| can(key));
        let others = tuned.iter().enumerate().flat_map(|(i, t)| (1..t.values.len()).map(move |v| (i, v)));
        let times = std::iter::once((0, 0)).chain(others).map(|which| (which, Vec::new())).collect();
        Bench { goal, tuned, fixed, times, checks: Vec::new(), picks: None, file }
    }

    /// All first values but for one.
    fn with(&self, (which, value): (usize, usize)) -> Vec<usize> {
        let mut picks = vec![0; self.tuned.len()];
        if let Some(pick) = picks.get_mut(which) {
            *pick = value;
        }
        picks
    }

    fn values(&self, picks: &[usize]) -> impl Iterator<Item = (&'static str, &'static str)> {
        self.tuned.iter().zip(picks).flat_map(|(t, &pick)| t.values[pick]).copied().collect::<Vec<_>>().into_iter()
    }

    fn sets(&self, picks: &[usize]) -> impl Iterator<Item = Step> {
        self.values(picks).map(|(key, value)| Step::Set(key.into(), value.into()))
    }

    fn go(at: usize) -> Step {
        let (x, y, heading) = STOPS[at];
        Step::Go(Stop { name: format!("stop{}", at + 1), x, y, z: Height::Air(Some(20.0)), heading: Some(heading) })
    }

    /// What the player reads before the `done + 1`st measure. `which`: what it tries; none: what was picked.
    fn told(&self, done: usize, which: Option<(usize, usize)>) -> Step {
        let (values, stops) = (self.times.len() * STOPS.len(), STOPS.len());
        let (each, check) = (BETWEEN + SETTLES + MEASURES, TRAVELS + SETTLES + CHECKS);
        let places = if which.is_some() { stops - 1 - done / self.times.len() } else { 0 };
        let left_ms = (values.saturating_sub(done)) as u128 * each + places as u128 * TRAVELS + (values + stops - done.max(values)) as u128 * check;
        let tries = which.filter(|&which| which != (0, 0)).map_or(Vec::new(), |(i, v)| self.tuned[i].values[v].to_vec());
        Step::Tell(Told { nth: done + 1, of: values + stops, tries, checks: which.is_none(), left_ms })
    }

    /// The steps up to where it is decided.
    pub(super) fn steps(&self) -> Vec<Step> {
        let mut steps = vec![Step::Clock(12, 0), Step::Weather("am_sunny".into())];
        steps.extend(self.fixed.iter().map(|&(key, value)| Step::Set(key.into(), value.into())));
        for at in 0..STOPS.len() {
            steps.extend([Self::go(at), Step::Ready(120_000)]);
            for (i, &(which, _)) in self.times.iter().enumerate() {
                steps.push(self.told(at * self.times.len() + i, Some(which)));
                steps.extend(self.sets(&self.with(which)));
                steps.extend([Step::Ready(30_000), Step::Wait(SETTLES), Step::Measure(i.to_string(), MEASURES)]);
            }
        }
        steps.push(Step::Decide);
        steps
    }

    /// The frames of one measure.
    pub(super) fn takes(&mut self, name: &str, times: Vec<f32>) {
        match name.parse::<usize>().ok().and_then(|i| self.times.get_mut(i)) {
            Some((_, all)) => all.extend(times),
            None => self.checks.extend(times),
        }
    }

    fn measured(&self, which: (usize, usize)) -> Option<Measure> {
        // (The first value of anything is the first of all.)
        let which = if which.1 == 0 { (0, 0) } else { which };
        self.times.iter().find(|(w, _)| *w == which).and_then(|(_, times)| Measure::of(times))
    }

    /// How many times as good a value is as the first: in frames a second, or for the least delay in the slow frames' time.
    fn gain(&self, which: (usize, usize)) -> Option<f32> {
        let (first, this) = (self.measured((0, 0))?, self.measured(which)?);
        Some(if self.goal == LOW_LATENCY { first.p99 / this.p99 } else { this.fps / first.fps })
    }

    /// What is expected of these together.
    fn expected(&self, picks: &[usize]) -> Option<Measure> {
        let first = self.measured((0, 0))?;
        let all: f32 = picks.iter().enumerate().filter_map(|(i, &v)| self.gain((i, v))).product();
        Some(Measure { fps: first.fps * all, p99: first.p99 / all, worst: first.worst / all })
    }

    /// The best picture that reaches the goal; for the most frames and the least delay, whatever gains three hundredths or more.
    fn choose(&self) -> Vec<usize> {
        let mut picks = vec![0; self.tuned.len()];
        if matches!(self.goal, MOST_FPS | LOW_LATENCY) {
            for (i, t) in self.tuned.iter().enumerate() {
                let mut kept = 1.0;
                for v in 1..t.values.len() {
                    if let Some(gain) = self.gain((i, v)).filter(|gain| *gain >= kept * 1.03) {
                        (picks[i], kept) = (v, gain);
                    }
                }
            }
            return picks;
        }
        while self.expected(&picks).is_some_and(|m| !m.passes(self.goal)) {
            // (The most frames for what the picture loses.)
            let mut best: Option<(f32, usize, usize)> = None;
            for (i, t) in self.tuned.iter().enumerate() {
                let Some(now) = self.gain((i, picks[i])) else { continue };
                for v in picks[i] + 1..t.values.len() {
                    let Some(gain) = self.gain((i, v)).map(|gain| gain / now).filter(|gain| *gain > 1.01) else { continue };
                    let worth = gain.ln() / (t.weight * (v - picks[i]) as f32);
                    if best.is_none_or(|(most, ..)| worth > most) {
                        best = Some((worth, i, v));
                    }
                }
            }
            let Some((_, i, v)) = best else { break };
            picks[i] = v;
        }
        // (That may be more than was needed: each goes back up as far as the goal lets it. What costs the picture most is first.)
        for i in 0..picks.len() {
            let enough = |v: &usize| {
                let mut other = picks.clone();
                other[i] = *v;
                self.expected(&other).is_some_and(|m| m.passes(self.goal))
            };
            if let Some(v) = (0..picks[i]).find(enough) {
                picks[i] = v;
            }
        }
        picks
    }

    /// Everything was measured: what is to be checked, or, once it was, what came of it. An error: too little was measured.
    pub(super) fn decide(&mut self) -> Result<Vec<Step>, String> {
        if self.picks.is_some() {
            return self.write().map(|()| Vec::new());
        }
        if self.measured((0, 0)).is_none() {
            return Err("the benchmark has too few frames of its first values".into());
        }
        let picks = self.choose();
        let mut steps: Vec<_> = self.sets(&picks).collect();
        for at in 0..STOPS.len() {
            let told = self.told(STOPS.len() * self.times.len() + at, None);
            steps.extend([told, Self::go(at), Step::Ready(60_000), Step::Wait(SETTLES), Step::Measure("check".into(), CHECKS)]);
        }
        steps.push(Step::Decide);
        self.picks = Some(picks);
        Ok(steps)
    }

    fn write(&self) -> Result<(), String> {
        let picks = self.picks.as_deref().unwrap_or_default();
        let checked = Measure::of(&self.checks).ok_or("the benchmark has too few frames of what it picked")?;
        let reached = if checked.passes(self.goal) { "reached" } else { "not reached" };
        let says = |m: Measure| format!("{:.1} fps, 99 of 100 frames within {:.1} ms, the longest {:.1} ms", m.fps, m.p99, m.worst);
        let mut text = format!("# {}: {reached}\n# picked: {}\n", GOALS[self.goal], says(checked));
        for &(which, _) in &self.times {
            let name = match which {
                (0, 0) => "the best picture".into(),
                (i, v) => self.tuned[i].values[v].iter().map(|(key, value)| format!("{key} = {value}")).collect::<Vec<_>>().join(", "),
            };
            text += &format!("# {name}: {}\n", self.measured(which).map_or("too few frames".into(), says));
        }
        for (key, value) in self.values(picks) {
            text += &format!("{key} = {value}\n");
        }
        text.lines().for_each(|line| tracing::info!("benchmark: {line}"));
        std::fs::write(&self.file, &text).map_err(|e| format!("{}: {e}", self.file.display()))?;
        let key = if checked.passes(self.goal) { "bench.run.reached" } else { "bench.run.not_reached" };
        let said = crate::panels::Said::new(key).with_key(GOAL_KEYS[self.goal]).with(format!("{:.0}", checked.fps));
        crate::panels::notice_said(crate::panels::Said::new("bench.head"), said);
        Ok(())
    }
}

/// The player's data folder of this game.
static DATA: OnceLock<PathBuf> = OnceLock::new();

/// The run that `DARNER_BENCHMARK` asks for. `data`: the data folder of this game. An error: it is not run.
pub(super) fn asked(data: &Path) -> Option<Result<Bench, String>> {
    let _ = DATA.set(data.to_owned());
    let goal = std::env::var("DARNER_BENCHMARK").ok().filter(|text| !text.trim().is_empty())?;
    Some((|| {
        let goal = goal.trim().parse::<usize>().ok().filter(|&goal| goal < GOALS.len()).ok_or_else(|| format!("DARNER_BENCHMARK={goal}: want 0 to {}", GOALS.len() - 1))?;
        // (The player is put elsewhere, and the title may save.)
        if !data.join(COPY).is_file() {
            return Err(format!("{} is no copy made for the benchmark", data.display()));
        }
        let there = crate::settings::shown();
        Ok(Bench::new(goal, data.join(RESULTS), |key| there.iter().any(|o| o.def.key == key && o.fixed.is_none())))
    })())
}

fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() { copy_folder(&entry.path(), &to)? } else { std::fs::copy(entry.path(), &to).map(|_| ())? }
    }
    Ok(())
}

/// Where the copy of `data` is, the folder all of the player's profiles share.
fn place(data: &Path) -> Option<PathBuf> {
    Some(data.parent()?.join(FOLDER).join(data.file_name()?))
}

/// Copies the saves of the profile in `own` and the settings in `data` to where the benchmark plays, and gives the root of that data folder.
fn copy(own: &Path, data: &Path) -> Result<PathBuf, String> {
    let to = place(data).ok_or_else(|| i18n::text("bench.fail.no_parent"))?;
    let root = to.parent().ok_or_else(|| i18n::text("bench.fail.no_parent"))?.to_owned();
    let said = |e: std::io::Error| format!("{}: {e}", to.display());
    let mark = to.join(COPY);
    if to.exists() && !mark.is_file() {
        return Err(i18n::format("bench.fail.not_copy", &[&to.display()]));
    }
    std::fs::create_dir_all(&to).map_err(said)?;
    std::fs::write(&mark, "Made for the benchmark of the settings advisor, anew for each run.\n").map_err(said)?;
    // (What is left of the run before would be mixed with it.)
    for old in [to.join("saves"), to.join("temp")].iter().filter(|old| old.is_dir()) {
        std::fs::remove_dir_all(old).map_err(said)?;
    }
    let _ = std::fs::remove_file(to.join(RESULTS));
    copy_folder(&own.join("saves"), &to.join("saves")).map_err(said)?;
    if data.join("settings.ini").is_file() {
        std::fs::copy(data.join("settings.ini"), to.join("settings.ini")).map_err(said)?;
    }
    Ok(root)
}

/// Whether the player has no save yet. (A game that begins anew waits at its first notices for a press, and a run takes none: it would stand there until
/// [`STUCK`] is over.)
pub(crate) fn no_save() -> bool {
    DATA.get().is_some_and(|own| crate::player::save_share::begins_anew(&own.join("saves")))
}

/// Makes the copy the benchmark plays in, and says with which variables the game has to be started for it. It ends by itself. The player's own data
/// is only read.
pub fn ready(goal: usize) -> Result<Vec<(&'static str, String)>, String> {
    if goal >= GOALS.len() {
        return Err(i18n::text("bench.fail.no_goal").into());
    }
    let own = DATA.get().ok_or_else(|| i18n::text("bench.fail.no_data"))?;
    let root = copy(own, &shared().ok_or_else(|| i18n::text("bench.fail.no_data"))?)?;
    let text = |path: OsString| path.into_string().map_err(|path| i18n::format("bench.fail.letters", &[&path.display()]));
    let back = text(std::env::var_os("DARNER_DATA_DIR").unwrap_or_default())?;
    Ok(vec![("DARNER_DATA_DIR", text(root.into())?), (BACK, back), (RUN, goal.to_string()), ("DARNER_SCENE_END", "quit".into())])
}

const RUN: &str = "DARNER_BENCHMARK";
/// The player's `DARNER_DATA_DIR`, for the way back; empty: there was none.
const BACK: &str = "DARNER_BENCHMARK_BACK";
/// The results of a run that did not get to its end: the player ended it, the world never came, or whatever else it was.
const CANCELLED: &str = "# cancelled\n";
const NO_WORLD: &str = "# no world\n";
const STOPPED: &str = "# stopped: ";

/// Why a run has no results.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Cut {
    Cancelled,
    NoWorld,
    Stopped(String),
}

/// What the results say of a run that did not get to its end.
pub(crate) fn cut(results: &str) -> Option<Cut> {
    match results {
        CANCELLED => Some(Cut::Cancelled),
        NO_WORLD => Some(Cut::NoWorld),
        _ => results.strip_prefix(STOPPED).map(|why| Cut::Stopped(why.trim().to_owned())),
    }
}

/// How long the world may take, and any one step of the run. (No wait of its steps is longer than two minutes: [`Bench::steps`].)
const STUCK: Duration = Duration::from_secs(300);

/// How many steps the run has begun; nought until the world is there.
static BEGUN: AtomicUsize = AtomicUsize::new(0);

pub(super) fn has_begun(steps: usize) {
    BEGUN.store(steps, Relaxed);
}

/// Looks whether the run goes on.
struct Watch {
    steps: usize,
    since: Instant,
}

impl Watch {
    /// The results of a run that has begun no other step for too long.
    fn look(&mut self, steps: usize, now: Instant) -> Option<String> {
        if steps != self.steps {
            *self = Watch { steps, since: now };
        }
        if now.saturating_duration_since(self.since) < STUCK {
            return None;
        }
        Some(if steps == 0 { NO_WORLD.into() } else { format!("{STOPPED}step {steps} did not end within {} minutes\n", STUCK.as_secs() / 60) })
    }
}

/// Ends a run that hangs. From a thread of its own: before the world is there no script of the game's runs, and the scene hears of nothing.
pub(super) fn watch() {
    let look = || {
        let mut watch = Watch { steps: 0, since: Instant::now() };
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if let Some(why) = watch.look(BEGUN.load(Relaxed), Instant::now()) {
                return end(&why);
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("pc-benchmark".into()).spawn(look) {
        tracing::warn!("benchmark: nobody ends it if it hangs: {e}");
    }
}

/// Writes down how a run ended, in its copy only. What is there already stays: it was over before.
fn conclude(data: &Path, text: &str) -> std::io::Result<()> {
    let file = data.join(RESULTS);
    if !data.join(COPY).is_file() || file.is_file() {
        return Ok(());
    }
    std::fs::write(file, text)
}

fn end(results: &str) {
    tracing::warn!("benchmark: it ends early: {}", results.trim());
    if let Some(data) = DATA.get()
        && let Err(e) = conclude(data, results)
    {
        tracing::warn!("benchmark: {e}");
    }
    goes_back();
}

/// The run cannot go on.
pub(super) fn stopped(why: &str) {
    end(&format!("{STOPPED}{why}\n"));
}

fn shared() -> Option<PathBuf> {
    crate::player::profiles::data_folder().or_else(|| DATA.get().cloned())
}

/// The copy that [`ready`] made.
pub(crate) fn copied() -> Option<PathBuf> {
    place(&shared()?).filter(|to| to.join(COPY).is_file())
}

/// Whether this run is the benchmark's, begun by [`ready`].
pub(crate) fn runs() -> bool {
    static RUNS: OnceLock<bool> = OnceLock::new();
    *RUNS.get_or_init(|| std::env::var_os(RUN).is_some_and(|goal| !goal.is_empty()) && std::env::var_os(BACK).is_some())
}

/// The run is over: the player's game begins again.
pub(super) fn goes_back() {
    let back = std::env::var(BACK).ok().filter(|root| !root.is_empty()).map(|root| ("DARNER_DATA_DIR", root));
    crate::system::again(back.into_iter().collect(), ["DARNER_DATA_DIR", BACK, RUN, "DARNER_SCENE_END"].map(String::from).to_vec());
}

/// The player ends the run.
pub(crate) fn cancel() {
    end(CANCELLED);
}

/// What the last run found: a text whose lines with a `#` tell of it, and whose others are lines of `settings.ini`.
pub fn results() -> Option<String> {
    std::fs::read_to_string(place(&shared()?)?.join(RESULTS)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two hundred frames for each value: `ms(which)`.
    fn bench(goal: usize, ms: impl Fn((usize, usize)) -> f32) -> Bench {
        let mut b = Bench::new(goal, PathBuf::new(), |_| true);
        for i in 0..b.times.len() {
            let t = ms(b.times[i].0);
            b.takes(&i.to_string(), vec![t; 200]);
        }
        b
    }

    #[test]
    fn the_best_picture_that_reaches_the_goal_is_picked() {
        // 25 frames a second at first: half the pixels give a third more, and textures nothing.
        let ms = |which| match which {
            (0, 1) => 36.0,
            (0, 2) => 30.0,
            (0, 3) => 25.0,
            _ => 40.0,
        };
        assert_eq!(bench(0, ms).choose(), [2, 0, 0, 0]);
        assert_eq!(bench(0, |_| 30.0).choose(), [0; 4], "it was reached at once");
        assert_eq!(bench(0, |_| 60.0).choose(), [0; 4], "nothing helps, so the picture stays");
        assert_eq!(bench(MOST_FPS, ms).choose(), [3, 0, 0, 0]);
        // (Without the upscaler's modes.)
        assert_eq!(bench(NATIVE, |which| if which == (1, 2) { 20.0 } else { 40.0 }).choose(), [0, 2, 0]);
    }

    #[test]
    fn it_measures_all_decides_and_checks() {
        let mut b = bench(0, |_| 30.0);
        let measures = b.steps().iter().filter(|s| matches!(s, Step::Measure(..))).count();
        assert_eq!(measures, STOPS.len() * (1 + 3 + 2 + 2 + 2));
        assert_eq!(b.steps().last(), Some(&Step::Decide));
        let checks = b.decide().unwrap();
        assert_eq!(checks.iter().filter(|s| matches!(s, Step::Measure(name, _) if name == "check")).count(), STOPS.len());
        assert!(b.decide().is_err(), "nothing was checked");
        assert!(Bench::new(0, PathBuf::new(), |_| true).decide().is_err(), "nothing was measured");
        // The player hears before each what is tried and how far it is.
        let told = |steps: Vec<Step>| steps.into_iter().filter_map(|s| if let Step::Tell(told) = s { Some(told) } else { None }).collect::<Vec<_>>();
        let all = [told(b.steps()), told(checks)].concat();
        assert_eq!(all.iter().map(|t| (t.nth, t.of)).collect::<Vec<_>>(), (1..=33).map(|n| (n, 33)).collect::<Vec<_>>());
        assert!(all.windows(2).all(|two| two[0].left_ms > two[1].left_ms) && all[0].left_ms < 15 * 60_000 && all[32].left_ms == TRAVELS + SETTLES + CHECKS);
        assert_eq!((all[0].tries.len(), all[10].tries.len(), &all[9].tries[..], all[11].tries[0]), (0, 0, OTHERS[2].values[2], ("upscaler_mode", "balanced")));
        assert!(all.iter().all(|t| t.checks == (t.nth > 30)) && all[30..].iter().all(|t| t.tries.is_empty()));
        // What cannot be changed here is left out.
        assert_eq!(Bench::new(0, PathBuf::new(), |key| key == "draw_distance").times.len(), 3);
    }

    #[test]
    fn a_run_that_hangs_is_ended_and_says_why() {
        let began = Instant::now();
        let at = |s| began + Duration::from_secs(s);
        let mut watch = Watch { steps: 0, since: began };
        assert_eq!(watch.look(0, at(299)), None);
        assert_eq!(cut(&watch.look(0, at(300)).unwrap()), Some(Cut::NoWorld));
        // Each step that begins has the whole time again.
        assert_eq!((watch.look(1, at(300)), watch.look(1, at(599)), watch.look(2, at(599)), watch.look(2, at(898))), (None, None, None, None));
        assert_eq!(cut(&watch.look(2, at(899)).unwrap()), Some(Cut::Stopped("step 2 did not end within 5 minutes".into())));
        // No step has by itself more than that.
        for step in bench(0, |_| 30.0).steps() {
            if let Step::Ready(ms) | Step::Wait(ms) | Step::Measure(_, ms) = step {
                assert!(ms * 2 < STUCK.as_millis());
            }
        }
    }

    #[test]
    fn the_end_is_written_once_and_only_into_a_copy() {
        let data = std::env::temp_dir().join(format!("hustler-bench-end-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        conclude(&data, CANCELLED).unwrap();
        assert!(!data.join(RESULTS).exists(), "a folder of the player's");
        std::fs::write(data.join(COPY), "").unwrap();
        conclude(&data, NO_WORLD).unwrap();
        // (Esc while the game goes back already.)
        conclude(&data, CANCELLED).unwrap();
        let said = std::fs::read_to_string(data.join(RESULTS)).unwrap();
        assert_eq!((cut(&said), cut(CANCELLED), cut("# Stable 30: reached\n# picked: ...\n")), (Some(Cut::NoWorld), Some(Cut::Cancelled), None));
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn it_plays_in_a_copy_and_leaves_other_folders_alone() {
        let root = std::env::temp_dir().join(format!("hustler-bench-{}", std::process::id()));
        let data = root.join("0000ABCD");
        std::fs::create_dir_all(data.join("saves/a")).unwrap();
        std::fs::write(data.join("saves/a/0"), "one").unwrap();
        let to = copy(&data, &data).unwrap().join("0000ABCD");
        assert_eq!(std::fs::read_to_string(to.join("saves/a/0")).unwrap(), "one");
        // What the run left in the copy is gone the next time, and the player's own is as it was.
        std::fs::write(to.join("saves/a/1"), "two").unwrap();
        copy(&data, &data).unwrap();
        assert!(!to.join("saves/a/1").exists() && data.join("saves/a/0").is_file());
        std::fs::remove_file(to.join(COPY)).unwrap();
        assert!(copy(&data, &data).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
