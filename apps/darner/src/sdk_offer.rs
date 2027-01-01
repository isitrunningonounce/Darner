//! Darner's start-up offer of NVIDIA's, AMD's and Intel's files, and `darner get-dlss` /
//! `darner get-fsr` / `darner get-xess` (Intel's only where XeSS is picked).
//!
//! NVIDIA's DLSS, DLSS frame generation and Streamline files, and AMD's FSR files, are theirs
//! and not part of this program. At a start of the game (`darner run ... --execute`, which the
//! double-click start is) where they would be used and are not found, the player is asked once,
//! on native Windows in a window that also shows the downloads (`window.rs`), else in the console, whether to fetch them from NVIDIA's and AMD's own GitHub ([Y/n]). A "no" is
//! kept as a `declined` file in the download folder, and the start then only says they are
//! missing; so does a start with no console to ask in (a launcher reading the output). A
//! "yes" runs the fetcher, with its checks: Authenticode signatures by NVIDIA for NVIDIA's
//! files, the SHA-256 of the tested copies for AMD's. The folders are
//! `<Darner folder>\nvidia-sdk\Streamline\bin\x64` and `<Darner folder>\amd-fidelityfx`
//! (`darner_gpu::fetched`), where the layer's lookups find them on that same start and later
//! ones: the DLSS model folder, Streamline's folder and AMD's runtime.
//!
//! A pick of DLSS or FSR made in the settings (or by its variable) asks again after a "no"
//! given without that pick (Darner #514: players who said no and later picked DLSS never got
//! it), but not after a "no" given with it.
//!
//! The fetchers are `apps/darner/scripts/get-nvidia-sdks.ps1` and `get-amd-fsr.ps1`, built in
//! and run by Windows PowerShell on native Windows. Under Wine, the Rust fetcher
//! uses pinned SHA-256 digests and does not start PowerShell.

mod portable_fetch;
#[cfg(windows)]
mod window;

#[cfg(windows)]
pub(crate) use window::setup;

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use darner_core::i18n::{format as tr_format, text as tr};
use darner_gpu::fetched;

/// `scripts\get-nvidia-sdks.ps1`.
const FETCH_NVIDIA: &str = include_str!("../scripts/get-nvidia-sdks.ps1");
/// `scripts\get-amd-fsr.ps1`.
const FETCH_AMD: &str = include_str!("../scripts/get-amd-fsr.ps1");
/// `scripts\get-intel-xess.ps1`.
const FETCH_INTEL: &str = include_str!("../scripts/get-intel-xess.ps1");

/// The marker a "no" leaves in the download folder.
const DECLINED: &str = "declined";
/// Its line that says the "no" was given with DLSS or FSR picked.
const DECLINED_PICKED: &str = "picked";

/// What an option asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    /// Not set, `default`, or a value that is no choice: the layer's default.
    Default,
    Off,
    Dlss,
    Fsr,
    /// Intel XeSS, a frame generator only.
    Xess,
    /// DittoSR, MVFG: neither NVIDIA's nor AMD's files.
    Other,
}

/// The upscaler option (`upscaler`, `DARNER_UPSCALER`), by its text or its number.
fn upscaler_pick(value: Option<&str>) -> Pick {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("off" | "0") => Pick::Off,
        Some("dlss" | "1") => Pick::Dlss,
        Some("fsr" | "2") => Pick::Fsr,
        Some("dittosr" | "3") => Pick::Other,
        Some("xess" | "4") => Pick::Xess,
        _ => Pick::Default,
    }
}

/// The frame generator option (`frame_generator`, `DARNER_FRAME_GENERATOR`).
fn generator_pick(value: Option<&str>) -> Pick {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("dlss" | "1") => Pick::Dlss,
        Some("fsr" | "2") => Pick::Fsr,
        Some("mvfg" | "3" | "ditto" | "4") => Pick::Other,
        Some("xess" | "5") => Pick::Xess,
        _ => Pick::Default,
    }
}

/// Whether the frame generation option (`frame_generation`, `DARNER_FRAME_GENERATION`) is on
/// at the start: `2x` to `6x`, or the variable's 1 to 6. Off by default.
fn generation_on(value: Option<&str>) -> bool {
    let v = value.map(|v| v.trim().to_ascii_lowercase()).unwrap_or_default();
    matches!(v.as_str(), "1" | "2" | "3" | "4" | "5" | "6" | "2x" | "3x" | "4x" | "5x" | "6x")
}

/// What a start would use, from its options and the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Plan {
    /// DLSS (upscaling, frame generation or Streamline) would run: NVIDIA's files are wanted.
    dlss: bool,
    /// ... and DLSS frame generation's model is wanted too.
    dlssg: bool,
    /// ... and Streamline is wanted (`DARNER_FG_BACKEND=streamline`).
    streamline: bool,
    /// DLSS was picked, not taken by default.
    dlss_picked: bool,
    /// AMD FSR (upscaling or frame generation) would run.
    fsr: bool,
    /// FSR was picked, not taken by default.
    fsr_picked: bool,
    /// XeSS was picked as the frame generator, and frame generation is on.
    xess: bool,
    /// XeSS was picked as the upscaler.
    xess_upscaler: bool,
}

