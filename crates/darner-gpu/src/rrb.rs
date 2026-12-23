//! Reverse ReBAR (`DARNER_RRB=1`, F1 > Memory > Reverse ReBAR, off by
//! default): the layer's memory is made in the PC's memory instead of the
//! card's where the card would otherwise pass a line under its budget, so
//! the card's use stays clear of the budget by a margin and the fps holds
//! (the owner, 2026-12-21: "shove what it can into ram so it stays under
//! the vram limit by a decent amount so it doesn't cut into performance").
//! With room under the line everything stays on the card, as without it.
//!
//! **The line** is the layer's target (`crate::cardmem` `Figures::target`)
//! less [`margin`]: a tenth of the budget, at least 512 MB
//! (`DARNER_RRB_MARGIN_MB` names it). `cardmem::rrb_room` is the test.
//!
//! What goes to the PC's memory past the line:
//! - the textures the title places and streams (`crate::texheap`'s fourth
//!   pool, `d3d12ma/shim.cpp`): no new card heap past the line;
//! - the title's texture objects that are neither render targets nor depth
//!   and that no shader writes
//!   (`crate::resource` `host_texture`, [`texture_heap`]);
//! - the host copies of title memory (`crate::shadow`: `cardmem::may_place`
//!   answers no past the line, and the copies take the PC's memory as on a
//!   full card; buffers made through `Host::uav_buffer`, [`buffer_heap`]);
//! - streamed geometry's buffers made whole ([`buffer_heap`]), read every
//!   frame, only past the target itself, not the line. Its large buffers
//!   stay reserved ones as without it (2026-12-21: made whole while the world
//!   streamed, they paused a frame every few seconds on a 12 GB card with
//!   nothing moved).
//!
//! What stays on the card: render targets, depth and their twins, the
//! images compute shaders write (2026-12-23: a graphics option changed in
//! play has the title make its frame's images again, the old ones still
//! there, so past the line about 490 MB of them went to the PC's memory for
//! the rest of the run: 30 to 1.6 fps on a 16 GB card), ray
//! tracing's structures (they must lie in the card's memory), what binding
//! and frames take, and frame generation's and the upscalers' own
//! surfaces.
//!
//! **The free-RAM guard.** Memory made in the PC's memory is the PC's: each
//! piece is made there only while the PC keeps at least [`keep`] MB free of
//! its physical memory and of its commit room after it
//! (`DARNER_RRB_KEEP_MB`, 2048 by default); past that, it is made on the
//! card as without it, counted.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_CUSTOM, D3D12_MEMORY_POOL_L0,
};

/// Whether RRB is on for the run (`DARNER_RRB` = `1`, `on` or `true`).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("DARNER_RRB").is_ok_and(|v| matches!(v.trim(), "1" | "on" | "true")))
}

/// The MB of physical memory and of commit room the PC keeps free:
/// `DARNER_RRB_KEEP_MB`, 2048 by default, 512 to 65536.
pub(crate) fn keep() -> u64 {
    static KEEP: OnceLock<u64> = OnceLock::new();
    *KEEP.get_or_init(|| {
        std::env::var("DARNER_RRB_KEEP_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(2048)
            .clamp(512, 65536)
    })
}

/// What RRB moves besides the streamed textures, for its counts.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// The title's texture objects that are no targets, no depth and not written by shaders.
    Texture = 0,
    /// Streamed geometry's buffers.
    Geometry = 1,
    /// Buffers of host copies of title memory.
    Copies = 2,
}

const KINDS: [&str; 3] = ["texture objects", "geometry buffers", "title memory copies"];

/// By kind: how many were made in the PC's memory, their bytes, and how
/// many the free-RAM guard sent to the card.
static MOVED: [[AtomicU64; 3]; 3] = [const { [const { AtomicU64::new(0) }; 3] }; 3];

/// The heap in the PC's memory RRB makes things in: no CPU access, the
/// card reads and writes it over the bus.
pub(crate) fn heap() -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_CUSTOM,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE,
        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
        ..Default::default()
    }
}

/// Whether `bytes` more in the PC's memory leave it [`keep`] MB of
/// physical memory and of commit room. With no figures, yes.
fn room(bytes: u64) -> bool {
    let Some(f) = crate::memguard::figures_now() else { return true };
    let keep = keep() << 20;
    f.free_physical >= bytes + keep && f.free_commit >= bytes + keep
}

