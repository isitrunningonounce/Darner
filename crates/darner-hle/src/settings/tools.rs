//! Darner's F1 Tools tab (its `host/menu.rs`): the Darner and shader cache folders
//! (`darner_core::folders`), and its actions (on the action bar under every tab, `super::look`):
//! reset all, export and import the game's save (`crate::save_share`), auto-detect run again with its list of changes and UNDO (`crate::rig`),
//! zip the logs for a bug report (this build's `darner zip-logs`), close, save and close the game,
//! save and restart, save. The first start's auto-detect offer is here too
//! ([`first_start_auto_detect`]). The look (`super::look`) draws the rows and the lists.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::{State, menu};
use crate::rig;

fn t(key: &str) -> &str {
    darner_core::i18n::text(key)
}

fn say(s: &mut State, note: impl Into<String>) {
    s.menu.note = Some(note.into());
}

// ---------------------------------------------------------------- folders

/// The two folder rows: the Darner folder (`false`) and the shader cache folder (`true`).
fn folder_var(cache: bool) -> &'static str {
    if cache { darner_core::folders::CACHE } else { darner_core::folders::HOME }
}

/// The PC's fixed drives (no USB sticks, network or CD drives) and their free space in GB.
fn fixed_drives() -> Vec<(char, u64)> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    let mut all = Vec::new();
    for i in 0..26u8 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i) as char;
        let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
        // SAFETY: a NUL-terminated root path of ours.
        if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
            continue;
        }
        let mut free = 0u64;
        // SAFETY: as above; one out value of ours, the others may be null.
        if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
            continue;
        }
        all.push((letter, free >> 30));
    }
    all
}

/// The folder the file names for a row, empty for the default.
pub(super) fn folder_picked(cache: bool) -> String {
    darner_core::folders::value(&darner_core::folders::read(), folder_var(cache)).unwrap_or("").to_owned()
}

/// The choices of a folder row, `(value, shown)`: the default, then a folder on each fixed drive
/// with its free space (`X:\darner`, or `X:\darner-cache` for the cache), and the picked one if
/// it is none of those. The drives are looked at once a run.
pub(super) fn folder_choices(cache: bool) -> Vec<(String, String)> {
    static DRIVES: OnceLock<Vec<(char, u64)>> = OnceLock::new();
    let mut all = vec![(String::new(), t(if cache { "look.cache_folder.default" } else { "look.home_folder.default" }).to_owned())];
    for &(letter, free_gb) in DRIVES.get_or_init(fixed_drives) {
        let path = if cache { format!("{letter}:\\darner-cache") } else { format!("{letter}:\\darner") };
        let shown = darner_core::i18n::format("look.folder.free", &[&path, &free_gb]);
        all.push((path, shown));
    }
    let picked = folder_picked(cache);
    if !picked.is_empty() && !all.iter().any(|(v, _)| v.eq_ignore_ascii_case(&picked)) {
        all.push((picked.clone(), picked));
    }
    all
}

/// The index of the picked folder in [`folder_choices`].
pub(super) fn folder_at(cache: bool, choices: &[(String, String)]) -> usize {
    let picked = folder_picked(cache);
    choices.iter().position(|(v, _)| v.eq_ignore_ascii_case(&picked)).unwrap_or(0)
}

/// Whether a variable set in Windows fixes the row.
pub(super) fn folder_fixed(cache: bool) -> bool {
    darner_core::folders::outside(folder_var(cache))
}

/// The folders this run uses: the Darner folder and the shader cache.
fn folders_in_use() -> (PathBuf, Option<PathBuf>) {
    let home = darner_core::folders::home().unwrap_or_default();
    (home, darner_core::Config::load().ok().map(|c| c.cache_dir))
}

/// The folder in use for a row, for its help.
pub(super) fn folder_in_use(cache: bool) -> String {
    let (home, cache_dir) = folders_in_use();
    if cache { cache_dir.map(|c| c.display().to_string()).unwrap_or_default() } else { home.display().to_string() }
}

/// Whether the pick waits for the next start (it is not the folder in use).
pub(super) fn folder_pending(cache: bool) -> bool {
    let picked = folder_picked(cache);
    let now = folder_in_use(cache);
    let default = if cache {
        darner_core::folders::home().map(|h| h.join(darner_core::folders::CACHE_IN_HOME))
    } else {
        darner_core::folders::default_home()
    };
    let wanted = if picked.is_empty() { default.map(|d| d.display().to_string()).unwrap_or_default() } else { picked };
    !wanted.trim_end_matches('\\').eq_ignore_ascii_case(now.trim_end_matches('\\'))
}

/// The row set to `value` (empty: the default) and written to `folders.txt` at once, with the
/// folders in use for the next start to move from.
pub(super) fn set_folder(s: &mut State, cache: bool, value: &str) {
    if folder_fixed(cache) {
        say(s, darner_core::i18n::format("look.folder.fixed", &[&folder_var(cache)]));
        return;
    }
    if folder_picked(cache).eq_ignore_ascii_case(value) {
        return;
    }
    let (home, cache_dir) = folders_in_use();
    match darner_core::folders::save_picks(&[(folder_var(cache), value.to_owned())], &home, cache_dir.as_deref()) {
        Ok(()) => {
            println!("settings       menu: {} -> {} at the next start (folders.txt)", folder_var(cache), if value.is_empty() { "default" } else { value });
            say(s, t("look.folder.saved"));
        }
        Err(e) => {
            println!("settings       menu: folders.txt not written ({e})");
            say(s, t("look.folder.failed"));
        }
    }
}

