//! What the converter changes in the program that brings the screen's light probes to the pixels, `4078fdca31351a73` (`emit/by_hash/code.rs`, "The light
//! of the screen's light probes"), run here word by word: a probe that faces another way than the pixel weighs little, and no longer nothing.

/// `emit::by_hash::Code`.
struct Code {
    len: usize,
    fnv: u64,
    from: usize,
    to: usize,
    words: &'static [u32],
    every_host: bool,
}

const DEFRAG_SCAN: &[u32] = include!("../src/emit/by_hash/defrag_scan.rs");
const CODE: &[Code] = include!("../src/emit/by_hash/code.rs");

/// The weight that the replaced stretch adds for one probe with the weight `near` of its distance and depth, on a pixel that faces along z and a probe
/// at the pixel seen `off` to the side of that, and what it adds of its light.
fn weigh(near: f32, off: f32) -> [f32; 4] {
    let rule = CODE.iter().find(|r| r.fnv == 0x8cb5_dcab_cad6_1f24).unwrap();
    assert!(rule.len == 3712 && rule.every_host && rule.to - rule.from == 4 * rule.words.len());
    let mut code: Vec<u8> = rule.words.iter().flat_map(|w| w.to_le_bytes()).collect();
    code.extend(0xBF81_0000u32.to_le_bytes());
    let mut v = [0f32; 32];
    // The pixel's direction (v4, v5, v3) and the way to the probe (v19, v23, v17); v14 the probe's reach, v11 to v13 its light.
    [v[3], v[4], v[5]] = [1.0, 0.0, 0.0];
    [v[17], v[19], v[23]] = [off.cos(), off.sin(), 0.0];
    [v[11], v[12], v[13], v[15]] = [3.0, 2.0, 1.0, near];
    for i in darner_shader::gfx10::decode(&code).unwrap() {
        let text = i.text(false);
        let (name, rest) = text.split_once(' ').unwrap_or((&text, ""));
        let clamp = rest.ends_with(" clamp");
        let o: Vec<&str> = rest.trim_end_matches(" clamp").split(", ").collect();
        let of = |t: &str| match t.strip_prefix("lit(0x") {
            Some(bits) => f32::from_bits(u32::from_str_radix(bits.trim_end_matches(')'), 16).unwrap()),
            None => v[t[1..].parse::<usize>().unwrap()],
        };
        let value = match name {
            "s_waitcnt" | "s_endpgm" => continue,
            "v_fmac_f32" => of(o[1]).mul_add(of(o[2]), of(o[0])),
            "v_mul_legacy_f32" => of(o[1]) * of(o[2]),
            "v_add_f32" => of(o[1]) + of(o[2]),
            "v_max_f32" => of(o[1]).max(of(o[2])),
            "v_rsq_f32" => of(o[1]).sqrt().recip(),
            _ => panic!("{text}"),
        };
        v[o[0][1..].parse::<usize>().unwrap()] = if clamp { value.clamp(0.0, 1.0) } else { value };
    }
    assert_eq!(v[2], v[6]);
    [v[2], v[8], v[9], v[10]]
}

#[test]
fn a_probe_that_faces_another_way_weighs_little_and_not_nothing() {
    // One that faces as the pixel does counts in full, with its light.
    assert_eq!(weigh(0.5, 0.0).map(|x| (x * 1000.0).round() / 1000.0), [0.5, 0.5, 1.0, 1.5]);
    // Between the two it is the title's: 20 times what the cosine has over 0.95.
    let half = 0.975f32.acos();
    assert!((weigh(1.0, half)[0] - 0.5).abs() < 1e-3);
    for off in [0.33, 1.0, std::f32::consts::FRAC_PI_2, 3.0] {
        let [weight, light @ ..] = weigh(1.0, off);
        // Four of them stay under the 0.01 below which the program's second search comes first ...
        assert!(weight > 0.0 && 4.0 * weight < 0.01, "{off}: {weight}");
        // ... and their light, by the weight, is the probe's.
        assert!(light.iter().zip([1.0, 2.0, 3.0]).all(|(l, whole)| (l / weight - whole).abs() < 1e-3), "{off}: {light:?}");
    }
}
