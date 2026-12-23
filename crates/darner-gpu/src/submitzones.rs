//! The submit path's zones in the profiler (builds that are its client,
//! `darner_tracy::ON`; nothing otherwise): the title's queue calls and
//! present, the frame event wait, the layer's places around a submission
//! ([`enter`]), the stages of a submission one after another inside it
//! ([`submission`], [`to`]), and the waits and host calls inside those
//! ([`within`], [`host`]).
//!
//! A place entered is a zone until its guard goes; a stage is a zone from
//! its [`to`] until the next one or the end of the place it is in. A place
//! entered inside a stage is a zone inside the stage's, its own stages end
//! with it, and the stage goes on after it: zones end in the order they
//! began.
//! A reader of the trace finds the frames by "the title's present".

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
use darner_tracy::Zone;

/// A place or stage that has a zone (and its time in [`SPENT`]).
#[derive(Clone, Copy)]
pub(crate) enum Place {
    // `Host::submit`, stage by stage.
    /// Waiting for the submission lock.
    Lock,
    /// `plan_card_order`.
    Plan,
    /// `late_blocked` and the settle or wait it asks for.
    Blocked,
    /// The sweep, with the settle made for it.
    Sweep,
    /// `make_waiting`, `shadow::preparing`.
    Begin,
    /// The one write-watch asking, its rechecks and the settles they ask for.
    AskOnce,
    /// `run_deferred` of each list (with its planned fills' wait).
    Steps,
    /// `prelude` of each list.
    Preludes,
    /// `Batch::flush`.
    Flush,
    /// `ask_once_end`, `take_snapshots`, the settle for card results.
    Snapshots,
    PiecesSend,
    TextureSend,
    /// The small copies themselves (`Host::small_and_heap_send`) and the copy
    /// queue's signal.
    SmallSend,
    /// `heapfeed::cut`: the feed's lock, and the wait for the bytes other
    /// threads still write in place. Inside [`Place::SmallSend`], timed apart.
    CutWait,
    /// `sparse::send`: tile mappings of reserved buffers. Inside
    /// [`Place::SmallSend`], timed apart.
    TilesSend,
    CardBefore,
    /// The host's `ExecuteCommandLists` of the lists, its `Signal`, the
    /// card clock's signal.
    Execute,
    /// After the send: the ranges the flight declares, until the return.
    After,
    /// A submission that is waited for: from its execute to the return.
    Sync,
    // Outside `Host::submit`.
    /// The title's `ExecuteCommandLists`, outside what is below.
    Queue,
    /// `execute_late` around its submission: joining the line of flights.
    Join,
    /// `execute_late` after the join: the settle or wait it asks for
    /// (fewer than 256 lists in the air; bottom-of-pipe writes).
    Most,
    /// `land`: landed flights' lists reset and kept.
    Land,
    /// `queue::release_held`, outside the submissions it makes.
    Release,
    /// The title's present, outside the above.
    Present,
    /// The title's queue `Signal`.
    Signal,
    /// The title's queue `Wait`.
    Wait,
    /// The frame event wait (`frame::wait`, sleeping to the tick).
    FrameWait,
}

/// How many places there are ([`SPENT`]).
pub(crate) const PLACES: usize = Place::FrameWait as usize + 1;

/// Threads timed apart ([`SPENT`]); the last slot holds every thread past
/// the others.
pub(crate) const SLOTS: usize = 32;

/// Nanoseconds spent in each place and stage since the start, per thread
/// (each thread its slot, [`slot`]): a place entered inside a stage pauses
/// the stage until it ends. In every build (two clock reads a stage), for
/// the F3 panel's per-phase bar (`overlay::perf`), which takes the thread
/// that presents as the frame's and the others' as work beside it.
pub(crate) static SPENT: [[AtomicU64; PLACES]; SLOTS] = [const { [const { AtomicU64::new(0) }; PLACES] }; SLOTS];

/// The slots handed out so far.
static SLOTS_TAKEN: AtomicU64 = AtomicU64::new(0);

/// This thread's slot of [`SPENT`].
fn slot() -> usize {
    thread_local! {
        static SLOT: usize = (SLOTS_TAKEN.fetch_add(1, Ordering::Relaxed) as usize).min(SLOTS - 1);
    }
    SLOT.with(|s| *s)
}

/// [`SPENT`] now, by slot and place.
pub(crate) fn spent_now() -> [[u64; PLACES]; SLOTS] {
    std::array::from_fn(|t| std::array::from_fn(|p| SPENT[t][p].load(Ordering::Relaxed)))
}

