//! `DARNER_D3D_BG_IDLE` (on by default; `0` or `off` leaves them be): the
//! host D3D12 runtime's background compile threads ("D3D Background
//! Thread", where the card driver compiles shaders again for minutes after
//! pipelines were made or loaded) are set to idle priority, so they run only
//! on processors nothing else wants. Darner leaves the runtime's background
//! work on (`host.rs`, where the device is made): while those threads ran,
//! the same shot took 1,000-1,200 ms a frame, and 830-950 ms from the moment
//! they stopped.
//!
//! **How the threads are found**: by their description
//! (`GetThreadDescription`), which the runtime gives them and profilers
//! show: a name holding both "d3d" and "background" ([`is_background_name`]),
//! never one of Darner's own (`darner...`). Nothing else is touched: no
//! unnamed thread, no thread found by its start address.
//!
//! Only the priority changes (`THREAD_PRIORITY_IDLE`); the affinity is kept.
//! Windows still runs a thread starved for some seconds (its balance set
//! manager boosts it), so work the runtime waits for is late, not lost.
//!
//! **When**: once the device is made, then again at 2, 5, 10, 20, 30, 45,
//! 60, 90 s and 2, 3, 4, 5, 7, 10 minutes ([`PASSES_S`]): the threads start
//! when the runtime first needs them, and the driver may make more later.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, GetThreadDescription, GetThreadPriority, OpenThread, SetThreadPriority,
    THREAD_PRIORITY_IDLE, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SET_LIMITED_INFORMATION,
};

/// Seconds after the device was made at which the threads are looked for.
const PASSES_S: [u64; 15] = [0, 2, 5, 10, 20, 30, 45, 60, 90, 120, 180, 240, 300, 420, 600];

/// Whether `DARNER_D3D_BG_IDLE` leaves the switch on.
fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::perf_flags::env_bool(&ON, "DARNER_D3D_BG_IDLE", "the D3D12 runtime's background compile threads at idle priority")
}

/// Whether a thread's description names one of the runtime's background
/// threads ("D3D Background Thread", "D3D12 Background ..."), and not one
/// of Darner's own.
pub(crate) fn is_background_name(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    !name.starts_with("darner") && name.contains("d3d") && name.contains("background")
}

/// Starts the passes, if [`wanted`]; called once the host device is made.
pub(crate) fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if !wanted() {
            return;
        }
        if let Err(e) = std::thread::Builder::new().name("darner-d3d-bg-idle".into()).spawn(run) {
            tracing::warn!("DARNER_D3D_BG_IDLE: the thread could not start: {e}");
        }
    });
}

fn run() {
    let began = Instant::now();
    let mut seen: HashSet<u32> = HashSet::new();
    for (n, at) in PASSES_S.iter().enumerate() {
        std::thread::sleep(Duration::from_secs(*at).saturating_sub(began.elapsed()));
        let pass = pass();
        let new = pass.threads.iter().filter(|t| seen.insert(t.0)).count();
        // The first and last pass always; between them only when something changed.
        if n == 0 || n == PASSES_S.len() - 1 || new > 0 || pass.lowered > 0 || pass.failed > 0 {
            tracing::info!(
                after_s = at,
                found = pass.threads.len(),
                new,
                lowered = pass.lowered,
                already_idle = pass.already,
                failed = pass.failed,
                threads = %pass.summary(),
                "DARNER_D3D_BG_IDLE: the D3D12 runtime's background compile threads at idle priority"
            );
        }
    }
    tracing::info!(threads_seen = seen.len(), "DARNER_D3D_BG_IDLE: last pass done");
}

/// One pass's findings.
#[derive(Default)]
struct Pass {
    /// Each thread found: its id and its description.
    threads: Vec<(u32, String)>,
    lowered: usize,
    already: usize,
    failed: usize,
}

impl Pass {
    /// "D3D Background Thread x8, ..."
    fn summary(&self) -> String {
        let mut groups: Vec<(&str, usize)> = Vec::new();
        for (_, name) in &self.threads {
            match groups.iter_mut().find(|g| g.0 == name) {
                Some(g) => g.1 += 1,
                None => groups.push((name, 1)),
            }
        }
        if groups.is_empty() {
            return "none".to_owned();
        }
        groups.iter().map(|(k, n)| format!("{k} x{n}")).collect::<Vec<_>>().join(", ")
    }
}

fn pass() -> Pass {
    // SAFETY: a plain query.
    let me = unsafe { GetCurrentThreadId() };
    let mut pass = Pass::default();
    for id in thread_ids() {
        if id == me {
            continue;
        }
        // SAFETY: a thread of this process; closed below.
        let handle = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION | THREAD_SET_LIMITED_INFORMATION, 0, id) };
        if handle.is_null() {
            continue;
        }
        let name = name(handle);
        if is_background_name(&name) {
            lower(handle, &mut pass);
            pass.threads.push((id, name.trim().to_owned()));
        }
        // SAFETY: opened above.
        unsafe { CloseHandle(handle) };
    }
    pass
}

/// The thread at idle priority, counted in `pass`.
fn lower(handle: HANDLE, pass: &mut Pass) {
    // SAFETY: an open handle with the query and set rights.
    let now = unsafe { GetThreadPriority(handle) };
    if now == THREAD_PRIORITY_IDLE {
        pass.already += 1;
    // SAFETY: as above.
    } else if unsafe { SetThreadPriority(handle, THREAD_PRIORITY_IDLE) } != 0 {
        pass.lowered += 1;
    } else {
        pass.failed += 1;
    }
}

/// A thread's description, empty when it has none.
fn name(handle: HANDLE) -> String {
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: an open handle; the text is freed below.
    if unsafe { GetThreadDescription(handle, &mut text) } < 0 || text.is_null() {
        return String::new();
    }
    // SAFETY: a NUL-terminated wide string the call allocated with LocalAlloc.
    unsafe {
        let mut n = 0;
        while *text.add(n) != 0 && n < 256 {
            n += 1;
        }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        name
    }
}

/// The process's thread ids now.
fn thread_ids() -> Vec<u32> {
    // SAFETY: a plain snapshot, closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    // SAFETY: a plain query.
    let pid = unsafe { GetCurrentProcessId() };
    let mut ids = Vec::new();
    // SAFETY: plain data, sized as the calls ask.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    // SAFETY: the snapshot and a sized entry.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            ids.push(entry.th32ThreadID);
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    // SAFETY: our snapshot.
    unsafe { CloseHandle(snapshot) };
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_names() {
        for name in ["D3D Background Thread", "D3D12 Background Thread", "d3d background", " D3D Background Thread 3 "] {
            assert!(is_background_name(name), "{name:?}");
        }
        for name in [
            "",
            "D3D12 Present",
            "Background",
            "darner-d3d-background",
            "darner-pipelines-3",
            "NV Background Worker",
            "DXGI Watchdog",
        ] {
            assert!(!is_background_name(name), "{name:?}");
        }
    }

    #[test]
    fn summary_groups_by_name() {
        let mut pass = Pass::default();
        assert_eq!(pass.summary(), "none");
        for id in 0..3 {
            pass.threads.push((id, "D3D Background Thread".into()));
        }
        pass.threads.push((9, "D3D12 Background".into()));
        assert_eq!(pass.summary(), "D3D Background Thread x3, D3D12 Background x1");
    }

    #[test]
    fn a_pass_here_finds_this_test_thread_list_and_never_our_own() {
        assert!(thread_ids().contains(&unsafe { GetCurrentThreadId() }));
        let pass = pass();
        assert!(pass.threads.iter().all(|t| !t.1.starts_with("darner")));
    }
}
