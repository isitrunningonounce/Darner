//! Keybind presets: the mouse & keyboard bindings of `controls.ini` saved under a name, to
//! switch between and to share (F1 > Controls > Key bindings > Keybind presets).
//!
//! A preset is a plain `.ini` in `<Darner folder>\keybinds` (`darner_core::folders::home`):
//! a header comment (name, author, Darner version), `[preset]` (`format`, `version`, `name`,
//! `author`, `darner`) and `[bindings]`: the layout (`profile = ...`) and every control of
//! `mouse::CONTROLS` as `key = keys`, written as `controls.ini` writes them. Sensitivity,
//! inverts and the other mouse options are not in it: they depend on the player's mouse.
//!
//! Importing is dropping a file into that folder. Files come from strangers, so reading is
//! strict ([`parse`]): a size and line cap, no control characters, only known control names,
//! key texts the key parser takes (`mouse::clean_binding`), everything else ignored. A preset
//! that does not pass changes nothing. Names become file names only through
//! [`sanitize_name`]. Deleting moves the file into `keybinds\deleted`, never removes it.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::modules::gameinput::mouse::{self, Profile};

use super::State;
use super::tools::ListView;

fn t(key: &str) -> &str {
    darner_core::i18n::text(key)
}

/// The folder in the Darner folder.
pub(super) const FOLDER: &str = "keybinds";
/// Where Delete moves a preset, inside [`FOLDER`].
pub(super) const DELETED: &str = "deleted";
/// A file larger than this is not a preset.
pub(super) const MAX_BYTES: u64 = 64 * 1024;
/// A line longer than this (in bytes) makes the file not a preset.
pub(super) const MAX_LINE: usize = 512;
/// A preset's name is cut to this many characters.
pub(super) const MAX_NAME: usize = 40;
/// At most this many keys on one control.
const MAX_KEYS: usize = 8;
/// At most this many presets listed.
const MAX_LISTED: usize = 200;

const FORMAT: &str = "darner-keybinds";
const VERSION: u32 = 1;
const PRESET_SECTION: &str = "preset";
const BINDINGS_SECTION: &str = "bindings";

/// `<Darner folder>\keybinds`.
pub(super) fn folder() -> Option<PathBuf> {
    darner_core::folders::home().map(|home| home.join(FOLDER))
}

/// A preset: its name, who made it, the Darner build it was saved with, the layout and the
/// controls' key texts (each checked by `mouse::clean_binding`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Preset {
    pub(super) name: String,
    pub(super) author: String,
    pub(super) darner: String,
    pub(super) profile: Profile,
    pub(super) binds: Vec<(&'static str, String)>,
    /// Lines left out on reading: unknown keys or values that are not keys.
    pub(super) ignored: usize,
}

/// Windows' names a file cannot have, whatever its extension.
fn reserved(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit())
}

/// A name as a file name: letters, digits, spaces, `-`, `_`, `(`, `)` and `.` kept (no
/// leading or trailing dot or space, no `..`), runs of spaces as one, at most [`MAX_NAME`];
/// `None` when nothing is left or it is a name Windows keeps for itself.
pub(super) fn sanitize_name(raw: &str) -> Option<String> {
    let mut out = String::new();
    for c in raw.chars() {
        let c = if c.is_whitespace() { ' ' } else { c };
        let keep = c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '(' | ')' | '.');
        if !keep || (c == ' ' && out.ends_with(' ')) || (c == '.' && out.ends_with('.')) {
            continue;
        }
        out.push(c);
    }
    let out: String = out.trim_matches(|c| c == ' ' || c == '.').chars().take(MAX_NAME).collect();
    let out = out.trim_matches(|c| c == ' ' || c == '.').to_owned();
    (!out.is_empty() && !reserved(&out)).then_some(out)
}

/// A header text kept to one line of letters and simple marks (name, author, build).
fn header_text(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_control() && !matches!(c, ';' | '#' | '[' | ']' | '=')).take(MAX_NAME).collect::<String>().trim().to_owned()
}

