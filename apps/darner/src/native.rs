//! The game as a Windows program of its own (`native/`, from Hustler by CoinTosser, GPL-3.0-or-later): a start without arguments makes that program
//! from the player's own copy of the game and starts it instead of loading the console's.
//!
//! All of it lies in the folder `native` beside `darner.exe`, and a player is given `darner.exe` alone:
//!
//! - `darner_native.dll`, `darner-native.exe` and Microsoft's `D3D12\D3D12Core.dll` are carried and written there ([`parts`]);
//! - `render.pack` is made there once from the game's files ([`making`]);
//! - `render.raw.pack` is made there for players who want raw reflections (`rr_raw`), beside the other, which stays as it is ([`raw`]);
//! - `render.pipelines`, the list of the engine's pipelines, is no part of the game's files: only the game having run says it. `darner.exe` carries one,
//!   and it is joined with what the engine created here ([`making::list`]), so a first start has everything made before play ([`prepare`]). A build
//!   without that list does without: before play only what needs none is made, and the rest once the first session is over;
//! - `darner.exe`, the game's program, is made by `darner-native.exe` at every start that finds another version of it;
//! - what this card's driver makes of the pipelines goes into the cache folder before the first play ([`prepare`]).
//!
//! Where any of this cannot be, the start is the classic one, with the reason in a line. F1 > Tools > "Start the game as" (`engine` in the menu's file)
//! or `DARNER_ENGINE` chooses.

mod card;
mod label;
mod making;
mod parts;
mod prepare;
mod programs;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::preload_ui::{self, Look, Outcome};

/// The build of the game `native/` is for: the BLAKE3 of its executable (`native/`'s `title::BUILD`).
const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
/// Its file.
const GAME: &str = "game_scarlett_master.exe";
/// The program made: NVIDIA's profile goes by this name.
const PROGRAM: &str = "darner.exe";
/// What the program's log says once all of ours is in place, and how long a start may take to get there.
const BEGINS: &str = "everything is in place; the game begins";
const START: Duration = Duration::from_secs(90);
/// Where the program's log is, in its folder, if it could not be made where we want it (`native/crates/darner-core/src/logging.rs`).
const LOG_BESIDE: &str = "logs/native.log";
/// Behind it, or without a log, the program is watched for so long.
const WATCHED: Duration = Duration::from_secs(10);

/// What became of the start.
pub(crate) enum Start {
    /// There is nothing left to do: the game runs, or the player does not want it to.
    Over,
    /// The classic start goes on; with why, where the native one was to be expected.
    Classic(Option<String>),
}

const MAKING: Look = Look {
    title: "native.make.title",
    about: "native.make.about",
    play: "native.make.play",
    play_about: "native.make.play_about",
    check: false,
    controls: false,
};
static MAKING_KNOWN: Look = MAKING;
/// The same where no list of pipelines is there yet.
static MAKING_FIRST: Look = Look { about: "native.make.first", ..MAKING };
static PREPARING: Look = Look {
    title: "preload.title",
    about: "preload.description",
    play: "preload.play_now",
    play_about: "native.prepare.play_about",
    check: true,
    controls: false,
};

/// Starts the game's Windows program. `console`: which one the command line says it is, before the menu's choice. `log`: this start's; the program's own
/// lies beside it.
pub(crate) fn start(game: &Path, console: Option<crate::Console>, log: Option<&Path>) -> Start {
    let Some(beside) = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned())) else { return Start::Classic(None) };
    let folder = beside.join("native");
    if parts::PARTS.is_empty() && !folder.is_dir() {
        return Start::Classic(None);
    }
    // (It runs in that folder, where the way to the game from here leads elsewhere.)
    let game = &std::path::absolute(game).unwrap_or_else(|_| game.to_owned());
    // (Also before a classic start: what goes on behind the last game would take the card and the processor from this one.)
    prepare::stop_later(&folder);
    let settings = crate::run::settings_file(game);
    let kept = |key: &str| settings.as_deref().and_then(|s| darner_hle::settings::menu_value(s, key));
    if !is_native(std::env::var("DARNER_ENGINE").ok().as_deref(), kept("engine").as_deref()) {
        return Start::Classic(Some(CHOSEN.into()));
    }
    // (What is shown before the game is there speaks the menu's language too.)
    darner_core::i18n::initialize(kept("language").as_deref());
    let threads = threads(std::env::var("DARNER_PRELOAD_JOBS").ok().or_else(|| workers(settings.as_deref())).as_deref());
    let cvv = cvv(std::env::var("DARNER_CVV").ok().as_deref(), settings.as_deref().and_then(|s| darner_hle::settings::layer_value(s, "nvapi_cvv")).as_deref());
    match native(game, console, &beside, &folder, log, threads, cvv) {
        Ok(start) => start,
        // (Two games would write over each other's saves.)
        Err(why) if runs(&folder.join(PROGRAM)) => {
            println!("native         the game is running already ({why:#})");
            Start::Over
        }
        Err(why) => Start::Classic(Some(format!("{why:#}"))),
    }
}

