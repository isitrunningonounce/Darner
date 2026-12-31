//! VODKA (a larp-based host) has a keyboard and mouse mode of its own: a pretend controller from the
//! keys, mouse look, its own game-action bindings and key prompts. They change the same places in
//! the game as truekeys, so with truekeys they have to be off. One line of VODKA's bindings file
//! does that: `Enabled = 0`.
//!
//! The installer's VODKA option writes that line into the game folder's `bindings.ini` (where VODKA
//! keeps it unless told otherwise) and puts `vodka = on` in truekeys.ini. VODKA's launcher can use
//! another file (a path picked in its settings, or its data folder's when the game folder isn't
//! writable); it always hands the game the file it uses in `LARP_MNK_BINDINGS`. Started another way
//! (Americas Launcher runs vodka.exe itself), there is no such variable and VODKA looks beside its
//! own exe first ([`own_files`]). So at start the plug-in reads the file VODKA uses: with `vodka = on`
//! and the mode still on there, it writes the line and asks for one restart (VODKA reads the file
//! before any game DLL runs). Without `vodka = on` it only says in the log that the two fight.
//!
//! The edit: the last `Enabled` line (VODKA takes the last) becomes `Enabled = 0`, with a comment
//! holding the line that was there (`# truekeys; before: Enabled = 1`), or a new first line when
//! there was none (`before: not set`). VODKA drops everything after a `#`. Putting back restores
//! the old line exactly; with `vodka = off` again the plug-in does that itself. The installer
//! (installer/src/vodka.rs) writes and undoes the same lines.

use alloc::string::String;
use alloc::vec::Vec;

#[path = "vodka_ini.rs"]
mod bindings;
use bindings::{flag, flat_profile, mode_on, switch_back, switch_off, MAX_BINDINGS};

// read_file can return None on error or a short buffer after a partial read.
// Never round-trip a lossy decoding through a player's settings file.
fn bindings_text(bytes: Option<&[u8]>, size: Option<u64>) -> Option<&str> {
    match (bytes, size) {
        // An absent file can only be created, never replaced.
        (None, None) => Some(""),
        (Some(raw), Some(n)) if raw.len() as u64 == n && raw.len() <= MAX_BINDINGS && !raw.contains(&0) => {
            core::str::from_utf8(raw).ok()
        }
        _ => None,
    }
}

fn fits(text: &str) -> bool {
    text.len() <= MAX_BINDINGS
}

/// Where VODKA looks for its bindings file without `LARP_MNK_BINDINGS`, in its order (its
/// `resolve_bindings_path`): the folder above a `bin` one, its exe's folder, then `larp` in its data
/// folder. Empty when the host's exe isn't VODKA's: another host's file is left alone.
pub fn own_files(exe: &[u16], data: Option<&[u16]>) -> Vec<Vec<u16>> {
    let sep = |c: &u16| *c == u16::from(b'\\') || *c == u16::from(b'/');
    let low = |s: &[u16]| String::from_utf16_lossy(s).to_ascii_lowercase();
    let Some(cut) = exe.iter().rposition(sep) else { return Vec::new() };
    let name = low(&exe[cut + 1..]);
    if !matches!(name.as_str(), "vodka.exe" | "vodka-continued.exe") {
        return Vec::new();
    }
    let dir = &exe[..cut];
    let file = |dir: &[u16], tail: &str| dir.iter().copied().chain(tail.encode_utf16()).collect::<Vec<u16>>();
    let mut out = Vec::new();
    if let Some(up) = dir.iter().rposition(sep).filter(|&i| low(&dir[i + 1..]) == "bin") {
        out.push(file(&dir[..up], "\\bindings.ini"));
    }
    out.push(file(dir, "\\bindings.ini"));
    // Do not infer a writable data file relative to the launcher's working directory.
    let absolute = |d: &&[u16]| {
        let Ok(s) = String::from_utf16(d) else { return false };
        let b = s.as_bytes();
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
            && !s[3..].contains([':', '\0']) && !s[3..].split(['\\', '/']).any(|part| part.ends_with(['.', ' ']))
    };
    if let Some(d) = data.filter(absolute) {
        let end = d.iter().rposition(|c| !sep(c)).map_or(0, |i| i + 1);
        out.push(file(&d[..end], "\\larp\\bindings.ini"));
    }
    out
}

