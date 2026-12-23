//! What a start of the game (`darner run --execute`) does about the preloader before the
//! title runs, as Darner's launcher does: `DARNER_CLEAR_SHADERS=1` (F1's CLEAR SHADER CACHE, or
//! by hand) deletes the shaders and pipelines made so far; `DARNER_PRELOAD=1` (F1's PRELOAD
//! SHADERS, or by hand) preloads whatever was done before; and the first start of a new
//! darner.exe that changes shaders or pipelines, or one whose cache has the game's list of pipelines but none made from it,
//! preloads by itself (`DARNER_FIRST_START_PRELOAD=0`: only when asked for).
//!
//! The preload runs as `darner preload` in a process of its own, shown in Darner's preload
//! window (`preload_ui`: its progress, PLAY NOW and QUIT; its lines also go to this console).
//! The game starts after it whatever came of it, unless QUIT was pressed or the window
//! closed. A finished preload leaves a mark in the cache folder, `warmed/shared-<hash>` of all
//! kept shaders and pipelines depend on ([`mark`]), so neither the next start nor an update that
//! changes none of it preloads again; one stopped by PLAY NOW or QUIT leaves
//! where it stood (`DARNER_PRELOAD_RESUME=1`, `preload_resume`).

use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::Command;

use anyhow::{Context, Result};
use darner_core::i18n;
use darner_gpu::pipeline::preload::{has_saved_blobs, is_blob_folder_name};

use super::beside;

/// The folder of the marks, in the cache.
const MARKS: &str = "warmed";

/// Whether a switch's value asks for it: only `1` (or `on`, `true`, `yes`), case and
/// surrounding whitespace ignored, so that cmd's `set DARNER_PRELOAD=0 && ...` (which keeps
/// the space) is off.
fn asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// The variable `name` asks for it ([`asked`]); it is taken out of the environment either way,
/// so that it is for this start alone: neither the game nor a restart from F1 sees it.
fn take_switch(name: &str) -> bool {
    let on = asked(std::env::var(name).ok().as_deref());
    // SAFETY: at the start, before any thread of ours reads the environment.
    unsafe { std::env::remove_var(name) };
    on
}

/// The mark of a finished preload is by what kept shaders and pipelines depend on
/// ([`shared_mark_in`]), not by this darner.exe's bytes, so an update that changes none of it does
/// not preload again. `DARNER_WARM_SHARED=0`: by the bytes, as before 2026-12-23.
fn shared_on() -> bool {
    std::env::var_os("DARNER_WARM_SHARED").is_none_or(|v| v != "0")
}

/// `<cache>/warmed/shared-<16 hex digits>` of `translator` (`pipeline::preload::kept_id`), the card's name and its driver.
/// `None`: the driver version is not known (0), so there is nothing to share by.
fn shared_mark_in(cache: &Path, translator: &str, card: &str, driver: i64) -> Option<PathBuf> {
    if driver == 0 {
        return None;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"shared-preload");
    h.update(translator.as_bytes());
    h.update(&[0]);
    h.update(card.as_bytes());
    h.update(&[0]);
    h.update(&driver.to_le_bytes());
    Some(cache.join(MARKS).join(format!("shared-{}", &h.finalize().to_hex().as_str()[..16])))
}

/// The mark of a finished preload, there or not: `<cache>/warmed/shared-<16 hex digits>` by the
/// numbers and settings of shaders and pipelines, our own shaders, the D3D12 runtime, the card
/// (the one the host device is made on, `DARNER_ADAPTER` too) and its driver. With one of them not
/// known, or `DARNER_WARM_SHARED=0`, `warmed/<16 hex digits>` by this darner.exe's bytes. `None`: no
/// cache folder, or the exe could not be read. The resume record (`.partial`) is named after whichever mark this is.
pub(crate) fn mark() -> Option<PathBuf> {
    let cfg = darner_core::Config::load().ok()?;
    if shared_on() {
        if let Some((card, driver)) = darner_gpu::smallcard::card_and_driver()
            && let Some(kept) = darner_gpu::pipeline::preload::kept_id()
            && let Some(shared) = shared_mark_in(&cfg.cache_dir, &kept, &card, driver)
        {
            return Some(shared);
        }
    }
    let program = std::env::current_exe().ok()?;
    mark_in(&cfg.cache_dir, &program)
}

