//! How evenly what one sees moves in the pictures of frame generation. [`super::even`] says how evenly they come; but pictures that come evenly are
//! worth nothing to the eye either if they are nearly alike and everything jumps with the engine's own.
//!
//! Now and then some rows of an engine's picture, of those made behind it and of the engine's next are copied to where the processor reads them, and
//! from each to the next is counted how much changes. Even pictures share that out evenly: at 3x a third each. (A little less between two that were
//! made, which are smoother than the engine's own.)
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::generate::MOST;

/// So many of the engine's frames from one look to the next.
const EVERY: u32 = 300;
/// The rows of a picture that are looked at, from top to bottom without its edges, and of each every so many-th point.
const ROWS: u32 = 12;
const POINT: usize = 4;
/// It is said after so many looks at which something moved.
const LOOKS: usize = 8;
/// Less change than this on the way from one of the engine's to the next, of 255, is no movement.
const STILL: f32 = 2.0;
/// The engine's before, the made ones, the engine's.
const PLACES: u32 = MOST + 2;

/// Where the rows of a picture are read.
struct Back {
    buffer: ID3D12Resource,
    at: *const u8,
    of: ([u32; 2], DXGI_FORMAT),
}

#[derive(Default)]
enum Now {
    #[default]
    Waits,
    /// The rows of an engine's picture are copied: the next frame's belong to them.
    Begun,
    /// So many pictures were made between the two, and the signal behind the list that copies the last of them.
    Whole(u32, u64),
}

#[derive(Default)]
pub(super) struct Steps {
    back: Option<Back>,
    now: Now,
    frames: u32,
    looks: Vec<Vec<f32>>,
}

// SAFETY: the memory is the buffer's, mapped for as long as it lives, and only read behind the window's lock.
unsafe impl Send for Steps {}

/// Bytes of a point, of the formats that are read.
fn bytes(format: DXGI_FORMAT) -> Option<u32> {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB | DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB | DXGI_FORMAT_R10G10B10A2_UNORM => Some(4),
        DXGI_FORMAT_R16G16B16A16_FLOAT => Some(8),
        _ => None,
    }
}

/// From one row in the buffer to the next.
fn pitch(width: u32, bytes: u32) -> u32 {
    (width * bytes).next_multiple_of(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT)
}

/// A half as a number from 0 to 1, what is brighter than white less and less.
fn bright(half: u16) -> f32 {
    let (e, m) = (i32::from(half >> 10 & 31), f32::from(half & 1023));
    let v = if half >> 15 == 1 { 0.0 } else if e == 0 { m / 1024.0 * 2f32.powi(-14) } else { (1.0 + m / 1024.0) * 2f32.powi(e - 15) };
    v / (1.0 + v)
}

/// A point's red, green and blue, from 0 to 255 each.
fn point(format: DXGI_FORMAT, of: &[u8]) -> [f32; 3] {
    match format {
        DXGI_FORMAT_R16G16B16A16_FLOAT => [0, 2, 4].map(|i| bright(u16::from_le_bytes([of[i], of[i + 1]])) * 255.0),
        DXGI_FORMAT_R10G10B10A2_UNORM => {
            let all = u32::from_le_bytes([of[0], of[1], of[2], of[3]]);
            [0, 10, 20].map(|n| (all >> n & 1023) as f32 * (255.0 / 1023.0))
        }
        _ => [0, 1, 2].map(|i| f32::from(of[i])),
    }
}

/// How much each picture differs from the one before.
fn between(pictures: &[&[u8]], format: DXGI_FORMAT, width: u32, bytes: u32) -> Vec<f32> {
    let (row, bytes) = (pitch(width, bytes) as usize, bytes as usize);
    let one = |a: &[u8], b: &[u8]| {
        let (mut sum, mut n) = (0.0, 0.0);
        for (a, b) in a.chunks_exact(row).zip(b.chunks_exact(row)) {
            for (a, b) in a[..width as usize * bytes].chunks_exact(bytes * POINT).zip(b.chunks_exact(bytes * POINT)) {
                let (a, b) = (point(format, a), point(format, b));
                sum += (0..3).map(|i| (a[i] - b[i]).abs()).sum::<f32>() / 3.0;
                n += 1.0;
            }
        }
        if n > 0.0 { sum / n } else { 0.0 }
    };
    pictures.windows(2).map(|w| one(w[0], w[1])).collect()
}

/// The shares of each step in hundredths, over all looks, and how much changed at a look in all.
fn shares(looks: &[Vec<f32>]) -> (Vec<u32>, f32) {
    let n = looks.first().map_or(0, Vec::len);
    let all: Vec<f32> = looks.iter().map(|l| l.iter().sum()).collect();
    let share = |i: usize| looks.iter().zip(&all).map(|(l, all)| l[i] / all.max(f32::MIN_POSITIVE)).sum::<f32>() / looks.len().max(1) as f32;
    ((0..n).map(|i| (share(i) * 100.0).round() as u32).collect(), all.iter().sum::<f32>() / looks.len().max(1) as f32)
}

