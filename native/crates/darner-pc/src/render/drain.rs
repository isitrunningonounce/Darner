//! Mesh draws of a program one after another: `DARNER_PC_RENDER_DRAIN=<programs>[:n]`, off by default (`docs/PC_RENDER.md`, the switches).
//!
//! An RX 7900 XT hung in a run of hundreds of small mesh draws (the overhead cables), at no address it could not read. With the switch at most `n`
//! draws (1 if it does not say) of the programs it names are under way at once: a barrier before the next one waits for the mesh and the pixel programs
//! before it. What is drawn stays the same. Draws whose numbers the card reads count as one, and other programs' draws are not looked at.
//!
//! The way is Vodka's (`larp-gpu` `meshdrain.rs`, GPL-3.0-or-later), and so is what its barrier says: both kinds of program on both sides, for with the
//! pixel programs alone behind it a driver may let the next mesh programs begin, and a write behind a write, which has to wait whatever a driver makes
//! of reads. Written anew for this renderer.
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;

/// As good as endless: the first draw of a list waits too, for nobody knows what the list before it left under way.
pub(super) const UNKNOWN: u32 = u32::MAX;

#[derive(Debug, PartialEq, Eq)]
struct Asked {
    /// Empty: all.
    programs: Vec<u64>,
    most: u32,
}

/// What the switch asks for. `None`: nothing, or something it does not know (a wrong word leaves out the whole of it, so that nobody takes a
/// start for a test that was none).
fn asked(value: &str) -> Option<Asked> {
    let (list, most) = value.trim().split_once(':').map_or((value.trim(), Some(1)), |(list, n)| (list, n.trim().parse().ok().filter(|&n| n > 0)));
    let most = most?;
    if list.trim().eq_ignore_ascii_case("all") {
        return Some(Asked { programs: Vec::new(), most });
    }
    let programs: Option<Vec<_>> = list.split(',').map(str::trim).map(|w| if w.len() == 16 { u64::from_str_radix(w, 16).ok() } else { None }).collect();
    Some(Asked { programs: programs?, most })
}

static ASKED: LazyLock<Option<Asked>> = LazyLock::new(|| {
    let value = std::env::var("DARNER_PC_RENDER_DRAIN").ok().filter(|v| !matches!(v.trim(), "" | "0"))?;
    let asked = asked(&value);
    match &asked {
        Some(a) if a.programs.is_empty() => tracing::info!("PC renderer: at most {} mesh draws of a program under way at once (DARNER_PC_RENDER_DRAIN)", a.most),
        Some(a) => tracing::info!("PC renderer: at most {} mesh draws under way at once of {:016x?} (DARNER_PC_RENDER_DRAIN)", a.most, a.programs),
        None => tracing::warn!("PC renderer: DARNER_PC_RENDER_DRAIN={value} is not understood and does nothing: programs of 16 digits with commas between them, or all; behind a colon how many at once"),
    }
    asked
});

static WAITS: AtomicU64 = AtomicU64::new(0);

/// Whether the next draw waits, and how many are under way with it.
fn step(under_way: u32, most: u32) -> (bool, u32) {
    if under_way >= most { (true, 1) } else { (false, under_way + 1) }
}

/// Whether `DARNER_PC_RENDER_DRAIN` is active.
#[inline]
pub(super) fn on() -> bool {
    ASKED.is_some()
}

/// Right before a mesh draw of the programs `hashes`. `under_way`: how many of such draws the list has begun since the last wait ([`UNKNOWN`] at its
/// beginning).
pub(super) fn before(list: &ID3D12GraphicsCommandList7, under_way: &mut u32, hashes: [Option<u64>; 3]) {
    let Some(asked) = &*ASKED else { return };
    if !(asked.programs.is_empty() || hashes.iter().flatten().any(|h| asked.programs.contains(h))) {
        return;
    }
    let wait;
    (wait, *under_way) = step(*under_way, asked.most);
    if wait {
        one_after_the_other(list);
        let n = WAITS.fetch_add(1, Relaxed) + 1;
        if n.is_power_of_two() && n.ilog2() % 4 == 0 {
            tracing::info!("PC renderer: {n} waits between mesh draws so far (DARNER_PC_RENDER_DRAIN)");
        }
    }
}

/// The mesh and pixel programs of the draws after this wait for those before it.
fn one_after_the_other(list: &ID3D12GraphicsCommandList7) {
    let both = D3D12_BARRIER_SYNC_VERTEX_SHADING | D3D12_BARRIER_SYNC_PIXEL_SHADING;
    let writes = D3D12_BARRIER_ACCESS_UNORDERED_ACCESS;
    let all = D3D12_GLOBAL_BARRIER { SyncBefore: both, SyncAfter: both, AccessBefore: writes, AccessAfter: writes };
    let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &all } };
    // SAFETY: a list of the caller's, outside any render pass (we record none); the barrier lives for the call.
    unsafe { list.Barrier(&[group]) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_names_programs_and_how_many_at_once() {
        let one = |most| Some(Asked { programs: vec![0x38ad_582f_523f_d7cf], most });
        assert_eq!(asked("38ad582f523fd7cf"), one(1));
        assert_eq!(asked(" 38AD582F523FD7CF : 8 "), one(8));
        assert_eq!(asked("38ad582f523fd7cf, 0123456789abcdef").unwrap().programs.len(), 2);
        assert_eq!(asked("All:4"), Some(Asked { programs: Vec::new(), most: 4 }));
        for wrong in ["on", "38ad582f523fd7c", "38ad582f523fd7cf:0", "38ad582f523fd7cf:x", "38ad582f523fd7cf,", ":2"] {
            assert_eq!(asked(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn no_more_than_so_many_are_under_way() {
        let waits = |most: u32| {
            let mut under_way = UNKNOWN;
            (0..7).map(|_| { let wait; (wait, under_way) = step(under_way, most); u8::from(wait) }).collect::<Vec<_>>()
        };
        assert_eq!(waits(1), [1; 7]);
        assert_eq!(waits(3), [1, 0, 0, 1, 0, 0, 1]);
    }

    #[test]
    fn the_card_takes_the_barrier() {
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        gpu.run(|list| (0..100).for_each(|_| one_after_the_other(list)));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }
}
