//! The game as a Windows program of its own (`native/`, from Hustler by CoinTosser, GPL-3.0-or-later): a start without arguments makes that program
//! from the player's own copy of the game and starts it.
//!
//! All of it lies in the folder `native` beside `darner.exe`, and a player is given `darner.exe` alone:
//!
//! - `darner_native.dll`, `darner-native.exe` and Microsoft's `D3D12\D3D12Core.dll` are carried and written there ([`parts`]);
//! - `render.pack` is made there once from the game's files ([`making`]);
//! - `render.raw.pack` is made there for players who want raw reflections (`rr_raw`), beside the other, which stays as it is ([`raw`]);
//! - `render.more.pack` is made there of programs the game asked for that its own files do not have, as mods bring them ([`more`]);
//! - `render.pipelines`, the list of the engine's pipelines, is no part of the game's files: only the game having run says it. `darner.exe` carries one,
//!   and it is joined with what the engine created here ([`making::list`]), so a first start has everything made before play ([`prepare`]). A build
//!   without that list does without: before play only what needs none is made, and the rest once the first session is over;
//! - `darner.exe`, the game's program, is made by `darner-native.exe` at every start that finds another version of it;
//! - what this card's driver makes of the pipelines goes into the cache folder before the first play ([`prepare`]).
//!
//! Files the game itself lacks are named before all that, and the player decides ([`files`]).
//! None of that can be put there while an earlier game has not ended; where that would leave out a new version, the player is asked to end it ([`still`]).
//! Where any of this cannot be, the game does not start, and the player is told why.

mod card;
mod files;
mod label;
mod launcher;
mod making;
mod parts;
mod prepare;
mod programs;
mod still;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::preload_ui::{self, Look, Outcome, PREPARING};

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
/// How long converting what mods brought may take. (It is seconds.)
const PATIENCE_FOR_MODS: Duration = Duration::from_secs(180);
/// Behind it, or without a log, the program is watched for so long.
const WATCHED: Duration = Duration::from_secs(10);

const MAKING: Look = Look {
    title: "native.make.title",
    about: "native.make.about",
    // (Nothing begins without them.)
    play: None,
    kept: "native.make.kept",
    check: false,
};
static MAKING_KNOWN: Look = MAKING;
/// The same where no list of pipelines is there yet.
static MAKING_FIRST: Look = Look { about: "native.make.first", ..MAKING };
/// Starts the game's Windows program. `console`: which one the command line says it is, before the menu's choice. `log`: this start's; the program's own
/// lies beside it.
pub(crate) fn start(game: &Path, console: Option<crate::Console>, log: Option<&Path>) -> Result<()> {
    start_told(game, console, log, None)
}