/// A generic bindings.ini or an invalid Enabled setting is not enough evidence.
fn stock_bindings(text: &str) -> bool {
    let (mut aim, mut controls) = (false, false);
    for line in text.trim_start_matches('\u{feff}').lines() {
        let code = line.split('#').next().unwrap_or("").trim();
        let Some((name, value)) = code.split_once('=') else { continue };
        let key = name.trim();
        if flag(value).is_none() {
            if key.eq_ignore_ascii_case("Enabled") {
                return false;
            }
            continue;
        }
        aim |= key.eq_ignore_ascii_case("NativeAim");
        controls |= ["KeyboardDriving", "NativeActions", "AircraftTenkeyless", "WheelWeaponSwitch"]
            .iter().any(|k| key.eq_ignore_ascii_case(k));
    }
    aim && controls
}

fn disabled(mnk: Option<&str>, mousse: Option<&str>) -> bool {
    mnk.and_then(flag) == Some(false) || matches!(mousse, Some("keys" | "pad"))
}

/// Fall through only on a confirmed missing file. An inaccessible higher
/// priority file is not permission to change a different profile.
fn first_file(files: Vec<Vec<u16>>, mut probe: impl FnMut(&[u16]) -> Option<bool>) -> Option<Vec<u16>> {
    for f in files {
        if probe(&f)? {
            return Some(f);
        }
    }
    None
}

/// The in-game note after switching VODKA's mode off.
pub const RESTART_NOTE: &str = "VODKA's own keyboard mode was on: truekeys switched it off. Restart the game once.";

/// What the start-up check found (for the log and the in-game note).
#[derive(Debug, PartialEq)]
pub enum Found {
    /// A partial read, invalid encoding or size limit prevented a safe edit.
    Unchecked,
    /// No bindings file of VODKA's found, or `LARP_MNK=0` has the mode off.
    NoFile,
    /// The mode is off in the file.
    Off,
    /// The mode was on; switched off in the file: it takes effect from the next start.
    SwitchedOff,
    /// The mode is on, and truekeys isn't set up for VODKA (or couldn't write the file).
    On,
}

