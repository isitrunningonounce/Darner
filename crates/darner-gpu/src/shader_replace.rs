//! Our own compiled shaders in place of the translator's output, chosen by
//! the title program's hash (the binding contract: `shaders/replace/README.md`).
//!
//! The folder ([`folder`]) is `DARNER_SHADER_REPLACE=<folder>` when that is
//! set, else the first that exists of `shader-replace` in the executable's
//! folder (a distribution's layout), then the build tree's
//! `target\shader-replace`, where the build compiles the replacements
//! ([`candidates`] lists them). The folder taken is logged, with any other set
//! that exists beside it, so a package's older shaders shadowing a local build
//! are visible instead of inferred (#2918).
//! `darner run` and `translate` stop at their start, with the folders
//! they looked for, when none is found or it cannot be read ([`open`]):
//! the programs the layer runs are those with their replacements.
//!
//! The folder holds `<hash>.<stage>.dxil`: the 16 hex digits the layer
//! prints for a program, and `vertex`, `pixel`, `compute` or `mesh`. Only
//! the code is replaced: the translation still runs (or comes from the
//! shader cache, which therefore never holds a replacement) and its
//! [`HostShader`] is kept, its `dxil` swapped for the file's bytes. So a
//! replacement binds a subset of what the translation binds; that is
//! checked against the container's `PSV0` at the program's first use.
//!
//! The folder is read once per process, at [`open`]; every file is checked
//! then and a file that is not a usable container is refused with one
//! line. A refused file, or a replacement whose bindings the host does not
//! declare, leaves the translation in place.
//!
//! Beside a container, `<hash>.<stage>.views` declares the structure views
//! the replacement traces with ray queries ([`View`]): what the translation
//! of a program in `sites::TABLE` declares when its walk is substituted, for
//! a program whose walk is not. [`apply`] adds them to the translation's
//! interface. A view declared with `positions` also has its top level's
//! instance array and the pool of the triangles' positions (`crate::rt`) and
//! the counters (`u252`) bound, for the replacement's position reads. A
//! `heap` line says the replacement also traces structures it picks from the
//! view heap by index, which the layer shows in their slots (`crate::rt`
//! "heap slots").
//!
//! A program that does not translate has no interface to take. Its
//! replacement comes with `<hash>.<stage>.interface` ([`Interface`]): the
//! interface is made from the console's layout and that file
//! ([`without_translation`]).
//!
//! A replacement reads its tables' views and constants through the tables'
//! lists. One that also comes as `rooted/<hash>.<stage>.dxil` reads them
//! through the root constant buffers the translator binds
//! ([`HostShader::rooted`]), which `rooted/<hash>.<stage>.rooted` beside it
//! names in their order. It is used only while the translator chooses
//! exactly those ([`takes`]), and the plain one in every other case.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use darner_shader::emit::sites::{RTAS_VIEWS, SLOT_RT_COUNTS, SLOT_RTAS, USER_RTAS, is_rtas_slot};
use darner_shader::emit::{
    HostShader, ROOT_CBV_SPACE, ROOTED_CBV, SAMPLER_SPACE, SLOT_SHIFTS, SLOT_STRIDES, SLOT_TABLES, StaticSampler, USER_DATA_SPACE,
    USER_GROUP_BASE, USER_POSTFX_STRIPS, UserData, WHOLE_LIST,
};
use darner_shader::{Container, DxilProgram, FourCC, HwStage, NativeProgram, ResourceType, RootType, ShaderKind};

/// The stages a replacement can be for, as the layer names them.
const STAGES: [(&str, ShaderKind); 4] = [
    ("vertex", ShaderKind::Vertex),
    ("pixel", ShaderKind::Pixel),
    ("compute", ShaderKind::Compute),
    ("mesh", ShaderKind::Mesh),
];

/// The layer's name of a translated program's stage.
pub fn stage_name(stage: HwStage) -> Option<&'static str> {
    match stage {
        HwStage::Vs => Some("vertex"),
        HwStage::Ps => Some("pixel"),
        HwStage::Cs => Some("compute"),
        HwStage::Ms => Some("mesh"),
        _ => None,
    }
}

/// A resource bound by register, as `PSV0` lists it.
#[derive(Debug, Clone, Copy)]
struct Binding {
    /// PSV resource type: 1 sampler, 2 CBV, 3 to 5 SRV (typed, raw,
    /// structured), 6 to 9 UAV (the same, and structured with a counter).
    kind: u32,
    space: u32,
    lower: u32,
    upper: u32,
    /// Whether the resource is a `RaytracingAccelerationStructure` (DXIL
    /// resource kind 16, in the records of `PSV0` version 1 and later; a raw
    /// SRV by its type).
    structure: bool,
}

/// DXIL's resource kind of a `RaytracingAccelerationStructure`.
const KIND_STRUCTURE: u32 = 16;

/// A structure view a replacement declares: the host top level bound at
/// `t<SLOT_RTAS + k> space1` is the one the title's view names that begins
/// at dword `dword` of the descriptor table at root parameter `slot`, as the
/// translation of a substituted walk declares it (`emit::sites`: root SRV
/// `SLOT_RTAS + k` and a user-data dword of kind `USER_RTAS + k` naming the
/// table and dword, which the shader does not read).
///
/// With `positions` (the word after the dword): also the root UAVs
/// `u<SLOT_INSTANCES + k> space1`, the instance array of that top level,
/// `u<SLOT_POOL> space1`, the pool of the bottom levels' copies of their
/// triangles' positions, and `u<SLOT_RT_COUNTS> space1`, the counters the
/// replacement adds to (`crate::rt::POSITION_COUNTS_AT`), all read only but
/// the counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct View {
    k: u8,
    slot: u8,
    dword: u32,
    positions: bool,
}

impl std::fmt::Display for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (class, what) = match self.kind {
            4 if self.structure => ('t', "ray-tracing structure"),
            1 => ('s', "sampler"),
            2 => ('b', "constant buffer"),
            3 => ('t', "typed SRV"),
            4 => ('t', "raw SRV"),
            5 => ('t', "structured SRV"),
            6 => ('u', "typed UAV"),
            7 => ('u', "raw UAV"),
            8 => ('u', "structured UAV"),
            9 => ('u', "structured UAV with a counter"),
            _ => ('?', "resource of unknown type"),
        };
        write!(f, "{what} {class}{}", self.lower)?;
        if self.upper != self.lower {
            write!(f, "..{}", self.upper)?;
        }
        write!(f, " space{}", self.space)
    }
}

/// A compact key for the replacement filename's 16 hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ReplacementHash(u64);

impl ReplacementHash {
    fn parse(hash: &str) -> Option<Self> {
        if hash.len() != 16 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        u64::from_str_radix(hash, 16).ok().map(Self)
    }
}

/// A usable file of the folder.
struct File {
    path: PathBuf,
    /// The container, its digest set if the file's did not match.
    bytes: Vec<u8>,
    /// Whether the file's digest was wrong (zero: compiled without
    /// validation) and was set.
    digest_set: bool,
    bindings: Vec<Binding>,
    /// The structure views its `.views` file declares (none without one).
    views: Vec<View>,
    /// Its `.views` file has a `heap` line: it picks structures from the view heap.
    heap: bool,
    /// Its `.interface` file, for a program that does not translate.
    interface: Option<Interface>,
    /// Same program and interface compiled for the 2M-slot descriptor heap.
    wide: Option<Box<File>>,
    /// Sidecar `-Od` build for drivers whose compiler OOMs on the `-O3` binary.
    od: Option<Box<File>>,
    /// For a program that traces: the same one with every ray a miss, which declares no
    /// structure views (`no-rays/`).
    no_rays: Option<Box<File>>,
    /// The same program written for the translator's root constant buffers (`rooted/`).
    rooted: Option<Box<Rooted>>,
}

/// A replacement that reads its tables through root constant buffers.
struct Rooted {
    file: File,
    /// The buffers it was written for, as [`HostShader::rooted`] has them ([`read_rooted`]).
    roots: Vec<(u8, u32)>,
}

/// The usable files of the folder, or why the folder was not read.
static FOLDER: OnceLock<Result<HashMap<(ReplacementHash, &'static str), File>, String>> =
    OnceLock::new();

/// Programs replaced; files refused (when the folder was read, or at a
/// program's first use); files whose program does not translate.
static REPLACED: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static UNTRANSLATED: AtomicU64 = AtomicU64::new(0);
/// Programs replaced without a translation (an interface from the layout and the file).
static WITHOUT: AtomicU64 = AtomicU64::new(0);

/// What the folder [`open`] read holds, taken just before [`read`]: its path
/// and every file of it and of its variant folders, by name and bytes
/// ([`folder_identity`]).
static READ_IDENTITY: OnceLock<[u8; 32]> = OnceLock::new();

/// What identifies the replacements this run uses, for the pipelines' warm
/// manifest (`pipeline::manifest`): whether they are switched off, whether
/// and why the folder was not read, and what it holds ([`READ_IDENTITY`]).
pub(crate) fn identity() -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(&[u8::from(switched_off())]);
    match FOLDER.get() {
        None => {
            hash.update(b"unopened");
        }
        Some(Err(why)) => {
            hash.update(b"unread");
            hash.update(why.as_bytes());
        }
        Some(Ok(_)) => {
            hash.update(b"read");
            hash.update(READ_IDENTITY.get().map_or(&[0u8; 32][..], |id| &id[..]));
        }
    }
    *hash.finalize().as_bytes()
}

