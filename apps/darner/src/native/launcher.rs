//! The launcher: the window before the game, with every row of the F1 menu. The game's own program shows it (`panels/launcher.rs` there), in a process of
//! its own that is gone before the game begins; here it is asked for, and what the player did there is heard.
//!
//! It comes at each start of `darner.exe` unless the row "Show launcher on startup" is off (`launcher` in `menu_style.ini`), or `DARNER_LAUNCHER=0`.
//! When the game starts itself again, as the menu's restarts do, nobody is asked. Where the launcher fails, the game begins without it.
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Tells the program to be the launcher: with which of the makers' files are here (NVIDIA's, AMD's, Intel's), `1` or `0` each.
const ASKS: &str = "HUSTLER_LAUNCHER";
/// How long its process may take to be gone once it has spoken.
const GOING: Duration = Duration::from_secs(3);
/// What it says stands behind this.
const SAYS: &str = "DARNER-LAUNCHER ";

#[derive(Debug, PartialEq)]
pub(super) enum Said {
    /// The game begins, with these variables.
    Play(Vec<(String, String)>),
    Quit,
    /// There is a new `darner.exe`, which is to begin in this one's place.
    Again,
}

pub(super) fn wanted(settings: Option<&Path>) -> bool {
    let kept = settings.and_then(|s| darner_hle::settings::menu_value(s, "launcher"));
    // (A scene is a test's: nobody is there.)
    asked(std::env::var("DARNER_LAUNCHER").ok().as_deref(), std::env::var_os("DARNER_SCENE").is_some(), kept.as_deref())
}

fn asked(outside: Option<&str>, scene: bool, kept: Option<&str>) -> bool {
    let off = |word: &str| matches!(word.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no");
    match outside.filter(|word| !word.trim().is_empty()) {
        Some(word) => !off(word),
        None => !scene && !kept.is_some_and(off),
    }
}

/// Shows it and waits for the player. `run`: the game's program as it is started for the game.
pub(super) fn show(mut run: Command, log: Option<&Path>) -> Said {
    let here = crate::sdk_offer::here().map(|here| if here { '1' } else { '0' });
    run.env(ASKS, here.iter().collect::<String>()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(log) = log {
        run.env("DARNER_LOG_FILE", log);
    }
    println!("native         the launcher is shown (its switch, or DARNER_LAUNCHER=0, leaves it out)");
    let mut shown = match run.spawn() {
        Ok(shown) => shown,
        Err(why) => {
            println!("native         the launcher did not start, the game goes on without it: {why}");
            return Said::Play(Vec::new());
        }
    };
    // (Its word counts when it comes. Windows can hold a process that ends itself for as long as a driver is busy with it, and its end of the pipe stays
    // open until then: whoever reads on to that end waits with it, and no game comes.)
    let said = shown.stdout.take().and_then(|out| heard(BufReader::new(out).lines().map_while(Result::ok)));
    let ended = ended(&mut shown, GOING);
    if ended.is_none() {
        println!("native         the launcher's process is still there after {} s: not waited for", GOING.as_secs());
    }
    match &said {
        Some(said) => println!("native         the launcher: {said:?}"),
        None => println!("native         the launcher ended without a word ({ended:?}): the game goes on without it"),
    }
    said.unwrap_or(Said::Play(Vec::new()))
}

/// How it ended. `None`: it has not after `most`, though it was told to.
fn ended(shown: &mut Child, most: Duration) -> Option<ExitStatus> {
    let since = Instant::now();
    loop {
        if let Ok(Some(how)) = shown.try_wait() {
            return Some(how);
        }
        if since.elapsed() >= most {
            let _ = shown.kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What it says, as soon as it has said it. Nothing: it did not come so far.
fn heard(lines: impl Iterator<Item = impl AsRef<str>>) -> Option<Said> {
    let mut with = Vec::new();
    for line in lines {
        let Some(line) = line.as_ref().strip_prefix(SAYS) else { continue };
        match line.trim_end() {
            "play" => return Some(Said::Play(with)),
            "quit" => return Some(Said::Quit),
            "again" => return Some(Said::Again),
            other => {
                let ours = |name: &str| name.starts_with("DARNER_") || name.starts_with("HUSTLER_");
                with.extend(other.strip_prefix("env ").and_then(|line| line.split_once('=')).filter(|(name, _)| ours(name)).map(|(name, value)| (name.to_owned(), value.to_owned())));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_shown_unless_somebody_turned_it_off() {
        assert!(asked(None, false, None) && asked(None, false, Some("1")) && !asked(None, false, Some("0")));
        assert!(!asked(Some("0"), false, Some("1")) && asked(Some("1"), true, Some("0")) && asked(Some(" "), false, None));
        assert!(!asked(None, true, Some("1")), "a test's scene waits for nobody");
    }

    #[test]
    fn what_it_says_is_heard() {
        let of = |text: &str| heard(text.lines());
        assert_eq!(of("other\nDARNER-LAUNCHER play\n"), Some(Said::Play(vec![])));
        assert_eq!(of("DARNER-LAUNCHER env DARNER_PROFILE=a=b\nDARNER-LAUNCHER env PATH=x\nDARNER-LAUNCHER play"), Some(Said::Play(vec![("DARNER_PROFILE".into(), "a=b".into())])));
        assert_eq!((of("DARNER-LAUNCHER quit"), of("DARNER-LAUNCHER again")), (Some(Said::Quit), Some(Said::Again)));
        assert_eq!(of("DARNER-LAUNCHER env DARNER_PROFILE=x"), None, "it broke off");
        // Nothing is read after its word, for that may never come.
        let then_silent = ["DARNER-LAUNCHER play"].into_iter().chain(std::iter::from_fn(|| panic!("read on")));
        assert_eq!(heard(then_silent), Some(Said::Play(vec![])));
    }

    /// One that has spoken and does not go.
    #[test]
    fn nobody_waits_for_one_that_stays() {
        let mut run = Command::new("cmd");
        run.args(["/d", "/c", "echo DARNER-LAUNCHER play& ping -n 30 127.0.0.1 >nul"]);
        let since = Instant::now();
        assert_eq!(show(run, None), Said::Play(Vec::new()));
        assert!(since.elapsed() >= GOING && since.elapsed() < Duration::from_secs(15), "{:?}", since.elapsed());
        let mut quick = Command::new("cmd");
        quick.args(["/d", "/c", "echo DARNER-LAUNCHER quit"]);
        assert_eq!(show(quick, None), Said::Quit);
    }
}