/// Whether the player has native chosen, or nothing (for a start that cannot be one, [`start`] looks for itself).
pub(crate) fn is_wanted(game: &Path) -> bool {
    let kept = crate::run::settings_file(game).as_deref().and_then(|s| darner_hle::settings::menu_value(s, "engine"));
    is_native(std::env::var("DARNER_ENGINE").ok().as_deref(), kept.as_deref())
}

/// Why there is no native start where the player wants none.
const CHOSEN: &str = "the settings say classic";

/// What the start's notice says of a classic start nobody asked for (52 columns of its letters at the most).
pub(crate) fn not_used(why: &str) -> Option<[&'static str; 2]> {
    if why == CHOSEN {
        return None;
    }
    let because = if why.contains(&format!(" lacks {}", card::IN_PLACE)) { "It needs Resizable BAR: see your BIOS and driver." } else { "The log says why, in its first lines." };
    Some(["Classic is running: native could not start.", because])
}

/// The environment goes first, then what the menu keeps; native is the default.
fn is_native(asked: Option<&str>, kept: Option<&str>) -> bool {
    let chosen = |text: Option<&str>| match text?.trim().to_ascii_lowercase().as_str() {
        "native" => Some(true),
        "classic" => Some(false),
        _ => None,
    };
    chosen(asked).or_else(|| chosen(kept)).unwrap_or(true)
}

/// The preload's workers as they are kept: by the native program's menu in the settings, and where it has nothing, by a classic one in the menu's file.
fn workers(settings: Option<&Path>) -> Option<String> {
    let (settings, key) = (settings?, "preload_workers");
    let chosen = darner_hle::settings::layer_value(settings, key).filter(|n| !n.trim().eq_ignore_ascii_case("default"));
    chosen.or_else(|| darner_hle::settings::menu_value(settings, key))
}

/// The preload's workers as the program that compiles takes them, for which 1 is all of the processor's threads but two.
fn threads(asked: Option<&str>) -> usize {
    match asked.and_then(|n| n.trim().parse::<usize>().ok()) {
        None | Some(0) => 1,
        Some(n) => n.max(2),
    }
}

/// Whether the native program will ask NVIDIA's driver for memory of the card the processor writes (`nvapi_cvv`): as it reads its environment, then the
/// settings.
fn cvv(asked: Option<&str>, kept: Option<&str>) -> bool {
    is_on(asked, kept)
}

/// A switch as the native program reads it: the environment, then what is kept; off if neither says anything.
pub(crate) fn is_on(asked: Option<&str>, kept: Option<&str>) -> bool {
    let chosen = |text: Option<&str>| match text?.trim().to_ascii_lowercase().as_str() {
        "on" | "1" | "true" | "yes" => Some(true),
        "off" | "0" | "false" | "no" => Some(false),
        _ => None,
    };
    chosen(asked).or_else(|| chosen(kept)).unwrap_or(false)
}

