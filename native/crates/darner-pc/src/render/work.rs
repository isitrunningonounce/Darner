//! How much of a frame the card works on the graphics queue, for whoever shows what limits the frames (F2, F9, the menu).
//!
//! The driver says how busy the card was in the last moments. A pause in those moments (a picture is taken, something is loaded) makes that far too
//! little: 33 % was said between frames of 25 ms with 24 ms of work in each. So while somebody asks, each of our lists takes the card's time where it
//! begins and where it ends, and the work of a frame is held against how long frames usually take ([`super::frames::usual`]): one long pause changes
//! neither. While nobody asks, no list has a clock. ([`super::clock`] tells the kinds of work apart, and is for looking into it.)
//!
//! The log asks too, with each of its regular lines, for the three seconds behind it ([`line`]): with a limit of the frame rate, a card that needs longer
//! and longer for a frame shows in nothing else until it is over the limit. And it says how long the queue stood between two lists, and what for: a card
//! that is not busy while the game waits for it was given its work late, or waits for something itself.
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::*};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

use super::recorder::{MoveSync, Open};
use crate::d3d::err;

/// Lists that have a clock, by their number.
const LISTS: usize = 2048;
/// So long after the last question there still is one (it comes about twice a second).
const ASKED: Duration = Duration::from_secs(3);
/// An answer is about so many frames at least: the lists of the last ones are not through yet when they are counted.
const FRAMES: u32 = 30;

/// Where a list is with its clock.
const NONE: u8 = 0;
const BEGUN: u8 = 1;
const ENDED: u8 = 2;

/// What a queue has to wait for before a list: a word of the engine's, memory (or what the processor wrote there), rows of an older list.
pub(super) const WORD: u8 = 1;
pub(super) const MEMORY: u8 = 2;
pub(super) const ROWS: u8 = 4;
/// The list was not there yet.
const LATE: usize = 8;

struct Work {
    queue: ID3D12CommandQueue,
    heap: ID3D12QueryHeap,
    answers: ID3D12Resource,
    /// The answers, for the processor.
    seen: usize,
    lists: [AtomicU8; LISTS],
    /// When a list was handed to its queue, by the processor's clock, and behind what.
    given: [(AtomicU64, AtomicU8); LISTS],
    sums: Mutex<Sums>,
}

// SAFETY: D3D12 objects are free-threaded; a list's places are its own.
unsafe impl Send for Work {}
// SAFETY: as above.
unsafe impl Sync for Work {}

/// Of the frames since the last answer.
#[derive(Default)]
struct Sums {
    /// Ticks of a millisecond.
    rate: f64,
    frames: u32,
    busy: u64,
    /// Until when the card is known to have worked (nought: no list was through yet).
    last: u64,
    answer: Option<f32>,
    /// For the log: frames, and the ticks of work in them, since its last line.
    told: (u32, u64),
    /// For the log too: how long the queue stood, by what for ([`WORD`] and so on together, or [`LATE`]), in all and the longest at once.
    stood: [(u64, u64); LATE + 1],
    /// The processor's ticks of a millisecond, and a moment by the card's clock and by that one.
    own_rate: f64,
    both: [u64; 2],
}

impl Sums {
    /// The card worked from one tick to the other. (Lists of a queue follow each other, and may overlap.)
    fn worked(&mut self, from: u64, to: u64) {
        let more = to.saturating_sub(from.max(self.last));
        self.busy += more;
        self.told.1 += more;
        self.last = self.last.max(to);
    }

    /// The queue began a list at `from`, which it had been given at `given` (by the processor's clock) behind `behind`: how long it stood before that.
    /// (Asked before [`Self::worked`] is told of the list.)
    fn stood(&mut self, from: u64, given: u64, behind: u8) {
        if self.last == 0 || from <= self.last || self.own_rate <= 0.0 {
            return;
        }
        // (Only differences become fractions: the clocks' own numbers have more digits than those keep.)
        let since = |a: u64, b: u64| a.wrapping_sub(b) as i64 as f64;
        let pause = from - self.last;
        let late = (since(self.both[0], self.last) + since(given, self.both[1]) / self.own_rate * self.rate).clamp(0.0, pause as f64) as u64;
        for (what, long) in [(LATE, late.min(pause)), (usize::from(behind & 7), pause - late.min(pause))] {
            let (all, longest) = &mut self.stood[what];
            *all += long;
            *longest = (*longest).max(long);
        }
    }

