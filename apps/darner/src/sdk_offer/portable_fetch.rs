//! SDK fetch for Wine/Proton, and for the window on Windows (`window.rs`). No shell, DLL loading, or extraction to unchecked paths.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};

use super::Kind;

const NV_URL: &str = "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip";
// SHA-256 of the x64 asset published by NVIDIA-RTX. It covers the archive, including the licenses.
const NV_SHA: &str = "32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b";
const NV_LIMIT: u64 = 300_000_000;
const INTEL_LIMIT: u64 = 1_000_000_000;
const DLL_LIMIT: u64 = 100_000_000;
const NV_ENTRIES: &[&str] = &[
    "license.txt",
    "bin/x64/sl.interposer.dll",
    "bin/x64/sl.common.dll",
    "bin/x64/sl.dlss.dll",
    "bin/x64/sl.dlss_g.dll",
    "bin/x64/sl.reflex.dll",
    "bin/x64/sl.pcl.dll",
    "bin/x64/nvngx_dlss.dll",
    "bin/x64/nvngx_dlssg.dll",
    // Ray Reconstruction's model: `get-nvidia-sdks.ps1` takes it too.
    "bin/x64/nvngx_dlssd.dll",
    "bin/x64/nvngx_dlss.license.txt",
    "bin/x64/reflex.license.txt",
];

const AMD_BASE: &str = "https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/v2.4.0/Kits/FidelityFX";
const AMD_ENTRIES: &[(&str, &str, &str)] = &[
    (
        "signedbin/amd_fidelityfx_loader_dx12.dll",
        "amd_fidelityfx_loader_dx12.dll",
        "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb",
    ),
    (
        "signedbin/amd_fidelityfx_framegeneration_dx12.dll",
        "amd_fidelityfx_framegeneration_dx12.dll",
        "e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6",
    ),
    (
        "signedbin/amd_fidelityfx_upscaler_dx12.dll",
        "amd_fidelityfx_upscaler_dx12.dll",
        "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace",
    ),
    (
        "docs/license.md",
        "amd-fidelityfx-license.md",
        "32357259b965d6a8001e9e508ba60eda6034027c5923a7d226ffbaff813c2bfb",
    ),
];

const INTEL_URL: &str = "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip";
// Of the archive Intel published; it covers the licence too.
const INTEL_SHA: &str = "88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990";
/// Where each file lies in it, and what it is called here.
const INTEL_ENTRIES: &[(&str, &str)] =
    &[("bin/libxess_fg.dll", "libxess_fg.dll"), ("bin/libxell.dll", "libxell.dll"), ("bin/libxess.dll", "libxess.dll"), ("LICENSE.txt", "intel-xess-license.txt")];

const SDL_URL: &str = "https://github.com/libsdl-org/SDL/releases/download/release-3.4.22/SDL3-3.4.22-win32-x64.zip";
// Of the archive as its makers' release page has it.
const SDL_SHA: &str = "274a51d063f1e66dc4a529af80e52e5f9de382be3f045b84f0560d76b277f417";
const SDL_ENTRIES: &[(&str, &str)] = &[("SDL3.dll", "SDL3.dll"), ("LICENSE.txt", "sdl3-license.txt")];

fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn check_digest(path: &Path, expected: &str) -> Result<()> {
    ensure!(
        digest(path)? == expected,
        "SDK download did not match the pinned SHA-256: {}",
        path.display()
    );
    Ok(())
}

fn write_bounded(input: impl Read, path: &Path, limit: u64) -> Result<()> {
    let mut output = File::options().write(true).create_new(true).open(path)?;
    let copied = io::copy(&mut input.take(limit + 1), &mut output)?;
    ensure!(
        copied <= limit,
        "SDK file exceeds its size limit: {}",
        path.display()
    );
    Ok(())
}

