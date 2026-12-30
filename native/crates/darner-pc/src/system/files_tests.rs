use super::*;
use std::path::PathBuf;

/// A folder of a test's own, which goes with it.
pub(in crate::system) struct Folder(pub(in crate::system) PathBuf);
impl Folder {
    pub(in crate::system) fn new(name: &str) -> Folder {
        let folder = std::env::temp_dir().join(format!("hustler-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Folder(folder)
    }

    /// Makes a file of these bytes and opens it as the engine does.
    pub(in crate::system) fn file(&self, name: &str, bytes: &[u8]) -> &'static GameFile {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        open_at(&path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A file whose copy in memory is another than what the drive has: `kept` is what reads get, `drive` what is there past Windows' memory.
pub(in crate::system) fn went_bad(kept: &Path, drive: &Path) -> &'static File {
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let mut file = File::open(&wide(kept), &format!("g:\\{}", kept.file_name().unwrap().to_string_lossy())).unwrap();
    file.path = wide(drive).into();
    Box::leak(Box::new(file))
}

/// Any part of a file is had from the drive as it is from memory, and what is behind its end is not.
#[test]
fn the_drive_gives_the_same_bytes() {
    let folder = Folder::new("drive");
    let all = bytes(20_000, 3);
    let file = folder.file("a.bin", &all).file();
    for (at, n) in [(0, 20_000), (0, 1), (4096, 4096), (4095, 2), (5000, 9001), (19_999, 1)] {
        assert_eq!(file.from_drive(at, n).unwrap(), all[at as usize..][..n], "{at} {n}");
    }
    for (at, n) in [(19_999, 2), (20_000, 1), (16_384, 4096), (40_960, 10)] {
        assert!(file.from_drive(at, n).is_err(), "{at} {n}");
    }
}

pub(in crate::system) fn open_at(path: &Path) -> &'static GameFile {
    let there: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let name = format!("g:\\{}", path.file_name().unwrap().to_string_lossy());
    Box::leak(Box::new(GameFile::new(File::open(&there, &name).unwrap()).unwrap()))
}

/// The threads that read, for all tests.
pub(in crate::system) fn threads() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| reads::install(3, None).unwrap());
}

/// Bytes that are not alike.
pub(in crate::system) fn bytes(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    let next = || {
        x = x.wrapping_mul(0x9E37_79B1).rotate_left(13) ^ 0x5bd1_e995;
        (x >> 7) as u8
    };
    std::iter::repeat_with(next).take(n).collect()
}

/// A zlib stream that says these bytes as they are.
pub(in crate::system) fn stream(bytes: &[u8]) -> Vec<u8> {
    let mut all = vec![0x78, 0x01];
    let mut parts = bytes.chunks(0xFFFF).peekable();
    while let Some(part) = parts.next() {
        all.push(u8::from(parts.peek().is_none()));
        all.extend_from_slice(&(part.len() as u16).to_le_bytes());
        all.extend_from_slice(&(!(part.len() as u16)).to_le_bytes());
        all.extend_from_slice(part);
    }
    let (a, b) = bytes.iter().fold((1u32, 0u32), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65521;
        (a, (b + a) % 65521)
    });
    all.extend_from_slice(&(b << 16 | a).to_be_bytes());
    all
}

/// A packed file of these blocks: each one's kind, and what it says.
pub(in crate::system) fn packed(blocks: &[(u64, Vec<u8>)]) -> Vec<u8> {
    let head = BEFORE + (blocks.len() + 1) * 8 + 16;
    let (mut place, mut first) = (head.next_multiple_of(STEP as usize), 0usize);
    let (mut words, mut data) = (Vec::new(), Vec::new());
    for (kind, says) in blocks {
        assert!(says.len().is_multiple_of(PART as usize));
        let stored = if *kind == 0 { says.clone() } else { stream(says) };
        let room = stored.len().next_multiple_of(STEP as usize);
        let unused = if *kind == 0 { 0 } else { (room - stored.len()) as u64 };
        words.push(place as u64 / STEP | kind << 26 | (first as u64 / PART) << 30 | unused << 52);
        data.resize(place, 0);
        data.extend_from_slice(&stored);
        place += room;
        first += says.len();
    }
    words.push(place as u64 / STEP | (first as u64 / PART) << 30);
    data.resize(place, 0);
    data[..4].copy_from_slice(PACKED);
    data[4..8].copy_from_slice(&(words.len() as u32).to_le_bytes());
    data[8..16].copy_from_slice(&(first as u64).to_le_bytes());
    for (i, word) in words.iter().enumerate() {
        data[BEFORE + i * 8..BEFORE + i * 8 + 8].copy_from_slice(&word.to_le_bytes());
    }
    let first_bytes = BEFORE + words.len() * 8;
    data[first_bytes..first_bytes + 16].copy_from_slice(b"behind its table");
    data
}

