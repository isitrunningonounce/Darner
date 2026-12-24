//! What runs how often, written down for the compiler ("profile-guided optimization"; docs/PC_SYSTEM.md, "A build that knows how it is played").
//!
//! Only in a build made for that (`DARNER_PROFILE_TRAIN=1` with `-Cprofile-generate`): somebody plays it, and the next build is made with what it wrote.
//! The process ends at once and never comes to where LLVM would write by itself, so it is written here: once a minute, and at the end.
use std::ffi::{CString, c_char};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

unsafe extern "C" {
    fn __llvm_profile_set_filename(name: *const c_char);
    fn __llvm_profile_write_file() -> i32;
    fn __llvm_profile_reset_counters();
}

const EVERY: Duration = Duration::from_secs(60);

static WRITING: Mutex<bool> = Mutex::new(false);

pub(super) fn begin() {
    let own = || std::env::var_os("LOCALAPPDATA").map(|folder| std::path::Path::new(&folder).join("darner"));
    let home = std::env::var_os("DARNER_HOME").filter(|home| !home.is_empty()).map(std::path::PathBuf::from);
    let Some(folder) = home.or_else(own).map(|home| home.join("profile")) else { return };
    let file = folder.join(format!("play-{}.profraw", std::process::id()));
    let made = std::fs::create_dir_all(&folder);
    let Some(name) = file.to_str().and_then(|name| CString::new(name).ok()).filter(|_| made.is_ok()) else {
        tracing::error!("training: there is no place for {}", file.display());
        return;
    };
    // SAFETY: LLVM's own functions, which are in such a build. It keeps the name, so that stays.
    unsafe { __llvm_profile_set_filename(name.into_raw()) };
    *WRITING.lock().unwrap_or_else(PoisonError::into_inner) = true;
    tracing::info!("training: what runs how often goes to {}", file.display());
    let _ = std::thread::Builder::new().name("pc-training".into()).spawn(|| {
        loop {
            std::thread::sleep(EVERY);
            write();
        }
    });
}

/// All since it was last written, which LLVM adds to what the file has.
pub(super) fn write() {
    let on = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    if *on {
        // SAFETY: as above; one at a time.
        match unsafe { __llvm_profile_write_file() } {
            0 => {
                // SAFETY: as above. (What other threads count meanwhile may be lost: a few of very many.)
                unsafe { __llvm_profile_reset_counters() };
                tracing::info!("training: written");
            }
            error => tracing::error!("training: could not be written ({error})"),
        }
    }
}