    /// How long the queue stood for a frame since the last time this was asked, with the longest at once behind it, in milliseconds.
    fn why(&mut self, frames: u32) -> String {
        let ms = |ticks: u64| ticks as f64 / self.rate;
        let stood = std::mem::take(&mut self.stood);
        let kind = |what: usize| match what {
            0 => "with a list there and nothing of ours to wait for".to_owned(),
            LATE => "with no list there".to_owned(),
            _ => {
                let names = [(WORD, "a word of the engine's"), (MEMORY, "memory"), (ROWS, "older rows")];
                format!("behind {}", names.iter().filter(|(bit, _)| what & usize::from(*bit) != 0).map(|n| n.1).collect::<Vec<_>>().join(" and "))
            }
        };
        let each: Vec<String> = stood
            .iter()
            .enumerate()
            .filter(|(_, (_, longest))| ms(*longest) >= 0.05)
            .map(|(what, (all, longest))| format!("{:.1} ms ({:.1} at once) {}", ms(*all) / f64::from(frames), ms(*longest), kind(what)))
            .collect();
        if each.is_empty() { String::new() } else { format!("; between lists it stood {}", each.join(", ")) }
    }

    /// A frame is over.
    fn frame(&mut self) {
        self.frames += u32::from(self.last > 0);
        self.told.0 += u32::from(self.last > 0);
    }

    /// The milliseconds the card worked for a frame since the last time this was asked, and of how many frames that is.
    fn told(&mut self) -> Option<(f64, u32)> {
        let (frames, busy) = std::mem::take(&mut self.told);
        (frames >= FRAMES && self.rate > 0.0).then(|| (busy as f64 / self.rate / f64::from(frames), frames))
    }

    /// How much of a frame the card works, in percent, if one usually takes `usual`.
    fn share(&mut self, usual: Duration) -> Option<f32> {
        if self.frames >= FRAMES && self.rate > 0.0 && !usual.is_zero() {
            let each = self.busy as f64 / self.rate / f64::from(self.frames);
            self.answer = Some((each / (usual.as_secs_f64() * 1000.0) * 100.0).min(100.0) as f32);
            (self.frames, self.busy) = (0, 0);
        }
        self.answer
    }

    fn forget(&mut self) {
        *self = Sums { rate: self.rate, told: self.told, stood: self.stood, own_rate: self.own_rate, both: self.both, ..Sums::default() };
    }
}

