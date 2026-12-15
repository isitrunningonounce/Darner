//! Darner's texture no-wait (`DARNER_TEXTURE_NO_WAIT`; F1 > Memory > Texture
//! no wait), on the base's one read of title memory (`crate::safecopy`
//! `read`, which every reader of ours goes through, textures among them).
//!
//! A read in place holds the title's memory still
//! (`crate::watch::title_memory_reading`): the runtime takes it alone while
//! it changes a mapping, and while the world streams in it remaps all the
//! time. In Darner every texture refresh waited for it, and that wait was
//! the whole of the frame lines' seconds of "textures" (1,345 of 1,381 ms;
//! 3,630 of 3,708). With the switch on, a read that finds the runtime
//! remapping does not wait: it reads through the kernel, which needs no
//! lock and fails where a page is not there (the reader then reads again
//! later). The base's reads have always done so: on is its own behaviour
//! and Darner's default.
//!
//! `DARNER_TEXTURE_NO_WAIT=0` (off): a read waits for the change over its
//! bytes to end and then reads in place, as Darner's refreshes did with the
//! switch off. The wait is bounded ([`WAIT_MOST`]): past it, or on the
//! thread that is changing the mapping itself, the read goes through the
//! kernel as with the switch on, so a reader never waits on a thread that
//! waits on it.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The longest a read waits with the switch off before it goes through the
/// kernel (a mapping change takes microseconds to a few milliseconds).
const WAIT_MOST: Duration = Duration::from_millis(100);

/// Whether reads go on without waiting for a remap: on unless
/// `DARNER_TEXTURE_NO_WAIT=0`.
pub(crate) fn on() -> bool {
    static ON: darner_core::live::Live<bool> = darner_core::live::Live::new(|| {
        let on = on_from(std::env::var("DARNER_TEXTURE_NO_WAIT").ok().as_deref());
        if !on {
            tracing::info!("reads of title memory wait for a remap to end (DARNER_TEXTURE_NO_WAIT=0)");
        }
        on
    });
    ON.get()
}

fn on_from(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// For a read in place of title memory `[at, at + len)`: what holds the
/// mapping still, or `None` while the runtime changes it (the caller reads
/// through the kernel). With the switch off, waits up to [`WAIT_MOST`]
/// for the change to end first.
pub(crate) fn reading(at: usize, len: usize) -> Option<crate::watch::Reading> {
    if let Some(held) = crate::watch::title_memory_reading_now(at, len) {
        return Some(held);
    }
    if on() || crate::watch::this_thread_remapping() {
        return None;
    }
    wait_for(WAIT_MOST, || crate::watch::title_memory_reading_now(at, len))
}

/// Asks `try_now` until it gives something or `most` has passed.
fn wait_for<T>(most: Duration, mut try_now: impl FnMut() -> Option<T>) -> Option<T> {
    let began = Instant::now();
    let mut spins = 0u32;
    loop {
        if let Some(got) = try_now() {
            return Some(got);
        }
        if began.elapsed() >= most {
            return None;
        }
        spins += 1;
        if spins < 64 {
            std::thread::yield_now();
        } else {
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn on_unless_0() {
        assert!(on_from(None));
        assert!(on_from(Some("1")));
        assert!(on_from(Some("")));
        assert!(!on_from(Some("0")));
        assert!(!on_from(Some(" 0 ")));
    }

    #[test]
    fn a_wait_ends_when_the_change_ends() {
        // Another thread ends "the change" after a few milliseconds.
        let done = Arc::new(AtomicBool::new(false));
        let ender = {
            let done = done.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(5));
                done.store(true, Ordering::Release);
            })
        };
        let got = wait_for(Duration::from_secs(5), || done.load(Ordering::Acquire).then_some(7));
        ender.join().unwrap();
        assert_eq!(got, Some(7));
    }

    #[test]
    fn a_wait_is_bounded() {
        let began = Instant::now();
        assert_eq!(wait_for(Duration::from_millis(20), || None::<()>), None);
        assert!(began.elapsed() >= Duration::from_millis(20));
        assert!(began.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn reads_and_changes_meet_through_the_spans() {
        // A remap held over a range on another thread: a read there gets
        // nothing at once, and once the remap ends it gets its hold.
        let at = 0x7fe0_0000_0000usize;
        let (tx, rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let remapper = std::thread::spawn(move || {
            let held = crate::watch::title_memory_remapping(at, 0x1_0000);
            assert!(crate::watch::this_thread_remapping());
            tx.send(()).unwrap();
            go_rx.recv().unwrap();
            drop(held);
            assert!(!crate::watch::this_thread_remapping());
        });
        rx.recv().unwrap();
        assert!(!crate::watch::this_thread_remapping());
        assert!(crate::watch::title_memory_reading_now(at, 0x1000).is_none());
        go_tx.send(()).unwrap();
        let got = wait_for(Duration::from_secs(5), || crate::watch::title_memory_reading_now(at, 0x1000));
        assert!(got.is_some());
        drop(got);
        remapper.join().unwrap();
    }
}
