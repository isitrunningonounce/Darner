//! Makes `render.pack` from the player's own game files: every program of the game as a PC program (docs/MAKING_THE_PACK.md).
//!
//! The game's programs go through Darner's converter (`darner-shader`); for those it has a better one for, our own is taken ([`ours`]). A
//! program that cannot be made is told with its reason and left out, and the others go on.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{Read as _, Seek, SeekFrom, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use darner_shader::emit::handed::{self, Value};
use darner_shader::emit::{self, HostShader};
use darner_shader::{Container, FourCC, HwStage, NativeProgram};

pub mod bindings;
mod ours;

const TAG: &[u8; 8] = b"HUSTLER2";
const HEAD: u64 = 16;
const ENTRY: u64 = 56;
/// The renderer's slot of nothing behind the game's own views (`render/views.rs`, `NULL`); the arena's view is the next one.
const NULL_VIEW: u32 = 606_782;
/// The last slot of its heap.
const LAST_VIEW: u32 = 999_999;
/// Some of the game's programs nest deep.
const STACK: usize = 64 << 20;
/// Programs the list at the front of the pack has room for. (The game has some 28,000.)
const ROOM: u64 = 1 << 16;

/// The kind of card the programs are for: a pack for one kind is not right for another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub nvidia: bool,
    pub amd: bool,
    /// The most lanes of a wave.
    pub lanes: u32,
}

impl std::fmt::Display for Card {
    /// One word, for the name of a file: `nvidia-32`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let maker = if self.nvidia { "nvidia" } else if self.amd { "amd" } else { "other" };
        write!(f, "{maker}-{}", self.lanes)
    }
}

impl std::str::FromStr for Card {
    type Err = ();

    fn from_str(word: &str) -> Result<Self, ()> {
        let (maker, lanes) = word.split_once('-').ok_or(())?;
        let lanes = lanes.parse().map_err(|_| ())?;
        matches!(maker, "nvidia" | "amd" | "other").then_some(Self { nvidia: maker == "nvidia", amd: maker == "amd", lanes }).ok_or(())
    }
}

/// The renderer's number of a stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Stage {
    Quad = 0,
    Vertex = 1,
    Pixel = 2,
    Compute = 3,
    Mesh = 4,
}

/// A program for the pack.
pub struct Made {
    pub hash: u64,
    pub stage: Stage,
    pub bindings: Vec<u8>,
    pub code: Vec<u8>,
    /// It is one we wrote.
    pub ours: bool,
    /// Its form: [`USUAL`] or [`JOINED`].
    pub form: u8,
}

pub const USUAL: u8 = 0;
/// Half of a pair that hands on only what is read: a pixel program under its hash, or a mesh program under a key ([`numbered`]). What it binds
/// stands with the usual form.
pub const JOINED: u8 = 2;

/// One that could not be made. `stage` is not known of what is no program at all.
#[derive(Clone, Debug)]
pub struct Missing {
    pub hash: u64,
    pub stage: Option<Stage>,
    pub why: String,
}

#[derive(Default, Debug)]
pub struct Went {
    /// How many of each stage, by its number, and how many of all are ours.
    pub made: [usize; 5],
    pub ours: usize,
    /// Joined forms, of mesh and of pixel programs.
    pub joined: usize,
    /// Of all, those a start before this one had made.
    pub kept: usize,
    pub missing: Vec<Missing>,
}

/// Every different container in the files of the game in folder `game`, with its [`hash`], in one order whichever thread was first.
pub fn of_game(game: &Path, threads: usize) -> std::io::Result<Vec<(u64, Vec<u8>)>> {
    of_game_where(game, threads, |_| true)
}

/// Those of [`of_game`] whose programs have a raw form ([`has_raw`]).
pub fn of_game_raw(game: &Path, threads: usize) -> std::io::Result<Vec<(u64, Vec<u8>)>> {
    of_game_where(game, threads, has_raw)
}

fn of_game_where(game: &Path, threads: usize, wanted: impl Fn(u64) -> bool + Sync) -> std::io::Result<Vec<(u64, Vec<u8>)>> {
    let all = Mutex::new(Vec::new());
    darner_archive::each(&darner_archive::files(game)?, threads, |s| {
        if !wanted(s.hash) {
            return;
        }
        let one = (s.hash, s.container.to_vec());
        all.lock().unwrap_or_else(|e| e.into_inner()).push(one);
    })?;
    let mut all = all.into_inner().unwrap_or_else(|e| e.into_inner());
    all.sort_unstable_by_key(|c| c.0);
    Ok(all)
}

