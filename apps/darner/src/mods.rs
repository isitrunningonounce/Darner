//! Native mod DLL/ASI loader and MFG Unlocker loader for `darner`.
//!
//! - `DARNER_MFG_UNLOCKER=1` (or `true`/`on`) or `DARNER_MFG_UNLOCKER_DLL=<path>`: enables the
//!   built-in native MFG unlocker (`2x`–`6x` on RTX 40 Ada / RTX 50 Blackwell) and also loads
//!   an external MFG Unlocker DLL (`winmm.dll` or `MFGUnlocker.dll`) before the D3D12 device or
//!   Streamline initializes when present (picking Streamline automatically if external proxy +
//!   Streamline files exist on RTX 30/20-series GPUs via `fg_choice`).
//! - Built-in `mods\` loader: loads every `.dll` / `.asi` in `<darner-root>\mods`, `<exe-dir>\mods`,
//!   and `%LOCALAPPDATA%\darner\mods` (deduplicated by filename). Set `DARNER_NO_MODS=1` to disable.
//!   The `.asi` files beside `ViceHook.dll` are left to ViceHook, which loads them itself,
//!   once it has loaded; if it fails to load, darner loads them as without it.
//! - A `winmm.dll` proxy beside `darner.exe`: `winmm.dll` is delay-loaded (`build.rs`), so it is
//!   loaded here, first, by its full path, instead of while Windows starts the process (the
//!   log and the run summary say which `winmm.dll` was loaded and from where).
//! - `DARNER_HOST_NAME=<file name>` (`host_name`): the main module goes by that name while all of
//!   the above load, for mods that only start in a host program they know.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Non-system `winmm.dll` proxy loaded beside `darner.exe` by [`load_winmm`].
static WINMM_PROXY: OnceLock<PathBuf> = OnceLock::new();

#[cfg(windows)]
fn load_library(path: &Path) -> Result<(), u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated UTF-16 path.
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    if handle.is_null() {
        Err(unsafe { GetLastError() })
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn load_library(_path: &Path) -> Result<(), u32> {
    Err(0)
}

/// Whether an external MFG Unlocker DLL was loaded.
#[allow(dead_code)]
pub fn mfg_loaded() -> bool {
    darner_hle::mfg::external_loaded()
}

/// Whether MFG Unlocker is asked for: `DARNER_MFG_UNLOCKER=1`/`true`/`on` (the
/// environment's, or the settings menu's start option) or
/// `DARNER_MFG_UNLOCKER_DLL`.
fn mfg_asked() -> bool {
    std::env::var_os("DARNER_MFG_UNLOCKER_DLL").is_some_and(|v| !v.is_empty()) || darner_hle::mfg::enabled()
}

/// Where an external MFG Unlocker DLL (`winmm.dll` or `MFGUnlocker.dll`) is
/// looked for, in order: `DARNER_MFG_UNLOCKER_DLL` alone when set, else the
/// Darner folder's (`DARNER_HOME`, or `%LOCALAPPDATA%\darner`) `mfg` and
/// `mfg-unlocker`, `<exe dir>\mfg`, `<exe dir>\..\mfg`,
/// `<exe dir>\..\mfg-unlocker`, then `%LOCALAPPDATA%\darner\mfg` and
/// `mfg-unlocker`, falling back to a `winmm.dll` proxy beside `darner.exe`.
fn mfg_candidates() -> Vec<PathBuf> {
    if let Some(explicit) = std::env::var_os("DARNER_MFG_UNLOCKER_DLL")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return vec![explicit];
    }
    let exe = std::env::current_exe().ok();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    mfg_candidates_in(
        exe.as_deref().and_then(Path::parent),
        darner_core::folders::home().as_deref(),
        local.as_deref(),
    )
}

/// [`mfg_candidates`] without the environment: the exe's folder, the Darner
/// folder and `%LOCALAPPDATA%`. Each folder is listed once, first one wins.
fn mfg_candidates_in(bin_dir: Option<&Path>, home: Option<&Path>, local: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut add = |dir: PathBuf| {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    };
    if let Some(home) = home {
        add(home.join("mfg"));
        add(home.join("mfg-unlocker"));
    }
    if let Some(bin_dir) = bin_dir {
        add(bin_dir.join("mfg"));
        if let Some(root) = bin_dir.parent() {
            add(root.join("mfg"));
            add(root.join("mfg-unlocker"));
        }
    }
    if let Some(local) = local {
        add(local.join("darner").join("mfg"));
        add(local.join("darner").join("mfg-unlocker"));
    }
    let mut candidates: Vec<PathBuf> = dirs
        .into_iter()
        .flat_map(|dir| [dir.join("winmm.dll"), dir.join("MFGUnlocker.dll")])
        .collect();
    if let Some(bin_dir) = bin_dir {
        candidates.push(bin_dir.join("winmm.dll"));
    }
    candidates
}

