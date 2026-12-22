//! The start rows of F1 > Frame generation and F1 > Display and info that Darner
//! has and the base had not: each kept in the menu's own file and turned into
//! Darner's variable at the start (the environment goes first), and what two of
//! them prepare before the title starts (Darner's `play.rs`): the FSR 4 INT8
//! upscaler's folder and FORCE 3X ON RTX 40.

use std::path::{Path, PathBuf};

/// The rows: the menu file's key, Darner's variable, and the value it is set to
/// for a value kept (none: the default, nothing set).
pub(crate) const ROWS: &[(&str, &str, fn(&str) -> Option<&'static str>)] = &[
    ("fsr4_int8", "DARNER_FSR4_INT8", |v| (v == "1").then_some("1")),
    ("movie_gate", "DARNER_MOVIE_GATE", |v| (v == "1").then_some("1")),
    ("cutscene_gate", "DARNER_CUTSCENE_GATE", |v| (v == "1").then_some("1")),
    ("force_mfg_rtx40", "DARNER_FORCE_MFG_RTX40", |v| (v == "1").then_some("1")),
    ("what_limits_fps", "DARNER_ADVISOR", |v| (v == "1").then_some("1")),
    ("fps_line", "DARNER_FPS_LINE", |v| (v == "0").then_some("0")),
    ("tearing", "DARNER_TEARING", |v| (v == "0").then_some("0")),
    ("pace", "DARNER_PACE", |v| match v {
        "auto" => Some("auto"),
        "1" => Some("1"),
        "2" => Some("2"),
        "4" => Some("4"),
        _ => None,
    }),
    ("hdr_paper_white", "DARNER_HDR_PAPER_WHITE", |v| match v {
        "80" => Some("80"),
        "100" => Some("100"),
        "200" => Some("200"),
        "250" => Some("250"),
        "300" => Some("300"),
        "400" => Some("400"),
        "500" => Some("500"),
        _ => None,
    }),
    ("hdr_max_nits", "DARNER_HDR_MAX_NITS", |v| match v {
        "400" => Some("400"),
        "600" => Some("600"),
        "800" => Some("800"),
        "1000" => Some("1000"),
        "1500" => Some("1500"),
        "2000" => Some("2000"),
        "4000" => Some("4000"),
        _ => None,
    }),
    ("record_side", "DARNER_RECORD_SIDE", |v| (v == "1").then_some("1")),
    ("keep_awake", "DARNER_KEEP_AWAKE", |v| (v == "0").then_some("0")),
    ("screenshot_folder", "DARNER_SCREENSHOT_DIR", |v| match v {
        "pictures" => Some("pictures"),
        "captures" => Some("captures"),
        _ => None,
    }),
    ("achievements", "DARNER_ACHIEVEMENTS", |v| (v == "0").then_some("0")),
    ("pause_entries", "DARNER_PAUSE_ENTRIES", |v| (v == "0").then_some("0")),
    ("pause_idle", "DARNER_PAUSE_IDLE_SECS", |v| match v {
        "60" => Some("60"),
        "300" => Some("300"),
        _ => None,
    }),
    ("skip_start", "DARNER_SKIP_START", |v| (v == "1").then_some("1")),
    // F1 > Stats: the parts of the panel (Darner's), changed at once in the menu too.
    ("stats_see", "DARNER_PANEL_SEE", |v| match v {
        "25" => Some("25"),
        "50" => Some("50"),
        "75" => Some("75"),
        "100" => Some("100"),
        _ => None,
    }),
    ("stats_fps", "DARNER_PANEL_FPS", |v| (v == "0").then_some("0")),
    ("stats_game", "DARNER_PANEL_GAME", |v| (v == "0").then_some("0")),
    ("stats_picture", "DARNER_PANEL_PICTURE", |v| (v == "0").then_some("0")),
    ("stats_gpu", "DARNER_PANEL_GPU", |v| (v == "0").then_some("0")),
    ("stats_gpu_temp", "DARNER_PANEL_GPU_TEMP", |v| (v == "1").then_some("1")),
    ("stats_memory", "DARNER_PANEL_MEMORY", |v| (v == "0").then_some("0")),
    ("stats_cpu", "DARNER_PANEL_CPU", |v| (v == "0").then_some("0")),
    ("stats_specs", "DARNER_PANEL_SPECS", |v| (v == "0").then_some("0")),
    ("stats_graphs", "DARNER_PANEL_GRAPHS", |v| (v == "0").then_some("0")),
    ("stats_cost", "DARNER_PANEL_COST", |v| (v == "1").then_some("1")),
    ("dsp_gain", "DARNER_DSP_GAIN", |v| match v {
        "1.5" => Some("1.5"),
        "2" => Some("2"),
        "3" => Some("3"),
        "4" => Some("4"),
        _ => None,
    }),
];

/// Sets each row's variable from the menu's file (`value`), unless the
/// environment has it; then prepares what FSR 4 INT8 and FORCE 3X ask for.
/// `settings` is the title's settings file (frame generation's value is there).
pub fn apply(value: &dyn Fn(&str) -> Option<String>, settings: &Path) {
    for &(key, var, to) in ROWS {
        if std::env::var_os(var).is_some() {
            continue;
        }
        if let Some(to) = value(key).as_deref().and_then(to) {
            set(var, to);
            darner_hle::settings::set_by_menu(var);
            println!("settings       menu: {var}={to}");
        }
    }
    if on("DARNER_FORCE_MFG_RTX40") {
        force_mfg(darner_hle::settings::layer_value(settings, "frame_generation").as_deref());
    }
    if on("DARNER_FSR4_INT8") && std::env::var_os("DARNER_FSR_PATH").is_none_or(|v| v.is_empty()) {
        // AMD's folder as the layer finds it: `darner get-fsr`'s download, else `fsr\` beside.
        let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("fsr")));
        let amd = darner_gpu::ffx::amd_folder().or(beside);
        if let (Some(home), Some(amd)) = (home(), amd) {
            let dir = fsr4_int8_dir(&home, &amd);
            if dir != amd {
                set("DARNER_FSR_PATH", &dir.to_string_lossy());
            }
        }
    }
}

