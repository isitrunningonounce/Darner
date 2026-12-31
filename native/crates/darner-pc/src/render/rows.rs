//! Rows of a texture for the title's processor where they lie in streamed memory ("What the processor reads" in docs/PC_RENDER.md).
//!
//! Elsewhere the card writes them into the title's memory itself ([`super::textures::InPlace::show`]). Streamed memory would have to be opened for that
//! by its address, and what was opened so stays the process's for good: when the engine gives such pages back, Windows does not take them. So the
//! card writes into a buffer of ours that the processor reads, and once it is through with the list, the rows go from there to where the title looks,
//! before the title's own word says that the list is done.
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use windows::Win32::Graphics::Direct3D12::{D3D12_HEAP_TYPE_READBACK, ID3D12Device, ID3D12Resource};

use super::sheet;
use super::textures::Tex;
use crate::d3d::err;

/// A copy into a buffer of ours that a list has in it.
struct Way {
    tex: Arc<Tex>,
    back: ID3D12Resource,
}

/// By the number of the list ([`super::recorder::Open::number`]).
#[derive(Default)]
pub(crate) struct ByWay {
    lists: Mutex<HashMap<usize, Vec<Way>>>,
    /// Rows that came to the title, their bytes, and those that found no memory there any more.
    came: AtomicU64,
    bytes: AtomicU64,
    lost: AtomicU64,
}

// SAFETY: buffers of Direct3D's, which any thread may use.
unsafe impl Send for ByWay {}
// SAFETY: as above.
unsafe impl Sync for ByWay {}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ByWay {
    /// A buffer the card may write `t`'s rows into, for list `number`: one the texture had before, or a new one.
    pub(super) fn begin(&self, device: &ID3D12Device, number: usize, t: &Arc<Tex>) -> Result<ID3D12Resource, String> {
        let p = t.in_place.as_ref().ok_or("rows of a texture that has none")?;
        let back = match lock(&p.spare).pop() {
            Some(back) => back,
            None => sheet::buffer(device, p.rows.bytes, D3D12_HEAP_TYPE_READBACK)?,
        };
        lock(&self.lists).entry(number).or_default().push(Way { tex: t.clone(), back: back.clone() });
        Ok(back)
    }

    /// The card is through with a list: what it wrote goes to the title. (Called before the title hears of it.)
    pub(super) fn landed(&self, number: usize) {
        // (Mostly there is none. Not under the lock: others record meanwhile.)
        let Some(ways) = lock(&self.lists).remove(&number) else { return };
        for Way { tex, back } in ways {
            match tex.in_place.as_ref().map(|p| p.bring(&back)) {
                Some(Ok(0)) | None => {}
                Some(Ok(bytes)) => {
                    self.came.fetch_add(1, Relaxed);
                    self.bytes.fetch_add(bytes, Relaxed);
                }
                Some(Err(why)) => {
                    if self.lost.fetch_add(1, Relaxed) == 0 {
                        tracing::warn!("PC renderer: rows for the processor did not get to streamed memory (counted from here on): {why}: {:?}", tex.title);
                    }
                }
            }
            if let Some(p) = &tex.in_place {
                lock(&p.spare).push(back);
            }
        }
    }

    /// The list never ran.
    pub(super) fn wasted(&self, number: usize) {
        lock(&self.lists).remove(&number);
    }

    /// For the log: how many rows came, their bytes, and how many found no memory.
    pub(super) fn counted(&self) -> [u64; 3] {
        [&self.came, &self.bytes, &self.lost].map(|n| n.load(Relaxed))
    }

    #[cfg(test)]
    pub(super) fn waiting(&self) -> Vec<usize> {
        lock(&self.lists).keys().copied().collect()
    }
}

/// `count` rows of `row` bytes, `pitch` apart, from the buffer to the same places behind `address`. Between two rows nothing is written.
///
/// # Safety
/// Whoever has the memory at `address` keeps it for the call: the engine has the texture ([`super::textures::InPlace::bring`]).
pub(super) unsafe fn carry(back: &ID3D12Resource, address: u64, [row, pitch, count]: [u64; 3]) -> Result<u64, String> {
    // (The title's memory comes and goes in whole pages of ours. Windows could be told to write each row and would say if there is no memory, but takes
    // 4 us for that: 22 ms in a frame with 37 such textures.)
    if !super::buffers::readable(address, pitch * (count - 1) + row) {
        return Err("no memory there any more".into());
    }
    let mut from = std::ptr::null_mut::<c_void>();
    // SAFETY: a buffer of our own, which the card is through with.
    unsafe { back.Map(0, None, Some(&mut from)) }.map_err(err("rows that came back"))?;
    // (As one where nothing lies between them.)
    let (len, runs) = if row == pitch { (row * count, 1) } else { (row, count) };
    for y in 0..runs {
        // SAFETY: inside the buffer, and inside the texture's memory (the caller's; just looked).
        unsafe { std::ptr::copy_nonoverlapping(from.cast::<u8>().add((y * pitch) as usize), (address + y * pitch) as *mut u8, len as usize) };
    }
    // SAFETY: mapped above.
    unsafe { back.Unmap(0, None) };
    Ok(len * runs)
}
