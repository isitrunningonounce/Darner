//! The warm manifest: for each title pipeline made in an earlier run of the
//! same set of shaders, the name of its blob on disk (`super::blobs::name`), so that a
//! start after the first passes over a pipeline made only for its blob
//! (`super::make`, `Pending::make`) without translating its shaders or
//! describing its host pipeline (`HostPipeline::new`) to learn that name.
//!
//! A blob's name is a hash of the host description, which follows from the
//! title pipeline's key only for one state of everything between them: the
//! translations this run uses (`crate::shader_cache::set_id`; the older
//! set's in a run that uses one), how the layer describes a pipeline (the
//! number `super::preload::PIPELINES`), the translation's settings
//! ([`translation_settings`]), the driver, the static samplers' places
//! (`super::samplers`), the host's D3D12 runtime and the environment's
//! switches. The file is named by a hash of all of them ([`Parts`]) and holds it, so
//! an update that changes none of it goes on with the manifest there, where
//! each executable began with none and its first start described 83,000
//! pipelines again (56 s of a 110 s load, 2026-12-23).
//!
//! The executable's bytes are not in it: should `PIPELINES` not be raised
//! after a change of the description, a pipeline is passed over whose new
//! blob is not there, and is made at its first draw. Those that earlier runs
//! drew with are never passed over (`super::make`, `keep_drawn`).
//!
//! Our own shaders (`crate::shader_replace`) are a hash beside the identity:
//! where it differs, the pipelines that use one of them are described again
//! ([`replaced_stale`]) and the others are passed over. The new hash is
//! written once the title was held until all were made ([`replaced_done`]).
//!
//! A preload's processes describe pipelines too, several at a time, and
//! beside a game that uses another set: each appends its records, with no
//! header, to `warm-part-<both hashes>.bin` ([`append_part`]), which
//! [`load`] reads after the manifest. A name
//! with this run's own sampler places is never kept ([`note`]). A pipeline
//! passed over by the manifest still has its blob checked on disk
//! (`super::blobs::on_disk`), so a missing or deleted blob is made as before.
//!
//! The file, `warm-manifest-<16 hex digits>.bin` beside the blobs: [`MAGIC`], the
//! identity and the replacements' hash (32 bytes each), then records of 32 bytes: the title pipeline's key
//! and its blob's name, 16 bytes each (both are 32 hex digits). A torn last
//! record is ignored; of two records of one key the later wins. It is written
//! whole, to a temporary name renamed over it, by whoever saves the list of
//! creations (`super::blobs::save_created`), when something changed.
//!
//! `DARNER_WARM_MANIFEST` (read as `darner_core::switch::word_in` reads a word):
//! unset, empty, `1`, `on`, `true` or `yes` on; `0`, `off`, `false` or `no`
//! off; `verify` makes each pipeline the manifest would pass over anyway and
//! warns of an entry whose name differs. Any other value warns and is on. Off
//! with the blobs off (`DARNER_PIPELINE_BLOBS=0`) or kept in process.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

const MAGIC: &[u8; 8] = b"DRNMAN02";
/// The first of the identity's parts: a change of the format or of what a
/// name follows from changes it.
const VERSION: &[u8] = b"warm-manifest-v2";
const IDENTITY: usize = 32;
const HEADER: usize = MAGIC.len() + 2 * IDENTITY;
/// The manifests kept beside the blobs, the newest first: the sets a player goes back and forth between.
const KEPT: usize = 4;
const RECORD: usize = 32;

/// Variables of these names change nothing a blob's name follows from:
/// runtime knobs, logging, stall and crash diagnostics, and this switch
/// itself.
const RUNTIME_ONLY: [&str; 80] = [
    // Where things are kept and who plays (the blobs' folder is a part of its own), and a test run's script and pictures.
    "DARNER_HOME",
    "DARNER_DATA_DIR",
    "DARNER_CACHE_DIR",
    "DARNER_PIPELINE_CACHE_DIR",
    "DARNER_PROFILE",
    "DARNER_RELAUNCHED_FROM",
    "DARNER_NV_HEAP_OFFER",
    "DARNER_CAPTURE",
    "DARNER_SCREENSHOT_DIR",
    "DARNER_INPUT_SCRIPT",
    "DARNER_TILE_HEAPS",
    "DARNER_TIGHT_COPIES",
    "DARNER_PATCH_CLZERO",
    "DARNER_PRELOAD",
    "DARNER_CLEAR_SHADERS",
    "DARNER_FIRST_START_PRELOAD",
    "DARNER_PORTED_HOLD",
    "DARNER_WARM_BAD",
    "DARNER_KEEP_GRAPHICS_PIPELINES",
    "DARNER_KEEP_DRAWN_PIPELINES",
    "DARNER_KEEP_WORLD_LOAD",
    "DARNER_EARLY_PIPELINES",
    "DARNER_SHORT_HOLD",
    "DARNER_SHIPPED_PIPELINES",
    "DARNER_BLEND_TWINS",
    "DARNER_QUAD_PREWARM",
    "DARNER_QUAD_VARIANT_WAIT",
    "DARNER_PIPELINE_WAIT_MS",
    "DARNER_PIPELINE_HOLD_PRIORITY",
    "DARNER_PIPELINE_BLOBS_MEMORY_MB",
    "DARNER_WORKER_STACK_MB",
    "DARNER_LOG",
    "DARNER_CARD_TIMES",
    "DARNER_CARD_RESERVE",
    "DARNER_HEAP_SPEED",
    "DARNER_HEAP_MARKS_KB",
    "DARNER_COPIES_AHEAD",
    "DARNER_TWIN_SAME",
    "DARNER_TRACY_FINE",
    "DARNER_TRACY_WAIT",
    "DARNER_WARM_MANIFEST",
    "DARNER_STALL_S",
    "DARNER_STACKS",
    "DARNER_STACKS_AT_KILL",
    "DARNER_TITLE_WATCHDOG",
    "DARNER_COMMIT_FLOOR_MB",
    "DARNER_MEMORY_FLOOR_MB",
    "DARNER_COMPILE_MEMORY",
    "DARNER_COMMIT_GROWTH",
    "DARNER_DSTORAGE_SPARE_CORES",
    // How ray tracing structures are built, and a script call answered in place of a crash.
    "DARNER_RT_FAST_TRACE",
    "DARNER_SCRIPT_NULL",
    // How the alias pool's host copies lie in their heap (`crate::poolheap`).
    "DARNER_ALIAS_LIMITS",
    // The upscaler, frame generation, Reflex and the sharpener: F1's picture rows
    // run after the title's passes and name no title pipeline, so a DLSS preset
    // or frame generation changed between the preload and a run keeps every blob.
    "DARNER_UPSCALER",
    "DARNER_UPSCALER_SCALE",
    "DARNER_UPSCALE_FALLBACK",
    "DARNER_DLSS_PRESET",
    "DARNER_DLSS_KEEP_SR",
    "DARNER_DLSS_PATH",
    "DARNER_DLSS_JITTER",
    "DARNER_DLSS_LOG",
    "DARNER_FSR_PATH",
    "DARNER_FSR4_INT8",
    "DARNER_FSR_PRE_EXPOSURE",
    "DARNER_FSR_AUTO_EXPOSURE",
    "DARNER_DITTOSR_PATH",
    "DARNER_FRAME_GENERATION",
    "DARNER_FRAME_GENERATOR",
    "DARNER_FG_BACKEND",
    "DARNER_FG_PACE_MADE",
    "DARNER_FG_HUDLESS",
    "DARNER_MVFG_OFF",
    "DARNER_STREAMLINE_DIR",
    "DARNER_STREAMLINE_VERIFY",
    "DARNER_STREAMLINE_LOG",
    "DARNER_REFLEX",
    "DARNER_REFLEX_SLEEP",
    "DARNER_SHARPENER",
    "DARNER_SHARPENING",
    "DARNER_SHARPEN_DIRECT",
];
/// Nor do those with these prefixes.
const RUNTIME_ONLY_PREFIXES: [&str; 2] = ["DARNER_PRELOAD_", "DARNER_LOG_"];