/// `told`: the launcher was shown, and this is what it gives the game.
fn start_told(game: &Path, console: Option<crate::Console>, log: Option<&Path>, told: Option<Vec<(String, String)>>) -> Result<()> {
    // (Mods' loaders beside this program are for the game, whose program loads them itself.)
    card::windows_own_libraries_for_the_start();
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned())).context("this program's folder")?;
    if let Some(others) = card::of_others(&beside) {
        println!("native         files of mods or other programs beside darner.exe: {others}");
    }
    let folder = beside.join("native");
    if parts::PARTS.is_empty() && !folder.is_dir() {
        bail!("this build of darner.exe was made without the game's Windows program");
    }
    // (It runs in that folder, where the way to the game from here leads elsewhere.)
    let game = &std::path::absolute(game).unwrap_or_else(|_| game.to_owned());
    // (What goes on behind the last game would take the card and the processor from this one.)
    prepare::stop_later(&folder);
    let settings = crate::title::settings_file(game);
    let lines = written(settings.as_deref(), |name| std::env::var_os(name).is_some());
    let names: Vec<_> = lines.iter().map(|(name, _)| name.clone()).collect();
    for (name, value) in lines {
        println!("settings       menu_style.ini: {name}={value}");
        // SAFETY: Windows itself guards a process' environment, and lets any thread write it.
        unsafe { std::env::set_var(name, value) };
    }
    let kept = |key: &str| settings.as_deref().and_then(|s| darner_hle::settings::menu_value(s, key));
    // (What is shown before the game is there speaks the menu's language too.)
    darner_core::i18n::initialize(kept("language").as_deref());
    if std::env::var("DARNER_ENGINE").ok().or_else(|| kept("engine")).is_some_and(|engine| engine.trim().eq_ignore_ascii_case("classic")) {
        println!("native         the settings ask for Classic, which this version no longer has");
    }
    let threads = threads(std::env::var("DARNER_PRELOAD_JOBS").ok().or_else(|| workers(settings.as_deref())).as_deref());
    let cvv = cvv(std::env::var("DARNER_CVV").ok().as_deref(), settings.as_deref().and_then(|s| darner_hle::settings::layer_value(s, "nvapi_cvv")).as_deref());
    let came = native(game, console, &beside, &folder, log, threads, cvv, told);
    // (What the file said before the launcher would count as given outside.)
    let forget = || {
        // SAFETY: as above.
        names.iter().for_each(|name| unsafe { std::env::remove_var(name) });
    };
    match came {
        Ok(Went::Changed(with)) => {
            forget();
            start_told(game, console, log, Some(with))
        }
        Ok(Went::Renewed) => {
            forget();
            let own = std::env::current_exe().context("this program's own file")?;
            println!("native         the new darner.exe begins in this one's place");
            Command::new(&own).args(std::env::args_os().skip(1)).spawn().with_context(|| format!("starting {}", own.display())).map_err(stopped)?;
            Ok(())
        }
        Ok(Went::Done) => Ok(()),
        // (Two games would write over each other's saves.)
        Err(why) if runs(&folder.join(PROGRAM)) => {
            println!("native         the game is running already ({why:#})");
            Ok(())
        }
        Err(why) => Err(why),
    }
}

/// How [`native`] went on.
enum Went {
    /// The game begins, or nothing does.
    Done,
    /// The player changed settings in the launcher, which this start had read before: it begins again with them, and with these variables for the game.
    Changed(Vec<(String, String)>),
    /// The launcher put a new `darner.exe` in the place of this one.
    Renewed,
}

/// The `DARNER_*` lines a player wrote into the menu's file: as if given at the start, which goes first (`has`: what was).
fn written(settings: Option<&Path>, has: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    let mut lines = settings.map(darner_hle::settings::menu_vars).unwrap_or_default();
    lines.retain(|(name, value)| !has(name) && !value.contains('\0'));
    lines
}

/// The preload's workers as they are kept: by the menu in the settings, and where it has nothing, by an earlier version's in the menu's file.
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