fn extract(archive: &Path, expected: &str, stage: &Path, names: &[&str]) -> Result<()> {
    check_digest(archive, expected)?;
    let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
    for name in names {
        let mut file = zip
            .by_name(name)
            .with_context(|| format!("missing {name} in the pinned SDK"))?;
        ensure!(
            file.is_file() && !file.is_symlink() && file.size() <= DLL_LIMIT,
            "invalid SDK entry {name}"
        );
        // Names come from our fixed allowlist, not the archive.
        let dest = stage.join(name);
        fs::create_dir_all(dest.parent().context("SDK entry has no parent")?)?;
        write_bounded(&mut file, &dest, DLL_LIMIT)?;
    }
    Ok(())
}

fn checked_destination(root: &Path, name: &str) -> Result<PathBuf> {
    let mut dir = root.to_path_buf();
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        dir.push(part);
        match fs::symlink_metadata(&dir) {
            Ok(meta) => {
                let t = meta.file_type();
                ensure!(
                    !t.is_symlink()
                        && if parts.peek().is_some() {
                            t.is_dir()
                        } else {
                            t.is_file()
                        },
                    "unexpected SDK destination: {}",
                    dir.display()
                );
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(dir)
}

/// `keep`: a different file that is there already stays, and only those that lack are put there.
fn publish(stage: &Path, dest: &Path, names: &[&str], keep: bool) -> Result<()> {
    let mut pending = Vec::new();
    // Verify every destination before exposing any of the new files.
    for name in names {
        let target = checked_destination(dest, name)?;
        let src = stage.join(name);
        if target.exists() {
            ensure!(
                keep || digest(&target)? == digest(&src)?,
                "refusing to overwrite an existing different SDK file: {}",
                target.display()
            );
        } else {
            pending.push((src, target));
        }
    }
    let mut linked = Vec::new();
    for (src, target) in pending {
        let result = fs::create_dir_all(target.parent().context("SDK target has no parent")?)
            .and_then(|()| fs::hard_link(&src, &target));
        if let Err(error) = result {
            for path in linked {
                let _ = fs::remove_file(path);
            }
            bail!("unable to install {}: {error}", target.display());
        }
        linked.push(target);
    }
    Ok(())
}

fn download(agent: &ureq::Agent, url: &str, dest: &Path, limit: u64) -> Result<()> {
    let response = agent
        .get(url)
        .call()
        .with_context(|| format!("retrieving {url}"))?;
    ensure!(
        response.status() == 200,
        "unexpected response status: {}",
        response.status()
    );
    write_bounded(response.into_body().into_reader(), dest, limit)
}

pub(super) fn install_with(
    kind: Kind,
    to: &Path,
    keep: bool,
    fetch: impl Fn(&str, &Path, u64) -> Result<()>,
) -> Result<PathBuf> {
    fs::create_dir_all(to)?;
    let staging = tempfile::Builder::new()
        .prefix(".sdk-stage-")
        .tempdir_in(to)?;
    let stage = staging.path().join("files");
    fs::create_dir(&stage)?;
    match kind {
        Kind::Nvidia => {
            let archive = staging.path().join("streamline.zip");
            fetch(NV_URL, &archive, NV_LIMIT)?;
            extract(&archive, NV_SHA, &stage, NV_ENTRIES)?;
            let root = checked_destination(to, "Streamline/.sdk-root-check")?;
            let root = root.parent().context("SDK path has no parent")?;
            publish(&stage, root, NV_ENTRIES, keep)?;
            Ok(root.join("bin").join("x64"))
        }
        Kind::Amd => {
            for (relative, name, expected) in AMD_ENTRIES {
                let file = stage.join(name);
                fetch(&format!("{AMD_BASE}/{relative}"), &file, DLL_LIMIT)?;
                check_digest(&file, expected)?;
            }
            let names: Vec<_> = AMD_ENTRIES.iter().map(|(_, name, _)| *name).collect();
            publish(&stage, to, &names, keep)?;
            Ok(to.to_path_buf())
        }
        Kind::Intel | Kind::Sdl => {
            let (url, sha, entries) = if kind == Kind::Sdl { (SDL_URL, SDL_SHA, SDL_ENTRIES) } else { (INTEL_URL, INTEL_SHA, INTEL_ENTRIES) };
            let archive = staging.path().join("archive.zip");
            fetch(url, &archive, INTEL_LIMIT)?;
            let inside: Vec<_> = entries.iter().map(|(inside, _)| *inside).collect();
            let unpacked = staging.path().join("unpacked");
            extract(&archive, sha, &unpacked, &inside)?;
            for (inside, name) in entries {
                fs::rename(unpacked.join(inside), stage.join(name))?;
            }
            let names: Vec<_> = entries.iter().map(|(_, name)| *name).collect();
            publish(&stage, to, &names, keep)?;
            Ok(to.to_path_buf())
        }
    }
}

pub(super) fn fetch(kind: Kind, to: &Path) -> Result<PathBuf> {
    // The TLS crypto is ring (`Cargo.toml`); already installed by an earlier call is fine.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(180)))
        .build()
        .into();
    install_with(kind, to, false, |url, dest, limit| {
        download(&agent, url, dest, limit)
    })
}

/// How many bytes [`fetch_showing`] downloads: what the pinned files are long.
pub(super) fn size(kind: Kind) -> u64 {
    match kind {
        Kind::Nvidia => 276_016_170,
        Kind::Amd => 39_184 + 29_679_376 + 57_664_272 + 65_770,
        Kind::Intel => 76_839_749,
        Kind::Sdl => 1_168_379,
    }
}

/// [`fetch`] for somebody who watches: `far` is told how many bytes of how many are there, and ends it with `false`. Files that are there already stay.
pub(super) fn fetch_showing(kind: Kind, to: &Path, far: &dyn Fn(u64, u64) -> bool) -> Result<PathBuf> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    // (A slow line may take long; one that stands still ends too, if late.)
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(3600)))
        .build()
        .into();
    let before = std::cell::Cell::new(0);
    install_with(kind, to, true, |url, dest, limit| {
        let response = agent.get(url).call().with_context(|| format!("retrieving {url}"))?;
        ensure!(response.status() == 200, "unexpected response status: {}", response.status());
        write_bounded(Watched { from: response.into_body().into_reader(), there: &before, all: size(kind), far }, dest, limit)
    })
}

