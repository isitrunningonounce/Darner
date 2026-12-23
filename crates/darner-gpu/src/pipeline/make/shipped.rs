//! `DARNER_SHIPPED_PIPELINES=1` (off by default): graphics pipelines that other
//! PCs drew with, and this one never did, are loaded from their blobs and kept
//! ahead of their first draw. A pipeline's key is the same on every PC; the
//! executable carries a table of them ([`ALL`], [`SLOW`]; empty in the source).
//!
//! Without it such a pipeline is passed over at its creation, as its blob is on
//! disk, and the title's thread loads it at the first draw: 0.3 to 1.4 s in
//! NVIDIA's driver, most of the long waits in play.
//!
//! - The queue is as without the switch: what this PC drew with is made and
//!   kept, the rest passed over. One passed over that is in the table is noted
//!   here ([`offer`]) and loaded by one or two threads of this module's own, only
//!   while nothing is queued or waited for ([`step`]). They are not counted in
//!   `super::WAITING`, so no hold waits for them: they begin at the menu and go on
//!   beside play, there resting as long as they work.
//! - Only from a blob on disk that the warm manifest names: none is compiled for
//!   the table, unless the driver refuses its blob.
//! - The table is not this PC's list: `super::drawn_keys` stays as it is, which
//!   `DARNER_SHORT_HOLD` counts ([`super::rest`]).
//! - Memory comes first ([`step`]): the commit guard of the drawn pipelines ends
//!   it, and so does [`bytes_most`]; it waits while the card is near its budget.
//!
//! A trial switch: it goes once measured, with this on for all or taken out.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use super::super::{blobs, manifest};
use super::early::{Claim, FIRST_WORKER as EARLY_FIRST, Taken, fits, take};
use super::{
    BOOSTED, DRAWN_COMMIT_LOW, DRAWN_LOW_COMMIT_HEADROOM_BYTES, HEARTBEAT, HERE_NOW, IN_WAIT, Making, PHASES_DONE,
    PRIORITY_LOCKS, Pending, SystemCommit, after_made, keep_drawn_pipelines_enabled, keep_graphics_pipelines,
    ported_hold, register_worker, rest, set_own_priority, set_own_thread_priority, total_ram_gib, worker_id,
    worker_stack,
};

/// The keys, 16 bytes each and sorted: those two or more players drew with, and
/// of them those a preload found slow to make, which go first and are all a PC
/// with little memory takes ([`LARGE_RAM_GIB`]).
static ALL: &[u8] = include_bytes!("shipped-keys.bin");
static SLOW: &[u8] = include_bytes!("shipped-keys-slow.bin");

/// From this much memory on [`ALL`] is taken (24 GB, which reports a little less).
const LARGE_RAM_GIB: u64 = 23;
/// Commit headroom kept over the floor under which drawn pipelines are no
/// longer kept, so that the table does not take the PC there.
const COMMIT_ROOM: u64 = 1 << 30;
/// The longest it goes on once the world is there, waits included.
const LONGEST: Duration = Duration::from_secs(15 * 60);
/// The next look after one that yielded, and after one that waits for memory.
const YIELD: Duration = Duration::from_millis(200);
const HELD: Duration = Duration::from_secs(2);

/// The most workers here, and the index of the first: before [`super::early`]'s,
/// past any of the pool's.
const WORKERS_MOST: usize = 2;
pub(super) const FIRST_WORKER: usize = EARLY_FIRST - WORKERS_MOST;
const _: () = assert!(FIRST_WORKER >= 32);

/// The value of `DARNER_SHIPPED_PIPELINES`: on only for `1`.
fn parse_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Whether `table` (sorted keys of 16 bytes) has the pipeline key `key`.
fn has(table: &[u8], key: &str) -> bool {
    manifest::hex16(key).is_some_and(|key| table.as_chunks::<16>().0.binary_search(&key).is_ok())
}

/// The table a PC with `ram_gib` of memory takes; the short one if not known.
fn table_for(ram_gib: Option<u64>) -> &'static [u8] {
    if ram_gib.is_some_and(|gb| gb >= LARGE_RAM_GIB) { ALL } else { SLOW }
}

/// The most the blobs of those kept from the table may come to, a measure of
/// the memory they take.
fn bytes_most(ram_gib: Option<u64>) -> u64 {
    if ram_gib.is_some_and(|gb| gb >= LARGE_RAM_GIB) { 1 << 30 } else { 256 << 20 }
}