#[allow(clippy::too_many_arguments)]
fn native(game: &Path, console: Option<crate::Console>, beside: &Path, folder: &Path, log: Option<&Path>, threads: usize, cvv: bool, mut told: Option<Vec<(String, String)>>) -> Result<Went> {
    let program = folder.join(PROGRAM);
    let bytes = std::fs::read(game).with_context(|| format!("reading {}", game.display()))?;
    let build = blake3::hash(&bytes).to_hex();
    if build.as_str() != BUILD {
        // (Which file it was tells a second copy of the game from one that something changed.)
        bail!(
            "{} is another version of the game than the native program is for, or was changed ({} bytes, its BLAKE3 is {build})",
            game.display(),
            bytes.len()
        );
    }
    drop(bytes);
    // (Where a start ends without a word, the log says how far it came.)
    println!("native         the game's file is the right one; the card is asked");
    let card = card::ask(cvv)?;
    if let Some(why) = card::without_resizable_bar(&card, cvv) {
        println!("native         no Resizable BAR ({why}): what the processor writes goes to the card by copies, which is slower");
    }
    // (Its programs are made for one kind of card, and again when another is put in.)
    let made_for = format!("{build} {}", card::kind(&card));
    let config = darner_core::Config::load()?;
    let named = |what: &str| log.map(|log| log.with_file_name(format!("{}-{what}.log", log.file_stem().unwrap_or_default().to_string_lossy())));
    let job = prepare::Job { program: program.clone(), threads, log: named("native-pipelines"), card, cache: config.cache_dir.clone() };
    // (One that a darner.exe in another folder left, as after this one was moved: it writes the same files.)
    prepare::stop_later(&config.cache_dir);
    let around = |run: &mut Command| -> Result<()> {
        run.current_dir(folder)
            .env("DARNER_GAME_DIR", game.parent().context("the game's folder")?)
            .envs(folders([&config.data_dir, &config.cache_dir], darner_core::folders::outside));
        // (It may start itself again with raw reflections turned on, and has them made by us then.)
        if let Some(by) = std::env::current_exe().ok().and_then(|own| raw_by(&own, game, &made_for)) {
            run.env(RAW_BY, by);
        }
        let models = beside.join("dlss");
        if std::env::var_os("DARNER_DLSS_PATH").is_none() && models.is_dir() {
            run.env("DARNER_DLSS_PATH", models);
        }
        if let Some(console) = console {
            run.env("DARNER_CONSOLE", console.name());
        }
        Ok(())
    };
    // (Closed a moment ago, it is still there for a little. All that is done before play would be left out.)
    let renew = gone(&program, CLOSING)
        || match still::ask(&program, parts::outdated(folder, parts::PARTS)) {
            still::Then::Renew => true,
            still::Then::Old => false,
            still::Then::Nothing => return Ok(Went::Done),
        };
    if renew {
        // (Before the long work, so that nobody has to wait for the question; so is the next.)
        if !files::go_on(game, folder) {
            return Ok(Went::Done);
        }
        if let Some(data) = crate::title::settings_file(game).as_deref().and_then(Path::parent)
            && !crate::profile_pick::before_play(data)
        {
            return Ok(Went::Done);
        }
        println!("native         the card is all right; Darner's own files are looked at");
        let written = parts::write(folder, parts::PARTS).map_err(stopped).map_err(not_allowed)?;
        if !written.is_empty() {
            println!("native         wrote {} to {}", written.join(", "), folder.display());
        }
        parts::runtime(folder, beside)?;
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32");
        let put = parts::cpp_runtime(folder, game.parent().context("the game's folder")?, &system)?;
        if !put.is_empty() {
            println!("native         Windows lacks {}: the game's own go beside its program", put.join(", "));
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
        // (Before the files are asked for and the long work: both go by the settings.)
        if told.is_none() {
            let settings = crate::title::settings_file(game);
            if let Some(settings) = settings.as_deref() {
                crate::title::fit_to_monitor(settings, console);
            }
            if launcher::wanted(settings.as_deref()) {
                let all = || settings.iter().flat_map(|s| ["settings.ini", "menu_style.ini", "controls.ini"].map(|name| std::fs::read(s.with_file_name(name)).ok())).collect::<Vec<_>>();
                let before = all();
                let mut shown = Command::new(&program);
                around(&mut shown)?;
                match launcher::show(shown, named("launcher").as_deref()) {
                    launcher::Said::Quit => return Ok(Went::Done),
                    launcher::Said::Again => return Ok(Went::Renewed),
                    launcher::Said::Play(with) if all() != before => return Ok(Went::Changed(with)),
                    launcher::Said::Play(with) => told = Some(with),
                }
                // (Its process may be a moment in going; the program is written again only by a start that finds another version.)
                gone(&program, CLOSING);
            }
        }
        // NVIDIA's and AMD's files this start would use and lacks: asked for before the long work.
        crate::sdk_offer::at_start(game);
        // (The player may keep Darner's pipelines elsewhere than in the cache.)
        let mut from = crate::pipeline_list::lists_in(&config.cache_dir.join("pipelines"));
        from.extend(crate::left_over::list_of(game).filter(|darners| !from.contains(darners)));
        list(folder, game, &from);
        if !make(game, folder, &made_for, &job)? {
            return Ok(Went::Done);
        }
        if wants_raw(crate::title::settings_file(game).as_deref(), |var| std::env::var(var).ok()) && making::wants_raw(folder, &made_for) {
            // (The game goes without them.)
            raw(game, folder, &made_for).unwrap_or_else(|why| {
                println!("native         no raw reflections: {why:#}");
                // (One for another card or game would be taken for them.)
                making::forget_raw(folder);
            });
        }
        // (Nor does it need these.)
        more(game, folder, &made_for, &config.cache_dir.join("pipelines/pc/programs-wanted.bin"))
            .unwrap_or_else(|why| println!("native         programs of mods are left out: {why:#}"));
        // (All it goes by is made. What the versions before it left can go.)
        crate::left_over::tidy_beside(&config.cache_dir);
    }
    // (A game that runs already has read its settings, and may write them.)
    if !runs(&program)
        && let Some(settings) = crate::title::settings_file(game)
    {
        crate::title::fit_to_monitor(&settings, console);
    }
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
            // (Unsaid, it is a game that stands still for many seconds at a time. Where no box can be shown the game goes on as before.)
            if crate::sdk_offer::answer_in_box(&job.no_room_text()) == Some(false) {
                println!("native         the player makes room first");
                return Ok(Went::Done);
            }
            skipped = why;
        } else {
            let mut other = job.command("native-prepare")?;
            around(&mut other)?;
            match preload_ui::show_with_disk(other, &PREPARING, &config.cache_dir) {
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
                Outcome::Quit => return Ok(Went::Done),
            }
        }
        if !again || making::missing(folder, &made_for, &making::STEPS).is_empty() {
            break;
        }
        println!("native         the file of the game's programs came to harm on the disk since it was made");
        if !make(game, folder, &made_for, &job)? {
            return Ok(Went::Done);
        }
    }
    let mut run = Command::new(&program);
    around(&mut run)?;
    run.envs(told.unwrap_or_default());
    if later.is_some() && std::env::var_os("DARNER_PC_RENDER_PREPARE").is_none() {
        // (It would open the same window once more. The game's log says why, and a start the menu asks for to have them made does not heed it.)
        let why = if skipped.is_empty() { "what needs no list was made" } else { &skipped };
        run.env("DARNER_PC_RENDER_PREPARE", format!("later: {}", why.replace('\0', " ")));
    }
    let its = named("native");
    if let Some(its) = &its {
        run.env("DARNER_LOG_FILE", its);
    }
    // (Not our pipes: they end with this process.)
    run.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // (What an earlier one left there is not this one's.)
    let _ = std::fs::remove_file(folder.join(LOG_BESIDE));
    let running = run.spawn().with_context(|| format!("starting {}", program.display())).map_err(stopped)?;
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
    Ok(Went::Done)
}

