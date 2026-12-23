//! Takes the title's trackers off the vehicle the player is in (Remove tracker, and every
//! vehicle the trainer spawns). A vehicle's items come from its id: their count at +0x304,
//! their pointers at +0x308; an item's key at +0x20 and its handle at +0xc of the object at
//! +0x10. An item is taken off with (items, handle), and the title told with (items + 0x10,
//! vehicle, 0xb, items + 0x60). Which item keys are trackers the title keeps in its type
//! objects (one of two vtables; the key at +8, the type at +0xc), so they are looked for in
//! its memory once, on a thread of our own. Every place is the one 1.0.2.1 has and is used
//! only once its code bytes match.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use super::direct::{base, code_at, plausible, read};

const VEHICLE_ITEMS: usize = 0x4e6_8150;
const VEHICLE_ITEMS_CODE: &str = "89 C8 25 00 00 3E 00 3D 00 00 04 00 75";
const REMOVE_ITEM: usize = 0x46_91a0;
const REMOVE_ITEM_CODE: &str = "41 57 41 56 41 55 41 54 56 57 55 53 48 83 EC 68 44 8B A1 04 03 00 00";
const ITEMS_CHANGED: usize = 0x82_c970;
const ITEMS_CHANGED_CODE: &str = "55 41 57 41 56 41 55 41 54 56 57 53 B8 38 10 00 00 E8";
/// The function that records the vehicle the player is in; the global it records it in is
/// named 12 bytes in (`lea rcx, [global]`).
const PLAYER_VEHICLE_FN: usize = 0xca_4de0;
const PLAYER_VEHICLE_CODE: &str = "56 57 48 83 EC 38 48 89 CE 48 8D 0D ?? ?? ?? ?? 48 89 F2 E8";
/// The type objects' vtables.
const TYPE_VTABLES: [usize; 2] = [0x63e_2240, 0x63e_21f0];
/// The type of an advanced tracker.
const TRACKER_TYPE: u32 = 0x8c57_0222;
const ITEM_COUNT_AT: usize = 0x304;
const ITEMS_AT: usize = 0x308;

/// Whether the code matched (0 not checked, 1 yes, 2 no).
static OK: AtomicU8 = AtomicU8::new(0);
/// The tracker item keys, once found.
static KEYS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static LOOKING: AtomicBool = AtomicBool::new(false);
/// The counts last logged (so that a retry logs only what changed).
static LAST_SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

fn ok() -> bool {
    if OK.load(Ordering::Relaxed) == 0 && base() != 0 {
        let good = code_at(VEHICLE_ITEMS, VEHICLE_ITEMS_CODE)
            && code_at(REMOVE_ITEM, REMOVE_ITEM_CODE)
            && code_at(ITEMS_CHANGED, ITEMS_CHANGED_CODE)
            && code_at(PLAYER_VEHICLE_FN, PLAYER_VEHICLE_CODE);
        OK.store(if good { 1 } else { 2 }, Ordering::Relaxed);
        tracing::info!(matched = good, "trainer: tracker removal");
    }
    OK.load(Ordering::Relaxed) == 1
}

/// The vehicle the player is in (the title's object), else none.
fn player_vehicle() -> Option<usize> {
    let at = base() + PLAYER_VEHICLE_FN + 9;
    let global = (at + 7).wrapping_add_signed(read::<i32>(at + 3)? as isize);
    read::<usize>(global).filter(|&v| plausible(v))
}

/// Whether the tracker keys are known; if not, a look for them is started (on its own
/// thread, a few seconds) unless one runs.
pub(super) fn keys_known() -> bool {
    if !KEYS.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        return true;
    }
    if !LOOKING.swap(true, Ordering::AcqRel) {
        let b = base();
        let _ = std::thread::Builder::new().name("darner-tracker-types".into()).spawn(move || {
            let started = std::time::Instant::now();
            let (keys, scanned, whole) = find_keys(b);
            tracing::info!(
                found = keys.len(),
                mb = scanned >> 20,
                ms = started.elapsed().as_millis() as u64,
                whole,
                "trainer: tracker item types looked for"
            );
            *KEYS.lock().unwrap_or_else(|e| e.into_inner()) = keys;
            LOOKING.store(false, Ordering::Release);
        });
    }
    false
}

/// How long a look for the tracker types may take.
const LOOK_FOR: std::time::Duration = std::time::Duration::from_secs(45);

