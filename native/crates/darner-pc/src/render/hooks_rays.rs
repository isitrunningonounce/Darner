//! The engine's functions around structures for rays ([`super::super::rays`]): their memory, their sizes, those of the game's files, and what
//! builds, copies and unpacks them.
use std::sync::atomic::{AtomicU32, Ordering::Relaxed as Loose};

use super::super::{rays::Inputs, rt_budget};
use crate::panels::console::{self, Console};
use super::*;

/// What is known of the engine here.
pub(super) mod place {
    /// Which half of the memory for records of structures that are built every frame is filled, and how far each is.
    pub(crate) const TRANSIENT_HALF: usize = 0x75A_4824;
    pub(crate) const TRANSIENT: usize = 0x75A_4810;
    /// Structures to be given back, by list: how many, and (behind four bytes) where they are, of [`GONE`] bytes each.
    pub(crate) const LISTS_GONE: usize = 0x840_A4D4;
    pub(crate) const GONE: usize = 0x30;
    /// The engine's import of the builder's question how big a structure gets.
    pub(crate) const SIZES: usize = 0x679_3F98;
    /// Where the engine copies the bytes of a file's structure into memory of its own, to bring them up to date from then on.
    pub(crate) const BYTES_COPIED: usize = 0x4EE_17BD;
    pub(crate) const BYTES_COPIED_CALL: [u8; 5] = [0xE8, 0x9E, 0xED, 0x05, 0x01];
    /// Where the engine asks for memory it cannot do without: it stops itself when there is none.
    pub(crate) const INSISTED: usize = 0x56A_BF96;
    pub(crate) const INSISTED_CALL: [u8; 5] = [0xE8, 0x95, 0x92, 0x9C, 0xFA];
    /// The one function that says how many materials of what rays may hit fit in a frame. Tables are made and filled by what it says. This is its
    /// answer for the smaller console, half of the other's.
    pub(crate) const MATERIALS_FIT: usize = 0x4EE_01C7;
    pub(crate) const MATERIALS_FIT_SMALL: [u8; 5] = [0xB8, 0x00, 0x20, 0x00, 0x00];
    pub(crate) const MATERIALS_FIT_LARGE: [u8; 5] = [0xB8, 0x00, 0x40, 0x00, 0x00];
    /// How much memory structures may take, the files' counted as large as they are there: 250 MiB with the least of ray tracing and for the smaller
    /// console, 500 for the larger one. The engine takes a stretch of that size and leaves out of a frame what goes past it. (The first is
    /// `mov qword ptr [..], imm32`, the other `mov eax, imm32`.)
    pub(crate) const ROOM_LEAST: usize = 0x325_E763;
    pub(crate) const ROOM_LEAST_SMALL: [u8; 11] = [0x48, 0xC7, 0x05, 0x72, 0x20, 0x1C, 0x05, 0x00, 0x00, 0xA0, 0x0F];
    pub(crate) const ROOM_LEAST_LARGE: [u8; 11] = [0x48, 0xC7, 0x05, 0x72, 0x20, 0x1C, 0x05, 0x00, 0x00, 0x40, 0x1F];
    pub(crate) const ROOM: usize = 0x325_E7E1;
    pub(crate) const ROOM_SMALL: [u8; 5] = [0xB8, 0x00, 0x00, 0xA0, 0x0F];
    pub(crate) const ROOM_LARGE: [u8; 5] = [0xB8, 0x00, 0x00, 0x40, 0x1F];
    /// How many structures of files may be new in a frame: 256, and twice as many while a place loads (`shl eax, 8`, `add eax, 256`, with `eax` 0 or 1).
    /// Each is built at its full size and made smaller some frames later, so what is new at once decides how much memory they take at the most.
    pub(crate) const FILES_NEW_FIT: usize = 0x16E_F80F;
    pub(crate) const FILES_NEW_FIT_MANY: [u8; 8] = [0xC1, 0xE0, 0x08, 0x05, 0x00, 0x01, 0x00, 0x00];
    /// 32 with the smaller console's settings, 64 with the larger one's, and twice as many while a place loads.
    pub(crate) const FILES_NEW_FIT_SMALL: [u8; 8] = [0xC1, 0xE0, 0x05, 0x05, 0x20, 0x00, 0x00, 0x00];
    pub(crate) const FILES_NEW_FIT_LARGE: [u8; 8] = [0xC1, 0xE0, 0x06, 0x05, 0x40, 0x00, 0x00, 0x00];
    /// Of this frame: how many there are (16 bits), how many structures of files are new and how many may be, and the bytes of the engine's own.
    pub(crate) const MATERIALS_USED: usize = 0x840_D918;
    pub(crate) const FILES_NEW: usize = 0x840_D8E8;
    pub(crate) const FILES_NEW_MOST: usize = 0x840_D908;
    pub(crate) const BYTES_COUNTED: usize = 0x840_DB10;
    /// The most of those bytes, and how many of them wait to be given back.
    pub(crate) const BYTES_MOST: usize = 0x842_07F0;
    pub(crate) const BYTES_GOING: usize = 0x842_0800;
    /// The engine's scene for rays. What looks smaller from the camera than an angle is left out of it, and so out of reflections and of light that
    /// bounces: a car long before a bus. Both angles, in degrees, come from the quality of the structures as the scene is made; a look (of a place or
    /// a weather) can multiply each, by its number among the engine's looks.
    pub(crate) const SCENE: usize = 0x852_7DC8;
    pub(crate) const SMALLEST: [usize; 2] = [0x164, 0x168];
    pub(crate) const SMALLEST_LOOK: [usize; 2] = [0x444, 0x448];
    pub(crate) const LOOKS: usize = 0xAB4_A400;
    pub(crate) const LOOKS_ARE: u32 = 1407;
    /// The engine's own most.
    pub(crate) const SMALLEST_MOST: f32 = 8.0;
}