// ---------------------------------------------------------------- the lists

/// A list shown in place of the tab's rows: IMPORT SAVE's saves, or what AUTO-DETECT changed.
pub(super) enum List {
    /// The saves in `Saves`, then BACK; Enter twice on one imports it.
    Import { names: Vec<String>, at: usize, armed: bool },
    Auto(AutoDone),
    /// KEYBIND PRESETS (`super::keybinds`).
    Keybinds(super::keybinds::Page),
}

/// What "AUTO-DETECT: RUN AGAIN" did: UNDO, one line per change (old -> new, and whether the
/// old value was the player's or auto-detect's), the one-line summary, then BACK, picked at first
/// so a stray Enter undoes nothing. UNDO is kept until the list is left or F1 closes.
pub(super) struct AutoDone {
    changes: Vec<rig::Change>,
    summary: String,
    /// The mark's value before (`None`: none).
    mark_before: Option<String>,
    at: usize,
}

impl AutoDone {
    const UNDO: usize = 0;

    fn len(&self) -> usize {
        3 + self.changes.len().max(1)
    }

    fn back(&self) -> usize {
        self.len() - 1
    }
}

static LIST: Mutex<Option<List>> = Mutex::new(None);

fn list() -> std::sync::MutexGuard<'static, Option<List>> {
    LIST.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a list is shown.
pub(super) fn list_open() -> bool {
    list().is_some()
}

/// The list goes (F1 closed: UNDO lasts until then).
pub(super) fn close_list() {
    *list() = None;
}

/// A list as the look draws it.
pub(super) struct ListView {
    pub(super) title: String,
    /// `(label, value)` of each line.
    pub(super) rows: Vec<(String, String)>,
    pub(super) picked: usize,
    pub(super) about_title: String,
    pub(super) about: String,
}

/// The list shown, if one is.
pub(super) fn list_view(s: &State) -> Option<ListView> {
    let guard = list();
    match guard.as_ref()? {
        List::Import { names, at, .. } => {
            let mut rows: Vec<(String, String)> = names.iter().map(|n| (n.clone(), String::new())).collect();
            if names.is_empty() {
                rows.push((t("look.import_save.none").to_owned(), String::new()));
            }
            let back = rows.len();
            rows.push((t("look.list.back").to_owned(), String::new()));
            Some(ListView {
                title: t("look.import_save.title").to_owned(),
                rows,
                picked: if names.is_empty() { back } else { *at },
                about_title: t("look.import_save.title").to_owned(),
                about: t("look.import_save.pick_about").to_owned(),
            })
        }
        List::Auto(done) => {
            let mut rows = vec![(t("look.auto.undo").to_owned(), String::new())];
            if done.changes.is_empty() {
                rows.push((t("look.auto.same").to_owned(), String::new()));
            }
            for c in &done.changes {
                let was = match c.was {
                    rig::Origin::Player => format!(" ({})", t("look.auto.yours")),
                    rig::Origin::Auto => format!(" ({})", t("look.auto.auto")),
                    rig::Origin::Unset => String::new(),
                };
                let value = format!("{}{was} -> {}", shown(s, c.key, c.old.as_deref()), shown(s, c.key, Some(c.new)));
                rows.push((row_label(s, c.key), value));
            }
            rows.push((done.summary.clone(), String::new()));
            rows.push((t("look.list.back").to_owned(), String::new()));
            Some(ListView {
                title: t("look.auto.title").to_owned(),
                rows,
                picked: done.at,
                about_title: t("look.auto.title").to_owned(),
                about: t("look.auto.list_about").to_owned(),
            })
        }
        List::Keybinds(page) => Some(super::keybinds::view(page)),
    }
}

