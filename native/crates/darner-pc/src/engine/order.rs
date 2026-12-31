//! Which of a frame's recording jobs the engine's threads take first.
//!
//! The render thread cuts a frame into some fifty jobs, a stretch of its draws and dispatches each, and puts them into a ring in the frame's order; the
//! recording threads take the oldest there is. On the console recording is cheap and no job stands out. On a PC one does: in the city (583 frames of a
//! drive on a Ryzen 7 7800X3D, 54 ms of recording a frame on eight threads) the lighting's took 9.6 ms. It stands so far back in the ring that it was
//! begun 3.9 ms after the first one, and in 572 of those frames it was the last one done, after 13.9 ms, while the other threads had nothing left.
//!
//! So a thread that comes for a job gets the longest one that waits, if the others would hardly be done with the rest before it ([`choice`]). All the
//! others keep the frame's order, in which the card runs their lists. For the jobs of those frames that comes to 10.0 ms, and 9.6 would be the least.
//!
//! Some jobs cannot begin at once: all are queued together, and the thread stands in such a one until the engine knows what is seen of it. Taken too
//! early it is done no sooner, and its thread is missing for the others. So none is taken ahead of its turn before it can begin ([`ready_at`]). That and
//! how long a job takes is measured whenever one is recorded, so the choice follows the place, the settings and the PC.
//!
//! The engine hands the memory for commands out in the jobs' order: the first one that is not done can always go on, one far behind it waits until those
//! before it are done. Were every thread in a job it took ahead of its turn, the first one could wait in the ring for them, and they for it. So half of
//! the threads keep the order.
//!
//! Whoever records a job goes before the engine's other threads as long as it does ([`raise`]): the engine's workers stand above its recording
//! threads, and pushed the lighting's off its processor twelve times a frame. A short job needs it as much, as the card gets its list no sooner than
//! those before it. (In three pairs of flights through the city on 12 threads the slowest hundredth of the input's delay was 2 to 7 ms shorter.) It is
//! raised to the engine's highest and no further, also where a long one goes above that.
//!
//! `DARNER_PC_JOB_ORDER=0` leaves all of it as the engine has it. What was measured is in the log either way.
use std::cell::Cell;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use darner_game::hooks::{Hooks, PhaseRing};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_TIME_CRITICAL,
};

/// The engine numbers its kinds of jobs; there are fewer than so many. And no more than so many wait at once.
const KINDS: usize = 256;
const MOST: usize = 128;

/// The least a job has to take to go ahead of its turn (microseconds): a shorter one cannot hold the frame up by much, wherever it stands.
const LONG: u32 = 3_000;
/// The same while phases are split: lower, so `cascade shadows 2` (~2.0-2.7 ms) goes ahead instead of often finishing last.
const SPLIT_LONG: u32 = 1_800;

/// What is known of a kind of job, in microseconds; moments are counted from when the frame's first job was queued.
#[derive(Default)]
struct Kind {
    /// How long it takes to record, on average (nought: none was recorded yet).
    takes: AtomicU32,
    /// When a thread took it last, and from when on it can begin.
    taken: AtomicU32,
    ready: AtomicU32,
    /// When it begins, on average: for the log.
    begins: AtomicU32,
}

/// A job a thread took out of the ring.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Took {
    kind: usize,
    /// Others were before it.
    ahead: bool,
}

thread_local! {
    /// The job this thread is about to record.
    static TOOK: Cell<Option<Took>> = const { Cell::new(None) };
}

/// The frames since the last line in the log.
struct Tally {
    frames: u32,
    jobs: u64,
    /// How many were done within each tenth of a millisecond.
    done: [u32; 600],
    /// Until the next frame's first job was queued, all together (microseconds).
    rest: u64,
    /// How often each kind was the last one done.
    last: [u32; KINDS],
}

impl Tally {
    const NONE: Tally = Tally { frames: 0, jobs: 0, done: [0; 600], rest: 0, last: [0; KINDS] };

    /// So many of a hundred frames were done after so many milliseconds.
    fn within(&self, of_hundred: u32) -> f32 {
        let wanted = (self.frames * of_hundred).div_ceil(100);
        let mut seen = 0;
        let at = self.done.iter().position(|n| {
            seen += n;
            seen >= wanted
        });
        at.unwrap_or(self.done.len()) as f32 / 10.0
    }
}

struct State {
    ring: &'static PhaseRing,
    names: &'static [(u32, &'static str)],
    /// The engine's function that locks the ring, and its count of recording threads.
    lock: usize,
    threads: usize,
    /// Whether anything is changed.
    on: bool,
    /// Whether phases are split ([`super::splits::active`]): the order and priorities then follow the split's rules.
    split: bool,
    kinds: [Kind; KINDS],
    since: Instant,
    /// The frame under way: when its first job was queued (microseconds after `since`), how many there are, and which was done last, and when: that times
    /// 256, and its kind.
    began: AtomicU64,
    jobs: AtomicU32,
    last: AtomicU32,
    /// How many threads are in a job they took ahead of its turn.
    ahead: AtomicU32,
    tally: Mutex<Tally>,
}

static STATE: OnceLock<State> = OnceLock::new();
/// The engine's functions these stand in for.
static RECORD: AtomicUsize = AtomicUsize::new(0);
static MADE: AtomicUsize = AtomicUsize::new(0);

/// A job that waits.
#[derive(Clone, Copy, Debug, Default)]
struct Waits {
    takes: u32,
    /// Critical-path scheduling weight: equals `takes` for standalone jobs, or
    /// `takes + waiting downstream split chain` for split producers (`A1`/`A2`/`P11A`).
    weight: u32,
    ready: bool,
}

/// Which of the jobs that wait (the oldest first) one of `threads` threads is to record now: the oldest, unless there is one that can begin and has a
/// critical-path weight of at least [`LONG`], and at least half as long as the rest would keep the others busy. (How long a job takes has in it what its thread
/// stood, so the rest looks longer than it is, and what begins just in time ends the frame.) The heaviest of those, if there are several.
fn choice(waits: &[Waits], threads: u32) -> usize {
    choice_from(waits, threads, LONG)
}

/// [`choice`], with the least weight that goes ahead.
fn choice_from(waits: &[Waits], threads: u32, least: u32) -> usize {
    let all: u64 = waits.iter().map(|w| u64::from(w.takes)).sum();
    let others = 2 * u64::from(threads.max(2) - 1);
    let mut chosen = (0, least - 1);
    for (k, w) in waits.iter().enumerate() {
        let score = w.weight.max(w.takes);
        if w.ready && score > chosen.1 && u64::from(score) * others >= all - u64::from(w.takes) {
            chosen = (k, score);
        }
    }
    chosen.0
}

