//! `DARNER_EARLY_PIPELINES=1` (off by default): once the world runs, the
//! pipelines this PC has both drawn with in an earlier run
//! (`drawn-pipelines.txt`) and found slow to make (`slow-pipelines.txt`, the
//! preload's) are made by one or two workers below normal priority, before
//! the title creates them. The same pipelines, only earlier.
//!
//! Which ones are left to make: the title creates most of its pipelines
//! before its world, and those drawn before are made and kept there already
//! (`DARNER_KEEP_DRAWN_PIPELINES`). It creates a few more while it is played
//! and draws with them at once: each such draw waited for the whole making,
//! 0.3 to 1.9 s though a preload had made their blobs (RTX 5070). They are
//! read from the list of creations (`super::super::created`); the title's
//! creation then finds the one made here ([`super::shared`]).
//!
//! - A pipeline is made only if the title has passed each of its shaders in
//!   this run: one whose shaders changed, or that belongs to another build or
//!   console, is left out, and the store of shaders is not read. Those left
//!   out are looked at again every minute ([`GATHER_AGAIN`]): the title passes
//!   some shaders for the first time while it is played. A quad mask variant
//!   is not in the list of creations and never made here.
//! - Never beside a pipeline the title or a draw needs ([`Step::Yield`]): a
//!   making that has begun cannot be stopped, the next one waits. A draw that
//!   needs the one being made here raises its maker as it does a worker's
//!   (`super::boost_maker`).
//! - Not while the card is over its budget, the PC short of memory or on
//!   battery, or the process has grown by [`growth_most`] ([`step`]); at most
//!   [`MOST`] pipelines and [`LONGEST`].
//! - One being made here counts as the driver being busy
//!   (`super::super::driver_busy`): the RAM trim leaves the driver's cache files
//!   alone meanwhile, so while many are made it hardly runs, and F1's benchmark
//!   waits for it before it flies, 2 minutes at most. So none is begun while
//!   that benchmark settles or flies (`crate::route::benchmark_runs`). A route
//!   flown by the bench kit from outside does not pause it.
//! - Only where a draw waits for its pipeline however long it takes
//!   (`super::waits_for_all`): elsewhere a draw gives up after half a second on
//!   one that another thread is making, and makes one itself that none has.
//!
//! A trial switch: it goes once measured, with this on for all or taken out.
//!
//! The base's preloader (`DARNER_PORTED_HOLD=1`) queued all of the list at
//! the menu and held the title there; nothing is held here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::super::{blobs, created};
use crate::memguard::{Figures, Floors, decide};
use super::{
    BOOSTABLE, BOOSTED, DRAWN_COMMIT_LOW, DRAWN_LOW_COMMIT_HEADROOM_BYTES, HEARTBEAT, HERE_NOW, IN_WAIT,
    MAKING, Making, NOT_QUEUED, PRIORITY_LOCKS, Pending, QUEUE, SHARED, SystemCommit, after_made,
    keep_drawn_pipelines_enabled, left_out, ported_hold, quad_key, register_worker, set_own_priority,
    set_own_thread_priority, shared, total_ram_gib, worker_id, worker_stack,
};

/// How long the world has run before the first is made: its first seconds
/// have creations and draws of their own.
const SETTLED: Duration = Duration::from_secs(10);
/// The most pipelines made (one PC with 6,441 drawn and 1,936 of them slow had
/// 333 that the title had not created by its world).
const MOST: u64 = 512;
/// The longest all of it goes on, waits included.
const LONGEST: Duration = Duration::from_secs(40 * 60);
/// The card's use stays this far under its budget.
const CARD_ROOM: u64 = 64 << 20;
/// Commit headroom kept over the floor under which drawn pipelines are no
/// longer kept, so that what is made here does not take the PC there.
const COMMIT_ROOM: u64 = 1 << 30;
/// Physical memory kept free over the memory guard's floor.
const PHYSICAL_ROOM: u64 = 256 << 20;
/// How often those whose shaders the title had not passed are looked at again,
/// once the others are made.
const GATHER_AGAIN: Duration = Duration::from_secs(60);
/// How often a line says how far it is, if anything changed.
const TELL: Duration = Duration::from_secs(180);
/// Compiles put off for memory (`crate::memguard`) after which it ends.
const PUT_OFF_MOST: u64 = 3;
/// The next look after one that yielded, and after one that waits for memory.
const YIELD: Duration = Duration::from_millis(200);
const HELD: Duration = Duration::from_secs(2);

