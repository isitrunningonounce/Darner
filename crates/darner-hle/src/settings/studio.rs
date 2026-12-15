//! F1 tools. Everything except an explicitly started measurement sleeps outside the menu.
use super::*;
use crate::settings::{extra, picture, share, tools};
use darner_gpu::overlay::{display, perf};
use std::{fs, path::PathBuf, time::Instant};

type Snapshot = Vec<(Item, usize)>;
const GOALS: [&str; 6] = [
    "Best quality at stable 30 FPS",
    "Maximum FPS",
    "Balanced",
    "Maximum quality",
    "Native quality",
    "Low latency",
];
const MODES: [&str; 6] = [
    "native",
    "ultra quality",
    "quality",
    "balanced",
    "performance",
    "ultra performance",
];
#[derive(Clone, Copy, PartialEq)]
enum PageId {
    Home,
    Advisor,
    Profiles,
    Changes,
    About,
    Rename,
}
#[derive(Default)]
pub(super) struct Studio {
    page: Option<PageId>,
    pub(super) phase: u8,
    motion: Option<Instant>,
    cursor: usize,
    armed: Option<usize>,
    pub(super) initial: Snapshot,
    pub(super) last: Snapshot,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    pins: Vec<Item>,
    pub(super) result: String,
    preview: Option<Snapshot>,
    hidden: bool,
    slot: usize,
    /// When all six settings slots are in use: the one a benchmark result replaces
    /// (Left / Right on the armed goal row picks it).
    replace: usize,
    names: Vec<String>,
    typing: String,
    gpu: String,
    recommended: usize,
    origin: Option<Item>,
    section: Vec<Item>,
    baseline: Option<f64>,
    pub(super) graph: Vec<[f32; 3]>,
    pub(super) scale: u32,
}
/// The selection's ease-in (the tab underline growing, the row's highlight fading in) is
/// off: each of its steps painted the whole box again, three extra paints on every move,
/// which cost frames while scrolling (owner, 2026-12-15). The box is drawn finished at once.
pub(in crate::settings) fn animate(s: &mut State, begin: bool) -> bool {
    let u = edit(s);
    if begin {
        u.motion = None;
        u.phase = 3;
        return false;
    }
    if u.hidden {
        return false;
    }
    if let Some(start) = u.motion {
        let phase = (start.elapsed().as_millis() / 50).min(3) as u8;
        if phase == 3 {
            u.motion = None;
        }
        if phase != u.phase {
            u.phase = phase;
            return true;
        }
    }
    false
}
fn ui(s: &State) -> &Studio {
    &s.menu.look.studio
}
fn edit(s: &mut State) -> &mut Studio {
    &mut s.menu.look.studio
}
pub(in crate::settings) fn active(s: &State) -> bool {
    ui(s).page.is_some()
}
pub(super) fn pins(s: &State) -> &[Item] {
    &ui(s).pins
}

fn snapshot(s: &State) -> Snapshot {
    let mut out = Vec::new();
    for (i, o) in s.opts.iter().enumerate() {
        if matches!(o.def.page, Page::Picture | Page::Untested) && o.env.is_none() {
            out.push((Item::Opt(i), menu::index(o.wanted)));
        }
    }
    for (i, o) in extra::STARTS.iter().enumerate() {
        if o.store == extra::Store::Menu && !extra::fixed(i) && o.key != "graphics_preset" {
            out.push((Item::Start(i), extra::current(s, i)));
        }
    }
    for k in neural::rows() {
        out.push((Item::Neural(k), neural::row(k).at));
    }
    if !menu::console_fixed() {
        out.push((Item::Console, menu::series_s(s) as usize));
    }
    out
}
fn assign(s: &mut State, dest: &Snapshot) {
    let now = snapshot(s);
    for &(i, v) in dest {
        if now.iter().any(|&(a, b)| a == i && v != b) {
            set_to(s, i, v);
        }
    }
    picture::set_pending(None);
}
fn push(stack: &mut Vec<Snapshot>, snap: Snapshot) {
    if stack.len() >= 40 {
        stack.remove(0);
    }
    stack.push(snap);
}
pub(in crate::settings) fn remember(s: &mut State) {
    if ui(s).hidden || ui(s).last.is_empty() {
        return;
    }
    let now = snapshot(s);
    let u = edit(s);
    if now != u.last {
        push(&mut u.undo, std::mem::replace(&mut u.last, now));
        u.redo.clear();
    }
}
fn history(s: &mut State, undo: bool) {
    let u = edit(s);
    let target = if undo { u.undo.pop() } else { u.redo.pop() };
    if let Some(target) = target {
        let prev = snapshot(s);
        assign(s, &target);
        let now = snapshot(s);
        let u = edit(s);
        u.last = now;
        push(if undo { &mut u.redo } else { &mut u.undo }, prev);
        s.menu.note = Some(
            if undo {
                "Change undone"
            } else {
                "Change restored"
            }
            .into(),
        );
    } else {
        s.menu.note = Some("No further changes in this session".into());
    }
}
fn dir(s: &State) -> PathBuf {
    s.path.with_file_name("GraphicsProfiles")
}
pub(in crate::settings) fn slot(s: &State, n: usize) -> PathBuf {
    dir(s).join(format!("profile-{}.ini", n + 1))
}
pub(in crate::settings) fn write(s: &State, path: PathBuf, text: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir(s))?;
    let tmp = path.with_extension("ini.new");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}
