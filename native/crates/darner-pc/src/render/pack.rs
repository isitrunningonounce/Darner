//! `native.pack`: the finished PC programs of the whole game in one file.
//!
//! The file, all numbers little endian: `HUSTLER2`, the number of programs (u32), nought (u32); for each program 56 bytes, by rising key:
//! hash (u64), stage (u8, the order of [`Stage`]), form (u8), nought (u16), length of the code (u32), place in the file (u64), the first 24
//! bytes of the BLAKE3 of what lies there, length of the binding data (u32), nought (u32); then for each its binding data and its code, a
//! DXIL container.
//!
//! It is mapped, not read: 800 MB of which a place of the game needs a few dozen, and the driver takes the code from where it lies.
//! A program's binding data is read when it is first asked for and kept.
//!
//! Of the forms three are of use here. [`USUAL`] is the program as it is. [`JOINED`] is one half of a pair of a mesh and a pixel program
//! whose values between them would not fit a mesh program's output if the mesh program handed on all it can: there the usual mesh program
//! hands on its positions alone (what the depth passes want), and the joined one the values the pixel program reads. A joined program
//! reads the same bindings as its usual form, so the file has none beside it. [`super::joined`] says which are whose. [`PLAIN`] is the program
//! once more, made another way, for a driver that refuses its usual form; it, too, reads the same bindings.
//!
//! A file can come to harm on a disk with its length, its name and its list as they were: one had nothing but noughts behind two thirds of its
//! list, and the picture was black. So where a program does not read, or the card refuses it, its digest is looked at, and a word beside the
//! file ([`DAMAGED`]) has `darner.exe` make it anew.
use std::cmp::Ordering;
use std::fs::File;
use std::ops::Deref;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READONLY, PrefetchVirtualMemory, UnmapViewOfFile,
    WIN32_MEMORY_RANGE_ENTRY,
};
use windows::Win32::System::Threading::GetCurrentProcess;

use super::bindings::Bindings;
use super::desc::Stage;
use super::renewed::same_surface;

const TAG: &[u8; 8] = b"HUSTLER2";
const HEAD: usize = 16;
const ENTRY: usize = 56;
const STAGES: [Stage; 5] = [Stage::Quad, Stage::Vertex, Stage::Pixel, Stage::Compute, Stage::Mesh];

/// A program as it is.
const USUAL: u8 = 0;
/// One half of a mesh and pixel pair joined with each other.
const JOINED: u8 = 2;
/// A program for a driver that refuses its usual form.
const PLAIN: u8 = 3;
/// Half of a mesh and pixel pair whose unpacked `f16` attributes are packed into `i32`.
const PACKED: u8 = 4;
/// A compute program whose loops have one way out, for AMD's compiler on Windows (`darner_pack::ONE_WAY`).
const ONE_WAY: u8 = 5;

/// Whether programs run with one way out of their loops where the pack has them so (it does for AMD's cards of the RX 6000 kind): not with
/// `DARNER_ONE_WAY_OUT=0`, and not under Wine, where another compiler makes them and nobody has looked.
fn one_way_wanted() -> bool {
    static WANTED: OnceLock<bool> = OnceLock::new();
    *WANTED.get_or_init(|| one_way_wanted_for(std::env::var("DARNER_ONE_WAY_OUT").ok().as_deref(), crate::panels::on_wine()))
}

fn one_way_wanted_for(asked: Option<&str>, wine: bool) -> bool {
    asked.map(str::trim) != Some("0") && !wine
}

/// The end of the name of the file beside a pack that came to harm (`apps/darner`'s `making.rs` looks for it).
const DAMAGED: &str = "damaged";

/// The file in memory, for as long as anything of it is in use.
struct Map {
    at: *const u8,
    len: usize,
    /// Part of this program, not a file.
    ours: bool,
}
// SAFETY: a read-only view of a file, unmapped by the last owner.
unsafe impl Send for Map {}
// SAFETY: as above, nobody writes it.
unsafe impl Sync for Map {}

impl Map {
    fn of(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let len = file.metadata().map_err(|e| format!("{}: {e}", path.display()))?.len();
        // (An empty file cannot be mapped.)
        if len < HEAD as u64 {
            return Err(format!("{}: {len} bytes are no pack of programs", path.display()));
        }
        // SAFETY: a read-only mapping of the whole open file. The view keeps the mapping and the file alive by itself, so both handles
        // may go. Opened as `File` opens it, others may still replace the file by renaming another over it, but not shorten it while it
        // is mapped.
        let at = unsafe {
            let mapping = CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_READONLY, 0, 0, None).map_err(|e| format!("{}: {e}", path.display()))?;
            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
            let why = windows::core::Error::from_thread();
            let _ = CloseHandle(mapping);
            if view.Value.is_null() {
                return Err(format!("{}: {why}", path.display()));
            }
            view.Value
        };
        Ok(Self { at: at.cast::<u8>(), len: len as usize, ours: false })
    }

    fn ours(code: &'static [u8]) -> Self {
        Self { at: code.as_ptr(), len: code.len(), ours: true }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the view is `len` bytes and lives as long as this.
        unsafe { std::slice::from_raw_parts(self.at, self.len) }
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        if self.ours {
            return;
        }
        // SAFETY: the view made in `of`, unmapped once.
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.at.cast_mut().cast() });
        }
    }
}

struct Entry {
    hash: u64,
    stage: Stage,
    form: u8,
    at: usize,
    bindings: usize,
    code: usize,
    /// The digest of both.
    mark: [u8; 24],
    read: OnceLock<Result<Arc<Bindings>, String>>,
}

impl Entry {
    fn key(&self) -> (u64, Stage, u8) {
        (self.hash, self.stage, self.form)
    }
}