/// The most workers here, and the index of the first: the last ones a
/// waiting thread can raise (`super::BOOSTABLE`), past any of the pool's
/// (`super::worker_count`, 32 at most).
const WORKERS_MOST: usize = 2;
pub(super) const FIRST_WORKER: usize = BOOSTABLE - WORKERS_MOST;
const _: () = assert!(FIRST_WORKER >= 32);

/// The value of `DARNER_EARLY_PIPELINES`: on only for `1`.
fn parse_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Being made here now.
static NOW_MAKING: AtomicU64 = AtomicU64::new(0);

/// Pipelines being made here now (`super::making_now`).
pub(super) fn making_now() -> u64 {
    NOW_MAKING.load(Ordering::Relaxed)
}

/// Starts the thread that waits for the world, if the switch is on. Called
/// once, at the title's first creation (`super::listed`).
pub(super) fn start() {
    if !parse_on(std::env::var("DARNER_EARLY_PIPELINES").ok().as_deref()) {
        return;
    }
    // Made here and not kept, they would be made again at their draw.
    if ported_hold() || !keep_drawn_pipelines_enabled() || blobs::dir().is_none() {
        tracing::info!("pipelines (DARNER_EARLY_PIPELINES): off, drawn pipelines are not kept in this run, or all are made at the menu");
        return;
    }
    // (Set before the title runs, or not at all: `super::waits_for_all`.)
    if HEARTBEAT.load(Ordering::Relaxed) == 0 {
        tracing::info!("pipelines (DARNER_EARLY_PIPELINES): off, draws do not wait in full for a pipeline being made");
        return;
    }
    let logical = std::thread::available_parallelism().map_or(1, |n| n.get());
    let (_, portable) = power();
    let (workers, gentle) = workers_for(logical, total_ram_gib(), portable);
    if workers == 0 {
        tracing::info!(logical, "pipelines (DARNER_EARLY_PIPELINES): off, the PC has too few processors");
        return;
    }
    if let Err(e) = builder(0).spawn(move || run(workers, gentle)) {
        tracing::warn!(error = %e, "pipelines (DARNER_EARLY_PIPELINES): no thread to make them");
    }
}

/// A worker's thread. Not named as the pool's are (`darner-pipelines-`), to
/// which the memory gate gives 10 s of patience (`crate::compilemem::begin`): a
/// draw may wait for what is made here, so a compile that finds no memory (a
/// blob gone missing) is put off after a second, as on a title's thread.
fn builder(n: usize) -> std::thread::Builder {
    let builder = std::thread::Builder::new().name(format!("darner-early-pipelines-{n}"));
    match worker_stack() {
        Some(stack) => builder.stack_size(stack),
        None => builder,
    }
}

/// How many workers, and whether each rests as long as it worked: none under
/// 8 logical processors, two only on a PC with 16 and 32 GB (which reports a
/// little less) that has no battery.
fn workers_for(logical: usize, ram_gib: Option<u64>, portable: bool) -> (usize, bool) {
    let gentle = portable || logical < 12;
    match logical {
        0..8 => (0, gentle),
        16.. if !portable && ram_gib.is_some_and(|gb| gb >= 30) => (WORKERS_MOST, gentle),
        _ => (1, gentle),
    }
}

/// The rest after a pipeline that took `took`.
fn rest_after(took: Duration, gentle: bool) -> Duration {
    const LEAST: Duration = Duration::from_millis(50);
    if gentle { took.clamp(LEAST, Duration::from_secs(5)) } else { LEAST }
}

/// How much the process's private memory may grow meanwhile: a sixteenth of
/// the PC's, 2 GB at most. (What the title takes meanwhile counts too, the
/// safe side.)
fn growth_most(ram_gib: Option<u64>) -> u64 {
    (ram_gib.unwrap_or(8) << 30 >> 4).min(2 << 30)
}

/// Whether the PC runs on its battery now, and whether it has one.
fn power() -> (bool, bool) {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: a plain structure the call fills in.
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return (false, false);
    }
    power_of(status.ACLineStatus, status.BatteryFlag)
}

/// [`power`] of Windows' two bytes: the line's 0 is unplugged; the battery's
/// 128 is none and 255 not known.
fn power_of(line: u8, battery: u8) -> (bool, bool) {
    let has = battery != 255 && battery & 128 == 0;
    (has && line == 0, has)
}