/// [`Plan`] of the options and the card's RTX generation (20, 30, 40, 50; `None`: no RTX
/// card, so no DLSS). As the layer takes its defaults: the upscaler is DLSS where it runs,
/// else FSR (`darner_gpu::dlss`); the frame generator is DLSS where it generates (RTX 40 and
/// later), else FSR (`darner_gpu::dlssfg`). On an RTX 40 or later card DLSS frame generation's
/// model is wanted with DLSS even while frame generation is off: the menu turns it on at any
/// time, and without the model in the model folder NGX takes the driver's older one.
fn plan(upscaler: Pick, generation: bool, generator: Pick, streamline: bool, rtx: Option<u32>) -> Plan {
    let rtx_card = rtx.is_some();
    let fg_card = rtx.is_some_and(|g| g >= 40);
    let dlss_up = rtx_card && matches!(upscaler, Pick::Dlss | Pick::Default);
    let dlss_fg = rtx_card && generation && (generator == Pick::Dlss || generator == Pick::Default && fg_card);
    let streamline = rtx_card && streamline;
    let fsr_up = upscaler == Pick::Fsr || upscaler == Pick::Default && !rtx_card;
    let fsr_fg = generation && (generator == Pick::Fsr || generator == Pick::Default && !fg_card);
    Plan {
        dlss: dlss_up || dlss_fg || streamline,
        dlssg: dlss_fg || streamline || dlss_up && fg_card,
        streamline,
        dlss_picked: rtx_card && (upscaler == Pick::Dlss || generation && generator == Pick::Dlss || streamline),
        fsr: fsr_up || fsr_fg,
        fsr_picked: upscaler == Pick::Fsr || generation && generator == Pick::Fsr,
        xess: generation && generator == Pick::Xess,
        xess_upscaler: upscaler == Pick::Xess,
    }
}

/// Whether NVIDIA's files are missing: the model folder (`darner_gpu::dlss::model_folder`)
/// lacks DLSS's model, or frame generation's where `dlssg` wants it; or Streamline, where
/// wanted, is not found (`streamline_found`); or Ray Reconstruction's where `rr` wants it.
fn nvidia_missing(model: Option<&Path>, dlssg: bool, streamline_found: bool, rr: bool) -> bool {
    let has = |m: &Path, f: &str| m.join(f).is_file();
    let model_ok = model.is_some_and(|m| {
        has(m, fetched::DLSS_MODEL) && (!dlssg || has(m, fetched::DLSSG_MODEL)) && (!rr || has(m, fetched::DLSSD_MODEL))
    });
    !model_ok || !streamline_found
}

/// Whether AMD's files are missing: AMD's folder (`darner_gpu::ffx::amd_folder`) is not
/// there, or lacks one of the loader and its two effect libraries.
fn amd_missing(folder: Option<&Path>) -> bool {
    !folder.is_some_and(|f| fetched::AMD_FILES.iter().all(|n| f.join(n).is_file()))
}

/// Whether Intel's `files` are in one of the places the game looks in (`darner-pc`'s `render/fsr_files.rs`).
fn has_intels(files: &[&str]) -> bool {
    let named = std::env::var_os("DARNER_XESS_PATH").filter(|v| !v.is_empty()).map(PathBuf::from);
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from));
    let beside = beside.into_iter().flat_map(|here| [here.join("native").join("xess"), here.join("xess")]);
    let fetched = darner_core::folders::home().map(|home| fetched::intel_home_in(&home));
    named.into_iter().chain(beside).chain(fetched).any(|folder| files.iter().all(|file| folder.join(file).is_file()))
}

/// Whether to ask: never asked (no `declined` file), or DLSS or FSR is `picked` now and the
/// "no" was not given with a pick.
fn should_ask(declined: Option<&str>, picked: bool) -> bool {
    match declined {
        None => true,
        Some(text) => picked && !text.lines().any(|l| l.trim() == DECLINED_PICKED),
    }
}

/// The `declined` file's text for a "no", given with DLSS or FSR `picked` or not.
fn declined_text(command: &str, picked: bool) -> String {
    let mut text = format!("asked once; `darner {command}` fetches them\r\n");
    if picked {
        text.push_str(DECLINED_PICKED);
        text.push_str("\r\n");
    }
    text
}

/// A typed answer that is a "no": it starts with `n` (`n`, `no`, `nein`, `non`, `nie`, ...).
/// Anything else, an empty line too, is a "yes", as Darner's [Y/n].
fn says_no(answer: &str) -> bool {
    answer.trim().to_ascii_lowercase().starts_with('n')
}

/// Whether the player can be asked here: what they type comes from a console, and what we
/// print goes straight to one (Darner's `can_ask`: a launcher reading our output line by line
/// shows a question that ends without a new line only when something else ends the line).
fn can_ask() -> bool {
    darner_core::console::can_ask()
}

