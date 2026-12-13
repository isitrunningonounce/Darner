//! The start's offer to raise NVIDIA's shader heap (`darner nv-profile`).
//!
//! The driver keeps compiled shaders in a heap of 512 MiB by default, and the game outgrows
//! it: the most common crash players report is the device lost (`0x887A0005`) with the heap
//! at its default. `darner nv-profile --mb 2048` fixes it, but the driver takes that change
//! only from an administrator, and players had to be told to open an administrator prompt.
//!
//! So at a start of the game on NVIDIA with the heap below 1024 MiB, the start raises it to
//! 2048 MiB without a question of its own (it asked in a box until 2026-12-13): it runs
//! `darner nv-profile --mb 2048` elevated (Windows asks for the administrator's yes), and
//! when that worked starts the game again, since the driver reads the heap when the game's
//! process starts. When it did not work (Windows' question answered no), a `nv-heap-declined`
//! file is left in the Darner folder and later starts only warn. `DARNER_NV_HEAP_OFFER=0`
//! never tries; deleting the file tries again. A "no" to the earlier box is kept.

use std::path::Path;

const DECLINED: &str = "nv-heap-declined";

/// Whether to offer: the heap is known (`read`, from `nvprofile::startup_heap`) and below
/// 1024 MiB (unset is the driver's 512), the player did not say no, and it is not turned off.
fn should_offer(read: Option<Option<u32>>, declined: bool, setting: Option<&str>) -> bool {
    let low = matches!(read, Some(None)) || matches!(read, Some(Some(mb)) if mb < 1024);
    low && !declined && setting.map(str::trim) != Some("0")
}

#[cfg(windows)]
pub(crate) fn at_start(read: Option<Option<u32>>) {
    let Some(home) = darner_core::folders::home() else { return };
    let declined = home.join(DECLINED);
    let setting = std::env::var("DARNER_NV_HEAP_OFFER").ok();
    if !should_offer(read, declined.exists(), setting.as_deref()) {
        return;
    }
    // No box of Darner's own (2026-12-13): with the heap at its default the game ends with
    // the device lost, so the start sets it. Windows still asks for the administrator's yes.
    println!("nvidia         shader heap below 1024 MiB: setting it to 2048 MiB (Windows asks for an administrator's yes)");
    match run_elevated() {
        Ok(0) => {
            println!("nvidia         shader heap set to 2048 MiB; starting again for the driver to use it");
            restart();
        }
        Ok(code) => not_set(&home, &declined, format!("nv-profile ended with {code}")),
        Err(e) => not_set(&home, &declined, e.to_string()),
    }
}

/// The heap was not set (Windows' question answered no, or the driver refused): said, and
/// not tried at every start after it. Deleting the file tries again.
#[cfg(windows)]
fn not_set(home: &Path, declined: &Path, why: String) {
    let _ = std::fs::create_dir_all(home);
    let _ = std::fs::write(declined, "tried once; `darner nv-profile --mb 2048` from an administrator prompt sets it\r\n");
    println!("nvidia         the shader heap was not set ({why}); delete {} to try again at a start", declined.display());
}

#[cfg(not(windows))]
pub(crate) fn at_start(_read: Option<Option<u32>>) {}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `darner nv-profile --mb 2048` as administrator, waited for: its exit code.
#[cfg(windows)]
fn run_elevated() -> std::io::Result<u32> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    let exe = std::env::current_exe()?;
    let file = wide(&exe.to_string_lossy());
    let verb = wide("runas");
    let args = wide("nv-profile --mb 2048");
    let dir = wide(&exe.parent().unwrap_or(Path::new(".")).to_string_lossy());
    // SAFETY: plain data; the strings outlive the call.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = args.as_ptr();
    info.lpDirectory = dir.as_ptr();
    // SW_HIDE: its lines are not needed, its exit code says how it went.
    info.nShow = 0;
    // SAFETY: a filled structure; the process handle is closed below.
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if info.hProcess.is_null() {
        return Err(std::io::Error::other("no process"));
    }
    let mut code = 1u32;
    // SAFETY: the handle ShellExecuteExW gave us.
    unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
    }
    Ok(code)
}

/// Starts darner again with the same arguments and ends this one (nothing of the title runs yet).
#[cfg(windows)]
fn restart() {
    let Ok(exe) = std::env::current_exe() else { return };
    if std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn().is_ok() {
        std::process::exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::should_offer;

    #[test]
    fn offered_only_for_a_known_low_heap_not_declined_nor_turned_off() {
        assert!(should_offer(Some(None), false, None));
        assert!(should_offer(Some(Some(512)), false, None));
        assert!(!should_offer(Some(Some(1024)), false, None));
        assert!(!should_offer(Some(Some(2048)), false, None));
        // Unknown (no NVIDIA driver, or the lookup failed): never.
        assert!(!should_offer(None, false, None));
        assert!(!should_offer(Some(None), true, None));
        assert!(!should_offer(Some(None), false, Some(" 0")));
        assert!(should_offer(Some(None), false, Some("1")));
    }
}