/// The folder's path and its files and those of its variant folders
/// ([`attach_variants`]), each by its path in the folder and its bytes, in
/// sorted order; a file that does not read counts by its error's kind.
fn folder_identity(dir: &Path) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    let mut part = |bytes: &[u8]| {
        hash.update(&(bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    part(dir.as_os_str().as_encoded_bytes());
    for sub in ["", "heap-2097152", "nvidia-od", "nvidia-od/heap-2097152", "rooted", "rooted/heap-2097152", "no-rays", "no-rays/heap-2097152"] {
        let at = if sub.is_empty() { dir.to_path_buf() } else { dir.join(sub) };
        let Ok(entries) = std::fs::read_dir(&at) else {
            part(format!("{sub}: none").as_bytes());
            continue;
        };
        let mut names: Vec<_> =
            entries.flatten().filter(|e| e.path().is_file()).map(|e| e.file_name()).collect();
        names.sort();
        part(format!("{sub}: {}", names.len()).as_bytes());
        for name in names {
            part(name.as_encoded_bytes());
            match std::fs::read(at.join(&name)) {
                Ok(bytes) => part(&bytes),
                Err(e) => part(format!("unreadable: {:?}", e.kind()).as_bytes()),
            }
        }
    }
    *hash.finalize().as_bytes()
}

/// The programs whose replacement in use picks structures from the view heap, by hash.
static HEAP: std::sync::Mutex<Vec<ReplacementHash>> = std::sync::Mutex::new(Vec::new());

/// What `<hash>.<stage>.interface` declares, one per line (`#` begins a comment):
/// - `user <index> group-base`: user-data dword `index` is the number of the first thread
///   group in x (`USER_GROUP_BASE`), which a dispatch in parts sets;
/// - `strides`: the root SRV `t<SLOT_STRIDES> space1`, the stride table of the view heap's
///   buffer views, which also has those views made ready for the dispatch;
/// - `sampler <n> <w0> <w1> <w2> <w3> [compare]`: the immediate sampler `s<n> space0`, the
///   console's four sampler words in hex (a comparison sampler with `compare`), `n` from 0
///   without gaps.
///
/// The rest of the interface is the console layout's (see [`without_translation`]).
#[derive(Debug, Clone, Default)]
struct Interface {
    group_base: Option<u32>,
    strides: bool,
    samplers: Vec<([u32; 4], bool)>,
}

fn entry(hash: &str, stage: &str) -> Option<&'static File> {
    let stage = STAGES.iter().find(|s| s.0 == stage)?.0;
    let hash = ReplacementHash::parse(hash)?;
    for_host(files().get(&(hash, stage))?, darner_shader::emit::host_ray_queries())
}

/// `file` as the host can run it: one that traces (its `.views` file declares structures) has
/// inline ray queries, which a host without them refuses. Its build whose rays all miss is used
/// there, or the program's translation where the folder has none.
fn for_host(file: &File, ray_queries: bool) -> Option<&File> {
    if ray_queries || file.views.is_empty() {
        return Some(file);
    }
    if file.no_rays.is_none() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                file = %file.path.display(),
                "shader replacements: this card has no inline ray queries and the folder has no build without rays \
                 (no-rays) of a program that traces: such programs run as translated"
            );
        });
    }
    file.no_rays.as_deref()
}

/// Whether the folder has a file for the program of `container` and none written for root
/// constant buffers to use in its place: its translation is then made without them.
pub(crate) fn replaces(container: &[u8]) -> bool {
    let hash = blake3::hash(container).to_hex();
    STAGES.iter().any(|s| entry(&hash[..16], s.0).is_some_and(|f| !rooted_wanted() || f.rooted.is_none()))
}

/// What identifies the folder's code for the program of `container`, every variant of it, for
/// the preload's marks (`pipeline::preload::made_for`); `None` for one it has no file for.
/// Which variant a run uses follows from the card, which the marks name too.
pub(crate) fn content(container: &[u8]) -> Option<[u8; 32]> {
    let hash = blake3::hash(container).to_hex();
    let hash = ReplacementHash::parse(&hash[..16])?;
    let file = STAGES.iter().find_map(|s| files().get(&(hash, s.0)))?;
    let mut of = blake3::Hasher::new();
    file.hash_into(&mut of);
    Some(*of.finalize().as_bytes())
}

/// What identifies all the folder's code ([`content`] of every program), wherever the folder is:
/// for the mark of a finished preload. `None` when it cannot be read.
pub(crate) fn all_content() -> Option<[u8; 32]> {
    open().ok()?;
    let mut all: Vec<(String, [u8; 32])> = files()
        .iter()
        .map(|((hash, stage), file)| {
            let mut of = blake3::Hasher::new();
            file.hash_into(&mut of);
            (format!("{hash:?} {stage}"), *of.finalize().as_bytes())
        })
        .collect();
    all.sort_unstable();
    let mut of = blake3::Hasher::new();
    for (name, content) in &all {
        of.update(name.as_bytes());
        of.update(content);
    }
    Some(*of.finalize().as_bytes())
}

impl File {
    /// Its code and its variants', for [`content`].
    fn hash_into(&self, of: &mut blake3::Hasher) {
        of.update(&(self.bytes.len() as u64).to_le_bytes());
        of.update(&self.bytes);
        for variant in [&self.wide, &self.od, &self.no_rays] {
            of.update(&[u8::from(variant.is_some())]);
            if let Some(file) = variant {
                file.hash_into(of);
            }
        }
        of.update(&[u8::from(self.rooted.is_some())]);
        if let Some(rooted) = &self.rooted {
            of.update(format!("{:?}", rooted.roots).as_bytes());
            rooted.file.hash_into(of);
        }
    }
}

/// `DARNER_ROOT_REPLACED` (on; `0` off), where the translator binds both constants and lists as
/// root constant buffers (`DARNER_ROOT_CONSTANTS`, `DARNER_ROOT_LISTS`): the replacements that
/// have one use their variant that reads its tables through them. No translation reads it (not
/// one of `darner_shader::SWITCHES`): it chooses between two kept translations, each under its
/// own name in the shader cache. The host pipelines' names follow from the code used, and their
/// warm manifest takes in every such variable (`pipeline::manifest`).
fn rooted_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("DARNER_ROOT_REPLACED").map_or(true, |v| v.trim() != "0"))
        && darner_shader::emit::rooted_constants()
        && darner_shader::emit::rooted_lists()
}

/// Whether program `hash` of `stage`, translated as `host`, can go on so: false for one with a
/// replacement that cannot use the root constant buffers `host` binds, which is said. It is
/// then to be translated without them (`shader_cache::unrooted`), for the plain replacement.
pub(crate) fn takes(hash: &str, stage: &str, host: &HostShader) -> bool {
    if host.rooted.is_empty() {
        return true;
    }
    let Some(base) = entry(hash, stage) else { return true };
    match rooted_file(base, host) {
        Ok(_) => true,
        Err(why) => {
            tracing::warn!(hash, stage, "shader replacement for root constant buffers not used: {why}; the plain one is");
            false
        }
    }
}

/// The variant of `base` that reads its tables through the root constant buffers of `host`, or
/// why it cannot be used: the translator chose others than it was written for, or it binds what
/// the host does not declare.
fn rooted_file<'a>(base: &'a File, host: &HostShader) -> Result<&'a File, String> {
    let rooted = base.rooted.as_deref().ok_or("there is none")?;
    if rooted.roots != host.rooted {
        return Err(format!(
            "it was written for the buffers [{}], the translator chose [{}]",
            roots_text(&rooted.roots),
            roots_text(&host.rooted)
        ));
    }
    let file = pick_heap_variant(&rooted.file).ok_or("it has no variant for this view heap")?;
    let with = with_views(host, &file.views)?;
    match undeclared(file, &with) {
        Some(b) => Err(format!("it binds {b}, which the host does not declare ({})", interface(&with))),
        None => Ok(file),
    }
}

/// Root constant buffers as a `.rooted` file writes them, on one line.
fn roots_text(roots: &[(u8, u32)]) -> String {
    let one = |(k, &(slot, entry)): (usize, &(u8, u32))| {
        let entry = if entry == WHOLE_LIST { "list".to_owned() } else { entry.to_string() };
        format!("b{}={slot}/{entry}", usize::from(ROOTED_CBV) + k)
    };
    roots.iter().enumerate().map(one).collect::<Vec<_>>().join(" ")
}

fn pick_heap_variant(file: &File) -> Option<&File> {
    if darner_shader::emit::view_heap_limit() == (1 << 21) - 1 {
        return file.wide.as_deref();
    }
    Some(file)
}

/// The usable file for program `hash` of `stage`.
fn file(hash: &str, stage: &str) -> Option<&'static File> {
    entry(hash, stage).and_then(pick_heap_variant)
}

/// Reads the folder, once. Called at the start of `darner run` and
/// `translate`, before any program is translated; each stops on the error,
/// which names the folders looked for.
pub fn open() -> Result<(), String> {
    FOLDER
        .get_or_init(|| {
            if switched_off() {
                tracing::info!(
                    "shader replacements: off (DARNER_SHADER_REPLACE=0), every shader is the translation's"
                );
                return Ok(HashMap::new());
            }
            folder().and_then(|dir| {
                // Before the files load: an edit while reading changes this, so it fails closed.
                let _ = READ_IDENTITY.set(folder_identity(&dir));
                read(&dir).map(compact)
            })
        })
        .as_ref()
        .map(|_| ())
        .map_err(Clone::clone)
}

/// `DARNER_SHADER_REPLACE=0` (or `off`): no replacement is read and every
/// shader is the translation's, to tell a fault that goes with a
/// replacement from one that does not without moving the folder.
fn switched_off() -> bool {
    std::env::var("DARNER_SHADER_REPLACE").is_ok_and(|v| off_value(&v))
}

/// Whether a `DARNER_SHADER_REPLACE` value is an off value: `0`, `off` or
/// `none`, in any case, the spaces around it left out. (`OFF` was taken
/// for a folder of that name, and `darner run` stopped at the start.)
fn off_value(value: &str) -> bool {
    let value = value.trim();
    ["0", "off", "none"].iter().any(|off| value.eq_ignore_ascii_case(off))
}

/// The folder a `DARNER_SHADER_REPLACE` value names, the spaces around it
/// left out: a cmd line's `set X=<folder> && ...` keeps the one before
/// `&&`, no Windows name ends in a space, and the folder with it could not
/// be read, which stopped `darner run` at the start. Spaces alone name none
/// (the default folders are looked for, as when it is unset).
fn named_folder(value: &std::ffi::OsStr) -> Option<PathBuf> {
    match value.to_str() {
        Some(text) => Some(text.trim()).filter(|t| !t.is_empty()).map(PathBuf::from),
        None => Some(PathBuf::from(value)),
    }
}

/// The usable files, read by [`open`] at the start.
fn files() -> &'static HashMap<(ReplacementHash, &'static str), File> {
    FOLDER.get().and_then(|f| f.as_ref().ok()).expect("shader_replace::open succeeded at the start")
}

/// Active replacements that cannot be used with the wide descriptor heap.
pub(super) fn missing_wide_variants() -> usize {
    FOLDER
        .get()
        .and_then(|folder| folder.as_ref().ok())
        .map_or(0, |files| {
            let narrow = |file: &File| file.wide.is_none() || file.no_rays.as_ref().is_some_and(|n| n.wide.is_none());
            files.values().filter(|file| narrow(file)).count()
        })
}