/// What a program is called: as the renderer does (`render/created.rs`).
pub fn hash(container: &[u8]) -> u64 {
    u64::from_be_bytes(*blake3::hash(container).as_bytes().first_chunk().expect("thirty-two are more"))
}

/// Says for which card programs are made from now on, in the whole process, and how the renderer lays out its heap.
pub fn set_card(card: Card) {
    emit::set_view_heap_limit(LAST_VIEW);
    emit::set_view_title_limit(NULL_VIEW);
    emit::set_no_root_lists();
    emit::set_host_nvidia(card.nvidia);
    emit::set_host_amd(card.amd);
    emit::set_host_max_wave(card.lanes);
    // (Compared with a ready pack's on this kind of card alone.)
    emit::set_lean(card.nvidia);
    // (The renderer starts on no card without them.)
    emit::set_host_ray_queries(true);
}

fn native(container: &[u8]) -> Result<NativeProgram, String> {
    let c = Container::parse(container).map_err(|e| e.to_string())?;
    let part = c.part(FourCC::DXIL).ok_or("no program in it")?;
    let all = darner_shader::native_programs(part.data).map_err(|e| e.to_string())?;
    all.into_iter().find(|p| matches!(p.stage, HwStage::Vs | HwStage::Ps | HwStage::Cs | HwStage::Ms)).ok_or_else(|| "no program of a stage the renderer has".to_owned())
}

/// Runs a step of the converter; a panic in it is that program's fault alone.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|e| {
        let said = e.downcast_ref::<String>().map(String::as_str).or_else(|| e.downcast_ref::<&str>().copied());
        Err(format!("the converter gave up: {}", said.unwrap_or("no reason")))
    })
}

/// Runs `f` with what a program names at fixed places of its tables in the root signature, or with all of it behind the tables' lists: the
/// renderer serves both.
fn bound<R>(rooted: bool, f: impl FnOnce() -> R) -> R {
    emit::with_rooted(rooted, || emit::with_tables(rooted, f))
}

/// Whether program `hash` has a raw form: for Ray Reconstruction, which wants every ray of a frame as it is, the reflections' rays get numbers of
/// their own for each pixel and frame, and none is left out (`emit::with_raw_rays`; from VODKA, by Beer, GPL-3.0-or-later).
pub fn has_raw(hash: u64) -> bool {
    emit::has_raw_rays(hash) || ours::has_raw(hash)
}

/// The program of `container` as the renderer wants it, a pixel program also with the quad mask. A mesh program that hands on more than a
/// PC's may hands on the position alone; [`joined`] makes its others. ([`set_card`] first.)
pub fn program(hash: u64, container: &[u8]) -> Vec<Result<Made, Missing>> {
    form(hash, container, false)
}

/// The raw form of a program that has one ([`has_raw`]).
pub fn raw_program(hash: u64, container: &[u8]) -> Vec<Result<Made, Missing>> {
    if !has_raw(hash) {
        return vec![Err(Missing { hash, stage: None, why: "it has no raw form".to_owned() })];
    }
    form(hash, container, true)
}

fn put_own(
    own: &ours::Ours,
    tabled: impl FnOnce() -> Result<HostShader, String>,
    heap: impl FnOnce() -> Result<HostShader, String>,
) -> Result<(HostShader, Vec<bindings::Structure>), String> {
    if own.has_registers()
        && let Ok(host) = tabled().and_then(|host| own.put_into_registers(host))
    {
        return Ok((host, Vec::new()));
    }
    own.put_into(heap()?)
}