/// A key pressed while a list is shown.
pub(super) fn list_act(s: &mut State, act: u32) {
    use super::menu::{BACK, CONFIRM, DOWN, UP};
    let mut guard = list();
    let Some(open) = guard.as_mut() else { return };
    let step = |at: usize, n: usize| {
        if act & UP != 0 {
            (at + n - 1) % n
        } else if act & DOWN != 0 {
            (at + 1) % n
        } else {
            at
        }
    };
    // KEYBIND PRESETS: back from a preset's page goes to the list, not out.
    if let List::Keybinds(page) = open {
        if !super::keybinds::act(s, page, act) {
            *guard = None;
        }
        return;
    }
    if act & BACK != 0 {
        *guard = None;
        return;
    }
    match open {
        List::Keybinds(_) => {}
        List::Import { names, at, armed } => {
            let n = names.len() + 1;
            if names.is_empty() {
                if act & CONFIRM != 0 {
                    *guard = None;
                }
                return;
            }
            if act & (UP | DOWN) != 0 {
                *at = step(*at, n);
                *armed = false;
            } else if act & CONFIRM != 0 {
                if *at == names.len() {
                    *guard = None;
                } else if !*armed {
                    *armed = true;
                    say(s, t("look.import_save.again"));
                } else {
                    let name = names[*at].clone();
                    *armed = false;
                    drop(guard);
                    import_save(s, &name);
                }
            }
        }
        List::Auto(done) => {
            if act & (UP | DOWN) != 0 {
                done.at = step(done.at, done.len());
            } else if act & CONFIRM != 0 {
                if done.at == done.back() {
                    *guard = None;
                } else if done.at == AutoDone::UNDO {
                    let Some(List::Auto(done)) = guard.take() else { return };
                    drop(guard);
                    undo_auto(s, done);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- actions

/// RESET ALL TO PLAY DEFAULTS: every setting of this menu back to its default (the title's
/// settings, the console and the start options); the game's saves, the menu's own look and the
/// folders stay. The auto-detect mark goes too, so the next start offers its picks again (as
/// Darner's reset, which deletes its settings file).
pub(super) fn reset_all(s: &mut State) {
    for o in 0..s.opts.len() {
        if s.opts[o].env.is_none() {
            let def = s.opts[o].def;
            let texts: Vec<&str> = def.choices.iter().map(|c| c.text).collect();
            if let Some(to) = reset_pick(def.key, &texts) {
                menu::change(s, o, to);
            }
        }
    }
    for (i, start) in super::extra::STARTS.iter().enumerate() {
        if matches!(start.key, "graphics_preset" | "panel_shown") || super::extra::fixed(i) {
            continue;
        }
        let default = if start.key == "panel_scale" { start.values.iter().position(|(v, _)| *v == "100").unwrap_or(0) } else { 0 };
        if super::extra::current(s, i) != default {
            super::extra::set(s, i, default);
        }
    }
    if !menu::console_fixed() {
        menu::set_value(s, "console", None);
    }
    menu::set_value(s, rig::AUTO_KEY, None);
    menu::set_value(s, rig::OFFERED_KEY, None);
    println!("settings       menu: every setting reset to its default");
    say(s, t("look.reset_all.done"));
}

/// What RESET ALL makes option `key` (its choices' texts `choices`): `None` keeps the
/// player's value, `Some(None)` is the file's default. The frame-rate cap is kept, and the
/// upscaler goes off at native size, not to the default's DLSS at performance size and the
/// title's 30 cap.
fn reset_pick(key: &str, choices: &[&str]) -> Option<Option<usize>> {
    let named = |text: &str| Some(choices.iter().position(|c| *c == text));
    match key {
        "frame_rate" => None,
        "upscaler" => named("off"),
        "upscaler_mode" => named("native"),
        _ => Some(None),
    }
}

#[cfg(test)]
mod reset_tests {
    use super::reset_pick;

    #[test]
    fn reset_all_keeps_the_frame_rate_and_turns_the_upscaler_off_at_native() {
        assert_eq!(reset_pick("frame_rate", &["30", "60"]), None);
        assert_eq!(reset_pick("upscaler", &["off", "dlss", "fsr", "dittosr"]), Some(Some(0)));
        assert_eq!(reset_pick("upscaler_mode", &["native", "ultra quality", "quality", "performance"]), Some(Some(0)));
        assert_eq!(reset_pick("upscaler_mode", &["quality", "native"]), Some(Some(1)));
        assert_eq!(reset_pick("resolution", &["1920x1080"]), Some(None));
    }
}

/// The local time as a file name can hold it: `2026-11-27 23-45-10`.
fn stamp() -> String {
    crate::save_share::stamp()
}

/// EXPORT SAVE: the game's save into a new zip in `Saves`.
pub(super) fn export_save(s: &mut State) {
    let (Some(data), Some(share)) = (crate::save_share::data(), crate::save_share::share()) else {
        say(s, t("look.save_folders_unknown"));
        return;
    };
    let name = format!("save {}", stamp());
    match crate::save_share::export(&data, &share, &name) {
        Ok(to) => {
            println!("settings       menu: save exported to {}", to.display());
            say(s, darner_core::i18n::format("look.export_save.done", &[&name]));
        }
        Err(e) => {
            println!("settings       menu: save not exported to {} ({e})", share.display());
            say(s, t(if e.kind() == std::io::ErrorKind::NotFound { "look.export_save.no_save" } else { "look.export_save.failed" }));
        }
    }
}

/// IMPORT SAVE: the list of the saves in `Saves`, newest first.
pub(super) fn open_import(s: &mut State) {
    let Some(share) = crate::save_share::share() else {
        say(s, t("look.save_folders_unknown"));
        return;
    };
    *list() = Some(List::Import { names: crate::save_share::exports(&share), at: 0, armed: false });
}

/// KEYBIND PRESETS: the list of the presets in `<Darner folder>\keybinds`.
pub(super) fn open_keybinds() {
    *list() = Some(List::Keybinds(super::keybinds::Page::open()));
}

/// Stages the save `name` to be put in place at the next start, and starts the game again.
fn import_save(s: &mut State, name: &str) {
    let (Some(data), Some(share)) = (crate::save_share::data(), crate::save_share::share()) else {
        say(s, t("look.save_folders_unknown"));
        return;
    };
    if let Err(e) = crate::save_share::stage(&data, &share, name) {
        println!("settings       menu: save import of {name} not staged ({e})");
        say(s, t(if e.kind() == std::io::ErrorKind::NotFound { "look.import_save.no_save_in_zip" } else { "look.import_save.invalid" }));
        return;
    }
    println!("settings       menu: save import of {name} staged; put in place at the next start");
    // At once, before an autosave of this run (the staged save replaces the live one at the
    // start, so the import itself is safe either way). Back here only if it failed.
    if !super::extra::restart() {
        say(s, t("look.import_save.restart_failed"));
    }
}

/// SAVE FOR NEXT START: every setting written to its files now (they are also written as they
/// change).
pub(super) fn save_now(s: &mut State) {
    let settings = super::save(&s.path, &s.file.text());
    let values = menu::value(s, "style");
    // The menu's own file, written again as it stands.
    menu::set_value(s, "style", values.as_deref());
    match settings {
        Ok(()) => {
            println!("settings       menu: saved to {}", s.path.display());
            say(s, t("look.save_now.done"));
        }
        Err(e) => {
            println!("settings       menu: not saved to {} ({e})", s.path.display());
            say(s, t("look.auto.failed"));
        }
    }
}

/// SAVE AND CLOSE GAME: the settings are saved (they are, as they change), and the game ends
/// at once, as the title's own end does (`crate::modules::lifecycle`).
pub(super) fn save_and_quit(s: &mut State) {
    save_now(s);
    println!("settings       menu: saved, closing the game");
    crate::modules::gameinput::shutdown();
    darner_gpu::pipeline::save_pipeline_cache();
    darner_gpu::flush_frame_csv_on_exit();
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    // SAFETY: ends this process, with nothing of ours left to save.
    unsafe { TerminateProcess(GetCurrentProcess(), 0) };
}

/// What the zip thread said, taken into the note when the menu next shows.
// ---------------------------------------------------------------- player profiles

/// The title's shared data folder, where the profiles' list is.
pub(super) fn profiles_data() -> Option<std::path::PathBuf> {
    crate::profiles::data_folder().or_else(|| {
        let title = crate::runtime::title();
        title.shared.clone().or_else(|| title.storage.parent().map(std::path::Path::to_path_buf))
    })
}

/// ADD PROFILE: another player with saves of their own (`crate::profiles`). From then on
/// each start asks who plays.
pub(super) fn add_player(s: &mut State) {
    SWITCH_ARMED.store(false, std::sync::atomic::Ordering::Relaxed);
    let added = profiles_data().map(|data| crate::profiles::add(&data));
    match added {
        Some(Ok(Some(profile))) => {
            println!("settings       menu: profile added: {} ({})", profile.name, profile.id);
            say(s, t("look.add_player.done").replace("{name}", &profile.name));
        }
        Some(Ok(None)) => say(s, t("look.add_player.full")),
        _ => say(s, t("look.add_player.failed")),
    }
}

/// SWITCH PROFILE was pressed once: the next press restarts.
static SWITCH_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// SWITCH PROFILE: starts the game again at the choice of who plays (two presses, as the
/// restart: progress since the last game save is lost).
pub(super) fn switch_player(s: &mut State) {
    use std::sync::atomic::Ordering;
    let count = profiles_data().map_or(1, |data| crate::profiles::load(&data).len());
    if count < 2 {
        SWITCH_ARMED.store(false, Ordering::Relaxed);
        say(s, t("look.switch_player.one"));
        return;
    }
    if !SWITCH_ARMED.swap(true, Ordering::Relaxed) {
        let who = crate::profiles::active().map(|p| p.name).unwrap_or_default();
        say(s, t("look.switch_player.again").replace("{name}", &who));
        return;
    }
    SWITCH_ARMED.store(false, Ordering::Relaxed);
    if !super::extra::restart_to_profiles() {
        say(s, t("look.switch_player.failed"));
    }
}

static ZIP_DONE: Mutex<Option<&'static str>> = Mutex::new(None);

/// ZIP LOGS FOR A BUG REPORT: this build's `darner zip-logs`, in a process of its own (no
/// window) so the game keeps drawing; the zip is shown in File Explorer.
pub(super) fn zip_logs(s: &mut State) {
    let Ok(exe) = std::env::current_exe() else {
        say(s, t("look.zip_logs.failed"));
        return;
    };
    let started = std::thread::Builder::new().name("darner-log-zip".to_owned()).spawn(move || {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new(exe).arg("zip-logs").creation_flags(CREATE_NO_WINDOW).output();
        let zip = out.as_ref().ok().filter(|o| o.status.success()).and_then(|o| zipped_path(&String::from_utf8_lossy(&o.stdout)));
        let note = match &zip {
            Some(zip) => {
                println!("settings       menu: logs zipped for a report: {}", zip.display());
                show_in_explorer(zip);
                "look.zip_logs.done"
            }
            None => {
                println!("settings       menu: logs not zipped ({:?})", out.as_ref().map(|o| String::from_utf8_lossy(&o.stderr).trim().to_owned()));
                "look.zip_logs.failed"
            }
        };
        *ZIP_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some(note);
        // Shown at once if the menu is open in the new look.
        if let Some(s) = super::state().as_mut()
            && super::menu_open()
            && let Some(note) = ZIP_DONE.lock().unwrap_or_else(|e| e.into_inner()).take()
        {
            say(s, t(note));
            super::look::show(s);
        }
    });
    say(s, t(if started.is_ok() { "look.zip_logs.zipping" } else { "look.zip_logs.failed" }));
}

/// The zip's path in what `darner zip-logs` printed ("Logs zipped (12 KB): <path>",
/// in whatever language: all of them have the size and the path this way).
fn zipped_path(out: &str) -> Option<PathBuf> {
    out.lines().find_map(|l| l.split_once(" KB): ")).map(|(_, p)| PathBuf::from(p.trim()))
}

/// A note the zip thread left, for the next showing.
pub(super) fn take_zip_note() -> Option<&'static str> {
    ZIP_DONE.lock().unwrap_or_else(|e| e.into_inner()).take().map(t)
}

/// Opens File Explorer on the folder of `zip`, with it picked.
fn show_in_explorer(zip: &Path) {
    use std::os::windows::process::CommandExt;
    // Explorer reads `/select,` and the path as one argument, quoted as a whole path.
    if let Err(e) = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", zip.display())).spawn() {
        println!("settings       menu: File Explorer did not open ({e})");
    }
}

// ---------------------------------------------------------------- auto-detect

/// A row of auto-detect's as the menu names it.
fn row_label(s: &State, key: &str) -> String {
    if key == rig::CONSOLE_ROW {
        return t("look.console.label").to_owned();
    }
    s.opts.iter().find(|o| o.def.key == key).map_or_else(|| key.to_owned(), |o| menu::setting_label(o.def).to_owned())
}

/// A value of a row of auto-detect's as the menu shows it (`None`: its default).
fn shown(s: &State, key: &str, value: Option<&str>) -> String {
    if key == rig::CONSOLE_ROW {
        return match value {
            Some("series-s") => "Xbox Series S".to_owned(),
            Some("series-x") => "Xbox Series X".to_owned(),
            _ => t("menu.value.default").to_owned(),
        };
    }
    match s.opts.iter().find(|o| o.def.key == key) {
        Some(o) => o.display_text(value.and_then(|v| super::parse(o.def, v)).flatten()),
        None => value.unwrap_or("").to_owned(),
    }
}

/// The saved values of auto-detect's rows in the running menu.
fn lines_of(s: &State) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    if let Some(v) = menu::value(s, "console") {
        lines.push((rig::CONSOLE_ROW.to_owned(), v));
    }
    for o in s.opts.iter().filter(|o| rig::ROWS.contains(&o.def.key)) {
        if let Some(i) = o.wanted {
            lines.push((o.def.key.to_owned(), o.def.choices[i].text.to_owned()));
        }
    }
    lines
}

/// Whether something set at the start fixes the row (the environment, the command line).
fn row_fixed(s: &State, key: &str) -> bool {
    if key == rig::CONSOLE_ROW {
        return menu::console_fixed();
    }
    s.opts.iter().any(|o| o.def.key == key && o.env.is_some())
}

/// Sets row `key` to `value` (`None`: its default) in the running menu; whether it waits for the
/// next start.
fn set_row(s: &mut State, key: &str, value: Option<&str>) -> bool {
    if key == rig::CONSOLE_ROW {
        menu::set_value(s, "console", value);
        let running = crate::console::current() == crate::console::Console::SeriesS;
        return menu::series_s(s) != running;
    }
    let Some(o) = s.opts.iter().position(|o| o.def.key == key) else { return false };
    let pick = match value {
        Some(v) => match super::parse(s.opts[o].def, v) {
            Some(p) => p,
            None => return false,
        },
        None => None,
    };
    menu::change(s, o, pick);
    matches!(s.opts[o].when(s.live), darner_game::settings::When::Start(_))
}

/// AUTO-DETECT: RUN AGAIN: looks at the PC (DXGI, the registry and a display query, all local and
/// quick), saves its picks for every row at once ([`rig::Fill::All`], with the mark) and shows
/// what changed with UNDO.
pub(super) fn run_auto(s: &mut State) {
    let rec = rig::recommend(&rig::detect_in_game());
    run_auto_with(s, &rec);
}

fn run_auto_with(s: &mut State, rec: &rig::Recommendation) {
    let lines = lines_of(s);
    let mark_before = menu::value(s, rig::AUTO_KEY);
    let mark = rig::auto_mark(mark_before.as_deref());
    let picks: Vec<_> = rig::base_picks(rec).into_iter().filter(|(k, _)| !row_fixed(s, k)).collect();
    let (write, _) = rig::to_write(&picks, &lines, rig::Fill::All);
    let changes = rig::changes(&lines, &write, mark.as_ref());
    let mut restart = false;
    for c in &changes {
        restart |= set_row(s, c.key, Some(c.new));
    }
    menu::set_value(s, rig::AUTO_KEY, Some(&rig::auto_mark_value(rec.tier, &write)));
    println!(
        "settings       menu: auto-detect saved its picks (tier {}, preset {}, {} changed): {}",
        rec.tier.number(),
        rec.preset,
        changes.len(),
        rec.reasons.join("; ")
    );
    say(s, t(if restart { "look.auto.saved_restart" } else { "look.auto.saved_now" }));
    let mut done = AutoDone { changes, summary: rig::short_summary(rec), mark_before, at: 0 };
    done.at = done.back();
    *list() = Some(List::Auto(done));
}

/// UNDO: every changed row's old value back, and the old mark; the list closes.
fn undo_auto(s: &mut State, done: AutoDone) {
    for c in &done.changes {
        set_row(s, c.key, c.old.as_deref());
    }
    menu::set_value(s, rig::AUTO_KEY, done.mark_before.as_deref());
    println!("settings       menu: auto-detect undone");
    say(s, t("look.auto.undone"));
}

/// Whether the first start's offer is still due: auto-detect never wrote (no mark) and the
/// offer was not made before.
fn offer_due(menu_values: &std::collections::BTreeMap<String, String>) -> bool {
    !menu_values.contains_key(rig::AUTO_KEY) && !menu_values.contains_key(rig::OFFERED_KEY)
}

/// Whether a question can be asked and answered: a console on both ends. A launcher that reads
/// our output line by line would show a question without its line's end only later, and the
/// start would wait unseen for an answer.
fn can_ask() -> bool {
    darner_core::console::can_ask()
}

/// How long the one-time offer waits for an answer.
const OFFER_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// The first start: offers auto-detect's picks for this PC once, from a console, as Darner's
/// launcher does (only rows the player has not set: [`rig::Fill::Unset`]). Either answer is
/// recorded ([`rig::OFFERED_KEY`] in the menu's own file) and the question never comes back; F1's
/// AUTO-DETECT applies the picks later. Call before the console is chosen and before the
/// settings file is read ([`super::load`]).
pub fn first_start_auto_detect(settings: &Path) {
    let values = super::menu_values(settings);
    if !offer_due(&values) || !can_ask() {
        return;
    }
    let rec = rig::recommend(&rig::detect());
    let picks = rig::base_picks(&rec);
    println!("Recommended settings for this PC: preset {} ({}).", rec.preset.to_uppercase(), rec.reasons.join("; "));
    println!(
        "  {}",
        picks.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ")
    );
    print!(
        "Apply them now? Only settings you have not changed are set; this is asked once. [Y/n] (no answer in {} s: not applied) ",
        OFFER_WAIT.as_secs()
    );
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("console-answer".into()).spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        let _ = tx.send(line);
    });
    let mut values = values;
    match rx.recv_timeout(OFFER_WAIT) {
        Err(_) => {
            println!();
            println!("No answer: not applied. F1 > SETTINGS > AUTO-DETECT: RUN AGAIN applies them later.");
        }
        Ok(answer) if answer.trim().to_ascii_lowercase().starts_with('n') => {
            println!("Not applied. F1 > SETTINGS > AUTO-DETECT: RUN AGAIN applies them later; F1 changes any setting.");
        }
        Ok(_) => match write_first_start(settings, &rec, &mut values) {
            Ok(written) if written.is_empty() => println!("Every one of these settings is already yours: nothing changed."),
            Ok(_) => println!("{}", rig::summary(&rec)),
            Err(e) => println!("Auto-detect's picks not written ({e})."),
        },
    }
    values.insert(rig::OFFERED_KEY.to_owned(), "1".to_owned());
    if let Err(e) = write_menu_values(settings, &values) {
        println!("could not note the offer in {} ({e})", super::menu_path(settings).display());
    }
}

