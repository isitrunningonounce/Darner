//! What the renderer knows of itself that the player's panel of figures shows (`crate::panels`, "overlay"). Asked twice a second while that is open.
use std::sync::OnceLock;
use std::sync::atomic::Ordering::Relaxed;

use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

use super::slow::{self, KINDS};
use super::{antilag, card, frames, fsr, handles, hdr, hooks, neural, reflex, rr, upscaler};

/// Counted since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Counted {
    pub(crate) frames: u64,
    pub(crate) draws: u64,
    /// Draws left out because their pipeline was not made yet.
    pub(crate) late: u64,
    pub(crate) pipelines: u64,
    /// What may have held a frame up ([`slow::On`]), in nanoseconds of all threads.
    pub(crate) held: [u64; KINDS],
}

pub(crate) fn counted() -> Counted {
    let [draws, late, pipelines] = hooks::drawn().unwrap_or_default();
    Counted { frames: frames::so_far(), draws, late, pipelines, held: slow::sums() }
}

/// What the picture is made with.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Made {
    /// How large the engine's picture is, whatever the window's size.
    pub(crate) output: [u32; 2],
    /// The upscaler in the place of the engine's own and the size the engine draws in for it.
    pub(crate) upscaler: Option<(&'static str, [u32; 2])>,
    /// DLSS 5 works on the pictures.
    pub(crate) neural: bool,
    pub(crate) hdr: bool,
    /// 0: off, 1: on, 2: with the card at its highest clock, 3: it rests for XeSS's own ([`reflex::RESTING`]).
    pub(crate) reflex: u8,
    pub(crate) rays: bool,
    /// Path tracing: nothing while it is off, else whether the light is its own now.
    pub(crate) paths: Option<bool>,
    pub(crate) reconstruction: rr::State,
    pub(crate) fsr_version: Option<String>,
    pub(crate) fg_version: Option<String>,
    /// What AMD's Anti-Lag 2 does, a text's key; none on other cards.
    pub(crate) antilag2: Option<&'static str>,
}

/// The size of the engine's picture shown last (0: none yet).
static OUTPUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The engine's picture that is about to be shown is so large.
pub(super) fn shows([width, height]: [u32; 2]) {
    OUTPUT.store(u64::from(width) << 32 | u64::from(height), std::sync::atomic::Ordering::Relaxed);
}

/// Of the engine's picture; `window`: how large it is shown, which counts for it until there is one. (A picture of 2560x1440 on a screen of 1920x1080 is
/// made at its own size and brought down.)
pub(crate) fn made(window: [u32; 2]) -> Made {
    let output = match OUTPUT.load(std::sync::atomic::Ordering::Relaxed) {
        0 => window,
        size => [(size >> 32) as u32, size as u32],
    };
    Made {
        output,
        upscaler: upscaler::draws_for(output),
        neural: neural::works(),
        hdr: hdr::on(),
        reflex: reflex::now(),
        rays: hooks::rays(),
        paths: super::vipt::on().then(super::vipt::runs),
        reconstruction: rr::state(),
        fsr_version: fsr::active_version(),
        fg_version: fsr::active_fg_version(),
        antilag2: antilag::overlay_state(),
    }
}

/// Bytes of the card's memory by what they are for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Kept {
    /// Textures of the game's files that something has; those nothing has any more, which make room for whatever needs it; and what is free in the
    /// heaps they lie in.
    pub(crate) files: u64,
    pub(crate) later: u64,
    pub(crate) free: u64,
    /// Textures the engine makes itself, most of them to draw into.
    pub(crate) drawn: u64,
    /// The title's memory that the card reads: buffers, and the frames' data.
    pub(crate) buffers: u64,
}

pub(crate) fn kept() -> Kept {
    let ((all, free), later) = handles::files().map_or(((0, 0), 0), |files| (files.memory(), files.kept_for_later()));
    let later = later.min(all - free);
    let [drawn, buffers] = hooks::kept().unwrap_or_default();
    Kept { files: all - free - later, later, free, drawn, buffers }
}

fn adapter() -> Option<&'static IDXGIAdapter3> {
    static ADAPTER: OnceLock<Option<IDXGIAdapter3>> = OnceLock::new();
    let device = &card::get()?.device;
    let find = || {
        // SAFETY: plain creations and questions.
        unsafe { CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?.EnumAdapterByLuid(device.GetAdapterLuid()).ok() }
    };
    ADAPTER.get_or_init(find).as_ref()
}

/// What the game has, and what Windows gives it: of the card's own memory, and of the PC's that the card reads.
pub(crate) fn memory() -> Option<[[u64; 2]; 2]> {
    let of = |kind| {
        let mut said = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: a plain question, with room for the answer.
        unsafe { adapter()?.QueryVideoMemoryInfo(0, kind, &mut said) }.ok()?;
        Some([said.CurrentUsage, said.Budget])
    };
    Some([of(DXGI_MEMORY_SEGMENT_GROUP_LOCAL)?, of(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)?])
}

/// The card's name as Windows has it.
pub(crate) fn card_name() -> Option<String> {
    // SAFETY: a plain question.
    let said = unsafe { adapter()?.GetDesc1() }.ok()?;
    Some(String::from_utf16_lossy(said.Description.split(|&c| c == 0).next()?))
}

pub(crate) fn driver() -> Option<String> {
    let said = unsafe { adapter()?.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok()?;
    Some(card::version_of(said as u64))
}

/// The card's maker, its number and its board's.
pub(crate) fn card_ids() -> Option<(u32, u32, u32)> {
    // SAFETY: a plain question.
    let said = unsafe { adapter()?.GetDesc1() }.ok()?;
    Some((said.VendorId, said.DeviceId, said.SubSysId))
}

/// [`hooks::kept`] and [`hooks::drawn`] of a renderer.
impl super::recorder::Renderer {
    pub(super) fn drawn(&self) -> [u64; 3] {
        [self.counts.draws.load(Relaxed), self.programs.late(), self.programs.made()]
    }

    pub(super) fn bytes_kept(&self) -> [u64; 2] {
        [self.textures.bytes_there(), self.space.bytes_on_card()]
    }
}