/// The replacements' folder: `DARNER_SHADER_REPLACE` when set (and not
/// [`switched_off`]), else the
/// first that exists of [`candidates`].
fn folder() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("DARNER_SHADER_REPLACE").as_deref().and_then(named_folder) {
        return Ok(dir);
    }
    let exe = std::env::current_exe()
        .map_err(|e| format!("no replacement shaders: the executable's folder is not known ({e})"))?;
    let at = exe.parent().unwrap_or(Path::new("."));
    let looked = candidates(at);
    let taken = first_folder(&looked).ok_or_else(|| {
        let looked: Vec<String> = looked.iter().map(|d| d.display().to_string()).collect();
        format!(
            "no replacement shaders: none of these folders exists: {} (DARNER_SHADER_REPLACE=<folder> names another)",
            looked.join(", ")
        )
    })?;
    // #2918: a set that lost, or that the search path never reached, was invisible.
    tracing::info!(folder = %taken.display(), "shader replacements: the folder taken");
    let cwd = std::env::current_dir().ok();
    let others = other_sets(&taken, &looked, cwd.as_deref());
    if !others.is_empty() {
        let others: Vec<String> = others.iter().map(|d| d.display().to_string()).collect();
        tracing::info!(
            folders = %others.join(", "),
            "shader replacements: these other sets exist and are not the one taken"
        );
    }
    Ok(taken)
}

/// Where the replacements' folder is looked for, in order, from the
/// executable's folder `at`: beside the executable (a distribution's
/// layout), then the build tree's `target\shader-replace`, which `build.rs`
/// writes: one level up from `target\<profile>\` (a plain `cargo build`,
/// as the README builds) and two levels up from `target\<target>\<profile>\`
/// (a build with `--target`). `build.rs` writes only `target\shader-replace`,
/// so the folder one level up is tried only when it is `target`: under
/// `--target` it is `target\<target>`, and a stale `shader-replace` left
/// there must not win over the real one.
fn candidates(at: &Path) -> Vec<PathBuf> {
    // Both levels up count only when they are the build tree's `target`: a player's exe two
    // folders below an older package's `shader-replace` took that set (872 old shaders in
    // place of the 86 the exe carries; night scenes came out dark).
    let target = |d: &&Path| d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("target"));
    let up = at.parent().filter(target);
    let two_up = at.parent().and_then(Path::parent).filter(target);
    [Some(at), up, two_up]
        .into_iter()
        .flatten()
        .map(|d| d.join("shader-replace"))
        .collect()
}

/// The first of `looked` that is a folder.
fn first_folder(looked: &[PathBuf]) -> Option<PathBuf> {
    looked.iter().find(|d| d.is_dir()).cloned()
}

/// The sets that exist and are not `taken`: the candidates after it, and the
/// checkout's own build output when the working directory `cwd` is a
/// repository root -- a set a package's layout never searches, which is the
/// one #2918's report was shadowed by. Named in the log only: the folder
/// taken stays [`first_folder`]'s, so a distribution's install is never
/// overridden by whichever checkout the shell happens to be in.
fn other_sets(taken: &Path, looked: &[PathBuf], cwd: Option<&Path>) -> Vec<PathBuf> {
    let mut others: Vec<PathBuf> =
        looked.iter().filter(|dir| dir.as_path() != taken && dir.is_dir()).cloned().collect();
    let built = cwd
        .and_then(checkout_build_output)
        .filter(|built| built != taken && !others.contains(built));
    if let Some(built) = built {
        others.push(built);
    }
    others
}

/// A checkout's own `target\shader-replace`, when `cwd` is the repository root
/// (`Cargo.toml` beside it). `build.rs` writes that folder.
fn checkout_build_output(cwd: &Path) -> Option<PathBuf> {
    let built = cwd.join("target").join("shader-replace");
    (cwd.join("Cargo.toml").is_file() && built.is_dir()).then_some(built)
}

fn read(dir: &Path) -> Result<HashMap<(String, &'static str), File>, String> {
    let mut files = HashMap::new();
    let mut refused = 0u64;
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("the replacement shaders' folder {} cannot be read: {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    paths.sort();
    // The names as this pass saw them, for the warning below (no second listing).
    let names = file_names(&paths);
    let (declarations, paths): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|p| p.extension().is_some_and(|e| e == "views"));
    let (interfaces, paths): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|p| p.extension().is_some_and(|e| e == "interface"));
    for path in paths {
        match load(&path) {
            Ok((key, file)) => {
                files.insert(key, file);
            }
            Err(why) => {
                refused += 1;
                tracing::warn!(file = %path.display(), "shader replacement refused: {why}; the translation is used");
            }
        }
    }
    for path in declarations {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let declared = key(name, ".views").ok_or_else(|| {
            "not named <16 lower-case hex digits>.<vertex|pixel|compute|mesh>.views".to_owned()
        });
        let declared = declared.and_then(|(hash, stage, _)| {
            let key = (hash, stage);
            if !files.contains_key(&key) {
                return Err(format!(
                    "a declaration of structure views with no usable {}.{}.dxil beside it",
                    key.0, key.1
                ));
            }
            let views = views(&path);
            match views {
                Ok((views, heap)) => {
                    let file = files.get_mut(&key).expect("checked above");
                    file.views = views;
                    file.heap = heap;
                    Ok(())
                }
                Err(why) => {
                    // The container was written to trace these views: without them it is not used.
                    let name = files.remove(&key).map(|f| f.path.display().to_string()).unwrap_or_default();
                    Err(format!("{why}; the replacement {name} beside it is not used"))
                }
            }
        });
        if let Err(why) = declared {
            refused += 1;
            tracing::warn!(file = %path.display(), "shader replacement refused: {why}; the translation is used");
        }
    }
    for path in interfaces {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let declared = key(name, ".interface")
            .ok_or_else(|| "not named <16 lower-case hex digits>.<vertex|pixel|compute|mesh>.interface".to_owned())
            .and_then(|(hash, stage, _)| {
                let key = (hash, stage);
                if !files.contains_key(&key) {
                    return Err(format!("an interface with no usable {}.{}.dxil beside it", key.0, key.1));
                }
                let interface = read_interface(&path)?;
                files.get_mut(&key).expect("checked above").interface = Some(interface);
                Ok(())
            });
        if let Err(why) = declared {
            refused += 1;
            tracing::warn!(file = %path.display(), "shader replacement interface refused: {why}");
        }
    }
    attach_variants(dir, &mut files, &mut refused);
    REFUSED.fetch_add(refused, Relaxed);
    tracing::info!(
        folder = %dir.display(),
        usable = files.len(),
        with_structure_views = files.values().filter(|f| !f.views.is_empty()).count(),
        with_interface = files.values().filter(|f| f.interface.is_some()).count(),
        with_root_constant_buffers = files.values().filter(|f| f.rooted.is_some()).count(),
        refused,
        "shader replacements: folder read"
    );
    if let Some(why) = nothing_usable(files.len(), &names) {
        tracing::warn!(folder = %dir.display(), "shader replacements: {why}");
    }
    Ok(files)
}

fn load_variant(path: &Path, base: &File, label: &str, refused: &mut u64) -> Option<File> {
    if !path.is_file() {
        return None;
    }
    match load(path) {
        Ok((_, mut variant)) => {
            variant.views.clone_from(&base.views);
            variant.interface.clone_from(&base.interface);
            variant.heap = base.heap;
            Some(variant)
        }
        Err(why) => {
            *refused += 1;
            tracing::warn!(file = %path.display(), "{label} shader replacement refused: {why}");
            None
        }
    }
}

