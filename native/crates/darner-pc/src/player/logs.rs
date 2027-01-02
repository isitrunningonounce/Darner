//! ZIP LOGS: the logs and settings in one zip, for a report. The player's name in paths is left out of them. From Darner's `ziplogs.rs`
//! (GPL-3.0-or-later).
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::zip;

/// Leaves the name of a profile out of paths, whichever separators they have.
fn sanitize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut copied = 0;
    let sep = ['/', '\\'];
    for (i, _) in input.match_indices(sep) {
        if i < copied {
            continue;
        }
        // Only absolute paths. Leave ordinary asset folders like data/users/ intact.
        if input[..i]
            .ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '\\'))
            && !at_a_drives_top(&input[..i])
        {
            continue;
        }
        if input[i..].starts_with("//")
            && (input[..i].ends_with("http:") || input[..i].ends_with("https:"))
        {
            continue;
        }
        let path = input[i..].trim_start_matches(sep);
        let Some(end) = path.find(sep) else { continue };
        let root = &path[..end];
        if !root.eq_ignore_ascii_case("Users") && !root.eq_ignore_ascii_case("home") {
            continue;
        }
        let rest = path[end..].trim_start_matches(sep);
        let user = rest
            .split(['/', '\\', '"', '\r', '\n', '\t', '\0'])
            .next()
            .unwrap_or_default();
        // Preserve a trailing diagnostic. A space alone can be part of the name.
        let user = user.split_once(": ").map_or(user, |(name, _)| name);
        if user.is_empty() || matches!(user, "." | ".." | "<user>") {
            continue;
        }
        let start = input.len() - rest.len();
        out.push_str(&input[copied..start]);
        out.push_str("<user>");
        copied = start + user.len();
    }
    out.push_str(&input[copied..]);
    out
}

/// Whether a folder that comes right behind `before` lies at the top of a drive all the same: Git Bash writes `/c/Users/name`, WSL `/mnt/c/Users/name`,
/// Cygwin `/cygdrive/c/Users/name`, and some Linux systems have `/var/home/name`.
fn at_a_drives_top(before: &str) -> bool {
    let sep = ['/', '\\'];
    let last = |path: &str| -> Option<(usize, String)> {
        let at = path.rfind(sep)?;
        Some((path[..at].trim_end_matches(sep).len(), path[at + 1..].to_ascii_lowercase()))
    };
    let begins = |path: &str| !path.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'));
    let Some((rest, folder)) = last(before) else { return false };
    let above = &before[..rest];
    if folder == "var" {
        return begins(above);
    }
    if folder.len() != 1 || !folder.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return false;
    }
    begins(above) || last(above).is_some_and(|(rest, folder)| matches!(folder.as_str(), "mnt" | "cygdrive") && begins(&above[..rest]))
}

/// The components of a profile folder's path (`D:\Profiles\Alice` gives
/// `D:`, `Profiles`, `Alice`), for [`redact_profile`]; `None` for a path
/// with no folder above its last component, where there is nothing to tell
/// the profile's name from any other word.
fn profile_components(profile: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = profile
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    (parts.len() >= 2).then_some(parts)
}

/// Where `component` ends in `text` if `text` starts with it, compared
/// without regard to case.
fn component_end(text: &str, component: &str) -> Option<usize> {
    let mut rest = text.char_indices();
    let mut end = 0;
    for wanted in component.chars() {
        let (at, found) = rest.next()?;
        if !found.to_lowercase().eq(wanted.to_lowercase()) {
            return None;
        }
        end = at + found.len_utf8();
    }
    Some(end)
}

