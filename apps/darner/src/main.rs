//! `darner`: the command-line front end.
//!
//! Every command reads the user's own files and writes only to stdout or to
//! the user's cache directory (outside the repository).

mod agility;
mod bare_start;
mod packed;
mod header;
mod inspect;
mod left_over;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod nvprofile;
mod update;
mod play_log;
mod pipeline_list;
#[cfg(windows)]
mod preload_ui;
mod profile_pick;
mod sdk_offer;
mod shader;
mod shader_prints;
mod title;
mod title_shaders;
mod ziplogs;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};

/// The process's allocator: mimalloc v3 (3.3.2, as the `mimalloc` crate
/// bundles it with its default features), whose per-thread heaps keep the
/// translation workers and the recording threads from queueing on the
/// system heap's locks. It replaces no `malloc`: only what goes through
/// Rust's global allocator comes from mimalloc (ours, and the blocks
/// `XMemAllocDefault` takes with `std::alloc::alloc`), while the title's
/// CRT `malloc`, `XMemVirtualAlloc`, the graphics runtime and the driver
/// keep the system's heaps and `VirtualAlloc`, and no block is freed by an
/// allocator other than its own. Its memory comes from `VirtualAlloc` with
/// no fixed address, only a hint from 2 TiB up that falls back to an
/// address the OS picks when that range is taken, so its blocks normally
/// lie above 2^40 as the system heap's do: the same exposure, not a
/// guarantee. Freed pages are scheduled for decommit once
/// `MIMALLOC_PURGE_DELAY` (1000 ms by default) has passed, and that expiry
/// is checked while the allocator runs or collects, so idle time alone
/// does not promise the memory back.
#[cfg(not(feature = "diagnostics"))]
#[global_allocator]
static HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// In diagnostics builds every block of ours is counted on its way to
/// mimalloc (`darner_gpu` `copystat`'s memory lines). Only this binary's own
/// `diagnostics` feature selects it: other binaries and the tests, and a
/// build that turns on just `darner-gpu/diagnostics` (feature unification
/// included), leave their allocator uncounted and those counters at zero.
#[cfg(feature = "diagnostics")]
#[global_allocator]
static HEAP: darner_gpu::Counting<mimalloc::MiMalloc> = darner_gpu::Counting(mimalloc::MiMalloc);

