//! How the game runs, in a corner of the picture, as Darner shows it: F3 has all of it or nothing, F9 goes through its sizes (one line, what one
//! looks at most, all of it, nothing). All of them look as Darner's menu does.
//!
//! All of it happens on the panels' thread, twice a second while it is open ([`EVERY`]). A panel that says the same as before is not painted again, and
//! so not copied for the card either. What this renderer does not know has no line: when the card itself was idle, what a frame copied.
//! In the place of Darner's bar of a frame's phases is what [`render::slow`] notes: how long whatever of ours can hold a frame up took, for each
//! frame. That is the sum of all threads, so it is no part of the frame's own time.
mod draw;
pub(super) mod line;
mod look;
mod small;
mod specs;
mod stats;
pub(super) mod temps;

pub(super) fn pc() -> String {
    specs::line()
}

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use darner_core::i18n::{format as tf, text as t};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use super::Pane;
use super::figures::Figures;
use super::page::Colour;
use crate::render::figures::{Counted, Kept, Made};
use crate::render::rr::State;
use crate::render::slow::{KINDS, On};
use crate::{render, settings};
use draw::theme;
use look::{End, Look, Part};
#[allow(unused_imports, reason = "for Darner's menu, which has these options")]
pub(crate) use look::set;
use small::Said;
use stats::{GRAPHS, HISTORY, Piece, Row, Stats, largest_first, metric, small, strong};

/// How often there are new figures.
pub(super) const EVERY: Duration = Duration::from_millis(500);
/// How much there is of the figures.
pub(super) const NOTHING: u8 = 0;
pub(super) const SMALL: u8 = 1;
pub(super) const MEDIUM: u8 = 2;
pub(super) const ALL: u8 = 3;

/// ... after F3: all if there was nothing, else nothing.
pub(super) fn shown_or_not(now: u8) -> u8 {
    if now == NOTHING { ALL } else { NOTHING }
}

/// ... after F9.
pub(super) fn next_size(now: u8) -> u8 {
    if now >= ALL { NOTHING } else { now + 1 }
}

/// ... at the start, by what `DARNER_PERF_OVERLAY` says.
pub(super) fn size_named(name: &str) -> u8 {
    match name.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" => NOTHING,
        "mini" | "small" | "simple" => SMALL,
        "large" | "full" | "all" => ALL,
        _ => MEDIUM,
    }
}

/// The slowest hundredth of fewer frames than this says little.
const ENOUGH: usize = 100;
/// How much of what is new counts in the bar of what held frames up: one slow frame does not throw it about.
const SMOOTH: f32 = 0.25;
/// Parts of the bars smaller than this lie together: microseconds of a frame, bytes; and bytes that are worth a line.
const LEAST_TIME: u64 = 500;
const LEAST_BYTES: u64 = 100 << 20;
const LINE_BYTES: u64 = 64 << 20;
/// A frame at thirty a second, in microseconds.
const MARK: u64 = 33_333;

/// The kinds of [`render::slow`] on the bar, with the keys of their names. Not there: the driver's long calls, what it compiles and what stood still, which happen inside of others.
const HELD: [(On, &str, &str, Colour); KINDS - 3] = [
    (On::Card, "GPU", "perf.gpu_wait", [164, 168, 180]),
    (On::Programs, "PRG", "panel.waits_programs", [255, 98, 124]),
    (On::Textures, "TXW", "panel.waits_textures", [255, 140, 70]),
    (On::Making, "TXM", "panel.textures_made", [210, 130, 250]),
    (On::Mapping, "MAP", "perf.phase.tiles_send", [180, 140, 190]),
    (On::Heaps, "HEA", "panel.heaps_made", [230, 210, 120]),
    (On::Buffers, "BUF", "panel.buffers_followed", [255, 190, 70]),
    (On::Pages, "PAG", "panel.pages", [140, 210, 235]),
    (On::Lists, "EXE", "panel.lists_sent", [170, 155, 255]),
    (On::Screen, "PRS", "perf.phase.present", [86, 156, 255]),
    (On::Memory, "WIN", "panel.windows_memory", [110, 200, 150]),
    (On::Report, "LOG", "panel.log_lines", [160, 160, 120]),
    (On::Books, "TXB", "panel.textures_books", [235, 110, 180]),
];