slots! { O_MEMORY O_MEMORY_BACK O_FILE O_GONE O_STRETCH }

thread_local! {
    /// The engine takes the stretch it deals out by itself.
    static STRETCH: Cell<bool> = const { Cell::new(false) };
}

fn put<T>(at: usize, value: T) {
    // SAFETY: the callers': a field or variable of the engine's, on a thread that may write it.
    unsafe { (at as *mut T).write_unaligned(value) };
}

/// Memory for a structure: how much, and whether from the heap for everything (else a piece of the engine's own stretch).
extern "system" fn memory(bytes: u64, of_heap: u8) -> u64 {
    let Some(s) = STATE.get() else { return 0 };
    let rays = &s.r.rays;
    // (With ray tracing off a structure is as big as nothing.)
    if bytes == 0 && !rays.on() {
        return 0;
    }
    if of_heap != 0 {
        let at = if STRETCH.get() { rays.take_stretch(bytes) } else { rays.take(bytes) };
        return at.unwrap_or_else(|| {
            s.r.why("no memory for a structure");
            0
        });
    }
    let at = original!(O_MEMORY, fn(u64, u8) -> u64, bytes, of_heap);
    if at == 0 || rays.piece(at, bytes) {
        return at;
    }
    s.r.why("no memory behind a structure");
    original!(O_MEMORY_BACK, fn(u64) -> (), at);
    0
}

/// The same where the engine stops itself if there is none. With ray tracing off a structure takes nothing, which is no answer there: it gets the least
/// there is, and nothing is built in it.
extern "system" fn insisted(bytes: u64, of_heap: u8) -> u64 {
    let Some(s) = STATE.get() else { return 0 };
    memory(at_least(bytes, s.r.rays.on(), s.r.rays.least), of_heap)
}

fn at_least(bytes: u64, on: bool, least: u64) -> u64 {
    if bytes == 0 && !on { least } else { bytes }
}

/// It is given back.
extern "system" fn memory_back(at: u64) {
    if at != 0 && STATE.get().is_some_and(|s| s.r.rays.given_back(at, "given back")) {
        return;
    }
    original!(O_MEMORY_BACK, fn(u64) -> (), at);
}

