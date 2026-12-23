//! The set of translations a start can run with at once: those a finished preload made every
//! pipeline for, named in a file (`settled-<id>.bin` in the shader cache).
//!
//! After an update that changes translations nothing is ready for the new ones. The start then
//! runs with the settled set as a whole ([`run_older`]): the entries of the version before are
//! still in the cache, the same code gives the same blob names, so its pipelines load as they
//! did. The new set is made beside play (`darner::preload::beside`), whose end writes this file
//! anew ([`write`]), and the next start uses it.
//!
//! - The file's name holds what a player chooses and the PC has
//!   (`pipeline::preload::settled_id`): a changed setting, card or driver has no set.
//! - Its header holds what follows from the host once the device is made ([`host_facts`]) and
//!   the converter's number and the set's name (`super::own_set_id`): a set made for other limits, or by a converter below
//!   `darner_shader::revision::OLDEST`, is not used.
//! - A program the set does not name is translated as ever, and so is one of
//!   `darner_shader::revision::NOT_OLDER`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use darner_pipeline::Cache;
use darner_shader::emit::Strips;

const TAG: &[u8; 8] = b"DRNSET02";
const HEADER: usize = 8 + 32 + 4 + 32;
const RECORD: usize = 16 + 32;
/// The names a program's translations are kept under.
pub(super) const IDS: [&str; 4] = ["shader.dxil", "shader-rooted.dxil", "shader-quad-mask.dxil", "shader-quad-mask-rooted.dxil"];

type Set = HashMap<[u8; 16], [u8; 32]>;

/// The file this run was told to run with ([`run_older`]).
static ASKED: OnceLock<PathBuf> = OnceLock::new();

/// This run uses the set in `file`. Before the first translation.
pub fn run_older(file: PathBuf) {
    let _ = ASKED.set(file);
}

/// Where the set of `id` is kept in the shader cache `root`.
pub fn file(root: &Path, id: &str) -> PathBuf {
    root.join(format!("settled-{id}.bin"))
}

/// Whether `file` begins as a set this build may run with (its host facts are looked at later).
pub fn usable(file: &Path) -> bool {
    use std::io::Read;
    let mut head = [0; HEADER];
    std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut head)).is_ok() && made_by(&head).is_some_and(new_enough)
}

fn made_by(head: &[u8]) -> Option<u32> {
    (head.len() >= HEADER && head[..8] == TAG[..]).then(|| u32::from_le_bytes(head[40..44].try_into().expect("4 bytes")))
}

fn new_enough(converter: u32) -> bool {
    converter >= darner_shader::revision::OLDEST
}

/// What a translation was made for that only the host device tells, and the entries' encoding.
fn host_facts() -> [u8; 32] {
    use darner_shader::emit;
    crate::descriptor::host::probe_view_limit();
    let mut h = blake3::Hasher::new();
    h.update(super::MAGIC);
    h.update(&emit::view_heap_limit().to_le_bytes());
    h.update(&emit::view_title_limit().to_le_bytes());
    h.update(&emit::host_float_bits().to_le_bytes());
    for fact in [emit::host_uses_wave32(), emit::host_nvidia(), emit::host_amd(), emit::host_ray_queries(), cfg!(feature = "diagnostics")] {
        h.update(&[u8::from(fact)]);
    }
    *h.finalize().as_bytes()
}

fn name_of(id: &str, strips: Strips, container: &blake3::Hash) -> [u8; 16] {
    let mut h = blake3::Hasher::new();
    h.update(id.as_bytes());
    h.update(&darner_shader::emit::postfx_key([0; 32], strips));
    h.update(container.as_bytes());
    h.finalize().as_bytes()[..16].try_into().expect("16 bytes")
}

/// The set this run uses, if it was told to and the file is one for this host.
fn set() -> Option<&'static (Set, [u8; 32])> {
    static SET: OnceLock<Option<(Set, [u8; 32])>> = OnceLock::new();
    SET.get_or_init(|| {
        let file = ASKED.get()?;
        let set = std::fs::read(file).ok().and_then(|bytes| decode(&bytes, &host_facts()));
        match &set {
            Some((set, _)) => tracing::info!(translations = set.len(), "kept shaders: this run uses the finished set of the version before; the new one is made beside play"),
            None => tracing::warn!(file = %file.display(), "kept shaders: the finished set is not one for this PC; shaders are made anew"),
        }
        set
    })
    .as_ref()
}

/// The name of the older set this run uses (`super::set_id`).
pub(super) fn older_id() -> Option<[u8; 32]> {
    set().map(|(_, id)| *id)
}

