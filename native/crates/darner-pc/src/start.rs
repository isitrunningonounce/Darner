//! From Windows' first call into our library to the engine's own entry point (`docs/PC_SYSTEM.md`, "The start").
//!
//! The game's program starts like any other: Windows maps it and calls its entry point. In the PC version of the file that one is ours
//! ([`crate::system::program`]), so all the parts of the engine that reached for the console are replaced while nothing of it has run, on the thread
//! its own beginning runs on. Then that thread goes on there.
//!
//! The order counts. What aims the engine's instructions elsewhere comes before what copies some of them; the settings before whom they concern;
//! the card before the renderer; and last the system, which fills in what the program asks others for.
use std::path::PathBuf;

use darner_core::Config;
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

use crate::system::{self, Game};
use crate::{achievements, advice, engine, idle_camera, impulse, mods, online, panels, player, render, rows, scale, scene, scripthook, session, settings, title, trainer, unread};

/// Everything of ours is in place when this comes back: with where the thread goes on, at the engine's own entry point. If the game cannot start, the
/// process ends here and says why.
pub fn begin() -> usize {
    // (Before anybody else is given an address.)
    render::space::keep_low();
    darner_core::logging::init();
    tracing::info!("the game's PC version, build {}", option_env!("DARNER_BUILD_ID").unwrap_or("dev"));
    let why = match std::panic::catch_unwind(set_up) {
        Ok(Ok(Some(entry))) => return entry,
        // (It was started to do something for the game, and that is done.)
        Ok(Ok(None)) => system::gone(0),
        Ok(Err(why)) => why,
        // (What it was stands in the panic's own message.)
        Err(_) => "something of ours failed while starting".into(),
    };
    tracing::error!("the game cannot start: {why}");
    // (Without what was to be compiled before play it starts all the same, and is waiting.)
    if render::only_compiles().is_none() {
        tell(&why);
    }
    system::gone(1)
}

/// Says it in a window if nobody can read the log.
fn tell(why: &str) {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // SAFETY: plain calls, with texts that have an end.
    unsafe {
        if GetStdHandle(STD_ERROR_HANDLE).is_null() {
            let (text, name) = (wide(&format!("The game cannot start: {why}.")), wide("Darner"));
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), name.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }
}

/// Where everything is.
struct Folders {
    /// The game's own files.
    game: PathBuf,
    /// Ours beside the program.
    program: PathBuf,
    /// What the player would miss: saves, settings, what else the game keeps.
    data: PathBuf,
    /// The one with the saves of the profile that plays.
    own: PathBuf,
    /// What can be made again.
    cache: Config,
}

impl Folders {
    fn find() -> Result<Folders, String> {
        let config = Config::load().map_err(said)?;
        let program = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned())).ok_or("the program does not know where it is")?;
        // The game's folder is the one named, else that of the program.
        let game = config.game_dir.clone().unwrap_or_else(|| program.clone());
        if !game.join(title::PROGRAM).is_file() {
            return Err(format!("the game's files are not in {} (DARNER_GAME_DIR names their folder)", game.display()));
        }
        let data = config.data_subdir(&format!("{:08X}", title::ID)).map_err(said)?;
        Ok(Folders { game, program, own: data.clone(), data, cache: config })
    }

    /// A folder of the player's, which is there afterwards.
    fn kept(&self, name: &str) -> Result<PathBuf, String> {
        let folder = self.own.join(name);
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        Ok(folder)
    }

    fn made(&self, name: &str) -> Result<PathBuf, String> {
        self.cache.cache_subdir(name).map_err(said)
    }
}

fn said(why: impl Into<Box<dyn std::error::Error>>) -> String {
    let why = why.into();
    let causes = std::iter::successors(Some(&*why), |e| e.source());
    causes.map(ToString::to_string).collect::<Vec<_>>().join(": ")
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|text| !text.trim().is_empty())
}

