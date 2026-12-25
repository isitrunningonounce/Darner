//! The program that sorts the screen's tiles for the light under skin, on the card: made-up tiles, against the same sorting done here.
use std::collections::BTreeSet;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::testgpu::{Gpu, committed};
use super::tiles::{launch, texture};

/// Groups across and down, each of 4 x 4 tiles; the last row and column of tiles are cut.
const GROUPS: [u32; 2] = [64, 32];
const TILES: [u32; 2] = [GROUPS[0] * 4 - 1, GROUPS[1] * 4 - 3];
/// The bit of a tile's materials that says skin.
const SKIN: u32 = 1 << 5;
const NOTHING: u32 = 0x5a5a_5a5a;

/// The materials of each tile, all of them with other bits as well.
fn picture(seed: u32) -> Vec<u32> {
    let mut dice = seed | 1;
    let mut roll = |n: u32| {
        dice ^= dice << 13;
        dice ^= dice >> 17;
        dice ^= dice << 5;
        dice % n
    };
    let mut all = Vec::new();
    for y in 0..GROUPS[1] * 4 {
        for x in 0..GROUPS[0] * 4 {
            let skin = match (x / 4 + y / 4 * GROUPS[0]) % 6 {
                0 => false,
                1 => true,
                // An edge across, one down, one tile alone, and anything.
                2 => y % 4 < 1 + roll(2),
                3 => x % 4 >= 2,
                4 => x % 4 == 1 && y % 4 == 2,
                _ => roll(2) == 0,
            };
            all.push(roll(32) | if skin { SKIN } else { 0 });
        }
    }
    all
}

/// The tiles with skin in them or beside them, and per group which of its tiles have some.
fn reckoned(picture: &[u32]) -> (BTreeSet<[u32; 2]>, Vec<u32>) {
    let skin = |x: i64, y: i64| {
        let there = (0..i64::from(GROUPS[0] * 4)).contains(&x) && (0..i64::from(GROUPS[1] * 4)).contains(&y);
        there && picture[(y * i64::from(GROUPS[0] * 4) + x) as usize] & SKIN != 0
    };
    let (mut listed, mut masks) = (BTreeSet::new(), vec![0; (GROUPS[0] * GROUPS[1]) as usize]);
    for y in 0..TILES[1] {
        for x in 0..TILES[0] {
            let at = [i64::from(x), i64::from(y)];
            if (-1..=1).any(|dy| (-1..=1).any(|dx| skin(at[0] + dx, at[1] + dy))) {
                listed.insert([x, y]);
            }
            if skin(at[0], at[1]) {
                masks[(y / 4 * GROUPS[0] + x / 4) as usize] |= 1 << (y % 4 * 4 + x % 4);
            }
        }
    }
    (listed, masks)
}

/// What `code` makes of it.
fn run(gpu: &Gpu, code: &[u8], picture: &[u32]) -> (Vec<[u32; 2]>, Vec<u32>) {
    let size = [GROUPS[0] * 4, GROUPS[1] * 4];
    let buffer = |words: &[u32]| {
        let b = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, words.len() as u64 * 4, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        gpu.write_buffer(&b, 0, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        b
    };
    let seen = texture(&gpu.device, DXGI_FORMAT_R32_UINT, size, D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&seen, &buffer(picture), DXGI_FORMAT_R32_UINT, size, size[0] * 4, true);
    let masks = texture(&gpu.device, DXGI_FORMAT_R32_FLOAT, GROUPS, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    let mut root = vec![0u32; 16384];
    (root[5], root[6], root[9]) = (TILES[0], TILES[1], SKIN);
    let [root, list, count] = [root, vec![NOTHING; picture.len() * 2], vec![0; 16]].map(|w| buffer(&w));
    launch(gpu, code, [0; 8], &root, [&[&seen], &[&list, &count, &masks]], |l| {
        // SAFETY: a list that is being recorded.
        unsafe { l.Dispatch(GROUPS[0], GROUPS[1], 1) };
    });
    let read = |b: &ID3D12Resource, n: usize| gpu.read_buffer(b, 0, n as u64 * 4).as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect::<Vec<_>>();
    let back = buffer(&vec![0; (GROUPS[0] * GROUPS[1]) as usize]);
    gpu.copy_rows(&masks, &back, DXGI_FORMAT_R32_FLOAT, GROUPS, GROUPS[0] * 4, false);
    let n = read(&count, 1)[0] as usize;
    (read(&list, n * 2).as_chunks::<2>().0.to_vec(), read(&back, (GROUPS[0] * GROUPS[1]) as usize))
}

/// `HUSTLER_SKIN_CODE`: a program for this work (49460c1d1b5fafa0 in the pack), to see what it does with the same tiles.
#[test]
#[ignore = "needs a program to look at"]
fn what_a_program_makes_of_them() {
    let code = std::fs::read(std::env::var("HUSTLER_SKIN_CODE").unwrap()).unwrap();
    let gpu = Gpu::get().unwrap();
    let mut wrong = [0; 5];
    let mut shown = 0;
    for turn in 0..40 {
        let picture = picture(0x2545_f491 + turn * 977);
        let (want, masks) = reckoned(&picture);
        let (listed, made) = run(&gpu, &code, &picture);
        let set: BTreeSet<_> = listed.iter().copied().collect();
        wrong[0] += want.difference(&set).count();
        wrong[1] += set.difference(&want).count();
        wrong[2] += listed.len() - set.len();
        for (i, (&want, &made)) in masks.iter().zip(&made).enumerate() {
            wrong[3] += usize::from(want & !made != 0);
            wrong[4] += usize::from(made & !want != 0);
            if want != made && shown < 12 {
                shown += 1;
                println!("  group {i} (kind {}): {made:#06x}, should be {want:#06x}", i % 6);
            }
        }
    }
    println!("tiles missing: {}, too many: {}, twice: {}; masks with tiles missing: {}, with too many: {} (of {})", wrong[0], wrong[1], wrong[2], wrong[3], wrong[4], 40 * GROUPS[0] * GROUPS[1]);
}

/// One tile of skin alone, in the middle and in a corner.
#[test]
fn a_tile_of_skin_takes_those_around_it_along() {
    let wide = GROUPS[0] * 4;
    let of = |x: u32, y: u32| {
        let mut picture = vec![SKIN - 1; (wide * GROUPS[1] * 4) as usize];
        picture[(y * wide + x) as usize] |= SKIN;
        reckoned(&picture)
    };
    let (listed, masks) = of(9, 6);
    assert_eq!(listed, (5..8).flat_map(|y| (8..11).map(move |x| [x, y])).collect());
    assert_eq!(masks[(GROUPS[0] + 2) as usize], 1 << 9);
    assert_eq!(masks.iter().filter(|m| **m != 0).count(), 1);
    let (listed, masks) = of(0, 0);
    assert_eq!((listed.len(), masks[0]), (4, 1));
    // The last column is cut: it is beside others and in no mask.
    let (listed, masks) = of(wide - 1, 8);
    assert_eq!(listed, (7..10).map(|y| [wide - 2, y]).collect());
    assert!(masks.iter().all(|m| *m == 0));
}