/// `DARNER_WARM_MANIFEST`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    On,
    Verify,
}

/// The words `DARNER_WARM_MANIFEST` takes.
const WORDS: [&str; 9] = ["0", "off", "false", "no", "1", "on", "true", "yes", "verify"];

/// `DARNER_WARM_MANIFEST`'s mode: on unless an off word or `verify`; a value
/// that is none of [`WORDS`] warns (`darner_core::switch::word_in`) and is on.
fn parse_mode(value: Option<&OsStr>) -> Mode {
    match darner_core::switch::word_in("DARNER_WARM_MANIFEST", value, &WORDS) {
        Some("0" | "off" | "false" | "no") => Mode::Off,
        Some("verify") => Mode::Verify,
        _ => Mode::On,
    }
}

/// What `Pending::make` does with a pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Warm {
    /// Describes and makes it as without a manifest (`blobs::unless_on_disk`).
    Normal,
    /// Passes it over: its blob is on disk under the name the manifest has.
    Skip,
    /// Describes it as without a manifest and checks the name against it.
    Verify,
}

/// What `Pending::make` does with a pipeline made only for its blob
/// (`warming`), given whether the manifest has a name for it (`listed`) and
/// whether a blob of that name is on disk.
pub(crate) fn warm_decision(mode: Mode, warming: bool, listed: bool, on_disk: bool) -> Warm {
    if !warming || !listed || !on_disk {
        return Warm::Normal;
    }
    match mode {
        Mode::Off => Warm::Normal,
        Mode::On => Warm::Skip,
        Mode::Verify => Warm::Verify,
    }
}

/// Pipelines passed over by the manifest, and entries `verify` found wrong.
pub(crate) static SKIPPED: AtomicU64 = AtomicU64::new(0);
pub(crate) static MISMATCHED: AtomicU64 = AtomicU64::new(0);

type Entries = HashMap<[u8; 16], [u8; 16]>;

struct Loaded {
    mode: Mode,
    path: PathBuf,
    identity: [u8; IDENTITY],
    /// The replacements' hash of this run, and of the file read ([`replaced_stale`]).
    replacements: [u8; 32],
    replacements_read: [u8; 32],
    replaced_stale: AtomicBool,
    /// The preload's records read with the file, and how many bytes they were.
    part: (PathBuf, u64),
    state: Mutex<State>,
}

struct State {
    entries: Entries,
    /// Changed since the file was read or written.
    dirty: bool,
}

static MANIFEST: OnceLock<Loaded> = OnceLock::new();
/// One save at a time, in the order their contents were taken.
static FLUSHING: Mutex<()> = Mutex::new(());

fn state(loaded: &Loaded) -> std::sync::MutexGuard<'_, State> {
    loaded.state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads the manifest of this run's set of shaders, if it is on (`make::listed`, before
