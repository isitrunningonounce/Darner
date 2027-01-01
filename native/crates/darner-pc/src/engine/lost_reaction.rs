//! A reaction for somebody who cannot have one is thrown away.
//!
//! When something hits a person, the title makes a reaction (an "event"), looks up the part of that person that takes reactions, and hands it over. Not
//! everybody has that part, or still has it: then the lookup says 0, and the title reads through that (+0x871cd2, reading 0x8). A player met it by pushing
//! a boat into people. The title can throw a reaction away, and does so when its receiver does not want it: the reaction is taken down, and its place goes
//! back to where it came from. Nothing of that needs the receiver. So where there is none, that is what happens.
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

/// Hands a reaction to who is to have it: the part of the person that takes them, and what holds the reaction.
const HAND: usize = 0x0087_1cb0;
const ENTRY: [u8; 11] = [0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x60, 0x48];
/// Of [`ENTRY`], so many bytes are the whole instructions that make room for the jump.
const WHOLE: usize = 10;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static THROWN: AtomicU64 = AtomicU64::new(0);

/// A reaction begins with its functions' table; the first of them takes it down (1: and gives its memory back).
type TakeDown = extern "system" fn(*mut u8, u32);

/// What `held` holds is taken down, as the title does it itself. With nothing in it, the title only gives the holder's place back.
///
/// # Safety
/// `held` is 0 or a holder of the title's, whose first word is 0 or a reaction that nobody else has.
unsafe fn throw_away(held: *mut *mut u8) -> bool {
    if held.is_null() {
        return false;
    }
    // SAFETY: by contract.
    unsafe {
        let reaction = held.read();
        if reaction.is_null() {
            return false;
        }
        let take_down = reaction.cast::<*const TakeDown>().read().read();
        take_down(reaction, 1);
        held.write(std::ptr::null_mut());
    }
    true
}

extern "system" fn hand(receiver: *mut u8, held: *mut *mut u8) {
    // SAFETY: what the title hands over is its receiver's alone from here on; without one, nobody's.
    if receiver.is_null() && unsafe { throw_away(held) } {
        let times = THROWN.fetch_add(1, Relaxed) + 1;
        if times.is_power_of_two() {
            tracing::info!("the engine: a reaction was for somebody who cannot have one, and is thrown away ({times} so far)");
        }
    }
    // SAFETY: the title's function, with what it was given. (Where the holder is empty by now it does not look at the receiver.)
    unsafe {
        let original: extern "system" fn(*mut u8, *mut *mut u8) = std::mem::transmute(ORIGINAL.load(Relaxed));
        original(receiver, held)
    }
}

/// Where something has changed the place before us, it stays as it is.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) {
    // SAFETY: by contract.
    if unsafe { ((base + HAND) as *const [u8; ENTRY.len()]).read_unaligned() } != ENTRY {
        tracing::warn!("the engine: what hands reactions over at +{HAND:#x} is another, and stays as it is");
        return;
    }
    // SAFETY: by contract; the bytes are whole instructions, and are compared.
    if let Err(e) = unsafe { darner_loader::detour(base + HAND, &ENTRY[..WHOLE], &[], hand as extern "system" fn(*mut u8, *mut *mut u8) as usize, &ORIGINAL) } {
        tracing::warn!("the engine: reactions for nobody are not caught: {e}");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use super::*;

    static TAKEN_DOWN: AtomicU32 = AtomicU32::new(0);
    /// What the title's function was given last: the receiver, and what the holder held by then.
    static GIVEN: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

    extern "system" fn take_down(_: *mut u8, and_its_memory: u32) {
        TAKEN_DOWN.fetch_add(and_its_memory, Relaxed);
    }

    extern "system" fn titles(receiver: *mut u8, held: *mut *mut u8) {
        GIVEN[0].store(receiver as usize, Relaxed);
        // SAFETY: the test's own holder, or none.
        GIVEN[1].store(if held.is_null() { 0 } else { unsafe { held.read() as usize } }, Relaxed);
    }

    /// One test, as they share what the title's function was given.
    #[test]
    fn a_reaction_for_nobody_is_thrown_away_and_every_other_is_handed_over() {
        ORIGINAL.store(titles as extern "system" fn(*mut u8, *mut *mut u8) as usize, Relaxed);
        let table: [TakeDown; 1] = [take_down];
        let mut reaction = [table.as_ptr() as usize, 7];
        let reaction = reaction.as_mut_ptr().cast::<u8>();
        let mut person = [0u8; 16];

        let mut held = reaction;
        hand(person.as_mut_ptr(), &mut held);
        assert_eq!(TAKEN_DOWN.load(Relaxed), 0);
        assert_eq!([0, 1].map(|i| GIVEN[i].load(Relaxed)), [person.as_ptr() as usize, reaction as usize], "as the title does it");

        hand(std::ptr::null_mut(), &mut held);
        assert_eq!(TAKEN_DOWN.load(Relaxed), 1, "taken down once, with its memory");
        assert!(held.is_null());
        assert_eq!([0, 1].map(|i| GIVEN[i].load(Relaxed)), [0, 0], "the title gives the empty holder's place back");

        // (No reaction in it, and no holder at all: the title deals with both.)
        hand(std::ptr::null_mut(), &mut held);
        hand(std::ptr::null_mut(), std::ptr::null_mut());
        assert_eq!(TAKEN_DOWN.load(Relaxed), 1);
    }
}