thread_local! {
    /// The places and stages this thread is in, innermost last, each with
    /// when its time last began.
    static TIMED: RefCell<Vec<(Place, Instant)>> = const { RefCell::new(Vec::new()) };
}

/// Adds the time of the innermost place so far to [`SPENT`], from `now` on
/// (and to the part of [`Place::TextureSend`] under way, [`PART_SPENT`]).
fn count_top(stack: &mut [(Place, Instant)], now: Instant) {
    if let Some((place, since)) = stack.last_mut() {
        let ns = now.duration_since(*since).as_nanos() as u64;
        SPENT[slot()][*place as usize].fetch_add(ns, Ordering::Relaxed);
        if matches!(*place, Place::TextureSend)
            && let Some(part) = PART.get()
        {
            PART_SPENT[slot()][part as usize].fetch_add(ns, Ordering::Relaxed);
            let mut call = CALL.get();
            call[part as usize] += ns;
            CALL.set(call);
        }
        *since = now;
    }
}

/// The parts of [`Place::TextureSend`] (`Host::texture_send`), one after
/// another; together they are that stage.
#[derive(Clone, Copy)]
pub(crate) enum TexturePart {
    /// `crate::mips::submission`: the handles' lock, the kept textures' look
    /// at the card's memory, the textures moved out of nearly empty heaps.
    Submission,
    /// The mip handles' queued copies: taken, recorded, closed.
    Record,
    /// The slots showing those handles made again.
    Remakes,
    /// The texture events' drain (`Host::texture_drain`).
    Drain,
    /// Both lists sent in one call (`DARNER_WDDM_BATCH`).
    Send,
    /// The held slots that may show their texture now, and the ends of the
    /// lingers (`crate::texevents::due`, `lingered`).
    Held,
}

/// How many parts there are.
pub(crate) const PARTS: usize = TexturePart::Held as usize + 1;

/// Their names in the F3 line, in their order.
pub(crate) const PART_NAMES: [&str; PARTS] = ["submission", "record", "remakes", "drain", "send", "held"];

/// As [`SPENT`], for the parts; counted only while the F3 panel, whose line
/// in the log has them, shows.
static PART_SPENT: [[AtomicU64; PARTS]; SLOTS] = [const { [const { AtomicU64::new(0) }; PARTS] }; SLOTS];

thread_local! {
    /// The part this thread is in; none while they are not timed.
    static PART: Cell<Option<TexturePart>> = const { Cell::new(None) };
    /// The parts' time in the submission this thread is in.
    static CALL: Cell<[u64; PARTS]> = const { Cell::new([0; PARTS]) };
}

/// The most one submission took, of any thread, since [`longest_taken`]: in
/// each part, each its own submission's, and last in all of them together.
static LONGEST: [AtomicU64; PARTS + 1] = [const { AtomicU64::new(0) }; PARTS + 1];

/// [`LONGEST`], which begins anew.
pub(crate) fn longest_taken() -> [u64; PARTS + 1] {
    LONGEST.each_ref().map(|n| n.swap(0, Ordering::Relaxed))
}

/// One submission's parts into `longest`.
fn note_longest(longest: &[AtomicU64; PARTS + 1], call: [u64; PARTS]) {
    for (most, ns) in longest.iter().zip(call.into_iter().chain([call.iter().sum::<u64>()])) {
        most.fetch_max(ns, Ordering::Relaxed);
    }
}

/// [`PART_SPENT`] now, by slot and part.
pub(crate) fn parts_now() -> [[u64; PARTS]; SLOTS] {
    std::array::from_fn(|t| std::array::from_fn(|p| PART_SPENT[t][p].load(Ordering::Relaxed)))
}

/// The stage goes on in `part`: one atomic read while the panel is hidden.
pub(crate) fn texture_part(part: TexturePart) {
    if crate::overlay::perf::size() == crate::overlay::perf::Size::Medium {
        begin_part(Some(part));
    }
}

/// The last part ends here, whether or not the panel still shows.
pub(crate) fn texture_parts_end() {
    parts_end(&LONGEST);
}

/// [`texture_parts_end`], noted in `longest`.
fn parts_end(longest: &[AtomicU64; PARTS + 1]) {
    if PART.get().is_some() {
        begin_part(None);
        note_longest(longest, CALL.replace([0; PARTS]));
    }
}

