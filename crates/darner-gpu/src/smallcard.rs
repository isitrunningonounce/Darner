//! Darner's small-card memory guard and its Series S profile for cards of
//! 8 GB or less (CARRY.md row 2), joined to the base's card budget
//! (`crate::cardmem`).
//!
//! **The guard.** The layer's planners weigh the system's use against the
//! budget, but DLSS, the driver and the swap chain take card memory after
//! them that none of them counts: 419-436 MB "unaccounted" on an RTX 4050
//! Laptop 6 GB (budget 5,116 MB), whose use then sat over the budget for
//! the rest of the run, and Windows moved card memory into the PC's on its
//! own (the shared use went from 1.1 to 4.9 GB in ten seconds, frames to 12
//! a second). An RTX 3050 8 GB at its budget line had MMU faults and a
//! silent hang. So a card whose system budget is under [`SMALL_CARD_BUDGET`]
//! is planned [`headroom`] under it (`DARNER_SMALL_CARD_HEADROOM_MB`, 512 by
//! default, 0 turns it off, at most 2048), when no limit is given
//! ([`planned_budget`]). A given limit (`--card-budget`, F1 > Memory > VRAM
//! limit, `DARNER_VRAM_BUDGET_MB`) decides, as in Darner. The base's own
//! margin (`cardmem::Figures::target`, a sixteenth of the budget) is taken
//! under the planned budget, so it scales with the card as before.
//!
//! **The Series S profile.** Series X gives the title about 10 GB of the
//! card at its quality; a card of 8 GB (Windows' budget 7.2-7.5 GB) does not
//! hold it and pages. A start that names no console (no `--console`, none
//! chosen in F1) is a Series S on a card of [`SERIES_S_MOST_MB`] or less of
//! its own memory, and a Series X on a larger one, as before
//! ([`console_for_card`]). The player's choice always wins.

use std::sync::OnceLock;

/// Cards whose system budget is under this get [`headroom`] taken off it
/// (Darner's line: 7.5 GB, so an 8 GB card's 7.2-7.5 GB budget is in).
pub(crate) const SMALL_CARD_BUDGET: u64 = 7680 << 20;

/// The least budget [`planned_budget`] plans with, and the least a limit
/// can name (`DARNER_VRAM_BUDGET_MB` under it is taken as it).
pub const LEAST_BUDGET_MB: u64 = 2048;

/// The most of its own memory a card may have, in MB, and start as a
/// Series S when no console is chosen: an "8 GB" card (8,192 MB; laptops
/// and some cards report a little less, never more).
pub const SERIES_S_MOST_MB: u64 = 8 * 1024 + 512;

/// What a small card's budget is planned under, in bytes
/// (`DARNER_SMALL_CARD_HEADROOM_MB`, 512 by default, 0 turns it off, at
/// most 2048).
pub(crate) fn headroom() -> u64 {
    static MB: OnceLock<u64> = OnceLock::new();
    *MB.get_or_init(|| headroom_mb(std::env::var("DARNER_SMALL_CARD_HEADROOM_MB").ok().as_deref())) << 20
}

/// [`headroom`]'s MB from the variable's value.
fn headroom_mb(value: Option<&str>) -> u64 {
    value.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(512).min(2048)
}

/// The budget planned with for a system budget of `system` bytes: `cap`
/// when given (the player's limit, the lower of it and the system's); else,
/// on a card under [`SMALL_CARD_BUDGET`], `system` less `headroom`, never
/// under [`LEAST_BUDGET_MB`] nor over `system`; else `system`.
pub(crate) fn planned_budget(system: u64, cap: Option<u64>, headroom: u64) -> u64 {
    if let Some(cap) = cap {
        return system.min(cap);
    }
    if system == 0 || system >= SMALL_CARD_BUDGET || headroom == 0 {
        return system;
    }
    system.saturating_sub(headroom).max(LEAST_BUDGET_MB << 20).min(system)
}

/// `DARNER_VRAM_BUDGET_MB` (Darner's VRAM limit) as the budget the launch
/// asks for, in MB: a number, at least [`LEAST_BUDGET_MB`]; `None` unset,
/// empty or not a number.
pub fn vram_budget_mb(value: Option<&str>) -> Option<u64> {
    let mb = value?.trim().parse::<u64>().ok().filter(|mb| *mb > 0)?;
    Some(mb.max(LEAST_BUDGET_MB))
}