/// Whether a path component can end where `rest` begins: at the end of the
/// text, at a separator, or at a character that closes a path in a log
/// line. A letter, a digit or another character of a name means a longer
/// name that only starts alike (`Alice2`, `Alice.bak`), which is not the
/// profile's.
fn ends_component(rest: &str) -> bool {
    let mut chars = rest.chars();
    match chars.next() {
        None => true,
        Some('.') => chars.next().is_none_or(char::is_whitespace),
        Some(c) => {
            c.is_whitespace()
                || matches!(
                    c,
                    '/' | '\\' | '"' | '\'' | '\0' | ':' | ',' | ';' | ')' | ']' | '}' | '<' | '>' | '|' | '?' | '*'
                )
        }
    }
}

/// `input` with the last component of the user's own profile folder
/// replaced by `<user>` wherever the folder's whole path is written:
/// in any case, with either separator, and with separators doubled as an
/// escaped path has them. [`sanitize_text`] knows a profile by the folder
/// above it (`Users`, `home`); this one knows the folder Windows gives
/// (`USERPROFILE`), which can be anywhere (`D:\Profiles\Alice`) and need not
/// be named as the account is.
fn redact_profile(input: &str, profile: &str) -> String {
    let Some(parts) = profile_components(profile) else {
        return input.to_owned();
    };
    let sep = ['/', '\\'];
    let mut out = String::with_capacity(input.len());
    let mut copied = 0;
    for (start, _) in input.char_indices() {
        if start < copied {
            continue;
        }
        // Not in the middle of a longer word (`XD:\Profiles\Alice`).
        if input[..start].ends_with(char::is_alphanumeric) {
            continue;
        }
        let mut at = start;
        let mut name = start;
        let mut matched = true;
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                let after = input[at..].trim_start_matches(sep);
                if after.len() == input.len() - at {
                    matched = false;
                    break;
                }
                at = input.len() - after.len();
            }
            name = at;
            match component_end(&input[at..], part) {
                Some(len) => at += len,
                None => {
                    matched = false;
                    break;
                }
            }
        }
        if matched && ends_component(&input[at..]) {
            out.push_str(&input[copied..name]);
            out.push_str("<user>");
            copied = at;
        }
    }
    out.push_str(&input[copied..]);
    out
}

/// The user's profile folder as Windows gives it (`USERPROFILE`), read once.
pub(crate) fn own_profile() -> Option<&'static str> {
    static PROFILE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    PROFILE
        .get_or_init(|| std::env::var("USERPROFILE").ok().filter(|p| !p.trim().is_empty()))
        .as_deref()
}

/// Every redaction of a text entry: the user's own profile folder by its
/// exact path ([`redact_profile`]), then profile folders by where they
/// lie ([`sanitize_text`]).
pub(crate) fn redact(input: &str, profile: Option<&str>) -> String {
    match profile {
        Some(profile) => sanitize_text(&redact_profile(input, profile)),
        None => sanitize_text(input),
    }
}

pub(crate) fn mask_names(input: &str, names: &[(&str, &str)]) -> String {
    const SHORTEST: usize = 3;
    let long_enough = names.iter().filter(|(name, _)| name.chars().count() >= SHORTEST);
    long_enough.fold(input.to_owned(), |text, &(name, mask)| mask_word(&text, name, mask))
}

fn mask_word(input: &str, word: &str, mask: &str) -> String {
    let in_a_word = |c: char| c.is_alphanumeric();
    let mut masked = String::with_capacity(input.len());
    let mut copied = 0;
    for (start, _) in input.char_indices() {
        if start < copied || input[..start].ends_with(in_a_word) {
            continue;
        }
        if let Some(end) = component_end(&input[start..], word).map(|len| start + len).filter(|&end| !input[end..].starts_with(in_a_word)) {
            masked.push_str(&input[copied..start]);
            masked.push_str(mask);
            copied = end;
        }
    }
    masked.push_str(&input[copied..]);
    masked
}

