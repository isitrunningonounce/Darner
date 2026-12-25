//! The window shown while a start preloads the shaders (`preload::start`): what step it is
//! at, how far, about how long it still takes, and two buttons: play now (the preload stops,
//! what it made is kept, and the next preload goes on from there) or quit (nothing starts).
//! A box, "Start the game when the preload is done", is checked by default (the window closes
//! when the preload ends and the game starts, as before); unchecked, the window stays at 100 %
//! saying "Done" until Play now or Quit. The choice is kept for this run only, as the presets are.
//!
//! The work is `darner preload <exe> <scope> --record` in a process of its own, as before;
//! this reads the lines it prints (they still go to the console too, when there is one) and
//! shows them as a bar. The preload has two steps (`preload.rs`): the shaders translated into
//! the shader cache, then the pipelines made in processes of their own.
//!
//! The window says what the preload is doing as well as how far: the time in the step, and a
//! note when the count of pipelines has stood still for a minute (a large pipeline, not a
//! hang: the preload's own watchdog ends a process that says nothing for three). The
//! preload's lines, printed and logged, are also written to
//! `<Darner folder>\logs\darner-preload-<time>-<pid>.log`, which a player can attach to a report.
//!
//! Drawn by hand with GDI in the colours, face and shapes of the F10 settings menu (`dmenu.rs`),
//! so it needs no manifest and no common
//! controls. It follows Windows' light or dark app theme, as the game window's title bar does
//! (`darner_hle::modules::theme`): chosen when it opens, changed live when the system changes it.
//! The F10 menu has only the dark look; the light one keeps the two accents.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use darner_core::i18n::{format as tr_format, text as tr};

use crate::preload_gate::{self, Control};

/// What the window says of the work it shows, and which of its controls that work has.
pub(crate) struct Look {
    pub(crate) title: &'static str,
    pub(crate) about: &'static str,
    /// The button that stops the work and starts the game, and the line that explains it.
    pub(crate) play: &'static str,
    pub(crate) play_about: &'static str,
    /// The box "Start the game when the preload is done".
    pub(crate) check: bool,
    /// The load presets and the pause.
    pub(crate) controls: bool,
}

/// The preload's.
static PRELOAD: Look = Look {
    title: "preload.title",
    about: "preload.description",
    play: "preload.play_now",
    play_about: "preload.play_now_description",
    check: true,
    controls: true,
};
static LOOK: Mutex<&'static Look> = Mutex::new(&PRELOAD);

fn look() -> &'static Look {
    *lock(&LOOK)
}

/// How the preload ended.
pub(crate) enum Outcome {
    /// It ran to its end (or could not be started).
    Finished(std::io::Result<ExitStatus>),
    /// "Play now": stopped by the player; what was made is kept.
    PlayNow,
    /// The window was closed or "Quit" pressed: nothing is started.
    Quit,
}

/// The steps of a preload, as the window names them.
const STEPS: [&str; 2] = ["preload.step.translate", "preload.step.build"];

/// What the preload prints, `preload.rs`: before step 1, its progress, its end, and step 2's.
const SCOPE_LINE: &str = "Pipelines to preload: ";
const TRANSLATING: &str = "translating shaders: ";
const TRANSLATED: &str = " shaders translated in ";
const LISTED: &str = " pipelines listed, ";
const MAKING: &str = "making pipelines: ";
const DONE_LINE: &str = "preload done in ";

/// What the preload is doing, from the last line that said.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Activity {
    None,
    /// Making pipelines; a slow one takes seconds.
    Building,
}

/// A count of pipelines standing still this long gets a note.
const STILL_AFTER: Duration = Duration::from_secs(60);

/// The time left follows the pace of the last this long to twice this long: what the cache
/// already had goes by at once at the start, and big pipelines come in runs.
const PACE_OVER: Duration = Duration::from_secs(60);
/// No time left is said before the pace has been taken over this long.
const PACE_AFTER: f64 = 20.0;
/// Nor before one in this many is made: the slowest pipelines tend to come first (a player's window
/// said over 90 minutes where the whole step took about 9).
const PACE_SHARE: u64 = 20;

#[derive(Clone)]
struct Progress {
    /// 0 before the first line, then 1 or 2 ([`STEPS`]).
    step: usize,
    done: u64,
    total: u64,
    /// The counts the pace is taken from, for the time left: when, and how many were done. The
    /// first is one to two [`PACE_OVER`] old, once the step has run that long.
    pace: [Option<(Instant, u64)>; 2],
    /// When the step began, for the time in it.
    step_since: Option<Instant>,
    /// When the count last changed.
    changed: Option<Instant>,
    activity: Activity,
    /// The preload's last line (`preload done in`) was seen.
    finished: bool,
    /// Other work than the preload's says its own steps ([`step_line`]).
    named: Option<Named>,
}

/// A step of other work than the preload's: of how many, what it is called, and what is counted where that is not what the bar goes by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Named {
    steps: usize,
    label: &'static str,
    pipelines: Option<(u64, u64)>,
}

impl Progress {
    const NEW: Progress =
        Progress { step: 0, done: 0, total: 0, pace: [None; 2], step_since: None, changed: None, activity: Activity::None, finished: false, named: None };
}

static PROGRESS: Mutex<Progress> = Mutex::new(Progress::NEW);
/// The log file of this preload, for the window.
static LOG_PATH: Mutex<String> = Mutex::new(String::new());
/// `DARNER_PRELOAD_RESUME`: what the last preload left (the window says so), empty when nothing.
static RESUME: Mutex<String> = Mutex::new(String::new());
/// The preload's process ended by itself.
static ENDED: AtomicBool = AtomicBool::new(false);
/// 0: nothing chosen; 1: play now; 2: quit.
static CHOICE: AtomicU8 = AtomicU8::new(0);
/// The button under the pointer: 0 none, 1 play now, 2 quit, 3 to 6 the presets, 7 pause.
static HOVER: AtomicU8 = AtomicU8::new(0);
/// The preload's controls (off with `DARNER_PRELOAD_CONTROLS=0`): the pipe to its stdin, the load
/// asked for in percent, and whether it is paused. Only the window changes them.
static CONTROL: Mutex<Option<ChildStdin>> = Mutex::new(None);
static LOAD: AtomicUsize = AtomicUsize::new(100);
static PAUSED: AtomicBool = AtomicBool::new(false);
/// The window's box "Start the game when the preload is done". Checked is what a start did
/// before the box existed (the window closed when the preload ended and the game started), so
/// that is the default; the choice is kept for this run only, as the presets are.
static START_WHEN_DONE: AtomicBool = AtomicBool::new(true);

/// Whether a window whose preload process has `ended` stays open at its end: only for a preload
/// that really `finished` (its last line came), with the box unchecked. A preload that ended
/// otherwise (it failed) closes the window, as it always did, and the start goes on.
fn stays_open(ended: bool, finished: bool, start_when_done: bool) -> bool {
    ended && finished && !start_when_done
}

