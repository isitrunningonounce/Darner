//! The folders F1 picks (Tools: DARNER FOLDER, SHADER CACHE FOLDER), from Darner's
//! `darner_core::folders`.
//!
//! The menu writes them to `%LOCALAPPDATA%\darner\folders.txt`, always there: the settings
//! live in the Darner folder, so they cannot say where that folder is. At a start, [`apply`]
//! puts them into the environment and, the first start after a pick, moves what was in the old
//! folders. The Darner folder (`DARNER_HOME`, default `%LOCALAPPDATA%\darner`) holds the data
//! folder (`<home>\data`: settings, saves; `DARNER_DATA_DIR`) and, unless a shader cache folder
//! is picked, the shader cache (`<home>\cache-next`; `DARNER_CACHE_DIR`). If the home copy fails,
//! that run uses the old home and the next start retries. A variable set in Windows
//! (`setx DARNER_HOME ...`, a bench's own) wins over the file, and then nothing is moved.
//!
//! The file's lines (`KEY=value`), the same as Darner's:
//! - `DARNER_HOME`, `DARNER_CACHE_DIR`: the picked folders, empty for the default;
//! - `MOVE_HOME_FROM`, `MOVE_CACHE_FROM`: the folders in use when the pick was saved, until the
//!   next start has moved their files.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The file's name, in `%LOCALAPPDATA%\darner`.
pub const FILE: &str = "folders.txt";
/// Set beside a variable when [`apply`] put it there, so a restart (which inherits the
/// environment) reads the file again instead of taking the variable as set in Windows.
pub const PICKED_HOME: &str = "DARNER_HOME_PICKED";
pub const PICKED_CACHE: &str = "DARNER_CACHE_DIR_PICKED";
pub const PICKED_DATA: &str = "DARNER_DATA_DIR_PICKED";
pub const HOME: &str = "DARNER_HOME";
pub const CACHE: &str = "DARNER_CACHE_DIR";
pub const DATA: &str = "DARNER_DATA_DIR";
pub const MOVE_HOME_FROM: &str = "MOVE_HOME_FROM";
pub const MOVE_CACHE_FROM: &str = "MOVE_CACHE_FROM";
/// The cache's folder in a Darner folder (`crate::config`'s default name).
pub const CACHE_IN_HOME: &str = "cache-next";

/// `%LOCALAPPDATA%\darner`: the default Darner folder, where [`FILE`] is.
pub fn default_home() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(|base| PathBuf::from(base).join("darner"))
}

/// `%LOCALAPPDATA%\darner\folders.txt`.
pub fn file() -> Option<PathBuf> {
    default_home().map(|home| home.join(FILE))
}

/// The Darner folder in use: `DARNER_HOME`, else [`default_home`].
pub fn home() -> Option<PathBuf> {
    std::env::var_os(HOME).filter(|v| !v.is_empty()).map(PathBuf::from).or_else(default_home)
}

/// The file's `KEY=value` lines (the last of a key wins).
pub fn parse(text: &str) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = Vec::new();
    for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
        let (k, v) = (k.trim().to_owned(), v.trim().to_owned());
        if k.starts_with('#') {
            continue;
        }
        all.retain(|(old, _)| *old != k);
        all.push((k, v));
    }
    all
}

pub fn value<'a>(lines: &'a [(String, String)], key: &str) -> Option<&'a str> {
    lines.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// The file's lines as they are now (none without the file).
pub fn read() -> Vec<(String, String)> {
    file().and_then(|f| fs::read_to_string(f).ok()).map(|t| parse(&t)).unwrap_or_default()
}

/// The file's text for `lines`.
pub fn text(lines: &[(String, String)]) -> String {
    let mut text = String::from("# The folders picked in F1 (TOOLS). Empty: the default.\r\n");
    for (k, v) in lines {
        text.push_str(&format!("{k}={v}\r\n"));
    }
    text
}

