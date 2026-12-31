//! The other game's picture on the screen of the console that stands beside a television.
//!
//! What that console shows is no film: the engine draws its menu into a square picture of its own, which the television's glass is laid over. The
//! recorder ([`crate::render`]) copies ours over it at the end of the list that drew it. Both lie on the card, in textures this device and the one that
//! Windows' pictures come to share, and nothing of them goes through the processor.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};

use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, LUID};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{PCWSTR, Result};

/// How wide and high the engine's picture is, and what it is shown as.
pub(super) const SIZE: u32 = 2048;
pub(super) const SHOWN: [u32; 2] = [1920, 1080];
/// One is shown, one is made, and the others are read by frames the card is not through with.
pub(super) const COUNT: usize = 5;
/// Frames until the card is through with one, and milliseconds, where no more frames come.
const FRAMES: u64 = 4;
const LONG: u64 = 250;

/// When the engine last drew that menu ([`super::clock`]).
static DRAWN: AtomicU64 = AtomicU64::new(0);
/// A picture is there to be shown, and nobody needs the textures before.
static ASKED: AtomicBool = AtomicBool::new(false);
/// They cannot be made here, and nobody tries again.
static FAILED: AtomicBool = AtomicBool::new(false);
static ALL: Mutex<Option<Shared>> = Mutex::new(None);
/// The number of the card the game is drawn on, 0 until it is known: the window's pictures have to come on the same one.
static CARD: AtomicU64 = AtomicU64::new(0);

struct Shared {
    textures: [ID3D12Resource; COUNT],
    handles: [isize; COUNT],
    turns: Turns,
}

/// Which of them may be written.
#[derive(Default)]
struct Turns {
    newest: Option<usize>,
    /// The frame and the time each was last read in.
    read: [Option<(u64, u64)>; COUNT],
    frame: u64,
}

impl Turns {
    fn free(&self, now: u64) -> Option<usize> {
        let through = |read: Option<(u64, u64)>| read.is_none_or(|(frame, at)| self.frame >= frame + FRAMES || now >= at + LONG);
        (0..COUNT).find(|&i| self.newest != Some(i) && through(self.read[i]))
    }

    fn reads(&mut self, frame: u64, now: u64) -> Option<usize> {
        self.frame = self.frame.max(frame);
        let newest = self.newest?;
        self.read[newest] = Some((frame, now));
        Some(newest)
    }
}

fn lock() -> std::sync::MutexGuard<'static, Option<Shared>> {
    ALL.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a picture the engine draws into is that menu's: nothing else it draws is as large, square, and in these colours without smaller levels.
pub(crate) fn is_its([width, height, depth, mips, format, samples]: [u32; 6], only_a_target: bool) -> bool {
    only_a_target && [width, height, depth, mips, format, samples] == [SIZE, SIZE, 1, 1, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB.0 as u32, 1]
}

/// The menu was drawn: what is to be copied over it, if there is something. `frame` counts the frames that are recorded.
pub(crate) fn drawn(device: &ID3D12Device, frame: u64) -> Option<ID3D12Resource> {
    let now = super::clock();
    DRAWN.store(now, Relaxed);
    super::LOOKED.store(now, Relaxed);
    if CARD.load(Relaxed) == 0 {
        // SAFETY: a plain question.
        let card = unsafe { device.GetAdapterLuid() };
        CARD.store(u64::from(card.LowPart) | u64::from(card.HighPart.cast_unsigned()) << 32, Relaxed);
    }
    if !ASKED.load(Relaxed) {
        return None;
    }
    let mut all = lock();
    if all.is_none() {
        match Shared::new(device) {
            Ok(new) => *all = Some(new),
            Err(e) => {
                ASKED.store(false, Relaxed);
                FAILED.store(true, Relaxed);
                tracing::warn!("television: no textures for the console's screen: {e}");
                return None;
            }
        }
    }
    let all = all.as_mut()?;
    all.turns.reads(frame, now).map(|i| all.textures[i].clone())
}

pub(super) fn is_on() -> bool {
    super::is_on(super::clock(), DRAWN.load(Relaxed))
}

