//! What is known without the model, and our passes around it on the card.
use super::super::testgpu::{Gpu, committed};
use super::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::IDXGISwapChain3;

const SIZE: [u32; 2] = [64, 32];

fn key(work: [u32; 2], format: u32, hdr: bool) -> Key {
    Key { epoch: 0, size: SIZE, work, format, hdr, passes: 1, laid: false }
}

/// What the log heard last, and how many pictures it worked on.
pub(in crate::render) fn state() -> (String, u32) {
    let s = held(&SESSION);
    (s.told.last.clone(), s.worked)
}

#[test]
fn the_model_works_at_even_sizes_no_larger_than_the_picture() {
    assert_eq!(worked_at([2560, 1440], 1.0), [2560, 1440]);
    assert_eq!(worked_at([2560, 1440], 0.75), [1920, 1080]);
    assert_eq!(worked_at([1920, 1080], 0.5), [960, 540]);
    assert_eq!(worked_at([1921, 1081], 0.75), [1440, 810]);
    assert_eq!(worked_at([1, 1], 0.5), [2, 2]);
}

#[test]
fn each_pass_reads_what_the_one_before_gave_and_the_last_gives_the_picture() {
    for of in 1..=MOST_PASSES as usize {
        let places: Vec<bool> = (0..of).map(|n| gives_last(n, of)).collect();
        assert_eq!(places.last(), Some(&true), "{of}");
        assert!(places.windows(2).all(|two| two[0] != two[1]), "{of}: a pass writes what it reads");
    }
}

#[test]
fn a_bright_picture_has_ten_bits() {
    assert_eq!(seen_as(23, true), Some(DXGI_FORMAT_R10G10B10A2_UNORM));
    assert_eq!(seen_as(28, true), None);
    assert_eq!([27, 29, 91].map(|f| seen_as(f, false)), [Some(DXGI_FORMAT_R8G8B8A8_UNORM), Some(DXGI_FORMAT_R8G8B8A8_UNORM), Some(DXGI_FORMAT_B8G8R8A8_UNORM)]);
    assert_eq!(seen_as(10, false), None);
}

#[test]
fn the_log_hears_of_a_state_once_and_of_a_wait_only_if_it_lasts() {
    let mut told = Told { last: String::new(), waits: None };
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let steps = [("works", true, 0), ("waits", false, 10), ("works", true, 20), ("waits", false, 30), ("waits", false, 1900), ("waits", false, 2100), ("waits", false, 9000), ("works", true, 9010)];
    assert_eq!(steps.map(|(state, sure, ms)| told.says(state, sure, at(ms))), [true, false, false, false, false, true, false, true]);
}

#[test]
fn the_reason_names_what_the_player_can_do() {
    let compat = || Some(PathBuf::from("beside.dll"));
    assert!(reason("0x1", true, None, Some([590, 5]), true).contains("590.05"));
    assert!(reason("0x1", false, None, None, true).contains("nvngx_dlssnr.dll is not in the dlss folder"));
    assert!(reason("0x1", false, compat(), None, true).contains("beside.dll"));
    assert!(reason("0x1", true, compat(), None, true).contains("card or driver"));
    assert!(reason("0x1", true, None, None, false).contains("NGX refuses it (0x1)"));
}

#[test]
fn a_player_without_darner_s_file_is_told_what_to_do() {
    assert!(missing(&[]).contains("nvngx_dlssnr.dll of 276162560 bytes belongs beside darner.exe"));
    assert!(missing(&[(PathBuf::from("G").join(LIBRARY), 0)]).contains("has 0 bytes, Darner's DLSS 5 file has 276162560"));
}

#[test]
fn only_the_file_of_the_right_size_counts_as_darner_s() {
    let at = std::env::temp_dir().join(format!("hustler-neural-{}", std::process::id()));
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join(LIBRARY), b"another").unwrap();
    assert_eq!(beside(&at), None);
    std::fs::remove_file(at.join(LIBRARY)).unwrap();
    std::fs::remove_dir(&at).unwrap();
}

