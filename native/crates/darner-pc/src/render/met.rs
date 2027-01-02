//! What the engine creates on this PC that no list has (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! The renderer comes with a list of the pipelines the game was ever seen to create, and with the PC programs they are made of. An update of the
//! game, or a corner of it nobody has been to, may bring others. Pipelines are then written into a list of this PC's own, which the step that
//! compiles before play reads too ([`super::prepare`]); a program the pack lacks (a mod's, as a rule) is kept as the engine has it: the
//! next start of `darner.exe` converts it.
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

use super::ahead::name_of;
use super::compiled::Name;
use super::created;
use super::desc::Pipeline;
use super::pack::Pack;

/// This PC's own list, and the programs: behind a tag of eight bytes each one behind its length.
pub(super) const PIPELINES: &str = "created.bin";
const PROGRAMS: &str = "programs-wanted.bin";
const PROGRAMS_TAG: &[u8; 8] = b"VICPSHD1";
/// How often what is new is looked through. (Often: a draw may want it soon.)
const OFTEN: Duration = Duration::from_millis(100);
/// The same where nothing is made at once.
const SELDOM: Duration = Duration::from_secs(2);
/// So many that no list has are made at once in a run. (After an update of the game there may be thousands: those are for the step before play.)
const AT_ONCE: u64 = 256;

/// A program's stage, by its number ([`created`]), its hash and its code as the engine has it.
type Wanted = (u8, u64, Vec<u8>);

pub(super) struct Met {
    pack: Arc<Pack>,
    new: Mutex<Vec<Arc<[u8]>>>,
    /// Programs the pack does not have: which, and those not written down yet.
    without: Mutex<(HashSet<(u8, u64)>, Vec<Wanted>)>,
    /// Pipelines the engine created; those no list had.
    created: AtomicU64,
    unheard: AtomicU64,
}

impl Met {
    pub(super) fn new(pack: Arc<Pack>) -> Met {
        Met { pack, new: Mutex::default(), without: Mutex::default(), created: AtomicU64::new(0), unheard: AtomicU64::new(0) }
    }

    /// The engine created a pipeline. `words`: as it is written down ([`created`]).
    pub(super) fn pipeline(&self, words: &Arc<[u8]>) {
        self.created.fetch_add(1, Relaxed);
        self.new.lock().unwrap_or_else(PoisonError::into_inner).push(words.clone());
    }

    /// One with this program.
    pub(super) fn program(&self, stage: u8, hash: u64, code: &[u8]) {
        if created::stage(stage).is_some_and(|s| self.pack.has(hash, s)) {
            return;
        }
        let mut w = self.without.lock().unwrap_or_else(PoisonError::into_inner);
        if w.0.insert((stage, hash)) {
            tracing::info!("PC renderer: the pack does not have program {hash:016x} (stage {stage}), which the engine makes a pipeline of");
            w.1.push((stage, hash, code.to_vec()));
        }
    }

    /// `DARNER_PC_RENDER_MET_AHEAD=0`: what no list has is only written down, and compiled when a draw wants it.
    pub(super) fn makes_at_once() -> bool {
        let on = std::env::var("DARNER_PC_RENDER_MET_AHEAD").map_or(true, |v| v.trim() != "0");
        if !on {
            tracing::info!("PC renderer: a pipeline that no list has is compiled when a draw wants it (DARNER_PC_RENDER_MET_AHEAD=0)");
        }
        on
    }

    /// Writes down what is new, into `folder`, until the process ends. `lists`: those there are, with this PC's own. `make` has the pipeline of one that no
    /// list had made beside the game (`None`: nobody does): nothing has compiled it, and a draw that comes first waits for all of that (442 ms for one in play).
    pub(super) fn work(&self, folder: &Path, lists: &[PathBuf], make: Option<&dyn Fn(&Pipeline)>) {
        // SAFETY: a plain call on the thread itself.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        let _ = HERE.set(folder.join(PIPELINES));
        match Book::open(folder, lists) {
            Ok(mut book) => loop {
                self.look(&mut book, make.unwrap_or(&|_| ()));
                std::thread::sleep(if make.is_some() { OFTEN } else { SELDOM });
            },
            Err(why) => {
                tracing::warn!(why, "PC renderer: pipelines of this PC's own are not written down");
                loop {
                    self.new.lock().unwrap_or_else(PoisonError::into_inner).clear();
                    std::thread::sleep(OFTEN);
                }
            }
        }
    }

