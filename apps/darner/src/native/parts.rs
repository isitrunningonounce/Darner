//! The port's own parts, carried in `darner.exe` (`build.rs`, `DARNER_NATIVE_DIR`) and written to `native\` beside it; the list of the engine's pipelines
//! it carries ([`GIVEN`], `DARNER_NATIVE_LIST`); and the Direct3D runtime there.

use std::path::Path;

use anyhow::{Context, Result, bail};

/// A file this program carries: its name, the BLAKE3 of its bytes, and those, deflated.
pub(super) struct Part {
    name: &'static str,
    hash: &'static str,
    /// Matches outside the compressor's window, in increasing destination order.
    copies: &'static [(u32, u32, u32)],
    packed: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/bundled_native.rs"));

impl Part {
    pub(super) fn hash(&self) -> &'static str {
        self.hash
    }

    /// The file, unpacked.
    pub(super) fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = crate::packed::inflate(self.packed).with_context(|| format!("unpacking {}", self.name))?;
        // Each match lies entirely before its destination. Restore the original
        // bytes before checking the hash or writing anything to the installation.
        for &(from, to, n) in self.copies {
            if from > to || n > to - from || u64::from(to) + u64::from(n) > bytes.len() as u64 {
                bail!("invalid repeated bytes in {}", self.name);
            }
            bytes.copy_within(from as usize..(from + n) as usize, to as usize);
        }
        if blake3::hash(&bytes).to_hex().as_str() != self.hash {
            bail!("{} is damaged in this darner.exe", self.name);
        }
        Ok(bytes)
    }
}

/// The program that makes the game's.
pub(super) const MAKER: &str = "darner-native.exe";
const LIBRARY: &str = "darner_native.dll";
/// The version of Direct3D's runtime the game's program asks Windows for (`native/`'s `system::program`): with a file of another, Windows makes no
/// device.
const DIRECT3D: u32 = 620;

/// Puts every part there that is missing or another one than ours; those written. A build that carries none takes the ones that are there.
pub(super) fn write(folder: &Path, parts: &[Part]) -> Result<Vec<&'static str>> {
    std::fs::create_dir_all(folder).with_context(|| format!("making {}", folder.display()))?;
    let mut written = Vec::new();
    for part in parts {
        let to = folder.join(part.name);
        if std::fs::read(&to).is_ok_and(|have| blake3::hash(&have).to_hex().as_str() == part.hash) {
            continue;
        }
        super::put(&to, &part.bytes()?).with_context(|| format!("writing {}", to.display()))?;
        written.push(part.name);
    }
    if let Some(missing) = [LIBRARY, MAKER].into_iter().find(|name| !folder.join(name).is_file()) {
        bail!("{} lacks {missing}, and this darner.exe does not carry it", folder.display());
    }
    Ok(written)
}

/// Whether a part that is there is of another version than ours.
pub(super) fn outdated(folder: &Path, parts: &[Part]) -> bool {
    parts.iter().any(|part| std::fs::read(folder.join(part.name)).is_ok_and(|have| blake3::hash(&have).to_hex().as_str() != part.hash))
}

/// Microsoft's runtime for the game's program, in `native\D3D12`: the one this program carries, else the one beside it (`agility`).
pub(super) fn runtime(folder: &Path, beside: &Path) -> Result<()> {
    let ours = match crate::agility::carried().context("unpacking Direct3D's runtime")? {
        Some(ours) => Some(ours),
        None => std::fs::read(beside.join("D3D12/D3D12Core.dll")).ok().map(|core| (core, None)),
    };
    let ours = ours.filter(|(core, _)| crate::agility::agility_version(core) == Some(DIRECT3D));
    put_runtime(&folder.join("D3D12"), ours)
}

fn put_runtime(to: &Path, ours: Option<(Vec<u8>, Option<Vec<u8>>)>) -> Result<()> {
    let have = std::fs::read(to.join("D3D12Core.dll")).ok();
    match ours {
        Some((core, _)) if have.as_ref() == Some(&core) => Ok(()),
        Some((core, license)) => crate::agility::write_runtime(to, &core, license.as_deref()).with_context(|| format!("writing {}", to.display())),
        None if have.is_some_and(|core| crate::agility::agility_version(&core) == Some(DIRECT3D)) => Ok(()),
        None => bail!("Microsoft's D3D12Core.dll 1.{DIRECT3D} is not there, and this darner.exe does not carry it"),
    }
}

/// Microsoft's C++ runtime, which the game's program asks Windows for by name.
const CPP: [&str; 3] = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"];

/// Where Windows (`system`) lacks a file of that runtime, the copy that came with the game (`game`: its folder) goes beside the game's program.
/// Those put there.
pub(super) fn cpp_runtime(folder: &Path, game: &Path, system: &Path) -> Result<Vec<&'static str>> {
    let mut put = Vec::new();
    for name in CPP {
        let to = folder.join(name);
        if system.join(name).is_file() || to.is_file() {
            continue;
        }
        let bytes = std::fs::read(game.join(name))
            .with_context(|| format!("neither Windows nor the game's folder has {name}; Microsoft's Visual C++ Redistributable (x64) brings it"))?;
        super::put(&to, &bytes).with_context(|| format!("writing {}", to.display()))?;
        put.push(name);
    }
    Ok(put)
}

