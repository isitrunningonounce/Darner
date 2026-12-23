//! The pipelines' side of Darner's preloader (`darner preload`, the app's
//! `preload.rs`): what it makes ahead of a run, from the list of the title's
//! creations earlier runs kept (`super::created`), into the blobs a run loads
//! its pipelines from (`super::blobs`).
//!
//! The preload runs before the game, in processes of its own: its first step
//! translates every shader the list holds into the shader cache
//! ([`translate`]), its second has child processes make the host pipelines a
//! few dozen at a time ([`make`]), each made only for its blob, so that a
//! compiler that crashes or hangs costs one pipeline. Nothing here is used by
//! a run of the game, which makes what it creates as it always did and finds
//! the blobs on disk.
//!
//! A child reads only its own records and their shaders: the preload writes an
//! index of both files ([`INDEX_FILE`]) before it starts any, so that each does
//! not read and hash the whole store of the title's shaders again.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::created::{self, GraphicsStates};
use super::make::Pending;

pub use super::blobs::{has_saved_blobs, is_blob_folder_name};

/// The index of the list and of its shaders a preload writes beside them.
pub const INDEX_FILE: &str = "preload-index.bin";
const INDEX_TAG: &[u8; 8] = b"DRNPIX01";

/// This process is a preload's ([`begin`]): its pipelines are made for their
/// blobs alone, nothing is kept for draws, and Streamline is not loaded.
static PRELOADING: AtomicBool = AtomicBool::new(false);

/// Whether this process is a preload's.
pub(crate) fn preloading() -> bool {
    PRELOADING.load(Ordering::Relaxed)
}

/// Makes this process a preload's, with the pipelines' folder `dir` (the
/// one a run of the game keeps them in).
pub fn begin(dir: PathBuf) {
    PRELOADING.store(true, Ordering::Relaxed);
    super::blobs::use_pipeline_cache(dir);
}

/// One pipeline of the list, in the file's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// What identifies it across runs (`make::key_of`), as the run's lists
    /// (`drawn-pipelines.txt`) and the preload's own name it.
    pub key: String,
    /// A compute pipeline.
    pub compute: bool,
    /// Every shader it names is in the store: it can be made.
    pub stored: bool,
    /// The shaders it names, by their short hash (`created::short_hash`), in order.
    pub shaders: Vec<u64>,
}

/// What a translation made of each shader, by its short hash: [`translate`]'s output.
pub type Made = HashMap<u64, [u8; 16]>;

/// A hash of all a translation gives the host for one shader: its code and what the
/// host's root signature is made from. Two translators that give the same have
/// the same pipelines and blobs (`super::blobs::name` hashes the code). With our own code for
/// the program (`replaced`, `shader_replace::content`) that is what the pipeline is made of:
/// without it in the hash, an update that changed only that code left the marks, and the
/// pipelines were compiled in play. One without such code keeps the marks it had.
fn made_hash(shader: darner_shader::emit::HostShader, replaced: Option<[u8; 32]>) -> [u8; 16] {
    let mut h = blake3::Hasher::new();
    h.update(&(shader.dxil.len() as u64).to_le_bytes());
    h.update(&shader.dxil);
    let rest = darner_shader::emit::HostShader { dxil: Vec::new(), ..shader };
    h.update(format!("{rest:?}").as_bytes());
    if let Some(replaced) = replaced {
        h.update(&replaced);
    }
    h.finalize().as_bytes()[..16].try_into().expect("16 bytes")
}

