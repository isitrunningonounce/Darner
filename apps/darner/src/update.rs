//! `darner update`: the latest release's `darner.exe` in the place of this one. The launcher's button runs it; nothing else does, and nothing looks for a
//! newer release by itself.
//!
//! The site's public list of releases is asked for the latest one. Its `darner.exe` comes beside this one under another name, and is held against the
//! SHA-256 that the release's text names; only then do the two change places. This one stays beside it as `darner.exe.old` until the next update.
//! An older release never takes a newer one's place.
//!
//! What it says to the launcher are lines that begin with [`SAYS`]: a number is how many percent are here, `= done|v..` how it ended.
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};

const LATEST: &str = "https://git.gtahub.st/api/v1/repos/TrustNo1/Darner/releases/latest";
const DOWNLOADS: &str = "https://git.gtahub.st/TrustNo1/Darner/releases/download";
const FILE: &str = "darner.exe";
const MOST: u64 = 256 << 20;
pub(crate) const SAYS: &str = "DARNER-UPDATE ";

/// A release's day and number, and how many changes came after it: `v2026.12.30.01-4`. Nothing: no such name.
fn number(name: &str) -> Option<([u32; 4], u32)> {
    let (release, since) = name.trim().split_once('-').map_or((name.trim(), Some(0)), |(release, since)| (release, since.parse().ok()));
    let parts: Vec<&str> = release.strip_prefix('v')?.split('.').collect();
    let all: Vec<u32> = parts.iter().filter(|part| part.bytes().all(|b| b.is_ascii_digit())).filter_map(|part| part.parse().ok()).collect();
    if parts.len() != 4 {
        return None;
    }
    Some((all.try_into().ok()?, since?))
}

/// The latest release: its name, and what its `darner.exe` has to be.
#[derive(Debug, PartialEq)]
struct Latest {
    name: String,
    sha: String,
}

/// From the site's answer.
fn latest(answer: &str) -> Result<Latest> {
    let all: serde_json::Value = serde_json::from_str(answer).context("the site's answer is not what it was asked for")?;
    let name = all["tag_name"].as_str().filter(|name| number(name).is_some()).context("the site names no release")?;
    let there = all["assets"].as_array().is_some_and(|files| files.iter().any(|file| file["name"].as_str() == Some(FILE)));
    ensure!(there, "{name} has no {FILE} to download");
    let sha = all["body"].as_str().and_then(sha_in).with_context(|| format!("{name} does not say what its {FILE} has to be, so it cannot be checked"))?;
    Ok(Latest { name: name.to_owned(), sha })
}

/// The line of a release's text that names the file's SHA-256.
fn sha_in(text: &str) -> Option<String> {
    let of_file = |line: &&str| {
        let line = line.to_ascii_lowercase();
        line.contains("sha256") && line.contains(FILE)
    };
    let word = |line: &str| {
        line.split(|c: char| !c.is_ascii_alphanumeric()).find(|word| word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_ascii_lowercase)
    };
    text.lines().filter(of_file).find_map(word)
}

#[derive(Debug, PartialEq)]
enum Then {
    Get,
    /// This is it.
    Same,
    /// This one is newer.
    Ahead,
}

fn compared(ours: &str, latest: &str) -> Option<Then> {
    let (ours, latest) = (number(ours)?, number(latest)?);
    Some(match ours.cmp(&latest) {
        std::cmp::Ordering::Less => Then::Get,
        std::cmp::Ordering::Equal => Then::Same,
        std::cmp::Ordering::Greater => Then::Ahead,
    })
}

fn say(what: &str) {
    println!("{SAYS}{what}");
    let _ = std::io::stdout().flush();
}

/// `from` into `to`, as far as it is no more than [`MOST`]; its SHA-256. `length`: what the site says it is.
fn taken(mut from: impl Read, to: &Path, length: Option<u64>, mut tell: impl FnMut(u64)) -> Result<String> {
    let mut file = std::fs::File::create(to).with_context(|| format!("writing {}", to.display()))?;
    let (mut hash, mut piece, mut all, mut told) = (Sha256::new(), vec![0; 1 << 16], 0_u64, None);
    loop {
        let n = from.read(&mut piece).context("the download broke off")?;
        if n == 0 {
            break;
        }
        all += n as u64;
        ensure!(all <= MOST, "the download is larger than it can be");
        hash.update(&piece[..n]);
        file.write_all(&piece[..n]).with_context(|| format!("writing {}", to.display()))?;
        let percent = length.filter(|&length| length > 0).map(|length| (all * 100 / length).min(100));
        if percent.is_some() && percent != told {
            told = percent;
            tell(percent.unwrap_or(0));
        }
    }
    file.sync_all()?;
    Ok(format!("{:x}", hash.finalize()))
}

fn beside(exe: &Path, end: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_owned();
    name.push(end);
    exe.with_file_name(name)
}