impl Steps {
    /// The signals from here on are another queue's: what was begun is not read any more.
    pub(super) fn anew(&mut self) {
        (self.now, self.frames) = (Now::Waits, 0);
    }

    /// Copies what is due from the engine's picture and those made between it and the one before (none: there is nothing between them). What the list needs
    /// until it has run. `until`: the signal behind it; `done`: the card's last one.
    ///
    /// # Safety
    /// `list` is open; the textures are at home, of this size and format, and live until it has run.
    pub(super) unsafe fn look(
        &mut self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList7,
        of: ([u32; 2], DXGI_FORMAT),
        made: &[ID3D12Resource],
        real: &ID3D12Resource,
        [until, done]: [u64; 2],
    ) -> Option<ID3D12Resource> {
        self.frames += 1;
        let size = bytes(of.1)?;
        if let Now::Whole(n, at) = self.now {
            if done < at {
                return None;
            }
            self.now = Now::Waits;
            self.read(n, size);
        }
        let first = match self.now {
            // (Another size, or a frame with nothing before it: from the beginning, another time.)
            Now::Begun if made.is_empty() || made.len() > MOST as usize || self.back.as_ref().is_none_or(|b| b.of != of) => {
                self.now = Now::Waits;
                return None;
            }
            Now::Begun => false,
            _ if self.frames < EVERY => return None,
            _ => true,
        };
        if first {
            self.frames = 0;
            if self.back.as_ref().is_none_or(|b| b.of != of) {
                self.back = Some(Back::new(device, of, size).inspect_err(|e| tracing::debug!("frame generation: its pictures are not compared: {e}")).ok()?);
            }
        }
        let back = self.back.as_ref()?;
        let all: Vec<(u32, &ID3D12Resource)> = if first { vec![(0, real)] } else { made.iter().chain([real]).enumerate().map(|(i, t)| (i as u32 + 1, t)).collect() };
        for (place, texture) in all {
            // SAFETY: the caller's; the buffer has room for all places, and goes with the list.
            unsafe { back.copy(list, texture, place, size) };
        }
        self.now = if first { Now::Begun } else { Now::Whole(made.len() as u32, until) };
        Some(back.buffer.clone())
    }

    fn read(&mut self, made: u32, size: u32) {
        let Some(back) = &self.back else { return };
        let ([width, _], format) = back.of;
        let one = (pitch(width, size) * ROWS) as usize;
        // SAFETY: the buffer is that long and mapped, and the card is through with it.
        let pictures: Vec<&[u8]> = (0..made as usize + 2).map(|i| unsafe { std::slice::from_raw_parts(back.at.add(i * one), one) }).collect();
        let steps = between(&pictures, format, width, size);
        if steps.iter().sum::<f32>() < STILL {
            return;
        }
        if self.looks.first().is_some_and(|l| l.len() != steps.len()) {
            self.looks.clear();
        }
        self.looks.push(steps);
        if self.looks.len() >= LOOKS {
            let (shares, all) = shares(&self.looks);
            let each: Vec<String> = shares.iter().map(u32::to_string).collect();
            tracing::info!(
                "frame generation: from each picture to the next {} of 100 change, the last to the engine's own ({} looks where something moved, {all:.1} of 255 in all; even: {} each)",
                each.join(", "),
                self.looks.len(),
                100 / shares.len().max(1)
            );
            self.looks.clear();
        }
    }
}

impl Back {
    fn new(device: &ID3D12Device, of: ([u32; 2], DXGI_FORMAT), size: u32) -> windows::core::Result<Back> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: u64::from(pitch(of.0[0], size) * ROWS * PLACES),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let place = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let (mut buffer, mut at) = (None, std::ptr::null_mut());
        // SAFETY: a plain creation; a buffer for reading back may stay mapped.
        unsafe {
            device.CreateCommittedResource(&place, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut buffer)?;
            let buffer: ID3D12Resource = buffer.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
            buffer.Map(0, None, Some(&mut at))?;
            Ok(Back { buffer, at: at.cast(), of })
        }
    }

    /// # Safety
    /// See [`Steps::look`].
    unsafe fn copy(&self, list: &ID3D12GraphicsCommandList7, texture: &ID3D12Resource, place: u32, size: u32) {
        let ([width, height], format) = self.of;
        let row = pitch(width, size);
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer nobody releases.
            pResource: unsafe { std::mem::transmute_copy(texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        for i in 0..ROWS {
            let y = height * (i + 1) / (ROWS + 1);
            let into = D3D12_TEXTURE_COPY_LOCATION {
                // SAFETY: as above.
                pResource: unsafe { std::mem::transmute_copy(&self.buffer) },
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: u64::from((place * ROWS + i) * row),
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: width, Height: 1, Depth: 1, RowPitch: row },
                    },
                },
            };
            let part = D3D12_BOX { left: 0, top: y, front: 0, right: width, bottom: y + 1, back: 1 };
            // SAFETY: the caller's; the row is inside the picture and its place inside the buffer.
            unsafe { list.CopyTextureRegion(&into, 0, 0, 0, &from, Some(&part)) };
        }
    }
}

#[cfg(test)]
#[path = "steps_tests.rs"]
mod tests;
