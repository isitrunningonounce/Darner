//! The log's lines written behind the game: whoever says something puts it into a queue, and a thread of its own writes it.
//!
//! One write to the log's file or to the launcher's pipe can stand still for 30 to 100 ms, and the thread that ends the frames says most of what is in
//! it. (12-23: eleven frames of 33 to 107 ms in one run, each with that gap between two lines.) Until [`go`] every line is written at once, as before.
//! A warning or an error is written at once always, with all that waits before it: something may end the program next.
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use tracing::{Level, Metadata};
use tracing_subscriber::fmt::MakeWriter;

/// More than this does not wait: whoever reads the log has stopped.
const MOST: usize = 16 << 20;
/// So long somebody who writes himself waits for the thread that is at it. (It may have ended, or stand still for good.)
const PATIENCE: Duration = Duration::from_millis(500);

/// Where lines go, and those not written yet.
pub(crate) struct Behind {
    to: Mutex<Box<dyn Write + Send>>,
    waits: Mutex<Vec<u8>>,
    more: Condvar,
    /// A thread writes them.
    goes: AtomicBool,
}

static ALL: Mutex<Vec<&'static Behind>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The lock, unless it takes too long.
fn patient<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    let began = Instant::now();
    loop {
        match m.try_lock() {
            Ok(held) => return Some(held),
            Err(TryLockError::Poisoned(held)) => return Some(held.into_inner()),
            Err(TryLockError::WouldBlock) if began.elapsed() >= PATIENCE => return None,
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

impl Behind {
    /// One for the whole of the program.
    pub(crate) fn new(to: impl Write + Send + 'static) -> &'static Behind {
        let new: &'static Behind = Box::leak(Box::new(Behind { to: Mutex::new(Box::new(to)), waits: Mutex::default(), more: Condvar::new(), goes: AtomicBool::new(false) }));
        lock(&ALL).push(new);
        new
    }

    /// Writes what waits, in its order: whoever writes holds `to` from before it takes the lines.
    fn write_out(&self) {
        let Some(mut to) = patient(&self.to) else { return };
        let Some(lines) = patient(&self.waits).map(|mut waits| std::mem::take(&mut *waits)) else { return };
        let _ = to.write_all(&lines).and_then(|()| to.flush());
    }

    fn work(&self) {
        loop {
            drop(self.more.wait_while(lock(&self.waits), |waits| waits.is_empty()));
            self.write_out();
        }
    }
}

/// For one line.
pub(crate) struct Line {
    to: &'static Behind,
    at_once: bool,
}

impl Write for Line {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        {
            let mut waits = lock(&self.to.waits);
            if waits.len() + bytes.len() <= MOST {
                waits.extend_from_slice(bytes);
            }
        }
        if self.at_once || !self.to.goes.load(Relaxed) { self.to.write_out() } else { self.to.more.notify_one() }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for &'static Behind {
    type Writer = Line;

    fn make_writer(&'a self) -> Line {
        Line { to: self, at_once: false }
    }

    fn make_writer_for(&'a self, of: &Metadata<'_>) -> Line {
        Line { to: self, at_once: *of.level() <= Level::WARN }
    }
}

/// From now on lines are written behind whoever says them.
pub fn go() {
    for &of in lock(&ALL).iter() {
        if !of.goes.load(Relaxed) {
            of.goes.store(std::thread::Builder::new().name("log".into()).spawn(move || of.work()).is_ok(), Relaxed);
        }
    }
}

/// From now on whoever says something writes it himself again: the other threads are about to end.
pub fn stop() {
    if let Some(all) = patient(&ALL) {
        all.iter().for_each(|of| of.goes.store(false, Relaxed));
    }
    written();
}

/// Everything said so far is written when this comes back. For whoever ends the program, or reports why it ends.
pub fn written() {
    if let Some(all) = patient(&ALL) {
        all.iter().for_each(|of| of.write_out());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Takes its time with every write.
    struct Slow(Arc<Mutex<Vec<u8>>>, Duration);

    impl Write for Slow {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            std::thread::sleep(self.1);
            lock(&self.0).extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn who_says_something_does_not_wait_for_the_file() {
        const SLOW: Duration = Duration::from_millis(60);
        let there = Arc::new(Mutex::new(Vec::new()));
        let to = Behind::new(Slow(there.clone(), SLOW));
        let say = |text: &str, at_once| {
            let began = Instant::now();
            Line { to, at_once }.write_all(text.as_bytes()).unwrap();
            began.elapsed()
        };
        let read = || String::from_utf8(lock(&there).clone()).unwrap();
        // Before it goes a line is there when it is said.
        assert!(say("a", false) >= SLOW);
        assert_eq!(read(), "a");
        go();
        let took: Duration = ["b", "c", "d"].map(|text| say(text, false)).iter().sum();
        assert!(took < SLOW, "{took:?}");
        // A warning is there at once, behind what was said before it.
        say("e", true);
        assert_eq!(read(), "abcde");
        say("f", false);
        written();
        assert_eq!(read(), "abcdef");
        // And by itself.
        say("g", false);
        let began = Instant::now();
        while read() != "abcdefg" && began.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(read(), "abcdefg");
    }
}
