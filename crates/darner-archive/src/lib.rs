//! Every shader container of the title, out of the files of the player's own copy, before the
//! title ever ran.
//!
//! The title keeps its shaders in `shaders.rpf`. The archive's directory is not read and nothing
//! is decrypted: the shader files in it are stored as they are, and their records ([`sgd5`]) are
//! found by their marker. A few containers more lie in the executable, most of them unpacked,
//! found by the container's own magic. (The FSR and BVH libraries beside it hold some too, which
//! no list of the title's pipelines names: they are left out.)
//!
//! [`each`] reads the files in pieces, on several threads, and hands over each container once.
//! It holds one piece and one container a thread, not the file.

use std::collections::HashSet;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub use darner_shader::ShaderKind;
use darner_shader::{Container, DxilProgram, FourCC};

pub mod sgd5;

/// The archive with the title's shaders.
pub const ARCHIVE: &str = "shaders.rpf";
/// The title's executable, which holds a few more.
const EXECUTABLE: &str = "game_scarlett_master.exe";

/// Bytes a thread reads at a time.
const PIECE: u64 = 4 << 20;
/// What is read before a piece: a record's name (its length is one byte) lies before its marker.
const BEFORE: u64 = 300;
/// What is read behind a piece: enough for the numbers at a marker or a container's magic.
const BEHIND: u64 = 64;
/// The longest record or container taken for one.
const LONGEST: u64 = 64 << 20;

/// One container.
#[derive(Debug, Clone, Copy)]
pub struct Shader<'a> {
    /// What Darner knows a program by: the first 8 bytes, big endian, of its container's BLAKE3.
    pub hash: u64,
    /// Its stage, as its pipeline state part (`PSV0`) says it; `None` where nothing does.
    pub kind: Option<ShaderKind>,
    /// The engine's name of its record; `None` for a container that lies unpacked.
    pub name: Option<&'a str>,
    /// The whole container, as the title hands it to D3D12.
    pub container: &'a [u8],
    /// Its file, by its number in the list given to [`each`].
    pub file: usize,
    /// Where in the file its record's marker or, unpacked, its first byte lies.
    pub offset: u64,
}

/// What [`each`] met.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Containers, with those met more than once.
    pub met: usize,
    /// Different ones: what was handed over.
    pub handed: usize,
    /// Records whose contents do not unpack to a container: a damaged file.
    pub damaged: usize,
}

/// The files of the game folder `game` that hold containers, the archive first. An error without
/// the archive.
pub fn files(game: &Path) -> io::Result<Vec<PathBuf>> {
    let archive = game.join(ARCHIVE);
    if !archive.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("{} is not there", archive.display())));
    }
    Ok([archive, game.join(EXECUTABLE)].into_iter().filter(|path| path.is_file()).collect())
}

/// Hands every different container of `files` to `take`, on `threads` threads at once and in no
/// order. `take` may work on it at length: the reading waits for it, so memory stays small.
pub fn each(files: &[PathBuf], threads: usize, take: impl Fn(Shader<'_>) + Sync) -> io::Result<Counts> {
    let mut open = Vec::with_capacity(files.len());
    let mut pieces = Vec::new();
    for (n, path) in files.iter().enumerate() {
        let named = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
        let file = File::open(path).map_err(named)?;
        let len = file.metadata().map_err(named)?.len();
        pieces.extend((0..len.div_ceil(PIECE)).map(|p| (n, p * PIECE)));
        open.push((file, len));
    }
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let seen = Mutex::new(HashSet::new());
    let work = || {
        let mut counts = Counts::default();
        let (mut piece, mut long) = (Vec::new(), Vec::new());
        while !failed.load(Ordering::Relaxed)
            && let Some(&(n, start)) = pieces.get(next.fetch_add(1, Ordering::Relaxed))
        {
            let (file, len) = &open[n];
            let read = of_piece(file, *len, start, &mut piece, &mut long, |name, container, offset| {
                let Some(container) = container else {
                    counts.damaged += 1;
                    return;
                };
                counts.met += 1;
                let hash = hash(container.raw);
                if seen.lock().unwrap_or_else(|e| e.into_inner()).insert(hash) {
                    counts.handed += 1;
                    take(Shader { hash, kind: kind(&container), name, container: container.raw, file: n, offset });
                }
            });
            if let Err(e) = read {
                failed.store(true, Ordering::Relaxed);
                return Err(io::Error::new(e.kind(), format!("{}: {e}", files[n].display())));
            }
        }
        Ok(counts)
    };
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..threads.clamp(1, pieces.len().max(1))).map(|_| s.spawn(work)).collect();
        let mut all = Counts::default();
        for thread in threads {
            let one = thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
            all.met += one.met;
            all.handed += one.handed;
            all.damaged += one.damaged;
        }
        Ok(all)
    })
}

