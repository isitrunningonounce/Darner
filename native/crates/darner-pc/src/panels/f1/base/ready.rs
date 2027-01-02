//! Rows of the menu that nothing in this program answers yet. They are there, in their places and dim, and say so when chosen: none pretends to work.
/// What such a row says.
pub(crate) const LATER: &str = "Not in this version yet.";

/// What a row says of a value this program does not have for it.
pub(crate) const NO_VALUE: &str = "This version does not have that value yet.";

use super::super::look::Item;
use super::super::{State, extra, lighting};

/// What the rows of Darner's own controls say while TrueKeys has the keyboard and the mouse.
const TRUEKEYS: &str = "This is for Darner's own controls. TrueKeys has the keyboard and mouse now: its keys and options are in truekeys.ini.";

/// Such a row. (Not the buttons' pictures: TrueKeys draws a controller's as that row says.)
fn of_darners_controls(item: Item) -> bool {
    match item {
        // (TrueKeys' own keys are in the list, and those the window hears itself whoever has the keyboard.)
        Item::Bind(control) => {
            let key = super::mouse::CONTROLS[control].key;
            !darner_input::truekeys::there_is(key) && !super::mouse::is_own_hotkey(key)
        }
        Item::KeybindPresets | Item::KeyboardDriving | Item::Profile => true,
        Item::Start(i) => matches!(
            extra::STARTS[i].key,
            "mouse_capture" | "native_mouse" | "lmb_melee" | "menu_mouse" | "wheel_invert" | "mouse_linear_look" | "wheel_sensitivity"
                | "map_drag_invert" | "map_drag_sensitivity" | "map_key_speed" | "wheel_hold" | "bindings_only" | "lt_strength" | "rt_strength" | "strength_step"
        ),
        _ => false,
    }
}

/// Whether the menu leaves the row out unless somebody looks for it: with TrueKeys, those of Darner's own controls.
pub(in crate::panels::f1) fn left_out(item: Item) -> bool {
    darner_input::truekeys::on() && of_darners_controls(item)
}

/// Rows of the menu's own file that do what they say here: the menu's own, the figures of F9, and the mouse's.
const WORKS: &[&str] =
    &["launcher", "perf_overlay", "panel_shown", "menu_layout", "menu_scale", "menu_graphs", "picture_preset", "sensitivity", "invert_y", "vehicle_auto_center", "gas_rise", "cutscene_gate", "cutscene_bars", "view_notice", "view_key", "mod_keys", "f10_key", "quiet_behind", "car_sound_center", "fps_behind", "steam_game_tv", "skip_flight", "building_notice", "lt_strength", "rt_strength",
      "strength_step", "trigger_vibration_strength", "preload_workers", "ultrawide", "ultrawide_scale", "antilag2", "resolution_monitor"];

/// Rows whose question this program does not have: what it always does.
const ALWAYS: &[(&str, &str)] = &[
    ("movie_gate", "Always on: no pictures are generated for a film."),
    ("chroma_scrub", "Not needed: the specks are in light of the game's own that the light estimate drops here."),
    ("rain_range", "Always on: the fix is part of this version."),
];

/// The value such a row has here, whatever the menu's file keeps for the classic game: it is shown in place of that one.
pub(in crate::panels::f1) fn has_here(row: &str) -> Option<&'static str> {
    match row {
        "movie_gate" | "rain_range" => Some("1"),
        _ => None,
    }
}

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
    if left_out(item) {
        return Some(TRUEKEYS);
    }
    let ready = match item {
        Item::Opt(o) if !s.opts[o].ready => return Some(of_option(s.opts[o].def.key)),
        Item::Opt(_) => true,
        Item::Start(i) if !start(extra::STARTS[i].key) => return Some(why(extra::STARTS[i].key)),
        Item::Start(_) | Item::Neural(_) => true,
        // (What it needs that is not there is said by the row when it is chosen.)
        Item::Online(_) => true,
        // (With TrueKeys only its own rows come this far: `left_out`.)
        Item::Bind(control) => darner_input::truekeys::on() || super::mouse::there_is(super::mouse::CONTROLS[control].key),
        Item::KeyMap | Item::KeybindPresets | Item::Folder(_) | Item::Mnk | Item::PadMap | Item::PadFind | Item::PadBind(_) => true,
        Item::Export | Item::Import | Item::ExportControls | Item::ImportControls => true,
        Item::Restart(_) | Item::ExportSave | Item::ImportSave | Item::CommunitySave | Item::AddPlayer | Item::SwitchPlayer | Item::ZipLogs | Item::BugBundle | Item::PhonePhotos | Item::ShotName | Item::Benchmark | Item::TvGame => true,
        Item::See | Item::Text | Item::Console | Item::KeyboardDriving | Item::Profile | Item::ResetControls | Item::ResetAll => true,
        Item::Heap if extra::heap().is_none() => return Some("Only the driver of NVIDIA's cards has this."),
        Item::Heap | Item::AutoDetect => true,
        Item::Close | Item::SaveQuit | Item::SaveNow | Item::TrainerFold(_) | Item::TrainerTempt => true,
        // (Why it cannot act on this program, if it cannot, is the trainer's own note.)
        Item::Up | Item::Trainer(_) | Item::TrainerVehicle(_) => true,
    };
    (!ready).then_some(LATER)
}

/// The same for a row of the menu's own file.
pub(in crate::panels::f1) fn start(row: &str) -> bool {
    !lighting::locked(row) && (WORKS.contains(&row) || row.starts_with("vibration_") || super::at_once::is(row) || super::begin::has(row) || super::ours::is(row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buttons_pictures_can_be_chosen_with_truekeys_too() {
        let of = |key: &str| of_darners_controls(Item::Start(extra::STARTS.iter().position(|s| s.key == key).expect("a row")));
        // Its own keys are in the list; what only Darner's controls have is not.
        let bind = |key: &str| of_darners_controls(Item::Bind(super::super::mouse::CONTROLS.iter().position(|c| c.key == key).expect("a row")));
        assert!(!bind("reload") && !bind("interact") && bind("walk") && bind("sprint"));
        assert!(!of("prompts") && of("mouse_capture") && of("map_key_speed"));
    }

    #[test]
    fn darners_own_hotkeys_stay_when_truekeys_has_the_keyboard() {
        let left_out = |key: &str| {
            let i = super::super::mouse::CONTROLS.iter().position(|m| m.key == key).expect("a row");
            of_darners_controls(Item::Bind(i))
        };
        assert!(left_out("sprint"), "TrueKeys has the game's bindings");
        assert!(
            !["screenshot", "show_menu", "show_limits", "show_stats", "show_fps", "show_panels"].iter().any(|row| left_out(row)),
            "Darner's own hotkeys are read in the window and keep their rows"
        );
    }
}