/// What MFG Unlocker needs that is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Missing {
    /// Streamline's files (`darner_hle::slfg::find_runtime`).
    Streamline,
    /// The unlocker's own `winmm.dll`.
    Proxy,
    Both,
}

/// What is done about the frame generation backend at the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FgChoice {
    /// The Streamline backend is picked for the unlocker
    /// (`darner_hle::slfg::prefer`); else the backend is as without it.
    streamline: bool,
    /// What the one warning is of, if there is one.
    warn: Option<Missing>,
}

/// The frame generation backend with MFG Unlocker. The unlocker lets DLSS
/// frame generation through only once Streamline has started; on darner's own
/// NGX path it refuses every creation (`0xBAD00001`). So with the unlocker
/// asked for (`unlocker`), no backend named by the user (`backend_named`:
/// `DARNER_FG_BACKEND` is set, by a pick in F1 too), Streamline's files found (`streamline`) and
/// the unlocker's `winmm.dll` found (`proxy`), Streamline is picked. A
/// backend the user named stands; without the unlocker nothing is done.
/// Whatever is missing is warned of once and the backend left as it was.
fn fg_choice(unlocker: bool, backend_named: bool, streamline: bool, proxy: bool) -> FgChoice {
    let leave = |warn| FgChoice { streamline: false, warn };
    if !unlocker {
        return leave(None);
    }
    if backend_named {
        // Streamline's own start says what it misses.
        return leave((!proxy).then_some(Missing::Proxy));
    }
    match (streamline, proxy) {
        (true, true) => FgChoice { streamline: true, warn: None },
        (false, true) => leave(Some(Missing::Streamline)),
        (true, false) => leave(Some(Missing::Proxy)),
        (false, false) => leave(Some(Missing::Both)),
    }
}

fn folders(paths: &[PathBuf]) -> String {
    let shown: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    if shown.is_empty() { "no folder".to_owned() } else { shown.join(", ") }
}

/// The one warning of [`fg_choice`]: each file missing, where it was looked
/// for and what follows, then what to do on a line of its own. `streamline` is what
/// `darner_hle::slfg::find_runtime` missed, `proxy` every path tried for the
/// unlocker's `winmm.dll`.
fn fg_warning(missing: Missing, streamline: Option<&darner_hle::slfg::MissingFile>, proxy: &[PathBuf]) -> String {
    let mut lines = Vec::new();
    if matches!(missing, Missing::Proxy | Missing::Both) {
        lines.push(format!(
            "MFG Unlocker: its winmm.dll was not found (looked for: {}), so it is not loaded",
            folders(proxy)
        ));
        lines.push(
            "put it in an mfg or mfg-unlocker folder (in the Darner folder, or beside darner.exe), or set \
             DARNER_MFG_UNLOCKER_DLL to the file"
                .to_owned(),
        );
    }
    if matches!(missing, Missing::Streamline | Missing::Both) {
        let nowhere: &[PathBuf] = &[];
        let (file, searched) = streamline.map_or(("sl.interposer.dll", nowhere), |m| (m.file, m.searched.as_slice()));
        lines.push(format!(
            "MFG Unlocker: Streamline's {file} was not found (looked in: {}), so frame generation stays on the ngx \
             backend, where the unlocker refuses DLSS frame generation",
            folders(searched)
        ));
        lines.push(
            "put sl.interposer.dll, sl.common.dll, sl.dlss_g.dll, sl.reflex.dll and sl.pcl.dll in the streamline \
             folder beside darner.exe, or set DARNER_STREAMLINE_DIR to their folder"
                .to_owned(),
        );
    }
    lines.join("\n  ")
}

fn should_use_builtin_unlocker(has_dll: bool, explicit_dll: bool, arch: darner_hle::mfg::Arch) -> bool {
    !has_dll && !explicit_dll && arch != darner_hle::mfg::Arch::AmpereTuring
}

/// Whether the built-in unlocker takes the frame generation to Darner's own path: on an RTX 40,
/// where Streamline keeps to the one frame the card said ([`darner_hle::slfg::prefer_own`]). Not
/// where the user named a backend.
fn builtin_takes_own_path(arch: darner_hle::mfg::Arch, backend_named: bool) -> bool {
    arch == darner_hle::mfg::Arch::Ada && !backend_named
}

