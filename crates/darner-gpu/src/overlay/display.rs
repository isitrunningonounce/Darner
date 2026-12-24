//! Darner's three small boxes of F1 > Display and info, drawn as Darner draws them
//! (`dfont`): the frame-rate line in the panels' corner (`DARNER_FPS_LINE`, on by
//! default; hidden while a performance panel shows, which says the same), the
//! advisor at the top in the middle (`DARNER_ADVISOR`, "What limits FPS", F2; off
//! by default, shown by itself for a minute on the first start of a build), and
//! the start's notice at the top for the first 30 seconds of a run (what the start
//! had to say, [`crate::start_notice`], and what frame generation does).
//!
//! The present calls [`frame`] once a frame; the host's frame meter gives the
//! rendered frames a second ([`second`]). The boxes are painted on the
//! presenting thread at most twice a second, and only when their text changed.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use darner_core::i18n::{format as tr_format, text as tr};

use super::dfont::{Canvas, Face, Rgb, border, layout_scale, s, shadow, text_px, theme, ui_scale};

/// How often the boxes may change.
const EVERY: Duration = Duration::from_millis(500);

/// The rendered frames a second, in tenths (0: none counted yet).
static FPS_TENTHS: AtomicU32 = AtomicU32::new(0);

/// The host's frame meter: `fps` of the title's frames in the second just counted.
pub(crate) fn second(fps: f64) {
    FPS_TENTHS.store((fps * 10.0).round().clamp(0.0, f64::from(u32::MAX)) as u32, Relaxed);
}

fn fps_line_on() -> &'static AtomicBool {
    static ON: OnceLock<AtomicBool> = OnceLock::new();
    ON.get_or_init(|| AtomicBool::new(std::env::var_os("DARNER_FPS_LINE").is_none_or(|v| v != "0")))
}

/// Shows or hides the frame-rate line (F1 > Display and info > FPS line, or F4), at once.
pub fn set_fps_line(on: bool) {
    fps_line_on().store(on, Relaxed);
}

fn advisor_on() -> &'static AtomicBool {
    static ON: OnceLock<AtomicBool> = OnceLock::new();
    ON.get_or_init(|| AtomicBool::new(darner_core::switch::on("DARNER_ADVISOR")))
}

/// Shows or hides the advisor (F1 > Display and info > What limits FPS, or F2), at once.
pub fn set_advisor(on: bool) {
    advisor_on().store(on, Relaxed);
}

/// The frame-rate line's text: the frames rendered a second and, while frame
/// generation shows more of them, those shown.
fn format_fps_line(rates: Rates) -> String {
    let label = tr("hud.fps");
    match rates.generated {
        None => format!("{label} {:.1}", rates.fps),
        Some(shown) => format!("{label} {:.1}  {} {shown:.1}", rates.fps, tr("hud.frame_generation")),
    }
}

/// The frame rates the frame-rate line shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    /// The title's own frames a second.
    pub fps: f64,
    /// The frames shown a second with frame generation (the title's times its multiplier), when it is on.
    pub generated: Option<f64>,
}

impl Rates {
    /// `tenths` of the title's frames a second, with frame generation showing `per` frames for each.
    fn of(tenths: u32, per: u32) -> Self {
        let fps = f64::from(tenths) / 10.0;
        Self { fps, generated: (per > 1).then(|| fps * f64::from(per)) }
    }
}

/// The frame rates now, from the host's frame meter (none until its first second is counted).
/// The frame-rate line and the settings menu's NOW card both read this.
pub fn rates() -> Option<Rates> {
    let tenths = FPS_TENTHS.load(Relaxed);
    (tenths > 0).then(|| Rates::of(tenths, super::perf::generation().0))
}

/// The frame-rate line's picture for an output `height` lines high: a small box as wide as its text.
fn paint_pill(text: &str, height: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let pct = ui_scale(height.max(1));
    let lp = layout_scale(pct);
    let (room, h) = (s(340, lp), s(30, lp));
    let face = Face::mono(text_px(14, pct), true);
    let pad = s(10, lp);
    let mut measure = Canvas::new(room, h)?;
    let width = (measure.text_width(text, face).max(0) as u32 + 2 * pad).min(room);
    let mut c = Canvas::new(width, h)?;
    let bar = s(2, lp).max(2);
    c.clear(theme::BG);
    c.fill_rect(0, 0, width, h, theme::BORDER);
    let line = border(pct);
    c.fill_rect(line, line, width - line, h - line, theme::BG);
    c.top_gradient_bar(width, bar, theme::PINK, theme::CYAN);
    let text = c.fitted(text, face, (width - 2 * pad) as i32);
    c.text(pad as i32, (bar + s(5, lp)) as i32, text, face, theme::CYAN, shadow(pct));
    Some((c.width, c.height, c.rgba(theme::BG, 0xFF)))
}

/// The pipelines' progress, in the middle of the top while pipelines are being made that the
/// preload did not make (`crate::pipeline`): `made` of `of`, read from the cache (`loading`)
/// or compiled. Hidden with `super::hide_top`.
pub(crate) fn show_progress(made: u64, of: u64, loading: bool) {
    super::put_content(super::Place::Top, super::Content::Painted(painted(move |h| paint_progress(made, of, loading, h))));
}

/// How long a toast stays up.
const TOAST_FOR: Duration = Duration::from_millis(1800);
/// The toast shown now: until when.
static TOAST_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// A short note in the middle of the top (a value a hotkey just set, such as the triggers' key
/// strength), drawn as the frame-rate line is, for under two seconds. It shares the top with
/// the pipelines' progress: whichever came last shows.
pub fn toast(text: &str) {
    let text = text.to_owned();
    super::put_content(super::Place::Top, super::Content::Painted(painted(move |h| paint_pill(&text, h))));
    *TOAST_UNTIL.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + TOAST_FOR);
}