/// The player's data and the cache as the game's program is told them. Where nobody set them in Windows (`outside`), they are marked as our own: a
/// program of ours that the game starts inherits them, and would otherwise keep to them after another Darner folder was picked in the menu, whose files
/// it had just copied. What was saved in that run would then be missing from the next start.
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
            let why = said.as_ref().and_then(|(_, text)| cannot(text)).unwrap_or_else(|| in_words(ended.code()).map_or_else(|| ended.to_string(), str::to_owned));
            let its = match said {
                None if wrong_library(ended.code()) => strange_libraries(folder),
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

/// What an exit code of the game's stands for, where the number alone helps nobody: the one it ends with once the card is lost.
fn in_words(code: Option<i32>) -> Option<&'static str> {
    const REMOVED: i32 = 0x887A_0005_u32 as i32;
    (code == Some(REMOVED)).then_some("the graphics card or its driver stopped answering. Restart the PC, then start the game again")
}

/// Windows could not put the program together: a library lacks what is asked of it, is missing, or is no 64-bit one.
fn wrong_library(code: Option<i32>) -> bool {
    const CODES: [u32; 3] = [0xC000_0139, 0xC000_0135, 0xC000_007B];
    code.is_some_and(|code| CODES.contains(&(code as u32)))
}

/// The libraries in the program's folder that are none of ours: Windows takes them in place of its own.
fn strange_libraries(folder: &Path) -> String {
    const OURS: [&str; 2] = ["darner_native.dll", "darner_nvngx.dll"];
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|file| file.file_name().into_string().ok());
    let mut names: Vec<_> = files.filter(|name| name.to_ascii_lowercase().ends_with(".dll") && !OURS.iter().any(|ours| name.eq_ignore_ascii_case(ours))).collect();
    names.sort_unstable();
    if names.is_empty() {
        return " (Windows found a library it needs missing or damaged: install Microsoft's Visual C++ Redistributable for x64 again)".to_owned();
    }
    format!(" (Windows could not use a library it found. These are not Darner's: {}. Move them out of {} and start again)", names.join(", "), folder.display())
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

