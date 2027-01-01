//! Player profiles: several people on one PC, each with their own game saves.
//!
//! The list is `profiles.txt` in the title's data folder (`<data>\<title id>`), one profile a
//! line: its id, its colour (an index of the picker's palette) and its name, tab-separated.
//! The first profile, [`MAIN`], always exists and is the folder as it was before profiles:
//! its saves and storage stay where they are. Every other profile has a folder of its own,
//! `<data>\<title id>\profiles\<id>`, laid out the same way (`saves`, `storage`, a waiting
//! save import), so everything that works on the data folder works on a profile's.
//!
//! `DARNER_PROFILE` names the one that plays, else it is the first; the menu starts the game again with another
//! ([`super::switch_profile`]). From Darner's `profiles.rs` (GPL-3.0-or-later).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The first profile's id: the data folder itself.
pub const MAIN: &str = "main";
/// Whoever plays the menu's benchmark (`panels/f1/base/optimise.rs`): a folder like any other profile's, in no list. Only `DARNER_PROFILE` names it.
pub const BENCHMARK: &str = "benchmark";

/// Who plays the saves others share ([`super::import_for_community`]). A number no profile the player adds comes to, so it is found again under any name.
pub const COMMUNITY: &str = "p999";

pub fn benchmark() -> Profile {
    Profile { id: BENCHMARK.to_owned(), colour: 0, name: "Benchmark".to_owned() }
}

/// Names are cut to this many characters.
pub const NAME_CHARS: usize = 16;
/// Colours the picker has; a new profile takes the next.
pub const COLOURS: u8 = 8;
/// At most this many profiles (the picker shows them in one row).
pub const MOST: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    pub colour: u8,
    pub name: String,
}

fn list_file(data: &Path) -> PathBuf {
    data.join("profiles.txt")
}