fn mark_in(cache: &Path, program: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(program).ok()?;
    let hash = blake3::hash(&bytes).to_hex();
    Some(cache.join(MARKS).join(&hash.as_str()[..16]))
}

/// Writes the mark of a finished preload. Its presence alone matters.
pub(crate) fn write_mark(mark: &Path) {
    let written = mark.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
        std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(mark).map(drop)
    });
    if let Err(e) = written {
        println!("{}", i18n::format("preload.start.marker_failed", &[&mark.display(), &e]));
    }
}

const PIPELINE_LIST: &str = "created-pipelines.bin";
const SHADER_STORE: &str = "created-shaders.bin";
const BOOK_HEADER_BYTES: u64 = 8;

/// No list (or just its eight-byte header) means the game has yet to record a pipeline.
fn has_list(pipelines: &Path) -> bool {
    match std::fs::metadata(pipelines.join(PIPELINE_LIST)) {
        Ok(m) => m.len() > BOOK_HEADER_BYTES,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound, // let the preloader report read errors
    }
}

/// The list of the game's pipelines that earlier runs of the title at `exe` wrote, if there is one (carried over from an earlier cache as
/// [`before_run`] does), for the native start.
#[cfg(windows)]
pub(crate) fn list_of(exe: &Path) -> Option<std::path::PathBuf> {
    let dir = crate::run::pipelines_for(Some(exe)).ok()?;
    if let Some(home) = darner_core::folders::home() {
        carry_list(&home, &dir);
    }
    has_list(&dir).then(|| dir.join(PIPELINE_LIST)).filter(|list| list.is_file())
}

/// The files of a list of the game's pipelines that carry over to another cache: the list,
/// its shaders, and which of them earlier runs drew (blobs and done marks are the host's and
/// stay behind).
const LIST_FILES: [&str; 4] = [PIPELINE_LIST, SHADER_STORE, "drawn-pipelines.txt", "quad-pipelines.txt"];

/// A migration source needs both the recorded pipelines and their shaders.
fn has_preload_pair(dir: &Path) -> bool {
    [PIPELINE_LIST, SHADER_STORE].iter().all(|name| {
        std::fs::metadata(dir.join(name)).is_ok_and(|m| m.is_file() && m.len() > BOOK_HEADER_BYTES)
    })
}

/// The newest list of another cache under `home` (`cache`, old Darner's, and any other
/// `cache*` folder), for a `pipelines` folder that has none.
fn older_list(home: &Path, pipelines: &Path) -> Option<PathBuf> {
    let own = std::fs::canonicalize(pipelines).unwrap_or_else(|_| pipelines.to_owned());
    std::fs::read_dir(home)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("cache") && e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path().join("pipelines"))
        .filter(|d| std::fs::canonicalize(d).map_or(true, |d| d != own) && has_preload_pair(d))
        .max_by_key(|d| std::fs::metadata(d.join(LIST_FILES[0])).and_then(|m| m.modified()).ok())
}

/// A `pipelines` folder with no list gets the newest list of an older cache, so that the
/// first start of a build with a new cache folder preloads what the player's earlier runs
/// listed instead of making it all behind a black screen at load (2026-12-10: players from
/// old Darner, whose lists are in `cache`, saw no preload on the new base's first start).
/// Each file is copied to a temporary name and renamed, the list last. Whether one came.
fn carry_list(home: &Path, pipelines: &Path) -> bool {
    if has_list(pipelines) {
        return false;
    }
    let Some(from) = older_list(home, pipelines) else { return false };
    let copy = |name: &str| -> std::io::Result<()> {
        let src = from.join(name);
        let required = matches!(name, PIPELINE_LIST | SHADER_STORE);
        if !required && !src.is_file() {
            return Ok(());
        }
        let temp = pipelines.join(format!("{name}.carry-{}", std::process::id()));
        std::fs::copy(&src, &temp)
            .and_then(|bytes| {
                if required && bytes <= BOOK_HEADER_BYTES {
                    return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "preload book became empty"));
                }
                std::fs::rename(&temp, pipelines.join(name))
            })
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&temp);
            })
    };
    let done = std::fs::create_dir_all(pipelines).and_then(|()| LIST_FILES.iter().rev().try_for_each(|n| copy(n)));
    match done {
        Ok(()) => {
            println!("preload        the game's list of pipelines carried over from {}", from.display());
            true
        }
        Err(e) => {
            println!("preload        could not carry over the list of pipelines from {}: {e}", from.display());
            false
        }
    }
}