/// The game as the system is told of it.
fn game(at: &Folders) -> Result<Game, String> {
    // The engine has its settings for two consoles, and asks which of them it is on: the larger one's are the usual, `DARNER_CONSOLE=series-s` asks for
    // the smaller one's, which cost less.
    let small = variable("DARNER_CONSOLE").is_some_and(|which| which.trim().eq_ignore_ascii_case("series-s"));
    // The add-ons the player has, as they name them.
    let owned = variable("DARNER_OWNED").or_else(|| variable("DARNER_XSTORE_LOCAL_DURABLE_IDS")).unwrap_or_default();
    // (Or all of them, or some more, by the menu's row and Darner's variable.)
    let console = variable("DARNER_DLC_OWNED").unwrap_or_default();
    let console = match console.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => String::new(),
        "1" | "on" | "true" | "yes" | "all" => system::EVERY_ADD_ON.to_owned(),
        _ => console,
    };
    // Textures are kept as they are once unpacked, up to so many bytes.
    let gigabytes = variable("DARNER_DSTORAGE_CACHE_GB").and_then(|text| text.trim().parse::<u64>().ok()).unwrap_or(20);
    Ok(Game {
        id: title::ID,
        folder: at.game.clone(),
        temporary: at.kept("temp")?,
        unpacked: if gigabytes == 0 { None } else { Some((at.made("dstorage")?, gigabytes.saturating_mul(1 << 30))) },
        saves: at.kept("saves")?,
        storage: at.kept("storage")?,
        storage_bytes: title::STORAGE_BYTES,
        model: if small { "Xbox Series S" } else { "Xbox Series X" },
        owned: format!("{owned},{console}").split(|c: char| c == ',' || c.is_whitespace()).map(|id| id.trim().to_owned()).filter(|id| !id.is_empty()).collect(),
        copies: at.made("images")?,
        answers: darner_input::imports().into_iter().chain(darner_sound::imports()).collect(),
        messages: |window, message, wparam, lparam| darner_input::window_message(window as isize, message, wparam, lparam),
        stop: darner_input::shut_down,
        says: darner_sound::line,
        stream_budget: variable("DARNER_STREAM_BUDGET_MB").and_then(|text| text.trim().parse::<u64>().ok()).map(|mb| mb << 20),
    })
}

/// `nv-profile --mb <MiB>`: the menu's row for the driver's store of programs starts the program so, as administrator.
fn asks_for_room(mut arguments: impl Iterator<Item = String>) -> Option<u32> {
    let asked = arguments.next()? == "nv-profile" && arguments.next()? == "--mb";
    arguments.next().filter(|_| asked)?.parse().ok().filter(|mib| crate::panels::HEAP_SIZES.contains(mib))
}