/// What a worker looks at before each pipeline.
#[derive(Clone, Copy, Debug)]
struct Now {
    /// Any other pipeline is queued, being made or waited for.
    busy: bool,
    /// Drawn pipelines are no longer kept (`super::refresh_drawn_commit_guard`).
    commit_low: bool,
    /// Windows' commit headroom; `None`: not known.
    headroom: Option<u64>,
    /// The memory guard lets one more be made ([`fits`]).
    fits: bool,
    /// The card's use and budget at the last look (0: not known yet).
    card: (u64, u64),
    on_battery: bool,
    /// F1's benchmark settles or flies.
    benchmark: bool,
    /// Pipelines begun here, those put off, and the process's growth.
    begun: u64,
    put_off: u64,
    grown: u64,
    growth_most: u64,
    ran: Duration,
}

/// What a worker does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Make,
    /// Another pipeline comes first: looks again soon.
    Yield,
    /// No room now: looks again later.
    Wait,
    /// Over for this run.
    End(&'static str),
}

fn step(n: &Now) -> Step {
    if n.commit_low {
        return Step::End("the PC is low on commit, drawn pipelines are no longer kept");
    }
    if n.put_off >= PUT_OFF_MOST {
        return Step::End("compiles were put off for the PC's memory");
    }
    if n.begun >= MOST {
        return Step::End("as many as it may make");
    }
    if n.ran >= LONGEST {
        return Step::End("as long as it may go on");
    }
    if n.benchmark {
        return Step::Yield;
    }
    let (used, budget) = n.card;
    let room = !n.on_battery
        && n.fits
        && n.grown < n.growth_most
        && n.headroom.is_some_and(|h| h >= DRAWN_LOW_COMMIT_HEADROOM_BYTES + COMMIT_ROOM)
        && budget != 0
        && used.saturating_add(CARD_ROOM) <= budget;
    if !room {
        return Step::Wait;
    }
    if n.busy { Step::Yield } else { Step::Make }
}

/// Whether the memory guard would let a compile of `expected` bytes begin
/// for commit, and [`PHYSICAL_ROOM`] is free over its floor. `expected` is not
/// asked of the physical memory: until compiles are measured it is a first
/// guess of 1 GB, and what is loaded from a blob, as nearly all is here,
/// measures none.
pub(super) fn fits(expected: u64, figures: Option<Figures>, floors: Floors) -> bool {
    figures.is_some_and(|f| {
        !decide(expected, Some(f), floors).refuses()
            && f.free_physical >= floors.physical.saturating_add(PHYSICAL_ROOM)
    })
}

/// The keys to make, in order: those of `drawn` (oldest first, as the file
/// has them) with a time in `slow` and not in `bad`, the slowest first, of
/// equal ones the last drawn first. (The file has a key once, at its first
/// draw, so "last drawn" is as near as it tells.)
fn order(drawn: &[String], slow: &HashMap<String, f64>, bad: &HashSet<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut keys: Vec<(f64, &String)> = drawn
        .iter()
        .rev()
        .filter(|&key| !bad.contains(key) && seen.insert(key))
        .filter_map(|key| Some((*slow.get(key)?, key)))
        .collect();
    // (Stable: equal times stay last drawn first.)
    keys.sort_by(|a, b| b.0.total_cmp(&a.0));
    keys.into_iter().map(|(_, key)| key.clone()).collect()
}

/// What there is to make, and what was left out.
struct Gathered {
    /// In the order to make them, whether their shaders are there or not.
    found: Vec<created::Kept>,
    wanted: usize,
    made_already: usize,
    /// Quad mask variants, which the list of creations does not have.
    quad_variants: usize,
    /// Others it does not have.
    not_listed: usize,
}

/// Reads the lists: once, at the start.
fn gather() -> std::io::Result<Gathered> {
    let Some(dir) = blobs::dir() else {
        return Ok(Gathered { found: Vec::new(), wanted: 0, made_already: 0, quad_variants: 0, not_listed: 0 });
    };
    let mut keys = order(&created::drawn_in_order(dir), &created::slow_ms(dir), &created::bad_keys(dir));
    let wanted = keys.len();
    {
        let table = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let made = |key: &str| table.as_ref().and_then(|map| map.get(key)).is_some_and(|p| p.made.get().is_some());
        keys.retain(|key| !made(key));
    }
    let made_already = wanted - keys.len();
    let variants: HashSet<String> = created::quads().iter().map(|base| quad_key(base)).collect();
    keys.retain(|key| !variants.contains(key));
    let quad_variants = wanted - made_already - keys.len();
    let mut listed = if keys.is_empty() {
        HashMap::new()
    } else {
        created::find_listed(dir, &keys.iter().map(String::as_str).collect())?
    };
    let found: Vec<created::Kept> = keys.iter().filter_map(|key| listed.remove(key)).collect();
    let not_listed = keys.len() - found.len();
    Ok(Gathered { found, wanted, made_already, quad_variants, not_listed })
}