fn compact(
    files: HashMap<(String, &'static str), File>,
) -> HashMap<(ReplacementHash, &'static str), File> {
    files
        .into_iter()
        .map(|((hash, stage), file)| {
            let hash =
                ReplacementHash::parse(&hash).expect("key() validated the replacement hash");
            ((hash, stage), file)
        })
        .collect()
}

/// A variant inherits the portable file's interface and structure views.
/// Only installed replacements qualify, so removing one also removes its variant.
fn attach_variants(dir: &Path, files: &mut HashMap<(String, &'static str), File>, refused: &mut u64) {
    for file in files.values_mut() {
        let fname = file
            .path
            .file_name()
            .expect("loaded from the folder")
            .to_owned();
        file.wide = load_variant(&dir.join("heap-2097152").join(&fname), file, "wide", refused).map(Box::new);
        if let Some(mut od) = load_variant(&dir.join("nvidia-od").join(&fname), file, "-Od", refused) {
            od.wide = load_variant(
                &dir.join("nvidia-od").join("heap-2097152").join(&fname),
                file,
                "-Od wide",
                refused,
            )
            .map(Box::new);
            file.od = Some(Box::new(od));
        }
        if !file.views.is_empty() {
            let no_rays = dir.join("no-rays");
            let load = |dir: PathBuf, label, refused: &mut u64| {
                let mut variant = load_variant(&dir.join(&fname), file, label, refused)?;
                variant.views.clear();
                variant.heap = false;
                Some(Box::new(variant))
            };
            let mut variant = load(no_rays.clone(), "no-rays", refused);
            if let Some(v) = &mut variant {
                v.wide = load(no_rays.join("heap-2097152"), "no-rays wide", refused);
            }
            file.no_rays = variant;
        }
        let rooted = dir.join("rooted");
        if let Some(mut variant) = load_variant(&rooted.join(&fname), file, "rooted", refused) {
            let named = rooted.join(&fname).with_extension("rooted");
            match read_rooted(&named) {
                Ok(roots) => {
                    variant.wide =
                        load_variant(&rooted.join("heap-2097152").join(&fname), file, "rooted wide", refused).map(Box::new);
                    file.rooted = Some(Box::new(Rooted { file: variant, roots }));
                }
                Err(why) => {
                    *refused += 1;
                    tracing::warn!(file = %named.display(), "rooted shader replacement refused: {why}; the plain one is used");
                }
            }
        }
    }
}

/// The file names of `paths` (those that are not valid Unicode left out).
fn file_names(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().filter_map(|p| p.file_name()?.to_str().map(str::to_owned)).collect()
}

/// Whether `name` is an HLSL source, by its extension in any case.
fn is_hlsl(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("hlsl"))
}

/// Why a folder that gave no usable replacement deserves a warning: every
/// program then runs as translated, and the ray tracing programs among them
/// (the distant shadow traces, the shadow rays, the VBuffer trace) walk the
/// console's own structures, which nothing builds under host ray tracing, so
/// their effects silently miss (`rt::walks_unbuilt`). The usual cause is
/// naming the HLSL sources (`shaders\replace`) in place of the compiled
/// folder the build writes (`target\shader-replace`). `None` when something
/// is usable.
fn nothing_usable(usable: usize, names: &[String]) -> Option<String> {
    if usable > 0 {
        return None;
    }
    let sources = names.iter().filter(|n| is_hlsl(n)).count();
    Some(if sources > 0 {
        format!(
            "no usable replacement: the folder holds {sources} HLSL sources (.hlsl), not compiled .dxil files; \
             name the compiled folder the build writes (target\\shader-replace, or bin\\shader-replace in the \
             package). Without them ray traced shadows and reflections are missing"
        )
    } else {
        "no usable replacement in the folder: every program runs as translated, and ray traced shadows and \
         reflections are missing (DARNER_SHADER_REPLACE=0 is the way to run without them on purpose)"
            .to_owned()
    })
}

#[cfg(test)]
#[test]
fn a_folder_of_sources_or_of_nothing_is_warned_about_and_a_usable_one_is_not() {
    let names = |list: &[&str]| list.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let sources = names(&["002e93a6cc2aa355.compute.hlsl", "002e93a6cc2aa355.compute.views"]);
    assert!(nothing_usable(0, &sources).is_some_and(|w| w.contains("1 HLSL sources") && w.contains("target\\shader-replace")));
    assert!(nothing_usable(0, &names(&[])).is_some_and(|w| w.contains("no usable replacement in the folder")));
    assert_eq!(nothing_usable(85, &sources), None);
    // Any case of the extension.
    assert!(nothing_usable(0, &names(&["002E93A6CC2AA355.COMPUTE.HLSL"])).is_some_and(|w| w.contains("1 HLSL sources")));
}

#[cfg(test)]
#[test]
fn a_folder_of_hlsl_sources_reads_as_nothing_usable_and_its_names_give_the_hint() {
    let dir = std::env::temp_dir().join(format!("darner-shader-replace-sources-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["002e93a6cc2aa355.compute.hlsl", "02737aba304c298a.compute.HLSL", "002e93a6cc2aa355.compute.views"] {
        std::fs::write(dir.join(name), b"// source, not a container").unwrap();
    }
    let files = read(&dir).expect("a readable folder");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
    paths.sort();
    let warning = nothing_usable(files.len(), &file_names(&paths));
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(files.is_empty());
    assert!(warning.is_some_and(|w| w.contains("2 HLSL sources") && w.contains("target\\shader-replace")));
}

/// The (hash, stage name, stage) a file of the folder is for, by its name:
/// `<16 lower-case hex digits>.<stage><suffix>`.
fn key(name: &str, suffix: &str) -> Option<(String, &'static str, ShaderKind)> {
    name.strip_suffix(suffix)
        .and_then(|stem| stem.split_once('.'))
        .filter(|(hash, _)| ReplacementHash::parse(hash).is_some())
        .and_then(|(hash, stage)| STAGES.iter().find(|s| s.0 == stage).map(|s| (hash.to_owned(), s.0, s.1)))
}

/// The structure views a `.views` file declares: one per line, `<k> <root
/// parameter> <dword>` (decimal; `#` begins a comment), `k` below
/// `RTAS_VIEWS` and each at most once, the dword a multiple of 8 (a view
/// descriptor is 32 bytes), optionally followed by the word `positions`
/// ([`View`]); and a line `heap` for a replacement that also picks
/// structures from the view heap. Whether it has that line.
fn views(path: &Path) -> Result<(Vec<View>, bool), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("unreadable: {e}"))?;
    let mut views: Vec<View> = Vec::new();
    let mut heap = false;
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if line == "heap" {
            heap = true;
            continue;
        }
        let bad =
            |what: &str| format!("line {}: {what} (a line is `<k> <root parameter> <dword>` [positions])", n + 1);
        let mut words: Vec<&str> = line.split_whitespace().collect();
        let positions = words.len() == 4 && words[3] == "positions";
        if positions {
            words.pop();
        }
        let words: Vec<u32> = words
            .into_iter()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| bad("not three decimal numbers"))?;
        let &[k, slot, dword] = words.as_slice() else {
            return Err(bad("not three numbers"));
        };
        if k >= u32::from(RTAS_VIEWS) {
            return Err(bad(&format!("structure view {k}: there are {RTAS_VIEWS} (t{SLOT_RTAS}..)")));
        }
        let slot = u8::try_from(slot).map_err(|_| bad(&format!("root parameter {slot}")))?;
        if dword % 8 != 0 {
            return Err(bad(&format!("dword {dword} is not the start of a descriptor (a multiple of 8)")));
        }
        if views.iter().any(|v| u32::from(v.k) == k) {
            return Err(bad(&format!("structure view {k} declared twice")));
        }
        views.push(View { k: k as u8, slot, dword, positions });
    }
    if views.is_empty() {
        return Err("it declares no structure view".to_owned());
    }
    Ok((views, heap))
}

/// The root constant buffers a `.rooted` file says its replacement was written for, as
/// [`HostShader::rooted`] has them: one per line, `<register> <root parameter> <entry>`
/// (decimal; `#` begins a comment), the registers from `ROOTED_CBV` without gaps, the entry a
/// constant view's place in the table (its byte offset / 32) or the word `list` for the table's
/// list itself.
fn read_rooted(path: &Path) -> Result<Vec<(u8, u32)>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("unreadable: {e}"))?;
    let mut roots = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let bad = |what: &str| format!("line {}: {what} (a line is `<register> <root parameter> <entry or list>`)", n + 1);
        let words: Vec<&str> = line.split_whitespace().collect();
        let &[register, slot, entry] = words.as_slice() else {
            return Err(bad("not three words"));
        };
        let next = usize::from(ROOTED_CBV) + roots.len();
        if register.parse() != Ok(next) {
            return Err(bad(&format!("register {register} where b{next} comes next")));
        }
        let slot = slot.parse().map_err(|_| bad(&format!("root parameter {slot}")))?;
        let entry = match entry {
            "list" => WHOLE_LIST,
            e => e.parse().ok().filter(|&e| e != WHOLE_LIST).ok_or_else(|| bad(&format!("entry {e}")))?,
        };
        roots.push((slot, entry));
    }
    if roots.is_empty() {
        return Err("it names no root constant buffer".to_owned());
    }
    Ok(roots)
}

/// What an `.interface` file declares ([`Interface`]).
fn read_interface(path: &Path) -> Result<Interface, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("unreadable: {e}"))?;
    let mut f = Interface::default();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let bad = |what: &str| format!("line {}: {what}", n + 1);
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["user", index, "group-base"] => {
                let index = index.parse().map_err(|_| bad("not a decimal user-data dword"))?;
                if f.group_base.replace(index).is_some() {
                    return Err(bad("the group base declared twice"));
                }
            }
            ["strides"] => f.strides = true,
            ["sampler", at, w @ ..] if (4..=5).contains(&w.len()) => {
                let at: usize = at.parse().map_err(|_| bad("not a decimal sampler number"))?;
                if at != f.samplers.len() {
                    return Err(bad(&format!("sampler {at} where s{} comes next", f.samplers.len())));
                }
                let compare = match w.get(4) {
                    None => false,
                    Some(&"compare") => true,
                    Some(_) => return Err(bad("the word after the sampler's four is not `compare`")),
                };
                let mut words = [0u32; 4];
                for (k, word) in w[..4].iter().enumerate() {
                    words[k] = u32::from_str_radix(word.trim_start_matches("0x"), 16)
                        .map_err(|_| bad("a sampler word that is not hex"))?;
                }
                f.samplers.push((words, compare));
            }
            _ => {
                return Err(bad(
                    "not `user <index> group-base`, `strides` or `sampler <n> <four hex words> [compare]`",
                ));
            }
        }
    }
    Ok(f)
}

/// A file of the folder: its key (hash, stage) and contents, or why it is
/// refused.
fn load(path: &Path) -> Result<((String, &'static str), File), String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let Some((hash, stage, kind)) = key(name, ".dxil") else {
        return Err(
            "not named <16 lower-case hex digits>.<vertex|pixel|compute|mesh>.dxil (or .views, a declaration)".to_owned()
        );
    };
    let mut bytes = std::fs::read(path).map_err(|e| format!("unreadable: {e}"))?;
    let c = Container::parse(&bytes).map_err(|e| format!("its container does not parse ({e})"))?;
    if c.size != bytes.len() {
        return Err(format!("{} bytes, its container {}", bytes.len(), c.size));
    }
    let part = c.part(FourCC::DXIL).ok_or("a container without a DXIL part")?;
    let program = DxilProgram::parse(part.data).map_err(|e| format!("its DXIL part does not parse: {e}"))?;
    if program.kind != kind {
        return Err(format!("a {:?} program, named {stage}", program.kind));
    }
    if c.part(FourCC::RTS0).is_some() {
        return Err("it has a root signature of its own (RTS0); the host's is made from the translation".to_owned());
    }
    let bindings = bindings(&c)?;
    let digest = darner_shader::emit::container_digest(&bytes);
    let digest_set = bytes[4..20] != digest;
    if digest_set {
        bytes[4..20].copy_from_slice(&digest);
    }
    let file = File {
        path: path.to_owned(),
        bytes,
        digest_set,
        bindings,
        views: Vec::new(),
        heap: false,
        interface: None,
        wide: None,
        od: None,
        no_rays: None,
        rooted: None,
    };
    Ok(((hash, stage), file))
}

/// The resources a container binds by register (`PSV0`: the runtime
/// info's size and the info, the resource count, the record size, the
/// records, each starting type, space, lower and upper register, from
/// version 1 (24-byte records) then the resource kind and flags).
fn bindings(c: &Container) -> Result<Vec<Binding>, String> {
    let psv = c.part(FourCC::PSV0).ok_or("no PSV0 part: its bindings cannot be checked")?.data;
    let word = |at: usize| {
        psv.get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
            .ok_or_else(|| "a PSV0 part cut short".to_owned())
    };
    let info = word(0)? as usize;
    let count = word(4 + info)? as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    let stride = word(8 + info)? as usize;
    if stride < 16 {
        return Err(format!("PSV0 resource records of {stride} bytes"));
    }
    (0..count)
        .map(|i| {
            let at = 12 + info + i * stride;
            Ok(Binding {
                kind: word(at)?,
                space: word(at + 4)?,
                lower: word(at + 8)?,
                upper: word(at + 12)?,
                structure: stride >= 24 && word(at + 16)? == KIND_STRUCTURE,
            })
        })
        .collect()
}