/// The engine makes the stretch out of which it deals memory for structures by itself.
extern "system" fn stretch(bytes: u64) {
    STRETCH.set(true);
    original!(O_STRETCH, fn(u64) -> (), bytes);
    STRETCH.set(false);
    tracing::info!("PC renderer: the engine has {} MiB for structures it makes itself", bytes >> 20);
}

/// The API's answer to how big a structure gets: the device, the description, a stream of it (none here), where the answer goes.
pub(in crate::render) extern "system" fn sizes(_: usize, description: usize, _: usize, to: *mut [u64; 3]) {
    let mut answer = [0; 3];
    // SAFETY: the engine's description, alive for the call.
    listening("a structure's sizes", |s| answer = unsafe { s.r.rays.sizes_of(description) });
    // SAFETY: the engine's room for the answer.
    unsafe { to.write_unaligned(answer) };
}

/// A structure of one of the game's files is there: the engine's own function has written down where it is (its entry, which it returns).
#[allow(clippy::too_many_arguments, reason = "the engine's")]
extern "system" fn of_file(
    a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64, h: u64, i: u64, j: u64, k: u64, l: u64, m: u64, n: u64, o: u64, p: u64, q: u64, r: u64, s: u64, t: u64, u: u64,
) -> usize {
    let entry = original!(
        O_FILE,
        fn(u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64) -> usize,
        a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q, r, s, t, u
    );
    // SAFETY: an entry of the engine's, which this thread has just written.
    listening("a file's structure", |s| unsafe { s.of_file(entry) });
    entry
}

/// Structures nobody uses any more are given back, list by list.
extern "system" fn gone(list: u32) {
    // SAFETY: the engine's own call, before it empties the list.
    listening("structures' end", |s| unsafe {
        s.how_full();
        s.smallest();
        s.gone(list);
    });
    original!(O_GONE, fn(u32) -> (), list);
}

/// In place of the copy of a file's structure into memory the engine has taken for it. Ours is built there from the geometry instead.
extern "system" fn bytes_copied(to: usize, from: usize, bytes: usize) -> usize {
    let ours = STATE.get().is_some_and(|s| s.r.rays.holds(to as u64) || s.r.rays.holds(from as u64));
    if ours {
        // (The entry forgets where the first one was.)
        listening("a file's structure", |s| {
            s.r.rays.given_back(from as u64, "copied away");
        });
    } else {
        // SAFETY: the engine's own copy.
        unsafe { std::ptr::copy_nonoverlapping(from as *const u8, to as *mut u8, bytes) };
    }
    to
}

/// An instance's flags for the API, from the engine's: seen from both sides, or which side is the front; nothing or everything of it is
/// opaque. (The engine has one more, for a way through structures only the console's builder makes.)
extern "system" fn instance_flags(of: u32) -> u64 {
    let side = if of & 4 != 0 { 1 } else { u64::from(of >> 2 & 2) };
    side | if of & 1 != 0 { 4 } else { u64::from(of << 2 & 8) }
}

impl State {
    /// The bytes of a structure in a file are of no use here. The entry names memory of ours in place of where they would be unpacked, and
    /// the engine has it "unpacked" there: built, from the geometry its record describes. One without a record is not there at all.
    ///
    /// Entries live in two tables: what a frame uses is moved over from the last one's, what stays behind is given back ([`State::gone`]).
    /// So an entry is known by what is in it; one that stands where another was says nothing about that one.
    ///
    /// # Safety
    /// `entry` is nothing or an entry of the engine's this thread may write.
    unsafe fn of_file(&self, entry: usize) {
        let rays = &self.r.rays;
        // SAFETY: the caller's.
        unsafe {
            if entry == 0 || get::<u32>(entry) >> 9 & 1 == 0 || rays.holds(get(entry + 0x20)) {
                return;
            }
            let record = get::<usize>(entry + 0x28);
            if record == 0 {
                self.r.why("a structure of a file without its geometry");
            }
            let allocation = if record == 0 || !rays.on() { None } else { rays.take_file_sized(record + 0x28) };
            if rt_budget::enabled() && let Some((_, bytes)) = allocation {
                // The checked title resets this word before each new batch.
                // Only lower a recognized cap. A concurrent reservation can
                // finish; never roll back the title's count or its entry.
                let cap = AtomicU32::from_ptr((self.base + place::FILES_NEW_MOST) as *mut u32);
                let normal = NEW_FILES.load(Loose);
                let limit = cap.load(Loose);
                if (limit == normal || limit == 2 * normal) && rt_budget::reached(bytes, limit > normal) {
                    let used = AtomicU32::from_ptr((self.base + place::FILES_NEW) as *mut u32).load(Loose);
                    if used > 0 && used < limit {
                        let _ = cap.compare_exchange(limit, used, Loose, Loose);
                    }
                }
            }
            let at = allocation.map(|(address, _)| address);
            put(entry + 0x20, at.unwrap_or(0));
            if at.is_none() {
                put(entry + 0x18, 0u64);
            }
        }
    }