/// The time so far goes to the part under way, and from here on to `part`.
fn begin_part(part: Option<TexturePart>) {
    TIMED.with(|t| count_top(&mut t.borrow_mut(), Instant::now()));
    PART.set(part);
}

/// Times `place` from now, inside what the thread is in.
fn time_enter(place: Place) {
    let now = Instant::now();
    TIMED.with(|t| {
        let mut t = t.borrow_mut();
        count_top(&mut t, now);
        t.push((place, now));
    });
}

/// Ends the innermost place's time; the one it was inside goes on.
fn time_leave() {
    let now = Instant::now();
    TIMED.with(|t| {
        let mut t = t.borrow_mut();
        count_top(&mut t, now);
        t.pop();
        if let Some((_, since)) = t.last_mut() {
            *since = now;
        }
    });
}

/// The innermost place becomes `place` (the next stage).
fn time_to(place: Place) {
    TIMED.with(|t| {
        let mut t = t.borrow_mut();
        if t.is_empty() {
            return;
        }
        count_top(&mut t, Instant::now());
        if let Some(top) = t.last_mut() {
            top.0 = place;
        }
    });
}

/// A wait or host call inside a place ([`within`]).
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// Waiting for flights to land, or for the card.
    Landings,
    /// Waiting for the submission lock outside a submission.
    Lock,
    /// A host call of the layer's own: list resets and closes,
    /// `ExecuteCommandLists`, `UpdateTileMappings`, signals.
    Host,
}

thread_local! {
    /// The zone of the stage this thread is in.
    static STAGE: RefCell<Option<Zone>> = const { RefCell::new(None) };
}

fn of(place: Place) -> Zone {
    use darner_tracy::location as at;
    if !darner_tracy::connected() {
        return Zone::off();
    }
    Zone::at(match place {
        Place::Lock => at!("submit: the submission lock"),
        Place::Plan => at!("submit: plan_card_order"),
        Place::Blocked => at!("submit: late_blocked"),
        Place::Sweep => at!("submit: sweep"),
        Place::Begin => at!("submit: make_waiting"),
        Place::AskOnce => at!("submit: the write-watch asking"),
        Place::Steps => at!("submit: steps (copies, refreshes, fills)"),
        Place::Preludes => at!("submit: preludes"),
        Place::Flush => at!("submit: flushes"),
        Place::Snapshots => at!("submit: snapshots"),
        Place::PiecesSend => at!("submit: pieces_send"),
        Place::TextureSend => at!("submit: texture_send"),
        Place::SmallSend => at!("submit: small_send"),
        Place::CutWait => at!("submit: the heap cut's wait"),
        Place::TilesSend => at!("submit: tile mappings"),
        Place::CardBefore => at!("submit: card_before"),
        Place::Execute => at!("submit: execute and signal"),
        Place::After => at!("submit: after the send"),
        Place::Sync => at!("submit: waited-for submission"),
        Place::Queue => at!("the title's ExecuteCommandLists"),
        Place::Join => at!("execute_late: join the line"),
        Place::Most => at!("execute_late: the wait under 256 lists"),
        Place::Land => at!("land: lists reset"),
        Place::Release => at!("release_held"),
        Place::Present => at!("the title's present"),
        Place::Signal => at!("the title's queue Signal"),
        Place::Wait => at!("the title's queue Wait"),
        Place::FrameWait => at!("frame event wait"),
    })
}

/// A place's zone and the stage it interrupts, until the guard goes.
#[must_use]
pub(crate) struct Opened {
    zone: Option<Zone>,
    outer: Option<Zone>,
}

/// In `place` until the guard goes.
pub(crate) fn enter(place: Place) -> Opened {
    time_enter(place);
    if !darner_tracy::ON {
        return Opened { zone: None, outer: None };
    }
    let zone = of(place);
    let outer = STAGE.with(|s| s.take());
    Opened { zone: Some(zone), outer }
}

/// `Host::submit` until the guard goes: its first stage is the lock.
pub(crate) fn submission() -> Opened {
    time_enter(Place::Lock);
    if !darner_tracy::ON {
        return Opened { zone: None, outer: None };
    }
    let zone = darner_tracy::zone!("submission");
    let outer = STAGE.with(|s| s.replace(Some(of(Place::Lock))));
    Opened { zone: Some(zone), outer }
}

