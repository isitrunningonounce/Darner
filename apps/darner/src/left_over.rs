//! What Darner's versions with the console's program of their own ("Classic") left in the cache: the list of the game's pipelines, which the Windows
//! program is glad of ([`list_of`]), and the shaders and pipelines made for it, which nothing uses any more: 20 GB on one player's PC. A start deletes
//! them once nothing wrote there for a while ([`tidy`]), `darner clear-shaders` at once.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use darner_core::i18n;

/// The folder of the marks of finished preloads, in the cache.
const MARKS: &str = "warmed";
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

/// The list of the game's pipelines that earlier runs of the title at `exe` wrote, if there is one (carried over from an earlier cache).
#[cfg(windows)]
pub(crate) fn list_of(exe: &Path) -> Option<std::path::PathBuf> {
    let dir = crate::title::pipelines_for(Some(exe)).ok()?;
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

/// The pipelines' folder's entries `clear_shaders` deletes: the blobs' folders,
/// the game's list of pipelines with its shaders and the lists beside it, and the preload's
/// own files. Nothing else in a folder the settings may have named is touched.
fn is_shader_entry(name: &str, dir: bool) -> bool {
    if dir {
        return name == "blobs" || name.starts_with("blobs-");
    }
    matches!(
        name,
        "created-pipelines.bin"
            | "created-shaders.bin"
            | "quad-pipelines.txt"
            | "drawn-pipelines.txt"
            | "warm-done.txt"
            | "warm-bad.txt"
            | "slow-pipelines.txt"
            | "preload-index.bin"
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

/// Who still plays an earlier version beside this one has its files written to within that time, and keeps them.
const UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// The folder's bytes, where all in it was last written to before `since`. `None`: something is newer, or cannot be asked, or is a link.
fn unused_since(dir: &Path, since: SystemTime) -> Option<u64> {
    let mut bytes = 0;
    for entry in std::fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let kind = entry.file_type().ok()?;
        if kind.is_dir() {
            bytes += unused_since(&entry.path(), since)?;
        } else {
            let its = kind.is_file().then(|| entry.metadata().ok())??;
            if its.modified().ok()? >= since {
                return None;
            }
            bytes += its.len();
        }
    }
    Some(bytes)
}

/// Whether all that lies in it is what Classic's store of shaders has: folders of two hexadecimal digits.
fn is_shader_store(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.into_iter().all(|entry| {
            entry.is_ok_and(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.len() == 2 && name.bytes().all(|b| b.is_ascii_hexdigit()) && entry.file_type().is_ok_and(|kind| kind.is_dir())
            })
        })
    })
}

/// Deletes the shaders and pipelines made for the console's program where nothing was written to them since `since`. The lists stay (a new version
/// prepares by them), and so does all of the Windows program's own. How many bytes they held.
fn tidy(cache: &Path, since: SystemTime) -> u64 {
    let pipelines = std::fs::read_dir(cache.join("pipelines")).into_iter().flatten().flatten();
    let blobs = pipelines.filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && is_shader_entry(&e.file_name().to_string_lossy(), true)).map(|e| e.path());
    let shaders = Some(cache.join("shaders")).filter(|dir| dir.symlink_metadata().is_ok_and(|its| its.is_dir()) && is_shader_store(dir));
    let old = blobs.chain(shaders).filter_map(|dir| unused_since(&dir, since).map(|bytes| (dir, bytes)));
    old.filter(|(dir, _)| std::fs::remove_dir_all(dir).inspect_err(|e| println!("cache          could not delete {}: {e}", dir.display())).is_ok())
        .map(|(_, bytes)| bytes)
        .sum()
}

/// [`tidy`] beside the rest of a start, which does not wait for it.
pub(crate) fn tidy_beside(cache: &Path) {
    let (cache, Some(since)) = (cache.to_owned(), SystemTime::now().checked_sub(UNUSED)) else { return };
    std::thread::spawn(move || {
        let freed = tidy(&cache, since);
        if freed > 0 {
            println!("cache          deleted what earlier versions of Darner left there and nothing uses any more: {:.0} MB", freed as f64 / 1e6);
        }
    });
}

/// `darner clear-shaders [EXE]`: deletes what is kept there. Settings, saves and logs are not in the cache and stay; so does what the Windows program
/// goes by, in the folder `native` beside `darner.exe`, and the graphics driver's own shader cache, which Windows' Disk Cleanup clears.
pub(crate) fn clear_shaders(exe: Option<&Path>) -> Result<()> {
    let cfg = darner_core::Config::load()?;
    let pipelines = crate::title::pipelines_for(exe)?;
    println!("{}", i18n::format("preload.clear.clearing", &[&cfg.cache_dir.display()]));
    let freed = clear_shaders_in(&cfg.cache_dir, &pipelines)
        .with_context(|| format!("clearing the shader cache in {} (is the game still running?)", cfg.cache_dir.display()))?;
    println!("{}", i18n::format("preload.clear.done", &[&format!("{:.0}", freed as f64 / 1e6)]));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_cache_gets_the_newest_older_list() {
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

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("darner-preload-start-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_what_classic_left_and_nobody_wrote_to_lately_is_tidied_away() {
        let cache = scratch("tidy");
        let put = |path: &str, bytes: usize| {
            let path = cache.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![0u8; bytes]).unwrap();
        };
        put("shaders/ab/entry", 10);
        put("pipelines/blobs-windows-v2-x/00/cd", 20);
        let keeps = ["pipelines/created-pipelines.bin", "pipelines/created-shaders.bin", "pipelines/pc/pipelines.bin", "dstorage/data.bin", "images/kept"];
        keeps.iter().for_each(|path| put(path, 5));
        let there = |path: &str| cache.join(path).exists();

        // Written to since: somebody plays the earlier version still.
        assert_eq!(tidy(&cache, SystemTime::now() - UNUSED), 0);
        assert!(there("shaders/ab/entry") && there("pipelines/blobs-windows-v2-x/00/cd"));

        let later = SystemTime::now() + Duration::from_secs(60);
        assert_eq!(tidy(&cache, later), 30);
        assert!(!there("shaders") && !there("pipelines/blobs-windows-v2-x"));
        assert!(keeps.iter().all(|path| there(path)));
        assert_eq!(tidy(&cache, later), 0);

        // A folder of that name with something else in it is not Classic's.
        put("shaders/ab/entry", 10);
        put("shaders/mine.hlsl", 1);
        assert_eq!(tidy(&cache, later), 0);
        assert!(there("shaders/mine.hlsl") && there("shaders/ab/entry"));
        let _ = std::fs::remove_dir_all(&cache);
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