/// The bytes from a row to the next in a buffer.
fn pitch(width: u32) -> u32 {
    (4 * width).next_multiple_of(256)
}

fn read(gpu: &Gpu, from: &ID3D12Resource, [width, height]: [u32; 2]) -> Vec<u32> {
    let to = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(pitch(width) * height), D3D12_RESOURCE_FLAG_NONE);
    // SAFETY: a copy of all of it into a buffer with room, run before either goes.
    unsafe {
        let place = |r: &ID3D12Resource, kind, what| D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(r), Type: kind, Anonymous: what };
        let format = from.GetDesc().Format;
        let rows = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: width, Height: height, Depth: 1, RowPitch: pitch(width) } };
        let of = place(from, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 });
        let into = place(&to, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: rows });
        gpu.run(|l| l.CopyTextureRegion(&into, 0, 0, 0, &of, None));
    }
    let bytes = gpu.read_buffer(&to, 0, u64::from(pitch(width) * height));
    bytes.chunks_exact(pitch(width) as usize).flat_map(|row| row[..4 * width as usize].chunks_exact(4)).map(|t| u32::from_le_bytes(t.try_into().unwrap())).collect()
}

fn filled(gpu: &Gpu, size @ [width, height]: [u32; 2], format: DXGI_FORMAT, texel: impl Fn(u32, u32) -> u32) -> ID3D12Resource {
    let made = written(&gpu.device, size, format).unwrap();
    let from = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(pitch(width) * height), D3D12_RESOURCE_FLAG_NONE);
    let mut bytes = vec![0u8; pitch(width) as usize * height as usize];
    for y in 0..height {
        for x in 0..width {
            let at = (pitch(width) * y + 4 * x) as usize;
            bytes[at..at + 4].copy_from_slice(&texel(x, y).to_le_bytes());
        }
    }
    gpu.write_buffer(&from, 0, &bytes);
    // SAFETY: as in `read`.
    unsafe {
        let place = |r: &ID3D12Resource, kind, what| D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(r), Type: kind, Anonymous: what };
        let rows = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: width, Height: height, Depth: 1, RowPitch: pitch(width) } };
        let into = place(&made, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 });
        let of = place(&from, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: rows });
        gpu.run(|l| l.CopyTextureRegion(&into, 0, 0, 0, &of, None));
    }
    made
}

/// The largest difference of a colour.
fn apart(a: &[u32], b: &[u32], bits: u32) -> u32 {
    let most = (1 << bits) - 1;
    a.iter().zip(b).flat_map(|(&a, &b)| [0, bits, 2 * bits].map(|at| (a >> at & most).abs_diff(b >> at & most))).max().unwrap()
}

/// A model that changes nothing leaves the picture as it was, at every size and in HDR.
#[test]
fn a_model_that_changes_nothing_leaves_the_picture() {
    let Some(gpu) = Gpu::get() else { return };
    let bridge = Bridge::new(&gpu.device).expect("our passes");
    let eight = |x: u32, y: u32| (4 * x) | (8 * y) << 8 | (255 - 4 * x) << 16 | 0xff00_0000;
    let ten = |x: u32, y: u32| (12 * x) | (24 * y) << 10 | (700 - 11 * x) << 20 | 3 << 30;
    let kinds = [(28, 8, false, SIZE), (28, 8, false, [48, 24]), (28, 8, false, [32, 16]), (24, 10, true, SIZE), (24, 10, true, [32, 16])];
    for ((format, bits, hdr, work), colour) in kinds.into_iter().flat_map(|kind| [1.0, 0.5, 0.0].map(|colour| (kind, colour))) {
        let seen = seen_as(format, hdr).unwrap();
        let (key, white) = (key(work, format, hdr), hdr.then_some(200.0));
        let picture = filled(&gpu, SIZE, seen, |x, y| if bits == 8 { eight(x, y) } else { ten(x, y) });
        let [shown, out] = [(work, PROXY), (SIZE, seen)].map(|(size, format)| written(&gpu.device, size, format).unwrap());
        // SAFETY: an open list; all live until it has run.
        gpu.run(|l| unsafe {
            encode(&bridge, l, (&picture, seen), &shown, key, white);
            resolve(&bridge, l, (&picture, seen), [&shown, &shown], &out, key, white, colour);
        });
        let (before, after) = (read(&gpu, &picture, SIZE), read(&gpu, &out, SIZE));
        assert!(apart(&before, &after, bits) <= 1, "format {format}, {work:?}, {colour} of the colour: {} apart", apart(&before, &after, bits));
        assert!(read(&gpu, &shown, work).iter().any(|&t| t & 0xff_ffff != 0), "nothing is shown to the model");
    }
    assert_eq!(gpu.complaints(), Vec::<String>::new());
}