/// The downloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Nvidia,
    Amd,
    Intel,
    /// SDL3, which reads more kinds of pads. Only the window has it: no start needs it.
    Sdl,
}

impl Kind {
    /// The fetch's folder (the script's `-To`) under the Darner folder `home`.
    fn folder(self, home: &Path) -> PathBuf {
        match self {
            Kind::Nvidia => fetched::nvidia_home_in(home),
            Kind::Amd => fetched::amd_home_in(home),
            Kind::Intel => fetched::intel_home_in(home),
            Kind::Sdl => home.join("sdl3"),
        }
    }

    /// The key of one of its texts: `missing` or `skipped`.
    fn text(self, what: &str) -> &'static str {
        match (self, what) {
            (Kind::Nvidia, "missing") => "play.dlss.missing",
            (Kind::Nvidia, _) => "play.dlss.skipped",
            (Kind::Amd, "missing") => "play.fsr.missing",
            (Kind::Amd, _) => "play.fsr.skipped",
            (Kind::Intel, "missing") => "play.xess.missing",
            (Kind::Intel, _) => "play.xess.skipped",
            (Kind::Sdl, _) => "setup.skip",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Kind::Nvidia => "get-dlss",
            Kind::Amd => "get-fsr",
            Kind::Intel => "get-xess",
            Kind::Sdl => "setup",
        }
    }
}

/// Windows' own folder of programs.
fn system32() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32")
}

/// Windows PowerShell where Windows has it. (By its name alone it is found through `PATH` only, and on some PCs that no longer names its folder.)
/// `None`: this PC has none there.
fn powershell_in(system32: &Path) -> Option<PathBuf> {
    Some(system32.join(r"WindowsPowerShell\v1.0\powershell.exe")).filter(|exe| exe.is_file())
}

/// `path` with `system32` in it: the fetchers call Windows' curl by its name.
fn path_with(path: Option<&std::ffi::OsStr>, system32: &Path) -> std::ffi::OsString {
    let mut all: Vec<PathBuf> = path.map(|p| std::env::split_paths(p).collect()).unwrap_or_default();
    all.push(system32.to_owned());
    std::env::join_paths(all).unwrap_or_else(|_| system32.into())
}

/// Windows PowerShell (`exe`) running a fetcher `script` into `to`. Without the caller's
/// `PSModulePath`: started from PowerShell 7, it names 7's modules first, Windows PowerShell
/// then loads 7's Microsoft.PowerShell.Utility, which it cannot use, and `Get-FileHash` and
/// `Get-AuthenticodeSignature` are missing. Windows PowerShell rebuilds its own path when the
/// variable is not set.
fn run_fetcher(exe: &Path, script: &Path, to: &Path) -> std::io::Result<std::process::ExitStatus> {
    std::process::Command::new(exe)
        .env_remove("PSModulePath")
        .env("PATH", path_with(std::env::var_os("PATH").as_deref(), &system32()))
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .arg("-To")
        .arg(to)
        .status()
}

/// Detect Wine without relying on launcher variables (also works outside Steam).
fn on_wine() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    // SAFETY: ntdll is a loaded module; only look up the export, do not call it.
    unsafe {
        let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
        !ntdll.is_null() && GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
    }
}

/// Runs the fetcher of `kind` into `to`; Ok: the folder of the DLLs, every file there.
fn fetch(kind: Kind, to: &Path) -> Result<PathBuf> {
    // (A Windows without its PowerShell gets them as Wine does: the same files, each held against what it has to be.)
    let powershell = powershell_in(&system32()).filter(|_| !on_wine() && kind != Kind::Sdl);
    let Some(powershell) = powershell else {
        let bin = portable_fetch::fetch(kind, to)?;
        let ready = match kind {
            Kind::Nvidia => fetched::fetched_nvidia(&bin),
            Kind::Amd => fetched::fetched_amd(&bin),
            Kind::Intel => fetched::fetched_intel(&bin),
            Kind::Sdl => bin.join("SDL3.dll").is_file(),
        };
        anyhow::ensure!(ready, "SDK installation did not contain every required file");
        return Ok(bin);
    };
    std::fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
    let (name, text) = match kind {
        Kind::Nvidia => ("get-nvidia-sdks.ps1", FETCH_NVIDIA),
        Kind::Amd => ("get-amd-fsr.ps1", FETCH_AMD),
        Kind::Intel => ("get-intel-xess.ps1", FETCH_INTEL),
        Kind::Sdl => anyhow::bail!("fetched above"),
    };
    let script = to.join(name);
    std::fs::write(&script, text).with_context(|| format!("writing {}", script.display()))?;
    let status = run_fetcher(&powershell, &script, to).context("starting Windows PowerShell");
    let _ = std::fs::remove_file(&script);
    let status = status?;
    let (bin, done, whose) = match kind {
        Kind::Nvidia => {
            let bin = fetched::nvidia_bin(to);
            let done = fetched::fetched_nvidia(&bin);
            (bin, done, "NVIDIA's")
        }
        Kind::Amd => (to.to_path_buf(), fetched::fetched_amd(to), "AMD's"),
        Kind::Intel => (to.to_path_buf(), fetched::fetched_intel(to), "Intel's"),
        Kind::Sdl => anyhow::bail!("fetched above"),
    };
    anyhow::ensure!(status.success() && done, "{whose} files did not arrive (see above); the game runs without them");
    Ok(bin)
}