/// Those with a shader the title has not passed yet, and when they were last
/// looked at.
struct Later {
    found: Vec<created::Kept>,
    looked: Instant,
}

/// What the last line said, and when ([`Run::tell`]).
struct Told {
    at: Instant,
    counts: [u64; 7],
}

/// One run of it, shared by its workers.
struct Run {
    queue: Mutex<VecDeque<Arc<Pending>>>,
    /// (Locked before `queue`, never after it.)
    later: Mutex<Later>,
    began: Instant,
    private_at_start: u64,
    growth_most: u64,
    gentle: bool,
    begun: AtomicU64,
    refused: AtomicU64,
    /// Put off for the PC's memory (`Pending::defer`).
    put_off: AtomicU64,
    /// Made and let go again, as commit fell meanwhile.
    let_go: AtomicU64,
    /// Made, queued or being made by the title's side when their turn came.
    title_first: AtomicU64,
    /// Queued after the start, their shaders passed meanwhile.
    came_later: AtomicU64,
    making_ms: AtomicU64,
    longest_ms: AtomicU64,
    /// Looks that found no room ([`Step::Wait`]).
    waited: AtomicU64,
    made: Mutex<Vec<Arc<Pending>>>,
    why: Mutex<Option<&'static str>>,
    told: Mutex<Told>,
}

impl Run {
    fn new(found: Vec<created::Kept>, growth_most: u64, gentle: bool) -> Run {
        let now = Instant::now();
        Run {
            queue: Mutex::new(VecDeque::new()),
            later: Mutex::new(Later { found, looked: now }),
            began: now,
            private_at_start: crate::host::private_bytes(),
            growth_most,
            gentle,
            begun: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            put_off: AtomicU64::new(0),
            let_go: AtomicU64::new(0),
            title_first: AtomicU64::new(0),
            came_later: AtomicU64::new(0),
            making_ms: AtomicU64::new(0),
            longest_ms: AtomicU64::new(0),
            waited: AtomicU64::new(0),
            made: Mutex::new(Vec::new()),
            why: Mutex::new(None),
            told: Mutex::new(Told { at: now, counts: [0; 7] }),
        }
    }

    fn now(&self) -> Now {
        Now {
            busy: super::waiting_for_play() != 0 || [&IN_WAIT, &HERE_NOW].iter().any(|n| n.load(Ordering::Relaxed) != 0),
            commit_low: DRAWN_COMMIT_LOW.load(Ordering::Relaxed),
            headroom: SystemCommit::sample().map(|c| c.headroom()),
            fits: fits(
                crate::compilemem::expected_now(),
                crate::memguard::figures_now(),
                crate::memguard::floors(),
            ),
            card: crate::cardmem::pressure_figures(),
            on_battery: power().0,
            benchmark: crate::route::benchmark_runs(),
            begun: self.begun.load(Ordering::Relaxed),
            put_off: self.put_off.load(Ordering::Relaxed),
            grown: crate::host::private_bytes().saturating_sub(self.private_at_start),
            growth_most: self.growth_most,
            ran: self.began.elapsed(),
        }
    }

    fn queued(&self) -> usize {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Queues those of `later` whose shaders the title has all passed by now,
    /// and keeps the others. How many it queued, and how many it dropped as
    /// skipped or left out.
    fn look(&self, later: &mut Later) -> (usize, usize) {
        let hashes: HashSet<u64> = later.found.iter().flat_map(|kept| kept.hashes()).collect();
        let live = super::super::live_shaders(&hashes);
        let mut ready = Vec::new();
        later.found.retain(|kept| match kept.pending(&live) {
            Some(p) => {
                ready.push(p);
                false
            }
            None => true,
        });
        later.looked = Instant::now();
        let all = ready.len();
        ready.retain(|p| super::super::skipped_shader(&p.shaders).is_none() && left_out(&p.shaders).is_none());
        let queued = ready.len();
        let ready: Vec<Arc<Pending>> = ready.into_iter().map(shared).collect();
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).extend(ready);
        (queued, all - queued)
    }

