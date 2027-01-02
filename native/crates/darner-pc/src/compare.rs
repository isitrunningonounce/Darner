//! What a change costs, measured while the player plays (F1 > Display and info > "Compare a change").
//!
//! A frame rate read before and after a change says little: the next street costs more than any change does. Here the change goes on and off by itself
//! every few seconds, two turns beside each other are a pair, which of them is first is left to chance, and only the difference within a pair counts.
//! After some pairs the log and a notice say what the change takes of a frame and how far that may be chance. "Nothing" changes nothing: what it says
//! is how well this measures here. "All" goes through every one of them by itself, two minutes each, and ends with a list.
//!
//! Nobody has to touch the controls: the player takes a step too small to see now and then, so the title's idle camera does not come
//! ([`crate::idle_camera`]). If it is up all the same, nothing is measured until it is gone. And the clock stands at nine in the morning
//! ([`crate::compare_clock`]), so that the light is the same in every turn.
//!
//! Only what counts at once and makes none of the engine's pictures anew can be compared ([`SUBJECTS`]). Nothing of it is kept in a file: while F1 is
//! open, when the game is minimized, and when the row is turned off, the option has the player's own value.
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread::Thread;
use std::time::{Duration, Instant};

use darner_core::i18n::{format, in_english, text};

use crate::{rows, settings};

/// A turn lasts so long, and its first part does not count: the frames on their way then are still the other turn's, and filters begin anew.
const TURN: Duration = Duration::from_millis(4500);
const SETTLES: Duration = Duration::from_millis(1000);
/// So many pairs between two reports: about a minute.
const PAIRS: usize = 6;
/// The thread looks so often.
const LOOKS: Duration = Duration::from_millis(50);
/// A turn with fewer frames, with one so long, or with fewer draws a frame (menus, films, loading) says nothing, and neither does its pair.
const FRAMES: usize = 20;
const STOPPED: f64 = 400.0;
const WORLD: u64 = 1000;

enum Of {
    Nothing,
    /// A row of [`rows`].
    Row,
    /// An option of [`settings`].
    Setting,
}

