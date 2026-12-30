//! The title's debug camera, for noclip and the free camera: its director is found, given frames of a camera (rows right, forward, up, then the
//! place), and told to show them. From Darner's `route.rs` (`DevCamera`). Every read and write goes through the kernel's copy, so a wrong address
//! only fails.
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// The title's cells are this wide, in metres.
const CELL: f64 = 32.0;
/// In b99f876b: where the director's address is, its table of functions, and a frame to begin with.
const DIRECTOR: usize = 0x098c_1488;
const DIRECTOR_TABLE: usize = 0x065b_1c60;
const TEMPLATE: usize = 0x0a02_cf40;
const FRAME: usize = 0xb0;
/// In the director: the two frames it keeps, and its state (8 bytes: a camera of its own is shown while the first four say 1).
const FRAMES: [usize; 2] = [0x20, 0x180];
const STATE: usize = 0x258;

/// Somebody has it.
static HELD: AtomicBool = AtomicBool::new(false);

fn load<const N: usize>(at: usize) -> Option<[u8; N]> {
    let (mut bytes, mut done) = ([0; N], 0);
    // SAFETY: the kernel checks the source, and the destination is ours.
    let ok = at >= 0x1_0000 && unsafe { ReadProcessMemory(GetCurrentProcess(), at as _, bytes.as_mut_ptr().cast(), N, &mut done) } != 0;
    (ok && done == N).then_some(bytes)
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtWriteVirtualMemory(process: *mut core::ffi::c_void, to: *mut core::ffi::c_void, from: *const core::ffi::c_void, len: usize, done: *mut usize) -> i32;
}

/// Not by `WriteProcessMemory`: that first asks the kernel how far the pages around the place are alike, which goes through all of a big allocation, as
/// the engine's are: 3 to 14 ms a write, and a frame of the camera is five of them. (Found by Jesper and Scully.)
fn put(at: usize, bytes: &[u8]) -> bool {
    let mut done = 0;
    // SAFETY: the kernel checks the destination, a place in the director found below, and fails cleanly; the source is ours.
    let status = unsafe { NtWriteVirtualMemory(GetCurrentProcess(), at as _, bytes.as_ptr().cast(), bytes.len(), &mut done) };
    status >= 0 && done == bytes.len()
}

fn pointer(at: usize) -> Option<usize> {
    load(at).map(usize::from_le_bytes)
}

pub(super) struct DevCamera {
    director: usize,
    state: [u8; 8],
    template: [u8; FRAME],
}

impl DevCamera {
    /// The director of the image at `image`, if it is there and nobody has it.
    pub(super) fn take(image: usize) -> Option<Self> {
        if HELD.swap(true, Ordering::SeqCst) {
            return None;
        }
        let taken = Self::find(image);
        HELD.store(taken.is_some(), Ordering::SeqCst);
        taken
    }

    fn find(image: usize) -> Option<Self> {
        let director = pointer(image + DIRECTOR)?;
        if pointer(director)? != image + DIRECTOR_TABLE {
            return None;
        }
        Some(Self { director, state: load(director + STATE)?, template: load(image + TEMPLATE)? })
    }

    /// Shows the title's picture from `at` (world metres, z up), facing `heading` degrees (from +x towards +y) and `pitch` degrees up.
    pub(super) fn put(&self, at: [f64; 3], heading: f64, pitch: f64) -> bool {
        let frame = frame(&self.template, at, heading, pitch);
        FRAMES.iter().all(|&to| put(self.director + to, &frame)) && put(self.director + STATE, &1i32.to_le_bytes()) && put(self.director + STATE + 5, &[0, 0])
    }

    /// Gives the title its camera back.
    pub(super) fn release(self) {
        put(self.director + STATE, &self.state);
        HELD.store(false, Ordering::SeqCst);
    }
}

fn frame(template: &[u8; FRAME], at: [f64; 3], heading: f64, pitch: f64) -> [u8; FRAME] {
    let (a, e) = (heading.to_radians(), pitch.to_radians());
    let forward = [e.cos() * a.cos(), e.cos() * a.sin(), e.sin()];
    let right = [a.sin(), -a.cos(), 0.0];
    let up = [
        right[1] * forward[2] - right[2] * forward[1],
        right[2] * forward[0] - right[0] * forward[2],
        right[0] * forward[1] - right[1] * forward[0],
    ];
    let mut f = *template;
    for (k, row) in [right, forward, up].iter().enumerate() {
        for (j, x) in row.iter().enumerate() {
            f[16 * k + 4 * j..16 * k + 4 * j + 4].copy_from_slice(&(*x as f32).to_le_bytes());
        }
    }
    f[0x30..0x40].copy_from_slice(&cell(at));
    f[0x70..0x74].copy_from_slice(&500.0f32.to_le_bytes());
    f[0x74..0x78].copy_from_slice(&0.0f32.to_le_bytes());
    f
}

/// A place as the title keeps it: x and y inside their cell, z, then the cell's two numbers.
fn cell(at: [f64; 3]) -> [u8; 16] {
    let [x, y] = [at[0], at[1]].map(|v| (v / CELL).round_ties_even());
    let mut row = [0u8; 16];
    row[0..4].copy_from_slice(&((at[0] - x * CELL) as f32).to_le_bytes());
    row[4..8].copy_from_slice(&((at[1] - y * CELL) as f32).to_le_bytes());
    row[8..12].copy_from_slice(&(at[2] as f32).to_le_bytes());
    row[12..14].copy_from_slice(&(x as i16).to_le_bytes());
    row[14..16].copy_from_slice(&(y as i16).to_le_bytes());
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_has_the_rows_and_the_place() {
        let f = frame(&[7; FRAME], [100.0, -40.0, 12.5], 90.0, 0.0);
        let at = |i: usize| f32::from_le_bytes(f[i..i + 4].try_into().unwrap());
        let near = |i: usize, want: [f32; 3]| (0..3).all(|j| (at(i + 4 * j) - want[j]).abs() < 1e-6);
        assert!(near(0, [1.0, 0.0, 0.0]) && near(16, [0.0, 1.0, 0.0]) && near(32, [0.0, 0.0, 1.0]));
        assert!(near(0x30, [4.0, -8.0, 12.5]));
        assert_eq!(f[0x3c..0x40], [3, 0, 0xff, 0xff]);
        assert_eq!((at(0x70), f[0x78]), (500.0, 7), "the rest is the template's");
    }

    #[test]
    fn a_bad_address_only_fails() {
        assert_eq!(load::<8>(0), None);
        assert_eq!(load::<8>(0x7ff0_0000_0000_0000), None);
        assert!(!put(0x7ff0_0000_0000_0000, &[1]));
        assert!(!put(0, &[1]));
    }

    #[test]
    fn what_is_put_is_there_and_nothing_beside_it() {
        let mut place = [9u8; 16];
        assert!(put(place.as_mut_ptr() as usize + 4, &[1, 2, 3, 4, 5]));
        assert_eq!(std::hint::black_box(place), [9, 9, 9, 9, 1, 2, 3, 4, 5, 9, 9, 9, 9, 9, 9, 9]);
    }
}
