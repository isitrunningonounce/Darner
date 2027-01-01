use super::super::rays::own_buffer;
use super::super::testgpu::Gpu;
use super::*;

/// Numbers in a buffer that lists copy from place to place: what is in the last says in which order they ran.
struct Bench {
    gpu: Gpu,
    s: Arc<Submission>,
    places: ID3D12Resource,
}

impl Bench {
    fn new() -> Option<Bench> {
        let gpu = Gpu::get()?;
        let s = Arc::new(Submission::new(&gpu.device, gpu.queue.clone(), Mapper::new(&gpu.device).unwrap()).unwrap());
        let places = own_buffer(&gpu.device, 1024).unwrap();
        Some(Bench { gpu, s, places })
    }

    fn put(&self, numbers: &[u32]) {
        self.gpu.write_buffer(&self.places, 0, &numbers.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>());
    }

    fn has(&self, n: usize) -> Vec<u32> {
        self.gpu.read_buffer(&self.places, 0, 4 * n as u64).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    }

    /// A closed list that copies the number at `from` to `to`.
    fn copy(&self, compute: bool, from: u64, to: u64) -> Order {
        let o = self.s.open(compute).unwrap();
        let all = [D3D12_GLOBAL_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC_ALL,
            SyncAfter: D3D12_BARRIER_SYNC_ALL,
            AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
            AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
        }];
        let group = [D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_GLOBAL,
            NumBarriers: 1,
            Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: all.as_ptr() },
        }];
        // SAFETY: a fresh list of ours; a buffer that lives as long as the test. (By way of a third place: a buffer is not copied onto itself.)
        unsafe {
            let between = own_buffer(&self.gpu.device, 256).unwrap();
            o.list.Barrier(&group);
            o.list.CopyBufferRegion(&between, 0, &self.places, 4 * from, 4);
            o.list.Barrier(&group);
            o.list.CopyBufferRegion(&self.places, 4 * to, &between, 0, 4);
            o.list.Barrier(&group);
            o.list.Close().unwrap();
            // (It goes when the process does.)
            std::mem::forget(between);
        }
        Order::Run(o)
    }

    /// Until `f` says so, with what the thread that follows the queues does.
    fn until(&self, what: &str, f: impl Fn() -> bool) {
        let began = Instant::now();
        while !f() {
            assert!(began.elapsed() < Duration::from_secs(5), "{what}");
            self.s.land();
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    fn quiet(&self) {
        let said = self.gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
}

#[test]
fn lists_the_card_is_through_with_are_begun_anew_ahead() {
    let Some(b) = Bench::new() else { return };
    b.put(&[5, 0, 0]);
    let done = Arc::new(Word::default());
    let pairs = |what: &[Mutex<Vec<usize>>; 2]| what.each_ref().map(|p| lock(p).len());
    // Two for graphics and one for dispatches, one after the other.
    let round = |value: u64| {
        b.s.go(0, vec![b.copy(false, 0, 1), b.copy(false, 1, 2)]);
        b.s.signal(0, &done, value);
        b.until("the batch", || done.now() == value);
        b.s.go(1, vec![b.copy(true, 2, 0)]);
        b.s.signal(1, &done, value + 1);
        b.until("the dispatches' batch", || done.now() == value + 1);
    };
    round(1);
    assert_eq!((pairs(&b.s.free), pairs(&b.s.ready)), ([2, 1], [0, 0]));
    // Nobody made them ready: whoever wants one begins it.
    round(3);
    assert_eq!((lock(&b.s.pairs).len(), b.s.counts.unready.load(Relaxed)), (3, 3));
    // The thread that does it, from now on (it ends with the process).
    let s = b.s.clone();
    std::thread::spawn(move || s.make_ready());
    b.until("they are ready", || pairs(&b.s.ready) == [2, 1]);
    round(5);
    b.until("they are ready again", || pairs(&b.s.ready) == [2, 1] && pairs(&b.s.free) == [0, 0]);
    round(7);
    assert_eq!((lock(&b.s.pairs).len(), b.s.counts.unready.load(Relaxed)), (3, 3), "none was made, none begun by who wanted it");
    assert_eq!(b.has(3), [5; 3]);
    b.quiet();
}

/// For a game that stands still: also while somebody has a queue, and nobody is waited for.
#[test]
fn how_far_the_card_has_come_can_be_said() {
    let Some(b) = Bench::new() else { return };
    let done = Arc::new(Word::default());
    b.s.go(0, vec![b.copy(false, 0, 1)]);
    b.s.signal(0, &done, 1);
    b.until("the batch", || done.now() == 1);
    assert_eq!(b.s.how_far(), "the card is there, and its queues have come to signal 1 of 1; 0 of 0; 0 of 0; 0 of 0; 0 of 0");
    // The second of them waits for a word that nobody writes.
    let never = AtomicU64::new(0);
    b.s.go(1, vec![Order::Wait { address: never.as_ptr() as u64, value: 1 }, b.copy(true, 0, 1)]);
    b.s.signal(1, &done, 2);
    let held = lock(&b.s.cards[2].going);
    assert_eq!(b.s.how_far(), "the card is there, and its queues have come to signal 1 of 1; 0 of 1; 0, and somebody is just handing it work; 0 of 0; 0 of 0");
    drop(held);
    b.s.told(never.as_ptr() as u64, 1);
    b.until("the dispatches' batch", || done.now() == 2);
    b.quiet();
}

#[test]
fn queues_wait_for_each_others_words_whichever_comes_first() {
    let Some(b) = Bench::new() else { return };
    let words = [AtomicU64::new(0), AtomicU64::new(0)];
    let at = [words[0].as_ptr() as u64, words[1].as_ptr() as u64];
    b.put(&[7, 0, 0, 0]);
    // The one that waits is given to its queue first; and the third for a word of the second's.
    b.s.go(2, vec![Order::Wait { address: at[1], value: 3 }, b.copy(true, 2, 3)]);
    b.s.sent(2);
    b.s.go(1, vec![Order::Wait { address: at[0], value: 3 }, b.copy(true, 1, 2), Order::Write { address: at[1], value: 3 }]);
    b.s.sent(1);
    // (Their batches end before what they wait for is given to anybody.)
    let done: [Arc<Word>; 3] = Default::default();
    b.s.signal(1, &done[1], 12);
    b.s.signal(2, &done[2], 13);
    std::thread::sleep(Duration::from_millis(20));
    b.s.land();
    assert_eq!(words[1].load(Relaxed), 0, "it ran before what it waits for");
    assert!(done.iter().all(|d| d.now() == 0), "a batch is through that has not begun");
    b.s.go(0, vec![b.copy(false, 0, 1), Order::Write { address: at[0], value: 3 }, Order::Note { address: at[0] + 4, value: 9 }]);
    b.s.signal(0, &done[0], 11);
    b.until("the queues are not through", || done.iter().map(|d| d.now()).eq([11, 12, 13]));
    assert_eq!(b.has(4), [7; 4]);
    assert_eq!(words.each_ref().map(|w| w.load(Relaxed)), [3 | 9 << 32, 3], "what the processor finds in memory");
    // (Two were waited for before anybody was seen to write them; nothing is left of that.)
    let s = &b.s.signals;
    assert_eq!([&s.waits, &s.writes, &s.strange, &s.fell, &s.gone].map(|c| c.load(Relaxed)), [2, 2, 2, 0, 0]);
    b.until("words are late for ever", || !s.any_late());
    // Everything of a batch goes out in as few calls as its waits and writes allow.
    let before = b.s.counts.calls[0].load(Relaxed);
    b.s.go(0, vec![b.copy(false, 0, 1), b.copy(false, 1, 2)]);
    b.s.go(0, vec![b.copy(false, 2, 3), Order::Write { address: at[0], value: 4 }, b.copy(false, 0, 1)]);
    b.s.sent(0);
    assert_eq!(b.s.counts.calls[0].load(Relaxed), before + 2);
    b.s.signal(0, &done[0], 12);
    b.until("the second batch", || done[0].now() == 12);
    assert_eq!(words[0].load(Relaxed), 4 , "the whole word is written");
    b.quiet();
}

#[test]
fn a_queue_waits_for_what_the_processor_writes() {
    for which in [0, 3] {
        for_the_processor(which);
    }
}

fn for_the_processor(which: usize) {
    let Some(b) = Bench::new() else { return };
    let words = [AtomicU64::new(0), AtomicU64::new(0)];
    let at = words.each_ref().map(|w| w.as_ptr() as u64);
    b.put(&[5, 0]);
    let done: Arc<Word> = Arc::default();
    let waits = |address: u64, value| {
        b.s.go(which, vec![Order::Wait { address, value }, b.copy(which != 0, 0, 1)]);
        b.s.signal(which, &done, value);
        std::thread::sleep(Duration::from_millis(20));
        b.s.land();
        assert_ne!(done.now(), value, "it did not wait");
    };
    // We are told of the first word.
    waits(at[0], 1);
    words[0].store(1, Release);
    b.s.told(at[0], 1);
    b.until("the word was told", || done.now() == 1);
    waits(at[0], 2);
    b.s.told(at[0], 2);
    b.until("the word was told again", || done.now() == 2);
    // Of the second nobody says anything: it is looked at.
    waits(at[1], 3);
    assert!(b.s.signals.any_late());
    words[1].store(4, Release);
    b.until("the word was looked at", || done.now() == 3);
    assert_eq!(b.has(2), [5, 5]);
    // One that was reached long ago holds nobody up.
    b.s.go(which, vec![Order::Wait { address: at[1], value: 4 }, b.copy(which != 0, 0, 1)]);
    b.s.signal(which, &done, 4);
    b.until("a word that was there", || done.now() == 4);
    b.quiet();
}

/// The engine's words lie in a heap of more than a gigabyte. (Asked what is at such an address, Windows walks to the heap's end: a frame took
/// 110 ms instead of 20, two for every word.)
#[test]
fn a_word_in_a_large_heap_is_looked_at_in_no_time() {
    use windows::Win32::System::Memory::*;
    const BYTES: usize = 256 << 20;
    let Some(b) = Bench::new() else { return };
    // SAFETY: memory of our own, given back below; a word in it.
    let word = unsafe {
        let heap = VirtualAlloc(None, BYTES, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        assert!(!heap.is_null());
        for page in (0..BYTES).step_by(4096) {
            heap.cast::<u8>().add(page).write(1);
        }
        heap.cast::<u64>().write(0);
        AtomicU64::from_ptr(heap.cast())
    };
    let done: Arc<Word> = Arc::default();
    b.put(&[4, 0]);
    // For one that waits, and for one that the card wrote.
    b.s.go(0, vec![Order::Wait { address: word.as_ptr() as u64, value: 1 }, b.copy(false, 0, 1)]);
    b.s.signal(0, &done, 1);
    let best = |f: &dyn Fn()| {
        let took = |_| {
            let began = Instant::now();
            f();
            began.elapsed()
        };
        (0..20).map(took).min().unwrap()
    };
    let looks = best(&|| _ = b.s.land());
    assert!(looks < Duration::from_micros(150), "{looks:?} for a look at a word");
    word.store(1, Release);
    b.until("the word was looked at", || done.now() == 1);
    b.s.go(0, vec![Order::Write { address: word.as_ptr() as u64, value: 2 }]);
    b.s.signal(0, &done, 2);
    b.until("a batch that writes", || done.now() == 2);
    assert_eq!(word.load(Relaxed), 2);
    b.quiet();
    // SAFETY: nobody looks there any more.
    unsafe { VirtualFree(word.as_ptr().cast(), 0, MEM_RELEASE).unwrap() };
}

#[test]
fn lists_are_used_again_when_their_batch_is_through() {
    let Some(b) = Bench::new() else { return };
    let done: Arc<Word> = Arc::default();
    b.put(&[1, 2, 3]);
    for round in 1..=4 {
        b.s.go(0, (0..3).map(|_| b.copy(false, 0, 1)).collect());
        b.s.signal(0, &done, round);
        b.until("a round", || done.now() == round);
    }
    assert_eq!(lock(&b.s.pairs).len(), 3, "the lists of the first round do for all");
    // A list for dispatches does not go to the queue for graphics; one that is not to run is free again at once.
    b.s.go(0, vec![b.copy(true, 0, 1)]);
    b.s.forgotten(vec![b.copy(false, 0, 1), Order::Write { address: 0, value: 1 }]);
    b.s.waste(match b.copy(false, 0, 1) {
        Order::Run(o) => o,
        _ => unreachable!(),
    });
    // And one for a list of the engine's that is none of ours.
    let nobody = 5usize;
    match b.copy(false, 0, 1) {
        Order::Run(o) => b.s.send(o, std::ptr::from_ref(&nobody) as usize),
        _ => unreachable!(),
    }
    let c = &b.s.counts;
    assert_eq!([&c.wrong, &c.stale, &c.nowhere].map(|c| c.load(Relaxed)), [1, 1, 1]);
    assert_eq!(b.s.free.each_ref().map(|f| lock(f).len()), [3, 1]);
    assert!(b.s.line().contains("12+0+0+0+0 run in 4+0+0+0+0 calls"), "{}", b.s.line());
    b.quiet();
}

#[test]
fn who_sleeps_on_a_word_is_woken() {
    let waits = || super::WAITS.iter().map(|n| n.load(Relaxed)).collect::<Vec<_>>();
    let word: Arc<Word> = Arc::default();
    // (It counts in 56 bits: this is one before the count begins anew.)
    word.reached((1 << 56) - 1);
    let before = waits();
    word.wait((1 << 56) - 3);
    let sleeper = {
        let word = word.clone();
        std::thread::spawn(move || {
            let began = Instant::now();
            word.wait(1);
            began.elapsed()
        })
    };
    // (Not so long that it looks by itself.)
    std::thread::sleep(Duration::from_millis(10));
    word.reached(1 << 56);
    std::thread::sleep(Duration::from_millis(5));
    word.reached(1 << 56 | 1);
    let slept = sleeper.join().unwrap();
    assert!((Duration::from_millis(10)..Duration::from_millis(1000)).contains(&slept), "{slept:?}");
    let new: Vec<_> = waits().iter().zip(before).map(|(a, b)| a - b).collect();
    assert_eq!((new[0], new[1], new[2] + new[3]), (1, 0, 1), "{new:?}");
}

/// What lists use may go when none is begun that the card is not through with, and none is begun meanwhile.
#[test]
fn nothing_is_recorded_or_runs_while_something_goes() {
    let Some(b) = Bench::new() else { return };
    let still = |f: &mut dyn FnMut()| {
        let (began, mut ran) = (Instant::now(), 0);
        let how = b.s.still(&mut || {
            ran += 1;
            f();
        });
        assert_eq!(ran, usize::from(how.is_ok()));
        (how, began.elapsed())
    };
    b.put(&[7, 0]);
    assert_eq!(still(&mut || {}).0, Ok(()));
    // Not sent yet: another thread may be about to, but nobody waits for that for long.
    let list = b.copy(false, 0, 1);
    let (how, took) = still(&mut || {});
    assert!(how == Err([1, 0]) && (UNSENT..THROUGH / 2).contains(&took), "{how:?} {took:?}");
    // Sent, and behind a word that somebody writes in a while.
    let word = Box::leak(Box::new(AtomicU64::new(0)));
    let done: Arc<Word> = Arc::default();
    b.s.go(0, vec![Order::Wait { address: word.as_ptr() as u64, value: 1 }, list]);
    b.s.signal(0, &done, 1);
    let s = b.s.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        word.store(1, Relaxed);
        s.told(word.as_ptr() as u64, 1);
        // (What the thread that follows the queues does.)
        while done.now() == 0 {
            s.land();
        }
    });
    // Who wants to begin one meanwhile has to wait.
    let (s, asks, has) = (b.s.clone(), Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let theirs = (asks.clone(), has.clone());
    let mut other = None;
    let (how, took) = still(&mut || {
        let (s, (asks, has)) = (s.clone(), theirs.clone());
        other = Some(std::thread::spawn(move || {
            asks.store(1, Release);
            let open = s.open(false).unwrap();
            has.store(1, Release);
            open
        }));
        while theirs.0.load(Acquire) == 0 {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(theirs.1.load(Acquire), 0, "a list was begun");
    });
    assert!(how == Ok(()) && took >= Duration::from_millis(40), "it was not through: {how:?} {took:?}");
    writer.join().unwrap();
    assert_eq!(b.has(2), [7, 7]);
    let open = other.expect("it ran").join().unwrap();
    assert_eq!((asks.load(Acquire), has.load(Acquire)), (1, 1));
    // That one counts from now on, until it is clear that it will not run.
    assert_eq!(still(&mut || {}).0, Err([1, 0]));
    b.s.waste(open);
    assert_eq!(still(&mut || {}).0, Ok(()));
    b.quiet();
}

/// Something a list may have in it goes when the card is through with all that were begun before that was taken away.
#[test]
fn it_is_known_when_all_lists_of_a_time_are_through() {
    let Some(b) = Bench::new() else { return };
    b.put(&[7, 0]);
    let early = Instant::now();
    let list = b.copy(false, 0, 1);
    let then = Instant::now();
    assert!(b.s.through(early) && !b.s.through(then));
    let done: Arc<Word> = Arc::default();
    b.s.go(0, vec![list]);
    b.s.signal(0, &done, 1);
    while done.now() == 0 {
        b.s.land();
    }
    assert!(b.s.through(then) && b.has(2) == [7, 7]);
    // Another in the same memory is another.
    let open = b.s.open(false).unwrap();
    assert!(open.number == 0 && b.s.through(then) && !b.s.through(Instant::now()));
    b.s.waste(open);
    assert!(b.s.through(Instant::now()));
    b.quiet();
}

/// With the thread that follows them.
#[test]
fn a_thread_follows_the_queues() {
    let Some(b) = Bench::new() else { return };
    let s = b.s.clone();
    // (It goes on until the test's process ends.)
    std::thread::spawn(move || s.work());
    let word = Box::leak(Box::new(AtomicU64::new(0)));
    let done: Arc<Word> = Arc::default();
    b.put(&[8, 0]);
    let began = Instant::now();
    for n in 1..=200u64 {
        b.s.go(1, vec![b.copy(true, 0, 1), Order::Write { address: word.as_ptr() as u64, value: n }]);
        b.s.signal(1, &done, n);
        while done.now() < n {
            assert!(began.elapsed() < Duration::from_secs(10), "batch {n}");
            std::hint::spin_loop();
        }
        assert_eq!(word.load(Relaxed), n, "a batch is through before a word it wrote is in memory");
    }
    println!("{:.0} us for a batch there and back", began.elapsed().as_micros() as f64 / 200.0);
    b.quiet();
}

/// A queue waits once for each value the copies have come to, and never for one that is not there yet.
#[test]
fn copies_that_are_done_are_waited_for_once() {
    let Some(gpu) = Gpu::get() else { return };
    // SAFETY: a plain creation.
    let copies: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    let s = || Submission::new(&gpu.device, gpu.queue.clone(), Mapper::new(&gpu.device).unwrap()).unwrap();
    assert!(!s().sees_copies(&s().cards[0]), "nobody named a queue");
    let s = s().behind(copies.clone());
    assert!(!s.sees_copies(&s.cards[0]));
    // SAFETY: our fence.
    unsafe { copies.Signal(3) }.unwrap();
    assert_eq!([0, 0, 1, 1].map(|n: usize| s.sees_copies(&s.cards[n])), [true, false, true, false]);
    // (The card goes on: what it waited for was there.)
    gpu.run(|_| {});
}

/// A compute list tagged `after_move` waits on queue 0's `moves_fence` even when queued while queue 0 is gated; a wasted move list still
/// signals `moves_fence` and records the epoch as lost so compute queues never hang and pending swaps abort.
#[test]
fn compute_queue_waits_for_move_epoch_and_lost_move_unblocks() {
    let Some(b) = Bench::new() else { return };
    b.put(&[42, 0, 0]);
    let gate = Box::leak(Box::new(AtomicU64::new(0)));
    let gate_addr = gate.as_ptr() as u64;
    let done = [Arc::new(Word::default()), Arc::new(Word::default())];

    let epoch = b.s.reserve_move();
    assert_eq!(epoch, 1);
    b.s.publish_move(epoch);
    assert_eq!(b.s.move_epoch(), 1);

    // Queue 0 copies slot 0 -> 1 behind `gate`, signaling `move_epoch = 1`.
    let Order::Run(mut move_list) = b.copy(false, 0, 1) else { unreachable!() };
    move_list.sync.move_epoch = epoch;
    b.s.go(0, vec![Order::Wait { address: gate_addr, value: 1 }, Order::Run(move_list)]);
    b.s.signal(0, &done[0], 1);

    // Queue 1 copies slot 1 -> 2 with `after_move = 1`: must wait for queue 0's move copy!
    let Order::Run(mut comp_list) = b.copy(true, 1, 2) else { unreachable!() };
    comp_list.sync.after_move = epoch;
    b.s.go(1, vec![Order::Run(comp_list)]);
    b.s.signal(1, &done[1], 1);

    // While queue 0 is gated, queue 1 must NOT have completed yet.
    std::thread::sleep(Duration::from_millis(15));
    b.s.land();
    assert_eq!((done[0].now(), done[1].now(), b.s.move_done()), (0, 0, 0));

    // Release gate: queue 0 copies 42 -> slot 1, signals moves_fence = 1, then queue 1 copies slot 1 -> slot 2.
    b.s.told(gate_addr, 1);
    b.until("both queues finish after move", || done[0].now() == 1 && done[1].now() == 1);
    assert_eq!(b.has(3), [42, 42, 42]);
    assert!(b.s.move_done() >= 1);

    // A wasted move list for epoch 2 must still unblock queue 1 and mark epoch 2 as lost.
    let epoch2 = b.s.reserve_move();
    assert_eq!(epoch2, 2);
    b.s.publish_move(epoch2);
    let mut lost = b.s.open(false).unwrap();
    lost.sync.move_epoch = epoch2;
    // SAFETY: closing our fresh test list before wasting it.
    unsafe { lost.list.Close().unwrap() };
    b.s.waste(lost);
    assert!(b.s.move_lost(epoch2));
    assert!(!b.s.move_lost(epoch2));

    let Order::Run(mut comp2) = b.copy(true, 0, 2) else { unreachable!() };
    comp2.sync.after_move = epoch2;
    b.s.go(1, vec![Order::Run(comp2)]);
    b.s.signal(1, &done[1], 2);
    b.until("compute queue unblocked after wasted move", || done[1].now() == 2);
    b.quiet();
}

/// A graphics move list returning a texture written on a compute queue waits only for that compute list's `BesideWrite` fence
/// before copying (and unblocks immediately if a compute list carrying a `BesideWrite` fence is wasted).
#[test]
fn graphics_move_waits_for_compute_beside_write() {
    let Some(b) = Bench::new() else { return };
    b.put(&[99, 0, 0]);
    let gate = Box::leak(Box::new(AtomicU64::new(0)));
    let gate_addr = gate.as_ptr() as u64;
    let done = [Arc::new(Word::default()), Arc::new(Word::default())];

    // Queue 1 (compute) writes slot 0 -> 1 behind `gate`, tagged with an exclusive `BesideWrite` token.
    let w1 = b.s.reserve_beside_write().expect("beside write fence");
    let Order::Run(mut comp_write) = b.copy(true, 0, 1) else { unreachable!() };
    comp_write.sync.beside_write = Some(w1.clone());
    b.s.go(1, vec![Order::Wait { address: gate_addr, value: 1 }, Order::Run(comp_write)]);
    b.s.signal(1, &done[1], 1);

    // Also include a wasted compute list's `BesideWrite` token to verify CPU-signaled waste never hangs queue 0.
    let w_lost = b.s.reserve_beside_write().expect("lost beside write fence");
    let mut lost_comp = b.s.open(true).unwrap();
    lost_comp.sync.beside_write = Some(w_lost.clone());
    // SAFETY: closing our fresh test list before wasting it.
    unsafe { lost_comp.list.Close().unwrap() };
    b.s.waste(lost_comp);

    // Queue 0 (graphics) copies slot 1 -> 2 waiting on `[w1, w_lost]`: must wait for queue 1's write, not hang on `w_lost`.
    let epoch = b.s.reserve_move();
    let Order::Run(mut gfx_move) = b.copy(false, 1, 2) else { unreachable!() };
    gfx_move.sync.move_epoch = epoch;
    gfx_move.sync.wait_beside_writes = vec![w1, w_lost];
    b.s.go(0, vec![Order::Run(gfx_move)]);
    b.s.signal(0, &done[0], 1);

    // While queue 1 is gated, queue 0 must wait.
    std::thread::sleep(Duration::from_millis(15));
    b.s.land();
    assert_eq!((done[0].now(), done[1].now()), (0, 0));

    // Release gate: queue 1 writes 99 -> slot 1, then queue 0 copies 99 -> slot 2.
    b.s.told(gate_addr, 1);
    b.until("graphics move finishes behind compute write", || done[0].now() == 1 && done[1].now() == 1);
    assert_eq!(b.has(3), [99, 99, 99]);
    b.quiet();
}

/// Regression test for the two-compute-list deadlock:
/// - Compute list 1 writes texture X beside the card (`w1`) and is flushed on queue 1.
/// - Graphics move list M is recorded at frame N's end waiting on `w1`, not yet flushed on queue 0.
/// - Before queue 0 flushes M, compute list 2 (frame N+1) writes another texture Y beside the card (`w2`),
///   waits for a later graphics list G2 (which sits behind M on queue 0), and flushes on queue 1.
/// - Queue 0 then flushes M followed by G2 (which writes the signal compute list 2 waits on).
/// Reading a queue-wide `beside_written_sent` at flush time deadlocks (M waits for C2, C2 waits for G2, G2 sits behind M);
/// waiting only on `w1` completes cleanly.
#[test]
fn graphics_move_ignores_later_compute_beside_write_waiting_on_later_graphics() {
    let Some(b) = Bench::new() else { return };
    b.put(&[77, 0, 0, 0, 0]);
    let gfx_word = Box::leak(Box::new(AtomicU64::new(0)));
    let gfx_addr = gfx_word.as_ptr() as u64;
    let done = [Arc::new(Word::default()), Arc::new(Word::default())];

    // Frame N compute list 1 writes slot 0 -> 1 (`w1`) and flushes on queue 1.
    let w1 = b.s.reserve_beside_write().expect("w1");
    let Order::Run(mut comp1) = b.copy(true, 0, 1) else { unreachable!() };
    comp1.sync.beside_write = Some(w1.clone());
    b.s.go(1, vec![Order::Run(comp1)]);
    b.s.signal(1, &done[1], 1);

    // Frame N move list M is recorded waiting only on `w1`, NOT flushed on queue 0 yet.
    let epoch = b.s.reserve_move();
    let Order::Run(mut gfx_move) = b.copy(false, 1, 2) else { unreachable!() };
    gfx_move.sync.move_epoch = epoch;
    gfx_move.sync.wait_beside_writes = vec![w1];

    // Frame N+1 compute list 2 writes slot 0 -> 3 (`w2`), waits for later graphics list G2 (`gfx_addr == 1`),
    // and flushes on queue 1 BEFORE queue 0 flushes M.
    let w2 = b.s.reserve_beside_write().expect("w2");
    let Order::Run(mut comp2) = b.copy(true, 0, 3) else { unreachable!() };
    comp2.sync.beside_write = Some(w2);
    b.s.go(1, vec![Order::Wait { address: gfx_addr, value: 1 }, Order::Run(comp2)]);
    b.s.signal(1, &done[1], 2);

    // Queue 0 now flushes M followed by G2 (which copies slot 2 -> 4 and signals `gfx_addr = 1` for C2).
    let Order::Run(gfx_later) = b.copy(false, 2, 4) else { unreachable!() };
    b.s.go(0, vec![Order::Run(gfx_move), Order::Run(gfx_later), Order::Write { address: gfx_addr, value: 1 }]);
    b.s.signal(0, &done[0], 1);

    // Must finish without deadlocking (bounded by `Bench::until`'s timeout).
    b.until("move + later graphics + later compute finish without deadlock", || done[0].now() == 1 && done[1].now() == 2);
    assert_eq!(b.has(5), [77, 77, 77, 77, 77]);
    b.quiet();
}

/// Wasting move epoch 2 while move epoch 1 is still unflushed must not signal `moves_fence` ahead of epoch 1
/// (which would falsely report epoch 1 complete and then move `moves_fence` backwards when epoch 1 flushes).
#[test]
fn wasted_move_out_of_order_does_not_regress_or_complete_earlier_epoch() {
    let Some(b) = Bench::new() else { return };
    b.put(&[55, 0, 0]);
    let gate = Box::leak(Box::new(AtomicU64::new(0)));
    let gate_addr = gate.as_ptr() as u64;
    let done = [Arc::new(Word::default()), Arc::new(Word::default())];

    let epoch1 = b.s.reserve_move();
    let epoch2 = b.s.reserve_move();
    assert_eq!((epoch1, epoch2), (1, 2));

    // Waste epoch 2 BEFORE epoch 1 has even been flushed on queue 0.
    let mut lost2 = b.s.open(false).unwrap();
    lost2.sync.move_epoch = epoch2;
    // SAFETY: closing our fresh test list before wasting it.
    unsafe { lost2.list.Close().unwrap() };
    b.s.waste(lost2);

    // `moves_fence` must still be 0 because epoch 1 has not executed yet.
    assert_eq!(b.s.move_done(), 0);

    // Submit epoch 1 behind `gate` on queue 0, and a compute list waiting on epoch 2 on queue 1.
    let Order::Run(mut move1) = b.copy(false, 0, 1) else { unreachable!() };
    move1.sync.move_epoch = epoch1;
    b.s.go(0, vec![Order::Wait { address: gate_addr, value: 1 }, Order::Run(move1)]);
    b.s.signal(0, &done[0], 1);

    let Order::Run(mut comp) = b.copy(true, 1, 2) else { unreachable!() };
    comp.sync.after_move = epoch2;
    b.s.go(1, vec![Order::Run(comp)]);
    b.s.signal(1, &done[1], 1);

    std::thread::sleep(Duration::from_millis(15));
    b.s.land();
    assert_eq!((done[0].now(), done[1].now(), b.s.move_done()), (0, 0, 0));

    // Releasing `gate` executes epoch 1, then monotonically advances `moves_fence` to 2 (covering wasted epoch 2),
    // unblocking the compute list without any fence regression.
    b.s.told(gate_addr, 1);
    b.until("epoch 1 executes and advances fence past wasted epoch 2", || done[0].now() == 1 && done[1].now() == 1);
    assert_eq!(b.has(3), [55, 55, 55]);
    assert_eq!(b.s.move_done(), 2);
    assert!(!b.s.move_lost(epoch1));
    assert!(b.s.move_lost(epoch2));
    b.quiet();
}