/// Writes `rec`'s picks the player has not set into the settings file at `settings` and the
/// menu's own `values` (written by the caller), with the mark. The picks written.
fn write_first_start(
    settings: &Path,
    rec: &rig::Recommendation,
    values: &mut std::collections::BTreeMap<String, String>,
) -> std::io::Result<Vec<(&'static str, &'static str)>> {
    let text = match super::read_text(settings) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => super::file::default_text(),
        Err(e) => return Err(e),
    };
    let mut file = super::file::File::parse(&text);
    let mut lines: Vec<(String, String)> = file
        .entries()
        .filter(|e| rig::ROWS.contains(&e.key) && !e.value.eq_ignore_ascii_case("default"))
        .map(|e| (e.key.to_owned(), e.value.to_owned()))
        .collect();
    if let Some(v) = values.get("console") {
        lines.push((rig::CONSOLE_ROW.to_owned(), v.clone()));
    }
    // A row the environment fixes is the player's.
    let fixed = |key: &str| {
        darner_game::settings::SETTINGS.iter().any(|d| d.key == key && d.env.is_some_and(|v| std::env::var_os(v).is_some_and(|x| !x.is_empty())))
    };
    let picks: Vec<_> = rig::base_picks(rec).into_iter().filter(|(k, _)| !fixed(k)).collect();
    let (write, _) = rig::to_write(&picks, &lines, rig::Fill::Unset);
    for &(key, value) in &write {
        if key == rig::CONSOLE_ROW {
            values.insert("console".to_owned(), value.to_owned());
        } else if let Some(def) = darner_game::settings::SETTINGS.iter().find(|d| d.key == key) {
            file.set(key, value, def.page);
        }
    }
    if write.iter().any(|(k, _)| *k != rig::CONSOLE_ROW) {
        super::save(settings, &file.text())?;
    }
    values.insert(rig::AUTO_KEY.to_owned(), rig::auto_mark_value(rec.tier, &write));
    Ok(write)
}