    /// How much of what the engine keeps for rays the frame took. What finds no room is left out of the frame, and its structure is given back: over
    /// a limit things come and go from frame to frame.
    ///
    /// # Safety
    /// The engine's variables.
    unsafe fn how_full(&self) {
        // SAFETY: the caller's.
        unsafe {
            let at = |place: usize| self.base + place;
            let most = get::<u64>(at(place::BYTES_MOST)).saturating_sub(get(at(place::BYTES_GOING)));
            self.r.rays.full(
                u64::from(get::<u16>(at(place::MATERIALS_USED))),
                [get::<u32>(at(place::FILES_NEW)), get::<u32>(at(place::FILES_NEW_MOST))].map(u64::from),
                [get::<u64>(at(place::BYTES_COUNTED)), most],
            );
        }
    }

    /// The angles under which the engine leaves things out of what rays may hit, for the log when they change.
    ///
    /// # Safety
    /// The engine's variables.
    unsafe fn smallest(&self) {
        static SAID: [AtomicU32; 2] = [const { AtomicU32::new(u32::MAX) }; 2];
        static LINES: AtomicU32 = AtomicU32::new(0);
        // SAFETY: the caller's; a scene stays where it is once it is made.
        let Some(angles) = (unsafe { smallest_angles(get(self.base + place::SCENE), self.base + place::LOOKS) }) else { return };
        // (To a tenth of a degree: a look comes over some seconds.)
        let now = angles.map(|a| (a * 10.0).round() as u32);
        let same = [0, 1].map(|i| SAID[i].swap(now[i], Loose) == now[i]);
        if same != [true; 2] && LINES.fetch_add(1, Loose) < 40 {
            tracing::info!("PC renderer: structures: left out of what rays may hit is what looks smaller than {:.1} and {:.1} degrees", angles[0], angles[1]);
        }
    }

    /// # Safety
    /// A list of the engine's, which this thread is about to empty.
    unsafe fn gone(&self, list: u32) {
        let list = self.base + place::LISTS_GONE + 16 * list as usize;
        // SAFETY: the caller's.
        unsafe {
            let (count, all) = (get::<u32>(list), get::<usize>(list + 4));
            for one in (0..count as usize).map(|i| all + place::GONE * i) {
                // (The engine gives back memory of its own itself; a file's belongs to the file.)
                if get::<u32>(one) & 1 != 0 && self.r.rays.given_back(get(one + 0x10), "its file is gone") {
                    put(one + 0x10, 0u64);
                }
            }
        }
    }
}

/// The engine's angle with what a look makes of it, in degrees.
fn smallest_angle(own: f32, times: f32) -> f32 {
    let angle = own * times;
    if angle.is_finite() { angle.clamp(0.0, place::SMALLEST_MOST) } else { 0.0 }
}