/// Has the files made that are missing or of another version, in a process of its own, with the window. Whether they are there now: the player may have
/// ended it, and the next start goes on there.
fn make(game: &Path, folder: &Path, build: &str, job: &prepare::Job) -> Result<bool> {
    let missing = making::missing(folder, build, &making::STEPS);
    if missing.is_empty() {
        return Ok(true);
    }
    making::can(folder, build, &missing)?;
    println!("native         made from the game's files now: {}", missing.iter().map(|step| step.file).collect::<Vec<_>>().join(", "));
    let mut other = Command::new(std::env::current_exe()?);
    other.arg("native-make").args([game, folder]).arg(build);
    Ok(match preload_ui::show(other, if job.has_list() { &MAKING_KNOWN } else { &MAKING_FIRST }) {
        Outcome::Finished(Ok(ended)) if ended.success() => true,
        Outcome::Finished(ended) => {
            bail!("the files were not made: {}", preload_ui::why().unwrap_or_else(|| ended.map_or_else(|e| e.to_string(), |ended| ended.to_string())))
        }
        Outcome::PlayNow | Outcome::Quit => false,
    })
}

/// Whether the native program will take the raw forms of the programs behind the reflections: Ray Reconstruction and raw reflections are both on, by the
/// environment or in the settings. (Its menu keeps them there.) Path tracing has Ray Reconstruction on with itself.
fn wants_raw(settings: Option<&Path>, asked: impl Fn(&str) -> Option<String>) -> bool {
    let kept = |key: &str| settings.and_then(|s| darner_hle::settings::layer_value(s, key));
    let wants = |key, var| is_on(asked(var).as_deref(), kept(key).as_deref());
    (wants("ray_reconstruction", "DARNER_RR") || traces_paths(settings)) && wants("rr_raw", "DARNER_RR_RAW")
}

/// Whether path tracing is on in the menu's own file.
pub(crate) fn traces_paths(settings: Option<&Path>) -> bool {
    settings.and_then(|s| darner_hle::settings::menu_value(s, "vipt")).is_some_and(|v| v.trim() == "1")
}

/// How the native program has the raw forms made if it finds them missing (`render/rr/made.rs` there): this program, the game's and what they are made
/// for, with a sign between them that no path has.
const RAW_BY: &str = "DARNER_NATIVE_RAW_BY";

fn raw_by(own: &Path, game: &Path, build: &str) -> Option<String> {
    Some([own.to_str()?, game.to_str()?, build].join("|"))
}

