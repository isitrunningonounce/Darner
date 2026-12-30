use super::foretell::build_target_view;
use super::*;
use crate::render::testgpu::{Gpu, committed};

pub(super) fn test_view(pos: [f64; 3], yaw_right: f64, pitch_up: f64) -> View {
    let base = View {
        to_world: [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [pos[0], pos[1], pos[2], 1.0]],
        from_world: [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [-pos[0], -pos[2], pos[1], 1.0]],
        to_clip: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.777_777_8, 0.0, 0.0], [0.0, 0.0, 0.0001, -1.0], [0.0, 0.0, 0.1, 0.0]],
        from_clip: [[1.0, 0.0, 0.0, 0.0], [0.0, 0.5625, 0.0, 0.0], [0.0, 0.0, 0.0, 10.0], [0.0, 0.0, -1.0, 0.001]],
        near: 0.1,
        far: 1000.0,
        fov: 1.0,
        aspect: 16.0 / 9.0,
    };
    if yaw_right == 0.0 && pitch_up == 0.0 { base } else { build_target_view(&base, yaw_right, pitch_up) }
}

#[test]
fn only_the_known_library_is_used() {
    let mut file = vec![7; 13];
    for word in [0xfeef_04bd_u32, 0x0001_0000, 310 << 16 | 4, 0] {
        file.extend(word.to_le_bytes());
    }
    assert_eq!(version(&file), Some([310, 4, 0, 0]));
    assert!(known(version(&file)).is_ok());
    assert_eq!(version(&file[..file.len() - 1]), None);
    assert!(known(Some([311, 0, 0, 0])).unwrap_err().contains("311.0.0.0"));
    assert!(known(None).is_err());
}

#[test]
fn the_mirrored_edge_is_96_unless_said_otherwise() {
    for (said, is) in [(None, 96), (Some("bad"), 96), (Some("-8"), 96), (Some(" 0 "), 0), (Some("7"), 0), (Some("99"), 96), (Some("1024"), 256)] {
        assert_eq!(edge(said), is, "{said:?}");
    }
}

#[test]
fn an_add_on_that_makes_the_pictures_is_not_told_of_a_turn() {
    // NVIDIA's own, from the RTX 40 on, is told, and so is one we do not know. On an RTX 20 or 30 it is somebody else's.
    for (arch, usual) in [(Arch::Blackwell, true), (Arch::Ada, true), (Arch::Other, true), (Arch::AmpereTuring, false)] {
        assert_eq!([None, Some(true), Some(false)].map(|said| tells(said, arch)), [usual, true, false], "{arch:?}");
    }
    assert_eq!([None, Some("x"), Some(" ON "), Some("0")].map(yes_or_no), [None, None, Some(true), Some(false)]);
}

#[test]
fn a_wider_picture_has_a_wider_camera() {
    let format = DXGI_FORMAT_R10G10B10A2_UNORM;
    let layout = Layout::new([2560, 1440], format, [1280, 720], 96).unwrap();
    assert_eq!((layout.whole(), layout.whole_depth(), layout.depth_edge), ([2752, 1632], [1376, 816], [48, 48]));
    // What was at the picture's right edge is as far from the middle as before, in pixels.
    let view = test_view([0.0; 3], 0.0, 0.0);
    let wide = layout.camera(&view);
    let at = |v: &View, width: f64| v.to_clip[0][0] * width / 2.0;
    assert!((at(&view, 2560.0) - at(&wide, 2752.0)).abs() < 1e-9);
    assert!((wide.to_clip[1][1] * wide.from_clip[1][1] - 1.0).abs() < 1e-6);
    assert_eq!(Layout::new([64, 64], format, [32, 32], 96), None, "smaller than its edge");
    assert_eq!(Layout::new([64, 64], format, [0, 32], 0), None);
}