fn picked(marker: &str) -> bool {
    std::env::var_os(marker).is_some_and(|v| v == "1")
}

/// Set from the outside: present and not put there by [`apply`].
pub fn outside(var: &str) -> bool {
    let marker = match var {
        HOME => PICKED_HOME,
        CACHE => PICKED_CACHE,
        _ => PICKED_DATA,
    };
    std::env::var_os(var).is_some_and(|v| !v.is_empty()) && !picked(marker)
}

/// Sets `var` (and its marker) to `value`, or takes both out.
///
/// # Safety
/// Sets environment variables: no other thread may run.
unsafe fn put(var: &str, marker: &str, value: Option<&Path>) {
    // SAFETY: the caller's.
    unsafe {
        match value {
            Some(v) => {
                std::env::set_var(var, v);
                std::env::set_var(marker, "1");
            }
            None if picked(marker) => {
                std::env::remove_var(var);
                std::env::remove_var(marker);
            }
            None => {}
        }
    }
}

/// A folder as a variable names it, from the folder Darner was started in, if it says only the way
/// from there (a start script's `set LOCALAPPDATA=.`): the native program runs in a folder of its
/// own, where the same words are another place, with other settings and no saves.
fn whole(value: &std::ffi::OsStr) -> Option<PathBuf> {
    // (Quotes that cmd keeps are taken off where the folders are read.)
    let bare = value.to_str().map_or(value, |s| std::ffi::OsStr::new(s.trim().trim_matches('"').trim()));
    if bare.is_empty() || Path::new(bare).is_absolute() {
        return None;
    }
    std::path::absolute(bare).ok()
}

/// At a start, before anything reads the folders: puts F1's picked folders into the environment
/// and, the first start after a pick, moves the old folders' files. Returns lines to show.
///
/// # Safety
/// Sets environment variables: call before any other thread is started.
pub unsafe fn apply() -> Vec<String> {
    for name in ["LOCALAPPDATA", HOME, CACHE, DATA] {
        if let Some(whole) = std::env::var_os(name).as_deref().and_then(whole) {
            // SAFETY: the caller's: no other thread yet.
            unsafe { std::env::set_var(name, whole) };
        }
    }
    let Some(file) = file() else { return Vec::new() };
    let text = fs::read_to_string(&file).unwrap_or_default();
    let lines = parse(&text);
    let mut said = Vec::new();
    let (home_outside, cache_outside, data_outside) = (outside(HOME), outside(CACHE), outside(DATA));
    let picked_home = value(&lines, HOME).filter(|v| !v.is_empty()).map(PathBuf::from);
    let picked_cache = value(&lines, CACHE).filter(|v| !v.is_empty()).map(PathBuf::from);
    if !home_outside {
        // SAFETY: the caller's: no other thread yet.
        unsafe { put(HOME, PICKED_HOME, picked_home.as_deref()) };
    }
    let home_from = value(&lines, MOVE_HOME_FROM).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|_| !home_outside);
    let cache_from = value(&lines, MOVE_CACHE_FROM).filter(|v| !v.is_empty()).map(PathBuf::from);
    // A folder set in Windows decides this run: its move waits. So does the cache's when it is
    // the one in a Darner folder set in Windows (a bench's own home).
    let cache_from = cache_from.filter(|_| !cache_outside && (picked_cache.is_some() || !home_outside));
    let Some(mut home) = home() else { return said };
    let mut retry_home = None;
    if let Some(from) = home_from.as_deref().filter(|from| !same(from, &home)) {
        said.push(format!("Darner folder: copying settings and saves from {} to {} ...", from.display(), home.display()));
        match copy_home(from, &home) {
            Ok(()) => said.push(format!("Darner folder: done. The old folder {} is kept; delete it once all is well.", from.display())),
            Err(e) => {
                said.push(format!("Darner folder: copying failed ({e}). Using {} for this run. The next start will retry.", from.display()));
                retry_home = Some(from.to_path_buf());
                home = from.to_path_buf();
                // SAFETY: as above. An inherited restart must still read the pending pick,
                // including when the destination is the default home.
                unsafe {
                    std::env::set_var(HOME, from);
                    std::env::set_var(PICKED_HOME, "1");
                }
            }
        }
    }
    // The folders the home holds, where nothing else names them.
    let in_home = picked_home.is_some() || home_outside || retry_home.is_some();
    if !data_outside {
        // SAFETY: as above.
        unsafe { put(DATA, PICKED_DATA, in_home.then(|| home.join("data")).as_deref()) };
    }
    if !cache_outside {
        let cache = picked_cache.clone().or_else(|| in_home.then(|| home.join(CACHE_IN_HOME)));
        // SAFETY: as above.
        unsafe { put(CACHE, PICKED_CACHE, cache.as_deref()) };
    }
    // A cache that follows the home waits with it. An independently picked cache can move now.
    let cache_from = cache_from.filter(|_| retry_home.is_none() || picked_cache.is_some());
    if let Some(from) = cache_from.as_deref().filter(|from| from.is_dir()) {
        match move_picked_cache(from) {
            Ok(Some(message)) => said.push(message),
            Ok(None) => {}
            Err(e) => said.push(format!("Shader cache: could not check the folders ({e:#}). Kept {} in place.", from.display())),
        }
    }
    let home_done = home_from.is_some() && retry_home.is_none();
    let cache_tried = cache_from.is_some();
    if (home_done || cache_tried) && let Err(e) = finish_moves(&file, &text, &lines, home_done, cache_tried) {
        said.push(format!("Darner folder: could not update {} ({e}). The saved picks are kept.", file.display()));
    }
    said
}