#[derive(Parser)]
#[command(
    name = "darner",
    version,
    about = "Make a Windows program from an Xbox Series title and start it"
)]
struct Cli {
    /// Display language (e.g. en, cs, de, fr, es, pl, pt-BR, ru, tr, zh-CN, zh-TW, auto).
    #[arg(long, global = true, value_name = "TAG")]
    lang: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Summarise one PE image: headers, sections, imports, TLS, build id.
    Inspect {
        file: PathBuf,
        /// List every imported function.
        #[arg(long)]
        imports: bool,
        /// List every exported function.
        #[arg(long)]
        exports: bool,
    },
    /// List the `dll!export` pairs an import library describes.
    LibExports {
        lib: PathBuf,
        /// List every export, not just per-DLL counts.
        #[arg(long)]
        list: bool,
    },
    /// Find shader containers in files or directories (also inside engine
    /// archives, if uncompressed) and report their layout.
    ShaderInfo {
        paths: Vec<PathBuf>,
        /// Print one line per container found.
        #[arg(long)]
        verbose: bool,
        /// Also list the decoded native instructions (implies --verbose).
        #[arg(long)]
        disasm: bool,
    },
    /// Start the game: the Windows program made from the game's own files.
    Run {
        exe: PathBuf,
        /// (As before; the game starts with and without it.)
        #[arg(long, hide = true)]
        execute: bool,
        /// The console model the title sees (device type, memory). Without
        /// it, the one chosen in the settings menu, else Series X.
        #[arg(long, value_enum)]
        console: Option<Console>,
        // (What earlier versions took, for the shortcuts that still give it.)
        #[arg(long, hide = true)]
        unimplemented: Option<String>,
        #[arg(long, hide = true)]
        strict: bool,
        #[arg(long, hide = true)]
        stream_budget: Option<String>,
        #[arg(long, hide = true)]
        card_budget: Option<String>,
        #[arg(last = true, hide = true)]
        title_args: Vec<String>,
    },
    /// Show the paths the environment gives (`DARNER_GAME_DIR`,
    /// `DARNER_CACHE_DIR`, `DARNER_DATA_DIR`) and check them.
    Config,
    /// Count the shader containers in your own game files, without starting the game, and
    /// optionally how many of the programs other files name are among them.
    #[command(hide = true)]
    TitleShaders {
        /// The game folder (default: `DARNER_GAME_DIR`, then the current folder).
        game: Option<PathBuf>,
        /// A `created-shaders.bin`, `created-pipelines.bin`, `render.pipelines` or `render.pack`.
        #[arg(long)]
        against: Vec<PathBuf>,
        /// Print the hashes that are missing.
        #[arg(long)]
        missing: bool,
        #[arg(long)]
        jobs: Option<std::num::NonZeroUsize>,
    },
    /// What the converter makes of every collected shader, a hash each, and which come out changed
    /// (docs/kept-shaders.md).
    #[command(hide = true)]
    ShaderPrints {
        /// `created-shaders.bin` of a pipelines folder.
        store: PathBuf,
        out: PathBuf,
        /// The prints made before the change.
        #[arg(long)]
        against: Option<PathBuf>,
        /// Settle the numbers of kept translations in this folder (`crates/darner-shader/kept`).
        #[arg(long)]
        kept: Option<PathBuf>,
        #[arg(long)]
        jobs: Option<std::num::NonZeroUsize>,
    },
    /// Make the native port's `render.pipelines` from what the engine created in earlier runs on this PC and the player's own copy of the game.
    #[command(hide = true)]
    PipelineList {
        out: PathBuf,
        /// A list of created pipelines (default: those in this PC's pipelines folder).
        #[arg(long)]
        from: Vec<PathBuf>,
        /// The title's executable (default: beside darner.exe, else in `DARNER_GAME_DIR`).
        #[arg(long)]
        game: Option<PathBuf>,
        /// A ready list: say how many of its entries match, differ and are missing.
        #[arg(long)]
        against: Option<PathBuf>,
        /// Make the list a build carries (`DARNER_NATIVE_LIST`) from those named with `--from`, and nothing else.
        #[arg(long, requires = "from")]
        carry: bool,
    },
    /// Bundle the latest logs and settings into a ZIP. Review it for personal information before sharing.
    ZipLogs,
    /// Show the choice of who plays for the profiles of a data folder (`<data>\<title id>`),
    /// without starting a game: prints the profile chosen. For trying the screen.
    #[command(hide = true)]
    Profiles { data: PathBuf },
    /// Delete the shaders and pipelines that earlier versions of Darner made and this one does not use.
    ClearShaders {
        /// The title's executable (its settings may name the pipelines' folder).
        exe: Option<PathBuf>,
    },
    /// Fetch NVIDIA's DLSS, DLSS frame generation and Streamline files from NVIDIA's GitHub
    /// (about 120 MB, signatures checked) to where darner looks for them
    /// (`<Darner folder>\nvidia-sdk`).
    GetDlss,
    /// Fetch AMD's FSR upscaling and frame generation files from AMD's GitHub (about 85 MB,
    /// checked against the tested copies) to where darner looks for them
    /// (`<Darner folder>\amd-fidelityfx`).
    GetFsr,
    /// Fetch Intel's XeSS frame generation files from Intel's GitHub (checked against the
    /// tested copies) to where darner looks for them (`<Darner folder>\intel-xess`).
    GetXess,
    /// Put the latest release's darner.exe in the place of this one (the launcher's button):
    /// downloaded from git.gtahub.st and checked against the SHA-256 the release names.
    Update,
    /// Open the window that shows which of NVIDIA's, AMD's and Intel's files are there and
    /// fetches the others (the first start of the game shows it by itself).
    #[cfg(windows)]
    Setup,
    /// Inspect or set NVIDIA's shader heap (driver setting `0x001ABC0F`) to
    /// 1024 or 2048 MiB to prevent `0x887A0005` Device Lost crashes.
    #[cfg(windows)]
    NvProfile {
        /// Set the shader heap to 512, 768, 1024 or 2048 MiB (requires Administrator).
        #[arg(long, value_name = "MB")]
        mb: Option<u32>,
        /// Remove the "Darner (shader heap)" profile (requires Administrator).
        #[arg(long, conflicts_with_all = ["mb", "exes"])]
        remove: bool,
        /// Extra executables, by name or full path. --mb sets the heap for the name, and in the profile a full path has of its own.
        #[arg(long = "exe", value_name = "EXE")]
        exes: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum Console {
    SeriesX,
    SeriesS,
}

#[cfg(any(windows, test))]
impl Console {
    /// As `--console` and `DARNER_CONSOLE` name it.
    fn name(self) -> &'static str {
        match self {
            Console::SeriesX => "series-x",
            Console::SeriesS => "series-s",
        }
    }
}

#[cfg(darner_profile_train)]
fn training_snapshot() -> Result<()> {
    unsafe extern "C" {
        fn __llvm_profile_dump() -> i32;
    }
    // SAFETY: compiler-rt supplies this function in profile-generate builds.
    anyhow::ensure!(unsafe { __llvm_profile_dump() } == 0, "LLVM profile write failed");
    Ok(())
}

#[cfg(windows)]
mod embedded_dlss;
mod game_pick;

fn main() -> Result<()> {
    #[cfg(darner_profile_train)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--profile-self-test")) {
        return training_snapshot();
    }
    // (What the native start has done in processes of their own.)
    #[cfg(windows)]
    if let Some(code) = native::helper() {
        std::process::exit(code);
    }
    // Started with nothing after its name (a double click): the game (`bare_start`).
    let given: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let bare = starts_bare(&given);
    let args = if bare {
        match bare_start::play_args(&given[0]) {
            Ok(args) => args,
            Err(text) => {
                bare_start::say_and_hold(&text);
                std::process::exit(1);
            }
        }
    } else {
        given
    };
    let result = start(args);
    if let Err(e) = &result
        && (bare || e.is::<NotStarted>())
    {
        bare_start::say_and_hold(&format!("{e:#}"));
        // (The play log gets what is said a moment after the console.)
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::process::exit(1);
    }
    #[cfg(windows)]
    play_log::finish();
    result
}