/// What the model darkens is darker in the picture.
#[test]
fn the_model_s_change_is_laid_on_the_picture() {
    let Some(gpu) = Gpu::get() else { return };
    let bridge = Bridge::new(&gpu.device).expect("our passes");
    let key = key([32, 16], 28, false);
    let picture = filled(&gpu, SIZE, PROXY, |_, _| 0xff80_8080);
    let given = filled(&gpu, key.work, PROXY, |_, _| 0xff40_4040);
    let [shown, out] = [key.work, SIZE].map(|size| written(&gpu.device, size, PROXY).unwrap());
    // SAFETY: as above.
    gpu.run(|l| unsafe {
        encode(&bridge, l, (&picture, PROXY), &shown, key, None);
        resolve(&bridge, l, (&picture, PROXY), [&shown, &given], &out, key, None, 1.0);
    });
    let want = vec![0xff40_4040; (SIZE[0] * SIZE[1]) as usize];
    assert!(apart(&read(&gpu, &out, SIZE), &want, 8) <= 1);
}

/// Of an answer that is brighter and of another colour, only the light is taken where the colours are to stay.
#[test]
fn the_picture_keeps_its_colours_if_they_are_to_stay() {
    let Some(gpu) = Gpu::get() else { return };
    let bridge = Bridge::new(&gpu.device).expect("our passes");
    let linear = |t: u32| [0, 8, 16].map(|at| ((t >> at & 255) as f32 / 255.0).powf(2.2));
    let light = |c: [f32; 3]| c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722;
    let (was, model) = (0xff40_5060, 0xff30_60b0);
    let [picture, given] = [was, model].map(|t| filled(&gpu, SIZE, PROXY, |_, _| t));
    let [shown, out] = [(); 2].map(|()| written(&gpu.device, SIZE, PROXY).unwrap());
    let laid = |colour| {
        // SAFETY: as above.
        gpu.run(|l| unsafe {
            encode(&bridge, l, (&picture, PROXY), &shown, key(SIZE, 28, false), None);
            resolve(&bridge, l, (&picture, PROXY), [&shown, &given], &out, key(SIZE, 28, false), None, colour);
        });
        read(&gpu, &out, SIZE)[0]
    };
    assert!(apart(&[laid(1.0)], &[model], 8) <= 1);
    let (kept, before, asked) = (linear(laid(0.0)), linear(was), linear(model));
    assert!((light(kept) / light(asked) - 1.0).abs() < 0.04, "{kept:?} is not as bright as {asked:?}");
    for i in 0..3 {
        let (now, then) = (kept[i] / light(kept), before[i] / light(before));
        assert!((now / then - 1.0).abs() < 0.06, "colour {i}: {now} was {then}");
    }
    let half = linear(laid(0.5));
    assert!(half[0] > kept[0] && half[0] < asked[0], "{half:?}");
}