/// Has the raw forms of the programs behind the reflections made.
fn raw(game: &Path, folder: &Path, build: &str) -> Result<()> {
    println!("native         made from the game's files now: the programs for raw reflections");
    unseen("native-raw", game, folder, build)
}

/// Has the programs converted that the game asked for in vain in earlier runs, if there are new ones: its own files do not have them, so mods brought
/// them. `wanted`: where the native program wrote them down.
fn more(game: &Path, folder: &Path, build: &str, wanted: &Path) -> Result<()> {
    let new = programs::gather(folder, wanted)?;
    if !making::wants_more(folder, build, new > 0) {
        return Ok(());
    }
    println!("native         programs the game's own files do not have are converted now ({new} new): mods bring such");
    unseen("native-more", game, folder, build).inspect_err(|_| making::no_more(folder, build))
}

/// Has a few programs made in a process of its own: what the converter is told of the card counts for all of a process. (Some seconds, without a window.)
fn unseen(what: &str, game: &Path, folder: &Path, build: &str) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut other = Command::new(std::env::current_exe()?);
    let ended = other.arg(what).args([game, folder]).arg(build).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW).output()?;
    let said = String::from_utf8_lossy(&ended.stdout);
    said.lines().filter(|line| line.starts_with("native ")).for_each(|line| println!("{line}"));
    if !ended.status.success() {
        bail!("{}", said.lines().find_map(|line| line.strip_prefix(preload_ui::FAILED)).unwrap_or("its process ended early"));
    }
    Ok(())
}

/// Says in plain words what happened when Windows refuses a file of ours because an antivirus program says so. Windows' own words name neither the
/// file nor who stopped it, and players took them for a fault of the game's files.
fn stopped(e: anyhow::Error) -> anyhow::Error {
    // (It is infected; it was, and is deleted.)
    const VIRUS: [i32; 2] = [225, 226];
    let by_antivirus = e.chain().filter_map(|e| e.downcast_ref::<std::io::Error>()).any(|e| e.raw_os_error().is_some_and(|n| VIRUS.contains(&n)));
    if !by_antivirus {
        return e;
    }
    e.context(
        "Windows Security or another antivirus program stopped a part of Darner that lies in the folder \"native\". The game's own files are all right. \
         Compare this darner.exe's SHA-256 with the one on Darner's release page: if they are the same, it is Darner's own file and a false alarm. If not, \
         delete it and take the one from there",
    )
}

/// Says what to do where Windows lets nobody write without administrator rights, as below "Program Files".
fn not_allowed(e: anyhow::Error) -> anyhow::Error {
    let denied = e.chain().filter_map(|e| e.downcast_ref::<std::io::Error>()).any(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
    if !denied {
        return e;
    }
    e.context(
        "Windows does not let Darner write to its folder \"native\" beside the game. This is usual when the game lies in \"Program Files\". Move the whole \
         game folder somewhere else, for example to C:\\Games, and start darner.exe there. Your saves are kept elsewhere and stay",
    )
}

/// Whether the program is running: Windows lets nobody write a file that is.
fn runs(program: &Path) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    std::fs::OpenOptions::new().write(true).open(program).is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
}

/// How long a game that was closed may take to be gone.
const CLOSING: Duration = Duration::from_secs(8);

