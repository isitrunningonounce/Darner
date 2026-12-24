//! Rows of the menu that nothing in this program answers yet. They are there, in their places and dim, and say so when chosen: none pretends to work.
/// What such a row says.
pub(crate) const LATER: &str = "Not in this version yet.";

/// What a row says of a value this program does not have for it.
pub(crate) const NO_VALUE: &str = "This version does not have that value yet.";

use super::super::look::Item;
use super::super::{State, extra, lighting};

/// Rows of the menu's own file that do what they say here: the menu's own, the figures of F9, and the mouse's.
const WORKS: &[&str] =
    &["perf_overlay", "panel_shown", "menu_layout", "menu_graphs", "picture_preset", "graphics_preset", "sensitivity", "invert_y", "vehicle_auto_center", "cutscene_gate", "cutscene_bars", "lt_strength", "rt_strength",
      "strength_step", "trigger_vibration_strength", "engine", "preload_workers"];

const NO_ESTIMATE: &str = "This belongs to Darner's estimate of the light without ray tracing, which is not in this version.";

/// Rows whose question this program does not have: what it always does.
const ALWAYS: &[(&str, &str)] = &[
    ("fg_backend", "The game's own window shows the generated pictures, at even times. NVIDIA's Streamline is not in this version."),
    ("movie_gate", "Always on: no pictures are generated for a film."),
    ("mfg_unlocker", "DLSS makes as many pictures as it offers for your card. No unlocker is part of this version."),
    ("force_mfg_rtx40", "DLSS makes as many pictures as it offers for your card. No unlocker is part of this version."),
    ("light_estimate", NO_ESTIMATE),
    ("neutral_probe", NO_ESTIMATE),
    ("reflection_estimate", NO_ESTIMATE),
    ("fog_cap", NO_ESTIMATE),
    ("chroma_scrub", NO_ESTIMATE),
    ("mirror_light", NO_ESTIMATE),
    ("fps_line", "There is no line of its own: the small F3 panel shows the frame rate."),
    ("rain_range", "Always on: the fix is part of this version."),
];

/// Why an option of the settings cannot be changed.
fn of_option(key: &str) -> &'static str {
    match key {
        "hud_placement" => "The picture is not wider than 16:9, so the interface is at its edges already.",
        "hud_scale" => "At 3840x2160 the game draws the interface into the picture itself, so it cannot be scaled.",
        _ => LATER,
    }
}

/// Why a row of the menu's own file cannot be changed.
fn why(row: &str) -> &'static str {
    let always = ALWAYS.iter().find(|(of, _)| *of == row).map(|(_, why)| *why);
    always.or_else(|| super::at_once::why(row)).or_else(|| lighting::locked(row).then(|| lighting::locked_note(row).map(extra::name)).flatten()).unwrap_or(LATER)
}

/// Why a row does nothing in this program yet; none for one that works. The menu shows such a row dim, with this in place of its help, and changes
/// nothing.
pub(in crate::panels::f1) fn not_ready(s: &State, item: Item) -> Option<&'static str> {
    let ready = match item {
        Item::Opt(o) if !s.opts[o].ready => return Some(of_option(s.opts[o].def.key)),
        Item::Opt(_) => true,
        Item::Start(i) if !start(extra::STARTS[i].key) => return Some(why(extra::STARTS[i].key)),
        Item::Start(_) | Item::Neural(_) => true,
        // (What it needs that is not there is said by the row when it is chosen.)
        Item::Online(_) => true,
        Item::Bind(control) => super::mouse::there_is(super::mouse::CONTROLS[control].key),
        Item::KeybindPresets | Item::Folder(_) | Item::Mnk | Item::PadMap | Item::PadFind | Item::PadBind(_) => true,
        Item::Restart(_) | Item::ExportSave | Item::ImportSave | Item::AddPlayer | Item::SwitchPlayer | Item::ZipLogs => true,
        Item::See | Item::Text | Item::Console | Item::KeyboardDriving | Item::Profile | Item::ResetControls | Item::ResetAll => true,
        Item::Heap if extra::heap().is_none() => return Some("Only the driver of NVIDIA's cards has this."),
        Item::Heap | Item::AutoDetect => true,
        Item::Close | Item::SaveQuit | Item::SaveNow | Item::TrainerFold(_) | Item::TrainerTempt => true,
        // (Why it cannot act on this program, if it cannot, is the trainer's own note.)
        Item::Trainer(_) | Item::TrainerVehicle(_) => true,
        _ => false,
    };
    (!ready).then_some(LATER)
}

/// The same for a row of the menu's own file.
pub(in crate::panels::f1) fn start(row: &str) -> bool {
    !lighting::locked(row) && (WORKS.contains(&row) || row.starts_with("vibration_") || super::at_once::is(row) || super::begin::has(row) || super::ours::is(row))
}
