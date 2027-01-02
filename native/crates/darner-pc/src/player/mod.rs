//! What the player has besides the game's own (docs/PC_SYSTEM.md, "The player's things"): profiles, saves to share, logs to send, and the game
//! begun anew. The menu's rows call these; each of them comes back at once or after some reading and writing, and none asks anybody anything: what
//! could lose something says [`Done::AsksFirst`] until it is called with `sure`.
pub mod logs;
pub(crate) mod photos;
pub mod profiles;
pub mod save_share;
pub mod zip;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use crate::system;
use profiles::Profile;

/// Which profile plays.
pub(crate) const PROFILE: &str = "DARNER_PROFILE";

/// What came of a wish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Yes,
    /// Nothing has changed yet: the player has to say yes to this first.
    AsksFirst(&'static str),
}

/// The folder of the player's data that all profiles share (`settings.ini`, `crashes.log`).
static SHARED: OnceLock<PathBuf> = OnceLock::new();

/// At the start, once nobody else plays: settles who does, puts a save in place that waits for it, and says where the profile's `saves` and `storage`
/// are. `data`: the player's folder, `game`: the one with the game's files.
pub(crate) fn begins(data: &Path, game: &Path) -> PathBuf {
    let own = picks(data);
    if let Some(said) = save_share::start(&own, game) {
        tracing::info!("{said}");
    }
    own
}

/// In the launcher: as [`begins`], but a save that waits is left to the game's own start. The menu can take in and give out saves from here on.
pub(crate) fn looks(data: &Path, game: &Path) {
    save_share::knows(&picks(data), game);
}

/// Who plays, and the folder of their saves: nothing is done to those yet.
pub(crate) fn picks(data: &Path) -> PathBuf {
    let _ = SHARED.set(data.to_owned());
    let mut all = profiles::load(data);
    let listed = all.len();
    all.push(profiles::benchmark());
    let wanted = std::env::var(PROFILE).ok().map(|id| id.trim().to_owned()).filter(|id| !id.is_empty());
    let found = wanted.as_ref().and_then(|id| all.iter().find(|p| p.id == *id));
    if let (Some(id), None) = (&wanted, found) {
        tracing::warn!("{PROFILE}={id}: there is no such profile; the first one plays");
    }
    let plays = found.unwrap_or(&all[0]).clone();
    let own = profiles::folder(data, &plays.id);
    if listed > 1 || plays.id != profiles::MAIN {
        tracing::info!("profile {} of {} plays ({}), with its saves in {}", plays.id, listed, plays.name, own.display());
    }
    profiles::set_active(data, plays);
    own
}

// ---- Profiles ----------------------------------------------------------------------------------------------------------------------------

/// All profiles, the first one first.
pub fn all_profiles() -> Vec<Profile> {
    SHARED.get().map(|data| profiles::load(data)).unwrap_or_default()
}

/// One more, with saves of its own; `None`: there are as many as there can be. It plays once it is switched to.
pub fn add_profile() -> std::io::Result<Option<Profile>> {
    profiles::add(shared()?)
}

/// Starts the game again with this profile.
pub fn switch_profile(id: &str) -> Result<(), String> {
    if !all_profiles().iter().any(|p| p.id == id) {
        return Err(format!("there is no profile {id}"));
    }
    system::again(vec![(PROFILE, id.to_owned())], Vec::new());
    Ok(())
}

fn shared() -> std::io::Result<&'static Path> {
    SHARED.get().map(PathBuf::as_path).ok_or_else(|| std::io::Error::other("the game has not begun"))
}

// ---- Saves -------------------------------------------------------------------------------------------------------------------------------

fn save_folders() -> std::io::Result<(PathBuf, PathBuf)> {
    save_share::data().zip(save_share::share()).ok_or_else(|| std::io::Error::other("the game has not begun"))
}

/// The save of the profile that plays, in a new zip in `Saves` beside the game's program. (What the game handed in is on disk first.)
pub fn export_save() -> std::io::Result<PathBuf> {
    const AT_MOST: Duration = Duration::from_secs(5);
    let (data, share) = save_folders()?;
    if !system::saves_settle(AT_MOST) {
        return Err(std::io::Error::other("the game is still saving"));
    }
    save_share::export(&data, &share, &format!("save {}", save_share::stamp()))
}

/// What [`import_save`] can take, the newest first.
pub fn saves_to_import() -> Vec<String> {
    save_share::share().map(|share| save_share::exports(&share)).unwrap_or_default()
}

/// Has the save `name` of `Saves` wait for the next start, which puts the one it replaces into a zip first. Behind a yes [`restart`] is next: what
/// the game saves until then is in that zip only.
pub fn import_save(name: &str, sure: bool) -> std::io::Result<Done> {
    let (data, share) = save_folders()?;
    import(&data, &share, name, sure)
}