/// The preset of what `controls.ini` has now.
pub(super) fn current(name: &str) -> Preset {
    let binds = mouse::CONTROLS
        .iter()
        .filter_map(|m| mouse::binding_text(m.key).and_then(|text| mouse::clean_binding(&text)).map(|text| (m.key, text)))
        .collect();
    Preset {
        name: name.to_owned(),
        author: String::new(),
        darner: darner_gpu::build_name().to_owned(),
        profile: mouse::profile(),
        binds,
        ignored: 0,
    }
}

/// The preset's file text.
pub(super) fn render(p: &Preset) -> String {
    let name = header_text(&p.name);
    let author = header_text(&p.author);
    let darner = header_text(&p.darner);
    let mut out = String::new();
    out.push_str("; Darner keybind preset (mouse & keyboard)\n");
    out.push_str(&format!("; name: {name}\n"));
    out.push_str(&format!("; author: {}\n", if author.is_empty() { "-" } else { &author }));
    out.push_str(&format!("; darner: {darner}\n"));
    out.push_str("; To use it: put this file into the keybinds folder in your Darner folder, then\n");
    out.push_str("; F1 > Controls > Key bindings > Keybind presets, pick it and load it.\n\n");
    out.push_str(&format!("[{PRESET_SECTION}]\nformat = {FORMAT}\nversion = {VERSION}\nname = {name}\nauthor = {author}\ndarner = {darner}\n\n"));
    out.push_str(&format!("[{BINDINGS_SECTION}]\nprofile = {}\n", p.profile.as_str()));
    for (key, text) in &p.binds {
        out.push_str(&format!("{key} = {text}\n"));
    }
    out
}

/// A key text from a preset, checked: at most [`MAX_KEYS`] keys, each one the key parser
/// takes; `none` for unbound.
fn clean_keys(value: &str) -> Option<String> {
    if value.split(',').count() > MAX_KEYS {
        return None;
    }
    mouse::clean_binding(value)
}

/// Reads a preset's text strictly. `fallback_name` (the file's) names it when `[preset]` has
/// no usable name. An error says why it is not a preset; nothing is read from it then.
pub(super) fn parse(text: &str, fallback_name: &str) -> Result<Preset, String> {
    if text.len() as u64 > MAX_BYTES {
        return Err(darner_core::i18n::format("look.keybinds.err.too_big", &[&(MAX_BYTES / 1024)]));
    }
    let text = text.trim_start_matches('\u{feff}');
    if text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
        return Err(t("look.keybinds.err.not_text").to_owned());
    }
    let mut section = String::new();
    let mut header: Vec<(String, String)> = Vec::new();
    let mut binds: Vec<(&'static str, String)> = Vec::new();
    let mut profile: Option<Profile> = None;
    let mut saw_bindings = false;
    let mut ignored = 0;
    for raw in text.lines() {
        if raw.len() > MAX_LINE {
            return Err(darner_core::i18n::format("look.keybinds.err.long_line", &[&MAX_LINE]));
        }
        let line = raw.split([';', '#']).next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            section = name.trim().to_ascii_lowercase();
            saw_bindings |= section == BINDINGS_SECTION;
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            ignored += 1;
            continue;
        };
        let (key, value) = (k.trim().to_ascii_lowercase(), v.trim());
        match section.as_str() {
            PRESET_SECTION => {
                header.retain(|(old, _)| *old != key);
                header.push((key, value.to_owned()));
            }
            BINDINGS_SECTION if key == "profile" => match Profile::parse(value) {
                Some(p) => profile = Some(p),
                None => return Err(darner_core::i18n::format("look.keybinds.err.layout", &[&header_text(value)])),
            },
            BINDINGS_SECTION => match mouse::CONTROLS.iter().find(|m| m.key == key) {
                Some(meta) => match clean_keys(value) {
                    Some(keys) => {
                        binds.retain(|(old, _)| *old != meta.key);
                        binds.push((meta.key, keys));
                    }
                    None => ignored += 1,
                },
                None => ignored += 1,
            },
            _ => ignored += 1,
        }
    }
    let head = |key: &str| header.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    if let Some(format) = head("format")
        && !format.eq_ignore_ascii_case(FORMAT)
    {
        return Err(t("look.keybinds.err.not_preset").to_owned());
    }
    if let Some(version) = head("version") {
        match version.parse::<u32>() {
            Ok(v) if (1..=VERSION).contains(&v) => {}
            _ => return Err(darner_core::i18n::format("look.keybinds.err.version", &[&header_text(version), &VERSION])),
        }
    }
    if !saw_bindings {
        return Err(t("look.keybinds.err.not_preset").to_owned());
    }
    let profile = profile.ok_or_else(|| t("look.keybinds.err.no_layout").to_owned())?;
    if binds.is_empty() && profile == Profile::Custom {
        return Err(t("look.keybinds.err.no_keys").to_owned());
    }
    let name = head("name").and_then(sanitize_name).or_else(|| sanitize_name(fallback_name)).unwrap_or_default();
    Ok(Preset {
        name,
        author: head("author").map(header_text).unwrap_or_default(),
        darner: head("darner").map(header_text).unwrap_or_default(),
        profile,
        binds,
        ignored,
    })
}