/// Whether this start was made by an earlier process (the title's own relaunch).
fn relaunched() -> bool {
    std::env::var_os("DARNER_RELAUNCHED_FROM").is_some()
}

/// What the start does: preload or not, and what to say first. `explicit`: `DARNER_PRELOAD=1`.
#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Skip,
    /// Preload; `Some(message key)` says why first.
    Preload(Option<String>),
}

/// The decision, from: the switch, the mark (`None`: none can be made), the resume record's
/// verdict (`DARNER_PRELOAD_RESUME=1`), `DARNER_FIRST_START_PRELOAD`, a relaunch, and
/// whether the cache needs its pipelines made.
fn decide(
    explicit: bool,
    mark_there: Option<bool>,
    resume: Option<crate::preload_resume::Resume>,
    first_start_off: bool,
    relaunched: bool,
    cache_needs: bool,
) -> Decision {
    if explicit {
        return Decision::Preload(None);
    }
    if first_start_off || relaunched {
        return Decision::Skip;
    }
    if mark_there == Some(false) {
        match resume {
            Some(crate::preload_resume::Resume::Finished) => {}
            Some(crate::preload_resume::Resume::Open(Some(left))) => {
                let key = if left.files { "preload.start.resume_shaders" } else { "preload.start.resume_pipelines" };
                return Decision::Preload(Some(i18n::format(key, &[&left.count])));
            }
            _ => return Decision::Preload(None),
        }
    }
    if cache_needs {
        return Decision::Preload(Some(i18n::text("preload.start.cache_empty").to_owned()));
    }
    Decision::Skip
}

/// `DARNER_PRELOAD_RESUME=1`: what the record beside `mark` says. A record that says the
/// preload had finished writes the mark (and goes).
fn resumed(mark: &Path) -> Option<crate::preload_resume::Resume> {
    if !crate::preload_resume::on() {
        return None;
    }
    let decision = crate::preload_resume::read(mark)?.decide();
    if decision == crate::preload_resume::Resume::Finished {
        write_mark(mark);
        if mark.is_file() {
            crate::preload_resume::clear(mark);
            println!("DARNER_PRELOAD_RESUME: the earlier preload had finished; not preloading again");
        }
    }
    Some(decision)
}

