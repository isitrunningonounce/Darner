//! `DARNER_SHORT_HOLD=1` (off by default): the title's hold before its world
//! (`super::wait_until_all_made`) ends when every compute pipeline and every
//! graphics pipeline an earlier run drew with (`drawn-pipelines.txt`) is made.
//! The rest, which no draw of an earlier run asked for, is made beside play.
//!
//! - Two lanes: the rest waits behind all the others from its creation on
//!   ([`takes`]), so what the hold waits for is made first. A quad mask variant
//!   an earlier run drew with, and what the world's load keeps
//!   (`DARNER_KEEP_WORLD_LOAD`), are not of the rest.
//! - The hold ends early only with a list that fits this title ([`fits`]):
//!   else (a new install, another version of the title, a run or two of
//!   drawing) the title is held until everything is made, as without the
//!   switch. The list holds the title's own pipelines, whatever the card: on
//!   another card or driver it fits as well, and those in it are made anew
//!   before the world.
//! - The title goes on only when the workers that were at one of the rest are
//!   done with it, but for those that go on beside play ([`step`]): a dozen
//!   compiles begun while it was held would have its own put off.
//! - Beside play one or two of the workers take of the rest, on a PC with fewer
//!   than 8 logical processors none ([`workers_for`]): it is made at its first
//!   draw then, or by a preload or the workers at the next start, and leaves
//!   the queue when the title goes on ([`after_hold`]). They stay
//!   below normal priority as all of them are, and take one only when nothing
//!   the title created since or asks for is queued. A draw that needs one of the
//!   rest puts it ahead and waits for it, and makes it itself or raises its
//!   maker, as for any other pipeline (`super::ready`).
//! - Nothing of the rest stays in memory: made for its blob and let go
//!   (`super::Pending::release_if_unasked`). A compile takes memory while it
//!   runs, so one of the rest begins only with room for it to spare
//!   ([`has_room`]): a title thread's own compile must not be put off for it. A
//!   PC with 16 GB may have none for a whole session.
//!   Once drawn pipelines are no longer kept for lack of commit, the rest is
//!   given up ([`give_up`]): each is then made at its first draw, or in the
//!   next run.
//! - None is begun while F1's benchmark settles or flies
//!   (`crate::route::benchmark_runs`).
//! - The title's watchdog is not fed for the rest, and it is not counted on the
//!   screen once the title no longer waits for it ([`others`], [`shown`]).
//!
//! A trial switch: it goes once measured, with this on for all or taken out.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use super::{
    AT_PHASES, BUSY, DRAWN_COMMIT_LOW, DRAWN_LOW_COMMIT_HEADROOM_BYTES, HEARTBEAT, NOT_QUEUED, PHASES_DONE, Pending,
    QUEUE, QUEUED, SystemCommit, WAITING, drawn_keys, keep_drawn_pipelines_enabled, keep_graphics_pipelines, ported_hold,
    say_drained, total_ram_gib,
};
use crate::memguard::Verdict;

/// The fewest pipelines the list must hold, and the title must have created of
/// them, for the hold to end early: as the preload's `--used` asks of the list
/// (the app's `preload.rs`, `USED_LIST_MIN`).
const LEAST: u64 = 1000;
/// Commit headroom kept over the floor under which drawn pipelines are no
/// longer kept, so that the rest does not take the PC there.
const COMMIT_ROOM: u64 = 1 << 30;
/// The most a compile is taken to need when room for one of the rest is looked
/// for. A paused rest measures no compiles: after a single one of 6 GB the
/// learned figure would keep it paused for good, on a PC with 32 GB too.
const COMPILE_MOST: u64 = 2 << 30;
/// The most workers that take of the rest beside play ([`workers_for`]).
const WORKERS_MOST: usize = 2;
/// Why the rest is given up ([`give_up`]).
pub(super) const LOW_COMMIT: &str = "the PC is low on commit";
const NO_WORKER: &str = "the PC has too few processors to make it beside play";
/// How often the PC's memory is looked at for the rest.
const LOOK_MS: u64 = 250;
/// How soon a worker that may take of the rest looks again by itself.
pub(super) const LOOK_AGAIN: Duration = Duration::from_millis(500);

