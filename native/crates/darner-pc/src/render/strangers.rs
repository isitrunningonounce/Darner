//! Which files of others are loaded into the game, for the log: overlays, mods, and libraries put in the place of NVIDIA's or AMD's.
//!
//! Some of them take part in generated pictures or in the present without anything here noticing, and what they do then looks like a fault of
//! Streamline's or ours. Only names are read and signatures looked at; nothing is kept out.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Duration;

use super::nvidia_files::signed;

/// Some come long after the start, with the first generated picture or with an overlay's first window.
const AGAIN: Duration = Duration::from_secs(30);
/// More than this many are not named.
const MOST: usize = 60;

/// The part of NVIDIA's driver that makes pictures between those a game shows ("Smooth Motion"). With frame generation of ours or Streamline's beside it, a
/// player had 20 frames a second and long waits at each present, and 45 after the step of turning it off.
const SMOOTH_MOTION: &str = "nvpresent64.dll";

/// Names of Windows' libraries that loaders of mods go by. Beside the program they are taken instead of Windows' own, whatever is set about mods.
const LOADERS: [&str; 8] =
    ["xinput1_4.dll", "xinput1_3.dll", "xinput9_1_0.dll", "winmm.dll", "version.dll", "dinput8.dll", "winhttp.dll", "dsound.dll"];

/// Those of `loaded` that lie beside the program `own` and go by one of the names of [`LOADERS`].
fn loaders(loaded: &[PathBuf], own: &Path) -> Vec<&'static str> {
    let low = |p: &Path| {
        let p = p.to_string_lossy().to_lowercase();
        p.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(p)
    };
    let Some(folder) = own.parent().map(low) else { return Vec::new() };
    let there: HashSet<String> = loaded.iter().map(|p| low(p)).collect();
    LOADERS.into_iter().filter(|name| there.contains(&format!("{}\\{name}", folder.trim_end_matches('\\')))).collect()
}

/// Looks now and every half minute, on a thread of its own.
pub(super) fn watch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let watching = || {
            let of = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
            let windows = of("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            let own = std::env::current_exe().unwrap_or_default();
            let mut seen = HashSet::new();
            // (Who started without mods to see whether a fault is theirs would take them for innocent.)
            let mut tells = crate::mods::without();
            while seen.len() < MOST {
                let all = loaded();
                let stay = if tells { loaders(&all, &own) } else { Vec::new() };
                if !stay.is_empty() {
                    tells = false;
                    let stay = stay.join(", ");
                    tracing::warn!("mods: started without them, but {stay} lies beside this program in the folder native, and Windows loads it with what it loads");
                    crate::panels::mods_stay(&stay);
                }
                let new = strangers(all, &windows, &own, &mut seen, signed);
                if !new.is_empty() {
                    tracing::info!("files of others in the game: {}", new.join("; "));
                }
                std::thread::sleep(AGAIN);
            }
        };
        if let Err(e) = std::thread::Builder::new().name("others-files".into()).spawn(watching) {
            tracing::warn!("files of others in the game are not looked for: {e}");
        }
    });
}