/// The text of a log or settings file whatever its encoding: UTF-16 by its
/// byte order mark (LE or BE), UTF-8 without its mark, and anything else as
/// UTF-8 with the bytes that are not UTF-8 replaced, so no file is left out of
/// the zip for its encoding. A UTF-16 file cut off after an odd byte ends
/// in U+FFFD for it.
fn decode_text(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], word: fn([u8; 2]) -> u16| {
        let words = rest.chunks_exact(2).map(|c| word([c[0], c[1]]));
        let mut text: String = char::decode_utf16(words)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect();
        if !rest.len().is_multiple_of(2) {
            text.push('\u{FFFD}');
        }
        text
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Adds the file at `path`, decoded ([`decode_text`]) and redacted
/// ([`redact`]), to `entries` as `zip_name`; a file that cannot be
/// read is left out.
fn add_text_file(entries: &mut Vec<zip::Entry>, zip_name: String, path: &Path) -> io::Result<()> {
    let clean = redact(&decode_text(&fs::read(path)?), own_profile());
    entries.push((zip_name, clean.into_bytes()));
    Ok(())
}

/// Whether a file in a folder of logs goes into the zip.
fn is_log_text(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("log") || e.eq_ignore_ascii_case("txt"))
}

/// Whether a log is one of Darner's own, by its name. In any other folder than Darner's, other programs' lie beside them.
fn is_ours(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    name.starts_with("darner-") || matches!(name.as_str(), "play.log" | "native.log")
}

/// Writes them into a new file `<name>.zip` in `folder`, or one with a number behind the name: none that is there is written over.
pub(crate) fn write_new(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    for n in 1u32.. {
        let to = folder.join(if n == 1 { format!("{name}.zip") } else { format!("{name}-{n}.zip") });
        match OpenOptions::new().write(true).create_new(true).open(&to) {
            Ok(mut file) => return file.write_all(bytes).map(|()| to),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// The keys' own files in Darner's folder: the player's `truekeys.ini`, what its last reading said, and what was written of the last two runs, which
/// is only done for who asks (`log = on`). By their names; those that are not there are left out.
pub fn keys(home: &Path) -> Vec<(String, PathBuf)> {
    const RUNS: usize = 2;
    let run = |name: &str| name.strip_prefix("truekeys-run")?.strip_suffix(".log")?.parse::<u32>().ok();
    let there = fs::read_dir(home).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
    let mut runs: Vec<(u32, String)> = there.filter_map(|name| Some((run(&name)?, name))).collect();
    runs.sort_unstable_by(|a, b| b.cmp(a));
    let own = ["truekeys.ini", "truekeys-status.txt"].map(str::to_owned).into_iter();
    let all = own.chain(runs.into_iter().take(RUNS).map(|(_, name)| name)).map(|name| (home.join(&name), name));
    all.filter(|(path, _)| path.is_file()).map(|(path, name)| (name, path)).collect()
}

/// Zips what [`entries`] takes, and `more` as it is (what is no text). Where the zip is.
pub fn collect(logs: &[(&str, PathBuf)], files: &[(&str, PathBuf)], more: Option<zip::Entry>, to: &Path, stamp: &str, when: (u16, u16)) -> io::Result<PathBuf> {
    let mut entries = entries(logs, files);
    if entries.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "there are no logs yet"));
    }
    entries.extend(more);
    write_new(to, &format!("darner-logs-{stamp}"), &zip::write_packed(&entries, when, 9)?)
}

