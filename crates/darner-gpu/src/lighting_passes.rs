//! Darner's F1 Lighting rows that leave title passes out (`crate::pipeline::make`'s
//! `left_out`), by the program hashes the layer prints:
//!
//! - Water light (`DARNER_WATER_LIGHT`, on unless `0`): the light in the water's volume, in
//!   tiles (its two tiled transmission programs). Off, the water has no light of its own
//!   depth: darker and bluer, a little faster. Darner left them out only on hosts of 32-lane
//!   waves, where its translation had dark blocks in them; here `0` leaves them out on any card,
//!   as the row says.
//! - Distant RT shadows (`DARNER_DISTANT_RT_SHADOWS`, on unless `0`): the four distant
//!   ray-traced shadow passes. Darner's test profile had them off, for stripes and a black
//!   circle its own translation drew in far shadows; the base runs them, so on is kept.
//! - Heap defrag and heat haze is `DARNER_LEAVE_OUT` itself (the row writes the two hashes).

/// The water's tiled light programs.
pub(crate) const WATER_LIGHT: [&str; 2] = ["5dc3b25986622949", "6f225b641c5b0708"];

/// The distant ray-traced shadow passes.
pub(crate) const DISTANT_SHADOW_PASSES: [&str; 4] = ["a1b20bc47e3c9597", "e8c962358d862e3f", "17829ac71aab4e8d", "afeea48bbb9913ad"];

/// The temporal resolve of the see-through layer. Translated, it makes glasses glow indoors
/// when ray tracing is off (RTX 2070 SUPER, confirmed fixed by leaving it out). Darner's play
/// left it out in that mode; with ray tracing on it stays (without it, ray-traced reflections
/// leave windows).
pub(crate) const GLASS_RESOLVE: &str = "34992f2b65a789a5";

/// Whether the glass resolve is left out: ray tracing is off and `DARNER_GLASS_RESOLVE` (the
/// value given) is not `1`. `DARNER_GLASS_RESOLVE=1` keeps the pass in the off mode.
fn glass_resolve_out(rt_off: bool, switch: Option<&str>) -> bool {
    rt_off && switch.map(str::trim) != Some("1")
}

/// Whether a pipeline of these shaders is left out because the glass resolve is.
pub(crate) fn glass_resolve_left_out<'a>(mut hashes: impl Iterator<Item = &'a str>) -> bool {
    static OUT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let out = *OUT.get_or_init(|| {
        glass_resolve_out(crate::rt_mode::off(), std::env::var("DARNER_GLASS_RESOLVE").ok().as_deref())
    });
    out && hashes.any(|h| h == GLASS_RESOLVE)
}

/// The reflection programs `trustno1/main` leaves out of its wave-wide form
/// (`WIDE_SKIP_DEFAULT` in its `emit/lower/analysis.rs`), which, by reading the code, run split
/// into two 32-lane halves (not checked per program). Not in it: the pre-passes `7168dd781ca7efb9`/`d2b169b82f67ec5b` (their own rule),
/// `34992f2b65a789a5` (`DARNER_LEAVE_OUT`) and `71883e40620a567a` (folded exactly on main).
pub(crate) const REFLECT_SKIP_PASSES: [&str; 10] = [
    "068786c4b7e04851", "0ffd3b911e35e7d0", "1069ceb574bc92ca", "3c9d23fa83d63d43", "4031c6c05fa7ec48",
    "441c0b3940ddfa2d", "6547aeeef562cc81", "780546beec578f2c", "81c535cf85fd9fd5", "cdaa46da629ca631",
];

/// What `DARNER_REFLECT_SKIP`'s value adds to `DARNER_LEAVE_OUT`: the list for `1`, else none.
fn reflect_skip(value: Option<&str>) -> &'static [&'static str] {
    if value.is_some_and(|v| v.trim() == "1") { &REFLECT_SKIP_PASSES } else { &[] }
}

/// The hashes `DARNER_REFLECT_SKIP=1` adds to `DARNER_LEAVE_OUT` (none while unset or `0`). Off by
/// default: it changes the picture, and a runtime leave-out leaves the shader cache key alone.
pub(crate) fn reflect_skip_left_out() -> &'static [&'static str] {
    reflect_skip(std::env::var("DARNER_REFLECT_SKIP").ok().as_deref())
}

/// A switch that is on unless its value is `0`.
fn off(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "0")
}

fn water_light_off() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| off(std::env::var("DARNER_WATER_LIGHT").ok().as_deref()))
}

/// Whether a pipeline of these shaders is left out by Water light OFF.
pub(crate) fn water_light_left_out<'a>(mut hashes: impl Iterator<Item = &'a str>) -> bool {
    water_light_off() && hashes.any(|h| WATER_LIGHT.contains(&h))
}

/// The hashes Distant RT shadows OFF adds to `DARNER_LEAVE_OUT` (none while on).
pub(crate) fn distant_shadows_left_out() -> &'static [&'static str] {
    if off(std::env::var("DARNER_DISTANT_RT_SHADOWS").ok().as_deref()) { &DISTANT_SHADOW_PASSES } else { &[] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_unless_0() {
        assert!(!off(None));
        assert!(!off(Some("")));
        assert!(!off(Some("1")));
        assert!(off(Some("0")));
        assert!(off(Some(" 0 ")));
    }

    #[test]
    fn glass_resolve_follows_ray_tracing() {
        assert!(glass_resolve_out(true, None));
        assert!(glass_resolve_out(true, Some("0")));
        assert!(!glass_resolve_out(false, None));
        assert!(!glass_resolve_out(false, Some("0")));
        assert!(!glass_resolve_out(true, Some("1")));
        assert!(!glass_resolve_out(true, Some(" 1 ")));
    }

    #[test]
    fn glass_resolve_is_added_beside_the_users_list() {
        // The user's list (`pipeline::make::leave_out`) is a separate check: both hold.
        let user = ["0123456789abcdef"];
        let shaders = [GLASS_RESOLVE, "0123456789abcdef", "ffffffffffffffff"];
        assert!(shaders.iter().any(|h| glass_resolve_out(true, None) && *h == GLASS_RESOLVE));
        assert!(user.contains(&shaders[1]));
        assert!(!user.contains(&GLASS_RESOLVE));
    }

    #[test]
    fn reflect_skip_is_off_unless_1() {
        assert!(reflect_skip(None).is_empty());
        assert!(reflect_skip(Some("")).is_empty());
        assert!(reflect_skip(Some("0")).is_empty());
        assert!(reflect_skip(Some("068786c4b7e04851")).is_empty());
        assert_eq!(reflect_skip(Some(" 1 ")), &REFLECT_SKIP_PASSES);
        assert_eq!(REFLECT_SKIP_PASSES.len(), 10);
        for h in ["7168dd781ca7efb9", "d2b169b82f67ec5b", "34992f2b65a789a5", "71883e40620a567a"] {
            assert!(!REFLECT_SKIP_PASSES.contains(&h));
        }
    }

    #[test]
    fn hashes_are_the_printed_form() {
        for h in WATER_LIGHT.iter().chain(&DISTANT_SHADOW_PASSES).chain(&[GLASS_RESOLVE]).chain(&REFLECT_SKIP_PASSES) {
            assert_eq!(h.len(), 16);
            assert!(h.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        }
    }
}