fn native(game: &Path, console: Option<crate::Console>, beside: &Path, folder: &Path, log: Option<&Path>, threads: usize, cvv: bool) -> Result<Start> {
    let program = folder.join(PROGRAM);
    let build = blake3::hash(&std::fs::read(game).with_context(|| format!("reading {}", game.display()))?).to_hex();
    if build.as_str() != BUILD {
        bail!("this is another version of the game than the native program is for (its BLAKE3 is {build})");
    }
    let card = card::ask(cvv)?;
    // (Its programs are made for one kind of card, and again when another is put in.)
    let made_for = format!("{build} {}", card::kind(&card));
    let config = darner_core::Config::load()?;
    let named = |what: &str| log.map(|log| log.with_file_name(format!("{}-{what}.log", log.file_stem().unwrap_or_default().to_string_lossy())));
    let job = prepare::Job { program: program.clone(), threads, log: named("native-pipelines"), card, cache: config.cache_dir.clone() };
    if !runs(&program) {
        // (Before the long work, so that nobody has to wait for the question.)
        if let Some(data) = crate::run::settings_file(game).as_deref().and_then(Path::parent)
            && !crate::profile_pick::before_native(data)
        {
            return Ok(Start::Over);
        }
        let written = parts::write(folder, parts::PARTS)?;
        if !written.is_empty() {
            println!("native         wrote {} to {}", written.join(", "), folder.display());
        }
        parts::runtime(folder, beside)?;
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32");
        let put = parts::cpp_runtime(folder, game.parent().context("the game's folder")?, &system)?;
        if !put.is_empty() {
            println!("native         Windows lacks {}: the game's own go beside its program", put.join(", "));
        }
        // NVIDIA's and AMD's files this start would use and lacks: asked for before the long work, as before a classic start.
        crate::sdk_offer::at_start(game, true);
        // (The player may keep Darner's pipelines elsewhere than in the cache.)
        let mut from = crate::pipeline_list::lists_in(&config.cache_dir.join("pipelines"));
        from.extend(crate::preload::start::list_of(game).filter(|darners| !from.contains(darners)));
        list(folder, game, &from);
        if let Some(other) = make(game, folder, &made_for, &job)?.instead() {
            return Ok(other);
        }
        if wants_raw(crate::run::settings_file(game).as_deref(), |var| std::env::var(var).ok()) && making::wants_raw(folder, &made_for) {
            // (The game goes without them.)
            raw(game, folder, &made_for).unwrap_or_else(|why| {
                println!("native         no raw reflections: {why:#}");
                // (One for another card or game would be taken for them.)
                making::forget_raw(folder);
            });
        }
        let made = Command::new(folder.join(parts::MAKER))
            .arg("pc-program")
            .args([game, &program])
            .arg(crate::header::build_name())
            .output()
            .context("making the game's Windows program")?;
        if !made.status.success() {
            bail!("the game's Windows program was not made: {}", String::from_utf8_lossy(&made.stderr).trim());
        }
    }
    // (A game that runs already has read its settings, and may write them.)
    if !runs(&program)
        && let Some(settings) = crate::run::settings_file(game)
    {
        crate::run::fit_native_to_monitor(&settings, console);
    }
    let around = |run: &mut Command| -> Result<()> {
        run.current_dir(folder)
            .env("DARNER_GAME_DIR", game.parent().context("the game's folder")?)
            .envs(folders([&config.data_dir, &config.cache_dir], darner_core::folders::outside));
        let models = beside.join("dlss");
        if std::env::var_os("DARNER_DLSS_PATH").is_none() && models.is_dir() {
            run.env("DARNER_DLSS_PATH", models);
        }
        if let Some(console) = console {
            run.env("DARNER_CONSOLE", console.name());
        }
        Ok(())
    };
    // What is not compiled before play: whether it is made behind the game.
    let (mut later, mut skipped) = (None, String::new());
    // (Twice where the first time finds that the programs came to harm on the disk: they are made again in between.)
    for again in [true, false] {
        if runs(&program) || job.is_done() {
            break;
        }
        skipped.clear();
        // (Before a first session only what needs no list is made.)
        let first = !job.has_list();
        later = Some(first);
        if first {
            println!("native         no list of the game's pipelines yet: those of compute are made before play, the rest when the game is closed; this first session may stutter");
        }
        if let Some(why) = job.no_room() {
            println!("native         pipelines are not made before play: {why}");
            skipped = why;
        } else {
            let mut other = job.command("native-prepare")?;
            around(&mut other)?;
            match preload_ui::show(other, &PREPARING) {
                Outcome::Finished(Ok(ended)) if ended.success() => later = first.then_some(true),
                Outcome::Finished(ended) => {
                    let why = preload_ui::why().unwrap_or_else(|| ended.map_or_else(|e| e.to_string(), |ended| ended.to_string()));
                    println!("native         not every pipeline was made before play: {why}");
                    skipped = format!("not all were made: {why}");
                }
                Outcome::PlayNow => {
                    later = Some(true);
                    skipped = "the player did not want to wait".to_owned();
                    break;
                }
                Outcome::Quit => return Ok(Start::Over),
            }
        }
        if !again || making::missing(folder, &made_for, &making::STEPS).is_empty() {
            break;
        }
        println!("native         the file of the game's programs came to harm on the disk since it was made");
        if let Some(other) = make(game, folder, &made_for, &job)?.instead() {
            return Ok(other);
        }
    }
    let mut run = Command::new(&program);
    around(&mut run)?;
    if later.is_some() && std::env::var_os("DARNER_PC_RENDER_PREPARE").is_none() {
        // (It would open the same window once more. The game's log says why, and a start the menu asks for to have them made does not heed it.)
        let why = if skipped.is_empty() { "what needs no list was made" } else { &skipped };
        run.env("DARNER_PC_RENDER_PREPARE", format!("later: {}", why.replace('\0', " ")));
    }
    let its = named("native");
    if let Some(its) = &its {
        run.env("DARNER_LOG_FILE", its);
    }
    // (For a restart as the classic game, whatever name the player gave this file.)
    if let Ok(own) = std::env::current_exe() {
        run.env("DARNER_PROGRAM", own);
    }
    // (Not our pipes: they end with this process.)
    run.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // (What an earlier one left there is not this one's.)
    let _ = std::fs::remove_file(folder.join(LOG_BESIDE));
    let running = run.spawn().with_context(|| format!("starting {}", program.display()))?;
    println!("native         {}", program.display());
    watch(running, its.as_deref(), folder)?;
    if later == Some(true) {
        let mut other = job.command("native-later")?;
        around(&mut other)?;
        match prepare::alone(&mut other).spawn() {
            Ok(_) => println!("native         pipelines go on being made after the game is closed"),
            Err(e) => println!("native         the pipelines are left to the next start: {e}"),
        }
    }
    Ok(Start::Over)
}

