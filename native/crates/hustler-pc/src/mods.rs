//! Native mods: every `.dll` and `.asi` in Darner's `mods` folders
//! ([`dirs_of`]: those a start without this program reads, and `mods` beside
//! this program) is loaded before the title starts. Ported from LarpCity's
//! and Darner's `apps/larp/src/mods.rs`. `LARP_NO_MODS=1` turns the folders off.
//!
//! A `winmm.dll` proxy beside `darner.exe`, one folder up from this program,
//! is loaded by its full path before them ([`load_winmm`]).
//! `LARP_HOST_NAME=<file name>` ([`host_name`]): the main module goes by that
//! name while all of this loads.
//!
//! The `.asi` files beside a plugin host ([`ASI_HOSTS`], ViceHook) are left
//! to that host, which loads them itself once it has loaded; if it fails to
//! load, they are loaded here as without it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

mod host_name;

/// Plugin hosts that load the `.asi` files beside them themselves.
const ASI_HOSTS: &[&str] = &["vicehook.dll"];

/// What happened to one mod file in [`load_folders`].
#[derive(Debug, PartialEq, Eq)]
enum ModEvent {
    /// Loaded.
    Loaded(PathBuf),
    /// `LoadLibraryW` failed with this Windows error.
    Failed(PathBuf, u32),
    /// An `.asi` beside a plugin host that loaded: the host loads it. Loaded
    /// here as well, it would run twice, or fail with error 126 when it sorts
    /// before the host DLL it imports.
    LeftToHost { asi: PathBuf, host: PathBuf },
}

