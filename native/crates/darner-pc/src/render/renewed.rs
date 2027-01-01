//! Programs of ours that were put right after packs with them were made.
//!
//! A pack is made once on the player's PC, which takes minutes, and has our own programs (`shaders/replace`) as they were then. A newer one of these
//! runs in the place of the pack's without a new pack: it binds what the pack's own binds ([`declared`]), so the pack's binding data holds for it.
//! Where the pack's code declares anything else, the pack's runs. A pack made later has them itself.
//!
//! What was put right:
//! * the sorting of tiles for projected decals, translated: with waves of 32 a tile of two objects, one in its upper and one in its lower half,
//!   was taken for one, and whole squares of 8 by 8 pixels lost their stains. Ours; its source is beside it in `shaders/programs`;
//!
//! and these, from `shaders/replace` (all from VODKA 0.9.0 and 0.9.1, GPL-3.0-or-later; `NOTICE.md` names who found what):
//! * the shadows of local lights, five programs: a tile's entry in the atlas and its flags reached half of the tile's pixels by luck; and
//!   (ours, not VODKA's) they count the rays a light asks for through the typed view the title made of that list, where they did so raw;
//! * their two filters: the sum of nine values, where their mean was meant, does not fit the atlas's byte;
//! * the masks of materials: the surface's specular colour by the game's own curve.
//!
//! And one that a single kind of PC runs ([`ROUNDS_ON_RADV`]): the program that works out animation graphs in rounds. On AMD cards under
//! vkd3d-proton RADV can read old values between two rounds, which deforms faces; ours keeps the first 4096 words in group memory. Nobody
//! has shown the fault to have this cause on another PC, and the pack's stays there; `DARNER_FACE_GRAPHS=1` takes ours on any card, to find out, `0` the
//! pack's. Its source is beside it in `shaders/programs`.
//!
//! And one that puts nothing right but takes a third of the time ([`SUN_ON_NVIDIA`]): the sun's shadow where casters let light through in a colour, from
//! Tequila 0.7.2 (GPL-3.0-or-later). On NVIDIA's cards alone: packs for others bind otherwise. Its source is beside it too.
//! And one the player can turn on (`steady_light`, off by default, at the next start, on NVIDIA's cards under Windows alone; [`ask`]):
//! * the temporal resolve of the indirect light, with the steady and hold rules that keep it from flickering in the dark while the view rests
//!   (`shaders/replace/gi_steady.hlsli`, after Beer; GPL-3.0-or-later). Off, the pack's own program runs.
//!
//! And six (`shade_behind_leaves`, off by default, at once; [`same_surface`]): the sun's far shadows, where a wall in the shade shone white between the
//! leaves before it. They stand beside the pack's own, not in their place.
//!
//! For tests the same program evens out new light in its first frame alone, as in v2026.12.27.01 (`DARNER_LIGHT_EARLY=0`, [`FIRST`]).
//!
//! And two that are tried for speed (`DARNER_OWN_GATHER=1`, off otherwise, on NVIDIA's cards under Windows alone; [`GATHER`]): the gathering of the
//! indirect light, of which packs for these cards have the translation.
//!
//! They are made with `dxc -T cs_6_6 -E main -HV 2021 -O3 -Qstrip_reflect -Qstrip_debug -DDARNER_VIEW_HEAP_SIZE=1000000u -I shaders/replace`
//! from `shaders/replace/<hash>.compute.hlsl`, those with `.tabled` with `-DDARNER_PACK_TABLES` too, as `crates/darner-pack/build.rs` makes them.
//! The resolve's two have `-DDARNER_STEADY` as well, and those of `.first` `-DDARNER_LIGHT_EARLY=1` in its place.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::OnceLock;

use super::desc::Stage;
use super::driver_profile::NVIDIA;
use super::mfg::{Arch, classify_adapter_description};

const AMD: u32 = 0x1002;

/// The temporal resolve of the indirect light.
const RESOLVE: u64 = 0x34fb_51b8_a031_2e82;

/// Whether the player wants [`RESOLVE`] to be ours with the steady rules, as the settings said at the start.
static STEADY: OnceLock<bool> = OnceLock::new();

/// The player's `steady_light`. The first word counts: the pipelines are made with it.
pub(crate) fn ask(steady: bool) {
    let _ = STEADY.set(steady);
}

