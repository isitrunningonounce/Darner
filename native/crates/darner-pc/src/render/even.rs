//! How evenly the pictures of frame generation come: each one's time is when it was handed to Windows, or when the card was through with it if that was
//! later (its own clock at the end of the picture's list, laid beside the processor's). The log says it now and then, as the frames'
//! figures count the engine's alone, and a picture that comes right behind the one before is worth nothing to the eye.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// Pictures on their way at the most whose times are asked for; more than the window ever has.
const PLACES: usize = 32;
/// How often it is said.
const EVERY: Duration = Duration::from_secs(10);
/// Longer than this apart, something else happened (a load, a menu): not counted.
const APART: f64 = 200.0;

pub(super) struct Even {
    heap: ID3D12QueryHeap,
    back: ID3D12Resource,
    at: *const u64,
    queue: ID3D12CommandQueue,
    /// Ticks a millisecond, the card's and the processor's, and a moment as both of them have it.
    ticks: [f64; 2],
    both: [u64; 2],
    next: usize,
    waiting: VecDeque<Shown>,
    last: Option<f64>,
    /// Milliseconds from one picture to the next.
    gaps: Vec<f64>,
    /// How many of them the card was not through with when they were handed over.
    late: usize,
    /// How long Windows and the driver kept each picture's present, in milliseconds.
    kept: Vec<f64>,
    said: Instant,
}

/// A picture whose list is on its way.
struct Shown {
    /// The place of the card's time, and the signal behind the list that writes it.
    place: usize,
    until: u64,
    /// When it was handed to Windows, by the processor's clock. (One that was drawn and then left out never is.)
    given: Option<i64>,
}

// SAFETY: the memory is the buffer's, mapped for as long as it lives, and only read behind the window's lock.
unsafe impl Send for Even {}

impl Even {
    pub(super) fn new(device: &ID3D12Device, queue: &ID3D12CommandQueue) -> windows::core::Result<Even> {
        let bytes = PLACES as u64 * 8;
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let (mut heap, mut back, mut at) = (None, None, std::ptr::null_mut());
        // SAFETY: plain creations; the descriptions live for the calls, and a buffer for reading back may stay mapped.
        unsafe {
            device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: PLACES as u32, NodeMask: 0 }, &mut heap)?;
            let place = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
            device.CreateCommittedResource(&place, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)?;
            let gone = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
            let (heap, back): (ID3D12QueryHeap, ID3D12Resource) = (heap.ok_or_else(gone)?, back.ok_or_else(gone)?);
            back.Map(0, None, Some(&mut at))?;
            // (Neither of these fails on any Windows there is.)
            let mut second = 0;
            QueryPerformanceFrequency(&mut second);
            let ticks = [queue.GetTimestampFrequency()? as f64 / 1000.0, second as f64 / 1000.0];
            let mut even = Even {
                heap,
                back,
                at: at.cast(),
                queue: queue.clone(),
                ticks,
                both: [0; 2],
                next: 0,
                waiting: VecDeque::new(),
                last: None,
                gaps: Vec::new(),
                late: 0,
                kept: Vec::new(),
                said: Instant::now(),
            };
            even.compares()?;
            Ok(even)
        }
    }

    /// Asks for the moment both clocks have.
    fn compares(&mut self) -> windows::core::Result<()> {
        let [mut card, mut own] = [0; 2];
        // SAFETY: a plain question.
        unsafe { self.queue.GetClockCalibration(&mut card, &mut own)? };
        self.both = [card, own];
        Ok(())
    }

    /// Behind what draws a picture in `list`, which is open and whose signal will be `until`; `done`: the card's last one.
    pub(super) fn mark(&mut self, list: &ID3D12GraphicsCommandList7, until: u64, done: u64) {
        self.read(done);
        if self.waiting.len() >= PLACES {
            return;
        }
        let i = self.next;
        self.next = (i + 1) % PLACES;
        // SAFETY: an open list; the place is one no list on its way writes, and both live as long as the window, whose end waits for the card.
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, i as u32);
            list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, i as u32, 1, &self.back, i as u64 * 8);
        }
        self.waiting.push_back(Shown { place: i, until, given: None });
    }

    /// The picture whose list has the signal `until` was handed to Windows now; its present `took` so long.
    pub(super) fn given(&mut self, until: u64, took: Duration) {
        self.kept.push(took.as_secs_f64() * 1000.0);
        let mut now = 0;
        // SAFETY: a plain question.
        unsafe { QueryPerformanceCounter(&mut now) };
        if let Some(shown) = self.waiting.iter_mut().rfind(|shown| shown.until == until) {
            shown.given = Some(now);
        }
    }

    fn read(&mut self, done: u64) {
        while let Some(shown) = self.waiting.front().filter(|shown| shown.until <= done) {
            let (place, given) = (shown.place, shown.given);
            // (The last one is through, and waits for its time.)
            if given.is_none() && self.waiting.len() == 1 {
                break;
            }
            self.waiting.pop_front();
            let Some(given) = given else { continue };
            // SAFETY: within the mapped buffer; the list that wrote it has run.
            let through = unsafe { self.at.add(place).read_volatile() };
            let [through, given] = [(through.wrapping_sub(self.both[0]) as i64, self.ticks[0]), (given - self.both[1] as i64, self.ticks[1])].map(|(n, ticks)| n as f64 / ticks);
            self.late += usize::from(through > given);
            let at = through.max(given);
            if let Some(last) = self.last.replace(at) {
                let gap = (at - last).max(0.0);
                if gap < APART {
                    self.gaps.push(gap);
                }
            }
        }
        if self.said.elapsed() >= EVERY {
            self.said = Instant::now();
            if let Some(line) = said(&mut self.gaps) {
                tracing::info!("frame generation: {line}; the card was not through with {} when their time came{}", self.late, kept(&self.kept));
            }
            self.gaps.clear();
            self.kept.clear();
            self.late = 0;
            // (The clocks drift. If this fails the old moment stays.)
            if self.compares().is_ok() {
                self.last = None;
            }
        }
    }

    /// How far apart they came, in milliseconds.
    #[cfg(test)]
    pub(super) fn gaps(&self) -> &[f64] {
        &self.gaps
    }

    #[cfg(test)]
    pub(super) fn late(&self) -> usize {
        self.late
    }

    /// The next picture does not follow the last one (none were made in between).
    pub(super) fn anew(&mut self) {
        self.waiting.clear();
        self.last = None;
    }
}