/// The card the game is drawn on, once a console was seen.
pub(super) fn card() -> Option<LUID> {
    let card = CARD.load(Relaxed);
    (card != 0).then_some(LUID { LowPart: card as u32, HighPart: ((card >> 32) as u32).cast_signed() })
}

/// The textures, by what another device opens them with. The first time they are only asked for.
pub(super) fn shared() -> Option<[HANDLE; COUNT]> {
    ASKED.store(!FAILED.load(Relaxed), Relaxed);
    lock().as_ref().map(|all| all.handles.map(|h| HANDLE(h as _)))
}

/// One that nobody shows or reads.
pub(super) fn free() -> Option<usize> {
    lock().as_ref()?.turns.free(super::clock())
}

/// The card is through with writing it.
pub(super) fn shows(which: usize) {
    if let Some(all) = lock().as_mut() {
        all.turns.newest = Some(which);
    }
}

pub(super) fn forget() {
    if ASKED.swap(false, Relaxed)
        && let Some(all) = lock().as_mut()
    {
        all.turns.newest = None;
    }
}

impl Shared {
    fn new(device: &ID3D12Device) -> Result<Self> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: SIZE.into(),
            Height: SIZE,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
            ..Default::default()
        };
        let (mut textures, mut handles) = (Vec::new(), [0; COUNT]);
        let made = Self::fill(device, &heap, &desc, &mut textures, &mut handles);
        if made.is_err() {
            // (A name keeps its texture's memory.)
            for handle in handles.into_iter().filter(|&h| h != 0) {
                // SAFETY: made just now, and nobody else has it.
                let _ = unsafe { CloseHandle(HANDLE(handle as _)) };
            }
        }
        made?;
        Ok(Self { textures: textures.try_into().expect("as many"), handles, turns: Turns::default() })
    }

    fn fill(device: &ID3D12Device, heap: &D3D12_HEAP_PROPERTIES, desc: &D3D12_RESOURCE_DESC, textures: &mut Vec<ID3D12Resource>, handles: &mut [isize; COUNT]) -> Result<()> {
        for handle in handles {
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: a texture as described, and a name for it that lives as long as the process.
            unsafe {
                device.CreateCommittedResource(heap, D3D12_HEAP_FLAG_SHARED, desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)?;
                let made = made.expect("made");
                *handle = device.CreateSharedHandle(&made, None, GENERIC_ALL.0, PCWSTR::null())?.0 as isize;
                textures.push(made);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn only_the_consoles_menu_is_taken_for_it() {
        let its = [2048, 2048, 1, 1, 29, 1];
        assert!(is_its(its, true));
        assert!(!is_its(its, false), "shaders write it too");
        for (at, other) in [(0, 1024), (1, 1024), (2, 6), (3, 12), (4, 28), (5, 4)] {
            let mut not = its;
            not[at] = other;
            assert!(!is_its(not, true), "{not:?}");
        }
    }

    #[test]
    fn a_picture_is_not_written_while_it_is_shown_or_read() {
        let mut turns = Turns::default();
        assert_eq!(turns.reads(1, 0), None, "none is there yet");
        // One picture and one frame after the other: what a frame read is left alone until the card is through with that frame.
        for frame in 1..50 {
            let now = frame * 10;
            let free = turns.free(now).expect("there is always one");
            assert!(turns.newest != Some(free));
            assert!(turns.read[free].is_none_or(|(read, _)| read + FRAMES <= turns.frame), "frame {frame}: {free}");
            turns.newest = Some(free);
            assert_eq!(turns.reads(frame, now), Some(free));
        }
        // The menu is not drawn any more: they are free again all the same.
        turns.read = [Some((50, 500)); COUNT];
        turns.frame = 50;
        assert_eq!(turns.free(600), None);
        assert!(turns.free(500 + LONG).is_some());
    }

    /// Textures of a device the test made, in the place of the renderer's; [`forget`] and [`gone`] at its end.
    pub(in crate::television) fn there(device: &ID3D12Device) {
        *lock() = Some(Shared::new(device).unwrap());
    }

    pub(in crate::television) fn gone() {
        *lock() = None;
        DRAWN.store(0, Relaxed);
        super::super::LOOKED.store(0, Relaxed);
    }
}