/// Whether `given` (the program's name first) is a start with nothing to do but play: nothing
/// after the name, or only the old builds' `--preload` (kept in Steam shortcuts' launch
/// options, it otherwise stopped the start with "unexpected argument").
fn starts_bare(given: &[std::ffi::OsString]) -> bool {
    match given {
        [_] => true,
        [_, only] => only == "--preload",
        _ => false,
    }
}

/// What a command line plays.
#[derive(Debug, PartialEq)]
struct Played {
    game: PathBuf,
    console: Option<Console>,
    /// What it says that this version has no use for: what earlier ones took for the console's program.
    unknown: Vec<&'static str>,
}

impl Command {
    /// The game this command plays (`run <game>`, what a double click becomes, and what shortcuts and scripts give).
    fn plays(&self) -> Option<Played> {
        let Command::Run { exe, console, unimplemented, strict, stream_budget, card_budget, title_args, execute: _ } = self else { return None };
        let given = [
            (unimplemented.is_some(), "--unimplemented"),
            (*strict, "--strict"),
            (stream_budget.is_some(), "--stream-budget"),
            (card_budget.is_some(), "--card-budget"),
            (!title_args.is_empty(), "arguments for the game"),
        ];
        Some(Played { game: exe.clone(), console: *console, unknown: given.into_iter().filter_map(|(given, name)| given.then_some(name)).collect() })
    }
}

