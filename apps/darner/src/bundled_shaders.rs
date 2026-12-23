//! The compiled replacement shaders carried in the exe (`build.rs`
//! `bundle_replacements`), so the release is `darner.exe` alone.
//!
//! The layer reads its replacements from a `shader-replace` folder
//! (`darner_gpu::shader_replace`). `DARNER_SHADER_REPLACE` names it when the
//! user set it, and an exe in the build tree uses the tree's. Any other exe
//! uses the files it carries: they are written once to
//! `%LOCALAPPDATA%\darner\shader-replace\<bundle id>` and
//! `DARNER_SHADER_REPLACE` names that folder for this process and the
//! processes it starts (the preload's workers). A `shader-replace` folder
//! beside such an exe is not used ([`Taken::OwnOver`]): it is an older
//! package's (a set of the same build would be the same files), and its old
//! shaders took the place of the exe's fixed ones without a word.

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
/// `None` when nothing was needed (the environment names them, or the exe
/// is in the build tree) or the exe carries none.
///
/// # Safety
/// Sets an environment variable: no other thread may be running.
pub(crate) unsafe fn ensure() -> Option<String> {
    if std::env::var_os("DARNER_SHADER_REPLACE").is_some_and(|v| !v.to_string_lossy().trim().is_empty()) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let at = exe.parent()?;
    let passed_over = match taken(at, !files::FILES.is_empty()) {
        Taken::Folder => return None,
        Taken::Own => None,
        Taken::OwnOver(folder) => Some(folder),
    };
    // Under Darner's home (`DARNER_HOME` or F1 > Tools' pick, `folders::apply` before this),
    // not always `%LOCALAPPDATA%\darner`: a player who moved the home off C: saw C: fill.
    let home = darner_core::folders::home()?.join("shader-replace");
    let dir = home.join(files::BUNDLE_ID);
    let mut line = match write_out(&dir) {
        Ok(true) => format!("{} replacement shaders written to {}", files::FILES.len(), dir.display()),
        Ok(false) => format!("{} replacement shaders from {}", files::FILES.len(), dir.display()),
        Err(e) => {
            let mut line = format!("the replacement shaders could not be written to {}: {e}", dir.display());
            // (the layer then finds the folder beside the exe by itself: older shaders, rather than none)
            if let Some(folder) = passed_over {
                line.push_str(&format!("; the folder {} is used instead, its shaders may be older", folder.display()));
            }
            return Some(line);
        }
    };
    // SAFETY: the caller's: no other thread yet.
    unsafe { std::env::set_var("DARNER_SHADER_REPLACE", &dir) };
    tidy(&home, &dir);
    if let Some(folder) = passed_over {
        line.push_str(&format!(
            "; the folder {} is not used, this darner.exe carries its own (DARNER_SHADER_REPLACE=<folder> names another)",
            folder.display()
        ));
    }
    Some(line)
}

/// The set a start takes where the user names none.
#[derive(Debug, PartialEq, Eq)]
enum Taken {
    /// What the layer finds by itself: the build tree's, or whatever is there for an exe that
    /// carries none.
    Folder,
    /// The exe's own.
    Own,
    /// The exe's own, though this folder beside it holds replacements.
    OwnOver(PathBuf),
}

/// [`Taken`] for an exe in the folder `at` that carries replacements (`carries`) or not.
fn taken(at: &Path, carries: bool) -> Taken {
    if !carries {
        return Taken::Folder;
    }
    // Only a folder that holds replacements counts: an empty or emptied one (a player's leftover
    // from an older package) ran every program translated, with ray traced shadows and
    // reflections missing.
    match beside(at).into_iter().find(|d| holds_replacements(d)) {
        Some(_) if in_build_tree(at) => Taken::Folder,
        Some(folder) => Taken::OwnOver(folder),
        None => Taken::Own,
    }
}

/// Whether `dir` is a folder with at least one compiled replacement (`<hash>.<stage>.dxil`).
fn holds_replacements(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("dxil")))
    })
}

/// The build tree's `target` one and two levels above the exe's folder `at`, where it is one.
fn targets(at: &Path) -> [Option<&Path>; 2] {
    let target = |d: &&Path| d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("target"));
    [at.parent().filter(target), at.parent().and_then(Path::parent).filter(target)]
}

/// Whether an exe in the folder `at` is where a build put it.
fn in_build_tree(at: &Path) -> bool {
    targets(at).iter().any(Option::is_some)
}

/// The folders the layer looks in beside the exe (`shader_replace::candidates`).
fn beside(at: &Path) -> Vec<PathBuf> {
    let [up, two_up] = targets(at);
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
    use super::{Taken, files, mark, taken, write_out};

    /// An older package's folder beside a release exe does not take the place of the exe's own
    /// shaders; the build tree's folder does, and an exe that carries none has only folders.
    #[test]
    fn a_folder_beside_a_release_exe_is_passed_over_and_the_build_trees_is_not() {
        let root = std::env::temp_dir().join(format!("darner-bundle-taken-{}", std::process::id()));
        let with_set = |dir: std::path::PathBuf| {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("0123456789abcdef.compute.dxil"), b"old").unwrap();
            dir
        };
        let game = root.join("game");
        let old = with_set(game.join("shader-replace"));
        let emptied = root.join("emptied");
        std::fs::create_dir_all(emptied.join("shader-replace")).unwrap();
        with_set(root.join("repo").join("target").join("shader-replace"));
        let release = root.join("repo").join("target").join("release");
        let explicit = root.join("repo").join("target").join("x86_64-pc-windows-msvc").join("release");
        let got = [
            taken(&game, true),
            taken(&emptied, true),
            taken(&release, true),
            taken(&explicit, true),
            taken(&game, false),
        ];
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(got, [Taken::OwnOver(old), Taken::Own, Taken::Folder, Taken::Folder, Taken::Folder]);
    }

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