impl Work {
    fn new(device: &ID3D12Device) -> Result<Work, String> {
        let count = (2 * LISTS) as u32;
        let of = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: count, NodeMask: 0 };
        let there = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let desc = super::space::buffer_desc(u64::from(count) * 8, D3D12_RESOURCE_FLAG_NONE);
        // SAFETY: plain creations; the descriptions live for the calls. The buffer stays mapped as long as it lives.
        unsafe {
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).map_err(err("a queue to ask"))?;
            let rate = queue.GetTimestampFrequency().map_err(err("the card's clock"))? as f64 / 1000.0;
            let (mut heap, mut answers): (Option<ID3D12QueryHeap>, Option<ID3D12Resource>) = (None, None);
            device.CreateQueryHeap(&of, &mut heap).map_err(err("timestamps"))?;
            device
                .CreateCommittedResource(&there, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut answers)
                .map_err(err("room for timestamps"))?;
            let (heap, answers) = (heap.ok_or("no timestamps")?, answers.ok_or("no room for timestamps")?);
            let mut seen = std::ptr::null_mut();
            answers.Map(0, None, Some(&mut seen)).map_err(err("timestamps for the processor"))?;
            // (This never fails on any Windows there is.)
            let mut own = 0;
            QueryPerformanceFrequency(&mut own);
            let sums = Sums { rate, own_rate: own as f64 / 1000.0, ..Sums::default() };
            let work = Work { queue, heap, answers, seen: seen as usize, lists: [const { AtomicU8::new(NONE) }; LISTS],
                given: [const { (AtomicU64::new(0), AtomicU8::new(0)) }; LISTS],
                sums: Mutex::new(sums),
            };
            work.compares();
            Ok(work)
        }
    }

    fn sums(&self) -> MutexGuard<'_, Sums> {
        self.sums.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Both clocks' moment, looked at again now and then: they do not run quite alike.
    fn compares(&self) {
        let [mut card, mut own] = [0; 2];
        // SAFETY: a plain question.
        if unsafe { self.queue.GetClockCalibration(&mut card, &mut own) }.is_ok() {
            self.sums().both = [card, own];
        }
    }

    /// These go to the queue now, the first of them behind `behind`.
    fn given(&self, numbers: impl Iterator<Item = usize>, behind: u8) {
        let mut now = 0;
        // SAFETY: a plain question.
        unsafe { QueryPerformanceCounter(&mut now) };
        for (n, (when, what)) in numbers.filter_map(|number| self.given.get(number)).enumerate() {
            when.store(now as u64, Relaxed);
            what.store(if n == 0 { behind } else { 0 }, Relaxed);
        }
    }

    fn begins(&self, open: &Open, asked: bool) {
        let Some(list) = self.lists.get(open.number) else { return };
        list.store(if asked { BEGUN } else { NONE }, Relaxed);
        if asked {
            // SAFETY: a list that is open; a place of its own in the heap.
            unsafe { open.list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * open.number as u32) };
        }
    }

    fn ends(&self, open: &Open) {
        let Some(list) = self.lists.get(open.number).filter(|list| list.load(Relaxed) == BEGUN) else { return };
        let first = 2 * open.number as u32;
        // SAFETY: as above; the answers have a place for each.
        unsafe {
            open.list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, first + 1);
            open.list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, first, 2, &self.answers, u64::from(first) * 8);
        }
        list.store(ENDED, Release);
    }

    fn landed(&self, number: usize) {
        if self.lists.get(number).is_some_and(|list| list.swap(NONE, AcqRel) == ENDED) {
            // SAFETY: the answers of this list, which the card has written: the list is through, and is not used again before this call is.
            let [from, to] = unsafe { ((self.seen + 16 * number) as *const [u64; 2]).read_volatile() };
            let (when, what) = &self.given[number];
            let mut sums = self.sums();
            sums.stood(from, when.load(Relaxed), what.load(Relaxed));
            sums.worked(from, to);
        }
    }
}

static WORK: OnceLock<Option<Work>> = OnceLock::new();
/// Milliseconds of [`time`] until which there is a question.
static UNTIL: AtomicU64 = AtomicU64::new(0);

fn time() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn asked() -> bool {
    let until = UNTIL.load(Relaxed);
    until > 0 && time() < until
}

fn there() -> Option<&'static Work> {
    WORK.get()?.as_ref()
}

/// A list was opened.
#[inline]
pub(super) fn begins(open: &Open) {
    if let Some(work) = there() {
        work.begins(open, asked());
    }
}

/// It is closed next.
#[inline]
pub(super) fn ends(open: &Open) {
    if let Some(work) = there() {
        work.ends(open);
    }
}

/// The graphics queue is given these lists now, behind `behind` ([`WORD`] and so on).
#[inline]
pub(super) fn given(numbers: impl Iterator<Item = usize>, behind: u8) {
    if let Some(work) = there().filter(|_| asked()) {
        work.given(numbers, behind);
    }
}

/// The card is through with list `number` of the graphics queue (0) or another.
#[inline]
pub(super) fn landed(queue: usize, number: usize) {
    if let Some(work) = there().filter(|_| queue == 0) {
        work.landed(number);
    }
}

pub(super) fn frame() {
    if let Some(work) = there() {
        let mut sums = work.sums();
        if asked() { sums.frame() } else { sums.forget() }
    }
}

