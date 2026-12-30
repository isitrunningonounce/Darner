//! Whether a list was handed over to a queue of the card, for whoever must not count on what it does before that. A list the engine begins anew, or
//! throws away, never runs: nothing it was to build, copy or write is there.
use std::sync::atomic::{
    AtomicBool, AtomicU8,
    Ordering::{Acquire, Release},
};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

const OPEN: u8 = 0;
const OVER: u8 = 1;
const LOST: u8 = 2;

/// What became of one list.
#[derive(Clone, Debug)]
pub(super) struct Handed(Arc<AtomicU8>);

impl Handed {
    /// It may still be handed over.
    pub(super) fn is_open(&self) -> bool {
        self.0.load(Acquire) == OPEN
    }

    /// It was handed over.
    pub(super) fn is_over(&self) -> bool {
        self.0.load(Acquire) == OVER
    }

    /// It will never run.
    pub(super) fn is_lost(&self) -> bool {
        self.0.load(Acquire) == LOST
    }
}

/// The lists somebody asks about that are still open, by their numbers ([`super::recorder::Open::name`]).
static ASKED: Mutex<Vec<(u64, Weak<AtomicU8>)>> = Mutex::new(Vec::new());
static ANY: AtomicBool = AtomicBool::new(false);

fn asked() -> MutexGuard<'static, Vec<(u64, Weak<AtomicU8>)>> {
    ASKED.lock().unwrap_or_else(|e| e.into_inner())
}

/// What becomes of the open list `number`.
pub(super) fn of(number: u64) -> Handed {
    let mut all = asked();
    if let Some(there) = all.iter().find(|(n, _)| *n == number).and_then(|(_, state)| state.upgrade()) {
        return Handed(there);
    }
    all.retain(|(_, state)| state.strong_count() != 0);
    let state = Arc::new(AtomicU8::new(OPEN));
    all.push((number, Arc::downgrade(&state)));
    ANY.store(true, Release);
    Handed(state)
}

fn becomes(number: u64, what: u8) {
    if !ANY.load(Acquire) {
        return;
    }
    let mut all = asked();
    all.retain(|(n, state)| {
        let Some(state) = state.upgrade().filter(|_| *n == number) else { return *n != number };
        state.store(what, Release);
        false
    });
    ANY.store(!all.is_empty(), Release);
}

/// List `number` goes to a queue.
pub(super) fn over(number: u64) {
    becomes(number, OVER);
}

/// List `number` is thrown away.
pub(super) fn lost(number: u64) {
    becomes(number, LOST);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_open_until_it_is_handed_over_or_thrown_away() {
        // (Numbers no list has: other tests run beside this one.)
        let [a, b] = [u64::MAX, u64::MAX - 1];
        let (first, second, same) = (of(a), of(b), of(a));
        assert!([&first, &second].iter().all(|l| l.is_open() && !l.is_over() && !l.is_lost()));
        over(a);
        assert!(first.is_over() && same.is_over() && !second.is_over() && !second.is_lost());
        lost(b);
        assert!(second.is_lost() && !second.is_over() && first.is_over() && !first.is_open() && !second.is_open());
    }
}