/// Whether the host's root signature declares register `register` of
/// binding `b`'s kind for a stage translated as `host`
/// (`pipeline::host::HostPipeline::new`): user data as root constants at
/// `b0 space0`, root views at `b/t/u<root parameter> space1` (SRVs and UAVs
/// are raw views or, the layer's own, root descriptors), immediate samplers
/// at `s<n> space0`. A structure binds only at a host structure's slot
/// (`t<SLOT_RTAS + k>`), and nothing else does.
fn declared(host: &HostShader, b: &Binding, register: u32) -> bool {
    let root = |slots: &[u8]| b.space == ROOT_CBV_SPACE && u8::try_from(register).is_ok_and(|r| slots.contains(&r));
    match b.kind {
        2 => {
            (b.space == USER_DATA_SPACE && register == 0 && host.user_data_dwords() > 0) || root(&host.root_cbvs)
        }
        4 => root(&host.root_srvs) && u8::try_from(register).is_ok_and(is_rtas_slot) == b.structure,
        7 => root(&host.root_uavs),
        1 => b.space == SAMPLER_SPACE && (register as usize) < host.static_samplers.len(),
        _ => false,
    }
}

/// The first resource `file` binds that the host does not declare for a stage translated as `host`.
fn undeclared<'a>(file: &'a File, host: &HostShader) -> Option<&'a Binding> {
    file.bindings.iter().find(|b| {
        let unbounded = b.upper < b.lower || b.upper - b.lower >= 256;
        unbounded || (b.lower..=b.upper).any(|r| !declared(host, b, r))
    })
}

/// What the host declares for a stage translated as `host`, for the log.
fn interface(host: &HostShader) -> String {
    let slots = |s: &[u8]| s.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
    let user = host
        .user_data
        .iter()
        .map(|u| format!("{}:{}/{:?}/{}", u.index, u.slot, u.root, u.dword))
        .collect::<Vec<_>>()
        .join(" ");
    let (structures, raw): (Vec<u8>, Vec<u8>) = host.root_srvs.iter().partition(|&&s| is_rtas_slot(s));
    format!(
        "user data b0 space0 {} dwords [dword:root parameter/type/dword {user}]; root CBVs b space1 [{}]; raw SRVs t \
         space1 [{}]; structures t space1 [{}]; raw UAVs u space1 [{}]; immediate samplers s0..s{} space0",
        host.user_data_dwords(),
        slots(&host.root_cbvs),
        slots(&raw),
        slots(&structures),
        slots(&host.root_uavs),
        host.static_samplers.len() as i64 - 1,
    )
}

/// The declared structure views, for the log: `t<slot>=<root parameter>/<dword>`, and
/// `+positions` for one declared with them.
fn views_text(views: &[View]) -> String {
    if views.is_empty() {
        return "none declared".to_owned();
    }
    let positions = |v: &View| {
        if v.positions {
            format!("+positions(u{},u{})", crate::rt::SLOT_INSTANCES + v.k, crate::rt::SLOT_POOL)
        } else {
            String::new()
        }
    };
    views
        .iter()
        .map(|v| format!("t{}={}/{}{}", SLOT_RTAS + v.k, v.slot, v.dword, positions(v)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a container binds the positions' pool (`u<SLOT_POOL> space1`).
fn reads_positions(file: &File) -> bool {
    file.bindings.iter().any(|b| {
        b.kind == 7 && b.space == ROOT_CBV_SPACE && (b.lower..=b.upper).contains(&u32::from(crate::rt::SLOT_POOL))
    })
}

/// vkd3d-proton's hash of a shader (`vkd3d_shader_hash`, FNV-1 over the
/// bytes): the name of its dumps (`VKD3D_SHADER_DUMP_PATH`).
fn fnv1(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| h.wrapping_mul(0x0000_0100_0000_01b3) ^ u64::from(b))
}

/// `host` with the structure views `views` declared as the translation of a
/// substituted walk declares them (`emit::sites`): root SRV `SLOT_RTAS + k`,
/// and a user-data dword of kind `USER_RTAS + k` naming the view's table and
/// dword, at the first dword after the translation's last (so the root
/// constants, `user_data_dwords`, cover it). A view the translation already
/// declares must be declared at the same place; why not otherwise.
fn with_views(host: &HostShader, views: &[View]) -> Result<HostShader, String> {
    let mut with = host.clone();
    for v in views {
        let root = RootType::Other(USER_RTAS + u32::from(v.k));
        if let Some(u) = host.user_data.iter().find(|u| u.root == root) {
            if (u.slot, u.dword) != (v.slot, v.dword) {
                return Err(format!(
                    "it declares structure view {} at root parameter {} dword {}, the translation at root parameter {} \
                     dword {}",
                    v.k, v.slot, v.dword, u.slot, u.dword
                ));
            }
        } else {
            let index = with.user_data.iter().map(|u| u.index + 1).max().unwrap_or(0);
            with.user_data.push(UserData { index, slot: v.slot, root, dword: v.dword });
        }
        let slot = SLOT_RTAS + v.k;
        if !with.root_srvs.contains(&slot) {
            with.root_srvs.push(slot);
        }
        if v.positions {
            for slot in [crate::rt::SLOT_INSTANCES + v.k, crate::rt::SLOT_POOL, SLOT_RT_COUNTS] {
                if !with.root_uavs.contains(&slot) {
                    with.root_uavs.push(slot);
                }
            }
        }
    }
    Ok(with)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NvidiaShadowPolicy {
    UseO3,
    UseOd,
    SkipByOverride,
    SkipMissingOd,
}

/// Selects how `191ecaed66eea3b1` (the tiled shadow rasterizer, cascades) is loaded:
/// - Only NVIDIA Blackwell (`RTX 50xx`) on `616.00..621.00` triggers `ptxas` OOM
///   (#249/#230/#520/#750); it automatically selects the `-Od` sidecar (falling back to
///   `SkipMissingOd` if `nvidia-od/` is absent).
/// - Ada/Ampere/Turing (`#1201`) keep the `-O3` replacement so blocky shadows do not regress.
/// - `DARNER_NVIDIA_SHADOW_REPLACE` overrides: `1`/`o3`/`on`, `od`, or `0`/`off`/`skip`.
fn nvidia_shadow_policy(
    hash: &str,
    stage: &str,
    env_override: Option<&str>,
    driver_version: Option<u32>,
    is_blackwell: bool,
    has_od: bool,
) -> NvidiaShadowPolicy {
    if stage != "compute" || hash != "191ecaed66eea3b1" {
        return NvidiaShadowPolicy::UseO3;
    }
    match env_override.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "o3" | "on") => return NvidiaShadowPolicy::UseO3,
        Some("od") => {
            return if has_od {
                NvidiaShadowPolicy::UseOd
            } else {
                NvidiaShadowPolicy::UseO3
            };
        }
        Some("0" | "off" | "skip") => return NvidiaShadowPolicy::SkipByOverride,
        _ => {}
    }
    if is_blackwell && driver_version.is_some_and(|v| (61600..62100).contains(&v)) {
        return if has_od {
            NvidiaShadowPolicy::UseOd
        } else {
            NvidiaShadowPolicy::SkipMissingOd
        };
    }
    NvidiaShadowPolicy::UseO3
}

/// Reads NVIDIA driver/Blackwell metadata only if the host D3D12 device is
/// already initialized. Offline `darner translate` runs without a host device and
/// must not lazily initialize D3D12 here, because host creation mutates the
/// process-wide `HOST_MAX_WAVE` mid-run (#3238).
fn initialized_nvidia_shadow_info<T>(
    cell: &std::sync::OnceLock<Option<T>>,
    inspect: impl FnOnce(&T) -> (Option<u32>, bool),
) -> (Option<u32>, bool) {
    match crate::host::initialized(cell) {
        Some(host) => inspect(host),
        None => (None, false),
    }
}

/// Puts the replacement for program `hash` of `stage`, if the folder has a
/// usable one, in place of `host`'s code, with the structure views it
/// declares added to the interface. The file's path when it did.
pub fn apply(hash: &str, stage: &str, host: &mut HostShader) -> Option<&'static Path> {
    let base = entry(hash, stage)?;
    let o3_variant = pick_heap_variant(base);
    let od_variant = base.od.as_deref().and_then(pick_heap_variant);
    let env = std::env::var("DARNER_NVIDIA_SHADOW_REPLACE").ok();
    let file = if stage == "compute" && hash == "191ecaed66eea3b1" {
        let (ver, blackwell) = initialized_nvidia_shadow_info(crate::host::host_cell(), |h| {
            (h.nvidia_driver_version(), h.is_nvidia_blackwell())
        });
        match nvidia_shadow_policy(hash, stage, env.as_deref(), ver, blackwell, od_variant.is_some()) {
            NvidiaShadowPolicy::SkipByOverride => {
                tracing::warn!(hash, "shader replacement skipped by DARNER_NVIDIA_SHADOW_REPLACE override");
                return None;
            }
            NvidiaShadowPolicy::SkipMissingOd => {
                if let Some(version) = ver {
                    tracing::warn!(
                        hash,
                        driver = format_args!("{}.{:02}", version / 100, version % 100),
                        "shader replacement skipped on NVIDIA Blackwell 616-620 driver (nvidia-od sidecar missing; set DARNER_NVIDIA_SHADOW_REPLACE=1 to force)"
                    );
                } else {
                    tracing::warn!(hash, "shader replacement skipped (nvidia-od sidecar missing)");
                }
                return None;
            }
            NvidiaShadowPolicy::UseOd => {
                let driver = ver.map_or_else(|| "override".to_owned(), |v| format!("{}.{:02}", v / 100, v % 100));
                tracing::info!(
                    hash,
                    driver = %driver,
                    "shader replacement using -Od variant for 191ecaed66eea3b1 on NVIDIA Blackwell 616-620 driver to avoid compiler OOM (#249) while keeping shadow fixes (#1201/#1215)"
                );
                od_variant?
            }
            NvidiaShadowPolicy::UseO3 => {
                if env
                    .as_deref()
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("od"))
                    && od_variant.is_none()
                {
                    tracing::warn!(
                        hash,
                        stage,
                        "DARNER_NVIDIA_SHADOW_REPLACE=od requested, but nvidia-od variant is missing; falling back to default replacement"
                    );
                }
                o3_variant?
            }
        }
    } else {
        // (`takes` has asked for a translation with root constant buffers)
        match rooted_file(base, host) {
            Ok(rooted) => rooted,
            Err(_) => o3_variant?,
        }
    };
    let with = match with_views(host, &file.views) {
        Ok(with) => with,
        Err(why) => {
            REFUSED.fetch_add(1, Relaxed);
            tracing::warn!(
                hash,
                stage,
                file = %file.path.display(),
                "shader replacement refused: {why}; the translation is used"
            );
            return None;
        }
    };
    if let Some(b) = undeclared(file, &with) {
        REFUSED.fetch_add(1, Relaxed);
        tracing::warn!(
            hash,
            stage,
            file = %file.path.display(),
            "shader replacement refused: it binds {b}, which the host does not declare for this program (it \
             declares: {}); the translation is used",
            interface(&with)
        );
        return None;
    }
    *host = with;
    host.dxil = file.bytes.clone();
    // The hand-written final composite reads the F1 screen effects left out in
    // its otherwise unused user-data dword 10 (`USER_POSTFX_STRIPS`), as bits
    // of the same switches the translated composites get patched for.
    if stage == "pixel" && hash == "7c649c422f6208e4" {
        let flags = UserData { index: 10, slot: 0, root: RootType::Other(USER_POSTFX_STRIPS), dword: 0 };
        if let Some(u) = host.user_data.iter_mut().find(|u| u.index == 10) {
            *u = flags;
        } else {
            host.user_data.push(flags);
        }
    }
    // The replacement's own code says how it reads its views: no place is
    // shown an unsigned twin for it (`crate::halves`).
    host.half_views.clear();
    host.half_accesses = 0;
    // And it takes every entry of its tables as a view's slot alone: none
    // is named by its bytes' place for it
    // (`darner_shader::emit::BYTES_IN_HEAP`).
    host.slot_views = host
        .user_data
        .iter()
        .filter(|u| u.root == RootType::Table)
        .map(|u| u.slot)
        // (a table read only through root constant buffers has no user data)
        .chain(host.rooted.iter().map(|r| r.0))
        .map(|slot| (slot, darner_shader::emit::EVERY_ENTRY))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    // (nor are the translation's meetings its)
    host.lds_meetings = [0; 2];
    REPLACED.fetch_add(1, Relaxed);
    if file.heap {
        let mut heap = HEAP.lock().unwrap_or_else(|e| e.into_inner());
        let hash = ReplacementHash::parse(hash).expect("entry validated the replacement hash");
        if !heap.contains(&hash) {
            heap.push(hash);
        }
    }
    tracing::info!(
        hash,
        stage,
        file = %file.path.display(),
        size = file.bytes.len(),
        blake3 = %&blake3::hash(&file.bytes).to_hex()[..16],
        vkd3d_hash = format_args!("{:016x}", fnv1(&file.bytes)),
        digest = if file.digest_set { "set (the file's did not match)" } else { "kept" },
        structure_views = %views_text(&file.views),
        heap_structures = file.heap,
        root_constant_buffers = %roots_text(&host.rooted),
        positions = if reads_positions(file) { "read" } else { "not read" },
        interface = %interface(host),
        "shader replaced"
    );
    Some(&file.path)
}

