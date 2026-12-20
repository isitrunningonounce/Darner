//! More room in the title's 48-byte record pool, and a safe fallback when it
//! still fills up (Xbox Series build 1.0.2.1).
//!
//! Draw resource sets refer to 48-byte records allocated from a fixed pool of
//! 20,000 entries made once at startup. If every entry is in use, the
//! allocator returns null and its caller stores the new record at null+0x10,
//! faulting at `+0x4f3fc13` and taking down every thread that asks for a record
//! at that moment.
//!
//! The pool sits near the end of a reserved region laid out behind the frame
//! heaps, and the unused tail of that region is enough to hold twice as many
//! records. We raise the pool's byte extent right after the layout call, before
//! its free list is built, so no memory is added. 40,000 is the hard ceiling:
//! the title's per-frame return list has exactly 40,000 slots and no bounds
//! check.
//!
//! If the enlarged pool still runs dry, the allocator's final store sequence
//! is replaced by a checked stub. When the record address is null, the stub
//! substitutes the index of the title's permanent "none" record and a
//! per-thread 64-byte scratch record, so the caller writes into mapped memory
//! and the draw simply omits its textures until the title rebuilds the record.
//! When this stub is active, the older empty-pool defer guard in
//! [`crate::heap_events`] steps aside because checking the pool before calling
//! the allocator races with other threads taking the last record.

use std::cell::UnsafeCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use darner_game::hooks::RecordRoom;

/// Records to make room for after layout: twice the title's 20,000.
const TARGET_RECORDS: usize = 40_000;
/// Space for one refused record per thread, with 64-byte alignment.
const SCRATCH_BYTES: usize = 64;
/// `darner_loader::call_stub` accepts stubs up to 48 bytes (its slot size).
const MAX_STUB: usize = 48;

struct PoolRoom {
    base: usize,
    room: RecordRoom,
}

static ROOM: OnceLock<PoolRoom> = OnceLock::new();

/// Whether the allocator stub is installed and owns the full-pool path.
static CAUGHT: AtomicBool = AtomicBool::new(false);

/// Records handed out while the pool had no free entry.
static FALLBACKS: AtomicU64 = AtomicU64::new(0);

/// Whether the allocator's full-pool fallback is in place.
pub fn active() -> bool {
    CAUGHT.load(Ordering::Acquire)
}

/// Scratch memory for a record request that had no free pool entry. Nothing
/// reads it after the title's caller returns; it only needs to be writable,
/// aligned and distinct for each thread.
#[repr(align(64))]
struct Scratch(UnsafeCell<[u8; SCRATCH_BYTES]>);

thread_local! {
    /// One per thread: the title writes the record before the allocating call
    /// returns, so two writers must never share one, and it outlives the write.
    static THREAD_SCRATCH: Scratch = const { Scratch(UnsafeCell::new([0; SCRATCH_BYTES])) };
}

/// The allocator returned null: hand out this thread's scratch buffer and log
/// at 1, 2, 4, ... refusals.
extern "system" fn pool_full() -> *mut u8 {
    let n = FALLBACKS.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::warn!(
            count = n,
            "record pool: full; using the none record and per-thread scratch"
        );
    }
    THREAD_SCRATCH.with(|scratch| scratch.0.get().cast())
}

