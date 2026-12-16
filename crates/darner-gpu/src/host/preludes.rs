//! `DARNER_WDDM_BATCH` (on by default, `0` turns it off): the lists of the layer's own that
//! [`Host::texture_send`] closes for the graphics queue (the mip handles' copies,
//! [`Host::mips_send`], and the texture events' uploads, [`Host::texture_drain`]) go to the
//! queue in one `ExecuteCommandLists` call at the end of the texture events' drain, in the
//! order they were closed, instead of one call each: one kernel submission and one clock
//! signal instead of two. Nothing but a queue wait is put on that queue between them (the
//! texture events' order behind a compute flight, which then also holds the mip copies
//! back: later, never earlier), so the order on the card stays as it was.
//!
//! The title objects' uploads ([`Host::object_send`]) are not batched, and the held lists
//! are not put in front of the title's own submission: other sends to the graphics queue are
//! made between those.
//!
//! [`Host::texture_send`]: super::Host::texture_send
//! [`Host::mips_send`]: super::Host::mips_send
//! [`Host::texture_drain`]: super::Host::texture_drain
//! [`Host::object_send`]: super::Host::object_send

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{ID3D12CommandList, ID3D12CommandQueue};

/// Whether `DARNER_WDDM_BATCH` is on (unless `0` or `off`); logged once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    crate::perf_flags::env_bool(&ON, "DARNER_WDDM_BATCH", "the texture events' graphics lists sent in one call")
}

/// `ExecuteCommandLists` calls the batching left out, since the last report.
static SAVED: AtomicU64 = AtomicU64::new(0);

/// Lists of one [`super::Host::texture_send`] held for one call.
#[derive(Default)]
pub(super) struct Preludes {
    held: Vec<Option<ID3D12CommandList>>,
}

impl Preludes {
    /// `list` (closed) to `queue`: held with the switch on, else sent now.
    /// Whether it was sent now (the caller's clock signal then follows).
    ///
    /// # Safety
    ///
    /// As `ExecuteCommandLists`: a closed list of `queue`'s type.
    pub(super) unsafe fn send(&mut self, queue: &ID3D12CommandQueue, list: ID3D12CommandList) -> bool {
        if on() {
            self.held.push(Some(list));
            return false;
        }
        // SAFETY: the caller's.
        unsafe { queue.ExecuteCommandLists(&[Some(list)]) };
        true
    }

    /// The held lists to `queue` in one call; whether any went.
    ///
    /// # Safety
    ///
    /// As [`Preludes::send`], for every held list.
    pub(super) unsafe fn flush(&mut self, queue: &ID3D12CommandQueue) -> bool {
        if self.held.is_empty() {
            return false;
        }
        // SAFETY: the caller's.
        unsafe { queue.ExecuteCommandLists(&self.held) };
        SAVED.fetch_add(self.held.len() as u64 - 1, Relaxed);
        self.held.clear();
        true
    }
}

impl Drop for Preludes {
    fn drop(&mut self) {
        debug_assert!(self.held.is_empty(), "DARNER_WDDM_BATCH: held lists dropped unsent");
    }
}

/// Called once a second with that second's `frames`: every 30 s, with the
/// switch on, a DEBUG line with the calls left out per frame.
pub(crate) fn report(frames: f64) {
    if !on() {
        return;
    }
    static SPAN: std::sync::Mutex<Option<(std::time::Instant, f64)>> = std::sync::Mutex::new(None);
    let mut span = SPAN.lock().unwrap_or_else(|e| e.into_inner());
    let (since, total) = span.get_or_insert_with(|| (std::time::Instant::now(), 0.0));
    *total += frames;
    if since.elapsed().as_secs() < 30 {
        return;
    }
    let saved = SAVED.swap(0, Relaxed);
    tracing::debug!(
        "DARNER_WDDM_BATCH: {:.2} ExecuteCommandLists calls a frame left out over the last 30 s",
        saved as f64 / total.max(1.0)
    );
    *span = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_batch_sends_nothing_and_drops_quietly() {
        let p = Preludes::default();
        assert!(p.held.is_empty());
        drop(p);
    }
}