impl Drop for Opened {
    fn drop(&mut self) {
        time_leave();
        if !darner_tracy::ON {
            return;
        }
        // Its last stage, then itself, then the stage it interrupted
        // goes on: zones end in the order they began.
        drop(STAGE.with(|s| s.take()));
        drop(self.zone.take());
        let outer = self.outer.take();
        STAGE.with(|s| *s.borrow_mut() = outer);
    }
}

/// The next stage of a submission (or the next part of a place).
pub(crate) fn to(place: Place) {
    time_to(place);
    if !darner_tracy::ON {
        return;
    }
    drop(STAGE.with(|s| s.take()));
    let next = of(place);
    STAGE.with(|s| *s.borrow_mut() = Some(next));
}

/// A wait or host call, a zone until it goes.
pub(crate) fn within(kind: Kind) -> Zone {
    use darner_tracy::location as at;
    if !darner_tracy::connected() {
        return Zone::off();
    }
    Zone::at(match kind {
        Kind::Landings => at!("wait: landings or the card"),
        Kind::Lock => at!("wait: the submission lock"),
        Kind::Host => at!("host call"),
    })
}

/// `f`, a host call of the layer's own ([`Kind::Host`]).
pub(crate) fn host<R>(f: impl FnOnce() -> R) -> R {
    let _host = within(Kind::Host);
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spent(place: Place) -> u64 {
        SPENT[slot()][place as usize].load(Ordering::Relaxed)
    }

    /// A stage's time goes to it until the next stage; a place entered
    /// inside it pauses it and counts on its own.
    #[test]
    fn stages_and_places_inside_them_are_timed_apart() {
        let wait = || std::thread::sleep(std::time::Duration::from_millis(20));
        let before = [Place::Lock, Place::Steps, Place::Land].map(spent);
        {
            let _submission = submission();
            wait();
            to(Place::Steps);
            wait();
            {
                let _inside = enter(Place::Land);
                wait();
            }
            wait();
        }
        let after = [Place::Lock, Place::Steps, Place::Land].map(spent);
        let ms = |i: usize| (after[i] - before[i]) / 1_000_000;
        assert!(ms(0) >= 19 && ms(0) < 200, "lock {}", ms(0));
        assert!(ms(1) >= 38 && ms(1) < 300, "steps {}", ms(1));
        assert!(ms(2) >= 19 && ms(2) < 200, "land {}", ms(2));
        assert!(TIMED.with(|t| t.borrow().is_empty()));
    }

    /// The parts add up to their stage: a place entered inside one is in
    /// neither, and what follows the last part is in none.
    #[test]
    fn the_parts_of_the_texture_stage_add_up_to_it() {
        let wait = || std::thread::sleep(std::time::Duration::from_millis(20));
        let parts = || parts_now()[slot()];
        let (before, stage) = (parts(), spent(Place::TextureSend));
        let _submission = submission();
        to(Place::TextureSend);
        begin_part(Some(TexturePart::Submission));
        wait();
        begin_part(Some(TexturePart::Record));
        {
            let _inside = enter(Place::Land);
            wait();
        }
        wait();
        let longest = [const { AtomicU64::new(0) }; PARTS + 1];
        parts_end(&longest);
        // (The whole has what ran before the first part besides.)
        let after = parts();
        let took: Vec<u64> = after.iter().zip(before).map(|(a, b)| a - b).collect();
        let whole = spent(Place::TextureSend) - stage;
        let sum: u64 = took.iter().sum();
        assert!(took[0] >= 19_000_000 && took[1] >= 19_000_000, "{took:?}");
        assert!(took[2..].iter().all(|&ns| ns == 0), "{took:?}");
        assert!(sum <= whole && whole - sum < 15_000_000, "{sum} of {whole}");
        to(Place::SmallSend);
        wait();
        to(Place::CardBefore);
        assert_eq!(parts(), after);
        // Noted, and the next submission begins from nothing.
        assert_eq!(CALL.get(), [0; PARTS]);
        assert_eq!(longest[PARTS].load(Ordering::Relaxed), sum);
    }

    /// One long submission among short ones is what shows, and each part's
    /// longest may be another submission's.
    #[test]
    fn the_longest_submission_shows_among_short_ones() {
        let longest = [const { AtomicU64::new(0) }; PARTS + 1];
        for call in [[1, 1, 1, 0, 0, 0], [0, 2, 3000, 0, 0, 0], [5, 0, 1, 0, 0, 0]] {
            note_longest(&longest, call);
        }
        assert_eq!(longest.map(AtomicU64::into_inner), [5, 2, 3000, 0, 0, 0, 3002]);
    }
}
