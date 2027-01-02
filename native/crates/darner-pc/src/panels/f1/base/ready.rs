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

/// The reasons of this file and of `crate::rows` as the code says them, each with its key in the catalog.
const SAID: &[(&str, &str)] = &[
    ("Work that the game keeps waits for its own textures, not for all.", "ready.always.bake_flush"),
    ("Queues wait for each other on the card, not on the processor.", "ready.always.card_steps"),
    ("Constants are read where the game wrote them.", "ready.always.constants"),
    ("Only the few pictures the game itself reads are copied back.", "ready.always.copies_back"),
    ("Constants and copies run on the card in the order the game gave them.", "ready.always.fill_order"),
    ("Always on: no pictures are generated for a film.", "ready.always.film"),
    ("There is one list, the one the game records. No second one is made from it.", "ready.always.lists"),
    ("The game writes straight into the card's memory. The renderer needs that and has no other way.", "ready.always.memory_write"),
    ("Always on: the fix is part of this version.", "ready.always.rain"),
    ("The game's own threads record the card's lists, and its own thread hands them over in order.", "ready.always.relay"),
    ("The game's own thread for it hands the lists over, beside the one that records.", "ready.always.submit"),
    ("No Windows views of the memory are made or cut, so there is nothing to freeze at.", "ready.always.views"),
    ("The card reads the game's memory where it is; nothing is copied for it first.", "ready.always.where_it_is"),
    ("For processors made of two parts with a cache each, such as a Ryzen 9 with 12 or 16 cores. Here there is nothing to choose.", "ready.cores"),
    ("The picture is not wider than 16:9, so the interface is at its edges already.", "ready.hud_placement"),
    ("At 3840x2160 the game draws the interface into the picture itself, so it cannot be scaled.", "ready.hud_scale"),
    ("Not in this version yet.", "ready.later"),
    ("This version does not have that value yet.", "ready.no_value"),
    ("Not needed: the specks are in light of the game's own that the light estimate drops here.", "ready.not_needed.chroma"),
    ("Changes of a texture's layout name exactly what they wait for. Those of memory wait for everything, as the game asks: it does not say for what.", "ready.nothing.barriers"),
    ("The finished programs have the depth test the game's have. Nothing is translated while it runs.", "ready.nothing.depth"),
    ("Each of the game's indirect draws goes to the card by itself, with nothing translated that could be shared.", "ready.nothing.indirect"),
    ("The game's lists are not cut into parts, so there are none to join. What follows without a wait goes to the card in one call.", "ready.nothing.join"),
    ("Memory is not compared to find changes: the card works in the game's own.", "ready.nothing.memory_compare"),
    ("Textures are not looked through once a frame: they go to the card from a thread of their own, on its copy queue.", "ready.nothing.texture_budget"),
    ("A draw waits, 50 ms at most, only for a texture whose result the game keeps. Without the wait such a picture would stay wrong.", "ready.nothing.texture_wait"),
    ("Only the driver of NVIDIA's cards has this.", "ready.nvidia_only"),
    ("Works with Resolution 2560x1440 only. At any other Resolution, that one is the shape: leave this on 16:9.", "ready.shape.resolution"),
    ("Works with the Series X settings only (Console).", "ready.shape.series_x"),
    ("This is for Darner's own controls. TrueKeys has the keyboard and mouse now: its keys and options are in truekeys.ini.", "ready.truekeys"),
];

/// A reason in the player's language. (A key, or what is not in the table, stays as it is.)
pub(in crate::panels::f1) fn shown(why: &'static str) -> &'static str {
    SAID.iter().find(|(said, _)| *said == why).map_or(why, |(_, key)| extra::name(key))
}

/// Why a row does nothing in this program yet; none for one that works. The menu shows such a row dim, with this in place of its help, and changes
/// nothing.
pub(in crate::panels::f1) fn not_ready(s: &State, item: Item) -> Option<&'static str> {
    reason(s, item).map(shown)
}

fn reason(s: &State, item: Item) -> Option<&'static str> {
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
    fn every_reason_is_in_the_catalog_as_the_code_says_it() {
        let english = |key: &str| darner_core::i18n::in_english(|| darner_core::i18n::lookup(key));
        for (said, key) in SAID {
            assert_eq!(english(key), Some(*said), "{key}");
        }
        let rows = WORKS.iter().copied().chain(extra::STARTS.iter().map(|s| s.key));
        let reasons = rows
            .filter_map(crate::rows::about)
            .filter_map(|row| match row.does {
                crate::rows::Does::Always(why) | crate::rows::Does::Nothing(why) => Some(why),
                crate::rows::Does::Now(_) => None,
            })
            .chain(ALWAYS.iter().map(|(_, why)| *why))
            .chain(["hud_placement", "hud_scale", ""].map(of_option))
            .chain([LATER, NO_VALUE, TRUEKEYS]);
        for why in reasons {
            assert!(SAID.iter().any(|(said, _)| *said == why), "{why}");
        }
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