/// Writes `text` to `path` through a new file put in its place.
pub fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let new = path.with_extension(format!("new-{}", std::process::id()));
    {
        let mut f = fs::File::create(&new)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&new, path).inspect_err(|_| drop(fs::remove_file(&new)))
}

fn finish_moves(file: &Path, original: &str, lines: &[(String, String)], home_done: bool, cache_tried: bool) -> io::Result<()> {
    let kept: Vec<(String, String)> = lines
        .iter()
        .filter(|(key, _)| !(home_done && key == MOVE_HOME_FROM || cache_tried && key == MOVE_CACHE_FROM))
        .cloned()
        .collect();
    // A long copy may have outlived the pick that started it.
    if fs::read_to_string(file)? == original {
        write_whole(file, &text(&kept))?;
    }
    Ok(())
}

/// Writes the picks `picked` (`(DARNER_HOME or DARNER_CACHE_DIR, folder)`, empty for the default)
/// and, for the next start to move from, the folders this run uses (`home`, `cache`): an earlier
/// pick's, when no start has moved it yet, is kept. A cache in the Darner folder goes along when
/// that folder moves.
pub fn save_picks(picked: &[(&str, String)], home: &Path, cache: Option<&Path>) -> io::Result<()> {
    let Some(file) = file() else { return Err(io::Error::other("no %LOCALAPPDATA%")) };
    let mut lines = read();
    for (key, value) in picked {
        let from = if *key == HOME { MOVE_HOME_FROM } else { MOVE_CACHE_FROM };
        lines.retain(|(k, _)| k != key);
        lines.push(((*key).to_owned(), value.clone()));
        let now = if *key == HOME { Some(home) } else { cache };
        if let Some(now) = now
            && !lines.iter().any(|(k, _)| k == from)
        {
            lines.push((from.to_owned(), now.display().to_string()));
        }
    }
    if let Some(cache) = cache
        && picked.iter().any(|(k, _)| *k == HOME)
        && !lines.iter().any(|(k, _)| k == MOVE_CACHE_FROM)
    {
        lines.push((MOVE_CACHE_FROM.to_owned(), cache.display().to_string()));
    }
    write_whole(&file, &text(&lines))
}

