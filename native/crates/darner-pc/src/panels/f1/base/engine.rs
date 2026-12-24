//! "Start the game as": this program lies in a folder `native` beside Darner, which starts it or the console's program, as the menu's file says.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static CLASSIC: AtomicBool = AtomicBool::new(false);

pub(crate) fn choose(engine: &str) {
    CLASSIC.store(engine.eq_ignore_ascii_case("classic"), Relaxed);
}

/// Which file Darner is, as it says itself when it starts this program: a player may have given it another name.
const DARNER: &str = "DARNER_PROGRAM";

/// Darner: the file it named, or `darner.exe` in the folder above.
fn darner(own: &Path, named: Option<PathBuf>) -> Option<PathBuf> {
    let above = || Some(own.parent()?.parent()?.join("darner.exe"));
    named.filter(|named| named.is_file() && named != own).or_else(|| above().filter(|darner| darner.is_file()))
}

/// What a restart starts: this program (`own`), or Darner where the player wants the console's.
pub(crate) fn program(own: PathBuf) -> PathBuf {
    if !CLASSIC.load(Relaxed) {
        return own;
    }
    darner(&own, std::env::var_os(DARNER).map(PathBuf::from)).unwrap_or_else(|| {
        tracing::warn!("settings: Darner's program is not found, so the restart cannot be the classic one: close the game and start Darner's file");
        own
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darner_is_found_under_the_name_a_player_gave_it() {
        let at = std::env::temp_dir().join(format!("darner-engine-{}", std::process::id()));
        std::fs::create_dir_all(at.join("native")).unwrap();
        let own = at.join("native/darner.exe");
        let named = at.join("Darner v1.exe");
        [&own, &named].into_iter().for_each(|file| std::fs::write(file, "").unwrap());
        assert_eq!(darner(&own, Some(named.clone())), Some(named.clone()));
        assert_eq!(darner(&own, None), None, "no file of the usual name");
        assert_eq!(darner(&own, Some(own.clone())), None, "this program is not it");
        let usual = at.join("darner.exe");
        std::fs::write(&usual, "").unwrap();
        assert_eq!([None, Some(at.join("gone.exe"))].map(|named| darner(&own, named)), [Some(usual.clone()), Some(usual)]);
        let _ = std::fs::remove_dir_all(&at);
    }
}