/// The start-up check: `vodka`: the `vodka = on` option. Returns what it found and a log line.
#[cfg(not(test))]
pub fn check(vodka: bool) -> (Found, String) {
    let env = |k| host::sys::env_var(k).and_then(|v| String::from_utf16(&v).ok());
    if disabled(env("LARP_MNK").as_deref(), env("VODKA_MOUSSE_INPUT").as_deref()) {
        return (Found::NoFile, String::from("VODKA: stock keyboard mode is disabled by the host"));
    }
    let given = host::sys::env_var("LARP_MNK_BINDINGS").filter(|v| !v.is_empty());
    let direct = given.is_none();
    let own = || {
        let data = host::sys::env_var("LARP_DATA_DIR").or_else(|| host::sys::env_var("LOCALAPPDATA"));
        first_file(own_files(&host::sys::process_exe(), data.as_deref()), |f| {
            host::sys::regular_file(&host::sys::WidePath::from_units(f))
        })
    };
    let Some(units) = given.or_else(own) else {
        let l = if vodka { "VODKA: no confirmed bindings file. Check Enabled in the active profile or set LARP_MNK_BINDINGS." } else { "" };
        return (Found::NoFile, String::from(l));
    };
    let shown = String::from_utf16_lossy(&units);
    let name = shown.rsplit(['\\', '/']).next().unwrap_or("").trim_end_matches([' ', '.']);
    if name.eq_ignore_ascii_case("truekeys.ini") {
        return (Found::Unchecked, String::from("VODKA WARNING: LARP_MNK_BINDINGS points at truekeys.ini. Choose VODKA's bindings file."));
    }
    let path = host::sys::WidePath::from_units(&units);
    let skipped = || (Found::Unchecked, alloc::format!("VODKA WARNING: couldn't safely update {shown}; check file access, UTF-8 encoding and the 1 MiB limit. No settings were replaced."));
    if !direct && host::sys::regular_file(&path).is_none() {
        return skipped();
    }
    // VODKA's launcher writes the file before the start; a missing file is VODKA's default (on).
    let size = host::sys::file_stamp(&path).map(|(_, n)| n);
    let bytes = host::sys::read_file(&path, MAX_BINDINGS);
    let Some(text) = bindings_text(bytes.as_deref(), size) else {
        return skipped();
    };
    if !flat_profile(text) || (direct && !stock_bindings(text)) {
        return (Found::Unchecked, alloc::format!("VODKA: unrecognized bindings in {shown}. Check Enabled manually. No settings were replaced."));
    }
    let save = |new: &str| {
        host::sys::regular_file(&path) == Some(bytes.is_some())
            && host::sys::write_file_checked(&path, bytes.as_deref(), new.as_bytes())
    };
    if !vodka {
        // Set up for VODKA before and not now: its file as it was.
        if let Some(old) = switch_back(text) {
            if !fits(&old) {
                return skipped();
            }
            let l = if save(&old) {
                alloc::format!("VODKA: vodka = off, so its own keyboard mode setting is back as it was ({shown}); restart the game for it to apply")
            } else {
                alloc::format!("VODKA WARNING: vodka = off, but {shown} couldn't be written to put its Enabled line back")
            };
            return (Found::NoFile, l);
        }
    }
    if !mode_on(text) {
        return (Found::Off, alloc::format!("VODKA: its own keyboard mode is off ({shown})"));
    }
    if !vodka {
        return (
            Found::On,
            alloc::format!(
                "VODKA WARNING: its own keyboard and mouse mode is on ({shown}) and fights truekeys' keys and mouse: run the truekeys installer with the VODKA option, or put Enabled = 0 in that file"
            ),
        );
    }
    let Some(new) = switch_off(text).filter(|s| fits(s)) else {
        return skipped();
    };
    if save(&new) {
        (Found::SwitchedOff, alloc::format!("VODKA: its own keyboard mode was on; switched off in {shown} (Enabled = 0): restart the game once for it to apply"))
    } else {
        (Found::On, alloc::format!("VODKA WARNING: couldn't save {shown}; check for a changed or locked file and review Enabled before restarting"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_a_complete_read_before_replacing_bindings() {
        assert_eq!(bindings_text(None, None), Some(""));
        assert_eq!(bindings_text(Some(b""), Some(0)), Some(""));
        assert_eq!(bindings_text(None, Some(0)), None);
        assert_eq!(bindings_text(None, Some(1)), None);
        assert_eq!(bindings_text(Some(b"E"), None), None);
        assert_eq!(bindings_text(Some(b"E"), Some(2)), None);
        assert_eq!(bindings_text(Some(b"E"), Some(0)), None);
        assert_eq!(bindings_text(Some(b"E"), Some(1)), Some("E"));
    }

    #[test]
    fn no_lossy_rewrites_on_disable_or_restore() {
        for bytes in [&b"Enabled = 1\n#\xff"[..], b"Enabled = 0\n#\xc3", b"E\0n\0", b"\xff\xfeE\0"] {
            assert_eq!(bindings_text(Some(bytes), Some(bytes.len() as u64)), None);
        }
        let text = "\u{feff}Enabled = 1\r\n# 键位\r\nMoveUp = Z\r\n";
        let original = bindings_text(Some(text.as_bytes()), Some(text.len() as u64)).unwrap();
        assert_eq!(switch_back(&switch_off(original).unwrap()).as_deref(), Some(text));
    }

    #[test]
    fn leave_space_for_the_restore_marker() {
        let full = "x".repeat(MAX_BINDINGS);
        assert!(fits(&full));
        assert!(!fits(&switch_off(&full).unwrap()));
        let too_big = alloc::format!("{full}x");
        assert!(bindings_text(Some(too_big.as_bytes()), Some(too_big.len() as u64)).is_none());
    }

    #[test]
    fn finds_vodkas_file_without_its_launcher() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let files = |exe: &str, data: Option<&str>| {
            own_files(&w(exe), data.map(w).as_deref()).iter().map(|f| String::from_utf16(f).unwrap()).collect::<Vec<_>>()
        };
        // Americas Launcher: beside the exe it built, then VODKA's data folder.
        assert_eq!(
            files(r"C:\Jeux é\vodka\target\release\vodka.exe", Some(r"C:\Local\")),
            [r"C:\Jeux é\vodka\target\release\bindings.ini", r"C:\Local\larp\bindings.ini"]
        );
        // A package with the exe in bin: the package's own folder first.
        assert_eq!(files(r"D:\V\BIN\Vodka.EXE", None), [r"D:\V\bindings.ini", r"D:\V\BIN\bindings.ini"]);
        assert_eq!(files("D:/V/vodka-continued.exe", Some("")), [r"D:/V\bindings.ini"]);
        // Other hosts and unknown paths: nothing of theirs is touched.
        for exe in [r"D:\lmb\larp.exe", r"D:\vodka\game.exe", r"D:\V\vodka-launcher.exe", r"D:\V\vodka-other.exe", "vodka.exe", ""] {
            assert!(files(exe, Some(r"C:\Local")).is_empty(), "{exe}");
        }
    }

    #[test]
    fn explicit_paths_keep_empty_or_custom_layouts_but_skip_other_file_formats() {
        for profile in ["", "# new", "\u{feff}Enabled = 1", "Sprint = Shift\nA = ", "NewAction = Q\n"] {
            assert!(flat_profile(profile));
        }
        for bad in ["[options]\nEnabled = 1", "[render]\nNativeAim=1\nKeyboardDriving=1",
            "Enabled = ?", "not a setting", "= missing name"] {
            assert!(!flat_profile(bad));
        }
    }

    #[test]
    fn only_use_recognized_files_and_stop_at_an_unreadable_parent() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        for data in ["relative", r"C:relative", r"C:\Data\..\Other", r"\\server\share"] {
            assert_eq!(own_files(&w(r"C:\V\vodka.exe"), Some(&w(data))).len(), 1);
        }
        let files = own_files(&w(r"C:\V\bin\vodka.exe"), None);
        assert_eq!(first_file(files.clone(), |p| if p == files[0] { None } else { Some(true) }), None);
        assert_eq!(first_file(files.clone(), |p| Some(p == files[1])), Some(files[1].clone()));
        assert!(stock_bindings("# custom\nNativeAim = yes\nKeyboardDriving = 0"));
        for bad in ["", "Enabled = 1", "NativeAim = 1", "NativeAim = 1\nNativeActions = 1\nEnabled = ?"] {
            assert!(!stock_bindings(bad));
        }
        assert!(disabled(Some("off"), None));
        assert!(disabled(None, Some("keys")));
        assert!(disabled(None, Some("pad")));
        assert!(!disabled(None, None));
    }

    fn round(text: &str) -> String {
        let off = switch_off(text).expect("was on");
        assert!(!mode_on(&off), "{off}");
        assert_eq!(switch_off(&off), None, "a second time changes nothing");
        assert_eq!(switch_back(&off).as_deref(), Some(text), "{off}");
        off
    }

    #[test]
    fn the_mode_goes_off_and_back() {
        let off = round("Sensitivity = 0.135\nEnabled = 1\nMoveUp = W\n");
        assert_eq!(off, "Sensitivity = 0.135\nEnabled = 0  # truekeys; before: Enabled = 1\nMoveUp = W\n");
        // No Enabled line: VODKA's default is on.
        let off = round("MoveUp = W\n");
        assert!(off.starts_with("Enabled = 0  # truekeys; before: not set\n"));
        round("");
        // Windows line ends and a byte order mark stay.
        let off = round("\u{FEFF}Enabled = on # mine\r\nA = Space\r\n");
        assert!(off.starts_with("\u{FEFF}Enabled = 0") && off.contains("\r\nA = Space\r\n"));
    }

    #[test]
    fn the_last_enabled_counts() {
        assert!(!mode_on("Enabled = 1\nenabled = OFF\n"));
        assert!(mode_on("Enabled = 0\nENABLED = yes\n"));
        let off = round("Enabled = 0\nEnabled = 1\n");
        assert!(off.starts_with("Enabled = 0\nEnabled = 0  # truekeys"));
    }

    #[test]
    fn the_users_own_off_stays() {
        let mine = "Enabled = 0 # I use truekeys\n";
        assert_eq!(switch_off(mine), None);
        assert_eq!(switch_back(mine), None);
        // A comment mentioning Enabled is not a line of it.
        assert!(mode_on("# Enabled = 0\nMoveUp = W\n"));
    }
}