/// The card's side of what a pipeline is made for: the blobs' folder, named by the
/// card, its driver and the capture mode. Makes the host device.
pub fn made_for_base() -> String {
    crate::descriptor::host::probe_view_limit();
    super::blobs::entries_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What the pipeline naming `shaders` is made for, as 16 hex digits: the card's side
/// (`base`, [`made_for_base`]) and what this translation made of each of its shaders
/// (`made`). A preload marks a pipeline done under it, so that a build whose
/// translations are the same keeps the marks, and one that changes a shader's
/// translation remakes only the pipelines that name that shader. `None` when one
/// of them did not translate.
pub fn made_for(base: &str, shaders: &[u64], made: &Made) -> Option<String> {
    let mut h = blake3::Hasher::new();
    h.update(&(base.len() as u64).to_le_bytes());
    h.update(base.as_bytes());
    for short in shaders {
        h.update(made.get(short)?);
    }
    Some(h.finalize().to_hex()[..16].to_owned())
}

/// Where a record or a container is in its file: offset and length.
type Place = (u64, u32);

/// The index of the list and of the store of its shaders.
#[derive(Debug, Default, PartialEq, Eq)]
struct Index {
    /// The two files' lengths when indexed: a child refuses an index of
    /// files that changed since.
    list_len: u64,
    shaders_len: u64,
    /// Each whole record's body, in the file's order.
    records: Vec<Place>,
    /// Each container by the first 8 bytes of its BLAKE3 (`created::short_hash`).
    shaders: HashMap<u64, Place>,
}

impl Index {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 + self.records.len() * 12 + self.shaders.len() * 20);
        out.extend_from_slice(INDEX_TAG);
        out.extend_from_slice(&self.list_len.to_le_bytes());
        out.extend_from_slice(&self.shaders_len.to_le_bytes());
        out.extend_from_slice(&(self.records.len() as u64).to_le_bytes());
        for &(at, len) in &self.records {
            out.extend_from_slice(&at.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
        }
        let mut shaders: Vec<_> = self.shaders.iter().collect();
        shaders.sort_unstable();
        out.extend_from_slice(&(shaders.len() as u64).to_le_bytes());
        for (&short, &(at, len)) in shaders {
            out.extend_from_slice(&short.to_le_bytes());
            out.extend_from_slice(&at.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
        }
        out
    }

    /// `None` for anything but a whole index.
    fn decode(bytes: &[u8]) -> Option<Index> {
        let mut at = bytes.strip_prefix(INDEX_TAG)?;
        let mut u64_ = || -> Option<u64> {
            let (head, rest) = at.split_first_chunk::<8>()?;
            at = rest;
            Some(u64::from_le_bytes(*head))
        };
        let list_len = u64_()?;
        let shaders_len = u64_()?;
        let count = usize::try_from(u64_()?).ok()?;
        let mut records = Vec::with_capacity(count.min(at.len() / 12));
        for _ in 0..count {
            let (head, rest) = at.split_first_chunk::<12>()?;
            at = rest;
            let (offset, len) = head.split_at(8);
            records.push((u64::from_le_bytes(offset.try_into().ok()?), u32::from_le_bytes(len.try_into().ok()?)));
        }
        let (head, rest) = at.split_first_chunk::<8>()?;
        at = rest;
        let count = usize::try_from(u64::from_le_bytes(*head)).ok()?;
        let mut shaders = HashMap::with_capacity(count.min(at.len() / 20));
        for _ in 0..count {
            let (head, rest) = at.split_first_chunk::<20>()?;
            at = rest;
            let short = u64::from_le_bytes(head[..8].try_into().ok()?);
            let offset = u64::from_le_bytes(head[8..16].try_into().ok()?);
            let len = u32::from_le_bytes(head[16..].try_into().ok()?);
            shaders.insert(short, (offset, len));
        }
        at.is_empty().then_some(Index { list_len, shaders_len, records, shaders })
    }
}

/// The whole records of a list's bytes: each body's place, as
/// `created::visit_listed` reads them (it stops at the first that does not read).
fn record_places(list: &[u8]) -> Vec<Place> {
    let mut places = Vec::new();
    let Some(mut rest) = list.strip_prefix(created::TAG) else { return places };
    let mut at = created::TAG.len() as u64;
    while let Some((head, after)) = rest.split_first_chunk::<4>() {
        let len = u32::from_le_bytes(*head);
        let Some(body) = after.get(..len as usize) else { break };
        if created::listed(body).is_none() {
            break;
        }
        places.push((at + 4, len));
        at += 4 + u64::from(len);
        rest = &after[len as usize..];
    }
    places
}

/// The whole containers of a store's bytes, by their short hash.
fn shader_places(store: &[u8]) -> HashMap<u64, Place> {
    let mut places = HashMap::new();
    let Some(mut rest) = store.strip_prefix(created::SHADERS_TAG) else { return places };
    let mut at = created::SHADERS_TAG.len() as u64;
    while let Some((head, after)) = rest.split_first_chunk::<4>() {
        let len = u32::from_le_bytes(*head);
        let Some(container) = after.get(..len as usize) else { break };
        places.entry(created::short_hash(blake3::hash(container))).or_insert((at + 4, len));
        at += 4 + u64::from(len);
        rest = &after[len as usize..];
    }
    places
}

/// The file's bytes; none for a missing file.
fn read_or_empty(path: &Path) -> io::Result<Vec<u8>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Reads the list in `dir` and the store of its shaders, writes the index the
/// children read ([`INDEX_FILE`]), and returns every pipeline of the list in
/// the file's order. A missing list is an empty one (no run has kept one yet).
pub fn entries(dir: &Path) -> io::Result<Vec<Entry>> {
    let list = read_or_empty(&dir.join(created::FILE))?;
    let store = read_or_empty(&dir.join(created::SHADERS_FILE))?;
    let index = Index {
        list_len: list.len() as u64,
        shaders_len: store.len() as u64,
        records: record_places(&list),
        shaders: shader_places(&store),
    };
    drop(store);
    let mut states = GraphicsStates::default();
    let entries = index
        .records
        .iter()
        .filter_map(|&(at, len)| {
            let body = list.get(at as usize..at as usize + len as usize)?;
            let listed = created::listed(body)?;
            let shaders = listed.shaders();
            Some(Entry {
                key: listed.key_cached(&mut states),
                compute: matches!(shaders, [(stage, _)] if *stage == "compute"),
                stored: shaders.iter().all(|(_, short)| index.shaders.contains_key(short)),
                shaders: shaders.iter().map(|(_, short)| *short).collect(),
            })
        })
        .collect();
    write_whole(&dir.join(INDEX_FILE), &index.encode())?;
    Ok(entries)
}

/// Writes `bytes` to a temporary name beside `path`, renamed over it when whole.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", std::process::id()));
    let temp = PathBuf::from(temp);
    let written = File::create(&temp).and_then(|mut f| f.write_all(bytes)).and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// The index in `dir`, if it is a whole one of the files there now.
fn read_index(dir: &Path) -> io::Result<Index> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("{INDEX_FILE}: {what}"));
    let index = Index::decode(&std::fs::read(dir.join(INDEX_FILE))?).ok_or_else(|| bad("not a whole index"))?;
    let len = |file: &str| std::fs::metadata(dir.join(file)).map_or(0, |m| m.len());
    // (Both only ever grow, and a game that runs beside the preload adds to them.)
    if len(created::FILE) < index.list_len || len(created::SHADERS_FILE) < index.shaders_len {
        return Err(bad("the list changed since it was written"));
    }
    Ok(index)
}