struct Subject {
    key: &'static str,
    of: Of,
    /// Its values: on, and off.
    sides: [&'static str; 2],
    /// What a report calls it.
    name: &'static str,
}

const fn setting(key: &'static str, name: &'static str) -> Subject {
    Subject { key, of: Of::Setting, sides: ["on", "off"], name }
}

static SUBJECTS: &[Subject] = &[
    Subject { key: "nothing", of: Of::Nothing, sides: ["", ""], name: "Nothing (a check)" },
    Subject { key: "fog_filter", of: Of::Row, sides: ["1", "0"], name: "Fog and smoke filter" },
    Subject { key: "hair", of: Of::Row, sides: ["fine", "game"], name: "Fine hair" },
    setting("shade_behind_leaves", "Shade behind leaves"),
    setting("distant_rt_shadows", "Distant RT shadows"),
    setting("rt_dynamic_shadows", "Ray-traced moving shadows"),
    setting("water_light", "Water light"),
    setting("depth_of_field", "Depth of field"),
    setting("lens_flare", "Lens flare"),
    setting("heat_haze", "Heat haze"),
];

/// What the code says of why nothing is measured or a change cannot be compared, each with its key in the catalog.
const WHY: &[(&str, &str)] = &[
    ("a menu of Darner's is open", "compare.why.menu"),
    ("another window is in front, and the frame limit in the background holds", "compare.why.behind"),
    ("it has no such choice", "compare.why.no_choice"),
    ("it is not there", "compare.why.not_there"),
    ("nobody knows it", "compare.why.unknown"),
    ("the clock is set to 9:00 and the light settles", "compare.why.light"),
    ("the game is minimized", "compare.why.minimized"),
    ("the game's world is not there yet", "compare.why.world"),
    ("the idle camera is up", "compare.why.idle"),
    ("there are no settings", "compare.why.no_settings"),
    ("there is no such setting", "compare.why.no_setting"),
];

/// Such a reason in the player's language. (What is not known here stays as it is.)
fn shown(why: &str) -> String {
    if let Some((_, key)) = WHY.iter().find(|(said, _)| *said == why) {
        text(key).to_owned()
    } else if let Some(value) = why.strip_prefix("it does not take ") {
        format("compare.why.not_taken", &[&value])
    } else if let Some(by) = why.strip_suffix(" in the environment says it") {
        format("compare.why.environment", &[&by])
    } else {
        why.to_owned()
    }
}

/// A subject's name in the player's language.
fn shown_name(name: &str) -> String {
    SUBJECTS.iter().find(|s| s.name == name).map_or_else(|| name.to_owned(), |s| text(&std::format!("compare.name.{}", s.key)).to_owned())
}

/// The values of the row, "off" first, then all of them one after another.
pub(crate) const CHOICES: &[&str] = &[
    "0", ALL, "nothing", "fog_filter", "hair", "shade_behind_leaves", "distant_rt_shadows", "rt_dynamic_shadows", "water_light", "depth_of_field", "lens_flare",
    "heat_haze",
];

const ALL: &str = "all";
/// The first of [`CHOICES`] that is one of [`SUBJECTS`].
const FIRST: usize = 2;
/// So many pairs each gets when all are compared in a row: about two minutes.
const PAIRS_EACH: usize = 2 * PAIRS;

/// Which of [`CHOICES`] is compared.
static WHICH: AtomicUsize = AtomicUsize::new(0);
/// Frames are wanted now.
static COUNTS: AtomicBool = AtomicBool::new(false);
/// What the turn has so far: how long its frames took (milliseconds), and the draws of them.
static TOOK: Mutex<Vec<f64>> = Mutex::new(Vec::new());
static DRAWS: AtomicU64 = AtomicU64::new(0);
static THREAD: OnceLock<Thread> = OnceLock::new();

/// The player chose what to compare. False: that is none of them.
pub(crate) fn choose(choice: &str) -> bool {
    let Some(i) = CHOICES.iter().position(|c| *c == choice) else { return false };
    // (The launcher has no picture to compare.)
    if i > 0 && crate::panels::launcher::on() {
        return false;
    }
    WHICH.store(i, Relaxed);
    if i > 0 && THREAD.get().is_none() {
        match std::thread::Builder::new().name("pc-compare".into()).spawn(run) {
            Ok(thread) => drop(THREAD.set(thread.thread().clone())),
            Err(e) => tracing::warn!("compare: no thread: {e}"),
        }
    }
    THREAD.get().inspect(|thread| thread.unpark());
    true
}

/// Something is compared: the idle camera is kept away meanwhile ([`crate::idle_camera`]).
pub(crate) fn runs() -> bool {
    WHICH.load(Relaxed) > 0
}

/// The window has shown a frame that took so long; `drawn`: all draws since the start.
pub(crate) fn frame(took: Duration, drawn: u64) {
    static BEFORE: AtomicU64 = AtomicU64::new(0);
    if !COUNTS.load(Relaxed) {
        BEFORE.store(drawn, Relaxed);
        return;
    }
    DRAWS.fetch_add(drawn.saturating_sub(BEFORE.swap(drawn, Relaxed)), Relaxed);
    TOOK.lock().unwrap_or_else(PoisonError::into_inner).push(took.as_secs_f64() * 1000.0);
}

fn take() -> (Vec<f64>, u64) {
    let took = std::mem::take(&mut *TOOK.lock().unwrap_or_else(PoisonError::into_inner));
    (took, DRAWS.swap(0, Relaxed))
}

/// What the player had before the turns.
enum Own {
    Nothing,
    Row(&'static str),
    Setting(Option<usize>),
}

impl Subject {
    fn own(&self) -> Result<Own, String> {
        match self.of {
            Of::Nothing => Ok(Own::Nothing),
            Of::Row => rows::is(self.key).map(Own::Row).ok_or_else(|| "it is not there".into()),
            Of::Setting => settings::picked(self.key).map(Own::Setting),
        }
    }

    fn put(&self, on: bool) -> Result<(), String> {
        let value = self.sides[usize::from(!on)];
        match self.of {
            Of::Nothing => Ok(()),
            Of::Row => rows::set(self.key, value).then_some(()).ok_or_else(|| format!("it does not take {value}")),
            Of::Setting => settings::try_out(self.key, value),
        }
    }