/// The output size of the title's list that fits a `monitor` of this size: the monitor's own
/// where the list has it, else the largest 16:9 one inside it. None where the title's default
/// (3840x2160) already fits.
pub fn resolution_for_monitor((w, h): (u32, u32)) -> Option<&'static str> {
    const LIST: [(&str, u32, u32); 7] = [
        ("3840x2160", 3840, 2160),
        ("5120x1440", 5120, 1440),
        ("3440x1440", 3440, 1440),
        ("2560x1440", 2560, 1440),
        ("1920x1080", 1920, 1080),
        ("1664x936", 1664, 936),
        ("1280x720", 1280, 720),
    ];
    if w >= 3840 && h >= 2160 {
        return None;
    }
    if let Some((name, ..)) = LIST.iter().find(|(_, lw, lh)| (*lw, *lh) == (w, h)) {
        return Some(name);
    }
    LIST.iter().filter(|(_, lw, lh)| lw * 9 == lh * 16 && *lw <= w && *lh <= h).map(|(name, ..)| *name).next().or(Some("1280x720"))
}

/// Where the player never chose an output size, a Series X start on a monitor smaller than
/// 3840x2160 gets the monitor's (written to the settings file, so F1 shows and changes it).
/// The title's own default is 3840x2160 whatever the monitor: on a 2560x1440 one every frame
/// was made at 4K and scaled down, and frame generation's pacing looked wrong (players' .02
/// reports). The menu's `resolution_fitted` key keeps this to once.
pub fn fit_resolution_to_monitor(settings: &Path, series_s: bool, monitor: Option<(u32, u32)>) {
    let Some(monitor) = monitor else { return };
    if series_s || std::env::var_os("DARNER_RESOLUTION").is_some_and(|v| !v.is_empty()) {
        return;
    }
    let mut values = super::menu_values(settings);
    if values.contains_key("resolution_fitted") {
        return;
    }
    let text = match super::read_text(settings) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => super::file::default_text(),
        Err(_) => return,
    };
    let mut file = super::file::File::parse(&text);
    let chosen = file.entries().any(|e| e.key == "resolution" && !e.value.eq_ignore_ascii_case("default"));
    values.insert("resolution_fitted".to_owned(), "1".to_owned());
    if !chosen
        && let Some(fit) = resolution_for_monitor(monitor)
        && let Some(def) = darner_game::settings::SETTINGS.iter().find(|d| d.key == "resolution")
    {
        file.set("resolution", fit, def.page);
        match super::save(settings, &file.text()) {
            Ok(()) => println!("settings       resolution {fit}: the monitor is {}x{} (F1 > Picture > Resolution changes it)", monitor.0, monitor.1),
            Err(e) => {
                println!("settings       resolution for the {}x{} monitor not written ({e})", monitor.0, monitor.1);
                return;
            }
        }
    }
    let _ = write_menu_values(settings, &values);
}