/// How long a [`notice`] stays up.
const NOTICE_SHOWN_FOR: Duration = Duration::from_secs(5);
/// The notices waiting to show, and until when the one shown now stays.
static NOTICES: Mutex<(std::collections::VecDeque<Vec<String>>, Option<Instant>)> =
    Mutex::new((std::collections::VecDeque::new(), None));

/// A boxed note at the top in the middle for five seconds: its first line as a
/// heading (an achievement unlocked). Notices given while one shows wait their turn.
pub fn notice(lines: Vec<String>) {
    NOTICES.lock().unwrap_or_else(|e| e.into_inner()).0.push_back(lines);
}

/// Shows the next notice once the one shown is done.
fn notice_step(now: Instant) {
    let mut n = NOTICES.lock().unwrap_or_else(|e| e.into_inner());
    if n.1.is_some_and(|until| now < until) {
        return;
    }
    match n.0.pop_front() {
        Some(lines) => {
            super::put_content(super::Place::Top, super::Content::Painted(painted(move |h| paint_notice(&lines, h))));
            n.1 = Some(now + NOTICE_SHOWN_FOR);
        }
        None if n.1.is_some() => {
            n.1 = None;
            super::take_away(super::Place::Top);
        }
        None => {}
    }
}

/// Takes the toast away once its time is up.
fn toast_step(now: Instant) {
    let mut until = TOAST_UNTIL.lock().unwrap_or_else(|e| e.into_inner());
    if until.is_some_and(|at| now >= at) {
        *until = None;
        super::take_away(super::Place::Top);
    }
}

/// A count with commas between thousands: 82398 as "82,398".
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// The progress box: the heading and the count on one line, the meter under them.
fn paint_progress(made: u64, of: u64, loading: bool, height: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let pct = ui_scale(height.max(1));
    let lp = layout_scale(pct);
    let (w, pad) = (s(340, lp), s(12, lp));
    let (top, line) = (bar(pct) + s(7, lp), s(18, lp));
    let meter_h = s(6, lp).max(3);
    let h = top + line + s(4, lp) + meter_h + s(10, lp);
    let mut c = Canvas::new(w, h)?;
    c.clear(theme::BG);
    c.stroke_border(border(pct), h, theme::BORDER);
    c.top_gradient_bar(w, bar(pct), theme::PINK, theme::CYAN);
    let heading = tr(if loading { "overlay.loading_pipelines" } else { "overlay.compiling_pipelines" }).to_uppercase();
    let share = if of == 0 { 1.0 } else { (made as f64 / of as f64).clamp(0.0, 1.0) };
    let count = format!("{} / {}  {:.0}%", grouped(made), grouped(of), share * 100.0);
    let small = Face::mono(text_px(12, pct), false);
    let count_w = c.text_width(&count, small).max(0) as u32;
    let bold = Face::mono(text_px(12, pct), true);
    let room = w.saturating_sub(2 * pad + count_w + s(10, lp)) as i32;
    let heading = c.fitted(&heading, bold, room).to_owned();
    c.text(pad as i32, top as i32, &heading, bold, theme::CYAN, shadow(pct));
    c.text_right((w - pad) as i32, top as i32, &count, small, theme::TEXT, shadow(pct));
    let y0 = (top + line + s(4, lp)) as f32;
    let (x0, x1) = (pad as f32, (w - pad) as f32);
    let r = meter_h as f32 / 2.0;
    c.round_rect((x0, y0, x1, y0 + meter_h as f32), r, theme::GRAPH_BG, theme::GRAPH_BG, 1.0, None);
    let fill = x0 + (x1 - x0) * share as f32;
    if fill - x0 >= meter_h as f32 {
        c.round_rect((x0, y0, fill, y0 + meter_h as f32), r, theme::PINK, theme::CYAN, 1.0, None);
    }
    Some((c.width, c.height, c.rgba(theme::BG, 0xFF)))
}

/// The coloured bar along the top of the notice and the advisor.
fn bar(pct: u32) -> u32 {
    s(3, layout_scale(pct))
}

/// The measures of the notice and of the advisor: the text's left edge, its first line's top,
/// its size and its step down.
fn notice_measures(pct: u32) -> (u32, u32, u32, u32) {
    let lp = layout_scale(pct);
    (s(14, lp), bar(pct) + s(9, lp), text_px(13, pct), s(18, lp))
}

fn advisor_measures(pct: u32) -> (u32, u32, u32, u32) {
    let lp = layout_scale(pct);
    (s(14, lp), bar(pct) + s(8, lp), text_px(12, pct), s(17, lp))
}

/// The longest notice line, in characters.
const NOTICE_COLUMNS: usize = 52;
/// How long the start's notice shows.
const NOTICE_FOR: Duration = Duration::from_secs(30);

/// The start's notice: its first line as a heading, each line cut at the box's columns.
fn paint_notice(lines: &[String], height: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let pct = ui_scale(height.max(1));
    let lp = layout_scale(pct);
    let columns = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0).min(NOTICE_COLUMNS) as u32;
    let (left, top, px, step) = notice_measures(pct);
    let (w, h) = (s((columns.max(20) * 9 + 28).min(560), lp), top + (lines.len() as u32).max(1) * step + s(6, lp));
    let mut c = Canvas::new(w, h)?;
    c.clear(theme::BG);
    c.stroke_border(border(pct), h, theme::BORDER);
    c.top_gradient_bar(w, bar(pct), theme::PINK, theme::CYAN);
    for (i, line) in lines.iter().enumerate() {
        let text: String = line.chars().take(NOTICE_COLUMNS).collect();
        let face = Face::mono(px, i == 0);
        let text = c.fitted(&text, face, (w - 2 * left) as i32);
        let color = if i == 0 { theme::CYAN } else { theme::TEXT };
        c.text(left as i32, (top + i as u32 * step) as i32, text, face, color, shadow(pct));
    }
    Some((c.width, c.height, c.rgba(theme::BG, 0xFF)))
}