/// Every type object in the title's read-write memory that is a tracker's: its key; and how
/// many bytes were read, and whether all of it was (not stopped at [`LOOK_FOR`]). Memory
/// that is the graphics card's (write-combined or uncached, very slow to read) and guard
/// pages are left out.
fn find_keys(b: usize) -> (Vec<u32>, u64, bool) {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_IMAGE, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOCACHE, PAGE_READWRITE, PAGE_WRITECOMBINE, VirtualQuery,
    };
    let started = std::time::Instant::now();
    let mut scanned = 0u64;
    let vtables = TYPE_VTABLES.map(|v| (b + v) as u64);
    let mut keys = Vec::new();
    let mut buf = vec![0u64; (1 << 20) / 8 + 2];
    let own = buf.as_ptr() as usize;
    let mut at = 0x10000usize;
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a query of our own address space.
    while at < 0x7fff_ffff_0000 && unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0 {
        let (start, end) = (info.BaseAddress as usize, info.BaseAddress as usize + info.RegionSize);
        if end <= at {
            break;
        }
        at = end;
        if info.State != MEM_COMMIT
            || info.Type == MEM_IMAGE
            || info.Protect & 0xff != PAGE_READWRITE
            || info.Protect & (PAGE_GUARD | PAGE_NOCACHE | PAGE_WRITECOMBINE) != 0
            || (start..end).contains(&own)
        {
            continue;
        }
        if started.elapsed() > LOOK_FOR {
            return (keys, scanned, false);
        }
        let mut from = start;
        while from < end {
            let want = (end - from).min((1 << 20) + 16);
            let got = read_into(from, &mut buf, want);
            scanned += got as u64;
            let words = got / 8;
            for i in 0..words.min((1 << 20) / 8) {
                if i + 1 < words && (buf[i] == vtables[0] || buf[i] == vtables[1]) {
                    let (key, ty) = (buf[i + 1] as u32, (buf[i + 1] >> 32) as u32);
                    if ty == TRACKER_TYPE && !keys.contains(&key) {
                        keys.push(key);
                    }
                }
            }
            from += 1 << 20;
        }
    }
    (keys, scanned, true)
}

/// Reads up to `len` bytes at `from` into `buf`: how many were read.
fn read_into(from: usize, buf: &mut [u64], len: usize) -> usize {
    let mut got = 0usize;
    // SAFETY: a read of our own process into our buffer; a bad page only fails.
    let ok = unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
            from as *const _,
            buf.as_mut_ptr().cast(),
            len.min(buf.len() * 8),
            &mut got,
        )
    };
    if ok != 0 { got } else { 0 }
}

/// What removing the trackers of the vehicle the player is in did.
pub(super) enum Removed {
    /// Taken off (how many).
    Done(usize),
    /// None on it.
    None,
    /// Not yet possible: the tracker types are still being looked for.
    Later,
    /// The player is in no vehicle.
    NoVehicle,
    /// The title's code isn't 1.0.2.1's.
    NotMatched,
}

/// Takes the trackers off the vehicle the player is in. On the script thread.
pub(super) fn remove() -> Removed {
    if !ok() {
        return Removed::NotMatched;
    }
    let Some(vehicle) = player_vehicle() else { return Removed::NoVehicle };
    let keys = KEYS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let b = base();
    let vtables = TYPE_VTABLES.map(|v| b + v);
    let Some(id) = read::<u32>(vehicle + 0x9c) else { return Removed::None };
    // SAFETY: checked by its code bytes; on the script thread, as the title calls it.
    let items_of: extern "system" fn(u32) -> usize = unsafe { std::mem::transmute(b + VEHICLE_ITEMS) };
    let items = items_of(id);
    if !plausible(items) {
        return Removed::None;
    }
    let count = read::<u32>(items + ITEM_COUNT_AT).unwrap_or(0).min(0x200) as usize;
    let Some(list) = read::<usize>(items + ITEMS_AT).filter(|&l| plausible(l)) else { return Removed::None };
    // An item's type: its type object's (at +0x38, one of the two vtables), else by its key
    // among the tracker keys looked for.
    let items_list: Vec<usize> = (0..count).filter_map(|i| read::<usize>(list + i * 8).filter(|&it| plausible(it))).collect();
    let typed = |it: usize| -> Option<u32> {
        let ty = read::<usize>(it + 0x38).filter(|&t| plausible(t))?;
        read::<usize>(ty).filter(|v| vtables.contains(v))?;
        read::<u32>(ty + 0xc)
    };
    let with_type = items_list.iter().filter(|&&it| typed(it).is_some()).count();
    let is_tracker = |it: usize| match typed(it) {
        Some(ty) => ty == TRACKER_TYPE,
        None => read::<u32>(it + 0x20).is_some_and(|k| keys.contains(&k)),
    };
    // The handles first: each removal shifts the list.
    let handles: Vec<u32> = items_list
        .iter()
        .copied()
        .filter(|&it| is_tracker(it))
        .filter_map(|it| read::<usize>(it + 0x10).filter(|&inner| plausible(inner)))
        .filter_map(|inner| read::<u32>(inner + 0xc))
        .collect();
    let seen = (items_list.len() as u64) << 40 | (with_type as u64) << 24 | (keys.len() as u64) << 12 | handles.len() as u64;
    if LAST_SEEN.swap(seen, Ordering::Relaxed) != seen {
        tracing::info!(items = items_list.len(), with_type, keys = keys.len(), trackers = handles.len(), "trainer: the vehicle's items read");
    }
    if handles.is_empty() {
        // Items whose type can't be read, and no tracker keys yet: look for them, try again.
        if with_type < items_list.len() && !keys_known() {
            return Removed::Later;
        }
        return Removed::None;
    }
    // SAFETY: as above.
    let take: extern "system" fn(usize, u32) = unsafe { std::mem::transmute(b + REMOVE_ITEM) };
    for &h in &handles {
        take(items, h);
    }
    // SAFETY: as above.
    let changed: extern "system" fn(usize, usize, u32, usize) = unsafe { std::mem::transmute(b + ITEMS_CHANGED) };
    changed(items + 0x10, vehicle, 0xb, items + 0x60);
    Removed::Done(handles.len())
}