/// Whether the program is not running, or no longer after `most`.
fn gone(program: &Path, most: Duration) -> bool {
    let since = Instant::now();
    while runs(program) {
        if since.elapsed() >= most {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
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
            card::say_where_it_crashes();
            crate::agility::choose();
            card::windows_own_libraries();
            // (As the native program does before its device, or a card would be sent away here that has them there.)
            crate::agility::ask_for_upload_heaps();
            println!("{}", card::look());
            Ok(0)
        }
        ("native-make", [game, folder, build]) => making::all(game, folder, &build.to_string_lossy(), &making::STEPS).map(|()| 0),
        ("native-raw", [game, folder, build]) => making::raw(game, folder, &build.to_string_lossy()).map(|()| 0),
        ("native-more", [game, folder, build]) => {
            // (What a mod brings may be anything: the game does not wait for ever for it.)
            std::thread::spawn(|| {
                std::thread::sleep(PATIENCE_FOR_MODS);
                println!("{}not done within {} s", preload_ui::FAILED, PATIENCE_FOR_MODS.as_secs());
                std::process::exit(1);
            });
            making::more(game, folder, &build.to_string_lossy()).map(|()| 0)
        }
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
pub(crate) fn free(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut bytes = 0;
    // SAFETY: a path with its end, and a number to write to; the other two are not asked for.
    let known = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut bytes, std::ptr::null_mut(), std::ptr::null_mut())
    };
    (known != 0).then_some(bytes)
}