// ---------------------------------------------------------------- files

/// The preset file of `name` in `dir`, when the name is a clean file name.
fn file_of(dir: &Path, name: &str) -> Option<PathBuf> {
    sanitize_name(name).filter(|clean| clean == name).map(|clean| dir.join(format!("{clean}.ini")))
}

/// The presets in `dir` (each `.ini` file not larger than [`MAX_BYTES`]), by name.
pub(super) fn list(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|ft| ft.is_file()))
        .filter(|e| e.metadata().is_ok_and(|m| m.len() <= MAX_BYTES))
        .filter_map(|e| {
            let path = e.path();
            let ext_ok = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("ini"));
            let stem = path.file_stem()?.to_str()?.to_owned();
            (ext_ok && sanitize_name(&stem).as_deref() == Some(stem.as_str())).then_some(stem)
        })
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.truncate(MAX_LISTED);
    names
}

/// The first `My keys N` (in the language shown) not in `dir`.
pub(super) fn next_name(dir: &Path) -> String {
    let taken = list(dir);
    (1..)
        .map(|n| darner_core::i18n::format("look.keybinds.auto_name", &[&n]))
        .filter_map(|n| sanitize_name(&n))
        .find(|n| !taken.iter().any(|t| t.eq_ignore_ascii_case(n)) && !dir.join(format!("{n}.ini")).exists())
        .unwrap_or_else(|| "My keys".to_owned())
}

/// Writes the preset as `<dir>\<name>.ini` (through a temporary file), never over another.
pub(super) fn save(dir: &Path, p: &Preset) -> io::Result<PathBuf> {
    let path = file_of(dir, &p.name).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a usable name"))?;
    if path.exists() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "a preset has that name"));
    }
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.tmp", p.name));
    fs::write(&tmp, render(p).replace('\n', "\r\n"))?;
    fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })?;
    Ok(path)
}

/// Reads and checks the preset `name` of `dir`.
pub(super) fn load(dir: &Path, name: &str) -> Result<Preset, String> {
    let path = file_of(dir, name).ok_or_else(|| t("look.keybinds.err.not_preset").to_owned())?;
    let file = fs::File::open(&path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(darner_core::i18n::format("look.keybinds.err.too_big", &[&(MAX_BYTES / 1024)]));
    }
    let text = String::from_utf8(bytes).map_err(|_| t("look.keybinds.err.not_text").to_owned())?;
    parse(&text, name)
}