/// What is in the folders of logs (`logs`: each with its name in the zip) and `files` (the same). All of Darner's own folder, `logs`, goes in; of any
/// other only what is Darner's.
pub(crate) fn entries(logs: &[(&str, PathBuf)], files: &[(&str, PathBuf)]) -> Vec<zip::Entry> {
    let (mut entries, mut seen) = (Vec::new(), Vec::new());
    // (For a zip without any log: whoever reads it has to know whether there was none, or none that could be read.)
    let mut missing = String::from("No log came into this zip.\r\n");
    for (name, folder) in logs {
        let is = fs::canonicalize(folder).unwrap_or_else(|_| folder.clone());
        if seen.contains(&is) {
            continue;
        }
        seen.push(is);
        let all = fs::read_dir(folder);
        let how = all.as_ref().map_or_else(|e| format!("cannot be read ({e})"), |_| "read".to_owned());
        let mut there: Vec<_> = all.into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && is_log_text(p) && (*name == "logs" || is_ours(p))).collect();
        there.sort();
        missing += &format!("{name}: {how}, {} logs in it\r\n", there.len());
        for path in there {
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            if let Err(e) = add_text_file(&mut entries, format!("{name}/{file}"), &path) {
                missing += &format!("{name}/{file}: cannot be read ({e})\r\n");
            }
        }
    }
    let none = entries.is_empty();
    for (name, path) in files {
        // (Most are not there for most players.)
        let _ = add_text_file(&mut entries, (*name).to_owned(), path);
    }
    if none && !entries.is_empty() {
        entries.push(("no-logs.txt".to_owned(), missing.into_bytes()));
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zip_without_a_log_says_why() {
        let at = std::env::temp_dir().join(format!("larp-no-logs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        fs::create_dir_all(at.join("logs")).unwrap();
        fs::write(at.join("settings.ini"), "hdr = on").unwrap();
        let go = || entries(&[("logs", at.join("logs")), ("other", at.join("none"))], &[("settings.ini", at.join("settings.ini"))]);
        let none = go();
        assert_eq!(none.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["settings.ini", "no-logs.txt"]);
        let said = String::from_utf8(none[1].1.clone()).unwrap();
        assert!(said.contains("logs: read, 0 logs in it") && said.contains("other: cannot be read"), "{said}");
        fs::write(at.join("logs/darner-play-1.log"), "a").unwrap();
        assert_eq!(go().iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["logs/darner-play-1.log", "settings.ini"]);
        // Nothing at all is no zip, as before.
        assert!(entries(&[("logs", at.join("none"))], &[]).is_empty());
        fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn logs_and_settings_go_into_a_new_zip_without_the_name() {
        let at = std::env::temp_dir().join(format!("larp-logs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        fs::create_dir_all(at.join("logs")).unwrap();
        fs::write(at.join("logs/play.log"), r"in C:\Users\Alice\x").unwrap();
        fs::write(at.join("logs/picture.png"), "no").unwrap();
        fs::write(at.join("settings.ini"), "hdr = on").unwrap();
        let go = || {
            let logs = [("logs", at.join("logs")), ("again", at.join("logs"))];
            let files = [("settings.ini", at.join("settings.ini")), ("crashes.log", at.join("none"))];
            collect(&logs, &files, Some(("own.bin".to_owned(), vec![0xff, 0, 0x80])), &at, "t", (0, 0)).unwrap()
        };
        let (first, second) = (go(), go());
        assert_eq!([&first, &second].map(|p| p.file_name().unwrap().to_str().unwrap()), ["darner-logs-t.zip", "darner-logs-t-2.zip"]);
        let read = zip::read(&fs::read(first).unwrap()).unwrap();
        assert_eq!(read, [("logs/play.log".to_owned(), br"in C:\Users\<user>\x".to_vec()), ("settings.ini".to_owned(), b"hdr = on".to_vec()), ("own.bin".to_owned(), vec![0xff, 0, 0x80])]);
        fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn other_programs_logs_beside_the_game_stay_out() {
        let at = std::env::temp_dir().join(format!("darner-zip-others-{}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        for name in ["own/a.txt", "beside/Darner-play-1.log", "beside/native.log", "beside/server.log", "beside/notes.txt"] {
            fs::create_dir_all(at.join(name).parent().unwrap()).unwrap();
            fs::write(at.join(name), name).unwrap();
        }
        let zip = collect(&[("logs", at.join("own")), ("logs-beside-the-game", at.join("beside"))], &[], None, &at, "t", (0, 0)).unwrap();
        let names: Vec<String> = zip::read(&fs::read(zip).unwrap()).unwrap().into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["logs/a.txt", "logs-beside-the-game/Darner-play-1.log", "logs-beside-the-game/native.log"]);
        // (What a bug bundle takes too.)
        assert_eq!(entries(&[("logs-beside-the-game", at.join("beside"))], &[]).len(), 2);
        fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn a_name_is_masked_where_it_is_a_word_of_its_own() {
        let names = [("DESK-7", "<computer>"), ("Ana", "<user>"), ("Jo", "<user>")];
        let masked = mask_names("ana@desk-7: ANA's run, banana Anas DESK-70 Jo", &names);
        assert_eq!(masked, "<user>@<computer>: <user>'s run, banana Anas DESK-70 Jo");
        assert_eq!(mask_names("", &names), "");
        assert_eq!(mask_names("x", &[("", "<user>")]), "x");
    }

    #[test]
    fn the_keys_and_the_last_two_runs_of_them_are_taken() {
        let at = std::env::temp_dir().join(format!("darner-zip-keys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        assert!(keys(&at).is_empty(), "no folder");
        fs::create_dir_all(&at).unwrap();
        for name in ["truekeys.ini", "truekeys-run9.log", "truekeys-run10.log", "truekeys-run11.log", "truekeys-runs.log", "other.ini"] {
            fs::write(at.join(name), name).unwrap();
        }
        let names: Vec<String> = keys(&at).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["truekeys.ini", "truekeys-run11.log", "truekeys-run10.log"]);
        fs::remove_dir_all(&at).unwrap();
    }
}

#[cfg(test)]
mod redaction_tests {
    use super::sanitize_text;

    #[test]
    fn masks_profile_components_without_relying_on_the_process_username() {
        for (input, expected) in [
            (r"D:\uSeRs\Example Name\logs", r"D:\uSeRs\<user>\logs"),
            (r"C:/Users/Tést-user\cache", r"C:/Users/<user>\cache"),
            (r"Z:\home\host-user\game", r"Z:\home\<user>\game"),
            (
                r#"{"path":"C:\\Users\\Example\\file"}"#,
                r#"{"path":"C:\\Users\\<user>\\file"}"#,
            ),
            (
                "a=/home/x/a b=/home/y/b",
                "a=/home/<user>/a b=/home/<user>/b",
            ),
            ("\"/home/Example Name\"\r\nnext", "\"/home/<user>\"\r\nnext"),
        ] {
            assert_eq!(sanitize_text(input), expected);
            assert_eq!(sanitize_text(expected), expected);
        }
    }

    #[test]
    fn masks_profiles_written_as_other_shells_and_systems_do() {
        for (input, expected) in [
            ("/c/Users/Alice/x", "/c/Users/<user>/x"),
            ("cd /mnt/c/Users/Alice/x", "cd /mnt/c/Users/<user>/x"),
            ("at=/cygdrive/d/users/Alice/x", "at=/cygdrive/d/users/<user>/x"),
            ("/var/home/alice/games", "/var/home/<user>/games"),
            (r"Z:\var\home\alice\games", r"Z:\var\home\<user>\games"),
        ] {
            assert_eq!(sanitize_text(input), expected);
            assert_eq!(sanitize_text(expected), expected);
        }
        for input in ["data/c/users/mesh/a", "x/var/home/mesh/a", "ab/users/mesh/a"] {
            assert_eq!(sanitize_text(input), input);
        }
    }

    #[test]
    fn preserves_unrelated_diagnostics() {
        assert_eq!(
            sanitize_text(r"C:\Users\Example Name: access denied"),
            r"C:\Users\<user>: access denied"
        );
        assert_eq!(
            sanitize_text("https://users/example/log"),
            "https://users/example/log"
        );
        let input = r"data/users/mesh /home/../lib D:\UsersBackup\file C:\Users\";
        assert_eq!(sanitize_text(input), input);
    }
}

#[cfg(test)]
mod profile_redaction_tests {
    use super::{redact, redact_profile};

    #[test]
    fn a_profile_outside_users_is_redacted_by_its_exact_path() {
        // No `Users` or `home` above it, and not named as the account is:
        // only the path Windows gives finds it.
        let profile = r"D:\Profiles\Alice";
        for (input, expected) in [
            (r"cache D:\Profiles\Alice\AppData\Local\darner", r"cache D:\Profiles\<user>\AppData\Local\darner"),
            (r"d:/profiles/ALICE/x", r"d:/profiles/<user>/x"),
            (r#"{"path":"D:\\Profiles\\Alice\\file"}"#, r#"{"path":"D:\\Profiles\\<user>\\file"}"#),
            ("folder=D:\\Profiles\\Alice\r\nnext", "folder=D:\\Profiles\\<user>\r\nnext"),
            (r"D:\Profiles\Alice: access denied", r"D:\Profiles\<user>: access denied"),
            (r"D:\Profiles\Alice", r"D:\Profiles\<user>"),
            (r"a D:\Profiles\Alice\x b D:/Profiles/Alice/y", r"a D:\Profiles\<user>\x b D:/Profiles/<user>/y"),
            (r"left D:\Profiles\Alice.", r"left D:\Profiles\<user>."),
        ] {
            assert_eq!(redact_profile(input, profile), expected);
            // What is redacted stays as it is.
            assert_eq!(redact_profile(expected, profile), expected);
            assert_eq!(redact(input, Some(profile)), expected);
        }
    }

    #[test]
    fn a_longer_name_that_starts_alike_is_left_alone() {
        let profile = r"D:\Profiles\Alice";
        for input in [
            r"D:\Profiles\Alice2\file",
            r"D:\Profiles\Alice.bak\file",
            r"D:\Profiles\Alice_old",
            r"D:\Profiles\Alicia\file",
            r"XD:\Profiles\Alice\file",
            r"D:\Profiles2\Alice\file",
            r"D:\Profiles",
            r"Alice opened D:\Profiles",
            "",
        ] {
            assert_eq!(redact_profile(input, profile), input, "{input}");
        }
    }

    #[test]
    fn short_and_unicode_names_and_other_drives_are_redacted() {
        assert_eq!(redact_profile(r"E:\P\A\log", r"E:\P\A"), r"E:\P\<user>\log");
        assert_eq!(redact_profile(r"E:\P\AB\log", r"E:\P\A"), r"E:\P\AB\log");
        assert_eq!(
            redact_profile(r"x:\хранилище\ЖЕНЯ\play.log", r"X:\Хранилище\Женя"),
            r"x:\хранилище\<user>\play.log"
        );
        assert_eq!(
            redact_profile(r"\\server\share\Tést-user\cache", r"\\server\share\Tést-user"),
            r"\\server\share\<user>\cache"
        );
    }

    #[test]
    fn a_profile_with_no_folder_above_it_redacts_nothing() {
        for profile in ["", "Alice", r"D:\", "/"] {
            assert_eq!(redact_profile(r"D:\ Alice D:\Alice", profile), r"D:\ Alice D:\Alice");
        }
    }

    #[test]
    fn the_exact_path_and_the_common_folders_are_both_redacted() {
        // The account's name differs from its folder's, and a second
        // profile is named on the same line.
        let line = r"C:\Users\Bob\x and D:\Profiles\Alice\y";
        assert_eq!(
            redact(line, Some(r"D:\Profiles\Alice")),
            r"C:\Users\<user>\x and D:\Profiles\<user>\y"
        );
        // Without a profile folder to go by, the common folders still are.
        assert_eq!(redact(line, None), r"C:\Users\<user>\x and D:\Profiles\Alice\y");
        // A profile under `Users` is redacted once, not twice.
        assert_eq!(
            redact(r"C:\Users\Alice\x", Some(r"C:\Users\Alice")),
            r"C:\Users\<user>\x"
        );
    }
}