    fn look(&self, book: &mut Book, make: &dyn Fn(&Pipeline)) {
        let new = std::mem::take(&mut *self.new.lock().unwrap_or_else(PoisonError::into_inner));
        for of in new.iter().filter_map(|words| book.pipeline(words)) {
            if self.unheard.fetch_add(1, Relaxed) < AT_ONCE {
                make(&of);
            }
        }
        let programs = std::mem::take(&mut self.without.lock().unwrap_or_else(PoisonError::into_inner).1);
        programs.iter().for_each(|(_, hash, code)| book.program(*hash, code));
    }

    pub(super) fn line(&self) -> String {
        let without = self.without.lock().unwrap_or_else(PoisonError::into_inner).0.len();
        format!("{} pipelines created, {} of them in no list so far, {without} programs not in the pack", self.created.load(Relaxed), self.unheard.load(Relaxed))
    }
}

/// Where this run writes its list.
static HERE: OnceLock<PathBuf> = OnceLock::new();
/// More than that is no list that grew by what a player met.
const MOST: u64 = 8 << 20;

/// This PC's own list as it stands, for the zip of logs: hashes of programs and their states. (The programs themselves lie in another file, which
/// nobody is given.)
pub(crate) fn here() -> Option<Vec<u8>> {
    read(HERE.get()?)
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let small = std::fs::metadata(path).is_ok_and(|m| m.len() <= MOST);
    small.then(|| std::fs::read(path).ok()).flatten().filter(|list| list.starts_with(created::TAG))
}

/// The files, and what stands in them.
struct Book {
    pipelines: File,
    known: HashSet<Name>,
    /// (There is none before there is a program to write.)
    programs: (PathBuf, HashSet<u64>),
}

impl Book {
    fn open(folder: &Path, lists: &[PathBuf]) -> Result<Book, String> {
        let path = folder.join(PIPELINES);
        let of = |e: std::io::Error| format!("{}: {e}", path.display());
        std::fs::create_dir_all(folder).map_err(of)?;
        let mut known = HashSet::new();
        for list in lists.iter().filter(|l| **l != path && l.exists()) {
            known.extend(created::pipelines(list)?.iter().map(|p| name_of(p, false)));
        }
        let mut pipelines = OpenOptions::new().write(true).create(true).truncate(false).open(&path).map_err(of)?;
        let have = std::fs::read(&path).map_err(of)?;
        // (A list that is none, or the last of it cut short, is written over.)
        let whole = created::list(&have).map_or(0, |(all, whole)| {
            known.extend(all.iter().map(|p| name_of(p, false)));
            whole
        });
        pipelines.set_len(whole as u64).and_then(|()| pipelines.seek(SeekFrom::End(0))).map_err(of)?;
        if whole == 0 {
            pipelines.write_all(created::TAG).map_err(of)?;
        }
        Ok(Book { pipelines, known, programs: (folder.join(PROGRAMS), HashSet::new()) })
    }

    /// The pipeline, if it is in no list. Then it is in this one from now on.
    fn pipeline(&mut self, words: &[u8]) -> Option<Pipeline> {
        let of = created::pipeline(words).ok()?;
        if !self.known.insert(name_of(&of, false)) {
            return None;
        }
        let mut record = (words.len() as u32).to_le_bytes().to_vec();
        record.extend(words);
        // (Not written: the next run meets it anew.)
        let _ = self.pipelines.write_all(&record);
        Some(of)
    }

    fn program(&mut self, hash: u64, code: &[u8]) {
        let (path, known) = &mut self.programs;
        if known.is_empty() {
            known.extend(programs(path).into_iter().map(|c| created::hash(&c)));
        }
        if !known.insert(hash) {
            return;
        }
        let written = OpenOptions::new().append(true).create(true).open(&path).and_then(|mut f| {
            let mut record = if f.metadata()?.len() == 0 { PROGRAMS_TAG.to_vec() } else { Vec::new() };
            record.extend((code.len() as u32).to_le_bytes());
            record.extend(code);
            f.write_all(&record)
        });
        if let Err(e) = written {
            tracing::warn!("PC renderer: {}: {e}", path.display());
        }
    }
}