/// Says once that a small card is planned under its budget.
pub(crate) fn said(system: u64, planned: u64) {
    static SAID: std::sync::Once = std::sync::Once::new();
    if planned < system {
        SAID.call_once(|| {
            tracing::info!(
                system_mb = system >> 20,
                planned_mb = planned >> 20,
                "small card: planned under the system's budget (DARNER_SMALL_CARD_HEADROOM_MB=0 turns it off)"
            );
        });
    }
}

/// Whether a start that names no console is a Series S, on a card of `mb`
/// MB of its own memory (`None`: not known, a Series X as before).
pub fn series_s_for(mb: Option<u64>) -> bool {
    mb.is_some_and(|mb| mb > 0 && mb <= SERIES_S_MOST_MB)
}

/// The card the host device will be made on, as `crate::host` picks it
/// (the first high-performance hardware adapter): its own memory in MB.
/// Asked before the host is made; `None` where DXGI gives none.
pub fn card_memory_mb() -> Option<u64> {
    use windows::Win32::Graphics::Dxgi::*;
    // SAFETY: plain DXGI queries that fill our structures.
    unsafe {
        let factory = CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        let mut idx = 0u32;
        while let Ok(adapter) = factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(idx, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) {
            idx += 1;
            let Ok(desc) = adapter.GetDesc1() else { continue };
            if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                continue;
            }
            return Some((desc.DedicatedVideoMemory >> 20) as u64);
        }
    }
    None
}

/// The first of `names` (the adapters in DXGI's preference order) the host device is made on, as
/// `crate::host` goes: the card `DARNER_ADAPTER` names first (`crate::adapter::ordered`), no
/// software adapter, and one `usable` (the host needs enhanced barriers).
fn pick_adapter(names: &[String], software: &[bool], named: Option<&str>, mut usable: impl FnMut(usize) -> bool) -> Option<usize> {
    crate::adapter::ordered(names, named).into_iter().find(|&i| !software.get(i).copied().unwrap_or(false) && usable(i))
}

/// The card the host device will be made on, as `crate::host::create_host_device` picks it
/// ([`pick_adapter`]: `DARNER_ADAPTER` first, no software adapter, one with enhanced barriers):
/// its name and its driver package version as the system counts it
/// (`IDXGIAdapter::CheckInterfaceSupport`; 0: not given, which is no key to share by). `None`
/// where there is no such adapter. Keys the preload's shared done mark (`DARNER_WARM_SHARED=1`,
/// `darner::preload::start`).
pub fn card_and_driver() -> Option<(String, i64)> {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::*;
    // SAFETY: plain DXGI queries that fill our structures; a device made only to ask its options.
    unsafe {
        let factory = CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        let mut found: Vec<IDXGIAdapter1> = Vec::new();
        while let Ok(adapter) = factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(found.len() as u32, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) {
            found.push(adapter);
        }
        let descs: Vec<Option<DXGI_ADAPTER_DESC1>> = found.iter().map(|a| a.GetDesc1().ok()).collect();
        let names: Vec<String> = descs
            .iter()
            .map(|d| {
                d.as_ref().map_or_else(String::new, |d| {
                    let len = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
                    String::from_utf16_lossy(&d.Description[..len])
                })
            })
            .collect();
        let software: Vec<bool> = descs.iter().map(|d| d.as_ref().is_some_and(|d| d.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0)).collect();
        let i = pick_adapter(&names, &software, crate::adapter::named().as_deref(), |i| {
            let mut dev: Option<ID3D12Device> = None;
            if D3D12CreateDevice(&found[i], D3D_FEATURE_LEVEL_12_0, &mut dev).is_err() {
                return false;
            }
            let Some(dev) = dev else { return false };
            let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
            dev.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS12, (&raw mut options).cast(), size_of_val(&options) as u32).is_ok()
                && options.EnhancedBarriersSupported.as_bool()
        })?;
        let driver = found[i].CheckInterfaceSupport(&<IDXGIDevice as windows::core::Interface>::IID).unwrap_or(0);
        Some((names[i].clone(), driver))
    }
}

