//! The sun's far shadows without the light of the leaves before them (`shade_behind_leaves`, off by default, at once).
//!
//! Where the sun's maps end its shadows are traced for one pixel of each quad and filled in from earlier frames. The title takes an earlier point's light
//! without a look at how far it lies along the sun's direction: a wall in the shade shines white between the leaves some metres before it. In these six
//! programs an earlier point has to lie on the surface that is seen, and the two that blend the light into the picture look further for a texel of their
//! own surface (`shaders/replace/same_surface.hlsli`).
//!
//! Each stands beside the program that runs else, as a raw form does ([`super::super::pack::Pack::program`], under [`name_of`]), and a dispatch takes one
//! or the other ([`super::super::programs::Programs::ready`]): so it counts at once, and turned off all is as if these were not there. What they bind is
//! what the pack's own bind; where a pack's bind otherwise, that one stays.
//!
//! They are the sources of `shaders/replace` compiled with `-DDARNER_SAME_SURFACE` besides what [`super`] names. The source of `ab5455fc6abb804f` lies in
//! `shaders/programs` and is from Tequila (0.7.2, GPL-3.0-or-later), like [`super::SUN_ON_NVIDIA`]; its form (our change) runs where that
//! does: elsewhere tiles with coloured glass keep the old blend. Nobody has seen any of them on an AMD card.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::{SUN, declared, traces};

struct Form {
    hash: u64,
    ours: &'static [u8],
}

const BLENDS_ON_NVIDIA: u64 = 0xab54_55fc_6abb_804f;

/// By hash, rising.
static FORMS: [Form; 6] = [
    Form { hash: 0x1782_9ac7_1aab_4e8d, ours: include_bytes!("../../../shaders/programs/same-surface/17829ac71aab4e8d.dxil") },
    Form { hash: 0x191e_caed_66ee_a3b1, ours: include_bytes!("../../../shaders/programs/same-surface/191ecaed66eea3b1.dxil") },
    Form { hash: 0xa1b2_0bc4_7e3c_9597, ours: include_bytes!("../../../shaders/programs/same-surface/a1b20bc47e3c9597.dxil") },
    Form { hash: BLENDS_ON_NVIDIA, ours: include_bytes!("../../../shaders/programs/same-surface/ab5455fc6abb804f.dxil") },
    Form { hash: 0xafee_a48b_bb99_13ad, ours: include_bytes!("../../../shaders/programs/same-surface/afeea48bbb9913ad.dxil") },
    Form { hash: 0xe8c9_6235_8d86_2e3f, ours: include_bytes!("../../../shaders/programs/same-surface/e8c962358d862e3f.dxil") },
];

static ON: AtomicBool = AtomicBool::new(false);

/// The player's `shade_behind_leaves`.
pub(crate) fn set(on: bool) {
    if ON.swap(on, Relaxed) != on {
        tracing::info!("PC renderer: the sun's far shadows {}", if on { "take light from their own surface alone" } else { "are the title's" });
    }
}

pub(in crate::render) fn on() -> bool {
    ON.load(Relaxed)
}

/// What program `hash` is called in this form. (Its own inverse.)
pub(in crate::render) fn name_of(hash: u64) -> u64 {
    hash ^ 0x7375_7266_6163_6573
}

/// The form of program `hash`, of which a pack has `code`.
pub(in crate::render) fn of(hash: u64, code: &[u8]) -> Option<&'static [u8]> {
    with(SUN.load(Relaxed), hash, code)
}

/// `sun`: whether [`super::SUN_ON_NVIDIA`] runs.
fn with(sun: bool, hash: u64, code: &[u8]) -> Option<&'static [u8]> {
    let ours = FORMS.iter().find(|f| f.hash == hash && (sun || hash != BLENDS_ON_NVIDIA))?.ours;
    (declared(ours) == Some(declared(code)?) && (traces(code) || !traces(ours))).then_some(ours)
}

/// Every form there is, with the program it stands beside.
#[cfg(test)]
pub(in crate::render) fn all() -> impl Iterator<Item = (u64, &'static [u8])> {
    FORMS.iter().map(|f| (f.hash, f.ours))
}

#[cfg(test)]
mod tests {
    use super::super::super::desc::Stage;
    use super::super::super::pipelines::tests::{compiled, compiled_with};
    use super::super::super::testgpu::{Gpu, committed};
    use super::super::tiles::launch;
    use super::super::{RENEWED, SUN_ON_NVIDIA};
    use super::*;
    use windows::Win32::Graphics::Direct3D12::*;

    const RULES: &str = include_str!("../../../../../../shaders/replace/same_surface.hlsli");