/// The PC's memory in bytes: what of the game's is in it, and all the game has; free, all of it, and what is left with the page file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Memory {
    game: u64,
    committed: u64,
    free: u64,
    all: u64,
    left: u64,
}

impl Memory {
    fn now() -> Option<Memory> {
        let mut game = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
        // SAFETY: questions about this process and the system; both structures say how large they are.
        unsafe {
            let mut all: MEMORYSTATUSEX = std::mem::zeroed();
            all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            let known = K32GetProcessMemoryInfo(windows::Win32::Foundation::HANDLE(GetCurrentProcess()), &mut game, game.cb).as_bool() && GlobalMemoryStatusEx(&mut all) != 0;
            known.then(|| Memory {
                game: game.WorkingSetSize as u64,
                committed: game.PagefileUsage as u64,
                free: all.ullAvailPhys,
                all: all.ullTotalPhys,
                left: all.ullAvailPageFile,
            })
        }
    }
}

/// The same as words for the log.
pub(crate) fn memory_line() -> Option<String> {
    let mib = |bytes: u64| bytes >> 20;
    Memory::now().map(|m| {
        let (free, all, left, own, there) = (mib(m.free), mib(m.all), mib(m.left), mib(m.committed), mib(m.game));
        format!("{free} of {all} MiB of the PC's memory free, {left} MiB left with the page file; the game has {own} MiB, {there} of it in memory")
    })
}

/// The PC's free memory, and what is left of it with the page file (bytes).
pub(crate) fn memory_left() -> Option<[u64; 2]> {
    Memory::now().map(|m| [m.free, m.left])
}

/// For each frame since the last figures: draws, those left out, and microseconds of each kind of [`render::slow`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Each {
    draws: f32,
    late: f32,
    held: [f32; KINDS],
}

impl Each {
    fn between(before: &Counted, now: &Counted) -> Option<Each> {
        let frames = now.frames.checked_sub(before.frames).filter(|&n| n > 0)? as f32;
        let each = |a: u64, b: u64| b.saturating_sub(a) as f32 / frames;
        let mut held: [f32; KINDS] = std::array::from_fn(|i| each(before.held[i], now.held[i]) / 1000.0);
        // (Heaps are made while memory is mapped, and noted there too.)
        held[On::Mapping as usize] = (held[On::Mapping as usize] - held[On::Heaps as usize]).max(0.0);
        Some(Each { draws: each(before.draws, now.draws), late: each(before.late, now.late), held })
    }
}

/// What the whole panel is made of.
#[derive(Clone, Debug, Default)]
struct Facts {
    numbers: Figures,
    size: [u32; 2],
    model: &'static str,
    build: &'static str,
    made: Made,
    each: Option<Each>,
    /// Milliseconds Reflex holds each frame back, if it is on.
    reflex: Option<f32>,
    pipelines: u64,
    /// Used and given: of the card's memory, of the PC's that the card reads.
    card: Option<[[u64; 2]; 2]>,
    kept: Kept,
    memory: Option<Memory>,
    warm: Option<(String, temps::Heat)>,
    /// Its lanes to the PC, if they are too few.
    lanes: Option<u32>,
    specs: Vec<String>,
    graphs: [Vec<f32>; GRAPHS],
    /// What the panel itself costs a frame (microseconds).
    cost: f32,
}

fn gigabytes(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1 << 30)
}

/// The upscaler's name with what Ray Reconstruction does, and whether something of it is missing. (The menu says why.)
fn reconstruction(state: &State, name: &str) -> (String, bool) {
    let said = |key| tf(key, &[&name]);
    match state {
        State::Off => (name.to_owned(), false),
        State::Waits => (said("panel.rr_waits"), false),
        State::Makes => (format!("{name} + RR"), false),
        State::Filtered { next: true } => (said("panel.rr_restart"), true),
        State::Filtered { next: false } => (said("panel.rr_filtered"), true),
        State::Not(_) => (said("panel.no_rr"), true),
    }
}