fn import(data: &Path, share: &Path, name: &str, sure: bool) -> std::io::Result<Done> {
    if !saves_to(share, name) {
        return Err(not_there(share, name));
    }
    if !sure && has_a_save(data) {
        return Ok(Done::AsksFirst("This save takes the place of the one you have. That one is zipped into the Saves folder first."));
    }
    save_share::stage(data, share, name)?;
    tracing::info!("the save {name} takes the place of the one there is at the next start");
    Ok(Done::Yes)
}

/// Has the save `name` of `Saves` wait for the community profile, which is made if there is none yet: the profile to begin again as. The save of who
/// plays now is not touched. `None`: there is no room for one more profile.
pub fn import_for_community(name: &str) -> std::io::Result<Option<Profile>> {
    let (playing, share) = save_folders()?;
    for_community(shared()?, &playing, &share, name)
}

fn for_community(data: &Path, playing: &Path, share: &Path, name: &str) -> std::io::Result<Option<Profile>> {
    if !saves_to(share, name) {
        return Err(not_there(share, name));
    }
    if !profiles::community_fits(data) {
        return Ok(None);
    }
    let own = profiles::folder(data, profiles::COMMUNITY);
    save_share::stage(&own, share, name)?;
    // (The game's picture and sound as the player has them. Without them it asks for them anew, which is no reason not to play.)
    if let Err(e) = save_share::settings_too(playing, &own) {
        tracing::warn!("the game's settings did not come along to the community profile: {e}");
    }
    // (In the list last: a save that could not be read leaves no profile behind.)
    let profile = profiles::community(data)?;
    tracing::info!("the save {name} waits for the community profile's next start");
    Ok(profile)
}

fn not_there(share: &Path, name: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::NotFound, format!("{name} is not in {}", share.display()))
}

/// (Only what is offered: a name is no path to somewhere else.)
fn saves_to(share: &Path, name: &str) -> bool {
    save_share::exports(share).iter().any(|n| n == name)
}

/// Whether there is a file in the save's folder.
fn has_a_save(data: &Path) -> bool {
    fn file_in(folder: &Path) -> bool {
        // (A folder that cannot be read may have one.)
        std::fs::read_dir(folder).map_or_else(|e| e.kind() != std::io::ErrorKind::NotFound, |all| all.flatten().any(|e| e.path().is_file() || file_in(&e.path())))
    }
    file_in(&data.join("saves"))
}

// ---- Logs --------------------------------------------------------------------------------------------------------------------------------

/// The logs and settings in a new zip in Darner's folder `logs`, with the player's name left out of paths.
pub fn zip_logs() -> std::io::Result<PathBuf> {
    // (What no list of pipelines had, a player's log only counts: numbers, no code and no names.)
    let own = crate::render::met_here().map(|list| ("cache/pipelines/pc/created.bin".to_owned(), list));
    with_report_sources(|logs, files, to| logs::collect(logs, files, own, to, &stamp_for_a_name(), save_share::dos_now()))
}

pub(crate) fn stamp_for_a_name() -> String {
    save_share::stamp().replace(' ', "_")
}

type Named<'a> = [(&'a str, PathBuf)];

pub(crate) fn with_report_sources<T>(take: impl FnOnce(&Named, &Named, &Path) -> std::io::Result<T>) -> std::io::Result<T> {
    let data = shared()?;
    let of = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = of("DARNER_HOME").or_else(|| Some(of("LOCALAPPDATA")?.join("darner")));
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("logs")));
    let mut logs: Vec<_> = home.iter().map(|home| ("logs", home.join("logs"))).chain(beside.map(|at| ("logs-beside-the-game", at))).collect();
    let keys = home.as_deref().map(logs::keys).unwrap_or_default();
    let to = home.map_or_else(|| data.to_owned(), |home| home.join("logs"));
    let mut files = vec![("settings.ini", data.join("settings.ini")), ("crashes.log", data.join("crashes.log"))];
    files.extend(darner_input::mnk::bindings_path().map(|path| ("bindings.ini", path)));
    files.extend(darner_input::controls_ini_path().map(|path| ("controls.ini", path)));
    files.extend(keys.iter().map(|(name, path)| (name.as_str(), path.clone())));
    files.extend(of("DARNER_LOG_FILE").filter(|own| logs.iter().all(|(_, folder)| own.parent() != Some(folder))).map(|own| ("this-run.log", own)));
    logs.retain(|(_, folder)| folder.is_dir());
    take(&logs, &files, &to)
}

// ---- The end, and anew -------------------------------------------------------------------------------------------------------------------

/// The game ends as if its window were closed: it is told, and what it handed in to be saved is on disk before it is gone. (Every setting is written
/// as it is changed.)
pub fn save_and_quit() {
    system::end("the player leaves by the menu");
}

/// The same, and it begins again with the profile that plays now.
pub fn restart() {
    system::again(Vec::new(), Vec::new());
}

/// Begins again, and looks before play whether every pipeline is there for this card and its driver; those that are not are compiled.
pub fn preload_and_restart() {
    system::again(vec![(crate::render::ANEW, "look".to_owned())], Vec::new());
}