/// Called by `darner run --execute` once the menu's settings are in the environment (the
/// preload's process inherits them: the translations depend on them), before the title.
pub(crate) fn before_run(exe: &Path) {
    let explicit = take_switch("DARNER_PRELOAD");
    if take_switch("DARNER_CLEAR_SHADERS")
        && let Err(e) = clear_shaders(Some(exe))
    {
        // Not clearing is said and the start goes on: the game makes what it finds missing.
        println!("{}", i18n::format("preload.clear.failed", &[&format!("{e:#}")]));
    }
    darner_gpu::pipeline::preload::take_env();
    let dir = crate::run::pipelines_for(Some(exe)).ok();
    if let (Some(dir), Some(home)) = (dir.as_deref(), darner_core::folders::home()) {
        carry_list(&home, dir);
    }
    // An automatic preload window cannot do any work until the game records its first pipeline.
    if !explicit && dir.as_deref().is_some_and(|dir| !has_list(dir)) {
        return;
    }
    let mark = mark();
    // After an update: the version before's finished set now, the new one beside play.
    let first_start_off = std::env::var("DARNER_FIRST_START_PRELOAD").is_ok_and(|v| v.trim() == "0");
    let scope = dir.as_deref().map_or("--all", crate::preload_scope::current_argument);
    let older = || {
        let blobs = dir.as_deref().is_some_and(has_saved_blobs);
        beside::wanted(mark.as_deref().map(Path::is_file), first_start_off, blobs).then(beside::older).flatten()
    };
    if !explicit && let Some(file) = older() {
        return beside::run_with(file, exe, scope);
    }
    let resume = mark.as_deref().filter(|m| !m.is_file()).and_then(resumed);
    // What the window says of an earlier preload that stopped.
    let open = match &resume {
        Some(crate::preload_resume::Resume::Open(left)) => Some(*left),
        _ => None,
    };
    let decision = decide(
        explicit,
        mark.as_deref().map(Path::is_file),
        resume,
        first_start_off,
        relaunched(),
        dir.as_deref().is_some_and(|dir| !has_saved_blobs(dir)),
    );
    let Decision::Preload(why) = decision else { return };
    if let Some(why) = why {
        println!("{why}");
    }
    let began = std::time::Instant::now();
    let done = run_preload(exe, scope, open, mark.as_deref(), began);
    // Stopped before its end (PLAY NOW): the rest beside play too, where an older set can serve.
    if let Some(file) = older() {
        beside::run_with(file, exe, scope);
    }
    let Some(done) = done else { return };
    if !matches!(&done, Ok(s) if s.success()) {
        keep_progress(mark.as_deref());
    }
    let minutes = format!("{:.1}", began.elapsed().as_secs_f64() / 60.0);
    match done {
        Ok(s) if s.success() => println!("{}", i18n::format("preload.start.finished", &[&minutes])),
        Ok(s) => println!("{}", i18n::format("preload.start.stopped", &[&s, &minutes])),
        Err(e) => println!("{}", i18n::format("preload.start.spawn_failed", &[&e])),
    }
}

/// Runs `darner preload <exe> <scope> --record` in Darner's preload window, which says how
/// far it is and has PLAY NOW and QUIT. `None`: PLAY NOW stopped it, what was made is kept
/// and the game starts now. QUIT (or the window closed) keeps it too and ends this start
/// without the game.
#[cfg(windows)]
fn run_preload(
    exe: &Path,
    scope: &str,
    open: Option<Option<crate::preload_resume::Left>>,
    mark: Option<&Path>,
    began: std::time::Instant,
) -> Option<std::io::Result<std::process::ExitStatus>> {
    use crate::preload_ui::{self, Outcome};
    if let Some(left) = open {
        preload_ui::set_resume(left);
    }
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(e) => return Some(Err(e)),
    };
    match preload_ui::run(&program, exe, scope) {
        Outcome::Finished(done) => Some(done),
        Outcome::PlayNow => {
            keep_progress(mark);
            let minutes = format!("{:.1}", began.elapsed().as_secs_f64() / 60.0);
            println!("{}", i18n::format("preload.start.play_now", &[&minutes]));
            None
        }
        Outcome::Quit => {
            keep_progress(mark);
            println!("{}", i18n::text("preload.start.quit"));
            std::process::exit(0);
        }
    }
}

/// Without Darner's window (not Windows): the preload in this console, to its end.
#[cfg(not(windows))]
fn run_preload(
    exe: &Path,
    scope: &str,
    _open: Option<Option<crate::preload_resume::Left>>,
    _mark: Option<&Path>,
    _began: std::time::Instant,
) -> Option<std::io::Result<std::process::ExitStatus>> {
    Some(std::env::current_exe().and_then(|program| Command::new(program).arg("preload").arg(exe).arg(scope).arg("--record").status()))
}

/// `DARNER_PRELOAD_RESUME=1`: a preload that stopped early (PLAY NOW, QUIT, or it failed)
/// leaves where it stood beside the mark (`preload_resume`), as the window read it, for the
/// next start to say how much is left. A record that cannot be written is said and costs
/// nothing: the next start preloads as it always did.
fn keep_progress(mark: Option<&Path>) {
    #[cfg(windows)]
    {
        let Some(mark) = mark.filter(|_| crate::preload_resume::on()) else { return };
        let partial = crate::preload_ui::partial();
        if let Err(e) = crate::preload_resume::write(mark, &partial) {
            println!("DARNER_PRELOAD_RESUME: could not write {}: {e}", crate::preload_resume::path_for(mark).display());
        }
    }
    // Without the window the preload's own record (`preload.rs` `Progress::keep`) stands.
    #[cfg(not(windows))]
    let _ = mark;
}