    /// With nothing queued: looks again at those left for later if it is
    /// time. False once there are none.
    fn look_again(&self) -> bool {
        let mut later = self.later.lock().unwrap_or_else(|e| e.into_inner());
        // (The other worker may have queued the last of them meanwhile.)
        if self.queued() != 0 {
            return true;
        }
        if later.found.is_empty() {
            return false;
        }
        if later.looked.elapsed() >= GATHER_AGAIN {
            let (queued, _) = self.look(&mut later);
            self.came_later.fetch_add(queued as u64, Ordering::Relaxed);
        }
        true
    }

    /// Worker `n`: makes pipelines until none is left or [`step`] ends it.
    fn work(&self, n: usize) {
        let i = FIRST_WORKER + n;
        register_worker(i);
        let (lock, mark) = (&PRIORITY_LOCKS[i], &BOOSTED[i]);
        let mut raised = None;
        loop {
            raised = set_own_priority(lock, mark, raised, false, |normal| {
                set_own_thread_priority(normal);
            });
            self.tell();
            let step = step(&self.now());
            if let Step::End(why) = step {
                *self.why.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
                return;
            }
            if self.queued() == 0 {
                if !self.look_again() {
                    return;
                }
                if self.queued() == 0 {
                    std::thread::sleep(HELD);
                }
                continue;
            }
            match step {
                Step::Make => {}
                Step::Yield => {
                    std::thread::sleep(YIELD);
                    continue;
                }
                Step::Wait => {
                    self.waited.fetch_add(1, Ordering::Relaxed);
                    std::thread::sleep(HELD);
                    continue;
                }
                Step::End(_) => return,
            }
            let next = self.queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
            let Some(p) = next else { continue };
            match take(&p, i) {
                Taken::Yes => {}
                Taken::TitleFirst => {
                    self.title_first.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                Taken::Paused => {
                    self.queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(p);
                    std::thread::sleep(YIELD);
                    continue;
                }
            }
            self.begun.fetch_add(1, Ordering::Relaxed);
            let began = Instant::now();
            {
                // As a worker of the pool (`super::workers`). The claim is
                // dropped first: it looks at the maker.
                let _making = Making::new(&p.maker, worker_id(i));
                let _claim = Claim::new(&p, worker_id(i));
                p.make();
            }
            raised = after_made(lock, mark, raised);
            let took = began.elapsed();
            let ms = took.as_millis() as u64;
            self.making_ms.fetch_add(ms, Ordering::Relaxed);
            self.longest_ms.fetch_max(ms, Ordering::Relaxed);
            let came = p.made.get().map(Option::is_some);
            match came {
                Some(true) => self.made.lock().unwrap_or_else(|e| e.into_inner()).push(p),
                Some(false) => {
                    self.refused.fetch_add(1, Ordering::Relaxed);
                }
                // (Its pause has just begun: it was not taken during one.)
                None if p.retry_waits() => {
                    self.put_off.fetch_add(1, Ordering::Relaxed);
                    // Once more after its pause; [`PUT_OFF_MOST`] bounds it.
                    self.queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(p);
                }
                None => {
                    self.let_go.fetch_add(1, Ordering::Relaxed);
                }
            }
            std::thread::sleep(rest_after(took, self.gentle));
        }
    }

    /// Says how far it is, every [`TELL`] if anything changed since.
    fn tell(&self) {
        let mut told = self.told.lock().unwrap_or_else(|e| e.into_inner());
        if told.at.elapsed() < TELL {
            return;
        }
        told.at = Instant::now();
        let made = self.made.lock().unwrap_or_else(|e| e.into_inner()).len() as u64;
        let count = |n: &AtomicU64| n.load(Ordering::Relaxed);
        let counts = [
            made,
            count(&self.title_first),
            count(&self.refused),
            count(&self.put_off),
            count(&self.let_go),
            count(&self.came_later),
            count(&self.waited),
        ];
        if counts == told.counts {
            return;
        }
        told.counts = counts;
        let [made, title_first, refused, put_off, let_go, came_later, looks_without_room] = counts;
        tracing::info!(
            made,
            title_first,
            refused,
            put_off,
            let_go,
            came_later,
            looks_without_room,
            left = self.queued(),
            s = self.began.elapsed().as_secs(),
            "pipelines (DARNER_EARLY_PIPELINES): so far"
        );
    }
}

/// A pipeline taken here to be made ([`take`]), by the worker whose id is
/// `id`: counted as being made, and given back if its making panics, as
/// nothing would make it then and a draw would wait for it for ever.
pub(super) struct Claim<'a> {
    p: &'a Pending,
    id: u32,
}

