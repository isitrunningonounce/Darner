//! TrueKeys (`native/truekeys`, by FiveNine): what the keyboard and the mouse do unless the player wants Darner's own controls ([`crate::mnk`]).
//! It gives the engine its own actions, by the player's state, and draws the keys in the prompts. Here is what it needs of this program: when it
//! plays, its file, and the pads, which it takes from [`crate::engine`] ([`Pad`]).
//!
//! Its keys are in `truekeys.ini` in Darner's folder, which it reads again within a second of a change. Darner's own controls are off meanwhile: both
//! would answer the same key, and hook the same places.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use darner_core::text::read as text_of;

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
        return Ok(());
    }
    let beside = text_of(&game.join(FILE)).ok();
    tracing::info!(file = %file.display(), taken_over = beside.is_some(), "keyboard and mouse: truekeys.ini is made");
    crate::mnk::save_first(&file, &first(beside, crate::mnk::look_before()))
}

static BEGAN: AtomicBool = AtomicBool::new(false);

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
    let Some(folder) = folder() else { return };
    crate::mouselook::watched_elsewhere(base);
    truekeys_controls::darner_camera::tell_of_camera(&CAMERA);
    let folder = folder.as_os_str().encode_wide().chain([u16::from(b'\\')]).collect();
    // SAFETY: the caller's promise.
    let began = unsafe { truekeys_runtime::truekeys_start(base, folder, crate::held_out, |line| tracing::info!("TrueKeys: {}", line.trim_end())) };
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
    // (The menu asks in every frame while it is open.)
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    if read.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_millis(500)) {
        *read = Some((Instant::now(), file().and_then(|file| text_of(&file).ok())));
    }
    let text = read.as_ref().and_then(|(_, text)| text.as_deref());
    value(text.unwrap_or(USUAL), name).or_else(|| value(USUAL, name)).map(str::to_owned)
}

/// Changes such a line; the game has it within a second.
pub fn set_mouse(name: &str, value: &str) -> Result<PathBuf, String> {
    let file = file().ok_or("there is no folder for truekeys.ini")?;
    let text = match text_of(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => USUAL.to_owned(),
        // (It is not written over.)
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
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
    fn it_plays_unless_the_player_wants_something_else() {
        assert!(plays(None, false) && plays(Some("truekeys"), false) && plays(Some(""), false));
        assert!(!plays(Some(" Darner "), false) && !plays(None, true) && !plays(Some("truekeys"), true));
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
    fn the_first_file_is_the_players_own_or_turns_as_before() {
        assert_eq!(first(None, None), USUAL);
        assert_eq!(first(Some("theirs".into()), Some((0.0015, true))), "theirs");
        let text = first(None, Some((0.0014, true)));
        assert_eq!((value(&text, "sensitivity"), value(&text, "invert_y")), (Some("2.00"), Some("true")));
    }
}