/// Fetches `kind` into the Darner folder, says where, and forgets an earlier "no".
fn get(kind: Kind) -> Result<()> {
    let home = darner_core::folders::home().context("no %LOCALAPPDATA% (or DARNER_HOME) to keep the files in")?;
    let to = kind.folder(&home);
    let _ = std::fs::remove_file(to.join(DECLINED));
    let bin = fetch(kind, &to).inspect_err(|_| println!("{}", by_hand(kind, &to)))?;
    say_ready(kind, &bin);
    Ok(())
}

/// What a player can do whose PC does not reach the server the files come from (some countries' networks do not).
fn by_hand(kind: Kind, to: &Path) -> String {
    let (files, folder) = match kind {
        Kind::Nvidia => (&fetched::NVIDIA_FILES[..], fetched::nvidia_bin(to)),
        Kind::Amd => (&fetched::AMD_FILES[..], to.to_path_buf()),
        Kind::Intel => (&fetched::INTEL_FILES[..], to.to_path_buf()),
        Kind::Sdl => (&["SDL3.dll"][..], to.to_path_buf()),
    };
    tr_format("play.fetch.by_hand", &[&files.join(", "), &folder.display()])
}

fn say_ready(kind: Kind, bin: &Path) {
    println!("{}", ready_text(kind, bin));
}

fn ready_text(kind: Kind, bin: &Path) -> String {
    let key = match kind {
        Kind::Nvidia => "play.dlss.ready",
        Kind::Amd => "play.fsr.ready",
        Kind::Intel => "play.xess.ready",
        Kind::Sdl => "play.sdl.ready",
    };
    tr_format(key, &[&bin.display()])
}

/// `darner get-dlss`.
pub(crate) fn get_dlss() -> Result<()> {
    get(Kind::Nvidia)
}

/// `darner get-fsr`.
pub(crate) fn get_fsr() -> Result<()> {
    get(Kind::Amd)
}

/// `darner get-xess`.
pub(crate) fn get_xess() -> Result<()> {
    get(Kind::Intel)
}

/// Where the start-up offer asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AskIn {
    /// The console window: the question, answered on its line.
    Console,
    /// A Yes/No box. Under Wine (Proton) a Steam shortcut starts darner with no console to ask
    /// in, and Steam drops arguments such as `get-dlss` after `%command%` in a non-Steam
    /// shortcut, so a player there had no way to fetch the files.
    Box,
}

/// Where to ask, with a console to ask in or not, under Wine or not. `None`: nowhere (a
/// launcher on Windows reads the output and says what is missing itself).
fn ask_in(console: bool, wine: bool) -> Option<AskIn> {
    match (console, wine) {
        (true, _) => Some(AskIn::Console),
        (false, true) => Some(AskIn::Box),
        (false, false) => None,
    }
}

/// The console's question without its `[Y/n]`, for the box's Yes and No buttons.
fn box_question(question: &str) -> &str {
    let question = question.trim_end();
    question.strip_suffix("[Y/n]").unwrap_or(question).trim_end()
}

/// Shows `text` in a box titled Darner with `flags`; the button pressed.
#[cfg(windows)]
fn message_box(text: &str, flags: u32) -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("Darner"));
    // SAFETY: both strings end with a nul and live through the call; no owner window.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), flags | MB_TOPMOST | MB_SETFOREGROUND) }
}

/// A failed dialog supplies no answer and must not be recorded as a choice.
#[cfg(windows)]
fn box_answer(result: i32) -> Option<bool> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IDNO, IDYES};
    match result {
        IDYES => Some(true),
        IDNO => Some(false),
        _ => None,
    }
}

/// Asks `lines` and the question in a Yes/No box.
#[cfg(windows)]
fn ask_in_box(lines: &[String]) -> Option<bool> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONQUESTION, MB_YESNO};
    let text = format!("{}\n\n{}", lines.join("\n"), box_question(tr("play.download_multiple")));
    box_answer(message_box(&text, MB_YESNO | MB_ICONQUESTION))
}

/// A question with Yes and No, wherever this was started from. Yes where no box can be shown.
#[cfg(windows)]
pub(crate) fn yes_in_box(text: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_YESNO};
    box_answer(message_box(text, MB_YESNO | MB_ICONWARNING)).unwrap_or(true)
}

/// The same where only a yes the player gave may count. None: no box could be shown.
#[cfg(windows)]
pub(crate) fn answer_in_box(text: &str) -> Option<bool> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO};
    box_answer(message_box(text, MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2))
}

/// Something the player should know before the game comes.
#[cfg(windows)]
pub(crate) fn say_in_box(text: &str) {
    box_says(text, true);
}