/// The program's work for the command line `args` (the program's name first).
fn start(args: Vec<std::ffi::OsString>) -> Result<()> {
    // The folders picked in F1 (Tools) into the environment, and their files moved the first
    // start after a pick (`darner_core::folders`), before anything reads them or starts a thread.
    // Not for help, nor for F1's log zip, which runs beside the game and must move nothing.
    let asks_help = args.iter().skip(1).any(|a| matches!(a.to_str(), Some("-h" | "--help" | "-V" | "--version" | "help" | "zip-logs")));
    // SAFETY: no other thread yet.
    let folder_lines = if asks_help { Vec::new() } else { unsafe { darner_core::folders::apply() } };
    let cli = Cli::parse_from(args);
    let played = cli.command.plays();
    // A game run's console output also goes to logs\darner-play-*.log (SAFETY: no other thread yet).
    let play_log = played.is_some().then(|| unsafe { play_log::start() });
    if let Some(lang) = &cli.lang {
        // SAFETY: as above. (The game's program reads it there.)
        unsafe { std::env::set_var(darner_core::i18n::LANGUAGE, lang) };
    }
    darner_core::logging::init();
    #[cfg(windows)]
    if matches!(play_log, Some(Ok(_))) {
        play_log::say_where_it_crashes();
    }
    match &play_log {
        Some(Ok(log)) => println!("log            {}", log.display()),
        Some(Err(why)) => println!("log            no play log: {why}"),
        None => {}
    }
    for line in &folder_lines {
        println!("folders        {line}");
    }
    darner_core::i18n::initialize(cli.lang.as_deref());
    if let Some(played) = played {
        return play(&played, play_log.and_then(Result::ok).as_deref());
    }
    match cli.command {
        Command::Run { .. } => unreachable!("it plays"),
        Command::Inspect {
            file,
            imports,
            exports,
        } => inspect::run(&file, imports, exports),
        Command::LibExports { lib, list } => inspect::lib_exports(&lib, list),
        Command::ShaderInfo {
            paths,
            verbose,
            disasm,
        } => shader::run(paths, verbose || disasm, disasm),
        Command::Config => show_config(),
        Command::ShaderPrints { store, out, against, kept, jobs } => {
            shader_prints::run(&store, &out, against.as_deref(), kept, jobs.map(std::num::NonZeroUsize::get))
        }
        Command::PipelineList { out, from, game, against, carry } => pipeline_list::run(&out, from, game, against.as_deref(), carry),
        Command::TitleShaders { game, against, missing, jobs } => {
            title_shaders::run(game, &against, missing, jobs.map(std::num::NonZeroUsize::get))
        }
        Command::ZipLogs => ziplogs::run(),
        Command::Profiles { data } => profile_pick::preview(&data),
        Command::ClearShaders { exe } => left_over::clear_shaders(exe.as_deref()),
        Command::GetDlss => sdk_offer::get_dlss(),
        Command::GetFsr => sdk_offer::get_fsr(),
        Command::GetXess => sdk_offer::get_xess(),
        Command::Update => update::run(),
        #[cfg(windows)]
        Command::Setup => sdk_offer::setup(),
        #[cfg(windows)]
        Command::NvProfile { mb, remove, exes } => {
            if remove {
                nvprofile::remove()
            } else if let Some(mb) = mb {
                nvprofile::install(mb, &exes)
            } else {
                nvprofile::status(&exes)
            }
        }
    }
}

