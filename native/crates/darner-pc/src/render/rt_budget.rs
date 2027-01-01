//! Soft admission budgets for file BLAS on small RDNA2 cards.
//! The engine owns retry order. Do not reject, evict or wait on a BLAS here.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use super::card;

const MIB: u64 = 1 << 20;
static ENABLED: AtomicBool = AtomicBool::new(false);
static TRANSITIONS: AtomicBool = AtomicBool::new(false);
static RECLAIM: AtomicBool = AtomicBool::new(false);
static FILE_BYTES: AtomicU64 = AtomicU64::new(0);
static RESERVE_FRAMES: AtomicU64 = AtomicU64::new(0);
static FRAME_BYTES: AtomicU64 = AtomicU64::new(0);
static TARGET: AtomicU64 = AtomicU64::new(32 * MIB);
static PREVIOUS: AtomicU64 = AtomicU64::new(0);
static BURST_FRAMES: AtomicU64 = AtomicU64::new(0);

pub(super) fn selected() -> bool {
    card::radeon() == Some(card::Radeon::Rdna2)
        && card::get().is_some_and(|c| crate::panels::small_card(c.memory))
}

pub(super) fn enable() {
    let bytes = std::env::var("DARNER_RDNA2_RT_BYTES").as_deref() != Ok("0");
    let transitions = std::env::var("DARNER_RDNA2_TRANSITIONS").as_deref() != Ok("0");
    let reclaim = std::env::var("DARNER_RDNA2_RECLAIM").as_deref() != Ok("0");
    RECLAIM.store(reclaim, Relaxed);
    ENABLED.store(bytes, Relaxed);
    TRANSITIONS.store(transitions, Relaxed);
    tracing::info!("PC renderer: RDNA2 file BLAS byte pacing={bytes}, transition management={transitions}, proactive reclamation={reclaim}");
}

pub(super) fn enabled() -> bool { ENABLED.load(Relaxed) }

pub(super) fn transitioning() -> bool {
    TRANSITIONS.load(Relaxed) && BURST_FRAMES.load(Relaxed) != 0
}

// Count new texture demand once, excluding repacks and migrations.
// This is an early workload signal, never a debit against physical VRAM.
pub(super) fn requested(bytes: u64) {
    if RECLAIM.load(Relaxed) {
        FILE_BYTES.fetch_add(bytes, Relaxed);
    }
}

pub(super) fn reclaiming() -> bool {
    RESERVE_FRAMES.load(Relaxed) != 0
}

// Increase only the optional cache reserve. Ramp back to stock after
// the last burst rather than repopulating everything on the next frame.
pub(super) fn reserve(stock: u64) -> u64 {
    let left = RESERVE_FRAMES.load(Relaxed).min(16);
    stock.max((1024 + left * 32) * MIB)
}

// Use the existing frame sample. Already resident allocations are reflected
// in usage. Never subtract last frame's requested bytes from it again.
pub(super) fn frame(sample: Option<[u64; 2]>) {
    let reclaim = RECLAIM.load(Relaxed);
    if !enabled() && !TRANSITIONS.load(Relaxed) && !reclaim { return; }
    let textures = FILE_BYTES.swap(0, Relaxed);
    let issued = FRAME_BYTES.swap(0, Relaxed);
    let left = BURST_FRAMES.load(Relaxed).saturating_sub(1);
    let Some([used, budget]) = sample.filter(|v| v[1] != 0) else {
        RESERVE_FRAMES.store(0, Relaxed);
        PREVIOUS.store(0, Relaxed);
        BURST_FRAMES.store(left, Relaxed);
        TARGET.store(32 * MIB, Relaxed);
        return;
    };
    let prior = PREVIOUS.swap(used, Relaxed);
    let room = budget.saturating_sub(used);
    let rising = prior != 0 && used.saturating_sub(prior) >= 64 * MIB;
    if reclaim {
        let demand = textures.saturating_add(issued);
        let preflight = room < 1536 * MIB && (rising || demand >= 16 * MIB);
        let tail = RESERVE_FRAMES.load(Relaxed).saturating_sub(1);
        RESERVE_FRAMES.store(if preflight { 24 } else { tail }, Relaxed);
    }
    let (burst, target) = file_budget(room, rising, issued, left);
    BURST_FRAMES.store(burst, Relaxed);
    TARGET.store(target, Relaxed);
}

fn file_budget(room: u64, rising: bool, issued: u64, left: u64) -> (u64, u64) {
    let burst = if room < 512 * MIB && (rising || issued >= 32 * MIB) { 6 } else { left };
    let next = if burst != 0 && room < 256 * MIB { 16 }
        else if room < 512 * MIB { 32 } else { 64 };
    (burst, next * MIB)
}

#[test]
fn file_budget_tightens_on_a_burst_and_recovers_after_quiet_frames() {
    let tight = 255 * MIB;
    assert_eq!(file_budget(tight, false, 0, 0), (0, 32 * MIB));
    let (mut left, target) = file_budget(tight, false, 32 * MIB, 0);
    assert_eq!((left, target), (6, 16 * MIB));
    for _ in 0..5 {
        let (remaining, target) = file_budget(tight, false, 0, left - 1);
        assert_eq!(target, 16 * MIB);
        left = remaining;
    }
    assert_eq!(file_budget(tight, false, 0, left - 1), (0, 32 * MIB));
    assert_eq!(file_budget(256 * MIB, true, 0, 0), (6, 32 * MIB));
    assert_eq!(file_budget(512 * MIB, true, 0, 0), (0, 64 * MIB));
}

// Successful prebuild sizes are a throughput signal, not physical residency.
// Accept the crossing request so even one large file always makes progress.
pub(super) fn reached(bytes: u64, loading: bool) -> bool {
    let issued = FRAME_BYTES.fetch_add(bytes, Relaxed).saturating_add(bytes);
    let budget = TARGET.load(Relaxed);
    if issued >= 32 * MIB && budget <= 32 * MIB {
        BURST_FRAMES.store(6, Relaxed);
    }
    enabled() && issued >= budget * if loading { 2 } else { 1 }
}