fn decode(bytes: &[u8], facts: &[u8; 32]) -> Option<(Set, [u8; 32])> {
    if !made_by(bytes).is_some_and(new_enough) || bytes[8..40] != facts[..] || (bytes.len() - HEADER) % RECORD != 0 {
        return None;
    }
    let records = bytes[HEADER..].chunks_exact(RECORD);
    let set = records.map(|r| (r[..16].try_into().expect("16 bytes"), r[16..].try_into().expect("32 bytes"))).collect();
    Some((set, bytes[44..HEADER].try_into().expect("32 bytes")))
}

fn encode(facts: &[u8; 32], converter: u32, id: &[u8; 32], set: &Set) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + set.len() * RECORD);
    out.extend(TAG);
    out.extend(facts);
    out.extend(converter.to_le_bytes());
    out.extend(id);
    for (name, entry) in set {
        out.extend(name);
        out.extend(entry);
    }
    out
}

/// The older entry of `container`'s translation `id`, for a run that uses an older set.
pub(super) fn entry(cache: &Cache, id: &str, strips: Strips, container: &[u8]) -> Option<PathBuf> {
    let (set, _) = set()?;
    let hash = blake3::hash(container);
    let short = u64::from_be_bytes(hash.as_bytes()[..8].try_into().expect("8 bytes"));
    if darner_shader::revision::NOT_OLDER.contains(&short) {
        return None;
    }
    set.get(&name_of(id, strips, &hash)).map(|key| cache.path_of(key))
}

/// Writes `file`: the entries this build's translations of `containers` have in the cache now,
/// every one of them there. Called when every pipeline made of them is.
pub(crate) fn write(file: &Path, containers: impl Iterator<Item = Vec<u8>>) -> std::io::Result<usize> {
    let cache = super::CACHE.get().ok_or_else(|| std::io::Error::other("no shader cache"))?;
    let mut set = Set::new();
    for container in containers {
        let strips = darner_shader::emit::postfx_strips_for(&container, darner_shader::emit::postfx_asked());
        let hash = blake3::hash(&container);
        for id in IDS {
            let key = super::key_of(id, strips, &container);
            if cache.path_of(&key).is_file() {
                set.insert(name_of(id, strips, &hash), key);
            }
        }
    }
    let temp = file.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&temp, encode(&host_facts(), darner_shader::revision::CONVERTER, &super::own_set_id(), &set))?;
    std::fs::rename(&temp, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })?;
    Ok(set.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one() -> Set {
        Set::from([([1; 16], [2; 32]), ([3; 16], [4; 32])])
    }

    #[test]
    fn a_set_reads_back() {
        let bytes = encode(&[9; 32], darner_shader::revision::CONVERTER, &[5; 32], &one());
        assert_eq!(decode(&bytes, &[9; 32]), Some((one(), [5; 32])));
    }

    #[test]
    fn a_set_for_another_host_or_too_old_or_torn_is_refused() {
        let good = encode(&[9; 32], darner_shader::revision::OLDEST, &[5; 32], &one());
        assert!(decode(&good, &[9; 32]).is_some());
        assert_eq!(decode(&good, &[8; 32]), None);
        assert_eq!(decode(&good[..good.len() - 1], &[9; 32]), None);
        assert_eq!(decode(&good[..20], &[9; 32]), None);
        assert_eq!(decode(&encode(&[9; 32], darner_shader::revision::OLDEST - 1, &[5; 32], &one()), &[9; 32]), None);
        let mut other = good;
        other[0] ^= 1;
        assert_eq!(decode(&other, &[9; 32]), None);
    }

    #[test]
    fn each_translation_of_a_program_has_its_own_name() {
        let hash = blake3::hash(b"container");
        let none = Strips::default();
        let some = Strips { vignette: true, ..none };
        let mut names: Vec<_> = IDS.iter().flat_map(|id| [name_of(id, none, &hash), name_of(id, some, &hash)]).collect();
        names.push(name_of(IDS[0], none, &blake3::hash(b"another")));
        let all = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all);
    }

    #[test]
    fn a_missing_or_short_file_is_not_usable() {
        let dir = std::env::temp_dir().join(format!("darner-settled-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = file(&dir, "00");
        assert!(!usable(&path));
        std::fs::write(&path, b"DRNSET02").unwrap();
        assert!(!usable(&path));
        std::fs::write(&path, encode(&[0; 32], darner_shader::revision::CONVERTER, &[5; 32], &one())).unwrap();
        assert!(usable(&path));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