/// Moves the preset `name` into `<dir>\deleted` (a number added when one has that name).
pub(super) fn delete(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let from = file_of(dir, name).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a usable name"))?;
    if !from.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no such preset"));
    }
    let bin = dir.join(DELETED);
    fs::create_dir_all(&bin)?;
    let to = (1..1000)
        .map(|n| if n == 1 { bin.join(format!("{name}.ini")) } else { bin.join(format!("{name} ({n}).ini")) })
        .find(|p| !p.exists())
        .ok_or_else(|| io::Error::new(io::ErrorKind::AlreadyExists, "too many deleted presets of that name"))?;
    fs::rename(&from, &to)?;
    Ok(to)
}

// ---------------------------------------------------------------- the list (tools::List)

/// The presets list shown in place of the tab's rows: SAVE CURRENT KEYS, the presets, BACK;
/// a preset opens its own page: LOAD (twice), SHARE (the file's path), DELETE (twice), BACK.
pub(super) enum Page {
    All { names: Vec<String>, at: usize },
    One { name: String, at: usize, armed: bool },
}

const LOAD: usize = 0;
const SHARE: usize = 1;
const DELETE: usize = 2;
const ONE_BACK: usize = 3;

impl Page {
    /// The first page, with the presets of the folder.
    pub(super) fn open() -> Page {
        Page::All { names: folder().map(|d| list(&d)).unwrap_or_default(), at: 0 }
    }
}

pub(super) fn view(page: &Page) -> ListView {
    match page {
        Page::All { names, at } => {
            let mut rows = vec![(t("look.keybinds.save_current").to_owned(), String::new())];
            if names.is_empty() {
                rows.push((t("look.keybinds.none").to_owned(), String::new()));
            }
            rows.extend(names.iter().map(|n| (n.clone(), String::new())));
            rows.push((t("look.list.back").to_owned(), String::new()));
            let picked = if names.is_empty() && *at > 0 { rows.len() - 1 } else { *at };
            ListView {
                title: t("look.keybinds.title").to_owned(),
                rows,
                picked,
                about_title: t("look.keybinds.title").to_owned(),
                about: t("look.keybinds.list_about").to_owned(),
            }
        }
        Page::One { name, at, .. } => ListView {
            title: name.clone(),
            rows: vec![
                (t("look.keybinds.load").to_owned(), String::new()),
                (t("look.keybinds.share").to_owned(), String::new()),
                (t("look.keybinds.delete").to_owned(), String::new()),
                (t("look.list.back").to_owned(), String::new()),
            ],
            picked: *at,
            about_title: name.clone(),
            about: t("look.keybinds.one_about").to_owned(),
        },
    }
}

/// What a key pressed on the list does; `false`: the list closes.
pub(super) fn act(s: &mut State, page: &mut Page, act: u32) -> bool {
    use super::menu::{BACK, CONFIRM, DOWN, UP};
    let step = |at: usize, n: usize| if act & UP != 0 { (at + n - 1) % n } else { (at + 1) % n };
    match page {
        Page::All { names, at } => {
            if act & BACK != 0 {
                return false;
            }
            // SAVE, the presets (or the "none yet" line), BACK.
            let n = 2 + names.len().max(1);
            if act & (UP | DOWN) != 0 {
                *at = step(*at, n);
                if names.is_empty() && *at == 1 {
                    *at = step(*at, n);
                }
            } else if act & CONFIRM != 0 {
                if *at == n - 1 {
                    return false;
                } else if *at == 0 {
                    save_current(s);
                    *names = folder().map(|d| list(&d)).unwrap_or_default();
                } else if let Some(name) = names.get(*at - 1) {
                    *page = Page::One { name: name.clone(), at: LOAD, armed: false };
                }
            }
            true
        }
        Page::One { name, at, armed } => {
            if act & BACK != 0 {
                *page = Page::open();
                return true;
            }
            if act & (UP | DOWN) != 0 {
                *at = step(*at, ONE_BACK + 1);
                *armed = false;
            } else if act & CONFIRM != 0 {
                match *at {
                    LOAD | DELETE if !*armed => {
                        *armed = true;
                        s.menu.note = Some(t(if *at == LOAD { "look.keybinds.load_again" } else { "look.keybinds.delete_again" }).to_owned());
                    }
                    LOAD => {
                        *armed = false;
                        load_named(s, &name.clone());
                    }
                    DELETE => {
                        delete_named(s, &name.clone());
                        *page = Page::open();
                    }
                    SHARE => {
                        let path = folder().and_then(|d| file_of(&d, name)).map(|p| p.display().to_string()).unwrap_or_default();
                        s.menu.note = Some(darner_core::i18n::format("look.keybinds.share_note", &[&path]));
                    }
                    _ => *page = Page::open(),
                }
            }
            true
        }
    }
}

