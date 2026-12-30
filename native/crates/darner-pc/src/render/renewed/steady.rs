//! The steady indirect light (`shaders/replace/gi_steady.hlsli` in 34fb51b8a0312e82) on the card, in the form that ships for NVIDIA's cards, beside the
//! same program without its rules.
use super::super::testgpu::Gpu;
use super::nearby::*;

const STEADY: &[u8] = include_bytes!("../../../shaders/programs/34fb51b8a0312e82.tabled.dxil");
/// What a history's number says of it: that it is whole, and that three frames in a row were brighter.
const WHOLE: u32 = 7;
const BRIGHTER: u32 = 10;

/// What a point shows with the rules and without them (if that program can be compiled here), and the number its history gets with them.
fn both(gpu: &Gpu, s: &Scene, at: [u32; 2]) -> (f32, Option<f32>, u32) {
    let (with, frames) = s.says(&s.run(gpu, STEADY, 1).0, at);
    let without = ours().map(|plain| s.says(&s.run(gpu, &plain, 1).0, at).0);
    println!("with {with} ({frames}), without {without:?}");
    (with, without, frames)
}

/// A probe whose light is unsteady: the title shows this frame's light, 1.4 where it was 1. At rest a whole history hardly moves.
#[test]
fn a_whole_history_at_rest_hardly_moves() {
    let Some(gpu) = Gpu::get() else { return };
    let s = Scene::of(SIZE, |_, _| Now { light: 1.4, steady: 0, ..NOW }, |_, _| Before { frames: WHOLE, ..BEFORE });
    let (with, without, frames) = both(&gpu, &s, [20, 10]);
    assert!((with - 1.0).abs() < 0.01 && frames == WHOLE, "{with} of {frames}");
    assert!(without.is_none_or(|v| v > 1.35), "{without:?}");
}

/// A light all around that is brighter for the fourth frame is a real one: the history is brought to it.
#[test]
fn a_change_that_all_share_is_followed() {
    let Some(gpu) = Gpu::get() else { return };
    let size = [128, 128];
    let s = Scene::of(size, |_, _| Now { steady: 0, ..NOW }, |_, _| Before { frames: BRIGHTER, ..BEFORE });
    let (with, _, frames) = both(&gpu, &s, [64, 64]);
    assert!(with > 8.0 && frames == WHOLE, "{with} of {frames}");
}

/// The same in one patch alone is chance: the history stays.
#[test]
fn a_patch_that_is_brighter_alone_is_not_followed() {
    let Some(gpu) = Gpu::get() else { return };
    let size = [128, 128];
    let patch = |x: u32, y: u32| x.abs_diff(64) <= 6 && y.abs_diff(64) <= 6;
    let now = |x, y| Now { light: if patch(x, y) { 9.0 } else { 1.0 }, steady: 0, ..NOW };
    let s = Scene::of(size, now, |_, _| Before { frames: BRIGHTER, ..BEFORE });
    let (with, without, _) = both(&gpu, &s, [64, 64]);
    assert!(with < 1.2, "{with}");
    assert!(without.is_none_or(|v| v > 8.0), "{without:?}");
}

/// Leaves that sway keep their light, and take it from nearby where their own is gone, with the rules as without them (`nearby.rs`). What is not leaves
/// does not take it from nearby.
#[test]
fn swaying_leaves_keep_their_light_here_too() {
    let Some(gpu) = Gpu::get() else { return };
    for (turned, kind) in [(false, LEAVES), (true, LEAVES), (true, OTHER)] {
        let mut s = Scene::of(SIZE, |_, _| Now { kind, steady: 0, ..NOW }, |_, _| Before { kind, turned, frames: WHOLE, ..BEFORE });
        (0..(SIZE[0] * SIZE[1]) as usize).for_each(|i| s.put(MOTION, i, &[(4.0 / SIZE[0] as f32).to_bits(), 0]));
        let (with, without, frames) = both(&gpu, &s, [30, 16]);
        if kind == LEAVES {
            assert!(with < 2.0 && without.is_none_or(|v| (with - v).abs() < 0.02), "turned {turned}: {with} and {without:?}");
            // (From nearby it is not whole: that number would say more of it than is known.)
            assert_eq!(frames, if turned { WHOLE - 1 } else { WHOLE }, "turned {turned}");
        } else {
            assert!(with > 8.0, "{with}");
        }
    }
}

/// What drives past takes its shade along: the ground beside it keeps few frames, so the light the shade left there goes in as many. Not for
/// what moves far behind or in front, for leaves that sway, or for ground nobody is near.
#[test]
fn ground_beside_what_moves_forgets_its_shade() {
    let Some(gpu) = Gpu::get() else { return };
    let size = [320, 192];
    let car = |x: u32, y: u32| (150..190).contains(&x) && (80..110).contains(&y);
    // (The shade is less than the rules take for a change: without the car they keep it for many frames.)
    let scene = |away: f32, kind: u32, moves: bool| {
        let now = move |x, y| Now { light: 1.0, steady: 0, away: if car(x, y) { away } else { 10.0 }, kind: if car(x, y) { kind } else { OTHER }, ..NOW };
        let was = move |x, y| Before { light: 0.7, frames: WHOLE, away: if car(x, y) { away } else { 10.0 }, kind: if car(x, y) { kind } else { OTHER }, ..BEFORE };
        let mut s = Scene::of(size, now, was);
        if moves {
            (0..(size[0] * size[1])).filter(|i| car(i % size[0], i / size[0])).for_each(|i| s.put(MOTION, i as usize, &[(8.0 / size[0] as f32).to_bits(), 0]));
        }
        s.run(&gpu, STEADY, 1).0
    };
    let says = |said: &[Vec<u32>], at| Scene::of(size, |_, _| NOW, |_, _| BEFORE).says(said, at);
    let beside = [[130, 95], [205, 95], [170, 70], [170, 120]];
    let driven = scene(10.0, OTHER, true);
    for at in beside {
        let (light, frames) = says(&driven, at);
        assert!(frames <= 3 && light > 0.79, "{at:?}: {light} of {frames}");
    }
    let (light, frames) = says(&driven, [8, 8]);
    assert!(frames == WHOLE && light < 0.72, "nobody is near there: {light} of {frames}");
    for (what, said) in [("it stands", scene(10.0, OTHER, false)), ("far behind", scene(40.0, OTHER, true)), ("in front", scene(3.0, OTHER, true)), ("leaves", scene(10.0, LEAVES, true))] {
        for at in beside {
            let (light, frames) = says(&said, at);
            assert!(frames == WHOLE && light < 0.72, "{what}, {at:?}: {light} of {frames}");
        }
    }
}

/// What the rules cost on this PC's card: made-up pictures of noise, at rest.
#[test]
#[ignore = "a measurement"]
fn what_it_costs() {
    let (Some(gpu), Some(plain)) = (Gpu::get(), ours()) else { return };
    for size in [[1704, 960], [2560, 1440]] {
        let noise = |x: u32, y: u32| ((x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca6b)).wrapping_mul(0xc2b2_ae35) >> 16) as f32 / 32768.0;
        let s = Scene::of(size, |x, y| Now { light: noise(x, y), mirrors: true, ..NOW }, |_, _| Before { frames: WHOLE, ..BEFORE });
        s.run(&gpu, &plain, 400);
        let took = |code: &[u8]| s.run(&gpu, code, 400).1;
        println!("{size:?}: {:.3} ms without, {:.3} ms with; again {:.3} and {:.3}", took(&plain), took(STEADY), took(&plain), took(STEADY));
    }
}
