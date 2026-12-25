//! The stretched picture on the card: a plain one stays, an even slope stays even and lies where it belongs, and a bright pixel leaves no dark ring.
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::passes::texture;
use super::super::testgpu::{Gpu, committed};
use super::*;

const FROM: [u32; 2] = [16, 8];
const TO: [u32; 2] = [32, 16];
const PITCH: u32 = 512;
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;

/// The first number of each pixel of a picture of `TO`, made of one of `FROM` that has `picture` in its first `FROM` pixels and a lot beyond them.
fn made(gpu: &Gpu, jitter: [f32; 2], picture: impl Fn(u32, u32) -> f32) -> impl Fn(u32, u32) -> f32 {
    let mut bytes = vec![0u8; (PITCH * TO[1]) as usize];
    for y in 0..TO[1] {
        for x in 0..TO[0] {
            let v = if x < FROM[0] && y < FROM[1] { picture(x, y) } else { 1000.0 };
            let at = (y * PITCH + 16 * x) as usize;
            for (i, n) in [v, v, v, 1.0].into_iter().enumerate() {
                bytes[at + 4 * i..at + 4 * i + 4].copy_from_slice(&n.to_le_bytes());
            }
        }
    }
    let upload = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&upload, 0, &bytes);
    let [color, into] = [(); 2].map(|_| texture(&gpu.device, TO, FORMAT).unwrap());
    gpu.copy_rows(&color, &upload, FORMAT, TO, PITCH, true);
    gpu.run(|l| {
        turn(l, &into, Is::Home, Is::Written);
        record(&gpu.device, l, (&color, FORMAT), FROM, (&into, FORMAT), TO, jitter).unwrap();
        turn(l, &into, Is::Written, Is::Home);
    });
    let back = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&into, &back, FORMAT, TO, PITCH, false);
    let got = gpu.read_buffer(&back, 0, bytes.len() as u64);
    move |x, y| {
        let at = (y * PITCH + 16 * x) as usize;
        f32::from_le_bytes([got[at], got[at + 1], got[at + 2], got[at + 3]])
    }
}

#[test]
fn a_stretched_picture_is_the_same_one_twice_as_large() {
    let Some(gpu) = Gpu::get() else { return };
    let plain = made(&gpu, [0.0, 0.0], |_, _| 3.5);
    for (x, y) in (0..TO[1]).flat_map(|y| (0..TO[0]).map(move |x| (x, y))) {
        assert!((plain(x, y) - 3.5).abs() < 1e-4, "{x} {y}: {}", plain(x, y));
    }
    // (The engine draws what lies at x at x + jitter: a slope drawn so comes out as if there was none.)
    for jitter in [[0.0, 0.0], [0.25, -0.375], [-0.5, 0.5]] {
        let slope = made(&gpu, jitter, |x, y| 10.0 + (x as f32 + 0.5 - jitter[0]) + 2.0 * (y as f32 + 0.5 - jitter[1]));
        for (x, y) in [(8, 6), (9, 6), (15, 7), (20, 8), (21, 9)] {
            let right = 10.0 + (x as f32 + 0.5) / 2.0 + 2.0 * (y as f32 + 0.5) / 2.0;
            assert!((slope(x, y) - right).abs() < 1e-3, "{jitter:?} {x} {y}: {} and not {right}", slope(x, y));
        }
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

#[test]
fn a_bright_pixel_leaves_no_dark_ring_and_nothing_comes_in_from_outside() {
    let Some(gpu) = Gpu::get() else { return };
    let at = made(&gpu, [0.0, 0.0], |x, y| if (x, y) == (8, 4) { 500.0 } else { 0.5 });
    for (x, y) in (0..TO[1]).flat_map(|y| (0..TO[0]).map(move |x| (x, y))) {
        let v = at(x, y);
        assert!((0.4999..=500.001).contains(&v), "{x} {y}: {v}");
        if x.abs_diff(16) > 4 || y.abs_diff(8) > 4 {
            assert!((v - 0.5).abs() < 1e-4, "{x} {y}: {v}");
        }
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

#[test]
fn only_the_first_few_in_a_row_are_stretched() {
    assert!(wanted(0) && wanted(FEW - 1) && !wanted(FEW) && !wanted(u32::MAX));
}