#[cfg(windows)]
fn load_library(path: &Path) -> Result<(), u32> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
        fn GetLastError() -> u32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: a NUL-terminated UTF-16 path; the module stays loaded for the process.
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    if handle.is_null() {
        // SAFETY: plain query of this thread's last error.
        Err(unsafe { GetLastError() })
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn load_library(_path: &Path) -> Result<(), u32> {
    Err(0)
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn file_stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Loads the mods of `folders` (each one's `.dll` and `.asi` files, the
/// folders in search order) with `load`, by file name within a folder, a file
/// name already seen in an earlier folder skipped, and tells `event` what
/// happened to each. In a folder with a plugin host, the `.asi` files wait
/// for the host's result: left to the host once it has loaded, else loaded
/// after it, as without a host.
fn load_folders(folders: Vec<Vec<PathBuf>>, mut load: impl FnMut(&Path) -> Result<(), u32>, mut event: impl FnMut(ModEvent)) {
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase());
    let mut seen: HashSet<String> = HashSet::new();
    let mut load_one = |path: PathBuf, event: &mut dyn FnMut(ModEvent)| -> bool {
        match load(&path) {
            Ok(()) => {
                event(ModEvent::Loaded(path));
                true
            }
            Err(code) => {
                event(ModEvent::Failed(path, code));
                false
            }
        }
    };
    for mut files in folders {
        files.sort();
        let host = files
            .iter()
            .find(|p| lower(p).is_some_and(|n| ASI_HOSTS.contains(&n.as_str()) && !seen.contains(&n)))
            .cloned();
        let mut waiting: Vec<PathBuf> = Vec::new();
        let mut host_loaded = false;
        for path in files {
            let Some(name) = lower(&path) else { continue };
            if !seen.insert(name) {
                continue;
            }
            if host.is_some() && has_ext(&path, "asi") {
                waiting.push(path);
            } else if host.as_ref() == Some(&path) {
                host_loaded = load_one(path, &mut event);
            } else {
                load_one(path, &mut event);
            }
        }
        for asi in waiting {
            match &host {
                Some(host) if host_loaded => event(ModEvent::LeftToHost { asi, host: host.clone() }),
                _ => {
                    load_one(asi, &mut event);
                }
            }
        }
    }
}

/// The folder of this program's parts beside `darner.exe` (`apps/darner/src/native.rs`).
const NATIVE: &str = "native";

/// The folder `darner.exe` is in: the one above `program`, this program's, if that is called [`NATIVE`]; else this program stands where it would.
fn darners(program: &Path) -> Option<&Path> {
    if program.file_name().is_some_and(|name| name.eq_ignore_ascii_case(NATIVE)) { program.parent() } else { Some(program) }
}

/// The folders mods are read from, in order, each once: `named` (`LARP_MODS_DIR`); those Darner reads (`mods` in the folder above `darner.exe`'s,
/// beside it, and in `%LOCALAPPDATA%\darner`); and `mods` beside this program, whose folder is `program`.
fn dirs_of(named: Option<PathBuf>, program: Option<&Path>, local: Option<&Path>) -> Vec<PathBuf> {
    let darner = program.and_then(darners);
    let beside = [darner.and_then(Path::parent), darner].into_iter().flatten().map(|dir| dir.join("mods"));
    let local = local.map(|dir| dir.join("darner").join("mods"));
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in named.into_iter().chain(beside).chain(local).chain(program.map(|dir| dir.join("mods"))) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// Loads a `winmm.dll` that lies beside `darner.exe`, if this program runs from the folder below it. (One beside this program is Windows' to load.)
fn load_winmm(program: &Path) {
    let Some(proxy) = darners(program).filter(|&dir| dir != program).map(|dir| dir.join("winmm.dll")) else { return };
    if !proxy.is_file() || program.join("winmm.dll").is_file() {
        return;
    }
    match load_library(&proxy) {
        Ok(()) => tracing::info!(path = %proxy.display(), "mods: the winmm.dll beside darner.exe is loaded"),
        Err(code) => tracing::warn!(path = %proxy.display(), error = code, "mods: the winmm.dll beside darner.exe did not load"),
    }
}

/// Loads a `winmm.dll` proxy, then the `.dll` and `.asi` mods ([`dirs_of`], [`load_folders`]), the mods unless `LARP_NO_MODS=1`.
pub fn load_mods() {
    if std::env::var("LARP_ULTRAWIDE").is_ok_and(|v| v.trim() == "1") {
        tracing::warn!("mods: pictures wider than 16:9 (LARP_ULTRAWIDE=1) are not there yet in this program");
    }
    let program = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned()));
    let folder = |variable: &str| std::env::var_os(variable).filter(|value| !value.is_empty()).map(PathBuf::from);
    let _name = host_name::apply();
    if let Some(program) = &program {
        load_winmm(program);
    }
    if std::env::var("LARP_NO_MODS").is_ok_and(|v| v.trim() == "1") {
        tracing::info!("mods: off (LARP_NO_MODS=1)");
        return;
    }
    let dirs = dirs_of(folder("LARP_MODS_DIR"), program.as_deref(), folder("LOCALAPPDATA").as_deref());
    let there: Vec<String> = dirs.iter().filter(|dir| dir.is_dir()).map(|dir| dir.display().to_string()).collect();
    tracing::info!("mods: folders read: {}", if there.is_empty() { "none is there".to_owned() } else { there.join(", ") });
    let folders: Vec<Vec<PathBuf>> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && (has_ext(p, "dll") || has_ext(p, "asi")))
                .collect()
        })
        .collect();
    load_folders(folders, load_library, |event| match event {
        ModEvent::Loaded(dll) => {
            let name = file_stem(&dll);
            tracing::info!(mod_name = %name, path = %dll.display(), "mod loaded");
        }
        ModEvent::Failed(dll, code) => {
            let name = file_stem(&dll);
            tracing::warn!(mod_name = %name, path = %dll.display(), error = code, "mod failed to load");
        }
        ModEvent::LeftToHost { asi, host } => {
            let name = file_stem(&asi);
            tracing::info!(mod_name = %name, path = %asi.display(), host = %host.display(), "mod left to its plugin host");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{ModEvent, dirs_of, load_folders};
    use std::path::{Path, PathBuf};

    #[test]
    fn the_folders_are_darners_wherever_this_program_lies() {
        let local = Path::new("L");
        let below = dirs_of(None, Some(Path::new("root/bin/native")), Some(local));
        assert_eq!(below, ["root/mods", "root/bin/mods", "L/darner/mods", "root/bin/native/mods"].map(PathBuf::from));
        // Where `darner.exe` would be: beside it is its own, once.
        let beside = dirs_of(Some("mine".into()), Some(Path::new("root/bin")), Some(local));
        assert_eq!(beside, ["mine", "root/mods", "root/bin/mods", "L/darner/mods"].map(PathBuf::from));
        assert!(dirs_of(None, None, None).is_empty());
    }

    fn run(folders: Vec<Vec<&str>>, fail: &[&str]) -> Vec<ModEvent> {
        let folders = folders.into_iter().map(|f| f.into_iter().map(PathBuf::from).collect()).collect();
        let mut events = Vec::new();
        load_folders(
            folders,
            |p| if fail.iter().any(|f| p.ends_with(f)) { Err(126) } else { Ok(()) },
            |e| events.push(e),
        );
        events
    }

    #[test]
    fn loads_dlls_and_asis_and_skips_duplicate_names() {
        let events = run(vec![vec!["a/menu.dll", "a/trainer.asi"], vec!["b/MENU.dll", "b/other.dll"]], &[]);
        assert_eq!(
            events,
            vec![
                ModEvent::Loaded("a/menu.dll".into()),
                ModEvent::Loaded("a/trainer.asi".into()),
                ModEvent::Loaded("b/other.dll".into()),
            ]
        );
    }

    #[test]
    fn asis_beside_vicehook_are_left_to_it_unless_it_fails() {
        let events = run(vec![vec!["m/x.asi", "m/ViceHook.dll"]], &[]);
        assert_eq!(
            events,
            vec![
                ModEvent::Loaded("m/ViceHook.dll".into()),
                ModEvent::LeftToHost { asi: "m/x.asi".into(), host: "m/ViceHook.dll".into() },
            ]
        );
        let events = run(vec![vec!["m/x.asi", "m/ViceHook.dll"]], &["ViceHook.dll"]);
        assert_eq!(
            events,
            vec![ModEvent::Failed("m/ViceHook.dll".into(), 126), ModEvent::Loaded("m/x.asi".into())]
        );
    }
}
