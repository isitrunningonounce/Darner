//! What nobody uses any more is given back to the card on a thread of its own ([`goes`]).
//!
//! Giving memory back is a call into the driver and Windows that usually takes a fraction of a millisecond. But only one thread at a time is let
//! in there: when the engine's thread did it at the end of a frame, while the one that looks after the heaps ([`super::space`]) did the same, it
//! stood still for up to 85 ms, and the frame with it. Nothing waits for that memory, so nobody who works on a frame has to. And whoever makes
//! memory meanwhile wants in there too, so between one and the next there is a pause ([`pause`]).
use std::any::Any;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12Heap, ID3D12Resource};

use super::card;
use super::textures::Tex;

/// With more than so many waiting while the card is short of memory there is no pause.
const MANY: usize = 32;
/// The longest pause.
const LONGEST: Duration = Duration::from_millis(2);

/// How long the driver is left to others after a call that `took` so long, with so many still waiting: as long again. So they go half as fast as
/// they could at the least, which still is some hundred MiB a second.
fn pause(took: Duration, waiting: usize, short: bool) -> Duration {
    if waiting == 0 || short && waiting > MANY { Duration::ZERO } else { took.min(LONGEST) }
}

/// Something of the card's whose last owner gives it away.
pub(super) trait Gone: 'static {
    /// The memory that goes with it, as far as that is easily said.
    fn bytes(&self) -> u64 {
        0
    }
}
impl Gone for ID3D12Heap {
    fn bytes(&self) -> u64 {
        // SAFETY: a plain query.
        unsafe { self.GetDesc() }.SizeInBytes
    }
}
impl Gone for ID3D12Resource {
    /// (Only buffers go this way.)
    fn bytes(&self) -> u64 {
        // SAFETY: a plain query.
        unsafe { self.GetDesc() }.Width
    }
}
impl Gone for std::sync::Arc<Tex> {
    fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// One that waits: its bytes, and since when. (Only ever dropped.)
struct Waits(#[allow(dead_code)] Box<dyn Any>, u64, Instant);

// SAFETY: what is a [`Gone`] are D3D12 objects, which are free-threaded, and a texture's books, which are `Send`.
unsafe impl Send for Waits {}

#[derive(Default)]
struct Queue {
    /// Whether anybody works on it. (Else it goes where it comes up, as in tests.)
    worked: bool,
    waits: VecDeque<Waits>,
    /// All that went so far, and its bytes.
    went: [u64; 2],
}

struct Away {
    queue: Mutex<Queue>,
    called: Condvar,
}

static AWAY: Away = Away::new();

impl Away {
    const fn new() -> Away {
        Away { queue: Mutex::new(Queue { worked: false, waits: VecDeque::new(), went: [0; 2] }), called: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn goes<T: Gone>(&self, these: impl IntoIterator<Item = T>) {
        // (Whatever making them takes is done before the lock.)
        let now = Instant::now();
        let these: Vec<Waits> = these.into_iter().map(|t| (t.bytes(), t)).map(|(bytes, t)| Waits(Box::new(t), bytes, now)).collect();
        if these.is_empty() {
            return;
        }
        let mut q = self.lock();
        if !q.worked {
            drop(q);
            return drop(these);
        }
        q.waits.extend(these);
        drop(q);
        self.called.notify_one();
    }

    fn says(&self) -> String {
        let q = self.lock();
        let bytes: u64 = q.waits.iter().map(|w| w.1).sum();
        let oldest = q.waits.front().map_or(0, |w| w.2.elapsed().as_millis());
        format!("on their way out: {} with {} MiB, the first for {oldest} ms; {} with {} MiB went", q.waits.len(), bytes >> 20, q.went[0], q.went[1] >> 20)
    }

    /// Lets go of one after the other, without the lock; `on`: whether to go on once nothing waits.
    fn work(&self, on: impl Fn() -> bool) {
        let mut q = self.lock();
        q.worked = true;
        loop {
            while let Some(one) = q.waits.pop_front() {
                let waiting = q.waits.len();
                q.went = [q.went[0] + 1, q.went[1] + one.1];
                drop(q);
                let began = Instant::now();
                super::stood::asked(super::stood::What::Back, one.1);
                drop(one);
                let pause = pause(began.elapsed(), waiting, card::short());
                if !pause.is_zero() {
                    std::thread::sleep(pause);
                }
                q = self.lock();
            }
            if !on() {
                q.worked = false;
                return;
            }
            q = self.called.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// Textures of ours ([`made`]): how many so far, and their bytes.
static OURS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A texture of ours was made, one that no other line counts. They are made once for a size: a number that goes on growing says that one is made again
/// and again.
pub(super) fn made(device: &ID3D12Device, it: &ID3D12Resource) {
    // SAFETY: plain queries of a live texture and its device.
    let bytes = unsafe { device.GetResourceAllocationInfo(0, &[it.GetDesc()]) }.SizeInBytes;
    OURS[0].fetch_add(1, Relaxed);
    OURS[1].fetch_add(bytes, Relaxed);
}

/// What is the card's and in no other line's sum. `given_up`: the bytes of textures that wait for their frames to pass, before they come here.
pub(super) fn line(given_up: u64) -> String {
    let [ours, bytes] = [0, 1].map(|i| OURS[i].load(Relaxed));
    format!("{}; {} MiB of textures wait for their frames before that; {ours} textures of ours made so far with {} MiB", AWAY.says(), given_up >> 20, bytes >> 20)
}

/// Nobody uses these any more, neither a list nor the card. They go soon, on another thread.
pub(super) fn goes<T: Gone>(these: impl IntoIterator<Item = T>) {
    AWAY.goes(these);
}

/// Lets go of them until the process ends.
pub(super) fn work() {
    AWAY.work(|| true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::thread::ThreadId;

    /// Says which thread let go of it, and takes its time if it is told to.
    struct Slow(Sender<ThreadId>, Option<Receiver<()>>);
    impl Gone for Slow {}
    impl Drop for Slow {
        fn drop(&mut self) {
            if let Some(until) = &self.1 {
                until.recv().unwrap();
            }
            self.0.send(std::thread::current().id()).unwrap();
        }
    }

    #[test]
    fn others_get_their_turn_unless_the_card_is_full() {
        let ms = Duration::from_millis;
        assert_eq!(pause(ms(1), 5, false), ms(1), "as long again");
        assert_eq!(pause(ms(30), 500, false), LONGEST);
        assert_eq!(pause(ms(1), 0, false), Duration::ZERO, "nothing waits");
        // The memory is wanted elsewhere: a few still take turns, many do not.
        assert_eq!((pause(ms(1), MANY, true), pause(ms(1), MANY + 1, true)), (ms(1), Duration::ZERO));
    }

    #[test]
    fn what_waits_is_told() {
        struct Large;
        impl Gone for Large {
            fn bytes(&self) -> u64 {
                3 << 20
            }
        }
        let away = Away::new();
        away.lock().worked = true;
        away.goes([Large, Large]);
        assert!(away.says().starts_with("on their way out: 2 with 6 MiB, the first for "), "{}", away.says());
        assert!(away.says().ends_with("; 0 with 0 MiB went"), "{}", away.says());
        away.work(|| false);
        assert_eq!(away.says(), "on their way out: 0 with 0 MiB, the first for 0 ms; 2 with 6 MiB went");
    }

    #[test]
    fn who_gives_something_away_does_not_wait_for_it() {
        let (away, on) = (Arc::new(Away::new()), Arc::new(AtomicBool::new(true)));
        let (says, said) = channel();
        // Nobody is there for it yet: it goes at once.
        away.goes([Slow(says.clone(), None)]);
        assert_eq!(said.try_recv().unwrap(), std::thread::current().id());
        let works = {
            let (away, on) = (away.clone(), on.clone());
            std::thread::spawn(move || away.work(|| on.load(SeqCst)))
        };
        while !away.lock().worked {
            std::thread::yield_now();
        }
        // The first one stands still in the driver. Neither that nor those behind it hold anybody up who gives more away.
        let (go_on, until) = channel();
        away.goes([Slow(says.clone(), Some(until)), Slow(says.clone(), None)]);
        away.goes([Slow(says.clone(), None)]);
        assert!(said.try_recv().is_err(), "nothing has gone yet");
        on.store(false, SeqCst);
        go_on.send(()).unwrap();
        // All of them go, on that thread, also what waited when it was told to end.
        let who = works.thread().id();
        (0..3).for_each(|_| assert_eq!(said.recv().unwrap(), who));
        away.called.notify_one();
        works.join().unwrap();
        assert!(away.lock().waits.is_empty() && !away.lock().worked);
    }
}