/// What traces rays, with path tracing behind it while that is on.
fn rays(made: &render::figures::Made) -> Row {
    let name = t(if made.rays { "perf.ray_tracing.hardware" } else { "perf.off" });
    let label = t("perf.ray_tracing");
    match made.paths {
        Some(true) => strong(label, format!("{name} + PT"), theme::PINK),
        // (The menu says what for.)
        Some(false) => metric(label, tf("panel.pt_waits", &[&name]), theme::AMBER),
        None if made.rays => strong(label, name.into(), theme::PINK),
        None => metric(label, name.into(), theme::MUTED),
    }
}

fn warmth(heat: temps::Heat) -> Colour {
    match heat {
        temps::Heat::Waiting => theme::MUTED,
        temps::Heat::Normal => theme::TEXT,
        temps::Heat::Hot => theme::AMBER,
    }
}

impl Facts {
    /// How fast the game runs, at a glance: the frames a second, how long one takes, what the window gets with generated ones, and the last frames.
    fn head(&self) -> Vec<Row> {
        let n = &self.numbers;
        let mut beside: Vec<_> = n.frame.map(|ms| (format!("{ms:.1} ms"), theme::TEXT)).into_iter().collect();
        // (The engine's own are among them. While none are made there is no word of it.)
        beside.extend(n.shown.map(|shown| (tf("panel.with_frame_gen", &[&shown]), theme::MINT)));
        let mut rows = vec![Row::Head { rate: n.frame.map_or("-".into(), |ms| format!("{:.0}", 1000.0 / ms.max(0.001))), beside }];
        rows.extend(n.frame.filter(|_| n.last.len() > 1).map(|usual| Row::Frames { times: n.last.clone(), usual }));
        rows
    }

    /// Whether the card's memory is full.
    fn full(&self, [used, given]: [u64; 2]) -> bool {
        // (What only stays for later goes as soon as anything needs the room: with it alone the card is not full.)
        given > 0 && used.saturating_sub(self.kept.later) as f64 > given as f64 * 0.85
    }

    /// The medium panel: what one looks at most, to be read while playing.
    fn glance(&self, look: &Look) -> Stats {
        let n = &self.numbers;
        let mut parts: Vec<Vec<Row>> = Vec::new();
        if look.has(Part::Fps) {
            let mut rows = self.head();
            if let Some([hundredth, _, longest]) = n.slow.filter(|_| n.last.len() >= ENOUGH) {
                rows.push(metric(t("perf.1pct_low"), format!("{:.0} FPS", 1000.0 / hundredth.max(0.001)), theme::TEXT));
                rows.push(metric(t("panel.longest"), format!("{longest:.0} ms"), theme::TEXT));
            }
            parts.push(rows);
        }
        let share = |used: u64, all: u64| if all > 0 { used as f32 / all as f32 } else { 0.0 };
        let meter = |label, value, part, warn| Row::Meter { label, value, part, warn };
        let mut meters = Vec::new();
        if look.has(Part::Gpu) {
            meters.extend(n.card.map(|busy| meter("GPU", format!("{busy:.0}%"), busy / 100.0, false)));
        }
        if let Some([own @ [used, given], _]) = self.card.filter(|_| look.has(Part::Memory)) {
            meters.push(meter("VRAM", format!("{:.1} / {:.1} GB", gigabytes(used), gigabytes(given)), share(used, given), self.full(own)));
        }
        if look.has(Part::Cpu) {
            meters.extend(n.processor.map(|[_, all]| meter("CPU", format!("{all:.0}%"), all / 100.0, false)));
        }
        if let Some(m) = self.memory.filter(|_| look.has(Part::Memory)) {
            let used = m.all.saturating_sub(m.free);
            meters.push(meter("RAM", format!("{:.1} / {:.0} GB", gigabytes(used), gigabytes(m.all)), share(used, m.all), m.free < 3 << 30));
        }
        parts.push(meters);
        if look.has(Part::Picture) {
            let [w, h] = self.made.output;
            let name = self.upscaler();
            let (upscaler, missing) = reconstruction(&self.made.reconstruction, &name);
            let mut rows = vec![metric(t("perf.upscaler"), upscaler, if missing { theme::AMBER } else { theme::CYAN }), metric(t("perf.output"), format!("{w} \u{d7} {h}"), theme::TEXT)];
            rows.extend(self.made.paths.map(|_| rays(&self.made)));
            rows.extend(self.generation());
            // (While some are being made, stutter and missing things come from that.)
            rows.extend((n.waiting > 0).then(|| metric(t("perf.shaders"), tf("panel.queued", &[&n.waiting]), theme::AMBER)));
            parts.push(rows);
        }
        if let Some((value, heat)) = self.warm.clone().filter(|_| look.has(Part::Warm)) {
            parts.push(vec![metric(t("panel.gpu_temperature"), value, warmth(heat))]);
        }
        parts.retain(|rows| !rows.is_empty());
        Stats { rows: parts.join(&Row::Divider), ..Stats::default() }
    }