/// Says how a fetch asked in a box went.
#[cfg(windows)]
fn box_says(text: &str, failed: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_ICONINFORMATION, MB_OK};
    message_box(text, MB_OK | if failed { MB_ICONERROR } else { MB_ICONINFORMATION });
}

#[cfg(not(windows))]
fn ask_in_box(_lines: &[String]) -> Option<bool> {
    None
}

#[cfg(not(windows))]
pub(crate) fn yes_in_box(_text: &str) -> bool {
    true
}

#[cfg(not(windows))]
fn box_says(_text: &str, _failed: bool) {}

/// Asks once whether to fetch `kind`'s files (`picked`: DLSS or FSR was picked; `card`: the
/// card's name where FSR is taken on it by default), and fetches them on a "yes".
fn offer(kind: Kind, picked: bool, card: Option<&str>) {
    let Some(home) = darner_core::folders::home() else { return };
    let to = kind.folder(&home);
    let declined = to.join(DECLINED);
    let missing = kind.text("missing");
    let ask = ask_in(can_ask(), on_wine());
    let Some(ask) = ask.filter(|_| should_ask(std::fs::read_to_string(&declined).ok().as_deref(), picked)) else {
        println!("{}", tr(missing));
        return;
    };
    let lines: Vec<String> = match kind {
        Kind::Nvidia => vec![tr("play.dlss.offer").to_owned(), tr("play.dlss.licence").to_owned()],
        Kind::Amd => {
            let mut lines = match card {
                Some(card) => vec![tr_format("play.fsr.instead_of_dlss", &[&card]), tr("play.fsr.offer_supported").to_owned()],
                None => vec![tr("play.fsr.offer").to_owned()],
            };
            lines.push(tr("play.fsr.licence").to_owned());
            lines.push(tr("play.fsr.download_size").to_owned());
            lines
        }
        Kind::Intel => vec![tr("play.xess.offer").to_owned(), tr("play.xess.licence").to_owned()],
        Kind::Sdl => return,
    };
    for line in &lines {
        println!("{line}");
    }
    let yes = match ask {
        AskIn::Console => {
            print!("{}", tr("play.download_multiple"));
            let _ = std::io::stdout().flush();
            let mut answer = String::new();
            let _ = std::io::stdin().read_line(&mut answer);
            !says_no(&answer)
        }
        AskIn::Box => {
            let Some(yes) = ask_in_box(&lines) else {
                println!("{}", tr(missing));
                return;
            };
            println!("{} {}", box_question(tr("play.download_multiple")), if yes { "yes" } else { "no" });
            yes
        }
    };
    if !yes {
        let _ = std::fs::create_dir_all(&to);
        let _ = std::fs::write(&declined, declined_text(kind.command(), picked));
        println!("{}", tr(kind.text("skipped")));
        return;
    }
    let _ = std::fs::remove_file(&declined);
    match fetch(kind, &to) {
        Ok(bin) => {
            say_ready(kind, &bin);
            if ask == AskIn::Box {
                box_says(&ready_text(kind, &bin), false);
            }
        }
        Err(e) => {
            let text = format!("{e:#}\n{}", by_hand(kind, &to));
            println!("{text}");
            if ask == AskIn::Box {
                box_says(&text, true);
            }
        }
    }
}

/// An option's value at this start: its variable where set (it wins over the file, as the
/// layer reads it), else the settings file's line.
fn option(settings: Option<&Path>, var: &str, key: &str) -> Option<String> {
    std::env::var(var)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| settings.and_then(|s| darner_hle::settings::layer_value(s, key)))
}

/// Which makers' files are here whole, as a start would find them: NVIDIA's (with Ray Reconstruction and frame generation), AMD's, Intel's.
pub(crate) fn here() -> [bool; 3] {
    let model = darner_gpu::dlss::model_folder().map(PathBuf::from);
    let nvidias = !nvidia_missing(model.as_deref(), true, darner_gpu::slfg::find_runtime().is_ok(), true);
    [nvidias, !amd_missing(darner_gpu::ffx::amd_folder().as_deref()), has_intels(&fetched::INTEL_FILES)]
}