/// Starts the game. `Err`: it did not, in words for the player, with where the log is.
fn play(played: &Played, log: Option<&std::path::Path>) -> Result<()> {
    // The log's first lines: which darner this is and what it runs on.
    header::print(&run_options(played));
    #[cfg(windows)]
    let came = {
        if let Err(error) = embedded_dlss::install() {
            eprintln!("Embedded NVIDIA runtime setup failed: {error}");
        }
        native::start(&played.game, played.console, log)
    };
    #[cfg(not(windows))]
    let came: Result<()> = Err(anyhow::anyhow!("the game is a Windows program: start darner.exe through Wine or Proton"));
    came.map_err(|why| NotStarted(not_started(&format!("{why:#}"), log)).into())
}

/// The game did not start: what the player is told, in a window that stays until it is read, however the start was asked for.
#[derive(Debug)]
struct NotStarted(String);

impl std::fmt::Display for NotStarted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotStarted {}

/// Its words.
fn not_started(why: &str, log: Option<&std::path::Path>) -> String {
    let mut text = darner_core::i18n::format("start.cannot", &[&why]);
    if let Some(log) = log {
        text += "\n";
        text += &darner_core::i18n::format("start.cannot_log", &[&log.display()]);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{describe_game_dir, Cli};
    use clap::Parser;

    #[cfg(windows)]
    #[test]
    fn nv_profile_remove_rejects_install_and_executable_arguments() {
        for args in [["--mb", "1024"], ["--exe", "other.exe"]] {
            let parsed = Cli::try_parse_from(["darner", "nv-profile", "--remove", args[0], args[1]]);
            assert_eq!(
                parsed.err().unwrap().kind(),
                clap::error::ErrorKind::ArgumentConflict
            );
        }
        assert!(Cli::try_parse_from(["darner", "nv-profile", "--remove"]).is_ok());
        assert!(
            Cli::try_parse_from(["darner", "nv-profile", "--mb", "1024", "--exe", "other.exe"])
                .is_ok()
        );
    }

    #[test]
    fn config_distinguishes_a_game_file_from_its_directory() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(describe_game_dir(Some(dir)), dir.display().to_string());
        assert!(describe_game_dir(Some(&dir.join("Cargo.toml"))).contains("expected a directory"));
    }
}

/// `darner run`'s options in words, for the log's `launch` line, without the title's path.
fn run_options(played: &Played) -> String {
    let mut options = vec![match played.console {
        Some(console) => format!("--console {}", console.name()),
        None => "no --console (the settings menu's choice, else Series X)".to_owned(),
    }];
    if !played.unknown.is_empty() {
        options.push(format!("(no use for {} any more)", played.unknown.join(", ")));
    }
    options.join(" ")
}

#[cfg(test)]
#[test]
fn run_options_are_said_without_the_titles_path() {
    let of = |console, unknown| run_options(&Played { game: "game.exe".into(), console, unknown });
    assert_eq!(of(Some(Console::SeriesS), vec![]), "--console series-s");
    assert_eq!(of(None, vec!["--strict", "--card-budget"]), "no --console (the settings menu's choice, else Series X) (no use for --strict, --card-budget any more)");
}

fn describe_game_dir(path: Option<&std::path::Path>) -> String {
    match path {
        Some(p) if p.is_dir() => p.display().to_string(),
        Some(p) if p.is_file() => format!("{}  (expected a directory, got a file)", p.display()),
        Some(p) => format!("{}  (does not exist)", p.display()),
        None => "(not set)".to_owned(),
    }
}

