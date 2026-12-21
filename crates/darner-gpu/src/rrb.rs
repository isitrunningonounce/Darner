//! RRB (`DARNER_RRB=1`, F1 > Memory > RRB, off by default): as much of the
//! layer's memory as can live in the PC's memory is made there instead of
//! the card's, for cards well under 8 GB, at an fps cost (the owner,
//! 2026-12-21: "take everything it can out of vram, even if there's more
//! room").
//!
//! What goes to the PC's memory with it:
//! - the textures the title places and streams (`crate::texheap`, its fourth
//!   pool, `d3d12ma/shim.cpp`);
//! - the title's texture objects that are neither render targets nor depth
//!   (`crate::resource` `host_texture`, [`texture_heap`]);
//! - streamed geometry's buffers (`crate::pieces`, [`buffer_heap`]; no
//!   reserved buffers, whose tiles would be card heaps);
//! - the host copies of title memory (`crate::shadow`: `cardmem::may_place`
//!   answers no, and the copies take the PC's memory as on a full card;
//!   buffers made through `Host::uav_buffer` for them, [`buffer_heap`]);
//! - the alias pool's copies share memory (`cardmem::share_pool`).
//!
//! What stays on the card: render targets, depth and their twins, ray
//! tracing's structures (they must lie in the card's memory), what binding
//! and frames take, and frame generation's and the upscalers' own
//! surfaces.
//!
//! **The free-RAM guard.** Memory made in the PC's memory is the PC's: each
//! piece is made there only while the PC keeps at least
//! [`keep`] MB free of its physical memory and of its commit room after it
//! (`DARNER_RRB_KEEP_MB`, 2048 by default); past that, it is made on the
//! card as without RRB, counted.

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
    /// The title's texture objects that are no targets and no depth.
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

/// The heap for a piece of `kind` of `bytes`: RRB's in the PC's memory
/// while RRB is on and the PC has room, else `None` (the card, as
/// without RRB). Counted by [`made`] once made.
fn heap_for(kind: Kind, bytes: u64) -> Option<D3D12_HEAP_PROPERTIES> {
    if !on() {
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
            "RRB: the PC's free memory is at its floor (DARNER_RRB_KEEP_MB): made on the card instead"
        );
    }
    None
}

/// The heap for a texture object of `flags` (D3D12 resource flags) and
/// `bytes`: `None` for render targets and depth, which stay on the card.
pub(crate) fn texture_heap(flags: u32, bytes: u64) -> Option<D3D12_HEAP_PROPERTIES> {
    const TARGET: u32 = 1;
    const DEPTH: u32 = 2;
    if flags & (TARGET | DEPTH) != 0 {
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
        tracing::info!(kind = KINDS[kind as usize], count = n, mb = total >> 20, "RRB: made in the PC's memory");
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
            "RRB: the device refused this in the PC's memory: made on the card instead (said once)"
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
                "RRB: on: streamed textures, texture objects that are no targets or depth, geometry and the copies of \
                 title memory go to the PC's memory while it keeps this much free; targets, depth and ray tracing stay \
                 on the card"
            );
        });
    }
}