/// The pipelines' folder's entries `clear_shaders` deletes: the blobs' folders,
/// the game's list of pipelines with its shaders and the lists beside it, and the preload's
/// own files. Nothing else in a folder the settings may have named is touched.
fn is_shader_entry(name: &str, dir: bool) -> bool {
    if dir {
        return is_blob_folder_name(name);
    }
    matches!(
        name,
        "created-pipelines.bin"
            | "created-shaders.bin"
            | "quad-pipelines.txt"
            | "drawn-pipelines.txt"
            | super::DONE_FILE
            | super::BAD_FILE
            | super::SLOW_FILE
            | darner_gpu::pipeline::preload::INDEX_FILE
    )
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

/// Deletes the preload marks and translated shaders in `cache` and the pipelines' entries
/// ([`is_shader_entry`]) in `pipelines`; returns how many bytes they held. What is not there
/// is not an error.
fn clear_shaders_in(cache: &Path, pipelines: &Path) -> std::io::Result<u64> {
    let mut freed = 0;
    // Invalidate every build's records: they refer to the shaders about to be cleared.
    let marks = cache.join(MARKS);
    if marks.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        for entry in std::fs::read_dir(marks)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let stem = name.strip_suffix(".partial").unwrap_or(name);
            let hash = stem.strip_prefix("shared-").unwrap_or(stem);
            if hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && entry.file_type()?.is_file() {
                freed += entry.metadata()?.len();
                std::fs::remove_file(entry.path())?;
            }
        }
    }
    let shaders = cache.join("shaders");
    if shaders.is_dir() {
        freed += dir_size(&shaders);
        std::fs::remove_dir_all(&shaders)?;
    }
    let entries = match std::fs::read_dir(pipelines) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(freed),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        let is_dir = entry.file_type()?.is_dir();
        if !is_shader_entry(&entry.file_name().to_string_lossy(), is_dir) {
            continue;
        }
        if is_dir {
            freed += dir_size(&entry.path());
            std::fs::remove_dir_all(entry.path())?;
        } else {
            freed += entry.metadata().map_or(0, |m| m.len());
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(freed)
}

