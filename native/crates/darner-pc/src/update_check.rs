//! Is a newer Darner out? Asked once at the start, by a thread of its own; a notice over the picture says so. (Darner's `update_check.rs`,
//! GPL-3.0-or-later.) One small request for the newest release's name, with Windows' own curl and five seconds at most; nothing is downloaded and
//! nothing else is sent. `DARNER_UPDATE_CHECK=0`: not asked. A program whose build name (`DARNER_BUILD_ID`) is no release's never asks.

use std::os::windows::process::CommandExt;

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

/// Once, at the start.
pub(crate) fn start() {
    let build = option_env!("DARNER_BUILD_ID").unwrap_or("dev").trim();
    if std::env::var("DARNER_UPDATE_CHECK").is_ok_and(|v| v.trim() == "0") || release_of(build).is_none() {
        return tracing::info!("update check: not asked for {build}");
    }
    let ask = move || {
        const NO_WINDOW: u32 = 0x0800_0000;
        let mut curl = std::process::Command::new("curl.exe");
        curl.args(["-s", "-f", "--max-time", "5", "-H", "Accept: application/json", LATEST_RELEASE_API]).creation_flags(NO_WINDOW);
        let Ok(out) = curl.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output() else {
            return tracing::info!("update check: Windows' curl did not start");
        };
        let said = String::from_utf8_lossy(&out.stdout);
        match tag_name(&said) {
            None => tracing::info!("update check: no answer"),
            Some(latest) => match newer_release(build, latest) {
                None => tracing::info!("update check: {latest} is the newest release, this is {build}"),
                Some(newer) => {
                    tracing::info!("update check: {newer} is out, this is {build}");
                    crate::panels::notice(format!("New version {newer} is out"), DOWNLOAD_AT.trim_start_matches("https://"));
                }
            },
        }
    };
    let _ = std::thread::Builder::new().name("pc-update-check".into()).spawn(ask);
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