pub(in crate::settings) fn profile(s: &State) -> String {
    share::render(&share::snapshot(s))
}
fn key(s: &State, item: Item) -> String {
    match item {
        Item::Opt(i) => s.opts[i].def.key.into(),
        Item::Start(i) => format!("+{}", extra::STARTS[i].key),
        Item::Neural(k) => format!("nr.{k}"),
        Item::Console => "console".into(),
        _ => String::new(),
    }
}
pub(in crate::settings) fn opened(s: &mut State) {
    let snap = snapshot(s);
    if ui(s).initial.is_empty() {
        backup(s);
        let list = menu::value(s, "quick_pins").unwrap_or_default();
        let pins = snap
            .iter()
            .filter_map(|&(i, _)| list.split(',').any(|k| k == key(s, i)).then_some(i))
            .collect();
        let scale = menu::value(s, "menu_scale")
            .and_then(|x| x.parse().ok())
            .unwrap_or(100u32)
            .clamp(80, 125);
        let u = edit(s);
        u.initial = snap.clone();
        u.pins = pins;
        u.scale = scale;
    }
    let fps = display::rates().map(|r| r.fps);
    let u = edit(s);
    u.last = snap;
    u.baseline = fps;
    u.page = None;
    u.phase = 3;
    u.motion = None;
    u.hidden = false;
    u.graph.clear();
    if !u.result.is_empty() {
        s.menu.note = Some(u.result.clone());
    }
}
pub(in crate::settings) fn tick(s: &mut State) {
    let (rates, busy, mem) = perf::live();
    let u = edit(s);
    if u.graph.len() >= 48 {
        u.graph.remove(0);
    }
    u.graph.push([
        rates
            .filter(|r| r.fps > 0.0)
            .map_or(0., |r| (1000. / r.fps) as f32),
        busy.unwrap_or(0.) as f32,
        mem.map_or(0., |(a, b)| 100. * a as f32 / b.max(1) as f32),
    ]);
}
pub(in crate::settings) fn option(s: &State, k: &str, val: &str) -> Option<(Item, usize)> {
    let i = s
        .opts
        .iter()
        .position(|o| o.def.key == k && o.env.is_none())?;
    let n = if val == "default" {
        0
    } else {
        1 + s.opts[i].def.choices.iter().position(|c| c.text == val)?
    };
    Some((Item::Opt(i), n))
}
/// A goal's settings as the settings file's keys and values, with `mode` (of [`MODES`]) as the
/// upscaler mode for the 30 FPS goal.
fn plan_pairs(s: &State, goal: usize, mode: usize) -> Vec<(&'static str, &'static str)> {
    let mut pairs = match goal {
        0 => vec![
            ("frame_rate", "30"),
            ("frame_generation", "off"),
            ("upscaler_mode", MODES[mode]),
        ],
        1 => vec![
            ("frame_rate", "unlimited"),
            ("upscaler_mode", "performance"),
            ("texture_detail", "1 level down"),
        ],
        2 => vec![
            ("upscaler_mode", MODES[ui(s).recommended]),
            ("texture_detail", "default"),
        ],
        3 => vec![
            ("upscaler_mode", "native"),
            ("texture_detail", "default"),
            ("frame_generation", "off"),
        ],
        4 => vec![
            ("upscaler", "off"),
            ("frame_generation", "off"),
            ("scaling_mode", "1/1"),
        ],
        _ => vec![
            ("frame_generation", "off"),
            ("frame_rate", "unlimited"),
            ("reflex", "on"),
        ],
    };
    if goal < 4 && !upscaler_on(s) {
        pairs.push(("upscaler", "default"));
    }
    pairs
}
fn plan(s: &State, goal: usize, mode: usize) -> Snapshot {
    let mut out: Snapshot = plan_pairs(s, goal, mode)
        .into_iter()
        .filter_map(|(k, v)| option(s, k, v))
        .collect();
    if goal == 4 || goal == 1 {
        out.push((Item::Neural("enabled"), 0));
    }
    out
}
/// The benchmark's candidates for `goal` (`crate::optimise::modes` gives the order): the
/// goal's settings with each upscaler mode tried in turn (Native: the upscaler off), the frame
/// rate uncapped for every goal but the 30 FPS one so the numbers say what the card can do,
/// and only settings this build has and the environment does not fix. Neural rendering (its
/// own file) is left as it is.
pub(in crate::settings) fn candidates(s: &State, goal: usize) -> Vec<crate::optimise::Candidate> {
    crate::optimise::modes(goal)
        .iter()
        .map(|&mode| {
            let mut pairs = plan_pairs(s, goal, mode);
            if goal != 4 {
                pairs.retain(|(k, _)| *k != "upscaler_mode");
                pairs.push(("upscaler_mode", MODES[mode]));
            }
            if goal != 0 && !pairs.iter().any(|(k, _)| *k == "frame_rate") {
                pairs.push(("frame_rate", "unlimited"));
            }
            crate::optimise::Candidate {
                label: if goal == 4 { "native, no upscaler".into() } else { MODES[mode].into() },
                settings: pairs
                    .into_iter()
                    .filter(|(k, v)| option(s, k, v).is_some())
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .collect(),
            }
        })
        .collect()
}
/// Shows `msg` as the advisor's last result (About page, the next F1 opening).
pub(in crate::settings) fn set_result(s: &mut State, msg: &str) {
    edit(s).result = msg.to_owned();
}
fn temporary(s: &mut State, settings: &Snapshot) {
    for &(item, n) in settings {
        if let Item::Opt(i) = item {
            menu::temporary(s, i, menu::pick(n));
        }
    }
}
const PAGES: [PageId; 5] = [
    PageId::Home,
    PageId::Advisor,
    PageId::Profiles,
    PageId::Changes,
    PageId::About,
];
const TITLES: [&str; 5] = [
    "Quick tools",
    "Settings advisor",
    "Profiles",
    "Changed settings",
    "About",
];
fn open(s: &mut State, page: PageId) {
    if !active(s) {
        let list = tabs(s);
        let tab = s.menu.look.tab.min(list.len() - 1);
        let row = s.menu.look.row.get(tab).copied().unwrap_or(0);
        let item = rows(&list[tab]).get(row).copied();
        let sec = list[tab]
            .sections
            .iter()
            .find(|c| item.is_some_and(|i| c.items.contains(&i)))
            .map(|c| c.items.clone())
            .unwrap_or_default();
        edit(s).origin = item;
        edit(s).section = sec;
    }
    if page == PageId::Advisor && ui(s).gpu.is_empty() {
        #[cfg(windows)]
        let gpu = crate::rig::detect_in_game().gpu;
        #[cfg(not(windows))]
        let gpu: Option<crate::rig::Gpu> = None;
        let mb = gpu.as_ref().map(|g| g.budget_or_estimate().0).unwrap_or(0);
        let tier = suggested_tier(output_size(s).1, mb << 20);
        edit(s).recommended = match tier {
            "veryhigh" => 1,
            "high" => 2,
            "medium" => 3,
            _ => 4,
        };
        edit(s).gpu = gpu
            .map(|g| format!("{} • {} MB", g.name, mb))
            .unwrap_or("GPU unknown".into());
    }
    if page == PageId::Profiles {
        edit(s).names = (0..6)
            .map(|i| {
                menu::value(s, &format!("profile_name_{i}"))
                    .unwrap_or_else(|| format!("Profile {}", i + 1))
            })
            .collect();
    }
    s.menu.look.shortcut = None;
    s.menu.look.bar = None;
    s.menu.look.open = None;
    s.menu.look.choosing = None;
    s.menu.note = None;
    let u = edit(s);
    u.page = Some(page);
    u.cursor = 0;
    u.armed = None;
}
fn leave(s: &mut State) {
    edit(s).page = None;
    edit(s).armed = None;
    s.menu.note = None;
}
fn changes(s: &State) -> Snapshot {
    let data = snapshot(s);
    ui(s)
        .initial
        .iter()
        .copied()
        .filter(|x| !data.contains(x))
        .collect()
}
fn describe(s: &State, (i, n): (Item, usize)) -> String {
    let value = match i {
        Item::Opt(o) => s.opts[o].display_text(menu::pick(n)),
        Item::Start(x) => t(extra::STARTS[x].values[n].1).to_owned(),
        Item::Neural(k) => neural::row(k).values[n].clone(),
        Item::Console => console_name(n == 1).into(),
        _ => String::new(),
    };
    format!("{} = {value}", label_of(s, i))
}
fn entries(s: &State, page: PageId) -> Vec<(String, String)> {
    let u = ui(s);
    let row = |a: &str, b: &str| (a.to_string(), b.to_string());
    match page {
        PageId::Home => vec![
            row("Settings advisor", "Choose a goal"),
            row("Undo", "Ctrl + Z"),
            row("Redo", "Ctrl + Y"),
            row("Pin or unpin selected setting", "P"),
            row("Revert selected setting", "Opening value"),
            row("Reset selected section", "Defaults"),
            row("Changed settings", "Review"),
            row("Settings profiles", "Manage"),
            row("Menu scale", &format!("{}%", u.scale.max(80))),
            row("More actions", "Original toolbar"),
            row("Return to settings", "Back"),
        ],
        PageId::Advisor => GOALS
            .iter()
            .map(|g| row(g, "Run benchmark"))
            .chain(GOALS.iter().map(|g| row(g, "Apply now")))
            .collect(),
        PageId::Profiles => vec![
            row("Active slot", &u.names[u.slot]),
            row("Save current settings", "Save"),
            row("Load this slot", "Load"),
            row("Rename this slot", "Type name"),
            row("Duplicate to next slot", &u.names[(u.slot + 1) % 6]),
            row("Restore session backup", "Restore"),
            row("Restore pre-test settings", "Restore"),
            row("Import settings", "Choose file"),
            row("Export settings", "Save file"),
            row("Restore earlier session", "Restore"),
        ],
        PageId::Changes => {
            let mut list: Vec<_> = changes(s)
                .into_iter()
                .map(|x| row(&describe(s, x), "Revert"))
                .collect();
            if list.is_empty() {
                list.push(row("No changes since first opening F1", "Back"));
            }
            list
        }
        PageId::About => vec![
            row("Darner", darner_gpu::build_name()),
            row("Project", "git.gtahub.st/trustno1/darner"),
            row("Back", ""),
        ],
        PageId::Rename => vec![row("Profile name", &format!("{}|", u.typing))],
    }
}
fn pin(s: &mut State) {
    let Some(item) = ui(s)
        .origin
        .filter(|i| ui(s).initial.iter().any(|x| x.0 == *i))
    else {
        s.menu.note = Some("Select a graphics setting first".into());
        return;
    };
    let pins = &mut edit(s).pins;
    if pins.contains(&item) {
        pins.retain(|i| *i != item);
    } else {
        pins.push(item);
    }
    let text = ui(s)
        .pins
        .iter()
        .map(|&i| key(s, i))
        .collect::<Vec<_>>()
        .join(",");
    menu::set_value(s, "quick_pins", Some(&text));
    s.menu.note = Some("Quick Settings favorites updated".into());
}
/// The six settings slots' names and whether each has a file.
fn slot_names(s: &State) -> ([Option<String>; 6], [bool; 6]) {
    (
        std::array::from_fn(|i| menu::value(s, &format!("profile_name_{i}"))),
        std::array::from_fn(|i| slot(s, i).is_file()),
    )
}