/// At a start of the game, before the title (and before the menu's choices are read, so that
/// what they prepare from AMD's folder sees a fetch of this start): offers the files of NVIDIA
/// and AMD that the start would use and that are not found.
pub(crate) fn at_start(exe: &Path) {
    let settings = crate::title::settings_file(exe);
    let settings = settings.as_deref();
    let upscaler = upscaler_pick(option(settings, "DARNER_UPSCALER", "upscaler").as_deref());
    let generation = generation_on(option(settings, "DARNER_FRAME_GENERATION", "frame_generation").as_deref());
    let generator = generator_pick(option(settings, "DARNER_FRAME_GENERATOR", "frame_generator").as_deref());
    // F1's pacing row is in the menu's own file.
    let backend = std::env::var("DARNER_FG_BACKEND")
        .ok()
        .or_else(|| settings.and_then(|s| darner_hle::settings::menu_value(s, "fg_backend")));
    let streamline = backend.is_some_and(|b| b.trim().eq_ignore_ascii_case("streamline"));
    if upscaler == Pick::Off && !generation && !streamline {
        return;
    }
    let gpu = darner_hle::rig::detect().gpu;
    let rtx = gpu.as_ref().and_then(darner_hle::rig::Gpu::rtx).map(|(generation, _)| generation);
    let plan = plan(upscaler, generation, generator, streamline, rtx);
    let mut wanted: Vec<(Kind, bool, Option<&str>)> = Vec::new();
    if plan.dlss {
        let model = darner_gpu::dlss::model_folder().map(PathBuf::from);
        let streamline_found = !plan.streamline || darner_gpu::slfg::find_runtime().is_ok();
        // Ray Reconstruction asked (`DARNER_RR=1` or F1's row), or path tracing, which needs it: its own model too.
        let rr = crate::native::is_on(option(settings, "DARNER_RR", "ray_reconstruction").as_deref(), None) || crate::native::traces_paths(settings);
        if nvidia_missing(model.as_deref(), plan.dlssg, streamline_found, rr) {
            wanted.push((Kind::Nvidia, plan.dlss_picked, None));
        }
    }
    if plan.fsr && amd_missing(darner_gpu::ffx::amd_folder().as_deref()) {
        let card = gpu.as_ref().map(|g| g.name.as_str()).filter(|_| !plan.fsr_picked);
        wanted.push((Kind::Amd, plan.fsr_picked, card));
    }
    if plan.xess && !has_intels(&fetched::INTEL_FILES[..2]) || plan.xess_upscaler && !has_intels(&fetched::INTEL_FILES[2..]) {
        wanted.push((Kind::Intel, true, None));
    }
    if !in_window(&wanted, rtx.is_some()) {
        wanted.into_iter().for_each(|(kind, picked, card)| offer(kind, picked, card));
    }
}

/// Asks for all of `wanted` in the window. `false`: nobody was asked there (nothing to ask, Wine, no console, or no window).
#[cfg(windows)]
fn in_window(wanted: &[(Kind, bool, Option<&str>)], rtx: bool) -> bool {
    let Some(home) = darner_core::folders::home() else { return false };
    let open = |kind: Kind, picked| should_ask(std::fs::read_to_string(kind.folder(&home).join(DECLINED)).ok().as_deref(), picked);
    if on_wine() || !can_ask() || !wanted.iter().any(|&(kind, picked, _)| open(kind, picked)) {
        return false;
    }
    // (Complete in Darner's own folder, but another folder comes first: a second download would change nothing.)
    if wanted.iter().all(|w| w.0 == Kind::Nvidia) && window::all_of_nvidias(&home) {
        return false;
    }
    window::show(&home, rtx, &wanted.iter().map(|&(kind, picked, _)| (kind, picked)).collect::<Vec<_>>(), true).is_some()
}

