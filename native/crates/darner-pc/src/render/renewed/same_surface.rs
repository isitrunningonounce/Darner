//! The sun's far shadows without the light of the leaves before them (`shade_behind_leaves`, off by default).
//!
//! Where the sun's maps end its shadows are traced for one pixel of each quad and filled in from earlier frames. The title takes an earlier point's light
//! without a look at how far it lies along the sun's direction: a wall in the shade shines white between the leaves some metres before it. In these six
//! programs an earlier point has to lie on the surface that is seen, and the two that blend the light into the picture look further for a texel of their
//! own surface (`shaders/replace/same_surface.hlsli`).
//!
//! A dispatch uses its alternate once that pipeline is ready, and the usual pipeline again from the first dispatch after the row is turned off. An
//! alternate stands beside one code alone: what its source is without the switch. Where anything else runs, it goes on by itself.
//!
//! They are the sources of `shaders/replace` compiled with `-DDARNER_SAME_SURFACE` besides what [`super`] names. The source of `ab5455fc6abb804f` lies in
//! `shaders/programs` and is from Tequila (0.7.2, GPL-3.0-or-later), like [`super::SUN_ON_NVIDIA`]; the alternate (our change) runs where that
//! does, and elsewhere the pack's translation keeps its place. Nobody has seen the other five on an AMD card.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

struct Form {
    hash: u64,
    /// BLAKE3 of the code it stands beside, the first 16 bytes.
    usual: &'static str,
    ours: &'static [u8],
}

static FORMS: [Form; 6] = [
    Form { hash: 0x1782_9ac7_1aab_4e8d, usual: "bfa95aa8508de2816b8a43e43e78d368", ours: include_bytes!("../../../shaders/programs/same-surface/17829ac71aab4e8d.dxil") },
    Form { hash: 0x191e_caed_66ee_a3b1, usual: "eeae467e32e66168b5f78db0c1b0269d", ours: include_bytes!("../../../shaders/programs/same-surface/191ecaed66eea3b1.dxil") },
    Form { hash: 0xa1b2_0bc4_7e3c_9597, usual: "891913d94b6e8b056b9356ea2c36a73a", ours: include_bytes!("../../../shaders/programs/same-surface/a1b20bc47e3c9597.dxil") },
    Form { hash: 0xab54_55fc_6abb_804f, usual: "ede2e78c05aec1a3297d747b9680b6ee", ours: include_bytes!("../../../shaders/programs/same-surface/ab5455fc6abb804f.dxil") },
    Form { hash: 0xafee_a48b_bb99_13ad, usual: "5cfb3eb2e978ab3a41b4350faec1dc0d", ours: include_bytes!("../../../shaders/programs/same-surface/afeea48bbb9913ad.dxil") },
    Form { hash: 0xe8c9_6235_8d86_2e3f, usual: "6073de05494a7b4cd90fafb45a8816ce", ours: include_bytes!("../../../shaders/programs/same-surface/e8c962358d862e3f.dxil") },
];

static ON: AtomicBool = AtomicBool::new(false);

/// The player's `shade_behind_leaves`.
pub(crate) fn set(on: bool) {
    if ON.swap(on, Relaxed) != on {
        tracing::info!("PC renderer: Shade behind leaves {}", if on { "requested" } else { "off" });
    }
}

pub(in crate::render) fn on() -> bool {
    ON.load(Relaxed)
}

/// What program `hash` is called in this form. (Its own inverse.)
pub(in crate::render) fn name_of(hash: u64) -> u64 {
    hash ^ 0x7375_7266_6163_6573
}

/// Whether program `hash` is one of the six.
pub(in crate::render) fn has(hash: u64) -> bool {
    FORMS.iter().any(|f| f.hash == hash)
}

/// The form of program `hash` where `usual` is the code that runs.
pub(in crate::render) fn of(hash: u64, usual: &[u8]) -> Option<&'static [u8]> {
    let form = FORMS.iter().find(|f| f.hash == hash)?;
    blake3::hash(usual).to_hex().starts_with(form.usual).then_some(form.ours)
}

/// Every form there is, with the program it stands beside.
#[cfg(test)]
pub(in crate::render) fn all() -> impl Iterator<Item = (u64, &'static [u8])> {
    FORMS.iter().map(|f| (f.hash, f.ours))
}

#[cfg(test)]
mod tests {
    use super::super::super::desc::Stage;
    use super::super::super::pipelines::tests::compiled_with;
    use super::super::super::testgpu::{Gpu, committed};
    use super::super::tiles::launch;
    use super::super::SUN_ON_NVIDIA;
    use super::*;
    use windows::Win32::Graphics::Direct3D12::*;

    const RULES: &str = include_str!("../../../../../../shaders/replace/same_surface.hlsli");

