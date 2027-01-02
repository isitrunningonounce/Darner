//! TrueKeys (`native/truekeys`, by FiveNine): what the keyboard and the mouse do unless the player wants Darner's own controls ([`crate::mnk`]).
//! It gives the engine its own actions, by the player's state, and draws the keys in the prompts. Here is what it needs of this program: when it
//! plays, its file, and the pads, which it takes from [`crate::engine`] ([`Pad`]).
//!
//! Its keys are in `truekeys.ini` in Darner's folder, which it reads again within a second of a change. Darner's own controls are off meanwhile: both
//! would answer the same key, and hook the same places.

use std::collections::BTreeMap;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use darner_core::text::read as text_of;

use crate::keys::{Keys, MOUSE};

mod does;
mod rows;
pub use does::{Does, Place};
pub use rows::there_is;

const FILE: &str = "truekeys.ini";
/// The file as it is made for a player who has none.
const USUAL: &str = include_str!("../../../truekeys/config/truekeys.ini");
/// Radians the camera turns for a count of the mouse at its sensitivity 1.
pub const RADIANS: f32 = 0.0007;

/// Whether TrueKeys has the keyboard and the mouse in this run: unless the player turned them off, or wants Darner's own controls
/// (`DARNER_PC_CONTROLS=darner`, the menu's row).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let own = std::env::var("DARNER_PC_CONTROLS").ok();
        plays(own.as_deref(), crate::mnk::turned_off())
    })
}

fn plays(asked: Option<&str>, off: bool) -> bool {
    !off && !asked.is_some_and(|asked| asked.trim().eq_ignore_ascii_case("darner"))
}

fn folder() -> Option<PathBuf> {
    let named = std::env::var_os("DARNER_HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    named.or_else(|| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("darner")))
}

/// The player's file.
pub fn file() -> Option<PathBuf> {
    folder().map(|folder| folder.join(FILE))
}

/// The first file: the one the player has beside the game from TrueKeys itself, or the usual one, in which the camera turns as it did with Darner's
/// controls where those were played with (`before`: radians for a count, up and down swapped).
fn first(beside: Option<String>, before: Option<(f32, bool)>) -> String {
    if let Some(theirs) = beside {
        return theirs;
    }
    let Some((radians, inverted)) = before else { return USUAL.to_owned() };
    let text = with(USUAL, "sensitivity", &format!("{:.2}", (radians / RADIANS).clamp(0.05, 20.0)));
    if inverted { with(&text, "invert_y", "true") } else { text }
}

fn begin(game: &Path) -> std::io::Result<()> {
    let Some(file) = file() else { return Ok(()) };
    if file.exists() {
        let own = text_of(&file)?;
        // (What is missing is looked for by the usual names of the keys.)
        let (theirs, traded) = rows::usual_names(own);
        if !traded.is_empty() {
            tracing::info!(file = %file.display(), "keyboard and mouse: keys changed in F1: {}", rows::said(&traded));
        }
        let boosts = boosting(&theirs);
        if boosts.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: the key for nitro has the horn's action with it now, without which it did nothing");
        }
        let turns = turning(boosts.as_ref().unwrap_or(&theirs));
        if let Some(how) = unlike(&theirs) {
            tracing::info!(file = %file.display(), "keyboard and mouse: truekeys.ini is not the usual one: {how}");
        }
        if turns.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: I J K L are the right stick in stores and on screens now");
        }
        let leans = leaning(turns.as_ref().or(boosts.as_ref()).unwrap_or(&theirs));
        if leans.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: Num8 and Num5 lean on motorbikes and bicycles now");
        }
        let answers = answering(leans.as_ref().or(turns.as_ref()).or(boosts.as_ref()).unwrap_or(&theirs));
        if answers.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: G answers at the wheel too now, not only with the horn");
        }
        let plays = playing(answers.as_ref().or(leans.as_ref()).or(turns.as_ref()).or(boosts.as_ref()).unwrap_or(&theirs));
        if plays.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: I J K L are the right stick in the arcade's games too now");
        }
        let now = plays.or(answers).or(leans).or(turns).or(boosts);
        let trunk = trunk(now.as_ref().unwrap_or(&theirs));
        if trunk.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: the menu of a car's trunk is on U now, not on R");
        }
        let kicks = kicking(trunk.as_ref().or(now.as_ref()).unwrap_or(&theirs));
        if kicks.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: without a gun R kicks on a short press now, and held it is the prompt's");
        }
        let stows = stowing(kicks.as_ref().or(trunk.as_ref()).or(now.as_ref()).unwrap_or(&theirs));
        if stows.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: a bag goes into a trunk with something in it with U now, not with R");
        }
        let now = stows.or(kicks).or(trunk).or(now);
        let chokes = choking(now.as_ref().unwrap_or(&theirs));
        if chokes.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: R held chokes whoever is held again (F24)");
        }
        let now = chokes.or(now);
        let ammo = changing_ammo(now.as_ref().unwrap_or(&theirs));
        if ammo.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: the left mouse button changes the ammunition in the weapon wheel now");
        }
        let now = ammo.or(now);
        let sticks = sticking(now.as_ref().unwrap_or(&theirs));
        if sticks.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: I J K L are the right stick everywhere now");
        }
        let now = sticks.or(now);
        let drones = droning(now.as_ref().unwrap_or(&theirs));
        if drones.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: a drone has keys of its own now ([drone]): W A S D fly it, Space and LShift are up and down");
        }
        let now = drones.or(now);
        let loots = looting(now.as_ref().unwrap_or(&theirs));
        if loots.is_some() {
            tracing::info!(file = %file.display(), "keyboard and mouse: Y on foot loots, talks and uses without picking up a weapon now");
        }
        let now = loots.or(now);
        let back = pressed(now.as_ref().unwrap_or(&theirs)).map(|(text, keys)| {
            let keys = keys.join(", ");
            tracing::info!(file = %file.display(), "keyboard and mouse: other lines press {keys}, which [native] did not have: put back");
            text
        });
        if let Some(text) = back.or(now) {
            crate::mnk::save_atomic(&file, &rows::own_names(text, &traded))?;
        }
        return Ok(());
    }
    let beside = text_of(&game.join(FILE)).ok();
    tracing::info!(file = %file.display(), taken_over = beside.is_some(), "keyboard and mouse: truekeys.ini is made");
    crate::mnk::save_first(&file, &first(beside, crate::mnk::look_before()))
}

/// The lines of a file that set something, but for those about the mouse: section, name, and what it says.
fn lines_of(text: &str) -> BTreeMap<(String, String), String> {
    let mut section = String::new();
    let mut lines = BTreeMap::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[') {
            section = name.split(']').next().unwrap_or("").trim().to_ascii_lowercase();
        } else if let Some((name, what)) = line.split_once('=').filter(|_| section != "mouse") {
            let what = what.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
            // (A key may have several lines: on foot, in a car, in the menus.)
            let all: &mut String = lines.entry((section.clone(), name.trim().to_ascii_lowercase())).or_default();
            all.push_str(&what);
            all.push('\n');
        }
    }
    lines
}

/// What sets a player's file apart from the usual one, for the log: a file from an older version, or one that came from somewhere else, has keys that
/// do nothing, and nobody sees why. `None`: they say the same.
fn unlike(theirs: &str) -> Option<String> {
    let (usual, theirs) = (lines_of(USUAL), lines_of(theirs));
    let of = |(section, name): &(String, String)| format!("[{section}] {name}");
    let missing: Vec<_> = usual.keys().filter(|key| !theirs.contains_key(*key)).map(of).collect();
    let other: Vec<_> = usual.iter().filter(|(key, what)| theirs.get(*key).is_some_and(|its| its != *what)).map(|(key, _)| of(key)).collect();
    if missing.is_empty() && other.is_empty() {
        return None;
    }
    let some = |of: &[String]| match of {
        [] => String::new(),
        [some @ .., last] if some.len() < 8 => format!(" ({}{}{last})", some.join(", "), if some.is_empty() { "" } else { ", " }),
        _ => format!(" ({} …)", of[..8].join(", ")),
    };
    Some(format!("of its {} keys {} are missing{} and {} say something else{}", usual.len(), missing.len(), some(&missing), other.len(), some(&other)))
}