/// The code of a program: a DXIL container in the mapped file.
#[derive(Clone)]
pub struct Code {
    map: Arc<Map>,
    at: usize,
    len: usize,
}

impl Deref for Code {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.map.bytes()[self.at..self.at + self.len]
    }
}

/// A finished program.
#[derive(Clone)]
pub struct Program {
    pub code: Code,
    pub bindings: Arc<Bindings>,
}

pub struct Pack {
    map: Arc<Map>,
    /// The programs of the two forms, by rising key.
    programs: Vec<Entry>,
    /// See [`Self::with_others`].
    others: Option<PathBuf>,
    /// See [`Self::with_raw`].
    raw: Option<Box<Pack>>,
    /// See [`Self::with_more`].
    more: Option<Box<Pack>>,
    /// It is such a pack of raw forms.
    is_raw: bool,
    file: PathBuf,
    /// It came to harm, and the word is beside it.
    damaged: AtomicBool,
}

/// What program `hash` is called in its raw form. (Its own inverse.)
pub(super) fn raw_of(hash: u64) -> u64 {
    hash ^ 0x7261_775f_7261_7973
}

/// Whether a file of `long` bytes may be read ahead with `free` bytes of memory: the game needs its own.
fn has_room(long: u64, free: u64) -> bool {
    free >= long.saturating_add(4 << 30)
}

/// Reads a file from its beginning to its end and keeps nothing of it. How many bytes that were.
fn read_through(file: &Path) -> std::io::Result<u64> {
    let (mut file, mut piece, mut all) = (File::open(file)?, vec![0u8; 4 << 20], 0);
    loop {
        match std::io::Read::read(&mut file, &mut piece)? {
            0 => return Ok(all),
            n => all += n as u64,
        }
    }
}

fn free_memory() -> u64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: a question with a structure that says how large it is.
    unsafe {
        let mut all: MEMORYSTATUSEX = std::mem::zeroed();
        all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut all) != 0 { all.ullAvailPhys } else { 0 }
    }
}

/// Whether the drive `file` is on has to move a head for each read, as a hard disk does. None where Windows does not say.
fn has_to_seek(file: &Path) -> Option<bool> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Component, Prefix};
    /// `IOCTL_STORAGE_QUERY_PROPERTY`, and of what it may be asked `StorageDeviceSeekPenaltyProperty`.
    const ASK: u32 = 0x002D_1400;
    const SEEKS: u32 = 7;
    let whole = file.canonicalize().ok()?;
    let Component::Prefix(drive) = whole.components().next()? else { return None };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = drive.kind() else { return None };
    // (Without any rights to it: it is only asked what it is.)
    let drive = std::fs::OpenOptions::new().access_mode(0).share_mode(3).open(format!(r"\\.\{}:", letter as char)).ok()?;
    let (asked, mut said, mut long) = ([SEEKS, 0, 0], [0u32; 3], 0);
    // SAFETY: the handle is open, and both buffers are as long as is said.
    let ok = unsafe {
        windows_sys::Win32::System::IO::DeviceIoControl(
            drive.as_raw_handle().cast(),
            ASK,
            asked.as_ptr().cast(),
            size_of_val(&asked) as u32,
            said.as_mut_ptr().cast(),
            size_of_val(&said) as u32,
            &mut long,
            std::ptr::null_mut(),
        )
    };
    (ok != 0 && long >= 9).then_some(said[2] & 0xFF != 0)
}

impl Pack {
    /// Has Windows read all of the file, in order, while others go on. For whoever is about to look into every program: one by one, a hard disk
    /// takes ten times as long.
    pub fn read_ahead(&self) {
        let map = self.map.clone();
        let read = move || {
            let all = WIN32_MEMORY_RANGE_ENTRY { VirtualAddress: map.at.cast_mut().cast(), NumberOfBytes: map.len };
            // SAFETY: the view is there as long as this.
            if let Err(e) = unsafe { PrefetchVirtualMemory(GetCurrentProcess(), &[all], 0) } {
                tracing::debug!("the programs are read as they are needed: {e}");
            }
        };
        let _ = std::thread::Builder::new().name("pc-pack".into()).spawn(read);
    }

    /// The same before play, if the file is on a hard disk and the PC has the memory: there each program took 26 ms to find, and a place with hundreds
    /// of them stood still for 36 seconds (Mabuklle's PC, whose pipelines were all kept on a fast drive). Elsewhere they are read as they are needed.
    pub fn read_ahead_from_a_hard_disk(&self) {
        let (long, file) = (self.map.len as u64, self.file.clone());
        let read = move || {
            if has_to_seek(&file) != Some(true) {
                return;
            }
            let free = free_memory();
            if !has_room(long, free) {
                tracing::info!("PC renderer: the programs are on a hard disk and are read as they are needed: {} MiB of memory are free", free >> 20);
                return;
            }
            let begun = std::time::Instant::now();
            // (What Windows has read of a file is what a view of the file shows, too.)
            match read_through(&file) {
                Ok(read) => tracing::info!("PC renderer: the programs are on a hard disk: {} of {} MiB read ahead in {:.1} s", read >> 20, long >> 20, begun.elapsed().as_secs_f32()),
                Err(e) => tracing::info!("PC renderer: the programs are on a hard disk and are read as they are needed: {e}"),
            }
        };
        let _ = std::thread::Builder::new().name("pc-pack".into()).spawn(read);
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let map = Map::of(path)?;
        let programs = index(map.bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self { map: Arc::new(map), programs, others: None, raw: None, more: None, is_raw: false, file: path.to_owned(), damaged: AtomicBool::new(false) })
    }