fn save_current(s: &mut State) {
    let Some(dir) = folder() else {
        s.menu.note = Some(t("look.keybinds.no_folder").to_owned());
        return;
    };
    let name = next_name(&dir);
    match save(&dir, &current(&name)) {
        Ok(path) => {
            println!("settings       menu: keybind preset saved to {}", path.display());
            s.menu.note = Some(darner_core::i18n::format("look.keybinds.saved", &[&name, &path.display()]));
        }
        Err(e) => {
            println!("settings       menu: keybind preset not saved in {} ({e})", dir.display());
            s.menu.note = Some(darner_core::i18n::format("look.keybinds.not_saved", &[&e]));
        }
    }
}

fn load_named(s: &mut State, name: &str) {
    let Some(dir) = folder() else {
        s.menu.note = Some(t("look.keybinds.no_folder").to_owned());
        return;
    };
    let preset = match load(&dir, name) {
        Ok(p) => p,
        Err(why) => {
            println!("settings       menu: keybind preset {name} not loaded ({why})");
            s.menu.note = Some(darner_core::i18n::format("look.keybinds.broken", &[&why]));
            return;
        }
    };
    s.menu.note = Some(match mouse::apply_keybind_preset(preset.profile, &preset.binds) {
        Ok((profile, path)) => {
            println!("settings       menu: keybind preset {name} loaded, layout {} ({})", profile.as_str(), path.display());
            darner_core::i18n::format("look.keybinds.loaded", &[&name, &preset.ignored])
        }
        Err(e) => darner_core::i18n::format("look.mnk.not_saved", &[&e]),
    });
}

