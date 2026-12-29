//! Where NVIDIA's files for DLSS are looked for, which the player has: this program brings none.
//!
//! In this order: the folder `DARNER_DLSS_PATH` names; `dlss` beside the program and beside `darner.exe`, which is one folder above it; beside either; and
//! the folder `darner get-dlss` fills, once every file of that is there (Darner's `fetched.rs`, GPL-3.0-or-later). NGX gets the folders in the order they are to count.
//!
//! The library for neural rendering goes about in two kinds with one name: NVIDIA's own, and the one of Darner's releases, which nobody signed and
//! which NGX refuses. So a folder with one that is not signed goes behind the others where one of those has a signed one.
use std::path::{Path, PathBuf};

pub(super) const NEURAL: &str = "nvngx_dlssnr.dll";
/// DLSS' own.
pub(super) const UPSCALER: &str = "nvngx_dlss.dll";
/// Ray Reconstruction's. (A fetch from before Darner fetched it lacks it, and still counts.)
pub(super) const RAYS: &str = "nvngx_dlssd.dll";
/// Frame Warp's.
pub(super) const WARP: &str = "nvngx_latewarp.dll";
/// What `darner get-dlss` fetches: only with all of them did it come to its end.
const FETCHED: [&str; 8] =
    ["sl.interposer.dll", "sl.common.dll", "sl.dlss.dll", "sl.dlss_g.dll", "sl.reflex.dll", "sl.pcl.dll", UPSCALER, "nvngx_dlssg.dll"];

/// The folders there are, in the order they count.
pub(super) fn folders() -> Vec<PathBuf> {
    let of = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let program = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from));
    let home = of("DARNER_HOME").or_else(|| Some(of("LOCALAPPDATA")?.join("darner")));
    let programs: Vec<_> = program.into_iter().chain(crate::mods::darners_folder()).collect();
    in_order(there(of("DARNER_DLSS_PATH"), &programs, home), signed)
}

/// `programs`: this program's folder and that of `darner.exe`, which may be the same.
fn there(named: Option<PathBuf>, programs: &[PathBuf], home: Option<PathBuf>) -> Vec<PathBuf> {
    let has = |folder: &PathBuf, file: &str| folder.join(file).is_file();
    let dlss = programs.iter().map(|p| p.join("dlss"));
    let beside = programs.iter().filter(|p| [NEURAL, UPSCALER, WARP].iter().any(|file| has(p, file))).cloned();
    let fetched = home.map(|h| h.join("nvidia-sdk").join("Streamline").join("bin").join("x64")).filter(|f| FETCHED.iter().all(|file| has(f, file)));
    let mut all: Vec<PathBuf> = Vec::new();
    for folder in named.into_iter().chain(dlss).chain(beside).chain(fetched).filter(|f| f.is_dir()) {
        if !all.contains(&folder) {
            all.push(folder);
        }
    }
    all
}

/// Those with a library for neural rendering that is not signed go last, if there is a signed one. (To look takes a while, so only where there is a choice.)
fn in_order(all: Vec<PathBuf>, signed: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let with: Vec<_> = all.iter().map(|f| f.join(NEURAL)).filter(|f| f.is_file()).collect();
    if with.len() < 2 || signed(&with[0]) {
        return all;
    }
    let not: Vec<_> = with.iter().filter(|f| !signed(f)).filter_map(|f| f.parent()).collect();
    if not.len() == with.len() {
        return all;
    }
    let (last, first): (Vec<_>, Vec<_>) = all.iter().cloned().partition(|f| not.contains(&f.as_path()));
    first.into_iter().chain(last).collect()
}

/// Whether Windows finds the file signed by somebody it trusts, and unchanged since.
pub(super) fn signed(file: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::WinTrust::*;
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: filled descriptions that live through both calls; the second gives back what the first one opened.
    unsafe {
        let said = WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast());
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast());
        said == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(folder: &Path, files: &[&str]) {
        std::fs::create_dir_all(folder).unwrap();
        files.iter().for_each(|f| std::fs::write(folder.join(f), b"x").unwrap());
    }

    #[test]
    fn the_players_folders_count_and_a_signed_library_goes_first() {
        let root = std::env::temp_dir().join(format!("hustler-nvidia-{}", std::process::id()));
        let (program, home) = (root.join("program"), root.join("home"));
        let (dlss, fetched) = (program.join("dlss"), home.join(r"nvidia-sdk\Streamline\bin\x64"));
        let all = || there(None, std::slice::from_ref(&program), Some(home.clone()));
        put(&program, &[]);
        put(&dlss, &["nvngx_dlss.dll"]);
        // Half a fetch is none.
        put(&fetched, &["sl.interposer.dll", NEURAL]);
        assert_eq!(all(), [dlss.clone()]);
        put(&fetched, &FETCHED);
        assert_eq!(all(), [dlss.clone(), fetched.clone()]);
        put(&program, &[NEURAL]);
        assert_eq!(all(), [dlss.clone(), program.clone(), fetched.clone()]);
        assert_eq!(there(Some(dlss.clone()), std::slice::from_ref(&program), None), [dlss.clone(), program.clone()]);
        // The one beside the program is not signed, the fetched one is.
        assert_eq!(in_order(all(), |f| f.starts_with(&home)), [dlss.clone(), fetched.clone(), program.clone()]);
        assert_eq!(in_order(all(), |_| false), all());
        assert_eq!(in_order(all(), |_| true), all());
        assert!(!signed(&program.join(NEURAL)));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_lies_beside_darner_counts_for_the_program_in_the_folder_below() {
        let root = std::env::temp_dir().join(format!("hustler-nvidia-above-{}", std::process::id()));
        let (darner, named, home) = (root.join("darner"), root.join("named"), root.join("moved"));
        let programs = [darner.join("native"), darner.clone()];
        let fetched = home.join(r"nvidia-sdk\Streamline\bin\x64");
        put(&programs[0], &[]);
        put(&named, &["nvngx_dlss.dll"]);
        put(&darner, &["nvngx_dlss.dll"]);
        put(&darner.join("dlss"), &["nvngx_dlss.dll"]);
        put(&fetched, &FETCHED);
        // (Also where the player names another folder, and Darner's own folder is moved.)
        assert_eq!(there(Some(named.clone()), &programs, Some(home)), [named, darner.join("dlss"), darner.clone(), fetched]);
        // One folder for both counts once.
        assert_eq!(there(None, &[darner.clone(), darner.clone()], None), [darner.join("dlss"), darner]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn frame_warps_library_counts_beside_darner_without_any_other() {
        let root = std::env::temp_dir().join(format!("hustler-nvidia-warp-{}", std::process::id()));
        let (with, without) = (root.join("with"), root.join("without"));
        put(&with, &["nvngx_latewarp.dll"]);
        put(&without, &["something.dll"]);
        assert_eq!(there(None, &[with.clone(), without], None), [with]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