fn on(var: &str) -> bool {
    std::env::var_os(var).is_some_and(|v| v == "1")
}

fn set(var: &str, to: &str) {
    // SAFETY: at the start, before any thread of ours reads the environment.
    unsafe { std::env::set_var(var, to) };
}

/// Darner's home: `DARNER_HOME`, else `%LOCALAPPDATA%\darner`.
fn home() -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("DARNER_HOME").or_else(|| set("LOCALAPPDATA").map(|base| base.join("darner")))
}

/// F1's FORCE 3X ON RTX 40 (`DARNER_FORCE_MFG_RTX40=1`): MFG Unlocker on, and frame generation
/// at 3x where it was on at 2x (`kept`: the settings file's value). If the card gives fewer
/// frames, the layer keeps what it gives.
fn force_mfg(kept: Option<&str>) {
    if std::env::var_os("DARNER_MFG_UNLOCKER").is_none() {
        set("DARNER_MFG_UNLOCKER", "1");
        println!("settings       menu: DARNER_MFG_UNLOCKER=1 (FORCE 3X ON RTX 40)");
    }
    if let Some(to) = forced_generation(std::env::var("DARNER_FRAME_GENERATION").ok().as_deref(), kept) {
        set("DARNER_FRAME_GENERATION", to);
        println!("settings       menu: DARNER_FRAME_GENERATION={to} (FORCE 3X ON RTX 40)");
    }
}

/// The frame generation FORCE 3X asks for: 3x where it is 2x (the environment's,
/// else the settings file's), else nothing.
fn forced_generation(env: Option<&str>, kept: Option<&str>) -> Option<&'static str> {
    (env.or(kept).map(str::trim) == Some("2x")).then_some("3x")
}

/// The upscaler DLL F1's FSR 4 INT8 MODEL replaces.
const FSR_UPSCALER_FILE: &str = "amd_fidelityfx_upscaler_dx12.dll";