/// The library itself, from where a player's would be found.
#[test]
#[ignore = "needs a card and a driver that have it, and NVIDIA's files"]
fn the_library_works_on_a_picture() {
    let gpu = Gpu::get().expect("a card");
    let folders = folders();
    println!("NGX: {folders:?}, {:?}", super::super::dlss::prepare(&gpu.device, &folders));
    let &(ngx, able) = CORE.get().expect("the driver's part");
    let size = [1280, 720];
    // (Darner's file, past NGX: its whole path.)
    let direct = std::env::var_os("HUSTLER_NR_DIRECT").map(|file| neural_direct::get(&gpu.device, Path::new(&file)).expect("the library itself"));
    let mut feature = Err(String::new());
    gpu.run(|l| feature = Feature::new(ngx, direct, l, size));
    let feature = feature.map_err(|said| why_not(able, ngx, &said)).expect("the model");
    let [picture, out] = [(); 2].map(|()| written(&gpu.device, size, PROXY).unwrap());
    let depth = written(&gpu.device, size, DXGI_FORMAT_R32_FLOAT).unwrap();
    let vectors = written(&gpu.device, size, DXGI_FORMAT_R16G16_FLOAT).unwrap();
    let said = Said { render: size, vectors_size: size, vectors_scale: [1.0; 2], jitter: [0.0; 2], reset: true, planes: [0.1, 1000.0], fov: 1.0, inverted: true, vectors_jittered: false };
    let inputs = Inputs { copies: Arc::new(Copies { depth, vectors, of: Default::default() }), said };
    let mut done = Err(String::new());
    // SAFETY: an open list; all live until it has run.
    gpu.run(|l| unsafe {
        turn(l, &[&out], Lie::Home, Lie::Written);
        done = feature.evaluate(l, &picture, &out, size, &inputs, true);
        turn(l, &[&out], Lie::Written, Lie::Home);
    });
    done.expect("a picture");
}

/// What more passes take of the card, and that each goes on from the one before. `HUSTLER_NR_DIRECT`: Darner's file; `HUSTLER_NR_PASSES` (10).
#[test]
#[ignore = "needs a card and a driver that have it, and the file"]
fn several_passes_work_on_one_picture() {
    let gpu = Gpu::get().expect("a card");
    println!("NGX: {:?}", super::super::dlss::prepare(&gpu.device, &folders()));
    let &(ngx, able) = CORE.get().expect("the driver's part");
    let direct = std::env::var_os("HUSTLER_NR_DIRECT").map(|file| neural_direct::get(&gpu.device, Path::new(&file)).expect("the library itself"));
    let most = std::env::var("HUSTLER_NR_PASSES").ok().and_then(|n| n.parse().ok()).unwrap_or(MOST_PASSES as usize);
    let size = [2560, 1440];
    let picture = filled(&gpu, size, PROXY, |x, y| (x * 5 & 255) | (y * 3 & 255) << 8 | ((x / 64 + y / 64) % 2 * 200) << 16 | 0xff00_0000);
    let [last, aside] = [(); 2].map(|()| written(&gpu.device, size, PROXY).unwrap());
    let depth = written(&gpu.device, size, DXGI_FORMAT_R32_FLOAT).unwrap();
    let vectors = written(&gpu.device, size, DXGI_FORMAT_R16G16_FLOAT).unwrap();
    let said = Said { render: size, vectors_size: size, vectors_scale: [1.0; 2], jitter: [0.0; 2], reset: true, planes: [0.1, 1000.0], fov: 1.0, inverted: true, vectors_jittered: false };
    let inputs = Inputs { copies: Arc::new(Copies { depth, vectors, of: Default::default() }), said };
    let mut features = Vec::new();
    let mut before = read(&gpu, &picture, size);
    for of in 1..=most {
        let mut feature = Err(String::new());
        gpu.run(|l| feature = Feature::new(ngx, direct, l, size));
        match feature {
            Ok(feature) => features.push(feature),
            Err(said) => {
                println!("no pass {of}: {}", why_not(able, ngx, &said));
                break;
            }
        }
        let mut time = Duration::ZERO;
        for n in 0..12 {
            let mut done = Err(String::new());
            let begun = Instant::now();
            // SAFETY: an open list; all live until it has run.
            gpu.run(|l| done = unsafe { passes(&features, l, &picture, [&last, &aside], size, &inputs, n == 0) });
            done.expect("a picture");
            if n >= 2 {
                time += begun.elapsed() / 10;
            }
        }
        let after = read(&gpu, &last, size);
        println!("{of} passes: {:.1} ms; the last changed the one before by up to {}", time.as_secs_f64() * 1e3, apart(&before, &after, 8));
        assert!(after.iter().any(|&t| t & 0xff_ffff != 0), "the picture is black");
        before = after;
    }
    assert!(features.len() > 1);
    // SAFETY: a plain question.
    unsafe { gpu.device.GetDeviceRemovedReason() }.expect("the device");
}