/// The rest that is queued or being made: part of [`WAITING`].
static LEFT: AtomicU64 = AtomicU64::new(0);
/// Those of the rest that left the queue made (or put off).
static DONE: AtomicU64 = AtomicU64::new(0);
/// Those given up unmade ([`give_up`]).
static GIVEN_UP: AtomicU64 = AtomicU64::new(0);
/// Graphics pipelines the title created in this run that are in the list.
static CREATED_DRAWN: AtomicU64 = AtomicU64::new(0);
/// Whether the list fits ([`may_let_go`]).
static FITS: AtomicBool = AtomicBool::new(false);
/// Whether the hold ended with some of the rest left ([`step`]), when
/// (`crate::host::now_ms`), and how many workers take of it since.
static LET_GO: AtomicBool = AtomicBool::new(false);
static LET_GO_MS: AtomicU64 = AtomicU64::new(0);
static WORKERS: AtomicUsize = AtomicUsize::new(0);
/// The pipelines an earlier run drew a quad mask variant of
/// (`quad-pipelines.txt`), read once in [`on`]: [`takes`] looks under the
/// queue's lock.
static QUADS: OnceLock<std::collections::HashSet<String>> = OnceLock::new();

/// The value of `DARNER_SHORT_HOLD`: on only for `1`.
fn parse_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Whether the rest is told apart in this run.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if !parse_on(std::env::var("DARNER_SHORT_HOLD").ok().as_deref()) {
            return false;
        }
        // Not kept, the drawn ones would be made again at their draws; all kept,
        // the rest would grow the process while the title plays; and where draws
        // do not wait in full (`super::waits_for_all`), they would be dropped.
        // (The heartbeat is set before the title runs, or not at all.)
        if ported_hold()
            || !keep_drawn_pipelines_enabled()
            || keep_graphics_pipelines()
            || HEARTBEAT.load(Ordering::Relaxed) == 0
        {
            tracing::info!(
                "pipelines (DARNER_SHORT_HOLD): off, all are made at the menu, drawn pipelines are not kept, all are \
                 kept, or draws do not wait in full"
            );
            return false;
        }
        let listed = drawn_keys().len() as u64;
        let on = listed >= LEAST;
        if on {
            let _ = QUADS.set(super::super::created::quads());
        }
        tracing::info!(on, listed, least = LEAST, "pipelines (DARNER_SHORT_HOLD): the list of drawn pipelines");
        on
    })
}

/// At the title's creation of `p`, before it is queued: counted if an earlier
/// run drew with it.
pub(super) fn created(p: &Pending) {
    if on() && !p.computes() && drawn_keys().contains(p.key()) && !p.drawn.swap(true, Ordering::Relaxed) {
        CREATED_DRAWN.fetch_add(1, Ordering::Relaxed);
    }
}

/// Whether `p`, queued now, is of the rest. Under the queue's lock, as
/// [`step`] is: none joins the rest once the hold is over.
pub(super) fn takes(p: &Pending) -> bool {
    if !on() || LET_GO.load(Ordering::Relaxed) || PHASES_DONE.load(Ordering::Relaxed) || p.computes() {
        return false;
    }
    let drawn = drawn_keys().contains(p.key()) || p.base.as_ref().is_some_and(|base| variant_drawn(base.key()));
    of_the_rest(drawn, p.world.load(Ordering::Relaxed))
}

/// Whether a graphics pipeline is of the rest: neither drawn with in an earlier
/// run nor kept for the world's load.
fn of_the_rest(drawn: bool, world: bool) -> bool {
    !drawn && !world
}

/// Whether an earlier run drew with the quad mask variant of the pipeline with
/// key `base` ([`QUADS`]).
fn variant_drawn(base: &str) -> bool {
    QUADS.get().is_some_and(|quads| quads.contains(base))
}

/// `p` is new in the queue, and of the rest. (Under the queue's lock.)
pub(super) fn count(p: &Pending) {
    p.rest.fetch_add(1, Ordering::Relaxed);
    LEFT.fetch_add(1, Ordering::Relaxed);
}

/// Takes `p` off the rest once, if it is counted there; whether it was.
fn take_off(p: &Pending) -> bool {
    p.rest.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_ok()
}