    fn give_back(&self, own: Own) {
        let went = match own {
            Own::Nothing => Ok(()),
            Own::Row(value) => rows::set(self.key, value).then_some(()).ok_or_else(|| "it was not taken".to_owned()),
            Own::Setting(pick) => settings::try_pick(self.key, pick),
        };
        if let Err(why) = went {
            tracing::warn!("compare: {} could not be put back to your own value: {why}", self.key);
        }
    }
}

/// The world is there to be played and to be seen, and the camera is the player's. (A pad plays behind other windows too, so the game need not be in
/// front; but minimized, or with a limit of its own there, its frames say nothing.)
fn plays() -> bool {
    lacks().is_none()
}

fn lacks() -> Option<&'static str> {
    lacking(
        crate::render::frames::world_drawn(),
        crate::panels::open(),
        crate::system::window::minimized(),
        crate::render::frames::limited_behind(),
        crate::idle_camera::is_up(),
        crate::compare_clock::settled(),
    )
}

/// What keeps it from measuring, if anything does.
fn lacking(world: bool, panel: bool, minimized: bool, limited: bool, idle: bool, settled: bool) -> Option<&'static str> {
    [
        (!world, "the game's world is not there yet"),
        (panel, "a menu of Darner's is open"),
        (minimized, "the game is minimized"),
        (limited, "another window is in front, and the frame limit in the background holds"),
        (idle, "the idle camera is up"),
        (!settled, "the clock is set to 9:00 and the light settles"),
    ]
    .into_iter()
    .find_map(|(is, why)| is.then_some(why))
}

/// What it waits for, and whether anybody has been told.
#[derive(Default)]
struct Waiting {
    since: Option<(Option<&'static str>, Instant)>,
    told: bool,
}

/// After so long a notice says it, too: nobody should wait for a result that does not come.
const TELLS: Duration = Duration::from_secs(10);

impl Waiting {
    /// What the log hears now, and whether a notice says it: each once for a reason.
    fn now(&mut self, why: Option<&'static str>, now: Instant) -> (bool, bool) {
        let new = self.since.is_none_or(|(before, _)| before != why);
        if new {
            (self.since, self.told) = (Some((why, now)), false);
        }
        let tell = why.is_some() && !self.told && self.since.is_some_and(|(_, since)| now.saturating_duration_since(since) >= TELLS);
        self.told |= tell;
        (new, tell)
    }

    fn look(&mut self) {
        let why = lacks();
        let (new, tell) = self.now(why, Instant::now());
        if new {
            tracing::info!("compare: {}", why.map_or("measures".to_owned(), |why| format!("waits: {why}")));
        }
        if let Some(why) = why.filter(|_| tell) {
            crate::panels::notice_made(false, || [text("compare.head").to_owned(), format("compare.waits", &[&shown(why)])]);
        }
    }
}

fn run() {
    let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_nanos() as u64);
    let mut chance = clock ^ u64::from(std::process::id()) << 40 | 1;
    loop {
        let which = WHICH.load(Relaxed);
        let still = || WHICH.load(Relaxed) == which;
        if CHOICES[which] == ALL {
            all(&still, &mut chance);
            continue;
        }
        let Some(subject) = which.checked_sub(FIRST).and_then(|i| SUBJECTS.get(i)) else {
            std::thread::park();
            continue;
        };
        tracing::info!("compare: {} goes on and off by itself every {:.1} seconds while you play", subject.name, TURN.as_secs_f64());
        let said = |pairs: &[[f64; 2]]| {
            if pairs.len().is_multiple_of(PAIRS) {
                report(subject, pairs);
            }
        };
        match compare(subject, usize::MAX, &still, &said, &mut chance) {
            Ok(pairs) if pairs.len() > 2 && !pairs.len().is_multiple_of(PAIRS) => {
                tracing::info!("compare: {}", Said::of(&pairs).line(subject.name, crate::render::frames::most()));
            }
            Ok(_) => {}
            Err(why) => gives_up(subject, &why),
        }
    }
}

