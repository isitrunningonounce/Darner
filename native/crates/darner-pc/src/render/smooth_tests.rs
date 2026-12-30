//! The filters by themselves, on the card, and the camera the one for water goes by.
use std::sync::Arc;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::passes::{Is, turn};
use super::super::testgpu::{Gpu, committed};
use super::super::textures::{Tex, Textures};
use super::water::{Camera, VIEW, Water};
use super::*;

/// One test at a time has what the filters keep.
pub(in crate::render) static ONE: Mutex<()> = Mutex::new(());

const PITCH: u32 = 1024;

fn made(all: &Textures, object: usize, [width, height]: [u32; 2], format: u32) -> Arc<Tex> {
    all.of(object, &[3, 0, 0, 0, width, 0, height, 1 | 1 << 16, format, 1, 0, 0, 5, 0]).unwrap()
}

fn fill(gpu: &Gpu, tex: &Tex, texel: impl Fn(u32, u32) -> u32) {
    let [width, height] = size(tex);
    let mut rows = vec![0u8; (PITCH * height) as usize];
    for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
        let at = (y * PITCH + 4 * x) as usize;
        rows[at..at + 4].copy_from_slice(&texel(x, y).to_le_bytes());
    }
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, rows.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&buffer, 0, &rows);
    gpu.copy_rows(&tex.resource, &buffer, DXGI_FORMAT(tex.format as i32), [width, height], PITCH, true);
}

fn texels(gpu: &Gpu, tex: &Tex) -> Vec<Vec<u32>> {
    let [width, height] = size(tex);
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * height).into(), D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&tex.resource, &buffer, DXGI_FORMAT(tex.format as i32), [width, height], PITCH, false);
    let rows = gpu.read_buffer(&buffer, 0, (PITCH * height).into());
    let word = |x: u32, y: u32| u32::from_le_bytes(rows[(y * PITCH + 4 * x) as usize..][..4].try_into().unwrap());
    (0..height).map(|y| (0..width).map(|x| word(x, y)).collect()).collect()
}

/// Red of the engine's light in 9, 9, 9 and 5 bits, and grey light in them.
pub(in crate::render) fn red(word: u32) -> f32 {
    (word & 511) as f32 * 2f32.powi((word >> 27) as i32 - 24)
}

fn light(v: f32) -> u32 {
    let e = v.log2().floor() as i32 + 1;
    let m = (v / 2f32.powi(e - 9)).round() as u32;
    m | m << 9 | m << 18 | ((e + 15) as u32) << 27
}