/// F1's CLEAR SHADER CACHE (`DARNER_CLEAR_SHADERS=1` at the start it asks for) and
/// `darner clear-shaders [EXE]`: deletes what the game's shaders were made into so far, so the
/// next start makes them again (as the game goes, or all at once with a preload). Settings,
/// saves and logs are not in the cache and stay; the graphics driver's own copies are in its
/// shader cache, which Windows' Disk Cleanup (DirectX Shader Cache) clears.
pub(crate) fn clear_shaders(exe: Option<&Path>) -> Result<()> {
    let cfg = darner_core::Config::load()?;
    let pipelines = crate::run::pipelines_for(exe)?;
    println!("{}", i18n::format("preload.clear.clearing", &[&cfg.cache_dir.display()]));
    let freed = clear_shaders_in(&cfg.cache_dir, &pipelines)
        .with_context(|| format!("clearing the shader cache in {} (is the game still running?)", cfg.cache_dir.display()))?;
    println!("{}", i18n::format("preload.clear.done", &[&format!("{:.0}", freed as f64 / 1e6)]));
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_empty_cache_gets_the_newest_older_list() {
        use super::{LIST_FILES, carry_list, has_list};
        let home = std::env::temp_dir().join(format!("darner-carry-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let put = |dir: &str, body: &[u8]| {
            let d = home.join(dir).join("pipelines");
            std::fs::create_dir_all(&d).unwrap();
            for name in LIST_FILES {
                std::fs::write(d.join(name), body).unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        };
        put("cache-f3", b"VICPSOS1 older");
        put("cache", b"VICPSOS1 newest");
        put("cache-incomplete", b"VICPSOS1 no shaders");
        let incomplete = home.join("cache-incomplete").join("pipelines");
        std::fs::remove_file(incomplete.join(LIST_FILES[1])).unwrap();
        put("cache-headers-only", b"VICPSOS1 headers only");
        let header_only = home.join("cache-headers-only").join("pipelines");
        std::fs::write(header_only.join(LIST_FILES[1]), b"VICSHDR1").unwrap();
        std::fs::create_dir_all(home.join("other").join("pipelines")).unwrap();
        let new = home.join("cache-next").join("pipelines");
        assert!(!has_list(&new));
        assert!(carry_list(&home, &new));
        assert_eq!(std::fs::read(new.join(LIST_FILES[0])).unwrap(), b"VICPSOS1 newest");
        assert_eq!(std::fs::read(new.join(LIST_FILES[1])).unwrap(), b"VICPSOS1 newest");
        // A list of its own is kept.
        std::fs::write(new.join(LIST_FILES[0]), b"VICPSOS1 its own").unwrap();
        assert!(!carry_list(&home, &new));
        assert_eq!(std::fs::read(new.join(LIST_FILES[0])).unwrap(), b"VICPSOS1 its own");
        // No older list: nothing comes.
        let lone = std::env::temp_dir().join(format!("darner-carry-none-{}", std::process::id()));
        assert!(!carry_list(&lone, &lone.join("cache-next").join("pipelines")));
        let _ = std::fs::remove_dir_all(&home);
    }

    use super::*;
    use crate::preload_resume::{Left, Resume};

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("darner-preload-start-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_switch_is_on_only_for_its_on_words() {
        assert!(!asked(None));
        for off in ["0", "0 ", " 0", "", " ", "off", "OFF", "false", "no"] {
            assert!(!asked(Some(off)), "{off:?}");
        }
        for on in ["1", " 1 ", "on", "True", "yes"] {
            assert!(asked(Some(on)), "{on:?}");
        }
    }

    #[test]
    fn the_start_preloads_when_asked_new_or_empty_and_not_on_a_relaunch() {
        use Decision::{Preload, Skip};
        // Asked for: always, a relaunch and the switch off included.
        assert_eq!(decide(true, Some(true), None, true, true, false), Preload(None));
        // The first start of this darner.exe.
        assert_eq!(decide(false, Some(false), None, false, false, false), Preload(None));
        // Not with the first-start preload off, nor on the title's own relaunch.
        assert_eq!(decide(false, Some(false), None, true, false, true), Skip);
        assert_eq!(decide(false, Some(false), None, false, true, true), Skip);
        // Marked, and the cache has made pipelines: nothing.
        assert_eq!(decide(false, Some(true), None, false, false, false), Skip);
        assert_eq!(decide(false, None, None, false, false, false), Skip);
        // Marked, but the cache lost them.
        assert!(matches!(decide(false, Some(true), None, false, false, true), Preload(Some(_))));
    }

    #[test]
    fn a_resume_record_finishes_or_says_what_was_left() {
        use Decision::{Preload, Skip};
        assert_eq!(decide(false, Some(false), Some(Resume::Finished), false, false, false), Skip);
        assert!(matches!(decide(false, Some(false), Some(Resume::Open(Some(Left { count: 7, files: false }))), false, false, false), Preload(Some(_))));
        assert_eq!(decide(false, Some(false), Some(Resume::Open(None)), false, false, false), Preload(None));
    }

    #[test]
    fn the_shared_mark_is_by_translator_card_and_driver() {
        let cache = Path::new("c");
        let a = shared_mark_in(cache, "t1", "card", 7).unwrap();
        assert_eq!(a, shared_mark_in(cache, "t1", "card", 7).unwrap());
        assert_ne!(a, shared_mark_in(cache, "t2", "card", 7).unwrap(), "translator");
        assert_ne!(a, shared_mark_in(cache, "t1", "card2", 7).unwrap(), "card");
        assert_ne!(a, shared_mark_in(cache, "t1", "card", 8).unwrap(), "driver");
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("shared-") && name.len() == "shared-".len() + 16);
        assert!(a.starts_with(Path::new("c").join(MARKS)));
        assert_eq!(crate::preload_resume::path_for(&a).file_name().unwrap().to_string_lossy(), format!("{name}.partial"));
    }

    #[test]
    fn an_unknown_driver_is_not_shared() {
        assert_eq!(shared_mark_in(Path::new("c"), "t1", "card", 0), None);
    }

    #[test]
    fn switching_cards_with_the_first_cards_blobs_present_preloads() {
        let cache = Path::new("c");
        let a = shared_mark_in(cache, "t1", "Card A", 7).unwrap();
        let b = shared_mark_in(cache, "t1", "Card B", 7).unwrap();
        assert_ne!(a, b);
        // A has finished (its mark is there); B has no mark and A's blobs are in the cache.
        assert_eq!(decide(false, Some(true), None, false, false, false), Decision::Skip);
        assert_eq!(decide(false, Some(false), None, false, false, false), Decision::Preload(None));
    }

    #[test]
    fn the_mark_is_by_the_programs_bytes() {
        let dir = scratch("mark");
        let (a, b) = (dir.join("a.exe"), dir.join("b.exe"));
        std::fs::write(&a, b"one build").unwrap();
        std::fs::write(&b, b"one build").unwrap();
        let (ma, mb) = (mark_in(&dir, &a).unwrap(), mark_in(&dir, &b).unwrap());
        std::fs::write(&b, b"another build").unwrap();
        let other = mark_in(&dir, &b).unwrap();
        write_mark(&ma);
        write_mark(&ma);
        let written = ma.is_file();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(ma, mb);
        assert_ne!(ma, other);
        assert!(ma.starts_with(dir.join(MARKS)));
        assert_eq!(ma.file_name().unwrap().len(), 16);
        assert!(written, "a mark can be written twice");
        assert_eq!(mark_in(&dir, &dir.join("missing.exe")), None);
    }

    #[test]
    fn a_cache_needs_its_pipelines_when_it_has_the_list_and_no_blob() {
        let dir = scratch("needs");
        assert!(!has_list(&dir));
        std::fs::write(dir.join("created-pipelines.bin"), b"VICPSOS1").unwrap();
        assert!(!has_list(&dir));
        std::fs::write(dir.join("created-pipelines.bin"), [0u8; 64]).unwrap();
        assert!(has_list(&dir));
        assert!(!has_saved_blobs(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clearing_deletes_the_shaders_and_pipelines_and_nothing_else() {
        let cache = scratch("clear");
        let pipelines = cache.join("pipelines");
        for (path, bytes) in [
            ("shaders/ab/entry", 10usize),
            ("warmed/0123456789abcdef", 0),
            ("warmed/0123456789abcdef.partial", 12),
            ("warmed/shared-fedcba9876543210", 0),
            ("warmed/other.txt", 3),
            ("pipelines/blobs-windows-v1-x/ab/cd", 20),
            ("pipelines/blobs/ab/cd", 11),
            ("pipelines/created-pipelines.bin", 30),
            ("pipelines/created-shaders.bin", 40),
            ("pipelines/drawn-pipelines.txt", 1),
            ("pipelines/warm-done.txt", 2),
            ("pipelines/preload-index.bin", 3),
            ("pipelines/someone-elses.txt", 4),
            ("images/kept", 5),
        ] {
            let path = cache.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![0u8; bytes]).unwrap();
        }
        let freed = clear_shaders_in(&cache, &pipelines).unwrap();
        let left: Vec<bool> = ["shaders", "pipelines/blobs-windows-v1-x", "pipelines/blobs", "pipelines/created-pipelines.bin", "pipelines/someone-elses.txt", "images/kept"]
            .iter()
            .map(|p| cache.join(p).exists())
            .collect();
        assert!(!cache.join("warmed/0123456789abcdef").exists());
        assert!(!cache.join("warmed/0123456789abcdef.partial").exists());
        assert!(!cache.join("warmed/shared-fedcba9876543210").exists());
        assert!(cache.join("warmed/other.txt").is_file());
        let again = clear_shaders_in(&cache, &cache.join("not-there")).unwrap();
        let _ = std::fs::remove_dir_all(&cache);
        assert_eq!(freed, 10 + 12 + 20 + 11 + 30 + 40 + 1 + 2 + 3);
        assert_eq!(left, [false, false, false, false, true, true]);
        assert_eq!(again, 0);
    }
}