    /// The sources, and the title's own program of each but the last: its size and its bytes' FNV-1a.
    const SOURCES: [(u64, &str, Option<(usize, u64)>); 6] = [
        (0x1782_9ac7_1aab_4e8d, include_str!("../../../../../../shaders/replace/17829ac71aab4e8d.compute.hlsl"), Some((42964, 0x37d1_190d_7ffc_f060))),
        (0x191e_caed_66ee_a3b1, include_str!("../../../../../../shaders/replace/191ecaed66eea3b1.compute.hlsl"), Some((40684, 0xfd8f_0eb4_dcfc_5eb5))),
        (0xa1b2_0bc4_7e3c_9597, include_str!("../../../../../../shaders/replace/a1b20bc47e3c9597.compute.hlsl"), Some((31192, 0xba62_e660_81f1_dc4d))),
        (0xafee_a48b_bb99_13ad, include_str!("../../../../../../shaders/replace/afeea48bbb9913ad.compute.hlsl"), Some((44548, 0x6198_53cd_c5aa_9f71))),
        (0xe8c9_6235_8d86_2e3f, include_str!("../../../../../../shaders/replace/e8c962358d862e3f.compute.hlsl"), Some((32160, 0x58fe_0152_5cd7_b32f))),
        (BLENDS_ON_NVIDIA, include_str!("../../../shaders/programs/ab5455fc6abb804f.compute.hlsl"), None),
    ];

