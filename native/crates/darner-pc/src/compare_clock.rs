//! The title's clock stands at nine in the morning while "Compare a change" measures ([`crate::compare`]): the light and the shadows of every turn are
//! the same then. It is set after each update of the scripts, as the trainer's clocks are ([`crate::trainer`]), and the hour that was there before is
//! set again when nothing is compared any more.
//!
//! Not in a cutscene or without a player, which may need the title's own hour.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, TryLockError};
use std::time::{Duration, Instant};

use crate::scripthook::{self, Native};

const GET_CLOCK_HOURS: Native = Native { rva: 0x3cd_0e10, hash: 0x3d4e_6e66_37d3_0df7 };
const GET_CLOCK_MINUTES: Native = Native { rva: 0x3cd_0e60, hash: 0x47dc_2440_b1e9_ddce };
const SET_CLOCK_TIME: Native = Native { rva: 0x3cd_69a0, hash: 0x04d2_1127_c5ad_3a60 };

const AT: (u32, u32) = (9, 0);
/// The light of another hour comes over some seconds: what bounces around, the clouds, the brightness.
const SETTLES: Duration = Duration::from_secs(10);

/// The clock can be set at all.
static CAN: AtomicBool = AtomicBool::new(false);
static SETTLED: AtomicBool = AtomicBool::new(false);
static HELD: Mutex<Held> = Mutex::new(Held { since: None });

/// Since when it is held, and the hour that was there before.
struct Held {
    since: Option<(Instant, (u32, u32))>,
}

/// What an update has to set.
#[derive(Debug, PartialEq)]
enum Set {
    Nothing,
    /// The first time, too.
    Ours,
    Back((u32, u32)),
}

impl Held {
    /// `free`: no cutscene, and the player is there.
    fn turn(&mut self, wanted: bool, free: bool, now: Instant, clock: impl FnOnce() -> (u32, u32)) -> Set {
        match (wanted, free) {
            (_, false) => Set::Nothing,
            (true, true) => {
                self.since.get_or_insert_with(|| (now, clock()));
                Set::Ours
            }
            (false, true) => self.since.take().map_or(Set::Nothing, |(_, before)| Set::Back(before)),
        }
    }

    fn settled(&self, now: Instant) -> bool {
        self.since.is_some_and(|(since, _)| now.saturating_duration_since(since) >= SETTLES)
    }
}

/// After [`scripthook::install`].
pub(crate) fn install() {
    if !scripthook::check(&[GET_CLOCK_HOURS, GET_CLOCK_MINUTES, SET_CLOCK_TIME]) || !crate::engine::cutscene_question::safe() {
        tracing::warn!("compare: the clock cannot be set: the hour runs on while it measures");
        return;
    }
    CAN.store(true, Relaxed);
    scripthook::each_update(turn);
}

/// The light is that of the hour. (Where the clock cannot be set, nobody waits for it.)
pub(crate) fn settled() -> bool {
    !CAN.load(Relaxed) || SETTLED.load(Relaxed)
}

/// The clock is this one's: no other may set it ([`crate::trainer`]).
pub(crate) fn holds() -> bool {
    CAN.load(Relaxed) && crate::compare::runs()
}

fn turn() {
    // (Several workers run updates: one of them is enough.)
    let mut held = match HELD.try_lock() {
        Ok(held) => held,
        Err(TryLockError::Poisoned(held)) => held.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    let wanted = crate::compare::runs();
    if !wanted && held.since.is_none() {
        return;
    }
    let first = held.since.is_none();
    let now = Instant::now();
    // SAFETY: on the script thread, after its update; the functions were checked in `install`.
    let call = |native, args: &[u64]| unsafe { scripthook::call(native, args) };
    let set = |(h, m): (u32, u32)| _ = call(SET_CLOCK_TIME, &[u64::from(h), u64::from(m), 0, 0]);
    match held.turn(wanted, crate::idle_camera::played(), now, || (call(GET_CLOCK_HOURS, &[])[0] as u32, call(GET_CLOCK_MINUTES, &[])[0] as u32)) {
        Set::Nothing => {}
        Set::Ours => {
            set(AT);
            if let Some((_, (h, m))) = held.since.filter(|_| first) {
                tracing::info!("compare: the clock stands at {}:{:02} (it was {h}:{m:02})", AT.0, AT.1);
            }
        }
        Set::Back((h, m)) => {
            set((h, m));
            tracing::info!("compare: the clock is back at {h}:{m:02} and runs on");
        }
    }
    SETTLED.store(held.settled(now), Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_stands_while_it_is_wanted_and_goes_back_once() {
        let (mut held, start) = (Held { since: None }, Instant::now());
        let after = |s| start + Duration::from_secs(s);
        let no = || -> (u32, u32) { panic!("nobody asks the hour now") };
        assert_eq!(held.turn(false, true, start, no), Set::Nothing);
        assert_eq!(held.turn(true, false, start, no), Set::Nothing, "not in a cutscene");
        assert!(!held.settled(after(99)), "it was never set");
        assert_eq!(held.turn(true, true, start, || (21, 40)), Set::Ours);
        assert_eq!(held.turn(true, true, after(5), no), Set::Ours);
        assert!(!held.settled(after(9)) && held.settled(after(10)));
        assert_eq!(held.turn(false, false, after(20), no), Set::Nothing, "a cutscene: later");
        assert_eq!(held.turn(false, true, after(21), no), Set::Back((21, 40)));
        assert_eq!(held.turn(false, true, after(22), no), Set::Nothing);
    }
}
