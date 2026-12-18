//! Regression coverage for the two screen-space reflection ray pre-passes
//! (`7168dd781ca7efb9` opaque SSR and `d2b169b82f67ec5b` alpha/glass), read
//! from the hash data files so `darner_shader::sources()` stays untouched.

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    WaveWide,
    LanePairs,
    ConsoleBranches,
    WaveWideMade,
    LocalWaves,
}

const WHOLE: &[(u64, Rule)] = include!("../src/emit/by_hash/whole.rs");
const STRIPPED_GONE: &[u64] = include!("../src/emit/by_hash/stripped_gone.rs");

#[test]
fn ssr_ray_pre_passes_use_wave_wide_with_stripped_fallback() {
    let programs: [(u64, &str); 2] = [
        (0x7168_dd78_1ca7_efb9, "ray pre-pass (opaque SSR)"),
        (0xd2b1_69b8_2f67_ec5b, "ray pre-pass (alpha / glass)"),
    ];
    for (hash, name) in programs {
        let rule = WHOLE.iter().find(|e| e.0 == hash).map(|e| e.1);
        assert_eq!(rule, Some(Rule::WaveWide), "{name} ({hash:016x})");
        assert!(
            STRIPPED_GONE.contains(&hash),
            "{name} ({hash:016x}): fallback stripped form must keep its marks"
        );
    }
}