/// A name as kept: no control characters, trimmed, at most [`NAME_CHARS`]; `None` if nothing
/// is left.
pub fn clean_name(raw: &str) -> Option<String> {
    let name: String = raw.chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(NAME_CHARS).collect();
    let name = name.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

/// Whether `id` is one we give out (`main`, `p2`...): it becomes a folder name.
fn valid_id(id: &str) -> bool {
    id == MAIN || (id.len() <= 4 && id.strip_prefix('p').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

fn parse(text: &str) -> Vec<Profile> {
    let mut out: Vec<Profile> = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(id), Some(colour), Some(name)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let id = id.trim();
        if !valid_id(id) || out.iter().any(|p| p.id == id) || out.len() >= MOST {
            continue;
        }
        let Some(name) = clean_name(name) else { continue };
        out.push(Profile { id: id.to_owned(), colour: colour.trim().parse::<u8>().unwrap_or(0) % COLOURS, name });
    }
    // The first profile always exists, first.
    match out.iter().position(|p| p.id == MAIN) {
        Some(0) => {}
        Some(at) => {
            let main = out.remove(at);
            out.insert(0, main);
        }
        None => out.insert(0, Profile { id: MAIN.to_owned(), colour: 0, name: "Player 1".to_owned() }),
    }
    out
}

fn print(profiles: &[Profile]) -> String {
    profiles.iter().map(|p| format!("{}\t{}\t{}\n", p.id, p.colour, p.name)).collect()
}

/// The profiles of the title whose data folder is `data`, the first one first; just that one
/// when there is no list.
pub fn load(data: &Path) -> Vec<Profile> {
    parse(&std::fs::read_to_string(list_file(data)).unwrap_or_default())
}

/// Writes the list: to a new file, renamed over the old one.
pub fn save(data: &Path, profiles: &[Profile]) -> std::io::Result<()> {
    std::fs::create_dir_all(data)?;
    let file = list_file(data);
    let new = file.with_extension("txt.new");
    std::fs::write(&new, print(profiles))?;
    std::fs::rename(&new, &file)
}

/// A new profile after the others, named "Player N" with the next colour; `None` when there
/// are [`MOST`] already. The list is written, the profile's folder is made at its first start.
pub fn add(data: &Path) -> std::io::Result<Option<Profile>> {
    let mut profiles = load(data);
    if profiles.len() >= MOST {
        return Ok(None);
    }
    let n = (2..).find(|n| !profiles.iter().any(|p| p.id == format!("p{n}"))).unwrap_or(2);
    let taken = |name: &str| profiles.iter().any(|p| p.name.eq_ignore_ascii_case(name));
    let name = (n..).map(|k| format!("Player {k}")).find(|name| !taken(name)).unwrap_or_default();
    let colour = (0..COLOURS).find(|c| !profiles.iter().any(|p| p.colour == *c)).unwrap_or(0);
    let profile = Profile { id: format!("p{n}"), colour, name };
    profiles.push(profile.clone());
    save(data, &profiles)?;
    Ok(Some(profile))
}

/// Whether the community profile is there, or there is room for it.
pub fn community_fits(data: &Path) -> bool {
    let profiles = load(data);
    profiles.len() < MOST || profiles.iter().any(|p| p.id == COMMUNITY)
}

/// The community profile, added to the list if it is not in it; `None` when there are [`MOST`] others.
pub fn community(data: &Path) -> std::io::Result<Option<Profile>> {
    let mut profiles = load(data);
    if let Some(there) = profiles.iter().find(|p| p.id == COMMUNITY) {
        return Ok(Some(there.clone()));
    }
    if profiles.len() >= MOST {
        return Ok(None);
    }
    let colour = (0..COLOURS).find(|c| !profiles.iter().any(|p| p.colour == *c)).unwrap_or(0);
    let profile = Profile { id: COMMUNITY.to_owned(), colour, name: "Community".to_owned() };
    profiles.push(profile.clone());
    save(data, &profiles)?;
    Ok(Some(profile))
}

/// Gives profile `id` another name; `false` if there is no such profile or no name is left.
pub fn rename(data: &Path, id: &str, name: &str) -> std::io::Result<bool> {
    let mut profiles = load(data);
    let (Some(name), Some(profile)) = (clean_name(name), profiles.iter_mut().find(|p| p.id == id)) else {
        return Ok(false);
    };
    profile.name = name;
    save(data, &profiles)?;
    Ok(true)
}

/// Deletes profile `id`: its folder (saves, storage) goes to the Recycle Bin, so a slip can be
/// undone there, then it leaves the list. `false` for the first profile (its folder is the data
/// folder itself, every profile's list included) and for one not in the list.
///
/// The folder goes first. A list that still names a profile is put right by deleting again;
/// a folder left behind would become the saves of the next profile added, which takes the
/// freed id.
pub fn remove(data: &Path, id: &str) -> std::io::Result<bool> {
    let mut profiles = load(data);
    if id == MAIN || !profiles.iter().any(|p| p.id == id) {
        return Ok(false);
    }
    let own = folder(data, id);
    if own.exists() {
        discard(&own)?;
    }
    profiles.retain(|p| p.id != id);
    save(data, &profiles)?;
    Ok(true)
}

/// Sends `folder` to the Recycle Bin (deleted outright on a drive without one).
#[cfg(not(test))]
fn discard(folder: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW};
    // The shell wants a full path without the `\\?\` prefix, in a list ended by two NULs.
    let full = std::path::absolute(folder)?;
    let plain = full.to_str().and_then(|s| s.strip_prefix(r"\\?\")).map_or(full.clone(), PathBuf::from);
    let from: Vec<u16> = plain.as_os_str().encode_wide().chain([0, 0]).collect();
    // SAFETY: a structure of numbers and pointers that may be null.
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16;
    // SAFETY: `from` outlives the call and ends in two NULs; no window, no progress title.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted != 0 || plain.exists() {
        return Err(std::io::Error::other(format!("not moved to the Recycle Bin (code {code:#x})")));
    }
    Ok(())
}

/// Tests delete outright: no test fills the Recycle Bin.
#[cfg(test)]
fn discard(folder: &Path) -> std::io::Result<()> {
    std::fs::remove_dir_all(folder)
}

/// Profile `id`'s folder: `data` itself for the first, `data\profiles\<id>` for the others.
pub fn folder(data: &Path, id: &str) -> PathBuf {
    if id == MAIN { data.to_path_buf() } else { data.join("profiles").join(id) }
}

/// The title's data folder (the shared one, where the list is) and the profile playing.
static ACTIVE: Mutex<Option<(PathBuf, Profile)>> = Mutex::new(None);

/// Says which profile this run plays (before the title starts).
pub fn set_active(data: &Path, profile: Profile) {
    *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some((data.to_path_buf(), profile));
}

/// The profile playing, once the start has said it.
pub fn active() -> Option<Profile> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|a| a.1.clone())
}