/// `p` left the queue made; before [`WAITING`] is counted down, so that what
/// [`step`] sees of the others is never too little.
pub(super) fn finished(p: &Pending) {
    if take_off(p) {
        DONE.fetch_add(1, Ordering::Relaxed);
        less(1);
    }
}

/// `n` fewer of the rest; the last one after the hold is said.
fn less(n: u64) {
    if LEFT.fetch_sub(n, Ordering::Release) == n && LET_GO.load(Ordering::Relaxed) {
        tracing::info!(
            s = crate::host::now_ms().saturating_sub(LET_GO_MS.load(Ordering::Relaxed)) / 1000,
            given_up = GIVEN_UP.load(Ordering::Relaxed),
            resident_gb = format_args!("{:.1}", crate::host::private_resident() as f64 / 1e9),
            "pipelines (DARNER_SHORT_HOLD): the rest is made (or given up)"
        );
    }
}

/// Those of the rest that left the queue made, so far.
pub(super) fn done() -> u64 {
    DONE.load(Ordering::Relaxed)
}

/// Whether a list of `listed` drawn pipelines, `created` of which the title
/// created in this run, says what this title draws with: enough of both, and at
/// least half of the list created. One of another version names few that are
/// created now; one of several versions names many, but the share falls.
fn fits(listed: u64, created: u64) -> bool {
    listed >= LEAST && created >= LEAST && created.saturating_mul(2) >= listed
}

/// Whether the hold that begins now may end early: said in the log if the
/// switch is on.
pub(super) fn may_let_go() -> bool {
    if !on() {
        return false;
    }
    let listed = drawn_keys().len() as u64;
    let created = CREATED_DRAWN.load(Ordering::Relaxed);
    let fits = fits(listed, created);
    FITS.store(fits, Ordering::Relaxed);
    tracing::info!(
        fits,
        listed,
        created,
        rest = LEFT.load(Ordering::Relaxed),
        "pipelines (DARNER_SHORT_HOLD): the drawn pipelines of earlier runs that the title created; where the list does \
         not fit, the title is held until all are made"
    );
    fits
}

/// What the title's hold does now ([`step`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Held {
    /// Something it waits for is not made yet.
    Stay,
    /// Only the rest is left, this much: from now on it is made as beside play.
    LetGo(u64),
    /// The title goes on.
    Over,
}

/// One look of the title's hold (`super::wait_until_all_made`), `short` where
/// [`may_let_go`] said so. [`Held::LetGo`] is given once, and acted on here: the
/// other workers take no more of the rest.
pub(super) fn step(short: bool) -> Held {
    if !short {
        return held(false, false, WAITING.load(Ordering::Relaxed), 0, 0, 0);
    }
    let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    // (In this order: one that is made meanwhile leaves the rest first, and is
    // then taken for one of the others for a moment, never the other way.)
    let waiting = WAITING.load(Ordering::Acquire);
    let left = LEFT.load(Ordering::Relaxed);
    let now = held(
        LET_GO.load(Ordering::Relaxed),
        true,
        waiting,
        left,
        BUSY.load(Ordering::Relaxed),
        workers() as u64,
    );
    if matches!(now, Held::LetGo(_)) {
        let logical = std::thread::available_parallelism().map_or(1, |n| n.get());
        WORKERS.store(workers_for(logical, total_ram_gib()), Ordering::Relaxed);
        LET_GO_MS.store(crate::host::now_ms(), Ordering::Relaxed);
        LET_GO.store(true, Ordering::Release);
    }
    now
}

/// [`step`] of its figures: whether the rest was `let_go` before, whether the
/// hold may be `short`, the pipelines `waiting` of which `left` are the rest, the
/// workers `busy` making one, and how many `workers` take of the rest beside
/// play. Everything is waited for unless only the rest is left; then for the
/// workers past those few to be done with theirs, and for what the title created
/// meanwhile (or in a later hold of the same run: the rest is let go once).
fn held(let_go: bool, short: bool, waiting: u64, left: u64, busy: u64, workers: u64) -> Held {
    if let_go {
        return if busy > workers || waiting > left { Held::Stay } else { Held::Over };
    }
    if waiting == 0 {
        return Held::Over;
    }
    if short && left != 0 && waiting <= left { Held::LetGo(left) } else { Held::Stay }
}