/// the listed pipelines are queued; until then every pipeline is made as
/// without one).
pub(crate) fn load() {
    if MANIFEST.get().is_some() {
        return;
    }
    let mode = parse_mode(std::env::var_os("DARNER_WARM_MANIFEST").as_deref());
    if mode == Mode::Off {
        tracing::info!("pipeline warm manifest: off (DARNER_WARM_MANIFEST)");
        return;
    }
    let Some(dir) = super::blobs::entries_dir() else {
        tracing::debug!("pipeline warm manifest: off, the pipelines' blobs are not kept on disk");
        return;
    };
    let began = std::time::Instant::now();
    let (identity, replacements) = (identity_now(dir), crate::shader_replace::identity());
    let path = dir.join(file_name(&identity));
    let (mut entries, replacements_read) = match std::fs::read(&path) {
        Ok(bytes) => decode(&bytes, &identity).unwrap_or((Entries::new(), replacements)),
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                tracing::warn!(error = %e, path = %path.display(), "pipeline warm manifest: not read, written anew");
            }
            (Entries::new(), replacements)
        }
    };
    let part = dir.join(part_name(&identity, &replacements));
    let records = std::fs::read(&part).unwrap_or_default();
    read_records(&records, &mut entries);
    let count = entries.len();
    let stale = replacements != replacements_read;
    let loaded = Loaded {
        mode,
        path,
        identity,
        replacements,
        replacements_read,
        replaced_stale: AtomicBool::new(stale),
        part: (part, records.len() as u64),
        state: Mutex::new(State { entries, dirty: !records.is_empty() }),
    };
    if MANIFEST.set(loaded).is_err() {
        return;
    }
    let ms = began.elapsed().as_millis() as u64;
    if count > 0 {
        tracing::info!(entries = count, set = %short(&identity), our_shaders_changed = stale, ?mode, ms, "pipeline warm manifest: loaded, pipelines with a blob on disk are passed over undescribed");
    } else {
        tracing::info!(set = %short(&identity), ?mode, ms, "pipeline warm manifest: no entries, every pipeline is described at this start");
    }
}

fn short(hash: &[u8; 32]) -> String {
    to_hex(hash[..16].try_into().expect("16 bytes"))[..16].to_owned()
}

fn file_name(identity: &[u8; IDENTITY]) -> String {
    format!("warm-manifest-{}.bin", short(identity))
}

fn part_name(identity: &[u8; IDENTITY], replacements: &[u8; 32]) -> String {
    format!("warm-part-{}-{}.bin", short(identity), short(replacements))
}

/// Whether the manifest was written with other replacements of ours: a pipeline that uses one is
/// described again then.
pub(crate) fn replaced_stale() -> bool {
    MANIFEST.get().is_some_and(|loaded| loaded.replaced_stale.load(Ordering::Relaxed))
}

/// The title was held until every pipeline it created was made: those of [`replaced_stale`] too.
pub(crate) fn replaced_done() {
    if let Some(loaded) = MANIFEST.get()
        && loaded.replaced_stale.swap(false, Ordering::Relaxed)
    {
        state(loaded).dirty = true;
    }
}

/// The names a preload's process learnt, by pipeline key: appended in one write for the first
/// start with this set of shaders.
pub(crate) fn append_part(names: &[(String, Option<String>, bool)]) -> io::Result<()> {
    let Some(dir) = super::blobs::entries_dir() else { return Ok(()) };
    let mut entries = Entries::new();
    for (key, name, run_own) in names {
        described_into(&mut entries, key, name.as_deref(), *run_own);
    }
    if entries.is_empty() {
        return Ok(());
    }
    let bytes: Vec<u8> = entries.iter().flat_map(|(key, name)| key.iter().chain(name).copied()).collect();
    let part = dir.join(part_name(&identity_now(dir), &crate::shader_replace::identity()));
    File::options().create(true).append(true).open(part)?.write_all(&bytes)
}

/// The mode of a loaded manifest; [`Mode::Off`] without one.
pub(crate) fn mode() -> Mode {
    MANIFEST.get().map_or(Mode::Off, |loaded| loaded.mode)
}

/// The blob's name the manifest has for the title pipeline with `key`.
pub(crate) fn expected(key: &str) -> Option<String> {
    let loaded = MANIFEST.get()?;
    let key = hex16(key)?;
    let name = *state(loaded).entries.get(&key)?;
    Some(to_hex(&name))
}

/// The title pipeline with `key` was made, loaded or passed over under the
/// blob's name `name` (`blobs::take_last_name`). A key or name that is not
/// 32 lower-case hex digits is not kept. A name that holds this run's own
/// static sampler places (`run_own`, `super::samplers::take_run_own`) is not
/// kept either, and drops the key's entry: a later run never reads that blob,
/// and would pass the pipeline over for an older one of another name.
pub(crate) fn note(key: &str, name: Option<String>, run_own: bool) {
    let Some(loaded) = MANIFEST.get() else { return };
    let mut state = state(loaded);
    if described_into(&mut state.entries, key, name.as_deref(), run_own) {
        state.dirty = true;
    }
}

/// [`note`] in `entries`; whether that changed them.
fn described_into(entries: &mut Entries, key: &str, name: Option<&str>, run_own: bool) -> bool {
    if run_own {
        return hex16(key).is_some_and(|key| entries.remove(&key).is_some());
    }
    name.is_some_and(|name| note_into(entries, key, name))
}

/// Puts `key`'s `name` in `entries`; whether that changed them.
fn note_into(entries: &mut Entries, key: &str, name: &str) -> bool {
    let (Some(key), Some(name)) = (hex16(key), hex16(name)) else { return false };
    entries.insert(key, name) != Some(name)
}

/// Drops the entry of the title pipeline with `key`.
pub(crate) fn forget(key: &str) {
    let (Some(loaded), Some(key)) = (MANIFEST.get(), hex16(key)) else { return };
    let mut state = state(loaded);
    if state.entries.remove(&key).is_some() {
        state.dirty = true;
    }
}

/// `verify`: whether the name the pipeline with `key` was described under
/// (`actual`) is the one the manifest has; a mismatch is counted and said.
pub(crate) fn verified(key: &str, expected: &str, actual: Option<&str>) -> bool {
    if actual == Some(expected) {
        return true;
    }
    let n = MISMATCHED.fetch_add(1, Ordering::Relaxed);
    if n < 16 {
        tracing::warn!(
            pipeline = key,
            expected,
            actual = actual.unwrap_or("none"),
            "pipeline warm manifest: an entry names another blob than the pipeline's (DARNER_WARM_MANIFEST=verify), it is replaced"
        );
    }
    false
}