/// What the presents themselves took. (A limit on the pictures that is not ours, of the driver or of a program beside the game, holds the presents. It
/// counts the generated ones too: one of 30 left a player with 4x eight frames a second of the engine's, and nothing in the log said why.)
fn kept(all: &[f64]) -> String {
    let Some(longest) = all.iter().copied().reduce(f64::max) else { return String::new() };
    let mean = all.iter().sum::<f64>() / all.len() as f64;
    format!("; Windows and the driver kept each for {mean:.1} ms on the average, {longest:.1} at the longest")
}

/// None: too few to say.
fn said(gaps: &mut [f64]) -> Option<String> {
    if gaps.len() < 20 {
        return None;
    }
    let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
    let close = gaps.iter().filter(|&&gap| gap < mean / 2.0).count() * 100 / gaps.len();
    gaps.sort_by(f64::total_cmp);
    let at = |part: usize| gaps[(gaps.len() - 1) * part / 100];
    Some(format!(
        "{} pictures shown, {mean:.1} ms apart on the average; one in ten after less than {:.1} ms, one in ten after more than {:.1}; {close} of 100 came less than half a step behind the one before",
        gaps.len(),
        at(10),
        at(90)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presents_that_are_held_back_are_told_of() {
        assert_eq!(kept(&[0.2, 30.0, 32.8]), "; Windows and the driver kept each for 21.0 ms on the average, 32.8 at the longest");
        assert_eq!(kept(&[]), "");
    }

    #[test]
    fn pairs_are_told_from_even_steps() {
        let line = |gaps: &[f64]| said(&mut gaps.repeat(20)).unwrap();
        assert!(line(&[13.0, 13.4]).ends_with("0 of 100 came less than half a step behind the one before"));
        let pairs = line(&[2.0, 24.4]);
        assert!(pairs.contains("13.2 ms apart") && pairs.contains("less than 2.0 ms") && pairs.contains("; 50 of 100"), "{pairs}");
        assert_eq!(said(&mut [5.0; 19]), None);
    }
}