/// The programs a file has.
fn programs(path: &Path) -> Vec<Vec<u8>> {
    let have = std::fs::read(path).unwrap_or_default();
    let Some(mut rest) = have.strip_prefix(PROGRAMS_TAG) else { return Vec::new() };
    let mut all = Vec::new();
    while let Some((len, behind)) = rest.split_first_chunk::<4>()
        && let Some((code, more)) = behind.split_at_checked(u32::from_le_bytes(*len) as usize)
    {
        all.push(code.to_vec());
        rest = more;
    }
    all
}

#[cfg(test)]
mod tests {
    use super::super::compiled::tests::folder;
    use super::super::pack::tests::pack;
    use super::*;

    fn compute(hash: u64) -> Arc<[u8]> {
        let mut words = vec![1, 5];
        words.extend(hash.to_le_bytes());
        words.push(0);
        words.into()
    }

    #[test]
    fn a_zip_gets_the_list_and_nothing_else() {
        let folder = folder("met-read");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(PIPELINES);
        assert_eq!(read(&path), None);
        std::fs::write(&path, b"another file").unwrap();
        assert_eq!(read(&path), None);
        // Read while the game still has it open to write.
        std::fs::remove_file(&path).unwrap();
        let mut book = Book::open(&folder, &[]).unwrap();
        assert!(book.pipeline(&compute(7)).is_some());
        let list = read(&path).unwrap();
        assert!(list.starts_with(created::TAG) && list.len() > created::TAG.len());
        drop(book);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_what_no_list_has_is_written_down() {
        let folder = folder("met");
        std::fs::create_dir_all(&folder).unwrap();
        // One the renderer came with.
        let came = folder.join("came.pipelines");
        let mut list = created::TAG.to_vec();
        list.extend((compute(1).len() as u32).to_le_bytes());
        list.extend(&*compute(1));
        std::fs::write(&came, &list).unwrap();
        let own = folder.join(PIPELINES);
        let lists = [came, own.clone(), folder.join("there is none")];
        let hashes = || created::pipelines(&own).unwrap().iter().map(|p| p.compute.unwrap()).collect::<Vec<_>>();
        let made = std::cell::RefCell::new(Vec::new());
        let there = Arc::new(pack("met", &[(7, 3, 0, Vec::new(), Vec::new())]));
        let run = |of: &[u64], code: &[(u8, u64, &[u8])]| {
            let met = Met::new(there.clone());
            let mut book = Book::open(&folder, &lists).unwrap();
            made.borrow_mut().clear();
            let make = |of: &Pipeline| made.borrow_mut().push(of.compute.unwrap());
            for &hash in of {
                met.pipeline(&compute(hash));
                met.look(&mut book, &make);
            }
            code.iter().for_each(|(stage, hash, code)| met.program(*stage, *hash, code));
            met.look(&mut book, &make);
            met.line()
        };
        let line = run(&[1, 2, 3, 2], &[]);
        assert!(line.starts_with("4 pipelines created, 2 of them in no list so far, 0 programs"), "{line}");
        assert_eq!(hashes(), [2, 3]);
        // Those are made at once, each of them once.
        assert_eq!(*made.borrow(), [2, 3]);
        // The next run ended in the middle of a record.
        let have = std::fs::read(&own).unwrap();
        std::fs::write(&own, &have[..have.len() - 1]).unwrap();
        // The pack has compute program 7, and none like these: each is kept once, in all runs.
        let (a, b) = (created::hash(b"one"), created::hash(b"another"));
        let line = run(&[2, 3, 4], &[(5, 7, b"has it"), (5, a, b"one"), (5, a, b"one"), (0, b, b"another")]);
        assert!(line.starts_with("3 pipelines created, 2 of them in no list so far, 2 programs"), "{line}");
        assert_eq!(hashes(), [2, 3, 4]);
        assert_eq!(*made.borrow(), [3, 4]);
        run(&[], &[(5, a, b"one")]);
        assert_eq!(programs(&folder.join(PROGRAMS)), [b"one".to_vec(), b"another".to_vec()]);
        // Something else under its name.
        std::fs::write(&own, b"something else").unwrap();
        run(&[5], &[]);
        assert_eq!(hashes(), [5]);
        // After an update of the game there are too many for that.
        run(&(100..100 + 2 * AT_ONCE).collect::<Vec<_>>(), &[]);
        assert_eq!((made.borrow().len() as u64, hashes().len() as u64), (AT_ONCE, 1 + 2 * AT_ONCE));
    }
}