#[cfg(not(windows))]
fn in_window(_wanted: &[(Kind, bool, Option<&str>)], _rtx: bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_no_console_under_wine_the_offer_asks_in_a_box() {
        // A Steam shortcut under Proton: no console, so the console question cannot be asked.
        assert_eq!(ask_in(false, true), Some(AskIn::Box));
        assert_eq!(ask_in(true, true), Some(AskIn::Console));
        assert_eq!(ask_in(true, false), Some(AskIn::Console));
        // A launcher on Windows reads the output: it is told what is missing, nothing asks.
        assert_eq!(ask_in(false, false), None);
    }

    #[test]
    #[cfg(windows)]
    fn a_failed_download_dialog_does_not_count_as_declined() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IDNO, IDYES};
        assert_eq!(box_answer(0), None);
        assert_eq!(box_answer(IDNO), Some(false));
        assert_eq!(box_answer(IDYES), Some(true));
    }

    #[test]
    #[cfg(windows)]
    fn powershell_is_found_without_the_path_and_finds_windows_curl() {
        let exe = powershell_in(&system32()).expect("this PC's");
        assert!(exe.is_absolute() && powershell_in(&std::env::temp_dir()).is_none());
        // (As on a PC whose PATH names none of Windows' folders.)
        let lost = std::env::temp_dir();
        for path in [None, Some(lost.as_os_str())] {
            let out = std::process::Command::new(&exe)
                .env("PATH", path_with(path, &system32()))
                .args(["-NoProfile", "-Command", "(Get-Command curl.exe).Source"])
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            assert!(out.status.success() && said.trim().ends_with(r"system32\curl.exe"), "{said}");
        }
    }

    #[test]
    fn files_put_by_hand_where_the_text_says_are_found() {
        darner_core::i18n::initialize(None);
        let to = std::env::temp_dir().join(format!("darner_by_hand_{}", std::process::id()));
        for (kind, files, folder) in [(Kind::Nvidia, &fetched::NVIDIA_FILES[..], fetched::nvidia_bin(&to)), (Kind::Amd, &fetched::AMD_FILES[..], to.clone()), (Kind::Intel, &fetched::INTEL_FILES[..], to.clone()), (Kind::Sdl, &["SDL3.dll"][..], to.join("sdl3"))] {
            let to = if kind == Kind::Sdl { to.join("sdl3") } else { to.clone() };
            let text = by_hand(kind, &to);
            assert!(files.iter().all(|f| text.contains(f)) && text.contains(&folder.display().to_string()), "{text}");
            std::fs::create_dir_all(&folder).unwrap();
            files.iter().for_each(|f| std::fs::write(folder.join(f), b"").unwrap());
            assert!(match kind { Kind::Nvidia => fetched::fetched_nvidia(&folder), Kind::Amd => fetched::fetched_amd(&folder), Kind::Intel => fetched::fetched_intel(&folder), Kind::Sdl => folder.join("SDL3.dll").is_file() });
        }
        let _ = std::fs::remove_dir_all(&to);
    }

    #[test]
    fn the_box_asks_the_consoles_question_without_its_y_n() {
        assert_eq!(box_question("Download them now? [Y/n] "), "Download them now?");
        assert_eq!(box_question("现在下载吗？[Y/n]"), "现在下载吗？");
        assert_eq!(box_question("Download them now?"), "Download them now?");
        darner_core::i18n::initialize(None);
        assert!(!box_question(tr("play.download_multiple")).contains("[Y/n]"));
    }

    #[test]
    fn options_are_read_by_their_text_or_their_number() {
        assert_eq!(upscaler_pick(None), Pick::Default);
        assert_eq!(upscaler_pick(Some("default")), Pick::Default);
        assert_eq!(upscaler_pick(Some(" OFF ")), Pick::Off);
        assert_eq!(upscaler_pick(Some("0")), Pick::Off);
        assert_eq!(upscaler_pick(Some("DLSS")), Pick::Dlss);
        assert_eq!(upscaler_pick(Some("2")), Pick::Fsr);
        assert_eq!(["XeSS", "4"].map(|v| upscaler_pick(Some(v))), [Pick::Xess; 2]);
        assert_eq!(upscaler_pick(Some("dittosr")), Pick::Other);
        assert_eq!(generator_pick(Some("1")), Pick::Dlss);
        assert_eq!(generator_pick(Some("fsr")), Pick::Fsr);
        assert_eq!(generator_pick(Some("mvfg")), Pick::Other);
        assert_eq!(generator_pick(Some("4")), Pick::Other);
        assert_eq!([generator_pick(Some("XeSS")), generator_pick(Some("5"))], [Pick::Xess; 2]);
        assert_eq!(generator_pick(Some("default")), Pick::Default);
        for off in [None, Some("off"), Some("0"), Some("default"), Some("")] {
            assert!(!generation_on(off), "{off:?}");
        }
        for on in ["1", "2x", " 4X ", "6"] {
            assert!(generation_on(Some(on)), "{on}");
        }
    }

    #[test]
    fn an_rtx_card_wants_nvidias_files_by_default_and_frame_generations_from_rtx_40() {
        let p = plan(Pick::Default, false, Pick::Default, false, Some(50));
        assert!(p.dlss && p.dlssg && !p.dlss_picked && !p.fsr && !p.streamline);
        // RTX 30: DLSS, not DLSS frame generation; FSR generates where frame generation is on.
        let p = plan(Pick::Default, false, Pick::Default, false, Some(30));
        assert!(p.dlss && !p.dlssg && !p.fsr);
        let p = plan(Pick::Default, true, Pick::Default, false, Some(30));
        assert!(p.dlss && !p.dlssg && p.fsr && !p.fsr_picked);
        // DLSS frame generation picked on an RTX 30 (MFG Unlocker): its model too.
        let p = plan(Pick::Default, true, Pick::Dlss, false, Some(30));
        assert!(p.dlss && p.dlssg && p.dlss_picked);
        // Streamline's pacing wants Streamline.
        let p = plan(Pick::Default, false, Pick::Default, true, Some(40));
        assert!(p.streamline && p.dlss_picked);
    }

    #[test]
    fn another_card_takes_fsr_by_default_and_never_nvidias_files() {
        let p = plan(Pick::Default, false, Pick::Default, false, None);
        assert!(!p.dlss && p.fsr && !p.fsr_picked);
        let p = plan(Pick::Dlss, true, Pick::Dlss, true, None);
        assert!(!p.dlss && !p.dlss_picked && !p.streamline);
        let p = plan(Pick::Fsr, false, Pick::Default, false, Some(50));
        assert!(!p.dlss && p.fsr && p.fsr_picked);
        // Off, DittoSR and MVFG want neither.
        assert_eq!(plan(Pick::Off, false, Pick::Default, false, None), Plan::default());
        assert_eq!(plan(Pick::Other, true, Pick::Other, false, Some(50)), Plan::default());
        // XeSS is wanted where it was picked and is on, whatever the card, and nobody else's frame generation then.
        for rtx in [None, Some(30), Some(50)] {
            let p = plan(Pick::Default, true, Pick::Xess, false, rtx);
            assert!(p.xess && p.fsr == rtx.is_none() && !p.fsr_picked, "{rtx:?}");
            let up = plan(Pick::Xess, false, Pick::Default, false, rtx);
            assert!(up.xess_upscaler && !up.xess && !up.dlss && !up.fsr && !p.xess_upscaler, "{rtx:?}");
            assert!(!plan(Pick::Default, false, Pick::Xess, false, rtx).xess && !plan(Pick::Default, true, Pick::Default, false, rtx).xess);
        }
    }

    #[test]
    fn missing_files_are_told_by_the_folder_the_layer_finds() {
        let root = std::env::temp_dir().join(format!("darner-sdk-offer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let model = root.join("dlss");
        std::fs::create_dir_all(&model).unwrap();
        assert!(nvidia_missing(None, false, true, false));
        assert!(nvidia_missing(Some(&model), false, true, false));
        std::fs::write(model.join(fetched::DLSS_MODEL), b"x").unwrap();
        assert!(!nvidia_missing(Some(&model), false, true, false));
        // nvngx_dlss.dll alone (the RTX 5070 start): frame generation's model is missing.
        assert!(nvidia_missing(Some(&model), true, true, false));
        std::fs::write(model.join(fetched::DLSSG_MODEL), b"x").unwrap();
        assert!(!nvidia_missing(Some(&model), true, true, false));
        assert!(nvidia_missing(Some(&model), true, false, false), "Streamline wanted and not found");
        // Ray Reconstruction asked: its model is wanted too.
        assert!(nvidia_missing(Some(&model), true, true, true));
        std::fs::write(model.join(fetched::DLSSD_MODEL), b"x").unwrap();
        assert!(!nvidia_missing(Some(&model), true, true, true));
        let amd = root.join("fsr");
        std::fs::create_dir_all(&amd).unwrap();
        assert!(amd_missing(None));
        std::fs::write(amd.join(fetched::AMD_LOADER), b"x").unwrap();
        assert!(amd_missing(Some(&amd)), "the loader alone");
        for f in fetched::AMD_FILES {
            std::fs::write(amd.join(f), b"x").unwrap();
        }
        assert!(!amd_missing(Some(&amd)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_no_is_kept_and_only_a_pick_after_an_unpicked_no_asks_again() {
        assert!(should_ask(None, false));
        assert!(should_ask(None, true));
        let plain = declined_text("get-dlss", false);
        assert!(plain.contains("darner get-dlss"));
        assert!(!should_ask(Some(&plain), false));
        assert!(should_ask(Some(&plain), true), "DLSS picked after a no without it (#514)");
        let with_pick = declined_text("get-fsr", true);
        assert!(!should_ask(Some(&with_pick), true));
        assert!(!should_ask(Some(&with_pick), false));
        // Darner's own marker reads as a no without a pick.
        assert!(!should_ask(Some("asked once; `darner get-dlss` fetches them\r\n"), false));
    }

    #[test]
    fn an_answer_starting_with_n_is_a_no_and_anything_else_a_yes() {
        for no in ["n", "N\r\n", " no", "nein", "non", "nie", "não"] {
            assert!(says_no(no), "{no:?}");
        }
        for yes in ["", "\r\n", "y", "yes", "ja", "oui", "да"] {
            assert!(!says_no(yes), "{yes:?}");
        }
    }

    #[test]
    fn the_fetch_folders_are_darners() {
        let home = Path::new(r"C:\Users\x\AppData\Local\darner");
        assert_eq!(Kind::Nvidia.folder(home), home.join("nvidia-sdk"));
        assert_eq!(Kind::Amd.folder(home), home.join("amd-fidelityfx"));
        assert_eq!(Kind::Nvidia.command(), "get-dlss");
        assert_eq!(Kind::Amd.command(), "get-fsr");
        assert_eq!((Kind::Intel.folder(home), Kind::Intel.command()), (home.join("intel-xess"), "get-xess"));
    }

    #[test]
    fn the_built_in_fetchers_check_signatures_and_hashes_and_take_a_folder() {
        assert!(FETCH_NVIDIA.contains("Get-AuthenticodeSignature"));
        assert!(FETCH_NVIDIA.contains("-notmatch 'NVIDIA'"));
        assert!(FETCH_NVIDIA.contains("https://github.com/NVIDIA-RTX/Streamline/releases/download/"));
        for f in fetched::NVIDIA_FILES {
            assert!(FETCH_NVIDIA.contains(&format!("'{f}'")), "{f} is fetched");
        }
        assert!(FETCH_AMD.contains("Get-FileHash"));
        assert!(FETCH_AMD.contains("https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/"));
        for f in fetched::AMD_FILES {
            assert!(FETCH_AMD.contains(&format!("'{f}'")), "{f} is fetched");
        }
        assert!(FETCH_INTEL.contains("Get-FileHash"));
        assert!(FETCH_INTEL.contains("https://github.com/intel/xess/releases/download/"));
        for f in fetched::INTEL_FILES {
            assert!(FETCH_INTEL.contains(&format!("'{f}'")), "{f} is fetched");
        }
        for script in [FETCH_NVIDIA, FETCH_AMD, FETCH_INTEL] {
            assert!(script.contains("[string]$To"));
        }
    }
}