/// Darner's file called past NGX, picture after picture for `HUSTLER_NR_SECONDS` (120): without Streamline Darner's own renderer lost the card's device
/// with it within half a minute. `HUSTLER_NR_DIRECT`: the file.
#[test]
#[ignore = "needs a card that has it, Darner's file, and minutes of the card"]
fn darner_s_file_holds_for_a_while() {
    let gpu = Gpu::get().expect("a card");
    println!("NGX: {:?}", super::super::dlss::prepare(&gpu.device, &folders()));
    let &(ngx, _) = CORE.get().expect("the driver's part");
    let file = std::env::var_os("HUSTLER_NR_DIRECT").expect("the file");
    let direct = neural_direct::get(&gpu.device, Path::new(&file)).expect("the library itself");
    let of = |name: &str, or: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let (size, work, seconds) = ([2560u32, 1440], of("HUSTLER_NR_WORK", 1440) as u32, of("HUSTLER_NR_SECONDS", 120));
    let work = [work * 16 / 9, work];
    let mut feature = Err(String::new());
    gpu.run(|l| feature = Feature::new(ngx, Some(direct), l, work));
    let feature = feature.expect("the model");
    println!("made at {work:?} for {size:?}");
    let pictures: Vec<_> = (0..6u32)
        .map(|n| filled(&gpu, work, PROXY, |x, y| ((x + 24 * n) * 5 & 255) | ((y * 3 + 11 * n) & 255) << 8 | (((x + 24 * n) / 64 + y / 64) % 2 * 200) << 16 | 0xff00_0000))
        .collect();
    let out = written(&gpu.device, work, PROXY).unwrap();
    let depth = written(&gpu.device, work, DXGI_FORMAT_R32_FLOAT).unwrap();
    let vectors = written(&gpu.device, work, DXGI_FORMAT_R16G16_FLOAT).unwrap();
    let said = Said { render: work, vectors_size: work, vectors_scale: [1.0; 2], jitter: [0.0; 2], reset: true, planes: [0.1, 1000.0], fov: 1.0, inverted: true, vectors_jittered: false };
    let mut inputs = Inputs { copies: Arc::new(Copies { depth, vectors, of: Default::default() }), said };
    let mut shown = std::env::var_os("HUSTLER_NR_WINDOW").map(|_| Shown::new(&gpu, work));
    let begun = Instant::now();
    let mut n = 0;
    while begun.elapsed().as_secs() < seconds {
        let mut done = Err(String::new());
        let mut record = |l: &ID3D12GraphicsCommandList7| unsafe {
            turn(l, &[&out], Lie::Home, Lie::Written);
            done = feature.evaluate(l, &pictures[n % pictures.len()], &out, work, &inputs, n == 0);
            turn(l, &[&out], Lie::Written, Lie::Home);
        };
        match &mut shown {
            Some(shown) => shown.picture(&gpu, &out, record),
            // (An open list; all live until it has run.)
            None => gpu.run(&mut record),
        }
        done.unwrap_or_else(|e| panic!("picture {n}, after {:?}: {e}", begun.elapsed()));
        // SAFETY: a plain question.
        unsafe { gpu.device.GetDeviceRemovedReason() }.unwrap_or_else(|e| panic!("the device is lost at picture {n}, after {:?}: {e}", begun.elapsed()));
        inputs.said.reset = false;
        n += 1;
    }
    if let Some(shown) = &mut shown {
        shown.end();
    }
    let (before, after) = (read(&gpu, &pictures[(n - 1) % pictures.len()], work), read(&gpu, &out, work));
    println!("{n} pictures in {:?}; the last is changed by up to {} of 255", begun.elapsed(), apart(&before, &after, 8));
    assert!(after.iter().any(|&t| t & 0xff_ffff != 0), "the picture is black");
}