    /// What enlarges the picture, FSR with the version its library says it runs; and DLSS 5 while that works on the picture.
    fn upscaler(&self) -> String {
        let name = self.enlarger();
        match (self.made.neural, name.as_str()) {
            (true, "DLSS") => "DLSS 5".into(),
            (true, _) => name + " + DLSS 5",
            (false, _) => name,
        }
    }

    fn enlarger(&self) -> String {
        match (self.made.upscaler, &self.made.fsr_version) {
            (Some(("FSR", _)), Some(version)) => format!("FSR {version}"),
            (Some((name, _)), _) => name.to_owned(),
            (None, _) => t("perf.upscaler.own").to_owned(),
        }
    }

    /// FSR's frame generation with its version, while it is there.
    fn generation(&self) -> Option<Row> {
        self.made.fg_version.as_ref().map(|version| metric(t("perf.frame_gen"), format!("FSR {version}"), theme::CYAN))
    }

    fn stats(&self, look: &Look) -> Stats {
        let n = &self.numbers;
        let mut parts: Vec<Vec<Row>> = Vec::new();
        let rate = |ms: f32| format!("{:.1}", 1000.0 / ms.max(0.001));
        if look.has(Part::Fps) {
            let mut rows = self.head();
            // (More were asked for than the card or its driver makes.)
            rows.extend(n.less.map(|[asked, shown]| metric(t("perf.frame_gen"), tf("panel.frame_gen_of", &[&shown, &asked]), theme::TEXT)));
            match n.slow.filter(|_| n.last.len() >= ENOUGH) {
                Some([hundredth, thousandth, longest]) => rows.extend([
                    metric(t("perf.1pct_low"), rate(hundredth) + " FPS", theme::TEXT),
                    metric(t("perf.01pct_low"), rate(thousandth) + " FPS", theme::TEXT),
                    metric(t("panel.longest"), format!("{longest:.0} ms"), theme::MUTED),
                ]),
                None => rows.push(metric(t("panel.longest"), "-".into(), theme::MUTED)),
            }
            parts.push(rows);
        }
        if look.has(Part::Game) {
            parts.push(vec![
                metric(t("perf.console"), self.model.trim_start_matches("Xbox ").to_owned(), theme::TEXT),
                metric(t("perf.build"), self.build.chars().take(28).collect(), theme::MUTED),
            ]);
        }
        if look.has(Part::Picture) {
            let size = |[w, h]: [u32; 2]| format!("{w} \u{d7} {h}");
            let on = |on: bool| if on { theme::MINT } else { theme::MUTED };
            let mut rows = Vec::new();
            rows.extend(self.made.upscaler.map(|(_, drawn)| metric(t("perf.scene"), size(drawn), theme::TEXT)));
            rows.push(metric(t("perf.output"), size(self.made.output) + if self.made.hdr { "  HDR" } else { "" }, theme::TEXT));
            if self.made.output != self.size {
                rows.push(metric(t("perf.window"), size(self.size), theme::MUTED));
            }
            let (name, plain) = (self.upscaler(), if self.made.upscaler.is_some() { theme::CYAN } else { theme::MUTED });
            let (upscaler, missing) = reconstruction(&self.made.reconstruction, &name);
            rows.push(metric(t("perf.upscaler"), upscaler, if missing { theme::AMBER } else { plain }));
            rows.extend(self.generation());
            // (On a Radeon there is no Reflex but where XeSS's takes its place.)
            rows.push(match self.made.antilag2.filter(|_| self.made.reflex == 0) {
                Some(state) => metric("Anti-Lag 2", t(state).into(), on(state == "perf.on")),
                None => {
                    let reflex = [t("perf.off"), t("perf.on"), t("perf.reflex.boost"), t("panel.reflex_rests")][usize::from(self.made.reflex.min(render::reflex::RESTING))];
                    metric(t("perf.reflex"), reflex.into(), on(self.made.reflex > 0))
                }
            });
            rows.push(rays(&self.made));
            parts.push(rows);
        }
        if look.has(Part::Gpu) {
            let mut rows = Vec::new();
            if let Some(each) = &self.each {
                rows.extend([
                    metric(t("perf.gpu_wait"), format!("{:.1} ms", each.held[On::Card as usize] / 1000.0), theme::TEXT),
                ]);
                // (With Reflex on the wait for the card is there, before a frame begins, and none is left for the line above.)
                rows.extend(self.reflex.map(|ms| metric(t("panel.reflex_waits"), format!("{ms:.1} ms"), theme::TEXT)));
                rows.extend([
                    metric(t("perf.draws"), format!("{:.0}", each.draws), theme::TEXT),
                    metric(t("perf.dropped"), format!("{:.0}", each.late), if each.late >= 1.0 { theme::CORAL } else { theme::MINT }),
                ]);
            }
            rows.extend(n.card.map(|busy| small(t("perf.gpu"), format!("{busy:.0}%"), theme::MUTED)));
            rows.extend(self.lanes.map(|lanes| metric(t("panel.pcie_lanes"), tf("panel.lanes_only", &[&lanes]), theme::CORAL)));
            parts.push(rows);
        }
        if let Some((value, heat)) = self.warm.clone().filter(|_| look.has(Part::Warm)) {
            let row = metric(t("panel.gpu_temperature"), value, warmth(heat));
            // (With the card's other lines, if they are there.)
            match parts.last_mut().filter(|_| look.has(Part::Gpu)) {
                Some(rows) => rows.push(row),
                None => parts.push(vec![row]),
            }
        }
        if look.has(Part::Memory) {
            let mut rows = Vec::new();
            if let Some(m) = self.memory {
                rows.push(metric(t("perf.game_ram"), format!("{:.1} GB", gigabytes(m.game)), theme::TEXT));
                rows.push(small(t("perf.commit"), format!("{:.1} GB", gigabytes(m.committed)), theme::MUTED));
            }
            let cache = crate::render::host_cache::stats();
            if cache.limit > 0 || cache.used > 0 || cache.entries > 0 {
                let pct = if cache.limit > 0 { (cache.used.saturating_mul(100) / cache.limit).min(100) } else { 0 };
                let value = format!("{:.2}/{:.2} GB ({pct}%)", gigabytes(cache.used), gigabytes(cache.limit));
                let colour = if cache.limit == 0 { theme::MUTED } else if pct >= 90 { theme::AMBER } else { theme::TEXT };
                rows.push(metric(t("panel.ram_cache"), value, colour));
                let saved = if cache.saved >= 1 << 30 { format!("{:.1} GB", gigabytes(cache.saved)) } else { format!("{} MiB", cache.saved >> 20) };
                let restores = if cache.restores >= 10_000 { format!("{}k", cache.restores / 1000) } else { cache.restores.to_string() };
                let errors = if cache.errors > 0 { format!(" · {}", tf("panel.cache_errors", &[&cache.errors])) } else { String::new() };
                rows.push(small(t("panel.cache_saved"), tf("panel.cache_saved_value", &[&saved, &restores]) + &errors, if cache.errors > 0 { theme::AMBER } else { theme::MUTED }));
                if cache.captures > 0 || cache.expired > 0 {
                    let late = if cache.expired_asked > 0 { format!(" · {}", tf("panel.cache_late", &[&cache.expired_asked])) } else { String::new() };
                    rows.push(small(t("panel.cache_kept"), tf("panel.cache_kept_value", &[&cache.captures, &cache.expired]) + &late, theme::MUTED));
                }
            }
            if let Some([own, beside]) = self.card {
                let of = |[used, given]: [u64; 2]| format!("{:.1}/{:.1} GB", gigabytes(used), gigabytes(given));
                rows.push(metric(t("perf.vram"), of(own), if self.full(own) { theme::CORAL } else { theme::TEXT }));
                rows.push(small(t("panel.shared"), of(beside), theme::MUTED));
                // (Windows counts it as the card's all the same: without this row a slow card looks as if it had room.)
                let strayed = crate::render::strayed::bytes();
                if strayed >= crate::render::strayed::WORTH_A_WORD {
                    rows.push(small(t("panel.moved_out"), format!("{:.1} GB", gigabytes(strayed)), theme::AMBER));
                }
            }
            parts.push(rows);
        }
        if look.has(Part::Cpu) {
            let mut rows = Vec::new();
            if let Some([game, all]) = n.processor {
                rows.push(metric(t("panel.cpu_game"), format!("{game:.0}%"), theme::TEXT));
                rows.push(metric(t("panel.cpu_pc"), format!("{all:.0}%"), theme::TEXT));
            }
            if let Some(m) = self.memory {
                let colour = if m.free < 3 << 30 { theme::AMBER } else { theme::TEXT };
                rows.push(metric(t("perf.free_ram"), format!("{:.1}/{:.0} GB", gigabytes(m.free), gigabytes(m.all)), colour));
                rows.push(small(t("perf.commit_left"), format!("{:.1} GB", gigabytes(m.left)), theme::MUTED));
            }
            // (While some are being made, stutter and missing things come from that.)
            rows.push(if n.waiting > 0 {
                metric(t("perf.shaders"), tf("panel.queued", &[&n.waiting]), theme::AMBER)
            } else {
                metric(t("perf.shaders"), t("panel.ready").into(), theme::MUTED)
            });
            rows.push(small(t("panel.pipelines"), self.pipelines.to_string(), theme::MUTED));
            parts.push(rows);
        }
        if look.has(Part::Specs) {
            parts.push(self.specs.iter().cloned().map(Row::Line).collect());
        }
        if look.has(Part::Cost) {
            parts.push(vec![small(t("perf.panel_cost"), tf("panel.cost", &[&format_args!("{:.0}", self.cost)]), theme::MUTED)]);
        }
        parts.retain(|rows| !rows.is_empty());
        let graphs = look.has(Part::Graphs);
        Stats {
            rows: parts.join(&Row::Divider),
            graphs: graphs.then(|| self.graphs.clone()),
            below: if graphs { self.held().into_iter().chain(self.on_card()).collect() } else { Vec::new() },
        }
    }