/// What the start does with a `choice` (0 none, 1 play now, 2 quit) made when the preload
/// process had `ended` or not. "Play now" after the end is not a stop: everything was made,
/// so it is the finished preload's outcome, not a kept partial one.
fn resolve(choice: u8, ended: bool) -> Resolved {
    match choice {
        1 if !ended => Resolved::PlayNow,
        2 => Resolved::Quit,
        _ => Resolved::Finished,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Resolved {
    Finished,
    PlayNow,
    Quit,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tells the preload (one line on its stdin). A preload that is gone is not an error here.
fn send(control: Control) {
    if let Some(pipe) = lock(&CONTROL).as_mut() {
        let _ = writeln!(pipe, "{}", control.line()).and_then(|()| pipe.flush());
    }
}

/// A preset button or the pause button was pressed.
fn control(what: Control) {
    match what {
        Control::Limit(p) => LOAD.store(p, Ordering::Relaxed),
        Control::Pause => PAUSED.store(true, Ordering::Relaxed),
        Control::Go => PAUSED.store(false, Ordering::Relaxed),
    }
    send(what);
}

fn progress() -> Progress {
    lock(&PROGRESS).clone()
}

/// `<done> of <total>` at the start of `text`.
fn count_of(text: &str) -> Option<(u64, u64)> {
    let (done, rest) = text.split_once(" of ")?;
    let total: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((done.trim().parse().ok()?, total.parse().ok()?))
}

/// The number right before `word` in `line`.
fn number_before(line: &str, word: &str) -> Option<u64> {
    let before = &line[..line.find(word)?];
    let digits: String = before.trim_end().chars().rev().take_while(char::is_ascii_digit).collect();
    digits.chars().rev().collect::<String>().parse().ok()
}

/// The number `line` starts with.
fn leading_number(line: &str) -> Option<u64> {
    line.split(' ').next()?.parse().ok()
}

/// The preload is at `step` with `done` of `total`.
fn at(step: usize, done: u64, total: u64, p: &mut Progress) {
    let now = Instant::now();
    if p.step != step {
        p.pace = [None; 2];
        p.step_since = Some(now);
        p.changed = Some(now);
        p.activity = if step == 2 { Activity::Building } else { Activity::None };
    }
    if done > 0 {
        match p.pace {
            [None, _] => p.pace = [Some((now, done)); 2],
            [_, Some((when, _))] if now.duration_since(when) >= PACE_OVER => p.pace = [p.pace[1], Some((now, done))],
            _ => {}
        }
    }
    if (p.done, p.total) != (done, total) {
        p.changed = Some(now);
    }
    (p.step, p.done, p.total) = (step, done, total);
}

/// The steps other work than the preload's may name.
const LABELS: [&str; 2] = ["native.step.programs", "preload.step.build"];
const STEP: &str = "step ";
/// Its last line, and the one that says why it stopped.
pub(crate) const STEPS_DONE: &str = "steps done";
pub(crate) const FAILED: &str = "failed: ";
/// Why the work shown last stopped, as it said itself.
static WHY: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn why() -> Option<String> {
    lock(&WHY).clone()
}

/// The line that says how far other work than the preload's is: step `step` of `steps`, called `label` (one of [`LABELS`]), `done` of `total` by
/// what it costs, and the pipelines made of those there are, where it makes some.
pub(crate) fn step_line(step: usize, steps: usize, label: &str, (done, total): (u64, u64), pipelines: Option<(u64, u64)>) -> String {
    let counted = pipelines.map_or(String::new(), |(made, of)| format!(" {made} {of}"));
    format!("{STEP}{step} {steps} {label} {done} {total}{counted}")
}

fn read_step(text: &str, p: &mut Progress) -> Option<()> {
    let words: Vec<&str> = text.split(' ').collect();
    let (&[step, steps, label, done, total], rest) = words.split_first_chunk::<5>()?;
    let label = LABELS.into_iter().find(|l| *l == label)?;
    let (step, steps, done, total) = (step.parse().ok()?, steps.parse().ok()?, done.parse().ok()?, total.parse().ok()?);
    let pipelines = match rest {
        [made, of] => Some((made.parse().ok()?, of.parse().ok()?)),
        _ => None,
    };
    at(step, done, total, p);
    p.activity = if pipelines.is_some() && total > 0 { Activity::Building } else { Activity::None };
    p.named = Some(Named { steps, label, pipelines });
    Some(())
}

/// What a line the preload printed says of its progress (`preload.rs` `run`, `Progress::line`
/// and `make_pipelines`); any other line changes nothing.
fn note(line: &str, p: &mut Progress) {
    let line = line.trim_end();
    if let Some(step) = line.strip_prefix(STEP) {
        let _ = read_step(step, p);
    } else if let Some(why) = line.strip_prefix(FAILED) {
        *lock(&WHY) = Some(why.to_owned());
    } else if line == STEPS_DONE {
        p.finished = true;
    } else if line.starts_with(SCOPE_LINE) {
        // Step 1 begins; its total comes with its first count.
        if p.step == 0 {
            at(1, 0, 0, p);
        }
    } else if let Some((done, total)) = line.strip_prefix(TRANSLATING).and_then(count_of) {
        at(1, done, total, p);
    } else if line.contains(TRANSLATED) {
        // The end of step 1: `<total> shaders translated in <s> s (<n> do not translate)`.
        let total = leading_number(line).unwrap_or(p.total);
        at(1, total, total, p);
    } else if line.contains(LISTED) {
        // `... ; <n> to make, <jobs> processes`: step 2 and its total.
        at(2, 0, number_before(line, " to make").unwrap_or(0), p);
    } else if let Some((done, total)) = line.strip_prefix(MAKING).and_then(count_of) {
        at(2, done, total, p);
    } else if line.starts_with(DONE_LINE) {
        p.finished = true;
    }
}

/// Where the preload stands now, as the record `DARNER_PRELOAD_RESUME` keeps (`preload_resume`).
pub(crate) fn partial() -> crate::preload_resume::Partial {
    let p = progress();
    crate::preload_resume::Partial { step: p.step as u8, done: p.done, total: p.total, finished: p.finished }
}

/// What the window says of an earlier preload that stopped: "resuming: 63,000 pipelines were left".
pub(crate) fn set_resume(left: Option<crate::preload_resume::Left>) {
    let text = match left {
        Some(l) => tr_format(if l.files { "preload.resume_shaders" } else { "preload.resume_pipelines" }, &[&grouped(l.count)]),
        None => tr("preload.resume").to_owned(),
    };
    *lock(&RESUME) = text;
}

/// `n` with a comma every three digits.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "about 32 min left" from the step's recent pace, once there is enough of it to go by.
fn time_left(p: &Progress, now: Instant) -> Option<String> {
    let (when, was) = p.pace[0]?;
    let secs = now.duration_since(when).as_secs_f64();
    if secs < PACE_AFTER || p.done <= was || p.total <= p.done || p.done.saturating_mul(PACE_SHARE) < p.total {
        return None;
    }
    let left = secs * (p.total - p.done) as f64 / (p.done - was) as f64;
    Some(if left < 90.0 {
        tr("preload.progress.minute_left").to_owned()
    } else {
        tr_format("preload.progress.minutes_left", &[&format!("{:.0}", left / 60.0)])
    })
}

/// "7:05" or "1:02:09".
fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// The line naming what the preload is doing, for the window; `None` when it has nothing to
/// say. After [`STILL_AFTER`] without a new count of pipelines one in the making is said to
/// be slow, not stuck.
fn activity_line(p: &Progress, now: Instant) -> Option<String> {
    match p.activity {
        Activity::None => None,
        Activity::Building => Some(match p.changed.map(|c| now.duration_since(c)).filter(|q| *q >= STILL_AFTER) {
            Some(quiet) => tr_format("preload.activity.still_working", &[&quiet.as_secs()]),
            None => tr("preload.activity.building").to_owned(),
        }),
    }
}

/// The lines of the window for `p`: the step with the time in it, the count under the bar,
/// and what it is doing.
fn lines(p: &Progress, now: Instant) -> (String, String, String) {
    if p.finished && p.named.is_some() {
        return (tr("preload.done").to_owned(), "100 %".to_owned(), String::new());
    }
    if p.finished {
        // Made: the step line says so, and nothing is going on any more.
        let count = if p.total > 0 { tr_format("preload.progress.count", &[&grouped(p.total), &grouped(p.total), &tr(if p.step == 1 { "preload.progress.shaders" } else { "preload.progress.pipelines" }), &100]) } else { String::new() };
        return (tr("preload.done").to_owned(), count, String::new());
    }
    let activity = activity_line(p, now).unwrap_or_default();
    if p.step == 0 {
        return (tr("preload.progress.starting").to_owned(), tr("preload.progress.reading_cache").to_owned(), activity);
    }
    let (steps, label) = p.named.map_or_else(|| (STEPS.len(), STEPS[p.step - 1]), |n| (n.steps, n.label));
    let mut step = tr_format("preload.progress.step", &[&p.step, &steps, &tr(label)]);
    if let Some(began) = p.step_since {
        step = tr_format("preload.progress.step_time", &[&step, &clock(now.duration_since(began).as_secs())]);
    }
    if p.total == 0 {
        return (step, tr("preload.progress.counting").to_owned(), activity);
    }
    let what = if p.step == 1 { "preload.progress.shaders" } else { "preload.progress.pipelines" };
    let part = p.done.min(p.total) * 100 / p.total;
    let mut count = match p.named {
        None => tr_format("preload.progress.count", &[&grouped(p.done), &grouped(p.total), &tr(what), &part]),
        Some(Named { pipelines: Some((made, of)), .. }) => {
            tr_format("preload.progress.count", &[&grouped(made), &grouped(of), &tr("preload.progress.pipelines"), &part])
        }
        Some(_) => format!("{part} %"),
    };
    if let Some(left) = time_left(p, now) {
        count.push_str("  ");
        count.push_str(&left);
    }
    (step, count, activity)
}

/// `seconds` since 1970 as `YYYYMMDD-HHMMSS` (UTC), for a log's name.
fn stamp(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // (Howard Hinnant's civil-from-days.)
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}-{:02}{:02}{:02}", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// The log file prefix; the five newest of them are kept.
const LOG_PREFIX: &str = "darner-preload-";

/// Where this preload's log goes: `<logs>\darner-preload-<time>-<pid>.log`, the five newest
/// of those kept. `None` when the folder cannot be made (the lines then go to the console only).
fn log_path_in(logs: &Path, now: u64, pid: u32) -> Option<PathBuf> {
    std::fs::create_dir_all(logs).ok()?;
    let mut old: Vec<_> = std::fs::read_dir(logs)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name().to_str().is_some_and(|n| n.starts_with(LOG_PREFIX) && n.ends_with(".log"))
                && e.file_type().is_ok_and(|t| t.is_file())
        })
        .map(|e| (e.file_name(), e.path()))
        .collect();
    // The stamp in the name sorts by time.
    old.sort();
    for (_, gone) in old.iter().rev().skip(4) {
        let _ = std::fs::remove_file(gone);
    }
    Some(logs.join(format!("{LOG_PREFIX}{}-{pid}.log", stamp(now))))
}

/// The log of this preload in the Darner folder's `logs` (`darner_core::folders::home`).
fn log_path() -> Option<PathBuf> {
    let logs = darner_core::folders::home()?.join("logs");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    log_path_in(&logs, now, std::process::id())
}

/// Reads `from` line by line: each line goes to `echo` (the console and the progress), and
/// to the log file. The preload logs to its stderr only, so both streams go to the file.
fn read_lines(from: impl std::io::Read, file: Option<&Mutex<std::fs::File>>, mut echo: impl FnMut(&str)) {
    for line in BufReader::new(from).lines().map_while(Result::ok) {
        echo(&line);
        if let Some(file) = file {
            let _ = writeln!(darner_core::masked::Masked::new(&mut *lock(file)), "{line}");
        }
    }
}

/// Runs `darner preload <exe> <scope> --record` with `program` and shows its window until it
/// ends or the player chooses. Without a window (none could be made) it runs to its end.
pub(crate) fn run(program: &Path, exe: &Path, scope: &str) -> Outcome {
    let mut command = Command::new(program);
    command.arg("preload").arg(exe).arg(scope).arg("--record");
    show(command, &PRELOAD)
}

/// The same for any process that prints the preload's lines or [`step_line`]s.
pub(crate) fn show(mut command: Command, look: &'static Look) -> Outcome {
    *lock(&LOOK) = look;
    *lock(&WHY) = None;
    *lock(&PROGRESS) = Progress::NEW;
    ENDED.store(false, Ordering::Relaxed);
    CHOICE.store(0, Ordering::Relaxed);
    HOVER.store(0, Ordering::Relaxed);
    START_WHEN_DONE.store(true, Ordering::Relaxed);
    let controls = look.controls && preload_gate::enabled();
    LOAD.store(preload_gate::start_percent(), Ordering::Relaxed);
    PAUSED.store(false, Ordering::Relaxed);
    let log = log_path();
    *lock(&LOG_PATH) = log.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    // The window's buttons write their lines here; without the controls the preload reads nothing.
    command.stdin(if controls { Stdio::piped() } else { Stdio::null() });
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Console::GetConsoleWindow;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // Translating the shaders takes every core in the preload itself (its children, which
        // make the pipelines, run at idle priority): the player's other programs go first.
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
        command.creation_flags(BELOW_NORMAL_PRIORITY_CLASS);
        // Without a console of ours the preload would open one of its own: its lines are
        // shown here, so it gets none. With one it shares ours (Ctrl+C ends both).
        // SAFETY: a plain query.
        if unsafe { GetConsoleWindow() }.is_null() {
            command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
    }
    let child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return Outcome::Finished(Err(e)),
    };
    *lock(&CONTROL) = child.stdin.take();
    let file = log
        .as_ref()
        .and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok())
        .map(|f| std::sync::Arc::new(Mutex::new(f)));
    let err_file = file.clone();
    // `writeln!`, not `println!`: a console that is gone must not end the start.
    let reader = child.stdout.take().map(|out| {
        std::thread::spawn(move || {
            read_lines(out, file.as_deref(), |line| {
                let _ = writeln!(std::io::stdout(), "{line}");
                note(line, &mut lock(&PROGRESS));
            });
            ENDED.store(true, Ordering::Relaxed);
        })
    });
    let err_reader = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            read_lines(err, err_file.as_deref(), |line| {
                let _ = writeln!(std::io::stderr(), "{line}");
            });
        })
    });
    window::show();
    let choice = CHOICE.load(Ordering::Relaxed);
    // Stopping the child closes stdout and sets ENDED too. Keep the state at the decision.
    let ended = ENDED.load(Ordering::Relaxed);
    if choice != 0 && !ended {
        // The preload makes pipelines in processes of its own: all of them go.
        let _ = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    *lock(&CONTROL) = None;
    let status = child.wait();
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    if let Some(reader) = err_reader {
        let _ = reader.join();
    }
    if let Some(log) = &log {
        let _ = writeln!(std::io::stdout(), "{}", tr_format("preload.log", &[&log.display()]));
    }
    match resolve(choice, ended) {
        Resolved::PlayNow => Outcome::PlayNow,
        Resolved::Quit => Outcome::Quit,
        Resolved::Finished => Outcome::Finished(status),
    }
}