/// Maximum number of threads allowed to work on hoisted (out-of-order) jobs at once.
/// Leaves FIFO threads advancing the ring head while letting all 5 native workers hoist heavy phases
/// at 7+ total workers (`3` on 5W, `3` on 6W, `5` on 7-8W where added workers drain FIFO).
fn max_ahead_for(threads: u32) -> u32 {
    if threads <= 1 {
        0
    } else if threads >= 7 {
        5.min(threads - 1)
    } else {
        threads.div_ceil(2).min(threads - 1)
    }
}

/// From when on a job can begin, after one that was thought to at `before` was taken at `taken` and began at `began`. If its thread stood in between it could
/// not sooner. One that began at once may have been ready for longer: a little earlier is tried the next time.
fn ready_at(before: u32, taken: u32, began: u32) -> u32 {
    const STOOD: u32 = 300;
    if began > taken.saturating_add(STOOD) {
        if before == 0 { began } else { before - before / 4 + began / 4 }
    } else {
        let at = before.min(began);
        at - at.div_ceil(64)
    }
}

/// The average `before` (nought: there is none) with another reading: an eighth of it, and one far longer than usual counts as four times that.
fn average(before: u32, now: u32) -> u32 {
    if before == 0 {
        return now;
    }
    let now = now.min(before.saturating_mul(4).max(1_000));
    (before - before / 8).saturating_add(now / 8)
}

/// Puts one of the pointers a ring of `len` at `slots` holds behind `read`, the one last taken, in front of the others there, which keep their order.
///
/// # Safety
/// `slots` points to `len` pointers that nobody else touches now, and `read` and `chosen` are below `len`.
unsafe fn put_first(slots: *mut usize, len: usize, read: usize, chosen: usize) {
    // SAFETY (all of it): below `len`, by contract.
    let at = |k: usize| unsafe { slots.add((read + 1 + k) % len) };
    unsafe {
        let job = at(chosen).read();
        for k in (0..chosen).rev() {
            at(k + 1).write(at(k).read());
        }
        at(0).write(job);
    }
}

/// The rank of a thread that goes before the engine's. (Where there are few processors the driver's own threads need one too, and the engine's stand lower.)
pub(crate) fn above_the_rest() -> THREAD_PRIORITY {
    static RANK: OnceLock<THREAD_PRIORITY> = OnceLock::new();
    *RANK.get_or_init(|| if std::thread::available_parallelism().map_or(1, |n| n.get()) > 12 { THREAD_PRIORITY_TIME_CRITICAL } else { THREAD_PRIORITY_HIGHEST })
}

/// Tiered priority for a recording job: critical-path lighting / RT BVH jobs get
/// `HIGHEST` (+2) and other long recording jobs (`>= LONG`) get `ABOVE_NORMAL`
/// (+1), avoiding a multi-thread `TIME_CRITICAL` (+15) storm that starves
/// `Submission::work`, D3D12 driver threads, and audio.
fn priority_for(kind: usize, takes: u32) -> Option<THREAD_PRIORITY> {
    if takes < SPLIT_LONG {
        return None;
    }
    let critical = matches!(
        kind,
        1 | 25 | 69
            | super::splits::KIND_LIGHT_A1
            | super::splits::KIND_LIGHT_A2
            | super::splits::KIND_LIGHT_B
            | super::splits::KIND_LIGHT_C
            | super::splits::KIND_P11_A
            | 78
    );
    Some(if critical { THREAD_PRIORITY_HIGHEST } else { THREAD_PRIORITY_ABOVE_NORMAL })
}

/// The calling thread goes before the engine's others from now on. What it was before, if it has to be put back.
fn raise(long: bool) -> Option<i32> {
    let rank = if long { above_the_rest() } else { THREAD_PRIORITY_HIGHEST };
    // SAFETY: the calling thread's own.
    unsafe {
        let me = GetCurrentThread();
        let own = GetThreadPriority(me);
        ((-15..rank.0).contains(&own) && SetThreadPriority(me, rank).is_ok()).then_some(own)
    }
}

/// Raises the calling thread to `rank` if it runs lower. Returns what it was before, if it has to be put back.
/// Under Wine without `CAP_SYS_NICE`, probes once and skips future no-op wineserver syscalls if priority does not change.
fn raise_to(rank: THREAD_PRIORITY) -> Option<i32> {
    use std::sync::atomic::AtomicU8;
    // 0 = unknown, 1 = works, 2 = no-op on this Wine host
    static STATUS: AtomicU8 = AtomicU8::new(0);
    let status = STATUS.load(Relaxed);
    if status == 2 {
        return None;
    }
    // SAFETY: the calling thread's own.
    unsafe {
        let me = GetCurrentThread();
        let own = GetThreadPriority(me);
        if !(-15..rank.0).contains(&own) {
            return None;
        }
        if SetThreadPriority(me, rank).is_err() {
            if status == 0 && crate::panels::on_wine() {
                STATUS.store(2, Relaxed);
            }
            return None;
        }
        if status == 0 && crate::panels::on_wine() {
            let after = GetThreadPriority(me);
            if after == own {
                STATUS.store(2, Relaxed);
                return None;
            }
            STATUS.store(1, Relaxed);
        }
        Some(own)
    }
}