/// Compute programs by hash, each in the forms a pack may have it in.
static RENEWED: [(u64, &[&[u8]]); 10] = [
    (0x002e_93a6_cc2a_a355, &[include_bytes!("../../shaders/programs/002e93a6cc2aa355.dxil")]),
    (0x07c9_3bfb_77fe_cebb, &[include_bytes!("../../shaders/programs/07c93bfb77fecebb.dxil")]),
    (0x0e64_f14f_ae06_0d04, &[include_bytes!("../../shaders/programs/0e64f14fae060d04.dxil")]),
    (0x0e90_505e_ff27_4aa4, &[include_bytes!("../../shaders/programs/0e90505eff274aa4.dxil")]),
    (RESOLVE, &[include_bytes!("../../shaders/programs/34fb51b8a0312e82.tabled.dxil"), include_bytes!("../../shaders/programs/34fb51b8a0312e82.dxil")]),
    (0x96cc_b14e_f981_fd85, &[include_bytes!("../../shaders/programs/96ccb14ef981fd85.dxil")]),
    (0xdbdb_f362_9872_7135, &[include_bytes!("../../shaders/programs/dbdbf36298727135.dxil")]),
    (0xb1eb_5db3_61c1_0621, &[include_bytes!("../../shaders/programs/b1eb5db361c10621.tabled.dxil"), include_bytes!("../../shaders/programs/b1eb5db361c10621.dxil")]),
    (0xc078_2359_1d4c_66c0, &[include_bytes!("../../shaders/programs/c07823591d4c66c0.tabled.dxil"), include_bytes!("../../shaders/programs/c07823591d4c66c0.dxil")]),
    (0xf0c9_1b4d_2578_f5bf, &[include_bytes!("../../shaders/programs/f0c91b4d2578f5bf.tabled.dxil"), include_bytes!("../../shaders/programs/f0c91b4d2578f5bf.dxil")]),
];

/// [`RESOLVE`] without the evening out of a light's second to sixth frame: whether that is what somebody sees flicker beside a moving car.
static FIRST: [&[u8]; 2] =
    [include_bytes!("../../shaders/programs/34fb51b8a0312e82.first.tabled.dxil"), include_bytes!("../../shaders/programs/34fb51b8a0312e82.first.dxil")];

fn first_alone() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let asked = std::env::var("DARNER_LIGHT_EARLY").is_ok_and(|v| v.trim() == "0");
        if asked {
            tracing::info!("PC renderer: new indirect light is evened out in its first frame alone (DARNER_LIGHT_EARLY=0)");
        }
        asked
    })
}

/// The gathering of the indirect light, for solid ground and for what light goes through: written by hand, with the views at the registers the
/// translation has them at. Shorter by 40 %; whether that is time on the card nobody has measured.
static GATHER: [(u64, &[&[u8]]); 2] = [
    (0x2dc3_64df_5d32_78b8, &[include_bytes!("../../shaders/programs/2dc364df5d3278b8.tabled.dxil")]),
    (0x940c_2635_dc13_12f4, &[include_bytes!("../../shaders/programs/940c2635dc1312f4.tabled.dxil")]),
];

fn own_gather() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let asked = std::env::var("DARNER_OWN_GATHER").is_ok_and(|v| v.trim() == "1") && HOLDS.load(Relaxed);
        if asked {
            tracing::info!("PC renderer: the indirect light is gathered by our own programs where they fit the pack's (DARNER_OWN_GATHER=1)");
        }
        asked
    })
}

/// All it binds has to be bound for the pack's too; the pack's may bind more. (It does in the second: a list of which the materials 21, 22 and 29 ask, which
/// ours takes for never there. Radeons have run ours all along.)
fn gather(hash: u64, code: &[u8]) -> Option<&'static [u8]> {
    let there = declared(code)?;
    GATHER.iter().find(|r| r.0 == hash)?.1.iter().copied().find(|new| declared(new).is_some_and(|own| own.iter().all(|one| there.contains(one))))
}

/// For AMD cards under Wine alone, unless somebody asks ([`graphs`]). (Of the size of a wave it asks nothing: it goes by the group's own numbers, and has no operation on waves.)
static ROUNDS_ON_RADV: (u64, &[&[u8]]) = (0x0aa7_9340_9479_4dbf, &[include_bytes!("../../shaders/programs/0aa7934094794dbf.dxil")]);