mod window {
    use super::{CHOICE, ENDED, HOVER, LOAD, Ordering, PAUSED, Progress, START_WHEN_DONE, control, lines, look, preload_gate, progress, stays_open};
    use crate::preload_gate::Control;
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE as SIZE_T, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateRoundRectRgn, CreateSolidBrush,
        DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, GetDC, GetStockObject, GetTextExtentPoint32W, HDC,
        InvalidateRect, LineTo, MoveToEx, PAINTSTRUCT, ReleaseDC, RoundRect, SRCCOPY, SelectClipRgn, SelectObject,
        SetBkMode, SetTextCharacterExtra, SetTextColor,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRect, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, GetSystemMetrics, IDC_ARROW, KillTimer, LoadCursorW, LoadIconW, MSG, PostQuitMessage, RegisterClassExW,
        SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SetForegroundWindow, SetTimer, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY,
        WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_MINIMIZEBOX,
        WS_SYSMENU,
    };

    /// The client area at 96 dots an inch.
    const SIZE: (i32, i32) = (600, 306);
    const MARGIN: i32 = 26;
    /// The row of the buttons (at 96 dots an inch): top and bottom. Play now and Quit sit at its
    /// right, the "start the game when done" box at its left, all on one vertical centre.
    const ROW: [i32; 2] = [226, 262];
    /// The box's side, and the room left and right of a button's label.
    const BOX: i32 = 20;
    const PAD: i32 = 22;
    /// The gap between the buttons, and between the box's row and the first button.
    const GAP: i32 = 12;
    /// The font size and letter spacing of the two big buttons' labels ([`pill`]).
    const BIG: i32 = 14;

    /// The width of `what` as [`text`] draws it, at 96 dots an inch.
    fn label_width(what: &str, size: i32, bold: bool, spacing: i32) -> i32 {
        // SAFETY: a screen DC taken and given back here; the font is selected out and deleted.
        unsafe {
            let dc = GetDC(std::ptr::null_mut());
            let font = CreateFontW(-scaled(size), 0, 0, 0, if bold { 700 } else { 400 }, 0, 0, 0, 1, 0, 0, 5, 0, face().as_ptr());
            let old = SelectObject(dc, font);
            SetTextCharacterExtra(dc, scaled(spacing));
            let w = wide(what);
            let mut extent = SIZE_T { cx: 0, cy: 0 };
            GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32 - 1, &mut extent);
            SelectObject(dc, old);
            DeleteObject(font);
            ReleaseDC(std::ptr::null_mut(), dc);
            extent.cx * 96 / dpi()
        }
    }

    /// Play now's and Quit's places (96 dpi; left, top, right, bottom), each as wide as its label
    /// and [`PAD`] either side, right-aligned. Lowered by the controls' height when they show.
    fn buttons() -> ([i32; 4], [i32; 4]) {
        let wide_of = |key: &str| label_width(&super::tr(key).to_uppercase(), BIG, true, 1) + 2 * PAD;
        let play_w = wide_of(look().play);
        let quit_w = wide_of("preload.quit");
        let right = SIZE.0 - MARGIN;
        let play = [right - play_w, ROW[0] + extra(), right, ROW[1] + extra()];
        let quit = [play[0] - GAP - quit_w, play[1], play[0] - GAP, play[3]];
        (play, quit)
    }

    /// The "start the game when the preload is done" box and the row it can be clicked in (up to
    /// the Quit button), vertically centred on the buttons' row.
    fn check_places() -> ([i32; 4], [i32; 4]) {
        let (_, quit) = buttons();
        let mid = (quit[1] + quit[3]) / 2;
        let boxed = [MARGIN, mid - BOX / 2, MARGIN + BOX, mid + BOX / 2];
        (boxed, [MARGIN, quit[1], quit[0] - GAP, quit[3]])
    }
    /// With the controls (off with `DARNER_PRELOAD_CONTROLS=0`) the window is this much taller: a line
    /// with the load and a row of buttons above Play now and Quit.
    const CONTROLS_HEIGHT: i32 = 52;
    /// The load presets in percent, left to right (the last is "no limit").
    const PRESETS: [usize; 4] = [10, 50, 80, 100];
    /// The pause button, at the right of the preset row.
    const PAUSE: [i32; 4] = [SIZE.0 - MARGIN - 120, 246, SIZE.0 - MARGIN, 270];
    /// Preset `i`'s button.
    fn preset(i: usize) -> [i32; 4] {
        let left = MARGIN + 64 * i as i32;
        [left, 246, left + 56, 270]
    }
    /// What is added to the window's height and to the two buttons' place.
    fn extra() -> i32 {
        if look().controls && preload_gate::enabled() { CONTROLS_HEIGHT } else { 0 }
    }
    const DT_LEFT: u32 = 0x0;
    const DT_CENTER: u32 = 0x1;
    const DT_RIGHT: u32 = 0x2;
    const DT_VCENTER: u32 = 0x4;
    const DT_SINGLELINE: u32 = 0x20;
    const DT_NOPREFIX: u32 = 0x800;
    const DT_PATH_ELLIPSIS: u32 = 0x4000;
    const DT_END_ELLIPSIS: u32 = 0x8000;

    /// A colour (sRGB, 0 to 255 each), as in the settings menu (`darner-gpu` `overlay/dfont.rs`).
    type Rgb = (u8, u8, u8);

    /// The colours of the window. Dark is the F10 settings menu's, copied from
    /// `overlay/dfont.rs` `theme` (that module is private to `darner-gpu`): keep the two in
    /// step. Light keeps its two accents and turns the ground and the text round; it follows the
    /// system's app theme (`darner_hle::modules::theme`, as the game window's title bar does).
    #[derive(Clone, Copy)]
    pub(super) struct Theme {
        /// The box's background, its border, and the bar behind the row picked.
        pub(super) bg: Rgb,
        pub(super) border: Rgb,
        pub(super) row_hi: Rgb,
        /// The two accents: the bar on top runs from one to the other.
        pub(super) pink: Rgb,
        pub(super) cyan: Rgb,
        /// On and live; notes.
        pub(super) mint: Rgb,
        pub(super) amber: Rgb,
        /// Text, a label beside a value, and what matters less.
        pub(super) text: Rgb,
        pub(super) label: Rgb,
        pub(super) muted: Rgb,
        /// Text and tick on the accents' gradient.
        pub(super) on_accent: Rgb,
        /// What a hovered accent is mixed towards.
        pub(super) lift: Rgb,
    }

    pub(super) const DARK: Theme = Theme {
        bg: (17, 13, 28),
        border: (58, 43, 82),
        row_hi: (35, 26, 56),
        pink: (255, 79, 163),
        cyan: (92, 235, 255),
        mint: (92, 255, 184),
        amber: (255, 184, 92),
        text: (232, 226, 244),
        label: (198, 190, 218),
        muted: (146, 136, 172),
        on_accent: (17, 13, 28),
        lift: (232, 226, 244),
    };

    pub(super) const LIGHT: Theme = Theme {
        bg: (250, 247, 253),
        border: (190, 178, 214),
        row_hi: (232, 225, 245),
        pink: (255, 79, 163),
        cyan: (92, 235, 255),
        mint: (0, 112, 70),
        amber: (146, 80, 0),
        text: (28, 21, 46),
        label: (62, 52, 90),
        muted: (96, 85, 126),
        on_accent: (17, 13, 28),
        lift: (255, 255, 255),
    };

    /// Whether the window is drawn dark; set from the system's theme when it is made and when
    /// the system changes it.
    static DARK_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

    /// The colours now.
    fn theme() -> &'static Theme {
        if DARK_NOW.load(Ordering::Relaxed) { &DARK } else { &LIGHT }
    }

    /// Takes the system's theme: the colours, and the title bar's.
    ///
    /// # Safety
    /// `hwnd` is the window's.
    unsafe fn follow_system(hwnd: HWND) {
        let dark = darner_hle::modules::theme::system_is_dark();
        DARK_NOW.store(dark, Ordering::Relaxed);
        // SAFETY: the caller's window.
        unsafe { darner_hle::modules::theme::set_title_dark(hwnd, dark) };
    }

    /// The settings menu's face (`overlay/dfont.rs` `UI`); GDI takes another where it is missing.
    const FACE: &str = "Bahnschrift";
    const FACE_CJK: &str = "Microsoft YaHei UI";

    /// `a` towards `b` by `t` (0 to 1).
    fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
        let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
        (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
    }
    /// GDI's COLORREF.
    fn col((r, g, b): Rgb) -> u32 {
        u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16
    }

    /// The face's name, as a wide string.
    fn face() -> Vec<u16> {
        wide(if darner_core::i18n::language().starts_with("zh") { FACE_CJK } else { FACE })
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn dpi() -> i32 {
        // SAFETY: a plain query.
        (unsafe { GetDpiForSystem() } as i32).max(96)
    }

    fn scaled(v: i32) -> i32 {
        v * dpi() / 96
    }

    fn rect(at: [i32; 4]) -> RECT {
        RECT { left: scaled(at[0]), top: scaled(at[1]), right: scaled(at[2]), bottom: scaled(at[3]) }
    }

    /// The button at a point of the client area (pixels): 1 play now, 2 quit, 3 to 6 the load
    /// presets, 7 pause or resume, 8 the "start the game when done" box, 0 none.
    fn button_at(x: i32, y: i32) -> u8 {
        let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        let (play, quit) = buttons();
        if inside(rect(play)) {
            1
        } else if inside(rect(quit)) {
            2
        } else if look().check && inside(rect(check_places().1)) {
            8
        } else if extra() > 0 {
            if let Some(i) = (0..PRESETS.len()).find(|&i| inside(rect(preset(i)))) {
                3 + i as u8
            } else if inside(rect(PAUSE)) {
                7
            } else {
                0
            }
        } else {
            0
        }
    }

    /// A load preset or the pause button was pressed.
    fn pressed_control(button: u8) {
        match button {
            3..=6 => control(Control::Limit(PRESETS[button as usize - 3])),
            _ if PAUSED.load(Ordering::Relaxed) => control(Control::Go),
            _ => control(Control::Pause),
        }
    }

    /// # Safety
    /// `dc` is a device context to draw into.
    unsafe fn fill(dc: HDC, r: &RECT, colour: Rgb) {
        // SAFETY: `dc` is valid for the call (the function's contract); the brush is made here, used by FillRect
        // while alive, and deleted before returning, so no handle leaks or outlives its use. `r` is a live reference.
        unsafe {
            let brush = CreateSolidBrush(col(colour));
            FillRect(dc, r, brush);
            DeleteObject(brush);
        }
    }

    /// `r` from `a` at its left to `b` at its right (a column at a time).
    ///
    /// # Safety
    /// `dc` is a device context to draw into.
    unsafe fn gradient(dc: HDC, r: &RECT, a: Rgb, b: Rgb) {
        let w = (r.right - r.left).max(1);
        for x in 0..w {
            let t = if w > 1 { x as f32 / (w - 1) as f32 } else { 0.0 };
            // SAFETY: as the function's.
            unsafe { fill(dc, &RECT { left: r.left + x, right: r.left + x + 1, ..*r }, mix(a, b, t)) };
        }
    }

    /// `draw` with its drawing cut to `r` with round ends (a radius of half its height is a pill).
    ///
    /// # Safety
    /// `dc` is a device context to draw into.
    unsafe fn rounded(dc: HDC, r: &RECT, radius: i32, draw: impl FnOnce()) {
        // SAFETY: the region is made, selected and deleted here; `dc` is the caller's.
        unsafe {
            let region = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, radius * 2, radius * 2);
            SelectClipRgn(dc, region);
            draw();
            SelectClipRgn(dc, std::ptr::null_mut());
            DeleteObject(region);
        }
    }

    /// A rounded outline `width` thick, filled with `ground` when given.
    ///
    /// # Safety
    /// `dc` is a device context to draw into.
    unsafe fn outline(dc: HDC, r: &RECT, radius: i32, colour: Rgb, width: i32, ground: Option<Rgb>) {
        // SAFETY: the pen and brush are made here, selected out again and deleted; `dc` is the caller's.
        unsafe {
            const NULL_BRUSH: i32 = 5;
            let pen = CreatePen(0, width.max(1), col(colour));
            let brush = ground.map(|g| CreateSolidBrush(col(g)));
            let old_pen = SelectObject(dc, pen);
            let old_brush = SelectObject(dc, brush.unwrap_or_else(|| GetStockObject(NULL_BRUSH)));
            RoundRect(dc, r.left, r.top, r.right, r.bottom, radius * 2, radius * 2);
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            DeleteObject(pen);
            if let Some(brush) = brush {
                DeleteObject(brush);
            }
        }
    }

    /// A pill with a label, as the menu's buttons: pink to cyan with dark text when `on` (the
    /// menu's picked button), an outline in `ink` otherwise. `hot`: under the pointer.
    ///
    /// # Safety
    /// `dc` is a device context to draw into.
    unsafe fn pill(dc: HDC, at: [i32; 4], label: &str, on: bool, hot: bool, ink: Rgb, size: i32) {
        // SAFETY: only the drawing helpers above, on the caller's `dc`.
        unsafe {
            let r = rect(at);
            let radius = (r.bottom - r.top) / 2;
            let upper = label.to_uppercase();
            if on {
                let lift = if hot { 0.22 } else { 0.0 };
                let (a, b) = (mix(theme().pink, theme().lift, lift), mix(theme().cyan, theme().lift, lift));
                rounded(dc, &r, radius, || gradient(dc, &r, a, b));
                text(dc, &upper, at, size, true, theme().on_accent, DT_CENTER | DT_VCENTER, 1);
            } else {
                outline(dc, &r, radius, if hot { theme().text } else { ink }, scaled(2), hot.then_some(theme().row_hi));
                text(dc, &upper, at, size, true, if hot { theme().text } else { ink }, DT_CENTER | DT_VCENTER, 1);
            }
        }
    }

    /// The "start the game when the preload is done" box and its label.
    ///
    /// # Safety
    /// `dc` is a device context to draw into.
    unsafe fn check(dc: HDC, on: bool, hot: bool) {
        // SAFETY: GDI calls on the caller's `dc` with pens, brushes and regions made and freed here.
        unsafe {
            let (box_at, row) = check_places();
            let r = rect(box_at);
            let radius = scaled(5);
            if on {
                rounded(dc, &r, radius, || gradient(dc, &r, theme().pink, theme().cyan));
                // The tick, in the ground's colour.
                let pen = CreatePen(0, scaled(2).max(2), col(theme().on_accent));
                let old = SelectObject(dc, pen);
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let at = |fx: i32, fy: i32| (r.left + w * fx / 100, r.top + h * fy / 100);
                let (x0, y0) = at(24, 52);
                let (x1, y1) = at(43, 70);
                let (x2, y2) = at(76, 32);
                MoveToEx(dc, x0, y0, std::ptr::null_mut());
                LineTo(dc, x1, y1);
                LineTo(dc, x2, y2);
                SelectObject(dc, old);
                DeleteObject(pen);
            } else {
                outline(dc, &r, radius, if hot { theme().pink } else { theme().label }, 2, Some(if hot { theme().row_hi } else { theme().bg }));
            }
            let label = [box_at[2] + 10, row[1], row[2], row[3]];
            text(dc, super::tr("preload.start_when_done"), label, 13, false, if hot || on { theme().text } else { theme().label }, DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS, 0);
        }
    }

    /// # Safety
    /// `dc` is a device context to draw into.
    #[allow(clippy::too_many_arguments)]
    unsafe fn text(dc: HDC, what: &str, at: [i32; 4], size: i32, bold: bool, colour: Rgb, format: u32, spacing: i32) {
        // SAFETY: `dc` is valid (the function's contract). `face` (NUL-terminated by `wide`) and `w` (the same)
        // outlive the CreateFontW and DrawTextW calls that read them; length -1 tells DrawTextW to stop at the NUL.
        // `r` is a local RECT, writable for DrawTextW. The font is selected out (`old` restored) before DeleteObject,
        // and the text colour and character extra are reset or left only on the caller's `dc`.
        unsafe {
            let face = face();
            let font = CreateFontW(-scaled(size), 0, 0, 0, if bold { 700 } else { 400 }, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
            let old = SelectObject(dc, font);
            SetTextColor(dc, col(colour));
            SetTextCharacterExtra(dc, scaled(spacing));
            let mut r = rect(at);
            let w = wide(what);
            DrawTextW(dc, w.as_ptr(), -1, &mut r, format | DT_SINGLELINE | DT_NOPREFIX);
            SetTextCharacterExtra(dc, 0);
            SelectObject(dc, old);
            DeleteObject(font);
        }
    }

    /// What the window shows: everything [`paint`] reads, so a test can draw any state.
    pub(super) struct View {
        pub(super) progress: Progress,
        pub(super) log: String,
        pub(super) resume: String,
        /// The button under the pointer ([`button_at`]).
        pub(super) hover: u8,
        pub(super) load: usize,
        pub(super) paused: bool,
        pub(super) start_when_done: bool,
        pub(super) now: Instant,
    }

    impl View {
        fn current() -> View {
            View {
                progress: progress(),
                log: super::lock(&super::LOG_PATH).clone(),
                resume: super::lock(&super::RESUME).clone(),
                hover: HOVER.load(Ordering::Relaxed),
                load: LOAD.load(Ordering::Relaxed),
                paused: PAUSED.load(Ordering::Relaxed),
                start_when_done: START_WHEN_DONE.load(Ordering::Relaxed),
                now: Instant::now(),
            }
        }
    }

    /// # Safety
    /// `dc` is a device context the size of the client area.
    pub(super) unsafe fn paint(dc: HDC, client: &RECT, v: &View) {
        let p = &v.progress;
        let (mut step, count, activity) = lines(p, v.now);
        if !v.resume.is_empty() {
            step = format!("{step}  -  {}", v.resume);
        }
        let hover = v.hover;
        // SAFETY: `dc` is valid and the size of `client` (the function's contract), so drawing at `client`'s
        // coordinates stays inside it. The frame brush is made and deleted here; `client` and every RECT passed on
        // are live references; the helpers are called with that same `dc`, as their contracts need. The closures only
        // call helpers on the same `dc` and borrow locals that outlive each `rounded` call.
        unsafe {
            // The menu's ground: dark, a little more violet to the right, a frame, the gradient on top.
            gradient(dc, client, theme().bg, theme().row_hi);
            let frame = CreateSolidBrush(col(theme().border));
            FrameRect(dc, client, frame);
            DeleteObject(frame);
            gradient(dc, &RECT { left: 0, top: 0, right: client.right, bottom: scaled(4) }, theme().pink, theme().cyan);
            SetBkMode(dc, 1);
            let right = SIZE.0 - MARGIN;
            // The header, small caps style: capitals, spaced.
            text(dc, &super::tr(look().title).to_uppercase(), [MARGIN, 18, right, 50], 21, true, theme().text, DT_LEFT | DT_VCENTER, 2);
            text(dc, crate::header::build_name(), [MARGIN, 30, right, 50], 13, false, theme().muted, DT_RIGHT, 0);
            gradient(dc, &rect([MARGIN, 54, right, 55]), theme().pink, theme().cyan);
            let step_colour = if p.finished { theme().mint } else { theme().label };
            text(dc, &step, [MARGIN, 62, right, 84], 15, false, step_colour, DT_LEFT | DT_END_ELLIPSIS, 0);
            // The bar: a rounded track, filled pink to cyan.
            let bar = rect([MARGIN, 94, right, 108]);
            let radius = (bar.bottom - bar.top) / 2;
            rounded(dc, &bar, radius, || fill(dc, &bar, theme().row_hi));
            let full = p.finished && p.total > 0;
            let width = if p.total > 0 && !full { i64::from(bar.right - bar.left) * p.done.min(p.total) as i64 / p.total as i64 } else { 0 };
            let width = if full { bar.right - bar.left } else { width as i32 };
            if width > 0 {
                let part = RECT { right: bar.left + width, ..bar };
                rounded(dc, &part, radius, || gradient(dc, &part, theme().pink, theme().cyan));
            }
            outline(dc, &bar, radius, theme().border, 1, None);
            text(dc, &count, [MARGIN, 116, right, 138], 15, false, theme().text, DT_LEFT, 0);
            text(dc, &activity, [MARGIN, 140, right, 160], 13, false, theme().amber, DT_LEFT, 0);
            text(dc, super::tr(look().about), [MARGIN, 172, right, 192], 13, false, theme().muted, DT_LEFT, 0);
            text(dc, super::tr(look().play_about), [MARGIN, 192, right, 212], 13, false, theme().muted, DT_LEFT, 0);
            if look().check {
                check(dc, v.start_when_done, hover == 8);
            }
            if !v.log.is_empty() {
                let shown = super::tr_format("preload.log", &[&v.log]);
                text(dc, &shown, [MARGIN, 276 + extra(), right, 296 + extra()], 11, false, theme().muted, DT_LEFT | DT_PATH_ELLIPSIS, 0);
            }
            if extra() > 0 {
                let (load, paused) = (v.load, v.paused);
                let now = if paused {
                    super::tr_format("preload.load_paused", &[&load])
                } else if load >= 100 {
                    super::tr("preload.load_max").to_string()
                } else {
                    super::tr_format("preload.load_now", &[&load])
                };
                text(dc, &now, [MARGIN, 218, right, 240], 13, false, theme().label, DT_LEFT, 0);
                for (i, p) in PRESETS.iter().enumerate() {
                    let label = if *p >= 100 { super::tr("preload.load_max_button").to_string() } else { format!("{p} %") };
                    pill(dc, preset(i), &label, load == *p, hover as usize == 3 + i, theme().label, 12);
                }
                let label = super::tr(if paused { "preload.resume_button" } else { "preload.pause" });
                pill(dc, PAUSE, label, paused, hover == 7, theme().label, 12);
            }
            let (play, quit) = buttons();
            pill(dc, play, super::tr(look().play), true, hover == 1, theme().on_accent, BIG);
            pill(dc, quit, super::tr("preload.quit"), false, hover == 2, theme().text, BIG);
        }
    }

    unsafe extern "system" fn proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let point = || ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16 & 0xFFFF) as i16 as i32);
        // SAFETY: the system calls this window procedure on the thread that made the window, with the `hwnd` of
        // that window, which stays valid for the whole call (DestroyWindow's WM_DESTROY comes through here before it
        // goes). `ps` and `client` are zeroed locals (plain C structs, valid all-zero) that BeginPaint and
        // GetClientRect fill and that outlive their uses; BeginPaint and EndPaint are paired in WM_PAINT. The memory
        // DC and bitmap are made from `dc`, the bitmap is selected out again before being deleted, and `mem` is the
        // client's size, as `paint` requires. Nothing else holds a pointer past its call; null RECT for
        // InvalidateRect means the whole client area. Unhandled messages go to DefWindowProcW with the original arguments.
        unsafe {
            match message {
                WM_ERASEBKGND => return 1,
                WM_PAINT => {
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut client);
                    // Drawn off screen and copied over, so nothing flickers.
                    let mem = CreateCompatibleDC(dc);
                    let bitmap = CreateCompatibleBitmap(dc, client.right, client.bottom);
                    let old = SelectObject(mem, bitmap);
                    paint(mem, &client, &View::current());
                    BitBlt(dc, 0, 0, client.right, client.bottom, mem, 0, 0, SRCCOPY);
                    SelectObject(mem, old);
                    DeleteObject(bitmap);
                    DeleteDC(mem);
                    EndPaint(hwnd, &ps);
                    return 0;
                }
                WM_TIMER => {
                    if ENDED.load(Ordering::Relaxed) && !stays_open(true, progress().finished, START_WHEN_DONE.load(Ordering::Relaxed)) {
                        DestroyWindow(hwnd);
                    } else {
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    return 0;
                }
                WM_MOUSEMOVE => {
                    let (x, y) = point();
                    let over = button_at(x, y);
                    if HOVER.swap(over, Ordering::Relaxed) != over {
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    return 0;
                }
                WM_LBUTTONUP => {
                    let (x, y) = point();
                    let pressed = button_at(x, y);
                    if pressed == 8 {
                        // The box: the window stays.
                        START_WHEN_DONE.fetch_xor(true, Ordering::Relaxed);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    } else if pressed >= 3 {
                        // A load preset or pause: the window stays.
                        pressed_control(pressed);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    } else if pressed != 0 {
                        CHOICE.store(pressed, Ordering::Relaxed);
                        DestroyWindow(hwnd);
                    }
                    return 0;
                }
                // No key plays now: the window comes to the front when it opens, and an Enter
                // meant for another window (2026-12-10: 2.3 min into 83,495 pipelines) skipped
                // the preload and left them all to the game's loading screen. Play now is a click.
                WM_SETTINGCHANGE if darner_hle::modules::theme::is_setting_change(lparam) => {
                    // The system's theme changed: take it and draw again.
                    follow_system(hwnd);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                    return 0;
                }
                WM_CLOSE => {
                    CHOICE.store(2, Ordering::Relaxed);
                    DestroyWindow(hwnd);
                    return 0;
                }
                WM_DESTROY => {
                    KillTimer(hwnd, 1);
                    PostQuitMessage(0);
                    return 0;
                }
                _ => {}
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
    }

    /// Shows the window and returns once it is gone: the preload ended, or a choice was made.
    /// Without a window it waits for the preload's end.
    pub(super) fn show() {
        // SAFETY: a window of our own class on this thread, with its message loop.
        let made = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = wide("DarnerPreload");
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(proc),
                hInstance: instance,
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                // The program's own icon (the first in its resources, `build.rs`).
                hIcon: LoadIconW(instance, std::ptr::without_provenance(1)),
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassExW(&wc);
            let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
            let mut r = RECT { left: 0, top: 0, right: scaled(SIZE.0), bottom: scaled(SIZE.1 + extra()) };
            AdjustWindowRect(&mut r, style, 0);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - w) / 2, (GetSystemMetrics(SM_CYSCREEN) - h) / 2);
            let title = wide(&format!("Darner {}", crate::header::build_name()));
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                style,
                x.max(0),
                y.max(0),
                w,
                h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                use std::io::Write;
                let _ = writeln!(
                    std::io::stdout(),
                    "(The preload's window could not be made: {}. It goes on here.)",
                    std::io::Error::last_os_error()
                );
            } else {
                follow_system(hwnd);
                SetTimer(hwnd, 1, 250, None);
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            !hwnd.is_null()
        };
        if !made {
            while !ENDED.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_decides_whether_a_finished_preload_closes_the_window() {
        // checked (the default, as before the box): the end closes the window and the game starts
        assert!(START_WHEN_DONE.load(Ordering::Relaxed));
        assert!(!stays_open(true, true, true));
        // unchecked: it stays open at 100 % until Play now or Quit
        assert!(stays_open(true, true, false));
        // still running: nothing to close, either way
        assert!(!stays_open(false, false, false));
        assert!(!stays_open(false, true, false));
        // a preload that ended without its last line (it failed) closes the window whatever the box says
        assert!(!stays_open(true, false, false));
    }

    /// WCAG relative luminance and contrast ratio of two sRGB colours.
    fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
        let lum = |(r, g, b): (u8, u8, u8)| {
            let lin = |c: u8| {
                let c = f64::from(c) / 255.0;
                if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn both_themes_read_at_wcag_aa() {
        for (name, t) in [("dark", &window::DARK), ("light", &window::LIGHT)] {
            // every text colour on both grounds it is drawn on (the page's gradient runs bg to
            // row_hi; the hovered button is row_hi)
            for (what, ink) in [("text", t.text), ("label", t.label), ("muted", t.muted), ("mint", t.mint), ("amber", t.amber)] {
                for ground in [t.bg, t.row_hi] {
                    let c = contrast(ink, ground);
                    assert!(c >= 4.5, "{name} {what} {ink:?} on {ground:?}: {c:.2}");
                }
            }
            // the buttons' label and the tick on the accents' gradient
            for accent in [t.pink, t.cyan] {
                let c = contrast(t.on_accent, accent);
                assert!(c >= 4.5, "{name} on_accent on {accent:?}: {c:.2}");
            }
        }
    }

    #[test]
    fn the_light_theme_is_light_and_keeps_the_accents() {
        let (d, l) = (&window::DARK, &window::LIGHT);
        assert_eq!((l.pink, l.cyan), (d.pink, d.cyan));
        assert!(contrast(l.bg, (255, 255, 255)) < contrast(d.bg, (255, 255, 255)));
        assert!(contrast(l.text, l.bg) > 10.0);
    }

    #[test]
    fn a_choice_and_the_end_make_the_outcome() {
        assert_eq!(resolve(0, true), Resolved::Finished);
        assert_eq!(resolve(0, false), Resolved::Finished);
        // Play now while it runs stops it; after the end it is the finished preload
        assert_eq!(resolve(1, false), Resolved::PlayNow);
        assert_eq!(resolve(1, true), Resolved::Finished);
        assert_eq!(resolve(2, false), Resolved::Quit);
        assert_eq!(resolve(2, true), Resolved::Quit);
    }

    #[test]
    fn a_finished_preload_says_done_at_100_percent() {
        let now = Instant::now();
        let p = Progress { step: 2, done: 62500, total: 62500, finished: true, activity: Activity::Building, ..Progress::NEW };
        assert_eq!(lines(&p, now), ("Done".into(), "62,500 of 62,500 pipelines  (100 %)".into(), String::new()));
    }

    fn after(lines_in: &[&str]) -> Progress {
        let mut p = Progress::NEW;
        for line in lines_in {
            note(line, &mut p);
        }
        p
    }

    #[test]
    fn other_work_says_its_own_steps() {
        let now = Instant::now();
        let p = after(&[&step_line(2, 2, "native.step.programs", (30, 120), None)]);
        assert_eq!((p.step, p.done, p.total, p.activity), (2, 30, 120, Activity::None));
        assert_eq!(lines(&p, now).1, "25 %");
        assert!(lines(&p, now).0.starts_with("Step 2 of 2: "));
        // (The bar goes by the work, the count by the pipelines.)
        let p = after(&[&step_line(1, 1, "preload.step.build", (500, 1000), Some((7000, 99000)))]);
        assert_eq!((lines(&p, now).1.as_str(), p.activity), ("7,000 of 99,000 pipelines  (50 %)", Activity::Building));
        let p = after(&["step 1 1 no.such.step 1 2", "step 1", "step 1 1 preload.step.build x 2"]);
        assert_eq!((p.step, p.named), (0, None));
        let p = after(&[&step_line(1, 1, "preload.step.build", (1, 1), None), STEPS_DONE]);
        assert_eq!(lines(&p, now), ("Done".into(), "100 %".into(), String::new()));
    }

    /// The lines as `preload.rs` prints them (`run`, `Progress::line`, `make_pipelines`).
    const SCOPE: &str = "Pipelines to preload: every listed pipeline (--all)";
    const LISTED_LINE: &str = "83559 pipelines listed, 83559 to preload (12 without a stored shader); \
         21000 made before (0123456789abcdef), 40 the same as another, 3 bad; 62500 to make, 10 processes";

    #[test]
    fn the_preloads_lines_are_read_as_steps_and_counts() {
        // the explanation and anything before the scope line: still starting
        let p = after(&["", "Preloading on 8 threads at a time (DARNER_PRELOAD_JOBS / --jobs)."]);
        assert_eq!((p.step, p.done, p.total), (0, 0, 0));
        // step 1 begins with the scope line, its total with its first count
        let p = after(&[SCOPE]);
        assert_eq!((p.step, p.done, p.total), (1, 0, 0));
        let p = after(&[SCOPE, "translating shaders: 812 of 2410, 17 s"]);
        assert_eq!((p.step, p.done, p.total), (1, 812, 2410));
        // its end line fills the bar, also when no count came
        let p = after(&[SCOPE, "translating shaders: 812 of 2410, 17 s", "2410 shaders translated in 40 s (3 do not translate)"]);
        assert_eq!((p.step, p.done, p.total), (1, 2410, 2410));
        let p = after(&[SCOPE, "0 shaders translated in 0 s (0 do not translate)"]);
        assert_eq!((p.step, p.done, p.total), (1, 0, 0));
        // step 2: its total from the listed line, then the counts
        let p = after(&[SCOPE, "2410 shaders translated in 40 s (3 do not translate)", LISTED_LINE]);
        assert_eq!((p.step, p.done, p.total, p.activity), (2, 0, 62500, Activity::Building));
        let p = after(&[SCOPE, LISTED_LINE, "making pipelines: 3000 of 62500, 95 s"]);
        assert_eq!((p.step, p.done, p.total), (2, 3000, 62500));
        // other lines change nothing
        let p = after(&[
            LISTED_LINE,
            "making pipelines: 3000 of 62500, 95 s",
            "pipeline 12 0123456789abcdef0123456789abcdef: exit code: 0xc0000005",
            "a process to make pipelines ended before it began one (exit code: 1); again in 2 s",
            "40 pipelines were not made (their processes ended early); making them again, round 2 of 5",
            "every pipeline to make answered after 2 rounds",
            "62500 made in 900 s (5 have no host pipeline, 1 ended their process); ms each: median 1.0, p90 2.0, p99 9.0, most 900, sum 90 s",
            "DARNER_PRELOAD_SCHEDULE: 3 early and 4 other pipelines of known time go first, longest first",
            "2026-12-09T10:00:00.000000Z  INFO darner: making 3 of 9",
        ]);
        assert_eq!((p.step, p.done, p.total, p.finished), (2, 3000, 62500, false));
        // the last line
        let p = after(&[LISTED_LINE, "making pipelines: 62500 of 62500, 900 s", "preload done in 15.3 min"]);
        assert!(p.finished);
        // a line ending in \r (a console on Windows) reads the same
        let p = after(&["making pipelines: 7 of 9, 3 s\r"]);
        assert_eq!((p.step, p.done, p.total), (2, 7, 9));
    }

    #[test]
    fn the_preloads_real_progress_line_is_parsed() {
        // The line `preload.rs` `Progress::line` prints, for its two steps' names.
        for (what, step) in [("translating shaders", 1), ("making pipelines", 2)] {
            let p = after(&[&crate::preload::progress_text(what, 41, 977, 12.4)]);
            assert_eq!((p.step, p.done, p.total), (step, 41, 977));
        }
    }

    #[test]
    fn the_record_says_where_the_preload_stood() {
        *lock(&PROGRESS) = after(&[LISTED_LINE, "making pipelines: 3000 of 62500, 95 s"]);
        let p = partial();
        assert_eq!((p.step, p.done, p.total, p.finished), (2, 3000, 62500, false));
        assert_eq!(p.decide(), crate::preload_resume::Resume::Open(Some(crate::preload_resume::Left { count: 59500, files: false })));
        *lock(&PROGRESS) = Progress::NEW;
    }

    #[test]
    fn the_window_says_how_far_and_how_long() {
        assert_eq!(grouped(83559), "83,559");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000000), "1,000,000");
        let now = Instant::now();
        let p = Progress::NEW;
        assert_eq!(lines(&p, now).0, "Getting started");
        let from = |secs, was| [now.checked_sub(Duration::from_secs(secs)).map(|when| (when, was)), None];
        // Only what was done since the pace began counts, not what the cache had.
        let p = Progress { step: 2, done: 21000, total: 84000, pace: from(100, 17500), ..Progress::NEW };
        let (step, count, _) = lines(&p, now);
        assert_eq!(step, "Step 2 of 2: Building pipelines");
        assert_eq!(count, "21,000 of 84,000 pipelines  (25 %)  about 30 min left");
        let p = Progress { step: 1, done: 812, total: 2410, ..Progress::NEW };
        assert_eq!(lines(&p, now), ("Step 1 of 2: Translating shaders".into(), "812 of 2,410 shaders  (33 %)".into(), String::new()));
        // too early to say
        let p = Progress { step: 2, done: 100, total: 84000, pace: from(2, 1), ..Progress::NEW };
        assert_eq!(lines(&p, now).1, "100 of 84,000 pipelines  (0 %)");
        // the slow ones at the start say nothing about the rest
        let p = Progress { step: 2, done: 1056, total: 88945, pace: from(100, 1), ..Progress::NEW };
        assert_eq!(lines(&p, now).1, "1,056 of 88,945 pipelines  (1 %)");
        // nothing new since the pace began
        let p = Progress { step: 2, done: 21000, total: 84000, pace: from(90, 21000), ..Progress::NEW };
        assert_eq!(lines(&p, now).1, "21,000 of 84,000 pipelines  (25 %)");
        let p = Progress { step: 1, ..Progress::NEW };
        assert_eq!(lines(&p, now).1, "Counting");
    }

    #[test]
    fn the_step_has_its_time_and_a_still_count_its_note() {
        assert_eq!(clock(5), "0:05");
        assert_eq!(clock(725), "12:05");
        assert_eq!(clock(3729), "1:02:09");
        let now = Instant::now();
        let ago = |s: u64| now.checked_sub(Duration::from_secs(s));
        let p = Progress { step: 2, total: 822, step_since: ago(125), changed: ago(30), activity: Activity::Building, ..Progress::NEW };
        let (step, count, activity) = lines(&p, now);
        assert_eq!(step, "Step 2 of 2: Building pipelines  (2:05 in this step)");
        assert_eq!(count, "0 of 822 pipelines  (0 %)");
        assert_eq!(activity, "Making pipelines. A slow one can take seconds.");
        let p = Progress { changed: ago(90), ..p };
        assert_eq!(activity_line(&p, now).unwrap(), "Still working: no new count for 90 s. Large pipelines take a while.");
        assert_eq!(activity_line(&Progress::NEW, now), None);
    }

    #[test]
    fn the_logs_name_has_its_time_and_five_are_kept() {
        assert_eq!(stamp(0), "19700101-000000");
        assert_eq!(stamp(1_796_385_600), "20261204-120000");
        let dir = std::env::temp_dir().join(format!("darner-preload-ui-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..7 {
            std::fs::write(dir.join(format!("{LOG_PREFIX}2026120{i}-000000-1.log")), "x").unwrap();
        }
        std::fs::write(dir.join("play.log"), "kept").unwrap();
        let report = format!("{LOG_PREFIX}20261201-report.zip");
        std::fs::write(dir.join(&report), "saved report").unwrap();
        let path = log_path_in(&dir, 1_796_385_600, 42).unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(path.file_name().unwrap(), "darner-preload-20261204-120000-42.log");
        // Four old preload logs, the play log and the report ZIP.
        assert_eq!(left.len(), 6, "{left:?}");
        assert!(left.contains(&report));
        assert!(left.contains(&"play.log".to_owned()));
        assert!(!left.contains(&format!("{LOG_PREFIX}20261202-000000-1.log")));
        assert!(left.contains(&format!("{LOG_PREFIX}20261206-000000-1.log")));
    }

    #[test]
    fn every_line_reaches_the_log_and_the_echo() {
        let path = std::env::temp_dir().join(format!("darner-preload-ui-test-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let file = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap());
        let text = "2026-12-09T10:00:00.000000Z  INFO darner: hello\nError: creating C:/cache/shaders\n\nCaused by:\n";
        let mut echoed = 0;
        read_lines(text.as_bytes(), Some(&file), |_| echoed += 1);
        drop(file);
        let log = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(echoed, 4);
        assert_eq!(log.lines().count(), 4);
        assert_eq!(log.matches("INFO darner: hello").count(), 1);
        assert_eq!(log.matches("Error: creating C:/cache/shaders").count(), 1);
    }
}

#[cfg(test)]
mod demo {
    use super::*;

    /// `DARNER_PRELOAD_DEMO=<seconds>`: the window with a count that moves, to look at it.
    #[test]
    #[ignore = "opens a window; run with DARNER_PRELOAD_DEMO"]
    fn the_window_for_a_look() {
        let Some(secs) = std::env::var("DARNER_PRELOAD_DEMO").ok().and_then(|v| v.parse::<u64>().ok()) else { return };
        ENDED.store(false, Ordering::Relaxed);
        *lock(&PROGRESS) = Progress {
            step: 2,
            done: 21000,
            total: 83559,
            pace: [Instant::now().checked_sub(Duration::from_secs(640)).map(|when| (when, 0)), None],
            activity: Activity::Building,
            ..Progress::NEW
        };
        std::thread::spawn(move || {
            for _ in 0..secs * 4 {
                std::thread::sleep(Duration::from_millis(250));
                lock(&PROGRESS).done += 40;
            }
            ENDED.store(true, Ordering::Relaxed);
        });
        window::show();
    }
}