pub(crate) fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// What the player knows the disk of `folder` by: its letter, else the folder.
pub(crate) fn drive(folder: &Path) -> String {
    match folder.components().next() {
        Some(std::path::Component::Prefix(letter)) => letter.as_os_str().to_string_lossy().trim_start_matches(r"\\?\").to_owned(),
        _ => folder.display().to_string(),
    }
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
    fn a_part_an_antivirus_program_stopped_is_named_as_such() {
        let of = |code| Err::<(), _>(std::io::Error::from_raw_os_error(code)).context("starting it").map_err(stopped).unwrap_err();
        for code in [225, 226] {
            let said = format!("{:#}", of(code));
            assert!(said.contains("antivirus") && said.contains("SHA-256") && said.contains("starting it") && said.contains(&code.to_string()), "{said}");
        }
        assert!(!format!("{:#}", of(5)).contains("antivirus"));
        assert!(!format!("{:#}", stopped(anyhow::anyhow!("there is no card"))).contains("antivirus"));
    }

    #[test]
    fn a_folder_nobody_may_write_to_is_named_as_such() {
        let of = |code| Err::<(), _>(std::io::Error::from_raw_os_error(code)).context("making it").map_err(not_allowed).unwrap_err();
        let said = format!("{:#}", of(5));
        assert!(said.contains("Program Files") && said.contains(r"C:\Games") && said.contains("making it"), "{said}");
        assert!(!format!("{:#}", of(32)).contains("Program Files"));
    }

    #[test]
    fn a_game_that_is_closing_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;
        let at = Scratch::new("gone");
        let program = at.0.join("darner.exe");
        assert!(gone(&program, Duration::ZERO), "there is none yet");
        std::fs::write(&program, b"MZ").unwrap();
        assert!(gone(&program, Duration::ZERO));
        // Held as Windows holds the file of a program that runs: nobody may write it.
        let held = || std::fs::OpenOptions::new().read(true).share_mode(1).open(&program).unwrap();
        let running = held();
        assert!(!gone(&program, Duration::from_millis(250)));
        drop(running);
        let closing = held();
        let ends = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(closing);
        });
        assert!(gone(&program, Duration::from_secs(20)));
        ends.join().unwrap();
    }

    #[test]
    fn the_native_program_is_told_who_makes_the_raw_forms() {
        assert_eq!(raw_by(Path::new(r"C:\a b\darner.exe"), Path::new(r"D:\g\game.exe"), "0f nvidia-32").as_deref(), Some(r"C:\a b\darner.exe|D:\g\game.exe|0f nvidia-32"));
    }

    #[test]
    fn folders_nobody_set_in_windows_are_marked_as_our_own() {
        let now = [Path::new("D"), Path::new("C")];
        let names = |all: Vec<(&'static str, std::ffi::OsString)>| all.into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(names(folders(now, |_| false)), ["DARNER_DATA_DIR", "DARNER_DATA_DIR_PICKED", "DARNER_CACHE_DIR", "DARNER_CACHE_DIR_PICKED"]);
        assert_eq!(names(folders(now, |name| name == "DARNER_DATA_DIR")), ["DARNER_DATA_DIR", "DARNER_CACHE_DIR", "DARNER_CACHE_DIR_PICKED"]);
    }

    #[test]
    fn the_driver_is_asked_for_memory_only_if_the_player_says_so() {
        assert!(!cvv(None, None) && !cvv(None, Some("off")) && !cvv(None, Some("default")));
        assert!(cvv(None, Some("on")) && cvv(Some("1"), Some("off")) && cvv(Some("what"), Some("On")));
        assert!(!cvv(Some("0"), Some("on")));
    }

    /// Where the menu keeps them, and not where earlier versions did.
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
        // Path tracing has it on with itself.
        std::fs::write(settings.with_file_name("menu_style.ini"), "vipt = 1\n").unwrap();
        assert!(wants("ray_reconstruction = off\nrr_raw = on\n", &[]) && !wants("rr_raw = off\n", &[]));
        std::fs::write(settings.with_file_name("menu_style.ini"), "ray_reconstruction = 1\nrr_raw = 1\n").unwrap();
        assert!(!wants("", &[]) && !wants_raw(None, |_| None));
    }

    #[test]
    fn lines_in_the_menus_file_count_where_the_start_says_nothing() {
        let at = Scratch::new("written");
        let settings = at.0.join("settings.ini");
        std::fs::write(settings.with_file_name("menu_style.ini"), "language = en\nDARNER_SCREENSHOT_DIR = D:\\My folder\nDARNER_CVV = 1\ndarner_x = 2\n").unwrap();
        let line = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        assert_eq!(written(Some(&settings), |name| name == "DARNER_CVV"), [line("DARNER_SCREENSHOT_DIR", "D:\\My folder")]);
        assert_eq!(written(Some(&settings), |_| false).len(), 2);
        assert!(written(None, |_| false).is_empty());
    }

    #[test]
    fn the_workers_are_those_of_the_menu_before_an_earlier_versions() {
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
        // The card was lost: in words, not as a number.
        std::fs::write(&log, "INFO one\nERROR darner_pc::system::ending: host GPU device removed: a present\n").unwrap();
        let why = watch(ends(&(0x887A_0005_u32 as i32).to_string()), Some(&log), &at.0).unwrap_err().to_string();
        assert!(why.contains("Restart the PC") && why.contains("its log: ") && !why.contains("0x887"), "{why}");
        assert_eq!([None, Some(1), Some(0)].map(in_words), [None; 3]);
        // Without that log: the one beside the program, or that there is none.
        let none = at.0.join("none.log");
        // Another program's library is in the way: it is named, ours are not.
        let wrong = || ends(&(0xC000_0139_u32 as i32).to_string());
        let why = watch(wrong(), Some(&none), &at.0).unwrap_err().to_string();
        assert!(why.contains("Visual C++"), "{why}");
        for name in ["darner_native.dll", "winmm.dll", "DXGI.DLL", "notes.txt"] {
            std::fs::write(at.0.join(name), "").unwrap();
        }
        let why = watch(wrong(), Some(&none), &at.0).unwrap_err().to_string();
        assert!(why.contains("not Darner's: DXGI.DLL, winmm.dll. Move them out of "), "{why}");
        let why = watch(ends("1"), Some(&none), &at.0).unwrap_err().to_string();
        assert!(why.contains("it left no log"), "{why}");
        std::fs::create_dir_all(at.0.join("logs")).unwrap();
        std::fs::write(at.0.join(LOG_BESIDE), "WARN one\nERROR darner_pc::start: the game cannot start: the disk is full\n").unwrap();
        let why = watch(ends("1"), Some(&none), &at.0).unwrap_err().to_string();
        assert!(why.starts_with("the game ended while starting: the disk is full (its log: ") && why.contains("native.log"), "{why}");
    }
}