/// Both angles of a scene (none: it is not made yet), with what the looks make of them now.
///
/// # Safety
/// The engine's scene, or nought, and its looks' numbers.
unsafe fn smallest_angles(scene: usize, looks: usize) -> Option<[f32; 2]> {
    // SAFETY: the caller's.
    (scene != 0).then(|| unsafe {
        [0, 1].map(|i| {
            let look = get::<u32>(scene + place::SMALLEST_LOOK[i]);
            let times = if look < place::LOOKS_ARE { get::<f32>(looks + 4 * look as usize) } else { 1.0 };
            smallest_angle(get(scene + place::SMALLEST[i]), times)
        })
    })
}

/// So many of the engine's things in a row.
///
/// # Safety
/// They are there, for as long as the call of the engine's lasts.
unsafe fn row<'a, T>(at: *const T, count: u32) -> &'a [T] {
    if at.is_null() || count == 0 {
        return &[];
    }
    // SAFETY: the caller's.
    unsafe { std::slice::from_raw_parts(at, count as usize) }
}

/// The engine builds structures: their records, where they go, for each whether it is there already, how many; memory for the builder's notes
/// (ours come with the recorder); whether they are of geometry.
///
/// # Safety
/// The engine's own call.
unsafe fn builds(r: &mut Recorder, records: *const usize, to: *const u64, again: *const u8, count: u32, bottoms: u8) {
    // SAFETY: the caller's; variables of the engine's.
    unsafe {
        if bottoms == 0
            && let Some(s) = STATE.get()
        {
            // The records of structures of instances are made anew each frame, in one half of their memory and then the other.
            let half = !get::<u32>(s.base + place::TRANSIENT_HALF) & 1;
            put(s.base + place::TRANSIENT_HALF, half);
            put(s.base + place::TRANSIENT + 8 * half as usize, 0u64);
        }
        r.build(row(records, count), row(to, count), if bottoms == 0 { &[] } else { row(again, count) });
    }
}

own! {
    build(b: usize, records: *const usize, to: *const u64, again: *const u8, count: u32, _notes: u64, _bytes: u64, bottoms: u8) of b.wrapping_sub(GRAPHICS_BLOCK), false, |r| builds(r, records, to, again, count, bottoms);
    async_build(b: usize, records: *const usize, to: *const u64, again: *const u8, count: u32, _notes: u64, _bytes: u64, bottoms: u8) of b.wrapping_sub(COMPUTE_BLOCK), true, |r| builds(r, records, to, again, count, bottoms);
    make_small(b: usize, from: *const u64, to: *const u64, count: u32) of b.wrapping_sub(GRAPHICS_BLOCK), false, |r| r.make_small(row(from, count), row(to, count));
    async_make_small(b: usize, from: *const u64, to: *const u64, count: u32) of b.wrapping_sub(COMPUTE_BLOCK), true, |r| r.make_small(row(from, count), row(to, count));
    unpack(b: usize, _from: *const u64, to: *const u64, records: *const usize, count: u32) of b.wrapping_sub(GRAPHICS_BLOCK), false, |r| r.unpack(row(to, count), row(records, count));
    async_unpack(b: usize, _from: *const u64, to: *const u64, records: *const usize, count: u32) of b.wrapping_sub(COMPUTE_BLOCK), true, |r| r.unpack(row(to, count), row(records, count));
}

pub(super) fn hooks() -> Vec<Hook> {
    use entry::*;
    table! {
        0x249_0110 RBP_R15_R14 build;
        0x249_08F0 R15_R14_R13 make_small;
        0x249_0A20 R15_R14_R13 unpack;
        0xFE_4E50 RBP_R15_R14 async_build;
        0xBD_96A0 R15_R14_R13 async_make_small;
        0xEA_6C60 R15_R14_R13 async_unpack;

        0x7_5440 WHICH_HEAP memory O_MEMORY;
        0xBF_AFB0 RSI_20 memory_back O_MEMORY_BACK;
        0x5B1_A6E0 RSI_RDI_RBX_30 stretch O_STRETCH;
        0x29_1A00 RBP_R15_R14 of_file O_FILE;
        0xBF_AEA0 R15_R14_RSI gone O_GONE;
        0x55A_CEB0 FLAGS instance_flags;
    }
}