/// A file made before the usual one had it, with the horn's action beside the boost's: alone, as a key of the game's own, the boost does nothing.
/// `None`: it says something about that itself, or has no such key.
fn boosting(text: &str) -> Option<String> {
    const BOOST: &str = "VEH_CAR_BOOST";
    let mut section = "";
    let (mut key, mut vehicle) = (None, None);
    let mut in_vehicle = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[') {
            section = name.split([']', ':']).next().unwrap_or("").trim();
            if section.eq_ignore_ascii_case("vehicle") {
                vehicle = Some(n);
            }
            continue;
        }
        let Some((its, what)) = line.split_once('=') else { continue };
        let boosts = what.split_whitespace().any(|w| w.eq_ignore_ascii_case(BOOST));
        if section.eq_ignore_ascii_case("native") {
            if boosts {
                key = Some(its.trim());
            }
        } else if what.contains(BOOST) {
            return None;
        } else if section.eq_ignore_ascii_case("vehicle") {
            in_vehicle.push(its.trim());
        }
    }
    let (key, at) = (key?, vehicle?);
    if in_vehicle.iter().any(|k| k.eq_ignore_ascii_case(key)) {
        return None;
    }
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut new = vec![format!("# Nitro, put in by Darner: the game wants the horn's action with the boost's own. (To have none: {key} = with nothing behind it.)")];
    new.push(format!("{key} = {BOOST} VEH_HORN"));
    // (Then prompts for the horn go on showing its own key.)
    if !in_vehicle.iter().any(|k| k.eq_ignore_ascii_case("G")) && !key.eq_ignore_ascii_case("G") && native_has(text, "G", "VEH_HORN") {
        new.push("G = VEH_HORN".into());
    }
    lines.splice(at + 1..at + 1, new);
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Some(lines.join(end) + end)
}

/// The lines that made I J K L the right stick on foot alone, as the usual file had them before its groups `@RS_…`.
const STICK_ON_FOOT: [&str; 4] = [
    "J = SCRIPT_RIGHT_AXIS_X*-1 FRONTEND_RIGHT_AXIS_X*-1 GAME_MENU_RIGHT_AXIS_X*-1 GAME_MENU_RIGHT_STICK_LEFT MINIGAME_ROTATE_RIGHT_STICK_X*-1 MINIGAME_TOPDOWN_AIM_LR*-1 MINIGAME_ARCADE_HUNTER_CROSSHAIR_X*-1",
    "L = SCRIPT_RIGHT_AXIS_X FRONTEND_RIGHT_AXIS_X GAME_MENU_RIGHT_AXIS_X GAME_MENU_RIGHT_STICK_RIGHT MINIGAME_ROTATE_RIGHT_STICK_X MINIGAME_TOPDOWN_AIM_LR MINIGAME_ARCADE_HUNTER_CROSSHAIR_X",
    "I = SCRIPT_RIGHT_AXIS_Y*-1 FRONTEND_RIGHT_AXIS_Y*-1 GAME_MENU_RIGHT_AXIS_Y*-1 GAME_MENU_RIGHT_STICK_UP MINIGAME_ROTATE_RIGHT_STICK_Y*-1 MINIGAME_TOPDOWN_AIM_UD*-1 MINIGAME_ARCADE_HUNTER_CROSSHAIR_Y*-1",
    "K = SCRIPT_RIGHT_AXIS_Y FRONTEND_RIGHT_AXIS_Y GAME_MENU_RIGHT_AXIS_Y GAME_MENU_RIGHT_STICK_DOWN MINIGAME_ROTATE_RIGHT_STICK_Y MINIGAME_TOPDOWN_AIM_UD MINIGAME_ARCADE_HUNTER_CROSSHAIR_Y",
];

/// A file made before the usual one had them, with its keys for the right stick on foot. `None`: one of the four is the player's for something else, or
/// the file has a key for that stick already.
fn turning(text: &str) -> Option<String> {
    const STICK: [&str; 3] = ["SCRIPT_RIGHT_AXIS_", "FRONTEND_RIGHT_AXIS_", "GAME_MENU_RIGHT_AXIS_"];
    const KEYS: [&str; 4] = ["I", "J", "K", "L"];
    let mut foot = None;
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[') {
            if name.split([']', ':']).next().unwrap_or("").trim().eq_ignore_ascii_case("foot") {
                foot = Some(n);
            }
            continue;
        }
        let Some((its, what)) = line.split_once('=') else { continue };
        // (`key:J` as well, and a setting that is a key.)
        let named = its.split(|c: char| !c.is_ascii_alphanumeric()).chain(what.split_whitespace().map(|w| w.rsplit(':').next().unwrap_or(w)));
        if named.into_iter().any(|w| KEYS.iter().any(|k| w.eq_ignore_ascii_case(k))) || STICK.iter().any(|s| what.contains(s)) || what.contains("pad:RS_") {
            return None;
        }
    }
    let at = foot? + 1;
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut new = vec!["# The right stick in stores and on screens, put in by Darner. (To have none: J = with nothing behind it.)".to_owned()];
    new.extend(STICK_ON_FOOT.map(str::to_owned));
    lines.splice(at..at, new);
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Some(lines.join(end) + end)
}

/// A file made before the usual one had it, with the lean's own actions on the keys that pressed the pad's stick for it, which does not lean.
/// `None`: those keys are the player's for something else, or the file has no such actions.
fn leaning(text: &str) -> Option<String> {
    const KEYS: [(&str, &str, &str); 2] = [("Num8", "pad:LS_UP", "@LEAN_FORWARD"), ("Num5", "pad:LS_DOWN", "@LEAN_BACK")];
    if !KEYS.iter().all(|(_, _, group)| text.lines().any(|line| named(line, group).is_some())) {
        return None;
    }
    let mut section = "";
    let mut changed = false;
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let bare = line.split('#').next().unwrap_or("").trim();
            if let Some(name) = bare.strip_prefix('[') {
                section = name.split([']', ':']).next().unwrap_or("").trim();
            }
            let vehicle = ["vehicle", "motorbike", "bicycle"].iter().any(|s| section.eq_ignore_ascii_case(s));
            let its = KEYS.iter().find(|(key, stick, _)| vehicle && bare.split_once('=').is_some_and(|(k, what)| k.trim().eq_ignore_ascii_case(key) && what.trim().eq_ignore_ascii_case(stick)));
            changed |= its.is_some();
            its.map_or_else(|| line.to_owned(), |(key, _, group)| format!("{key} = {group}"))
        })
        .collect();
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    changed.then(|| lines.join(end) + end)
}

/// A file made before the usual one had it, with the pad's A for prompts at the wheel on G: they showed G, which was the horn alone.
/// `None`: G is something else there.
fn answering(text: &str) -> Option<String> {
    let mut section = "";
    let mut changed = false;
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let bare = line.split('#').next().unwrap_or("").trim();
            if let Some(name) = bare.strip_prefix('[') {
                section = name.split([']', ':']).next().unwrap_or("").trim();
            }
            let horn = section.eq_ignore_ascii_case("vehicle")
                && bare.split_once('=').is_some_and(|(key, what)| key.trim().eq_ignore_ascii_case("G") && what.trim().eq_ignore_ascii_case("VEH_HORN"));
            changed |= horn;
            if horn { "G = VEH_HORN INTERACT_LOCKON_POS INTERACT_POS".to_owned() } else { line.to_owned() }
        })
        .collect();
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    changed.then(|| lines.join(end) + end)
}

/// A file made before the usual one had them, with the right stick's actions of the arcade's games on the keys that are that stick in stores. `None`: none
/// of them is as the usual one was then.
fn playing(text: &str) -> Option<String> {
    const NEW: &str = " MINIGAME_ROTATE_RIGHT_STICK_";
    let usual: Vec<(&str, &str)> = STICK_ON_FOOT.into_iter().filter_map(|line| Some((line.split_once(NEW)?.0, line))).filter(|(was, _)| was.contains("SCRIPT_RIGHT_AXIS_")).collect();
    let mut changed = false;
    let lines: Vec<&str> = text
        .lines()
        .map(|line| {
            let new = usual.iter().find(|(was, _)| line.trim() == *was).map(|(_, new)| *new);
            changed |= new.is_some();
            new.unwrap_or(line)
        })
        .collect();
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    changed.then(|| lines.join(end) + end)
}