/// Where the game begins; nothing: this process is not for playing.
fn set_up() -> Result<Option<usize>, String> {
    if let Some(mib) = asks_for_room(std::env::args().skip(1)) {
        render::keep_room(mib)?;
        tracing::info!("the driver keeps {mib} MiB for this program's programs from the next start on");
        return Ok(None);
    }
    system::after_the_one_before();
    system::process();
    let own = system::program::own().ok_or("this is not the game's PC program (`darner-native pc-program` makes it)")?;
    let is = own.hash.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    if is != title::BUILD {
        return Err(format!("the program was made from another build of the game ({is})"));
    }
    if !own.name.is_empty() {
        tracing::info!("this version: {}", own.name);
    }
    unread::say();
    let launcher = panels::launcher::asked();
    let mut at = Folders::find()?;
    tracing::info!("the game's files: {}; the player's: {}; what can be made again: {}", at.game.display(), at.data.display(), at.cache.cache_dir.display());
    let places = render::Places {
        programs: variable("DARNER_PC_RENDER_PACK").map_or_else(|| at.program.join("render.pack"), PathBuf::from),
        pipelines: at.made("pipelines")?,
    };
    if let Some(threads) = render::only_compiles() {
        system::somebody_waits();
        settings::of_the_card(&at.data.join("settings.ini"));
        render::card()?;
        return render::compile_everything(&places, threads).map(|()| None);
    }
    if !system::alone(&at.data)? {
        tracing::warn!("the game runs already, with what is in {}: it is in front now", at.data.display());
        return Ok(None);
    }
    if launcher {
        // (What its rows read, in the game's order. None of the engine's code runs in this process, and nothing of its files is changed.)
        player::looks(&at.data, &at.game);
        let image = darner_loader::own_program(own.info, at.game.join(title::PROGRAM)).map_err(said)?;
        let file = at.data.join("settings.ini");
        panels::follow_monitor(&file);
        settings::load(file.clone());
        rows::begins(image.base(), image.info().size_of_image as usize);
        darner_core::i18n::initialize(None);
        online::install(file.clone());
        panels::load(file.clone());
        trainer::rows::load(&file);
        // (The driver takes a moment to answer, and the window need not wait for it.)
        std::thread::spawn(render::reads_room);
        return panels::launcher::run().map(|()| None);
    }
    // SAFETY: a plain question.
    let up = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
    tracing::info!("the PC: {}; Windows started {} ago", panels::pc(), days(up));
    system::faults::begins();
    at.own = player::begins(&at.data, &at.game);
    render::begins_again(&places);
    render::streamline::remembers_in(&places.pipelines);
    // (Mods know the game by its size and its sections: ours would be another one's to them.)
    if !system::program::shows_the_original(&own.info) {
        tracing::warn!("mods: the program shows its own size or sections, not the original's: mods that look for those do nothing");
    }
    // (Others' changes go into the program as it is, before ours.)
    mods::load_mods();
    let image = darner_loader::own_program(own.info, at.game.join(title::PROGRAM)).map_err(said)?;
    let base = image.base();
    // SAFETY: the program of this build, and nothing of it has run.
    unsafe { darner_input::mods_are_in(base) };
    panels::follow_monitor(&at.data.join("settings.ini"));
    settings::load(at.data.join("settings.ini"));
    rows::begins(base, image.info().size_of_image as usize);
    darner_core::i18n::initialize(None);
    online::install(at.data.join("settings.ini"));
    panels::load(at.data.join("settings.ini"));
    trainer::rows::load(&at.data.join("settings.ini"));
    crashes(&at, base);
    let game = game(&at)?;
    session::begins(&game, &at.data);
    let host = darner_input::Host { image: image.clone(), game: at.game.clone(), frame: render::frames::now, world_drawn: render::frames::world_drawn, held_out: || panels::open() || crate::television::has_the_input(), first_look: scene::menu::first_look, ask: panels::asked, tell: panels::brief, controls_ready: trainer::controls_ready, hold: trainer::hold_controls };
    // SAFETY: the program of this build, by the hash of the file it was made from; nothing of it has run, and this is its first thread.
    unsafe {
        render::wine::tells_vkd3d();
        render::card()?;
        // (Before any hook, and behind the card: whether the engine's compute queues stay goes by that, too.)
        engine::threads::recording_threads(base);
        scale::install(base)?;
        let hooks = darner_game::hooks::hooks(title::BUILD).ok_or("the engine: there is no table for this build")?;
        render::upscaler::install(base, hooks, settings::upscaler_kept())?;
        render::reflex::install(base, hooks);
        darner_sound::install(base, darner_sound::Host::from_env())?;
        engine::install(base)?;
        render::watch_scene_bars(base);
        settings::install(base)?;
        render::install(base, &places)?;
        panels::install();
        advice::begins();
        achievements::install(base);
        achievements::pause::install(base);
        // (Only with `DARNER_SCENE`: a test's.)
        scene::install(base, image.info(), &game.temporary);
        system::install(title::BUILD, base, game)?;
        #[cfg(feature = "bench-remote")]
        crate::bench_remote::begins(base, image.info().size_of_image as usize);
        darner_input::install(base, host)?;
        achievements::tell_of_steps();
        scripthook::install(title::BUILD, base);
        trainer::install(base);
        idle_camera::install();
        crate::compare_clock::install();
        impulse::install();
        #[cfg(feature = "bench-remote")]
        crate::bench_remote::scripts_hooked();
    }
    let libraries = system::libraries();
    let programs: Vec<_> = std::iter::once((title::PROGRAM, &image)).chain(libraries.iter().map(|(name, library)| (&**name, library))).collect();
    // (Only with `DARNER_PC_CENSUS`.)
    system::census::install(&programs)?;
    tracing::info!("everything is in place; the game begins");
    darner_core::logging::write_behind();
    // SAFETY: all that the program and its libraries ask for is filled in.
    unsafe { image.enter(libraries, || {}) }.map(Some).map_err(said)
}