/// The lines [`advice`] may fill; the first start's two ([`FIRST_START`]) come under them.
const ADVICE_LINES: usize = 7;
/// How long the advisor is shown on the first start of a build, whether it is asked for.
const FIRST_START_FOR: Duration = Duration::from_secs(60);
/// What it says then, below the advice.
const FIRST_START: [&str; 2] = ["advisor.status.first_start_duration", "advisor.status.keep_open"];

/// How an advisor's line is drawn: the headline, what limits, what helps, a note, the rest.
fn advice_look(index: usize, line: &str) -> (Rgb, bool) {
    if index == 0 {
        (theme::CYAN, true)
    } else if line.starts_with(tr("advisor.label.limit")) || line.starts_with(tr("advisor.label.also")) {
        (theme::CORAL, true)
    } else if line.trim_start().starts_with(tr("advisor.label.try")) {
        (theme::MINT, false)
    } else if line.starts_with(tr("advisor.label.note")) {
        (theme::AMBER, false)
    } else {
        (theme::MUTED, false)
    }
}

fn paint_advisor(lines: &[String], height: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let pct = ui_scale(height.max(1));
    let lp = layout_scale(pct);
    let (left, top, px, step) = advisor_measures(pct);
    let (w, h) = (s(610, lp), top + (lines.len() as u32).max(1) * step + s(6, lp));
    let mut c = Canvas::new(w, h)?;
    c.clear(theme::BG);
    c.stroke_border(border(pct), h, theme::BORDER);
    c.top_gradient_bar(w, bar(pct), theme::PINK, theme::CYAN);
    for (i, line) in lines.iter().enumerate() {
        let (color, bold) = advice_look(i, line);
        let face = Face::mono(px, bold);
        let line = c.fitted(line, face, (w - 2 * left) as i32);
        c.text(left as i32, (top + i as u32 * step) as i32, line, face, color, shadow(pct));
    }
    Some((c.width, c.height, c.rgba(theme::BG, 0xFF)))
}

/// What half a second of play said, for [`advice`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Sample {
    fps: f64,
    /// A frame's time, the card's busy part of it and the submitting thread's wait for the card.
    ms: f64,
    gpu_ms: f64,
    wait_ms: f64,
    /// Pipelines being made, and draws a frame skipped for want of one.
    making: u64,
    dropped: f64,
    /// Local GPU memory in use, the layer's limit, and the system's budget, in GB.
    vram: f64,
    budget: f64,
    windows_budget: f64,
    /// The frame rate cap (0: none), ray tracing, the upscaler's mode, frame generation's factor.
    cap: f64,
    rays: bool,
    dlss: Option<&'static str>,
    framegen: u32,
    /// What Windows can still promise (RAM plus page file), in GB; `None`: not known.
    commit_left: Option<f64>,
    /// The PC's memory shared with the card: in use and Windows' budget for it, in GB.
    shared: f64,
    shared_budget: f64,
    /// Desktop memory below what its sticks are made for (XMP/EXPO off): (running, made for).
    ram_slow: Option<(u32, u32)>,
}

/// At this share of its budget the memory shared with the card is called nearly full.
const SHARED_FULL: f64 = 0.9;
/// Under this much RAM + page file left (GB), the advisor says so first.
const COMMIT_LEFT_LOW_GB: f64 = 2.0;

/// The advisor's lines for `s`: a headline, then each cause with what helps.
fn advice(s: &Sample) -> Vec<String> {
    let mut out = vec![tr_format("advisor.status.frame_time", &[&format_args!("{:.0}", s.fps), &format_args!("{:.1}", s.ms)])];
    let mut add = |what: String, help: &str| {
        if out.len() + 2 <= ADVICE_LINES {
            out.push(what);
            out.push(format!("  {} {}", tr("advisor.label.try"), tr(help)));
        }
    };
    let capped = s.cap > 0.0 && s.fps >= s.cap * 0.95;
    // Waits for the card count only while it is busy half the frame or more.
    let gpu = s.gpu_ms >= s.ms * 0.85 || (s.wait_ms >= s.ms * 0.25 && s.gpu_ms >= s.ms * 0.5);
    let gpu_help = if s.rays {
        "advisor.help.ray_tracing"
    } else if matches!(s.dlss, Some("quality" | "dlaa") | None) {
        "advisor.help.reduce_dlss_quality"
    } else if s.framegen < 2 {
        "advisor.help.enable_frame_generation"
    } else {
        "advisor.help.reduce_resolution_or_dlss"
    };
    if let Some(left) = s.commit_left.filter(|&left| left < COMMIT_LEFT_LOW_GB) {
        add(tr_format("advisor.warning.windows_commit", &[&format_args!("{left:.1}")]), "advisor.help.free_page_file_space");
    }
    if s.shared_budget > 0.0 && s.shared >= s.shared_budget * SHARED_FULL {
        add(
            tr_format("advisor.warning.gpu_shared_memory", &[&format_args!("{:.1}", s.shared), &format_args!("{:.1}", s.shared_budget)]),
            "advisor.help.reduce_texture_quality_or_frame_generation",
        );
    }
    let gpu_line =
        |lead: &str| tr_format("advisor.status.gpu_busy", &[&tr(lead), &format_args!("{:.0}", s.gpu_ms), &format_args!("{:.0}", s.ms)]);
    if s.making > 0 {
        add(tr_format("advisor.limit.compiling_shaders", &[&s.making]), "advisor.help.precompile_shaders");
        if gpu {
            add(gpu_line("advisor.label.also"), gpu_help);
        }
    } else if capped {
        add(tr_format("advisor.limit.frame_rate_cap", &[&format_args!("{:.0}", s.cap)]), "advisor.help.raise_frame_rate_cap");
    } else if gpu {
        add(gpu_line("advisor.label.limit"), gpu_help);
    } else {
        let help = if s.framegen < 2 {
            "advisor.help.enable_frame_generation_if_cpu_bound"
        } else {
            "advisor.help.close_background_apps_if_cpu_bound"
        };
        let idle = (s.ms - s.gpu_ms).max(0.0);
        add(tr_format("advisor.limit.cpu_busy", &[&format_args!("{idle:.0}"), &format_args!("{:.0}", s.ms)]), help);
    }
    if let Some((running, made_for)) = s.ram_slow {
        add(tr_format("advisor.note.ram_below_xmp", &[&running, &made_for]), "advisor.help.enable_xmp");
    }
    if s.windows_budget > 0.0 && s.vram >= s.windows_budget * 0.97 {
        add(
            tr_format("advisor.status.windows_vram_budget", &[&format_args!("{:.1}", s.vram), &format_args!("{:.1}", s.windows_budget)]),
            "advisor.help.reduce_textures_or_close_gpu_apps",
        );
    } else if s.budget > 0.0 && s.budget < s.windows_budget && s.vram >= s.budget * 0.97 {
        add(
            tr_format("advisor.status.darner_vram_limit", &[&format_args!("{:.1}", s.vram), &format_args!("{:.1}", s.budget)]),
            "advisor.help.adjust_vram_limit",
        );
    }
    if s.making == 0 && s.dropped >= 1.0 {
        add(tr_format("advisor.note.skipped_draws", &[&format_args!("{:.0}", s.dropped)]), "advisor.help.wait_for_shader_support");
    }
    out
}

