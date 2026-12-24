//! How evenly the pictures of frame generation come: the card's own clock at the end of each one's list. The log says it now and then, as the frames'
//! figures count the engine's alone, and a picture that comes right behind the one before is worth nothing to the eye.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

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
    /// Ticks a millisecond.
    ticks: f64,
    next: usize,
    /// The place of a time, and the signal behind the list that writes it.
    waiting: VecDeque<(usize, u64)>,
    last: Option<u64>,
    /// Milliseconds from one picture to the next.
    gaps: Vec<f64>,
    said: Instant,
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
            let ticks = queue.GetTimestampFrequency()? as f64 / 1000.0;
            Ok(Even { heap, back, at: at.cast(), ticks, next: 0, waiting: VecDeque::new(), last: None, gaps: Vec::new(), said: Instant::now() })
        }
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
        self.waiting.push_back((i, until));
    }

    fn read(&mut self, done: u64) {
        while let Some(&(i, _)) = self.waiting.front().filter(|&&(_, until)| until <= done) {
            self.waiting.pop_front();
            // SAFETY: within the mapped buffer; the list that wrote it has run.
            let at = unsafe { self.at.add(i).read_volatile() };
            if let Some(last) = self.last.replace(at) {
                let gap = at.saturating_sub(last) as f64 / self.ticks;
                if gap < APART {
                    self.gaps.push(gap);
                }
            }
        }
        if self.said.elapsed() >= EVERY {
            self.said = Instant::now();
            if let Some(line) = said(&mut self.gaps) {
                tracing::info!("frame generation: {line}");
            }
            self.gaps.clear();
        }
    }

    /// How far apart they came, in milliseconds.
    #[cfg(test)]
    pub(super) fn gaps(&self) -> &[f64] {
        &self.gaps
    }

    /// The next picture does not follow the last one (none were made in between).
    pub(super) fn anew(&mut self) {
        self.waiting.clear();
        self.last = None;
    }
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
    fn pairs_are_told_from_even_steps() {
        let line = |gaps: &[f64]| said(&mut gaps.repeat(20)).unwrap();
        assert!(line(&[13.0, 13.4]).ends_with("0 of 100 came less than half a step behind the one before"));
        let pairs = line(&[2.0, 24.4]);
        assert!(pairs.contains("13.2 ms apart") && pairs.contains("less than 2.0 ms") && pairs.contains("; 50 of 100"), "{pairs}");
        assert_eq!(said(&mut [5.0; 19]), None);
    }
}