/// The hash Darner knows the program of `container` by.
pub fn hash(container: &[u8]) -> u64 {
    u64::from_be_bytes(*blake3::hash(container).as_bytes().first_chunk().expect("32 bytes"))
}

/// The stage of `container`. The DXIL part of the title's containers does not read as a PC program, so the stage comes from
/// the pipeline state part: a length, then that many bytes, from version 1 on with the stage at 24.
pub fn kind(container: &Container<'_>) -> Option<ShaderKind> {
    use ShaderKind::*;
    let state = container.part(FourCC::PSV0).and_then(|part| {
        let (len, info) = part.data.split_first_chunk::<4>()?;
        let info = info.get(..u32::from_le_bytes(*len) as usize)?;
        let known = [Pixel, Vertex, Geometry, Hull, Domain, Compute];
        match *info.get(24)? {
            13 => Some(Mesh),
            14 => Some(Amplification),
            n => known.get(usize::from(n)).copied(),
        }
    });
    state.or_else(|| DxilProgram::parse(container.part(FourCC::DXIL)?.data).ok().map(|p| p.kind))
}

/// The containers that begin (or whose record's marker lies) in the piece at `start`. One that
/// runs on behind the piece is read whole into `long`.
fn of_piece(
    file: &File,
    len: u64,
    start: u64,
    piece: &mut Vec<u8>,
    long: &mut Vec<u8>,
    mut found: impl FnMut(Option<&str>, Option<Container<'_>>, u64),
) -> io::Result<()> {
    let from = start.saturating_sub(BEFORE);
    let end = (start + PIECE).min(len);
    read(file, from, (end + BEHIND).min(len), piece)?;
    let mine = |at: usize| (start..end).contains(&(from + at as u64));
    for (at, n) in sgd5::headers(piece).filter(|&(at, _)| mine(at)) {
        let offset = from + at as u64;
        let record = if at + n <= piece.len() {
            sgd5::record(piece, at)
        } else if offset + n as u64 <= len {
            let from = offset.saturating_sub(BEFORE);
            read(file, from, offset + n as u64, long)?;
            sgd5::record(long, (offset - from) as usize)
        } else {
            None
        };
        // The marker's numbers agree, so this is a record: one that does not read is damage.
        let bytes = record.as_ref().and_then(sgd5::Record::unpack);
        let container = bytes.as_deref().and_then(|b| Container::parse(b).ok());
        found(record.and_then(|r| r.name), container, offset);
    }
    for at in memchr::memmem::find_iter(piece, b"DXBC").filter(|&at| mine(at)) {
        let offset = from + at as u64;
        let Some(size) = piece.get(at + 0x18..at + 0x1C) else { continue };
        let size = u64::from(u32::from_le_bytes(size.try_into().expect("4 bytes")));
        if size > LONGEST || offset + size > len {
            continue;
        }
        let bytes = if at + size as usize <= piece.len() {
            &piece[at..at + size as usize]
        } else {
            read(file, offset, offset + size, long)?;
            &long[..]
        };
        // Four letters alone prove nothing: what does not parse is no container.
        if let Ok(container) = Container::parse(bytes) {
            found(None, Some(container), offset);
        }
    }
    Ok(())
}

/// Bytes `from..to` of `file` into `into`.
fn read(file: &File, from: u64, to: u64, into: &mut Vec<u8>) -> io::Result<()> {
    into.resize((to - from) as usize, 0);
    #[cfg(windows)]
    {
        let mut done = 0;
        while done < into.len() {
            match std::os::windows::fs::FileExt::seek_read(file, &mut into[done..], from + done as u64) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => done += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    std::os::unix::fs::FileExt::read_exact_at(file, into, from)
}

#[cfg(test)]
mod tests;