/// Where a place of the picture (0 to 1) is seen by another camera at the same point, from their axes alone.
fn seen_by(from: &View, to: &View, [u, v]: [f64; 2]) -> [f64; 2] {
    let (x, y) = ((u * 2.0 - 1.0) / from.to_clip[0][0], (1.0 - v * 2.0) / from.to_clip[1][1]);
    let ray = [0, 1, 2].map(|i| x * from.to_world[0][i] + y * from.to_world[1][i] - from.to_world[2][i]);
    let dot = |axis: usize| (0..3).map(|i| ray[i] * to.to_world[axis][i]).sum::<f64>();
    let w = -dot(2);
    [0.5 + 0.5 * dot(0) * to.to_clip[0][0] / w, 0.5 - 0.5 * dot(1) * to.to_clip[1][1] / w]
}

const AT: [f64; 3] = [4200.0, -3000.0, 23.0];

#[test]
fn only_a_turn_about_the_eye_has_a_field() {
    let view = test_view(AT, 0.0, 0.0);
    let said = |to: &View| field_words(&view, to, [33, 19]);
    assert_eq!(said(&view).unwrap()[32..], [33, 19, 1]);
    assert_eq!(said(&test_view(AT, 0.02, 0.01)).unwrap()[34], 0);
    let mut moved = view;
    moved.to_world[3][0] += 0.001;
    assert!(said(&moved).is_none());
    let mut zoomed = view;
    zoomed.to_clip[0][0] *= 1.1;
    assert!(said(&zoomed).is_none());
    assert!(said(&test_view(AT, 1.5, 0.0)).is_none(), "a corner is behind the camera");
}

fn half(bits: u16) -> f64 {
    let (sign, exponent, rest) = (if bits >> 15 == 1 { -1.0 } else { 1.0 }, i32::from(bits >> 10 & 31), f64::from(bits & 1023));
    sign * if exponent == 0 { rest * 2f64.powi(-24) } else { (1.0 + rest / 1024.0) * 2f64.powi(exponent - 15) }
}

#[test]
fn the_field_says_where_everything_went() {
    let Some(gpu) = Gpu::get() else { return };
    let (view, to) = (test_view(AT, 0.0, 0.0), test_view(AT, 0.019, 0.011));
    let mut warp = Warp::default();
    let mut field = None;
    gpu.run(|l| field = Some(warp.said(&gpu.device, l, [65, 37], &view, &to).unwrap()));
    let field = field.unwrap();
    assert_eq!(field.size, [33, 19]);
    const PITCH: u32 = 512;
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH) * 19, D3D12_RESOURCE_FLAG_NONE);
    let read = || {
        gpu.copy_rows(&field.texture, &buffer, DXGI_FORMAT_R16G16B16A16_FLOAT, field.size, PITCH, false);
        gpu.read_buffer(&buffer, 0, u64::from(PITCH) * 19)
    };
    let bytes = read();
    for (x, y) in [(0, 0), (16, 9), (32, 18), (31, 1)] {
        let at = (y * PITCH + x * 8) as usize;
        let got: [f64; 4] = std::array::from_fn(|i| half(u16::from_le_bytes([bytes[at + 2 * i], bytes[at + 2 * i + 1]])));
        let uv = [(f64::from(x) + 0.5) / 33.0, (f64::from(y) + 0.5) / 19.0];
        let (from, into) = (seen_by(&to, &view, uv), seen_by(&view, &to, uv));
        let want = [from[0] - uv[0], from[1] - uv[1], into[0] - uv[0], into[1] - uv[1]];
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 2e-5), "{x},{y}: {got:?} for {want:?}");
    }
    gpu.run(|l| drop(warp.said(&gpu.device, l, [65, 37], &view, &view).unwrap()));
    let rows = read();
    assert!(rows.chunks(PITCH as usize).all(|row| row[..33 * 8].iter().all(|&b| b == 0)), "nothing turned");
}