/// Program `hash` of `stage` does not translate: said if the folder has a
/// replacement for it, which then is not used.
pub fn untranslated(hash: &str, stage: &str) {
    let Some(file) = file(hash, stage) else {
        return;
    };
    if file.interface.is_some() {
        // Its interface from the layout was refused: said there.
        return;
    }
    UNTRANSLATED.fetch_add(1, Relaxed);
    tracing::warn!(
        hash,
        stage,
        file = %file.path.display(),
        "shader replacement not used: the program does not translate, and its binding interface comes from the \
         translation"
    );
}

/// For program `hash` of `stage`, which does not translate, the interface
/// its replacement's `.interface` file asks for, if the folder has both: what
/// [`apply`] then puts the replacement in. Made from the console layout
/// `native`, as the translation binds the same parameters:
/// - user data for each `Constants` and `Table` parameter: dword `d` of the
///   parameter at index `user_data + d` (a parameter's ranges share it);
/// - the table lists `t<SLOT_TABLES>` when a table holds views;
/// - root descriptors (`Descriptor` parameters) as root views `b`, `t` or
///   `u<root parameter> space1` by the kind the used-resource list gives (a
///   root UAV gets no bias dword: the replacement reads it from its start);
/// - what the file adds ([`Interface`]).
///
/// A program with a spilled user-data table is refused (its parameters'
/// dwords are not where the layout says), as is a layout parameter of another
/// kind.
pub fn without_translation(hash: &str, stage: &str, native: &NativeProgram) -> Option<HostShader> {
    let file = file(hash, stage)?;
    let f = file.interface.as_ref()?;
    let refuse = |why: String| {
        REFUSED.fetch_add(1, Relaxed);
        tracing::warn!(hash, stage, file = %file.path.display(), "shader replacement refused: {why}");
        None
    };
    if darner_shader::spill::is_spilled(native) {
        return refuse("the program does not translate and has a spilled user-data table".to_owned());
    }
    let mut host = HostShader {
        stage: native.stage,
        dxil: Vec::new(),
        user_data: Vec::new(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        root_srvs: Vec::new(),
        root_uavs: Vec::new(),
        root_indexed_views: Vec::new(),
        half_views: Vec::new(),
        half_accesses: 0,
        lds_meetings: [0; 2],
        constant_reads: Vec::new(),
        slot_views: Vec::new(), rooted: Vec::new(), tables: Default::default(),
    };
    for p in &native.layout {
        match p.root {
            RootType::Constants | RootType::Table => {
                for dword in 0..p.sgprs.max(1) {
                    let index = u32::from(p.user_data) + dword;
                    if !host.user_data.iter().any(|u| u.index == index) {
                        host.user_data.push(UserData { index, slot: p.slot, root: p.root, dword });
                    }
                }
            }
            RootType::Descriptor => {
                let kinds: Vec<ResourceType> =
                    native.used.iter().filter(|u| u.slot == p.slot && u.root == p.root).map(|u| u.kind).collect();
                let list = match kinds.first() {
                    Some(ResourceType::Cbv) => &mut host.root_cbvs,
                    Some(ResourceType::Srv) => &mut host.root_srvs,
                    Some(ResourceType::Uav) => &mut host.root_uavs,
                    _ => return refuse(format!("root descriptor parameter {} is read as {kinds:?}", p.slot)),
                };
                if !list.contains(&p.slot) {
                    list.push(p.slot);
                }
            }
            RootType::ImmediateSampler | RootType::ResourceHeap | RootType::SamplerHeap => {}
            RootType::Other(n) => return refuse(format!("a layout parameter of kind {n}")),
        }
    }
    let views_in_tables =
        native.used.iter().any(|u| u.root == RootType::Table && !matches!(u.kind, ResourceType::Sampler));
    if views_in_tables {
        host.root_srvs.push(SLOT_TABLES);
    }
    if f.strides {
        host.root_srvs.push(SLOT_STRIDES);
    }
    // The bytes each raw buffer view of the heap begins early by, as the
    // translation binds them for a program that reads views from tables or
    // the heap.
    if views_in_tables || f.strides {
        host.root_srvs.push(SLOT_SHIFTS);
    }
    if let Some(index) = f.group_base {
        if host.user_data.iter().any(|u| u.index == index) {
            return refuse(format!("user-data dword {index} is the layout's and the group base's"));
        }
        host.user_data.push(UserData { index, slot: 0, root: RootType::Other(USER_GROUP_BASE), dword: 0 });
    }
    for &(words, compare) in &f.samplers {
        let mut s = StaticSampler::from_words(words);
        if compare {
            s.filter |= 0x80;
        }
        host.samplers.push(words);
        host.static_samplers.push(s);
    }
    host.user_data.sort_by_key(|u| u.index);
    WITHOUT.fetch_add(1, Relaxed);
    tracing::debug!(
        hash,
        stage,
        file = %file.path.display(),
        interface = %interface(&host),
        "shader replacement: the program does not translate, the replacement's interface is made from the console \
         layout and its .interface file"
    );
    Some(host)
}

/// Whether the replacement in use for program `hash` picks structures from
/// the view heap (its `.views` file's `heap` line).
pub fn heap_structures(hash: &str) -> bool {
    ReplacementHash::parse(hash).is_some_and(|hash| {
        HEAP.lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&hash)
    })
}

/// Programs replaced, files refused and files for programs that do not
/// translate (and have no interface of their own), since the start.
pub fn counts() -> [u64; 3] {
    [REPLACED.load(Relaxed), REFUSED.load(Relaxed), UNTRANSLATED.load(Relaxed)]
}

/// The diagnostics report's line.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    let [replaced, refused, untranslated] = counts();
    let without_translation = WITHOUT.load(Relaxed);
    tracing::debug!(
        replaced,
        without_translation,
        refused,
        untranslated,
        "shader replacements since the start: programs replaced, of which without a translation (an interface \
         from the layout), files refused (when the folder was read or at the program's first use), files for \
         programs that do not translate"
    );
}

#[cfg(test)]
mod tests {
    use super::{NvidiaShadowPolicy, nvidia_shadow_policy};

    #[test]
    fn replacement_folder_is_looked_for_beside_the_exe_then_in_both_build_tree_layouts() {
        use std::path::Path;
        let repo = Path::new("repo");
        let target = repo.join("target");
        // `cargo build --release -p darner`: target\release\darner.exe, and build.rs
        // writes target\shader-replace, one level up.
        let plain = target.join("release");
        assert_eq!(
            super::candidates(&plain),
            vec![plain.join("shader-replace"), target.join("shader-replace")]
        );
        // A release exe in a player's folder: only beside it, never a `shader-replace`
        // further up the drive.
        let game = Path::new("drive").join("games").join("title");
        assert_eq!(super::candidates(&game), vec![game.join("shader-replace")]);
        // `--target x86_64-pc-windows-msvc`: target\<target>\release\darner.exe,
        // two levels up, as before, and not target\<target>\shader-replace,
        // which the build never writes.
        let explicit = target.join("x86_64-pc-windows-msvc").join("release");
        assert_eq!(super::candidates(&explicit), vec![explicit.join("shader-replace"), target.join("shader-replace")]);
    }