/// Begins again without the pipelines compiled for this card, which are then all compiled anew. (The programs and lists they are made of stay.)
pub fn clear_shaders_and_restart(sure: bool) -> Done {
    if !sure {
        return Done::AsksFirst("Every shader is compiled again before the game starts. That takes many minutes.");
    }
    system::again(vec![(crate::render::ANEW, "clear".to_owned())], Vec::new());
    Done::Yes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_that_is_there_is_not_replaced_without_a_yes() {
        let at = std::env::temp_dir().join(format!("larp-player-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let (data, share) = (at.join("data"), at.join("share"));
        let put = |path: PathBuf, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        put(share.join("theirs/saves/a/0"), "theirs");
        // Nothing to lose.
        std::fs::create_dir_all(data.join("saves/a")).unwrap();
        assert!(!has_a_save(&data) && !has_a_save(&at.join("nowhere")));
        assert_eq!(import(&data, &share, "theirs", false).unwrap(), Done::Yes);
        std::fs::remove_dir_all(data.join("import-pending")).unwrap();
        put(data.join("saves/a/0"), "mine");
        assert!(matches!(import(&data, &share, "theirs", false).unwrap(), Done::AsksFirst(_)));
        assert!(!save_share::staged(&data));
        assert_eq!(import(&data, &share, "theirs", true).unwrap(), Done::Yes);
        assert!(save_share::staged(&data) && std::fs::read_to_string(data.join("saves/a/0")).unwrap() == "mine");
        assert!(import(&data, &share, r"..\data", true).is_err());
        std::fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn a_shared_save_plays_in_the_community_profile_and_the_players_own_stays() {
        const HOME: &str = "saves/0009000000000001/00000000-0000-0000-0000-00007952987a";
        const SLOT: &str = "SARC0001~f3a9b5e1a0576e49/v3/0";
        const SETTINGS: &str = "SettingsProfileSettings~0b4e25fca06268d0/v5/0";
        let at = std::env::temp_dir().join(format!("darner-community-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let (data, share) = (at.join("data"), at.join("share"));
        let put = |path: &Path, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        let (mine, theirs) = (data.join(HOME), profiles::folder(&data, profiles::COMMUNITY).join(HOME));
        put(&mine.join(SLOT), "my progress");
        put(&mine.join(SETTINGS), "my settings");
        for (name, text) in [("01 - one", "one"), ("02 - two", "two")] {
            put(&share.join(name).join(HOME).join(SLOT), text);
            put(&share.join(name).join(HOME).join(SETTINGS), "their settings");
        }
        put(&share.join("broken.zip"), "no zip");
        let own = profiles::folder(&data, profiles::COMMUNITY);
        let zips = || save_share::exports(&share).into_iter().filter(|name| name.starts_with("backup")).collect::<Vec<_>>();

        // What is no save, or not in `Saves`, leaves no profile behind.
        assert!(for_community(&data, &data, &share, "broken.zip").is_err() && for_community(&data, &data, &share, r"..\data").is_err());
        assert_eq!(profiles::load(&data).len(), 1);

        let plays = for_community(&data, &data, &share, "01 - one").unwrap().unwrap();
        assert_eq!((plays.id.as_str(), profiles::load(&data).len()), (profiles::COMMUNITY, 2));
        assert!(save_share::staged(&own) && !save_share::staged(&data));
        save_share::apply(&own, &share, "t1").unwrap().unwrap();
        assert_eq!((read(&theirs.join(SLOT)), read(&theirs.join(SETTINGS))), ("one".into(), "my settings".into()));
        // Only settings were there: no save to keep, and no empty zip among the player's.
        assert_eq!(zips(), Vec::<String>::new());

        // Played on, other settings chosen there, and another one taken while that profile plays: what was played is kept, and so are the settings.
        put(&theirs.join(SLOT), "one, played on");
        put(&theirs.join(SETTINGS), "settings there");
        assert_eq!(for_community(&data, &own, &share, "02 - two").unwrap(), Some(plays));
        save_share::apply(&own, &share, "t2").unwrap().unwrap();
        assert_eq!((read(&theirs.join(SLOT)), read(&theirs.join(SETTINGS))), ("two".into(), "settings there".into()));
        assert_eq!(zips(), ["backup before import t2.zip"]);
        let kept = zip::read(&std::fs::read(share.join(&zips()[0])).unwrap()).unwrap();
        assert!(kept.iter().any(|(_, bytes)| bytes == b"one, played on"));

        // No room for the profile: nothing waits for it.
        assert!(profiles::remove(&data, profiles::COMMUNITY).unwrap());
        while profiles::add(&data).unwrap().is_some() {}
        assert_eq!(for_community(&data, &data, &share, "01 - one").unwrap(), None);
        assert!(!own.exists());
        // Nothing of the player's own has changed in all that.
        assert_eq!((read(&mine.join(SLOT)), read(&mine.join(SETTINGS))), ("my progress".into(), "my settings".into()));
        assert!(!save_share::staged(&data));
        std::fs::remove_dir_all(&at).unwrap();
    }
}
