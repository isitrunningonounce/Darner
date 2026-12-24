//! The title's list of the objects a frame sees, kept within its room. The
//! title adds to a fixed array of 47,500 records in two places and compares
//! with the array's end in neither (`darner_game::hooks::InstanceList`). The
//! record past the end lies on the list's own next-record pointer, so the
//! next one goes to an object's address and the sort that follows runs
//! through the title's memory. The array of the batches the records came in
//! has room for 5,500 and is as unguarded: a job that comes after them looks
//! for a free place on the count itself and never finds one.
//!
//! Both functions are entered here first. One that adds a single record is
//! left out when there is no room; a visibility job's batch (up to 320
//! records) is cut to the room left. What is left out is not drawn that
//! frame. Below the limits nothing changes. A single record left out also
//! misses what the function does to it after adding it; both its callers
//! drop the result.
//!
//! From VODKA by skuza (`git.gtahub.st/skuza/vodka`, GPL-3.0-or-later): pull
//! request 96 by grosterr, on the guard of the first function by sanleesam
//! (GitHub pull request 3217) for the crash 0-afk620 reported (issue 2700).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed, Ordering::SeqCst};
use std::time::Instant;

use darner_game::hooks::InstanceList;

/// The least time between two lines of the count.
const LINE_EVERY_MS: u64 = 30_000;

/// The build's table and the image's base, set before the hooks go in.
static TABLE: OnceLock<(InstanceList, usize)> = OnceLock::new();
/// The title's functions as they were.
static ADD: AtomicUsize = AtomicUsize::new(0);
static ADD_BATCH: AtomicUsize = AtomicUsize::new(0);
/// Places taken by calls that are under way.
static RECORDS: AtomicUsize = AtomicUsize::new(0);
static BATCHES: AtomicUsize = AtomicUsize::new(0);
/// Records left out.
static LEFT_OUT: AtomicU64 = AtomicU64::new(0);
/// When the last line of the count was written (ms since [`START`] + 1; 0:
/// none yet).
static LAST_LINE: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();

/// Places of a list taken for one call, until it is over. A call adds its
/// own to `under_way` before it reads how full the list is, so whichever of
/// several reads last counts all the others: those done are in the list,
/// those under way are here (or in both, which only errs towards leaving
/// something out).
struct Claim<'a> {
    under_way: &'a AtomicUsize,
    places: usize,
}

impl<'a> Claim<'a> {
    /// Up to `wanted` places of a list with room for `most`, at least one.
    fn take(under_way: &'a AtomicUsize, most: usize, wanted: usize, used: impl Fn() -> usize) -> Option<Self> {
        let mut places = wanted;
        while places != 0 {
            let others = under_way.fetch_add(places, SeqCst);
            let claim = Self { under_way, places };
            let free = most.saturating_sub(used().saturating_add(others));
            if free >= places {
                return Some(claim);
            }
            drop(claim);
            places = free;
        }
        None
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.under_way.fetch_sub(self.places, SeqCst);
    }
}

/// The records in a list whose next one goes to `next`. A pointer that is
/// not one of the list's (its memory was written over) counts as full.
fn records(t: &InstanceList, base: usize, next: usize) -> usize {
    match next.checked_sub(base + t.records) {
        Some(bytes) if bytes.is_multiple_of(InstanceList::RECORD) => bytes / InstanceList::RECORD,
        _ => t.most_records(),
    }
}

/// Up to `wanted` records of the title's list.
fn claim_records(t: &InstanceList, base: usize, wanted: usize) -> Option<Claim<'static>> {
    Claim::take(&RECORDS, t.most_records(), wanted, || {
        // SAFETY: the title's pointer, in the mapped image and aligned; the
        // title changes it with whole stores and locked instructions.
        records(t, base, unsafe { AtomicUsize::from_ptr((base + t.next) as *mut usize) }.load(SeqCst))
    })
}