/// Each of [`SUBJECTS`] for [`PAIRS_EACH`], one after another, and what came of it; then the row is off.
fn all(still: &dyn Fn() -> bool, chance: &mut u64) {
    let minutes = (SUBJECTS.len() * PAIRS_EACH) as f64 * 2.0 * TURN.as_secs_f64() / 60.0;
    tracing::info!("compare: all {} one after another, {PAIRS_EACH} pairs each: about {minutes:.0} minutes", SUBJECTS.len());
    crate::panels::notice_made(false, || {
        [text("compare.head").to_owned(), format("compare.all", &[&SUBJECTS.len(), &std::format!("{minutes:.0}")])]
    });
    let mut came: Vec<(&str, Result<Said, String>)> = Vec::new();
    for (i, subject) in SUBJECTS.iter().enumerate() {
        tracing::info!("compare: {} of {}: {}", i + 1, SUBJECTS.len(), subject.name);
        let most = crate::render::frames::most();
        let said = compare(subject, PAIRS_EACH, still, &|_| {}, chance).map(|pairs| Said::of(&pairs));
        let whole = still();
        // (Stopped in the middle: what there is of it is still worth a line.)
        if !whole && said.as_ref().is_ok_and(|said| said.pairs < 3) {
            break;
        }
        match &said {
            Ok(said) => tracing::info!("compare: {}", said.line(subject.name, most)),
            Err(why) => tracing::warn!("compare: {} can't be compared: {why}", subject.name),
        }
        if whole {
            crate::panels::notice_made(false, || {
                let head = format("compare.of", &[&(i + 1), &SUBJECTS.len(), &shown_name(subject.name)]);
                let words = match &said {
                    Ok(said) => said.short(most),
                    Err(why) => format("compare.cannot", &[&shown(why)]),
                };
                [head, words]
            });
        }
        came.push((subject.name, said));
        if !whole {
            break;
        }
    }
    if came.is_empty() {
        return;
    }
    tracing::info!("compare: {} of {} tests are done, the dearest first:", came.len(), SUBJECTS.len());
    for line in table(&came) {
        tracing::info!("compare:   {line}");
    }
    if still() {
        WHICH.store(0, Relaxed);
        rows::compare_ended();
        crate::panels::notice_made(true, || [text("compare.done").to_owned(), dearest(&came)]);
    }
}

/// A line for each, the dearest first and what could not be compared last.
fn table(came: &[(&str, Result<Said, String>)]) -> Vec<String> {
    let mut of: Vec<_> = came.iter().collect();
    of.sort_by(|a, b| {
        let more = |one: &(&str, Result<Said, String>)| one.1.as_ref().map_or(f64::NEG_INFINITY, |said| said.more);
        more(b).total_cmp(&more(a))
    });
    of.iter()
        .map(|(name, said)| match said {
            Ok(said) => {
                let sure = if said.settled() { "" } else { " (no difference found)" };
                format!("{name}: {:+.2} ms a frame, give or take {:.2}{sure}", said.more, said.chance)
            }
            Err(why) => format!("{name}: not compared: {why}"),
        })
        .collect()
}

/// What the last notice says: the three that cost the most, if any does for certain.
fn dearest(came: &[(&str, Result<Said, String>)]) -> String {
    let mut cost: Vec<(&str, f64)> =
        came.iter().filter_map(|(name, said)| Some((*name, said.as_ref().ok().filter(|said| said.settled() && said.more > 0.0)?.more))).collect();
    cost.sort_by(|a, b| b.1.total_cmp(&a.1));
    if cost.is_empty() {
        return text("compare.none_costs").to_owned();
    }
    let list: Vec<String> = cost.iter().take(3).map(|(name, ms)| std::format!("{} {ms:.2} ms", shown_name(name))).collect();
    format("compare.dearest", &[&list.join(", ")])
}

/// Until there are `most` pairs or the player chooses something else. `said` hears of every new one.
fn compare(subject: &Subject, most: usize, still: &dyn Fn() -> bool, said: &dyn Fn(&[[f64; 2]]), chance: &mut u64) -> Result<Vec<[f64; 2]>, String> {
    let mut pairs: Vec<[f64; 2]> = Vec::new();
    let mut waiting = Waiting::default();
    while still() && pairs.len() < most {
        waiting.look();
        if !plays() {
            std::thread::sleep(4 * LOOKS);
            continue;
        }
        let own = subject.own()?;
        let mut failed = None;
        while still() && plays() && pairs.len() < most {
            match pair(subject, &|| still() && plays(), chance) {
                Ok(Some(pair)) => {
                    pairs.push(pair);
                    said(&pairs);
                }
                Ok(None) => {}
                Err(why) => {
                    failed = Some(why);
                    break;
                }
            }
        }
        subject.give_back(own);
        if let Some(why) = failed {
            return Err(why);
        }
    }
    Ok(pairs)
}