/// For NVIDIA's cards on Windows alone, and not where the driver makes it wrong ([`sun_holds`]).
static SUN_ON_NVIDIA: (u64, &[&[u8]]) = (0xab54_55fc_6abb_804f, &[include_bytes!("../../shaders/programs/ab5455fc6abb804f.dxil")]);

/// The renderer's card is AMD's, and this is Wine; or somebody asked ([`graphs`]).
static RADV: AtomicBool = AtomicBool::new(false);
/// The renderer's card and its driver are such that [`SUN_ON_NVIDIA`] runs.
static SUN: AtomicBool = AtomicBool::new(false);
/// The renderer's card is NVIDIA's and this is Windows: nobody has run the steady rules' program anywhere else.
static HOLDS: AtomicBool = AtomicBool::new(false);

/// Says what the renderer draws with: the maker of its card, its name, its driver's version as Windows counts it, and whether this is Wine. Before the
/// first program is asked for.
pub(super) fn drawn_with(vendor: u32, name: &str, driver: u64, wine: bool) {
    let said = std::env::var("DARNER_FACE_GRAPHS").ok();
    let ours = graphs(said.as_deref(), is_radv(vendor, wine));
    RADV.store(ours, Relaxed);
    HOLDS.store(vendor == NVIDIA && !wine, Relaxed);
    SUN.store(sun_holds(vendor, name, driver, wine), Relaxed);
    if ours != is_radv(vendor, wine) {
        tracing::info!("PC renderer: the animation graphs' program is {} (DARNER_FACE_GRAPHS)", if ours { "our own" } else { "the pack's" });
    } else if ours {
        tracing::info!("PC renderer: an AMD card under Wine: the animation graphs' program is our own");
    }
}

/// Whether [`ROUNDS_ON_RADV`] runs: where it is known to be needed, or as `DARNER_FACE_GRAPHS` says.
fn graphs(said: Option<&str>, needed: bool) -> bool {
    match said.map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => needed,
    }
}

fn is_radv(vendor: u32, wine: bool) -> bool {
    vendor == AMD && wine
}

/// NVIDIA's compiler of the drivers 616 to 620 makes this program wrong for Blackwell cards (after Tequila, which leaves it out there; not seen here).
/// Under Wine another compiler makes it, and nobody has looked.
fn sun_holds(vendor: u32, name: &str, driver: u64, wine: bool) -> bool {
    // (32.0.16.2147 is NVIDIA's 621.47.)
    let (build, revision) = (driver >> 16 & 0xffff, driver & 0xffff);
    let wrong = driver == 0 || (61600..62100).contains(&(build % 10 * 10_000 + revision));
    vendor == NVIDIA && !wine && !(wrong && classify_adapter_description(name) == Arch::Blackwell)
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// A part of a program's container.
fn part<'a>(code: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let parts = word(code, 28)?.min(64) as usize;
    let part = (0..parts).filter_map(|i| word(code, 32 + 4 * i)).map(|at| at as usize).find(|&at| code.get(at..at + 4) == Some(name))?;
    code.get(part + 8..part + 8 + word(code, part + 4)? as usize)
}

/// Whether a program wants a card that traces rays out of it (`D3D_SHADER_REQUIRES_RAYTRACING_TIER_1_1`). A pack for a card without has none.
fn traces(code: &[u8]) -> bool {
    part(code, b"SFI0").and_then(|wants| word(wants, 0)).is_some_and(|wants| wants & 0x10_0000 != 0)
}

/// Kind, space, first and last register of everything a program declares to bind (the `PSV0` part of its container), in order.
fn declared(code: &[u8]) -> Option<Vec<[u32; 4]>> {
    let data = part(code, b"PSV0")?;
    let list = 4 + word(data, 0)? as usize;
    let count = word(data, list)? as usize;
    if count == 0 {
        return Some(Vec::new());
    }
    let size = word(data, list + 4)? as usize;
    let mut all = (0..count)
        .map(|n| {
            let at = list + 8 + n * size;
            Some([word(data, at)?, word(data, at + 4)?, word(data, at + 8)?, word(data, at + 12)?])
        })
        .collect::<Option<Vec<_>>>()?;
    all.sort_unstable();
    Some(all)
}

