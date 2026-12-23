//! The two programs on the card: a step gets steeper, a plain picture stays as it is.
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::testgpu::{Gpu, committed};
use super::*;

const SIZE: [u32; 2] = [32, 16];
const PITCH: u32 = 256;

/// Copies rows of 4 x 32 bits from or into a texture at home.
fn copy(gpu: &Gpu, texture: &ID3D12Resource, buffer: &ID3D12Resource, into: bool) {
    let whole = |r: &ID3D12Resource, kind, what| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer nobody releases.
        pResource: unsafe { std::mem::transmute_copy(r) },
        Type: kind,
        Anonymous: what,
    };
    let rows = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
        Offset: 0,
        Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R16G16B16A16_FLOAT, Width: SIZE[0], Height: SIZE[1], Depth: 1, RowPitch: PITCH },
    };
    let t = whole(texture, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 });
    let b = whole(buffer, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: rows });
    let (to, from) = if into { (&t, &b) } else { (&b, &t) };
    // SAFETY: rows inside the buffer.
    gpu.run(|l| unsafe { l.CopyTextureRegion(to, 0, 0, 0, from, None) });
}

#[test]
fn a_step_gets_steeper_and_a_plain_picture_stays() {
    let Some(gpu) = Gpu::get() else { return };
    // (0.25, 0.5 and 1 as halves; a step in the middle of the upper rows, all the same in the lower ones.)
    let (low, high, one) = (0x3400u16, 0x3800u16, 0x3C00u16);
    let bytes: Vec<u8> = (0..SIZE[1])
        .flat_map(|y| {
            let row = (0..PITCH / 8).flat_map(move |x| {
                let v = if y < 8 && x >= 16 { high } else { low };
                [v, v, v, one]
            });
            row.flat_map(u16::to_le_bytes)
        })
        .collect();
    let upload = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&upload, 0, &bytes);
    let [from, to] = [(); 2].map(|_| texture(&gpu.device, SIZE, DXGI_FORMAT_R16G16B16A16_FLOAT).unwrap());
    copy(&gpu, &from, &upload, true);
    for (n, code) in PROGRAMS.iter().enumerate() {
        let mut pass = Pass::new(&gpu.device, code, 3, 1, 1).unwrap();
        gpu.run(|l| {
            turn(l, &from, Is::Home, Is::Read);
            turn(l, &to, Is::Home, Is::Written);
            let constants = [first(n >= 2, 1.0).to_bits(), SIZE[0], SIZE[1]];
            pass.run(&gpu.device, l, &constants, &[Some((&from, DXGI_FORMAT_R16G16B16A16_FLOAT))], &[(&to, DXGI_FORMAT_R16G16B16A16_FLOAT)], SIZE.map(|s| s.div_ceil(8)));
            turn(l, &from, Is::Read, Is::Home);
            turn(l, &to, Is::Written, Is::Home);
        });
        let back = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
        copy(&gpu, &to, &back, false);
        let got = gpu.read_buffer(&back, 0, bytes.len() as u64);
        let at = |x: u32, y: u32| {
            let i = (y * PITCH + 8 * x) as usize;
            u16::from_le_bytes([got[i], got[i + 1]])
        };
        // (Halves above nought are in the order of their bits; the last of them may differ by the way through [0, 1].)
        assert!(at(15, 4) + 8 < low && at(16, 4) > high + 8, "program {n}: {:#x} {:#x}", at(15, 4), at(16, 4));
        assert!(at(4, 12).abs_diff(low) <= 2 && at(24, 4).abs_diff(high) <= 2, "program {n}: {:#x} {:#x}", at(4, 12), at(24, 4));
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

#[test]
fn a_strength_is_what_each_program_takes_for_it() {
    assert_eq!([first(false, 0.5), first(true, 0.5), first(true, 0.0)], [0.5, -0.1, 0.0]);
}
