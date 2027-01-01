//! Rows of the menu's own file that a part of this program reads when it begins, from the variable that is its switch: the menu's file says it unless
//! somebody has said it outside. They count from the next start on.
use std::collections::BTreeMap;
use std::path::Path;

/// The rows, the variables, and what the variable gets for a value of the row where that is another text.
const ROWS: &[(&str, &str, &[(&str, &str)])] = &[
    ("hdr_paper_white", "DARNER_HDR_PAPER_WHITE", &[]),
    ("hdr_max_nits", "DARNER_HDR_MAX_NITS", &[]),
    ("perf_overlay", "DARNER_PERF_OVERLAY", &[]),
    ("cutscene_bars", "DARNER_CUTSCENE_BARS", &[]),
    ("aniso", "DARNER_ANISO", &[]),
    ("tearing", "DARNER_NO_TEARING", &[("0", "1"), ("1", "0")]),
    ("achievements", "DARNER_ACHIEVEMENTS", &[]),
    ("pause_entries", "DARNER_PAUSE_ENTRIES", &[]),
    ("fast_sim", "DARNER_FAST_SIM", &[]),
    ("sun_shadows_far", "DARNER_SUN_SHADOWS_FAR", &[("auto", "")]),
    ("dlc_owned", "DARNER_DLC_OWNED", &[]),
    ("record_guard", "DARNER_RECORD_GUARD", &[]),
    ("recording_threads", "DARNER_SUBRENDER_WORKERS", &[("title", "5")]),
    ("stream_budget", "DARNER_STREAM_BUDGET_MB", &[]),
    ("prompts", "DARNER_PROMPTS", &[]),
    ("pc_controls", "DARNER_PC_CONTROLS", &[]),
    ("dualsense", "DARNER_DUALSENSE", &[]),
    ("ds_triggers", "DARNER_DS_TRIGGERS", &[]),
    ("ds_haptics", "DARNER_DS_HAPTICS", &[]),
    ("map_key_speed", "DARNER_KEY_STICK_MENU", &[]),
    ("mfg_unlocker", "DARNER_MFG_UNLOCKER", &[]),
    ("force_mfg_rtx40", "DARNER_FORCE_MFG_RTX40", &[]),
    ("job_split", "DARNER_PC_JOB_SPLIT", &[]),
    ("fg_backend", "DARNER_FG_BACKEND", &[("auto", ""), ("ngx", ""), ("darner", "ngx")]),
];

/// What the row "Controls" asks of the parts that read pads and keys.
const CONTROLS: &[(&str, &[(&str, &str)])] =
    &[("mnk", &[("DARNER_MNK", "1"), ("DARNER_NO_PADS", "1")]), ("pad", &[("DARNER_MNK", "0")]), ("dualsense", &[("DARNER_MNK", "0"), ("DARNER_DUALSENSE", "1"), ("DARNER_PROMPTS", "playstation")])];

pub(crate) fn has(row: &str) -> bool {
    row == "controls" || ROWS.iter().any(|r| r.0 == row)
}

/// What the row's variable gets.
fn said(row: usize, value: &str) -> String {
    let (.., texts) = ROWS[row];
    texts.iter().find(|(of, _)| *of == value).map_or(value, |(_, text)| text).to_owned()
}

/// Sets a variable that nobody has set outside.
fn give(variable: &'static str, value: &str, why: &str) {
    if std::env::var_os(variable).is_some_and(|v| !v.is_empty()) && !super::super::by_menu(variable) {
        return;
    }
    tracing::info!("menu: {why}: {variable}={value}");
    // SAFETY: Windows has a lock of its own for these.
    unsafe { std::env::set_var(variable, value) };
    super::super::set_by_menu(variable);
}

/// What the menu's file kept of a DualSense's triggers before they had numbers, and a strength for each trigger in each place, said the way it is said
/// now. The file is written once.
fn with_todays_names(settings: &Path, mut kept: BTreeMap<String, String>) -> BTreeMap<String, String> {
    if !today(&mut kept) {
        return kept;
    }
    let text: String = kept.iter().map(|(k, x)| format!("{k} = {x}\n")).collect();
    if let Err(why) = super::super::save(&super::super::menu_path(settings), &text) {
        tracing::info!("menu: its file could not be written: {why}");
    }
    kept
}

/// Whether something of it was said in the old way.
fn today(kept: &mut BTreeMap<String, String>) -> bool {
    let number = |word: &str| match word {
        "strong" => Some("10"),
        "medium" => Some("7"),
        "weak" => Some("3"),
        "off" => Some("off"),
        _ => None,
    };
    let mut old = false;
    if let Some(level) = kept.get("ds_trigger_strength").filter(|word| *word != "off").and_then(|word| number(word)) {
        kept.insert("ds_trigger_strength".into(), level.into());
        old = true;
    }
    for (was, are) in [("ds_trigger_strength_left", ["ds_aim_trigger", "ds_brake_trigger"]), ("ds_trigger_strength_right", ["ds_shoot_trigger", "ds_gas_trigger"])] {
        let Some(word) = kept.remove(was) else { continue };
        old = true;
        for (row, level) in are.into_iter().filter_map(|row| Some((row, number(&word)?))) {
            kept.entry(row.into()).or_insert_with(|| level.into());
        }
    }
    old
}