/// Loads MFG Unlocker before D3D12 / Streamline initialization when
/// requested, and picks the frame generation backend it works with
/// ([`fg_choice`]).
pub fn load_mfg() {
    if !mfg_asked() {
        return;
    }
    let explicit_dll = std::env::var_os("DARNER_MFG_UNLOCKER_DLL").is_some_and(|v| !v.is_empty());
    let searched = mfg_candidates();
    let dll = searched.iter().find(|p| p.is_file()).cloned();
    let beside_proxy = (!explicit_dll).then(|| WINMM_PROXY.get().cloned()).flatten();
    let arch = darner_hle::mfg::arch();
    let backend_named = std::env::var_os("DARNER_FG_BACKEND").is_some_and(|v| !v.to_string_lossy().trim().is_empty());
    if should_use_builtin_unlocker(dll.is_some() || beside_proxy.is_some(), explicit_dll, arch) {
        tracing::info!(
            ?arch,
            "DARNER_MFG_UNLOCKER=1: built-in native MFG unlocker active (no external mfg\\winmm.dll needed on RTX 40/50)"
        );
        if builtin_takes_own_path(arch, backend_named) {
            darner_hle::slfg::prefer_own();
            tracing::info!("frame generation: darner's own path picked for the built-in MFG unlocker (DARNER_FG_BACKEND is not set)");
        }
        return;
    }
    let streamline = darner_hle::slfg::find_runtime();
    let has_proxy = dll.is_some() || beside_proxy.is_some();
    let choice = fg_choice(true, backend_named, streamline.is_ok(), has_proxy);
    if let Some(missing) = choice.warn {
        tracing::warn!("{}", fg_warning(missing, streamline.as_ref().err(), &searched));
    }
    if has_proxy && std::env::var("DARNER_FG_BACKEND").is_ok_and(|v| v.trim().eq_ignore_ascii_case("ngx")) {
        tracing::warn!(
            "MFG Unlocker: frame generation is set to darner's own pacing, where DLSS frame generation is refused beside the unlocker; auto or Streamline in F1 works with it"
        );
    }
    let already_loaded_beside = beside_proxy.as_ref().is_some_and(|proxy| {
        dll.as_ref().is_none_or(|d| {
            d.to_string_lossy()
                .eq_ignore_ascii_case(&proxy.to_string_lossy())
        })
    });
    if already_loaded_beside
        && let Some(proxy) = beside_proxy
    {
        darner_hle::mfg::set_external_loaded(true);
        if choice.streamline
            && let Ok(dir) = &streamline
        {
            darner_hle::slfg::prefer();
            tracing::info!(
                streamline = %dir.display(),
                "frame generation: Streamline backend picked for MFG Unlocker (DARNER_FG_BACKEND is not set)"
            );
        }
        tracing::info!(
            path = %proxy.display(),
            "MFG Unlocker active via winmm.dll proxy already loaded beside darner.exe (Backspace opens its menu)"
        );
        eprintln!("MFG Unlocker active ({}). Backspace opens its menu.", proxy.display());
        warn_ampere_external_unlocker_dlss();
        return;
    }
    let Some(dll) = dll else { return };
    if streamline.is_err() && !backend_named {
        tracing::warn!(
            path = %dll.display(),
            "MFG Unlocker DLL not loaded because Streamline runtime is missing (avoids 0xBAD00001 on NGX)"
        );
        return;
    }
    match load_library(&dll) {
        Ok(()) => {
            darner_hle::mfg::set_external_loaded(true);
            if choice.streamline
                && let Ok(dir) = &streamline
            {
                darner_hle::slfg::prefer();
                tracing::info!(
                    streamline = %dir.display(),
                    "frame generation: Streamline backend picked for MFG Unlocker (DARNER_FG_BACKEND is not set)"
                );
            }
            tracing::info!(path = %dll.display(), "MFG Unlocker loaded (Backspace opens its menu)");
            eprintln!("MFG Unlocker loaded ({}). Backspace opens its menu.", dll.display());
            warn_ampere_external_unlocker_dlss();
        }
        Err(code) => {
            tracing::warn!(path = %dll.display(), error = code, "MFG Unlocker failed to load");
            eprintln!("MFG Unlocker did not load (Windows error {code}): running without it.");
        }
    }
}