    const SOURCES: [(u64, &str); 6] = [
        (0x1782_9ac7_1aab_4e8d, include_str!("../../../../../../shaders/replace/17829ac71aab4e8d.compute.hlsl")),
        (0x191e_caed_66ee_a3b1, include_str!("../../../../../../shaders/replace/191ecaed66eea3b1.compute.hlsl")),
        (0xa1b2_0bc4_7e3c_9597, include_str!("../../../../../../shaders/replace/a1b20bc47e3c9597.compute.hlsl")),
        (0xab54_55fc_6abb_804f, include_str!("../../../shaders/programs/ab5455fc6abb804f.compute.hlsl")),
        (0xafee_a48b_bb99_13ad, include_str!("../../../../../../shaders/replace/afeea48bbb9913ad.compute.hlsl")),
        (0xe8c9_6235_8d86_2e3f, include_str!("../../../../../../shaders/replace/e8c962358d862e3f.compute.hlsl")),
    ];

    /// Without the switch the sources compile to the programs that run without the row, byte for byte, and with it to what we have.
    #[test]
    fn the_sources_are_the_usual_programs_and_ours_with_the_switch() {
        let beside = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../shaders/replace");
        let as_packed = ["-HV", "2021", "-O3", "-Qstrip_reflect", "-Qstrip_debug", "-DDARNER_VIEW_HEAP_SIZE=1000000u", "-I", beside];
        for ((hash, text), f) in SOURCES.into_iter().zip(&FORMS) {
            let made = |switches: &[&str]| compiled_with("cs_6_6", &[&as_packed[..], switches].concat(), text);
            let Some(plain) = made(&[]) else { return };
            assert!(hash == f.hash && of(hash, &plain) == Some(f.ours), "{hash:016x}: not the usual program ({})", blake3::hash(&plain));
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
        // Leaves (55 metres, white) in the columns below 11, then the wall (60 metres, dark), whose column 11 is no frame's mean but a neighbour's ray.
        let pictures = "float4 Depths::Load(int3 at) { return at.x < 11 ? 55.0f : 60.0f; }
            uint4 Lights::Load(int3 at) { return at.x < 11 ? 0x4ffu : at.x == 11 ? 0x0ffu : 0x400u; }";
        let body = "Depths d = (Depths)0; Lights l = (Lights)0;
            say(0, light_beside(d, l, uint2(20, 20), uint2(32, 32), 60.0f, 1.0f));     // two texels away from the wall's settled ones
            say(1, light_beside(d, l, uint2(20, 20), uint2(32, 32), 55.0f, 0.0f));     // a leaf
            say(2, light_beside(d, l, uint2(20, 20), uint2(32, 32), 100.0f, 0.5f));    // nothing at its distance
            say(3, settled(0x0ffu)); say(4, settled(0x1ffu));";
        let Some([wall, leaf, neither, young, old]) = said::<5>(pictures, body) else { return };
        assert!(wall < 0.02, "the wall is as bright as {wall}");
        assert_eq!((leaf, neither, young, old), (1.0, 0.5, 1.0 / 64.0, 1.0));
    }

    #[test]
    fn the_shadow_search_stays_inside_an_odd_active_picture() {
        let pictures = "float4 Depths::Load(int3 at) { return at.x == 2 && at.y == 3 ? 90.0f : 60.0f; }
            uint4 Lights::Load(int3 at) { return any(at.xy < 0) || any(at.xy >= int2(3, 4)) ? 0x4ffu : 0x400u; }";
        let body = "Depths d = (Depths)0; Lights l = (Lights)0;
            uint2 active = uint2(5, 7);
            say(0, light_beside(d, l, uint2(0, 0), active, 60.0f, 1.0f));
            say(1, light_beside(d, l, uint2(4, 0), active, 60.0f, 1.0f));
            say(2, light_beside(d, l, uint2(0, 6), active, 60.0f, 1.0f));
            say(3, light_beside(d, l, uint2(4, 6), active, 60.0f, 1.0f));
            say(4, light_beside(d, l, uint2(4, 6), active, 90.0f, 1.0f));";
        if let Some(light) = said::<5>(pictures, body) {
            assert_eq!(light, [0.0; 5]);
        }
    }

    /// `HUSTLER_TEST_PACK`, for an NVIDIA card: off, the programs of the pack as it is, and each has our form beside it with the same bindings.
    #[test]
    #[ignore = "needs the pack of the game's programs"]
    fn every_one_has_its_place_in_the_real_pack() {
        use super::super::super::pack::{Pack, tests::real};
        let pack = Pack::open(&real()).unwrap();
        for f in &FORMS {
            let usual = pack.program(f.hash, Stage::Compute).unwrap();
            // (Tequila's runs in the place of the pack's where `SUN` says so, which is not here.)
            let tequilas = SUN_ON_NVIDIA.0 == f.hash;
            assert_eq!(pack.has_same_surface(f.hash), !tequilas, "{:016x}", f.hash);
            if tequilas {
                let there = super::super::on([false, true], f.hash, Stage::Compute, &usual.code).unwrap();
                assert!(of(f.hash, there) == Some(f.ours) && super::super::declared(there) == super::super::declared(f.ours));
            } else {
                let named = pack.program(name_of(f.hash), Stage::Compute).unwrap();
                assert!(named.code[..] == *f.ours && named.bindings == usual.bindings);
                assert_eq!(super::super::declared(&usual.code), super::super::declared(f.ours));
            }
        }
    }
}