/// How many structures of files may be new in a frame while the player plays, as the engine's code has it by now ([`new_files_of`]).
static NEW_FILES: AtomicU32 = AtomicU32::new(0);

/// The number in that code (`shl eax, n`, `add eax, 1 << n`: with `eax` 1, while a place loads, twice as many). `None`: it is other code.
fn new_files_of(code: [u8; 8]) -> Option<u32> {
    let [0xC1, 0xE0, by, 0x05, number @ ..] = code else { return None };
    let number = u32::from_le_bytes(number);
    (1u32.checked_shl(by.into()) == Some(number)).then_some(number)
}

/// Fewer structures of files may be new in a frame ([`place::FILES_NEW_FIT`]). Where a mod changed that already, its number stays.
///
/// # Safety
/// `at`: eight bytes of code nobody runs meanwhile.
unsafe fn fewer_new_files(at: usize, console: Console) -> bool {
    let (code, most) = match console {
        Console::SeriesS => (&place::FILES_NEW_FIT_SMALL, 32),
        Console::SeriesX => (&place::FILES_NEW_FIT_LARGE, 64),
    };
    // SAFETY: the caller's.
    match unsafe { darner_loader::patch(at, &place::FILES_NEW_FIT_MANY, code) } {
        Ok(()) => tracing::info!("PC renderer: at most {most} structures of files are new in a frame, {} while a place loads", 2 * most),
        Err(e) => {
            tracing::warn!("how many structures of files may be new in a frame: {e}: a mod changed it, and its number stays");
            return false;
        }
    }
    true
}

/// What is changed besides whole functions: the import, the one copy, and the one request for memory.
///
/// # Safety
/// As [`super::install`].
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    // SAFETY: the caller's: the image's table of imports, and a call in its code.
    unsafe {
        let was: [u8; 8] = get(base + place::SIZES);
        darner_loader::patch(base + place::SIZES, &was, &(sizes as *const () as usize).to_le_bytes()).map_err(|e| format!("the import of a structure's sizes: {e}"))?;
        darner_loader::call_site(base + place::INSISTED, &place::INSISTED_CALL, insisted as *const () as usize)
            .map_err(|e| format!("the memory the engine insists on: {e}"))?;
        darner_loader::patch(base + place::MATERIALS_FIT, &place::MATERIALS_FIT_SMALL, &place::MATERIALS_FIT_LARGE)
            .map_err(|e| format!("how many materials rays may hit: {e}"))?;
        darner_loader::patch(base + place::ROOM_LEAST, &place::ROOM_LEAST_SMALL, &place::ROOM_LEAST_LARGE)
            .and_then(|()| darner_loader::patch(base + place::ROOM, &place::ROOM_SMALL, &place::ROOM_LARGE))
            .map_err(|e| format!("how much memory structures may take: {e}"))?;
        fewer_new_files(base + place::FILES_NEW_FIT, console::current());
        if rt_budget::selected() && std::env::var("DARNER_RDNA2_BLAS_PACING").as_deref() != Ok("0") {
            // The stock title publishes the computed limit via mov [rip+disp32],eax.
            // Do not adjust a count unless the destination and the reader's
            // compare against FILES_NEW_MOST both match this title build.
            let compute = base + place::FILES_NEW_FIT;
            let writer = compute + 15;
            let reader = base + 0x29_302A;
            if let Some(normal) = new_files_of(get(compute))
                && get::<[u8; 2]>(writer) == [0x89, 0x05]
                && writer + 6 + get::<u32>(writer + 2) as usize == base + place::FILES_NEW_MOST
                && get::<[u8; 14]>(reader) == [0x8b, 0x05, 0xb8, 0xa8, 0x17, 0x08, 0x3b, 0x05, 0xd2, 0xa8, 0x17, 0x08, 0x0f, 0x83]
            {
                NEW_FILES.store(normal, Loose);
                rt_budget::enable();
            } else {
                tracing::warn!("PC renderer: unknown file limit access, keeping stock scheduling");
            }
        }
        darner_loader::call_site(base + place::BYTES_COPIED, &place::BYTES_COPIED_CALL, bytes_copied as *const () as usize)
            .map_err(|e| format!("the copy of a file's structure: {e}"))
    }
}