/// External MFG Unlocker detours NGX; on Ampere/Turing that often breaks darner's
/// direct DLSS SuperSampling init (`0xBAD00004`) while Streamline FG still works
/// (#818, #1080). Ada/Blackwell use the built-in unlocker path above and skip this.
fn warn_ampere_external_unlocker_dlss() {
    if !matches!(darner_hle::mfg::arch(), darner_hle::mfg::Arch::AmpereTuring) {
        return;
    }
    tracing::warn!(
        "MFG Unlocker (external): on RTX 20/30 the unlocker's NGX detours often make darner's DLSS \
         upscaler fail with 0xBAD00004; Streamline frame generation still works. For DLSS \
         SuperSampling without that error, unset DARNER_MFG_UNLOCKER or remove the unlocker DLL \
         (see #818 / #1080)."
    );
}

/// Plugin hosts that load every `.asi` in their own folder themselves (lowercase
/// file names). ViceHook's `loadPlugins` loads each `*.asi` beside `ViceHook.dll`
/// from a copy in `%TEMP%`, so that Insert can reload them.
const ASI_HOSTS: &[&str] = &["vicehook.dll"];

/// What happened to one mod file in [`load_folders`].
#[derive(Debug, PartialEq, Eq)]
enum ModEvent {
    /// darner loaded it.
    Loaded(PathBuf),
    /// darner's `LoadLibraryW` failed with this Windows error.
    Failed(PathBuf, u32),
    /// An `.asi` beside a plugin host ([`ASI_HOSTS`]) that darner loaded: the
    /// host loads it. Loaded by darner as well, it would run twice (once from the
    /// mods folder, once from the host's copy), or fail with error 126 when it
    /// sorts before the host DLL it imports.
    LeftToHost { asi: PathBuf, host: PathBuf },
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
/// happened to each. In a folder with a plugin host darner loads (one that is
/// not a duplicate of a host in an earlier folder), the `.asi` files wait for
/// the host's result: left to the host once it has loaded, else loaded by
/// darner after it, as without a host.
fn load_folders(
    folders: Vec<Vec<PathBuf>>,
    mut load: impl FnMut(&Path) -> Result<(), u32>,
    mut event: impl FnMut(ModEvent),
) {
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

/// Loads `.dll` and `.asi` mods from `<darner-root>\mods`, `<exe-dir>\mods`, and
/// `%LOCALAPPDATA%\darner\mods` ([`load_folders`]).
pub fn load_mods() {
    if std::env::var("DARNER_NO_MODS").is_ok_and(|v| v.trim() == "1") {
        return;
    }
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            if let Some(root) = bin_dir.parent() {
                dirs.push(root.join("mods"));
            }
            dirs.push(bin_dir.join("mods"));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.push(local.join("darner").join("mods"));
    }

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
            eprintln!("Mod {name} loaded ({}).", dll.display());
        }
        ModEvent::Failed(dll, code) => {
            let name = file_stem(&dll);
            tracing::warn!(mod_name = %name, path = %dll.display(), error = code, "mod failed to load");
            eprintln!("Mod {name} did not load (Windows error {code}): running without it.");
        }
        ModEvent::LeftToHost { asi, host } => {
            let name = file_stem(&asi);
            let host_file = host.file_name().unwrap_or_default().to_string_lossy();
            tracing::info!(
                mod_name = %name,
                path = %asi.display(),
                host = %host.display(),
                "mod left to its plugin host"
            );
            eprintln!("Mod {name}: left to {host_file}, which loads the .asi files beside it.");
        }
    });
}

/// Loads MFG Unlocker, `winmm.dll` (a proxy beside `darner.exe`, else Windows'
/// own), and `mods\`, in that order. `host` (from `host_name::apply`,
/// called before anything else that can load a mod) is dropped, and the main
/// module's real name back, when they are loaded.
pub fn load_all(host: crate::host_name::Guard) {
    load_graphics_once(host.shown_as());
    load_mods();
    drop(host);
}

/// The graphics hooks shared by gameplay and each preload process. General mods
/// must not be loaded in a compiler worker, where no title is running.
fn load_graphics_once(host_name: Option<&str>) {
    static GRAPHICS: std::sync::Once = std::sync::Once::new();
    GRAPHICS.call_once(|| {
        load_mfg();
        load_winmm(host_name);
    });
}

/// Load only graphics hooks before automatic preloading; keep general game mods
/// deferred until the preloader has finished. The later `load_all` reuses them.
pub(crate) fn load_graphics(host: crate::host_name::Guard) {
    load_graphics_once(host.shown_as());
    drop(host);
}