/// A file made before the usual one had it, with the keys for a drone. `None`: it has them, or a helicopter's are not the usual ones, and then the
/// player flies a drone with keys of their own.
fn droning(text: &str) -> Option<String> {
    let of = |text: &str, section: &str| -> BTreeMap<String, String> { lines_of(text).into_iter().filter(|((s, _), _)| s.split(':').next().is_some_and(|s| s.trim() == section)).map(|((_, key), what)| (key, what)).collect() };
    if text.lines().any(|line| line.trim_start().to_ascii_lowercase().starts_with("[drone")) || of(text, "heli") != of(USUAL, "heli") {
        return None;
    }
    let usual: Vec<&str> = USUAL.lines().skip_while(|line| !line.starts_with("[drone")).take_while(|line| !line.trim().is_empty()).collect();
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let new = ["", "# A drone, put in by Darner: the mouse or J / L turn it."].into_iter().chain(usual);
    Some(text.lines().chain(new).collect::<Vec<_>>().join(end) + end)
}

/// A file made before the usual one had it, with a key on foot that loots and never picks up a weapon: a tap of E takes the weapon beside a body first,
/// and E held lifts the body. `None`: E is not the usual one there, Y is the player's for something, or another key loots already.
fn looting(text: &str) -> Option<String> {
    let usual = USUAL.lines().find(|line| named(line, "Y").is_some_and(|what| what.starts_with("key:F22")))?;
    let (its, ours) = (lines_of(text), lines_of(USUAL));
    let on_foot = |key: &str| ("foot".to_owned(), key.to_owned());
    let taken = |((section, key), what): (&(String, String), &String)| {
        let section = section.split(':').next().unwrap_or("").trim();
        ["foot", "common"].contains(&section) && (key == "y" || section == "foot" && key != "e" && what.contains("key:f22"))
    };
    if its.get(&on_foot("e")) != ours.get(&on_foot("e")) || its.iter().any(taken) {
        return None;
    }
    let mut foot = false;
    let at = text.lines().position(|line| {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[') {
            foot = name.split([']', ':']).next().unwrap_or("").trim().eq_ignore_ascii_case("foot");
        }
        foot && line.split_once('=').is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case("E"))
    })? + 1;
    let mut lines: Vec<&str> = text.lines().collect();
    lines.splice(at..at, ["# Loots, talks and uses without picking up a weapon, put in by Darner. (To have none: Y = with nothing behind it.)", usual]);
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Some(lines.join(end) + end)
}

/// A file made before the usual one had them, with I J K L as the whole right stick wherever something asks for it, not on foot alone. `None`: they are
/// not as the usual one had them then, or one of them is the player's for something else as well, or it has groups of these names.
fn sticking(text: &str) -> Option<String> {
    const KEYS: [&str; 4] = ["I", "J", "K", "L"];
    let bare = |line: &str| line.split('#').next().unwrap_or("").trim().to_owned();
    let its = |line: &str| STICK_ON_FOOT.contains(&bare(line).as_str());
    let named = |line: &str| {
        let line = bare(line);
        let Some((its, what)) = line.split_once('=') else { return false };
        // (`key:J` as well, and a setting that is a key.)
        let mut words = its.split(|c: char| !c.is_ascii_alphanumeric()).chain(what.split_whitespace().map(|w| w.rsplit(':').next().unwrap_or(w)));
        its.trim().starts_with("@RS_") || words.any(|w| KEYS.iter().any(|k| w.eq_ignore_ascii_case(k)))
    };
    if text.lines().filter(|line| its(line)).count() != KEYS.len() || text.lines().any(|line| named(line) && !its(line)) {
        return None;
    }
    let of = |line: &str, name: &str| bare(line).strip_prefix('[').is_some_and(|l| l.split([']', ':']).next().unwrap_or("").trim().eq_ignore_ascii_case(name));
    let mut lines: Vec<String> = text.lines().filter(|line| !its(line)).map(str::to_owned).collect();
    let groups: Vec<String> = USUAL.lines().filter(|line| line.starts_with("@RS_")).map(str::to_owned).collect();
    let keys: Vec<String> = USUAL.lines().skip_while(|line| *line != "[common]").filter(|line| line.contains("= @RS_")).take(KEYS.len()).map(str::to_owned).collect();
    for (name, new) in [("groups", &groups), ("common", &keys), ("menu", &keys)] {
        let at = lines.iter().position(|line| of(line, name))? + 1;
        lines.splice(at..at, std::iter::once("# The pad's right stick, put in by Darner.".to_owned()).chain(new.iter().cloned()));
    }
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Some(lines.join(end) + end)
}

/// A file made before the usual one had it, with a key of its own for the menu of a car's trunk: on R the punches' key kicked the car along with it.
/// `None`: that line is not as the usual one was then, or U is something in the file already.
fn trunk(text: &str) -> Option<String> {
    const TRUNK: &str = "ID_2A7 ID_2B7";
    let new = USUAL.lines().find(|line| named(line, "R").is_some_and(|what| what.starts_with("ID_2AB ")))?;
    let was = format!("ID_2A7 {}", named(new, "R")?.replacen("ID_2AB ", "ID_2AB ID_2B7 ", 1));
    let (mut section, mut at) = ("", None);
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[') {
            section = name.split([']', ':']).next().unwrap_or("").trim();
            continue;
        }
        let Some((its, what)) = line.split_once('=') else { continue };
        // (`key:U` as well, and a setting that is a key.)
        let mut words = its.split(|c: char| !c.is_ascii_alphanumeric()).chain(what.split_whitespace().map(|w| w.rsplit(':').next().unwrap_or(w)));
        if words.any(|w| w.eq_ignore_ascii_case("U")) {
            return None;
        }
        if section.eq_ignore_ascii_case("native") && its.trim().eq_ignore_ascii_case("R") && what.split_whitespace().eq(was.split_whitespace()) {
            at = Some(n);
        }
    }
    let at = at?;
    let mut lines: Vec<&str> = text.lines().collect();
    let own = format!("U = {TRUNK}");
    lines.splice(at..=at, ["# The menu of a car's trunk, put on a key of its own by Darner: on R the car was kicked along with it.", own.as_str(), new]);
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Some(lines.join(end) + end)
}

/// A file made before the usual one had it, with a bag that goes into a trunk with something in it on the trunk's own key: on R the car was kicked, and the
/// bag stayed. `None`: one of the two keys is not as the usual one was then.
fn stowing(text: &str) -> Option<String> {
    let new = ["U", "R"].map(|key| USUAL.lines().find(|line| named(line, key).is_some_and(|what| what.starts_with(if key == "U" { "ID_2A7 " } else { "ID_2AB " }))));
    let [Some(own), Some(rest)] = new else { return None };
    let was = ["ID_2A7".to_owned(), named(rest, "R")?.replacen("ID_2AB ", "ID_2AB ID_2B7 ", 1)];
    let (mut native, mut at) = (false, [None; 2]);
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[') {
            native = name.split([']', ':']).next().unwrap_or("").trim().eq_ignore_ascii_case("native");
        }
        for (i, key) in ["U", "R"].into_iter().enumerate() {
            if native && named(line, key).is_some_and(|what| what.split_whitespace().eq(was[i].split_whitespace())) {
                at[i] = Some(n);
            }
        }
    }
    let [Some(u), Some(r)] = at else { return None };
    let mut lines: Vec<&str> = text.lines().collect();
    (lines[u], lines[r]) = (own, rest);
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Some(lines.join(end) + end)
}

/// A file made before the usual one had it, with R as a kick on a short press only while no gun is in hand: held, it is the prompt's. `None`: R is something
/// else there, or on foot, or the section is not as the usual one was.
fn kicking(text: &str) -> Option<String> {
    const KICK: &str = "key:F23";
    let (mut section, mut at, mut foot) = ("", None, false);
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[') {
            section = name.split([']', ':']).next().unwrap_or("").trim();
        } else if section.eq_ignore_ascii_case("melee") {
            if named(line, "R").is_some() {
                return None;
            }
            if named(line, "Mouse1").is_some_and(|what| what.eq_ignore_ascii_case(KICK)) {
                at = Some(n + 1);
            }
        } else if section.eq_ignore_ascii_case("foot") {
            foot |= named(line, "R").is_some_and(|what| what.eq_ignore_ascii_case(KICK));
        }
    }
    let at = at.filter(|_| foot)?;
    let mut lines: Vec<&str> = text.lines().collect();
    lines.splice(at..at, ["# A short press kicks, held it is only R, for prompts that want it held; put in by Darner.", "R = short:key:F23"]);
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Some(lines.join(end) + end)
}