/// What is left of the rest once the title was let go, if anything.
pub(super) fn left_beside_play() -> Option<u64> {
    let left = LEFT.load(Ordering::Relaxed);
    (LET_GO.load(Ordering::Relaxed) && left != 0).then_some(left)
}

/// The title goes on: the rest leaves the queue if no worker is to make it.
/// Left there it would be counted as queued for the whole run.
pub(super) fn after_hold() {
    if LET_GO.load(Ordering::Relaxed) && workers() == 0 {
        give_up(NO_WORKER);
    }
}

/// How many workers take of the rest beside play in this run ([`workers_for`];
/// 0 until the title is let go).
pub(super) fn workers() -> usize {
    WORKERS.load(Ordering::Relaxed)
}

/// How many workers take of the rest beside play: none on a PC with fewer than 8
/// logical processors, which the title needs itself; two only with 16 and 32 GB
/// (which reports a little less).
pub(super) fn workers_for(logical: usize, ram_gib: Option<u64>) -> usize {
    match logical {
        0..8 => 0,
        16.. if ram_gib.is_some_and(|gb| gb >= 30) => WORKERS_MOST,
        _ => 1,
    }
}

/// Of `waiting` pipelines, those that are not of the rest, once the title no
/// longer waits for it; all of them before.
pub(super) fn others(waiting: u64) -> u64 {
    if LET_GO.load(Ordering::Relaxed) { waiting.saturating_sub(LEFT.load(Ordering::Relaxed)) } else { waiting }
}

/// What the screen's count shows of a batch, `made` and `waiting`, that began
/// when `done_from` of the rest were made: without the rest while the title
/// waits only for the others, and after. At the end of the hold, those of the
/// rest it still waits for ([`still_waited_for`]).
pub(super) fn shown(made: u64, waiting: u64, done_from: u64) -> (u64, u64) {
    let holds = holds();
    if !holds && !LET_GO.load(Ordering::Relaxed) {
        return (made, waiting);
    }
    let (made, others) =
        without_rest(made, waiting, done().saturating_sub(done_from), LEFT.load(Ordering::Relaxed));
    (made, still_waited_for(holds, others, BUSY.load(Ordering::Relaxed), workers() as u64))
}

/// Whether the title stands in a hold that may end early.
pub(super) fn holds() -> bool {
    AT_PHASES.load(Ordering::Relaxed) && FITS.load(Ordering::Relaxed)
}

/// What the title waits for: the `others`; with none of them left while it is
/// held (`holds`), the workers `busy` with one of the rest past the few,
/// `workers`, that go on beside play.
fn still_waited_for(holds: bool, others: u64, busy: u64, workers: u64) -> u64 {
    if holds && others == 0 { busy.saturating_sub(workers) } else { others }
}

fn without_rest(made: u64, waiting: u64, rest_made: u64, rest_waiting: u64) -> (u64, u64) {
    (made.saturating_sub(rest_made), waiting.saturating_sub(rest_waiting))
}

/// What a worker does about the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Turn {
    /// Nothing: not its work, or there is none.
    Leave,
    /// Takes the next one when nothing else is queued.
    Take,
    /// No room now: looks again.
    Pause,
    /// No room in this run any more.
    GiveUp,
}

/// What worker `worker` does about the rest now.
pub(super) fn turn(worker: usize) -> Turn {
    if !on() {
        return Turn::Leave;
    }
    turn_of(
        // (With it, how many workers take of the rest: stored before it.)
        LET_GO.load(Ordering::Acquire),
        LEFT.load(Ordering::Relaxed),
        worker < workers(),
        DRAWN_COMMIT_LOW.load(Ordering::Relaxed),
        || super::early::making_now() == 0 && !crate::route::benchmark_runs() && room_now(worker),
    )
}

/// Until the title is let go every worker takes of the rest, as it takes
/// everything without the switch.
fn turn_of(let_go: bool, left: u64, its_work: bool, commit_low: bool, room: impl FnOnce() -> bool) -> Turn {
    if !let_go {
        return Turn::Take;
    }
    if !its_work || left == 0 {
        return Turn::Leave;
    }
    if commit_low {
        return Turn::GiveUp;
    }
    if room() { Turn::Take } else { Turn::Pause }
}

