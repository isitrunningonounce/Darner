//! Intel's own library on the card, where `DARNER_XESS_PATH` names a folder with it.
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::generate::{self, plain};
use super::super::passes::{Is, turn};
use super::super::testgpu::{Gpu, committed};
use super::*;

const PLAIN: Kind =
    Kind { render: [640, 360], output: [1280, 720], hdr: true, vectors_at_output: false, vectors_jittered: false, depth_inverted: true, exposure: true, mask: true };

fn half(bits: u16) -> f32 {
    let (exponent, rest) = (i32::from(bits >> 10 & 31), f32::from(bits & 1023));
    if exponent == 0 { rest * 2f32.powi(-24) } else { (1.0 + rest / 1024.0) * 2f32.powi(exponent - 15) }
}

fn api() -> Option<&'static Api> {
    let folder = std::env::var_os("DARNER_XESS_PATH").map(PathBuf::from).filter(|f| f.join(LIBRARY).is_file())?;
    Some(API.get_or_init(|| load(&folder)).as_ref().unwrap())
}

#[test]
fn what_the_engine_says_is_told_in_the_library_s_words() {
    assert_eq!(PLAIN.marks(), DEPTH_INVERTED | EXPOSURE | MASK);
    let other = Kind { hdr: false, vectors_at_output: true, vectors_jittered: true, depth_inverted: false, exposure: false, mask: false, ..PLAIN };
    assert_eq!(other.marks(), NOT_HDR | VECTORS_AT_OUTPUT | VECTORS_JITTERED | AUTO_EXPOSURE);
}

#[test]
fn the_setting_is_the_nearest_of_those_that_take_the_size() {
    let ranges = [(106, [[100, 50]; 3]), (103, [[60, 30], [50, 25], [100, 50]]), (101, [[45, 22], [40, 20], [60, 30]])];
    assert_eq!([[100, 50], [80, 40], [52, 26], [40, 20], [30, 15]].map(|size| setting_for(size, &ranges)), [Some(106), Some(103), Some(101), Some(101), None]);
}

/// Every size F1 offers, for the usual screens.
#[test]
fn the_library_has_a_setting_for_every_size_the_engine_draws() {
    let (Some(api), Some(gpu)) = (api(), Gpu::get()) else { return };
    let context = Context::of(api, &gpu.device, PLAIN).unwrap();
    for output in [[1280, 720], [1920, 1080], [2560, 1080], [2560, 1440], [3440, 1440], [3840, 1600], [3840, 2160], [5120, 1440], [1920, 1200], [2560, 1600]] {
        let ranges = context.ranges(output);
        println!("{output:?}: {ranges:?}");
        for part in [1.0, 0.77, 2.0 / 3.0, 0.58, 0.5, 1.0 / 3.0] {
            let render = output.map(|n| super::super::upscaler::drawn_for(super::super::upscaler::Who::Xess, n as i32, part) as u32);
            assert!(setting_for(render, &ranges).is_some(), "{render:?} for {output:?}");
        }
    }
}