    #[test]
    fn a_stale_target_triple_shader_replace_does_not_win_over_the_build_output() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let repo = std::env::temp_dir().join(format!("darner-shader-replace-order-{}-{unique}", std::process::id()));
        let triple = repo.join("target").join("x86_64-pc-windows-msvc");
        let built = repo.join("target").join("shader-replace");
        std::fs::create_dir_all(triple.join("shader-replace")).unwrap();
        std::fs::create_dir_all(triple.join("release")).unwrap();
        std::fs::create_dir_all(&built).unwrap();
        let found = super::first_folder(&super::candidates(&triple.join("release")));
        std::fs::remove_dir_all(&repo).unwrap();
        assert_eq!(found, Some(built));
    }

    #[test]
    fn the_sets_that_lose_or_are_never_searched_are_named_and_the_taken_one_is_not() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("darner-shader-replace-others-{}-{unique}", std::process::id()));
        let repo = root.join("repo");
        let package_bin = root.join("Darner").join("bin");
        let packaged = package_bin.join("shader-replace");
        let sibling = root.join("Darner").join("shader-replace");
        let built = repo.join("target").join("shader-replace");
        std::fs::create_dir_all(&packaged).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::create_dir_all(&built).unwrap();
        std::fs::write(repo.join("Cargo.toml"), "[workspace]\n").unwrap();
        let looked = vec![packaged.clone(), sibling.clone()];
        // Started from the checkout: its build output is named although the
        // search path never reached it, and the candidates after `taken` too.
        let from_checkout = super::other_sets(&packaged, &looked, Some(&repo));
        // Started from a package: nothing of the checkout is named.
        let from_package = super::other_sets(&packaged, &looked, Some(&package_bin));
        // A build output that is already a candidate is not named twice.
        let candidate_copy = super::other_sets(&packaged, &looked, Some(&repo));
        let deduplicated = super::other_sets(&built, &[packaged.clone(), built.clone()], Some(&repo));
        // Every set is the taken one: nothing to say.
        let alone = super::other_sets(&packaged, std::slice::from_ref(&packaged), None);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(from_checkout, vec![sibling.clone(), built.clone()]);
        assert_eq!(from_package, vec![sibling.clone()]);
        assert_eq!(candidate_copy, from_checkout);
        assert_eq!(deduplicated, vec![packaged]);
        assert!(alone.is_empty());
    }

    #[test]
    fn no_set_that_exists_is_reported_as_none() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("darner-shader-replace-none-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let looked = vec![root.join("bin").join("shader-replace"), root.join("target").join("shader-replace")];
        let taken = super::first_folder(&looked);
        let others = super::other_sets(&root, &looked, Some(&root));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(taken, None);
        assert!(others.is_empty());
    }

    #[test]
    fn replacement_hash_uses_inline_u64_and_preserves_filename_format() {
        assert_eq!(
            std::mem::size_of::<super::ReplacementHash>(),
            std::mem::size_of::<u64>()
        );
        let hash = super::ReplacementHash::parse("191ecaed66eea3b1").unwrap();
        assert_eq!(hash.0, 0x191ecaed66eea3b1);

        assert!(super::ReplacementHash::parse("191ECAED66EEA3B1").is_none());
        assert!(super::ReplacementHash::parse("191ecaed66eea3").is_none());
        assert!(super::ReplacementHash::parse("191ecaed66eea3bZ").is_none());
        let (parsed, stage, _) = super::key("191ecaed66eea3b1.compute.dxil", ".dxil").unwrap();
        assert_eq!(super::ReplacementHash::parse(&parsed), Some(hash));
        assert_eq!(stage, "compute");
        assert!(super::key("191ECAED66EEA3B1.compute.dxil", ".dxil").is_none());
    }

    #[test]
    fn nvidia_shadow_policy_scopes_oom_workaround_to_blackwell_and_selects_od() {
        const H: &str = "191ecaed66eea3b1";
        assert_eq!(nvidia_shadow_policy(H, "compute", None, Some(61742), false, true), NvidiaShadowPolicy::UseO3);
        assert_eq!(nvidia_shadow_policy(H, "compute", None, Some(61692), false, false), NvidiaShadowPolicy::UseO3);

        for drv in [61656, 61664, 61692, 61714] {
            assert_eq!(nvidia_shadow_policy(H, "compute", None, Some(drv), true, true), NvidiaShadowPolicy::UseOd);
            assert_eq!(
                nvidia_shadow_policy(H, "compute", None, Some(drv), true, false),
                NvidiaShadowPolicy::SkipMissingOd
            );
        }

        assert_eq!(nvidia_shadow_policy(H, "compute", None, Some(62147), true, true), NvidiaShadowPolicy::UseO3);
        assert_eq!(nvidia_shadow_policy(H, "compute", None, None, true, true), NvidiaShadowPolicy::UseO3);

        assert_eq!(nvidia_shadow_policy(H, "compute", Some("1"), Some(61664), true, true), NvidiaShadowPolicy::UseO3);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("o3"), Some(61664), true, true), NvidiaShadowPolicy::UseO3);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("od"), Some(61742), false, true), NvidiaShadowPolicy::UseOd);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("od"), Some(61742), false, false), NvidiaShadowPolicy::UseO3);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("0"), Some(61742), false, true), NvidiaShadowPolicy::SkipByOverride);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("off"), Some(62147), true, true), NvidiaShadowPolicy::SkipByOverride);
        assert_eq!(nvidia_shadow_policy(H, "compute", Some("0"), Some(62147), true, true), NvidiaShadowPolicy::SkipByOverride);
        assert_eq!(nvidia_shadow_policy("07c93bfb77fecebb", "compute", Some("0"), Some(61664), true, true), NvidiaShadowPolicy::UseO3);
    }

    #[test]
    fn nvidia_shadow_info_skips_uninitialized_host_without_creating_device() {
        use std::sync::OnceLock;
        const H: &str = "191ecaed66eea3b1";

        let uninitialized: OnceLock<Option<(Option<u32>, bool)>> = OnceLock::new();
        let mut called = false;
        let (ver, blackwell) = super::initialized_nvidia_shadow_info(&uninitialized, |&(v, b)| {
            called = true;
            (v, b)
        });
        assert!(!called);
        assert!(uninitialized.get().is_none());
        assert_eq!((ver, blackwell), (None, false));
        assert_eq!(
            nvidia_shadow_policy(H, "compute", None, ver, blackwell, true),
            NvidiaShadowPolicy::UseO3
        );
        assert_eq!(
            nvidia_shadow_policy(H, "compute", Some("od"), ver, blackwell, true),
            NvidiaShadowPolicy::UseOd
        );

        let initialized: OnceLock<Option<(Option<u32>, bool)>> = OnceLock::new();
        let _ = initialized.set(Some((Some(61714), true)));
        let (ver, blackwell) = super::initialized_nvidia_shadow_info(&initialized, |&(v, b)| (v, b));
        assert_eq!((ver, blackwell), (Some(61714), true));
        assert_eq!(
            nvidia_shadow_policy(H, "compute", None, ver, blackwell, true),
            NvidiaShadowPolicy::UseOd
        );
    }
}

#[cfg(test)]
mod env_tests {
    use super::{named_folder, off_value};
    use std::ffi::OsStr;
    use std::path::PathBuf;

    #[test]
    fn the_off_values_are_read_whatever_their_case_and_spaces() {
        for v in ["0", "off", "none", "OFF", "Off", " None ", "0 "] {
            assert!(off_value(v), "{v:?} turns the replacements off");
        }
        for v in ["1", r"D:\shaders", "offline"] {
            assert!(!off_value(v), "{v:?} is not an off value");
        }
    }

    #[test]
    fn a_named_folder_is_taken_without_the_spaces_around_it() {
        // `set DARNER_SHADER_REPLACE=D:\x && darner ...` in cmd keeps the space
        // before `&&`; Windows names never end in a space.
        assert_eq!(named_folder(OsStr::new(r"D:\darner\shader-replace ")), Some(PathBuf::from(r"D:\darner\shader-replace")));
        assert_eq!(named_folder(OsStr::new(r"D:\darner\shader-replace")), Some(PathBuf::from(r"D:\darner\shader-replace")));
        // Only spaces: as if unset, the default folders are looked for.
        assert_eq!(named_folder(OsStr::new("  ")), None);
    }
}

