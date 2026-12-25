//! What compiling takes of the PC's memory, and an end to it before the PC stands still (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! A driver's compiler can take memory over a single program until there is none left. Windows then puts away what everybody else has, and nothing on
//! the PC answers any more, for minutes. Nobody can stop a compiler but by ending its process. So the process that compiles looks at itself, and ends as
//! one that crashed does when most of the PC's memory is its own and little is left. Whoever started it goes on from there ([`super::broken`]): what was
//! in hand is made alone, and what does it again alone is left out from then on.
//!
//! In play the same can come from a pipeline that was not made before. How much memory the game itself has says nothing there, so what counts is one
//! program the driver has been at for far longer than any takes, and how much has come since it began ([`guard`]). That pipeline is then left out from
//! the next start on, and the game begins again by itself.
use std::sync::Weak;
use std::time::Duration;

use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use super::broken::Broken;
use super::compiled::Name;
use crate::system::gone;

/// Windows' own error for a process that finds no memory: one of those for which another process goes on.
const NO_MEMORY: u32 = 0xc000_0017;
const LOOK: Duration = Duration::from_millis(100);
/// With less than this to give (memory and page file), Windows soon refuses it to everybody.
const PROMISE: u64 = 2 << 30;
/// This much is a compiler that finds no end, however much the PC has: 4,000 of the engine's pipelines on 14 threads take 1.2 GB at the most.
const ENDLESS: u64 = 16 << 30;

/// In play: how often to look, how long a program takes that the driver is never done with (the longest of 1,043 that players' draws waited for was
/// there after 3.3 s), and how much has to have come meanwhile.
const LOOK_IN_PLAY: Duration = Duration::from_secs(1);
const NEVER_DONE: Duration = Duration::from_secs(60);
const MUCH: u64 = 4 << 30;

/// Bytes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Memory {
    /// What this process alone has, in the PC's memory or put away.
    pub(super) own: u64,
    /// The PC's, all of it and what is free.
    all: u64,
    free: u64,
    /// What Windows can still give.
    promise: u64,
}

impl Memory {
    pub(super) fn now() -> Option<Memory> {
        let mut own = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        // SAFETY: questions about this process and the system; both structures say how large they are.
        unsafe {
            if !K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut own).cast::<PROCESS_MEMORY_COUNTERS>(), own.cb).as_bool() {
                return None;
            }
            let mut all: MEMORYSTATUSEX = std::mem::zeroed();
            all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            let known = GlobalMemoryStatusEx(&mut all) != 0;
            known.then_some(Memory { own: own.PrivateUsage as u64, all: all.ullTotalPhys, free: all.ullAvailPhys, promise: all.ullAvailPageFile })
        }
    }

    /// This process has far more than it ever needs, or it fills the PC and that is nearly full. (Where others fill it, an end of this one would not
    /// help for long.)
    pub(super) fn is_too_much(&self) -> bool {
        self.own >= ENDLESS || self.own >= self.all / 2 && (self.free < self.all / 8 || self.promise < PROMISE)
    }

    /// So much has come to this process since `before`, over one program, that the PC is nearly full or soon will be.
    fn is_filling(&self, before: u64) -> bool {
        let came = self.own.saturating_sub(before);
        came >= ENDLESS || came >= MUCH && (self.free < self.all / 8 || self.promise < PROMISE)
    }
}

/// What the driver is at in play, and what this process had when it began with that.
#[derive(Default)]
struct Since(Option<(Name, u64)>);

impl Since {
    /// One look: `at` is what the driver has been at for longest ([`Broken::longest`]). Whether that has to end.
    fn looks(&mut self, at: Option<(Name, Duration)>, now: Memory) -> bool {
        let Some((name, long)) = at else {
            self.0 = None;
            return false;
        };
        let before = self.0.filter(|(of, _)| *of == name).map_or(now.own, |(_, before)| before);
        self.0 = Some((name, before));
        long >= NEVER_DONE && now.is_filling(before)
    }
}