/// Another program that looks at a new file, as antivirus programs do, holds it for a moment.
fn patiently(mut what: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    let mut left = 25;
    loop {
        match what() {
            Err(_) if left > 0 => left -= 1,
            came => return came,
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// `new` in the place of `exe`, which may be running: Windows lets go of its name, not of the file. If that cannot be, all is as it was.
fn swapped(exe: &Path, new: &Path) -> Result<()> {
    let old = beside(exe, ".old");
    match std::fs::remove_file(&old) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => bail!("{} cannot be replaced: {e}", old.display()),
        _ => {}
    }
    patiently(|| std::fs::rename(exe, &old)).with_context(|| format!("{} cannot be moved", exe.display()))?;
    if let Err(e) = patiently(|| std::fs::rename(new, exe)) {
        patiently(|| std::fs::rename(&old, exe)).with_context(|| format!("the darner.exe from before is now {}: give it its name back", old.display()))?;
        bail!("the new file could not be put in its place: {e}");
    }
    Ok(())
}

pub(crate) fn run() -> Result<()> {
    update().inspect_err(|why| say(&format!("! {}", format!("{why:#}").replace(['\r', '\n'], " "))))
}

fn update() -> Result<()> {
    let ours = crate::header::build_name();
    ensure!(number(ours).is_some(), "this is a build of somebody's own ({ours}), not a release");
    let exe = std::env::current_exe().context("this program's own file")?;
    // The TLS crypto is ring (`Cargo.toml`); already installed by an earlier call is fine.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .user_agent("darner")
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(1800)))
        .build()
        .into();
    let answer = agent.get(LATEST).call().context("the release site did not answer")?.into_body().with_config().limit(4 << 20).read_to_string().context("the release site's answer")?;
    let latest = latest(&answer)?;
    match compared(ours, &latest.name).context("the two releases cannot be compared")? {
        Then::Same => return Ok(say(&format!("= newest|{}", latest.name))),
        Then::Ahead => return Ok(say(&format!("= ahead|{ours}|{}", latest.name))),
        Then::Get => {}
    }
    let new = beside(&exe, ".new");
    let got = || -> Result<()> {
        let response = agent.get(&format!("{DOWNLOADS}/{}/{FILE}", latest.name)).call().context("the download did not begin")?;
        let length = response.headers().get("content-length").and_then(|n| n.to_str().ok()?.parse().ok());
        let sha = taken(response.into_body().into_reader(), &new, length, |percent| say(&percent.to_string()))?;
        ensure!(sha == latest.sha, "the download is not the file the release names (its SHA-256 is {sha})");
        swapped(&exe, &new)
    };
    if let Err(why) = got() {
        let _ = std::fs::remove_file(&new);
        return Err(why);
    }
    say(&format!("= done|{}", latest.name));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "10e2be88d255610645ba0de22007c2ef467d7689828574c399b92e1bae2d0713";

    #[test]
    fn only_a_later_release_takes_this_ones_place() {
        let of = |ours, theirs| compared(ours, theirs);
        assert_eq!(of("v2026.12.30.01", "v2027.01.02.01"), Some(Then::Get));
        assert_eq!(of("v2026.12.30.01", "v2026.12.30.02"), Some(Then::Get));
        assert_eq!(of("v2026.12.30.01", "v2026.12.30.01"), Some(Then::Same));
        assert_eq!(of("v2026.12.30.01-4", "v2026.12.30.01"), Some(Then::Ahead));
        assert_eq!(of("v2027.01.01.03", "v2026.12.30.01"), Some(Then::Ahead));
        for other in ["dev", "", "v1.3.0", "v2026.12.30.01-test", "v2026.12.x.01", "v2026.12.30.01.5", "v2026.12.30.01/.."] {
            assert_eq!(of(other, "v2026.12.30.01"), None, "{other}");
        }
    }

    #[test]
    fn a_release_says_what_its_file_has_to_be() {
        let answer = |name: &str, file: &str, body: &str| serde_json::json!({ "tag_name": name, "assets": [{ "name": file }], "body": body }).to_string();
        let line = format!("News.\r\n\r\nsha256 of darner.exe: `{SHA}`\r\n");
        assert_eq!(latest(&answer("v2026.12.30.01", FILE, &line)).unwrap(), Latest { name: "v2026.12.30.01".into(), sha: SHA.into() });
        assert!(latest(&answer("../x", FILE, &line)).is_err());
        assert!(latest(&answer("v2026.12.30.01", "other.zip", &line)).is_err());
        assert!(latest(&answer("v2026.12.30.01", FILE, "no sum")).is_err());
        assert!(latest(&answer("v2026.12.30.01", FILE, &format!("sha256 of other.dll: {SHA}"))).is_err());
        assert!(latest("<html>wait</html>").is_err());
    }

    #[test]
    fn the_new_file_takes_the_place_and_the_old_one_stays_beside_it() {
        let folder = tempfile::tempdir().unwrap();
        let exe = folder.path().join("darner.exe");
        let (old, new) = (beside(&exe, ".old"), beside(&exe, ".new"));
        std::fs::write(&exe, "one").unwrap();
        std::fs::write(&old, "nought").unwrap();
        let mut told = Vec::new();
        let sha = taken(&b"two"[..], &new, Some(3), |percent| told.push(percent)).unwrap();
        assert_eq!((sha, told), (format!("{:x}", Sha256::digest(b"two")), vec![100]));
        swapped(&exe, &new).unwrap();
        let read = |at: &Path| std::fs::read_to_string(at).unwrap();
        assert_eq!((read(&exe), read(&old), new.exists()), ("two".into(), "one".into(), false));
    }
}