/// A window that shows each picture, with three on their way at once, as the game's has them.
struct Shown {
    swap: IDXGISwapChain3,
    fence: ID3D12Fence,
    frames: Vec<(ID3D12CommandAllocator, ID3D12GraphicsCommandList7, u64)>,
    n: u64,
}

impl Shown {
    fn new(gpu: &Gpu, [width, height]: [u32; 2]) -> Shown {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE};
        use windows::Win32::Graphics::Dxgi::*;
        // SAFETY: plain creations, for a window of ours.
        unsafe {
            let class = windows::core::w!("STATIC");
            let window = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class, class, WS_POPUP | WS_VISIBLE, 40, 40, 640, 360, None, None, None, None).expect("a window");
            let factory: IDXGIFactory5 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("DXGI");
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: PROXY,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 3,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForHwnd(&gpu.queue, window, &desc, None, None).expect("its buffers").cast().expect("its buffers");
            let frame = |_| {
                let of: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
                let list: ID3D12GraphicsCommandList7 = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &of, None).expect("a list");
                list.Close().expect("a list closes");
                (of, list, 0)
            };
            Shown { swap, fence: gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence"), frames: (0..3).map(frame).collect(), n: 0 }
        }
    }

    fn picture(&mut self, gpu: &Gpu, out: &ID3D12Resource, record: impl FnOnce(&ID3D12GraphicsCommandList7)) {
        use windows::Win32::Graphics::Dxgi::DXGI_PRESENT_ALLOW_TEARING;
        let at = (self.n % 3) as usize;
        self.n += 1;
        let (of, list, last) = &mut self.frames[at];
        // SAFETY: the list has run before it is written anew; the window's buffer goes back to how a present wants it.
        unsafe {
            self.fence.SetEventOnCompletion(*last, Default::default()).expect("a wait");
            of.Reset().expect("the allocator");
            list.Reset(&*of, None).expect("the list");
            record(list);
            let buffer: ID3D12Resource = self.swap.GetBuffer(self.swap.GetCurrentBackBufferIndex()).expect("a buffer");
            let change = |before, after| {
                let change = D3D12_RESOURCE_TRANSITION_BARRIER { pResource: std::mem::transmute_copy(&buffer), Subresource: 0, StateBefore: before, StateAfter: after };
                list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, Anonymous: D3D12_RESOURCE_BARRIER_0 { Transition: std::mem::ManuallyDrop::new(change) }, ..Default::default() }]);
            };
            change(D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST);
            let whole = |r: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(r), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 } };
            list.CopyTextureRegion(&whole(&buffer), 0, 0, 0, &whole(out), None);
            change(D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT);
            list.Close().expect("the list closes");
            gpu.queue.ExecuteCommandLists(&[Some(list.cast().expect("a list"))]);
            self.swap.Present(0, DXGI_PRESENT_ALLOW_TEARING).ok().expect("a present");
            gpu.queue.Signal(&self.fence, self.n).expect("a signal");
            *last = self.n;
        }
    }

    fn end(&mut self) {
        // SAFETY: a plain wait.
        unsafe { self.fence.SetEventOnCompletion(self.n, Default::default()) }.expect("a wait");
    }
}