/// Whether there is room for worker `worker` to begin one of the rest, looked at
/// every [`LOOK_MS`] for each.
fn room_now(worker: usize) -> bool {
    static LOOKS: [(AtomicU64, AtomicBool); WORKERS_MOST] =
        [const { (AtomicU64::new(0), AtomicBool::new(false)) }; WORKERS_MOST];
    let Some((next, room)) = LOOKS.get(worker) else { return false };
    let now = crate::host::now_ms();
    if now >= next.load(Ordering::Relaxed) {
        let compile = crate::memguard::decide(
            room_for(crate::compilemem::expected_now(), worker),
            crate::memguard::figures_now(),
            crate::memguard::floors(),
        );
        room.store(has_room(SystemCommit::sample().map(|c| c.headroom()), compile), Ordering::Relaxed);
        next.store(now.saturating_add(LOOK_MS), Ordering::Relaxed);
    }
    room.load(Ordering::Relaxed)
}

/// The memory asked for before worker `worker` begins one of the rest, where a
/// compile is expected to take `expected` ([`COMPILE_MOST`] at most): that for
/// its own, for one of each worker before it and for one of a title thread's.
/// So the second worker pauses before the first.
pub(super) fn room_for(expected: u64, worker: usize) -> u64 {
    expected.min(COMPILE_MOST).saturating_mul(worker as u64 + 2)
}

/// Whether one of the rest may begin: Windows' commit headroom stays clear of
/// the drawn pipelines' floor (`None`: not known, so no), and the memory guard
/// lets as much be taken as [`room_for`] says (`compile`, its verdict). Not under
/// its soft floor either: compiles go one at a time there, and a title thread's
/// own would be put off while one of the rest runs.
pub(super) fn has_room(headroom: Option<u64>, compile: Verdict) -> bool {
    headroom.is_some_and(|h| h >= DRAWN_LOW_COMMIT_HEADROOM_BYTES + COMMIT_ROOM) && compile == Verdict::Allow
}

/// Takes the rest that no worker has begun out of the queue, unmade, for the
/// reason `why`: queued again when a draw asks for it.
pub(super) fn give_up(why: &'static str) {
    let mut given_up = 0u64;
    {
        let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        for p in std::mem::take(&mut queue.rest) {
            given_up += u64::from(give_back(&p));
        }
    }
    if given_up == 0 {
        return;
    }
    GIVEN_UP.fetch_add(given_up, Ordering::Relaxed);
    tracing::info!(
        given_up,
        why,
        "pipelines (DARNER_SHORT_HOLD): the rest is not made beside play; each is made at its first draw"
    );
    less(given_up);
    if WAITING.fetch_sub(given_up, Ordering::Relaxed) == given_up {
        say_drained();
    }
}