fn delete_named(s: &mut State, name: &str) {
    let Some(dir) = folder() else {
        s.menu.note = Some(t("look.keybinds.no_folder").to_owned());
        return;
    };
    s.menu.note = Some(match delete(&dir, name) {
        Ok(to) => {
            println!("settings       menu: keybind preset {name} moved to {}", to.display());
            darner_core::i18n::format("look.keybinds.deleted", &[&name, &to.display()])
        }
        Err(e) => darner_core::i18n::format("look.keybinds.not_deleted", &[&e]),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("darner-keybinds-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample(name: &str, profile: Profile) -> Preset {
        Preset {
            name: name.to_owned(),
            author: "Tester".to_owned(),
            darner: "dev".to_owned(),
            profile,
            binds: [("jump", "SPACE"), ("sprint", "LSHIFT, MOUSE4"), ("walk", "none")]
                .into_iter()
                .map(|(k, v)| (k, mouse::clean_binding(v).unwrap()))
                .collect(),
            ignored: 0,
        }
    }

    #[test]
    fn names_are_sanitised_for_file_names() {
        assert_eq!(sanitize_name("  My   keys 1 ").as_deref(), Some("My keys 1"));
        assert_eq!(sanitize_name("..\\..\\Windows\\evil").as_deref(), Some("Windowsevil"));
        assert_eq!(sanitize_name("a/b:c*d?e\"f<g>h|i").as_deref(), Some("abcdefghi"));
        assert_eq!(sanitize_name("trailing. . ").as_deref(), Some("trailing"));
        assert_eq!(sanitize_name("CON"), None);
        assert_eq!(sanitize_name("lpt1"), None);
        assert_eq!(sanitize_name("\u{0}\u{7}"), None);
        assert_eq!(sanitize_name("...."), None);
        assert_eq!(sanitize_name(&"x".repeat(100)).map(|n| n.len()), Some(MAX_NAME));
        assert_eq!(sanitize_name("Clavier français").as_deref(), Some("Clavier français"));
        // No name can climb out of the folder.
        for raw in ["../x", "..", "a\\..\\b", "C:\\x"] {
            let n = sanitize_name(raw).unwrap_or_default();
            assert!(!n.contains(['/', '\\', ':']) && !n.contains("..") && !n.starts_with('.'), "{raw} -> {n}");
        }
    }

    #[test]
    fn a_saved_preset_loads_back_the_same() {
        let dir = scratch("roundtrip");
        let p = sample("My keys 1", Profile::Custom);
        let path = save(&dir, &p).unwrap();
        assert_eq!(path, dir.join("My keys 1.ini"));
        assert!(save(&dir, &p).is_err(), "never over another");
        assert_eq!(list(&dir), vec!["My keys 1".to_owned()]);
        let back = load(&dir, "My keys 1").unwrap();
        assert_eq!(back, p);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("; author: Tester"), "{text}");
        assert!(text.contains("[bindings]\r\nprofile = custom\r\n"), "{text}");
        assert!(text.contains(&format!("sprint = {}", mouse::clean_binding("LSHIFT, MOUSE4").unwrap())), "{text}");
        assert_eq!(next_name(&dir), darner_core::i18n::format("look.keybinds.auto_name", &[&2]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_keys_and_lines_are_ignored() {
        let text = "[preset]\nformat = darner-keybinds\nversion = 1\nname = Shared\nshell = calc.exe\n\n\
                    [bindings]\nprofile = classic\njump = SPACE\nlaunch_missiles = F\njump_ = G\n\
                    sprint = C:\\Windows\\System32\\cmd.exe\ncover = Q, NOTAKEY\nthis line has no equals\n\
                    [other]\nexec = format c:\n";
        let p = parse(text, "file").unwrap();
        assert_eq!(p.name, "Shared");
        assert_eq!(p.profile, Profile::Classic);
        assert_eq!(p.binds, vec![("jump", mouse::clean_binding("SPACE").unwrap())]);
        assert_eq!(p.ignored, 6);
    }

    #[test]
    fn hostile_or_garbled_files_are_refused_and_change_nothing() {
        let dir = scratch("hostile");
        let ok = render(&sample("Good", Profile::Custom));
        let cases: Vec<(&str, String)> = vec![
            ("big", format!("{ok}{}", "; pad\n".repeat(20_000))),
            ("long", format!("{ok}jump = {}\n", "A".repeat(MAX_LINE + 1))),
            ("nul", format!("{ok}jump = A\u{0}B\n")),
            ("format", ok.replace("format = darner-keybinds", "format = something-else")),
            ("version", ok.replace("version = 1", "version = 99")),
            ("layout", ok.replace("profile = custom", "profile = ../../etc")),
            ("nolayout", ok.replace("profile = custom\r\n", "").replace("profile = custom\n", "")),
            ("nobindings", "[preset]\nformat = darner-keybinds\n".to_owned()),
            ("nokeys", "[bindings]\nprofile = custom\njump = NOTAKEY\n".to_owned()),
        ];
        for (name, text) in &cases {
            assert!(parse(text, name).is_err(), "{name} was read");
            fs::write(dir.join(format!("{name}.ini")), text).unwrap();
            assert!(load(&dir, name).is_err(), "{name} was loaded");
        }
        // Binary junk that is not UTF-8.
        fs::write(dir.join("junk.ini"), [0xff, 0xfe, 0x00, 0x80, 0x9c]).unwrap();
        assert!(load(&dir, "junk").is_err());
        // The oversized file is not even listed.
        assert!(!list(&dir).contains(&"big".to_owned()));
        // A name with a path in it is never opened.
        assert!(load(&dir, "..\\hostile\\nul").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_moves_the_file_into_deleted() {
        let dir = scratch("delete");
        let p = sample("Old", Profile::Custom);
        save(&dir, &p).unwrap();
        let to = delete(&dir, "Old").unwrap();
        assert_eq!(to, dir.join(DELETED).join("Old.ini"));
        assert!(!dir.join("Old.ini").exists());
        assert!(to.is_file());
        assert!(list(&dir).is_empty());
        save(&dir, &p).unwrap();
        assert_eq!(delete(&dir, "Old").unwrap(), dir.join(DELETED).join("Old (2).ini"));
        assert!(delete(&dir, "Old").is_err());
        assert!(delete(&dir, "../delete/x").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn loading_a_preset_restores_its_layout() {
        // A file on another layout, with one key changed.
        let start = "enabled = 1\nsensitivity = 2.50\nprofile = custom\njump = J\n";
        // The Classic layout as saved: loading it gives Classic again, the options kept.
        let classic = mouse::keybind_preset_applied("", Profile::Classic, &[]).0;
        let binds = mouse::binding_texts_of(&classic);
        let (text, end) = mouse::keybind_preset_applied(start, Profile::Classic, &binds);
        assert_eq!(end, Profile::Classic, "{text}");
        assert_eq!(mouse::profile_named_in(&text), Some(Profile::Classic));
        assert!(text.contains("sensitivity = 2.50"), "{text}");
        assert_eq!(mouse::binding_texts_of(&text), binds);
        // Classic with a key of its own: Custom, with that key.
        let mut changed = binds.clone();
        let jump = changed.iter_mut().find(|(k, _)| *k == "jump").unwrap();
        jump.1 = "F7".to_owned();
        let (text, end) = mouse::keybind_preset_applied(start, Profile::Classic, &changed);
        assert_eq!(end, Profile::Custom);
        assert_eq!(mouse::binding_texts_of(&text), changed);
        // Darner stays Darner, as a rebind keeps it.
        let darner = mouse::binding_texts_of(&mouse::keybind_preset_applied("", Profile::Darner, &[]).0);
        let (text, end) = mouse::keybind_preset_applied(start, Profile::Darner, &darner);
        assert_eq!(end, Profile::Darner);
        assert_eq!(mouse::binding_texts_of(&text), darner);
        // Custom: exactly the preset's keys, whatever the file had.
        let (text, end) = mouse::keybind_preset_applied(start, Profile::Custom, &changed);
        assert_eq!(end, Profile::Custom);
        assert_eq!(mouse::binding_texts_of(&text), changed);
    }

    #[test]
    fn the_list_saves_opens_and_backs_out() {
        use super::super::menu::{BACK, CONFIRM, DOWN};
        let mut page = Page::All { names: vec!["A".to_owned(), "B".to_owned()], at: 0 };
        assert_eq!(view(&page).rows.len(), 4);
        let dir = scratch("list");
        let opts = darner_game::settings::SETTINGS
            .iter()
            .map(|def| super::super::Opt { def, wanted: None, running: None, queued: None, title: None, env: None })
            .collect();
        let mut s = State {
            path: dir.join("settings.ini"),
            file: super::super::file::File::parse(""),
            opts,
            menu: super::super::menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        };
        assert!(act(&mut s, &mut page, DOWN));
        assert!(act(&mut s, &mut page, DOWN));
        assert!(act(&mut s, &mut page, CONFIRM));
        assert!(matches!(&page, Page::One { name, at: LOAD, armed: false } if name == "B"));
        assert_eq!(view(&page).rows.len(), 4);
        assert!(act(&mut s, &mut page, DOWN));
        assert!(act(&mut s, &mut page, DOWN));
        assert!(act(&mut s, &mut page, CONFIRM));
        assert_eq!(s.menu.note.as_deref(), Some(t("look.keybinds.delete_again")));
        assert!(act(&mut s, &mut page, DOWN));
        assert!(matches!(&page, Page::One { at: ONE_BACK, armed: false, .. }));
        assert!(act(&mut s, &mut page, BACK));
        assert!(matches!(&page, Page::All { .. }));
        assert!(!act(&mut s, &mut page, BACK));
        let _ = fs::remove_dir_all(&dir);
    }
}