/// Writes the manifest if it changed (`blobs::save_created`): the number of
/// entries written, `None` without a manifest or a change. A failed write
/// is tried again at the next save.
pub(crate) fn flush() -> Option<io::Result<usize>> {
    let loaded = MANIFEST.get()?;
    let _one = FLUSHING.lock().unwrap_or_else(|e| e.into_inner());
    let entries: Vec<([u8; 16], [u8; 16])> = {
        let mut state = state(loaded);
        if !state.dirty {
            return None;
        }
        state.dirty = false;
        state.entries.iter().map(|(k, v)| (*k, *v)).collect()
    };
    let count = entries.len();
    let stale = loaded.replaced_stale.load(Ordering::Relaxed);
    let bytes = encode(&loaded.identity, if stale { &loaded.replacements_read } else { &loaded.replacements }, entries);
    match write_whole(&loaded.path, &bytes) {
        Ok(()) => {
            // The preload's records are in it now, if no more were added since. (While our
            // shaders are another's still they stay: they name this run's.)
            let (part, read) = &loaded.part;
            if !stale && *read > 0 && std::fs::metadata(part).is_ok_and(|m| m.len() == *read) {
                let _ = std::fs::remove_file(part);
            }
            drop_old(&loaded.path);
            tracing::debug!(
                entries = count,
                skipped = SKIPPED.load(Ordering::Relaxed),
                mismatched = MISMATCHED.load(Ordering::Relaxed),
                "pipeline warm manifest: written"
            );
            Some(Ok(count))
        }
        Err(e) => {
            state(loaded).dirty = true;
            Some(Err(e))
        }
    }
}

/// Deletes the manifests beside `path` past the [`KEPT`] newest, and the build's of before 2026-12-23.
fn drop_old(path: &Path) {
    let Some(entries) = path.parent().and_then(|dir| std::fs::read_dir(dir).ok()) else { return };
    let mut all: Vec<_> = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("warm-manifest-") && n.ends_with(".bin")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    for (_, old) in all.iter().skip(KEPT).filter(|(_, old)| old != path) {
        let _ = std::fs::remove_file(old);
    }
}

/// The file's entries and the replacements they were made with, if it is a manifest of `identity`.
fn decode(bytes: &[u8], identity: &[u8; IDENTITY]) -> Option<(Entries, [u8; 32])> {
    let (at, end) = (MAGIC.len(), MAGIC.len() + IDENTITY);
    if bytes.len() < HEADER || &bytes[..at] != MAGIC || bytes[at..end] != identity[..] {
        return None;
    }
    let mut entries = Entries::new();
    read_records(&bytes[HEADER..], &mut entries);
    Some((entries, bytes[end..HEADER].try_into().ok()?))
}

/// The records of `bytes` into `entries`, a torn last one left out (`chunks_exact`).
fn read_records(bytes: &[u8], entries: &mut Entries) {
    for record in bytes.chunks_exact(RECORD) {
        let (key, name) = record.split_at(16);
        if let (Ok(key), Ok(name)) = (key.try_into(), name.try_into()) {
            entries.insert(key, name);
        }
    }
}

/// The file of `entries` (in sorted order, so that one content is one file).
fn encode(identity: &[u8; IDENTITY], replacements: &[u8; 32], mut entries: Vec<([u8; 16], [u8; 16])>) -> Vec<u8> {
    entries.sort_unstable();
    let mut bytes = Vec::with_capacity(HEADER + entries.len() * RECORD);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(identity);
    bytes.extend_from_slice(replacements);
    for (key, name) in entries {
        bytes.extend_from_slice(&key);
        bytes.extend_from_slice(&name);
    }
    bytes
}