/// The menu's own file beside `settings` written with `values`.
fn write_menu_values(settings: &Path, values: &std::collections::BTreeMap<String, String>) -> std::io::Result<()> {
    let text: String = values.iter().map(|(k, x)| format!("{k} = {x}\n")).collect();
    super::save(&super::menu_path(settings), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_output_size_follows_a_monitor_smaller_than_4k() {
        assert_eq!(resolution_for_monitor((3840, 2160)), None);
        assert_eq!(resolution_for_monitor((5120, 2880)), None);
        assert_eq!(resolution_for_monitor((2560, 1440)), Some("2560x1440"));
        assert_eq!(resolution_for_monitor((3440, 1440)), Some("3440x1440"));
        assert_eq!(resolution_for_monitor((1920, 1080)), Some("1920x1080"));
        // Not in the list: the largest 16:9 size inside it.
        assert_eq!(resolution_for_monitor((2560, 1600)), Some("2560x1440"));
        assert_eq!(resolution_for_monitor((1920, 1200)), Some("1920x1080"));
        assert_eq!(resolution_for_monitor((3840, 1600)), Some("2560x1440"));
        assert_eq!(resolution_for_monitor((1366, 768)), Some("1280x720"));
        assert_eq!(resolution_for_monitor((1024, 600)), Some("1280x720"));
    }

    /// The list is one for the process: one test at a time uses it.
    static ONE: Mutex<()> = Mutex::new(());

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("darner-tools-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn state(dir: &Path) -> State {
        let opts = darner_game::settings::SETTINGS
            .iter()
            .map(|def| super::super::Opt { def, wanted: None, running: None, queued: None, title: None, env: None })
            .collect();
        State {
            path: dir.join("settings.ini"),
            file: super::super::file::File::parse(""),
            opts,
            menu: super::super::menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        }
    }

    fn pc(name: &str, vendor: u32, budget_mb: u64) -> rig::Recommendation {
        rig::recommend(&rig::Hardware {
            gpu: Some(rig::Gpu { name: name.to_owned(), vendor_id: vendor, device_id: 1, dedicated_mb: budget_mb * 1000 / 933, budget_mb: Some(budget_mb) }),
            ram_mb: 32 * 1024,
            hags: Some(true),
            monitor: Some(rig::Monitor { width: 2560, height: 1440, refresh_hz: 144 }),
            ..Default::default()
        })
    }

    #[test]
    fn the_zip_path_is_read_from_zip_logs_output() {
        let out = "in the zip: logs/a.log\nLogs zipped (12 KB): C:\\Games\\darner\\logs\\darner-logs-1.zip\nReview the ZIP before sharing.\n";
        assert_eq!(zipped_path(out), Some(PathBuf::from(r"C:\Games\darner\logs\darner-logs-1.zip")));
        assert_eq!(zipped_path("No log files found yet.\n"), None);
        let turkish = "zip içinde: a.log\nGünlükler zip'lendi (12 KB): C:\\logs\\a.zip\n";
        assert_eq!(zipped_path(turkish), Some(PathBuf::from(r"C:\logs\a.zip")));
    }

    /// Run again saves at once and lists its changes with UNDO (BACK picked first); UNDO puts
    /// back the old values and the old mark.
    #[test]
    fn auto_detect_lists_its_changes_and_undo_puts_them_back() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        if menu::console_fixed() {
            return;
        }
        let dir = scratch("auto");
        let mut s = state(&dir);
        let mode = s.opts.iter().position(|o| o.def.key == rig::MODE_ROW).unwrap();
        // The player's own upscaler mode, and the console auto-detect set before.
        let native = super::super::parse(s.opts[mode].def, "native").unwrap();
        menu::change(&mut s, mode, native);
        menu::set_value(&mut s, "console", Some("series-x"));
        menu::set_value(&mut s, rig::AUTO_KEY, Some("tier=3;console=series-x"));
        let rec = pc("NVIDIA GeForce RTX 2070 SUPER", rig::NVIDIA, 7_400);
        close_list();
        run_auto_with(&mut s, &rec);
        let view = list_view(&s).expect("the list");
        // UNDO, five changes, the summary, BACK; BACK picked.
        assert_eq!(view.rows.len(), 8, "{:?}", view.rows);
        assert_eq!(view.picked, 7);
        assert!(view.rows[1].1.contains("->"), "{:?}", view.rows);
        let console = view.rows.iter().find(|(l, _)| l == t("look.console.label")).expect("the console's change");
        assert!(console.1.contains(&format!("({})", t("look.auto.auto"))), "{console:?}");
        assert_eq!(menu::value(&s, "console").as_deref(), Some("series-s"));
        assert_eq!(s.opts[mode].wanted.map(|i| s.opts[mode].def.choices[i].text), Some("performance"));
        assert!(menu::value(&s, rig::AUTO_KEY).unwrap().starts_with("tier=1;console=series-s"));
        // A stray Enter on BACK closes the list and undoes nothing.
        list_act(&mut s, menu::UP);
        list_act(&mut s, menu::DOWN);
        list_act(&mut s, menu::CONFIRM);
        assert!(!list_open());
        assert_eq!(menu::value(&s, "console").as_deref(), Some("series-s"));
        // Again, then UNDO.
        run_auto_with(&mut s, &rec);
        assert_eq!(list_view(&s).unwrap().rows[1].0, t("look.auto.same"));
        if let Some(List::Auto(done)) = list().as_mut() {
            done.at = AutoDone::UNDO;
        }
        // (Nothing changed the second time: UNDO puts back only the mark.)
        list_act(&mut s, menu::CONFIRM);
        assert!(!list_open());
        assert!(menu::value(&s, rig::AUTO_KEY).unwrap().starts_with("tier=1"));
        // UNDO after a change: the old values and mark come back.
        let native = super::super::parse(s.opts[mode].def, "native").unwrap();
        menu::change(&mut s, mode, native);
        run_auto_with(&mut s, &rec);
        if let Some(List::Auto(done)) = list().as_mut() {
            done.at = AutoDone::UNDO;
        }
        let before = "tier=1;console=series-s;resolution=1920x1080;upscaler_mode=performance;frame_generation=off;texture_detail=1 level down";
        list_act(&mut s, menu::CONFIRM);
        assert_eq!(s.opts[mode].wanted.map(|i| s.opts[mode].def.choices[i].text), Some("native"));
        assert_eq!(menu::value(&s, rig::AUTO_KEY).as_deref(), Some(before));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The first start writes only the rows the player has not set, with the mark.
    #[test]
    fn the_first_start_fills_only_unset_rows() {
        if std::env::var_os("DARNER_FRAME_GENERATION").is_some() || std::env::var_os("DARNER_RESOLUTION").is_some() {
            return;
        }
        let dir = scratch("first");
        let settings = dir.join("settings.ini");
        let rec = pc("NVIDIA GeForce RTX 4070 SUPER", rig::NVIDIA, 11_400);
        let mut values = std::collections::BTreeMap::new();
        let written = write_first_start(&settings, &rec, &mut values).unwrap();
        assert_eq!(written, rig::base_picks(&rec));
        let text = std::fs::read_to_string(&settings).unwrap();
        assert!(text.contains("resolution = 2560x1440") && text.contains("frame_generation = 2x"), "{text}");
        assert_eq!(values.get("console").map(String::as_str), Some("series-x"));
        assert!(values.get(rig::AUTO_KEY).unwrap().starts_with("tier=2;"));
        // A player's picture row keeps every picture row; frame generation still comes.
        std::fs::write(&settings, "[picture]\nupscaler_mode = native\n").unwrap();
        let mut values = std::collections::BTreeMap::new();
        let written = write_first_start(&settings, &rec, &mut values).unwrap();
        assert_eq!(written, [(rig::FRAMEGEN_ROW, "2x")]);
        assert!(!values.contains_key("console"));
        let text = std::fs::read_to_string(&settings).unwrap();
        assert!(text.contains("upscaler_mode = native") && !text.contains("resolution"), "{text}");
        assert!(!offer_due(&values));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_import_list_takes_two_enters_and_back_leaves() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch("import");
        let mut s = state(&dir);
        *list() = Some(List::Import { names: vec!["save a.zip".to_owned(), "save b.zip".to_owned()], at: 0, armed: false });
        let view = list_view(&s).unwrap();
        assert_eq!(view.rows.len(), 3);
        list_act(&mut s, menu::DOWN);
        list_act(&mut s, menu::CONFIRM);
        assert_eq!(s.menu.note.as_deref(), Some(t("look.import_save.again")));
        assert!(list_open());
        list_act(&mut s, menu::DOWN);
        assert!(matches!(list().as_ref(), Some(List::Import { armed: false, at: 2, .. })));
        list_act(&mut s, menu::CONFIRM);
        assert!(!list_open(), "BACK leaves");
        *list() = Some(List::Import { names: Vec::new(), at: 0, armed: false });
        assert_eq!(list_view(&s).unwrap().picked, 1);
        list_act(&mut s, menu::BACK);
        assert!(!list_open());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