/// Initialize graphics hooks before a preload process probes the adapter. Restore
/// the real executable name before it hashes itself or starts compiler children.
pub(crate) fn load_for_preload() {
    load_graphics(crate::host_name::apply());
}

#[cfg(all(test, windows))]
#[path = "mods/graphics_tests.rs"]
mod graphics_tests;

/// Loads (or finds) `winmm.dll` and says which one it is: the proxy beside
/// `darner.exe`, loaded by its full path, or Windows' own. Skips loading if
/// an external MFG Unlocker already loaded.
#[cfg(windows)]
fn load_winmm(host_name: Option<&str>) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW, LoadLibraryW};
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    if darner_hle::mfg::external_loaded() {
        let name: Vec<u16> = "winmm.dll\0".encode_utf16().collect();
        // SAFETY: NUL-terminated name.
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if !module.is_null() {
            let mut path = [0u16; 520];
            // SAFETY: our own buffer and its length.
            let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
            let path = String::from_utf16_lossy(&path[..n as usize]);
            let host = host_name.map_or("real name".to_owned(), |n| format!("shown as {n}"));
            tracing::info!(path = %path, host = %host, "winmm.dll already loaded by MFG Unlocker");
            println!("mods           winmm.dll: {path} (MFG Unlocker, already loaded); program {host} while it loaded");
        } else {
            tracing::debug!("mods: skipping load_winmm (external MFG Unlocker already active)");
        }
        return;
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("winmm.dll")))
        .filter(|p| p.is_file());
    let name = wide("winmm.dll".as_ref());
    // SAFETY: NUL-terminated name.
    let mut module = unsafe { GetModuleHandleW(name.as_ptr()) };
    let already = !module.is_null();
    if module.is_null() {
        let target = beside.as_ref().map_or(name.clone(), |p| wide(p.as_os_str()));
        // SAFETY: NUL-terminated path or name.
        module = unsafe { LoadLibraryW(target.as_ptr()) };
    }
    if module.is_null() {
        tracing::warn!("winmm.dll did not load");
        eprintln!("mods: winmm.dll did not load.");
        return;
    }
    let mut path = [0u16; 520];
    // SAFETY: our own buffer and its length.
    let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
    let path = String::from_utf16_lossy(&path[..n as usize]);
    let mut system = [0u16; 260];
    // SAFETY: our own buffer and its length.
    let n = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) };
    let system = String::from_utf16_lossy(&system[..n as usize]).to_ascii_lowercase();
    let is_system = path.to_ascii_lowercase().starts_with(&system);
    if !is_system {
        let _ = WINMM_PROXY.set(PathBuf::from(&path));
    }
    let kind = if is_system { "Windows' own" } else { "proxy beside darner" };
    let when = if already { "already loaded at startup" } else { "loaded now" };
    let host = host_name.map_or("real name".to_owned(), |n| format!("shown as {n}"));
    tracing::info!(path = %path, kind, when, host = %host, "winmm.dll");
    println!("mods           winmm.dll: {path} ({kind}, {when}); program {host} while it loaded");
    if !is_system && !mfg_asked() {
        tracing::info!(
            "if this winmm.dll is MFG Unlocker, enable F10 -> Start -> MFG Unlocker (or DARNER_MFG_UNLOCKER=1) and place Streamline DLLs in bin\\streamline\\"
        );
    }
    if is_system && beside.is_some() {
        tracing::warn!("a winmm.dll beside darner.exe exists, but Windows' own is the one loaded");
        println!("mods           winmm.dll beside darner.exe NOT in use: Windows' own was loaded first");
    }
}

#[cfg(not(windows))]
fn load_winmm(_host_name: Option<&str>) {}

#[cfg(test)]
mod load_folders_tests {
    use super::*;

    fn folder(dir: &str, files: &[&str]) -> Vec<PathBuf> {
        files.iter().map(|f| Path::new(dir).join(f)).collect()
    }

    /// Runs [`load_folders`] with a stand-in loader that fails with error 126
    /// for the file names in `failing`: the paths it was asked to load, in
    /// order, and the events.
    fn run(folders: Vec<Vec<PathBuf>>, failing: &[&str]) -> (Vec<PathBuf>, Vec<ModEvent>) {
        let mut asked = Vec::new();
        let mut events = Vec::new();
        load_folders(
            folders,
            |path| {
                asked.push(path.to_path_buf());
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if failing.iter().any(|f| f.eq_ignore_ascii_case(&name)) { Err(126) } else { Ok(()) }
            },
            |event| events.push(event),
        );
        (asked, events)
    }

