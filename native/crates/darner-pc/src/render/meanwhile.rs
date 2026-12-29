//! What the PC did while a frame took long, for the frame's line in the log (`docs/PC_RENDER.md`, "Long frames").
//!
//! Most long frames of players' go to nothing of ours. Then these tell apart what else there is: the engine's own thread at work or waiting
//! ([`super::tick`]), many of its threads at work, another program that has the processors, memory that Windows had taken away and brings back,
//! a lot of reading.
use std::fmt;

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, GetSystemTimes, IO_COUNTERS};

/// Counts since the start: time of all processors together (in 100 ns), and what this program had.
#[derive(Clone, Copy, Default)]
struct Counts {
    ours: u64,
    idle: u64,
    all: u64,
    /// Pages Windows had to put in place for it, from the disk or not.
    pages: u32,
    /// Bytes it read from files.
    read: u64,
}

impl Counts {
    /// (Some microseconds.)
    fn now() -> Option<Counts> {
        let time = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 7];
        let [born, gone, kernel, user, idle, all_kernel, all_user] = &mut t;
        // SAFETY: plain questions about this process and the system, with room for the answers; the memory's structure says how large it is.
        unsafe {
            let own = GetCurrentProcess();
            let mut memory: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            memory.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let mut files: IO_COUNTERS = std::mem::zeroed();
            let known = GetProcessTimes(own, born, gone, kernel, user) != 0
                && GetSystemTimes(idle, all_kernel, all_user) != 0
                && K32GetProcessMemoryInfo(own, &mut memory, memory.cb) != 0
                && GetProcessIoCounters(own, &mut files) != 0;
            // (The kernel's time has the idle time in it.)
            known.then(|| Counts {
                ours: time(t[2]) + time(t[3]),
                idle: time(t[4]),
                all: time(t[5]) + time(t[6]),
                pages: memory.PageFaultCount,
                read: files.ReadTransferCount,
            })
        }
    }
}

/// What there was between two frames.
#[derive(Debug, PartialEq)]
pub(crate) struct Since {
    /// Processors this program kept at work, and all others together.
    ours: f64,
    others: f64,
    processors: usize,
    pages: u32,
    read: u64,
}

impl fmt::Display for Since {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Since { ours, others, processors, pages, read } = self;
        write!(f, "this program had {ours:.1} of {processors} processors and others {others:.1}, {pages} pages were put in place for it, {} MiB read", read >> 20)
    }
}

/// Asked once a frame, or once a line of the log.
#[derive(Default)]
pub(crate) struct Meanwhile(Option<Counts>);

impl Meanwhile {
    pub(crate) const fn new() -> Meanwhile {
        Meanwhile(None)
    }

    /// A frame is over: what there was since the one before it.
    pub(crate) fn frame(&mut self) -> Option<Since> {
        let now = Counts::now()?;
        let before = self.0.replace(now)?;
        between(&before, &now, std::thread::available_parallelism().map_or(1, usize::from))
    }
}

/// None if Windows counted nothing meanwhile (it does so every few milliseconds).
fn between(before: &Counts, now: &Counts, processors: usize) -> Option<Since> {
    let all = now.all.checked_sub(before.all).filter(|&all| all > 0)? as f64;
    let part = |n: u64| (n as f64 / all).min(1.0) * processors as f64;
    let ours = part(now.ours.saturating_sub(before.ours));
    let idle = part(now.idle.saturating_sub(before.idle));
    Some(Since {
        ours,
        others: (processors as f64 - idle - ours).max(0.0),
        processors,
        pages: now.pages.wrapping_sub(before.pages),
        read: now.read.saturating_sub(before.read),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_processors_time_is_ours_others_and_nobodys() {
        let before = Counts { ours: 1_000, idle: 50_000, all: 100_000, pages: u32::MAX - 1, read: 5 << 20 };
        // Of sixteen processors four were ours, two others'.
        let now = Counts { ours: 1_000 + 4_000, idle: 50_000 + 10_000, all: 100_000 + 16_000, pages: 8, read: 12 << 20 };
        let since = between(&before, &now, 16).unwrap();
        assert_eq!(since, Since { ours: 4.0, others: 2.0, processors: 16, pages: 10, read: 7 << 20 });
        assert_eq!(since.to_string(), "this program had 4.0 of 16 processors and others 2.0, 10 pages were put in place for it, 7 MiB read");
        assert_eq!(between(&now, &now, 16), None, "nothing was counted");
    }

    #[test]
    fn pages_somebody_touches_and_time_somebody_works_are_seen() {
        let mut m = Meanwhile::default();
        assert_eq!(m.frame(), None, "the first has none before it");
        let began = std::time::Instant::now();
        let mut pages = vec![0u8; 64 << 20];
        while began.elapsed() < std::time::Duration::from_millis(150) {
            pages.iter_mut().step_by(4096).for_each(|b| *b = b.wrapping_add(1));
        }
        let since = m.frame().unwrap();
        assert!(since.pages >= 1000 && since.ours > 0.3, "{since}");
        assert!(since.ours + since.others <= since.processors as f64 + 0.01, "{since}");
        assert!(pages[4096] > 0);
    }
}