/// The console for a start that names none: Series S (`true`) on a card of
/// 8 GB or less ([`series_s_for`]), and the card's MB for the log.
pub fn console_for_card() -> (bool, Option<u64>) {
    let mb = card_memory_mb();
    (series_s_for(mb), mb)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MB: u64 = 1 << 20;

    #[test]
    fn small_cards_plan_under_their_budget_others_as_before() {
        // RTX 4050 Laptop 6 GB: 5,116 MB less 512.
        assert_eq!(planned_budget(5116 * MB, None, 512 * MB), 4604 * MB);
        // An 8 GB card's budget (7.2-7.5 GB) is a small card's.
        assert_eq!(planned_budget(7400 * MB, None, 512 * MB), 6888 * MB);
        // A given limit decides, the lower of it and the system's.
        assert_eq!(planned_budget(5116 * MB, Some(4096 * MB), 512 * MB), 4096 * MB);
        assert_eq!(planned_budget(5116 * MB, Some(8192 * MB), 512 * MB), 5116 * MB);
        // A 12 GB card and an unknown budget: unchanged.
        assert_eq!(planned_budget(11_000 * MB, None, 512 * MB), 11_000 * MB);
        assert_eq!(planned_budget(7680 * MB, None, 512 * MB), 7680 * MB);
        assert_eq!(planned_budget(0, None, 512 * MB), 0);
        // Off, and never under 2 GiB.
        assert_eq!(planned_budget(5116 * MB, None, 0), 5116 * MB);
        assert_eq!(planned_budget(2300 * MB, None, 512 * MB), 2048 * MB);
        assert_eq!(planned_budget(1500 * MB, None, 512 * MB), 1500 * MB);
    }

    #[test]
    fn the_headroom_is_512_mb_unless_given_and_at_most_2048() {
        assert_eq!(headroom_mb(None), 512);
        assert_eq!(headroom_mb(Some("x")), 512);
        assert_eq!(headroom_mb(Some(" 0 ")), 0);
        assert_eq!(headroom_mb(Some("768")), 768);
        assert_eq!(headroom_mb(Some("9000")), 2048);
    }

    #[test]
    fn the_vram_limit_is_at_least_2048_mb() {
        assert_eq!(vram_budget_mb(None), None);
        assert_eq!(vram_budget_mb(Some("")), None);
        assert_eq!(vram_budget_mb(Some("auto")), None);
        assert_eq!(vram_budget_mb(Some("0")), None);
        assert_eq!(vram_budget_mb(Some("1024")), Some(2048));
        assert_eq!(vram_budget_mb(Some(" 6144 ")), Some(6144));
    }

    #[test]
    fn the_adapter_is_picked_as_the_host_does() {
        let names: Vec<String> = ["Card A", "Card B", "Basic Render"].map(String::from).to_vec();
        let soft = [false, false, true];
        assert_eq!(pick_adapter(&names, &soft, None, |_| true), Some(0));
        // DARNER_ADAPTER names B: B is the card, not the first in DXGI's order.
        assert_eq!(pick_adapter(&names, &soft, Some("card b"), |_| true), Some(1));
        // A card without enhanced barriers is skipped, a software one never taken.
        assert_eq!(pick_adapter(&names, &soft, None, |i| i != 0), Some(1));
        assert_eq!(pick_adapter(&names, &soft, None, |_| false), None);
        // A name nothing holds: the usual order.
        assert_eq!(pick_adapter(&names, &soft, Some("none"), |_| true), Some(0));
    }

    #[test]
    fn cards_of_8_gb_or_less_start_as_a_series_s() {
        assert!(series_s_for(Some(8192)));
        assert!(series_s_for(Some(8188)));
        assert!(series_s_for(Some(6144)));
        assert!(series_s_for(Some(4096)));
        // Larger cards are not forced there.
        assert!(!series_s_for(Some(10_240)));
        assert!(!series_s_for(Some(12_288)));
        assert!(!series_s_for(Some(16_376)));
        // Unknown: Series X, as before.
        assert!(!series_s_for(None));
        assert!(!series_s_for(Some(0)));
    }
}