/// Those of `loaded` that are neither Windows' or a driver's (both lie in Windows' folder; but for [`SMOOTH_MOTION`]) nor the program itself nor NVIDIA's and Intel's own as signed,
/// each named once.
fn strangers(loaded: Vec<PathBuf>, windows: &Path, own: &Path, seen: &mut HashSet<String>, signed: impl Fn(&Path) -> bool) -> Vec<String> {
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    let windows = format!("{}\\", low(windows).trim_end_matches('\\'));
    let own = low(own);
    let mut new = Vec::new();
    for path in loaded {
        let name = low(&path);
        let name = name.strip_prefix(r"\\?\").unwrap_or(&name);
        // (Whether the driver also loads it with Smooth Motion off is not known: it is only named.)
        let drivers = name.starts_with(&windows) && !name.ends_with(&format!("\\{SMOOTH_MOTION}"));
        if drivers || name == own || seen.len() >= MOST || !seen.insert(name.to_owned()) {
            continue;
        }
        let file = name.rsplit('\\').next().unwrap_or(name);
        let nvidias = file.starts_with("nvngx") || file.starts_with("sl.");
        let intels = [super::xess::PART, super::xess::LATENCY, super::xess_scaled::LIBRARY].contains(&file);
        match signed(&path) {
            true if nvidias || intels => {}
            true => new.push(path.display().to_string()),
            false => new.push(format!("{} (not signed)", path.display())),
        }
    }
    new
}

/// The files of all libraries in this process.
fn loaded() -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
    use windows_sys::Win32::System::ProcessStatus::EnumProcessModules;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut modules: Vec<HMODULE> = vec![std::ptr::null_mut(); 1024];
    let mut needed = 0u32;
    // SAFETY: room for as many as are said, in this process.
    if unsafe { EnumProcessModules(GetCurrentProcess(), modules.as_mut_ptr(), size_of_val(&modules[..]) as u32, &mut needed) } == 0 {
        return Vec::new();
    }
    modules.truncate(needed as usize / size_of::<HMODULE>());
    let mut path = [0u16; 1024];
    let of = |module: HMODULE| {
        // SAFETY: room for the name; a library that went meanwhile has none.
        let len = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
        (len > 0 && len < path.len()).then(|| std::ffi::OsString::from_wide(&path[..len]).into())
    };
    modules.into_iter().filter_map(of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_put_beside_the_game_is_named_and_nvidias_own_are_not() {
        let own = Path::new(r"D:\Game\native\darner.exe");
        let all = || {
            [
                r"D:\Game\native\darner.exe",
                r"C:\WINDOWS\System32\dxgi.dll",
                r"C:\Windows\System32\DriverStore\FileRepository\nv\_nvngx.dll",
                r"D:\Game\native\version.dll",
                r"D:\Sdk\sl.interposer.dll",
                r"D:\Sdk\nvngx_dlssg.dll",
                r"D:\Game\native\nvngx_dlssg.dll",
                r"C:\Overlay\overlay64.dll",
            ]
            .map(PathBuf::from)
            .to_vec()
        };
        let signed = |p: &Path| p.starts_with(r"D:\Sdk") || p.starts_with(r"C:\Overlay");
        let mut seen = HashSet::new();
        let first = strangers(all(), Path::new(r"C:\Windows"), own, &mut seen, signed);
        assert_eq!(first, [r"D:\Game\native\version.dll (not signed)", r"D:\Game\native\nvngx_dlssg.dll (not signed)", r"C:\Overlay\overlay64.dll"]);
        // Each once; one that comes later is named then.
        let mut later = all();
        later.push(r"D:\Mods\late.dll".into());
        assert_eq!(strangers(later, Path::new(r"C:\Windows"), own, &mut seen, signed), [r"D:\Mods\late.dll (not signed)"]);
    }

    #[test]
    fn a_loader_beside_the_program_is_found_and_windows_own_is_not() {
        let own = Path::new(r"E:\games\Title\native\Darner_Native.exe");
        let all = [
            r"C:\Windows\System32\winmm.dll",
            r"\\?\E:\Games\Title\native\XInput1_4.dll",
            r"E:\games\Title\native\plugins\version.dll",
            r"E:\games\Title\dinput8.dll",
            r"E:\games\Title\native\SDL3.dll",
        ]
        .map(PathBuf::from);
        assert_eq!(loaders(&all, own), ["xinput1_4.dll"]);
        assert!(loaders(&all[..1], own).is_empty());
    }

    #[test]
    fn the_drivers_own_maker_of_pictures_is_named() {
        let all = [r"C:\Windows\System32\DriverStore\FileRepository\nv\NvPresent64.dll", r"C:\Windows\System32\notnvpresent64.dll"].map(PathBuf::from).to_vec();
        let named = strangers(all, Path::new(r"C:\Windows"), Path::new(r"D:\darner.exe"), &mut HashSet::new(), |_| true);
        assert_eq!(named, [r"C:\Windows\System32\DriverStore\FileRepository\nv\NvPresent64.dll"]);
    }

    #[test]
    fn no_more_than_so_many_are_named() {
        let many = (0..500).map(|n| PathBuf::from(format!(r"D:\x\{n}.dll"))).collect();
        let mut seen = HashSet::new();
        assert_eq!(strangers(many, Path::new(r"C:\Windows"), Path::new(r"D:\darner.exe"), &mut seen, |_| false).len(), MOST);
    }

    #[test]
    fn this_program_and_windows_own_are_loaded() {
        let all = loaded();
        let own = std::env::current_exe().unwrap();
        assert!(all.iter().any(|p| p.file_name() == own.file_name()), "{all:?}");
        assert!(all.iter().any(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("kernel32.dll"))), "{all:?}");
    }
}