/// A light square is as sharp and where it was in the larger picture, and a picture moved by parts of a pixel stands still. With `HUSTLER_D3D_DEBUG=1`
/// Direct3D's debug layer looks on.
#[test]
fn the_library_makes_a_picture_larger() {
    let (Some(api), Some(gpu)) = (api(), Gpu::get()) else { return };
    let ([sw, sh], [lw, lh]) = (PLAIN.render, PLAIN.output);
    let format = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let texture = |size, format, flags| generate::texture(&gpu.device, &plain(size, format, flags)).unwrap();
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(lw * 8 * lh), D3D12_RESOURCE_FLAG_NONE);
    let filled = |t: &ID3D12Resource, size: [u32; 2], pitch: u32, format, value: &dyn Fn(u32, u32) -> Vec<u8>| {
        let rows = (0..size[1]).flat_map(|y| {
            let mut row: Vec<u8> = (0..size[0]).flat_map(|x| value(x, y)).collect();
            row.resize(pitch as usize, 0);
            row
        });
        gpu.write_buffer(&buffer, 0, &rows.collect::<Vec<u8>>());
        gpu.copy_rows(t, &buffer, format, size, pitch, true);
        // SAFETY: an open list, a texture that is there.
        gpu.run(|list| unsafe { super::super::fsr::generated::old(list, &[t], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
    };
    let depth = texture([sw, sh], DXGI_FORMAT_R32_TYPELESS, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
    let vectors = texture([sw, sh], DXGI_FORMAT_R16G16_FLOAT, D3D12_RESOURCE_FLAG_NONE);
    let exposure = texture([1, 1], DXGI_FORMAT_R32_FLOAT, D3D12_RESOURCE_FLAG_NONE);
    let mask = texture([sw, sh], DXGI_FORMAT_R8_UNORM, D3D12_RESOURCE_FLAG_NONE);
    let out = texture([lw, lh], format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    filled(&depth, [sw, sh], sw * 4, DXGI_FORMAT_R32_FLOAT, &|_, _| 0.01f32.to_le_bytes().to_vec());
    filled(&vectors, [sw, sh], sw * 4, DXGI_FORMAT_R16G16_FLOAT, &|_, _| vec![0; 4]);
    filled(&exposure, [1, 1], 256, DXGI_FORMAT_R32_FLOAT, &|_, _| 1f32.to_le_bytes().to_vec());
    filled(&mask, [sw, sh], sw, DXGI_FORMAT_R8_UNORM, &|_, _| vec![0]);
    // (The square's edges lie between two pixels of the small picture: at 401 and 561 of the large one.)
    let places = [[0.0, -0.1667], [-0.25, 0.1667], [0.25, -0.3889], [-0.375, -0.0556], [0.125, 0.2778], [-0.125, -0.2778], [0.375, 0.0556], [-0.4375, 0.3889]];
    let colors: Vec<_> = places
        .iter()
        .map(|&[jx, jy]: &[f32; 2]| {
            let t = texture([sw, sh], format, D3D12_RESOURCE_FLAG_NONE);
            // (A pixel sees the place its middle is moved to: the picture goes the way of the jitter, so what it sees goes the other.)
            let light = |x: u32, y: u32| {
                let (x, y) = (x as f32 + 0.5 - jx, y as f32 + 0.5 - jy);
                (200.5..280.5).contains(&x) && (140.5..220.5).contains(&y)
            };
            filled(&t, [sw, sh], sw * 8, format, &|x, y| [if light(x, y) { 0x3C00u16 } else { 0x3000 }; 3].into_iter().chain([0x3C00]).flat_map(u16::to_le_bytes).collect());
            t
        })
        .collect();
    let mut context = Context::of(api, &gpu.device, PLAIN).unwrap();
    assert!(context.is_for(PLAIN) && !context.is_for(Kind { mask: false, ..PLAIN }));
    let shown = |context: &mut Context, sign: f32| -> Vec<f32> {
        for n in 0..32 {
            gpu.run(|list| {
                let (color, jitter) = (&colors[n % 8], places[n % 8].map(|j| j * sign));
                let reads = [color, &depth, &vectors, &exposure, &mask];
                turn(list, &out, Is::Home, Is::Written);
                reads.iter().for_each(|t| turn(list, t, Is::Home, Is::Read));
                let picture = Picture {
                    color,
                    depth: &depth,
                    vectors: &vectors,
                    exposure: Some(&exposure),
                    mask: Some(&mask),
                    out: &out,
                    jitter,
                    vectors_scale: [1.0; 2],
                    pre_exposure: 1.0,
                    reset: n == 0,
                };
                // SAFETY: an open list; the textures live until it has run.
                unsafe { context.record(list, &picture) }.unwrap();
                reads.iter().for_each(|t| turn(list, t, Is::Read, Is::Home));
                turn(list, &out, Is::Written, Is::Home);
            });
        }
        gpu.copy_rows(&out, &buffer, format, [lw, lh], lw * 8, false);
        let row = gpu.read_buffer(&buffer, u64::from(lw * 8 * 360), u64::from(lw * 8));
        row.chunks_exact(8).map(|t| half(u16::from_le_bytes([t[0], t[1]]))).collect()
    };
    let edges = |row: &[f32]| {
        let light: Vec<usize> = (0..row.len()).filter(|&x| row[x] > 0.56).collect();
        // (How many pixels an edge takes: less is sharper.)
        let soft = row.iter().filter(|v| (0.2..0.9).contains(*v)).count();
        (light[0], light[light.len() - 1], light.len(), soft)
    };
    let row = shown(&mut context, 1.0);
    let (from, to, many, soft) = edges(&row);
    let wrong = edges(&shown(&mut context, -1.0));
    println!("the square lies from {from} to {to}, {soft} pixels of its edges are soft; with the jitter the wrong way round {wrong:?}");
    assert!(from.abs_diff(401) <= 1 && to.abs_diff(560) <= 1 && many == to - from + 1, "{from} to {to}, not 401 to 560");
    assert!(row[480] > 0.95 && row[480] < 1.05 && row[100] > 0.11 && row[100] < 0.14, "{} and {}", row[480], row[100]);
    drop(context);
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{}", complaints.join(" | "));
}