fn same(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase();
    norm(a) == norm(b)
}

/// Moves the cache from `from` to the one this start uses, unless either overlaps the data
/// folder (saves are never moved as a cache).
fn move_picked_cache(from: &Path) -> anyhow::Result<Option<String>> {
    let config = crate::Config::load()?;
    let to = config.cache_dir.as_path();
    if same(from, to) {
        return Ok(None);
    }
    for cache in [from, to] {
        if crate::policy::is_within(cache, &config.data_dir)? || crate::policy::is_within(&config.data_dir, cache)? {
            return Ok(Some(format!("Shader cache: {} overlaps the save folder {}. Skipped the move.", cache.display(), config.data_dir.display())));
        }
    }
    Ok(Some(move_cache(from, to)))
}

/// One folder inside the other: nothing can be moved between them.
fn nested(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| format!("{}\\", p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase());
    let (a, b) = (norm(a), norm(b));
    a.starts_with(&b) || b.starts_with(&a)
}

/// What a home move leaves behind: the caches (moved on their own, or made again), the logs.
fn stays(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "cache" || name.starts_with("cache-") || name == "logs" || name == FILE
}

/// Copies the old home's files (settings, saves, downloads) into the new one, never over a
/// file already there.
fn copy_home(from: &Path, to: &Path) -> io::Result<()> {
    if crate::policy::is_within(to, from).map_err(io::Error::other)? {
        if crate::policy::is_within(from, to).map_err(io::Error::other)? {
            return Ok(()); // Two spellings of the same home.
        }
        return Err(io::Error::other(format!("the picked home {} is inside the old home", to.display())));
    }
    let entries = fs::read_dir(from)?;
    fs::create_dir_all(to)?;
    // Finish reading the old home before publishing any files. If a save is locked or the
    // disk fills, the player can keep saving in the old home and the retry reads it afresh.
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::new();
    let result = (|| {
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            if stays(&name.to_string_lossy()) {
                continue;
            }
            copy_tree(&entry.path(), &to.join(name), &mut |src, dst| {
                let pending = dst.with_file_name(format!(
                    ".darner-copy-{}-{}",
                    std::process::id(),
                    staged.len()
                ));
                fs::copy(src, &pending).map_err(|e| io::Error::new(e.kind(), format!("copying {}: {e}", src.display())))?;
                fs::OpenOptions::new().write(true).open(&pending)?.sync_all()?;
                staged.push((pending, dst.to_owned()));
                Ok(())
            })?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        for (pending, _) in &staged {
            let _ = fs::remove_file(pending);
        }
        return Err(e);
    }
    for (i, (pending, dst)) in staged.iter().enumerate() {
        // Never over a file already there.
        if dst.is_file() {
            let _ = fs::remove_file(pending);
            continue;
        }
        if let Err(e) = fs::rename(pending, dst) {
            for (rest, _) in &staged[i..] {
                let _ = fs::remove_file(rest);
            }
            return Err(e);
        }
    }
    Ok(())
}

/// Copies `from` (a file or a folder) to `to`, keeping any file already at `to`.
fn copy_tree(from: &Path, to: &Path, copy_file: &mut impl FnMut(&Path, &Path) -> io::Result<()>) -> io::Result<()> {
    let kind = fs::symlink_metadata(from)?.file_type();
    if kind.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()), copy_file)?;
        }
    } else if kind.is_file() {
        match fs::symlink_metadata(to) {
            Ok(meta) if meta.is_file() || (meta.is_symlink() && to.is_file()) => {}
            Ok(_) => return Err(io::Error::other(format!("{} is not a regular file", to.display()))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => copy_file(from, to)?,
            Err(e) => return Err(e),
        }
    }
    // Source links are left out: the folder holds none of ours.
    Ok(())
}

fn is_empty_dir(p: &Path) -> bool {
    fs::read_dir(p).map_or(true, |mut d| d.next().is_none())
}