fn gives_up(subject: &Subject, why: &str) {
    WHICH.store(0, Relaxed);
    rows::compare_ended();
    crate::panels::notice_made(false, || [text("compare.head").to_owned(), format("compare.subject_cannot", &[&shown_name(subject.name), &shown(why)])]);
}

fn report(subject: &Subject, pairs: &[[f64; 2]]) {
    let said = Said::of(pairs);
    let most = crate::render::frames::most();
    tracing::info!("compare: {}", said.line(subject.name, most));
    crate::panels::notice_made(false, || [format("compare.report", &[&shown_name(subject.name)]), said.short(most)]);
}

/// Two turns beside each other: how long a frame took with it on and with it off. None: one of them says nothing.
fn pair(subject: &Subject, still: &dyn Fn() -> bool, chance: &mut u64) -> Result<Option<[f64; 2]>, String> {
    *chance ^= *chance << 13;
    *chance ^= *chance >> 7;
    *chance ^= *chance << 17;
    let first = *chance >> 32 & 1 == 1;
    let mut pair = [0.0; 2];
    for on in [first, !first] {
        subject.put(on)?;
        if !waits(SETTLES, still) {
            return Ok(None);
        }
        take();
        COUNTS.store(true, Relaxed);
        let whole = waits(TURN - SETTLES, still);
        COUNTS.store(false, Relaxed);
        let (took, draws) = take();
        let (frames, longest) = (took.len(), took.iter().copied().fold(0.0, f64::max));
        let Some(mean) = middle(took, draws).filter(|_| whole) else {
            if whole {
                tracing::info!("compare: a turn that says nothing: {frames} frames, the longest {longest:.0} ms, {} draws a frame", draws / frames.max(1) as u64);
            }
            return Ok(None);
        };
        pair[usize::from(!on)] = mean;
    }
    Ok(Some(pair))
}

/// False: the player does something else meanwhile.
fn waits(time: Duration, still: &dyn Fn() -> bool) -> bool {
    let until = Instant::now() + time;
    while Instant::now() < until {
        if !still() {
            return false;
        }
        std::thread::sleep(LOOKS);
    }
    true
}

/// How long a frame of a turn took: the mean without the quickest and the slowest tenth, which are hitches and what makes up for them.
fn middle(mut took: Vec<f64>, draws: u64) -> Option<f64> {
    if took.len() < FRAMES || draws < WORLD * took.len() as u64 || took.iter().any(|&t| t > STOPPED) {
        return None;
    }
    took.sort_by(f64::total_cmp);
    let cut = took.len() / 10;
    let kept = &took[cut..took.len() - cut];
    Some(kept.iter().sum::<f64>() / kept.len() as f64)
}

/// What the pairs say.
struct Said {
    pairs: usize,
    /// Milliseconds of a frame with it on and with it off, and on less off.
    sides: [f64; 2],
    more: f64,
    /// It is within this of `more` nineteen times in twenty.
    chance: f64,
}

impl Said {
    fn of(pairs: &[[f64; 2]]) -> Said {
        let n = pairs.len().max(1) as f64;
        let sides = [0, 1].map(|i| pairs.iter().map(|p| p[i]).sum::<f64>() / n);
        let more = sides[0] - sides[1];
        let spread = pairs.iter().map(|p| (p[0] - p[1] - more).powi(2)).sum::<f64>();
        let chance = if pairs.len() < 2 { f64::INFINITY } else { student(pairs.len() - 1) * (spread / (n - 1.0) / n).sqrt() };
        Said { pairs: pairs.len(), sides, more, chance }
    }

    fn settled(&self) -> bool {
        self.more.abs() > self.chance
    }

    /// The frames come as fast as the limit lets them: what it takes of one is not seen then.
    fn held(&self, most: Option<u32>) -> bool {
        most.is_some_and(|most| self.sides.iter().all(|&ms| ms < 1000.0 / f64::from(most.max(1)) * 1.02))
    }