/// This run's table; empty with the switch off.
fn table() -> &'static [u8] {
    static TABLE: OnceLock<&'static [u8]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let table = table_for(total_ram_gib());
        if table.is_empty() || !parse_on(std::env::var("DARNER_SHIPPED_PIPELINES").ok().as_deref()) {
            return &[];
        }
        // As for `super::early`: not where drawn pipelines are not kept, or all
        // are, and not where a draw does not wait in full for one made here.
        if ported_hold()
            || !keep_drawn_pipelines_enabled()
            || keep_graphics_pipelines()
            || HEARTBEAT.load(Ordering::Relaxed) == 0
        {
            tracing::info!(
                "pipelines (DARNER_SHIPPED_PIPELINES): off, all are made at the menu, drawn pipelines are not kept, all \
                 are kept, or draws do not wait in full"
            );
            return &[];
        }
        table
    })
}

/// Those passed over and in the table, not loaded yet.
static OFFERED: Mutex<VecDeque<Arc<Pending>>> = Mutex::new(VecDeque::new());
/// Workers here that have not ended.
static RUNNING: AtomicU64 = AtomicU64::new(0);
/// Kept from the table, their blobs' bytes, and the time their loads took.
static KEPT: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static LOADING_US: AtomicU64 = AtomicU64::new(0);
/// Those without a blob on disk, left to their first draw.
static NO_BLOB: AtomicU64 = AtomicU64::new(0);

fn offered() -> std::sync::MutexGuard<'static, VecDeque<Arc<Pending>>> {
    OFFERED.lock().unwrap_or_else(|e| e.into_inner())
}

/// A worker of the pool is done with `p`: noted if it was passed over and is in
/// the table. The first one starts the threads here.
pub(super) fn offer(p: &Arc<Pending>) {
    let table = table();
    if table.is_empty() || p.computes() || p.made.get().is_some() || !has(table, p.key()) {
        return;
    }
    add(&mut offered(), p, has(SLOW, p.key()));
    static STARTED: Once = Once::new();
    STARTED.call_once(start);
}

/// Adds `p`: the slow ones before all the others.
fn add(offered: &mut VecDeque<Arc<Pending>>, p: &Arc<Pending>, slow: bool) {
    if slow { offered.push_front(p.clone()) } else { offered.push_back(p.clone()) }
}

