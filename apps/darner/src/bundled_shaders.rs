//! The compiled replacement shaders carried in the exe (`build.rs`
//! `bundle_replacements`), so the release is `darner.exe` alone.
//!
//! The layer reads its replacements from a `shader-replace` folder
//! (`darner_gpu::shader_replace`): beside the exe, or `DARNER_SHADER_REPLACE`.
//! When neither is there, the files this exe carries are written once to
//! `%LOCALAPPDATA%\darner\shader-replace\<bundle id>` and
//! `DARNER_SHADER_REPLACE` names that folder for this process and the
//! processes it starts (the preload's workers). A folder beside the exe still
//! wins, as before: a developer's or a package's set is used as it is.

use std::path::{Path, PathBuf};

mod files {
    include!(concat!(env!("OUT_DIR"), "/bundled_shaders.rs"));
}

/// The mark beside a complete folder (`<id>.complete`, not inside it: the
/// layer reads every file in the folder as a replacement). A folder without
/// its mark is written again.
fn mark(dir: &Path) -> PathBuf {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    dir.with_file_name(format!("{name}.complete"))
}

/// Makes the replacements available and says how, for the start's lines;
/// `None` when nothing was needed (the environment or a folder beside the
/// exe names them) or the exe carries none.
///
/// # Safety
/// Sets an environment variable: no other thread may be running.
pub(crate) unsafe fn ensure() -> Option<String> {
    if std::env::var_os("DARNER_SHADER_REPLACE").is_some_and(|v| !v.to_string_lossy().trim().is_empty()) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let at = exe.parent()?;
    // A folder beside the exe wins only when it holds replacements: an empty or emptied one
    // (a player's leftover from an older package) ran every program translated, with ray traced
    // shadows and reflections missing.
    if beside(at).iter().any(|d| holds_replacements(d)) {
        return None;
    }
    if files::FILES.is_empty() {
        return None;
    }
    // Under Darner's home (`DARNER_HOME` or F1 > Tools' pick, `folders::apply` before this),
    // not always `%LOCALAPPDATA%\darner`: a player who moved the home off C: saw C: fill.
    let home = darner_core::folders::home()?.join("shader-replace");
    let dir = home.join(files::BUNDLE_ID);
    let line = match write_out(&dir) {
        Ok(true) => format!("{} replacement shaders written to {}", files::FILES.len(), dir.display()),
        Ok(false) => format!("{} replacement shaders from {}", files::FILES.len(), dir.display()),
        Err(e) => return Some(format!("the replacement shaders could not be written to {}: {e}", dir.display())),
    };
    // SAFETY: the caller's: no other thread yet.
    unsafe { std::env::set_var("DARNER_SHADER_REPLACE", &dir) };
    tidy(&home, &dir);
    Some(line)
}

/// Whether `dir` is a folder with at least one compiled replacement (`<hash>.<stage>.dxil`).
fn holds_replacements(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("dxil")))
    })
}

/// The folders the layer looks in beside the exe (`shader_replace::candidates`).
fn beside(at: &Path) -> Vec<PathBuf> {
    let target = |d: &&Path| d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("target"));
    let up = at.parent().filter(target);
    let two_up = at.parent().and_then(Path::parent).filter(target);
    [Some(at), up, two_up].into_iter().flatten().map(|d| d.join("shader-replace")).collect()
}

/// Writes the files into `dir` unless it is complete already; whether they were written.
fn write_out(dir: &Path) -> std::io::Result<bool> {
    if mark(dir).is_file() && dir.is_dir() {
        return Ok(false);
    }
    let parent = dir.parent().unwrap_or(dir);
    std::fs::create_dir_all(parent)?;
    // Into a folder of this process first, then renamed: two starts at once
    // never read a half-written set.
    let partial = parent.join(format!("{}.partial-{}", files::BUNDLE_ID, std::process::id()));
    let _ = std::fs::remove_dir_all(&partial);
    for (rel, bytes) in files::FILES {
        let path = partial.join(rel);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(&path, crate::packed::inflate(bytes)?)?;
    }
    let _ = std::fs::remove_dir_all(dir);
    match std::fs::rename(&partial, dir) {
        Ok(()) => {
            std::fs::write(mark(dir), files::BUNDLE_ID)?;
            Ok(true)
        }
        // Another start finished first: its set is the same.
        Err(_) if mark(dir).is_file() => {
            let _ = std::fs::remove_dir_all(&partial);
            Ok(false)
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&partial);
            Err(e)
        }
    }
}

/// Removes the sets older exes wrote (complete ones only; a partial one may be another start's).
fn tidy(home: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(home) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path != keep && path.is_dir() && mark(&path).is_file() {
            let _ = std::fs::remove_dir_all(&path);
            let _ = std::fs::remove_file(mark(&path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{files, mark, write_out};

    #[test]
    fn the_exe_carries_the_replacements() {
        assert!(files::FILES.len() > 50, "{} files", files::FILES.len());
        assert!(files::FILES.iter().any(|(rel, _)| rel.ends_with(".dxil")));
        assert!(files::FILES.iter().all(|(rel, bytes)| !rel.contains('\\') && !bytes.is_empty()));
    }

    #[test]
    fn a_set_is_written_once_and_whole() {
        let root = std::env::temp_dir().join(format!("darner-bundle-test-{}", std::process::id()));
        let dir = root.join(files::BUNDLE_ID);
        assert!(write_out(&dir).unwrap());
        assert!(mark(&dir).is_file());
        assert!(std::fs::read_dir(&dir).unwrap().flatten().all(|e| e.file_name() != "complete"), "nothing but shaders inside");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2, "the set and its mark, no partial folder");
        let (rel, bytes) = files::FILES[0];
        assert_eq!(std::fs::read(dir.join(rel)).unwrap(), crate::packed::inflate(bytes).unwrap());
        assert!(!write_out(&dir).unwrap(), "a complete set is not written again");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
