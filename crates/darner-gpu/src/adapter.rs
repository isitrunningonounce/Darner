//! `DARNER_ADAPTER` (Darner's F1 row Picture > GPU): which graphics card runs
//! the game on a PC with more than one. The first hardware adapter whose
//! name holds the value (any case) is tried first for the host device
//! (`crate::host`), before the base's own order (high performance first,
//! one with enhanced barriers); unset or empty, that order alone (AUTO).
//! A named card that cannot be the host device (none of that name, no
//! enhanced barriers) is said in the log, and the base's order goes on.
//!
//! [`cards`] lists the cards the menu offers: hardware adapters with 2 GB of
//! memory of their own or more, by name, each once, in Windows' order.

use std::sync::OnceLock;

/// The switch.
pub const SWITCH: &str = "DARNER_ADAPTER";

/// Own memory from which a card counts as one of its own, not an integrated GPU.
const CARD_MEMORY: u64 = 2 << 30;

/// The value of [`SWITCH`], trimmed, if it names anything.
pub fn named() -> Option<String> {
    std::env::var(SWITCH).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// Whether the adapter called `name` is the one `wanted` names.
pub fn matches(name: &str, wanted: &str) -> bool {
    !wanted.trim().is_empty() && name.to_lowercase().contains(&wanted.trim().to_lowercase())
}

/// `indices` (the adapters in the base's order, by their names) with those
/// `wanted` names first, each group in its own order.
pub fn ordered(names: &[String], wanted: Option<&str>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..names.len()).collect();
    if let Some(wanted) = wanted {
        order.sort_by_key(|&i| !matches(&names[i], wanted));
    }
    order
}

/// The adapter the host already selected, without opening a device.
pub fn active_name() -> Option<&'static str> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    let host = crate::host::host_if_initialized()?;
    NAME.get_or_init(|| host.adapter_name()).as_deref()
}

/// The cards the menu offers (module comment), read once.
pub fn cards() -> &'static [String] {
    static CARDS: OnceLock<Vec<String>> = OnceLock::new();
    CARDS.get_or_init(|| {
        let mut all: Vec<String> = Vec::new();
        #[cfg(windows)]
        // SAFETY: a factory of our own; adapters only described.
        unsafe {
            use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
            if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
                for i in 0.. {
                    let Ok(adapter) = factory.EnumAdapters1(i) else { break };
                    let Ok(desc) = adapter.GetDesc1() else { continue };
                    if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || (desc.DedicatedVideoMemory as u64) < CARD_MEMORY {
                        continue;
                    }
                    let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
                    let name = String::from_utf16_lossy(&desc.Description[..len]).trim().to_owned();
                    if !name.is_empty() && !all.contains(&name) {
                        all.push(name);
                    }
                }
            }
        }
        all
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_card_goes_first_and_the_rest_keep_their_order() {
        let names: Vec<String> = ["Intel(R) UHD Graphics", "NVIDIA GeForce RTX 5070", "AMD Radeon RX 7800 XT"].map(String::from).to_vec();
        assert_eq!(ordered(&names, None), [0, 1, 2]);
        assert_eq!(ordered(&names, Some("rtx 5070")), [1, 0, 2]);
        assert_eq!(ordered(&names, Some(" Radeon ")), [2, 0, 1]);
        assert_eq!(ordered(&names, Some("nothing like it")), [0, 1, 2]);
        assert!(matches("NVIDIA GeForce RTX 5070", "geforce"));
        assert!(!matches("NVIDIA GeForce RTX 5070", "  "));
    }
}