    fn loaded(path: &str) -> ModEvent {
        ModEvent::Loaded(PathBuf::from(path))
    }

    fn left(asi: &str, host: &str) -> ModEvent {
        ModEvent::LeftToHost { asi: PathBuf::from(asi), host: PathBuf::from(host) }
    }

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn asi_beside_a_loaded_vicehook_are_left_to_it_whatever_their_name_sorts_as() {
        // Overlay.asi sorts before ViceHook.dll (it failed with 126); ViceMenu.asi,
        // which ships with ViceHook, sorts after it (it was loaded twice).
        let mods = folder(r"C:\Darner\mods", &["ViceMenu.asi", "ViceHook.dll", "Overlay.asi"]);
        let (asked, events) = run(vec![mods], &[]);
        assert_eq!(asked, paths(&[r"C:\Darner\mods\ViceHook.dll"]));
        assert_eq!(
            events,
            [
                loaded(r"C:\Darner\mods\ViceHook.dll"),
                left(r"C:\Darner\mods\Overlay.asi", r"C:\Darner\mods\ViceHook.dll"),
                left(r"C:\Darner\mods\ViceMenu.asi", r"C:\Darner\mods\ViceHook.dll"),
            ]
        );
    }

    #[test]
    fn when_vicehook_fails_to_load_darner_loads_the_asi_itself_as_before() {
        // ViceHook.dll missing a dependency (126): nothing will load its folder's
        // .asi, so darner tries each, after the host, as it did without a host.
        let mods = folder(r"C:\Darner\mods", &["ViceMenu.asi", "ViceHook.dll", "Trainer.asi"]);
        let (asked, events) = run(vec![mods], &["ViceHook.dll"]);
        assert_eq!(
            asked,
            paths(&[r"C:\Darner\mods\ViceHook.dll", r"C:\Darner\mods\Trainer.asi", r"C:\Darner\mods\ViceMenu.asi"])
        );
        assert_eq!(
            events,
            [
                ModEvent::Failed(PathBuf::from(r"C:\Darner\mods\ViceHook.dll"), 126),
                loaded(r"C:\Darner\mods\Trainer.asi"),
                loaded(r"C:\Darner\mods\ViceMenu.asi"),
            ]
        );
    }

    #[test]
    fn the_dlls_of_a_host_folder_still_load_in_name_order() {
        let mods = folder(r"C:\Darner\mods", &["zeta.dll", "Overlay.asi", "ViceHook.dll", "alpha.dll"]);
        let (asked, _) = run(vec![mods], &[]);
        // Byte order, as before: upper case sorts before lower case.
        assert_eq!(
            asked,
            paths(&[r"C:\Darner\mods\ViceHook.dll", r"C:\Darner\mods\alpha.dll", r"C:\Darner\mods\zeta.dll"])
        );
    }

    #[test]
    fn the_host_is_found_whatever_its_case() {
        let mods = folder(r"C:\Darner\mods", &["vicehook.DLL", "Overlay.ASI"]);
        let (_, events) = run(vec![mods], &[]);
        assert_eq!(
            events,
            [loaded(r"C:\Darner\mods\vicehook.DLL"), left(r"C:\Darner\mods\Overlay.ASI", r"C:\Darner\mods\vicehook.DLL")]
        );
    }

    #[test]
    fn without_a_host_every_dll_and_asi_is_loaded_as_before() {
        let mods = folder(r"C:\Darner\mods", &["menu.dll", "Trainer.asi"]);
        let (asked, events) = run(vec![mods], &["menu.dll"]);
        assert_eq!(asked, paths(&[r"C:\Darner\mods\Trainer.asi", r"C:\Darner\mods\menu.dll"]));
        assert_eq!(
            events,
            [loaded(r"C:\Darner\mods\Trainer.asi"), ModEvent::Failed(PathBuf::from(r"C:\Darner\mods\menu.dll"), 126)]
        );
    }

    #[test]
    fn a_host_leaves_only_the_asi_of_its_own_folder() {
        // ViceHook loads the .asi beside it, not those of the other mods folders.
        let root = folder(r"C:\Darner\mods", &["ViceHook.dll", "Overlay.asi", "helper.dll"]);
        let local = folder(r"C:\Users\me\AppData\Local\darner\mods", &["Other.asi"]);
        let (_, events) = run(vec![root, local], &[]);
        assert_eq!(
            events,
            [
                loaded(r"C:\Darner\mods\ViceHook.dll"),
                loaded(r"C:\Darner\mods\helper.dll"),
                left(r"C:\Darner\mods\Overlay.asi", r"C:\Darner\mods\ViceHook.dll"),
                loaded(r"C:\Users\me\AppData\Local\darner\mods\Other.asi"),
            ]
        );
    }

