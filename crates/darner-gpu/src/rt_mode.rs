//! F1 > Picture > Ray tracing (`DARNER_MENU_RT`, Darner's row): whether the title's rays
//! find the scene.
//!
//! - `hardware` (the default, as Darner's play defaults have it) and `software`: the host
//!   builds the title's structures on the card's ray tracing cores (`crate::rt`). Darner's
//!   SOFTWARE ran the title's own builder in shaders only on a card without DXR 1.1 and
//!   used the cores everywhere else; this build needs DXR 1.1 (`crate::host`
//!   `require_ray_queries`), so the two are the same here.
//! - `off`: the non-ray-traced mode for weaker cards. The title is told no bottom level has
//!   any bytes (its prebuild answered 0, the title's own word for no structure: it allocates
//!   and builds none), a bottom-level build or rehydrate that comes all the same is not
//!   made, and no top level is built either: with no bottom level every instance of one is
//!   inactive, so the layer's empty top level is bound in its place (`crate::rt::structure`).
//!   So every ray the title traces finds nothing, as with
//!   Darner's `DARNER_BVH_MISS=1` with its builder off, and the card does none of the
//!   building. The light the rays would have brought is stood in for by
//!   `crate::ambient` (Light estimate, Fog cap, Reflection estimate, Neutral probe light,
//!   Foliage speck fix) and `crate::mirror` (Mirror light), which act only in this mode
//!   ([`crate::rt::rays_found`]).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The row's values as `DARNER_MENU_RT` carries them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Hardware,
    Software,
    Off,
}

/// The mode of a `DARNER_MENU_RT` value: `off` (also `0`, `none`), `software`, anything else
/// (unset, `hardware`, an unknown word) the default.
fn parse(value: Option<&str>) -> Mode {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("off" | "0" | "none") => Mode::Off,
        Some("software") => Mode::Software,
        _ => Mode::Hardware,
    }
}

/// The default where `DARNER_MENU_RT` is unset: off on an AMD RX 6000 card (RDNA2), else
/// hardware. On .02 every RX 6000 log players sent (6950 XT, 6700 XT, 6800; #1035) lost the
/// device 12-55 s after the host's ray tracing came on, with the AMD drop of the title's own
/// walking programs in place and without the replacement shaders as well; none of them had
/// picked ray tracing (auto-detect picks it off, but no row carried that pick).
/// Off as well on a card of 8 GB or less of its own memory (the Series S cards,
/// `crate::smallcard::series_s_for`): an RTX 3050 6 GB whose saved choice was lost
/// went from 29 fps with it off to 3 with it on, over its budget. The player's
/// choice still wins: `DARNER_MENU_RT=hardware` turns it on there.
fn default_mode(rdna2: bool, small: bool) -> Mode {
    if rdna2 || small { Mode::Off } else { Mode::Hardware }
}

/// The mode of this run, read once and said once. Unset, it waits for the host's card to be
/// known before it keeps an answer ([`default_mode`]), as it does unless off was picked;
/// before that it answers hardware.
pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    if let Some(mode) = MODE.get() {
        return *mode;
    }
    let value = std::env::var("DARNER_MENU_RT").ok();
    // Without inline ray queries (DXR tier 1.0) every ray misses, whatever was picked: off,
    // with what stands in for the light.
    if parse(value.as_deref()) != Mode::Off {
        if crate::host::host().is_none() {
            return Mode::Hardware;
        }
        if !darner_shader::emit::host_ray_queries() {
            return *MODE.get_or_init(|| {
                tracing::info!("ray tracing: off, this card has no inline ray queries (DXR tier 1.1)");
                Mode::Off
            });
        }
    }
    let default = if value.is_none() {
        match crate::host::host() {
            Some(host) => Some(default_mode(
                host.is_amd_rdna2(),
                crate::smallcard::series_s_for(crate::smallcard::card_memory_mb()),
            )),
            None => return Mode::Hardware,
        }
    } else {
        None
    };
    *MODE.get_or_init(|| {
        let mode = default.unwrap_or_else(|| parse(value.as_deref()));
        if value.is_none() && mode == Mode::Off {
            tracing::info!(
                "ray tracing: off by default on AMD RX 6000 cards (they lost the device with it on) and cards of \
                 8 GB or less (over their memory with it on); \
                 DARNER_MENU_RT=hardware or F1 > Picture > Ray tracing turns it on"
            );
            return mode;
        }
        match mode {
            Mode::Off => tracing::info!(
                "ray tracing: off (DARNER_MENU_RT=off): no bottom-level structure is built, the title's rays find \
                 nothing, and the light estimate stands in"
            ),
            Mode::Software => tracing::info!(
                "ray tracing: software (DARNER_MENU_RT=software): the card's ray tracing cores build the structures, \
                 as for hardware (this build needs DXR 1.1)"
            ),
            Mode::Hardware => {}
        }
        mode
    })
}

/// Ray tracing is off ([`Mode::Off`]).
pub(crate) fn off() -> bool {
    mode() == Mode::Off
}

/// What the off mode kept from being made: counted, the first of each kind said.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Kept {
    /// Bottom-level prebuilds answered 0.
    Prebuild = 0,
    /// Bottom-level builds the title asked for all the same, not made.
    Build,
    /// Rehydrates (prebuilt bottom levels) not made.
    Rehydrate,
    /// Top levels not built: the empty one is bound in their place.
    Top,
}

static KEPT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub(crate) fn kept(what: Kept) {
    if KEPT[what as usize].fetch_add(1, Relaxed) == 0 {
        tracing::info!(kind = ?what, "ray tracing off (DARNER_MENU_RT=off): a structure not made (the first of its kind)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rx_6000_cards_default_to_off() {
        for id in [0x73A5, 0x73BF, 0x73DF, 0x73EF, 0x73FF, 0x7422, 0x743F] {
            assert!(crate::host::is_rdna2_device(id), "{id:#x}");
        }
        // RX 7000 (Navi 31/32/33) and RX 9000 keep the default.
        for id in [0x744C, 0x7480, 0x747E, 0x7550, 0x7590] {
            assert!(!crate::host::is_rdna2_device(id), "{id:#x}");
        }
        assert_eq!(default_mode(true, false), Mode::Off);
        assert_eq!(default_mode(false, true), Mode::Off);
        assert_eq!(default_mode(false, false), Mode::Hardware);
    }

    #[test]
    fn the_rows_values() {
        assert_eq!(parse(None), Mode::Hardware);
        assert_eq!(parse(Some("")), Mode::Hardware);
        assert_eq!(parse(Some("hardware")), Mode::Hardware);
        assert_eq!(parse(Some("HARDWARE ")), Mode::Hardware);
        assert_eq!(parse(Some("software")), Mode::Software);
        assert_eq!(parse(Some("off")), Mode::Off);
        assert_eq!(parse(Some(" Off")), Mode::Off);
        assert_eq!(parse(Some("0")), Mode::Off);
        assert_eq!(parse(Some("none")), Mode::Off);
        assert_eq!(parse(Some("anything")), Mode::Hardware);
    }

    /// The counts are taken whole by one reader while others add (as the list threads do).
    #[test]
    fn counts_from_many_threads_add_up() {
        let before = KEPT[Kept::Build as usize].load(Relaxed);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..1000 {
                        kept(Kept::Build);
                    }
                });
            }
        });
        assert!(KEPT[Kept::Build as usize].load(Relaxed) >= before + 8000);
    }
}