#[test]
fn a_pattern_of_four_points_in_fog_is_evened_out_and_edges_stay() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const SIZE: [u32; 2] = [60, 34];
    let [lit, clear, depth] = [(0x100, 42), (0x200, 24), (0x300, 41)].map(|(o, f)| made(&all, o, SIZE, f));
    assert!(fog::fits(&lit, &clear, &depth).is_ok());
    assert!(fog::fits(&lit, &depth, &clear).is_err_and(|why| why.contains("formats")));
    assert!(fog::fits(&lit, &clear, &made(&all, 0x400, [30, 17], 41)).is_err_and(|why| why.contains("[30, 17]")));
    assert_eq!([0x982f_3ccc_d5c0_4294, 0xdb96_7f7b_25eb_a39a, 0xd997_8c76_c746_d809].map(fog::after), [Some(1), Some(0), None]);

    // One point in four along rows and columns is new and four times as bright; behind x = 32 there is something near, which is black.
    let new = |x: u32, y: u32| x % 4 == 1 || y % 4 == 2;
    let near = |x: u32| x >= 32;
    fill(&gpu, &lit, |x, y| if near(x) { light(0.001) } else { light(if new(x, y) { 4.0 } else { 1.0 }) });
    // (How sure the engine is: in the last two bits.)
    fill(&gpu, &clear, |x, y| if near(x) { 0 } else { [800, 400][usize::from(new(x, y))] } | (x % 4) << 30);
    fill(&gpu, &depth, |x, _| if near(x) { 2f32 } else { 50.0 }.to_bits());
    gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, false).unwrap());
    let (after, through) = (texels(&gpu, &lit), texels(&gpu, &clear));
    // The mean of four by four points, of which seven are new.
    let mean = (9.0 + 7.0 * 4.0) / 16.0;
    for (x, y) in (4..SIZE[1] - 4).flat_map(|y| (4..30).map(move |x| (x, y))) {
        let (v, c) = (red(after[y as usize][x as usize]), through[y as usize][x as usize]);
        assert!((v - mean).abs() < 0.02, "{x} {y}: {v}, not {mean}");
        assert!(((c & 1023) as f32 - (9.0 * 800.0 + 7.0 * 400.0) / 16.0).abs() < 2.0, "{x} {y}: {}", c & 1023);
        assert_eq!(c >> 30, x % 4, "{x} {y}");
    }
    // Nothing of it comes over the edge, on either side.
    for row in &after {
        assert!(red(row[31]) > 0.9 && (32..SIZE[0] as usize).all(|x| red(row[x]) < 0.0011), "{} beside {}", red(row[31]), red(row[32]));
    }
    // What is even stays as it is, to the bit.
    fill(&gpu, &lit, |_, _| light(0.75));
    fill(&gpu, &depth, |_, _| 0f32.to_bits());
    gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, false).unwrap());
    assert!(texels(&gpu, &lit).iter().flatten().all(|w| *w == light(0.75)));
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// One point of each block of 8 by 4 that the engine traces comes out wrong on some cards: a dot every sixteen points across and eight down, two or three
/// wide, and up to seven while the camera turns.
#[test]
fn lone_dots_in_fog_go_and_a_beam_stays() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const SIZE: [u32; 2] = [96, 48];
    let [lit, clear, depth] = [(0xb00, 42), (0xc00, 24), (0xd00, 41)].map(|(o, f)| made(&all, o, SIZE, f));
    let beam = |x: u32| (60..63).contains(&x);
    let mut brightest = |[wide, high]: [u32; 2], lone: bool| {
        let dot = |x: u32, y: u32| (4..4 + wide).contains(&(x % 16)) && (3..3 + high).contains(&(y % 8));
        fill(&gpu, &lit, |x, y| light(if beam(x) { 3.0 } else if dot(x, y) { 8.0 } else { 1.0 }));
        fill(&gpu, &clear, |x, y| if dot(x, y) { 100 } else { 800 });
        fill(&gpu, &depth, |_, _| 50f32.to_bits());
        gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, lone).unwrap());
        (texels(&gpu, &lit), texels(&gpu, &clear))
    };
    let (as_it_is, _) = brightest([2, 2], false);
    assert!(as_it_is.iter().flat_map(|row| &row[..50]).any(|w| red(*w) > 1.5), "the dots show without it");
    let (wanted, _) = brightest([0, 0], false);
    for dots in [[0, 0], [2, 2], [3, 3], [5, 3], [7, 3], [8, 4]] {
        let (clean, through) = brightest(dots, true);
        for (x, y) in (3..45).flat_map(|y| (3..93).map(move |x| (x, y))) {
            let (v, of) = (red(clean[y][x]), red(wanted[y][x]));
            // (Two of the dots' columns lie in reach of the beam, and may be as bright as that.)
            assert!((v - of).abs() < 0.02 || (48..76).contains(&x) && v < 3.01, "{dots:?}, {x} {y}: {v}, not {of}");
            assert!((through[y][x] & 1023) as i32 - 800 == 0, "{dots:?}, {x} {y}: {}", through[y][x] & 1023);
        }
        assert!((20..28).all(|y| red(clean[y][61]) > 0.95 * red(wanted[y][61])), "{dots:?}: the beam is as bright as before");
    }
    // A beam that slants, three points wide, stays as well.
    let slanting = |lone: bool| {
        fill(&gpu, &lit, |x, y| light(if (20..23).contains(&(x as i32 - y as i32)) { 3.0 } else { 1.0 }));
        fill(&gpu, &clear, |_, _| 800);
        gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, lone).unwrap());
        texels(&gpu, &lit)
    };
    let (before, after) = (slanting(false), slanting(true));
    assert!((12..36).all(|y| red(after[y][y + 21]) > 0.95 * red(before[y][y + 21])), "the slanting beam is as bright as before");
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// Every point around a leaf is the bright sky far behind it, and every one around a gap between leaves is a leaf: neither is a dot.
#[test]
fn leaves_before_a_bright_sky_stay_dark_where_dots_are_taken_out() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const SIZE: [u32; 2] = [96, 48];
    let [lit, clear, depth] = [(0xe00, 42), (0xf00, 24), (0x1000, 41)].map(|(o, f)| made(&all, o, SIZE, f));
    let small = |x: u32, y: u32| (40..43).contains(&x) && (20..22).contains(&y);
    let mut after = |leaf: &dyn Fn(u32, u32) -> bool| {
        fill(&gpu, &lit, |x, y| light(if leaf(x, y) { 0.01 } else { 3.0 }));
        fill(&gpu, &clear, |x, y| if leaf(x, y) { 1000 } else { 300 });
        fill(&gpu, &depth, |x, y| if leaf(x, y) { 20.0f32 } else { 1e6 }.to_bits());
        gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, true).unwrap());
        (red(texels(&gpu, &lit)[20][41]), texels(&gpu, &clear)[20][41] & 1023)
    };
    let (v, through) = after(&small);
    assert!(v < 0.05 && through > 990, "a leaf before the sky: {v}, {through}");
    let (v, through) = after(&|x, y| !small(x, y));
    assert!(v > 2.9 && through < 310, "sky between leaves: {v}, {through}");
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// Bands four points wide have a period of eight: the first round leaves them at +-0.375 around their mean, a second at +-0.219.
#[test]
fn a_second_round_smooths_the_blocks_the_first_leaves() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const SIZE: [u32; 2] = [64, 16];
    let [lit, clear, depth] = [(0x500, 42), (0x600, 24), (0x700, 41)].map(|(o, f)| made(&all, o, SIZE, f));
    fill(&gpu, &lit, |x, _| light(if (x / 4) % 2 == 0 { 1.0 } else { 2.0 }));
    fill(&gpu, &clear, |_, _| 1023);
    fill(&gpu, &depth, |_, _| 50.0f32.to_bits());
    gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, false).unwrap());
    let after = texels(&gpu, &lit);
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for y in 4..12 {
        for x in 12..(SIZE[0] as usize - 12) {
            let v = red(after[y][x]);
            (lo, hi) = (lo.min(v), hi.max(v));
        }
    }
    assert!(hi - 1.5 < 0.30 && 1.5 - lo < 0.30, "left at {lo} .. {hi}: one round only leaves +-0.375");
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// A light beam eight hundredths of the depth behind a person is not theirs: the tight tolerance keeps it on its own side of the step.
#[test]
fn a_beam_behind_a_surface_of_another_depth_stays_behind_it() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const SIZE: [u32; 2] = [64, 16];
    const EDGE: u32 = 32;
    let [lit, clear, depth] = [(0x800, 42), (0x900, 24), (0xa00, 41)].map(|(o, f)| made(&all, o, SIZE, f));
    // Left: bright beam at 5.4 m. Right: a surface at 5.0 m, 8% nearer: inside the old tenth, outside the new fiftieth.
    fill(&gpu, &lit, |x, _| light(if x < EDGE { 4.0 } else { 0.01 }));
    fill(&gpu, &clear, |_, _| 1023);
    fill(&gpu, &depth, |x, _| if x < EDGE { 5.4f32 } else { 5.0 }.to_bits());
    gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, false).unwrap());
    let after = texels(&gpu, &lit);
    for y in 4..12 {
        for x in 0..64usize {
            let v = red(after[y][x]);
            if x < EDGE as usize {
                assert!(v > 3.8, "{x} {y}: beam lost {v}");
            } else {
                assert!(v < 0.05, "{x} {y}: beam leaked onto the nearer surface: {v}");
            }
        }
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

// ---- Water --------------------------------------------------------------------------------------------------------------------------------

type Axis = [f32; 3];
const HALF: [f32; 2] = [0.8, 0.4];
const NEAR: f32 = 0.1;

/// The axes of a camera that looks down by `down` and to the side by `aside`: across, up, ahead.
pub(in crate::render) fn axes(down: f32, aside: f32) -> [Axis; 3] {
    let ((s, c), (t, d)) = (down.sin_cos(), aside.sin_cos());
    [[d, -t, 0.0], [s * t, s * d, c], [c * t, c * d, -s]]
}

fn dot(a: Axis, b: Axis) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The engine's constants for a camera, with where the one before was. That picture was moved by a part of a point.
pub(in crate::render) fn constants(axes: [Axis; 3], at: Axis, before: ([Axis; 3], Axis)) -> [u8; VIEW] {
    let mut w = [0f32; VIEW / 4];
    for k in 0..3 {
        (w[4 * k], w[4 * k + 1], w[4 * k + 2], w[48 + k]) = (axes[0][k], axes[1][k], -axes[2][k], -at[k]);
    }
    (w[15], w[16], w[21], w[27], w[30], w[51]) = (1.0, 1.0 / HALF[0], 1.0 / HALF[1], -1.0, NEAR, 1.0);
    let ([across, up, ahead], from) = before;
    let moved = [0, 1, 2].map(|k| at[k] - from[k]);
    for k in 0..3 {
        (w[104 + 4 * k], w[105 + 4 * k], w[107 + 4 * k]) = (across[k] / HALF[0] + 0.003 * ahead[k], up[k] / HALF[1] - 0.002 * ahead[k], ahead[k]);
    }
    let depth = dot(moved, ahead);
    (w[116], w[117], w[118], w[119]) = (dot(moved, across) / HALF[0] + 0.003 * depth, dot(moved, up) / HALF[1] - 0.002 * depth, NEAR, depth);
    let mut bytes = [0; VIEW];
    bytes.chunks_exact_mut(4).zip(w).for_each(|(b, w)| b.copy_from_slice(&w.to_le_bytes()));
    bytes
}

#[test]
fn a_place_on_the_water_is_found_in_the_picture_before() {
    let (now, at) = (axes(0.6, 0.05), [10.0, -4.0, 3.0]);
    let (then, from) = (axes(0.58, 0.02), [10.2, -4.3, 3.1]);
    let last = Camera::of(&constants(then, from, (then, from))).unwrap();
    // By the engine's own word, and by what the two cameras say themselves where it speaks of another picture.
    for before in [(then, from), (axes(0.1, 1.0), [0.0; 3])] {
        let camera = Camera::of(&constants(now, at, before)).unwrap();
        let (w, restarted) = camera.words(Some(&last));
        assert!(!restarted);
        assert_eq!(w[..4], [HALF[0], HALF[1], -0.0, NEAR]);
        for (x, y, far) in [(0.0, 0.0, 5.0), (0.7, -0.4, 12.0), (-0.9, 0.8, 80.0)] {
            // Where that is in the world, and where the camera before saw it.
            let place: Axis = std::array::from_fn(|k| at[k] + far * (now[2][k] + x * HALF[0] * now[0][k] + y * HALF[1] * now[1][k]) - from[k]);
            let want = [dot(place, then[0]) / HALF[0], dot(place, then[1]) / HALF[1]].map(|v| v / dot(place, then[2]));
            let there = [x * HALF[0] * far, y * HALF[1] * far, far, 1.0];
            let row = |r: usize| (0..4).map(|k| w[4 * r + k] * there[k]).sum::<f32>();
            let is = [row(1), row(2)].map(|v| v / row(3));
            assert!((0..2).all(|i| (is[i] - want[i]).abs() < 2e-3), "{is:?}, not {want:?}");
        }
        // What is a point's place: along these from the camera, times how far away it is.
        assert!((0..3).all(|k| (w[16 + k] - now[0][k] * HALF[0]).abs() < 1e-6 && (w[20 + k] - now[1][k] * HALF[1]).abs() < 1e-6 && w[24 + k] == now[2][k]));
        assert!(camera.words(None).1);
    }
    // Another scene: nothing of the picture before is of use.
    for (axes, at) in [(axes(0.6, 1.0), at), (now, [40.0, -4.0, 3.0])] {
        assert!(Camera::of(&constants(axes, at, (axes, at))).unwrap().words(Some(&last)).1);
    }
    assert_eq!(Camera::of(&[0; VIEW]), None);
    let mut bent = constants(now, at, (then, from));
    bent[..4].copy_from_slice(&3f32.to_le_bytes());
    assert_eq!(Camera::of(&bent), None);
}

/// The engine's word for a direction, in two numbers of 12 bits.
pub(in crate::render) fn direction(d: Axis) -> u32 {
    let sum = d.iter().map(|v| v.abs()).sum::<f32>();
    let [x, y] = [d[0], d[1]].map(|v| ((v / sum + 1.0) * 0.5 * 4095.0).round() as u32);
    x | y << 12
}

#[test]
fn water_gathers_its_rays_and_its_own_frames() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const SIZE: [u32; 2] = [64, 48];
    const RAYS: [u32; 2] = [32, 24];
    let [rays, distances, given] = [(0x100, 42), (0x200, 34), (0x300, 26)].map(|(o, f)| made(&all, o, RAYS, f));
    let [surfaces, before, depth, lit] = [(0x400, 28), (0x500, 28), (0x600, 41), (0x700, 42)].map(|(o, f)| made(&all, o, SIZE, f));
    let exposure = made(&all, 0x800, [1, 1], 41);
    let (sight, at) = (axes(0.6, 0.0), [0.0, 0.0, 2.0]);
    let camera = Camera::of(&constants(sight, at, (sight, at))).unwrap();
    // Flat water at a height of nought, but for the first columns, where there is none.
    let ahead = |x: f32, y: f32| -> Axis { std::array::from_fn(|k| sight[2][k] + x * HALF[0] * sight[0][k] + y * HALF[1] * sight[1][k]) };
    let across = |x: u32, y: u32| [(x as f32 + 0.5) / SIZE[0] as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / SIZE[1] as f32 * 2.0];
    let water = |x: u32| x >= 8;
    let faces = |x: u32, _: u32| if water(x) { 0x1080_0800 } else { 0 };
    fill(&gpu, &surfaces, faces);
    fill(&gpu, &before, faces);
    fill(&gpu, &depth, |x, y| {
        let [a, b] = across(x, y);
        (NEAR * -ahead(a, b)[2] / at[2]).to_bits()
    });
    // (Every ray goes from the second point of its four, a few are none.)
    let none = |x: u32, y: u32| (x + 3 * y) % 11 == 0;
    fill(&gpu, &rays, |x, y| {
        let [a, b] = across(2 * x + 1, 2 * y);
        let [i, j, k] = ahead(a, b);
        if none(x, y) { u32::MAX } else { direction([i, j, -k]) | 1 << 24 }
    });
    fill(&gpu, &distances, |_, _| 0x4900);
    fill(&gpu, &exposure, |_, _| 1f32.to_bits());
    let scales = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&scales, 0, &[2f32.to_le_bytes(), 1f32.to_le_bytes()].concat());
    // SAFETY: a plain question.
    let place = unsafe { scales.GetGPUVirtualAddress() };
    let w = |frame: u64, place: u64| Water {
        rays: &rays,
        distances: &distances,
        light: &given,
        surfaces: &surfaces,
        surfaces_before: &before,
        depth: &depth,
        exposure: &exposure,
        lit: &lit,
        camera,
        weight: 0.1,
        scales: place,
        numbers: [2.0, 1.0],
        frame,
    };
    assert!(w(0, 0).fits().is_ok());
    assert!(Water { rays: &surfaces, ..w(0, 0) }.fits().is_err_and(|why| why.contains("the engine writes [64, 48]")));
    assert!(Water { distances: &given, ..w(0, 0) }.fits().is_err_and(|why| why.contains("formats")));
    assert!(water::after(0x9a33_a94e_2820_9a2f) && !water::after(0x441c_0b39_40dd_fa2d));

    // Grey light of a power of two, as rays have it.
    let grey = |power: u32| (15 + power) << 6 | (15 + power) << 17 | (15 + power) << 27;
    let run = |frame: u64, place: u64| {
        fill(&gpu, &lit, |_, _| 7);
        gpu.run(|list| water::record(&gpu.device, list, &w(frame, place)).unwrap());
        texels(&gpu, &lit)
    };
    // As bright everywhere: it stays so, twice as large by the engine's scales; what is no water is left alone.
    for from in [place, 0] {
        water::forget();
        fill(&gpu, &given, |_, _| grey(1));
        for frame in 0..3 {
            for row in run(frame, from) {
                assert!(row[..8].iter().all(|w| *w == 7) && row[8..].iter().all(|w| (red(*w) - 4.0).abs() < 0.03), "{:?}", row.iter().map(|w| red(*w)).collect::<Vec<_>>());
            }
        }
    }
    // Every ray another light in every frame: how far points are from their mean, as a part of it.
    let hash = |x: u32, y: u32, frame: u64| ((x * 73 + y * 179 + frame as u32 * 283) ^ 0x5bd1).wrapping_mul(0x9e37_79b1) >> 30;
    let grain = |rows: &[Vec<u32>]| {
        let all: Vec<f32> = rows.iter().flat_map(|r| &r[8..]).map(|w| red(*w)).collect();
        let mean = all.iter().sum::<f32>() / all.len() as f32;
        ((all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / all.len() as f32).sqrt() / mean, mean)
    };
    water::forget();
    let mut each = vec![];
    for frame in 0..10 {
        fill(&gpu, &given, |x, y| grey(hash(x, y, frame)));
        each.push(grain(&run(frame, place)));
    }
    let raw: Vec<f32> = (0..RAYS[1]).flat_map(|y| (4..RAYS[0]).map(move |x| 2f32.powi(hash(x, y, 0) as i32))).collect();
    let mean = raw.iter().sum::<f32>() / raw.len() as f32;
    let raw = (raw.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / raw.len() as f32).sqrt() / mean;
    println!("grain: {raw:.3} of the rays, then {:?}", each.iter().map(|g| (g.0 * 1000.0).round() / 1000.0).collect::<Vec<_>>());
    assert!(each[0].0 < 0.75 * raw, "{} of {raw}", each[0].0);
    assert!(each[9].0 < 0.75 * each[0].0, "{each:?}");
    // It is no darker for that than what holds bright rays down makes of it.
    assert!(each[9].1 > 0.7 * 2.0 * mean && each[9].1 < 1.05 * 2.0 * mean, "{} of {}", each[9].1, 2.0 * mean);
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// What each costs the card for a picture of 2560x1440 (fog is a quarter of that, as the engine has it).
#[test]
#[ignore = "a measurement"]
fn what_the_filters_cost() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const RUNS: usize = 16;
    let timed = |f: &dyn Fn(&ID3D12GraphicsCommandList7)| {
        let mut took: Vec<f64> = (0..120)
            .map(|_| {
                let since = std::time::Instant::now();
                gpu.run(|list| (0..RUNS).for_each(|_| f(list)));
                since.elapsed().as_secs_f64() * 1000.0 / RUNS as f64
            })
            .collect();
        took.sort_by(f64::total_cmp);
        took[20]
    };
    const FOG: [u32; 2] = [960, 540];
    let [lit, clear, depth] = [(0x100, 42), (0x200, 24), (0x300, 41)].map(|(o, f)| made(&all, o, FOG, f));
    println!("fog: {:.3} ms", timed(&|list| fog::record(&gpu.device, list, &lit, &clear, &depth, false).unwrap()));

    const SIZE: [u32; 2] = [2560, 1440];
    let [rays, distances, given] = [(0x400, 42), (0x500, 34), (0x600, 26)].map(|(o, f)| made(&all, o, SIZE.map(|s| s / 2), f));
    let [surfaces, before, depth, lit] = [(0x700, 28), (0x800, 28), (0x900, 41), (0xa00, 42)].map(|(o, f)| made(&all, o, SIZE, f));
    let exposure = made(&all, 0xb00, [1, 1], 41);
    let (sight, at) = (axes(0.6, 0.0), [0.0, 0.0, 2.0]);
    let camera = Camera::of(&constants(sight, at, (sight, at))).unwrap();
    for (what, value) in [("no water in it", 0f32), ("all of it water", 0.5)] {
        let clear = |tex: &Tex, v: f32| {
            let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 };
            let there = D3D12_DESCRIPTOR_HEAP_DESC { Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE, ..desc };
            // SAFETY: a view of a texture of this test's, in heaps that live until the list has run.
            unsafe {
                let [seen, kept]: [ID3D12DescriptorHeap; 2] = [&desc, &there].map(|d| gpu.device.CreateDescriptorHeap(d).unwrap());
                for h in [&seen, &kept] {
                    gpu.device.CreateUnorderedAccessView(&tex.resource, None, None, h.GetCPUDescriptorHandleForHeapStart());
                }
                gpu.run(|list| {
                    list.SetDescriptorHeaps(&[Some(seen.clone())]);
                    turn(list, &tex.resource, Is::Home, Is::Written);
                    list.ClearUnorderedAccessViewFloat(seen.GetGPUDescriptorHandleForHeapStart(), kept.GetCPUDescriptorHandleForHeapStart(), &tex.resource, &[v; 4], &[]);
                    turn(list, &tex.resource, Is::Written, Is::Home);
                });
            }
        };
        clear(&surfaces, value);
        clear(&before, value);
        clear(&depth, 0.01);
        clear(&given, 1.0);
        clear(&exposure, 1.0);
        water::forget();
        let frame = std::cell::Cell::new(0);
        let took = timed(&|list| {
            frame.set(frame.get() + 1);
            let w = Water {
                rays: &rays,
                distances: &distances,
                light: &given,
                surfaces: &surfaces,
                surfaces_before: &before,
                depth: &depth,
                exposure: &exposure,
                lit: &lit,
                camera,
                weight: 0.1,
                scales: 0,
                numbers: [1.0, 1.0],
                frame: frame.get(),
            };
            water::record(&gpu.device, list, &w).unwrap();
        });
        println!("water, {what}: {took:.3} ms");
    }
}