/// Whether this is the first start of this build here: its mark
/// (`%LOCALAPPDATA%\darner\advisor-shown\<build>`, under `DARNER_HOME` when it is set) is
/// written now, so the next start is not. `DARNER_ADVISOR_FIRST=0`: never shown by itself.
fn first_start_of_build() -> bool {
    if std::env::var_os("DARNER_ADVISOR_FIRST").is_some_and(|v| v == "0") {
        return false;
    }
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    let Some(home) = set("DARNER_HOME").or_else(|| set("LOCALAPPDATA").map(|base| base.join("darner"))) else { return false };
    let mark = home.join("advisor-shown").join(mark_name(crate::host::build_name()));
    if mark.exists() {
        return false;
    }
    let _ = std::fs::create_dir_all(mark.parent().unwrap_or(&mark));
    // (Unwritten, it is shown again at the next start: no harm.)
    let _ = std::fs::write(&mark, "the performance explainer was shown on this build's first start\r\n");
    true
}

/// A build's name as a file name.
fn mark_name(build: &str) -> String {
    build.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect()
}

/// The start's notice: what the start had to say, then frame generation's state.
fn notice_lines() -> Vec<String> {
    let mut lines = crate::start_notice::lines();
    if !lines.is_empty() {
        lines.push(String::new());
    }
    lines.extend(framegen_lines());
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.into_iter().map(|l| l.to_ascii_uppercase()).collect()
}

/// What frame generation does this run, when it was asked for.
fn framegen_lines() -> Vec<String> {
    let asked = crate::dlssfg::asked_count();
    if asked == 0 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    if let Some(name) = crate::host::host_if_initialized().and_then(|h| h.adapter_name()) {
        let name: String = name.trim().chars().filter(|c| c.is_ascii_alphanumeric() || " .,:()/-+".contains(*c)).collect();
        let mut gpu = format!("GPU: {}", name.to_ascii_uppercase());
        gpu.truncate(NOTICE_COLUMNS);
        lines.push(gpu);
    }
    let (n, name, _, _) = super::perf::generation();
    lines.push(framegen_line(n, name, crate::world::world_since().is_some()));
    lines
}

/// Its state in a line, `n` pictures shown to each of the title's. It begins with the world, so before that it is not broken but still to come.
fn framegen_line(n: u32, name: &str, world: bool) -> String {
    match (n > 1, world) {
        (true, _) => format!("FRAME GEN: {name} {n}X"),
        (false, false) => "FRAME GEN: STARTS ONCE YOU ARE IN THE GAME".to_owned(),
        (false, true) => "FRAME GEN: ASKED FOR, NOT RUNNING (SEE THE LOG)".to_owned(),
    }
}

/// The boxes' state, on the presenting thread.
struct Boxes {
    last: Option<Instant>,
    /// The frame-rate line's text shown (empty: hidden).
    line: String,
    /// The notice: its lines, and when it was first shown; done when it went.
    notice: Option<(Vec<String>, Instant)>,
    notice_done: bool,
    /// Windows almost out of commit ([`low_commit`]): when it was last read, and
    /// when its notice went up (once a run).
    commit_read: Option<Instant>,
    commit_said: Option<Instant>,
    commit_gone: bool,
    /// The card's memory over what Windows allows ([`full_card`]).
    full_card: full_card::Watch,
    /// The card slowing itself down against heat ([`hot_card`]).
    hot_card: full_card::Watch,
    /// The advisor: shown now, the first start's minute, its sample's start.
    advising: bool,
    first: bool,
    first_since: Option<Instant>,
    since: Instant,
    frames: u32,
    dropped: u64,
    shown_lines: Vec<String>,
}

static BOXES: Mutex<Option<Boxes>> = Mutex::new(None);

/// F2 pressed since the last call, with our window in front.
fn f2_pressed() -> bool {
    static DOWN: AtomicBool = AtomicBool::new(false);
    key_pressed(0x71, &DOWN)
}

/// F4 (show or hide the FPS line) pressed since the last call, with our window in front.
fn f4_pressed() -> bool {
    static DOWN: AtomicBool = AtomicBool::new(false);
    key_pressed(0x73, &DOWN)
}

/// Key `vk` pressed since the last call (`down` keeps its state), with our window in front.
fn key_pressed(vk: i32, down_before: &AtomicBool) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: a plain query.
    let down = unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0;
    if down_before.swap(down, Relaxed) || !down {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: plain queries.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid == std::process::id()
}

/// The output's height the boxes are painted for.
fn output_height() -> u32 {
    (super::perf::OUTPUT.load(Relaxed) as u32).max(720)
}

fn painted(paint: impl Fn(u32) -> Option<(u32, u32, Vec<[u8; 4]>)> + Send + Sync + 'static) -> super::Painter {
    std::sync::Arc::new(move |_, height| paint(height))
}