    /// With the programs of `file` as the raw forms of its own ([`raw_of`]), if it is there: `darner.exe` makes one for players who want raw
    /// reflections. Without them it is the same pack.
    pub(crate) fn with_raw(self, file: &Path) -> Self {
        if !file.is_file() {
            return self;
        }
        match Self::open(file) {
            Ok(raw) => Self { raw: Some(Box::new(Self { is_raw: true, ..raw })), ..self },
            Err(why) => {
                tracing::warn!("PC renderer: no raw reflections: {why}");
                self
            }
        }
    }

    /// With the programs of `file` behind its own, if it is there: those the game's files do not have, as mods bring them. ([`super::met`] writes down what
    /// the engine asks for in vain, and the next start of `darner.exe` makes a pack of that.)
    pub(crate) fn with_more(self, file: &Path) -> Self {
        if !file.is_file() {
            return self;
        }
        match Self::open(file) {
            Ok(more) => {
                tracing::info!("PC renderer: {} programs the game's own files do not have (a mod's, as a rule)", more.programs().count());
                Self { more: Some(Box::new(more)), ..self }
            }
            Err(why) => {
                tracing::warn!("PC renderer: programs of mods are left out: {why}");
                self
            }
        }
    }

    /// The other pack, where this one does not have the program.
    fn behind(&self, key: (u64, Stage, u8)) -> Option<&Self> {
        self.more.as_deref().filter(|more| self.entry(key).is_none() && more.entry(key).is_some())
    }

    /// Whether program `hash` of `stage` has a raw form.
    pub(super) fn has_raw(&self, hash: u64, stage: Stage) -> bool {
        self.raw.as_ref().is_some_and(|raw| raw.has(hash, stage))
    }

    /// Whether any has.
    pub(crate) fn any_raw(&self) -> bool {
        self.raw.as_ref().is_some_and(|raw| !raw.programs.is_empty())
    }

    /// Programs of a folder run in the place of the pack's, for tests: the code of `<hash>.<stage>.dxil`, with the bindings of the one it
    /// stands in for.
    pub(crate) fn with_others(self, folder: Option<PathBuf>) -> Self {
        Self { others: folder, ..self }
    }

    fn other_file(&self, hash: u64, stage: Stage) -> Option<PathBuf> {
        Some(self.others.as_ref()?.join(format!("{hash:016x}.{}.dxil", name(stage).replace(' ', "-"))))
    }

    fn other(&self, hash: u64, stage: Stage) -> Option<Code> {
        let file = self.other_file(hash, stage)?;
        let map = Map::of(&file).ok()?;
        tracing::warn!(file = %file.display(), "PC renderer: a program of a folder runs in the place of the pack's");
        Some(Code { at: 0, len: map.len, map: Arc::new(map) })
    }

    /// Whether it has a finished program `hash` of `stage`.
    pub(super) fn has(&self, hash: u64, stage: Stage) -> bool {
        self.entry((hash, stage, USUAL)).is_some() || self.behind((hash, stage, USUAL)).is_some()
    }

    fn entry(&self, key: (u64, Stage, u8)) -> Option<&Entry> {
        self.programs.binary_search_by(|e| e.key().cmp(&key)).ok().map(|i| &self.programs[i])
    }

    /// Program `hash` of `stage`; none where the pack does not have it or its binding data does not read ([`Self::program`] says which).
    pub fn find(&self, hash: u64, stage: Stage) -> Option<Program> {
        self.program(hash, stage).ok()
    }

    /// [`Self::find`] with the reason. One that is there with one way out of its loops too runs so, but for [`one_way_wanted`].
    pub fn program(&self, hash: u64, stage: Stage) -> Result<Program, String> {
        if let Some(ours) = self.same_surface(same_surface::name_of(hash), stage) {
            let Program { bindings, .. } = self.program(same_surface::name_of(hash), stage)?;
            return Ok(Program { code: Code { map: Arc::new(Map::ours(ours)), at: 0, len: ours.len() }, bindings });
        }
        self.program_in(hash, stage, one_way_wanted())
    }

    pub(super) fn program_in(&self, hash: u64, stage: Stage, one_way: bool) -> Result<Program, String> {
        if let Some(raw) = self.raw.as_ref().filter(|raw| raw.has(raw_of(hash), stage)) {
            return raw.program_in(raw_of(hash), stage, one_way);
        }
        if let Some(more) = self.behind((hash, stage, USUAL)) {
            return more.program_in(hash, stage, one_way);
        }
        let entry = self.entry((hash, stage, USUAL)).ok_or_else(|| format!("no finished {} program {hash:016x} in the pack", name(stage)))?;
        let bindings = entry.read.get_or_init(|| {
            let read = Bindings::read(&self.map.bytes()[entry.at..entry.at + entry.bindings])?;
            let of = if stage == Stage::Quad { Stage::Pixel } else { stage };
            if read.stage == of { Ok(Arc::new(read)) } else { Err(format!("its binding data is that of a {} program", name(read.stage))) }
        });
        if bindings.is_err() {
            self.look(entry);
        }
        let bindings = bindings.clone().map_err(|e| format!("{} program {hash:016x}: {e}", name(stage)))?;
        let code = self.other(hash, stage).unwrap_or_else(|| {
            let code = self.one_way(hash, stage).filter(|_| one_way).unwrap_or_else(|| self.code(entry));
            // (The newer ones are all of the usual form: in the place of a raw one it would be as if nobody had asked for that.)
            match super::renewed::of(hash, stage, &code).filter(|_| !self.is_raw) {
                Some(newer) => Code { map: Arc::new(Map::ours(newer)), at: 0, len: newer.len() },
                None => code,
            }
        });
        Ok(Program { code, bindings })
    }