fn form(hash: u64, container: &[u8], raw: bool) -> Vec<Result<Made, Missing>> {
    let native = match guarded(|| native(container)) {
        Ok(native) => native,
        Err(why) => return vec![Err(Missing { hash, stage: None, why })],
    };
    let translated = |quad: bool, rooted: bool| {
        let made = || if quad { emit::translate_quad_masked(container) } else { emit::translate(container) };
        let bound = || bound(rooted, made);
        guarded(|| if raw && emit::has_raw_rays(hash) { emit::with_raw_rays(bound) } else { bound() }.map_err(|e| e.to_string()))
    };
    let whole = |stage| -> Result<Made, Missing> {
        let made = || -> Result<Made, String> {
            let finish = |host: HostShader, structures: &[bindings::Structure], ours| {
                Ok(Made { hash, stage, bindings: bindings::written(&host, &native, structures)?, code: host.dxil, ours, form: USUAL })
            };
            // (With the quad mask it is the translation's: ours leave no pixels out.)
            let own = ours::of(hash, native.stage).filter(|_| stage != Stage::Quad);
            let of_raw = own.filter(|_| raw).map(|own| own.raw().ok_or("ours has no raw form")).transpose()?;
            match of_raw.as_ref().or(own) {
                Some(own) => {
                    let (host, structures) = put_own(
                        own,
                        || translated(false, true),
                        || translated(false, false).or_else(|why| own.interface(&native).map_err(|e| format!("{why}; {e}"))),
                    )?;
                    finish(host, &structures, true)
                }
                None if stage == Stage::Mesh && too_much(container)? => finish(handed::with(Vec::new(), || translated(false, true))?, &[], false),
                None => finish(translated(stage == Stage::Quad, true)?, &[], false),
            }
        };
        made().map_err(|why| Missing { hash, stage: Some(stage), why })
    };
    match native.stage {
        HwStage::Vs => vec![whole(Stage::Vertex)],
        HwStage::Ms => vec![whole(Stage::Mesh)],
        HwStage::Cs => vec![whole(Stage::Compute)],
        _ => vec![whole(Stage::Pixel), whole(Stage::Quad)],
    }
}

fn too_much(container: &[u8]) -> Result<bool, String> {
    guarded(|| handed::too_much(container).map_err(|e| e.to_string()))
}

/// The key of the `n`th joined form of mesh program `hash` that a pack made here has, as `render/joined.rs` looks for it.
pub fn numbered(hash: u64, n: u32) -> u64 {
    hash ^ u64::from_le_bytes(*blake3::hash(&n.to_le_bytes()).as_bytes().first_chunk().expect("thirty-two are more"))
}

/// A program that may stand in a pair.
struct Whole<'c> {
    container: &'c [u8],
    /// What its usual form binds, by its stage; the renderer binds that for its other form too.
    binds: Vec<(Stage, Vec<u8>)>,
    /// The values it hands on (a mesh program) or takes (a pixel program), as the console's program declares them.
    declares: Vec<Value>,
    /// Those a pixel program reads.
    reads: Vec<Value>,
}

/// One half of a pair to make: a mesh or a pixel program with only what is read.
struct Half<'a> {
    hash: u64,
    stage: Stage,
    of: &'a Whole<'a>,
    reads: &'a [Value],
}

impl Half<'_> {
    fn made(&self) -> Result<Made, Missing> {
        let made = || -> Result<Made, String> {
            let container = self.of.container;
            let usual = self.of.binds.iter().find(|b| b.0 == self.stage).ok_or("its usual form is missing")?;
            let native = guarded(|| native(container))?;
            let translate = || if self.stage == Stage::Quad { emit::translate_quad_masked(container) } else { emit::translate(container) };
            let host = handed::with(self.reads.to_vec(), || guarded(|| bound(true, translate).map_err(|e| e.to_string())))?;
            if bindings::written(&host, &native, &[])? != usual.1 {
                return Err("it binds something else than the usual form".to_owned());
            }
            Ok(Made { hash: self.hash, stage: self.stage, bindings: Vec::new(), code: host.dxil, ours: false, form: JOINED })
        };
        made().map_err(|why| Missing { hash: self.hash, stage: Some(self.stage), why: format!("half of a pair: {why}") })
    }
}