/// (An engine's description of a structure is the API's.)
const _: () = assert!(size_of::<Inputs>() == 24);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_looks_small_is_left_out_by_the_scenes_angles_and_the_looks() {
        let (mut scene, mut looks) = ([0u32; 0x460 / 4], [1f32; place::LOOKS_ARE as usize]);
        scene[place::SMALLEST[0] / 4] = 2f32.to_bits();
        scene[place::SMALLEST[1] / 4] = 1.5f32.to_bits();
        scene[place::SMALLEST_LOOK[0] / 4] = 0x7e;
        // (No look has a word about the other.)
        scene[place::SMALLEST_LOOK[1] / 4] = place::LOOKS_ARE;
        // SAFETY: both are the test's own, and as large as the engine's.
        let angles = |scene: &[u32], looks: &[f32]| unsafe { smallest_angles(scene.as_ptr() as usize, looks.as_ptr() as usize) };
        assert_eq!(angles(&scene, &looks), Some([2.0, 1.5]));
        looks[0x7e] = 1.5;
        assert_eq!(angles(&scene, &looks), Some([3.0, 1.5]));
        looks[0x7e] = 9.0;
        assert_eq!(angles(&scene, &looks), Some([8.0, 1.5]));
        looks[0x7e] = f32::NAN;
        assert_eq!(angles(&scene, &looks), Some([0.0, 1.5]));
        // SAFETY: none is there, so nothing is read.
        assert_eq!(unsafe { smallest_angles(0, 0) }, None);
    }

    /// The code as it is behind the change, and what it answers while the player plays and while a place loads.
    fn new_files(mut code: [u8; 8], console: Console) -> (bool, [u8; 8]) {
        // SAFETY: bytes of the test's own, which are no code to anybody.
        let changed = unsafe { fewer_new_files(code.as_mut_ptr() as usize, console) };
        (changed, code)
    }

    /// What paces them by their bytes has to know the number, whoever changed it.
    #[test]
    fn the_number_of_new_structures_is_read_from_the_code() {
        assert_eq!(new_files_of(place::FILES_NEW_FIT_MANY), Some(256));
        assert_eq!([Console::SeriesS, Console::SeriesX].map(|c| new_files_of(new_files(place::FILES_NEW_FIT_MANY, c).1)), [Some(32), Some(64)]);
        for other in [[0xC1, 0xE0, 8, 5, 0, 2, 0, 0], [0xC1, 0xE0, 40, 5, 0, 1, 0, 0], [0x90, 0xE0, 8, 5, 0, 1, 0, 0]] {
            assert_eq!(new_files_of(other), None);
        }
    }

    #[test]
    fn each_console_has_its_number_of_new_structures_of_files() {
        let fit = |console| {
            let (changed, code) = new_files(place::FILES_NEW_FIT_MANY, console);
            assert!(changed && code[..2] == [0xC1, 0xE0] && code[3] == 0x05);
            [0u32, 1].map(|loads| (loads << code[2]) + u32::from_le_bytes(code[4..].try_into().unwrap()))
        };
        assert_eq!([Console::SeriesS, Console::SeriesX].map(fit), [[32, 64], [64, 128]]);
    }

    #[test]
    fn a_number_of_new_structures_somebody_else_changed_stays() {
        let theirs = [0xC1, 0xE0, 0x07, 0x05, 0x80, 0x00, 0x00, 0x00];
        assert_eq!(new_files(theirs, Console::SeriesS), (false, theirs));
    }

    #[test]
    fn memory_the_engine_insists_on_is_never_nothing_with_ray_tracing_off() {
        assert_eq!(super::at_least(0, false, 512), 512);
        assert_eq!(super::at_least(0x1000, false, 512), 0x1000);
        assert_eq!([0, 0x1000].map(|bytes| super::at_least(bytes, true, 512)), [0, 0x1000]);
    }
}