    /// The other form of program `hash` ([`same_surface`]), which [`Self::program`] has under [`same_surface::name_of`]. None where a folder has the
    /// program (that is for tests, and what is in it runs), or a program goes by that name itself.
    fn same_surface(&self, hash: u64, stage: Stage) -> Option<&'static [u8]> {
        let named = same_surface::name_of(hash);
        if !same_surface::has(hash) || stage != Stage::Compute || self.is_raw || self.has(named, stage) || self.has_raw(raw_of(named), stage) {
            return None;
        }
        same_surface::of(hash, &self.program(hash, stage).ok()?.code)
    }

    pub(super) fn has_same_surface(&self, hash: u64) -> bool {
        self.same_surface(hash, Stage::Compute).is_some()
    }

    /// The code of program `hash` with one way out of its loops, of a pack that has it.
    fn one_way(&self, hash: u64, stage: Stage) -> Option<Code> {
        self.entry((hash, stage, ONE_WAY)).map(|e| self.code(e))
    }

    /// Whether `code` is program `hash` with one way out of its loops: then its usual form is there for a driver that refuses this one.
    pub(super) fn is_one_way(&self, hash: u64, stage: Stage, code: &[u8]) -> bool {
        self.behind((hash, stage, USUAL)).unwrap_or(self).one_way(hash, stage).is_some_and(|one_way| *one_way == *code)
    }

    /// The pack's own code of program `hash`, where `ours` is the newer one that runs in its place, or its form with one way out of its loops.
    pub(super) fn own(&self, hash: u64, stage: Stage, ours: &[u8]) -> Option<Code> {
        if self.is_one_way(hash, stage, ours) {
            let of = self.behind((hash, stage, USUAL)).unwrap_or(self);
            return of.entry((hash, stage, USUAL)).map(|e| of.code(e));
        }
        let code = self.code(self.entry((hash, stage, USUAL))?);
        (super::renewed::of(hash, stage, &code)? == ours && *code != *ours).then_some(code)
    }

    /// The code of a joined program: of `stage` `Mesh` under a key of [`super::joined`], of `Pixel` or `Quad` under the program's hash.
    /// What it reads stands with the usual form.
    pub fn joined(&self, key: u64, stage: Stage) -> Option<Code> {
        let of = self.behind((key, stage, JOINED)).unwrap_or(self);
        of.entry((key, stage, JOINED)).map(|e| of.code(e))
    }

    /// The code of program `hash` for a driver that refuses its usual form.
    pub(super) fn plain(&self, hash: u64, stage: Stage) -> Option<Code> {
        let of = self.behind((hash, stage, PLAIN)).unwrap_or(self);
        of.entry((hash, stage, PLAIN)).map(|e| of.code(e))
    }

    /// The half-pair packed code of program `hash` (`darner_pack::PACKED`).
    pub(super) fn packed(&self, hash: u64, stage: Stage) -> Option<Code> {
        let of = self.behind((hash, stage, PACKED)).unwrap_or(self);
        of.entry((hash, stage, PACKED)).map(|e| of.code(e))
    }

    /// Whether what lies in the file for `entry`, of which something is wrong, is what was written there; if it is not, the word goes beside
    /// the file.
    fn look(&self, entry: &Entry) {
        let there = || blake3::hash(&self.map.bytes()[entry.at..entry.at + entry.bindings + entry.code]);
        if self.damaged.load(Relaxed) || there().as_bytes()[..24] == entry.mark || self.damaged.swap(true, Relaxed) {
            return;
        }
        let what = format!("{} program {:016x}", name(entry.stage), entry.hash);
        let beside = PathBuf::from(format!("{}.{DAMAGED}", self.file.display()));
        match std::fs::write(&beside, &what) {
            Ok(()) => tracing::warn!("PC renderer: {} came to harm on the disk ({what} is not what was written); the next start makes it anew", self.file.display()),
            Err(why) => tracing::warn!("PC renderer: {} came to harm on the disk ({what} is not what was written): delete it, and the next start makes it anew ({why})", self.file.display()),
        }
    }

    /// The same for a code the card refuses. (One that is not out of the file has nothing to do with it.)
    pub(super) fn look_at(&self, code: &Code) {
        for pack in [Some(self), self.raw.as_deref(), self.more.as_deref()].into_iter().flatten().filter(|pack| Arc::ptr_eq(&pack.map, &code.map) && !pack.damaged.load(Relaxed)) {
            pack.programs.iter().filter(|e| e.at + e.bindings == code.at && e.code == code.len).for_each(|e| pack.look(e));
        }
    }

    fn code(&self, entry: &Entry) -> Code {
        Code { map: self.map.clone(), at: entry.at + entry.bindings, len: entry.code }
    }

    /// The keys of its joined programs of `stage`, rising.
    #[cfg(test)]
    pub(crate) fn joined_keys(&self, stage: Stage) -> impl Iterator<Item = u64> + '_ {
        self.programs.iter().filter(move |e| e.form == JOINED && e.stage == stage).map(|e| e.hash)
    }

    /// The programs it has as they are.
    pub fn programs(&self) -> impl Iterator<Item = (u64, Stage)> + '_ {
        let more = self.more.iter().flat_map(|more| &more.programs).filter(|e| self.entry(e.key()).is_none());
        self.programs.iter().chain(more).filter(|e| e.form == USUAL).map(|e| (e.hash, e.stage))
    }
}

/// The stage's name in a message.
pub(super) fn name(stage: Stage) -> &'static str {
    match stage {
        Stage::Quad => "quad mask pixel",
        Stage::Vertex => "vertex",
        Stage::Pixel => "pixel",
        Stage::Compute => "compute",
        Stage::Mesh => "mesh",
    }
}