/// The pairs that need it, of `large` (mesh programs that hand on too much) and `pixels`: each mesh program once for every set of values read
/// behind it, and each pixel program once.
///
/// Which programs the game puts together stands in its pipelines, and at a first start nobody has seen those. But the game compiles the two
/// of a pair together: the pixel program declares the very values the mesh program hands on. That finds all 85 pairs a list of 99,168 of its
/// pipelines has, and some that never come.
fn pairs<'a>(large: &'a BTreeMap<u64, Whole<'a>>, pixels: &'a HashMap<u64, Whole<'a>>, missing: &mut Vec<Missing>) -> Vec<Half<'a>> {
    let mut by_values: BTreeMap<&[Value], Vec<u64>> = BTreeMap::new();
    pixels.iter().for_each(|(&hash, p)| by_values.entry(&p.declares).or_default().push(hash));
    let (mut out, mut behind) = (Vec::new(), BTreeSet::new());
    for (&hash, of) in large {
        let mut forms = BTreeMap::new();
        for pixel in by_values.get(&of.declares[..]).into_iter().flatten() {
            match guarded(|| handed::columns(of.container, &pixels[pixel].reads).map_err(|e| e.to_string())) {
                Ok(columns) => {
                    forms.entry(columns).or_insert(&pixels[pixel].reads[..]);
                    behind.insert(*pixel);
                }
                Err(why) => missing.push(Missing { hash, stage: Some(Stage::Mesh), why }),
            }
        }
        out.extend(forms.into_values().map(|reads| Half { hash, stage: Stage::Mesh, of, reads }));
    }
    for hash in behind {
        let of = &pixels[&hash];
        out.extend([Stage::Pixel, Stage::Quad].map(|stage| Half { hash, stage, of, reads: &of.reads }));
    }
    out
}

/// Where a program lies in the pack.
#[derive(Clone, Copy)]
struct Entry {
    code: u32,
    at: u64,
    bindings: u32,
    /// The first bytes of a digest of both: whether what a stopped start left is what it wrote.
    mark: [u8; 24],
}

impl Entry {
    fn bytes(&self, (hash, stage, form): (u64, Stage, u8)) -> [u8; ENTRY as usize] {
        let mut out = [0; ENTRY as usize];
        out[..8].copy_from_slice(&hash.to_le_bytes());
        (out[8], out[9]) = (stage as u8, form);
        out[12..16].copy_from_slice(&self.code.to_le_bytes());
        out[16..24].copy_from_slice(&self.at.to_le_bytes());
        out[24..48].copy_from_slice(&self.mark);
        out[48..52].copy_from_slice(&self.bindings.to_le_bytes());
        out
    }

    fn read(row: &[u8; ENTRY as usize]) -> Option<((u64, Stage, u8), Self)> {
        let word = |at: usize| u32::from_le_bytes(*row[at..].first_chunk().expect("inside a row"));
        let long = |at: usize| u64::from_le_bytes(*row[at..].first_chunk().expect("inside a row"));
        let stage = [Stage::Quad, Stage::Vertex, Stage::Pixel, Stage::Compute, Stage::Mesh].into_iter().find(|&s| s as u8 == row[8])?;
        Some(((long(0), stage, row[9]), Self { code: word(12), at: long(16), bindings: word(48), mark: *row[24..].first_chunk().expect("inside a row") }))
    }
}

fn mark(bindings: &[u8], code: &[u8]) -> [u8; 24] {
    let mut digest = blake3::Hasher::new();
    digest.update(bindings).update(code);
    *digest.finalize().as_bytes().first_chunk().expect("thirty-two are more")
}

/// The pack as it grows: the programs behind a list that is written last, and beside it the rows of that list as they come (`journal`), so that
/// another start goes on behind the last program that is whole.
struct Pack {
    path: PathBuf,
    file: File,
    journal: File,
    at: u64,
    list: BTreeMap<(u64, Stage, u8), Entry>,
}

impl Pack {
    fn open(work: &Path, card: Card) -> std::io::Result<Self> {
        let open = |path: &Path| File::options().read(true).write(true).create(true).truncate(false).open(path);
        let path = work.join(format!("programs-{card}"));
        let (mut file, mut journal) = (open(&path)?, open(&work.join(format!("list-{card}")))?);
        let mut rows = Vec::new();
        journal.read_to_end(&mut rows)?;
        let len = file.metadata()?.len();
        let (mut at, mut whole, mut list) = (HEAD + ENTRY * ROOM, 0, BTreeMap::new());
        file.seek(SeekFrom::Start(at.min(len)))?;
        let mut bytes = Vec::new();
        for row in rows.as_chunks::<{ ENTRY as usize }>().0 {
            let Some((key, entry)) = Entry::read(row) else { break };
            let size = u64::from(entry.bindings) + u64::from(entry.code);
            if entry.at != at || at + size > len {
                break;
            }
            bytes.resize(size as usize, 0);
            file.read_exact(&mut bytes)?;
            let (bindings, code) = bytes.split_at(entry.bindings as usize);
            if mark(bindings, code) != entry.mark {
                break;
            }
            (at, whole) = (at + size, whole + ENTRY);
            // (Pairs are made again: they are numbered in one go.)
            if key.2 == USUAL {
                list.insert(key, entry);
            }
        }
        file.set_len(at)?;
        journal.set_len(whole)?;
        file.seek(SeekFrom::Start(at))?;
        journal.seek(SeekFrom::Start(whole))?;
        Ok(Self { path, file, journal, at, list })
    }