/// F1's FSR 4 INT8 MODEL (`DARNER_FSR4_INT8=1`): AMD's folder `amd` with its upscaler replaced by
/// the one the player put in `<home>\fsr4-int8` (not AMD's own build: never fetched or shipped).
/// Made as `<home>\amd-fidelityfx-int8`; without the player's file, `amd` as it is.
fn fsr4_int8_dir(home: &Path, amd: &Path) -> PathBuf {
    let theirs = home.join("fsr4-int8").join(FSR_UPSCALER_FILE);
    if !theirs.is_file() {
        println!("FSR 4 INT8 MODEL is on, but {} is not there: AMD's own upscaler is used.", theirs.display());
        return amd.to_path_buf();
    }
    let made = home.join("amd-fidelityfx-int8");
    let fill = || -> std::io::Result<()> {
        std::fs::create_dir_all(&made)?;
        for entry in std::fs::read_dir(amd)? {
            let entry = entry?;
            let name = entry.file_name();
            if !entry.file_type()?.is_file() || name.to_string_lossy().eq_ignore_ascii_case(FSR_UPSCALER_FILE) {
                continue;
            }
            let to = made.join(&name);
            if std::fs::metadata(&to).map(|m| m.len()).ok() != Some(entry.metadata()?.len()) {
                std::fs::copy(entry.path(), &to)?;
            }
        }
        let to = made.join(FSR_UPSCALER_FILE);
        if std::fs::metadata(&to).map(|m| m.len()).ok() != std::fs::metadata(&theirs).map(|m| m.len()).ok() {
            std::fs::copy(&theirs, &to)?;
        }
        Ok(())
    };
    match fill() {
        Ok(()) => {
            println!("upscaling      FSR 4 INT8 MODEL: the upscaler from {} (not AMD's own file)", theirs.display());
            made
        }
        Err(e) => {
            println!("FSR 4 INT8 MODEL: could not prepare {} ({e}); AMD's own upscaler is used.", made.display());
            amd.to_path_buf()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_row_sets_only_its_values_other_than_the_default() {
        let find = |key: &str| ROWS.iter().find(|r| r.0 == key).expect("a row").2;
        assert_eq!(find("fps_line")("1"), None);
        assert_eq!(find("fps_line")("0"), Some("0"));
        assert_eq!(find("pace")("auto"), Some("auto"));
        assert_eq!(find("pace")("3"), None);
        assert_eq!(find("pause_idle")("300"), Some("300"));
        assert_eq!(find("dsp_gain")("1.5"), Some("1.5"));
        assert_eq!(find("tearing")(""), None);
    }

    #[test]
    fn force_3x_raises_only_2x() {
        assert_eq!(forced_generation(None, Some("2x")), Some("3x"));
        assert_eq!(forced_generation(Some("2x"), Some("4x")), Some("3x"));
        assert_eq!(forced_generation(Some("4x"), Some("2x")), None);
        assert_eq!(forced_generation(None, Some("off")), None);
        assert_eq!(forced_generation(None, None), None);
    }

    #[test]
    fn the_int8_folder_is_amds_with_the_players_upscaler() {
        let root = std::env::temp_dir().join(format!("darner-fsr4-int8-{}", std::process::id()));
        let (home, amd) = (root.join("home"), root.join("amd"));
        std::fs::create_dir_all(&amd).unwrap();
        std::fs::write(amd.join("amd_fidelityfx_loader_dx12.dll"), b"loader").unwrap();
        std::fs::write(amd.join(FSR_UPSCALER_FILE), b"amd's").unwrap();
        // Without the player's file: AMD's folder as it is.
        assert_eq!(fsr4_int8_dir(&home, &amd), amd);
        std::fs::create_dir_all(home.join("fsr4-int8")).unwrap();
        std::fs::write(home.join("fsr4-int8").join(FSR_UPSCALER_FILE), b"the player's int8").unwrap();
        let made = fsr4_int8_dir(&home, &amd);
        assert_eq!(made, home.join("amd-fidelityfx-int8"));
        assert_eq!(std::fs::read(made.join(FSR_UPSCALER_FILE)).unwrap(), b"the player's int8");
        assert_eq!(std::fs::read(made.join("amd_fidelityfx_loader_dx12.dll")).unwrap(), b"loader");
        let _ = std::fs::remove_dir_all(&root);
    }
}