    fn short(&self, most: Option<u32>) -> String {
        if self.held(most) {
            return text("compare.held").to_owned();
        }
        let (more, chance) = (self.more, std::format!("{:.2}", self.chance));
        if !self.settled() {
            return format("compare.no_difference", &[&std::format!("{more:+.2}"), &chance]);
        }
        let fps = self.sides.map(|ms| std::format!("{:.1}", 1000.0 / ms));
        let key = if more > 0.0 { "compare.costs" } else { "compare.saves" };
        format(key, &[&std::format!("{:.2}", more.abs()), &chance, &fps[0], &fps[1]])
    }

    fn line(&self, name: &str, most: Option<u32>) -> String {
        // (For the log: English whatever language is shown.)
        let short = in_english(|| self.short(most));
        std::format!("{name}: {short} [{} pairs, {:.2} ms on, {:.2} ms off, on less off {:+.3} +- {:.3}]", self.pairs, self.sides[0], self.sides[1], self.more, self.chance)
    }
}

/// Student's t for nineteen in twenty, both sides, by the degrees of freedom.
fn student(of: usize) -> f64 {
    const T: [f64; 30] = [
        12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179, 2.160, 2.145, 2.131, 2.120, 2.110, 2.101, 2.093, 2.086, 2.080, 2.074, 2.069,
        2.064, 2.060, 2.056, 2.052, 2.048, 2.045, 2.042,
    ];
    // (Beyond the table a little too much, never too little.)
    of.checked_sub(1).map_or(f64::INFINITY, |i| T.get(i).copied().unwrap_or(T[29]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pair from beginning to end, with frames as the window shows them.
    #[test]
    fn a_pair_is_measured_from_frames_that_are_shown() {
        static ENDS: AtomicBool = AtomicBool::new(false);
        let shows = std::thread::spawn(|| {
            let mut drawn = 0;
            while !ENDS.load(Relaxed) {
                drawn += 7000;
                frame(Duration::from_millis(25), drawn);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let mut chance = 7;
        let measured = pair(&SUBJECTS[0], &|| true, &mut chance);
        let left = pair(&SUBJECTS[0], &|| false, &mut chance);
        ENDS.store(true, Relaxed);
        shows.join().unwrap();
        let [on, off] = measured.unwrap().expect("both turns count");
        assert!((on - 25.0).abs() < 0.01 && (off - 25.0).abs() < 0.01, "{on} {off}");
        assert!(left.unwrap().is_none(), "it ends with what ends it");
    }

    #[test]
    fn each_reason_is_said_once_and_shown_after_a_while() {
        let (mut waiting, start) = (Waiting::default(), Instant::now());
        let after = |s| start + Duration::from_secs(s);
        assert_eq!(waiting.now(Some("a"), start), (true, false));
        assert_eq!(waiting.now(Some("a"), after(9)), (false, false));
        assert_eq!(waiting.now(Some("a"), after(10)), (false, true));
        assert_eq!(waiting.now(Some("a"), after(60)), (false, false));
        assert_eq!(waiting.now(None, after(61)), (true, false));
        assert_eq!(waiting.now(None, after(99)), (false, false));
        assert_eq!(waiting.now(Some("a"), after(100)), (true, false));
    }

    #[test]
    fn after_all_of_them_the_dearest_comes_first() {
        let said = |on: f64| Ok(Said::of(&[[on, 20.0], [on + 0.01, 20.0], [on, 20.01], [on, 20.0]]));
        let came = [("Nothing", said(20.0)), ("A", said(20.5)), ("B", Err("gone".to_owned())), ("C", said(21.5)), ("D", said(19.0))];
        let lines = table(&came);
        assert_eq!(lines.iter().map(|l| l.split(':').next().unwrap()).collect::<Vec<_>>(), ["C", "A", "Nothing", "D", "B"]);
        assert!(lines[2].contains("no difference") && lines[4].contains("gone") && lines[0].contains("+1.5"), "{lines:?}");
        assert!(dearest(&came).starts_with("Costs the most: C 1.50 ms, A 0.50 ms."), "{}", dearest(&came));
        assert!(dearest(&came[..1]).starts_with("None"));
    }

    #[test]
    fn what_is_said_is_in_the_catalog_as_the_code_says_it() {
        let english = |key: &str| in_english(|| darner_core::i18n::lookup(key));
        for (said, key) in WHY {
            assert_eq!(english(key), Some(*said), "{key}");
        }
        for s in SUBJECTS {
            assert_eq!(english(&std::format!("compare.name.{}", s.key)), Some(s.name), "{}", s.key);
        }
        // Every reason for waiting is one of them.
        for at in 0..6 {
            let is = |i: usize| at == i;
            let why = lacking(!is(0), is(1), is(2), is(3), is(4), !is(5)).expect("a reason");
            assert!(WHY.iter().any(|(said, _)| *said == why), "{why}");
        }
    }

    #[test]
    fn it_says_what_it_waits_for() {
        assert_eq!(lacking(true, false, false, false, false, true), None);
        assert!(lacking(false, true, false, false, false, true).unwrap().contains("world"));
        assert!(lacking(true, true, false, false, false, true).unwrap().contains("menu"));
        assert!(lacking(true, false, true, false, false, true).unwrap().contains("minimized"));
        assert!(lacking(true, false, false, true, false, true).unwrap().contains("limit"));
        assert!(lacking(true, false, false, false, true, true).unwrap().contains("camera"));
        assert!(lacking(true, false, false, false, false, false).unwrap().contains("9:00"));
    }

    #[test]
    fn every_choice_has_its_subject_and_is_one_that_counts_at_once() {
        assert_eq!(CHOICES[0], "0");
        assert_eq!((CHOICES[1], FIRST), (ALL, 2));
        assert_eq!(CHOICES[FIRST..], SUBJECTS.iter().map(|s| s.key).collect::<Vec<_>>()[..]);
        for s in SUBJECTS {
            match s.of {
                Of::Nothing => {}
                Of::Row => {
                    let Some(rows::Does::Now(values)) = rows::about(s.key).map(|r| r.does) else { panic!("{}", s.key) };
                    assert!(s.sides.iter().all(|side| values.contains(side)), "{}", s.key);
                }
                Of::Setting => {
                    let def = darner_game::settings::SETTINGS.iter().find(|d| d.key == s.key).unwrap_or_else(|| panic!("{}", s.key));
                    assert!(matches!(def.when, darner_game::settings::When::Now), "{} makes pictures anew or waits for a start", s.key);
                    assert!(s.sides.iter().all(|side| settings::named(s.key, side).is_ok_and(|pick| pick.is_some())), "{}", s.key);
                }
            }
        }
    }

    /// The street gets dearer all the time, by far more than the change costs: pairs find it all the same, and nothing where nothing is.
    #[test]
    fn a_small_cost_is_found_in_a_scene_that_changes_and_nothing_is_not() {
        let pairs = |cost: f64| -> Vec<[f64; 2]> {
            (0..12)
                .map(|i| {
                    let (scene, wobble) = (24.0 + 0.5 * f64::from(i), [0.04, -0.05, 0.02, -0.01][i as usize % 4]);
                    [scene + cost + wobble, scene]
                })
                .collect()
        };
        let found = Said::of(&pairs(0.4));
        assert!(found.settled() && (found.more - 0.4).abs() < 0.01 && found.chance < 0.05, "{} +- {}", found.more, found.chance);
        assert!(found.short(None).starts_with("On costs 0.40 ms"), "{}", found.short(None));
        assert!(Said::of(&pairs(-0.4)).short(None).starts_with("On saves 0.40 ms"));
        let none = Said::of(&pairs(0.0));
        assert!(!none.settled() && none.short(None).starts_with("No difference found yet"));
        assert!(!Said::of(&pairs(0.4)[..1]).settled(), "one pair is none");
    }

    #[test]
    fn frames_that_the_limit_holds_say_nothing() {
        let at_limit = Said::of(&[[33.4, 33.3], [33.3, 33.4], [33.35, 33.3]]);
        assert!(at_limit.short(Some(30)).contains("limit holds"));
        assert!(!at_limit.short(Some(60)).contains("limit holds") && !at_limit.short(None).contains("limit holds"));
    }

    #[test]
    fn a_turn_counts_without_its_hitches_and_not_at_all_in_a_menu() {
        let mut took = vec![25.0; 100];
        took[7] = 90.0;
        took[60] = 3.0;
        assert_eq!(middle(took.clone(), 400_000), Some(25.0));
        assert_eq!(middle(took.clone(), 30_000), None, "a menu has few draws");
        assert_eq!(middle(vec![25.0; 5], 400_000), None);
        took[8] = 900.0;
        assert_eq!(middle(took, 400_000), None, "it stood still");
    }
}
