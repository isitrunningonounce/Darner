//! A line in the log when the queue that puts memory behind the card's addresses ([`super::mapper`]) stands still.
//!
//! Now and then Windows holds up all it has to do with the card's memory, for a tenth of a second and more. Lists that want what was mapped wait for
//! that, the card has nothing to do, and the player sees the picture stop. Nothing else in the log says so. So a thread that runs anyway looks at how far
//! the queue is ([`rest`]), and says for how long it stood, what came just before, and what it cost. Nobody waits for anything here: the others leave
//! numbers behind ([`sent`], [`asked`], [`picture`]).
use std::sync::{Mutex, OnceLock, PoisonError};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Fence;

use super::card;

/// A mapping that takes longer is worth a word.
const LONG: u64 = 15_000;
/// And one that takes so long is worth it at once: a card that is lost leaves nothing behind afterwards.
const LOST: u64 = 500_000;
/// What was asked for in this time before is told, too.
const BEFORE: u64 = 50_000;
/// How often is looked.
const LOOK: Duration = Duration::from_millis(5);
/// How long is waited for the picture it fell in.
const PICTURE: u64 = 1_000_000;
/// So many lines in a [`MINUTE`].
const LINES: u32 = 20;
const MINUTE: u64 = 60_000_000;

/// Whose work is looked at: the mapping queue, the files' one, and Windows, which finds memory for new heaps.
pub(super) const MAPPING: usize = 0;
pub(super) const FILES: usize = 1;
pub(super) const HEAPS: usize = 2;

/// What was asked for: memory made, given back, brought to the card, or let go from there.
#[derive(Clone, Copy)]
pub(crate) enum What {
    Made,
    Back,
    Comes,
    Goes,
}

static FENCES: [OnceLock<ID3D12Fence>; 3] = [const { OnceLock::new() }; 3];
static SENT: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// When the mapping queue was told a value, by its last digits.
static TOLD: [AtomicU64; 4096] = [const { AtomicU64::new(0) }; 4096];
/// A queue waits, or waited, for the mappings up to this value.
static WANTED: AtomicU64 = AtomicU64::new(0);
/// What was asked for lately, each in one number ([`packed`]), and how many there were.
static ASKED: [AtomicU64; 1024] = [const { AtomicU64::new(0) }; 1024];
static ASKED_ALL: AtomicU64 = AtomicU64::new(0);
/// Pictures shown, and the longest since somebody looked (microseconds).
static PICTURES: AtomicU64 = AtomicU64::new(0);
static LONGEST: AtomicU64 = AtomicU64::new(0);

/// Microseconds since the first question. (Never nought.)
fn now() -> u64 {
    static FIRST: OnceLock<Instant> = OnceLock::new();
    FIRST.get_or_init(Instant::now).elapsed().as_micros() as u64 + 1
}

/// The fence gets this value when the work is done.
pub(super) fn sent(which: usize, fence: &ID3D12Fence, value: u64) {
    FENCES[which].get_or_init(|| fence.clone());
    if which == MAPPING {
        TOLD[value as usize % TOLD.len()].store(now(), Relaxed);
    }
    SENT[which].fetch_max(value, Relaxed);
}

/// A queue waits for the mappings up to this value.
pub(super) fn wanted(value: u64) {
    WANTED.fetch_max(value, Relaxed);
}

const TIME: u64 = (1 << 38) - 1;
const KIB: u64 = (1 << 24) - 1;

/// When (it goes round after three days), what, and how many KiB.
fn packed(when: u64, what: What, bytes: u64) -> u64 {
    (when & TIME) << 26 | (what as u64) << 24 | (bytes >> 10).min(KIB)
}

/// Somebody asked Windows for something that has to do with the card's memory.
pub(crate) fn asked(what: What, bytes: u64) {
    let n = ASKED_ALL.fetch_add(1, Relaxed);
    ASKED[n as usize % ASKED.len()].store(packed(now(), what, bytes), Relaxed);
}