/// One place in the title's list of batches.
fn claim_batch(t: &InstanceList, base: usize) -> Option<Claim<'static>> {
    Claim::take(&BATCHES, t.most_batches(), 1, || {
        // SAFETY: as in `claim_records`.
        unsafe { AtomicU32::from_ptr((base + t.batches_used) as *mut u32) }.load(SeqCst) as usize
    })
}

/// Counts what is left out, with a line at the first and then at most every
/// 30 s.
fn left_out(records: usize) {
    let n = LEFT_OUT.fetch_add(records as u64, Relaxed) + records as u64;
    let now = START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1;
    let last = LAST_LINE.load(Relaxed);
    if (last == 0 || now >= last + LINE_EVERY_MS) && LAST_LINE.compare_exchange(last, now, Relaxed, Relaxed).is_ok() {
        tracing::warn!(
            "instance list: the title's list of visible objects is full; {n} records left out so far, not drawn in their frames (a shorter draw distance needs fewer)"
        );
    }
}

/// In place of the function that adds one record.
extern "system" fn add(object: usize) -> usize {
    let Some((t, base)) = TABLE.get() else { return 0 };
    let Some(_claim) = claim_records(t, *base, 1) else {
        left_out(1);
        return 0;
    };
    // SAFETY: the function as it was, stored before the hook could run.
    let original: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(ADD.load(Acquire)) };
    original(object)
}

/// In place of the function that adds what one visibility job found.
extern "system" fn add_batch(job: *const usize, batch: *mut u32) -> usize {
    // SAFETY: as in `add`.
    let original: extern "system" fn(*const usize, *mut u32) -> usize = unsafe { std::mem::transmute(ADD_BATCH.load(Acquire)) };
    let Some((t, base)) = TABLE.get() else { return original(job, batch) };
    // SAFETY: the title's job and the batch on its stack, for this call; the
    // function reads the same words.
    let (next_at, found) = unsafe { (*((*job + t.scan_next_at) as *const usize), *batch.add(1)) };
    if next_at != base + t.next || found == 0 {
        return original(job, batch);
    }
    let claims = claim_batch(t, *base).and_then(|batch| Some((batch, claim_records(t, *base, found as usize)?)));
    let kept = claims.as_ref().map_or(0, |(_, records)| records.places as u32);
    if kept < found {
        left_out((found - kept) as usize);
        // SAFETY: the job's own batch; the function adds as many records as
        // it says, and with none does nothing.
        unsafe { *batch.add(1) = kept };
    }
    original(job, batch)
}