/// A file made before the usual one had what hits and chokes somebody who is held on a key of its own: R held did nothing there since [`kicking`]. `None`:
/// one of the lines it takes is not as the usual one's was.
fn choking(text: &str) -> Option<String> {
    const HELD: &str = "MELEE_GRAPPLE_ATTACK MELEE_GRAPPLE_ATTACK_HOLD_ON MELEE_GRAPPLE_ATTACK_LIGHT MELEE_GRAPPLE_ATTACK_HEAVY";
    const PUNCHES: &str = "MELEE_ATTACK MELEE_ATTACK_HOLD_ON MELEE_ATTACK_LIGHT MELEE_ATTACK_HEAVY MELEE_ATTACK_COMBO";
    let changes = [
        ("native", "F23", format!("{PUNCHES} {HELD}"), format!("F23 = {PUNCHES}")),
        ("native", "F24", "PARACHUTE_SMOKE".to_owned(), format!("F24 = PARACHUTE_SMOKE {HELD}")),
        ("foot", "R", "key:F23".to_owned(), "R = key:F23 key:F24".to_owned()),
        ("melee", "Mouse1", "key:F23".to_owned(), "Mouse1 = key:F23 key:F24".to_owned()),
        ("melee", "R", "short:key:F23".to_owned(), "R = short:key:F23 short:key:F24 hold:key:F24".to_owned()),
    ];
    let (mut section, mut done) = ("", [false; 5]);
    let mut lines: Vec<&str> = Vec::new();
    for whole in text.lines() {
        let line = whole.split('#').next().unwrap_or("").trim();
        lines.push(whole);
        if let Some(name) = line.strip_prefix('[') {
            section = name.split([']', ':']).next().unwrap_or("").trim();
            continue;
        }
        for (i, (within, key, was, now)) in changes.iter().enumerate() {
            let Some(what) = named(line, key).filter(|_| section.eq_ignore_ascii_case(within)) else { continue };
            if done[i] || !what.split_whitespace().eq(was.split_whitespace()) {
                return None;
            }
            done[i] = true;
            *lines.last_mut()? = now;
        }
    }
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    done.iter().all(|d| *d).then(|| lines.join(end) + end)
}

/// What the left mouse button does in the weapon wheel, before and now. (On the pad it is all one button, and the game knows which of them it takes.)
const IN_THE_WHEEL: [&str; 2] = [
    "tap:HUD_QUICK_SELECT_QUICK_USE_RDOWN HUD_QUICK_SELECT_ENTER_MODIFY_MODE",
    "tap:HUD_QUICK_SELECT_QUICK_USE_RDOWN HUD_QUICK_SELECT_ENTER_MODIFY_MODE tap:HUD_QUICK_SELECT_CHANGE_AMMO",
];

/// A file made before the usual one changed the ammunition with the left mouse button while a weapon is customised in the wheel: the wheel's own line for
/// it takes the place of the one in `[native]`, and did not have it. `None`: that line is another, or there already.
fn changing_ammo(text: &str) -> Option<String> {
    let (mut section, mut done) = (String::new(), false);
    let mut lines: Vec<String> = Vec::new();
    for whole in text.lines() {
        let line = whole.split('#').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[') {
            section = name.split([']', ':']).next().unwrap_or("").trim().to_ascii_lowercase();
        }
        let its = named(line, "Mouse1").is_some_and(|what| what.split_whitespace().eq(IN_THE_WHEEL[0].split_whitespace()));
        if its && section == "wheel" && !done {
            done = true;
            lines.push(format!("Mouse1 = {}", IN_THE_WHEEL[1]));
        } else {
            lines.push(whole.to_owned());
        }
    }
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    done.then(|| lines.join(end) + end)
}

/// A file in which a line presses one of the keys no keyboard has (F13 to F24), which are there for the game's own actions, while `[native]` does not say
/// what that key is: with the usual one's lines for it, and which keys these were. `None`: there is none such, or the player has it another way.
fn pressed(text: &str) -> Option<(String, Vec<&'static str>)> {
    const KEYS: [&str; 12] = ["F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24"];
    fn native(text: &str) -> impl Iterator<Item = &str> {
        text.lines().skip_while(|line| !line.trim().eq_ignore_ascii_case("[native]")).skip(1).take_while(|line| !line.trim().starts_with('['))
    }
    let says = |line: &str| line.split('#').next().unwrap_or("").to_owned();
    let actions = |what: &str| what.split_whitespace().map(str::to_ascii_uppercase).collect::<Vec<_>>();
    let theirs: Vec<String> = native(text).filter_map(|line| says(line).split_once('=').map(|(_, what)| actions(what))).flatten().collect();
    let (mut keys, mut new) = (Vec::new(), Vec::new());
    for key in KEYS {
        let presses = |line: &str| {
            let line = says(line);
            let what = line.split_once('=').map_or("", |(_, what)| what);
            what.split_whitespace().any(|w| w.to_ascii_lowercase().rsplit_once("key:").is_some_and(|(_, its)| its.eq_ignore_ascii_case(key)))
        };
        // (Taken out with a `#` is said as well.)
        let said = native(text).any(|line| named(line.trim_start_matches(['#', ' ', '\t']), key).is_some());
        if said || !text.lines().any(presses) {
            continue;
        }
        let usual: Vec<&str> = native(USUAL).filter(|line| named(&says(line), key).is_some()).collect();
        let elsewhere = usual.iter().filter_map(|line| named(line, key)).flat_map(actions).any(|action| theirs.contains(&action));
        if !usual.is_empty() && !elsewhere {
            keys.push(key);
            new.extend(usual);
        }
    }
    let mut lines: Vec<&str> = text.lines().collect();
    let at = lines.iter().position(|line| line.trim().eq_ignore_ascii_case("[native]")).filter(|_| !keys.is_empty())? + 1;
    new.insert(0, "# Pressed by other lines of this file, but missing here; put back by Darner.");
    lines.splice(at..at, new);
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Some((lines.join(end) + end, keys))
}

/// Whether a key of the file's section `[native]` has an action.
fn native_has(text: &str, key: &str, action: &str) -> bool {
    let within = text.lines().skip_while(|line| !line.trim().eq_ignore_ascii_case("[native]")).skip(1);
    within.take_while(|line| !line.trim().starts_with('[')).filter_map(|line| named(line, key)).any(|what| what.split_whitespace().any(|w| w == action))
}

static BEGAN: AtomicBool = AtomicBool::new(false);

/// The keys that confirm in the game's menus, by its file as it was at the start or after the last change in the menu.
static CONFIRMS: Mutex<Keys> = Mutex::new(Keys::NONE);

/// Those of a file: the game's own key for it, and what stands for that key in menus.
fn confirming(text: &str) -> Keys {
    let (mut section, mut own, mut others) = ("", Vec::new(), Vec::new());
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('[') {
            section = name.split([']', ':']).next().unwrap_or("").trim();
        } else if let Some((key, what)) = line.split_once('=') {
            let mut what = what.split_whitespace();
            if section.eq_ignore_ascii_case("native") && what.clone().any(|w| w == "FRONTEND_ACCEPT") {
                own.push(key.trim());
            } else if section.eq_ignore_ascii_case("menu") {
                others.extend(what.find_map(|w| w.strip_prefix("key:")).map(|stands_for| (key.trim(), stands_for)));
            }
        }
    }
    let stand_ins = others.iter().filter(|(_, stands_for)| own.iter().any(|key| key.eq_ignore_ascii_case(stands_for))).map(|(key, _)| *key);
    own.iter().copied().chain(stand_ins).filter_map(pad::key).collect()
}

/// Whether one of these keys confirms in the game's menus: TrueKeys presses it there itself, and no pad shows it.
pub(crate) fn confirms(held: Keys) -> bool {
    let of = CONFIRMS.lock().unwrap_or_else(PoisonError::into_inner).and(held);
    takes_pads() && (!of.without(MOUSE).is_empty() || !of.is_empty() && pad::click_confirms())
}

/// It leaves mouse and keys alone: a panel has them, or what is pressed was for an entry of ours in the game's menu.
fn held_out() -> bool {
    crate::held_out() || crate::frame::kept()
}

/// What turns the camera while TrueKeys plays, for [`crate::aim`].
static CAMERA: truekeys_controls::darner_camera::Camera = truekeys_controls::darner_camera::Camera {
    looked: |block, now_ms| {
        // SAFETY: TrueKeys gives the block the game's look just filled.
        unsafe { crate::mouselook::looked(block as u64, now_ms) };
    },
    counts: |right, down| {
        if let Some(told) = crate::aim::told() {
            (told.counts)(right, down);
        }
    },
    taken: |radians| {
        if let Some(told) = crate::aim::told() {
            (told.taken)(radians);
        }
    },
    dropped: || {
        if let Some(told) = crate::aim::told() {
            (told.dropped)();
        }
    },
};