/// What a queue of ours was last told to wait for, by whose word: for a game that stands still ([`Waits::open`]).
pub(super) struct Waits([(&'static str, Mutex<Option<(ID3D12Fence, u64)>>); 6]);

/// The places in [`WAITS`].
pub(super) const ENGINE: usize = 0;
pub(super) const COPIES: usize = 1;
pub(super) const CARRIED: usize = 2;
pub(super) const MAPPED: usize = 3;
pub(super) const RESIDENT: usize = 4;
pub(super) const PRESENT: usize = 5;

pub(super) static WAITS: Waits = Waits::new();

/// A plain query. (A device that is gone says all ones.)
fn come(fence: &ID3D12Fence) -> u64 {
    // SAFETY: a fence we hold.
    unsafe { fence.GetCompletedValue() }
}

impl Waits {
    const fn new() -> Waits {
        const NONE: Mutex<Option<(ID3D12Fence, u64)>> = Mutex::new(None);
        Waits([
            ("a word of the engine's", NONE),
            ("the copies' queue", NONE),
            ("what the processor wrote", NONE),
            ("mappings", NONE),
            ("a heap's memory", NONE),
            ("a present", NONE),
        ])
    }

    /// A queue waits until `fence` has come to `value`. One that is still waited for is not forgotten for a later one.
    pub(super) fn on(&self, whose: usize, fence: &ID3D12Fence, value: u64) {
        let mut last = self.0[whose].1.lock().unwrap_or_else(PoisonError::into_inner);
        if last.as_ref().is_none_or(|(fence, value)| come(fence) >= *value) {
            *last = Some((fence.clone(), value));
        }
    }

    /// Those that have not come. Nobody is waited for: whoever stands still may be in there.
    pub(super) fn open(&self) -> String {
        let one = |(name, last): &(&str, Mutex<Option<(ID3D12Fence, u64)>>)| {
            let Ok(last) = last.try_lock() else { return Some(format!("{name} (just being told)")) };
            let (fence, value) = last.as_ref()?;
            let come = come(fence);
            (come < *value).then(|| format!("{name} ({come} of {value})"))
        };
        let all: Vec<String> = self.0.iter().filter_map(one).collect();
        if all.is_empty() { "nothing of ours".into() } else { all.join(", ") }
    }
}

/// Another picture is shown, after so long.
pub(super) fn picture(took: Duration) {
    LONGEST.fetch_max(took.as_micros() as u64, Relaxed);
    PICTURES.fetch_add(1, Relaxed);
}

/// Of each kind how many and how many KiB, in the time before `until`.
fn before(all: impl Iterator<Item = u64>, until: u64) -> [(u32, u64); 4] {
    let mut sum = [(0, 0); 4];
    for one in all.filter(|&one| one != 0) {
        // (One that came later is a very long time ago, going round.)
        if (until & TIME).wrapping_sub(one >> 26) & TIME <= BEFORE {
            let s = &mut sum[(one >> 24 & 3) as usize];
            *s = (s.0 + 1, s.1 + (one & KIB));
        }
    }
    sum
}

/// What a look finds.
struct Look {
    now: u64,
    /// How far each is, and how far it was told to go.
    done: [u64; 3],
    sent: [u64; 3],
}

/// The queue stands, or stood.
struct Stand {
    since: u64,
    /// It goes on when it has come to this.
    value: u64,
    most: u64,
    /// The files' queue and the heaps' memory: how far they were, and whether they are still there.
    others: [Option<u64>; 2],
    before: [(u32, u64); 4],
    said: bool,
    /// When it went on, and how many pictures were shown until then.
    over: Option<(u64, u64)>,
}

#[derive(Default)]
struct Watch {
    /// The queue was last seen going on.
    came: u64,
    done: u64,
    stand: Option<Stand>,
    /// Lines in this minute, those left out, and when it began.
    lines: u32,
    left_out: u32,
    minute: u64,
}

impl Watch {
    /// `told`: when a value was told; `before`: what was asked for before a time; `pictures`: how many, and the longest since the last stand. What is to be
    /// said, and whether it is over.
    fn look(&mut self, at: &Look, told: impl Fn(u64) -> u64, before: impl Fn(u64) -> [(u32, u64); 4], pictures: (u64, u64), wanted: u64) -> Option<(String, bool)> {
        let Look { now, done, sent } = *at;
        if done[MAPPING] != self.done {
            (self.done, self.came) = (done[MAPPING], now);
        }
        let Some(s) = &mut self.stand else {
            // (What was told while it stood counts from when it went on.)
            let since = told(done[MAPPING] + 1).max(self.came);
            if done[MAPPING] < sent[MAPPING] && now.saturating_sub(since) >= LONG {
                let stands = |which: usize| (done[which] < sent[which]).then_some(done[which]);
                let most = sent[MAPPING] - done[MAPPING];
                let others = [stands(FILES), stands(HEAPS)];
                self.stand = Some(Stand { since, value: done[MAPPING] + 1, most, others, before: before(since), said: false, over: None });
            }
            return None;
        };
        if s.over.is_none() {
            if done[MAPPING] < s.value {
                s.most = s.most.max(sent[MAPPING] - done[MAPPING]);
                for (other, which) in s.others.iter_mut().zip([FILES, HEAPS]) {
                    *other = other.filter(|&was| done[which] == was);
                }
                if !s.said && now - s.since >= LOST {
                    s.said = true;
                    return Some((format!("the mapping queue stands still for {} ms by now: {}", (now - s.since) / 1000, s.what()), false));
                }
                return None;
            }
            s.over = Some((now, pictures.0));
        }
        let (over, shown) = s.over?;
        if pictures.0 == shown && now - over < PICTURE {
            return None;
        }
        let cost = match (wanted >= s.value, pictures.0 != shown) {
            (false, _) => "no queue waited for it".to_owned(),
            (true, true) => format!("a queue waited for it, and the longest picture meanwhile took {:.1} ms", pictures.1 as f64 / 1000.0),
            (true, false) => "a queue waited for it, and no picture came for a second after".to_owned(),
        };
        let line = format!("the mapping queue stood still for {:.1} ms, until {:.1} ms ago: {}; {cost}", (over - s.since) as f64 / 1000.0, (now - over) as f64 / 1000.0, s.what());
        self.stand = None;
        Some((line, true))
    }

    /// Whether there is place for another line in this minute; how many had none in the last.
    fn place(&mut self, now: u64) -> (bool, u32) {
        let mut left = 0;
        if now - self.minute >= MINUTE {
            left = std::mem::take(&mut self.left_out);
            (self.minute, self.lines) = (now, 0);
        }
        self.lines += 1;
        let place = self.lines <= LINES;
        self.left_out += u32::from(!place);
        (place, left)
    }
}

impl Stand {
    fn what(&self) -> String {
        let names = ["made", "given back", "brought to the card", "let go from it"];
        let before: Vec<String> = self.before.iter().zip(names).filter(|((n, _), _)| *n > 0).map(|((n, kib), name)| format!("{n} {name} ({:.1} MiB)", *kib as f64 / 1024.0)).collect();
        let others = match self.others.map(|o| o.is_some()) {
            [true, true] => "the files' queue and the heaps' memory stood, too",
            [true, false] => "the files' queue stood, too",
            [false, true] => "the heaps' memory stood, too",
            [false, false] => "the files' queue and the heaps' memory did not stand",
        };
        format!(
            "{} behind at the most; {others}; in the {} ms before: {}",
            self.most,
            BEFORE / 1000,
            if before.is_empty() { "nothing asked for".to_owned() } else { before.join(", ") }
        )
    }
}

/// The calling thread has nothing to do for so long, and looks meanwhile.
pub(super) fn rest(time: Duration) {
    static WATCH: std::sync::Mutex<Option<Watch>> = std::sync::Mutex::new(None);
    let mut watch = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    let watch = watch.get_or_insert_with(Watch::default);
    let until = Instant::now() + time;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        std::thread::sleep(left.min(LOOK));
        // (First what was sent: what is done never is more than that.)
        let sent: [u64; 3] = std::array::from_fn(|n| SENT[n].load(Relaxed));
        // SAFETY: a plain query. (One that is gone says it is through with everything.)
        let done: [u64; 3] = std::array::from_fn(|n| FENCES[n].get().map_or(0, |f| unsafe { f.GetCompletedValue() }));
        if watch.stand.is_none() && done[MAPPING] >= sent[MAPPING] {
            LONGEST.store(0, Relaxed);
        }
        let at = Look { now: now(), done: std::array::from_fn(|n| done[n].min(sent[n])), sent };
        let told = |value: u64| TOLD[value as usize % TOLD.len()].load(Relaxed);
        let asked = |until: u64| before(ASKED.iter().map(|a| a.load(Relaxed)), until);
        let pictures = (PICTURES.load(Relaxed), LONGEST.load(Relaxed));
        if let Some((line, over)) = watch.look(&at, told, asked, pictures, WANTED.load(Relaxed)) {
            let (place, left_out) = watch.place(at.now);
            if left_out > 0 {
                tracing::info!("PC renderer: the mapping queue stood still {left_out} times more in the last minutes");
            }
            if place {
                // (Not while it stands: the question may have to wait, too.)
                let free = if over { card::memory().map(|[used, room, _]| format!("; {} MiB of the card free now", room.saturating_sub(used) >> 20)) } else { None };
                tracing::info!("PC renderer: {line}{}", free.unwrap_or_default());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(watch: &mut Watch, now: u64, done: u64, sent: u64, pictures: (u64, u64), wanted: u64) -> Option<(String, bool)> {
        // (The files' queue stands, the heaps' memory came.)
        let at = Look { now, done: [done, 7, 3], sent: [sent, 9, 3] };
        watch.look(&at, |value| value * 1000, |until| [(2, 3072), (0, 0), (u32::from(until == 11_000), 0), (0, 0)], pictures, wanted)
    }

    /// (On the device that needs no card.)
    #[test]
    fn what_a_queue_still_waits_for_is_told() {
        use windows::Win32::Graphics::Direct3D12::D3D12_FENCE_FLAG_NONE;
        let device = super::super::rr::tests::software();
        // SAFETY: plain creations and signals of fences of this test.
        let fence = || unsafe { device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        let signal = |fence: &ID3D12Fence, value| unsafe { fence.Signal(value) }.unwrap();
        let (word, later, present) = (fence(), fence(), fence());
        let w = Waits::new();
        assert_eq!(w.open(), "nothing of ours");
        w.on(ENGINE, &word, 3);
        w.on(PRESENT, &present, 7);
        signal(&present, 7);
        assert_eq!(w.open(), "a word of the engine's (0 of 3)");
        w.on(ENGINE, &later, 9);
        assert_eq!(w.open(), "a word of the engine's (0 of 3)", "the first that did not come is what holds it");
        signal(&word, 3);
        assert_eq!(w.open(), "nothing of ours");
        w.on(ENGINE, &later, 9);
        assert_eq!(w.open(), "a word of the engine's (0 of 9)");
    }

    #[test]
    fn one_that_stood_is_told_when_its_picture_is_there() {
        let mut w = Watch::default();
        assert!(look(&mut w, 10_000, 10, 10, (0, 0), 0).is_none());
        // Told at 11 and 12 ms. Ten milliseconds are nothing.
        assert!(look(&mut w, 21_000, 10, 12, (0, 0), 0).is_none() && w.stand.is_none());
        assert!(look(&mut w, 27_000, 10, 12, (0, 0), 0).is_none() && w.stand.is_some());
        assert!(look(&mut w, 90_000, 10, 19, (0, 0), 11).is_none());
        // It goes on; the picture comes later.
        assert!(look(&mut w, 100_000, 12, 19, (0, 0), 11).is_none());
        let (line, over) = look(&mut w, 110_000, 19, 19, (1, 98_000), 11).expect("a line");
        assert!(over);
        assert_eq!(
            line,
            "the mapping queue stood still for 89.0 ms, until 10.0 ms ago: 9 behind at the most; the files' queue stood, too; in the 50 ms before: \
             2 made (3.0 MiB), 1 brought to the card (0.0 MiB); a queue waited for it, and the longest picture meanwhile took 98.0 ms"
        );
        assert!(w.stand.is_none());
    }

    #[test]
    fn what_was_told_meanwhile_counts_from_when_it_went_on() {
        let mut w = Watch::default();
        look(&mut w, 10_000, 10, 10, (0, 0), 0);
        look(&mut w, 40_000, 10, 19, (0, 0), 0);
        look(&mut w, 60_000, 11, 19, (0, 0), 0);
        let (line, _) = look(&mut w, 65_000, 11, 19, (1, 50_000), 0).expect("a line");
        assert!(line.ends_with("no queue waited for it"), "{line}");
        // The twelfth was told at 12 ms, but the queue came to it at 60.
        assert!(look(&mut w, 70_000, 11, 19, (1, 0), 0).is_none() && w.stand.is_none());
        assert!(look(&mut w, 76_000, 11, 19, (1, 0), 0).is_none() && w.stand.as_ref().is_some_and(|s| s.since == 60_000));
    }

    #[test]
    fn one_that_never_ends_is_told_once_while_it_lasts() {
        let mut w = Watch::default();
        look(&mut w, 10_000, 10, 10, (0, 0), 0);
        let lines: Vec<_> = (30..2000).filter_map(|ms| look(&mut w, ms * 1000, 10, 12, (0, 0), 0)).collect();
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].1 && lines[0].0.starts_with("the mapping queue stands still for 500 ms by now: 2 behind"), "{}", lines[0].0);
    }

    #[test]
    fn only_so_many_lines_come_in_a_minute() {
        let mut w = Watch::default();
        let mut said = (0..50).map(|n| w.place(MINUTE + n)).collect::<Vec<_>>();
        assert_eq!(said.iter().filter(|(place, _)| *place).count(), LINES as usize);
        said.retain(|(_, left)| *left > 0);
        assert!(said.is_empty());
        assert_eq!(w.place(2 * MINUTE + 1), (true, 30));
        assert_eq!(w.place(3 * MINUTE + 2), (true, 0));
    }

    #[test]
    fn what_came_before_is_counted_by_kind() {
        let all = [0, packed(100_000, What::Made, 2 << 20), packed(149_000, What::Made, 1 << 20), packed(99_000, What::Back, 5 << 20), packed(151_000, What::Goes, 1 << 20), packed(150_000, What::Comes, 64 << 20)];
        assert_eq!(before(all.into_iter(), 150_000), [(2, 3 << 10), (0, 0), (1, 64 << 10), (0, 0)]);
    }
}