/// Prevents hoisting split consumers (`Part B`, `Part C`, `P11-B`) ahead of
/// their waiting OR in-flight producers (`Part A1`/`A2`, `P11-A`), and
/// scores split producers by their critical-path chain weight so short producers
/// like `A2` (`~2 ms`) still hoist at `t = 0` to unblock `B` and `C`.
fn apply_split_dependencies(kinds: &[usize], waits: &mut [Waits], four_way: bool, p11_ready: bool, past_46_ready: bool, a1_done: bool) {
    use super::splits::{KIND_LIGHT_A1, KIND_LIGHT_A2, KIND_LIGHT_B, KIND_LIGHT_C, KIND_P11_A, KIND_P11_B};
    const KIND_POST_EFFECTS: usize = 15;
    let has_a1 = kinds.contains(&KIND_LIGHT_A1);
    let has_a2 = kinds.contains(&KIND_LIGHT_A2);
    let has_b = kinds.contains(&KIND_LIGHT_B);
    let has_c = kinds.contains(&KIND_LIGHT_C);
    let has_p11a = kinds.contains(&KIND_P11_A);
    let has_p11b = kinds.contains(&KIND_P11_B);
    let splits_left = has_a1 || has_a2 || has_b || has_c || has_p11a || has_p11b;
    let mut b_takes = 0u32;
    let mut c_takes = 0u32;
    let mut p11b_takes = 0u32;
    for (&k, w) in kinds.iter().zip(waits.iter()) {
        match k {
            KIND_LIGHT_B => b_takes = b_takes.max(w.takes),
            KIND_LIGHT_C => c_takes = c_takes.max(w.takes),
            KIND_P11_B => p11b_takes = p11b_takes.max(w.takes),
            _ => {}
        }
    }
    for (&k, w) in kinds.iter().zip(waits.iter_mut()) {
        match k {
            KIND_LIGHT_A1 => {
                let tail = if four_way { c_takes } else { b_takes.max(c_takes) };
                w.weight = w.takes.saturating_add(tail);
            }
            KIND_LIGHT_A2 => {
                w.weight = w.takes.saturating_add(b_takes.max(c_takes));
            }
            KIND_P11_A => {
                w.weight = w.takes.saturating_add(p11b_takes);
            }
            KIND_LIGHT_B => {
                if (if four_way { has_a2 } else { has_a1 }) || !past_46_ready {
                    w.ready = false;
                } else {
                    w.ready = true;
                    w.weight = w.takes.max(SPLIT_LONG);
                }
            }
            KIND_LIGHT_C => {
                if has_a1 || has_a2 || !past_46_ready || (four_way && !a1_done) {
                    w.ready = false;
                } else {
                    w.ready = true;
                    w.weight = w.takes.max(SPLIT_LONG);
                }
            }
            KIND_P11_B => {
                if has_p11a || !p11_ready {
                    w.ready = false;
                } else {
                    // Once P11-A finishes, hoist P11-B immediately instead of stranding it at the back of the ring.
                    w.ready = true;
                    w.weight = w.takes.max(SPLIT_LONG);
                }
            }
            KIND_POST_EFFECTS => {
                // Once all split lighting/water legs are popped, hoist `scene, post effects` off the FIFO tail
                // so it stops finishing last 70-87% of frames when its dependencies are already ready.
                if !splits_left && w.ready && w.takes >= 1_200 {
                    w.weight = w.takes.max(SPLIT_LONG);
                }
            }
            _ => {
                // Once all split lighting/water legs are popped, hoist remaining medium-long ready tail phases
                // (e.g. `cascade shadows 2` #25, `job 14` #14, `g-buffer, lod` #70, `depth prepass` #65) in LPT order
                // so they stop stranding at the back of the FIFO ring.
                if !splits_left && w.ready && w.takes >= 1_500 {
                    w.weight = w.takes.max(SPLIT_LONG);
                }
            }
        }
    }
}