/// The title's shared data folder, where the list is.
pub fn data_folder() -> Option<PathBuf> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|a| a.0.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_for(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("larp-profiles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn without_a_list_there_is_the_first_profile() {
        let data = folder_for("none");
        let profiles = load(&data);
        assert_eq!(profiles.len(), 1);
        assert_eq!((profiles[0].id.as_str(), profiles[0].name.as_str()), (MAIN, "Player 1"));
        assert_eq!(folder(&data, MAIN), data);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn added_profiles_get_the_next_id_name_colour_and_their_own_folder() {
        let data = folder_for("add");
        let second = add(&data).unwrap().unwrap();
        let third = add(&data).unwrap().unwrap();
        assert_eq!((second.id.as_str(), second.name.as_str(), second.colour), ("p2", "Player 2", 1));
        assert_eq!((third.id.as_str(), third.name.as_str(), third.colour), ("p3", "Player 3", 2));
        assert_eq!(load(&data).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), [MAIN, "p2", "p3"]);
        assert_eq!(folder(&data, "p2"), data.join("profiles").join("p2"));
        for _ in 0..MOST {
            let _ = add(&data).unwrap();
        }
        assert_eq!(load(&data).len(), MOST);
        assert_eq!(add(&data).unwrap(), None);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn names_are_cleaned_and_renaming_is_kept() {
        let data = folder_for("rename");
        add(&data).unwrap();
        assert!(rename(&data, "p2", "  Lu\tcia the very long name here ").unwrap());
        assert_eq!(load(&data)[1].name, "Lucia the very l");
        assert!(!rename(&data, "p2", " \t ").unwrap());
        assert!(!rename(&data, "p9", "Nobody").unwrap());
        assert!(rename(&data, MAIN, "Jason").unwrap());
        assert_eq!(load(&data)[0].name, "Jason");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn deleting_a_profile_takes_its_folder_and_frees_its_id() {
        let data = folder_for("remove");
        add(&data).unwrap();
        add(&data).unwrap();
        let saves = folder(&data, "p2").join("saves");
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("slot0"), b"x").unwrap();
        assert!(remove(&data, "p2").unwrap());
        assert!(!folder(&data, "p2").exists());
        assert_eq!(load(&data).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), [MAIN, "p3"]);
        // The next profile takes the id, with none of the old one's saves.
        let next = add(&data).unwrap().unwrap();
        assert_eq!((next.id.as_str(), next.name.as_str()), ("p2", "Player 2"));
        assert!(!folder(&data, "p2").exists());
        // A profile never started has no folder; it still goes.
        assert!(remove(&data, "p3").unwrap());
        // The first profile and unknown ones stay, and so does the data folder.
        assert!(!remove(&data, MAIN).unwrap());
        assert!(!remove(&data, "p9").unwrap());
        assert_eq!(load(&data).len(), 2);
        assert!(data.exists());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_list_changed_by_hand_cannot_name_a_folder_outside() {
        let profiles = parse("..\\..\\x\t1\tEvil\np2\t3\tReal\np2\t4\tTwice\nmain\t9\tMe\n");
        assert_eq!(profiles.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), [MAIN, "p2"]);
        assert_eq!((profiles[0].name.as_str(), profiles[0].colour), ("Me", 1));
        assert_eq!(profiles[1].name, "Real");
    }

    #[test]
    fn the_community_profile_is_one_and_takes_nobodys_place() {
        let data = std::env::temp_dir().join(format!("darner-community-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let there = community(&data).unwrap().unwrap();
        assert_eq!((there.id.as_str(), load(&data).len()), (COMMUNITY, 2));
        // Found again under another name, and the numbers of the player's own go on as they did.
        assert!(rename(&data, COMMUNITY, "Others").unwrap());
        assert_eq!(community(&data).unwrap().unwrap().name, "Others");
        assert_eq!(add(&data).unwrap().unwrap().id, "p2");
        while add(&data).unwrap().is_some() {}
        assert!(community_fits(&data) && community(&data).unwrap().is_some());
        // No room: nobody is put out.
        assert!(remove(&data, COMMUNITY).unwrap() && add(&data).unwrap().is_some());
        assert!(!community_fits(&data));
        assert_eq!((community(&data).unwrap(), load(&data).len()), (None, MOST));
        let _ = std::fs::remove_dir_all(&data);
    }
}