/// Puts TrueKeys into the game, if it is to play. (Its controls begin with the game's first picture of the interface, on the game's thread.)
///
/// # Safety
/// `base` is where the program of this build is mapped, and nothing of it runs yet.
pub(crate) unsafe fn install(base: usize, game: &Path) {
    if !on() {
        return;
    }
    if let Err(e) = begin(game) {
        tracing::warn!("keyboard and mouse: truekeys.ini could not be made ({e}); TrueKeys plays with its usual keys");
    }
    let theirs = file().and_then(|file| text_of(&file).ok());
    *CONFIRMS.lock().unwrap_or_else(PoisonError::into_inner) = confirming(theirs.as_deref().unwrap_or(USUAL));
    let Some(folder) = folder() else { return };
    crate::mouselook::watched_elsewhere(base);
    truekeys_controls::darner_camera::tell_of_camera(&CAMERA);
    truekeys_controls::darner_camera::ask_for_drones(crate::vehicle::in_a_drone);
    let folder = folder.as_os_str().encode_wide().chain([u16::from(b'\\')]).collect();
    // SAFETY: the caller's promise.
    let began = unsafe { truekeys_runtime::truekeys_start(base, folder, held_out, |line| tracing::info!("TrueKeys: {}", line.trim_end())) };
    BEGAN.store(began, Relaxed);
    if !began {
        tracing::warn!("keyboard and mouse: TrueKeys could not begin; F1 has Darner's own controls instead");
    }
}

/// What the pads read goes through TrueKeys from now on: it adds the buttons its keys press, and leaves the pad out while the keys are in use.
pub(crate) fn takes_pads() -> bool {
    BEGAN.load(Relaxed) && truekeys_controls::darner_pad::takes()
}

pub(crate) use truekeys_controls::darner_pad as pad;

/// The map is open, as TrueKeys sees it: with TrueKeys on, its hook on the map is the one that is in.
pub(crate) fn map_open() -> bool {
    BEGAN.load(Relaxed) && pad::map_open()
}

/// `text` with `value` for a name of its section `[mouse]`.
fn with(text: &str, name: &str, value: &str) -> String {
    let head = |line: &str| line.trim().starts_with('[');
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let line = format!("{name} = {value}");
    let Some(begin) = lines.iter().position(|line| line.trim().eq_ignore_ascii_case("[mouse]")) else {
        lines.extend(["[mouse]".to_owned(), line]);
        return lines.join("\n") + "\n";
    };
    let end = lines[begin + 1..].iter().position(|line| head(line)).map_or(lines.len(), |n| begin + 1 + n);
    match lines[begin + 1..end].iter().position(|line| named(line, name).is_some()) {
        Some(n) => lines[begin + 1 + n] = line,
        None => lines.insert(begin + 1, line),
    }
    lines.join("\n") + "\n"
}

fn named<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let (its, value) = line.split_once('=')?;
    its.trim().eq_ignore_ascii_case(name).then(|| value.split('#').next().unwrap_or("").trim())
}

fn value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let within = text.lines().skip_while(|line| !line.trim().eq_ignore_ascii_case("[mouse]")).skip(1);
    within.take_while(|line| !line.trim().starts_with('[')).find_map(|line| named(line, name))
}

static READ: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);

/// A line of the file's section about the mouse, as the menu shows it.
pub fn mouse(name: &str) -> Option<String> {
    seen(|text| value(text.unwrap_or(USUAL), name).or_else(|| value(USUAL, name)).map(str::to_owned))
}

/// What the file says, read twice a second at the most.
fn seen<T>(what: impl FnOnce(Option<&str>) -> T) -> T {
    // (The menu asks in every frame while it is open.)
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    if read.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_millis(500)) {
        *read = Some((Instant::now(), file().and_then(|file| text_of(&file).ok())));
    }
    what(read.as_ref().and_then(|(_, text)| text.as_deref()))
}

/// The key of a row of the menu's list, as the file names it.
pub fn key_of(row: &str) -> Option<String> {
    seen(|text| rows::key_in(text.unwrap_or(USUAL), row)).map(pad::key_name)
}

/// The key Windows tells of (`vk`) for that row; what it did until now goes to the row's old key. The game has it within a second. Says the key's name.
pub fn set_key(row: &str, vk: u8) -> Result<(String, PathBuf), String> {
    put(row, rows::taken(vk)?)
}

fn put(row: &str, key: u16) -> Result<(String, PathBuf), String> {
    let file = file().ok_or("there is no folder for truekeys.ini")?;
    if let Some(text) = rows::changed(&now_in(&file)?, row, key)? {
        save_keys(&file, &text)?;
    }
    Ok((pad::key_name(key), file))
}