/// The margin under the layer's target the card's use is held under with
/// it on, for a budget of `budget` bytes: `DARNER_RRB_MARGIN_MB`, else a
/// tenth of the budget, at least 512 MB.
pub(crate) fn margin(budget: u64) -> u64 {
    static ASKED: OnceLock<Option<u64>> = OnceLock::new();
    let asked = *ASKED.get_or_init(|| {
        std::env::var("DARNER_RRB_MARGIN_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).map(|mb| mb.min(65536) << 20)
    });
    asked.unwrap_or_else(|| (budget / 10).max(512 << 20))
}

/// The heap for a piece of `kind` of `bytes`: `None` (the card) while it is
/// off or the card has room under the line (geometry: under the target);
/// past it, the PC's memory while the PC has room. Counted by [`made`] once
/// made.
fn heap_for(kind: Kind, bytes: u64) -> Option<D3D12_HEAP_PROPERTIES> {
    if !on() {
        return None;
    }
    let card_room = match kind {
        Kind::Geometry => crate::cardmem::may_grow(bytes),
        _ => crate::cardmem::rrb_room(bytes, true),
    };
    if card_room {
        return None;
    }
    if room(bytes) {
        return Some(heap());
    }
    let refused = MOVED[kind as usize][2].fetch_add(1, Relaxed) + 1;
    if refused.is_power_of_two() {
        tracing::warn!(
            kind = KINDS[kind as usize],
            refused,
            keep_mb = keep(),
            "Reverse ReBAR: the PC's free memory is at its floor (DARNER_RRB_KEEP_MB): made on the card instead"
        );
    }
    None
}

/// The heap for a texture object of `flags` (D3D12 resource flags) and
/// `bytes`: `None` for render targets, depth and what shaders write, which
/// stay on the card.
pub(crate) fn texture_heap(flags: u32, bytes: u64) -> Option<D3D12_HEAP_PROPERTIES> {
    const TARGET: u32 = 1;
    const DEPTH: u32 = 2;
    const UNORDERED: u32 = 4;
    if flags & (TARGET | DEPTH | UNORDERED) != 0 {
        return None;
    }
    heap_for(Kind::Texture, bytes)
}

/// The heap for a buffer of `pool` and `bytes`: geometry and copies of
/// title memory go to the PC's memory; other pools stay on the card.
pub(crate) fn buffer_heap(pool: crate::hostmem::Pool, bytes: u64) -> Option<(Kind, D3D12_HEAP_PROPERTIES)> {
    let kind = match pool {
        crate::hostmem::Pool::Geometry => Kind::Geometry,
        crate::hostmem::Pool::Copies => Kind::Copies,
        _ => return None,
    };
    heap_for(kind, bytes).map(|h| (kind, h))
}

/// Counts one of `kind` of `bytes` made in the PC's memory, with a line at
/// the first and at each power of two.
pub(crate) fn made(kind: Kind, bytes: u64) {
    let m = &MOVED[kind as usize];
    let n = m[0].fetch_add(1, Relaxed) + 1;
    let total = m[1].fetch_add(bytes, Relaxed) + bytes;
    if n.is_power_of_two() {
        tracing::info!(
            kind = KINDS[kind as usize],
            count = n,
            mb = total >> 20,
            line_mb = crate::cardmem::rrb_line().map_or(0, |l| l >> 20),
            "Reverse ReBAR: made in the PC's memory (the card at its line)"
        );
    }
}

/// A creation in RRB's heap the device refused: made on the card instead,
/// said once by kind.
pub(crate) fn refused_by_device(kind: Kind, error: &windows::core::Error) {
    static SAID: [std::sync::Once; 3] = [const { std::sync::Once::new() }; 3];
    SAID[kind as usize].call_once(|| {
        tracing::warn!(
            kind = KINDS[kind as usize],
            %error,
            "Reverse ReBAR: the device refused this in the PC's memory: made on the card instead (said once)"
        );
    });
}

/// The start line: what RRB moves with it on (`crate::texheap` says its own).
pub(crate) fn say_on() {
    static SAID: std::sync::Once = std::sync::Once::new();
    if on() {
        SAID.call_once(|| {
            tracing::info!(
                keep_mb = keep(),
                line_mb = crate::cardmem::rrb_line().map_or(0, |l| l >> 20),
                "Reverse ReBAR: on: past its line under the card's budget, streamed textures, texture objects that are \
                 no targets or depth and that no shader writes, copies of title memory and then geometry go to the PC's memory while it keeps \
                 this much free; targets, depth, images shaders write and ray tracing stay on the card"
            );
        });
    }
}