/// The player's data and the cache as the game's program is told them. Where nobody set them in Windows (`outside`), they are marked as our own: a
/// restart as the classic game inherits them, and would otherwise keep to them after another Darner folder was picked in the menu, whose files it had
/// just copied. What was saved in that run would then be missing from the next start.
fn folders(now: [&Path; 2], outside: impl Fn(&str) -> bool) -> Vec<(&'static str, std::ffi::OsString)> {
    use darner_core::folders::{CACHE, DATA, PICKED_CACHE, PICKED_DATA};
    let mut all = Vec::new();
    for (path, name, ours) in [(now[0], DATA, PICKED_DATA), (now[1], CACHE, PICKED_CACHE)] {
        all.push((name, path.into()));
        if !outside(name) {
            all.push((ours, "1".into()));
        }
    }
    all
}

/// Waits until the game has begun. `Err`: it ended before.
fn watch(mut game: std::process::Child, log: Option<&Path>, folder: &Path) -> Result<()> {
    let started = Instant::now();
    let mut begun = log.is_none().then_some(started);
    while begun.map_or(started.elapsed() < START, |begun| begun.elapsed() < WATCHED) {
        if let Some(ended) = game.try_wait()? {
            if ended.success() {
                return Ok(());
            }
            let said = said(log, folder);
            let why = said.as_ref().and_then(|(_, text)| cannot(text)).unwrap_or_else(|| ended.to_string());
            let its = match said {
                Some((at, _)) => format!(" (its log: {})", at.display()),
                None if log.is_some() => match label::says(&folder.join(PROGRAM)) {
                    Some(why) => format!(" ({why})"),
                    None => " (it left no log: something ended it before it began, or lets it write nowhere)".to_owned(),
                },
                None => String::new(),
            };
            bail!("the game ended while starting: {why}{its}");
        }
        if begun.is_none() && said(log, folder).is_some_and(|(_, text)| text.contains(BEGINS)) {
            begun = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

/// What the program has said so far, and where: in the log it was given, else in the one beside it.
fn said(log: Option<&Path>, folder: &Path) -> Option<(PathBuf, String)> {
    [log?.to_owned(), folder.join(LOG_BESIDE)].into_iter().find_map(|at| {
        let text = std::fs::read(&at).ok().filter(|text| !text.is_empty())?;
        Some((at, String::from_utf8_lossy(&text).into_owned()))
    })
}

/// Why the program's log says that the game cannot start, or where and why it ended.
fn cannot(log: &str) -> Option<String> {
    let why = |line: &str| ["the game cannot start: ", "the game ends here: "].iter().find_map(|mark| Some(line.split_once(mark)?.1.trim().to_owned()));
    log.lines().rev().find_map(why)
}

/// Whether to go on with the native start.
enum Next {
    On,
    Skip,
    Quit,
}

impl Next {
    /// What this start is where it does not go on.
    fn instead(self) -> Option<Start> {
        match self {
            Next::On => None,
            Next::Skip => Some(Start::Classic(Some("the files were not made to the end; the next start goes on there".into()))),
            Next::Quit => Some(Start::Over),
        }
    }
}

/// The list of pipelines this program carries, if it was built with one.
pub(crate) fn given_list() -> Result<Option<Vec<u8>>> {
    parts::GIVEN.as_ref().map(|given| given.bytes()).transpose()
}

/// Has the list of pipelines made from the one this program carries and those of earlier runs. (That it cannot be is no reason for anything: the program
/// does without.)
fn list(folder: &Path, game: &Path, from: &[PathBuf]) {
    match making::list(folder, game, from, parts::GIVEN.as_ref()) {
        Ok(None) => {}
        Ok(Some(what)) => println!("native         made {}: {what}", making::LIST),
        Err(why) => println!("native         no list of pipelines: {why:#}"),
    }
}

/// Has the files made that are missing or of another version, in a process of its own, with the window.
fn make(game: &Path, folder: &Path, build: &str, job: &prepare::Job) -> Result<Next> {
    let missing = making::missing(folder, build, &making::STEPS);
    if missing.is_empty() {
        return Ok(Next::On);
    }
    making::can(folder, build, &missing)?;
    println!("native         made from the game's files now: {}", missing.iter().map(|step| step.file).collect::<Vec<_>>().join(", "));
    let mut other = Command::new(std::env::current_exe()?);
    other.arg("native-make").args([game, folder]).arg(build);
    Ok(match preload_ui::show(other, if job.has_list() { &MAKING_KNOWN } else { &MAKING_FIRST }) {
        Outcome::Finished(Ok(ended)) if ended.success() => Next::On,
        Outcome::Finished(ended) => {
            bail!("the files were not made: {}", preload_ui::why().unwrap_or_else(|| ended.map_or_else(|e| e.to_string(), |ended| ended.to_string())))
        }
        Outcome::PlayNow => Next::Skip,
        Outcome::Quit => Next::Quit,
    })
}

/// Whether the native program will take the raw forms of the programs behind the reflections: Ray Reconstruction and raw reflections are both on, by the
/// environment or in the settings. (Its menu keeps them there. The file of the menu has what a classic start goes by.)
fn wants_raw(settings: Option<&Path>, asked: impl Fn(&str) -> Option<String>) -> bool {
    let kept = |key: &str| settings.and_then(|s| darner_hle::settings::layer_value(s, key));
    [("ray_reconstruction", "DARNER_RR"), ("rr_raw", "DARNER_RR_RAW")].iter().all(|(key, var)| is_on(asked(var).as_deref(), kept(key).as_deref()))
}

/// Has the raw forms of the programs behind the reflections made, in a process of its own: what the converter is told of the card counts for all of a
/// process, and a classic start may follow in this one. (Some seconds, without a window.)
fn raw(game: &Path, folder: &Path, build: &str) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    println!("native         made from the game's files now: the programs for raw reflections");
    let mut other = Command::new(std::env::current_exe()?);
    let ended = other.arg("native-raw").args([game, folder]).arg(build).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW).output()?;
    let said = String::from_utf8_lossy(&ended.stdout);
    said.lines().filter(|line| line.starts_with("native ")).for_each(|line| println!("{line}"));
    if !ended.status.success() {
        bail!("{}", said.lines().find_map(|line| line.strip_prefix(preload_ui::FAILED)).unwrap_or("its process ended early"));
    }
    Ok(())
}

/// Whether the program is running: Windows lets nobody write a file that is.
fn runs(program: &Path) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    std::fs::OpenOptions::new().write(true).open(program).is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
}