/// The file with other keys in it.
fn save_keys(file: &Path, text: &str) -> Result<(), String> {
    crate::mnk::save_atomic(file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    *CONFIRMS.lock().unwrap_or_else(PoisonError::into_inner) = confirming(text);
    *READ.lock().unwrap_or_else(PoisonError::into_inner) = None;
    Ok(())
}

/// Every key the file gives something to do, and what. (Keys by the numbers the file's names stand for: [`pad::key_code`].)
pub fn keys() -> BTreeMap<u16, Vec<Does>> {
    seen(|text| keys_in(text.unwrap_or(USUAL)))
}

/// The same for a file with this text.
pub fn keys_in(text: &str) -> BTreeMap<u16, Vec<Does>> {
    does::all(text)
}

/// The file's name for a key.
pub fn key_name(key: u16) -> String {
    pad::key_name(key)
}

/// Whether that key can trade places with another one.
pub fn can_move(key: u16) -> bool {
    u8::try_from(key).is_ok_and(|vk| rows::taken(vk) == Ok(key))
}

/// The two keys in each other's place in the whole file. The game has it within a second.
pub fn trade(one: u16, two: u16) -> Result<PathBuf, String> {
    let file = file().ok_or("there is no folder for truekeys.ini")?;
    trade_in(&file, one, two)?;
    Ok(file)
}

fn trade_in(file: &Path, one: u16, two: u16) -> Result<(), String> {
    if !can_move(one) || !can_move(two) {
        return Err(format!("{} and {} cannot trade places", pad::key_name(one), pad::key_name(two)));
    }
    if one == two {
        return Ok(());
    }
    save_keys(file, &rows::after_trade(&now_in(file)?, one, two))
}

/// The row's usual key again; what that key does now goes to the row's present one. Says the key's name.
pub fn reset_key(row: &str) -> Result<(String, PathBuf), String> {
    let key = rows::key_in(USUAL, row).ok_or("TrueKeys has no key for that.")?;
    put(row, key)
}

/// The file's text, or the usual one's where there is none.
fn now_in(file: &Path) -> Result<String, String> {
    match text_of(file) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(USUAL.to_owned()),
        // (It is not written over.)
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// Whether TrueKeys plays, and its file has that key anywhere.
pub(crate) fn uses(key: u8) -> bool {
    on() && seen(|text| names(text.unwrap_or(USUAL), key))
}

fn names(text: &str, key: u8) -> bool {
    let words = |line: &str| {
        let mut words = line.split('#').next().unwrap_or("").split(|c: char| !c.is_alphanumeric() && c != '_');
        words.any(|word| crate::mnk::key(word) == Some(key))
    };
    text.lines().filter(|line| !line.trim_start().starts_with([';', '['])).any(words)
}

/// Changes such a line; the game has it within a second.
pub fn set_mouse(name: &str, value: &str) -> Result<PathBuf, String> {
    let file = file().ok_or("there is no folder for truekeys.ini")?;
    let text = now_in(&file)?;
    *READ.lock().unwrap_or_else(PoisonError::into_inner) = None;
    crate::mnk::save_atomic(&file, &with(&text, name, value)).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(file)
}

/// The usual keys and options again; what the player had is kept beside the file.
pub fn reset() -> Result<PathBuf, String> {
    let file = file().ok_or("there is no folder for truekeys.ini")?;
    crate::mnk::keep_old(&file, USUAL).map_err(|e| format!("what truekeys.ini says now cannot be kept: {e}"))?;
    *READ.lock().unwrap_or_else(PoisonError::into_inner) = None;
    crate::mnk::save_atomic(&file, USUAL).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_known_which_keys_are_taken() {
        const END: u8 = 0x23;
        const PAGE_UP: u8 = 0x21;
        assert!(names(USUAL, PAGE_UP), "it moves between the tabs of the game's menus");
        assert!(!names(USUAL, END), "the usual keys leave it to `darner-pc` (`panels::for_vipt`)");
        assert!(names("[native]\nEnd = JUMP\n", END) && names("[keys]\naim = LShift+End # ADS\n", END));
        assert!(!names("[end]\n# End = JUMP\n;End = JUMP\nQ = JUMP # not End\n", END));
    }

    #[test]
    fn it_plays_unless_the_player_wants_something_else() {
        assert!(plays(None, false) && plays(Some("truekeys"), false) && plays(Some(""), false));
        assert!(!plays(Some(" Darner "), false) && !plays(None, true) && !plays(Some("truekeys"), true));
    }

    #[test]
    fn two_keys_trade_places_in_the_file_and_back() {
        let folder = std::env::temp_dir().join(format!("darner-trade-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(FILE);
        let [f, u, esc] = ["F", "U", "Esc"].map(|name| pad::key_code(name).unwrap());
        let does = |key| keys_in(&text_of(&file).unwrap()).remove(&key).unwrap();
        // (There is no file yet: it is made from the usual one.)
        let before = [f, u].map(|key| keys_in(USUAL).remove(&key).unwrap());
        assert_ne!(before[0], before[1]);
        trade_in(&file, f, u).unwrap();
        assert_eq!([u, f].map(does), before);
        // One that stays as it is changes nothing, on either side.
        let kept = text_of(&file).unwrap();
        assert!(trade_in(&file, f, esc).is_err() && trade_in(&file, esc, f).is_err() && trade_in(&file, f, 0x100).is_err());
        assert_eq!(text_of(&file).unwrap(), kept);
        trade_in(&file, f, u).unwrap();
        assert_eq!(text_of(&file).unwrap(), USUAL);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_menu_changes_a_line_of_the_mouses_and_nothing_else() {
        let new = with(USUAL, "sensitivity", "2.50");
        assert_eq!((value(USUAL, "sensitivity"), value(&new, "sensitivity")), (Some("1.0"), Some("2.50")));
        let differ: Vec<_> = USUAL.lines().zip(new.lines()).filter(|(a, b)| a != b).collect();
        assert_eq!(differ, [("sensitivity = 1.0", "sensitivity = 2.50")]);
        assert_eq!(USUAL.lines().count(), new.lines().count());
        // (A name that is also in another section, and one that is not there yet.)
        let text = "[options]\nx = 1\n[mouse]\n# x = 5\n[groups]\nx = 2\n";
        assert_eq!(value(text, "x"), None);
        assert_eq!(with(text, "x", "3"), "[options]\nx = 1\n[mouse]\nx = 3\n# x = 5\n[groups]\nx = 2\n");
        assert_eq!(value(&with("a = 1", "x", "3"), "x"), Some("3"));
    }

    #[test]
    fn the_log_says_how_a_file_differs_from_the_usual_one() {
        assert_eq!(unlike(USUAL), None);
        assert_eq!(unlike(&with(USUAL, "sensitivity", "2.50").replace('\n', "\r\n")), None, "the mouse is the player's");
        let map = USUAL.lines().find(|line| line.starts_with("M = MAP")).expect("the map's key");
        let total = lines_of(USUAL).len();
        assert!(total > 50, "{total}");
        // One of the key's lines, the others are there: it says something else.
        for other in ["", "M = SOMETHING"] {
            assert_eq!(unlike(&USUAL.replacen(map, other, 1)).as_deref(), Some(&*format!("of its {total} keys 0 are missing and 1 say something else ([native] m)")));
        }
        // Without any it is missing.
        let gone: String = USUAL.lines().filter(|line| !line.starts_with("M =")).map(|line| format!("{line}\n")).collect();
        assert!(unlike(&gone).is_some_and(|how| how.contains("[native] m") && how.ends_with(") and 0 say something else")), "{:?}", unlike(&gone));
        let empty = unlike("").expect("everything is missing");
        assert!(empty.contains(&format!("{total} are missing (")) && empty.contains(" …)") && empty.len() < 600, "{empty}");
    }

    #[test]
    fn a_file_from_before_gets_its_boost() {
        // The usual one as it was, with a player's own change in it.
        let before: String = with(USUAL, "sensitivity", "2.50")
            .lines()
            .filter(|l| *l != "B = VEH_CAR_BOOST VEH_HORN" && *l != "G = VEH_HORN INTERACT_LOCKON_POS INTERACT_POS" && *l != "G = key:G INTERACT_LOCKON_POS INTERACT_POS")
            .map(|l| format!("{l}\r\n"))
            .collect::<String>()
            .replace("H = VEH_HEADLIGHT_NEXT", "G = VEH_HORN\r\nH = VEH_HEADLIGHT_NEXT");
        assert!(native_has(&before, "G", "VEH_HORN") && !before.contains("VEH_CAR_BOOST VEH_HORN"));
        let after = boosting(&before).expect("it is put in");
        let new: Vec<_> = after.lines().filter(|l| !before.lines().any(|b| b == *l)).collect();
        assert_eq!((new.len(), new[1]), (2, "B = VEH_CAR_BOOST VEH_HORN"), "{new:?}");
        assert_eq!(after.lines().count(), before.lines().count() + 3);
        assert_eq!(value(&after, "sensitivity"), Some("2.50"));
        assert!(after.lines().skip_while(|l| *l != "[vehicle]").nth(2) == Some("B = VEH_CAR_BOOST VEH_HORN") && !after.replace("\r\n", "").contains('\n'));
        // Once. And who says something about it is left alone, as is who has no such key.
        assert_eq!((boosting(&after), boosting(USUAL)), (None, None));
        assert_eq!(boosting("[native]\nN = VEH_CAR_BOOST # nitro\n[vehicle]\nLShift = VEH_CAR_BOOST VEH_HORN\n"), None);
        assert_eq!(boosting("[native]\nN = VEH_CAR_BOOST\n[vehicle]\nn =\n"), None);
        assert_eq!(boosting("[native]\nG = VEH_HORN\n[vehicle]\n"), None);
        assert_eq!(boosting("[native]\nN = VEH_CAR_BOOST\n[foot]\n"), None);
        // His own key for it.
        let own = boosting("[native]\nN = PHONE VEH_CAR_BOOST\n[vehicle]\nA = @STEER_LEFT\n").unwrap();
        assert!(own.starts_with("[native]\nN = PHONE VEH_CAR_BOOST\n[vehicle]\n# Nitro") && own.ends_with("\nN = VEH_CAR_BOOST VEH_HORN\nA = @STEER_LEFT\n"), "{own}");
    }

    /// The usual file without the Photo Studio's four on I J K L, which came with TrueKeys 0.6.3.
    fn before_photo() -> String {
        let mut photo = false;
        let lines = USUAL.lines().filter(move |l| {
            if l.starts_with('[') {
                photo = l.starts_with("[photo");
            }
            !photo
        });
        lines.map(|l| format!("{l}\n")).collect()
    }

    /// The usual file as it was with the right stick on foot alone.
    fn on_foot_alone() -> String {
        let old = before_photo();
        let without = old.lines().filter(|l| !l.contains("@RS_"));
        without.flat_map(|l| std::iter::once(l).chain(STICK_ON_FOOT.into_iter().filter(move |_| l == "[foot]"))).map(|l| format!("{l}\r\n")).collect()
    }

    #[test]
    fn a_file_from_before_has_the_right_stick_everywhere() {
        let before = with(&on_foot_alone(), "sensitivity", "2.50").replace("\r\n", "\n").replace('\n', "\r\n");
        let after = sticking(&before).expect("it is put in");
        assert_eq!(value(&after, "sensitivity"), Some("2.50"));
        assert!(lines_of(&after) == lines_of(&before_photo()) && !after.replace("\r\n", "").contains('\n'));
        // Once, and not in the usual one.
        assert_eq!((sticking(&after), sticking(USUAL)), (None, None));
        // Who has changed one of the keys, or uses one for something else as well, or has such groups, is left alone.
        assert_eq!(sticking(&before.replace(STICK_ON_FOOT[0], "J = PHONE")), None);
        for own in ["[car]\nl = PHONE\n", "[foot]\nX = tap:key:L\n", "[options]\npressure_key = K\n", "[groups]\n@RS_UP = LOOK_UD*-1\n"] {
            assert_eq!(sticking(&format!("{before}{own}")), None, "{own}");
        }
        // One from before all of them gets there in the same start.
        let first: String = before.lines().filter(|l| !l.contains("SCRIPT_RIGHT_AXIS_")).map(|l| format!("{l}\n")).collect();
        assert!(sticking(&turning(&first).unwrap()).is_some_and(|text| lines_of(&text) == lines_of(&before_photo())));
    }

    #[test]
    fn a_file_from_before_gets_a_key_that_loots() {
        let before: String = USUAL.lines().filter(|l| !l.starts_with("Y = key:F22")).map(|l| format!("{l}\r\n")).collect();
        let after = looting(&before).expect("it is put in");
        assert!(lines_of(&after) == lines_of(USUAL) && !after.replace("\r\n", "").contains('\n'));
        assert_eq!((looting(&after), looting(USUAL)), (None, None));
        // Who took it out, has Y for something, a key of their own that loots, or another E is left alone.
        for own in ["Y =", "Y = PHONE", "F6 = key:F22", "E = key:F22"] {
            assert_eq!(looting(&before.replace("[foot]\r\n", &format!("[foot]\r\n{own}\r\n"))), None, "{own}");
        }
        assert_eq!(looting(&before.replace("[common]\r\n", "[common]\r\nY = PHONE\r\n")), None);
        assert_eq!(looting("[foot]\nW = MOVE_UP_ONLY\n"), None);
    }

    #[test]
    fn a_file_from_before_gets_keys_for_a_drone() {
        let mut drone = false;
        let before: String = USUAL.lines().filter(|l| { if l.starts_with('[') { drone = l.starts_with("[drone"); } !drone }).map(|l| format!("{l}\r\n")).collect();
        let after = droning(&before).expect("they are put in");
        assert!(lines_of(&after) == lines_of(USUAL) && !after.replace("\r\n", "").contains('\n'));
        assert_eq!((droning(&after), droning(USUAL)), (None, None));
        // Who flies helicopters with keys of their own is left alone.
        assert_eq!(droning(&before.replace("Num8 = @PITCH_DOWN", "W = @PITCH_DOWN")), None);
        assert_eq!(droning("[foot]\nW = MOVE_UP_ONLY\n"), None);
    }

    #[test]
    fn a_file_from_before_gets_keys_for_the_right_stick() {
        let before: String = with(&on_foot_alone(), "sensitivity", "2.50").lines().filter(|l| !l.contains("SCRIPT_RIGHT_AXIS_")).map(|l| format!("{l}\r\n")).collect();
        let after = turning(&before).expect("they are put in");
        let new: Vec<_> = after.lines().filter(|l| !before.lines().any(|b| b == *l)).collect();
        assert_eq!(new.iter().skip(1).map(|l| &l[..4]).collect::<Vec<_>>(), ["J = ", "L = ", "I = ", "K = "], "{new:?}");
        assert_eq!((after.lines().count(), value(&after, "sensitivity")), (before.lines().count() + 5, Some("2.50")));
        assert!(after.lines().skip_while(|l| *l != "[foot]").nth(2).unwrap().starts_with("J = SCRIPT_RIGHT_AXIS_X*-1 ") && !after.replace("\r\n", "").contains('\n'));
        // Once, and not in the usual one.
        assert_eq!((turning(&after), turning(USUAL)), (None, None));
        // Who has something on one of the keys, or a key for the stick, is left alone.
        for own in ["[common]\nj = PHONE\n", "[foot]\nJ =\n", "[options]\npressure_key = K\n", "[foot]\nX = tap:key:L\n", "[foot]\nLShift+I = PHONE\n", "[foot]\nN = SCRIPT_RIGHT_AXIS_X\n", "[foot]\nN = pad:RS_LEFT\n"] {
            assert_eq!(turning(&format!("[foot]\nW = MOVE_UP_ONLY\n{own}")), None, "{own}");
        }
        assert_eq!(turning("[vehicle]\nW = VEH_ACCELERATE\n"), None);
        // (Its other sections' names for the wheel's stick are none of this.)
        assert!(turning("[foot : common]\nW = tap:HUD_QUICK_SELECT_RIGHT_AXIS_Y # J\n").is_some());
    }

    #[test]
    fn a_file_from_before_plays_the_arcades_games() {
        let was = |line: &str| line.split(" MINIGAME_ROTATE_RIGHT_STICK_").next().unwrap().to_owned();
        let old = |line: &str| if line.contains("SCRIPT_RIGHT_AXIS_") { was(line) } else { line.to_owned() };
        let usual = on_foot_alone();
        let before: String = usual.lines().map(|l| old(l) + "\r\n").collect();
        assert_eq!(before.lines().zip(usual.lines()).filter(|(a, b)| a != b).count(), 4);
        let after = playing(&before).expect("they are put in");
        assert!(after.lines().eq(usual.lines()) && !after.replace("\r\n", "").contains('\n'));
        // Once, and not where the player has something of their own on the key.
        assert_eq!((playing(&after), playing("[foot]\nJ = PHONE\nL = SCRIPT_RIGHT_AXIS_X\n")), (None, None));
        // All six axes both ways.
        for axis in ["ROTATE_RIGHT_STICK_X", "ROTATE_RIGHT_STICK_Y", "TOPDOWN_AIM_LR", "TOPDOWN_AIM_UD", "ARCADE_HUNTER_CROSSHAIR_X", "ARCADE_HUNTER_CROSSHAIR_Y"] {
            let of = |end: &str| USUAL.lines().filter(|l| !l.starts_with('#') && l.split_whitespace().any(|w| w == format!("MINIGAME_{axis}{end}"))).count();
            assert_eq!((of(""), of("*-1")), (1, 1), "{axis}");
        }
    }

    #[test]
    fn a_file_from_before_answers_at_the_wheel() {
        let own = with(USUAL, "sensitivity", "2.50");
        let before = own.replace("G = VEH_HORN INTERACT_LOCKON_POS INTERACT_POS", "G = VEH_HORN");
        assert_ne!(before, own);
        assert_eq!(answering(&before), Some(own.clone()));
        // Once, not in the usual one, and only the horn's own line at the wheel.
        assert_eq!((answering(&own), answering(USUAL)), (None, None));
        assert_eq!(answering("[native]\nG = VEH_HORN\n[vehicle]\nG = VEH_HORN PHONE\nN = VEH_HORN\n[foot]\nG = VEH_HORN\n"), None);
        // With the nitro key put in just before.
        let new = answering(&boosting("[native]\nG = VEH_HORN\nB = VEH_CAR_BOOST\n[vehicle]\nA = @STEER_LEFT\n").unwrap()).unwrap();
        assert!(new.contains("\nG = VEH_HORN INTERACT_LOCKON_POS INTERACT_POS\n"), "{new}");
    }

    /// The usual one as it was before what chokes had a key of its own.
    fn before_choking(text: &str) -> String {
        let held = " MELEE_GRAPPLE_ATTACK MELEE_GRAPPLE_ATTACK_HOLD_ON MELEE_GRAPPLE_ATTACK_LIGHT MELEE_GRAPPLE_ATTACK_HEAVY";
        let was = text.replace(&format!("F24 = PARACHUTE_SMOKE{held}"), "F24 = PARACHUTE_SMOKE").replace("MELEE_ATTACK_LIGHT MELEE_ATTACK_HEAVY MELEE_ATTACK_COMBO", &format!("MELEE_ATTACK_LIGHT MELEE_ATTACK_HEAVY MELEE_ATTACK_COMBO{held}"));
        was.replace("R = short:key:F23 short:key:F24 hold:key:F24", "R = short:key:F23").replace("key:F23 key:F24", "key:F23")
    }

    #[test]
    fn a_file_from_before_changes_the_ammunition_in_the_wheel() {
        let bare = |text: &str| text.lines().map(|l| l.split('#').next().unwrap_or("").trim().to_owned()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
        assert!(USUAL.contains(IN_THE_WHEEL[1]));
        assert_eq!(changing_ammo(USUAL), None);
        let before = USUAL.replace(IN_THE_WHEEL[1], IN_THE_WHEEL[0]);
        assert_eq!(bare(&changing_ammo(&before).expect("the wheel's line")), bare(USUAL));
        // Not where the player has another line there.
        assert_eq!(changing_ammo(&before.replace(IN_THE_WHEEL[0], "PHONE")), None);
    }

    #[test]
    fn a_row_has_its_usual_key_again() {
        let usual = rows::key_in(USUAL, "jump_on_foot").expect("a key");
        let changed = rows::changed(USUAL, "jump_on_foot", 0x74).unwrap().expect("another key");
        assert_eq!(rows::key_in(&changed, "jump_on_foot"), Some(0x74));
        let back = rows::changed(&changed, "jump_on_foot", usual).unwrap().expect("the usual one");
        assert_eq!(rows::key_in(&back, "jump_on_foot"), Some(usual));
    }

    #[test]
    fn a_file_from_before_chokes_with_r_held() {
        let own = with(USUAL, "sensitivity", "2.50");
        let before = before_choking(&own);
        assert_ne!(before, own);
        assert_eq!(choking(&before), Some(own.clone()));
        assert_eq!((choking(&own), choking(USUAL)), (None, None));
        // Not where the player has something of their own on one of these keys.
        for (was, theirs) in [("R = short:key:F23", "R = PHONE"), ("Mouse1 = key:F23", "Mouse1 = PHONE"), ("F24 = PARACHUTE_SMOKE", "F24 = PHONE"), ("R = short:key:F23", "")] {
            let theirs = before.replacen(was, theirs, 1);
            assert!(theirs != before && choking(&theirs).is_none(), "{was}");
        }
        // One from before the kick had its short press, all in one go.
        let older = before.replace("R = short:key:F23\r\n", "").replace("R = short:key:F23\n", "");
        assert!(choking(&kicking(&older).expect("the kick")).is_some_and(|text| text.contains("hold:key:F24")));
    }

    #[test]
    fn a_file_from_before_has_the_trunk_on_a_key_of_its_own_and_kicks_on_a_short_press() {
        let own = before_choking(&with(USUAL, "sensitivity", "2.50"));
        let bare = |text: &str| text.lines().filter(|l| !l.trim_start().starts_with('#')).map(str::to_owned).collect::<Vec<_>>();
        let old: Vec<String> = own.lines().filter(|l| *l != "U = ID_2A7 ID_2B7" && *l != "R = short:key:F23").map(|l| l.replace("R = ID_2AB ", "R = ID_2A7 ID_2AB ID_2B7 ")).collect();
        assert_eq!(old.len() + 2, own.lines().count());
        let before = old.join("\r\n") + "\r\n";
        let after = kicking(&trunk(&before).expect("the trunk")).expect("the kick");
        assert_eq!(bare(&after), bare(&own));
        assert!(!after.replace("\r\n", "").contains('\n'));
        // Once, and not in the usual one.
        assert_eq!((trunk(&after), kicking(&after), trunk(USUAL), kicking(USUAL)), (None, None, None, None));
        // Not where the player has something of their own on these keys.
        for theirs in ["[foot]\nU = PHONE\n", "[foot]\nX = key:U\n", "[options]\nmenu_key = u\n"] {
            assert_eq!(trunk(&(before.clone() + theirs)), None, "{theirs}");
        }
        assert_eq!(trunk(&before.replace("R = ID_2A7 ID_2AB ", "R = ID_2A7 PHONE ")), None);
        assert_eq!(kicking("[foot]\nR = key:F23\n[melee : -]\nMouse1 = key:F23\nR = PHONE\n"), None);
        assert_eq!(kicking("[foot]\nR = PHONE\n[melee : -]\nMouse1 = key:F23\n"), None);
    }

    #[test]
    fn a_file_from_before_stows_a_bag_with_the_trunks_key() {
        let own = with(USUAL, "sensitivity", "2.50");
        let before = own.replace("U = ID_2A7 ID_2B7", "U = ID_2A7").replace("R = ID_2AB ", "R = ID_2AB ID_2B7 ");
        assert_ne!(before, own);
        assert_eq!(stowing(&before), Some(own.clone()));
        // Once, not in the usual one, and not where the player has something of their own on either key.
        assert_eq!((stowing(&own), stowing(USUAL)), (None, None));
        for (was, theirs) in [("U = ID_2A7", "U = ID_2A7 PHONE"), ("U = ID_2A7", "K = ID_2A7"), ("R = ID_2AB ", "R = PHONE ")] {
            assert_eq!(stowing(&before.replace(was, theirs)), None, "{theirs}");
        }
    }

    #[test]
    fn a_key_that_a_line_presses_gets_its_own_line_back() {
        let own = with(USUAL, "sensitivity", "2.50");
        let is = |line: &str, key: &str| named(line.split('#').next().unwrap_or(""), key).is_some();
        let without = |text: &str, key: &str| text.lines().filter(|l| !is(l, key)).map(|l| format!("{l}\r\n")).collect::<String>();
        // E presses F21 on foot, and nothing says what that is.
        let before = without(&own, "F21");
        let (after, keys) = pressed(&before).expect("it is put back");
        assert_eq!(keys, ["F21"]);
        assert!(native_has(&after, "F21", "PICKUP") && !after.replace("\r\n", "").contains('\n'));
        assert_eq!((after.lines().count(), value(&after, "sensitivity")), (before.lines().count() + 2, Some("2.50")));
        // All lines of a key that has several, and of two keys.
        let (after, keys) = pressed(&without(&before, "F22")).expect("both");
        assert_eq!(keys, ["F21", "F22"]);
        assert_eq!(lines_of(&after), lines_of(&own));
        // Once, and not in the usual one.
        assert_eq!((pressed(&after), pressed(USUAL)), (None, None));
        // Not where nobody presses it, where the player emptied it or took it out with a #, or has what it does on another key.
        assert_eq!(pressed("[native]\nE = PHONE\n[foot]\nE = PICKUP # key:F21\n"), None);
        for theirs in ["F21 =", "f21 = PHONE", "# F21 = PICKUP", "Y = PICKUP"] {
            assert_eq!(pressed(&before.replacen("\n[native]\r\n", &format!("\n[native]\r\n{theirs}\r\n"), 1)), None, "{theirs}");
        }
        // Nor without that section, or for a key the usual one has nothing on.
        assert_eq!(pressed("[foot]\nE = key:F21\n"), None);
        assert_eq!(pressed("[native]\nQ = PHONE\n[foot]\nE = key:F12\n"), None);
        let (after, _) = pressed("[native]\nQ = PHONE\n[foot]\nE = short(0-80):key:f21 hold:key:F12\n").unwrap();
        assert!(after.ends_with("\nF21 = PICKUP\nQ = PHONE\n[foot]\nE = short(0-80):key:f21 hold:key:F12\n"), "{after}");
    }

    #[test]
    fn the_keys_that_confirm_are_the_files() {
        let of = |text: &str| confirming(text).iter().collect::<Vec<_>>();
        // The left button, Enter, Space.
        assert_eq!(of(USUAL), [0x01, 0x0D, 0x20]);
        assert_eq!(of("[native]\nE = JUMP FRONTEND_ACCEPT # so\n[menu : -]\nenter = key:e\nMouse1 = key:Space\nWheelUp = key:E\n[foot]\nQ = key:E\n"), [0x0D, 0x45]);
        assert!(of("[native]\nSpace = JUMP\n[menu]\nEnter = key:Space\n").is_empty());
    }

    #[test]
    fn a_file_from_before_leans_with_the_actions_for_it() {
        let own = with(USUAL, "sensitivity", "2.50").replace("\r\n", "\n");
        let before = own.replace("Num8 = @LEAN_FORWARD", "Num8 = pad:LS_UP").replace("Num5 = @LEAN_BACK", "Num5 = pad:LS_DOWN   # back");
        assert_ne!(before, own);
        assert_eq!(leaning(&before.replace('\n', "\r\n")), Some(own.replace('\n', "\r\n")));
        // Once, not in the usual one, and only what was the usual one's.
        assert_eq!((leaning(&own), leaning(USUAL)), (None, None));
        let groups = "[groups]\n@LEAN_FORWARD = A\n@LEAN_BACK = B\n";
        assert_eq!(leaning(&format!("{groups}[vehicle]\nNum8 = PHONE\nX = pad:LS_UP\n[foot]\nNum8 = pad:LS_UP\n")), None);
        assert_eq!(leaning("[vehicle]\nNum8 = pad:LS_UP\n"), None);
        let new = leaning(&format!("{groups}[motorbike : vehicle]\nnum8 = PAD:LS_UP\n")).unwrap();
        assert!(new.ends_with("[motorbike : vehicle]\nNum8 = @LEAN_FORWARD\n"), "{new}");
    }

    #[test]
    fn the_first_file_is_the_players_own_or_turns_as_before() {
        assert_eq!(first(None, None), USUAL);
        assert_eq!(first(Some("theirs".into()), Some((0.0015, true))), "theirs");
        let text = first(None, Some((0.0014, true)));
        assert_eq!((value(&text, "sensitivity"), value(&text, "invert_y")), (Some("2.00"), Some("true")));
    }
}
