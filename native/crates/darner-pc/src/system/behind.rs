//! How long the game's threads that stand behind the others wait for a processor, for the log (docs/PC_SYSTEM.md, "Threads").
//!
//! The thread that loads the streamed world stands there. With all processors busy it is ready and does not run, and then the world comes late
//! though no read does. Windows does not say how long a thread stood ready. So one of ours stands as high as those of the game's, wants to run
//! every so often, and sees how late it does.
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};

use crate::render::meanwhile::Meanwhile;

/// How often it wants to run. (Hardly any work: fifty times a second, a few microseconds each.)
const EVERY: Duration = Duration::from_millis(20);

/// Later than this is no longer what Windows' clock does by itself, a millisecond or two.
const LATE: Duration = Duration::from_millis(10);

/// By how much it was late each time since the last line.
static WAITS: Mutex<Vec<Duration>> = Mutex::new(Vec::new());

/// What this program had of the processors since the last line.
static HAD: Mutex<Meanwhile> = Mutex::new(Meanwhile::new());

/// Whether `DARNER_THREAD_WAITS` asks for it.
fn asked(said: Option<&str>) -> bool {
    said.is_some_and(|said| said.trim() == "1")
}

/// Begins, on a thread that stands at `rank`; only where asked for: with it running, frame generation by our own pacing was 6 % slower on four cores.
pub(super) fn install(rank: i32) {
    if !asked(std::env::var("DARNER_THREAD_WAITS").ok().as_deref()) {
        return;
    }
    let runs = move || {
        // SAFETY: this thread's own priority.
        unsafe { SetThreadPriority(GetCurrentThread(), rank) };
        loop {
            let late = once();
            WAITS.lock().unwrap_or_else(PoisonError::into_inner).push(late);
        }
    };
    if let Err(why) = std::thread::Builder::new().name("pc-behind".into()).spawn(runs) {
        tracing::warn!("threads: nobody sees how long those behind the others wait: {why}");
    }
}

fn once() -> Duration {
    let since = Instant::now();
    std::thread::sleep(EVERY);
    since.elapsed().saturating_sub(EVERY)
}

/// For the log; nothing before it has run.
pub(super) fn line() -> Option<String> {
    let waits = std::mem::take(&mut *WAITS.lock().unwrap_or_else(PoisonError::into_inner));
    let had = HAD.lock().unwrap_or_else(PoisonError::into_inner).frame();
    let said = said(waits)?;
    Some(had.map_or_else(|| said.clone(), |had| format!("{said}; {had}")))
}

fn said(mut waits: Vec<Duration>) -> Option<String> {
    waits.sort_unstable();
    let longest = waits.last()?;
    let ms = |wait: &Duration| wait.as_secs_f64() * 1000.0;
    let late = waits.iter().filter(|&&wait| wait >= LATE).count();
    Some(format!(
        "threads behind the others ran {:.1} ms late (half of {} times; 9 of 10 {:.1}, the longest {:.1}), {late} times {} ms or more",
        ms(&waits[waits.len() / 2]),
        waits.len(),
        ms(&waits[waits.len() * 9 / 10]),
        ms(longest),
        LATE.as_millis(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thread_runs_only_where_asked_for() {
        assert!(!super::asked(None) && !super::asked(Some("0")) && !super::asked(Some("")) && super::asked(Some(" 1 ")));
    }

    #[test]
    fn what_it_says_is_how_late_they_ran() {
        assert_eq!(said(Vec::new()), None, "it has not run yet");
        let waits = [1, 250, 1, 2, 1, 12, 1, 1, 3, 1].map(Duration::from_millis);
        let line = "threads behind the others ran 1.0 ms late (half of 10 times; 9 of 10 250.0, the longest 250.0), 2 times 10 ms or more";
        assert_eq!(said(waits.to_vec()).as_deref(), Some(line));
        assert!(said(vec![Duration::from_micros(400)]).unwrap().ends_with("0 times 10 ms or more"));
    }

    #[test]
    fn a_turn_is_not_over_before_its_time() {
        let since = Instant::now();
        let late = once();
        assert!(since.elapsed() >= EVERY && late <= since.elapsed() - EVERY);
    }
}