/// Build the replacement for the allocator's final return sequence.
///
/// The original bytes are `mov [rsi],eax; mov rax,rdi`. When `rdi` is not
/// null the stub runs those instructions unchanged. When it is null the stub
/// calls `pool_full`, moves the returned scratch pointer into `rdi`, loads the
/// title's "none" record index into `eax`, and runs the same store and return.
/// `call_stub` enters the stub with a `call`, so the stub reserves 0x28 bytes
/// to keep the stack aligned and provide shadow space for the Rust call.
fn taken_stub(full: usize, none: usize) -> Vec<u8> {
    let mut code = Vec::with_capacity(MAX_STUB);
    // test rdi, rdi
    code.extend_from_slice(&[0x48, 0x85, 0xFF]);
    // jnz short: patched below to jump over the fallback to the original tail
    let jnz_at = code.len();
    code.extend_from_slice(&[0x75, 0x00]);
    // sub rsp, 28h (shadow space plus alignment for the call)
    code.extend_from_slice(&[0x48, 0x83, 0xEC, 0x28]);
    // mov rax, pool_full
    code.extend_from_slice(&[0x48, 0xB8]);
    code.extend_from_slice(&(full as u64).to_le_bytes());
    // call rax
    code.extend_from_slice(&[0xFF, 0xD0]);
    // add rsp, 28h
    code.extend_from_slice(&[0x48, 0x83, 0xC4, 0x28]);
    // mov rdi, rax
    code.extend_from_slice(&[0x48, 0x89, 0xC7]);
    // mov rcx, none
    code.extend_from_slice(&[0x48, 0xB9]);
    code.extend_from_slice(&(none as u64).to_le_bytes());
    // mov eax, [rcx]
    code.extend_from_slice(&[0x8B, 0x01]);
    let original = code.len();
    let jump = original - (jnz_at + 2);
    code[jnz_at + 1] = u8::try_from(jump).expect("stub branch fits in rel8");
    // mov [rsi], eax; mov rax, rdi; ret
    code.extend_from_slice(&[0x89, 0x06, 0x48, 0x89, 0xF8, 0xC3]);
    code
}

/// Work out how many bytes the pool can be given, if this is a region layout
/// whose unused tail was observed. `pool` is (base address, current byte size)
/// and `region` is (base address, byte size). Returns a strictly larger byte
/// size that stays inside the region and the title's record ceiling.
fn expanded_bytes(
    room: &RecordRoom,
    target: usize,
    pool: (usize, usize),
    region: (usize, usize),
) -> Option<usize> {
    if room.record == 0 || !room.seen.contains(&region.1) || pool.0 == 0 || region.0 == 0 {
        return None;
    }
    if pool.1 == 0 || !pool.1.is_multiple_of(room.record) {
        return None;
    }
    let region_end = region.0.checked_add(region.1)?;
    let pool_end = pool.0.checked_add(pool.1)?;
    if pool.0 < region.0 || pool_end > region_end {
        return None;
    }
    let max_bytes = target.min(room.most).checked_mul(room.record)?;
    let available = region_end - pool.0;
    let mut wanted = max_bytes.min(available);
    wanted -= wanted % room.record;
    (wanted > pool.1).then_some(wanted)
}

/// Runs right after the title lays out its frame heaps and record pool, before
/// the pool's free list is made from the byte extent.
fn after_layout(_: usize, _: usize) {
    let Some(state) = ROOM.get() else {
        return;
    };
    let (base, room) = (state.base, &state.room);
    // SAFETY: the title has just run its layout function on this thread and no
    // other title thread runs yet; the globals and the size word are inside
    // this image mapped at `base`, and every read is validated by
    // `expanded_bytes` before the size word is written.
    unsafe {
        let read_u64 = |off: usize| ((base + off) as *const u64).read_volatile() as usize;
        let size_at = (base + room.bytes) as *mut u32;
        let old_bytes = size_at.read_volatile() as usize;
        let pool = (read_u64(room.records), old_bytes);
        let region = (read_u64(room.region), read_u64(room.region_size));
        match expanded_bytes(room, TARGET_RECORDS, pool, region)
            .and_then(|bytes| u32::try_from(bytes).ok())
        {
            Some(new_bytes) => {
                size_at.write_volatile(new_bytes);
                tracing::info!(
                    records = new_bytes as usize / room.record,
                    was = old_bytes / room.record,
                    "record pool: capacity raised"
                );
            }
            None => tracing::info!(
                records = old_bytes / room.record,
                "record pool: keeping the title's capacity"
            ),
        }
    }
}