fn ask() -> Option<&'static Work> {
    let device = &super::card::get()?.device;
    UNTIL.store(time() + ASKED.as_millis() as u64, Relaxed);
    WORK.get_or_init(|| Work::new(device).inspect_err(|why| tracing::warn!("PC renderer: the card's work is not timed: {why}")).ok()).as_ref()
}

/// How much of a frame the card works, in percent. Nothing in the first second somebody asks.
pub(super) fn share() -> Option<f32> {
    ask()?.sums().share(super::frames::usual())
}

/// For the log's regular lines.
pub(super) fn line() -> Option<String> {
    let work = ask()?;
    let said = {
        let mut sums = work.sums();
        sums.told().map(|(each, frames)| format!("the card worked {each:.1} ms for a frame on the graphics queue ({frames} frames looked at){}", sums.why(frames)))
    };
    work.compares();
    said
}

/// How busy the card is, by the driver's word and by our own: a pause makes the driver's too little, and what is not in our lists (generated pictures,
/// other programs) ours.
pub(super) fn busier(driver: Option<f32>, own: Option<f32>) -> Option<f32> {
    driver.into_iter().chain(own).reduce(f32::max)
}

#[cfg(test)]
mod tests {
    use super::super::testgpu::{Gpu, committed};
    use super::*;
    use windows::core::Interface;

    /// Frames of 25 ms with 24 ms of work in each, and a pause of 700 ms: the driver's count said 33 % there.
    #[test]
    fn a_pause_does_not_make_the_card_idle() {
        let mut sums = Sums { rate: 1000.0, ..Sums::default() };
        let usual = Duration::from_micros(25_200);
        let mut now = 1_000_000;
        for frame in 0..FRAMES {
            assert_eq!(sums.share(usual), None);
            // (Two lists, the second begun before the first is over.)
            sums.worked(now, now + 14_000);
            sums.worked(now + 12_000, now + 24_000);
            sums.frame();
            now += if frame == 12 { 700_000 } else { 25_200 };
        }
        let own = sums.share(usual);
        assert!(own.is_some_and(|own| (95.0..96.0).contains(&own)), "{own:?}");
        assert_eq!(busier(Some(33.0), own), own);
        // Until there are enough frames again it stays; a card with little to do says so.
        assert_eq!(sums.share(usual), own);
        for _ in 0..FRAMES {
            sums.worked(now, now + 6_300);
            sums.frame();
            now += 25_200;
        }
        assert_eq!(sums.share(usual).map(f32::round), Some(25.0));
        assert_eq!((busier(Some(98.0), Some(25.0)), busier(None, Some(25.0)), busier(Some(40.0), None), busier(None, None)), (Some(98.0), Some(25.0), Some(40.0), None));
        sums.forget();
        assert_eq!((sums.share(usual), sums.rate), (None, 1000.0));
        // The log has its own sums, which stay when nobody else asks any more.
        let told = sums.told().unwrap();
        assert_eq!((told.0.round(), told.1), (15.0, 2 * FRAMES));
        assert_eq!(sums.told(), None);
    }