/// Looks on for as long as `of` is there. `ends` is called once, when one program fills the PC: with whether the next start will leave it out.
pub(super) fn guard<T: Send + Sync + 'static>(of: Weak<T>, broken: fn(&T) -> Option<&Broken>, ends: fn(bool)) {
    let look = move || {
        let mut since = Since::default();
        loop {
            std::thread::sleep(LOOK_IN_PLAY);
            let Some(all) = of.upgrade() else { return };
            let Some(broken) = broken(&all) else { return };
            let longest = broken.longest();
            let Some(now) = Memory::now() else { continue };
            if !since.looks(longest.as_ref().map(|(name, _, long)| (*name, *long)), now) {
                continue;
            }
            let Some((name, programs, long)) = longest else { continue };
            let [own, all, free] = [now.own, now.all, now.free].map(|bytes| bytes >> 20);
            tracing::error!(
                "PC renderer: the driver's compiler has been at {name:032x} {programs} for {:.0} s and finds no end. This process has {own} MiB of this PC's \
                 {all} by now, {free} are free. The game ends before the PC stands still, and that pipeline is left out from the next start on",
                long.as_secs_f64()
            );
            return ends(broken.add(name, &programs));
        }
    };
    if let Err(why) = std::thread::Builder::new().name("pc-memory".into()).spawn(look) {
        tracing::warn!("PC renderer: nobody looks at what compiling takes of the memory in play: {why}");
    }
}

/// From now on this process ends when `too_much` says so of its memory.
pub(super) fn watch(too_much: impl Fn(&Memory) -> bool + Send + 'static) {
    let look = move || {
        // SAFETY: this thread. (Its look is short, and has to come through where all others compile.)
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
        loop {
            std::thread::sleep(LOOK);
            let Some(now) = Memory::now().filter(|now| too_much(now)) else { continue };
            let [own, all, free, promise] = [now.own, now.all, now.free, now.promise].map(|bytes| bytes >> 20);
            tracing::warn!(
                "PC renderer: the driver's compiler has taken {own} MiB of this PC's {all}, {free} are free and Windows can give {promise}: this process ends \
                 before the PC stands still"
            );
            gone(NO_MEMORY);
        }
    };
    if let Err(why) = std::thread::Builder::new().name("pc-memory".into()).spawn(look) {
        tracing::warn!("PC renderer: nobody looks at what compiling takes of the memory: {why}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_ends_only_where_it_fills_the_pc_itself() {
        const GB: u64 = 1 << 30;
        let too_much = |own, free, promise| Memory { own: own * GB, all: 16 * GB, free: free * GB, promise: promise * GB }.is_too_much();
        assert!(too_much(12, 1, 8) && too_much(8, 1, 8));
        // There is room left, for the PC and in the page file.
        assert!(!too_much(12, 3, 8) && !too_much(9, 2, 2));
        // The page file is as good as full, whatever is free now.
        assert!(too_much(9, 4, 1));
        // Another program has it.
        assert!(!too_much(3, 1, 1) && !too_much(7, 0, 0));
        // A PC with much more is not filled first.
        let large = |own| Memory { own: own * GB, all: 128 * GB, free: 90 * GB, promise: 100 * GB }.is_too_much();
        assert!(large(16) && !large(15));
    }

    /// In play: neither a long compile alone nor a game that grows is a reason, and what the game had before does not count.
    #[test]
    fn in_play_only_a_program_without_an_end_that_fills_the_pc_counts() {
        const GB: u64 = 1 << 30;
        let has = |own, free| Memory { own: own * GB, all: 32 * GB, free: free * GB, promise: 20 * GB };
        let at = |name, seconds| Some((name, Duration::from_secs(seconds)));
        let mut since = Since::default();
        assert!(!since.looks(None, has(9, 1)) && !since.looks(at(5, 1), has(10, 20)));
        assert!(!since.looks(at(5, 59), has(25, 1)), "it may still come to an end");
        assert!(!since.looks(at(5, 61), has(13, 1)) && !since.looks(at(5, 61), has(20, 5)));
        assert!(since.looks(at(5, 61), has(14, 3)));
        // Another one has it in front now: what came before that is not its doing.
        assert!(!since.looks(at(6, 61), has(20, 1)) && !since.looks(at(6, 62), has(23, 1)) && since.looks(at(6, 63), has(24, 1)));
        // Nothing is being compiled, and then the first one again.
        assert!(!since.looks(None, has(30, 1)) && !since.looks(at(6, 70), has(30, 1)));
        // On a PC with much more it does not wait until that is full.
        let large = |own| Memory { own: own * GB, all: 128 * GB, free: 90 * GB, promise: 100 * GB };
        let mut since = Since::default();
        assert!(!since.looks(at(7, 1), large(10)) && !since.looks(at(7, 90), large(25)) && since.looks(at(7, 99), large(26)));
    }

    #[test]
    fn it_knows_its_own() {
        let before = Memory::now().unwrap();
        assert!(before.own > 0 && before.free <= before.all && before.all > 0 && before.promise > 0);
        // (Asked for and not touched: that counts, and costs the PC nothing.)
        let more = std::hint::black_box(Vec::<u8>::with_capacity(512 << 20));
        assert!(Memory::now().unwrap().own >= before.own + (256 << 20));
        drop(more);
    }
}