    /// What held frames up: a bar as long as a frame and a half at thirty a second, or as all of it, and a line for each kind.
    fn held(&self) -> Vec<Row> {
        let Some(each) = &self.each else { return Vec::new() };
        let mut all: Vec<Piece> = HELD.iter().map(|&(on, short, name, colour)| Piece { short, name: t(name), amount: each.held[on as usize].round() as u64, colour }).collect();
        all.sort_by_key(|p| std::cmp::Reverse(p.amount));
        let sum: u64 = all.iter().map(|p| p.amount).sum();
        let time = |us: u64| format!("{:.1} ms", us as f64 / 1000.0);
        let bar = Row::Bar { pieces: largest_first(&all, LEAST_TIME), whole: sum.max(MARK * 3 / 2), mark: MARK, over: true };
        [strong(t("panel.held_up"), time(sum), theme::TEXT), bar].into_iter().chain(all.iter().filter(|p| p.amount >= 50).map(|p| small(p.name, time(p.amount), p.colour))).collect()
    }

    /// The card's memory by what it is for, with a mark at what Windows gives, and what nobody has a name for at the end.
    fn on_card(&self) -> Vec<Row> {
        let Some([[used, given], _]) = self.card else { return Vec::new() };
        let k = &self.kept;
        let mut all = vec![
            Piece { short: "FIL", name: t("panel.files_textures"), amount: k.files, colour: [86, 156, 255] },
            Piece { short: "KPT", name: t("panel.kept_later"), amount: k.later, colour: [104, 146, 214] },
            Piece { short: "DRW", name: t("panel.drawn_textures"), amount: k.drawn, colour: [255, 146, 72] },
            Piece { short: "BUF", name: t("panel.buffers"), amount: k.buffers, colour: [184, 124, 255] },
            Piece { short: "FRE", name: t("panel.heaps_free"), amount: k.free, colour: [142, 162, 192] },
        ];
        let mut pieces = largest_first(&all, LEAST_BYTES);
        let named: u64 = all.iter().map(|p| p.amount).sum();
        if used > named {
            let rest = Piece { short: "DRV", name: t("panel.unnamed_vram"), amount: used - named, colour: [128, 136, 156] };
            pieces.push(rest.clone());
            all.push(rest);
        }
        all.sort_by_key(|p| std::cmp::Reverse(p.amount));
        let head = strong(t("panel.vram_by_use"), format!("{:.1} GB", gigabytes(used)), theme::TEXT);
        let bar = Row::Bar { pieces, whole: named.max(given).max(used), mark: given, over: false };
        let lines = all.iter().filter(|p| p.amount >= LINE_BYTES).map(|p| small(p.name, format!("{:.2} GB", gigabytes(p.amount)), p.colour));
        [head, bar].into_iter().chain(lines).collect()
    }
}