/// What a crash leaves behind for whoever looks for its cause.
fn crashes(at: &Folders, base: usize) {
    darner_loader::report_crashes();
    darner_loader::log_crashes_to(at.data.join("crashes.log"));
    if variable("DARNER_PARACHUTE_GUARD").is_some_and(|on| on.trim() == "1") {
        // (A mission in which the engine reads past the end of what a parachute has.)
        let on = darner_loader::enable_parachute_guard(title::BUILD, base);
        tracing::info!("the parachute mission's guard is {}", if on { "on" } else { "not for this program" });
    }
    // (A mission's script that calls on something already gone.)
    let on = darner_loader::answer_gone_objects(base);
    tracing::info!("a script's call on an object that is gone is {}", if on { "answered (DARNER_SCRIPT_NULL=0: not)" } else { "left to crash" });
    // (A mission's script that lets go of what it never had, and a search that finds no model.)
    let on = darner_loader::guard_scripts(base);
    tracing::info!("a script's clean-up and a search without their data are {}", if on { "answered (DARNER_SCRIPT_NULL=0: not)" } else { "left to crash" });
    // (A frame so long that its jobs find the ones before still at work.)
    if !darner_loader::wait_for_contexts(base) {
        tracing::warn!("jobs that find no context free are left to crash: another program");
    }
    // (A thread that asks for a frame's memory before another has set its pools up: a few starts in a hundred.)
    if !darner_loader::wait_for_pools(base) {
        tracing::warn!("a frame pool asked before it is set up is left to crash: another program");
    }
    // An end the C library brings about (a library's own check that failed, an exception nobody took) passes every handler of crashes by.
    extern "C" fn aborted(_: i32) {
        let mut callers = [std::ptr::null_mut(); 40];
        // SAFETY: room for so many callers.
        let n = unsafe { RtlCaptureStackBackTrace(0, callers.len() as u32, callers.as_mut_ptr(), std::ptr::null_mut()) };
        let callers: Vec<_> = callers[..usize::from(n)].iter().map(|&at| darner_loader::locate(at as usize)).collect();
        darner_loader::log_crash(&format!("the process ends itself (exit code 3), called for by: {}", callers.join(" < ")));
    }
    unsafe extern "C" {
        fn signal(which: i32, handler: extern "C" fn(i32)) -> usize;
    }
    const ABORT: i32 = 22;
    // SAFETY: the C library's own function, with a handler as it wants it.
    unsafe { signal(ABORT, aborted) };
}

/// So many milliseconds in days, hours and minutes. (Some lags end with a restart of Windows; "shut down" is none where Windows starts fast.)
fn days(milliseconds: u64) -> String {
    let minutes = milliseconds / 60_000;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_long_windows_runs_is_said_in_days() {
        let of = |d: u64, h: u64, m: u64| days(((d * 24 + h) * 60 + m) * 60_000 + 59_999);
        assert_eq!([of(0, 0, 0), of(0, 0, 59), of(0, 1, 0), of(0, 23, 5), of(1, 0, 7), of(49, 17, 3)], ["0 min", "59 min", "1 h 0 min", "23 h 5 min", "1 d 0 h", "49 d 17 h"]);
    }

    #[test]
    fn an_error_is_said_with_its_causes() {
        let inner = std::io::Error::other("the disk is full");
        #[derive(Debug)]
        struct Outer(std::io::Error);
        impl std::fmt::Display for Outer {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("making the folder")
            }
        }
        impl std::error::Error for Outer {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }
        assert_eq!(said(Outer(inner)), "making the folder: the disk is full");
        assert_eq!(said("plain"), "plain");
    }
}