/// The entries of the forms we use, sorted, every one inside the file and every code a container of its length.
fn index(file: &[u8]) -> Result<Vec<Entry>, String> {
    let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().expect("four bytes"));
    let u64_at = |at: usize| u64::from_le_bytes(file[at..at + 8].try_into().expect("eight bytes"));
    if file.len() < HEAD || !file.starts_with(TAG) {
        return Err("not a pack of programs".to_owned());
    }
    let count = u32_at(8) as usize;
    let data = HEAD + count * ENTRY;
    if data > file.len() {
        return Err(format!("a list of {count} programs in {} bytes", file.len()));
    }
    let mut out = Vec::with_capacity(count);
    for e in (HEAD..data).step_by(ENTRY) {
        let (hash, stage, form) = (u64_at(e), file[e + 8], file[e + 9]);
        let (code, at, bindings) = (u32_at(e + 12) as usize, u64_at(e + 16), u32_at(e + 48) as usize);
        let end = at.checked_add((bindings + code) as u64);
        if at < data as u64 || end.is_none_or(|end| end > file.len() as u64) {
            return Err(format!("program {hash:016x} lies outside the file"));
        }
        let Some(&stage) = STAGES.get(usize::from(stage)) else {
            return Err(format!("program {hash:016x} of stage number {stage}"));
        };
        if [USUAL, JOINED, PLAIN, PACKED, ONE_WAY].contains(&form) {
            let mark = *file[e + 24..].first_chunk().expect("inside a row");
            out.push(Entry { hash, stage, form, at: at as usize, bindings, code, mark, read: OnceLock::new() });
        }
    }
    // (Written in this order; what a search depends on is not taken on trust.)
    out.sort_by_key(Entry::key);
    match out.windows(2).find(|p| p[0].key().cmp(&p[1].key()) == Ordering::Equal) {
        Some(twice) => Err(format!("program {:016x} stands in it twice", twice[0].hash)),
        None => Ok(out),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::bindings::tests::{COMPUTE, Data, MESH, PIXEL, VERTEX};
    use super::*;

    /// The pack of this PC, for the tests that go through all of it (another one: `HUSTLER_TEST_PACK=<file>`).
    pub(crate) fn real() -> PathBuf {
        std::env::var_os("HUSTLER_TEST_PACK").map_or_else(|| PathBuf::from(r"WORK\Larp\bin-htest\shader-replace\native.pack"), PathBuf::from)
    }

    /// A pack to write: hash, stage, form, binding data, code.
    pub(crate) fn written(programs: &[(u64, u8, u8, Vec<u8>, Vec<u8>)]) -> Vec<u8> {
        let mut at = (HEAD + ENTRY * programs.len()) as u64;
        let mut out = TAG.to_vec();
        out.extend((programs.len() as u32).to_le_bytes());
        out.extend([0; 4]);
        for (hash, stage, form, bindings, code) in programs {
            out.extend(hash.to_le_bytes());
            out.extend([*stage, *form, 0, 0]);
            out.extend((code.len() as u32).to_le_bytes());
            out.extend(at.to_le_bytes());
            out.extend(&blake3::hash(&[&bindings[..], code].concat()).as_bytes()[..24]);
            out.extend((bindings.len() as u32).to_le_bytes());
            out.extend([0; 4]);
            at += (bindings.len() + code.len()) as u64;
        }
        for (.., bindings, code) in programs {
            out.extend(bindings);
            out.extend(code);
        }
        out
    }

    /// A pack of these programs from a file of its own.
    pub(crate) fn pack(name: &str, programs: &[(u64, u8, u8, Vec<u8>, Vec<u8>)]) -> Pack {
        let dir = std::env::temp_dir().join("darner_pc_render_test");
        std::fs::create_dir_all(&dir).unwrap();
        // (Tests side by side may ask for the same name, and a file that is mapped cannot be written.)
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = dir.join(format!("{name}-{}-{}.pack", std::process::id(), MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::write(&path, written(programs)).unwrap();
        let pack = Pack::open(&path).unwrap();
        // (Mapped, it may not go. It is a small one.)
        let _ = std::fs::remove_file(&path);
        pack
    }

    #[test]
    fn one_way_out_can_be_turned_off_and_is_off_under_wine() {
        assert!(one_way_wanted_for(None, false) && one_way_wanted_for(Some("1"), false));
        assert!(!one_way_wanted_for(Some("0"), false) && !one_way_wanted_for(Some(" 0 "), false));
        assert!(!one_way_wanted_for(None, true) && !one_way_wanted_for(Some("1"), true));
    }

    #[test]
    fn a_program_is_found_by_hash_and_stage_with_its_bindings() {
        let pixel = Data::of(PIXEL).with_words(3).written();
        let pack = pack(
            "found",
            &[
                (7, 0, 0, Data::of(PIXEL).with_words(6).written(), b"the quad one".to_vec()),
                (7, 2, 0, pixel, b"the pixel one".to_vec()),
                (7, 2, 1, vec![1], b"another form".to_vec()),
                (7, 2, 2, vec![], b"joined".to_vec()),
                (7, 2, 3, vec![], b"plain".to_vec()),
                (9, 4, 4, vec![], b"packed".to_vec()),
                (8, 3, 0, Data::of(COMPUTE).written(), b"many ways out".to_vec()),
                (8, 3, 5, vec![], b"one way out".to_vec()),
                (3, 4, 0, Data::of(MESH).written(), b"a mesh".to_vec()),
                (4, 1, 0, Data::of(PIXEL).written(), b"says pixel".to_vec()),
                (5, 1, 0, b"VSH5 and nonsense".to_vec(), b"x".to_vec()),
            ],
        );
        let found = pack.find(7, Stage::Pixel).unwrap();
        assert_eq!((&found.code[..], found.bindings.word_count()), (&b"the pixel one"[..], 4));
        assert_eq!(pack.find(7, Stage::Quad).unwrap().bindings.word_count(), 8);
        assert_eq!(&pack.find(3, Stage::Mesh).unwrap().code[..], b"a mesh");
        assert_eq!(&pack.joined(7, Stage::Pixel).unwrap()[..], b"joined");
        assert_eq!(&pack.plain(7, Stage::Pixel).unwrap()[..], b"plain");
        assert_eq!(&pack.packed(9, Stage::Mesh).unwrap()[..], b"packed");
        assert!(pack.joined(3, Stage::Mesh).is_none() && pack.plain(3, Stage::Mesh).is_none() && pack.packed(3, Stage::Mesh).is_none() && pack.find(3, Stage::Vertex).is_none());
        assert_eq!(pack.program(3, Stage::Vertex).err().unwrap(), "no finished vertex program 0000000000000003 in the pack");
        assert!(pack.program(4, Stage::Vertex).err().unwrap().contains("that of a pixel program"));
        assert!(pack.program(5, Stage::Vertex).err().unwrap().contains("digest"));
        assert_eq!(pack.programs().count(), 6);
        // The form with one way out runs in the place of the usual one, with its bindings, unless somebody wants that; and that is behind it for a
        // driver that refuses the other.
        let [usual, other] = [false, true].map(|one_way| pack.program_in(8, Stage::Compute, one_way).unwrap());
        assert_eq!((&usual.code[..], &other.code[..]), (&b"many ways out"[..], &b"one way out"[..]));
        assert!(Arc::ptr_eq(&usual.bindings, &other.bindings));
        assert_eq!(&pack.own(8, Stage::Compute, &other.code).unwrap()[..], b"many ways out");
        assert!(pack.own(8, Stage::Compute, &usual.code).is_none() && pack.own(7, Stage::Pixel, &found.code).is_none());
        assert_eq!(&pack.program_in(7, Stage::Pixel, true).unwrap().code[..], b"the pixel one");
        // Read once, the binding data is the same one for everybody; the code outlives the pack.
        assert!(Arc::ptr_eq(&found.bindings, &pack.find(7, Stage::Pixel).unwrap().bindings));
        drop(pack);
        assert_eq!(&found.code[..], b"the pixel one");
    }

    #[test]
    fn programs_of_mods_stand_behind_the_games_own() {
        let words = |n| Data::of(PIXEL).with_words(n).written();
        let dir = std::env::temp_dir().join(format!("darner_pc_render_more_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("render.more.pack");
        let own = || pack("own", &[(1, 2, 0, words(3), b"the game's".to_vec()), (1, 2, 3, vec![], b"plain".to_vec())]);
        // (Without the file it is the same pack.)
        assert!(own().with_more(&file).program(2, Stage::Pixel).is_err());
        std::fs::write(&file, written(&[(1, 2, 0, words(5), b"another".to_vec()), (2, 2, 0, words(6), b"a mod's".to_vec()), (2, 2, 2, vec![], b"half".to_vec()), (2, 2, 3, vec![], b"its plain".to_vec())])).unwrap();
        let both = own().with_more(&file);
        let of = |hash| both.program(hash, Stage::Pixel).map(|p| (p.code.to_vec(), p.bindings.word_count()));
        assert_eq!((of(1), of(2)), (Ok((b"the game's".to_vec(), 4)), Ok((b"a mod's".to_vec(), 8))));
        assert_eq!([1, 2, 3].map(|hash| both.has(hash, Stage::Pixel)), [true, true, false]);
        assert_eq!(both.program(3, Stage::Pixel).err().unwrap(), "no finished pixel program 0000000000000003 in the pack");
        assert_eq!(both.programs().collect::<Vec<_>>(), [(1, Stage::Pixel), (2, Stage::Pixel)]);
        assert_eq!([1, 2].map(|hash| both.plain(hash, Stage::Pixel).unwrap().to_vec()), [b"plain".to_vec(), b"its plain".to_vec()]);
        assert_eq!(&both.joined(2, Stage::Pixel).unwrap()[..], b"half");
        // One that is no pack costs nobody the other.
        std::fs::write(dir.join("broken.pack"), b"nothing of the kind, but long enough").unwrap();
        assert!(own().with_more(&dir.join("broken.pack")).has(1, Stage::Pixel));
        drop(both);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_word_goes_beside_a_pack_that_came_to_harm() {
        let dir = std::env::temp_dir().join(format!("darner_pc_render_damaged_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, word) = (dir.join("render.pack"), dir.join("render.pack.damaged"));
        let bindings = || Data::of(PIXEL).with_words(3).written();
        // (The third never read, whole as it is: the fault is in what made it, and another would be the same.)
        let good = written(&[(1, 2, 0, bindings(), b"one".to_vec()), (2, 2, 0, bindings(), b"two".to_vec()), (3, 2, 0, b"VSH5 and nonsense".to_vec(), b"three".to_vec())]);
        let at = |hash: u8| HEAD + 3 * ENTRY + usize::from(hash - 1) * (bindings().len() + 3);
        let opened = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = good.clone();
            change(&mut bytes);
            std::fs::write(&file, bytes).unwrap();
            Pack::open(&file).unwrap()
        };
        let pack = opened(&|_| {});
        let codes = [1, 2].map(|hash| pack.find(hash, Stage::Pixel).unwrap().code);
        codes.iter().for_each(|code| pack.look_at(code));
        assert!(pack.program(3, Stage::Pixel).is_err() && !word.exists());
        drop((codes, pack));
        // The binding data of the second is noughts.
        let pack = opened(&|bytes| bytes[at(2)..][..bindings().len()].fill(0));
        assert!(pack.program(1, Stage::Pixel).is_ok() && !word.exists());
        assert!(pack.program(2, Stage::Pixel).err().unwrap().contains("without its tag"));
        assert!(std::fs::read_to_string(&word).unwrap().contains("pixel program 0000000000000002"));
        std::fs::remove_file(&word).unwrap();
        drop(pack);
        // Its code is: only the card says so. A code from elsewhere says nothing of this file.
        let pack = opened(&|bytes| bytes[at(3) - 3..at(3)].fill(0));
        let of = |hash| pack.find(hash, Stage::Pixel).unwrap().code;
        pack.look_at(&of(1));
        pack.look_at(&Code { map: Arc::new(Map::ours(b"two")), ..of(2) });
        assert!(!word.exists());
        pack.look_at(&of(2));
        assert!(word.exists());
        drop(pack);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "reads all of this PC's pack (`HUSTLER_TEST_PACK=<file>`)"]
    fn every_program_of_this_pcs_pack_is_as_it_was_written() {
        let pack = Pack::open(&real()).unwrap();
        let whole = |e: &&Entry| blake3::hash(&pack.map.bytes()[e.at..e.at + e.bindings + e.code]).as_bytes()[..24] == e.mark;
        let n = pack.programs.iter().filter(whole).count();
        println!("{n} of {}", pack.programs.len());
        assert_eq!(n, pack.programs.len());
    }

    #[test]
    fn a_program_of_a_folder_runs_in_the_place_of_the_packs() {
        let folder = std::env::temp_dir().join(format!("darner_pc_render_others_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let code = b"another program of the same bindings";
        std::fs::write(folder.join("0000000000000007.quad-mask-pixel.dxil"), code).unwrap();
        let words = |n| Data::of(PIXEL).with_words(n).written();
        let programs = [(7, 0, 0, words(6), b"the quad one".to_vec()), (7, 2, 0, words(3), b"the pixel one".to_vec())];
        let pack = pack("others", &programs).with_others(Some(folder.clone()));
        let quad = pack.find(7, Stage::Quad).unwrap();
        assert_eq!((&quad.code[..], quad.bindings.word_count()), (&code[..], 8));
        assert_eq!(&pack.find(7, Stage::Pixel).unwrap().code[..], b"the pixel one");
        drop((quad, pack));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_raw_form_stands_beside_the_usual_one() {
        const OF: u64 = 0x11;
        const ALONE: u64 = 0x22;
        let one = |hash: u64, code: &[u8]| (hash, 3u8, USUAL, Data::of(COMPUTE).written(), code.to_vec());
        let file = std::env::temp_dir().join(format!("hustler-raw-{}.pack", std::process::id()));
        std::fs::write(&file, written(&[one(OF, b"raw")])).unwrap();
        let both = pack("raw", &[one(OF, b"usual"), one(ALONE, b"alone")]).with_raw(&file);
        let code = |hash| both.program(hash, Stage::Compute).map(|p| p.code.to_vec());
        assert_eq!([code(OF), code(raw_of(OF)), code(ALONE)], [Ok(b"usual".to_vec()), Ok(b"raw".to_vec()), Ok(b"alone".to_vec())]);
        assert!(code(raw_of(ALONE)).is_err());
        assert!(both.any_raw() && both.has_raw(OF, Stage::Compute) && !both.has_raw(ALONE, Stage::Compute) && !both.has_raw(OF, Stage::Pixel));
        // (What is not there, or no pack, changes nothing.)
        assert!(!pack("raw-none", &[one(OF, b"usual")]).with_raw(Path::new(r"C:\there is no such pack")).any_raw());
        // (A mapped file cannot be written.)
        drop(both);
        std::fs::write(&file, [1; 64]).unwrap();
        assert!(!pack("raw-broken", &[one(OF, b"usual")]).with_raw(&file).any_raw());
        let _ = std::fs::remove_file(&file);
    }

    /// A newer usual form ([`super::super::renewed`]) stays out of the raw pack, whatever program is in that. (Ours have no raw form today; packs before had this one.)
    #[test]
    fn a_newer_program_does_not_take_the_place_of_a_raw_form() {
        const HASH: u64 = 0xf0c9_1b4d_2578_f5bf;
        const NEWER: &[u8] = include_bytes!("../../shaders/programs/f0c91b4d2578f5bf.tabled.dxil");
        // (Another program that binds the same.)
        let other = |mark: u8| {
            let mut code = NEWER.to_vec();
            code[4..20].fill(mark);
            code
        };
        let one = |code: Vec<u8>| (HASH, 3u8, USUAL, Data::of(COMPUTE).written(), code);
        let file = std::env::temp_dir().join(format!("hustler-raw-newer-{}.pack", std::process::id()));
        std::fs::write(&file, written(&[one(other(2))])).unwrap();
        let both = pack("raw-newer", &[one(other(1))]).with_raw(&file);
        let code = |hash| both.program(hash, Stage::Compute).unwrap().code.to_vec();
        assert!(code(HASH) == NEWER && code(raw_of(HASH)) == other(2));
        drop(both);
        let _ = std::fs::remove_file(&file);
    }

    /// The form that looks which surface light is from stands beside the usual code alone, with its bindings. Off, that code runs, and a program
    /// that goes by the form's name runs whatever the row says.
    #[test]
    fn the_form_of_the_same_surface_stands_beside_the_usual_one() {
        const HASH: u64 = 0xab54_55fc_6abb_804f;
        const USUALLY: &[u8] = include_bytes!("../../shaders/programs/ab5455fc6abb804f.dxil");
        const OURS: &[u8] = include_bytes!("../../shaders/programs/same-surface/ab5455fc6abb804f.dxil");
        let one = |hash: u64, code: &[u8]| (hash, 3u8, USUAL, Data { words: vec![[1, 1, 0, 3]], ..Data::of(COMPUTE) }.written(), code.to_vec());
        let named = same_surface::name_of(HASH);
        let is = |pack: &Pack, hash: u64, code: &[u8]| pack.program(hash, Stage::Compute).unwrap().code[..] == *code;
        let there = pack("same-surface", &[one(HASH, USUALLY), one(HASH ^ 1, USUALLY)]);
        assert!(there.has_same_surface(HASH) && !there.has_same_surface(HASH ^ 1) && is(&there, HASH, USUALLY) && is(&there, named, OURS));
        assert_eq!(there.program(named, Stage::Compute).unwrap().bindings, there.program(HASH, Stage::Compute).unwrap().bindings);
        // Another code, if it binds the same.
        let mut other = USUALLY.to_vec();
        *other.last_mut().unwrap() ^= 1;
        let others = pack("same-surface-other", &[one(HASH, &other)]);
        assert!(!others.has_same_surface(HASH) && is(&others, HASH, &other) && others.program(named, Stage::Compute).is_err());
        // A program of that name, in this pack or the one behind it.
        let real = || one(named, b"a program of the name");
        let beside = pack("same-surface-name", &[one(HASH, USUALLY), real()]);
        let behind = Pack { more: Some(Box::new(pack("same-surface-more", &[real()]))), ..pack("same-surface-before", &[one(HASH, USUALLY)]) };
        for pack in [beside, behind] {
            assert!(!pack.has_same_surface(HASH) && is(&pack, HASH, USUALLY) && is(&pack, named, b"a program of the name"));
        }
        // A program of a folder.
        let folder = std::env::temp_dir().join(format!("hustler-same-surface-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{HASH:016x}.compute.dxil")), b"a program of a folder").unwrap();
        let there = there.with_others(Some(folder.clone()));
        assert!(!there.has_same_surface(HASH) && is(&there, HASH, b"a program of a folder") && there.program(named, Stage::Compute).is_err());
        drop(there);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_that_is_no_pack_is_refused() {
        let good = written(&[(1, 2, 0, vec![1, 2], vec![3])]);
        assert_eq!(index(&good).unwrap().len(), 1);
        for n in 0..good.len() {
            assert!(index(&good[..n]).is_err(), "cut at {n}");
        }
        let mut huge = good.clone();
        huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(index(&huge).err().unwrap().contains("4294967295 programs"));
        let mut far = good.clone();
        far[HEAD + 16..HEAD + 24].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(index(&far).err().unwrap().contains("outside"));
        let mut stage = good;
        stage[HEAD + 8] = 5;
        assert!(index(&stage).err().unwrap().contains("stage number 5"));
        assert!(index(&written(&[(1, 2, 0, vec![], vec![]), (1, 2, 0, vec![], vec![])])).err().unwrap().contains("twice"));
        assert!(Pack::open(Path::new(r"C:\there is no such pack")).is_err());
    }

    #[test]
    fn a_pack_on_a_hard_disk_is_read_ahead_where_there_is_room() {
        assert!(has_room(1 << 30, 5 << 30) && !has_room(1 << 30, (5 << 30) - 1) && !has_room(u64::MAX, u64::MAX - 1));
        assert!(free_memory() > 0);
        // What this PC's drives are is not known here; that Windows is asked rightly is seen by an answer for the one it is on.
        let here = std::env::current_exe().unwrap();
        println!("{}: {:?}", here.display(), has_to_seek(&here));
        for drive in 'C'..='Z' {
            if let Some(seeks) = has_to_seek(Path::new(&format!(r"{drive}:\"))) {
                println!("drive {drive}: {}", if seeks { "a hard disk" } else { "no hard disk" });
            }
        }
        assert_eq!(has_to_seek(Path::new(r"C:\there is no such pack")), None);
        assert_eq!(read_through(&here).unwrap(), here.metadata().unwrap().len());
        pack("ahead", &[(1, 1, 0, Data::of(VERTEX).written(), vec![1, 2, 3])]).read_ahead_from_a_hard_disk();
    }

    /// The order the file is written in is not what the search depends on.
    #[test]
    fn a_pack_in_another_order_is_searched_as_well() {
        let programs: Vec<_> = [9u64, 2, 5, 7, 1].iter().map(|&h| (h, 1, 0, Data::of(VERTEX).written(), h.to_le_bytes().to_vec())).collect();
        let pack = pack("order", &programs);
        for h in [9u64, 2, 5, 7, 1] {
            assert_eq!(&pack.find(h, Stage::Vertex).unwrap().code[..], h.to_le_bytes());
        }
    }

    /// (a) Every program of the real pack reads, as a program of its stage, and its code is one whole container.
    #[test]
    #[ignore = "needs the pack of the game's programs"]
    fn every_finished_program_reads() {
        let began = std::time::Instant::now();
        let pack = Pack::open(&real()).unwrap();
        let opened = began.elapsed();
        let mut count = std::collections::BTreeMap::new();
        let mut refused = Vec::new();
        for (hash, stage) in pack.programs() {
            match pack.program(hash, stage) {
                Ok(p) => {
                    let len = u32::from_le_bytes(p.code[24..28].try_into().unwrap()) as usize;
                    assert!(p.code.starts_with(b"DXBC") && len == p.code.len(), "{hash:016x}");
                    *count.entry(stage).or_insert(0) += 1;
                }
                Err(e) => refused.push(e),
            }
        }
        println!("opened in {opened:?}, all read after {:?}: {count:?}; refused: {refused:?}", began.elapsed());
        assert!(refused.is_empty());
        assert_eq!(count.values().sum::<usize>(), pack.programs().count());
    }
}