/// What a panel was painted from.
#[derive(Clone, Debug, PartialEq)]
enum Says {
    Little(Said),
    Medium(Stats),
    All(Stats),
}

/// The panel while it is open.
#[derive(Default)]
pub(super) struct Overlay {
    counted: Option<Counted>,
    each: Option<Each>,
    sampled: Option<Instant>,
    graphs: [VecDeque<f32>; GRAPHS],
    cost: f32,
    /// What was painted last, for which picture and in which size, and how it came out.
    before: Option<(Says, Look, [u32; 2], u32, Arc<Pane>)>,
    failed: bool,
}

impl Overlay {
    /// The panel with these figures in one of its sizes, for a picture of this size. None: it cannot be painted.
    pub(super) fn pane(&mut self, numbers: &Figures, how: u8, picture: [u32; 2], now: Instant) -> Option<Arc<Pane>> {
        let (began, look) = (Instant::now(), look::now());
        let says = match how {
            ALL => Says::All(self.facts(numbers, picture, now, &look).stats(&look)),
            MEDIUM => Says::Medium(self.facts(numbers, picture, now, &look).glance(&look)),
            _ => {
                let slow = numbers.slow.filter(|_| numbers.last.len() >= ENOUGH).map(|s| s[0]);
                Says::Little(Said::of(numbers.frame, slow, numbers.shown, look.detail))
            }
        };
        let pane = self.painted(says, look, picture, settings::panel_scale(), !settings::panel_left());
        if let (true, Some(ms)) = (how == ALL, numbers.frame) {
            let cost = began.elapsed().as_micros() as f32 * ms / EVERY.as_millis() as f32;
            self.cost += SMOOTH * (cost - self.cost);
        }
        match pane {
            Ok(pane) => Some(pane),
            Err(why) => {
                if !std::mem::replace(&mut self.failed, true) {
                    tracing::warn!("panels: the figures: {why}");
                }
                None
            }
        }
    }