/// One of the title's frames reached the present.
pub(crate) fn frame() {
    static LAST_F2_POLL: AtomicU64 = AtomicU64::new(0);
    let mut held = BOXES.lock().unwrap_or_else(|e| e.into_inner());
    let b = held.get_or_insert_with(|| {
        let _ = crate::host::specs::ram_below_rating();
        Boxes {
            last: None,
            line: String::new(),
            notice: None,
            notice_done: false,
            commit_read: None,
            commit_said: None,
            commit_gone: false,
            full_card: full_card::Watch::default(),
            hot_card: full_card::Watch::default(),
            advising: false,
            first: first_start_of_build(),
            first_since: None,
            since: Instant::now(),
            frames: 0,
            dropped: crate::draw::dropped_now(),
            shown_lines: Vec::new(),
        }
    });
    b.frames += 1;
    // F2, at most every 50 ms (a press is held longer).
    let now_ms = b.since.elapsed().as_millis() as u64 + 1;
    if now_ms.saturating_sub(LAST_F2_POLL.load(Relaxed)) >= 50 {
        LAST_F2_POLL.store(now_ms, Relaxed);
        if f2_pressed() {
            // On during the first start's minute: kept on. Off: off, that minute too.
            let on = !(advisor_on().load(Relaxed) || b.first);
            advisor_on().store(on, Relaxed);
            b.first = false;
            b.last = None;
        }
        // F4 shows or hides the FPS line at the top, until the next start (F1 keeps its default).
        if f4_pressed() {
            let line = fps_line_on();
            line.store(!line.load(Relaxed), Relaxed);
            b.last = None;
        }
    }
    let now = Instant::now();
    toast_step(now);
    notice_step(now);
    if b.last.is_some_and(|at| now - at < EVERY) {
        return;
    }
    let elapsed = b.last.map_or(EVERY, |at| now - at);
    b.last = Some(now);
    let frames = std::mem::take(&mut b.frames);
    let height = output_height();

    // The start's notice: from the first frame, for its 30 seconds.
    if !b.notice_done {
        match &b.notice {
            None => {
                let lines = notice_lines();
                if lines.is_empty() {
                    b.notice_done = true;
                } else {
                    let shown = lines.clone();
                    super::put_content(super::Place::Notice, super::Content::Painted(painted(move |h| paint_notice(&shown, h))));
                    b.notice = Some((lines, now));
                }
            }
            Some((_, since)) if now - *since > NOTICE_FOR => {
                super::take_away(super::Place::Notice);
                b.notice_done = true;
            }
            // Frame generation starts after the first frame (Streamline's at the first present
            // it is on for): the notice follows its state while it is shown.
            Some((shown, since)) => {
                let lines = notice_lines();
                if !lines.is_empty() && lines != *shown {
                    let painted_lines = lines.clone();
                    super::put_content(super::Place::Notice, super::Content::Painted(painted(move |h| paint_notice(&painted_lines, h))));
                    b.notice = Some((lines, *since));
                }
            }
        }
    }
    // Windows almost out of commit: said once a run, after the start's notice.
    if b.notice_done {
        low_commit::step(b, now);
        if !low_commit::showing(b) {
            // One notice at a time: they share a place.
            if !b.hot_card.showing() {
                full_card::step(&mut b.full_card, now);
            }
            if !b.full_card.showing() {
                hot_card::step(&mut b.hot_card, now);
            }
        }
    }
    let notice = (b.notice.is_some() && !b.notice_done) || low_commit::showing(b) || b.full_card.showing() || b.hot_card.showing();

    // The frame-rate line, while no performance panel has that corner.
    let line = match rates() {
        Some(rates) if fps_line_on().load(Relaxed) && super::perf::size() == super::perf::Size::Off => format_fps_line(rates),
        _ => String::new(),
    };
    if line != b.line {
        if line.is_empty() {
            super::take_away(super::Place::Line);
        } else {
            let text = line.clone();
            super::put_content(super::Place::Line, super::Content::Painted(painted(move |h| paint_pill(&text, h))));
        }
        b.line = line;
    }

    // The advisor: asked for, or the first start's minute; not while the notice has the top.
    if b.first_since.is_some_and(|at| at.elapsed() >= FIRST_START_FOR) {
        b.first = false;
    }
    let on = (advisor_on().load(Relaxed) || b.first) && !notice;
    if !on {
        if b.advising {
            super::take_away(super::Place::Advice);
            b.advising = false;
            b.shown_lines.clear();
        }
        b.dropped = crate::draw::dropped_now();
        return;
    }
    if b.first && b.first_since.is_none() {
        b.first_since = Some(now);
    }
    let dropped_now = crate::draw::dropped_now();
    let dropped = dropped_now.checked_sub(b.dropped).unwrap_or(dropped_now);
    b.dropped = dropped_now;
    let frames = f64::from(frames.max(1));
    let ms = elapsed.as_secs_f64() * 1e3 / frames;
    let busy = super::perf::busy_percent().unwrap_or(0.0);
    let gb = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
    let groups = crate::host::host_if_initialized().and_then(|h| h.video_memory_groups());
    let [own, shared] = groups.unwrap_or_default();
    let cap = std::env::var("DARNER_MENU_FPS").ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|&c| c < 1000.0);
    let sample = Sample {
        fps: 1e3 / ms.max(0.001),
        ms,
        gpu_ms: ms * (busy / 100.0).clamp(0.0, 1.0),
        wait_ms: 0.0,
        making: crate::pipeline::making_for_play(),
        dropped: dropped as f64 / frames,
        vram: gb(own[1]),
        budget: gb(own[0]),
        windows_budget: gb(own[0]),
        cap: cap.unwrap_or(0.0),
        rays: false,
        dlss: None,
        framegen: super::perf::generation().0,
        commit_left: Some(gb(crate::host::specs::pc_memory().2)),
        shared: gb(shared[1]),
        shared_budget: gb(shared[0]),
        ram_slow: crate::host::specs::ram_below_rating(),
    };
    let mut lines = advice(&sample);
    lines.truncate(ADVICE_LINES);
    if b.first && !advisor_on().load(Relaxed) {
        lines.extend(FIRST_START.map(|line| tr(line).to_owned()));
    }
    if lines != b.shown_lines || !b.advising {
        let shown = lines.clone();
        super::put_content(super::Place::Advice, super::Content::Painted(painted(move |h| paint_advisor(&shown, h))));
        b.shown_lines = lines;
        b.advising = true;
    }
    let _ = height;
}