    /// What was made of program `hash` before, if all of it was.
    fn kept(&mut self, hash: u64) -> std::io::Result<Option<Vec<Made>>> {
        let of = |stage| self.list.get(&(hash, stage, USUAL)).map(|e| (stage, *e));
        let alone = [Stage::Vertex, Stage::Compute, Stage::Mesh].into_iter().find_map(of);
        let there: Vec<_> = match (alone, of(Stage::Pixel), of(Stage::Quad)) {
            (Some(one), ..) => vec![one],
            (None, Some(pixel), Some(quad)) => vec![pixel, quad],
            _ => return Ok(None),
        };
        let mut out = Vec::new();
        for (stage, entry) in there {
            let mut bindings = vec![0; entry.bindings as usize];
            let mut code = vec![0; entry.code as usize];
            self.file.seek(SeekFrom::Start(entry.at))?;
            self.file.read_exact(&mut bindings)?;
            self.file.read_exact(&mut code)?;
            let ours = stage != Stage::Quad && ours::has(hash);
            out.push(Made { hash, stage, bindings, code, ours, form: USUAL });
        }
        self.file.seek(SeekFrom::Start(self.at))?;
        Ok(Some(out))
    }

    fn put(&mut self, hash: u64, m: &Made) -> std::io::Result<()> {
        if self.list.len() as u64 == ROOM {
            return Err(std::io::Error::other("more programs than its list has room for"));
        }
        let entry = Entry { code: m.code.len() as u32, at: self.at, bindings: m.bindings.len() as u32, mark: mark(&m.bindings, &m.code) };
        let key = (hash, m.stage, m.form);
        self.file.write_all(&m.bindings)?;
        self.file.write_all(&m.code)?;
        self.journal.write_all(&entry.bytes(key))?;
        self.list.insert(key, entry);
        self.at += (m.bindings.len() + m.code.len()) as u64;
        Ok(())
    }

    /// Writes the list and gives the file the name `out`.
    fn finish(mut self, out: &Path) -> std::io::Result<()> {
        let mut head = TAG.to_vec();
        head.extend((self.list.len() as u32).to_le_bytes());
        head.extend([0; 4]);
        self.list.iter().for_each(|(&key, entry)| head.extend(entry.bytes(key)));
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&head)?;
        self.file.sync_all()?;
        drop(self.file);
        std::fs::rename(&self.path, out)
    }
}

/// What the threads share.
struct State<'c> {
    pack: Pack,
    went: Went,
    failed: Option<std::io::Error>,
    /// How many joined forms each mesh program has so far.
    forms: HashMap<u64, u32>,
    /// The pixel programs, and the mesh programs that hand on too much: for the pairs.
    pixels: HashMap<u64, Whole<'c>>,
    large: BTreeMap<u64, Whole<'c>>,
}

/// Asked for every program before it goes in; what it refuses is missing.
pub type Check<'a> = &'a (dyn Fn(&Made) -> Result<(), String> + Sync);

impl State<'_> {
    fn add(&mut self, made: Result<Made, Missing>, is_kept: bool) {
        let m = match made {
            Ok(_) if self.failed.is_some() => return,
            Ok(m) => m,
            Err(missing) => return self.went.missing.push(missing),
        };
        let mut key = m.hash;
        if m.form == JOINED && m.stage == Stage::Mesh {
            // (Without a gap, whichever could not be made: so the renderer looks for them.)
            let n = self.forms.entry(m.hash).or_default();
            key = numbered(m.hash, *n);
            *n += 1;
        }
        if !is_kept && let Err(e) = self.pack.put(key, &m) {
            self.failed = Some(e);
            return;
        }
        self.went.made[m.stage as usize] += usize::from(m.form == USUAL);
        self.went.joined += usize::from(m.form == JOINED);
        self.went.ours += usize::from(m.ours);
        self.went.kept += usize::from(is_kept);
    }
}