    fn facts(&mut self, numbers: &Figures, size: [u32; 2], now: Instant, look: &Look) -> Facts {
        let (card, memory, counted) = (render::figures::memory(), Memory::now(), render::figures::counted());
        // (Another picture or size of the panel comes in between, and is no new sample.)
        if self.sampled.is_none_or(|at| now.saturating_duration_since(at) >= EVERY * 9 / 10) {
            self.sampled = Some(now);
            let new = self.counted.replace(counted).and_then(|before| Each::between(&before, &counted));
            self.each = match (self.each, new) {
                (Some(old), Some(new)) => Some(Each { held: std::array::from_fn(|i| old.held[i] + SMOOTH * (new.held[i] - old.held[i])), ..new }),
                (old, new) => new.or(old),
            };
            let part = |used: u64, all: u64| if all > 0 { used as f32 / all as f32 } else { 0.0 };
            let samples = [
                numbers.frame.map_or(0.0, |ms| 1000.0 / ms.max(0.001) / 60.0),
                numbers.processor.map_or(0.0, |p| p[0] / 100.0),
                memory.map_or(0.0, |m| 1.0 - part(m.free, m.all)),
                card.map_or(0.0, |[[used, given], _]| part(used, given)),
            ];
            for (graph, sample) in self.graphs.iter_mut().zip(samples) {
                graph.push_back(sample.clamp(0.0, 1.0));
                if graph.len() > HISTORY {
                    graph.pop_front();
                }
            }
        }
        Facts {
            numbers: numbers.clone(),
            size,
            model: crate::system::model(),
            build: option_env!("DARNER_BUILD_ID").unwrap_or("dev"),
            made: render::figures::made(size),
            each: self.each,
            reflex: render::reflex::holds(),
            pipelines: counted.pipelines,
            card,
            kept: render::figures::kept(),
            memory,
            warm: if look.has(Part::Warm) { temps::row(temps::gpu()) } else { None },
            lanes: temps::few_lanes(),
            specs: specs::lines(memory.map_or(0, |m| m.all)),
            graphs: self.graphs.each_ref().map(|g| g.iter().copied().collect()),
            cost: self.cost,
        }
    }