    fn sum(code: &[u8]) -> u64 {
        code.iter().fold(0xcbf2_9ce4_8422_2325, |sum, &b| (sum ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
    }

    #[test]
    fn it_takes_no_place_of_a_program_that_binds_anything_else() {
        assert!(FORMS.is_sorted_by_key(|f| f.hash));
        for f in &FORMS {
            assert!(f.ours.starts_with(b"DXBC") && u32::from_le_bytes(f.ours[24..28].try_into().unwrap()) as usize == f.ours.len(), "{:016x}", f.hash);
            assert!(!declared(f.ours).unwrap().is_empty());
            assert_eq!(with(true, f.hash, f.ours).map(<[u8]>::as_ptr), Some(f.ours.as_ptr()), "{:016x}", f.hash);
            assert!(with(true, f.hash, RENEWED[0].1[0]).is_none() && with(true, f.hash, b"no container").is_none(), "{:016x}", f.hash);
            assert!(with(true, name_of(f.hash), f.ours).is_none() && name_of(name_of(f.hash)) == f.hash);
            // No other of the renewed programs would lose its place.
            assert!(RENEWED.iter().all(|r| r.0 != f.hash), "{:016x}", f.hash);
        }
        // Tequila's program runs on NVIDIA's cards alone, and so does its form; the others do not ask.
        assert_eq!(SUN_ON_NVIDIA.0, BLENDS_ON_NVIDIA);
        assert_eq!(FORMS.iter().filter(|f| with(false, f.hash, f.ours).is_none()).map(|f| f.hash).collect::<Vec<_>>(), [BLENDS_ON_NVIDIA]);
        assert_eq!(declared(SUN_ON_NVIDIA.1[0]), declared(FORMS.iter().find(|f| f.hash == BLENDS_ON_NVIDIA).unwrap().ours));
        // Those that trace want a pack for a card that does.
        assert_eq!(FORMS.iter().filter(|f| traces(f.ours)).count(), 4);
    }

    /// Without the switch the sources compile to the title's own programs (and Tequila's), byte for byte, and with it to what we have.
    #[test]
    fn the_sources_are_the_titles_programs_and_ours_with_the_switch() {
        let beside = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../shaders/replace");
        let as_packed = ["-HV", "2021", "-O3", "-Qstrip_reflect", "-Qstrip_debug", "-DDARNER_VIEW_HEAP_SIZE=1000000u", "-I", beside];
        for (hash, text, title) in SOURCES {
            let made = |switches: &[&str]| compiled_with("cs_6_6", &[&as_packed[..], switches].concat(), text);
            let Some(plain) = made(&[]) else { return };
            match title {
                Some(title) => assert_eq!((plain.len(), sum(&plain)), title, "{hash:016x}: not the title's"),
                None => assert!(plain == SUN_ON_NVIDIA.1[0], "{hash:016x}: not Tequila's"),
            }
            let f = FORMS.iter().find(|f| f.hash == hash).unwrap();
            assert!(made(&["-DDARNER_SAME_SURFACE"]).unwrap() == f.ours, "shaders/programs/same-surface/{hash:016x}.dxil: make it again as the module says");
        }
    }

    /// Runs `body` once with the rules of `same_surface.hlsli`; its pictures are functions here. What it says with `say(word, value)`.
    fn said<const N: usize>(pictures: &str, body: &str) -> Option<[f32; N]> {
        let rules = RULES.replace("Texture2D<float4>", "Depths").replace("Texture2D<uint4>", "Lights");
        let source = format!(
            "RWByteAddressBuffer all : register(u0, space2);
            void say(uint at, float value) {{ all.Store(at * 4, asuint(value)); }}
            struct Depths {{ uint none; float4 Load(int3 at); }};
            struct Lights {{ uint none; uint4 Load(int3 at); }};
            {pictures}
            {rules}
            [numthreads(1, 1, 1)] void main() {{ {body} }}"
        );
        let (Some(gpu), Some(code)) = (Gpu::get(), compiled_with("cs_6_6", &["-HV", "2021"], &source)) else { return None };
        let buffer = |bytes: u64| committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let (root, read, out) = (buffer(65536), buffer(256), buffer(4 * N as u64));
        // SAFETY: a list that is being recorded.
        launch(&gpu, &code, [0; 8], &root, [&[&read], &[&out]], |l| unsafe { l.Dispatch(1, 1, 1) });
        let bytes = gpu.read_buffer(&out, 0, 4 * N as u64);
        Some(std::array::from_fn(|n| f32::from_le_bytes(bytes[4 * n..4 * n + 4].try_into().unwrap())))
    }

    const NO_PICTURES: &str = "float4 Depths::Load(int3 at) { return 0; } uint4 Lights::Load(int3 at) { return 0; }";

    /// What the white patch was: leaves two metres before a wall 60 metres away gave it their light.
    #[test]
    fn a_walls_earlier_point_lies_on_the_wall_and_a_leafs_near_it() {
        // (An octahedron's middle is the direction +z: 2047.5 of 4095, twice.)
        let body = "Surface wall = surface_at(float4(0, 0x00, 0x08, 0x80) / 255.0f, 60.0f, false);
            Surface leaf = wall; leaf.leaf = true;
            say(0, wall.normal.z); say(1, wall.away);
            say(2, lies_on(wall, float3(4, 1, 0.1f)));      // along it, seen at a slant
            say(3, lies_on(wall, float3(0, 0, -2)));        // a leaf before it
            say(4, lies_on(leaf, float3(1, 1, -2)));        // the same leaves, moved
            say(5, lies_on(leaf, float3(0, 0, 6)));         // the wall behind them
            say(6, surface_at(0, -60.0f, false).away);";
        let Some([z, away, along, before, near, behind, other]) = said::<7>(NO_PICTURES, body) else { return };
        assert!(z > 0.999 && (away, other) == (60.0, 60.0), "{z} {away} {other}");
        assert_eq!((along, before, near, behind), (1.0, 0.0, 1.0, 0.0));
    }

    /// Between leaves a pixel of the wall finds no texel of its own among the nearest: the title takes a leaf's light there.
    #[test]
    fn a_wall_between_leaves_takes_the_light_of_the_wall_beside_them() {
        // Leaves (40 metres, white) in the columns below 11, then the wall (60 metres, dark), whose column 11 is no frame's mean but a neighbour's ray.
        let pictures = "float4 Depths::Load(int3 at) { return at.x < 11 ? 40.0f : 60.0f; }
            uint4 Lights::Load(int3 at) { return at.x < 11 ? 0x4ffu : at.x == 11 ? 0x0ffu : 0x400u; }";
        let body = "Depths d = (Depths)0; Lights l = (Lights)0;
            say(0, light_beside(d, l, uint2(20, 20), 60.0f, 1.0f));     // two texels away from the wall's settled ones
            say(1, light_beside(d, l, uint2(20, 20), 40.0f, 0.0f));     // a leaf
            say(2, light_beside(d, l, uint2(20, 20), 100.0f, 0.5f));    // nothing at its distance
            say(3, settled(0x0ffu)); say(4, settled(0x1ffu));";
        let Some([wall, leaf, neither, young, old]) = said::<5>(pictures, body) else { return };
        assert!(wall < 0.02, "the wall is as bright as {wall}");
        assert_eq!((leaf, neither, young, old), (1.0, 0.5, 1.0 / 64.0, 1.0));
    }

    /// `HUSTLER_TEST_PACK`: the pack has a program for each that binds what ours does, and it is the one the sources were made from.
    #[test]
    #[ignore = "needs the pack of the game's programs"]
    fn every_one_has_its_place_in_the_real_pack() {
        use super::super::super::pack::{Pack, tests::real};
        let pack = Pack::open(&real()).unwrap();
        for f in &FORMS {
            let own = pack.program(f.hash, Stage::Compute).unwrap();
            assert!(with(true, f.hash, &own.code).is_some(), "{:016x}", f.hash);
            if let Some((_, _, Some(title))) = SOURCES.iter().find(|s| s.0 == f.hash) {
                assert_eq!((own.code.len(), sum(&own.code)), *title, "{:016x}", f.hash);
            }
            if f.hash != BLENDS_ON_NVIDIA {
                let named = pack.program(name_of(f.hash), Stage::Compute).unwrap();
                assert!(named.code[..] == *f.ours && named.bindings == own.bindings, "{:016x}", f.hash);
            }
        }
    }

    #[test]
    fn the_rules_compile_by_themselves() {
        let Some(_) = compiled("cs_6_6", &format!("{RULES}\n[numthreads(1, 1, 1)] void main() {{}}")) else { return };
    }
}