fn checked(made: Result<Made, Missing>, check: Check<'_>) -> Result<Made, Missing> {
    made.and_then(|m| match check(&m) {
        Ok(()) => Ok(m),
        Err(why) => Err(Missing { hash: m.hash, stage: Some(m.stage), why }),
    })
}

/// Runs `one` for every number below `count` on `threads` threads with room for the converter, and tells this thread's `tell` how many are done.
fn each(count: usize, threads: usize, one: &(dyn Fn(usize) + Sync), tell: &dyn Fn(usize)) -> std::io::Result<()> {
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|s| {
        let work = || {
            loop {
                let n = next.fetch_add(1, Relaxed);
                if n >= count {
                    break;
                }
                one(n);
                done.fetch_add(1, Relaxed);
            }
        };
        let mut all = Vec::new();
        for _ in 0..threads.clamp(1, count.max(1)) {
            match std::thread::Builder::new().name("make-pack".into()).stack_size(STACK).spawn_scoped(s, work) {
                Ok(thread) => all.push(thread),
                // (Those there are do it.)
                Err(e) if all.is_empty() => return Err(e),
                Err(_) => break,
            }
        }
        while all.iter().any(|t| !t.is_finished()) {
            std::thread::sleep(Duration::from_millis(50));
            tell(done.load(Relaxed));
        }
        Ok(())
    })
}

/// Makes the pack at `out` from `containers`, each with its [`hash`], on `threads` threads. What it has made stays in the folder `work` (on the
/// same disk as `out`), where another start goes on from it. `tell` hears how much of how much is done, from this thread. The file is
/// there whole or not at all; an error is one of the disk, never of a program.
pub fn make<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: &dyn Fn(u64, u64),
) -> Result<Went, String> {
    make_of(containers, card, work, out, threads, check, tell, program)
}

/// [`make`] of the raw forms ([`raw_program`]), each under the program's own hash: a pack to stand beside the other.
pub fn make_raw<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: &dyn Fn(u64, u64),
) -> Result<Went, String> {
    make_of(containers, card, work, out, threads, check, tell, raw_program)
}

