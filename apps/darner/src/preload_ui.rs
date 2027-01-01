//! The window shown while a start makes what the game needs (`native::making`, `native::prepare`): what step it is at, how far, about how long it
//! still takes, and its buttons: play now, where the game can begin with what is made (the work stops, what it made is kept, and the rest goes on
//! later), and quit (nothing starts; the next start goes on from there).
//! A box, "Start the game when the preload is done", is checked by default (the window closes when the work ends and the game starts); unchecked, the
//! window stays at 100 % saying "Done" until Play now or Quit. The choice is kept for this run only.
//!
//! The work is a process of its own (`darner native-...`); this reads the [`step_line`]s it prints (they still go to the console too, when there is
//! one) and shows them as a bar.
//!
//! The window says what is done as well as how far: the time in the step, and a note when the count of pipelines has stood still for a minute (a large
//! pipeline, not a hang). The lines, printed and logged, are also written to `<Darner folder>\logs\darner-preload-<time>-<pid>.log`, which a player can
//! attach to a report.
//!
//! Drawn by hand with GDI in the colours, face and shapes of the settings menu, so it needs no manifest and no common controls. It follows Windows'
//! light or dark app theme (`theme`): chosen when it opens, changed live when the system changes it.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use darner_core::i18n::{format as tr_format, text as tr};

/// What the window says of the work it shows, and which of its controls that work has.
pub(crate) struct Look {
    pub(crate) title: &'static str,
    pub(crate) about: &'static str,
    /// The button that stops the work and starts the game, where the game can begin without the rest.
    pub(crate) play: Option<&'static str>,
    /// What becomes of what is made when the work is stopped.
    pub(crate) kept: &'static str,
    /// The box "Start the game when the preload is done".
    pub(crate) check: bool,
}

/// The game's pipelines.
pub(crate) static PREPARING: Look =
    Look { title: "preload.title", about: "preload.description", play: Some("preload.play_now"), kept: "native.prepare.play_about", check: true };
static LOOK: Mutex<&'static Look> = Mutex::new(&PREPARING);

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
    /// 0 before the first line.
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
    /// The work's last line ([`STEPS_DONE`]) was seen.
    finished: bool,
    /// What the step is, as the work says it ([`step_line`]).
    named: Option<Named>,
}

/// A step: of how many, what it is called, and what is counted where that is not what the bar goes by.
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
/// Where the work puts what it makes: how much is free there is shown.
static KEPT_IN: Mutex<Option<PathBuf>> = Mutex::new(None);
/// The preload's process ended by itself.
static ENDED: AtomicBool = AtomicBool::new(false);
/// 0: nothing chosen; 1: play now; 2: quit.
static CHOICE: AtomicU8 = AtomicU8::new(0);
/// The button under the pointer: 0 none, 1 play now, 2 quit, 8 the box.
static HOVER: AtomicU8 = AtomicU8::new(0);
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

fn progress() -> Progress {
    lock(&PROGRESS).clone()
}