    /// `scale`: how much larger than usual the player wants it; `right`: on which side, unless `look` says it.
    fn painted(&mut self, says: Says, mut look: Look, picture: [u32; 2], scale: f32, right: bool) -> Result<Arc<Pane>, String> {
        let [width, height] = picture;
        let percent = (scale * 100.0).round() as u32;
        let corner = look.corner.unwrap_or([if right { End::Far } else { End::Near }, End::Near]);
        look.corner = Some(corner);
        if let Some((said, looked, over, large, pane)) = &self.before
            && (said, looked, over, large) == (&says, &look, &picture, &percent)
        {
            return Ok(pane.clone());
        }
        let margin = (14 * height).div_ceil(941);
        let usual = look.percent.unwrap_or_else(|| draw::scale_for(height));
        let wanted = (usual as f32 * scale).round() as u32;
        let (size, texels) = match &says {
            Says::Little(said) => said.paint(wanted, &look.ground())?,
            Says::Medium(stats) | Says::All(stats) => {
                let mut stats = stats.clone();
                let percent = stats::fit(&mut stats, usual, wanted, [width, height].map(|n| n.saturating_sub(2 * margin)));
                let ground = if matches!(says, Says::All(_)) { look.whole_ground() } else { look.ground() };
                stats::paint(&stats, percent, &ground)?
            }
        };
        let at = std::array::from_fn(|i| {
            let free = picture[i].saturating_sub(size[i]);
            look.way[i].map_or_else(|| corner[i].begins(free, margin), |way| look::on_the_way(way, free, margin))
        });
        let pane = Arc::new(Pane { at, size, texels, passing: false });
        self.before = Some((says, look, picture, percent, pane.clone()));
        Ok(pane)
    }
}

#[cfg(test)]
mod tests;