impl<'a> Claim<'a> {
    pub(super) fn new(p: &'a Pending, id: u32) -> Self {
        NOW_MAKING.fetch_add(1, Ordering::Relaxed);
        Self { p, id }
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        NOW_MAKING.fetch_sub(1, Ordering::Relaxed);
        if !std::thread::panicking() {
            return;
        }
        let ours = {
            let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
            self.p.made.get().is_none()
                && self.p.queue_state.load(Ordering::Relaxed) == MAKING
                && self.p.maker.load(Ordering::SeqCst) == self.id
        };
        if ours {
            self.p.put_back();
        }
    }
}

/// What [`take`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Taken {
    Yes,
    /// Made, queued or being made already.
    TitleFirst,
    /// Put off for memory a moment ago (`Pending::retry_waits`).
    Paused,
}

/// Takes `p` for worker `i` here to make, unless it is made, queued, being
/// made or put off: under the queue's lock, as `super::Queue::pop` does, so
/// that a draw that asks from then on finds its maker.
pub(super) fn take(p: &Pending, i: usize) -> Taken {
    let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if p.made.get().is_some() || p.queue_state.load(Ordering::Relaxed) != NOT_QUEUED {
        return Taken::TitleFirst;
    }
    if p.retry_waits() {
        return Taken::Paused;
    }
    p.queue_state.store(MAKING, Ordering::Relaxed);
    p.maker.store(worker_id(i), Ordering::Release);
    Taken::Yes
}

/// The first worker's thread: waits for the world, gathers what there is to
/// make, makes it with the others, and says what came of it.
fn run(workers: usize, gentle: bool) {
    set_own_thread_priority(false);
    while crate::world::world_since().is_none_or(|since| since.elapsed() < SETTLED) {
        std::thread::sleep(Duration::from_secs(1));
    }
    let gathering = Instant::now();
    let gathered = match gather() {
        Ok(gathered) => gathered,
        Err(e) => {
            tracing::warn!(error = %e, "pipelines (DARNER_EARLY_PIPELINES): the list of creations could not be read");
            return;
        }
    };
    let growth_most = growth_most(total_ram_gib());
    let run = Run::new(gathered.found, growth_most, gentle);
    let (to_make, skipped, without_shaders) = {
        let mut later = run.later.lock().unwrap_or_else(|e| e.into_inner());
        let (queued, skipped) = run.look(&mut later);
        (queued, skipped, later.found.len())
    };
    tracing::info!(
        drawn_and_slow = gathered.wanted,
        made_already = gathered.made_already,
        quad_mask_variants = gathered.quad_variants,
        not_in_the_list = gathered.not_listed,
        shaders_not_passed_yet = without_shaders,
        skipped,
        to_make,
        at_most = MOST,
        memory_at_most_mb = growth_most >> 20,
        workers,
        gentle,
        gathering_ms = gathering.elapsed().as_millis() as u64,
        "pipelines (DARNER_EARLY_PIPELINES): those drawn before and slow to make are made ahead of their draws"
    );
    if to_make == 0 && without_shaders == 0 {
        return;
    }
    let of = &run;
    std::thread::scope(|s| {
        for n in 1..workers {
            if let Err(e) = builder(n).spawn_scoped(s, move || of.work(n)) {
                tracing::warn!(error = %e, "pipelines (DARNER_EARLY_PIPELINES): one worker not started");
            }
        }
        of.work(0);
    });
    // The whole process's, the title's own growth or shrinking in it.
    let private_grew_mb = (crate::host::private_bytes() as i64 - run.private_at_start as i64) >> 20;
    let count = |n: &AtomicU64| n.load(Ordering::Relaxed);
    let made = run.made.lock().unwrap_or_else(|e| e.into_inner());
    let drawn_since = made.iter().filter(|p| p.asked.load(Ordering::Relaxed) != u64::MAX).count();
    let without_shaders = run.later.lock().unwrap_or_else(|e| e.into_inner()).found.len();
    let ended = run.why.lock().unwrap_or_else(|e| e.into_inner()).unwrap_or("none left");
    tracing::info!(
        made = made.len(),
        drawn_since,
        title_first = count(&run.title_first),
        refused = count(&run.refused),
        put_off = count(&run.put_off),
        let_go = count(&run.let_go),
        came_later = count(&run.came_later),
        left = run.queued(),
        shaders_never_passed = without_shaders,
        s = run.began.elapsed().as_secs(),
        making_s = format_args!("{:.1}", count(&run.making_ms) as f64 / 1e3),
        longest_ms = count(&run.longest_ms),
        looks_without_room = count(&run.waited),
        private_grew_mb,
        ended,
        "pipelines (DARNER_EARLY_PIPELINES): done"
    );
}