/// Puts the guard before the two functions that add to the list, in the
/// image at `base`, if it is a build we have the places for. Both entries
/// are compared first, and nothing is placed, with one warning, when one
/// differs. Call once, before the title runs.
pub(super) fn install(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "a frame that sees more than the title's list holds writes past it";
    let Some(t) = darner_game::hooks::hooks(blake3_hex).and_then(|h| h.instance_list) else {
        tracing::warn!("hook: none for this build (instance list): {WITHOUT}");
        return;
    };
    let places = [(&t.add, add as *const () as usize, &ADD), (&t.add_batch, add_batch as *const () as usize, &ADD_BATCH)];
    for (f, ..) in &places {
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`; a read of its code.
        let got = unsafe { std::slice::from_raw_parts((base + f.rva) as *const u8, f.entry.len()) };
        if got != f.entry {
            tracing::warn!("hook: instance list guard not placed, the image differs at title+{:#x}: {got:02x?}; {WITHOUT}", f.rva);
            return;
        }
    }
    let _ = TABLE.set((t, base));
    for (f, hook, original) in places {
        // SAFETY: as above, and no title code runs yet; the entry is whole
        // instructions without a relative operand. Each hook works without
        // the other.
        if let Err(e) = unsafe { darner_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            tracing::warn!("hook: instance list guard at title+{:#x} not placed: {e}; {WITHOUT}", f.rva);
            return;
        }
    }
    tracing::info!("hook: instance list guard on: room for {} records in {} batches", t.most_records(), t.most_batches());
}

#[cfg(test)]
mod tests {
    use super::*;

    const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    fn table() -> InstanceList {
        darner_game::hooks::hooks(RETAIL_BUILD).and_then(|h| h.instance_list).expect("the build's entry")
    }

    #[test]
    fn a_next_pointer_that_is_not_the_lists_counts_as_full() {
        let t = table();
        const BASE: usize = 0x7ffd_1ea4_0000;
        let first = BASE + t.records;
        assert_eq!(records(&t, BASE, first), 0);
        assert_eq!(records(&t, BASE, first + 96), 3);
        assert_eq!(records(&t, BASE, BASE + t.next), 47_500);
        // An object's address, as the record past the end leaves there.
        for next in [0, 0x2_6728_2200, first - 32, first + 1, BASE + t.next + 32, usize::MAX] {
            assert!(records(&t, BASE, next) >= 47_500, "{next:#x}");
        }
    }

    #[test]
    fn a_claim_takes_what_is_left_and_gives_it_back() {
        let under_way = AtomicUsize::new(0);
        let take = |wanted, used| Claim::take(&under_way, 100, wanted, move || used);
        let places = |wanted, used| take(wanted, used).map(|c| c.places);
        assert_eq!((places(20, 80), places(20, 81), places(20, 100)), (Some(20), Some(19), None));
        // One under way counts, also while its records are not in the list yet.
        let (first, second) = (take(20, 70).unwrap(), take(20, 70).unwrap());
        assert_eq!((first.places, second.places), (20, 10));
        assert!(take(1, 70).is_none());
        drop((first, second));
        assert_eq!(under_way.load(Relaxed), 0);
    }

    /// An image with the title's two functions, which add as the title does,
    /// unchecked, and what they read and write.
    #[cfg(windows)]
    mod title {
        use super::*;

        static BASE: AtomicUsize = AtomicUsize::new(0);

        pub fn word(rva: usize) -> &'static AtomicUsize {
            // SAFETY: committed by `image`, aligned, never freed.
            unsafe { AtomicUsize::from_ptr((BASE.load(Relaxed) + rva) as *mut usize) }
        }

        extern "system" fn one(object: usize) -> usize {
            let at = word(table().next).fetch_add(InstanceList::RECORD, SeqCst);
            // SAFETY: the list, or (unguarded) the first bytes behind it.
            unsafe { (at as *mut usize).write(object) };
            at
        }

        extern "system" fn batch(job: *const usize, batch: *const u32) -> usize {
            // SAFETY: the tests' job and batch, and the lists they name.
            unsafe {
                let found = *batch.add(1) as usize;
                let next = *((*job + table().scan_next_at) as *const usize);
                if found != 0 {
                    let at = AtomicUsize::from_ptr(next as *mut usize).fetch_add(found * InstanceList::RECORD, SeqCst);
                    (0..found).for_each(|n| ((at + n * InstanceList::RECORD) as *mut usize).write(0x1234_5678));
                    word(table().batches_used).fetch_add(1, SeqCst);
                }
                found
            }
        }

        pub fn image() -> usize {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn VirtualAlloc(at: *const u8, bytes: usize, kind: u32, protect: u32) -> *mut u8;
            }
            let t = table();
            // SAFETY: a reservation of our own and pages of it, for good.
            unsafe {
                let base = VirtualAlloc(std::ptr::null(), t.next + 0x1_0000, 0x2000, 4) as usize;
                assert_ne!(base, 0);
                let lists = (base + t.batches) as *const u8;
                assert!(!VirtualAlloc(lists, t.next + 0x8000 - t.batches, 0x1000, 4).is_null());
                // add rsp, 20h (the second only); pop rbx, rdi, rsi; mov rax, to; jmp rax.
                for (f, undo, to) in
                    [(t.add, &[][..], one as *const () as usize), (t.add_batch, &[0x48, 0x83, 0xC4, 0x20], batch as *const () as usize)]
                {
                    let code = [f.entry, undo, &[0x5B, 0x5F, 0x5E, 0x48, 0xB8], &to.to_le_bytes(), &[0xFF, 0xE0]].concat();
                    let at = VirtualAlloc((base + f.rva) as *const u8, 64, 0x1000, 0x40);
                    assert!(!at.is_null());
                    std::ptr::copy_nonoverlapping(code.as_ptr(), (base + f.rva) as *mut u8, code.len());
                }
                BASE.store(base, Relaxed);
                base
            }
        }
    }

    /// The title's own functions, called where the title calls them: the
    /// next-record pointer behind the list stays what it is.
    #[cfg(windows)]
    #[test]
    fn the_title_adds_no_record_past_the_end() {
        let t = table();
        let base = title::image();
        install(RETAIL_BUILD, base);
        // SAFETY: the image's functions, with their signatures.
        let (add, add_batch) = unsafe {
            (
                std::mem::transmute::<usize, extern "system" fn(usize) -> usize>(base + t.add.rva),
                std::mem::transmute::<usize, extern "system" fn(*const usize, *mut u32) -> usize>(base + t.add_batch.rva),
            )
        };
        let (next, used) = (title::word(t.next), title::word(t.batches_used));
        let fill = |records: usize, batches: usize| {
            next.store(base + t.records + records * InstanceList::RECORD, SeqCst);
            used.store(batches, SeqCst);
        };
        let scan_of = |next_at: usize| {
            let mut scan = vec![0usize; t.scan_next_at / 8 + 1];
            scan[t.scan_next_at / 8] = next_at;
            scan
        };
        let scan = scan_of(base + t.next);
        // How many records of a batch the title adds.
        let batch = |found: u32| add_batch(&(scan.as_ptr() as usize), [320, found].as_mut_ptr());
        let (most, end) = (t.most_records(), base + t.next);

        // One record, then a batch, that find the list full.
        fill(most - 1, 0);
        add(7);
        assert_eq!(next.load(SeqCst), end);
        add(7);
        assert_eq!(next.load(SeqCst), end, "a record past the end");
        fill(most - 300, 0);
        assert_eq!((batch(320), next.load(SeqCst)), (300, end), "a batch past the end");
        assert_eq!((batch(320), next.load(SeqCst), used.load(SeqCst)), (0, end, 1));

        // The batches' own list, and one with room in both.
        fill(0, t.most_batches());
        assert_eq!((batch(320), used.load(SeqCst)), (0, t.most_batches()));
        fill(0, t.most_batches() - 1);
        assert_eq!((batch(320), batch(0), next.load(SeqCst)), (320, 0, base + t.records + 320 * 32));

        // Another scan's list is left alone.
        let mut other = vec![0usize; 1 + 320 * 4];
        other[0] = &raw const other[1] as usize;
        let elsewhere = scan_of(other.as_ptr() as usize);
        fill(most, 0);
        assert_eq!(add_batch(&(elsewhere.as_ptr() as usize), [320, 320].as_mut_ptr()), 320);
        assert_eq!(next.load(SeqCst), end);

        // Eight threads at once, with three times what fits.
        fill(0, 0);
        std::thread::scope(|s| {
            for thread in 0..8 {
                let (scan, batch_of) = (scan.as_ptr() as usize, add_batch);
                s.spawn(move || {
                    for n in 0..110 {
                        batch_of(&scan, [320, 1 + (n * 37 + thread) % 320].as_mut_ptr());
                        add(7);
                    }
                });
            }
        });
        assert!((base + t.records..=end).contains(&next.load(SeqCst)));
        while batch(320) != 0 {}
        assert_eq!(next.load(SeqCst), end);
        assert_eq!((RECORDS.load(SeqCst), BATCHES.load(SeqCst)), (0, 0));
    }
}