#[test]
fn the_folder_for_photos_can_always_be_listed() {
    let home = std::env::temp_dir().join(format!("darner_listed_{}", std::process::id()));
    let storage = home.join("storage");
    KEPT.set(storage.to_string_lossy().into_owned()).unwrap();
    let list = |folder: &Path| {
        let name: Vec<u16> = folder.join("*").as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a structure of numbers, and room for the answer.
        let mut about: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
        let found = first_in(name.as_ptr(), &mut about);
        let why = io::Error::last_os_error().raw_os_error();
        if found == INVALID_HANDLE_VALUE {
            return Err(why);
        }
        // SAFETY: its own.
        unsafe { windows_sys::Win32::Storage::FileSystem::FindClose(found) };
        Ok(about.cFileName[0])
    };
    assert!(!storage.exists());
    assert_eq!(list(&storage), Ok(u16::from(b'.')));
    assert!(storage.is_dir());
    // Another is not made, and the engine can ask why it cannot be listed (3: there is no such path).
    assert_eq!(list(&home.join("other")), Err(Some(3)));
    assert!(!home.join("other").exists());
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_path_goes_to_its_drive() {
    let drives = [Drive::new(b'g', Path::new(r"C:\a game")), Drive::new(b't', Path::new(r"D:\while\"))];
    let real = |path: &str| String::from_utf16(&real(&drives, r"G:\Darner\data\storage", &spelled(path))).unwrap();
    assert_eq!(real("g:/common/data.meta"), r"C:\a game\common\data.meta");
    assert_eq!(real(r"G:\one\two"), r"C:\a game\one\two");
    assert_eq!(real("G://settings/"), r"C:\a game\settings\");
    assert_eq!(real("xg:/xbs_splash.png"), r"C:\a game\xbs_splash.png");
    assert_eq!(real("g:"), r"C:\a game\");
    assert_eq!(real("/??/T:"), r"D:\while\");
    assert_eq!(real(r"\??\t:\x.tmp"), r"D:\while\x.tmp");
    assert_eq!(real("/?/T:"), r"D:\while\");
    assert_eq!(real(r"\\?\g:\x"), r"C:\a game\x");
    // A drive of the player's may have the same letter: what the game keeps there is where it was told.
    assert_eq!(real(r"G:\Darner\data\storage\settings/settings.xml"), r"G:\Darner\data\storage\settings\settings.xml");
    assert_eq!(real(r"g:\darner\data\STORAGE"), r"g:\darner\data\STORAGE");
    // (It is told of it with this start, or it would take the drive for its own.)
    assert_eq!(real(r"\\?\G:\Darner\data\storage\settings/settings.xml"), r"G:\Darner\data\storage\settings\settings.xml");
    assert_eq!(real(r"\\?\G:\Darner\data\storage"), r"G:\Darner\data\storage");
    assert_eq!(real(r"G:\Darner\data\storages\x"), r"C:\a game\Darner\data\storages\x");
    assert_eq!(real(r"G:\Darner"), r"C:\a game\Darner");
    // What is on none of them stays as it is.
    assert_eq!(real("D:/LocalDumps"), r"D:\LocalDumps");
    assert_eq!(real("a name.txt"), "a name.txt");
    assert_eq!(real(""), "");
}

/// A file that is not packed is read as it is, in pieces if it is long, and not beyond its end.
#[test]
fn a_plain_file_is_read_anywhere() {
    threads();
    let folder = Folder::new("plain");
    let says = bytes(70_000, 7);
    let file = folder.file("Plain.DAT", &says);
    assert_eq!((file.bytes, &*file.file.name, &file.mark[..]), (70_000, "g:\\plain.dat", &says[..16]));
    assert!(file.time > 0 && file.table().is_empty());
    let mut out = vec![0; 30_001];
    read(file, 12_345, out.as_mut_ptr(), 30_001);
    assert_eq!(out, says[12_345..42_346]);
    assert_eq!(file.reads(0, 0, 70_000).unwrap().len(), 1);
    assert!(file.reads(1, 0, 70_000).is_none());
    assert!(file.reads(70_000, 0, 0).unwrap().is_empty());
}

#[test]
fn a_read_past_the_end_fills_out_with_noughts() {
    threads();
    let folder = Folder::new("past-end");
    let file = folder.file("short.dat", &bytes(64, 3));
    let mut out = vec![0xCCu8; 16];
    read(file, 64, out.as_mut_ptr(), 16);
    assert!(out.iter().all(|&b| b == 0), "expected zeroes, got {out:?}");
}

/// Of a packed one, the bytes asked for come out of its blocks.
#[test]
fn a_packed_file_is_read_by_its_blocks() {
    threads();
    let folder = Folder::new("packed");
    let parts = [(0, bytes(8192, 1)), (8, bytes(12_288, 2)), (10, bytes(4096, 3)), (0, bytes(4096, 4)), (0, bytes(16_384, 5)), (8, bytes(131_072, 6))];
    let says: Vec<u8> = parts.iter().flat_map(|(_, says)| says.clone()).collect();
    let file = folder.file("packed.bin", &packed(&parts));
    assert_eq!((file.bytes, file.table().len(), &file.mark), (says.len() as u64, 7, b"behind its table"));
    let get = |at: usize, n: usize| {
        let mut out = vec![0xCC; n];
        read(file, at as u64, out.as_mut_ptr(), n as u32);
        out
    };
    assert_eq!(get(0, says.len()), says);
    // How it begins is what its first block says. (What stands behind its table is something else.)
    assert_eq!(get(0, 16), says[..16]);
    // One packed block, and two that are not with what is between them.
    assert_eq!(get(8192, 12_288), says[8192..20_480]);
    assert_eq!(get(100, 8092 + 12_288 + 4096 + 50), says[100..24_626]);
    assert_eq!(get(24_600, 5000), says[24_600..29_600]);
    let count = |at: u64, n: u64| file.reads(at, 0, n).map(|reads| reads.len());
    assert_eq!((count(0, says.len() as u64), count(8192, 12_288), count(24_600, 5000)), (Some(6), Some(1), Some(2)));
    // A packed one can only be had whole, and there is nothing behind the last one.
    assert_eq!((count(8192, 100), count(9000, 11_480), count(0, says.len() as u64 + 1)), (None, None, None));
}

#[test]
fn a_file_with_a_table_beyond_its_end_is_not_opened() {
    let folder = Folder::new("broken");
    let path = folder.0.join("broken.bin");
    let mut all = PACKED.to_vec();
    all.extend_from_slice(&1000u32.to_le_bytes());
    all.resize(600, 0);
    std::fs::write(&path, all).unwrap();
    let there: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    assert!(GameFile::new(File::open(&there, "").unwrap()).is_err());
}

/// Many files at once, by several threads: each one's place gets its file, and who waits is told once.
#[test]
fn many_files_are_opened_at_once() {
    use windows_sys::Win32::System::Threading::CreateEventW;
    let folder = Folder::new("many");
    for i in 0..6 {
        std::fs::write(folder.0.join(format!("{i}.x")), vec![i as u8; 100 + i]).unwrap();
    }
    let names: Vec<_> = (0..8).map(|i| std::ffi::CString::new(folder.0.join(format!("{i}.x")).to_str().unwrap()).unwrap()).collect();
    let paths: Vec<*const c_char> = names.iter().map(|name| name.as_ptr()).chain([std::ptr::null()]).collect();
    // SAFETY: an event of this test's.
    let done = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    let left = Left { parts: std::sync::atomic::AtomicU32::new(3 | 0x8000_0000), _0: 0, done };
    let mut files = [std::ptr::dangling::<GameFile>(); 9];
    let there = files.as_mut_ptr() as usize;
    std::thread::scope(|scope| {
        for (i, paths) in paths.chunks(3).enumerate() {
            let many = Many { _0: [0; 4], paths: paths.as_ptr(), count: 3, left: &left, first: i * 3, files: there as *mut _ };
            let many = &raw const many as usize;
            assert_eq!(scope.spawn(move || open_many(many as *const Many)).join().unwrap(), 1);
        }
    });
    assert_eq!(left.parts.load(Relaxed), 0x8000_0000);
    // SAFETY: the event, and files that were opened for good.
    unsafe {
        assert_eq!(windows_sys::Win32::System::Threading::WaitForSingleObject(done, 0), 0);
        for (i, file) in files.iter().enumerate() {
            assert_eq!(file.as_ref().map(|file| file.bytes), (i < 6).then_some(100 + i as u64), "{i}");
        }
        CloseHandle(done);
    }
}

/// Every file of the game's can be opened, and a block of every kind in it be read.
#[test]
#[ignore = "needs the game's folder (HUSTLER_TEST_GAME)"]
fn the_games_own_files_can_be_read() {
    threads();
    let mut folders = vec![PathBuf::from(std::env::var("HUSTLER_TEST_GAME").unwrap())];
    let (mut files, mut blocks, mut bytes) = (0, [0; 16], 0);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap()) {
            if entry.file_type().unwrap().is_dir() {
                folders.push(entry.path());
                continue;
            }
            let file = open_at(&entry.path());
            files += 1;
            let table = file.table();
            let step = (table.len() / 150).max(1);
            for i in (0..table.len().saturating_sub(1)).step_by(step) {
                let block = Block::between(table[i], table[i + 1]);
                let mut out = vec![0; block.bytes as usize];
                let reads = file.reads(block.first, out.as_mut_ptr() as usize, block.bytes).unwrap();
                assert!(block.packing.is_some() && reads.len() == usize::from(block.bytes != 0), "{} block {i}: {block:?}", file.file.name);
                assert!(reads::now(reads), "{} block {i}: {block:?}", file.file.name);
                blocks[(table[i] >> 26 & 0xF) as usize] += 1;
                bytes += out.len();
            }
        }
    }
    println!("{files} files, blocks by kind {blocks:?}, {} MiB", bytes >> 20);
    assert!(files > 100 && blocks[8] > 1000 && blocks[1] > 100 && blocks[7] > 10);
}

/// Blocks of the game's files that lie one behind the other are the same whether many are asked for at once or each by itself.
#[test]
#[ignore = "needs the game's folder (HUSTLER_TEST_GAME)"]
fn the_games_own_files_are_the_same_read_together() {
    const LINE: usize = 64;
    threads();
    let mut folders = vec![PathBuf::from(std::env::var("HUSTLER_TEST_GAME").unwrap())];
    let (mut lines, mut blocks, before) = (0, 0, reads::together());
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap()) {
            if entry.file_type().unwrap().is_dir() {
                folders.push(entry.path());
                continue;
            }
            let file = open_at(&entry.path());
            let table = file.table();
            let count = table.len().saturating_sub(1);
            for first in (0..count.saturating_sub(LINE)).step_by((count / 4).max(LINE)) {
                let line: Vec<Block> = (first..first + LINE).map(|i| Block::between(table[i], table[i + 1])).collect();
                let read = |out: &mut [Vec<u8>], at_once: bool| {
                    let all = line.iter().zip(out).flat_map(|(block, out)| file.reads(block.first, out.as_mut_ptr() as usize, block.bytes).unwrap());
                    if at_once { reads::now(all.collect()) } else { all.collect::<Vec<_>>().into_iter().all(|one| reads::now(vec![one])) }
                };
                let mut out = [(); 2].map(|()| line.iter().map(|block| vec![1; block.bytes as usize]).collect::<Vec<_>>());
                assert!(read(&mut out[0], false) && read(&mut out[1], true), "{} from block {first} on", file.file.name);
                assert!(out[0] == out[1], "{} from block {first} on", file.file.name);
                (lines, blocks) = (lines + 1, blocks + LINE);
            }
        }
    }
    let together = reads::together() - before;
    println!("{lines} lines of {LINE} blocks, {together} of {blocks} blocks read together with the one before");
    assert!(lines > 50 && together > 0);
}

/// What a mod's own `NtReadFile` found: how many reads, and how many of them had not ended when Windows answered.
static SEEN: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static WINDOWS_OWN: AtomicU64 = AtomicU64::new(0);
/// Reads of this many bytes are the test's.
const ODD: u32 = 40_961;

type NtRead = unsafe extern "system" fn(HANDLE, HANDLE, usize, usize, *mut [usize; 2], *mut u8, u32, *const i64, *const u32) -> i32;

/// As mods do it: changes what was read, if it is there.
unsafe extern "system" fn mods_own(
    file: HANDLE, event: HANDLE, apc: usize, with: usize, status: *mut [usize; 2], out: *mut u8, bytes: u32, at: *const i64, key: *const u32,
) -> i32 {
    // SAFETY: Windows' function, called as it was to be; `out` has what it says was read.
    unsafe {
        let own: NtRead = std::mem::transmute(WINDOWS_OWN.load(Relaxed) as usize);
        let answer = own(file, event, apc, with, status, out, bytes, at, key);
        if bytes == ODD {
            SEEN[0].fetch_add(1, Relaxed);
            if answer == 0 {
                out.write(!out.read());
            } else {
                SEEN[1].fetch_add(1, Relaxed);
            }
        }
        answer
    }
}

/// Every read has ended when Windows answers: the reading thread has waited itself, none of Windows' own did. A mod can change what was read then.
#[test]
fn a_read_ends_before_windows_answers() {
    use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
    let folder = Folder::new("mods-reads");
    let all = bytes(ODD as usize * 64, 77);
    let path = folder.0.join("a.bin");
    std::fs::write(&path, &all).unwrap();
    let there: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let file = File::open(&there, "g:\\a.bin").unwrap();
    let slot = crate::mods::file_reads::slot().expect("kernelbase.dll reads by NtReadFile");
    let put = |to: usize| {
        let mut was = 0;
        // SAFETY: one word of a library's import table, which no thread sees half written.
        unsafe {
            assert_ne!(VirtualProtect(slot.cast(), 8, PAGE_READWRITE, &mut was), 0);
            let old = (*slot.cast::<AtomicU64>()).swap(to as u64, Relaxed);
            VirtualProtect(slot.cast(), 8, was, &mut was);
            old as usize
        }
    };
    // SAFETY: a plain read of that word.
    WINDOWS_OWN.store(unsafe { slot.read() } as u64, Relaxed);
    let own = put(mods_own as *const () as usize);
    let right = std::thread::scope(|threads| {
        let readers: Vec<_> = (0..8usize)
            .map(|lane| {
                let (file, all) = (&file, &all);
                threads.spawn(move || {
                    (lane..64).step_by(8).all(|i| {
                        let (at, mut out) = (i * ODD as usize, vec![0; ODD as usize]);
                        file.read(at as u64, &mut out).unwrap();
                        out[0] == !all[at] && out[1..] == all[at + 1..at + ODD as usize]
                    })
                })
            })
            .collect();
        readers.into_iter().all(|reader| reader.join().unwrap())
    });
    put(own);
    assert!(right, "changed, each at its own place");
    assert_eq!([SEEN[0].load(Relaxed), SEEN[1].load(Relaxed)], [64, 0]);
    // Behind the end there is nothing, and a read over the end says so.
    assert_eq!(file.some(all.len() as u64, &mut [0; 8]).unwrap(), 0);
    assert_eq!(file.read(all.len() as u64 - 4, &mut [0; 8]).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    // As many handles as there were reads at once, and all of them are free again.
    assert!((1..=8).contains(&file.free.lock().unwrap().len()));
}