/// Copy on the destination volume and publish the completed directory in one rename.
fn copy_cache(from: &Path, to: &Path, parent: &Path) -> io::Result<()> {
    if to.try_exists()? {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "the destination already exists"));
    }
    if crate::policy::is_within(parent, from).map_err(io::Error::other)? {
        return Err(io::Error::other("the new cache's parent is inside the old cache"));
    }
    let staging = parent.join(format!(".darner-cache-move-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let copied = copy_tree(from, &staging, &mut |src, dst| fs::copy(src, dst).map(|_| ())).and_then(|()| fs::rename(&staging, to));
    if copied.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    copied
}

/// Moves the shader cache: renamed on the same drive, else copied, then the old one deleted
/// (it is ours and made again when missing). A new folder that already holds a cache is used
/// as it is and the old one kept.
fn move_cache(from: &Path, to: &Path) -> String {
    let Some(parent) = to.parent() else {
        return format!("Shader cache: choose a folder below {}. The old cache {} is kept.", to.display(), from.display());
    };
    if from.parent().is_none() {
        return format!("Shader cache: cannot move the drive root {}. Choose a cache subfolder.", from.display());
    }
    let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
    if nested(from, to) {
        return format!("Shader cache: {} and {} are one inside the other; not moved.", from.display(), to.display());
    }
    if to.exists() && !is_empty_dir(to) {
        return format!("Shader cache: {} already holds files and is used as it is; the old cache {} is kept.", to.display(), from.display());
    }
    if let Err(e) = fs::create_dir_all(parent) {
        return format!("Shader cache: could not prepare {} ({e}). The old cache {} is kept.", parent.display(), from.display());
    }
    if let Err(e) = fs::remove_dir(to)
        && e.kind() != io::ErrorKind::NotFound
    {
        return format!("Shader cache: could not prepare {} ({e}). The old cache {} is kept.", to.display(), from.display());
    }
    // F1's SAVE AND RESTART NOW starts us while the last run may still be saving its
    // pipelines: a folder with an open file cannot be renamed, so wait for it a little.
    let same_drive = |a: &Path, b: &Path| a.components().next() == b.components().next();
    for _ in 0..if same_drive(from, to) { 20 } else { 1 } {
        if fs::rename(from, to).is_ok() {
            return format!("Shader cache: moved from {} to {}.", from.display(), to.display());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    println!("Shader cache: copying {} to {} (other drive, this can take a few minutes) ...", from.display(), to.display());
    match copy_cache(from, to, parent) {
        Ok(()) => match fs::remove_dir_all(from) {
            Ok(()) => format!("Shader cache: moved to {}.", to.display()),
            Err(e) => format!("Shader cache: copied to {}; the old one at {} could not all be deleted ({e}).", to.display(), from.display()),
        },
        Err(e) => format!("Shader cache: copying to {} failed ({e}); shaders the new folder lacks are made again. The old cache {} is kept.", to.display(), from.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("darner-folders-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_last_line_of_a_key_wins_and_comments_are_skipped() {
        let lines = parse("# x\r\nDARNER_HOME=C:\\a\r\nDARNER_HOME=D:\\darner\r\nDARNER_CACHE_DIR=\r\n");
        assert_eq!(value(&lines, HOME), Some("D:\\darner"));
        assert_eq!(value(&lines, CACHE), Some(""));
        assert_eq!(lines.len(), 2);
        assert_eq!(parse(&text(&lines)), lines);
    }

    #[test]
    fn a_folder_said_from_here_is_the_same_place_from_anywhere() {
        let here = std::env::current_dir().unwrap();
        let of = |value: &str| whole(std::ffi::OsStr::new(value));
        assert_eq!(of("."), Some(here.clone()));
        assert_eq!(of(" \"darner\" "), Some(here.join("darner")));
        // Whole ones stay as they are, and nothing stays nothing.
        let all = here.to_str().unwrap();
        assert_eq!([of(all), of(&format!("\"{all}\"")), of(""), of("  ")], [None, None, None, None]);
    }

    #[test]
    fn folders_compare_without_case_or_a_last_slash() {
        assert!(same(Path::new(r"D:\Darner\"), Path::new(r"d:\darner")));
        assert!(nested(Path::new(r"D:\darner"), Path::new(r"D:\darner\cache")));
        assert!(!nested(Path::new(r"D:\darner"), Path::new(r"D:\darner-cache")));
    }

    #[test]
    fn a_failed_cache_copy_keeps_the_source() {
        let root = scratch("copy");
        let from = root.join("old");
        let to = root.join("new");
        fs::create_dir(&from).unwrap();
        fs::write(from.join("a.bin"), "first").unwrap();
        // The destination already there: refused, nothing changed.
        fs::create_dir(&to).unwrap();
        assert!(copy_cache(&from, &to, &root).is_err());
        fs::remove_dir(&to).unwrap();
        copy_cache(&from, &to, &root).unwrap();
        assert_eq!(fs::read_to_string(to.join("a.bin")).unwrap(), "first");
        assert!(from.is_dir());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2, "no staging folder left");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn a_cache_move_rejects_a_drive_root() {
        let cache = scratch("root");
        let drive = Path::new(r"Q:\");
        assert!(move_cache(&cache, drive).contains("choose a folder below"));
        assert!(move_cache(drive, &cache).contains("cannot move the drive root"));
        assert!(cache.is_dir());
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_cache_moves_and_a_home_copies_without_writing_over() {
        let tmp = scratch("home");
        let (old, new) = (tmp.join("old"), tmp.join("new"));
        fs::create_dir_all(old.join("data/saves")).unwrap();
        fs::create_dir_all(old.join("cache-next/shaders")).unwrap();
        fs::create_dir_all(old.join("logs")).unwrap();
        fs::write(old.join("data/settings.ini"), "old").unwrap();
        fs::write(old.join("data/saves/1.sav"), "save").unwrap();
        fs::write(old.join("cache-next/shaders/a.bin"), "shader").unwrap();
        fs::create_dir_all(new.join("data")).unwrap();
        fs::write(new.join("data/settings.ini"), "new").unwrap();
        copy_home(&old, &new).unwrap();
        assert_eq!(fs::read_to_string(new.join("data/settings.ini")).unwrap(), "new");
        assert_eq!(fs::read_to_string(new.join("data/saves/1.sav")).unwrap(), "save");
        assert!(!new.join("cache-next").exists() && !new.join("logs").exists());
        assert!(old.join("data/saves/1.sav").is_file(), "a home is copied, not moved");
        let leftovers: Vec<_> = fs::read_dir(new.join("data")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".darner-copy")).collect();
        assert!(leftovers.is_empty());
        let said = move_cache(&old.join("cache-next"), &new.join("cache-next"));
        assert!(said.contains("moved"), "{said}");
        assert_eq!(fs::read_to_string(new.join("cache-next/shaders/a.bin")).unwrap(), "shader");
        assert!(!old.join("cache-next").exists());
        // A new folder that already holds a cache is used as it is.
        fs::create_dir_all(old.join("cache2")).unwrap();
        fs::write(old.join("cache2/b.bin"), "b").unwrap();
        let said = move_cache(&old.join("cache2"), &new.join("cache-next"));
        assert!(said.contains("already holds"), "{said}");
        assert!(old.join("cache2/b.bin").is_file());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_home_inside_the_old_one_is_refused() {
        let tmp = scratch("inside");
        fs::create_dir_all(tmp.join("data")).unwrap();
        assert!(copy_home(&tmp, &tmp.join("sub")).is_err());
        assert!(copy_home(&tmp, &tmp).is_ok(), "the same folder is nothing to do");
        let _ = fs::remove_dir_all(&tmp);
    }
}