fn start() {
    let logical = std::thread::available_parallelism().map_or(1, |n| n.get());
    let ram_gib = total_ram_gib();
    // Beside play as many as of the rest: none on a PC with few processors,
    // where one works at the menu alone.
    let in_play = rest::workers_for(logical, ram_gib).min(WORKERS_MOST);
    let workers = in_play.max(1);
    RUNNING.store(workers as u64, Ordering::Relaxed);
    for n in 0..workers {
        // Not named as the pool's are, as `super::early`'s are not (`early::builder`).
        let mut builder = std::thread::Builder::new().name(format!("darner-shipped-pipelines-{n}"));
        if let Some(stack) = worker_stack() {
            builder = builder.stack_size(stack);
        }
        if let Err(e) = builder.spawn(move || work(n, n < in_play, bytes_most(ram_gib))) {
            tracing::warn!(error = %e, "pipelines (DARNER_SHIPPED_PIPELINES): one worker not started");
            RUNNING.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// What a worker looks at before each pipeline.
#[derive(Clone, Copy, Debug)]
struct Now {
    /// How long the title has been past its hold; `None`: not yet.
    played: Option<Duration>,
    /// Whether this worker goes on beside play.
    in_play: bool,
    /// Another pipeline is queued, being made or waited for, or F1's benchmark runs.
    busy: bool,
    /// Drawn pipelines are no longer kept (`super::refresh_drawn_commit_guard`).
    commit_low: bool,
    /// Windows' commit headroom; `None`: not known.
    headroom: Option<u64>,
    /// The memory guard lets one more be made (`super::early::fits`).
    fits: bool,
    /// The card is near or over its budget, or gave no figures yet.
    card_near: bool,
    bytes: u64,
    bytes_most: u64,
}

/// What a worker does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Load,
    /// This PC's own come first: looks again soon.
    Yield,
    /// No room now: looks again later.
    Wait,
    /// Over for this run; what is kept stays.
    End(&'static str),
}

fn step(n: &Now) -> Step {
    if n.commit_low {
        return Step::End("the PC is low on commit, drawn pipelines are no longer kept");
    }
    if n.bytes >= n.bytes_most {
        return Step::End("as much as it may keep");
    }
    if n.played.is_some() && !n.in_play {
        return Step::End("the PC has too few processors to go on beside play");
    }
    if n.played.is_some_and(|played| played >= LONGEST) {
        return Step::End("as long as it may go on");
    }
    if n.busy {
        return Step::Yield;
    }
    let room = n.fits
        && !n.card_near
        && n.headroom.is_some_and(|h| h >= DRAWN_LOW_COMMIT_HEADROOM_BYTES + COMMIT_ROOM);
    if room { Step::Load } else { Step::Wait }
}

/// Worker `n`: loads those offered until none is left in play or [`step`] ends
/// it. The last one to end says what came of it.
fn work(n: usize, in_play: bool, bytes_most: u64) {
    let i = FIRST_WORKER + n;
    register_worker(i);
    let (lock, mark) = (&PRIORITY_LOCKS[i], &BOOSTED[i]);
    let mut raised = None;
    let began = Instant::now();
    let mut played: Option<Instant> = None;
    let ended = loop {
        raised = set_own_priority(lock, mark, raised, false, |normal| {
            set_own_thread_priority(normal);
        });
        if played.is_none() && PHASES_DONE.load(Ordering::Relaxed) {
            played = Some(Instant::now());
        }
        let now = Now {
            played: played.map(|at| at.elapsed()),
            in_play,
            busy: super::waiting_for_play() != 0
                || [&IN_WAIT, &HERE_NOW].iter().any(|n| n.load(Ordering::Relaxed) != 0)
                || crate::route::benchmark_runs(),
            commit_low: DRAWN_COMMIT_LOW.load(Ordering::Relaxed),
            headroom: SystemCommit::sample().map(|c| c.headroom()),
            fits: fits(crate::compilemem::expected_now(), crate::memguard::figures_now(), crate::memguard::floors()),
            card_near: crate::cardmem::pressed() || crate::cardmem::pressure_figures().1 == 0,
            bytes: BYTES.load(Ordering::Relaxed),
            bytes_most,
        };
        match step(&now) {
            Step::Load => {}
            Step::Yield => {
                std::thread::sleep(YIELD);
                continue;
            }
            Step::Wait => {
                std::thread::sleep(HELD);
                continue;
            }
            Step::End(why) => break why,
        }
        let next = offered().pop_front();
        let Some(p) = next else {
            // (What the rest leaves queued beside play may still be offered.)
            if played.is_some() && super::waiting() == 0 {
                break "none left";
            }
            std::thread::sleep(YIELD);
            continue;
        };
        let Some(bytes) = manifest::expected(p.key()).and_then(|name| blobs::len_on_disk(&name)) else {
            NO_BLOB.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        // (Asked for since: a draw's thread has made it, or does.)
        if take(&p, i) != Taken::Yes {
            continue;
        }
        let load = Instant::now();
        {
            // As in `super::early`: the claim is dropped first, it looks at the maker.
            let _making = Making::new(&p.maker, worker_id(i));
            let _claim = Claim::new(&p, worker_id(i));
            p.shipped.store(true, Ordering::Relaxed);
            p.make();
        }
        raised = after_made(lock, mark, raised);
        let took = load.elapsed();
        LOADING_US.fetch_add(took.as_micros() as u64, Ordering::Relaxed);
        if p.made.get().is_some_and(Option::is_some) {
            KEPT.fetch_add(1, Ordering::Relaxed);
            BYTES.fetch_add(bytes, Ordering::Relaxed);
        } else if p.retry_waits() {
            break "one was put off for the PC's memory";
        }
        if played.is_some() {
            std::thread::sleep(took);
        }
    };
    if RUNNING.fetch_sub(1, Ordering::AcqRel) == 1 {
        tracing::info!(
            kept = KEPT.load(Ordering::Relaxed),
            blobs_mb = BYTES.load(Ordering::Relaxed) >> 20,
            loading_s = format_args!("{:.1}", LOADING_US.load(Ordering::Relaxed) as f64 / 1e6),
            s = began.elapsed().as_secs(),
            in_play_s = played.map_or(0, |at| at.elapsed().as_secs()),
            table = table().len() / 16,
            no_blob = NO_BLOB.load(Ordering::Relaxed),
            left = offered().len(),
            ended,
            "pipelines (DARNER_SHIPPED_PIPELINES): those other PCs drew with are kept ahead of their first draw"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    fn roomy() -> Now {
        Now {
            played: None,
            in_play: true,
            busy: false,
            commit_low: false,
            headroom: Some(20 * GIB),
            fits: true,
            card_near: false,
            bytes: 0,
            bytes_most: GIB,
        }
    }

    #[test]
    fn it_is_off_unless_one() {
        assert!(parse_on(Some("1")) && parse_on(Some(" 1 ")));
        for off in [None, Some(""), Some("0"), Some("on"), Some("2")] {
            assert!(!parse_on(off), "{off:?}");
        }
    }

    #[test]
    fn a_key_is_found_by_its_16_bytes() {
        let keys = ["00000000000000000000000000000001", "7f000000000000000000000000000000", "ff0000000000000000000000000000ff"];
        let table: Vec<u8> = keys.iter().flat_map(|key| manifest::hex16(key).unwrap()).collect();
        for key in keys {
            assert!(has(&table, key), "{key}");
            assert!(!has(&[], key), "an empty table has none");
        }
        for not in ["00000000000000000000000000000002", "ff", "", "FF0000000000000000000000000000FF"] {
            assert!(!has(&table, not), "{not:?}");
        }
    }

    /// Whatever tables a build carries: whole keys, sorted, each once, and the
    /// slow ones among all.
    #[test]
    fn the_tables_are_sorted_and_whole() {
        for table in [ALL, SLOW] {
            let (keys, torn) = table.as_chunks::<16>();
            assert!(torn.is_empty());
            assert!(keys.is_sorted_by(|a, b| a < b));
        }
        let all = ALL.as_chunks::<16>().0;
        assert!(SLOW.as_chunks::<16>().0.iter().all(|key| all.binary_search(key).is_ok()));
    }

    #[test]
    fn a_pc_with_little_memory_takes_the_short_table_and_keeps_less() {
        for (ram, table, most) in [
            (Some(63), ALL, GIB),
            (Some(23), ALL, GIB),
            (Some(22), SLOW, GIB / 4),
            (Some(15), SLOW, GIB / 4),
            (None, SLOW, GIB / 4),
        ] {
            assert!(std::ptr::eq(table_for(ram), table), "{ram:?}");
            assert_eq!(bytes_most(ram), most, "{ram:?}");
        }
    }

    #[test]
    fn the_slow_ones_go_first() {
        let [a, b, slow] = [(); 3].map(|()| Arc::new(Pending::new(Vec::new(), None)));
        let mut offered = VecDeque::new();
        add(&mut offered, &a, false);
        add(&mut offered, &b, false);
        add(&mut offered, &slow, true);
        for want in [&slow, &a, &b] {
            assert!(Arc::ptr_eq(&offered.pop_front().unwrap(), want));
        }
    }

    #[test]
    fn this_pcs_own_go_first_and_the_title_is_never_held_for_the_table() {
        assert_eq!(step(&roomy()), Step::Load);
        assert_eq!(step(&Now { busy: true, ..roomy() }), Step::Yield);
        let played = Some(Duration::from_secs(1));
        assert_eq!(step(&Now { played, ..roomy() }), Step::Load);
        assert!(matches!(step(&Now { played, in_play: false, ..roomy() }), Step::End(_)));
        assert_eq!(step(&Now { in_play: false, ..roomy() }), Step::Load, "at the menu");
        // Taken here, it is not counted as queued: no hold waits for it.
        let p = Pending::new(Vec::new(), None);
        assert_eq!(take(&p, FIRST_WORKER), Taken::Yes);
        assert_eq!(p.rest.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn it_waits_without_room_and_ends_at_each_limit() {
        for now in [
            Now { card_near: true, ..roomy() },
            Now { fits: false, ..roomy() },
            Now { headroom: Some(5 * GIB - 1), ..roomy() },
            Now { headroom: None, ..roomy() },
        ] {
            assert_eq!(step(&now), Step::Wait, "{now:?}");
        }
        assert_eq!(step(&Now { headroom: Some(5 * GIB), ..roomy() }), Step::Load);
        // Even while it would wait or yield.
        let full = Now { card_near: true, busy: true, ..roomy() };
        for now in [
            Now { commit_low: true, ..full },
            Now { bytes: GIB, ..full },
            Now { played: Some(LONGEST), ..full },
        ] {
            assert!(matches!(step(&now), Step::End(_)), "{now:?}");
        }
        assert_eq!(step(&Now { bytes: GIB - 1, ..roomy() }), Step::Load);
    }
}