/// The keys of the graphics pipelines draws of earlier runs asked for
/// (`drawn-pipelines.txt`, kept by the runs beside the list): the pipelines a
/// preload limited to those used makes (with every compute pipeline).
pub fn drawn_keys() -> HashSet<String> {
    created::drawn()
}

/// Translates every shader the list in `dir` names into the shader cache, on
/// `threads` threads: the first step of a preload, so that the children that
/// make the pipelines find each translation made. `each` is told how many are
/// done (after each) and how many there are. Returns how many did not translate.
pub fn translate(dir: &Path, threads: usize, slot: impl Fn(usize, usize, &dyn Fn() -> bool) -> bool + Sync, each: impl Fn(usize, usize) + Sync) -> io::Result<(usize, Made)> {
    let index = read_index(dir)?;
    let mut places: Vec<(Place, u64)> = index.shaders.iter().map(|(&short, &place)| (place, short)).collect();
    places.sort_unstable();
    let made = std::sync::Mutex::new(Made::with_capacity(places.len()));
    let total = places.len();
    let threads = threads.clamp(1, total.max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::atomic::AtomicUsize::new(0);
    let failed = std::sync::atomic::AtomicUsize::new(0);
    let path = dir.join(created::SHADERS_FILE);
    std::thread::scope(|s| {
        for t in 0..threads {
            let (places, next, done, failed, path, slot, each, made) = (&places, &next, &done, &failed, &path, &slot, &each, &made);
            s.spawn(move || {
                let Ok(mut file) = File::open(path) else { return };
                while slot(t, threads, &|| next.load(Ordering::Relaxed) < total) {
                    let Some(&((at, len), short)) = places.get(next.fetch_add(1, Ordering::Relaxed)) else { return };
                    let ok = read_at(&mut file, at, len).is_ok_and(|container| {
                        // The translation depends on the host's view heap (`probe_view_limit`).
                        crate::descriptor::host::probe_view_limit();
                        crate::shader_cache::host_shader(&container)
                            .map(|shader| made.lock().unwrap_or_else(|e| e.into_inner()).insert(short, made_hash(shader, crate::shader_replace::content(&container))))
                            .is_ok()
                    });
                    failed.fetch_add(usize::from(!ok), Ordering::Relaxed);
                    each(done.fetch_add(1, Ordering::Relaxed) + 1, total);
                }
            });
        }
    });
    Ok((failed.into_inner(), made.into_inner().unwrap_or_else(|e| e.into_inner())))
}

fn read_at(file: &mut File, at: u64, len: u32) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; len as usize];
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Makes the host pipelines of the records numbered `which` (in the list's
/// order) of the list in `dir`, each for its blob alone, and lets each go
/// again: what is left of it is its blob on disk. `each` is told the number
/// before, and after what came of it: the milliseconds it took and whether it
/// was made (or its blob was there already). A pipeline whose key a draw asked
/// a quad mask variant of (`quad-pipelines.txt`) has that variant made with it.
pub fn make(dir: &Path, which: &[usize], mut each: impl FnMut(usize, Option<(f64, bool)>)) -> io::Result<()> {
    let index = read_index(dir)?;
    let mut list = File::open(dir.join(created::FILE))?;
    let mut store = File::open(dir.join(created::SHADERS_FILE))?;
    let quads = created::quads();
    let mut bodies = Vec::with_capacity(which.len());
    for &n in which {
        let body = match index.records.get(n) {
            Some(&(at, len)) => Some(read_at(&mut list, at, len)?),
            None => None,
        };
        bodies.push(body);
    }
    let mut names = Vec::new();
    let mut states = GraphicsStates::default();
    for (&n, body) in which.iter().zip(&bodies) {
        let Some(listed) = body.as_deref().and_then(created::listed) else { continue };
        each(n, None);
        let began = Instant::now();
        let mut shaders = Vec::new();
        for &(stage, short) in listed.shaders() {
            let Some(&(at, len)) = index.shaders.get(&short) else { break };
            shaders.push(super::shader(stage, &read_at(&mut store, at, len)?));
        }
        let made = shaders.len() == listed.shaders().len() && {
            let (graphics, described) = listed.graphics_cached(&mut states);
            let p = Arc::new(Pending::new_described(shaders, graphics, described));
            let made = super::make::make_for_preload(&p, &mut names);
            if made && quads.contains(p.key()) {
                super::make::make_for_preload(&Pending::quad_of(&p), &mut names);
            }
            made
        };
        each(n, Some((began.elapsed().as_secs_f64() * 1e3, made)));
    }
    // For the first start with them; without it that start describes them once more.
    if let Err(e) = super::manifest::append_part(&names) {
        tracing::warn!(error = %e, "pipeline warm manifest: the preload's names are not kept");
    }
    Ok(())
}

/// The longest a preload's process waits for the blob writer at its end:
/// `DARNER_PRELOAD_FLUSH_S`, in seconds.
const FLUSH_S: u64 = 120;

/// `DARNER_PRELOAD_FLUSH_S`'s value in seconds, [`FLUSH_S`] when unset or not a number.
fn flush_limit_s(value: Option<&str>) -> u64 {
    value.and_then(|s| s.trim().parse().ok()).unwrap_or(FLUSH_S)
}

/// Whether the wait for the writer is over: it has none queued, or `limit`
/// has passed. With a fixed wait of 10 s a run of 12 workers left 5,722 of
/// 74,632 blobs unwritten.
///
/// No moment is given for the last blobs to be queued: [`make`] queues each
/// on its own thread before it returns (`make_for_preload` makes the
/// pipeline there, and `blobs::keep` counts its blob before handing it to the
/// writer). The second it used to wait was most of a process's time: three
/// processes of 40 pipelines took 1.45 to 1.52 s each, 0.26 to 0.30 s of it
/// making them.
fn flushed(queued: u64, waited: Duration, limit: Duration) -> bool {
    waited >= limit || queued == 0
}

/// The end of a preload's process: waits until every blob it made is written
/// (at most `DARNER_PRELOAD_FLUSH_S`). Returns how many failed or are still queued.
pub fn finish() -> u64 {
    let limit = Duration::from_secs(flush_limit_s(std::env::var("DARNER_PRELOAD_FLUSH_S").ok().as_deref()));
    let began = Instant::now();
    while !flushed(super::blobs::queued_writes(), began.elapsed(), limit) {
        std::thread::sleep(Duration::from_millis(100));
    }
    super::blobs::queued_writes() + super::blobs::failed_writes()
}

/// The number of how the layer describes a pipeline to the host: raise it when a change alters
/// what most of them are created with, so that a start preloads once more.
pub(super) const PIPELINES: u32 = 1;

/// What a finished preload stands for beside the card and its driver, before the host device is
/// made: how shaders are translated and pipelines described (their numbers and the
/// environment's switches), our own shaders and the D3D12 runtime. The same for every build that
/// changes none of them. `None` when our shaders or the runtime cannot be read.
pub fn kept_id() -> Option<String> {
    let mut h = blake3::Hasher::new();
    h.update(&PIPELINES.to_le_bytes());
    h.update(&darner_shader::revision::identity());
    h.update(&darner_shader::revision::rules_identity());
    h.update(&darner_shader::emit::loop_limit().to_le_bytes());
    h.update(&darner_shader::emit::shader_opt().to_le_bytes());
    for name in darner_shader::SWITCHES.iter().chain(&["DARNER_HOST_FLOAT", "DARNER_SHADER_REPLACE"]) {
        // (the folder our shaders are in is named by them already: only that it is off counts)
        let value = std::env::var_os(name).filter(|v| *name != "DARNER_SHADER_REPLACE" || v == "0" || v == "off");
        h.update(name.as_bytes());
        h.update(&[u8::from(value.is_some())]);
        h.update(value.unwrap_or_default().as_encoded_bytes());
        h.update(&[0]);
    }
    h.update(&crate::shader_replace::all_content()?);
    h.update(&super::manifest::runtime_identity()?);
    Some(h.finalize().to_hex().to_string())
}

/// Takes the switches the warm manifest is named by, before the start hands them on
/// (`super::manifest::env_taken`).
pub fn take_env() {
    super::manifest::env_taken();
}

/// What a finished set of translations is kept under (`shader_cache::settled`), as 16 hex digits:
/// what the player chose and the PC has, and nothing an update changes by itself. A switch not set
/// counts as absent, so a new one, or another default, leaves the name. The screen effects left
/// out are not in it: the set names those per program, and only the few that have them are made
/// again. To be asked before the host device is made, as [`kept_id`]: the runtime counts as the
/// modules loaded at that moment.
pub fn settled_id() -> Option<String> {
    let (card, driver) = crate::smallcard::card_and_driver().filter(|&(_, driver)| driver != 0)?;
    let mut h = blake3::Hasher::new();
    h.update(&PIPELINES.to_le_bytes());
    h.update(card.as_bytes());
    h.update(&[0]);
    h.update(&driver.to_le_bytes());
    for name in darner_shader::SWITCHES.iter().chain(&["DARNER_HOST_FLOAT", "DARNER_SHADER_REPLACE"]) {
        if let Some(value) = std::env::var_os(name).filter(|v| *name != "DARNER_SHADER_REPLACE" || v == "0" || v == "off") {
            h.update(name.as_bytes());
            h.update(b"=");
            h.update(value.as_encoded_bytes());
            h.update(&[0]);
        }
    }
    h.update(&super::manifest::runtime_identity()?);
    Some(h.finalize().to_hex().as_str()[..16].to_owned())
}

/// Every pipeline of the preload just done is made: names its translations in `file`, for the
/// starts after an update (`shader_cache::settled`). How many it names.
pub fn settle(dir: &Path, file: &Path) -> io::Result<usize> {
    let index = read_index(dir)?;
    let mut store = File::open(dir.join(created::SHADERS_FILE))?;
    let mut places: Vec<Place> = index.shaders.values().copied().collect();
    places.sort_unstable();
    crate::shader_cache::settled::write(file, places.into_iter().filter_map(|(at, len)| read_at(&mut store, at, len).ok()))
}

/// What the pipelines made here are made for, as 16 hex digits: the
/// translator with its settings (`shader_cache`) and the blobs' folder,
/// which is named by the card, its driver and the capture mode. A pipeline
/// that ended a preload's process is left out under it (`warm-bad.txt`), and
/// tried again when either changes. Makes the host device.
pub fn fingerprint() -> String {
    crate::descriptor::host::probe_view_limit();
    let mut h = blake3::Hasher::new();
    h.update(crate::shader_cache::translator_id().as_bytes());
    if let Some(dir) = super::blobs::entries_dir() {
        h.update(dir.to_string_lossy().as_bytes());
    }
    h.finalize().to_hex()[..16].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pipeline_is_made_for_its_shaders_translations_and_the_card() {
        let made: Made = HashMap::from([(1, [1; 16]), (2, [2; 16]), (3, [3; 16])]);
        let a = made_for("card", &[1, 2], &made).expect("translated");
        assert_eq!(a.len(), 16);
        assert_eq!(made_for("card", &[1, 2], &made), Some(a.clone()));
        assert_ne!(made_for("card", &[2, 1], &made), Some(a.clone()));
        assert_ne!(made_for("other card", &[1, 2], &made), Some(a.clone()));
        // A shader translated otherwise changes it; another shader does not.
        let mut changed = made.clone();
        changed.insert(1, [9; 16]);
        assert_ne!(made_for("card", &[1, 2], &changed), Some(a.clone()));
        changed.insert(1, [1; 16]);
        changed.insert(3, [9; 16]);
        assert_eq!(made_for("card", &[1, 2], &changed), Some(a));
        assert_eq!(made_for("card", &[1, 4], &made), None);
    }

    fn record(shaders: &[(u8, u64)]) -> Vec<u8> {
        let mut body = vec![shaders.len() as u8];
        for &(stage, short) in shaders {
            body.push(stage);
            body.extend_from_slice(&short.to_le_bytes());
        }
        body.push(0);
        body
    }

    fn file(tag: &[u8; 8], bodies: &[&[u8]]) -> Vec<u8> {
        let mut out = tag.to_vec();
        for body in bodies {
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(body);
        }
        out
    }

    #[test]
    fn records_are_placed_up_to_the_first_that_does_not_read() {
        let (a, b) = (record(&[(5, 7)]), record(&[(0, 1), (1, 2)]));
        let mut list = file(created::TAG, &[&a, &b]);
        assert_eq!(record_places(&list), [(12, a.len() as u32), (16 + a.len() as u64, b.len() as u32)]);
        // A torn last record is not one.
        list.extend_from_slice(&40u32.to_le_bytes());
        list.extend_from_slice(&[1, 2, 3]);
        assert_eq!(record_places(&list).len(), 2);
        assert!(record_places(b"another tag").is_empty());
    }

    #[test]
    fn containers_are_placed_by_their_short_hash() {
        let (x, y) = (b"first container".as_slice(), b"second one".as_slice());
        let store = file(created::SHADERS_TAG, &[x, y, x]);
        let places = shader_places(&store);
        assert_eq!(places.len(), 2);
        let at = |c: &[u8]| places[&created::short_hash(blake3::hash(c))];
        assert_eq!(at(x), (12, x.len() as u32));
        assert_eq!(at(y), (16 + x.len() as u64, y.len() as u32));
        let (offset, len) = at(y);
        assert_eq!(&store[offset as usize..offset as usize + len as usize], y);
    }

    #[test]
    fn an_index_is_read_back_whole_or_not_at_all() {
        let index = Index {
            list_len: 1234,
            shaders_len: 99,
            records: vec![(12, 40), (56, 18)],
            shaders: HashMap::from([(7, (12, 30)), (u64::MAX, (46, 2))]),
        };
        let bytes = index.encode();
        assert_eq!(Index::decode(&bytes), Some(index));
        assert_eq!(Index::decode(&bytes[..bytes.len() - 1]), None);
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(Index::decode(&longer), None);
        assert_eq!(Index::decode(b"DRNPIX00"), None);
    }

    #[test]
    fn the_index_follows_the_files_it_was_written_for() {
        let dir = std::env::temp_dir().join(format!("darner-preload-index-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shader = b"a compute container".as_slice();
        let short = created::short_hash(blake3::hash(shader));
        std::fs::write(dir.join(created::SHADERS_FILE), file(created::SHADERS_TAG, &[shader])).unwrap();
        std::fs::write(dir.join(created::FILE), file(created::TAG, &[&record(&[(5, short)]), &record(&[(5, 1)])])).unwrap();
        let entries = entries(&dir).unwrap();
        let index = read_index(&dir);
        // One more record at its end, as a game played beside the preload adds: the index still
        // names the first two. A list shorter than the one it was written for no longer fits it.
        std::fs::write(dir.join(created::FILE), file(created::TAG, &[&record(&[(5, short)]), &record(&[(5, 1)]), &record(&[(5, 2)])])).unwrap();
        let grown = read_index(&dir);
        std::fs::write(dir.join(created::FILE), file(created::TAG, &[&record(&[(5, short)])])).unwrap();
        let stale = read_index(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| e.compute));
        assert_eq!(entries.iter().map(|e| e.stored).collect::<Vec<_>>(), [true, false]);
        assert_ne!(entries[0].key, entries[1].key);
        let index = index.unwrap();
        assert_eq!(index.records.len(), 2);
        assert_eq!(grown.unwrap(), index);
        assert!(stale.is_err());
    }

    #[test]
    fn no_list_is_an_empty_one() {
        let dir = std::env::temp_dir().join(format!("darner-preload-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let entries = entries(&dir);
        let index = read_index(&dir).map(|i| i.records.len());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(entries.unwrap(), []);
        assert_eq!(index.unwrap(), 0);
    }

    #[test]
    fn flush_limit_reads_a_padded_number() {
        assert_eq!(flush_limit_s(None), FLUSH_S);
        assert_eq!(flush_limit_s(Some("30")), 30);
        assert_eq!(flush_limit_s(Some("30 ")), 30);
        assert_eq!(flush_limit_s(Some("soon")), FLUSH_S);
    }

    #[test]
    fn a_preload_process_leaves_when_the_writer_has_none_queued_or_at_its_limit() {
        let s = Duration::from_secs;
        assert!(!flushed(5, s(0), s(120)));
        assert!(!flushed(5, s(119), s(120)));
        assert!(flushed(5, s(120), s(120)));
        // At once when none is queued: every blob was queued before `make` returned.
        assert!(flushed(0, s(0), s(120)));
        assert!(flushed(0, s(1), s(120)));
        assert!(flushed(0, s(0), s(0)));
    }
}