/// Whether goal `goal`'s result would find no slot: all six in use, none named after it.
fn slots_full(s: &State, goal: usize) -> bool {
    let (names, used) = slot_names(s);
    crate::optimise::pick_slot(&names, &used, crate::optimise::GOAL_NAMES[goal]).is_none()
}

/// The question shown when all six slots are in use.
fn replace_note(s: &State, goal: usize) -> String {
    let (names, _) = slot_names(s);
    let r = ui(s).replace;
    let name = names[r].clone().unwrap_or_else(|| format!("Profile {}", r + 1));
    format!(
        "All six settings slots are in use. Left / Right: the {} result replaces profile {} ({name}). Select again to start the benchmark, Back to cancel.",
        crate::optimise::GOAL_NAMES[goal],
        r + 1
    )
}

fn confirm(s: &mut State, index: usize) -> bool {
    if ui(s).armed == Some(index) {
        edit(s).armed = None;
        true
    } else {
        edit(s).armed = Some(index);
        s.menu.note = Some("Select again to confirm, or Back to cancel".into());
        false
    }
}
fn restore_file(s: &mut State, path: PathBuf) {
    if !path.is_file() {
        s.menu.note = Some("No saved settings here yet".into());
        return;
    }
    s.menu.note = Some(share::import_file(s, &path));
}
fn profile_action(s: &mut State, i: usize, back: bool) {
    let n = ui(s).slot;
    let path = slot(s, n);
    match i {
        0 => edit(s).slot = (n + if back { 5 } else { 1 }) % 6,
        1 | 4 => {
            let dest = if i == 1 {
                path.clone()
            } else {
                slot(s, (n + 1) % 6)
            };
            if dest.exists() && !confirm(s, i) {
                return;
            }
            let data = if i == 1 {
                Ok(profile(s))
            } else {
                fs::read_to_string(path)
            };
            s.menu.note = Some(match data.and_then(|d| write(s, dest, &d)) {
                Ok(()) => "Settings saved".into(),
                Err(e) => e.to_string(),
            });
        }
        2 | 5 | 6 | 9 if confirm(s, i) => restore_file(
            s,
            match i {
                2 => path,
                5 => dir(s).join("previous.ini"),
                9 => dir(s).join("earlier.ini"),
                _ => dir(s).join("before-trial.ini"),
            },
        ),
        3 => {
            edit(s).typing = String::new();
            open(s, PageId::Rename);
        }
        7 | 8 => {
            leave(s);
            run_action(s, if i == 7 { Item::Import } else { Item::Export }, false);
        }
        _ => {}
    }
}
pub(super) fn act(s: &mut State, a: u32) {
    let Some(page) = ui(s).page else { return };
    if a & BACK != 0 {
        if page == PageId::Rename {
            open(s, PageId::Profiles)
        } else {
            leave(s)
        }
        return;
    }
    if page == PageId::Rename {
        if a & CONFIRM != 0 && !ui(s).typing.trim().is_empty() {
            let name = ui(s).typing.trim().to_string();
            menu::set_value(s, &format!("profile_name_{}", ui(s).slot), Some(&name));
            open(s, PageId::Profiles);
        }
        return;
    }
    if a & (NEXT_PAGE | PREV_PAGE) != 0 {
        let i = PAGES.iter().position(|p| *p == page).unwrap_or(0);
        open(s, PAGES[(i + if a & NEXT_PAGE != 0 { 1 } else { 4 }) % 5]);
        return;
    }
    let len = entries(s, page).len();
    let i = ui(s).cursor.min(len - 1);
    if a & (UP | DOWN) != 0 {
        edit(s).cursor = (i + if a & UP != 0 { len - 1 } else { 1 }) % len;
        edit(s).armed = None;
        s.menu.note = None;
        return;
    }
    if a & (LEFT | RIGHT) != 0 && page == PageId::Advisor && ui(s).armed == Some(i) && i < GOALS.len() && slots_full(s, i) {
        let r = ui(s).replace;
        edit(s).replace = if a & LEFT != 0 { (r + 5) % 6 } else { (r + 1) % 6 };
        s.menu.note = Some(replace_note(s, i));
        return;
    }
    if a & CONFIRM == 0
        && !(a & (LEFT | RIGHT) != 0
            && (page == PageId::Profiles && i == 0 || page == PageId::Home && i == 8))
    {
        return;
    }
    match page {
        PageId::Home => match i {
            0 => open(s, PageId::Advisor),
            1 | 2 => history(s, i == 1),
            3 => pin(s),
            4 => {
                if let Some(&x) = ui(s).initial.iter().find(|x| Some(x.0) == ui(s).origin) {
                    assign(s, &vec![x]);
                    s.menu.note = Some("Restored opening value".into())
                }
            }
            5 if confirm(s, i) => {
                let dest = ui(s)
                    .section
                    .iter()
                    .filter_map(|&i| match i {
                        Item::Opt(_) | Item::Start(_) => Some((i, 0)),
                        Item::Neural(k) => Some((i, neural::default_index(k))),
                        _ => None,
                    })
                    .collect();
                assign(s, &dest);
                s.menu.note = Some("Section reset. Ctrl + Z to undo.".into());
            }
            6 => open(s, PageId::Changes),
            7 => open(s, PageId::Profiles),
            8 => {
                let scale = ui(s).scale;
                let next = if a & LEFT != 0 {
                    if scale <= 80 { 125 } else { scale - 5 }
                } else if scale >= 125 {
                    80
                } else {
                    scale + 5
                };
                edit(s).scale = next;
                menu::set_value(s, "menu_scale", Some(&next.to_string()));
            }
            9 => {
                leave(s);
                enter_full_bar(s, false);
            }
            10 => leave(s),
            _ => {}
        },
        PageId::Advisor if ui(s).armed != Some(i) && i < GOALS.len() => {
            confirm(s, i);
            s.menu.note = Some(if slots_full(s, i) {
                edit(s).replace = 5;
                replace_note(s, i)
            } else {
                format!(
                    "Select again: the game restarts into Darner's benchmark for {} (a few minutes). Your saves and settings are kept. F1 or Esc cancels.",
                    crate::optimise::GOAL_NAMES[i]
                )
            });
        }
        PageId::Advisor if confirm(s, i) => {
            if i < GOALS.len() {
                let replace = slots_full(s, i).then(|| ui(s).replace);
                if let Err(why) = super::super::bench_run::begin(s, i, replace) {
                    s.menu.note = Some(why);
                }
            } else {
                let i = i - GOALS.len();
                let dest = plan(s, i, 0);
                assign(s, &dest);
                leave(s);
                s.menu.note = Some(format!(
                    "{} applied • Check restart indicators • Ctrl + Z to undo",
                    GOALS[i]
                ));
            }
        }
        PageId::Profiles => profile_action(s, i, a & LEFT != 0),
        PageId::Changes => {
            if let Some(&x) = changes(s).get(i) {
                assign(s, &vec![x]);
                edit(s).cursor = 0;
            } else {
                leave(s)
            }
        }
        PageId::About => leave(s),
        _ => {}
    }
}
pub(super) fn click(s: &mut State, hit: dmenu::Hit) {
    match hit {
        dmenu::Hit::Tab(i) if i < PAGES.len() => open(s, PAGES[i]),
        dmenu::Hit::Row { row, .. } if row > 0 && row <= entries(s, ui(s).page.unwrap()).len() => {
            if ui(s).cursor != row - 1 {
                edit(s).armed = None;
            }
            edit(s).cursor = row - 1;
            act(s, CONFIRM);
        }
        dmenu::Hit::More => leave(s),
        _ => {}
    }
}
pub(super) fn launch(s: &mut State, advisor: bool) {
    open(
        s,
        if advisor {
            PageId::Advisor
        } else {
            PageId::Home
        },
    );
}
pub(super) fn decorate(s: &State, v: &mut View) {
    let u = ui(s);
    if let Some(r) = display::rates()
        && let Some(base) = u.baseline
        && base > 0.
        && r.fps > 0.
        && let Some(live) = &mut v.live
    {
        live.line = format!(
            "FPS  {:+.1}   {:.1} ms ({:+.1})",
            r.fps - base,
            1000. / r.fps,
            1000. / r.fps - 1000. / base
        );
    }
    let Some(page) = u.page else { return };
    v.expert = false;
    v.graph.clear();
    let data = entries(s, page);
    let at = u.cursor.min(data.len() - 1);
    let tab = PAGES.iter().position(|p| *p == page).unwrap_or(2);
    v.tabs = TITLES.iter().map(|t| t.to_string()).collect();
    v.tab = tab;
    v.help_title = data[at].0.clone();
    v.help_text=match page {
        PageId::Advisor=>format!("{}\n{}\n{}",u.gpu,[
            "Caps at 30 real FPS and disables frame generation; the best tier that holds 30 wins.",
            "Lower internal resolution and texture detail for throughput. Removes the FPS limit.",
            "Suggested from graphics memory and output size. Restores default texture detail.",
            "Native render scale and default texture detail. Disables generated frames.",
            "Keep your output resolution. Disable upscaling, neural rendering and generated frames.",
            "Remove the cap and disable generated frames. Reflex requires compatible hardware."
        ][at % GOALS.len()], if at < GOALS.len() {
            "Run benchmark: the game restarts into a separate Benchmark profile with Darner's own save, flies a busy city route once per setting tier and saves the best as a named settings profile (Profiles page). Your saves and settings are never changed. F1 or Esc cancels."
        } else {
            "Apply now: sets this goal's settings without testing. Ctrl + Z undoes."
        }),
        PageId::Profiles=>"Six settings slots, separate from player saves. Loading imports shareable graphics and controls. Duplicate writes to the next slot. Existing slots require confirmation.".into(),
        PageId::Changes=>"Opening values are shown. Select one to restore it without changing other settings.".into(),
        PageId::Rename=>"Type letters, spaces or numbers. Enter saves. Esc cancels.".into(),
        PageId::About=>format!("{}\nUse F1 to return to the game. F3 displays performance statistics.",u.result),
        PageId::Home=>format!("{}\nHold V for fullscreen preview. Hold B to compare live graphics with the last edit. Ctrl + Z / Y undoes or redoes graphics changes. T opens these tools.",u.origin.map(|i|label_of(s,i)).unwrap_or_default()),
    };
    v.options = if page == PageId::Advisor {
        plan(s, at % GOALS.len(), 0)
            .into_iter()
            .map(|x| (describe(s, x), false))
            .collect()
    } else {
        vec![]
    };
    v.lines = vec![Line::Heading(TITLES[tab].into())];
    for (label, value) in data {
        v.lines.push(Line::Row {
            label,
            value,
            values: vec![],
            control: Control::Choice,
            dim: false,
            pending: false,
        });
    }
    v.picked = at + 1;
    v.bar = None;
    v.presets = None;
    v.quick = 0;
    v.choosing = None;
    v.top = None;
    v.search = None;
    v.kinds = vec![dmenu::RowKind::Action; v.lines.len()];
    v.tags = vec![vec![]; v.lines.len()];
    v.notes.clear();
    v.waiting = None;
    v.hover_tab = None;
}