/// Where a box of `place` goes on an output `(width, height)`.
pub(super) fn at(place: super::Place, (w, h): (u32, u32), (width, height): (u32, u32)) -> (u32, u32) {
    let lp = layout_scale(ui_scale(height.max(1)));
    match place {
        super::Place::Line => super::panels::place((w, h), (width, height), s(10, lp)),
        super::Place::Advice => (width.saturating_sub(w) / 2, s(10, lp).min(height.saturating_sub(h))),
        _ => (width.saturating_sub(w) / 2, s(18, lp).min(height.saturating_sub(h))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_generation_is_not_called_broken_before_the_world() {
        assert_eq!(framegen_line(2, "DLSS", false), "FRAME GEN: DLSS 2X");
        let (before, after) = (framegen_line(1, "", false), framegen_line(1, "", true));
        assert!(before.contains("STARTS") && after.contains("NOT RUNNING"));
        assert!(before.len() <= NOTICE_COLUMNS && after.len() <= NOTICE_COLUMNS);
    }

    #[test]
    fn the_fps_line_says_the_shown_frames_with_frame_generation() {
        let plain = format_fps_line(Rates::of(593, 1));
        assert!(plain.ends_with(" 59.3"), "{plain}");
        assert_eq!(format_fps_line(Rates::of(593, 0)), plain);
        let doubled = format_fps_line(Rates::of(593, 2));
        assert!(doubled.starts_with(&plain) && doubled.ends_with(" 118.6"), "{doubled}");
    }

    #[test]
    fn the_rates_are_the_titles_and_with_frame_generation_the_shown() {
        assert_eq!(Rates::of(407, 1), Rates { fps: 40.7, generated: None });
        let doubled = Rates::of(407, 2);
        assert_eq!(doubled.fps, 40.7);
        assert!((doubled.generated.expect("FG") - 81.4).abs() < 1e-9);
    }

    /// The NOW card's figures do not depend on a panel being shown (none is, here).
    #[test]
    fn the_card_has_an_fps_figure_with_no_panel_shown() {
        assert_eq!(super::super::perf::size(), super::super::perf::Size::Off);
        second(40.7);
        let (rates, _, _) = super::super::perf::live();
        assert_eq!(rates.map(|r| r.fps), Some(40.7));
    }

    #[test]
    fn the_advisor_names_the_limit_and_what_helps() {
        let base = Sample { fps: 40.0, ms: 25.0, framegen: 1, ..Sample::default() };
        // The card busy the whole frame: the card is the limit.
        let lines = advice(&Sample { gpu_ms: 24.0, ..base });
        assert_eq!(lines.len(), 3);
        assert!(lines[1].starts_with(tr("advisor.label.limit")));
        assert!(lines[2].trim_start().starts_with(tr("advisor.label.try")));
        // Shaders being made come first.
        let lines = advice(&Sample { making: 12, ..base });
        assert!(lines[1].contains("12"), "{lines:?}");
        // A cap reached.
        let lines = advice(&Sample { fps: 59.0, cap: 60.0, gpu_ms: 5.0, ..base });
        assert!(lines[1].contains("60"), "{lines:?}");
        // Never more than its lines.
        let all = Sample { commit_left: Some(0.5), shared: 8.0, shared_budget: 8.0, making: 3, gpu_ms: 25.0, ram_slow: Some((4800, 6000)), dropped: 3.0, ..base };
        assert!(advice(&all).len() <= ADVICE_LINES);
    }

    #[test]
    fn counts_are_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(82_398), "82,398");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn a_build_name_is_a_file_name() {
        assert_eq!(mark_name("v2026.12.09.01-3"), "v2026.12.09.01-3");
        assert_eq!(mark_name("dev build/x"), "dev_build_x");
    }

    #[test]
    fn the_boxes_are_painted_at_every_scale() {
        for height in [720, 1080, 1440, 2160] {
            let (w, h, px) = paint_pill("FPS 59.3", height).expect("the line");
            assert_eq!(px.len(), (w * h) as usize);
            let (w, h, px) = paint_notice(&["GPU: A CARD".to_owned(), "FRAME GEN: DLSS 2X".to_owned()], height).expect("the notice");
            assert_eq!(px.len(), (w * h) as usize);
            let (w, h, px) = paint_advisor(&["60 FPS".to_owned()], height).expect("the advisor");
            assert_eq!(px.len(), (w * h) as usize);
            for (made, of) in [(0, 0), (0, 82_398), (41_000, 82_398), (82_398, 82_398)] {
                let (w, h, px) = paint_progress(made, of, false, height).expect("the progress");
                assert_eq!(px.len(), (w * h) as usize);
            }
        }
    }
}

/// A notice when the card holds well more than Windows allows the game: Windows
/// then keeps part of it in the PC's memory, and the picture drops to a few
/// frames a second with nothing on it to say why.
///
/// Why: a 12 GB card set to native resolution in F1 while its memory was full
/// went from 27 fps to 5 (12.0 GB in use, 11.1 allowed) and stayed there until
/// the player tried other modes. Use a little over the budget does not slow the
/// game, so the notice waits for [`OVER_PCT`] over it for [`OVER_FOR`], with the
/// game's window in front (behind another window Windows allows it less, and
/// that passes). Up for [`SHOWN_FOR`], and not again for [`AGAIN_AFTER`].
/// `DARNER_FULL_CARD_NOTICE=0` turns it off.
mod full_card {
    use super::{Duration, Instant, paint_notice, painted};

    /// How far over the system's budget the use must be, percent.
    const OVER_PCT: u64 = 4;
    const OVER_FOR: Duration = Duration::from_secs(5);
    const SHOWN_FOR: Duration = Duration::from_secs(15);
    const AGAIN_AFTER: Duration = Duration::from_secs(300);

    #[derive(Default)]
    pub(super) struct Watch {
        over_since: Option<Instant>,
        /// When the last notice went up, and whether it is still up.
        said: Option<Instant>,
        up: bool,
    }

    /// What a look asks of the picture.
    #[derive(Debug, PartialEq)]
    pub(super) enum Do {
        Nothing,
        Show,
        TakeAway,
    }

    pub(super) fn over(used: u64, budget: u64) -> bool {
        budget > 0 && used > budget + budget / 100 * OVER_PCT
    }

    impl Watch {
        pub(super) fn showing(&self) -> bool {
            self.up
        }

        pub(super) fn look(&mut self, now: Instant, over: bool) -> Do {
            if self.up {
                if self.said.is_some_and(|at| now - at >= SHOWN_FOR) {
                    self.up = false;
                    self.over_since = None;
                    return Do::TakeAway;
                }
                return Do::Nothing;
            }
            if !over || self.said.is_some_and(|at| now - at < AGAIN_AFTER) {
                self.over_since = None;
                return Do::Nothing;
            }
            if now - *self.over_since.get_or_insert(now) < OVER_FOR {
                return Do::Nothing;
            }
            self.said = Some(now);
            self.up = true;
            Do::Show
        }
    }

    /// The PC's memory Reverse ReBAR wants free before it is named: over what
    /// it keeps free itself, room for what it moves.
    const REBAR_ROOM: u64 = 4 << 30;

    /// Whether Reverse ReBAR would help: off now, and the PC's memory has room
    /// (a PC with 32 GB can be as full as its card).
    fn rebar_helps() -> bool {
        !crate::rrb::on() && crate::memguard::figures_now().is_some_and(|f| has_room(f.free_physical, f.free_commit, crate::rrb::keep() << 20))
    }

    pub(super) fn has_room(free_physical: u64, free_commit: u64, keep: u64) -> bool {
        free_physical.min(free_commit) >= keep + REBAR_ROOM
    }

    /// The notice's lines for `used` and `budget` bytes; `rebar`: Reverse
    /// ReBAR is worth naming.
    pub(super) fn lines(used: u64, budget: u64, rebar: bool) -> Vec<String> {
        let gb = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
        let last = if rebar { "FASTER UPSCALER MODE OR TURN ON REVERSE REBAR" } else { "FASTER UPSCALER MODE" };
        vec![
            "THE GRAPHICS CARD'S MEMORY IS FULL".to_owned(),
            format!("{:.1} GB IN USE, WINDOWS ALLOWS {:.1} GB", gb(used), gb(budget)),
            "THIS MAKES THE GAME VERY SLOW. IN F1, PICK A".to_owned(),
            last.to_owned(),
        ]
    }

    pub(super) fn on() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("DARNER_FULL_CARD_NOTICE").map_or(true, |v| v.trim() != "0"))
    }

    pub(super) fn step(w: &mut Watch, now: Instant) {
        if !on() {
            return;
        }
        let figures = crate::cardmem::last_figures();
        let over = figures.is_some_and(|f| over(f.used, f.system)) && crate::slfg::process_has_foreground();
        match w.look(now, over) {
            Do::Nothing => {}
            Do::TakeAway => super::super::take_away(super::super::Place::Notice),
            Do::Show => {
                let (used, budget) = figures.map_or((0, 0), |f| (f.used, f.system));
                tracing::warn!(
                    used_mb = used >> 20,
                    budget_mb = budget >> 20,
                    "the card's memory is over what Windows allows: part of it is kept in the PC's memory and frames are slow; a faster upscaler mode eases it, and Reverse ReBAR where the PC has memory free (DARNER_FULL_CARD_NOTICE=0: no notice)"
                );
                let lines = lines(used, budget, rebar_helps());
                super::super::put_content(
                    super::super::Place::Notice,
                    super::super::Content::Painted(painted(move |h| paint_notice(&lines, h))),
                );
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const MB: u64 = 1 << 20;

        #[test]
        fn a_little_over_is_not_full() {
            // One player's 12 GB card: 20 fps as before at the first, 5 at the second.
            assert!(!over(11_215 * MB, 11_009 * MB));
            assert!(over(12_022 * MB, 11_118 * MB));
            assert!(!over(MB, 0), "no figures");
        }

        #[test]
        fn shown_once_it_lasts_then_not_again_for_a_while() {
            let start = Instant::now();
            let at = |s: u64| start + Duration::from_secs(s);
            let mut w = Watch::default();
            assert_eq!(w.look(at(0), true), Do::Nothing);
            assert_eq!(w.look(at(3), false), Do::Nothing, "a short peak");
            assert_eq!(w.look(at(4), true), Do::Nothing);
            assert_eq!(w.look(at(8), true), Do::Nothing);
            assert_eq!(w.look(at(9), true), Do::Show);
            assert!(w.showing());
            assert_eq!(w.look(at(23), true), Do::Nothing);
            assert_eq!(w.look(at(24), true), Do::TakeAway);
            assert!(!w.showing());
            assert_eq!(w.look(at(200), true), Do::Nothing);
            assert_eq!(w.look(at(309), true), Do::Nothing);
            assert_eq!(w.look(at(314), true), Do::Show);
        }

        #[test]
        fn the_lines_fit() {
            for rebar in [false, true] {
                assert!(lines(99 << 30, 98 << 30, rebar).iter().all(|l| l.len() <= super::super::NOTICE_COLUMNS));
            }
        }

        #[test]
        fn reverse_rebar_is_named_only_with_memory_free() {
            let gb = |n: u64| n << 30;
            assert!(has_room(gb(20), gb(30), gb(2)));
            assert!(!has_room(gb(3), gb(30), gb(2)), "the PC's memory is as full");
            assert!(!has_room(gb(20), gb(3), gb(2)), "no commit left");
            assert!(!lines(gb(12), gb(11), false).concat().contains("REBAR"));
        }
    }
}

/// A notice when the card slows itself down hard because it is too hot
/// (`crate::host::temps::overheated`, NVIDIA cards only), shown as
/// [`full_card`]'s is and turned off with it.
///
/// Why: one player's frames went from 32 to 80 ms within seconds, at every
/// scene and for good, with a hotspot of 106 °C seen after; nothing on the
/// screen told that from a fault of the game's.
mod hot_card {
    use super::full_card::{Do, Watch, on};
    use super::{Instant, paint_notice, painted};

    pub(super) const LINES: [&str; 4] = [
        "THE GRAPHICS CARD IS TOO HOT",
        "IT RUNS MUCH SLOWER TO PROTECT ITSELF",
        "CHECK ITS FANS AND CLEAN OUT DUST, OR",
        "LOWER ITS POWER LIMIT",
    ];

    pub(super) fn step(w: &mut Watch, now: Instant) {
        if !on() {
            return;
        }
        match w.look(now, crate::host::temps::overheated()) {
            Do::Nothing => {}
            Do::TakeAway => super::super::take_away(super::super::Place::Notice),
            Do::Show => {
                tracing::warn!("the graphics card is too hot and slows itself down (its hardware's heat protection): frames are slow until it cools");
                let lines = LINES.map(str::to_owned).to_vec();
                super::super::put_content(
                    super::super::Place::Notice,
                    super::super::Content::Painted(painted(move |h| paint_notice(&lines, h))),
                );
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn the_lines_fit() {
        assert!(LINES.iter().all(|l| l.len() <= super::NOTICE_COLUMNS));
    }
}

/// A notice when Windows is almost out of commit: the memory it can still
/// promise, counted with what the page files may still grow by
/// (`crate::memguard::figures_now`).
///
/// Why: when commit runs out, allocations fail in the whole process, and
/// players see a crash with no card error, or a black weapon-wheel
/// background and a map that does not draw. Read every five seconds; shown
/// once a run for the notice's 30 seconds. `DARNER_LOW_COMMIT_MB` sets the
/// floor (6144 by default: when 4096 would not be left after one, the memory guard puts
/// compiles off and their draws are left out; 0 turns it off).
mod low_commit {
    use super::{Boxes, Duration, Instant, NOTICE_FOR, paint_notice, painted};

    const EVERY: Duration = Duration::from_secs(5);
    pub(super) const FLOOR_MB: u64 = 6144;
    pub(super) const LINES: [&str; 4] = [
        "WINDOWS IS ALMOST OUT OF MEMORY (COMMIT)",
        "THE GAME MAY CRASH, OR MENUS AND THE MAP BREAK",
        "MAKE THE PAGE FILE LARGER (48-64 GB) OR",
        "LOWER TEXTURE QUALITY IN F1",
    ];

    fn floor() -> u64 {
        static FLOOR: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        *FLOOR.get_or_init(|| floor_of(std::env::var("DARNER_LOW_COMMIT_MB").ok().as_deref()))
    }

    /// The floor a switch's value names, in bytes; not a number: the default.
    pub(super) fn floor_of(mb: Option<&str>) -> u64 {
        mb.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(FLOOR_MB).saturating_mul(1 << 20)
    }

    /// Whether `free_commit` is under `floor` (a floor of 0 is never reached).
    pub(super) fn low(free_commit: u64, floor: u64) -> bool {
        floor > 0 && free_commit < floor
    }

    /// Reads the figures when due, puts the notice up the first time they
    /// are low, and takes it away after its 30 seconds.
    pub(super) fn step(b: &mut Boxes, now: Instant) {
        if let Some(since) = b.commit_said {
            if !b.commit_gone && now - since > NOTICE_FOR {
                super::super::take_away(super::super::Place::Notice);
                b.commit_gone = true;
            }
            return;
        }
        if b.commit_read.is_some_and(|t| now - t < EVERY) {
            return;
        }
        b.commit_read = Some(now);
        let floor = floor();
        if floor == 0 {
            b.commit_said = Some(now);
            b.commit_gone = true;
            return;
        }
        if let Some(f) = crate::memguard::figures_now()
            && low(f.free_commit, floor)
        {
            tracing::warn!(
                free_commit_mb = f.free_commit >> 20,
                free_physical_mb = f.free_physical >> 20,
                floor_mb = floor >> 20,
                "Windows is almost out of commit: allocations may fail and the process end; make the page file larger (DARNER_LOW_COMMIT_MB; 0 off)"
            );
            let lines: Vec<String> = LINES.iter().map(|l| (*l).to_owned()).collect();
            super::super::put_content(
                super::super::Place::Notice,
                super::super::Content::Painted(painted(move |h| paint_notice(&lines, h))),
            );
            b.commit_said = Some(now);
        }
    }

    /// Whether the notice is up now (the advisor then keeps out of the top).
    pub(super) fn showing(b: &Boxes) -> bool {
        b.commit_said.is_some() && !b.commit_gone
    }

    #[cfg(test)]
    mod tests {
        use super::{FLOOR_MB, LINES, floor_of, low};

        #[test]
        fn the_floor_is_the_switch_or_the_default() {
            assert_eq!(floor_of(None), FLOOR_MB << 20);
            assert_eq!(floor_of(Some(" 4096 ")), 4096 << 20);
            assert_eq!(floor_of(Some("lots")), FLOOR_MB << 20);
            assert_eq!(floor_of(Some("0")), 0);
        }

        #[test]
        fn under_the_floor_is_low_and_zero_is_off() {
            assert!(low(1 << 30, 2 << 30));
            assert!(!low(3 << 30, 2 << 30));
            assert!(!low(0, 0));
        }

        #[test]
        fn the_lines_fit() {
            assert!(LINES.iter().all(|l| l.len() <= super::super::NOTICE_COLUMNS));
        }
    }
}