/// Puts `p` back as not queued, if it is queued as one of the rest and nothing
/// asked for it; whether it did. (Under the queue's lock.)
fn give_back(p: &Pending) -> bool {
    if p.queue_state.load(Ordering::Relaxed) != QUEUED || !take_off(p) {
        return false;
    }
    p.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
    true
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::{MAKING, Queue, REQUESTED, Shader, claim};
    use super::*;

    fn pixel(name: &str) -> Arc<Pending> {
        let shader = Arc::new(Shader {
            stage: "pixel",
            hash: name.to_owned(),
            container: Default::default(),
            translated: OnceLock::new(),
            quad: OnceLock::new(),
            plain: Default::default(),
            lighting: Default::default(),
            image_writes: OnceLock::new(),
        });
        Arc::new(Pending::new(vec![shader], None))
    }

    /// Queues `p` as one of the rest, as `Queue::push` does with the switch on,
    /// without the process's own count.
    fn push_rest(queue: &mut Queue, p: &Arc<Pending>) {
        p.queue_state.store(QUEUED, Ordering::Relaxed);
        p.rest.fetch_add(1, Ordering::Relaxed);
        queue.rest.push_back(p.clone());
    }

    fn name(p: Option<Arc<Pending>>) -> Option<String> {
        p.map(|p| p.shaders[0].hash.clone())
    }

    #[test]
    fn off_unless_1() {
        for off in [None, Some(""), Some("0"), Some("on"), Some("true")] {
            assert!(!parse_on(off), "{off:?}");
        }
        assert!(parse_on(Some("1")));
        assert!(parse_on(Some(" 1 ")));
    }

    #[test]
    fn a_list_fits_with_enough_of_it_created() {
        assert!(fits(6441, 5000));
        assert!(fits(1000, 1000));
        // None, or a first short run's.
        assert!(!fits(0, 0));
        assert!(!fits(999, 999));
        // Another version's: hardly any created now.
        assert!(!fits(6441, 40));
        assert!(!fits(1500, 999));
        // Several versions' together: under half created now.
        assert!(!fits(12_000, 5_999));
        assert!(fits(12_000, 6_000));
    }

    #[test]
    fn the_rest_is_what_no_run_drew_and_the_worlds_load_does_not_keep() {
        assert!(of_the_rest(false, false));
        assert!(!of_the_rest(true, false));
        assert!(!of_the_rest(false, true));
    }

    #[test]
    fn the_hold_ends_when_only_the_rest_is_left() {
        assert_eq!(held(false, true, 50, 50, 12, 0), Held::LetGo(50));
        // One of the others is queued or being made.
        assert_eq!(held(false, true, 51, 50, 12, 0), Held::Stay);
        assert_eq!(held(false, true, 3, 0, 3, 0), Held::Stay);
        // Everything is made: over, with or without the switch.
        assert_eq!(held(false, true, 0, 0, 0, 0), Held::Over);
        assert_eq!(held(false, false, 0, 0, 0, 0), Held::Over);
        // Without it, or with a list that does not fit, all is waited for.
        assert_eq!(held(false, false, 50, 50, 12, 0), Held::Stay);
        assert_eq!(held(false, false, 1, 1, 1, 0), Held::Stay);
    }

    /// A whole hold: 12 workers, 3 pipelines the title waits for and 40 of the
    /// rest. Let go once, it goes on when 2 workers are left at one, not before.
    #[test]
    fn the_title_goes_on_when_the_other_workers_are_done() {
        let (mut others, mut left) = (3u64, 40u64);
        while others != 0 {
            assert_eq!(held(false, true, others + left, left, 12, 0), Held::Stay);
            others -= 1;
        }
        assert_eq!(held(false, true, left, left, 12, 0), Held::LetGo(40));
        for busy in (3..=12).rev() {
            assert_eq!(held(true, true, left, left, busy, 2), Held::Stay, "{busy} at work");
            left -= 1;
        }
        assert_eq!(held(true, true, left, left, 2, 2), Held::Over);
        // No worker goes on beside play: the last one is waited for.
        assert_eq!(held(true, true, left, left, 1, 0), Held::Stay);
        assert_eq!(held(true, true, left, left, 0, 0), Held::Over);
        // What the title created since, or in a later hold, is waited for too.
        assert_eq!(held(true, true, left + 5, left, 2, 2), Held::Stay);
    }

    #[test]
    fn beside_play_few_workers_take_of_it_and_only_with_room() {
        // Held: every worker, whatever the memory (each compile's own gate holds).
        assert_eq!(turn_of(false, 0, false, true, || unreachable!()), Turn::Take);
        assert_eq!(turn_of(true, 9, true, false, || true), Turn::Take);
        assert_eq!(turn_of(true, 9, true, false, || false), Turn::Pause);
        assert_eq!(turn_of(true, 9, true, true, || unreachable!()), Turn::GiveUp);
        // The other workers, and with none left, nobody asks for the memory.
        assert_eq!(turn_of(true, 9, false, false, || unreachable!()), Turn::Leave);
        assert_eq!(turn_of(true, 0, true, true, || unreachable!()), Turn::Leave);
        assert_eq!(workers_for(1, None), 0);
        assert_eq!(workers_for(7, Some(63)), 0);
        assert_eq!(workers_for(8, Some(63)), 1);
        assert_eq!(workers_for(16, Some(15)), 1);
        assert_eq!(workers_for(16, None), 1);
        assert_eq!(workers_for(32, Some(31)), 2);
    }

    #[test]
    fn room_is_asked_for_every_worker_and_a_title_thread() {
        assert_eq!(room_for(256 << 20, 0), 512 << 20);
        assert_eq!(room_for(256 << 20, 1), 768 << 20);
        // One big compile does not ask for more than a PC with 32 GB has.
        assert_eq!(room_for(6 << 30, 0), 4 << 30);
        assert_eq!(room_for(6 << 30, 1), 6 << 30);
    }

    #[test]
    fn room_is_over_both_floors() {
        let enough = DRAWN_LOW_COMMIT_HEADROOM_BYTES + COMMIT_ROOM;
        assert!(has_room(Some(enough), Verdict::Allow));
        assert!(!has_room(Some(enough - 1), Verdict::Allow));
        assert!(!has_room(None, Verdict::Allow));
        assert!(!has_room(Some(u64::MAX), Verdict::Throttle));
        assert!(!has_room(Some(u64::MAX), Verdict::Commit));
    }

    #[test]
    fn the_screen_counts_what_the_title_waits_for() {
        // 300 made of which 100 of the rest; 900 waiting of which 800.
        assert_eq!(without_rest(300, 900, 100, 800), (200, 100));
        // Read a moment apart: never under nothing.
        assert_eq!(without_rest(1, 1, 2, 2), (0, 0));
        // The end of the hold: 12 workers at one of the rest, 2 of them go on.
        assert_eq!(still_waited_for(true, 100, 12, 2), 100);
        assert_eq!(still_waited_for(true, 0, 12, 2), 10);
        assert_eq!(still_waited_for(true, 0, 1, 2), 0);
        // In play they are nobody's wait.
        assert_eq!(still_waited_for(false, 0, 12, 2), 0);
        assert_eq!(still_waited_for(false, 3, 12, 2), 3);
    }

    /// The rest comes after all others, also those queued later; one a draw asks
    /// for goes ahead of all, and its place among the rest is passed over.
    #[test]
    fn the_rest_is_taken_last_and_an_asked_one_first() {
        let mut queue = Queue::new();
        let [r1, r2, r3, a, b] = ["r1", "r2", "r3", "a", "b"].map(pixel);
        for p in [&r1, &r2, &r3] {
            push_rest(&mut queue, p);
        }
        // (Without the switch nothing joins the rest.)
        assert_eq!(queue.push(&a, QUEUED), Some(true));
        assert_eq!(queue.push(&r1, REQUESTED), Some(false), "it is counted already");
        assert_eq!(name(queue.pop(0)).as_deref(), Some("r1"));
        assert_eq!(name(queue.pop(0)).as_deref(), Some("a"));
        assert!(queue.pop(0).is_none(), "the rest is not handed out with the others");
        assert_eq!(name(queue.pop_rest(0)).as_deref(), Some("r2"));
        assert_eq!(r2.queue_state.load(Ordering::Relaxed), MAKING);
        queue.push(&b, QUEUED);
        assert_eq!(name(queue.pop(0)).as_deref(), Some("b"));
        // A title thread makes the last one itself.
        assert!(claim(&r3));
        assert!(queue.pop_rest(0).is_none());
    }

    /// Each is taken off once for each time it was counted, however it leaves:
    /// made by a worker, by a title thread, or given up. A count that stayed
    /// would let the title go too early, and keep the log's last line away.
    #[test]
    fn one_is_taken_off_as_often_as_it_was_counted() {
        let mut queue = Queue::new();
        let [made, asked, idle] = ["made", "asked", "idle"].map(pixel);
        for p in [&made, &asked, &idle] {
            push_rest(&mut queue, p);
        }
        assert!(queue.pop_rest(0).is_some());
        queue.push(&asked, REQUESTED);
        let given: Vec<bool> = std::mem::take(&mut queue.rest).iter().map(|p| give_back(p)).collect();
        assert_eq!(given, [false, true], "one a draw asked for stays queued");
        assert_eq!(asked.queue_state.load(Ordering::Relaxed), REQUESTED);
        assert_eq!(idle.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        // Given up, it can be queued again, and is none of the rest then.
        assert_eq!(queue.push(&idle, QUEUED), Some(true));
        assert!(!take_off(&idle));
        assert!(take_off(&made) && !take_off(&made));
        assert!(take_off(&asked) && !take_off(&asked));
        // One never of the rest.
        assert!(!take_off(&pixel("other")));
    }
}