pub(in crate::settings) fn shortcuts(s: &mut State, keys: &[u8], fresh: &[u8]) -> bool {
    if ui(s).hidden {
        if !keys.contains(&0x56) && !keys.contains(&0x42) {
            if let Some(snap) = edit(s).preview.take() {
                temporary(s, &snap);
            }
            edit(s).hidden = false;
            mouse::clear_menu_clicks();
            show(s);
        }
        return true;
    }
    if s.menu.look.search.is_some()
        || s.menu.look.open.is_some()
        || s.menu.look.choosing.is_some()
        || s.menu.look.ask_reset
        || s.menu.look.ask_tempt
        || tools::list_open()
    {
        return false;
    }
    if ui(s).page == Some(PageId::Rename) {
        for &k in fresh {
            match k {
                13 => act(s, CONFIRM),
                27 => act(s, BACK),
                8 => {
                    edit(s).typing.pop();
                }
                32 | 48..=57 | 65..=90 if ui(s).typing.len() < 24 => edit(s).typing.push(k as char),
                _ => {}
            }
        }
        if !fresh.is_empty() {
            show(s);
        }
        return !keys.is_empty() || !fresh.is_empty();
    }
    if fresh.contains(&0x54) {
        if active(s) {
            leave(s)
        } else {
            launch(s, false)
        }
    } else if active(s) {
        return false;
    } else if keys.iter().any(|k| matches!(k, 17 | 162 | 163))
        && (fresh.contains(&90) || fresh.contains(&89))
    {
        history(s, fresh.contains(&90));
    } else if fresh.contains(&80) {
        launch(s, false);
        leave(s);
        pin(s);
    } else if fresh.contains(&86) || fresh.contains(&66) {
        if fresh.contains(&66)
            && let Some(old) = ui(s).undo.last()
        {
            let live:Snapshot=old.iter().copied().filter(|&(i,_)|matches!(i,Item::Opt(o) if matches!(s.opts[o].when(s.live),When::Now))).collect();
            let current = snapshot(s);
            edit(s).preview = Some(
                current
                    .into_iter()
                    .filter(|(i, _)| live.iter().any(|x| x.0 == *i))
                    .collect(),
            );
            temporary(s, &live);
        }
        edit(s).hidden = true;
        darner_gpu::overlay::hide();
        return true;
    } else {
        return false;
    }
    show(s);
    true
}
fn backup(s: &State) {
    if !s.path.is_file() {
        return;
    }
    let original = dir(s).join("previous.ini");
    let data = profile(s);
    if let Ok(old) = fs::read_to_string(&original) {
        if old == data {
            return;
        }
        if write(s, dir(s).join("earlier.ini"), &old).is_err() {
            return;
        }
    }
    if let Err(e) = write(s, original, &data) {
        tracing::warn!("F1 backup unavailable: {e}");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn trial_baseline(s: &State, dest: &Snapshot) -> Snapshot {
        snapshot(s)
            .into_iter()
            .filter(|(item, _)| dest.iter().any(|x| x.0 == *item))
            .collect()
    }
    #[test]
    fn trial_remembers_the_original_upscaler_and_does_not_write_previews() {
        let mut s = super::super::tests::state();
        let (Item::Opt(o), off) = option(&s, "upscaler", "off").unwrap() else {
            panic!()
        };
        s.opts[o].wanted = menu::pick(off);
        let plan = plan(&s, 0, 0);
        let saved = trial_baseline(&s, &plan);
        assert!(saved.contains(&(Item::Opt(o), off)));
        assert_eq!(saved.len(), 4);
        let original = s.file.text();
        let cap = option(&s, "frame_rate", "30").unwrap();
        temporary(&mut s, &vec![cap]);
        assert_eq!(s.file.text(), original);
        temporary(&mut s, &saved);
        assert_eq!(s.file.text(), original);
        assert_eq!(saved, trial_baseline(&s, &plan));
    }
    #[test]
    fn slot_rename_duplicate_and_history() {
        let mut s = super::super::tests::state();
        let root = std::env::temp_dir().join(format!("darner-f1-history-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        s.path = root.join("settings.ini");
        opened(&mut s);
        let (Item::Opt(i), n) = option(&s, "frame_rate", "30").unwrap() else {
            panic!()
        };
        set_to(&mut s, Item::Opt(i), n);
        remember(&mut s);
        history(&mut s, true);
        assert_eq!(s.opts[i].wanted, None);
        history(&mut s, false);
        assert_eq!(s.opts[i].wanted, menu::pick(n));
        open(&mut s, PageId::Profiles);
        profile_action(&mut s, 1, false);
        assert!(slot(&s, 0).is_file());
        profile_action(&mut s, 4, false);
        assert_eq!(
            fs::read(slot(&s, 0)).unwrap(),
            fs::read(slot(&s, 1)).unwrap()
        );
        profile_action(&mut s, 3, false);
        edit(&mut s).typing = "Quality".into();
        act(&mut s, CONFIRM);
        assert_eq!(ui(&s).names[0], "Quality");
        for file in [
            slot(&s, 0),
            slot(&s, 1),
            s.path.clone(),
            crate::settings::menu_path(&s.path),
        ] {
            let _ = fs::remove_file(file);
        }
        let _ = fs::remove_dir(dir(&s));
        let _ = fs::remove_dir(root);
    }
    #[test]
    fn every_goal_has_benchmark_candidates_in_order() {
        let s = super::super::tests::state();
        let stable = candidates(&s, 0);
        assert_eq!(stable.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), MODES);
        for c in &stable {
            assert!(c.settings.contains(&("frame_rate".into(), "30".into())), "{c:?}");
            assert_eq!(c.settings.iter().filter(|(k, _)| k == "upscaler_mode").count(), 1);
        }
        let fps = candidates(&s, 1);
        assert_eq!(fps[0].label, "ultra performance");
        assert!(fps[0].settings.contains(&("upscaler_mode".into(), "ultra performance".into())));
        assert!(fps[0].settings.contains(&("frame_rate".into(), "unlimited".into())));
        let native = candidates(&s, 4);
        assert_eq!(native.len(), 1);
        assert!(native[0].settings.contains(&("upscaler".into(), "off".into())));
        for goal in 0..GOALS.len() {
            assert_eq!(candidates(&s, goal).len(), crate::optimise::modes(goal).len());
        }
    }
}
