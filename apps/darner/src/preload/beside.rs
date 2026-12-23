//! After an update that changes shaders or pipelines the game does not wait for the new ones:
//! it starts with the finished set of the version before (`darner_gpu` `shader_cache::settled`),
//! and a `darner preload --beside` makes the new set while it is played, at idle priority on the
//! last one or two logical processors. What it finished is kept however the game ends, the next start carries on
//! from there, and the first start after the new set is whole runs with it.
//!
//! The start still preloads first when there is no older set to run with: a first install,
//! another card, driver or D3D12 runtime, a changed setting that translations depend on, or an
//! update that raised `darner_shader::revision::OLDEST` or the pipelines' number.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use darner_gpu::pipeline::preload::{settle, settled_id};
use darner_gpu::shader_cache::settled;

/// Where the finished set of this PC and these settings is kept, there or not. Asked where the
/// mark is (`start::mark`), before the host device is made: the name is another one after.
pub(super) fn set_file() -> Option<PathBuf> {
    let cfg = darner_core::Config::load().ok()?;
    Some(settled::file(&cfg.cache_subdir("shaders").ok()?, &settled_id()?))
}

/// The finished set a start may run with, if there is one.
pub(super) fn older() -> Option<PathBuf> {
    set_file().filter(|file| settled::usable(file))
}

/// Whether the start runs with the older set: the new one is not whole (`mark_there`), its
/// pipelines are on the disk, and the player did not turn the start's own preload off.
pub(super) fn wanted(mark_there: Option<bool>, first_start_off: bool, blobs_there: bool) -> bool {
    mark_there == Some(false) && !first_start_off && blobs_there
}

/// Threads and processes the new set is made on beside play, of `cores` logical processors.
fn jobs(cores: usize) -> usize {
    match cores {
        0..=8 => 1,
        9..=15 => 2,
        _ => 3,
    }
}

/// This run uses the set in `file`, and the new one is made beside it.
pub(super) fn run_with(file: PathBuf, exe: &Path, scope: &str) {
    match spawn(exe, scope) {
        Ok(()) => println!("{}", darner_core::i18n::text("preload.beside.started")),
        // The game still starts at once; the next start tries again.
        Err(e) => println!("preload        the new shaders cannot be made beside play: {e}"),
    }
    settled::run_older(file);
}

fn spawn(exe: &Path, scope: &str) -> std::io::Result<()> {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("preload").arg(exe).args([scope, "--record", "--beside", "--jobs", &jobs(cores).to_string()]);
    // Its stdin is the sign that the game is still there, not the preload's controls.
    command.env("DARNER_PRELOAD_CONTROLS", "0").stdin(Stdio::piped());
    let log = darner_core::folders::home().map(|home| home.join("logs")).and_then(|logs| {
        std::fs::create_dir_all(&logs).ok()?;
        std::fs::File::create(logs.join("preload-beside.log")).ok()
    });
    match log.and_then(|f| Some((f.try_clone().ok()?, f))) {
        Some((out, err)) => command.stdout(out).stderr(err),
        None => command.stdout(Stdio::null()).stderr(Stdio::null()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const IDLE_PRIORITY_CLASS: u32 = 0x40;
        command.creation_flags(CREATE_NO_WINDOW | IDLE_PRIORITY_CLASS);
    }
    let mut child = command.spawn()?;
    // Held open for as long as this process lives; the system closes it with it.
    std::mem::forget(child.stdin.take());
    Ok(())
}

/// The last `most` of the processors in `allowed`: the least of the game's on a processor with
/// slower cores, which come last there.
fn last_of(allowed: usize, most: u32) -> usize {
    let mut rest = allowed;
    while rest.count_ones() > most {
        rest &= rest - 1;
    }
    rest
}

/// In the `--beside` process: keeps it, the driver's compile threads in it and the processes it
/// starts, which inherit this, on the last few processors. Idle priority alone lets them run on
/// every core the game leaves for a moment, and take its caches.
pub(super) fn stay_aside() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessAffinityMask, SetProcessAffinityMask};
        let (mut allowed, mut system) = (0, 0);
        // SAFETY: plain calls on this process, with places for both answers.
        let set = unsafe {
            GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut system) != 0
                && SetProcessAffinityMask(GetCurrentProcess(), last_of(allowed, if allowed.count_ones() > 8 { 2 } else { 1 })) != 0
        };
        if !set {
            tracing::warn!("the preload beside the game may run on every processor: {}", std::io::Error::last_os_error());
        }
    }
}

/// In the `--beside` process: ends it when the game's process has gone ([`spawn`]'s pipe ends).
/// A process of its own that is making pipelines finishes the few it has.
pub(super) fn end_with_the_game() {
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        println!("the game has ended; the next start carries on from here");
        std::process::exit(0);
    });
}

/// A whole preload of `dir` has ended: names its set in `file` ([`set_file`]) for the starts
/// after the next update.
pub(super) fn keep_set(dir: &Path, file: Option<&Path>) {
    let Some(file) = file else { return };
    match settle(dir, file) {
        Ok(n) => println!("{n} translations kept as the finished set, for the start after an update"),
        Err(e) => println!("the finished set could not be written to {}: {e}", file.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::{jobs, last_of, wanted};

    #[test]
    fn the_older_set_is_for_a_start_whose_new_one_is_not_whole() {
        assert!(wanted(Some(false), false, true));
        // The new set is whole; no mark can be made; the player's own switch; nothing on disk.
        assert!(!wanted(Some(true), false, true));
        assert!(!wanted(None, false, true));
        assert!(!wanted(Some(false), true, true));
        assert!(!wanted(Some(false), false, false));
    }

    #[test]
    fn the_last_processors_are_taken() {
        assert_eq!([(0xFFFF, 2), (0xFF, 1), (0x0F0F, 2), (0b1, 2), (0, 2)].map(|(a, n)| last_of(a, n)), [0xC000, 0x80, 0x0C00, 0b1, 0]);
    }

    #[test]
    fn a_small_processor_gives_one_thread() {
        assert_eq!([4, 8, 12, 16, 32].map(jobs), [1, 1, 2, 3, 3]);
    }
}