#[cfg(test)]
#[path = "../../build_support/copies.rs"]
mod copies;

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::Scratch;
    use super::*;

    pub(in super::super) fn part(name: &'static str, bytes: &[u8]) -> Part {
        use std::io::Write;
        let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(bytes).unwrap();
        Part { name, copies: &[], hash: blake3::hash(bytes).to_hex().as_str().to_owned().leak(), packed: z.finish().unwrap().leak() }
    }

    #[test]
    fn a_new_darner_replaces_the_parts_of_the_one_before() {
        let at = Scratch::new("parts");
        let folder = at.0.join("native");
        let [one, two] = [b"one", b"two"].map(|b| [part(LIBRARY, b), part(MAKER, b"maker")]);
        assert_eq!(write(&folder, &one).unwrap(), [LIBRARY, MAKER]);
        assert!(write(&folder, &one).unwrap().is_empty());
        assert_eq!(write(&folder, &two).unwrap(), [LIBRARY]);
        assert_eq!(std::fs::read(folder.join(LIBRARY)).unwrap(), b"two");
        // One that somebody cut short is written again, and nothing else is left lying there.
        std::fs::write(folder.join(MAKER), b"mak").unwrap();
        assert_eq!(write(&folder, &two).unwrap(), [MAKER]);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        assert!(write(&folder, &[]).unwrap().is_empty());
        std::fs::remove_file(folder.join(MAKER)).unwrap();
        assert!(write(&folder, &[]).unwrap_err().to_string().contains(MAKER));
        assert!(write(&folder, &[Part { hash: "0", ..part(MAKER, b"x") }]).unwrap_err().to_string().contains("damaged"));
    }

    #[test]
    fn long_matches_restore_shifted_copies_before_hashing() {
        let block: Vec<u8> = (0..4096u32).flat_map(|i| i.wrapping_mul(0x9e3779b9).to_le_bytes()).collect();
        let mut data = block.clone();
        data.resize(40_003, 0);
        data.extend_from_slice(&block);
        data.resize(90_009, 1);
        data.extend_from_slice(&block);
        let hash = blake3::hash(&data).to_hex().to_string().leak();
        let copies = copies::copies(&data);
        assert!(copies.iter().map(|t| t.2).sum::<u32>() >= 24_000);
        let mut sparse = data.clone();
        for &(_, to, n) in &copies {
            sparse[to as usize..(to + n) as usize].fill(0);
        }
        let good = Part { hash, copies: copies.leak(), ..part(LIBRARY, &sparse) };
        assert_eq!(good.bytes().unwrap(), data);
        assert!(Part { copies: &[(0, 1, 2)], ..good }.bytes().is_err());
        assert!(Part { copies: &[(0, u32::MAX, 1)], ..good }.bytes().is_err());
        assert!(Part { copies: &[], ..good }.bytes().is_err());
    }

    #[test]
    fn what_this_build_carries_comes_out_whole() {
        let at = Scratch::new("carried");
        if !PARTS.is_empty() {
            assert_eq!(write(&at.0, PARTS).unwrap(), [LIBRARY, MAKER]);
        }
        if crate::agility::carried().unwrap().is_some() {
            runtime(&at.0, &at.0.join("nowhere")).unwrap();
        }
    }

    #[test]
    fn the_games_own_c_runtime_fills_in_for_windows() {
        let at = Scratch::new("cpp");
        let [folder, game, system] = ["native", "game", "system"].map(|name| at.0.join(name));
        [&folder, &game, &system].iter().for_each(|dir| std::fs::create_dir_all(dir).unwrap());
        std::fs::write(system.join(CPP[0]), b"windows").unwrap();
        assert!(cpp_runtime(&folder, &game, &system).is_err());
        CPP.iter().for_each(|name| std::fs::write(game.join(name), b"game").unwrap());
        assert_eq!(cpp_runtime(&folder, &game, &system).unwrap(), CPP[1..]);
        assert!(!folder.join(CPP[0]).exists());
        assert!(cpp_runtime(&folder, &game, &system).unwrap().is_empty());
    }

    #[test]
    fn the_runtime_is_ours_or_one_of_the_same_version() {
        let at = Scratch::new("runtime");
        let version = |minor: u32| {
            let mut dll = 0xFEEF_04BD_u32.to_le_bytes().to_vec();
            [0x1_0000, 1 << 16 | minor, 0x2_0000, 0].iter().for_each(|n: &u32| dll.extend(n.to_le_bytes()));
            dll
        };
        let have = || std::fs::read(at.0.join("D3D12Core.dll")).unwrap();
        assert!(put_runtime(&at.0, None).is_err());
        std::fs::write(at.0.join("D3D12Core.dll"), version(700)).unwrap();
        assert!(put_runtime(&at.0, None).is_err());
        put_runtime(&at.0, Some((version(620), Some(b"terms".to_vec())))).unwrap();
        assert_eq!(have(), version(620));
        put_runtime(&at.0, None).unwrap();
    }
}
