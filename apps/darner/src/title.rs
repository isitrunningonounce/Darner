//! The game's own files as a start needs them: whose they are (`MicrosoftGame.config`), and where its settings and lists of pipelines are kept.

use std::path::Path;

use anyhow::Result;

use crate::Console;

/// The title beside `exe`, from its manifest (a missing one leaves id 0 and no
/// storage quota).
fn title_of(exe: &Path) -> darner_hle::runtime::Title {
    manifest_title(title_dir_of(exe))
}

/// The title from the manifest in `title_dir`. Without one (or without a title id or a storage
/// quota in it) the title's own values stand in, with a warning: with id 0 and no storage the
/// title stopped at start in two players' runs (#1158, its pack cache's config could not be
/// read or made).
fn manifest_title(title_dir: &Path) -> darner_hle::runtime::Title {
    const TITLE_ID: u32 = 0x7952_987A;
    const STORAGE_MB: u64 = 2048;
    let path = title_dir.join("MicrosoftGame.config");
    let manifest = std::fs::read_to_string(&path).unwrap_or_default();
    let mut title = darner_hle::runtime::Title::from_manifest(&manifest);
    if title.id == 0 || title.storage_bytes == 0 {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            tracing::warn!(
                path = %path.display(),
                found = !manifest.is_empty(),
                "MicrosoftGame.config missing or without TitleId / storage size beside the game: the title's own values stand in (the file belongs in the game folder)"
            );
        });
        if title.id == 0 {
            title.id = TITLE_ID;
        }
        if title.storage_bytes == 0 {
            title.storage_bytes = STORAGE_MB << 20;
        }
    }
    title
}

/// The title's settings file (`settings.ini` in its data folder).
fn title_settings(cfg: &darner_core::Config, title: &darner_hle::runtime::Title) -> std::path::PathBuf {
    cfg.data_dir.join(format!("{:08X}", title.id)).join("settings.ini")
}

/// The folder earlier runs of the title at `exe` kept its pipelines in ([`pipelines_dir`]); without `exe`, `DARNER_PIPELINE_CACHE_DIR`, else the
/// cache's `pipelines`.
pub(crate) fn pipelines_for(exe: Option<&Path>) -> Result<std::path::PathBuf> {
    let cfg = darner_core::Config::load()?;
    let settings = exe.map_or_else(std::path::PathBuf::new, |exe| title_settings(&cfg, &title_of(exe)));
    pipelines_dir(&cfg, &settings)
}

/// The folder compiled pipelines are kept in: `DARNER_PIPELINE_CACHE_DIR`,
/// else `pipeline_cache_dir` of the title's settings file (read here, before
/// the title starts), else the cache's `pipelines`. A folder asked for that
/// is inside the source tree or cannot be made is said once, and the
/// cache's is used.
fn pipelines_dir(cfg: &darner_core::Config, settings: &Path) -> Result<std::path::PathBuf> {
    use darner_core::config::{PipelinesFrom, cache_dir_at, pipelines_override};
    let setting = darner_hle::settings::layer_value(settings, "pipeline_cache_dir");
    let env = std::env::var_os("DARNER_PIPELINE_CACHE_DIR");
    if let Some((dir, from)) = pipelines_override(env.as_deref(), setting.as_deref()) {
        let by = match from {
            PipelinesFrom::Env => "DARNER_PIPELINE_CACHE_DIR".to_owned(),
            PipelinesFrom::Settings => format!("pipeline_cache_dir in {}", settings.display()),
        };
        match cache_dir_at(&dir) {
            Ok(dir) => {
                let fixed = from == PipelinesFrom::Env && pipelines_override(None, setting.as_deref()).is_some();
                println!(
                    "pipelines      kept in {} (from {by}){}",
                    dir.display(),
                    if fixed { "; fixed by the environment: pipeline_cache_dir (DARNER_PIPELINE_CACHE_DIR)" } else { "" }
                );
                return Ok(dir);
            }
            Err(e) => tracing::warn!(
                "pipeline cache: {} (from {by}) cannot be used ({e:#}); the cache's pipelines folder is used",
                dir.display()
            ),
        }
    }
    cfg.cache_subdir("pipelines")
}

/// The title's settings file (`settings.ini` beside its storage folder in the data folder),
/// whose options the menu writes; `None` without a data folder.
pub(crate) fn settings_file(exe: &Path) -> Option<std::path::PathBuf> {
    let cfg = darner_core::Config::load().ok()?;
    let title = manifest_title(title_dir_of(exe));
    let storage = cfg.data_subdir(&format!("{:08X}/storage", title.id)).ok()?;
    Some(storage.with_file_name("settings.ini"))
}

/// No output size chosen: the monitor's, where it is smaller than the title's 3840x2160.
#[cfg(windows)]
pub(crate) fn fit_to_monitor(settings: &Path, console: Option<Console>) {
    let given = console.map(|console| matches!(console, Console::SeriesS));
    let small = given.or_else(|| darner_hle::settings::chosen_console(settings)).unwrap_or_else(|| matches!(console_by_card(), Console::SeriesS));
    darner_hle::settings::fit_resolution_to_monitor(settings, small, monitor_size());
}

#[cfg(windows)]
fn monitor_size() -> Option<(u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    // SAFETY: plain data.
    let mut mode: DEVMODEW = unsafe { std::mem::zeroed() };
    mode.dmSize = size_of::<DEVMODEW>() as u16;
    // SAFETY: the primary display (null name) into a sized structure.
    let ok = unsafe { EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut mode) } != 0;
    (ok && mode.dmPelsWidth > 0 && mode.dmPelsHeight > 0).then_some((mode.dmPelsWidth, mode.dmPelsHeight))
}

/// A start that names no console: a Series S on a card of 8 GB or less, else a Series X.
#[cfg(windows)]
fn console_by_card() -> Console {
    let (series_s, mb) = darner_gpu::smallcard::console_for_card();
    match mb {
        Some(mb) if series_s => {
            println!("console        Series S: the card has {mb} MB, 8 GB or less (F1 > Picture > Console chooses another)");
            Console::SeriesS
        }
        _ => Console::SeriesX,
    }
}

/// The folder of the title's executable, its drive G:. A bare file name (`darner run
/// game.exe` typed in the game's folder) has an empty parent, not none: that would map
/// G: to no folder at all, and the title, missing `G:\\appdata0.rpf`, stops at start.
fn title_dir_of(exe: &Path) -> &Path {
    exe.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

#[cfg(test)]
#[test]
fn a_missing_manifest_gets_the_titles_own_id_and_storage() {
    let t = manifest_title(Path::new(r"C:\no\such\folder"));
    assert_eq!((t.id, t.storage_bytes), (0x7952_987A, 2048 << 20));
}

#[cfg(test)]
#[test]
fn a_bare_exe_name_is_in_the_folder_it_is_started_from() {
    assert_eq!(title_dir_of(Path::new("game.exe")), Path::new("."));
    assert_eq!(title_dir_of(Path::new(r"C:\Games\X\game.exe")), Path::new(r"C:\Games\X"));
    assert_eq!(title_dir_of(Path::new(r".\game.exe")), Path::new("."));
}