    #[test]
    fn a_duplicate_host_darner_skips_does_not_leave_its_folders_asi() {
        // The second ViceHook.dll is skipped as a duplicate, so it loads nothing:
        // the .asi beside it is loaded by darner.
        let root = folder(r"C:\Darner\mods", &["ViceHook.dll"]);
        let bin = folder(r"C:\Darner\bin\mods", &["ViceHook.dll", "Plugin.asi"]);
        let (_, events) = run(vec![root, bin], &[]);
        assert_eq!(events, [loaded(r"C:\Darner\mods\ViceHook.dll"), loaded(r"C:\Darner\bin\mods\Plugin.asi")]);
    }

    #[test]
    fn a_file_name_seen_in_an_earlier_folder_is_skipped() {
        let root = folder(r"C:\Darner\mods", &["ViceHook.dll", "Overlay.asi"]);
        let local = folder(r"C:\Users\me\AppData\Local\darner\mods", &["overlay.asi", "menu.dll"]);
        let (_, events) = run(vec![root, local], &[]);
        assert_eq!(
            events,
            [
                loaded(r"C:\Darner\mods\ViceHook.dll"),
                left(r"C:\Darner\mods\Overlay.asi", r"C:\Darner\mods\ViceHook.dll"),
                loaded(r"C:\Users\me\AppData\Local\darner\mods\menu.dll"),
            ]
        );
    }
}

#[cfg(test)]
mod fg_choice_tests {
    use super::*;

    const LEFT: FgChoice = FgChoice { streamline: false, warn: None };