/// Before those parts begin: the rows as the menu's file has them.
pub(crate) fn rows(settings: &Path) {
    let kept = with_todays_names(settings, super::super::menu_values(settings));
    for (i, &(row, variable, _)) in ROWS.iter().enumerate() {
        if let Some(value) = kept.get(row) {
            give(variable, &said(i, value), &format!("{row} is kept"));
        }
    }
    let controls = kept.get("controls").and_then(|value| CONTROLS.iter().find(|(of, _)| of == value));
    for (variable, value) in controls.map_or(&[][..], |(_, all)| all) {
        give(variable, value, "controls is kept");
    }
    // (Without pads they stay on, or nothing would be left to play with.)
    if controls.is_none_or(|(of, _)| *of != "mnk") && darner_input::kept_in_controls_ini("enabled").is_some_and(|on| matches!(on.trim(), "0" | "off" | "false")) {
        give("DARNER_MNK", "0", "mouse and keyboard are off");
    }
    crate::engine::budget::configure(kept.get("ultrawide").map(String::as_str), kept.get("ultrawide_scale").map(String::as_str));
    super::at_once::begins(&kept);
    crate::render::vipt::begins(kept.get("vipt").is_some_and(|v| v == "1"));
    crate::screenshot::set_names(kept.get(super::super::look::SHOT_NAME).map(String::as_str));
    crate::settings::say_the_view(kept.get("view_notice").is_none_or(|v| v != "0"));
    crate::panels::building::tell(kept.get("building_notice").is_none_or(|v| v != "0"));
    crate::settings::let_f7(kept.get("view_key").is_none_or(|v| v != "0"));
    crate::panels::let_panel_keys(kept.get("mod_keys").is_none_or(|v| v != "0"));
    crate::panels::let_f10(kept.get("f10_key").is_none_or(|v| v != "0"));
    super::super::look::quiet_behind(kept.get("quiet_behind").is_some_and(|v| v == "1"));
    darner_sound::car_center(kept.get("car_sound_center").is_some_and(|v| v == "1"));
    crate::render::behind::limit(kept.get("fps_behind").and_then(|v| v.parse().ok()));
    crate::engine::arrival::leave_out(kept.get("skip_flight").is_some_and(|v| v == "1"));
    if let Some(mode) = kept.get("antilag2").and_then(|v| v.parse::<u32>().ok()) {
        crate::render::antilag::set_mode(mode);
    }
    crate::television::copy::choose(kept.get("tv_game").map(std::path::Path::new));
    crate::television::switch(kept.get("steam_game_tv").is_some_and(|v| v == "1"));
    crate::render::generate::rest_in_cutscenes(kept.get("cutscene_gate").is_some_and(|v| v == "1"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_kept_of_the_triggers_is_said_the_new_way_once() {
        let of = |lines: &[(&str, &str)]| lines.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())).collect::<BTreeMap<_, _>>();
        let mut kept = of(&[("ds_trigger_strength", "medium"), ("ds_trigger_strength_left", "weak"), ("ds_trigger_strength_right", "off"), ("ds_gas_trigger", "4"), ("engine", "native")]);
        assert!(today(&mut kept));
        assert_eq!(kept, of(&[("ds_trigger_strength", "7"), ("ds_aim_trigger", "3"), ("ds_brake_trigger", "3"), ("ds_shoot_trigger", "off"), ("ds_gas_trigger", "4"), ("engine", "native")]));
        assert!(!today(&mut kept) && !today(&mut of(&[("ds_trigger_strength", "off")])) && !today(&mut of(&[])));
    }

    #[test]
    fn rows_are_there_and_say_what_the_parts_read() {
        assert!(super::super::super::extra::start("controls").is_some());
        for (row, ..) in ROWS {
            assert!(super::super::super::extra::start(row).is_some(), "{row}");
        }
        let of = |row: &str, value| said(ROWS.iter().position(|r| r.0 == row).unwrap(), value);
        // (`ngx` in the file is from builds whose automatic was called so.)
        assert_eq!(["auto", "ngx", "darner", "streamline"].map(|v| of("fg_backend", v)), ["", "", "ngx", "streamline"]);
        assert_eq!((of("tearing", "0"), of("recording_threads", "title"), of("stream_budget", "3000")), ("1".into(), "5".into(), "3000".into()));
    }
}