#[allow(clippy::too_many_arguments)]
fn make_of<C: AsRef<[u8]> + Sync>(
    containers: &[(u64, C)],
    card: Card,
    work: &Path,
    out: &Path,
    threads: usize,
    check: Check<'_>,
    tell: &dyn Fn(u64, u64),
    of_container: fn(u64, &[u8]) -> Vec<Result<Made, Missing>>,
) -> Result<Went, String> {
    set_card(card);
    let of = |e: std::io::Error| format!("{}: {e}", out.display());
    let mut seen = HashSet::new();
    let containers: Vec<(u64, &[u8])> = containers.iter().map(|c| (c.0, c.1.as_ref())).filter(|c| seen.insert(c.0)).collect();
    // (The pairs, which take as long as a few hundred programs.)
    let total = (containers.len() + containers.len() / 50) as u64;
    let pack = Pack::open(work, card).map_err(of)?;
    let state = Mutex::new(State { pack, went: Went::default(), failed: None, forms: HashMap::new(), pixels: HashMap::new(), large: BTreeMap::new() });
    let hold = || state.lock().unwrap_or_else(|e| e.into_inner());

    let program = |n: usize| {
        let (hash, container) = containers[n];
        let kept = {
            let mut state = hold();
            if state.failed.is_some() {
                return;
            }
            state.pack.kept(hash).unwrap_or_else(|e| {
                state.failed = Some(e);
                None
            })
        };
        let is_kept = kept.is_some();
        let made = kept.map_or_else(|| of_container(hash, container).into_iter().map(|m| checked(m, check)).collect(), |kept| kept.into_iter().map(Ok).collect::<Vec<_>>());
        // (Ours are the whole program and stand in no pair that needs this.)
        let good = || made.iter().filter_map(|m| m.as_ref().ok());
        let first = good().next().filter(|m| !m.ours);
        let pixel = first.filter(|m| m.stage == Stage::Pixel);
        let large = first.is_some_and(|m| m.stage == Stage::Mesh) && too_much(container).unwrap_or(false);
        let whole = (large || pixel.is_some()).then(|| {
            let declares = guarded(|| handed::declared(container, large).map_err(|e| e.to_string()))?;
            let reads = pixel.map_or(Ok(Vec::new()), |m| handed::read(&m.code).map_err(|e| e.to_string()))?;
            Ok::<_, String>(Whole { container, binds: good().map(|m| (m.stage, m.bindings.clone())).collect(), declares, reads })
        });
        let mut state = hold();
        match whole {
            Some(Ok(whole)) if large => drop(state.large.insert(hash, whole)),
            Some(Ok(whole)) => drop(state.pixels.insert(hash, whole)),
            _ => {}
        }
        made.into_iter().for_each(|m| state.add(m, is_kept));
    };
    let mut all = each(containers.len(), threads, &program, &|done| tell(done as u64, total));

    if all.is_ok() {
        let (pixels, large) = {
            let mut state = hold();
            (std::mem::take(&mut state.pixels), std::mem::take(&mut state.large))
        };
        let mut missing = Vec::new();
        let halves = pairs(&large, &pixels, &mut missing);
        hold().went.missing.extend(missing);
        let half = |n: usize| {
            let half: &Half<'_> = &halves[n];
            let made = checked(half.made(), check);
            hold().add(made, false);
        };
        let from = containers.len() as u64;
        all = each(halves.len(), threads, &half, &|done| tell(from + (total - from) * done as u64 / halves.len().max(1) as u64, total));
    }

    let State { pack, mut went, failed, .. } = state.into_inner().unwrap_or_else(|e| e.into_inner());
    all.and(failed.map_or(Ok(()), Err)).and_then(|()| pack.finish(out)).map_err(of)?;
    tell(total, total);
    went.missing.sort_by_key(|m| (m.hash, m.stage));
    Ok(went)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD: Card = Card { nvidia: true, amd: false, lanes: 32 };

    #[test]
    fn a_kind_of_card_is_one_word() {
        for card in [CARD, Card { nvidia: false, amd: true, lanes: 64 }, Card { nvidia: false, amd: false, lanes: 16 }] {
            assert_eq!(card.to_string().parse(), Ok(card));
        }
        assert_eq!("".parse::<Card>(), Err(()));
        assert_eq!("matrox-32".parse::<Card>(), Err(()));
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let at = std::env::temp_dir().join(format!("darner-pack-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&at);
            std::fs::create_dir_all(&at).unwrap();
            Self(at)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn one(hash: u64, stage: Stage, code: &[u8]) -> Made {
        Made { hash, stage, bindings: vec![7; 5], code: code.to_vec(), ours: false, form: USUAL }
    }

    #[test]
    fn what_is_no_program_is_missing_and_the_pack_is_still_made() {
        let at = Folder::new("missing");
        let out = at.0.join("render.pack");
        let told = std::cell::Cell::new((0, 0));
        let containers = [(1, b"no container"), (2, b"no container"), (1, b"no container")];
        let went = make(&containers, CARD, &at.0, &out, 2, &|_| Ok(()), &|done, total| told.set((done, total))).unwrap();
        assert_eq!(went.missing.iter().map(|m| m.hash).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(told.get(), (2, 2));
        let pack = std::fs::read(&out).unwrap();
        assert_eq!((&pack[..8], &pack[8..16]), (&TAG[..], &[0; 8][..]));
    }

    #[test]
    fn a_stopped_pack_goes_on_behind_the_last_whole_program() {
        let at = Folder::new("stopped");
        let mut pack = Pack::open(&at.0, CARD).unwrap();
        for m in [one(3, Stage::Compute, b"three"), one(4, Stage::Pixel, b"four"), one(4, Stage::Quad, b"four, masked"), one(5, Stage::Pixel, b"five"), one(6, Stage::Mesh, b"six")] {
            pack.put(m.hash, &m).unwrap();
        }
        pack.put(99, &Made { form: JOINED, ..one(6, Stage::Mesh, b"a pair") }).unwrap();
        let (path, end) = (pack.path.clone(), pack.at);
        drop(pack);
        // Half a row more, as a stop in the middle leaves it; and nothing of it is lost.
        std::fs::File::options().append(true).open(at.0.join("list-nvidia-32")).unwrap().write_all(&[1; 20]).unwrap();
        let mut pack = Pack::open(&at.0, CARD).unwrap();
        assert_eq!((pack.at, pack.list.len()), (end, 5));
        assert_eq!(pack.kept(3).unwrap().unwrap()[0].code, b"three");
        assert_eq!(pack.kept(4).unwrap().unwrap().iter().map(|m| m.stage).collect::<Vec<_>>(), [Stage::Pixel, Stage::Quad]);
        // One form of two, and none.
        assert!(pack.kept(5).unwrap().is_none() && pack.kept(7).unwrap().is_none());
        drop(pack);
        // The last bytes did not reach the disk: what lies before them stays.
        std::fs::File::options().write(true).open(&path).unwrap().set_len(end - 8).unwrap();
        assert_eq!(Pack::open(&at.0, CARD).unwrap().list.len(), 5);
        // The second program is damaged: the first stays.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[(HEAD + ENTRY * ROOM) as usize + 12] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(Pack::open(&at.0, CARD).unwrap().list.len(), 1);
        // Another kind of card begins anew.
        assert!(Pack::open(&at.0, Card { nvidia: false, amd: true, lanes: 64 }).unwrap().list.is_empty());
    }

    #[test]
    fn the_list_is_sorted_and_names_every_program() {
        let at = Folder::new("list");
        let mut pack = Pack::open(&at.0, CARD).unwrap();
        for m in [one(9, Stage::Mesh, b"nine"), one(2, Stage::Pixel, b"two"), one(2, Stage::Quad, b"two, masked")] {
            pack.put(m.hash, &m).unwrap();
        }
        let out = at.0.join("render.pack");
        pack.finish(&out).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        let rows = bytes[HEAD as usize..].as_chunks::<{ ENTRY as usize }>().0[..3].iter().map(|r| Entry::read(r).unwrap()).collect::<Vec<_>>();
        assert_eq!(rows.iter().map(|r| (r.0.0, r.0.1)).collect::<Vec<_>>(), [(2, Stage::Quad), (2, Stage::Pixel), (9, Stage::Mesh)]);
        let of = |e: &Entry| bytes[(e.at + u64::from(e.bindings)) as usize..][..e.code as usize].to_vec();
        assert_eq!(rows.iter().map(|r| of(&r.1)).collect::<Vec<_>>(), [&b"two, masked"[..], b"two", b"nine"]);
    }

    #[test]
    fn a_program_without_a_raw_form_gets_none() {
        assert!(raw_program(1, b"no container").iter().all(|m| m.as_ref().is_err_and(|m| m.why == "it has no raw form")));
        // The four that are translated, and the one of ours, with other code in each of its forms.
        let all = [0xfd83_93c7_f4e0_e3da, 0x0494_59e0_c78e_0d50, 0x1127_6d0c_8bbe_180a, 0x03e3_e267_83a5_799b, 0xf0c9_1b4d_2578_f5bf];
        assert!(all.into_iter().all(has_raw) && !has_raw(1));
        assert!(ours::raw_differs(all[4]));
    }

    /// All of ours name structures that can be read, and say what they bind.
    #[test]
    fn our_own_programs_are_whole() {
        assert!(ours::all(), "one of ours cannot be read");
    }

    #[test]
    fn a_tabled_mismatch_falls_back_to_the_heap_form() {
        set_card(CARD);
        let own = ours::of(0xf0c9_1b4d_2578_f5bf, HwStage::Cs).expect("material masks replacement");
        assert!(own.has_registers());
        let empty = || HostShader {
            stage: HwStage::Cs,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: vec![emit::SLOT_TABLES, emit::SLOT_SHIFTS],
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            rooted: Vec::new(),
            tables: Default::default(),
        };
        // The tabled translation lacks the expected `unordered` entries, so `put_into_registers` fails;
        // `put_own` must fall back to the heap-indexed form instead of dropping the shader.
        let (host, structures) = put_own(own, || Ok(empty()), || Ok(empty())).expect("falls back to heap-indexed form");
        assert!(structures.is_empty() && !host.dxil.is_empty());
    }
}