/// The variants written for the translator's root constant buffers (`rooted/`).
#[cfg(test)]
mod rooted_tests {
    use super::{Binding, File, Rooted, View, bindings, for_host, load, read, read_rooted, roots_text, rooted_file};
    use darner_shader::emit::{HostShader, ROOT_CBV_SPACE, ROOTED_CBV, SLOT_TABLES, WHOLE_LIST};
    use darner_shader::{Container, HwStage};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn sources() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace")
    }

    /// The programs with such a variant, as `<hash>.<stage>`, by their `.rooted` files.
    fn programs() -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(sources())
            .expect("the replacement shaders")
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".rooted").map(str::to_owned))
            .collect();
        names.sort();
        assert!(!names.is_empty());
        names
    }

    /// A folder of this test's own, removed with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let dir = std::env::temp_dir().join(format!("darner-rooted-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The compiler `apps/darner/build.rs` takes: the one `DXC` names, else the newest of the
    /// Windows Kits; none on a machine without either, where nothing compiled is checked.
    fn dxc() -> Option<PathBuf> {
        let named = std::env::var_os("DXC").map(PathBuf::from).filter(|p| p.is_file());
        named.or_else(|| {
            let kits = std::fs::read_dir(r"C:\Program Files (x86)\Windows Kits\10\bin").ok()?;
            let mut found: Vec<PathBuf> =
                kits.flatten().map(|v| v.path().join("x64").join("dxc.exe")).filter(|p| p.is_file()).collect();
            found.sort();
            found.pop()
        })
    }

    /// Compiles source `from` to `to` as the build does (compute programs).
    fn compile(dxc: &Path, from: &Path, to: &Path, heap: u32) {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        let out = Command::new(dxc)
            .args(["-nologo", "-T", "cs_6_6", "-E", "main", "-HV", "2021", "-O3", "-Qstrip_reflect", "-Qstrip_debug"])
            .arg(format!("-DDARNER_VIEW_HEAP_SIZE={heap}u"))
            .arg(from)
            .arg("-Fo")
            .arg(to)
            .output()
            .expect("dxc starts");
        assert!(out.status.success(), "{}:\n{}", from.display(), String::from_utf8_lossy(&out.stderr));
    }

    /// A folder as the build lays it out, with the programs that have such a variant.
    fn built(name: &str, dxc: &Path) -> Folder {
        let dir = Folder::new(name);
        for program in programs() {
            for (sub, heap) in [("", 1_000_000), ("heap-2097152", 2_097_152)] {
                let file = format!("{program}.dxil");
                compile(dxc, &sources().join(format!("{program}.hlsl")), &dir.0.join(sub).join(&file), heap);
                let rooted = dir.0.join("rooted");
                compile(dxc, &sources().join(format!("{program}.rooted.hlsl")), &rooted.join(sub).join(&file), heap);
            }
            let sidecar = format!("{program}.rooted");
            std::fs::copy(sources().join(&sidecar), dir.0.join("rooted").join(&sidecar)).unwrap();
        }
        dir
    }

    fn host(rooted: &[(u8, u32)]) -> HostShader {
        HostShader {
            stage: HwStage::Cs,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: (0..rooted.len() as u8).map(|k| ROOTED_CBV + k).collect(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            rooted: rooted.to_vec(),
            tables: Default::default(),
        }
    }

    fn file(name: &str, bindings: Vec<Binding>) -> File {
        File {
            path: name.into(),
            bytes: Vec::new(),
            digest_set: false,
            bindings,
            views: Vec::new(),
            heap: false,
            interface: None,
            wide: None,
            od: None,
            no_rays: None,
            rooted: None,
        }
    }

    #[test]
    fn a_sidecar_names_the_buffers_in_their_order() {
        let dir = Folder::new("sidecar");
        let path = dir.0.join("x.rooted");
        let of = |text: &str| {
            std::fs::write(&path, text).unwrap();
            read_rooted(&path)
        };
        assert_eq!(of("# what\n128 1 18\n\n129 0 list # its list\n"), Ok(vec![(1, 18), (0, WHOLE_LIST)]));
        for bad in [
            "",
            "# nothing\n",
            "129 1 18\n",
            "128 1 18\n130 0 list\n",
            "128 1\n",
            "128 1 18 2\n",
            "128 256 18\n",
            "128 1 all\n",
            "128 1 4294967295\n",
        ] {
            assert!(of(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_variant_is_used_only_with_the_buffers_it_was_written_for() {
        let binding = |kind, register| Binding { kind, space: ROOT_CBV_SPACE, lower: register, upper: register, structure: false };
        let roots = vec![(1, 18), (0, 123), (0, WHOLE_LIST)];
        let mut base = file("plain", Vec::new());
        assert!(rooted_file(&base, &host(&roots)).is_err(), "no variant");
        let variant = file("rooted", vec![binding(2, 128), binding(2, 130)]);
        base.rooted = Some(Box::new(Rooted { file: variant, roots: roots.clone() }));
        assert_eq!(rooted_file(&base, &host(&roots)).unwrap().path, Path::new("rooted"));
        // Another order, one fewer, one more, another entry, none: the plain one.
        for other in [
            vec![(0, 123), (1, 18), (0, WHOLE_LIST)],
            vec![(1, 18), (0, 123)],
            vec![(1, 18), (0, 123), (0, WHOLE_LIST), (1, WHOLE_LIST)],
            vec![(1, 19), (0, 123), (0, WHOLE_LIST)],
            Vec::new(),
        ] {
            assert!(rooted_file(&base, &host(&other)).is_err(), "{}", roots_text(&other));
        }
        // The buffers, but not all it binds: a list read from memory the host does not declare,
        // a buffer the translation does not read.
        let rooted = base.rooted.as_mut().unwrap();
        rooted.file.bindings.push(binding(4, u32::from(SLOT_TABLES)));
        assert!(rooted_file(&base, &host(&roots)).is_err());
        base.rooted.as_mut().unwrap().file.bindings.pop();
        let mut unread = host(&roots);
        unread.root_cbvs.retain(|&r| r != 130);
        assert!(rooted_file(&base, &unread).is_err());
    }

    /// A variant is its plain source with other bindings: from the immediate samplers on, the
    /// two are the same but for what read the lists from memory and nothing calls.
    #[test]
    fn a_variant_differs_from_the_plain_source_in_its_bindings_alone() {
        for program in programs() {
            let text = |name: String| std::fs::read_to_string(sources().join(name)).unwrap().replace('\r', "");
            let code = |text: &str| -> Vec<String> {
                let at = text.find("SamplerState s0").expect("the immediate samplers");
                let mut lines: Vec<String> = text[at..].lines().map(str::to_owned).collect();
                if let Some(at) = lines.iter().position(|l| l.starts_with("uint table_word_at(")) {
                    lines.drain(at..at + 5);
                }
                lines.retain(|l| !l.contains("const uint t1Base"));
                lines
            };
            let plain = text(format!("{program}.hlsl"));
            assert!(!code(&plain).iter().any(|l| l.contains("table_word_at") || l.contains("t1Base")), "{program}");
            assert_eq!(code(&plain), code(&text(format!("{program}.rooted.hlsl"))), "{program}");
        }
    }

    #[test]
    fn a_compiled_variant_binds_the_buffers_its_sidecar_names() {
        let Some(dxc) = dxc() else { return };
        let dir = built("registers", &dxc);
        for program in programs() {
            let roots = read_rooted(&sources().join(format!("{program}.rooted"))).unwrap();
            for sub in ["rooted", "rooted/heap-2097152"] {
                let ((..), file) = load(&dir.0.join(sub).join(format!("{program}.dxil"))).unwrap();
                let mut cbvs: Vec<u32> = file
                    .bindings
                    .iter()
                    .filter(|b| b.space == ROOT_CBV_SPACE)
                    .map(|b| {
                        assert_eq!((b.kind, b.lower), (2, b.upper), "{program}: {b}");
                        b.lower
                    })
                    .collect();
                cbvs.sort_unstable();
                let named: Vec<u32> = (0..roots.len() as u32).map(|k| u32::from(ROOTED_CBV) + k).collect();
                assert_eq!(cbvs, named, "{program} ({sub})");
            }
        }
    }

    /// Without ray queries a program that traces runs its build whose rays all miss, or has no
    /// replacement; one that does not trace keeps its own.
    #[test]
    fn a_host_without_ray_queries_gets_the_builds_whose_rays_miss() {
        let plain = file("plain", Vec::new());
        assert_eq!(for_host(&plain, false).unwrap().path, Path::new("plain"));
        let mut traces = file("traces", Vec::new());
        traces.views.push(View { k: 0, slot: 1, dword: 8, positions: false });
        assert_eq!(for_host(&traces, true).unwrap().path, Path::new("traces"));
        assert!(for_host(&traces, false).is_none());
        traces.no_rays = Some(Box::new(file("misses", Vec::new())));
        assert_eq!(for_host(&traces, false).unwrap().path, Path::new("misses"));
        assert_eq!(for_host(&traces, true).unwrap().path, Path::new("traces"));
    }

    #[test]
    fn a_change_of_any_variant_changes_what_identifies_the_code() {
        let of = |f: &File| {
            let mut h = blake3::Hasher::new();
            f.hash_into(&mut h);
            h.finalize()
        };
        let mut f = file("a", Vec::new());
        let plain = of(&f);
        assert_eq!(plain, of(&file("elsewhere", Vec::new())), "not where it lies");
        f.wide = Some(Box::new(file("wide", Vec::new())));
        let wide = of(&f);
        assert_ne!(plain, wide);
        f.wide.as_mut().unwrap().bytes.push(1);
        assert_ne!(wide, of(&f));
    }

    /// Every program that traces says so in a `.views` file: the build then makes it once more
    /// without rays, and a host without ray queries does not get the plain one.
    #[test]
    fn every_source_that_traces_has_a_views_file() {
        let mut traced = 0;
        for entry in std::fs::read_dir(sources()).unwrap().flatten() {
            let name = entry.file_name().into_string().unwrap();
            let Some(program) = name.strip_suffix(".hlsl") else { continue };
            let text = std::fs::read_to_string(entry.path()).unwrap();
            if text.contains("RayQuery<") || text.contains("#include \"trace_shadow_rays.hlsli\"") {
                let program = program.strip_suffix(".rooted").unwrap_or(program);
                assert!(sources().join(format!("{program}.views")).is_file(), "{program}");
                traced += 1;
            }
        }
        assert!(traced >= 64, "{traced}");
    }

    #[test]
    fn a_folder_attaches_its_variants_and_keeps_the_plain_one_without_a_sidecar() {
        let Some(dxc) = dxc() else { return };
        let dir = built("folder", &dxc);
        let files = read(&dir.0).unwrap();
        assert_eq!(files.len(), programs().len());
        assert!(files.values().all(|f| f.wide.is_some() && f.rooted.as_ref().is_some_and(|r| r.file.wide.is_some())));
        // A sidecar that does not read, and one taken away: the plain ones alone.
        for (k, program) in programs().iter().enumerate() {
            let sidecar = dir.0.join("rooted").join(format!("{program}.rooted"));
            if k == 0 { std::fs::write(sidecar, "128 1\n").unwrap() } else { std::fs::remove_file(sidecar).unwrap() }
        }
        let files = read(&dir.0).unwrap();
        assert!(files.len() == programs().len() && files.values().all(|f| f.wide.is_some() && f.rooted.is_none()));
    }

    /// `DARNER_ROOTED_SAVED=<folder>` (a run's `DARNER_SHADER_SAVE`, with the programs as the
    /// title gave them): each sidecar is what the translator chooses for its program on an
    /// NVIDIA card, and the compiled variant binds nothing else than that translation. Run it
    /// alone: it sets the host's kind for the whole process.
    #[test]
    fn saved_programs_are_translated_with_the_buffers_their_sidecars_name() {
        let Some(saved) = std::env::var_os("DARNER_ROOTED_SAVED").map(PathBuf::from) else { return };
        darner_shader::emit::set_host_max_wave(32);
        darner_shader::emit::set_host_nvidia(true);
        let dir = built("saved", &dxc().expect("dxc"));
        let files = read(&dir.0).unwrap();
        let mut wrong = Vec::new();
        for program in programs() {
            let bytes = std::fs::read(saved.join(format!("{program}.cdxil"))).unwrap();
            assert_eq!(blake3::hash(&bytes).to_hex()[..16], program[..16]);
            assert!(bindings(&Container::parse(&bytes).unwrap()).is_ok());
            let host = darner_shader::emit::with_rooted(true, || darner_shader::emit::translate(&bytes)).unwrap();
            eprintln!("{program}: {} | {}", roots_text(&host.rooted), super::interface(&host));
            let (hash, _) = program.split_once('.').unwrap();
            if let Err(why) = rooted_file(&files[&(hash.to_owned(), "compute")], &host) {
                wrong.push(format!("{program}: {why}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