/// Install the pool enlargement and allocator fallback for the mapped image.
/// Call before any title thread runs.
pub fn install(hash: &str, base: usize) {
    let Some(room) = darner_game::hooks::hooks(hash).and_then(|hooks| hooks.record_room) else {
        return;
    };
    if ROOM.set(PoolRoom { base, room }).is_err() {
        return;
    }
    // SAFETY: the table's call site belongs to this exact image (matched by
    // hash and checked bytes), and no title code runs yet.
    if let Err(e) = unsafe {
        darner_loader::call_after(
            base + room.laid_out.rva,
            &room.laid_out.bytes,
            after_layout,
            0,
        )
    } {
        tracing::warn!("record pool: layout hook not placed ({e}); keeping the title's capacity");
    }
    let stub = taken_stub(pool_full as *const () as usize, base + room.none);
    // SAFETY: the table names the allocator's return sequence in this exact
    // image, whose bytes are compared before patching; the stub runs those
    // instructions and keeps the allocator's stack and nonvolatile registers;
    // no title code runs yet.
    match unsafe { darner_loader::call_stub(base + room.taken.rva, room.taken.entry, &stub) } {
        Ok(()) => CAUGHT.store(true, Ordering::Release),
        Err(e) => tracing::warn!(
            "record pool: allocator fallback not placed ({e}); the older empty-pool guard stays active"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
    // The region and pool extent as the title lays them out (both profiles).
    const REGION: (usize, usize) = (0x4EBD_0000, 49_283_072);
    const POOL: (usize, usize) = (0x50FD_0000, 20_000 * 48);

    fn room() -> RecordRoom {
        darner_game::hooks::hooks(HASH)
            .unwrap()
            .record_room
            .unwrap()
    }

    #[test]
    fn pool_grows_only_into_observed_region_tail() {
        let r = room();
        assert_eq!(
            expanded_bytes(&r, TARGET_RECORDS, POOL, REGION),
            Some(40_000 * 48)
        );
        assert_eq!(expanded_bytes(&r, 25_000, POOL, REGION), Some(25_000 * 48));
        // Clamped to the title's ceiling even when asked for more.
        for target in [40_001, 60_000, usize::MAX] {
            assert_eq!(expanded_bytes(&r, target, POOL, REGION), Some(40_000 * 48));
        }
        // Bounded by the actual tail of the region, rounded down to whole records.
        let region_end = REGION.0 + REGION.1;
        let near_end =
            |pool_records: usize, extra: usize| (region_end - pool_records * 48 - extra, POOL.1);
        assert_eq!(
            expanded_bytes(&r, TARGET_RECORDS, near_end(30_000, 7), REGION),
            Some(30_000 * 48)
        );
        // Never smaller, and no change when the pool already covers the target.
        for target in [20_000, 5_000, 0] {
            assert_eq!(
                expanded_bytes(&r, target, POOL, REGION),
                None,
                "target {target}"
            );
        }
        assert_eq!(
            expanded_bytes(&r, TARGET_RECORDS, near_end(20_000, 0), REGION),
            None
        );
        // Region layouts that were never observed are left untouched.
        for size in [REGION.1 - 65_536, REGION.1 + 1, 2 * REGION.1] {
            assert_eq!(
                expanded_bytes(&r, TARGET_RECORDS, POOL, (REGION.0, size)),
                None,
                "size {size}"
            );
        }
    }

    #[test]
    fn malformed_extent_stays_untouched() {
        let r = room();
        let region_end = REGION.0 + REGION.1;
        for pool in [
            (0, 0),
            (POOL.0, 0),
            (POOL.0, 100),
            (REGION.0 - 48, POOL.1),
            (region_end, 48),
            (usize::MAX - 8, 48),
        ] {
            assert_eq!(
                expanded_bytes(&r, TARGET_RECORDS, pool, REGION),
                None,
                "{pool:x?}"
            );
        }
        assert_eq!(expanded_bytes(&r, TARGET_RECORDS, POOL, (0, 0)), None);
        assert_eq!(
            expanded_bytes(&r, TARGET_RECORDS, POOL, (0, REGION.1)),
            None
        );
        assert_eq!(
            expanded_bytes(&r, TARGET_RECORDS, POOL, (usize::MAX - 5, REGION.1)),
            None
        );
    }

    #[test]
    fn stub_preserves_the_original_return_sequence() {
        let r = room();
        let full = pool_full as *const () as usize;
        let stub = taken_stub(full, 0x1234_5678);
        assert!(
            stub.len() <= MAX_STUB,
            "stub is {} bytes, limit {MAX_STUB}",
            stub.len()
        );
        assert_eq!(&stub[..3], &[0x48, 0x85, 0xFF], "test rdi, rdi");
        assert_eq!(stub[3], 0x75, "jnz short");
        let original = stub.len() - 6;
        assert_eq!(
            5 + stub[4] as usize,
            original,
            "jnz lands at the original tail"
        );
        assert_eq!(&stub[original..original + 5], r.taken.entry);
        assert_eq!(&stub[..3], &[0x48, 0x85, 0xFF]);
        assert_eq!(stub.last(), Some(&0xC3), "ends in ret");
    }

    /// Run the stub the way the allocator does: rsi points at the caller's
    /// index out word, rdi is the record pointer or null, eax is its index.
    #[test]
    fn full_pool_returns_none_record_and_thread_scratch() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn VirtualAlloc(at: *const u8, bytes: usize, kind: u32, protect: u32) -> *mut u8;
        }
        static NONE_INDEX: u32 = 77;
        let stub = taken_stub(
            pool_full as *const () as usize,
            &raw const NONE_INDEX as usize,
        );
        // push rsi; push rdi; sub rsp,28h; mov rsi,rcx; mov rdi,rdx; mov eax,r8d;
        // call stub; add rsp,28h; pop rdi; pop rsi; ret.
        let mut code = vec![
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCE, 0x48, 0x89, 0xD7, 0x44, 0x89,
            0xC0,
        ];
        code.extend_from_slice(&[0xE8, 7, 0, 0, 0]);
        code.extend_from_slice(&[0x48, 0x83, 0xC4, 0x28, 0x5F, 0x5E, 0xC3]);
        code.extend_from_slice(&stub);
        // SAFETY: our code in a fresh executable page, called with the
        // signature the wrapper is written for.
        let run: extern "system" fn(*mut u32, usize, u32) -> usize = unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, 0x3000, 0x40);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page, code.len());
            std::mem::transmute(page)
        };
        let before = FALLBACKS.load(Ordering::Relaxed);
        let mut index = 0;
        assert_eq!(run(&mut index, 0x1234_5678_9ABC, 5), 0x1234_5678_9ABC);
        assert_eq!((index, FALLBACKS.load(Ordering::Relaxed)), (5, before));
        let main_scratch = THREAD_SCRATCH.with(|scratch| scratch.0.get() as usize);
        assert_eq!(run(&mut index, 0, 0xDEAD), main_scratch);
        assert_eq!((index, FALLBACKS.load(Ordering::Relaxed)), (77, before + 1));

        // Concurrent allocation failures each get their own aligned scratch.
        const THREADS: usize = 8;
        let barrier = std::sync::Barrier::new(THREADS);
        let mut places: Vec<usize> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..THREADS)
                .map(|_| {
                    scope.spawn(|| {
                        let mut index = 0u32;
                        barrier.wait();
                        let place = run(&mut index, 0, 0xDEAD);
                        // SAFETY: what the title does with a returned record:
                        // 48 bytes written from this thread alone.
                        unsafe { std::ptr::write_bytes(place as *mut u8, 0xA5, 48) };
                        barrier.wait();
                        assert_eq!((index, place % 64), (77, 0));
                        place
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect()
        });
        places.push(main_scratch);
        places.sort_unstable();
        assert!(
            places.windows(2).all(|pair| pair[1] - pair[0] >= 64),
            "{places:x?}"
        );
        assert_eq!(
            FALLBACKS.load(Ordering::Relaxed),
            before + 1 + THREADS as u64
        );
        assert!(std::mem::size_of::<Scratch>() >= room().record);
    }
}