    /// On the card: a pause because nobody gave the queue anything, and one behind a wait.
    #[test]
    fn a_pause_of_the_card_has_its_reason() {
        let Some(gpu) = Gpu::get() else { return };
        let work = Work::new(&gpu.device).expect("timestamps");
        let pause = Duration::from_millis(40);
        // SAFETY: plain creations and calls; everything lives until the card is through, which is waited for.
        unsafe {
            let queue: ID3D12CommandQueue = gpu.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let [gate, done]: [ID3D12Fence; 2] = [(); 2].map(|()| gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap());
            let mut kept = Vec::new();
            let mut lists = Vec::new();
            for number in 0..3 {
                let allocator: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
                let list: ID3D12GraphicsCommandList7 = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
                let open = Open { list, number, name: 0, marks: Vec::new(), crumbs: Vec::new(), sync: MoveSync::default() };
                work.begins(&open, true);
                work.ends(&open);
                open.list.Close().unwrap();
                lists.push(Some(open.list.cast::<ID3D12CommandList>().unwrap()));
                kept.push((allocator, open));
            }
            let through = |n: u64| {
                queue.Signal(&done, n).unwrap();
                let since = Instant::now();
                while done.GetCompletedValue() < n && since.elapsed() < Duration::from_secs(5) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert!(done.GetCompletedValue() >= n);
            };
            let goes = |number: usize, behind| {
                work.given([number].into_iter(), behind);
                queue.ExecuteCommandLists(&lists[number..=number]);
            };
            goes(0, 0);
            through(1);
            std::thread::sleep(pause);
            goes(1, 0);
            queue.Wait(&gate, 1).unwrap();
            goes(2, MEMORY);
            std::thread::sleep(pause);
            gate.Signal(1).unwrap();
            through(2);
            (0..3).for_each(|number| work.landed(number));
        }
        let sums = work.sums();
        let longest = |what: usize| sums.stood[what].1 as f64 / sums.rate;
        let least = pause.as_secs_f64() * 1000.0 * 0.9;
        assert!(longest(LATE) >= least && longest(usize::from(MEMORY)) >= least, "{} {}", longest(LATE), longest(usize::from(MEMORY)));
        assert!(longest(0) < least / 2.0, "{}", longest(0));
        drop(sums);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    #[test]
    fn why_the_queue_stood_is_told() {
        // (As far as such a clock may be: too many digits for a fraction.)
        const FAR: u64 = (1 << 60) + 1;
        // The card's clock has 1000 ticks of a millisecond, the processor's 10000; it was 500 past `FAR` there when it was 70000 here.
        let mut sums = Sums { rate: 1000.0, own_rate: 10_000.0, both: [FAR + 500, 70_000], ..Sums::default() };
        let own = |card: u64| 70_000 + (card - 500) * 10;
        // (Before the first list nothing is known.)
        sums.stood(FAR + 1_000, own(900), 0);
        sums.worked(FAR + 1_000, FAR + 5_000);
        assert_eq!(sums.why(1), "");
        // Given while the queue worked on another, and begun 3 ms after that: it waited for memory.
        sums.stood(FAR + 8_000, own(4_000), MEMORY);
        sums.worked(FAR + 8_000, FAR + 9_000);
        // Given 2 ms after the queue had nothing left, and begun 1 ms later.
        sums.stood(FAR + 12_000, own(11_000), 0);
        sums.worked(FAR + 12_000, FAR + 13_000);
        // One begins before the last is over: no pause.
        sums.stood(FAR + 12_500, own(11_000), WORD);
        sums.worked(FAR + 12_500, FAR + 14_000);
        sums.stood(FAR + 24_000, own(13_000), WORD | MEMORY);
        let said = sums.why(2);
        assert_eq!(
            said,
            "; between lists it stood 0.5 ms (1.0 at once) with a list there and nothing of ours to wait for, 1.5 ms (3.0 at once) behind memory, \
             5.0 ms (10.0 at once) behind a word of the engine's and memory, 1.0 ms (2.0 at once) with no list there"
        );
        assert_eq!(sums.why(2), "");
    }

    #[test]
    fn a_list_is_timed_from_its_beginning_to_its_end() {
        let Some(gpu) = Gpu::get() else { return };
        let work = Work::new(&gpu.device).expect("timestamps");
        let bytes = 32 << 20;
        let [from, to] = [(); 2].map(|()| committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes, D3D12_RESOURCE_FLAG_NONE));
        let run = |number, asked| {
            gpu.run(|list| {
                let open = Open { list: list.cast().unwrap(), number, name: 0, marks: Vec::new(), crumbs: Vec::new(), sync: MoveSync::default() };
                work.begins(&open, asked);
                // SAFETY: buffers of this size; nobody else uses them.
                unsafe { open.list.CopyBufferRegion(&to, 0, &from, 0, bytes) };
                work.ends(&open);
            });
            work.landed(number);
            work.sums().busy
        };
        assert_eq!((run(5, false), run(LISTS, true)), (0, 0));
        let one = run(5, true);
        assert!(one > 0 && run(9, true) > one);
        // (It lands once.)
        let before = work.sums().busy;
        work.landed(9);
        assert_eq!(work.sums().busy, before);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
}