    #[test]
    fn without_the_unlocker_nothing_is_picked_or_warned_of() {
        for backend_named in [false, true] {
            for streamline in [false, true] {
                for proxy in [false, true] {
                    assert_eq!(
                        fg_choice(false, backend_named, streamline, proxy),
                        LEFT,
                        "backend named {backend_named}, Streamline {streamline}, proxy {proxy}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_backend_the_user_named_is_never_replaced() {
        for streamline in [false, true] {
            assert_eq!(fg_choice(true, true, streamline, true), LEFT, "Streamline {streamline}");
            assert_eq!(
                fg_choice(true, true, streamline, false),
                FgChoice { streamline: false, warn: Some(Missing::Proxy) },
                "Streamline {streamline}"
            );
        }
    }

    #[test]
    fn streamline_is_picked_with_the_unlocker_when_both_are_found() {
        assert_eq!(fg_choice(true, false, true, true), FgChoice { streamline: true, warn: None });
    }

    #[test]
    fn what_is_missing_is_warned_of_and_the_backend_left() {
        assert_eq!(fg_choice(true, false, false, true), FgChoice { streamline: false, warn: Some(Missing::Streamline) });
        assert_eq!(fg_choice(true, false, true, false), FgChoice { streamline: false, warn: Some(Missing::Proxy) });
        assert_eq!(fg_choice(true, false, false, false), FgChoice { streamline: false, warn: Some(Missing::Both) });
    }

    #[test]
    fn streamline_is_picked_in_one_combination_of_sixteen() {
        let mut picked = 0;
        for bits in 0..16u32 {
            let on = |bit: u32| bits & (1 << bit) != 0;
            let choice = fg_choice(on(0), on(1), on(2), on(3));
            // Never both a pick and a warning.
            assert!(!(choice.streamline && choice.warn.is_some()), "{bits:04b}");
            picked += u32::from(choice.streamline);
        }
        assert_eq!(picked, 1);
    }

    fn missed(file: &'static str, searched: &[&str]) -> darner_hle::slfg::MissingFile {
        darner_hle::slfg::MissingFile { file, searched: searched.iter().map(PathBuf::from).collect() }
    }

    #[test]
    fn the_warning_names_the_missing_streamline_file_and_its_folders() {
        let streamline = missed("sl.interposer.dll", &[r"C:\darner\bin\streamline", r"C:\darner\bin\dlss"]);
        let text = fg_warning(Missing::Streamline, Some(&streamline), &[]);
        assert!(text.contains("Streamline's sl.interposer.dll was not found"), "{text}");
        assert!(text.contains(r"C:\darner\bin\streamline, C:\darner\bin\dlss"), "{text}");
        assert!(text.contains("DARNER_STREAMLINE_DIR"), "{text}");
        assert!(!text.contains("winmm.dll"), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
    }

    #[test]
    fn the_warning_names_a_missing_plugin_in_the_folder_found() {
        let streamline = missed("sl.dlss_g.dll", &[r"D:\sl"]);
        let text = fg_warning(Missing::Streamline, Some(&streamline), &[]);
        assert!(text.contains(r"Streamline's sl.dlss_g.dll was not found (looked in: D:\sl)"), "{text}");
    }

    #[test]
    fn the_warning_names_the_missing_proxy_and_where_it_was_looked_for() {
        let proxy = [PathBuf::from(r"C:\darner\bin\mfg\winmm.dll"), PathBuf::from(r"C:\darner\mfg\winmm.dll")];
        let text = fg_warning(Missing::Proxy, None, &proxy);
        assert!(text.contains(r"looked for: C:\darner\bin\mfg\winmm.dll, C:\darner\mfg\winmm.dll"), "{text}");
        assert!(text.contains("DARNER_MFG_UNLOCKER_DLL"), "{text}");
        assert!(!text.contains("Streamline"), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
    }

    #[test]
    fn the_warning_of_both_says_each_and_what_to_do_on_indented_lines() {
        let streamline = missed("sl.interposer.dll", &[r"C:\darner\bin\streamline"]);
        let proxy = [PathBuf::from(r"C:\darner\bin\mfg\winmm.dll")];
        let text = fg_warning(Missing::Both, Some(&streamline), &proxy);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{text}");
        assert!(lines[0].contains("winmm.dll") && lines[2].contains("Streamline's sl.interposer.dll"), "{text}");
        assert!(!lines[0].starts_with(' ') && lines[1..].iter().all(|l| l.starts_with("  ")), "{text}");
    }

    #[test]
    fn builtin_short_circuit_respects_explicit_dll_and_ampere_turing() {
        use darner_hle::mfg::Arch;
        assert!(should_use_builtin_unlocker(false, false, Arch::Ada));
        assert!(should_use_builtin_unlocker(false, false, Arch::Blackwell));
        assert!(!should_use_builtin_unlocker(false, false, Arch::AmpereTuring));
        assert!(!should_use_builtin_unlocker(false, true, Arch::Ada));
        assert!(!should_use_builtin_unlocker(false, true, Arch::Blackwell));
        assert!(!should_use_builtin_unlocker(true, false, Arch::Ada));
    }

    #[test]
    fn mfg_candidates_order_home_first_and_each_folder_once() {
        let bin = PathBuf::from(r"C:\d\bin");
        let home = PathBuf::from(r"D:\h");
        // The default home is the same folder as LOCALAPPDATA's darner: listed once.
        let local = PathBuf::from(r"C:\l");
        let c = mfg_candidates_in(Some(&bin), Some(&home), Some(&local));
        let dirs: Vec<PathBuf> = c.iter().step_by(2).map(|p| p.parent().unwrap().to_path_buf()).collect();
        let want: Vec<PathBuf> = [
            r"D:\h\mfg",
            r"D:\h\mfg-unlocker",
            r"C:\d\bin\mfg",
            r"C:\d\mfg",
            r"C:\d\mfg-unlocker",
            r"C:\l\darner\mfg",
            r"C:\l\darner\mfg-unlocker",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(dirs[..want.len()], want[..]);
        assert_eq!(c.len(), 2 * want.len() + 1);
        assert_eq!(c[0], home.join("mfg").join("winmm.dll"));
        assert_eq!(c[1], home.join("mfg").join("MFGUnlocker.dll"));
        assert_eq!(c.last(), Some(&bin.join("winmm.dll")));
        let same = mfg_candidates_in(None, Some(&local.join("darner")), Some(&local));
        assert_eq!(same.len(), 4, "{same:?}");
    }

    #[test]
    fn mfg_candidates_falls_back_to_winmm_beside_exe() {
        if std::env::var_os("DARNER_MFG_UNLOCKER_DLL").is_some_and(|v| !v.is_empty()) {
            return;
        }
        let cands = mfg_candidates();
        if let Ok(exe) = std::env::current_exe()
            && let Some(bin_dir) = exe.parent()
        {
            assert_eq!(cands.last(), Some(&bin_dir.join("winmm.dll")));
        }
    }
}