/// Writes `bytes` to a temporary name beside `path`, renamed over it when
/// whole: the file under `path` is always a whole one.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_file_name(format!("warm-manifest.{}.tmp", std::process::id()));
    let written = File::create(&tmp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_data()
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// 32 lower-case hex digits as 16 bytes; `None` for anything else.
pub(super) fn hex16(text: &str) -> Option<[u8; 16]> {
    let digits = text.as_bytes();
    if digits.len() != 32 {
        return None;
    }
    let nibble = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut bytes = [0u8; 16];
    for (byte, pair) in bytes.iter_mut().zip(digits.chunks_exact(2)) {
        *byte = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(bytes)
}

fn to_hex(bytes: &[u8; 16]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(32), |mut text, b| {
        let _ = write!(text, "{b:02x}");
        text
    })
}

/// What a blob's name follows from, beyond the title pipeline's key.
#[derive(Clone)]
struct Parts {
    /// The blobs' folder (adapter, driver and PIX mode, or vkd3d-proton's host).
    dir: Vec<u8>,
    /// The translations this run uses (`crate::shader_cache::set_id`).
    set: [u8; 32],
    /// How the layer describes a pipeline (`super::preload::PIPELINES`).
    describes: u32,
    /// The translation's settings ([`translation_settings`]).
    translation: [u8; 32],
    diagnostics: bool,
    /// The NVIDIA driver's version and whether the GPU is a Blackwell
    /// (they choose a replacement's variant).
    driver: Option<u32>,
    blackwell: bool,
    /// What the static samplers' places in a name are this run
    /// (`super::samplers::identity`): the list's, none, or this run's own.
    samplers: &'static [u8],
    /// The loaded D3D12 runtime's modules: path, size and time.
    modules: [Vec<u8>; 2],
    /// The `DARNER_` and `VKD3D_` variables that may change a description.
    env: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Parts {
    fn identity(&self) -> [u8; IDENTITY] {
        let mut hash = blake3::Hasher::new();
        let mut part = |bytes: &[u8]| {
            hash.update(&(bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        };
        part(VERSION);
        part(&self.dir);
        part(&self.set);
        part(&self.describes.to_le_bytes());
        part(&self.translation);
        part(&[u8::from(self.diagnostics)]);
        let mut driver = vec![u8::from(self.driver.is_some())];
        driver.extend_from_slice(&self.driver.unwrap_or(0).to_le_bytes());
        driver.push(u8::from(self.blackwell));
        part(&driver);
        part(self.samplers);
        for module in &self.modules {
            part(module);
        }
        part(&(self.env.len() as u64).to_le_bytes());
        for (key, value) in &self.env {
            part(key);
            part(value);
        }
        *hash.finalize().as_bytes()
    }
}

/// The variables that count ([`blob_env`]), as they were when first asked: by the start, where it
/// decides about the preload (`super::preload::take_env`), so that the game and the preload it
/// starts, which inherits them there, name one manifest whatever the game sets later.
/// (The folder our shaders are in is named by them: only that it is off counts.)
pub(super) fn env_taken() -> &'static Vec<(Vec<u8>, Vec<u8>)> {
    static TAKEN: OnceLock<Vec<(Vec<u8>, Vec<u8>)>> = OnceLock::new();
    TAKEN.get_or_init(|| {
        let counts = |(key, value): &(OsString, OsString)| key != "DARNER_SHADER_REPLACE" || value == "0" || value == "off";
        blob_env(std::env::vars_os().filter(counts))
    })
}

/// This run's identity.
fn identity_now(dir: &Path) -> [u8; IDENTITY] {
    let host = crate::host::host();
    let parts = Parts {
        dir: dir.as_os_str().as_encoded_bytes().to_vec(),
        set: crate::shader_cache::set_id(),
        describes: super::preload::PIPELINES,
        translation: translation_settings(),
        diagnostics: cfg!(feature = "diagnostics"),
        driver: host.and_then(|h| h.nvidia_driver_version()),
        blackwell: host.is_some_and(|h| h.is_nvidia_blackwell()),
        // After the host is made: its device primes the samplers.
        samplers: super::samplers::identity(),
        modules: [module("d3d12.dll"), module("D3D12Core.dll")],
        env: env_taken().clone(),
    };
    parts.identity()
}

/// The settings a translation runs with, as the shader cache's identity
/// takes them in: `build` in `crate::shader_cache` hashes the translator's
/// sources (`darner_shader::sources`), its own source,
/// the loop limit (`darner_shader::emit::loop_limit`), the view heap's null
/// slot (`view_heap_limit`) and the end of the title's slots there
/// (`view_title_limit`), whether the host runs waves of 32
/// (`host_uses_wave32`), the host's float lowering mode
/// (`host_float_bits`), whether the host is NVIDIA's (`host_nvidia`)
/// or AMD's (`host_amd`), whether it lacks inline ray queries (`host_ray_queries`),
/// every switch a translation reads
/// (`darner_shader::SWITCHES`) and the clean-up passes (`shader_opt`). This
/// hashes the same settings, by the same accessors, the switches by name
/// whatever their prefix, so none is left to [`blob_env`]. The translator
/// itself is in [`Parts::set`].
/// An input added to `build` is to be added here.
fn translation_settings() -> [u8; 32] {
    translation_settings_for(darner_shader::emit::host_float_bits())
}

/// [`translation_settings`], with the host's float bits given so a test can
/// prove they change the identity.
fn translation_settings_for(float_bits: u32) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(&darner_shader::emit::loop_limit().to_le_bytes());
    // The view heap's limits follow from the host's regions, known once
    // they are probed (as the shader cache's identity probes them).
    crate::descriptor::host::probe_view_limit();
    hash.update(&darner_shader::emit::view_heap_limit().to_le_bytes());
    hash.update(&darner_shader::emit::view_title_limit().to_le_bytes());
    hash.update(&[u8::from(darner_shader::emit::host_uses_wave32())]);
    // `DARNER_HOST_FLOAT`: the shader cache hashes it, so a warm entry made
    // under another mode must not be reused.
    hash.update(&float_bits.to_le_bytes());
    hash.update(&[u8::from(darner_shader::emit::host_nvidia())]);
    hash.update(&[u8::from(darner_shader::emit::host_amd())]);
    if !darner_shader::emit::host_ray_queries() {
        hash.update(b"no ray queries");
    }
    hash.update(&darner_shader::emit::shader_opt().to_le_bytes());
    hash.update(&(darner_shader::SWITCHES.len() as u64).to_le_bytes());
    for name in darner_shader::SWITCHES {
        hash.update(&(name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        match std::env::var_os(name) {
            Some(value) => {
                let value = value.as_encoded_bytes();
                hash.update(&[1]);
                hash.update(&(value.len() as u64).to_le_bytes());
                hash.update(value);
            }
            None => {
                hash.update(&[0]);
            }
        }
    }
    *hash.finalize().as_bytes()
}

/// The loaded module `name`: its path and the bytes of its file, or that it
/// is not loaded.
fn module(name: &str) -> Vec<u8> {
    let mut out = name.as_bytes().to_vec();
    let path = match module_path(name) {
        Ok(path) => path,
        Err(why) => {
            out.extend_from_slice(why);
            return out;
        }
    };
    out.extend_from_slice(b": ");
    out.extend_from_slice(path.as_os_str().as_encoded_bytes());
    match module_bytes(&path) {
        Ok(identity) => {
            out.push(1);
            out.extend_from_slice(&identity);
        }
        Err(e) => {
            out.push(0);
            out.extend_from_slice(format!(" unreadable {:?}", e.kind()).as_bytes());
        }
    }
    out
}

/// The file of the loaded module `name`, or why there is none
/// (`": not loaded"`, `": no path"`).
fn module_path(name: &str) -> Result<PathBuf, &'static [u8]> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    const ROOM: usize = 32_768;
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: a terminated name; no reference is taken.
    let handle = unsafe { GetModuleHandleW(wide.as_ptr()) };
    if handle.is_null() {
        return Err(b": not loaded");
    }
    let mut path = vec![0u16; ROOM];
    // SAFETY: a module's handle and a buffer of the length given.
    let length = unsafe { GetModuleFileNameW(handle, path.as_mut_ptr(), ROOM as u32) } as usize;
    // The whole buffer: a path cut short.
    let Some(path) = path.get(..length).filter(|p| !p.is_empty() && p.len() < ROOM) else {
        return Err(b": no path");
    };
    Ok(PathBuf::from(OsString::from_wide(path)))
}

/// The host's D3D12 runtime, by the bytes of `d3d12.dll` and `D3D12Core.dll`
/// and not by where they are: the Agility SDK runtime beside a release and
/// the same file beside a source build are one runtime, Windows' own is
/// another. `None` if a loaded one cannot be read. The native blobs' folder
/// is scoped by it (`super::blobs`): a blob made under one runtime was
/// refused under the other and made again, and the two replaced each
/// other's blobs (40,000 to 70,000 pipelines at each switch).
pub(crate) fn runtime_identity() -> Option<[u8; 32]> {
    runtime_identity_of(["d3d12.dll", "D3D12Core.dll"].map(|name| match module_path(name) {
        Ok(path) => module_bytes(&path)
            .inspect_err(|e| tracing::debug!(module = name, error = %e, "pipeline blobs: the D3D12 runtime cannot be read"))
            .ok()
            .map(Some),
        Err(_) => Some(None),
    }))
}

/// [`runtime_identity`] of each module's hash: `Some(None)` for one not
/// loaded, `None` for one that cannot be read.
pub(super) fn runtime_identity_of(modules: [Option<Option<[u8; 32]>>; 2]) -> Option<[u8; 32]> {
    let mut hash = blake3::Hasher::new();
    for module in modules {
        match module? {
            Some(bytes) => hash.update(&[1]).update(&bytes),
            None => hash.update(&[0]),
        };
    }
    Some(*hash.finalize().as_bytes())
}

/// The bytes of the file at `path`, hashed: a replaced module changes this
/// even when its size and modification time are put back.
fn module_bytes(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hash = blake3::Hasher::new();
    hash.update_reader(&mut file)?;
    Ok(*hash.finalize().as_bytes())
}

/// Whether the variable `key` may change what a pipeline is described as.
fn affects_blobs(key: &OsStr) -> bool {
    let key = key.to_string_lossy().to_ascii_uppercase();
    (key.starts_with("DARNER_") || key.starts_with("VKD3D_"))
        && !RUNTIME_ONLY.contains(&key.as_str())
        && !RUNTIME_ONLY_PREFIXES.iter().any(|prefix| key.starts_with(prefix))
}

/// Those of `vars` that [`affects_blobs`], sorted by name and value.
fn blob_env(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut env: Vec<_> = vars
        .filter(|(key, _)| affects_blobs(key))
        .map(|(key, value)| (key.as_encoded_bytes().to_vec(), value.as_encoded_bytes().to_vec()))
        .collect();
    env.sort();
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts() -> Parts {
        Parts {
            dir: b"C:/cache/pipelines/blobs-windows-v1-x".to_vec(),
            set: [1; 32],
            describes: 1,
            translation: [2; 32],
            diagnostics: false,
            driver: Some(61664),
            blackwell: false,
            samplers: b"title places",
            modules: [b"d3d12.dll: C:/w/d3d12.dll".to_vec(), b"D3D12Core.dll: not loaded".to_vec()],
            env: vec![(b"DARNER_X".to_vec(), b"1".to_vec())],
        }
    }

    #[test]
    fn a_host_float_mode_changes_the_translation_identity() {
        // `shader_cache::build` hashes the same bits; a warm entry made under
        // one mode must not be reused under another.
        assert_ne!(translation_settings_for(0), translation_settings_for(1));
        assert_ne!(translation_settings_for(1), translation_settings_for(0b111));
        assert_eq!(translation_settings_for(0b101), translation_settings_for(0b101));
    }

    #[test]
    fn a_module_is_identified_by_its_bytes() {
        // A replaced module with the same size and time must change this.
        let dir = std::env::temp_dir().join(format!("darner-module-bytes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("module.dll");
        std::fs::write(&path, b"abcd").unwrap();
        let first = module_bytes(&path).unwrap();
        let before = std::fs::metadata(&path).unwrap();
        std::fs::write(&path, b"abce").unwrap();
        // The point of the test: the bytes change, the size and the time do
        // not, so the old path/size/mtime identity would not see it.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(before.modified().unwrap())
            .unwrap();
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(after.len(), before.len());
        assert_eq!(after.modified().unwrap(), before.modified().unwrap());
        let second = module_bytes(&path).unwrap();
        assert_ne!(first, second);
        std::fs::write(&path, b"abcd").unwrap();
        assert_eq!(first, module_bytes(&path).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_part_changes_the_identity() {
        type Flip = fn(&mut Parts);
        let flips: [(&str, Flip); 15] = [
            ("dir", |p| p.dir.push(b'2')),
            ("set of shaders", |p| p.set[31] ^= 1),
            ("how a pipeline is described", |p| p.describes += 1),
            ("translation settings", |p| p.translation[0] ^= 1),
            ("diagnostics", |p| p.diagnostics = true),
            ("driver version", |p| p.driver = Some(61665)),
            ("driver unknown", |p| p.driver = None),
            ("blackwell", |p| p.blackwell = true),
            // The static samplers' places: a refused list, or no order kept.
            ("samplers refused", |p| p.samplers = b"this run's places"),
            ("samplers unordered", |p| p.samplers = b"unordered"),
            ("d3d12", |p| p.modules[0].push(b'!')),
            ("d3d12core", |p| p.modules[1] = b"D3D12Core.dll: C:/w/D3D12Core.dll".to_vec()),
            ("env value", |p| p.env[0].1 = b"2".to_vec()),
            ("env added", |p| p.env.push((b"VKD3D_CONFIG".to_vec(), b"fault".to_vec()))),
            // Length prefixes: moving a byte between parts is a change.
            ("env split", |p| p.env[0] = (b"DARNER_X1".to_vec(), Vec::new())),
        ];
        let base = parts().identity();
        assert_eq!(base, parts().identity(), "deterministic");
        let mut seen = std::collections::HashSet::from([base]);
        for (name, flip) in flips {
            let mut p = parts();
            flip(&mut p);
            assert!(seen.insert(p.identity()), "{name} did not change the identity");
        }
    }

    #[test]
    fn the_environment_leaves_out_runtime_knobs() {
        let vars = [
            "DARNER_PRELOAD", "DARNER_PRELOAD_FLUSH_S", "DARNER_PRELOAD_JOBS", "DARNER_CLEAR_SHADERS",
            "DARNER_FIRST_START_PRELOAD", "DARNER_PORTED_HOLD", "DARNER_WARM_BAD", "DARNER_KEEP_GRAPHICS_PIPELINES", "DARNER_KEEP_DRAWN_PIPELINES",
            "DARNER_KEEP_WORLD_LOAD", "DARNER_EARLY_PIPELINES", "DARNER_SHORT_HOLD", "DARNER_QUAD_PREWARM", "DARNER_QUAD_VARIANT_WAIT",
            "DARNER_PIPELINE_BLOBS_MEMORY_MB", "DARNER_BLEND_TWINS",
            "DARNER_PIPELINE_WAIT_MS", "DARNER_PIPELINE_HOLD_PRIORITY", "DARNER_WORKER_STACK_MB", "DARNER_LOG",
            "DARNER_LOG_FILE", "DARNER_CARD_TIMES", "DARNER_WARM_MANIFEST", "darner_log", "PATH", "DARNERX",
            "DARNER_SHADER_REPLACE", "VKD3D_CONFIG", "DARNER_PRELOADX", "Darner_Pipeline_Blobs",
        ];
        let env = blob_env(vars.iter().rev().map(|k| (OsString::from(k), OsString::from("v"))));
        let names: Vec<&[u8]> = env.iter().map(|(k, _)| k.as_slice()).collect();
        assert_eq!(names, [&b"DARNER_PRELOADX"[..], b"DARNER_SHADER_REPLACE", b"Darner_Pipeline_Blobs", b"VKD3D_CONFIG"]);
    }

    #[test]
    fn changing_tracy_settings_reuses_the_warm_manifest() {
        let base = parts();
        let bytes = encode(&base.identity(), &[3; 32], vec![(name(1), name(2))]);
        for (key, value) in [("DARNER_TRACY_FINE", "1"), ("DARNER_TRACY_WAIT", "10")] {
            let mut recording = base.clone();
            recording.env.extend(blob_env([(OsString::from(key), OsString::from(value))].into_iter()));
            let (entries, _) = decode(&bytes, &recording.identity())
                .unwrap_or_else(|| panic!("{key} invalidated the manifest"));
            assert_eq!(entries.get(&name(1)), Some(&name(2)));
        }
    }

    /// The stall, stack-dump and watchdog switches only change what a run
    /// reports or whether the title's watchdog may end it, so turning one on
    /// for a diagnostic run keeps the normal run's manifest, and the other
    /// way round. A description input still changes the identity.
    #[test]
    fn diagnostic_switches_keep_the_warm_manifest() {
        let with = |extra: Option<(&str, &str)>| {
            let mut p = parts();
            let vars = [("DARNER_SHADER_REPLACE", "1")].into_iter().chain(extra);
            p.env = blob_env(vars.map(|(k, v)| (OsString::from(k), OsString::from(v))));
            p.identity()
        };
        let base = with(None);
        for (key, value) in [
            ("DARNER_STALL_S", "20"),
            ("DARNER_STALL_S", "0"),
            ("DARNER_STACKS", "10,60"),
            ("DARNER_STACKS_AT_KILL", "1"),
            ("DARNER_TITLE_WATCHDOG", "0"),
            ("DARNER_SHARPEN_DIRECT", "0"),
        ] {
            assert_eq!(with(Some((key, value))), base, "{key}={value} changed the identity");
        }
        assert_ne!(with(Some(("DARNER_RESOLUTION", "3840x2160"))), base);
    }

    /// No runtime knob, by name or prefix, leaves out of the identity a
    /// variable a blob's name follows from: the translator's switches, the
    /// shader replacements, or the blobs' own switch.
    #[test]
    fn runtime_knobs_never_name_a_description_input() {
        let inputs = darner_shader::SWITCHES.iter().copied().chain(["DARNER_SHADER_REPLACE", "DARNER_PIPELINE_BLOBS"]);
        for input in inputs {
            assert!(affects_blobs(OsStr::new(input)), "{input} is left out of the identity");
            assert!(!RUNTIME_ONLY.contains(&input), "{input} is listed as runtime-only");
        }
        for knob in RUNTIME_ONLY {
            assert!(!affects_blobs(OsStr::new(knob)), "{knob}");
        }
    }

    /// F1's upscaler, frame generation, Reflex and sharpener rows change no
    /// blob's name: a DLSS preset changed after a preload keeps it.
    #[test]
    fn the_picture_rows_are_runtime_only() {
        for name in ["DARNER_UPSCALER", "DARNER_DLSS_PRESET", "DARNER_FRAME_GENERATION", "DARNER_FG_BACKEND", "DARNER_REFLEX", "DARNER_SHARPENER"] {
            assert!(!affects_blobs(OsStr::new(name)), "{name}");
        }
        assert!(affects_blobs(OsStr::new("DARNER_RESOLUTION")));
    }

    /// The compile memory guard's switches (`crate::memguard`) change no
    /// blob's name: a floor set for one run keeps the warm manifest.
    #[test]
    fn the_compile_memory_switches_are_runtime_only() {
        for name in ["DARNER_COMMIT_FLOOR_MB", "DARNER_MEMORY_FLOOR_MB", "DARNER_COMPILE_MEMORY", "DARNER_COMMIT_GROWTH"] {
            assert!(!affects_blobs(OsStr::new(name)), "{name}");
        }
    }

    fn name(n: u8) -> [u8; 16] {
        [n; 16]
    }

    #[test]
    fn the_file_round_trips_and_reads_safely() {
        let identity = [7u8; IDENTITY];
        let entries = vec![(name(1), name(2)), (name(3), name(4)), (name(5), name(6))];
        let bytes = encode(&identity, &[3; 32], entries.clone());
        assert_eq!(bytes.len(), HEADER + 3 * RECORD);
        let expected: Entries = entries.iter().copied().collect();
        assert_eq!(decode(&bytes, &identity), Some((expected.clone(), [3; 32])));
        // Sorted: one content is one file.
        assert_eq!(bytes, encode(&identity, &[3; 32], entries.iter().rev().copied().collect()));

        // A torn last record is left out.
        let mut torn = bytes.clone();
        torn.extend_from_slice(&[9; RECORD - 1]);
        assert_eq!(decode(&torn, &identity), Some((expected.clone(), [3; 32])));

        // Another build's, another format's, or no manifest at all.
        assert_eq!(decode(&bytes, &[8u8; IDENTITY]), None);
        let mut magic = bytes.clone();
        magic[0] ^= 1;
        assert_eq!(decode(&magic, &identity), None);
        assert_eq!(decode(&bytes[..HEADER - 1], &identity), None);
        assert_eq!(decode(&bytes[..HEADER], &identity), Some((Entries::new(), [3; 32])));

        // Of two records of one key, the later wins.
        let mut twice = bytes.clone();
        twice.extend_from_slice(&name(3));
        twice.extend_from_slice(&name(9));
        assert_eq!(decode(&twice, &identity).unwrap().0.get(&name(3)), Some(&name(9)));

        // Written whole and read back.
        let nonce = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos();
        let dir = std::env::temp_dir().join(format!("darner-manifest-test-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(file_name(&identity));
        write_whole(&path, &bytes).unwrap();
        write_whole(&path, &twice).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), twice);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_32_hex_digit_keys_and_names_are_kept() {
        let key = "0123456789abcdef0123456789abcdef";
        let name = "fedcba9876543210fedcba9876543210";
        assert_eq!(hex16(key).map(|b| to_hex(&b)).as_deref(), Some(key));
        let mut entries = Entries::new();
        assert!(note_into(&mut entries, key, name));
        assert!(!note_into(&mut entries, key, name), "the same entry is no change");
        for bad in [
            "",
            "abc",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            "0123456789ABCDEF0123456789abcdef",
            "0123456789abcdef0123456789abcdeg",
            "0123456789abcdef0123456789abcdé",
        ] {
            assert_eq!(hex16(bad), None, "{bad:?}");
            assert!(!note_into(&mut entries, bad, name));
            assert!(!note_into(&mut entries, key, bad));
        }
        assert_eq!(entries.len(), 1);
        assert_eq!(entries.get(&hex16(key).unwrap()).map(to_hex).as_deref(), Some(name));
    }

    /// A name with this run's own static sampler places (`super::samplers`)
    /// is never kept: the next run would find this run's blob on disk under
    /// it and pass over a pipeline whose name by then is another.
    #[test]
    fn a_name_of_this_runs_own_is_never_kept_and_drops_the_entry() {
        let key = "0123456789abcdef0123456789abcdef";
        let name = "fedcba9876543210fedcba9876543210";
        let later = "00112233445566778899aabbccddeeff";
        let mut entries = Entries::new();
        assert!(!described_into(&mut entries, key, Some(name), true), "nothing to drop");
        assert!(entries.is_empty());
        assert!(described_into(&mut entries, key, Some(name), false));
        assert!(!described_into(&mut entries, key, None, false), "no name leaves the entry");
        assert_eq!(entries.get(&hex16(key).unwrap()).map(to_hex).as_deref(), Some(name));
        // Described again under this run's own name: the older entry goes.
        assert!(described_into(&mut entries, key, Some(later), true));
        assert!(entries.is_empty());
        assert!(!described_into(&mut entries, key, None, true));
        assert!(!described_into(&mut entries, "not a key", Some(name), true));
    }

    #[test]
    fn the_decision_passes_over_only_a_listed_blob_only_pipeline_on_disk() {
        for mode in [Mode::Off, Mode::On, Mode::Verify] {
            for warming in [false, true] {
                for listed in [false, true] {
                    for on_disk in [false, true] {
                        let expected = match (mode, warming && listed && on_disk) {
                            (Mode::On, true) => Warm::Skip,
                            (Mode::Verify, true) => Warm::Verify,
                            _ => Warm::Normal,
                        };
                        assert_eq!(
                            warm_decision(mode, warming, listed, on_disk),
                            expected,
                            "{mode:?} warming={warming} listed={listed} on_disk={on_disk}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_switch_reads_off_verify_and_on() {
        let mode = |value: Option<&str>| parse_mode(value.map(OsStr::new));
        for off in ["0", "off", "OFF", " false ", "no", "No", "0\r"] {
            assert_eq!(mode(Some(off)), Mode::Off, "{off:?}");
        }
        assert_eq!(mode(Some("verify")), Mode::Verify);
        assert_eq!(mode(Some(" Verify")), Mode::Verify);
        for on in [None, Some("1"), Some(""), Some(" "), Some("on"), Some("TRUE"), Some("yes")] {
            assert_eq!(mode(on), Mode::On, "{on:?}");
        }
        // Not one of the words: warned of, and on.
        for bogus in ["2", "disabled", "verify-all", "\"0\""] {
            assert_eq!(mode(Some(bogus)), Mode::On, "{bogus:?}");
        }
    }
}
