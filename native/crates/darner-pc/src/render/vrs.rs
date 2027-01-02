//! Hardware Variable Rate Shading (D3D12 per-draw VRS), gated behind `DARNER_VRS` (`1` | `gbuffer`).
//!
//! When enabled, `vrs_enabled` (`0x619`) is turned on for the engine so its Tier 1 per-draw shading-rate
//! table (`0x148770348`) populates `[ctx + 0x12380]` via `0x248_C0D0` / `0x248_C0F0`. Each graphics
//! recorder caches the active rate per command list and calls `RSSetShadingRate` only on changes.
//! When `DARNER_VRS` is unset or `0`, nothing is queried or emitted so prior behavior is preserved identically.
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    On,
    GBuffer,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Caps {
    pub(crate) tier: i32,
    pub(crate) additional: bool,
}

static MODE: OnceLock<Mode> = OnceLock::new();
static CAPS: OnceLock<Caps> = OnceLock::new();

#[cfg(test)]
std::thread_local! {
    static TEST_MODE: std::cell::Cell<Option<Mode>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) struct ModeGuard(Option<Mode>);

#[cfg(test)]
impl Drop for ModeGuard {
    fn drop(&mut self) {
        TEST_MODE.with(|c| c.set(self.0));
    }
}

#[cfg(test)]
pub(crate) fn with_test_mode(mode: Mode) -> ModeGuard {
    let prev = TEST_MODE.with(|c| c.replace(Some(mode)));
    ModeGuard(prev)
}

pub(crate) fn mode() -> Mode {
    #[cfg(test)]
    if let Some(m) = TEST_MODE.with(|c| c.get()) {
        return m;
    }
    *MODE.get_or_init(|| match std::env::var("DARNER_VRS").ok().as_deref().map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("gbuffer") => Mode::GBuffer,
        Some("1") | Some("on") | Some("ON") | Some("true") | Some("TRUE") => Mode::On,
        _ => Mode::Off,
    })
}

/// Whether `DARNER_VRS` asks for Tier 1 per-draw VRS (used to auto-enable `vrs_enabled` in settings).
#[inline(always)]
pub(crate) fn wants_tier1() -> bool {
    matches!(mode(), Mode::On | Mode::GBuffer)
}

#[inline(always)]
pub(crate) fn active() -> bool {
    wants_tier1() && caps().is_some_and(|c| c.tier >= D3D12_VARIABLE_SHADING_RATE_TIER_1.0)
}

#[inline(always)]
pub(crate) fn tier2() -> bool {
    caps().is_some_and(|c| c.tier >= D3D12_VARIABLE_SHADING_RATE_TIER_2.0)
}

pub(crate) fn caps() -> Option<Caps> {
    CAPS.get().copied()
}

pub(crate) fn query_caps(device: &ID3D12Device) -> Caps {
    let mut opt = D3D12_FEATURE_DATA_D3D12_OPTIONS6::default();
    // SAFETY: plain CheckFeatureSupport query for D3D12_OPTIONS6.
    let ok = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS6, (&raw mut opt).cast(), size_of_val(&opt) as u32)
    }
    .is_ok();
    if ok {
        Caps {
            tier: opt.VariableShadingRateTier.0,
            additional: opt.AdditionalShadingRatesSupported.as_bool(),
        }
    } else {
        Caps { tier: 0, additional: false }
    }
}

pub(crate) fn init(device: &ID3D12Device) {
    let m = mode();
    if m == Mode::Off {
        return;
    }
    let caps = query_caps(device);
    let _ = CAPS.set(caps);
    tracing::info!(
        ?m,
        tier = caps.tier,
        additional = caps.additional,
        "PC renderer: VRS initialized (DARNER_VRS)"
    );
    if caps.tier < D3D12_VARIABLE_SHADING_RATE_TIER_1.0 {
        tracing::warn!("PC renderer: card does not support VRS (tier {}); hardware VRS stays off", caps.tier);
    }
}

#[cfg(test)]
pub(crate) fn init_for_test(device: &ID3D12Device) -> Caps {
    *CAPS.get_or_init(|| query_caps(device))
}