/// A reader that tells how much came through it.
struct Watched<'a, R> {
    from: R,
    /// Over all the files of one download.
    there: &'a std::cell::Cell<u64>,
    all: u64,
    far: &'a dyn Fn(u64, u64) -> bool,
}

impl<R: Read> Read for Watched<'_, R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(to)?;
        self.there.set(self.there.get() + n as u64);
        if (self.far)(self.there.get(), self.all) { Ok(n) } else { Err(io::Error::other("stopped")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use zip::write::SimpleFileOptions;

    #[test]
    fn the_wine_fetch_takes_every_dll_the_powershell_fetch_takes() {
        // `$dlls = 'sl.interposer.dll', ...`: Ray Reconstruction's nvngx_dlssd.dll was left out
        // under Wine, so Ray Reconstruction never found its model there.
        let line = super::super::FETCH_NVIDIA.lines().find(|l| l.starts_with("$dlls = ")).expect("$dlls line");
        let dlls: Vec<&str> = line.split('\'').skip(1).step_by(2).collect();
        assert!(dlls.contains(&"nvngx_dlssd.dll"), "{dlls:?}");
        for dll in dlls {
            assert!(NV_ENTRIES.contains(&format!("bin/x64/{dll}").as_str()), "{dll} is not fetched under Wine");
        }
    }

    #[test]
    fn only_listed_zip_entries_are_extracted() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join("input.zip");
        let mut zip = zip::ZipWriter::new(File::create(&archive)?);
        for name in [
            "bin/x64/sl.common.dll",
            "bin/x64/development/sl.common.dll",
            "../outside.dll",
        ] {
            zip.start_file(name, SimpleFileOptions::default())?;
            zip.write_all(name.as_bytes())?;
        }
        zip.finish()?;
        let stage = temp.path().join("stage");
        extract(
            &archive,
            &digest(&archive)?,
            &stage,
            &["bin/x64/sl.common.dll"],
        )?;
        assert_eq!(
            fs::read(stage.join("bin/x64/sl.common.dll"))?,
            b"bin/x64/sl.common.dll"
        );
        assert!(!stage.join("bin/x64/development").exists());
        assert!(!temp.path().join("outside.dll").exists());
        Ok(())
    }

    #[test]
    fn incorrect_hash_is_rejected_before_unpacking() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join("untrusted.zip");
        fs::write(&archive, b"not the pinned SDK")?;
        let stage = temp.path().join("stage");
        let error = extract(&archive, NV_SHA, &stage, &["license.txt"]).unwrap_err();
        assert!(error.to_string().contains("SHA-256"));
        assert!(!stage.exists());
        Ok(())
    }

    #[test]
    fn size_limit_bounds_writes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("download");
        assert!(write_bounded(&b"oversized"[..], &path, 4).is_err());
        assert_eq!(fs::metadata(path)?.len(), 5);
        Ok(())
    }

    #[test]
    fn identical_files_are_preserved_and_conflicts_are_not_overwritten() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let stage = temp.path().join("stage");
        let dest = temp.path().join("dest");
        fs::create_dir(&stage)?;
        fs::create_dir(&dest)?;
        fs::write(stage.join("first"), b"new")?;
        fs::write(stage.join("second"), b"verified")?;
        fs::write(dest.join("second"), b"existing")?;
        assert!(publish(&stage, &dest, &["first", "second"], false).is_err());
        assert!(!dest.join("first").exists());
        assert_eq!(fs::read(dest.join("second"))?, b"existing");
        fs::write(dest.join("second"), b"verified")?;
        publish(&stage, &dest, &["first", "second"], false)?;
        publish(&stage, &dest, &["first", "second"], false)?;
        assert_eq!(fs::read(dest.join("first"))?, b"new");
        Ok(())
    }

    #[test]
    fn the_window_adds_what_lacks_and_leaves_a_players_own_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let (stage, dest) = (temp.path().join("stage"), temp.path().join("dest"));
        fs::create_dir(&stage)?;
        fs::create_dir(&dest)?;
        fs::write(stage.join("first"), b"new")?;
        fs::write(stage.join("second"), b"verified")?;
        fs::write(dest.join("second"), b"the player's")?;
        publish(&stage, &dest, &["first", "second"], true)?;
        assert_eq!((fs::read(dest.join("first"))?, fs::read(dest.join("second"))?), (b"new".to_vec(), b"the player's".to_vec()));
        Ok(())
    }

    #[test]
    fn a_watched_download_tells_how_far_it_is_and_stops_when_told() {
        let (there, told) = (std::cell::Cell::new(5), std::cell::RefCell::new(Vec::new()));
        let far = |n, all| {
            told.borrow_mut().push((n, all));
            n < 9
        };
        let mut input = Watched { from: &b"abcdef"[..], there: &there, all: 11, far: &far };
        let mut two = [0; 2];
        assert_eq!(input.read(&mut two).unwrap(), 2);
        assert!(input.read(&mut two).is_err());
        // The files before it count too.
        assert_eq!(*told.borrow(), [(7, 11), (9, 11)]);
    }

    #[test]
    fn unverified_amd_download_cannot_appear_in_the_runtime_folder() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let target = temp.path().join("amd-fidelityfx");
        let error = install_with(Kind::Amd, &target, false, |_, file, _| {
            fs::write(file, b"damaged")?;
            Ok(())
        })
        .unwrap_err();
        assert!(error.to_string().contains("SHA-256"));
        assert_eq!(fs::read_dir(target)?.count(), 0);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_subdirectory_is_not_used() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let target = temp.path().join("target");
        let outside = temp.path().join("outside");
        fs::create_dir(&target)?;
        fs::create_dir(&outside)?;
        std::os::unix::fs::symlink(&outside, target.join("bin"))?;
        assert!(checked_destination(&target, "bin/file").is_err());
        assert_eq!(fs::read_dir(outside)?.count(), 0);
        Ok(())
    }
}