/// What a start has done in a process of its own (`darner native-...`, not for players): its exit code. `None`: this process is something else.
pub(crate) fn helper() -> Option<i32> {
    let mut given = std::env::args_os().skip(1);
    let what = given.next()?;
    let what = what.to_str().filter(|what| what.starts_with("native-"))?.to_owned();
    let given: Vec<PathBuf> = given.map(PathBuf::from).collect();
    darner_core::logging::init();
    let came = match (&*what, &given[..]) {
        ("native-card", []) => {
            crate::agility::choose();
            // (As the native program does before its device, or a card would be sent away here that has them there.)
            crate::agility::ask_for_upload_heaps();
            println!("{}", card::look());
            Ok(0)
        }
        ("native-make", [game, folder, build]) => making::all(game, folder, &build.to_string_lossy(), &making::STEPS).map(|()| 0),
        ("native-raw", [game, folder, build]) => making::raw(game, folder, &build.to_string_lossy()).map(|()| 0),
        ("native-prepare", job) => prepare::Job::read(job).and_then(|job| job.before_play()),
        ("native-later", job) => prepare::Job::read(job).and_then(|job| job.behind_the_game()),
        _ => return None,
    };
    Some(came.unwrap_or_else(|why| {
        println!("{}{why:#}", preload_ui::FAILED);
        1
    }))
}