/// The library turns a picture as far as it was told, and the strip that comes into view is not black. Only with `HUSTLER_LATEWARP=1` and
/// `DARNER_DLSS_PATH` naming a folder that has it (the driver's part stays for the whole process, which has not been seen to
/// end by itself after this test: the library waits for something as Windows takes it out).
#[test]
fn the_library_turns_a_picture() {
    if std::env::var("HUSTLER_LATEWARP").as_deref() != Ok("1") {
        return;
    }
    let Some(gpu) = Gpu::get() else { return };
    dlss::install(&gpu.device);
    assert!(offered(), "no DLSS here");
    library().unwrap();
    const SIZE: [u32; 2] = [1280, 720];
    const PITCH: u32 = 1280 * 4;
    let format = DXGI_FORMAT_R10G10B10A2_UNORM;
    let texture = |size, format| generate::texture(&gpu.device, &generate::plain(size, format, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH) * 720, D3D12_RESOURCE_FLAG_NONE);
    let filled = |t: &ID3D12Resource, format, size: [u32; 2], value: &dyn Fn(u32, u32) -> u32| {
        let rows: Vec<u8> = (0..size[1]).flat_map(|y| (0..PITCH / 4).map(move |x| (x, y))).flat_map(|(x, y)| value(x, y).to_le_bytes()).collect();
        gpu.write_buffer(&buffer, 0, &rows);
        gpu.copy_rows(t, &buffer, format, size, PITCH, true);
    };
    // Red grows to the right, green downwards.
    let (picture, into) = (texture(SIZE, format), texture(SIZE, format));
    filled(&picture, format, SIZE, &|x, y| (100 + x / 2) | (100 + y) << 10 | 3 << 30);
    let copies = Arc::new(generate::Copies::for_tests(texture([640, 360], DXGI_FORMAT_R32_FLOAT), texture([640, 360], DXGI_FORMAT_R16G16_FLOAT)));
    filled(&copies.depth, DXGI_FORMAT_R32_FLOAT, [640, 360], &|_, _| 0.01f32.to_bits());
    let view = test_view(AT, 0.0, 0.0);
    let inputs = Inputs { copies, said: generate::tests::SAID_SMALL, view: Some(view), consumed: ConsumedInput::default() };
    let turn = 1f64.to_radians();
    let kinds = [D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_TYPE_COMPUTE];
    let mut warps = [Warp::default(), Warp::default()];
    for (kind, edge) in [(0, 96), (0, 0), (1, 96), (1, 0)] {
        let warp = &mut warps[kind];
        let mut keeps = Keeps::new();
        let mut said = Ok(());
        let from = Picture { texture: &picture, size: SIZE, format };
        gpu.run_as(kinds[kind], |l| said = warp.recorded(&gpu.device, l, from, edge, &inputs, &view, &test_view(AT, turn, 0.0), &into, &mut keeps));
        said.unwrap();
        gpu.copy_rows(&into, &buffer, format, SIZE, PITCH, false);
        let bytes = gpu.read_buffer(&buffer, 0, u64::from(PITCH) * 720);
        let at = |x: usize, y: usize| {
            let p = (y * 1280 + x) * 4;
            let v = u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap());
            [v & 1023, v >> 10 & 1023]
        };
        // Turned to the right by 1 degree: 11 pixels further to the left.
        let [red, green] = at(640, 360);
        println!("{:?}, edge {edge}: the middle is {red},{green}, the right edge {:?}", kinds[kind], at(1278, 360));
        assert!((424..=427).contains(&red) && (458..=462).contains(&green), "{red},{green}");
        if edge > 0 {
            assert!(at(1278, 360)[0] > 700, "{:?}", at(1278, 360));
        }
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// How well DLSS's generated pictures follow turned ones, for each way of saying the turn, against the picture that should be there: far away things seen
/// by a camera that only turns. By name, alone, with `DARNER_DLSS_PATH` naming a folder that has the library.
#[test]
#[ignore = "needs a card with DLSS frame generation and NVIDIA's file"]
fn generated_pictures_follow_a_turned_picture() {
    use crate::render::dlssg::{Feature, For, Work};
    let gpu = Gpu::get().unwrap();
    println!("{:?}", dlss::prepare(&gpu.device, &crate::render::nvidia_files::folders()));
    const SIZE: [u32; 2] = [1920, 1080];
    let format = DXGI_FORMAT_R8G8B8A8_UNORM;
    let render = std::env::var("HUSTLER_RENDER").map_or([1480, 832], |v| if v == "full" { SIZE } else { [1280, 720] });
    const PITCH: u32 = 1920 * 8;
    let texture = |size, format| generate::texture(&gpu.device, &generate::plain(size, format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)).unwrap();
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH) * 1080, D3D12_RESOURCE_FLAG_NONE);
    let far = test_view(AT, 0.0, 0.0);
    // Blocks, stripes and a slow change of colour, fixed in the world.
    let scene = |[u, v]: [f64; 2]| -> [f64; 3] {
        let (x, y) = (u * 48.0, v * 27.0);
        let mut h = (x.floor() as i64 as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (y.floor() as i64 as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
        h ^= h >> 29;
        h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let part = |n: u32| f64::from((h >> n) as u8) / 255.0;
        let wave = 0.5 + 0.5 * (x * 5.0).sin() * (y * 4.0).cos();
        [0, 1, 2].map(|i| 0.15 + 0.5 * part(8 * i + 20) + 0.25 * wave)
    };
    let drawn = |view: &View| -> Vec<u8> {
        let mut rows = vec![0u8; PITCH as usize * 1080];
        for y in 0..1080usize {
            for x in 0..1920usize {
                let c = scene(seen_by(view, &far, [(x as f64 + 0.5) / 1920.0, (y as f64 + 0.5) / 1080.0]));
                let at = y * PITCH as usize + x * 4;
                rows[at..at + 4].copy_from_slice(&[(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8, 255]);
            }
        }
        rows
    };
    let copies = Arc::new(generate::Copies::for_tests(texture(render, DXGI_FORMAT_R32_FLOAT), texture(render, DXGI_FORMAT_R16G16_FLOAT)));
    let depths: Vec<u8> = (0..render[1] * PITCH / 4).flat_map(|_| 0.0005f32.to_le_bytes()).collect();
    gpu.write_buffer(&buffer, 0, &depths);
    gpu.copy_rows(&copies.depth, &buffer, DXGI_FORMAT_R32_FLOAT, render, PITCH, true);
    let to_half = |v: f64| -> u16 {
        let (bits, sign) = ((v.abs() as f32).to_bits(), if v < 0.0 { 0x8000 } else { 0 });
        let e = (bits >> 23) as i32 - 112;
        if e <= 0 { sign } else { sign | (e as u16) << 10 | (bits >> 13 & 1023) as u16 }
    };
    // By so much the camera turns from frame to frame, and so much further is each picture turned: never twice the same.
    let step = 0.8f64.to_radians();
    let further = |n: usize| [0.45f64, 0.2, 0.6, 0.35][n % 4].to_radians();
    let said = generate::Said { render, vectors_size: render, vectors_scale: [1.0; 2], jitter: [0.0; 2], inverted: true, ..generate::tests::SAID_SMALL };
    for how in ["not turned", "parts of the picture", "pixels as drawn", "pixels as shown", "not told"] {
        let mut feature = None;
        gpu.run(|l| feature = Some(Feature::new(l, For { size: SIZE, format, render }).unwrap()));
        let feature = feature.unwrap();
        let (picture, into) = (texture(SIZE, format), [texture(SIZE, format)]);
        let mut warp = Warp::default();
        let mut off = Vec::new();
        for n in 0..7usize {
            let turned = |n: usize| if how == "not turned" { n as f64 * step } else { n as f64 * step + further(n) };
            let (view, earlier) = (test_view(AT, n as f64 * step, 0.0), test_view(AT, n.saturating_sub(1) as f64 * step, 0.0));
            let shown = test_view(AT, turned(n), 0.0);
            gpu.write_buffer(&buffer, 0, &drawn(&shown));
            gpu.copy_rows(&picture, &buffer, format, SIZE, PITCH, true);
            let mut rows = vec![0u8; PITCH as usize * render[1] as usize];
            for y in 0..render[1] as usize {
                for x in 0..render[0] as usize {
                    let uv = [(x as f64 + 0.5) / f64::from(render[0]), (y as f64 + 0.5) / f64::from(render[1])];
                    let was = seen_by(&view, &earlier, uv);
                    let at = y * PITCH as usize + x * 4;
                    for i in 0..2 {
                        rows[at + 2 * i..at + 2 * i + 2].copy_from_slice(&to_half((was[i] - uv[i]) * f64::from(render[i])).to_le_bytes());
                    }
                }
            }
            gpu.write_buffer(&buffer, 0, &rows);
            gpu.copy_rows(&copies.vectors, &buffer, DXGI_FORMAT_R16G16_FLOAT, render, PITCH, true);
            let mut field = None;
            if how != "not turned" && how != "not told" {
                gpu.run(|l| field = Some(warp.said(&gpu.device, l, SIZE, &view, &shown).unwrap()));
                let by = match how {
                    "pixels as drawn" => Some(render),
                    "pixels as shown" => Some(SIZE),
                    _ => None,
                };
                if let (Some(by), Some(f)) = (by, &field) {
                    gpu.copy_rows(&f.texture, &buffer, DXGI_FORMAT_R16G16B16A16_FLOAT, f.size, PITCH, false);
                    let mut words = gpu.read_buffer(&buffer, 0, u64::from(PITCH) * u64::from(f.size[1]));
                    for (i, w) in words.chunks_exact_mut(2).enumerate() {
                        let v = half(u16::from_le_bytes([w[0], w[1]])) * f64::from(by[i % 2]);
                        w.copy_from_slice(&to_half(v).to_le_bytes());
                    }
                    gpu.write_buffer(&buffer, 0, &words);
                    gpu.copy_rows(&f.texture, &buffer, DXGI_FORMAT_R16G16B16A16_FLOAT, f.size, PITCH, true);
                }
            }
            let inputs = Inputs { copies: copies.clone(), said, view: Some(view), consumed: ConsumedInput::default() };
            let field = field.as_ref().map(|f| &f.texture);
            let reads: Vec<_> = [&picture, &copies.depth, &copies.vectors].into_iter().chain(field).collect();
            gpu.run(|l| {
                // SAFETY: textures at home that live until the list has run, which `run` waits for.
                unsafe {
                    turn(l, &reads, Lie::Home, Lie::Read);
                    turn(l, &[&into[0]], Lie::Home, Lie::Written);
                    Work { feature: &feature, picture: &picture, into: &into, inputs: &inputs, view: &view, earlier: &earlier, reset: n == 0, bright: false, field }.record(l).unwrap();
                    turn(l, &[&into[0]], Lie::Written, Lie::Home);
                    turn(l, &reads, Lie::Read, Lie::Home);
                }
            });
            if n < 3 {
                continue;
            }
            gpu.copy_rows(&into[0], &buffer, format, SIZE, PITCH, false);
            let got = gpu.read_buffer(&buffer, 0, u64::from(PITCH) * 1080);
            let want = drawn(&test_view(AT, (turned(n) + turned(n - 1)) / 2.0, 0.0));
            // (What comes into view at an edge nobody can know.)
            let (mut sum, mut bad, mut count) = (0u64, 0u64, 0u64);
            for y in 100..980usize {
                for x in 150..1770usize {
                    let at = y * PITCH as usize + x * 4;
                    let d = (0..3).map(|i| u64::from(got[at + i].abs_diff(want[at + i]))).max().unwrap();
                    (sum, count) = (sum + d, count + 1);
                    bad += u64::from(d > 40);
                }
            }
            off.push(format!("{:.1} ({:.1} %)", sum as f64 / count as f64, 100.0 * bad as f64 / count as f64));
            if n == 5
                && let Ok(folder) = std::env::var("HUSTLER_PICTURES")
            {
                let tight: Vec<u8> = (0..1080).flat_map(|y| (0..1920).flat_map(move |x| [0, 1, 2].map(|i| (y * PITCH as usize + x * 4 + i, 0)))).map(|(at, _)| got[at]).collect();
                std::fs::write(format!("{folder}/{}.ppm", how.replace(' ', "-")), [b"P6 1920 1080 255\n".as_slice(), &tight].concat()).unwrap();
            }
        }
        println!("{how:<22} off by, of 255 (and how much of the picture by more than 40): {}", off.join(", "));
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// Whether DLSS's generated pictures can be made on a compute queue, beside the frame that is drawn: the same pictures as on the graphics queue, and how
/// long each takes. By name, alone, with `DARNER_DLSS_PATH` naming a folder that has the library.
#[test]
#[ignore = "needs a card with DLSS frame generation and NVIDIA's file"]
fn a_compute_queue_makes_the_same_generated_pictures() {
    use crate::render::dlssg::{Feature, For, Work};
    let gpu = Gpu::get().unwrap();
    println!("{:?}", dlss::prepare(&gpu.device, &crate::render::nvidia_files::folders()));
    const SIZE: [u32; 2] = [3840, 2160];
    const RENDER: [u32; 2] = [1920, 1080];
    const PITCH: u32 = 3840 * 4;
    const PICTURES: usize = 12;
    let format = DXGI_FORMAT_R8G8B8A8_UNORM;
    let texture = |size, format| generate::texture(&gpu.device, &generate::plain(size, format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)).unwrap();
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH) * 2160, D3D12_RESOURCE_FLAG_NONE);
    let copies = Arc::new(generate::Copies::for_tests(texture(RENDER, DXGI_FORMAT_R32_FLOAT), texture(RENDER, DXGI_FORMAT_R16G16_FLOAT)));
    gpu.write_buffer(&buffer, 0, &0.0005f32.to_le_bytes().repeat((PITCH / 4 * 1080) as usize));
    gpu.copy_rows(&copies.depth, &buffer, DXGI_FORMAT_R32_FLOAT, RENDER, PITCH, true);
    // All moves 8 pixels to the left from picture to picture: where it was is 8 of 3840 further right, in pixels as drawn 4 (a half's 0x4400).
    gpu.write_buffer(&buffer, 0, &[0u8, 0x44, 0, 0].repeat((PITCH / 4 * 1080) as usize));
    gpu.copy_rows(&copies.vectors, &buffer, DXGI_FORMAT_R16G16_FLOAT, RENDER, PITCH, true);
    let pictures: Vec<_> = (0..PICTURES)
        .map(|n| {
            let mut rows = vec![255u8; PITCH as usize * 2160];
            for (i, at) in rows.chunks_exact_mut(4).enumerate() {
                let (x, y) = ((i % 3840 + 8 * n) as f64, (i / 3840) as f64);
                let block = ((x / 90.0) as u64 * 7919 + (y / 70.0) as u64 * 104_729) % 151;
                let wave = 40.0 * (x * 0.05).sin() * (y * 0.04).cos();
                (0..3).for_each(|c| at[c] = (60.0 + wave + (block * (c as u64 + 3) % 131) as f64) as u8);
            }
            gpu.write_buffer(&buffer, 0, &rows);
            let t = texture(SIZE, format);
            gpu.copy_rows(&t, &buffer, format, SIZE, PITCH, true);
            t
        })
        .collect();
    let said = generate::Said { render: RENDER, vectors_size: RENDER, vectors_scale: [1.0; 2], jitter: [0.0; 2], inverted: true, ..generate::tests::SAID_SMALL };
    let view = test_view(AT, 0.0, 0.0);
    let inputs = Inputs { copies: copies.clone(), said, view: Some(view), consumed: ConsumedInput::default() };
    let back = committed(&gpu.device, D3D12_HEAP_TYPE_READBACK, 16, D3D12_RESOURCE_FLAG_NONE);
    let mut made: Vec<Vec<Vec<u8>>> = Vec::new();
    for kind in [D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_TYPE_COMPUTE] {
        // SAFETY (all of it): lists of our own, each run to its end before the next is recorded; textures at home that live as long.
        unsafe {
            let queue: ID3D12CommandQueue = gpu.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() }).unwrap();
            let fence: ID3D12Fence = gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let mut heap: Option<ID3D12QueryHeap> = None;
            gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut heap).unwrap();
            let (heap, ticks) = (heap.unwrap(), queue.GetTimestampFrequency().unwrap());
            let mut runs = 0;
            let mut run = |f: &mut dyn FnMut(&ID3D12GraphicsCommandList7)| {
                let a: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(kind).unwrap();
                let l: ID3D12GraphicsCommandList7 = gpu.device.CreateCommandList::<_, _, ID3D12GraphicsCommandList>(0, kind, &a, None).unwrap().cast().unwrap();
                l.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                f(&l);
                l.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                l.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &back, 0);
                l.Close().expect("the list closes");
                queue.ExecuteCommandLists(&[Some(l.cast().unwrap())]);
                runs += 1;
                queue.Signal(&fence, runs).unwrap();
                fence.SetEventOnCompletion(runs, Default::default()).unwrap();
                gpu.device.GetDeviceRemovedReason().expect("the device is there");
                let mut at = std::ptr::null_mut();
                back.Map(0, None, Some(&mut at)).unwrap();
                let [from, to] = at.cast::<[u64; 2]>().read();
                back.Unmap(0, None);
                (to - from) as f64 * 1000.0 / ticks as f64
            };
            let mut feature = None;
            run(&mut |l| feature = Some(Feature::new(l, For { size: SIZE, format, render: RENDER })));
            let feature = match feature.unwrap() {
                Ok(f) => f,
                Err(why) => panic!("{kind:?}: no feature: {why}"),
            };
            let into = [texture(SIZE, format)];
            let (mut times, mut all) = (Vec::new(), Vec::new());
            for (n, picture) in pictures.iter().enumerate() {
                let reads = [picture, &copies.depth, &copies.vectors];
                let mut said = Ok(());
                times.push(run(&mut |l| {
                    turn(l, &reads, Lie::Home, Lie::Read);
                    turn(l, &[&into[0]], Lie::Home, Lie::Written);
                    said = Work { feature: &feature, picture, into: &into, inputs: &inputs, view: &view, earlier: &view, reset: n == 0, bright: false, field: None }.record(l);
                    turn(l, &[&into[0]], Lie::Written, Lie::Home);
                    turn(l, &reads, Lie::Read, Lie::Home);
                }));
                said.unwrap_or_else(|why| panic!("{kind:?}: picture {n}: {why}"));
                gpu.copy_rows(&into[0], &buffer, format, SIZE, PITCH, false);
                all.push(gpu.read_buffer(&buffer, 0, u64::from(PITCH) * 2160));
            }
            println!("{kind:?}: ms a picture {}", times.iter().map(|t| format!("{t:.2}")).collect::<Vec<_>>().join(" "));
            made.push(all);
        }
    }
    let mut worst = 0;
    for (n, (a, b)) in made[0].iter().zip(&made[1]).enumerate() {
        let (mut most, mut count) = (0, 0u32);
        a.iter().zip(b).for_each(|(a, b)| (most, count) = (most.max(a.abs_diff(*b)), count + u32::from(a != b)));
        let empty = b.iter().skip(1).step_by(4).all(|v| *v == b[1]);
        println!("picture {n}: {count} bytes differ, the most by {most}{}", if empty { "; THE SECOND IS ONE COLOUR" } else { "" });
        assert!(!empty);
        worst = worst.max(most);
    }
    println!("the most any byte differs: {worst}");
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}