#[cfg(test)]
mod tests {
    use super::super::{Queue, REQUESTED, boost_target, claim};
    use super::*;

    const GIB: u64 = 1 << 30;

    fn roomy() -> Now {
        Now {
            busy: false,
            commit_low: false,
            headroom: Some(20 * GIB),
            fits: true,
            card: (10 * GIB, 11 * GIB),
            on_battery: false,
            benchmark: false,
            begun: 0,
            put_off: 0,
            grown: 0,
            growth_most: 2 * GIB,
            ran: Duration::ZERO,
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
    fn one_is_made_only_with_room_and_nothing_else_to_make() {
        assert_eq!(step(&roomy()), Step::Make);
        assert_eq!(step(&Now { busy: true, ..roomy() }), Step::Yield);
        // The card at its budget, over it, and with no figures yet.
        for card in [(11 * GIB, 11 * GIB), (12 * GIB, 11 * GIB), (0, 0)] {
            assert_eq!(step(&Now { card, ..roomy() }), Step::Wait, "{card:?}");
        }
        assert_eq!(step(&Now { card: (11 * GIB - CARD_ROOM, 11 * GIB), ..roomy() }), Step::Make);
        // Commit just over the floor of the drawn pipelines, or not known.
        for headroom in [Some(4 * GIB + 1), None] {
            assert_eq!(step(&Now { headroom, ..roomy() }), Step::Wait, "{headroom:?}");
        }
        assert_eq!(step(&Now { fits: false, ..roomy() }), Step::Wait);
        assert_eq!(step(&Now { on_battery: true, ..roomy() }), Step::Wait);
        // Grown as much as it may: it waits, the title may give some back.
        assert_eq!(step(&Now { grown: 2 * GIB, ..roomy() }), Step::Wait);
        assert_eq!(step(&Now { benchmark: true, ..roomy() }), Step::Yield);
    }

    #[test]
    fn the_first_guess_of_a_compile_is_not_asked_of_physical_memory() {
        let floors = crate::memguard::floors_of(None, None);
        let figures = |free_physical, free_commit| Some(Figures { physical: 16 * GIB, free_physical, free_commit });
        assert!(fits(GIB, figures(GIB + PHYSICAL_ROOM, 20 * GIB), floors));
        assert!(!fits(GIB, figures(GIB + PHYSICAL_ROOM - 1, 20 * GIB), floors));
        assert!(!fits(GIB, figures(8 * GIB, 4 * GIB), floors), "refused for commit");
        assert!(!fits(GIB, None, floors), "not known");
    }

    #[test]
    fn it_ends_at_each_cap_even_while_it_would_wait() {
        let full = Now { card: (12 * GIB, 11 * GIB), busy: true, ..roomy() };
        for now in [
            Now { commit_low: true, ..full },
            Now { begun: MOST, ..full },
            Now { put_off: PUT_OFF_MOST, ..full },
            Now { ran: LONGEST, ..full },
        ] {
            assert!(matches!(step(&now), Step::End(_)), "{now:?}");
        }
        assert_eq!(step(&Now { begun: MOST - 1, ..roomy() }), Step::Make);
    }

    #[test]
    fn small_and_portable_pcs_get_fewer_workers_that_rest() {
        assert_eq!(workers_for(4, Some(63), false), (0, true));
        assert_eq!(workers_for(8, Some(31), false), (1, true));
        assert_eq!(workers_for(12, Some(31), false), (1, false));
        assert_eq!(workers_for(16, Some(31), false), (2, false));
        assert_eq!(workers_for(16, Some(15), false), (1, false));
        assert_eq!(workers_for(16, None, false), (1, false));
        assert_eq!(workers_for(24, Some(63), true), (1, true));
        let second = Duration::from_secs(1);
        assert_eq!(rest_after(second, true), second);
        assert!(rest_after(second, false) < second);
        assert!(rest_after(Duration::ZERO, true) > Duration::ZERO);
    }

    #[test]
    fn the_growth_allowed_follows_the_memory() {
        assert_eq!(growth_most(Some(16)), GIB);
        assert_eq!(growth_most(Some(64)), 2 * GIB);
        assert_eq!(growth_most(None), GIB / 2);
    }

    #[test]
    fn a_battery_is_told_from_none() {
        assert_eq!(power_of(1, 128), (false, false));
        assert_eq!(power_of(0, 1), (true, true));
        assert_eq!(power_of(1, 8), (false, true));
        assert_eq!(power_of(0, 255), (false, false));
        assert_eq!(power_of(255, 1), (false, true));
    }

    #[test]
    fn the_slowest_go_first_then_the_last_drawn_and_bad_ones_never() {
        let drawn = ["a", "b", "c", "d", "bad", "b"].map(str::to_owned);
        let slow = [("a", 1500.0), ("b", 3000.0), ("c", 1500.0), ("bad", 9000.0), ("undrawn", 9000.0)];
        let slow: HashMap<String, f64> = slow.into_iter().map(|(k, ms)| (k.to_owned(), ms)).collect();
        let bad = HashSet::from(["bad".to_owned()]);
        assert_eq!(order(&drawn, &slow, &bad), ["b", "c", "a"]);
        assert!(order(&drawn, &HashMap::new(), &bad).is_empty());
    }

    /// A draw that asks while it is made here: it is not queued a second
    /// time, the draw does not make it too, and finds the worker to raise.
    #[test]
    fn a_draw_finds_the_maker_of_one_taken_here() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        assert_eq!(take(&p, FIRST_WORKER), Taken::Yes);
        assert_eq!(take(&p, FIRST_WORKER + 1), Taken::TitleFirst, "taken once");
        assert_eq!(Queue::new().push(&p, REQUESTED), None);
        assert!(!claim(&p));
        assert_eq!(boost_target(p.maker.load(Ordering::SeqCst), false), Some(FIRST_WORKER));
    }

    #[test]
    fn one_the_title_queued_or_made_is_left_to_it() {
        let queued = Arc::new(Pending::new(Vec::new(), None));
        assert_eq!(Queue::new().push(&queued, REQUESTED), Some(true));
        assert_eq!(take(&queued, FIRST_WORKER), Taken::TitleFirst);
        assert_eq!(queued.maker.load(Ordering::SeqCst), 0);
        let made = Pending::new(Vec::new(), None);
        let _ = made.made.set(None);
        assert_eq!(take(&made, FIRST_WORKER), Taken::TitleFirst);
    }

    #[test]
    fn one_put_off_for_memory_is_taken_again_only_after_its_pause() {
        let p = Pending::new(Vec::new(), None);
        assert_eq!(take(&p, FIRST_WORKER), Taken::Yes);
        p.defer();
        assert_eq!(take(&p, FIRST_WORKER), Taken::Paused);
        assert_eq!(p.queue_state.load(Ordering::Relaxed), NOT_QUEUED, "a look takes nothing");
        // The pause is over. (The clock starts at its first reading, which
        // may be this test's.)
        std::thread::sleep(Duration::from_millis(3));
        p.retry_at.store(1, Ordering::Relaxed);
        assert_eq!(take(&p, FIRST_WORKER), Taken::Yes);
    }

    /// A panic while it is made: it can be taken again after a pause, and a
    /// draw that waits for it leaves.
    #[test]
    fn a_panic_gives_the_claim_back() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        assert_eq!(take(&p, FIRST_WORKER), Taken::Yes);
        let of = Arc::clone(&p);
        let maker = std::thread::spawn(move || {
            let id = worker_id(FIRST_WORKER);
            let _making = Making::new(&of.maker, id);
            let _claim = Claim::new(&of, id);
            if of.made.get().is_none() {
                panic!("a panic of this test's own");
            }
        });
        assert!(maker.join().is_err());
        assert_eq!(p.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        assert_eq!(p.maker.load(Ordering::SeqCst), 0);
        assert!(p.retry_waits() && p.made.get().is_none());
    }
}
