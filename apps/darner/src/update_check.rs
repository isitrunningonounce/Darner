//! At the start: is a newer Darner release out? Asked in the background
//! while the game starts; when one is newer than this build, the console
//! and the start's notice at the top of the picture say so. One small
//! request for the newest release's name (Windows' own curl.exe, 5 s at
//! most); nothing is downloaded and nothing but the request is sent.
//! `DARNER_UPDATE_CHECK=0` turns it off. A build whose name is no release
//! tag (a test build, `dev`) is never told to update.

/// Where new builds are posted: the exe is not attached to releases (the
/// repository host's download quota), only announced there.
const DOWNLOAD_AT: &str = "https://fluxer.gg/tvbi7U5D";
/// The newest release's tag, from the repository host's public API.
const LATEST_RELEASE_API: &str = "https://git.gtahub.st/api/v1/repos/TrustNo1/Darner/releases/latest";

/// The release tag a build name stands on: `v2026.12.02.01-3` (three commits
/// after the tag) is `v2026.12.02.01`; a name that is no release tag has none.
fn release_of(build: &str) -> Option<&str> {
    let (tag, since) = build.split_once('-').unwrap_or((build, "0"));
    if since.is_empty() || !since.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let digits = tag.strip_prefix('v')?;
    let parts: Vec<&str> = digits.split('.').collect();
    (parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))).then_some(tag)
}

/// Whether `latest` (a release tag) is newer than the release `build` stands on.
/// Tags are `vYYYY.MM.DD.NN` with fixed widths, so they compare as text.
fn newer_release<'a>(build: &str, latest: &'a str) -> Option<&'a str> {
    let ours = release_of(build)?;
    let theirs = release_of(latest)?;
    (theirs.len() == ours.len() && theirs > ours).then_some(theirs)
}

/// The `tag_name` of the API's release JSON.
fn tag_name(json: &str) -> Option<&str> {
    let at = json.find("\"tag_name\"")? + "\"tag_name\"".len();
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(&rest[..rest.find('"')?])
}

/// Starts the check (call once, before the title starts).
pub(crate) fn start() {
    let build = darner_gpu::build_name();
    if std::env::var("DARNER_UPDATE_CHECK").is_ok_and(|v| v.trim() == "0") || release_of(build).is_none() {
        return;
    }
    std::thread::spawn(move || {
        let mut curl = std::process::Command::new("curl.exe");
        curl.args(["-s", "-f", "--max-time", "5", "-H", "Accept: application/json", LATEST_RELEASE_API]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            curl.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let Ok(out) = curl.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output() else { return };
        let json = String::from_utf8_lossy(&out.stdout);
        let Some(newer) = tag_name(&json).and_then(|latest| newer_release(build, latest)) else { return };
        println!("A newer Darner is out: {newer} (this is {build}). Get it from {DOWNLOAD_AT}");
        tracing::info!(newer, build, "update check: a newer release is out");
        let line = format!("NEW VERSION {newer} IS OUT: {}", DOWNLOAD_AT.trim_start_matches("https://").to_ascii_uppercase());
        darner_gpu::start_notice::add(&[&line]);
    });
}

#[cfg(test)]
mod tests {
    use super::{newer_release, release_of, tag_name};

    #[test]
    fn release_names_and_others() {
        assert_eq!(release_of("v2026.12.08.01"), Some("v2026.12.08.01"));
        assert_eq!(release_of("v2026.12.08.01-12"), Some("v2026.12.08.01"));
        assert_eq!(release_of("dev"), None);
        assert_eq!(release_of("dev-2026.12.10"), None);
        assert_eq!(release_of("v2026.12.08.01-test"), None);
    }

    #[test]
    fn only_a_later_release_is_newer() {
        assert_eq!(newer_release("v2026.12.08.01", "v2026.12.09.01"), Some("v2026.12.09.01"));
        assert_eq!(newer_release("v2026.12.08.01-4", "v2026.12.08.02"), Some("v2026.12.08.02"));
        assert_eq!(newer_release("v2026.12.10.01", "v2026.12.08.01"), None);
        assert_eq!(newer_release("v2026.12.08.01", "v2026.12.08.01"), None);
        assert_eq!(newer_release("dev", "v2026.12.08.01"), None);
    }

    #[test]
    fn the_tag_is_read_from_the_json() {
        assert_eq!(tag_name(r#"{"id":1,"tag_name" : "v2026.12.08.01","name":"x"}"#), Some("v2026.12.08.01"));
        assert_eq!(tag_name("{}"), None);
    }
}