/// The newer code for program `hash`, of which a pack has `code`.
pub(super) fn of(hash: u64, stage: Stage, code: &[u8]) -> Option<&'static [u8]> {
    let steady = STEADY.get() == Some(&true) && HOLDS.load(Relaxed);
    // (The steady rules have their own way with new light.)
    if hash == RESOLVE && stage == Stage::Compute && !steady && first_alone() {
        return first(code);
    }
    if stage == Stage::Compute && GATHER.iter().any(|r| r.0 == hash) {
        return if own_gather() { gather(hash, code) } else { None };
    }
    with(hash, stage, code, steady)
}

fn first(code: &[u8]) -> Option<&'static [u8]> {
    let there = declared(code)?;
    FIRST.into_iter().find(|new| declared(new).as_ref() == Some(&there))
}

/// [`of`] with the steady rules or without.
fn with(hash: u64, stage: Stage, code: &[u8], steady: bool) -> Option<&'static [u8]> {
    if hash == RESOLVE && !steady {
        return None;
    }
    on([RADV.load(Relaxed), SUN.load(Relaxed)], hash, stage, code)
}

/// `apart`: whether [`ROUNDS_ON_RADV`] and [`SUN_ON_NVIDIA`] run.
fn on(apart: [bool; 2], hash: u64, stage: Stage, code: &[u8]) -> Option<&'static [u8]> {
    if stage != Stage::Compute {
        return None;
    }
    let apart = [&ROUNDS_ON_RADV, &SUN_ON_NVIDIA].into_iter().zip(apart).filter_map(|(one, runs)| runs.then_some(one));
    let forms = RENEWED.iter().chain(apart).find(|r| r.0 == hash)?.1;
    let there = declared(code)?;
    forms.iter().copied().find(|new| declared(new).as_ref() == Some(&there) && (traces(code) || !traces(new)))
}