/// Whole or not at all: under another name first, then in the place of what is there.
fn put(to: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut part = to.as_os_str().to_owned();
    part.push(format!(".{}.part", std::process::id()));
    std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, to)).inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

/// The bytes free for this user on the disk of a folder that is there.
fn free(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut bytes = 0;
    // SAFETY: a path with its end, and a number to write to; the other two are not asked for.
    let known = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut bytes, std::ptr::null_mut(), std::ptr::null_mut())
    };
    (known != 0).then_some(bytes)
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of a test's own, gone with it.
    pub(super) struct Scratch(pub(super) PathBuf);

    impl Scratch {
        pub(super) fn new(name: &str) -> Scratch {
            let at = std::env::temp_dir().join(format!("darner-native-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&at);
            std::fs::create_dir_all(&at).unwrap();
            Scratch(at)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn folders_nobody_set_in_windows_are_marked_as_our_own() {
        let now = [Path::new("D"), Path::new("C")];
        let names = |all: Vec<(&'static str, std::ffi::OsString)>| all.into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(names(folders(now, |_| false)), ["DARNER_DATA_DIR", "DARNER_DATA_DIR_PICKED", "DARNER_CACHE_DIR", "DARNER_CACHE_DIR_PICKED"]);
        assert_eq!(names(folders(now, |name| name == "DARNER_DATA_DIR")), ["DARNER_DATA_DIR", "DARNER_CACHE_DIR", "DARNER_CACHE_DIR_PICKED"]);
    }

    #[test]
    fn a_classic_start_nobody_asked_for_says_why() {
        assert_eq!(not_used(CHOSEN), None);
        let lines = [not_used(&format!("no card does it: X lacks {}", card::IN_PLACE)).unwrap(), not_used("the disk is full").unwrap()];
        // (A card that lacks more would not be helped by it.)
        assert_eq!(not_used(&format!("no card: X lacks mesh shaders, {}", card::IN_PLACE)).unwrap(), lines[1]);
        assert_ne!(lines[0], lines[1]);
        let drawn = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ./%-><*:_=()+,!? ";
        for line in lines.concat() {
            assert!(line.len() <= 52 && line.to_ascii_uppercase().chars().all(|c| drawn.contains(c)), "{line}");
        }
    }

    #[test]
    fn the_environment_goes_before_the_menu_and_native_is_the_default() {
        assert!(is_native(None, None));
        assert!(!is_native(None, Some("classic")));
        assert!(is_native(Some("native"), Some("classic")));
        assert!(!is_native(Some(" Classic "), Some("native")));
        assert!(!is_native(Some("what"), Some("classic")));
    }

    #[test]
    fn the_driver_is_asked_for_memory_only_if_the_player_says_so() {
        assert!(!cvv(None, None) && !cvv(None, Some("off")) && !cvv(None, Some("default")));
        assert!(cvv(None, Some("on")) && cvv(Some("1"), Some("off")) && cvv(Some("what"), Some("On")));
        assert!(!cvv(Some("0"), Some("on")));
    }

    /// Where the native program's menu keeps them, and not where a classic start does.
    #[test]
    fn raw_reflections_are_wanted_as_the_native_menu_keeps_them() {
        let at = Scratch::new("wants-raw");
        let settings = at.0.join("settings.ini");
        let wants = |text: &str, set: &'static [(&str, &str)]| {
            std::fs::write(&settings, text).unwrap();
            wants_raw(Some(&settings), |var| set.iter().find(|(name, _)| *name == var).map(|(_, value)| (*value).to_owned()))
        };
        assert!(wants("[picture]\nray_reconstruction = on\nrr_raw = on\n", &[]));
        assert!(!wants("ray_reconstruction = on\nrr_raw = off\n", &[]) && !wants("ray_reconstruction = off\nrr_raw = on\n", &[]));
        assert!(!wants("ray_reconstruction = default\nrr_raw = on\n", &[]) && !wants("rr_raw = on\n", &[]));
        assert!(wants("rr_raw = on\n", &[("DARNER_RR", "1")]) && !wants("ray_reconstruction = on\nrr_raw = on\n", &[("DARNER_RR_RAW", "0")]));
        std::fs::write(settings.with_file_name("menu_style.ini"), "ray_reconstruction = 1\nrr_raw = 1\n").unwrap();
        assert!(!wants("", &[]) && !wants_raw(None, |_| None));
    }

    #[test]
    fn the_workers_are_those_of_the_native_menu_before_a_classic_one() {
        let at = Scratch::new("workers");
        let settings = at.0.join("settings.ini");
        let kept = |text: &str| {
            std::fs::write(&settings, text).unwrap();
            workers(Some(&settings))
        };
        assert_eq!((kept("preload_workers = 4\n").as_deref(), kept("preload_workers = default\n"), workers(None)), (Some("4"), None, None));
        std::fs::write(settings.with_file_name("menu_style.ini"), "preload_workers = 8\n").unwrap();
        assert_eq!(["preload_workers = 4\n", "preload_workers = auto\n", "preload_workers = default\n", ""].map(|text| threads(kept(text).as_deref())), [4, 1, 8, 8]);
    }

    #[test]
    fn one_worker_is_not_taken_for_all_of_them() {
        assert_eq!([None, Some(""), Some("0"), Some("1"), Some("8")].map(threads), [1, 1, 1, 2, 8]);
    }

    #[test]
    fn a_program_runs_only_while_it_does() {
        let at = Scratch::new("runs");
        let program = at.0.join("wait.exe");
        assert!(!runs(&program));
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/ping.exe");
        std::fs::copy(system, &program).unwrap();
        assert!(!runs(&program));
        let mut child = Command::new(&program).args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        assert!(runs(&program));
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn a_game_that_ends_while_starting_says_why() {
        let at = Scratch::new("watch");
        let log = at.0.join("game.log");
        std::fs::write(&log, "INFO one\nERROR darner_pc::start: the game cannot start: there is no card\nINFO gone\n").unwrap();
        let ends = |code: &str| Command::new("cmd").args(["/c", "exit", code]).spawn().unwrap();
        let why = watch(ends("1"), Some(&log), &at.0).unwrap_err().to_string();
        assert!(why.starts_with("the game ended while starting: there is no card (its log: "), "{why}");
        watch(ends("0"), Some(&log), &at.0).unwrap();
        std::fs::write(&log, "INFO one\nERROR darner_pc::system::ending: the game ends here: a crash at darner.exe+0x12\nINFO gone\n").unwrap();
        let why = watch(ends("1"), Some(&log), &at.0).unwrap_err().to_string();
        assert!(why.starts_with("the game ended while starting: a crash at darner.exe+0x12 (its log: "), "{why}");
        assert!(watch(ends("3"), None, &at.0).unwrap_err().to_string().contains('3'));
        // Without that log: the one beside the program, or that there is none.
        let none = at.0.join("none.log");
        let why = watch(ends("1"), Some(&none), &at.0).unwrap_err().to_string();
        assert!(why.contains("it left no log"), "{why}");
        std::fs::create_dir_all(at.0.join("logs")).unwrap();
        std::fs::write(at.0.join(LOG_BESIDE), "WARN one\nERROR darner_pc::start: the game cannot start: the disk is full\n").unwrap();
        let why = watch(ends("1"), Some(&none), &at.0).unwrap_err().to_string();
        assert!(why.starts_with("the game ended while starting: the disk is full (its log: ") && why.contains("native.log"), "{why}");
    }
}