/// Decodes the engine's `[ctx + 0x12380]` word (`0x248_C0D0` / `0x248_C0F0`, flushed at `0x1400325C0`) into D3D12 rate
/// and optional combiners. Returns `None` combiners on Tier 1 hardware or when both combiners are `PASSTHROUGH`,
/// satisfying D3D12 validation on both Tier 1 and Tier 2 devices while resetting combiners to passthrough.
pub(crate) fn decode_rate(
    packed: u32,
    additional: bool,
    has_tier2: bool,
) -> (D3D12_SHADING_RATE, Option<[D3D12_SHADING_RATE_COMBINER; 2]>) {
    let raw_rate = packed & 0xff;
    let base = match raw_rate {
        0 => D3D12_SHADING_RATE_1X1,
        1 => D3D12_SHADING_RATE_1X2,
        4 => D3D12_SHADING_RATE_2X1,
        5 => D3D12_SHADING_RATE_2X2,
        6 if additional => D3D12_SHADING_RATE_2X4,
        9 if additional => D3D12_SHADING_RATE_4X2,
        10 if additional => D3D12_SHADING_RATE_4X4,
        6 | 9 | 10 => D3D12_SHADING_RATE_2X2,
        _ => D3D12_SHADING_RATE_1X1,
    };
    if !has_tier2 {
        return (base, None);
    }
    let comb = |b: u32| match b {
        0 => D3D12_SHADING_RATE_COMBINER_PASSTHROUGH,
        1 => D3D12_SHADING_RATE_COMBINER_OVERRIDE,
        2 => D3D12_SHADING_RATE_COMBINER_MIN,
        3 => D3D12_SHADING_RATE_COMBINER_MAX,
        4 => D3D12_SHADING_RATE_COMBINER_SUM,
        _ => D3D12_SHADING_RATE_COMBINER_PASSTHROUGH,
    };
    let c0 = comb((packed >> 8) & 0xff);
    let c1 = comb((packed >> 16) & 0xff);
    let combiners = (c0 != D3D12_SHADING_RATE_COMBINER_PASSTHROUGH || c1 != D3D12_SHADING_RATE_COMBINER_PASSTHROUGH)
        .then_some([c0, c1]);
    (base, combiners)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::testgpu::Gpu;

    #[test]
    fn decode_rate_handles_tier1_tier2_additional_and_combiners() {
        // Basic rates on Tier 1: combiners must always be None, even if packed combiner bytes are set.
        assert_eq!(decode_rate(0x0001_0200, false, false), (D3D12_SHADING_RATE_1X1, None));
        assert_eq!(decode_rate(0x0000_0001, false, false), (D3D12_SHADING_RATE_1X2, None));
        assert_eq!(decode_rate(0x0000_0004, false, false), (D3D12_SHADING_RATE_2X1, None));
        assert_eq!(decode_rate(0x0000_0005, false, false), (D3D12_SHADING_RATE_2X2, None));

        // Additional rates clamp to 2x2 when unsupported, decode directly when supported.
        assert_eq!(decode_rate(6, false, true), (D3D12_SHADING_RATE_2X2, None));
        assert_eq!(decode_rate(9, false, true), (D3D12_SHADING_RATE_2X2, None));
        assert_eq!(decode_rate(10, false, true), (D3D12_SHADING_RATE_2X2, None));
        assert_eq!(decode_rate(6, true, true), (D3D12_SHADING_RATE_2X4, None));
        assert_eq!(decode_rate(9, true, true), (D3D12_SHADING_RATE_4X2, None));
        assert_eq!(decode_rate(10, true, true), (D3D12_SHADING_RATE_4X4, None));

        // Unknown base rate falls back to 1x1.
        assert_eq!(decode_rate(0xfe, true, true), (D3D12_SHADING_RATE_1X1, None));

        // Tier 2 passthrough combiners collapse to None; non-passthrough combiners decode accurately.
        assert_eq!(decode_rate(0x0000_0005, true, true), (D3D12_SHADING_RATE_2X2, None));
        assert_eq!(
            decode_rate(0x0001_0000, true, true),
            (
                D3D12_SHADING_RATE_1X1,
                Some([D3D12_SHADING_RATE_COMBINER_PASSTHROUGH, D3D12_SHADING_RATE_COMBINER_OVERRIDE]),
            )
        );
        assert_eq!(
            decode_rate(0x0004_0305, true, true),
            (
                D3D12_SHADING_RATE_2X2,
                Some([D3D12_SHADING_RATE_COMBINER_MAX, D3D12_SHADING_RATE_COMBINER_SUM]),
            )
        );
        assert_eq!(
            decode_rate(0x0000_0201, true, true),
            (
                D3D12_SHADING_RATE_1X2,
                Some([D3D12_SHADING_RATE_COMBINER_MIN, D3D12_SHADING_RATE_COMBINER_PASSTHROUGH]),
            )
        );
        // Unknown combiner values map to PASSTHROUGH, collapsing to None when both are unknown.
        assert_eq!(decode_rate(0x00ff_ff05, true, true), (D3D12_SHADING_RATE_2X2, None));
    }

    #[test]
    fn vrs_per_draw_rates_validate_cleanly_on_gpu() {
        let Some(gpu) = Gpu::get() else { return };
        let caps = init_for_test(&gpu.device);
        if caps.tier < D3D12_VARIABLE_SHADING_RATE_TIER_1.0 {
            return;
        }
        let has_t2 = caps.tier >= D3D12_VARIABLE_SHADING_RATE_TIER_2.0;
        gpu.run(|list| {
            for packed in [0x01u32, 0x04, 0x05, 0x00] {
                let (base, comb) = decode_rate(packed, caps.additional, has_t2);
                assert!(comb.is_none());
                // SAFETY: valid D3D12 graphics command list; None combiners is valid on Tier 1 and Tier 2.
                unsafe { list.RSSetShadingRate(base, None) };
            }
        });
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
}