#[cfg(test)]
mod leaves;
#[cfg(test)]
mod nearby;
#[cfg(test)]
mod rounds;
pub(crate) mod same_surface;
#[cfg(test)]
mod skin;
#[cfg(test)]
mod steady;
#[cfg(test)]
mod sun;
#[cfg(test)]
mod tiles;
#[cfg(test)]
mod ways;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_program_takes_the_place_of_one_that_binds_the_same() {
        for (hash, forms) in RENEWED {
            for (n, form) in forms.iter().enumerate() {
                assert!(form.starts_with(b"DXBC") && u32::from_le_bytes(form[24..28].try_into().unwrap()) as usize == form.len(), "{hash:016x}");
                assert!(!declared(form).unwrap().is_empty());
                // Each form for its own kind of pack, whatever else is in the code there.
                assert_eq!(with(hash, Stage::Compute, form, true).unwrap().as_ptr(), forms[n].as_ptr(), "{hash:016x}");
            }
            assert!(of(hash, Stage::Pixel, forms[0]).is_none());
        }
    }

    #[test]
    fn the_test_of_new_light_binds_what_the_resolve_does() {
        let forms = RENEWED.iter().find(|r| r.0 == RESOLVE).unwrap().1;
        for (form, own) in forms.iter().zip(FIRST) {
            assert_eq!(first(form).unwrap().as_ptr(), own.as_ptr());
        }
        assert!(first(RENEWED[0].1[0]).is_none());
        assert!(of(RESOLVE, Stage::Compute, forms[0]).is_none(), "nobody asked");
    }

    /// The shadows of local lights trace. In a pack for a card without rays that program does not, and stays, though it may bind the same.
    #[test]
    fn a_program_that_traces_takes_no_place_of_one_that_does_not() {
        let tracing: Vec<_> = RENEWED.iter().filter(|(_, forms)| traces(forms[0])).collect();
        assert_eq!(tracing.len(), 5);
        for (hash, forms) in tracing {
            let mut without = forms[0].to_vec();
            let wants = part(&without, b"SFI0").unwrap().as_ptr() as usize - without.as_ptr() as usize;
            without[wants + 2] &= !0x10;
            assert!(!traces(&without) && declared(&without) == declared(forms[0]));
            assert!(of(*hash, Stage::Compute, &without).is_none() && of(*hash, Stage::Compute, forms[0]).is_some(), "{hash:016x}");
        }
    }

    #[test]
    fn the_graphs_program_is_ours_on_an_amd_card_under_wine_alone() {
        let (hash, forms) = ROUNDS_ON_RADV;
        for (vendor, wine, ours) in [(AMD, true, true), (AMD, false, false), (0x10de, true, false), (0x10de, false, false), (0x8086, true, false), (0, true, false)] {
            assert_eq!(is_radv(vendor, wine), ours, "{vendor:#x} {wine}");
            let new = on([is_radv(vendor, wine), false], hash, Stage::Compute, forms[0]);
            assert_eq!(new.map(<[u8]>::as_ptr), ours.then_some(forms[0].as_ptr()), "{vendor:#x} {wine}");
            // The others do not ask for the card.
            assert!(RENEWED.iter().all(|(hash, forms)| on([is_radv(vendor, wine), false], *hash, Stage::Compute, forms[0]).is_some()));
        }
        // Nobody has said which card it is (and none of these tests does): the pack's.
        assert!(of(hash, Stage::Compute, forms[0]).is_none());
        // Not where the pack's binds anything else, and not in another stage.
        assert!(on([true; 2], hash, Stage::Compute, RENEWED[0].1[0]).is_none() && on([true; 2], hash, Stage::Pixel, forms[0]).is_none());
    }

    #[test]
    fn the_graphs_program_is_ours_or_the_packs_where_somebody_says_so() {
        for needed in [false, true] {
            assert_eq!([None, Some(""), Some("yes"), Some(" 1 "), Some("0")].map(|said| graphs(said, needed)), [needed, needed, needed, true, false]);
        }
    }

    /// What the converter's own binds in a pack for any card: the words, the constants of its table at a register, the tables' lists.
    #[test]
    fn the_graphs_program_binds_what_the_packs_does() {
        assert_eq!(declared(ROUNDS_ON_RADV.1[0]).unwrap(), [[2, 0, 0, 0], [2, 1, 128, 128], [4, 1, 252, 252]]);
    }

    /// On NVIDIA's Blackwell cards the drivers 616 to 620 are said to make it wrong: there, and wherever nobody has seen it, the pack's runs.
    #[test]
    fn the_suns_program_is_ours_on_nvidias_cards_with_a_driver_that_makes_it_right() {
        let of = |n: u64| 32 << 48 | (10 + n / 10_000) << 16 | n % 10_000;
        for (vendor, name, driver, wine, ours) in [
            (NVIDIA, "NVIDIA GeForce RTX 3060 Ti", of(62147), false, true),
            (NVIDIA, "NVIDIA GeForce RTX 3060 Ti", of(61742), false, true),
            (NVIDIA, "NVIDIA GeForce RTX 4070 Ti", of(61742), false, true),
            (NVIDIA, "NVIDIA RTX 5000 Ada Generation", of(61742), false, true),
            (NVIDIA, "NVIDIA GeForce RTX 5070", of(61599), false, true),
            (NVIDIA, "NVIDIA GeForce RTX 5070", of(61600), false, false),
            (NVIDIA, "NVIDIA GeForce RTX 5090 Laptop GPU", of(61742), false, false),
            (NVIDIA, "NVIDIA RTX PRO 6000 Blackwell Workstation Edition", of(62099), false, false),
            (NVIDIA, "NVIDIA GeForce RTX 5070", of(62100), false, true),
            // (A driver that does not say which it is.)
            (NVIDIA, "NVIDIA GeForce RTX 5070", 0, false, false),
            (NVIDIA, "NVIDIA GeForce RTX 3060 Ti", of(62147), true, false),
            (AMD, "AMD Radeon RX 9070 XT", of(62147), false, false),
            (0x8086, "Intel(R) Arc(TM) B580 Graphics", of(62147), false, false),
        ] {
            assert_eq!(sun_holds(vendor, name, driver, wine), ours, "{name} {driver:#x} {wine}");
        }
        let (hash, forms) = SUN_ON_NVIDIA;
        assert_eq!(on([false, true], hash, Stage::Compute, forms[0]).map(<[u8]>::as_ptr), Some(forms[0].as_ptr()));
        assert!(on([true, false], hash, Stage::Compute, forms[0]).is_none());
        // Nobody has said which card it is (and none of these tests does): the pack's.
        assert!(super::of(hash, Stage::Compute, forms[0]).is_none());
    }

    #[test]
    fn the_gathering_is_the_packs_unless_ours_is_asked_for() {
        for (hash, forms) in GATHER {
            assert_eq!(gather(hash, forms[0]).unwrap().as_ptr(), forms[0].as_ptr(), "{hash:016x}");
            assert!(gather(hash, RENEWED[0].1[0]).is_none() && gather(hash ^ 1, forms[0]).is_none());
            // Nobody has asked for them.
            assert!(of(hash, Stage::Compute, forms[0]).is_none());
        }
    }

    #[test]
    fn one_that_binds_anything_else_stays() {
        let (hash, forms) = RENEWED[0];
        let mut other = forms[0].to_vec();
        let part = other.windows(4).position(|w| w == b"PSV0").unwrap() + 8;
        let list = part + 4 + u32::from_le_bytes(other[part..part + 4].try_into().unwrap()) as usize;
        other[list + 8 + 8] ^= 1;
        assert!(of(hash, Stage::Compute, &other).is_none());
        assert!(of(hash, Stage::Compute, b"no container").is_none());
        assert!(of(hash ^ 1, Stage::Compute, forms[0]).is_none());
        for n in 0..forms[0].len().min(4096) {
            let _ = declared(&forms[0][..n]);
        }
    }

    #[test]
    fn steady_light_off_leaves_the_packs_resolve_and_on_takes_ours() {
        let forms = RENEWED.iter().find(|r| r.0 == RESOLVE).unwrap().1;
        for form in forms {
            assert!(with(RESOLVE, Stage::Compute, form, false).is_none());
            assert_eq!(with(RESOLVE, Stage::Compute, form, true).unwrap().as_ptr(), form.as_ptr());
        }
        // Nobody has asked for them, and nobody has said which card it is (none of these tests does): the pack's.
        assert!(of(RESOLVE, Stage::Compute, forms[0]).is_none());
        // The two forms bind differently: each pack gets the one made for it.
        assert_ne!(declared(forms[0]), declared(forms[1]));
        // Root constants b128 to b131 and textures in space 2 (the form for NVIDIA's cards), and the lists alone.
        let has = |form: &[u8], kind: u32, space: u32, register: u32| declared(form).unwrap().iter().any(|r| r[..3] == [kind, space, register]);
        assert!(has(forms[0], 2, 1, 131) && has(forms[0], 3, 2, 19) && has(forms[0], 6, 2, 7) && !has(forms[0], 4, 1, 253));
        assert!(has(forms[1], 4, 1, 253) && !has(forms[1], 2, 1, 128));
        // The others do not ask.
        let (hash, others) = RENEWED[0];
        assert!(with(hash, Stage::Compute, others[0], false).is_some());
    }

    /// The pack of this PC has every one of them in a form there is a newer one for.
    #[test]
    #[ignore = "needs the pack of the game's programs"]
    fn every_one_has_its_place_in_the_real_pack() {
        let pack = super::super::pack::Pack::open(&super::super::pack::tests::real()).unwrap();
        for (hash, forms) in RENEWED {
            let program = pack.program(hash, Stage::Compute).unwrap();
            // (The steady rules are in no pack: there only what it binds is the same.)
            let same = |f: &[u8]| if hash == RESOLVE { declared(f) == declared(&program.code) } else { *f == program.code[..] };
            assert!(forms.iter().any(|f| same(f)), "{hash:016x}");
        }
        // (Made for NVIDIA's cards alone, as this PC's pack.)
        for (hash, forms) in GATHER {
            let code = &pack.program(hash, Stage::Compute).unwrap().code;
            assert_eq!(gather(hash, code).map(<[u8]>::as_ptr), Some(forms[0].as_ptr()), "{hash:016x}");
            // What the pack's binds and ours does not: nothing, and the list of the three materials.
            let own = declared(forms[0]).unwrap();
            let more: Vec<_> = declared(code).unwrap().into_iter().filter(|one| !own.contains(one)).collect();
            assert_eq!(more, if hash == GATHER[0].0 { vec![] } else { vec![[3, 2, 8, 8]] }, "{hash:016x}");
        }
    }
}