impl State {
    fn new(ring: &'static PhaseRing, names: &'static [(u32, &'static str)], lock: usize, threads: usize, on: bool) -> State {
        State {
            ring,
            names,
            lock,
            threads,
            on,
            split: false,
            kinds: [const { Kind { takes: AtomicU32::new(0), taken: AtomicU32::new(0), ready: AtomicU32::new(0), begins: AtomicU32::new(0) } }; KINDS],
            since: Instant::now(),
            began: AtomicU64::new(0),
            jobs: AtomicU32::new(0),
            last: AtomicU32::new(0),
            ahead: AtomicU32::new(0),
            tally: Mutex::new(Tally::NONE),
        }
    }

    fn clock(&self) -> u64 {
        self.since.elapsed().as_micros() as u64
    }

    /// Microseconds since the frame's first job was queued.
    fn now(&self) -> u32 {
        u32::try_from(self.clock().saturating_sub(self.began.load(Relaxed))).unwrap_or(u32::MAX)
    }

    /// The first job of another frame is queued: all of the one before are done.
    fn begins(&self) {
        let now = self.clock();
        let (before, last, jobs) = (self.began.swap(now, Relaxed), self.last.swap(0, Relaxed), self.jobs.swap(0, Relaxed));
        let done = last / 256;
        // (Not what lies between two worlds.)
        if done == 0 || now - before > 1_000_000 {
            return;
        }
        let mut t = self.tally.lock().unwrap_or_else(PoisonError::into_inner);
        t.frames += 1;
        t.jobs += u64::from(jobs);
        let slot = (done as usize / 100).min(t.done.len() - 1);
        t.done[slot] += 1;
        t.rest += (now - before).saturating_sub(u64::from(done));
        t.last[last as usize % 256] += 1;
    }

    /// A thread has locked the ring at `ring` to take a job: puts the one it is to take in front. That one, unless there is none.
    ///
    /// # Safety
    /// The engine's ring, locked by the calling thread, and its jobs.
    unsafe fn take(&self, ring: usize) -> Option<Took> {
        // SAFETY: by contract.
        unsafe { self.take_for(ring, !self.split || super::threads::is_native_recording_worker()) }
    }

    /// As [`Self::take`], with explicit `native` worker flag: added workers (`5..7`)
    /// stay on FIFO order so hoisted heavy jobs run on native workers (`0..4`)
    /// without the 16-YMM spill trampoline penalty.
    ///
    /// # Safety
    /// The engine's ring, locked by the calling thread, and its jobs.
    unsafe fn take_for(&self, ring: usize, native: bool) -> Option<Took> {
        let r = self.ring;
        let now = self.now();
        // SAFETY (all of it): by contract. A job is a record that stays, with its phase at +0 and kind at +r.task_id.
        unsafe {
            let count = ((ring + r.count_at) as *const u32).read_volatile() as usize;
            let read = ((ring + r.read_at) as *const u32).read_volatile() as usize;
            if !(1..=r.len).contains(&count) || read >= r.len {
                return None;
            }
            let slots = (ring - r.slots_before) as *mut usize;
            let job = |k: usize| slots.add((read + 1 + k) % r.len).read();
            let raw_kind = |job: usize| ((job + r.task_id) as *const u32).read() as usize;
            // Up to the first that is none: behind a frame's jobs there is one for each thread, which sends it to sleep until the next frame.
            let mut waits = [Waits::default(); MOST];
            let mut kinds_waiting = [0usize; MOST];
            let mut n = 0;
            while n < count.min(MOST) && job(n) != 0 {
                let task = job(n);
                let phase = (task as *const usize).read_unaligned();
                let kind = if self.split { super::splits::virtual_kind(phase).unwrap_or_else(|| raw_kind(task)) } else { raw_kind(task) };
                kinds_waiting[n] = kind;
                if let Some(k) = self.kinds.get(kind) {
                    let measured = k.takes.load(Relaxed);
                    let takes = if measured != 0 { measured } else { super::splits::seed_takes_us(kind) };
                    let sem_ready = if !self.split || phase == 0 {
                        true
                    } else {
                        let dep_sem = (phase as *const usize).read();
                        dep_sem == 0 || (*(dep_sem as *const AtomicI32)).load(Acquire) < 0
                    };
                    waits[n] = Waits { takes, weight: takes, ready: sem_ready && k.ready.load(Relaxed) <= now };
                }
                n += 1;
            }
            if n == 0 {
                return None;
            }
            if self.split {
                apply_split_dependencies(
                    &kinds_waiting[..n],
                    &mut waits[..n],
                    super::splits::is_4way(),
                    super::splits::p11_ready(),
                    super::splits::past_46_ready(),
                    super::splits::a1_done(),
                );
            }
            let threads = (self.threads as *const u32).read_volatile();
            let (ahead, least) = if self.split { (max_ahead_for(threads), SPLIT_LONG) } else { (threads / 2, LONG) };
            let chosen = if self.on && native && self.ahead.load(Relaxed) < ahead { choice_from(&waits[..n], threads, least) } else { 0 };
            if chosen > 0 {
                put_first(slots, r.len, read, chosen);
                self.ahead.fetch_add(1, Relaxed);
            }
            let kind = kinds_waiting[chosen];
            self.kinds.get(kind)?.taken.store(now, Relaxed);
            Some(Took { kind, ahead: chosen > 0 })
        }
    }

    fn est_takes(&self, kind: usize) -> u32 {
        let measured = self.kinds[kind].takes.load(Relaxed);
        if measured != 0 { measured } else { super::splits::seed_takes_us(kind) }
    }

    fn effective_takes(&self, kind: usize) -> u32 {
        use super::splits::{KIND_LIGHT_A1, KIND_LIGHT_A2, KIND_LIGHT_B, KIND_LIGHT_C, KIND_P11_A, KIND_P11_B};
        let base = self.est_takes(kind);
        match kind {
            KIND_LIGHT_A1 => {
                let tail = if super::splits::is_4way() {
                    self.est_takes(KIND_LIGHT_C)
                } else {
                    self.est_takes(KIND_LIGHT_B).max(self.est_takes(KIND_LIGHT_C))
                };
                base.saturating_add(tail)
            }
            KIND_LIGHT_A2 => base.saturating_add(self.est_takes(KIND_LIGHT_B).max(self.est_takes(KIND_LIGHT_C))),
            KIND_P11_A => base.saturating_add(self.est_takes(KIND_P11_B)),
            _ => base,
        }
    }

    /// The job a thread took is recorded now, by `f`.
    fn record<T>(&self, took: Took, f: impl FnOnce() -> T) -> T {
        let kind = &self.kinds[took.kind];
        let began = self.now();
        kind.ready.store(ready_at(kind.ready.load(Relaxed), kind.taken.load(Relaxed), began), Relaxed);
        kind.begins.store(average(kind.begins.load(Relaxed), began.max(1)), Relaxed);
        let own = if !self.on {
            None
        } else if self.split {
            priority_for(took.kind, self.effective_takes(took.kind)).and_then(raise_to)
        } else {
            raise(kind.takes.load(Relaxed) >= LONG)
        };
        let answer = f();
        if let Some(own) = own {
            // SAFETY: the calling thread's own.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY(own)) };
        }
        let ended = self.now();
        let blocked = super::splits::blocked_us_for_kind(took.kind);
        let work = ended.saturating_sub(began).saturating_sub(blocked).max(1);
        // (Two threads with jobs of the same kind may lose one of two readings: it is an average of many.)
        kind.takes.store(average(kind.takes.load(Relaxed), work), Relaxed);
        self.last.fetch_max(ended.min(u32::MAX / 256) * 256 + took.kind as u32, Relaxed);
        if took.ahead {
            self.ahead.fetch_sub(1, Relaxed);
        }
        answer
    }

    fn name(&self, kind: usize) -> String {
        if let Some(name) = super::splits::virtual_name(kind) {
            return name.to_string();
        }
        self.names.iter().find(|(id, _)| *id as usize == kind).map_or_else(|| format!("job {kind}"), |(_, name)| name.to_string())
    }

    fn line(&self) -> Option<String> {
        let t = std::mem::replace(&mut *self.tally.lock().unwrap_or_else(PoisonError::into_inner), Tally::NONE);
        if t.frames == 0 {
            return None;
        }
        let mut last: Vec<_> = t.last.iter().enumerate().filter(|(_, n)| **n > 0).collect();
        last.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
        let last: Vec<_> = last.iter().take(4).map(|(k, n)| format!("{} {:.0} %", self.name(*k), f64::from(**n) * 100.0 / f64::from(t.frames))).collect();
        let ms = |us: &AtomicU32| f64::from(us.load(Relaxed)) / 1000.0;
        let mut long: Vec<_> = self.kinds.iter().enumerate().collect();
        long.sort_by_key(|(_, k)| std::cmp::Reverse(k.takes.load(Relaxed)));
        let long: Vec<_> = long.iter().take(6).map(|(n, k)| format!("{} {:.1} ms from {:.1}", self.name(*n), ms(&k.takes), ms(&k.begins))).collect();
        Some(format!(
            "recording{}: {} frames of {:.0} jobs; all done {:.1} ms after the first was queued (half of the frames; 9 of 10 {:.1}, 99 of 100 {:.1}), and {:.1} ms until the \
             next frame's; last done: {}; the longest: {}",
            if self.on { "" } else { " in the engine's order" },
            t.frames,
            t.jobs as f64 / f64::from(t.frames),
            t.within(50),
            t.within(90),
            t.within(99),
            t.rest as f64 / 1000.0 / f64::from(t.frames),
            last.join(", "),
            long.join(", "),
        ))
    }
}

/// How the recording of the frames since the last time went, for the log.
pub(crate) fn line() -> Option<String> {
    STATE.get()?.line()
}

/// In place of the engine's `(job, record, number, index, count)`: a job is about to be queued, as the frame's `index`th.
extern "system" fn made(job: usize, record: usize, number: u32, index: u32, count: u32) {
    // SAFETY: the function this stands in for, with its arguments.
    unsafe { std::mem::transmute::<usize, extern "system" fn(usize, usize, u32, u32, u32)>(MADE.load(Acquire))(job, record, number, index, count) };
    if let Some(s) = STATE.get() {
        if index == 0 {
            super::object_room::look();
            super::job_room::look();
            s.begins();
        }
        s.jobs.fetch_add(1, Relaxed);
    }
}

/// In place of the call a recording thread locks the ring with to take a job.
extern "system" fn lock_to_take(ring: usize) -> usize {
    let s = STATE.get().expect("there before the engine runs");
    // SAFETY: the function the call was to, with its argument.
    let answer = unsafe { std::mem::transmute::<usize, extern "system" fn(usize) -> usize>(s.lock)(ring) };
    // SAFETY: the engine's ring, locked now.
    TOOK.set(unsafe { s.take(ring) });
    answer
}

/// In place of the engine's call of a job.
extern "system" fn record(what: usize) -> u64 {
    // SAFETY: the function this stands in for, with its argument.
    let engines = || unsafe { std::mem::transmute::<usize, extern "system" fn(usize) -> u64>(RECORD.load(Acquire))(what) };
    // (The render thread has some of its own, which never were in the ring.)
    match (STATE.get(), TOOK.take()) {
        (Some(s), Some(took)) => s.record(took, engines),
        _ => engines(),
    }
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize, hooks: &'static Hooks) -> Result<(), String> {
    const WHAT: &str = "the recording jobs' order";
    let phases = super::known(hooks.render_phases.as_ref(), WHAT)?;
    let ring = &phases.ring;
    let on = std::env::var("DARNER_PC_JOB_ORDER").map_or(true, |v| v.trim() != "0");
    let to = i32::from_le_bytes(ring.take.bytes[1..].try_into().expect("four bytes"));
    let lock = (base + ring.take.rva + 5).wrapping_add_signed(to as isize);
    let mut state = State::new(ring, phases.names, lock, base + ring.threads, on);
    state.split = super::splits::active();
    let _ = STATE.set(state);
    // SAFETY (all of it): by contract; ours take and give what the engine's do.
    unsafe {
        super::before(base, &phases.invoke, record as *const () as usize, &RECORD, WHAT)?;
        super::before(base, &ring.task_init, made as *const () as usize, &MADE, WHAT)?;
        darner_loader::call_site(base + ring.take.rva, &ring.take.bytes, lock_to_take as *const () as usize)
            .map_err(|e| format!("the engine: {WHAT} at +{:#x}: {e}", ring.take.rva))?;
    }
    tracing::info!("the engine: {}", if on { "the longest recording jobs go first" } else { "its recording jobs keep their order" });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(takes: &[u32]) -> Vec<Waits> {
        takes.iter().map(|&takes| Waits { takes, weight: takes, ready: true }).collect()
    }

    /// Eight threads that each take their next job when they are done with one: when the last is done, and when the first dozen of the ring are. Each job:
    /// how long it takes, and from when on it can begin.
    fn frame(jobs: &[(u32, u32)], order: bool) -> (u32, u32) {
        let mut waits: Vec<_> = jobs.iter().copied().enumerate().collect();
        // Until when each is busy, and whether with a job taken ahead of its turn.
        let mut threads = [(0u32, false); 8];
        let mut first = 0;
        while !waits.is_empty() {
            let free = (0..8).min_by_key(|&i| threads[i].0).unwrap();
            let now = threads[free].0;
            threads[free].1 = false;
            let asked: Vec<_> = waits.iter().map(|&(_, (takes, from))| Waits { takes, weight: takes, ready: from <= now }).collect();
            let k = if order && threads.iter().filter(|t| t.1).count() < 4 { choice(&asked, 8) } else { 0 };
            let (place, (takes, from)) = waits.remove(k);
            threads[free] = (now.max(from) + takes, k > 0);
            if place < 12 {
                first = first.max(threads[free].0);
            }
        }
        (threads.iter().map(|t| t.0).max().unwrap(), first)
    }

    #[test]
    fn the_lighting_no_longer_ends_the_frame() {
        // The city as measured (tenths of a millisecond), in the ring's order: the lighting (98) and the water (65), which can begin after 2.7 ms.
        let city = [
            20, 7, 2, 7, 8, 16, 31, 5, 10, 36, 19, 14, 11, 7, 5, 29, 23, 3, 2, 5, 5, 5, 5, 27, 11, 4, 23, 16, 98, 11, 65, 22, 21, 14, 17, 5,
        ];
        let jobs: Vec<_> = city.iter().map(|&t| (t * 100, if t == 65 { 2_700 } else { 0 })).collect();
        let ((before, first_before), (after, first_after)) = (frame(&jobs, false), frame(&jobs, true));
        assert!(before >= 12_000, "{before}");
        assert!(after <= 10_300, "{after}: no longer than its longest job, or hardly");
        assert!(first_after <= first_before + 1_500, "what the card runs first is not much later: {first_after} and {first_before}");
    }

    #[test]
    fn the_longest_goes_first_and_the_rest_keep_their_order() {
        let mut waits = ready(&[1_600, 500, 5_200, 900, 11_000, 1_200, 8_300, 2_700, 3_300]);
        for next in [11_000, 8_300, 5_200, 3_300] {
            let k = choice(&waits, 8);
            assert_eq!(waits.remove(k).takes, next);
        }
        assert_eq!(choice(&waits, 8), 0, "then the engine's own");
        // One that cannot begin yet is not taken for it.
        let mut waits = ready(&[1_600, 9_000, 4_000]);
        waits[1].ready = false;
        assert_eq!(choice(&waits, 8), 2);
    }

    #[test]
    fn nothing_is_moved_without_need() {
        let choice = |takes: &[u32], threads: u32| choice(&ready(takes), threads);
        assert_eq!(choice(&[], 8), 0);
        assert_eq!(choice(&[500], 8), 0);
        assert_eq!(choice(&[0, 0, 0], 8), 0, "nothing is known yet");
        assert_eq!(choice(&[200, 2_900], 8), 0, "short ones, however few there are");
        assert_eq!(choice(&[4_000; 16], 8), 0, "the others are busy for longer still");
        assert_eq!(choice(&[4_000, 4_000], 8), 0, "the oldest of equally long ones");
        assert_eq!(choice(&[100, 4_000, 4_000], 8), 1);
        assert_eq!(choice(&[100, 4_000], 0), 1, "a count of threads that cannot be");
    }

    #[test]
    fn when_a_job_can_begin_is_learnt() {
        assert_eq!(ready_at(0, 100, 150), 0, "it began when it was taken: no reason to think it has to wait");
        assert_eq!(ready_at(0, 100, 4_100), 4_100, "its thread stood for 4 ms");
        assert_eq!(ready_at(4_000, 100, 4_400), 4_100);
        let at = ready_at(4_000, 4_050, 4_100);
        assert!((3_900..4_000).contains(&at), "{at}: taken when it could begin: a little earlier next time");
        assert_eq!(ready_at(4_000, 9_000, 9_010), at);
        for start in [0, 9_000] {
            let mut ready = start;
            for _ in 0..200 {
                ready = ready_at(ready, ready, ready.max(4_000));
            }
            assert!((3_500..=4_000).contains(&ready), "{ready} from {start}: it settles near the moment it can");
        }
    }

    #[test]
    fn the_average_follows_and_one_hitch_does_not_throw_it() {
        assert_eq!((average(0, 5_000), average(8_000, 8_000), average(8_000, 1_000_000)), (5_000, 8_000, 11_000));
        let after = |from: u32, to: u32, n: u32| (0..n).fold(from, |a, _| average(a, to));
        assert!((9_500..=10_000).contains(&after(2_000, 10_000, 40)));
        assert!(after(1, 6_000, 60) > 5_000, "from next to nothing it still grows");
    }

    /// A ring as the engine has it, and jobs that say no more than their kind.
    struct Ring {
        words: Vec<usize>,
        jobs: Vec<Box<[u32; 4]>>,
        state: State,
    }

    impl Ring {
        fn new(read: u32, on: bool) -> Ring {
            let phases = super::super::places().unwrap().render_phases.as_ref().unwrap();
            let threads = Box::leak(Box::new(8u32));
            let state = State::new(&phases.ring, phases.names, 0, std::ptr::from_ref(threads) as usize, on);
            let mut ring = Ring { words: vec![0; phases.ring.len + 8], jobs: Vec::new(), state };
            ring.set(phases.ring.read_at, read);
            ring
        }

        fn lock(&self) -> usize {
            self.words.as_ptr() as usize + self.state.ring.slots_before
        }

        fn at(&self, offset: usize) -> u32 {
            // SAFETY: words of ours.
            unsafe { ((self.lock() + offset) as *const u32).read() }
        }

        fn set(&mut self, offset: usize, value: u32) {
            let at = (self.words.as_mut_ptr() as usize + self.state.ring.slots_before + offset) as *mut u32;
            // SAFETY: as above.
            unsafe { at.write(value) };
        }

        /// As the render thread queues them; `None`: a thread that takes it is to sleep.
        fn queue(&mut self, kinds: &[Option<u32>]) {
            let r = self.state.ring;
            for kind in kinds {
                let (read, count) = (self.at(r.read_at) as usize, self.at(r.count_at));
                self.words[(read + 1 + count as usize) % r.len] = kind.map_or(0, |kind| {
                    let mut job = Box::new([0u32; 4]);
                    job[r.task_id / 4] = kind;
                    let at = job.as_ptr() as usize;
                    self.jobs.push(job);
                    at
                });
                self.set(r.count_at, count + 1);
            }
        }

        /// What a thread of the engine's does once it has the lock: the kind of job it has then, and what we think it has.
        fn take(&mut self) -> (Option<u32>, Option<Took>) {
            let r = self.state.ring;
            // SAFETY: a ring of ours.
            let took = unsafe { self.state.take(self.lock()) };
            let read = (self.at(r.read_at) + 1) % r.len as u32;
            self.set(r.read_at, read);
            self.set(r.count_at, self.at(r.count_at) - 1);
            let job = self.words[read as usize];
            // SAFETY: a job of ours.
            ((job != 0).then(|| unsafe { ((job + r.task_id) as *const u32).read() }), took)
        }

        fn takes(&self, kinds: &[(usize, u32)]) {
            kinds.iter().for_each(|&(kind, us)| self.state.kinds[kind].takes.store(us, Relaxed));
        }
    }

    #[test]
    fn threads_get_the_longest_across_the_rings_end_and_never_one_of_the_next_frame() {
        for read in [0, 60, 124, 127] {
            let mut ring = Ring::new(read, true);
            ring.takes(&[(1, 10_000), (11, 7_000), (90, 400), (68, 700), (4, 3_100)]);
            ring.queue(&[Some(90), Some(68), Some(68), Some(11), Some(90), Some(1), Some(4), None, None, Some(1)]);
            let kinds: Vec<_> = (0..10).map(|_| ring.take()).collect();
            let took = |kind: usize, ahead| (Some(kind as u32), Some(Took { kind, ahead }));
            assert_eq!(
                kinds,
                [took(1, true), took(11, true), took(4, true), took(90, false), took(68, false), took(68, false), took(90, false), (None, None), (None, None), took(1, false)],
                "from {read}"
            );
            assert_eq!(ring.state.ahead.load(Relaxed), 3);
        }
        // Switched off, nothing moves.
        let mut ring = Ring::new(3, false);
        ring.takes(&[(1, 10_000)]);
        ring.queue(&[Some(90), Some(1)]);
        assert_eq!([ring.take().0, ring.take().0], [Some(90), Some(1)]);
    }

    #[test]
    fn half_of_the_threads_keep_the_order() {
        let mut ring = Ring::new(9, true);
        ring.takes(&[(1, 9_000), (2, 8_000), (3, 7_000), (4, 6_000), (5, 5_000), (90, 10)]);
        ring.queue(&[Some(90), Some(90), Some(5), Some(4), Some(3), Some(2), Some(1)]);
        let took: Vec<_> = (0..4).map(|_| ring.take().1.unwrap()).collect();
        assert_eq!(took.iter().map(|t| t.kind).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!(ring.take().1, Some(Took { kind: 90, ahead: false }), "four of eight are ahead");
        ring.state.record(took[2], || ());
        assert_eq!(ring.take().1, Some(Took { kind: 5, ahead: true }));
        assert_eq!(ring.take().1, Some(Took { kind: 90, ahead: false }));
    }

    #[test]
    fn five_go_ahead_while_phases_are_split() {
        let mut ring = Ring::new(9, true);
        ring.state.split = true;
        ring.takes(&[(1, 9_000), (2, 8_000), (3, 7_000), (4, 6_000), (5, 5_000), (6, 4_000), (90, 10)]);
        ring.queue(&[Some(90), Some(90), Some(6), Some(5), Some(4), Some(3), Some(2), Some(1)]);
        let took: Vec<_> = (0..5).map(|_| ring.take().1.unwrap()).collect();
        assert_eq!(took.iter().map(|t| t.kind).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
        assert_eq!(ring.take().1, Some(Took { kind: 90, ahead: false }), "five of eight are ahead");
        // One of them is done.
        ring.state.record(took[2], || ());
        assert_eq!(ring.take().1, Some(Took { kind: 6, ahead: true }));
        assert_eq!(ring.take().1, Some(Took { kind: 90, ahead: false }));
    }

    #[test]
    fn whoever_records_a_job_goes_before_others_until_it_is_done() {
        // SAFETY: the thread's own.
        let rank = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let ring = Ring::new(0, true);
        ring.takes(&[(1, LONG), (2, LONG - 1)]);
        let own = rank();
        for (kind, raised) in [(1, above_the_rest()), (2, THREAD_PRIORITY_HIGHEST)] {
            assert_eq!(ring.state.record(Took { kind, ahead: false }, rank), raised.0);
            assert_eq!(rank(), own);
        }
        // While phases are split the tiers are others: long ones a step up, short ones not at all.
        let mut split = Ring::new(0, true);
        split.state.split = true;
        split.takes(&[(1, LONG), (2, SPLIT_LONG - 1)]);
        for (kind, raised) in [(1, THREAD_PRIORITY_HIGHEST.0), (2, own)] {
            assert_eq!(split.state.record(Took { kind, ahead: false }, rank), raised);
            assert_eq!(rank(), own);
        }
        let off = Ring::new(0, false);
        off.takes(&[(1, LONG)]);
        assert_eq!(off.state.record(Took { kind: 1, ahead: false }, rank), own);
    }

    #[test]
    fn the_log_says_what_ended_the_frames() {
        let ring = Ring::new(0, true);
        let s = &ring.state;
        assert_eq!(s.line(), None);
        for _ in 0..4 {
            s.begins();
            s.jobs.store(2, Relaxed);
            s.record(Took { kind: 200, ahead: false }, || ());
            s.record(Took { kind: 1, ahead: false }, || std::thread::sleep(std::time::Duration::from_millis(3)));
        }
        s.begins();
        let line = s.line().unwrap();
        assert!(line.starts_with("recording: 4 frames of 2 jobs; all done "), "{line}");
        assert!(line.contains("last done: lighting 100 %; the longest: lighting "), "{line}");
        assert_eq!(s.line(), None);
    }

    #[test]
    fn split_consumers_are_not_hoisted_ahead_of_producers() {
        use super::super::splits::{KIND_LIGHT_A1, KIND_LIGHT_A2, KIND_LIGHT_B, KIND_LIGHT_C, KIND_P11_A, KIND_P11_B};
        let kinds = [90, KIND_LIGHT_B, KIND_LIGHT_C, KIND_LIGHT_A2, KIND_LIGHT_A1, KIND_P11_B, KIND_P11_A];
        let mut waits = ready(&[200, 9_000, 8_000, 6_000, 4_500, 7_000, 4_800]);
        apply_split_dependencies(&kinds, &mut waits, true, false, false, false);
        assert!(!waits[1].ready, "Part B must wait while Part A2 is queued");
        assert!(!waits[2].ready, "Part C must wait while A1/A2 are queued");
        assert!(waits[3].ready && waits[4].ready, "A2 and A1 are immediately ready");
        assert!(!waits[5].ready, "P11-B must wait while P11-A is queued");
        assert!(waits[6].ready, "P11-A is immediately ready");
        assert_eq!(kinds[choice_from(&waits, 8, SPLIT_LONG)], KIND_LIGHT_A2, "heaviest ready producer A2 goes first");

        // While A2 is in-flight (`past_46_ready = false`), B MUST NOT prematurely hoist and sleep on condvar!
        let kinds_inflight = [90, 69, KIND_LIGHT_B, KIND_LIGHT_C];
        let mut waits_inflight = ready(&[200, 4_000, 9_000, 8_000]);
        apply_split_dependencies(&kinds_inflight, &mut waits_inflight, true, false, false, false);
        assert!(!waits_inflight[2].ready, "Part B must NOT hoist while A2 is still in-flight before 0x47");
        assert!(!waits_inflight[3].ready, "Part C must NOT hoist while A1/A2 are still in-flight");
        assert_eq!(kinds_inflight[choice_from(&waits_inflight, 5, SPLIT_LONG)], 69, "batch lod hoists instead of stalling a worker on B");

        // Once A2 has passed 0x46 (`past_46_ready = true`), B unlocks, while C still waits for A1 (`a1_done = false`).
        let kinds2 = [90, KIND_LIGHT_B, KIND_LIGHT_C, KIND_LIGHT_A1];
        let mut waits2 = ready(&[200, 9_000, 8_000, 4_500]);
        apply_split_dependencies(&kinds2, &mut waits2, true, true, true, false);
        assert!(waits2[1].ready, "Part B unlocks once A2 passed 0x46");
        assert!(!waits2[2].ready, "Part C still waits for A1");

        // Once A1 is popped and finished (`a1_done = true`) and `past_46_ready = true`, C unlocks immediately.
        let kinds3 = [90, KIND_LIGHT_C];
        let mut waits3 = [Waits { takes: 200, weight: 200, ready: true }, Waits { takes: 2_600, weight: 2_600, ready: false }];
        apply_split_dependencies(&kinds3, &mut waits3, true, true, true, true);
        assert!(waits3[1].ready && waits3[1].weight >= SPLIT_LONG, "Part C hoists once A1+A2 milestones complete");

        // Once all split legs are gone, ready tail phases (`post effects` #15, `job 14` #14, `cascade shadows 2` #25) hoist off the FIFO tail.
        let kinds4 = [90, 91, 15];
        let mut waits4 = ready(&[200, 200, 1_500]);
        apply_split_dependencies(&kinds4, &mut waits4, true, true, true, true);
        assert!(waits4[2].weight >= SPLIT_LONG);
        assert_eq!(kinds4[choice_from(&waits4, 5, SPLIT_LONG)], 15);

        let kinds5 = [90, 91, 14, 25];
        let mut waits5 = ready(&[200, 200, 1_900, 2_900]);
        apply_split_dependencies(&kinds5, &mut waits5, true, true, true, true);
        assert!(waits5[2].weight >= SPLIT_LONG && waits5[3].weight >= SPLIT_LONG);
        assert_eq!(kinds5[choice_from(&waits5, 7, SPLIT_LONG)], 25, "cascade shadows 2 hoists first in LPT tail order");
    }

    #[test]
    fn added_workers_keep_fifo_so_native_workers_take_hoisted_heavy_jobs() {
        let mut ring = Ring::new(0, true);
        ring.state.split = true;
        ring.takes(&[(90, 200), (1, 12_000)]);
        ring.queue(&[Some(90), Some(1)]);
        // Added worker (native = false) pops FIFO head (90) rather than hoisting (1).
        let took_added = unsafe { ring.state.take_for(ring.lock(), false) };
        assert_eq!(took_added, Some(Took { kind: 90, ahead: false }));
        // Advance ring as the engine does after popping slot 0.
        let r = ring.state.ring;
        ring.set(r.read_at, (ring.at(r.read_at) + 1) % r.len as u32);
        ring.set(r.count_at, ring.at(r.count_at) - 1);
        ring.queue(&[Some(90), Some(11)]);
        ring.takes(&[(11, 10_000)]);
        // Native worker (native = true) hoists the heaviest waiting job (1).
        let took_native = unsafe { ring.state.take_for(ring.lock(), true) };
        assert_eq!(took_native.map(|t| t.kind), Some(1));
    }

    #[test]
    fn tiered_priority_avoids_time_critical_storm() {
        use super::super::splits::{KIND_LIGHT_A2, KIND_LIGHT_C, KIND_P11_A};
        assert_eq!(priority_for(1, SPLIT_LONG), Some(THREAD_PRIORITY_HIGHEST));
        assert_eq!(priority_for(KIND_LIGHT_A2, SPLIT_LONG), Some(THREAD_PRIORITY_HIGHEST));
        assert_eq!(priority_for(KIND_LIGHT_C, SPLIT_LONG), Some(THREAD_PRIORITY_HIGHEST));
        assert_eq!(priority_for(KIND_P11_A, SPLIT_LONG), Some(THREAD_PRIORITY_HIGHEST));
        assert_eq!(priority_for(69, SPLIT_LONG), Some(THREAD_PRIORITY_HIGHEST));
        assert_eq!(priority_for(78, SPLIT_LONG), Some(THREAD_PRIORITY_HIGHEST));
        assert_eq!(priority_for(14, SPLIT_LONG), Some(THREAD_PRIORITY_ABOVE_NORMAL));
        assert_eq!(priority_for(1, SPLIT_LONG - 1), None);
        assert_ne!(priority_for(1, SPLIT_LONG), Some(THREAD_PRIORITY_TIME_CRITICAL));
    }

    #[test]
    fn split_producers_hoist_by_critical_path_chain_weight() {
        use super::super::splits::{KIND_LIGHT_A1, KIND_LIGHT_A2, KIND_LIGHT_B, KIND_LIGHT_C, KIND_P11_A, KIND_P11_B};
        // A2 alone (2.1 ms) is below SPLIT_LONG (3.0 ms), but unblocks B (2.7 ms) and C (3.4 ms) -> 5.5 ms chain weight,
        // so it must hoist ahead of a standalone 4.8 ms batch-lod job on 5 workers!
        let kinds = [90, 69, KIND_LIGHT_A2, KIND_LIGHT_B, KIND_LIGHT_C];
        let mut waits = ready(&[200, 4_800, 2_100, 2_700, 3_400]);
        apply_split_dependencies(&kinds, &mut waits, true, false, false, false);
        assert_eq!(waits[2].weight, 5_500);
        assert_eq!(kinds[choice_from(&waits, 5, SPLIT_LONG)], KIND_LIGHT_A2);

        // A1 (3.8 ms) + C (3.4 ms) = 7.2 ms beats A2 (5.5 ms) and P11A (4.0 + 2.3 = 6.3 ms) beats standalone 5.5 ms.
        let kinds2 = [90, 69, KIND_LIGHT_A1, KIND_LIGHT_A2, KIND_LIGHT_B, KIND_LIGHT_C, KIND_P11_A, KIND_P11_B];
        let mut waits2 = ready(&[200, 5_500, 3_800, 2_100, 2_700, 3_400, 4_000, 2_300]);
        apply_split_dependencies(&kinds2, &mut waits2, true, false, false, false);
        assert_eq!(waits2[2].weight, 7_200);
        assert_eq!(waits2[6].weight, 6_300);
        assert_eq!(kinds2[choice_from(&waits2, 5, SPLIT_LONG)], KIND_LIGHT_A1);
    }

    #[test]
    fn max_ahead_for_preserves_fifo_workers() {
        assert_eq!(max_ahead_for(0), 0);
        assert_eq!(max_ahead_for(1), 0);
        assert_eq!(max_ahead_for(2), 1);
        assert_eq!(max_ahead_for(5), 3);
        assert_eq!(max_ahead_for(6), 3);
        assert_eq!(max_ahead_for(7), 5);
        assert_eq!(max_ahead_for(8), 5);
    }

    #[test]
    fn ready_split_consumers_hoist_immediately_below_long() {
        use super::super::splits::KIND_P11_B;
        let kinds = [90, 91, 92, KIND_P11_B];
        // P11-B takes 2.5 ms (below LONG, 3.0 ms) and had a stale late ready time, but P11-A already finished (`p11_ready=true`).
        let mut waits = [
            Waits { takes: 200, weight: 200, ready: true },
            Waits { takes: 200, weight: 200, ready: true },
            Waits { takes: 200, weight: 200, ready: true },
            Waits { takes: 2_500, weight: 2_500, ready: false },
        ];
        apply_split_dependencies(&kinds, &mut waits, true, true, true, true);
        assert!(waits[3].ready, "P11-B must unlock immediately once P11-A finishes");
        assert!(waits[3].weight >= SPLIT_LONG, "ready split consumer must qualify for hoisting");
        assert_eq!(kinds[choice_from(&waits, 6, SPLIT_LONG)], KIND_P11_B);
    }

    #[test]
    fn critical_priorities_include_batch_lod_and_split_legs() {
        use super::super::splits::{KIND_LIGHT_C, KIND_P11_A};
        assert_eq!(priority_for(69, SPLIT_LONG), Some(THREAD_PRIORITY_HIGHEST));
        assert_eq!(priority_for(KIND_P11_A, SPLIT_LONG), Some(THREAD_PRIORITY_HIGHEST));
        assert_eq!(priority_for(KIND_LIGHT_C, SPLIT_LONG), Some(THREAD_PRIORITY_HIGHEST));
        assert_eq!(priority_for(69, SPLIT_LONG - 1), None);
    }
}