/// The preload is at `step` with `done` of `total`.
fn at(step: usize, done: u64, total: u64, p: &mut Progress) {
    let now = Instant::now();
    if p.step != step {
        p.pace = [None; 2];
        p.step_since = Some(now);
        p.changed = Some(now);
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

/// The steps the work may name.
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

/// The line that says how far the work is: step `step` of `steps`, called `label` (one of [`LABELS`]), `done` of `total` by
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

/// What a line of the work says of its progress; any other line changes nothing.
fn note(line: &str, p: &mut Progress) {
    let line = line.trim_end();
    if let Some(step) = line.strip_prefix(STEP) {
        let _ = read_step(step, p);
    } else if let Some(why) = line.strip_prefix(FAILED) {
        *lock(&WHY) = Some(why.to_owned());
    } else if line == STEPS_DONE {
        p.finished = true;
    }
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
    if p.finished {
        return (tr("preload.done").to_owned(), "100 %".to_owned(), String::new());
    }
    let activity = activity_line(p, now).unwrap_or_default();
    let Some(named) = p.named else {
        return (tr("preload.progress.starting").to_owned(), tr("preload.progress.reading_cache").to_owned(), activity);
    };
    let mut step = tr_format("preload.progress.step", &[&p.step, &named.steps, &tr(named.label)]);
    if let Some(began) = p.step_since {
        step = tr_format("preload.progress.step_time", &[&step, &clock(now.duration_since(began).as_secs())]);
    }
    if p.total == 0 {
        return (step, tr("preload.progress.counting").to_owned(), activity);
    }
    let part = p.done.min(p.total) * 100 / p.total;
    let mut count = match named.pipelines {
        Some((made, of)) => tr_format("preload.progress.count", &[&grouped(made), &grouped(of), &tr("preload.progress.pipelines"), &part]),
        None => format!("{part} %"),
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

/// The same as [`show`], with what is free on the disk of `folder`.
pub(crate) fn show_with_disk(command: Command, look: &'static Look, folder: &Path) -> Outcome {
    *lock(&KEPT_IN) = Some(folder.to_owned());
    let outcome = show(command, look);
    *lock(&KEPT_IN) = None;
    outcome
}

/// What is free where the work puts what it makes, for the window.
fn disk_line() -> Option<String> {
    let folder = lock(&KEPT_IN).clone()?;
    let free = crate::native::free(&folder)?;
    Some(tr_format("preload.disk", &[&crate::native::gigabytes(free), &crate::native::drive(&folder)]))
}

/// Runs a process that prints [`step_line`]s and shows its window until it ends or the player chooses. Without a window (none could be made) it runs to
/// its end.
pub(crate) fn show(mut command: Command, look: &'static Look) -> Outcome {
    *lock(&LOOK) = look;
    *lock(&WHY) = None;
    *lock(&PROGRESS) = Progress::NEW;
    ENDED.store(false, Ordering::Relaxed);
    CHOICE.store(0, Ordering::Relaxed);
    HOVER.store(0, Ordering::Relaxed);
    START_WHEN_DONE.store(true, Ordering::Relaxed);
    let log = log_path();
    *lock(&LOG_PATH) = log.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    command.stdin(Stdio::null());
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
    let file = log
        .as_ref()
        .and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok())
        .map(|f| std::sync::Arc::new(Mutex::new(f)));
    let err_file = file.clone();
    // `writeln!`, not `println!`: a console that is gone must not end the start.
    let reader = child.stdout.take().map(|out| {
        std::thread::spawn(move || {
            read_lines(out, file.as_deref(), |line| {
                // (The window first: a console may take its time.)
                note(line, &mut lock(&PROGRESS));
                let _ = writeln!(std::io::stdout(), "{line}");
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

/// `what` in one line where that `fits`, else in two that do, as alike in length as its words allow; in one again if there are none.
fn in_two(what: &str, fits: impl Fn(&str) -> bool) -> Vec<&str> {
    if fits(what) {
        return vec![what];
    }
    let halves = what.match_indices(' ').map(|(at, _)| (&what[..at], &what[at + 1..]));
    let best = halves.filter(|(a, b)| fits(a) && fits(b)).min_by_key(|(a, b)| a.chars().count().abs_diff(b.chars().count()));
    best.map_or_else(|| vec![what], |(a, b)| vec![a, b])
}

mod window {
    use super::{CHOICE, ENDED, HOVER, Ordering, Progress, START_WHEN_DONE, lines, look, progress, stays_open};
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE as SIZE_T, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, GdiFlush, GetDC, GetTextExtentPoint32W, HDC,
        InvalidateRect, PAINTSTRUCT, ReleaseDC, SRCCOPY, SelectObject,
        SetBkMode, SetTextCharacterExtra, SetTextColor,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, GetDpiForSystem, SetThreadDpiAwarenessContext};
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
    /// The height of a line of the box's label, which has two where one is too long.
    const LINE: i32 = 17;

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

    /// Play now's (where there is one) and Quit's places (96 dpi; left, top, right, bottom), each as wide as its label and [`PAD`] either side,
    /// right-aligned.
    fn buttons() -> (Option<[i32; 4]>, [i32; 4]) {
        let wide_of = |key: &str| label_width(&super::tr(key).to_uppercase(), BIG, true, 1) + 2 * PAD;
        let right = SIZE.0 - MARGIN;
        let play = look().play.map(|label| [right - wide_of(label), ROW[0], right, ROW[1]]);
        let right = play.map_or(right, |play| play[0] - GAP);
        (play, [right - wide_of("preload.quit"), ROW[0], right, ROW[1]])
    }

    /// The "start the game when the preload is done" box and the row it can be clicked in (up to
    /// the Quit button), vertically centred on the buttons' row.
    fn check_places() -> ([i32; 4], [i32; 4]) {
        let (_, quit) = buttons();
        let mid = (quit[1] + quit[3]) / 2;
        let boxed = [MARGIN, mid - BOX / 2, MARGIN + BOX, mid + BOX / 2];
        (boxed, [MARGIN, quit[1], quit[0] - GAP, quit[3]])
    }
    const DT_LEFT: u32 = 0x0;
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

    /// While it lives this thread's windows are drawn in the screen's own pixels. (Nothing else says that this program can: Windows would tell it 96 dots
    /// per inch on every screen, and stretch the finished picture, so on one set to 125 % or more all of it was blurred.)
    pub(super) struct Sharp(DPI_AWARENESS_CONTEXT);

    impl Sharp {
        pub(super) fn here() -> Sharp {
            // SAFETY: a setting of this thread's own.
            Sharp(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE) })
        }
    }

    impl Drop for Sharp {
        fn drop(&mut self) {
            // SAFETY: as above, what it was before. (None if it could not be set: then this changes nothing either.)
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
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

    /// The button at a point of the client area (pixels): 1 play now, 2 quit, 8 the "start the game when done" box, 0 none.
    fn button_at(x: i32, y: i32) -> u8 {
        let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        let (play, quit) = buttons();
        if play.is_some_and(|play| inside(rect(play))) {
            1
        } else if inside(rect(quit)) {
            2
        } else if look().check && inside(rect(check_places().1)) {
            8
        } else {
            0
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

    /// How much of the pixel at `p` lies in a rectangle of this size with round corners, 0 to 1 (`p` from its top left corner). Over an edge it goes
    /// from one to the other within a pixel, which is what makes the edge smooth.
    pub(super) fn covered(p: [f32; 2], size: [f32; 2], radius: f32) -> f32 {
        let radius = radius.min(size[0] / 2.0).min(size[1] / 2.0);
        let [x, y] = [0, 1].map(|i| (p[i] - size[i] / 2.0).abs() - size[i] / 2.0 + radius);
        let away = x.max(0.0).hypot(y.max(0.0)) + x.max(y).min(0.0) - radius;
        (0.5 - away).clamp(0.0, 1.0)
    }

    /// Lays `colour` (by the column) over what is in `r`, at each pixel as much as `how` says for its middle, from `r`'s top left corner. (GDI's own
    /// round shapes have no smooth edges.)
    ///
    /// # Safety
    /// `dc` is a device context to draw into.
    pub(super) unsafe fn blend(dc: HDC, r: &RECT, colour: impl Fn(i32) -> Rgb, how: impl Fn([f32; 2]) -> f32) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return;
        }
        // SAFETY: a picture of our own of `w` by `h` pixels of four bytes, made, selected out again and deleted here; its memory is only touched while it
        // lives and when GDI is through with it. `dc` is the caller's.
        unsafe {
            let mut what: BITMAPINFO = std::mem::zeroed();
            // (A height below nought: the first row is the top one.)
            what.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..what.bmiHeader };
            let mut bits = std::ptr::null_mut();
            let picture = CreateDIBSection(dc, &what, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if picture.is_null() || bits.is_null() {
                return;
            }
            let mem = CreateCompatibleDC(dc);
            let old = SelectObject(mem, picture);
            BitBlt(mem, 0, 0, w, h, dc, r.left, r.top, SRCCOPY);
            GdiFlush();
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), (w * h) as usize);
            for (row, y) in pixels.chunks_exact_mut(w as usize).zip(0..) {
                for (pixel, x) in row.iter_mut().zip(0..) {
                    let part = how([x as f32 + 0.5, y as f32 + 0.5]);
                    if part > 0.0 {
                        let (r, g, b) = mix((pixel[2], pixel[1], pixel[0]), colour(x), part);
                        *pixel = [b, g, r, 0];
                    }
                }
            }
            BitBlt(dc, r.left, r.top, w, h, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            DeleteDC(mem);
            DeleteObject(picture);
        }
    }

    fn size_of_it(r: &RECT) -> [f32; 2] {
        [(r.right - r.left) as f32, (r.bottom - r.top) as f32]
    }

    /// `r` with round corners (a radius of half its height is a pill), from `a` at its left to `b` at its right.
    ///
    /// # Safety
    /// `dc` is a device context to draw into.
    unsafe fn rounded(dc: HDC, r: &RECT, radius: i32, a: Rgb, b: Rgb) {
        let size = size_of_it(r);
        let last = (r.right - r.left - 1).max(1) as f32;
        // SAFETY: the caller's.
        unsafe { blend(dc, r, |x| mix(a, b, x as f32 / last), |p| covered(p, size, radius as f32)) };
    }

    /// A rounded outline `width` thick, filled with `ground` when given.
    ///
    /// # Safety
    /// `dc` is a device context to draw into.
    unsafe fn outline(dc: HDC, r: &RECT, radius: i32, colour: Rgb, width: i32, ground: Option<Rgb>) {
        let (size, radius, width) = (size_of_it(r), radius as f32, width.max(1) as f32);
        // (What is in the whole and not in one that is smaller by the line all around.)
        let inner = |p: [f32; 2]| covered(p.map(|v| v - width), size.map(|v| v - 2.0 * width), (radius - width).max(0.0));
        // SAFETY: the caller's.
        unsafe {
            if let Some(ground) = ground {
                blend(dc, r, |_| ground, |p| covered(p, size, radius));
            }
            blend(dc, r, |_| colour, |p| covered(p, size, radius) - inner(p));
        }
    }

    /// How much of the pixel at `p` lies in a line `width` thick through these points, with round ends.
    fn on_line(p: [f32; 2], points: &[[f32; 2]], width: f32) -> f32 {
        let away = |a: [f32; 2], b: [f32; 2]| {
            let (along, to) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
            let t = ((to[0] * along[0] + to[1] * along[1]) / (along[0] * along[0] + along[1] * along[1]).max(1e-6)).clamp(0.0, 1.0);
            (to[0] - along[0] * t).hypot(to[1] - along[1] * t)
        };
        let nearest = points.windows(2).map(|l| away(l[0], l[1])).fold(f32::MAX, f32::min);
        (0.5 + width / 2.0 - nearest).clamp(0.0, 1.0)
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
            // (Not DT_CENTER: that leaves the space between the letters out, and a long label stood several pixels too far right.)
            let left = (at[0] + at[2] - label_width(&upper, size, true, 1) + 1) / 2;
            let at = [left, at[1], at[2], at[3]];
            if on {
                let lift = if hot { 0.22 } else { 0.0 };
                let (a, b) = (mix(theme().pink, theme().lift, lift), mix(theme().cyan, theme().lift, lift));
                rounded(dc, &r, radius, a, b);
                text(dc, &upper, at, size, true, theme().on_accent, DT_LEFT | DT_VCENTER, 1);
            } else {
                outline(dc, &r, radius, if hot { theme().text } else { ink }, scaled(2), hot.then_some(theme().row_hi));
                text(dc, &upper, at, size, true, if hot { theme().text } else { ink }, DT_LEFT | DT_VCENTER, 1);
            }
        }
    }

    /// The "start the game when the preload is done" box and its label.
    ///
    /// # Safety
    /// `dc` is a device context to draw into.
    unsafe fn check(dc: HDC, on: bool, hot: bool) {
        // SAFETY: GDI calls on the caller's `dc` through the helpers above.
        unsafe {
            let (box_at, row) = check_places();
            let r = rect(box_at);
            let radius = scaled(5);
            if on {
                rounded(dc, &r, radius, theme().pink, theme().cyan);
                // The tick, in the ground's colour.
                let size = size_of_it(&r);
                let points = [[0.24, 0.52], [0.43, 0.70], [0.76, 0.32]].map(|[x, y]| [x * size[0], y * size[1]]);
                blend(dc, &r, |_| theme().on_accent, |p| on_line(p, &points, scaled(2).max(2) as f32));
            } else {
                outline(dc, &r, radius, if hot { theme().pink } else { theme().label }, 2, Some(if hot { theme().row_hi } else { theme().bg }));
            }
            let label = super::tr("preload.start_when_done");
            let (left, ink) = (box_at[2] + 10, if hot || on { theme().text } else { theme().label });
            let lines = super::in_two(label, |part| label_width(part, 13, false, 0) < row[2] - left);
            let (count, mid) = (lines.len() as i32, (row[1] + row[3]) / 2);
            for (i, line) in (0..).zip(lines) {
                let top = mid - count * LINE / 2 + i * LINE;
                text(dc, line, [left, top, row[2], top + LINE], 13, false, ink, DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS, 0);
            }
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
        /// [`disk_line`].
        pub(super) disk: Option<String>,
        /// The button under the pointer ([`button_at`]).
        pub(super) hover: u8,
        pub(super) start_when_done: bool,
        pub(super) now: Instant,
    }

    impl View {
        fn current() -> View {
            View {
                progress: progress(),
                log: super::lock(&super::LOG_PATH).clone(),
                disk: super::disk_line(),
                hover: HOVER.load(Ordering::Relaxed),
                start_when_done: START_WHEN_DONE.load(Ordering::Relaxed),
                now: Instant::now(),
            }
        }
    }

    /// # Safety
    /// `dc` is a device context the size of the client area.
    pub(super) unsafe fn paint(dc: HDC, client: &RECT, v: &View) {
        let p = &v.progress;
        let (step, count, activity) = lines(p, v.now);
        let hover = v.hover;
        // SAFETY: `dc` is valid and the size of `client` (the function's contract), so drawing at `client`'s
        // coordinates stays inside it. The frame brush is made and deleted here; `client` and every RECT passed on
        // are live references; the helpers are called with that same `dc`, as their contracts need.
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
            rounded(dc, &bar, radius, theme().row_hi, theme().row_hi);
            let full = p.finished && p.total > 0;
            let width = if p.total > 0 && !full { i64::from(bar.right - bar.left) * p.done.min(p.total) as i64 / p.total as i64 } else { 0 };
            let width = if full { bar.right - bar.left } else { width as i32 };
            if width > 0 {
                let part = RECT { right: bar.left + width, ..bar };
                rounded(dc, &part, radius, theme().pink, theme().cyan);
            }
            outline(dc, &bar, radius, theme().border, 1, None);
            text(dc, &count, [MARGIN, 116, right, 138], 15, false, theme().text, DT_LEFT, 0);
            text(dc, &activity, [MARGIN, 140, right, 160], 13, false, theme().amber, DT_LEFT, 0);
            text(dc, super::tr(look().about), [MARGIN, 172, right, 192], 13, false, theme().muted, DT_LEFT, 0);
            text(dc, super::tr(look().kept), [MARGIN, 192, right, 212], 13, false, theme().muted, DT_LEFT, 0);
            if let Some(disk) = &v.disk {
                text(dc, disk, [MARGIN, 209, right, 226], 13, false, theme().muted, DT_LEFT, 0);
            }
            if look().check {
                check(dc, v.start_when_done, hover == 8);
            }
            if !v.log.is_empty() {
                let shown = super::tr_format("preload.log", &[&v.log]);
                text(dc, &shown, [MARGIN, 276, right, 296], 11, false, theme().muted, DT_LEFT | DT_PATH_ELLIPSIS, 0);
            }
            let (play, quit) = buttons();
            if let (Some(at), Some(label)) = (play, look().play) {
                pill(dc, at, super::tr(label), true, hover == 1, theme().on_accent, BIG);
            }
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
        let _sharp = Sharp::here();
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
            let mut r = RECT { left: 0, top: 0, right: scaled(SIZE.0), bottom: scaled(SIZE.1) };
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

    #[test]
    fn the_window_is_drawn_in_the_screens_own_pixels() {
        use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext};
        let is_sharp = || unsafe { AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), DPI_AWARENESS_CONTEXT_SYSTEM_AWARE) } != 0;
        assert!(!is_sharp(), "nothing else sets it");
        {
            let _sharp = window::Sharp::here();
            assert!(is_sharp());
        }
        assert!(!is_sharp(), "and the thread is as it was");
    }

    /// WCAG relative luminance and contrast ratio of two sRGB colours.
    #[test]
    fn round_corners_have_smooth_edges() {
        // A pill of 40 by 20: whole in its middle and at its straight edge, nothing in its corner, and something between where the round edge goes through.
        let at = |x: f32, y: f32| window::covered([x + 0.5, y + 0.5], [40.0, 20.0], 10.0);
        assert_eq!([at(20.0, 10.0), at(20.0, 0.0), at(0.0, 9.0), at(0.0, 0.0), at(39.0, 19.0)], [1.0, 1.0, at(39.0, 9.0), 0.0, 0.0]);
        assert!(at(0.0, 9.0) > 0.9);
        let between = (0..20).flat_map(|y| (0..10).map(move |x| at(x as f32, y as f32))).filter(|&part| part > 0.05 && part < 0.95).count();
        assert!(between >= 16, "{between} pixels of the round end are neither in nor out");
        // It is as large as it should be.
        let area: f32 = (0..20).flat_map(|y| (0..40).map(move |x| at(x as f32, y as f32))).sum();
        assert!((area - (20.0 * 20.0 + std::f32::consts::PI * 100.0)).abs() < 3.0, "{area}");
    }

    #[test]
    fn what_is_laid_over_the_window_keeps_what_was_there() {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetPixel, ReleaseDC, SelectObject, SetPixel};
        // SAFETY: a picture and a device context of the test's own, let go at its end.
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let (dc, picture) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, 8, 4));
            let old = SelectObject(dc, picture);
            (0..32).for_each(|i| _ = SetPixel(dc, i % 8, i / 8, 0x0000_6400));
            // (Red over green: not at all, by half and wholly, by the column.)
            window::blend(dc, &RECT { left: 2, top: 1, right: 5, bottom: 3 }, |_| (200, 0, 0), |[x, _]| [0.0, 0.5, 1.0][x as usize]);
            let row: Vec<u32> = (0..8).map(|x| GetPixel(dc, x, 1)).collect();
            let above = GetPixel(dc, 4, 0);
            SelectObject(dc, old);
            DeleteObject(picture);
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
            assert_eq!(row, [0x6400, 0x6400, 0x6400, 0x3264, 0x00c8, 0x6400, 0x6400, 0x6400]);
            assert_eq!(above, 0x6400);
        }
    }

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
    fn a_long_label_goes_in_two_lines() {
        let fits = |most: usize| move |part: &str| part.chars().count() <= most;
        assert_eq!(in_two("Start the game", fits(20)), ["Start the game"]);
        assert_eq!(in_two("Lancer le jeu à la fin du préchargement", fits(30)), ["Lancer le jeu à la", "fin du préchargement"]);
        // No place to part it, or not enough room for two either: it is cut at its end, as before.
        assert_eq!(in_two("预编译完成后启动游戏", fits(4)), ["预编译完成后启动游戏"]);
        assert_eq!(in_two("Start the game", fits(3)), ["Start the game"]);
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

    #[test]
    fn the_window_says_how_far_and_how_long() {
        assert_eq!(grouped(83559), "83,559");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000000), "1,000,000");
        let now = Instant::now();
        // (All of those there are, counted one by one.)
        let made = |made: u64, of: u64| Some(Named { steps: 1, label: "preload.step.build", pipelines: Some((made, of)) });
        let p = Progress::NEW;
        assert_eq!(lines(&p, now).0, "Getting started");
        let from = |secs, was| [now.checked_sub(Duration::from_secs(secs)).map(|when| (when, was)), None];
        // Only what was done since the pace began counts, not what the cache had.
        let p = Progress { step: 1, named: made(21000, 84000), done: 21000, total: 84000, pace: from(100, 17500), ..Progress::NEW };
        let (step, count, _) = lines(&p, now);
        assert_eq!(step, "Step 1 of 1: Building pipelines");
        assert_eq!(count, "21,000 of 84,000 pipelines  (25 %)  about 30 min left");
        let p = Progress { named: made(0, 0).map(|n| Named { pipelines: None, ..n }), step: 1, done: 812, total: 2410, ..Progress::NEW };
        assert_eq!(lines(&p, now), ("Step 1 of 1: Building pipelines".into(), "33 %".into(), String::new()));
        // too early to say
        let p = Progress { step: 1, named: made(100, 84000), done: 100, total: 84000, pace: from(2, 1), ..Progress::NEW };
        assert_eq!(lines(&p, now).1, "100 of 84,000 pipelines  (0 %)");
        // the slow ones at the start say nothing about the rest
        let p = Progress { step: 1, named: made(1056, 88945), done: 1056, total: 88945, pace: from(100, 1), ..Progress::NEW };
        assert_eq!(lines(&p, now).1, "1,056 of 88,945 pipelines  (1 %)");
        // nothing new since the pace began
        let p = Progress { step: 1, named: made(21000, 84000), done: 21000, total: 84000, pace: from(90, 21000), ..Progress::NEW };
        assert_eq!(lines(&p, now).1, "21,000 of 84,000 pipelines  (25 %)");
        let p = Progress { step: 1, named: made(0, 0), ..Progress::NEW };
        assert_eq!(lines(&p, now).1, "Counting");
    }

    #[test]
    fn the_step_has_its_time_and_a_still_count_its_note() {
        assert_eq!(clock(5), "0:05");
        assert_eq!(clock(725), "12:05");
        assert_eq!(clock(3729), "1:02:09");
        let now = Instant::now();
        let ago = |s: u64| now.checked_sub(Duration::from_secs(s));
        let named = Some(Named { steps: 1, label: "preload.step.build", pipelines: Some((0, 822)) });
        let p = Progress { step: 1, named, total: 822, step_since: ago(125), changed: ago(30), activity: Activity::Building, ..Progress::NEW };
        let (step, count, activity) = lines(&p, now);
        assert_eq!(step, "Step 1 of 1: Building pipelines  (2:05 in this step)");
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
            step: 1,
            named: Some(Named { steps: 1, label: "preload.step.build", pipelines: None }),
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