fn show_config() -> Result<()> {
    let cfg = darner_core::Config::load()?;
    let game = describe_game_dir(cfg.game_dir.as_deref());
    let tag = darner_core::i18n::language();
    let lang_name = darner_core::i18n::language_name(tag).unwrap_or(tag);
    println!("language    : {tag} ({lang_name})");
    println!("game_dir    : {game}");
    println!("cache_dir   : {}", cfg.cache_dir.display());
    println!("data_dir    : {}", cfg.data_dir.display());
    for p in cfg.game_dir.iter().chain([&cfg.cache_dir, &cfg.data_dir]) {
        if let Err(e) = darner_core::ensure_outside_repo(p) {
            println!("POLICY VIOLATION: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn a_shortcut_with_the_game_s_path_plays_as_a_double_click_does() {
    let of = |a: &[&str]| Cli::try_parse_from(a).ok()?.command.plays();
    let on = |console, unknown| Some(Played { game: r"D:\Games\game.exe".into(), console, unknown });
    // (What `bare_start::play_args` makes of a double click, too.)
    assert_eq!(of(&["darner", "run", r"D:\Games\game.exe", "--execute"]), on(None, vec![]));
    assert_eq!(of(&["darner", "run", "--execute", r"D:\Games\game.exe"]), on(None, vec![]));
    assert_eq!(of(&["darner", "run", r"D:\Games\game.exe"]), on(None, vec![]));
    // The scripts that say which console it is, and a language.
    assert_eq!(of(&["darner", "run", r"D:\Games\game.exe", "--console", "series-s", "--execute"]), on(Some(Console::SeriesS), vec![]));
    assert_eq!(of(&["darner", "run", "--execute", "--console=series-x", r"D:\Games\game.exe"]), on(Some(Console::SeriesX), vec![]));
    assert_eq!(of(&["darner", "--lang", "de", "run", r"D:\Games\game.exe", "--execute"]), on(None, vec![]));
    // What earlier versions took stops nobody's shortcut.
    assert_eq!(of(&["darner", "run", r"D:\Games\game.exe", "--execute", "--strict", "--unimplemented", "zero"]), on(None, vec!["--unimplemented", "--strict"]));
    assert_eq!(of(&["darner", "run", r"D:\Games\game.exe", "--stream-budget", "9", "--card-budget", "6144"]), on(None, vec!["--stream-budget", "--card-budget"]));
    assert_eq!(of(&["darner", "run", r"D:\Games\game.exe", "--execute", "--", "-x"]), on(None, vec!["arguments for the game"]));
    // These do not play.
    assert_eq!(of(&["darner", "clear-shaders", "game.exe"]), None);
    assert_eq!(of(&["darner", "run", "--execute", "--help"]), None);
    assert_eq!(of(&["darner"]), None);
}

#[cfg(test)]
#[test]
fn a_double_click_and_an_old_steam_shortcut_play() {
    let os = |a: &[&str]| a.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
    assert!(starts_bare(&os(&["darner"])), "a double click");
    assert!(starts_bare(&os(&["darner", "--preload"])), "an old Steam shortcut");
    assert!(!starts_bare(&os(&["darner", "config"])), "a command");
    assert!(!starts_bare(&os(&["darner", "--preload", "x"])));
}

#[cfg(test)]
#[test]
fn a_game_that_does_not_start_says_why_and_where_the_log_is() {
    let text = not_started("this card lacks mesh shaders", Some(std::path::Path::new("logs/play.log")));
    assert!(text.contains("this card lacks mesh shaders") && text.contains("logs/play.log") && text.lines().count() == 2, "{text}");
    assert_eq!(not_started("x", None).lines().count(), 1);
}

/// Paths given on the command line, or the game directory (`DARNER_GAME_DIR`).
pub(crate) fn default_paths(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    use anyhow::Context;

    let paths = if paths.is_empty() {
        vec![darner_core::Config::load()?.game_dir.context("no paths given and DARNER_GAME_DIR is not set")?]
    } else {
        paths
    };
    for root in &paths {
        std::fs::metadata(root).with_context(|| format!("opening scan root {}", root.display()))?;
    }
    Ok(paths)
}

#[cfg(test)]
#[test]
fn scans_report_a_missing_root_even_when_another_exists() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let missing = file.join("missing");
    assert!(default_paths(vec![file.clone()]).is_ok());
    let err = default_paths(vec![file, missing.clone()]).unwrap_err();
    assert!(err.to_string().contains(&*missing.to_string_lossy()));
}
