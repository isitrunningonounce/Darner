//! What the window shows, read back from its buffers, for a window nobody sees.
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WINDOW_EX_STYLE, WS_POPUP};
use windows::core::w;

use super::super::testgpu::{Gpu, committed};
use super::*;

#[test]
fn the_comparison_line_excludes_bars_and_reuses_the_sheet() {
    let canvas = Canvas { size: [3000, 1600], at: [220, 80], picture: [2560, 1440] };
    let mut kept = None;
    assert!(comparison(&mut kept, canvas, 0).is_none());
    assert!(comparison(&mut kept, canvas, 2560).is_none());
    let first = comparison(&mut kept, canvas, 1274).unwrap();
    assert_eq!(first.at, [1493, 80]);
    assert_eq!(first.size, [2, 1440]);
    assert_eq!(first.texels.len(), 2880);
    assert!(Arc::ptr_eq(&first, &comparison(&mut kept, canvas, 1274).unwrap()));
    let moved = comparison(&mut kept, Canvas::of([1920, 1080], None), 960).unwrap();
    assert_eq!(moved.at, [959, 0]);
    assert_eq!(moved.size, [2, 1080]);
    assert_eq!(first.at, [1493, 80]); // A queued frame may still have the earlier one.
    assert!(comparison(&mut kept, canvas, 0).is_none() && kept.is_none());
}

/// Keeps what the window shows of every frame.
#[derive(Clone, Default)]
struct Every(Arc<Mutex<Vec<Shot>>>);

impl Shots for Every {
    fn wants(&self, _: u64) -> bool {
        true
    }
    fn take(&self, _: u64, shot: Shot) {
        lock(&self.0).push(shot);
    }
}

struct Never;

impl Shots for Never {
    fn wants(&self, _: u64) -> bool {
        false
    }
    fn take(&self, _: u64, _: Shot) {
        unreachable!()
    }
}

fn hidden([width, height]: [u32; 2]) -> Option<usize> {
    // SAFETY: a plain creation, with a class of the system's.
    unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, width as i32, height as i32, None, None, None, None) }
        .ok()
        .map(|w| w.0 as usize)
}

#[test]
fn streamlines_pictures_wait_for_the_refresh_if_the_player_wants_no_tears() {
    // Tears are fine: nobody waits, but for the player's own row.
    assert_eq!((interval(true, true, 0, false), interval(true, true, 1, false), interval(true, true, 3, false)), (0, 1, 1));
    // They are not.
    assert_eq!((interval(true, true, 0, true), interval(true, true, 2, true)), (1, 1));
    // A thread of ours sees to the time, or Streamline cannot wait.
    assert_eq!((interval(true, false, 0, true), interval(true, false, 1, true)), (0, 0));
    // No pictures between: the window's buffers see to the tears.
    assert_eq!((interval(false, false, 0, true), interval(false, true, 2, false)), (0, 2));
}

/// A texture of the engine's object `object` with these texels of four bytes.
fn texture(gpu: &Gpu, all: &Textures, object: usize, [width, height]: [u32; 2], format: u32, texel: impl Fn(u32, u32) -> u32) -> Arc<Tex> {
    let tex = all.of(object, &[3, 0, 0, 0, width, 0, height, 1 | 1 << 16, format, 1, 0, 0, 5, 0]).unwrap();
    fill(gpu, &tex.resource, [width, height], format, texel);
    tex
}

fn fill(gpu: &Gpu, into: &ID3D12Resource, [width, height]: [u32; 2], format: u32, texel: impl Fn(u32, u32) -> u32) {
    const PITCH: u32 = 256;
    let from = committed(&gpu.device, D3D12_HEAP_TYPE_UPLOAD, u64::from(PITCH * height), D3D12_RESOURCE_FLAG_NONE);
    let place = |r: &ID3D12Resource, kind, what| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer nobody releases.
        pResource: unsafe { std::mem::transmute_copy(r) },
        Type: kind,
        Anonymous: what,
    };
    // SAFETY: rows inside the buffer, a copy of all of them, run before the buffer goes.
    unsafe {
        let mut p = std::ptr::null_mut();
        from.Map(0, None, Some(&mut p)).unwrap();
        for y in 0..height {
            for x in 0..width {
                p.cast::<u8>().add((PITCH * y + 4 * x) as usize).cast::<u32>().write(texel(x, y));
            }
        }
        let rows = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT(format as i32), Width: width, Height: height, Depth: 1, RowPitch: PITCH },
        };
        let to = place(into, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 });
        let of = place(&from, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: rows });
        gpu.run(|l| l.CopyTextureRegion(&to, 0, 0, 0, &of, None));
    }
}

/// Panels over pictures of 16 x 8, new ones with every fourth picture; none over others. (Pixels are drawn four at a time: the first one's edges go
/// through such fours.)
fn panels(size: [u32; 2]) -> Vec<Arc<Pane>> {
    static ASKED: Mutex<(u32, Vec<Arc<Pane>>)> = Mutex::new((0, Vec::new()));
    if size != [16, 8] {
        return Vec::new();
    }
    let (n, now) = &mut *lock(&ASKED);
    if n.is_multiple_of(4) {
        *now = vec![Arc::new(panel([3, 1], [5, 3], *n)), Arc::new(panel([12, 6], [8, 8], *n))];
    }
    *n += 1;
    // (The first two pictures have none.)
    if *n > 2 { now.clone() } else { Vec::new() }
}

/// A panel whose texels cover nothing, half, all.
fn panel(at: [u32; 2], size: [u32; 2], n: u32) -> Pane {
    let texels = (0..size[0] * size[1]).map(|i| [0, 0x8020_4060, 0xff00_0000 | (n & 63) << 18 | i][i as usize % 3]).collect();
    Pane { at, size, texels, passing: false }
}

fn plane(object: &usize, colours: u32) -> Plane {
    Plane { token: 0, count: 1, resources: object, part: [0; 2], colours, rest: [0; 7] }
}

fn at(s: &Shot, x: u32, y: u32) -> u32 {
    let i = s.pitch * y as usize + 4 * x as usize;
    u32::from_le_bytes(s.rows[i..i + 4].try_into().unwrap())
}

/// Colours eight bits each, red first.
fn eight(c: u32) -> [i32; 3] {
    [c & 255, c >> 8 & 255, c >> 16 & 255].map(|c| c as i32)
}

fn ten(c: u32) -> [i32; 3] {
    [c & 1023, c >> 10 & 1023, c >> 20 & 1023].map(|c| c as i32)
}

fn near(a: [i32; 3], b: [i32; 3], by: i32) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by)
}

#[test]
fn a_present_with_a_bundle_armed_does_not_wait_for_the_card() {
    use std::time::{Duration, Instant};
    let Some(gpu) = Gpu::get() else { return };
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures.clone(), Box::new(Never), hidden, |_| Vec::new()).unwrap();
    let bundle: &'static Bundle = Box::leak(Box::new(Bundle::new()));
    lock(&screen.0).bundle = bundle;
    let scene = 0x100usize;
    let picture = |x: u32, y: u32| 0xff00_0000 | x * 15 | y * 30 << 8 | (x ^ y) * 9 << 16;
    let held = texture(&gpu, &textures, scene, [16, 8], 28, picture);
    let show = |planes: &[Plane]| unsafe { screen.show(planes.len() as u32, planes.as_ptr()) };
    show(&[plane(&scene, 0)]);
    bundle.arm();
    let mut upscaling = bundle.upscaling(&gpu.device, [16, 8], [16, 8]).unwrap();
    gpu.run(|list| unsafe { upscaling.copy(list, &[("color", &held.resource)]) });
    upscaling.recorded(1, false, Box::new(|| true));
    bundle.ran(1);

    let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
    unsafe { gpu.queue.Wait(&gate, 1) }.unwrap();
    let (opened, shut) = std::sync::mpsc::channel::<()>();
    let opener = gate.clone();
    let watchdog = std::thread::spawn(move || {
        let _ = shut.recv_timeout(Duration::from_secs(4));
        unsafe { opener.Signal(1) }.unwrap();
    });
    let signals = lock(&screen.0).air.n;
    let began = Instant::now();
    show(&[plane(&scene, 0)]);
    let took = began.elapsed();
    let (after, settled) = (lock(&screen.0).air.n, bundle.settled());
    opened.send(()).unwrap();
    watchdog.join().unwrap();
    assert!(took < Duration::from_secs(2), "the present took {took:?}: it waited for the card");
    assert_eq!(after, signals + 1, "nothing is signalled but the present's own list");
    assert!(!settled, "the card has not come to the picture");

    let began = Instant::now();
    while !bundle.settled() {
        assert!(began.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    let gathered = bundle.gather();
    let taken = gathered.picture.expect("a picture");
    let want: Vec<u8> = (0..8).flat_map(|y| (0..16).flat_map(move |x| picture(x, y).to_le_bytes()[..3].to_vec())).collect();
    assert!(matches!(&taken.pixels, bundle::Pixels::Eight(rgb) if *rgb == want), "{:?}", gathered.notes);
    assert!(taken.interface);
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn a_bundle_s_picture_has_no_panels_of_ours_and_the_window_still_does() {
    let Some(gpu) = Gpu::get() else { return };
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let every = Every::default();
    let whole = |size: [u32; 2]| vec![Arc::new(Pane { at: [0, 0], size, texels: vec![0xffff_ffff; (size[0] * size[1]) as usize], passing: false })];
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures.clone(), Box::new(every.clone()), hidden, whole).unwrap();
    let bundle: &'static Bundle = Box::leak(Box::new(Bundle::new()));
    lock(&screen.0).bundle = bundle;
    let scene = 0x100usize;
    let _held = texture(&gpu, &textures, scene, [16, 8], 28, |_, _| 0xff00_0000);
    let show = |planes: &[Plane]| unsafe { screen.show(planes.len() as u32, planes.as_ptr()) };
    bundle.arm();
    for _ in 0..12 {
        show(&[plane(&scene, 0)]);
    }
    assert!(bundle.settled());
    let taken = bundle.gather().picture.expect("a picture");
    assert!(matches!(&taken.pixels, bundle::Pixels::Eight(rgb) if rgb.iter().all(|&c| c == 0)));
    assert!(lock(&every.0).iter().all(|shot| at(shot, 3, 3) == 0xffff_ffff));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn a_bundle_takes_the_picture_a_generator_is_given_and_the_generator_goes_on() {
    use super::super::{fsr, generate};
    if std::env::var("HUSTLER_DLSSG").as_deref() != Ok("fsr") {
        return;
    }
    const SIZE: [u32; 2] = [1280, 720];
    let gpu = Gpu::get().unwrap();
    fsr::install(&gpu.device);
    generate::ask_generator(Some(2));
    generate::ask(1);
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures.clone(), Box::new(Never), hidden, |_| Vec::new()).unwrap();
    let bundle: &'static Bundle = Box::leak(Box::new(Bundle::new()));
    lock(&screen.0).bundle = bundle;
    let make = |object: usize, format, flags| textures.of(object, &[3, 0, 0, 0, SIZE[0], 0, SIZE[1], 1 | 1 << 16, format, 1, 0, 0, flags, 0]).unwrap();
    let scene = 0x100usize;
    let held = make(scene, 24, 5);
    let (depth, vectors) = (make(0x300, 40, 2), make(0x400, 34, 5));
    let show = |planes: &[Plane]| unsafe { screen.show(planes.len() as u32, planes.as_ptr()) };
    for n in 0..30u64 {
        if n == 10 {
            bundle.arm();
            let mut upscaling = bundle.upscaling(&gpu.device, SIZE, SIZE).unwrap();
            gpu.run(|list| unsafe { upscaling.copy(list, &[("color", &held.resource)]) });
            upscaling.recorded(1, false, Box::new(|| true));
            bundle.ran(1);
        }
        let mut inputs = None;
        gpu.run(|l| inputs = generate::copied(l, &depth, &vectors, generate::tests::SAID_LARGE));
        let mut inputs = inputs.unwrap_or_else(|| panic!("{:?}", generate::wanted()));
        inputs.view = Some(generate::tests::view_at(n as f32 * 0.1));
        generate::recorded(1 << 40 | n, inputs);
        generate::ran(1 << 40 | n);
        show(&[plane(&scene, 0)]);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(bundle.settled());
    let gathered = bundle.gather();
    let taken = gathered.picture.expect("a picture");
    assert_eq!((taken.size, taken.interface), (SIZE, false), "{:?}", gathered.notes);
    let s = lock(&screen.0);
    assert_eq!((s.shown, s.generated.made()), (30, 29), "{:?}", s.whys);
    assert!(s.whys.is_empty(), "{:?}", s.whys);
    drop(s);
    generate::ask(0);
    show(&[plane(&scene, 0)]);
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn the_window_shows_the_picture_and_the_interface_over_it() {
    let Some(gpu) = Gpu::get() else { return };
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let every = Every::default();
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures.clone(), Box::new(every.clone()), hidden, panels).unwrap();
    // (The present draws on the queue itself: what fills the textures has to be there first, as the engine's lists are.)
    let (scene, over, large, unknown) = (0x100usize, 0x200usize, 0x300usize, 0x400usize);
    let picture = |x: u32, y: u32| 0xff00_0000 | x * 15 | y * 30 << 8 | (x ^ y) * 9 << 16;
    // Nothing, half of a colour, all of one.
    let interface = |x: u32, _: u32| [0, 0x8000_4020, 0xff30_60c0, 0][x as usize % 4];
    let _held = [
        texture(&gpu, &textures, scene, [16, 8], 28, picture),
        texture(&gpu, &textures, over, [16, 8], 29, interface),
        texture(&gpu, &textures, large, [32, 24], 24, |x, y| 3 << 30 | x * 33 | y * 40 << 10 | 1023 << 20),
    ];
    // SAFETY: pictures of the test's, there for the calls.
    let show = |planes: &[Plane]| unsafe { screen.show(planes.len() as u32, planes.as_ptr()) };
    show(&[plane(&scene, 0), plane(&over, 0)]);
    show(&[plane(&scene, 0)]);
    show(&[plane(&large, 0)]);
    show(&[plane(&unknown, 0)]);
    show(&[]);
    let shots = lock(&every.0);
    let kinds: Vec<_> = shots.iter().map(|s| (s.size, s.format, s.white)).collect();
    let (eights, tens) = (DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM);
    assert_eq!(kinds, [([16, 8], eights, 0.0), ([16, 8], eights, 0.0), ([32, 24], tens, 0.0)], "{}", screen.line());
    for (x, y) in (0..16).flat_map(|x| (0..8).map(move |y| (x, y))) {
        let (under, i) = (eight(picture(x, y)), interface(x, y));
        let left = 1.0 - f64::from(i >> 24) / 255.0;
        let mut want = under;
        want.iter_mut().zip(eight(i)).for_each(|(u, i)| *u = (f64::from(*u) * left).round() as i32 + i);
        assert!(near(eight(at(&shots[0], x, y)), want, 1), "{x} {y}: {:x?} for {want:x?}", at(&shots[0], x, y));
        assert_eq!(at(&shots[1], x, y), picture(x, y), "{x} {y}");
    }
    assert_eq!(ten(at(&shots[2], 31, 23)), [31 * 33, 23 * 40, 1023]);
    // As a picture of eight bits a colour.
    let rows = plain(&shots[2]).unwrap();
    let i = shots[2].pitch * 23 + 4 * 31;
    assert_eq!(rows[i..i + 4], [255, (23.0 * 40.0 / 1023.0 * 255.0f64).round() as u8, 255, 255]);
    drop(shots);
    // Panels of ours lie over both, texel for texel, each picture with its own; what goes beyond the picture is not seen.
    for _ in 0..12 {
        show(&[plane(&scene, 0), plane(&over, 0)]);
    }
    let shots = lock(&every.0);
    for (i, shot) in shots.iter().enumerate().skip(3) {
        // (That many pictures of this size came before: two, and those of this loop.)
        let n = (i as u32 - 1) / 4 * 4;
        for (x, y) in (0..16).flat_map(|x| (0..8).map(move |y| (x, y))) {
            let mut want = eight(at(&shots[0], x, y));
            for (from, size) in [([3, 1], [5, 3]), ([12, 6], [8, 8])] {
                let Some([px, py]) = x.checked_sub(from[0]).zip(y.checked_sub(from[1])).map(|(x, y)| [x, y]).filter(|p| p[0] < size[0] && p[1] < size[1]) else { continue };
                let t = panel(from, size, n).texels[(py * size[0] + px) as usize];
                let left = 1.0 - f64::from(t >> 24) / 255.0;
                let over = [t >> 16 & 255, t >> 8 & 255, t & 255].map(|c| c as i32);
                want.iter_mut().zip(over).for_each(|(w, o)| *w = (f64::from(*w) * left).round() as i32 + o);
            }
            assert!(near(eight(at(shot, x, y)), want, 1), "picture {i}, {x} {y}: {:x} for {want:x?}", at(shot, x, y));
        }
    }
    let sheets = lock(&screen.0).sheets.len();
    assert!(sheets <= 2 * IN_THE_AIR, "{sheets} sheets");
    let line = screen.line();
    assert!(line.contains("15 frames shown, 13 with something laid over") && line.contains("16x8 of format 28"), "{line}");
    assert!(line.contains("nothing was drawn into its picture\": 1"), "{line}");
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn presents_go_round_with_few_lists_and_let_go_of_what_they_showed() {
    let Some(gpu) = Gpu::get() else { return };
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures.clone(), Box::new(Never), hidden, |_| Vec::new()).unwrap();
    let (first, second) = (0x100usize, 0x200usize);
    let one = texture(&gpu, &textures, first, [64, 32], 28, |x, y| x * y);
    let two = texture(&gpu, &textures, second, [64, 32], 28, |x, _| x);
    let before = (Arc::strong_count(&one), Arc::strong_count(&two));
    // SAFETY: as above.
    let show = |object: &usize| unsafe { screen.show(1, &raw const *Box::leak(Box::new(plane(object, 0)))) };
    show(&first);
    assert_eq!(Arc::strong_count(&one), before.0 + 1, "the list still reads it, as far as anybody knows");
    for _ in 0..4 * IN_THE_AIR {
        show(&second);
    }
    let s = &mut *lock(&screen.0);
    assert!(s.air.all.len() <= IN_THE_AIR && s.shown == 4 * IN_THE_AIR as u64 + 1, "{} lists, {:?}", s.air.all.len(), s.whys);
    s.air.settle(&s.queue).unwrap();
    assert!(Arc::strong_count(&two) <= before.1 + IN_THE_AIR);
    assert_eq!(Arc::strong_count(&one), before.0, "its list ran, and was used again");
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn a_list_that_never_went_to_the_card_begins_again() {
    let Some(gpu) = Gpu::get() else { return };
    for kind in [D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_TYPE_COMPUTE] {
        // SAFETY: a plain creation.
        let queue = unsafe { gpu.device.CreateCommandQueue::<ID3D12CommandQueue>(&D3D12_COMMAND_QUEUE_DESC { Type: kind, ..Default::default() }) }.unwrap();
        let mut air = Air::of(&gpu.device, kind).unwrap();
        // Two frames fail after theirs was begun, one goes to the card, one more fails, and the next goes again.
        for flies in [false, false, true, false, true] {
            let i = air.open(&gpu.device).unwrap();
            if flies {
                air.fly(i, &queue).unwrap();
                air.wait(air.n).unwrap();
            }
        }
        assert_eq!((air.all.len(), air.n), (1, 2), "{kind:?}");
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// The player changes how many are made while the game runs.
#[test]
fn generated_pictures_have_a_queue_of_their_own_from_two_to_a_frame_on() {
    use super::super::generate::Generator::{Dlss, Fsr};
    let Some(gpu) = Gpu::get() else { return };
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures, Box::new(Never), hidden, |_| Vec::new()).unwrap();
    let mut s = lock(&screen.0);
    for (by, each, own) in [(Dlss, 1, false), (Dlss, 2, true), (Dlss, 3, true), (Dlss, 1, false), (Dlss, 2, true), (Fsr, 2, false), (Dlss, 1, false)] {
        // Pictures of the last ones are still on their way, and come in a while.
        // SAFETY: a plain creation.
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        let theirs = s.beside.as_mut().map(|beside| {
            let queue = beside.held_up(&gpu.device, &gate);
            (queue, beside.made().fence.clone(), beside.made().n)
        });
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(30));
                // SAFETY: a fence of the test's.
                unsafe { gate.Signal(1) }.unwrap();
            });
            s.has_beside(by, each).unwrap();
            if let Some((_queue, fence, n)) = theirs.filter(|_| !own) {
                // SAFETY: a plain query.
                assert!(unsafe { fence.GetCompletedValue() } >= n, "{by} {each}: its queue went before the card was through with it");
            }
        });
        assert_eq!((s.beside.is_some(), s.generated.waits_longer()), (own, own), "{by} {each}");
    }
    drop(s);
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// An overlay, say, that keeps the window's buffers when they go: other ones are to be seen all the same.
#[test]
fn a_window_whose_old_buffers_somebody_holds_shows_new_ones() {
    // (The same one each time it is asked for, as the game's is.)
    fn the_window(size: [u32; 2]) -> Option<usize> {
        static ONE: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
        *ONE.get_or_init(|| hidden(size))
    }
    let Some(gpu) = Gpu::get() else { return };
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures.clone(), Box::new(Never), the_window, |_| Vec::new()).unwrap();
    let scene = 0x100usize;
    let _held = texture(&gpu, &textures, scene, [64, 32], 28, |x, y| 0xff00_0000 | x | y << 8);
    // SAFETY: a picture of the test's, there for the calls.
    let show = || (0..5).for_each(|_| unsafe { screen.show(1, &plane(&scene, 0)) });
    let anew = || {
        let mut s = lock(&screen.0);
        s.settle().unwrap();
        s.let_go();
    };
    let state = || {
        let s = lock(&screen.0);
        (s.chain.as_ref().map(|c| (c._lies.is_some(), c.size, c.presents.get())), s.whys.clone())
    };
    show();
    assert_eq!(state(), (Some((false, [64, 32], 5)), Default::default()));
    let somebody = lock(&screen.0).chain.as_ref().unwrap().swap.clone();
    anew();
    show();
    assert_eq!(state(), (Some((true, [64, 32], 5)), Default::default()), "they lie on it");
    // Once more, and when the others are gone it has its own again.
    anew();
    show();
    assert_eq!(state(), (Some((true, [64, 32], 5)), Default::default()));
    drop(somebody);
    anew();
    show();
    assert_eq!(state(), (Some((false, [64, 32], 5)), Default::default()));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// The present's draw into a target of the test's own, which is read back.
fn drawn(gpu: &Gpu, pass: &mut Pass, size: [u32; 2], format: DXGI_FORMAT, white: f32, under: &Tex, bright: bool, over: Option<&Tex>) -> Shot {
    drawn_on(gpu, pass, Canvas::of(size, None), format, white, under, bright, over, 0, true)
}

#[allow(clippy::too_many_arguments)]
fn drawn_on(
    gpu: &Gpu, pass: &mut Pass, canvas: Canvas, format: DXGI_FORMAT, white: f32, under: &Tex, bright: bool, over: Option<&Tex>, divider: u32, shown: bool,
) -> Shot {
    let laid = Laid {
        under: Part { texture: &under.resource, format: DXGI_FORMAT(under.format as i32), bright },
        over: over.map(|o| Part { texture: &o.resource, format: DXGI_FORMAT(o.format as i32), bright: false }),
        moves: None,
        bars: 0.0,
        white,
    };
    drawn_laid(gpu, pass, canvas, format, [under.title.width as u32, under.title.height], &laid, divider, shown)
}

/// The same of what is not the title's.
#[allow(clippy::too_many_arguments)]
pub(super) fn drawn_laid(gpu: &Gpu, pass: &mut Pass, canvas: Canvas, format: DXGI_FORMAT, picture: [u32; 2], laid: &Laid, divider: u32, shown: bool) -> Shot {
    let (size, white) = (canvas.size, laid.white);
    // SAFETY: a target of the test's with its view; lists run before anything goes.
    unsafe {
        let desc = D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: size[0].into(),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let device: ID3D12Device10 = gpu.device.cast().unwrap();
        let mut target: Option<ID3D12Resource> = None;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        device
            .CreateCommittedResource3(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_BARRIER_LAYOUT_RENDER_TARGET, None, None, None, &mut target)
            .unwrap();
        let target = target.unwrap();
        let views = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default() };
        let views: ID3D12DescriptorHeap = gpu.device.CreateDescriptorHeap(&views).unwrap();
        let view = views.GetCPUDescriptorHandleForHeapStart();
        gpu.device.CreateRenderTargetView(&target, None, view);
        let mut read = None;
        let mut sheets = Vec::new();
        let line = comparison(&mut None, canvas, divider);
        gpu.run(|l| {
            pass.draw(&gpu.device, l, 0, view, canvas, picture, format, laid, shown).unwrap();
            if shown && let Some(pane) = &line {
                let at = Sheet::of(&mut sheets, &gpu.device, pane, 0).unwrap();
                pass.lay(&gpu.device, l, format, pane, at, white).unwrap();
            }
            barrier(l, &target, Use::Target, Use::CopiedFrom);
            read = Some(read_back(&gpu.device, l, &target).unwrap());
        });
        let (bytes, rows) = read.unwrap();
        Shot { size, format, pitch: rows.RowPitch as usize, rows: mapped(&bytes).unwrap(), white }
    }
}

pub(super) const PLAIN: Wanted = Wanted { exposure: 0.0, warmth: 0.0, lift: 0.0, scale: 1.0, at_edge: false, radar: true };

#[test]
fn the_comparison_is_drawn_only_on_the_display_target() {
    let Some(gpu) = Gpu::get() else { return };
    let textures = Textures::new(&gpu.device).unwrap();
    let canvas = Canvas { size: [24, 12], at: [4, 2], picture: [16, 8] };
    let under = texture(&gpu, &textures, 0x100, canvas.picture, 28, |_, _| 0xff00_0000);
    let mut pass = Pass::new(&gpu.device).unwrap();
    pass.wanted = || PLAIN;
    for (format, white) in [(DXGI_FORMAT_R8G8B8A8_UNORM, 0.0), (DXGI_FORMAT_R10G10B10A2_UNORM, 100.0)] {
        for (edge, shown) in [(8, true), (8, false), (0, true)] {
            let shot = drawn_on(&gpu, &mut pass, canvas, format, white, &under, false, None, edge, shown);
            for y in 0..12 {
                for x in 0..24 {
                    let line = shown && edge == 8 && (11..13).contains(&x) && (2..10).contains(&y);
                    let pixel = at(&shot, x, y);
                    let (rgb, level) = if white > 0.0 { (ten(pixel), 520) } else { (eight(pixel), 255) };
                    assert!(near(rgb, [if line { level } else { 0 }; 3], 1), "{x},{y} {rgb:?} edge={edge} shown={shown}");
                }
            }
        }
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// The radar's corner gets smaller, larger or goes to the edge; the rest of the interface stays where it is.
#[test]
fn the_radar_has_a_size_and_a_place_of_its_own() {
    let Some(gpu) = Gpu::get() else { return };
    const PLANE: [u32; 2] = [64, 36];
    const RADAR: u32 = 0xff20_c040;
    const REST: u32 = 0xff80_1010;
    let textures = Textures::new(&gpu.device).unwrap();
    // The radar fills x 2..10, y 29..34; something else is in the upper right corner.
    let interface = |x: u32, y: u32| match (x, y) {
        (2..10, 29..34) => RADAR,
        (56.., ..8) => REST,
        _ => 0,
    };
    let under = texture(&gpu, &textures, 0x100, PLANE, 28, |_, _| 0xff00_0000);
    let wide = texture(&gpu, &textures, 0x300, [64, 24], 28, |_, _| 0xff00_0000);
    let over = texture(&gpu, &textures, 0x200, PLANE, 28, interface);
    let mut pass = Pass::new(&gpu.device).unwrap();
    let mut look = |under: &Tex, size: [u32; 2], wanted: fn() -> Wanted| {
        pass.wanted = wanted;
        drawn(&gpu, &mut pass, size, DXGI_FORMAT_R8G8B8A8_UNORM, 0.0, under, false, Some(&over))
    };
    let count = |s: &Shot, c: u32| (0..s.size[0]).flat_map(|x| (0..s.size[1]).map(move |y| (x, y))).filter(|&(x, y)| at(s, x, y) == c).count();
    let shot = look(&under, PLANE, || PLAIN);
    assert_eq!((count(&shot, RADAR), count(&shot, REST)), (40, 64));
    // Half as large, from the lower left corner: x 1..5, y 32.5..35.
    let shot = look(&under, PLANE, || Wanted { scale: 0.5, ..PLAIN });
    assert_eq!((at(&shot, 2, 34), at(&shot, 6, 33), at(&shot, 3, 30)), (RADAR, 0xff00_0000, 0xff00_0000));
    assert_eq!(count(&shot, REST), 64);
    // Half as large again: x 3..15, y 25.5..33.
    let shot = look(&under, PLANE, || Wanted { scale: 1.5, ..PLAIN });
    assert_eq!((at(&shot, 13, 27), at(&shot, 13, 31), at(&shot, 1, 30), count(&shot, REST)), (RADAR, RADAR, 0xff00_0000, 64));
    // No radar: a menu may have something there.
    let shot = look(&under, PLANE, || Wanted { scale: 1.5, radar: false, ..PLAIN });
    assert_eq!(count(&shot, RADAR), 40);
    // On a wider picture the interface keeps its shape in the middle, and the radar goes to the edge if it is to.
    let shot = look(&wide, [64, 24], || PLAIN);
    assert_eq!((at(&shot, 14, 21), at(&shot, 4, 21), at(&shot, 50, 2), at(&shot, 60, 2)), (RADAR, 0xff00_0000, REST, 0xff00_0000));
    let shot = look(&wide, [64, 24], || Wanted { at_edge: true, ..PLAIN });
    assert_eq!((at(&shot, 14, 21), at(&shot, 4, 21), at(&shot, 50, 2)), (0xff00_0000, RADAR, REST));
    // In a car it is wider, x 1..15, y 27..35, and all of it goes along.
    let wider = texture(&gpu, &textures, 0x400, PLANE, 28, |x, y| if (1..15).contains(&x) && (27..35).contains(&y) { RADAR } else { 0 });
    pass.wanted = || Wanted { scale: 0.5, ..PLAIN };
    let shot = drawn(&gpu, &mut pass, PLANE, DXGI_FORMAT_R8G8B8A8_UNORM, 0.0, &under, false, Some(&wider));
    assert_eq!((at(&shot, 6, 33), at(&shot, 8, 33), at(&shot, 13, 33), at(&shot, 14, 27), at(&shot, 2, 27)), (RADAR, 0xff00_0000, 0xff00_0000, 0xff00_0000, 0xff00_0000));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// A window of another shape has black beside the picture, which stays as it is, and the interface lies on it as before.
#[test]
fn a_canvas_has_black_around_the_picture() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [16, 8];
    let textures = Textures::new(&gpu.device).unwrap();
    let picture = |x: u32, y: u32| 0xff00_0040 | x * 15 << 8 | y * 30 << 16;
    let under = texture(&gpu, &textures, 0x100, SIZE, 28, picture);
    let over = texture(&gpu, &textures, 0x200, SIZE, 28, |x, _| if x == 3 { 0xff30_60c0 } else { 0 });
    let mut pass = Pass::new(&gpu.device).unwrap();
    pass.wanted = || PLAIN;
    let canvas = Canvas { size: [24, 12], at: [4, 2], picture: SIZE };
    let shot = drawn_on(&gpu, &mut pass, canvas, DXGI_FORMAT_R8G8B8A8_UNORM, 0.0, &under, false, Some(&over), 0, true);
    for (x, y) in (0..24).flat_map(|x| (0..12).map(move |y| (x, y))) {
        let want = match (x, y) {
            (7, 2..10) => 0xff30_60c0,
            (4..20, 2..10) => picture(x - 4, y - 2),
            _ => 0xff00_0000,
        };
        assert_eq!(at(&shot, x, y), want, "{x} {y}");
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// What a generator moves into the engine's bars is not seen, and the texts that lie there are.
#[test]
fn a_generated_picture_is_black_where_the_bars_are() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [64, 36];
    let textures = Textures::new(&gpu.device).unwrap();
    let under = texture(&gpu, &textures, 0x100, SIZE, 28, |_, _| 0xff20_4060);
    let over = texture(&gpu, &textures, 0x200, SIZE, 28, |x, y| if (x, y) == (3, 35) { 0xffff_ffff } else { 0 });
    let mut pass = Pass::new(&gpu.device).unwrap();
    pass.wanted = || PLAIN;
    let part = |t: &Tex| Part { texture: unsafe { std::mem::transmute::<&ID3D12Resource, &'static ID3D12Resource>(&t.resource) }, format: DXGI_FORMAT(28), bright: false };
    for bars in [0.0, 1.0 / 18.0] {
        let laid = Laid { under: part(&under), over: Some(part(&over)), moves: None, bars, white: 0.0 };
        let shot = drawn_laid(&gpu, &mut pass, Canvas::of(SIZE, None), DXGI_FORMAT_R8G8B8A8_UNORM, SIZE, &laid, 0, true);
        let edge = if bars > 0.0 { 0xff00_0000 } else { 0xff20_4060 };
        assert_eq!([0, 1, 2, 18, 33, 34, 35].map(|y| at(&shot, 9, y)), [edge, edge, 0xff20_4060, 0xff20_4060, 0xff20_4060, edge, edge]);
        assert_eq!(at(&shot, 3, 35), 0xffff_ffff, "a text in them");
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// A larger picture than the window is for: a pixel is the mean of what is under it, as light.
#[test]
fn a_larger_picture_is_brought_to_the_window_as_light() {
    let Some(gpu) = Gpu::get() else { return };
    let textures = Textures::new(&gpu.device).unwrap();
    // Black and white in turn; the last columns are one colour.
    let under = texture(&gpu, &textures, 0x100, [24, 12], 28, |x, y| if x >= 18 { 0xff40_8020 } else { [0xff00_0000, 0xffff_ffff][(x + y) as usize % 2] });
    let mut pass = Pass::new(&gpu.device).unwrap();
    pass.wanted = || PLAIN;
    let mut look = |size| drawn(&gpu, &mut pass, size, DXGI_FORMAT_R8G8B8A8_UNORM, 0.0, &under, false, None);
    // Half of the light is 186 of 255, not 128.
    let half = look([12, 6]);
    assert!(near(eight(at(&half, 3, 3)), [186; 3], 1) && at(&half, 11, 5) == 0xff40_8020, "{:x}", at(&half, 3, 3));
    // One and a half: the corner has all of one texel, half of two and a quarter of one.
    let part = look([16, 8]);
    let light = |of: f64| (of.powf(1.0 / 2.2) * 255.0).round() as i32;
    assert!(near(eight(at(&part, 0, 0)), [light(1.0 / 2.25); 3], 1) && at(&part, 15, 7) == 0xff40_8020, "{:x}", at(&part, 0, 0));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// The picture gets brighter as light does, on either kind of screen, and what lies over it stays as it is.
#[test]
fn the_picture_is_brighter_under_the_interface() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [16, 4];
    let textures = Textures::new(&gpu.device).unwrap();
    let grey = |x: u32, _: u32| 0xff00_0000 | (x * 16) * 0x01_0101;
    let under = texture(&gpu, &textures, 0x100, SIZE, 28, grey);
    let over = texture(&gpu, &textures, 0x200, SIZE, 28, |_, y| if y == 0 { 0xff30_60c0 } else { 0 });
    let mut pass = Pass::new(&gpu.device).unwrap();
    pass.wanted = || Wanted { exposure: 1.0, ..PLAIN };
    let shot = drawn(&gpu, &mut pass, SIZE, DXGI_FORMAT_R8G8B8A8_UNORM, 0.0, &under, false, Some(&over));
    for x in 0..16 {
        let want = ((f64::from(x * 16) / 255.0).powf(2.2) * 2.0).min(1.0).powf(1.0 / 2.2) * 255.0;
        assert!(near(eight(at(&shot, x, 2)), [want.round() as i32; 3], 1), "{x}: {:x} for {want}", at(&shot, x, 2));
        assert_eq!(at(&shot, x, 0), 0xff30_60c0, "the interface");
    }
    // White of 100 nits is one of 200.
    let ten_bits = DXGI_FORMAT_R10G10B10A2_UNORM;
    let shot = drawn(&gpu, &mut pass, SIZE, ten_bits, 100.0, &over, false, None);
    let mut twice = Pass::new(&gpu.device).unwrap();
    twice.wanted = || PLAIN;
    let want = drawn(&gpu, &mut twice, SIZE, ten_bits, 200.0, &over, false, None);
    assert!(near(ten(at(&shot, 3, 0)), ten(at(&want, 3, 0)), 1), "{:?} for {:?}", ten(at(&shot, 3, 0)), ten(at(&want, 3, 0)));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// A cooler picture loses its yellow, a warmer one gets some; grey stays as bright, on either kind of screen, and what lies over it as it is.
#[test]
fn the_picture_is_cooler_or_warmer_under_the_interface() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [16, 4];
    let textures = Textures::new(&gpu.device).unwrap();
    let under = texture(&gpu, &textures, 0x100, SIZE, 28, |x: u32, _: u32| 0xff00_0000 | (x * 12) * 0x01_0101);
    let over = texture(&gpu, &textures, 0x200, SIZE, 28, |_, y| if y == 0 { 0xff30_60c0 } else { 0 });
    let mut pass = Pass::new(&gpu.device).unwrap();
    for (wanted, warmth) in [((|| Wanted { warmth: -1.0, ..PLAIN }) as fn() -> Wanted, -1.0), (|| Wanted { warmth: 0.5, ..PLAIN }, 0.5)] {
        pass.wanted = wanted;
        let shot = drawn(&gpu, &mut pass, SIZE, DXGI_FORMAT_R8G8B8A8_UNORM, 0.0, &under, false, Some(&over));
        let tint = Wanted { warmth, ..PLAIN }.tint(false).map(f64::from);
        let weighed = tint[0] * 0.2126 + tint[1] * 0.7152 + tint[2] * 0.0722;
        assert!((weighed - 1.0).abs() < 1e-5 && (tint[2] > tint[0]) == (warmth < 0.0), "{tint:?}");
        for x in 0..16 {
            let light = (f64::from(x * 12) / 255.0).powf(2.2);
            let want = tint.map(|t| ((light * t).min(1.0).powf(1.0 / 2.2) * 255.0).round() as i32);
            assert!(near(eight(at(&shot, x, 2)), want, 1), "{x}: {:x} for {want:?}", at(&shot, x, 2));
            assert_eq!(at(&shot, x, 0), 0xff30_60c0, "the interface");
        }
    }
    // In HDR: white of 100 nits has less red and more blue than before.
    let white = texture(&gpu, &textures, 0x300, SIZE, 28, |_, _| 0xffff_ffff);
    let ten_bits = DXGI_FORMAT_R10G10B10A2_UNORM;
    let mut shown = |wanted: fn() -> Wanted| {
        pass.wanted = wanted;
        ten(at(&drawn(&gpu, &mut pass, SIZE, ten_bits, 100.0, &white, false, None), 3, 1))
    };
    let [plain, cool] = [shown(|| PLAIN), shown(|| Wanted { warmth: -1.0, ..PLAIN })];
    assert!(cool[0] < plain[0] - 10 && cool[2] > plain[2] + 10, "{plain:?} {cool:?}");
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// Dark parts get lighter and bright ones do not, nor does the interface, nor anything on a screen in HDR.
#[test]
fn dark_parts_of_the_picture_are_lifted() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [16, 4];
    let textures = Textures::new(&gpu.device).unwrap();
    let under = texture(&gpu, &textures, 0x100, SIZE, 28, |x: u32, _: u32| 0xff00_0000 | (x * 16) * 0x01_0101);
    let over = texture(&gpu, &textures, 0x200, SIZE, 28, |_, y| if y == 0 { 0xff00_0000 } else { 0 });
    let mut pass = Pass::new(&gpu.device).unwrap();
    pass.wanted = || Wanted { lift: 0.3, ..PLAIN };
    let shot = drawn(&gpu, &mut pass, SIZE, DXGI_FORMAT_R8G8B8A8_UNORM, 0.0, &under, false, Some(&over));
    for x in 0..16 {
        let had = f64::from(x * 16) / 255.0;
        let want = (had + 0.3 * (1.0 - 2.0 * had).max(0.0).powi(2)) * 255.0;
        assert!(near(eight(at(&shot, x, 2)), [want.round() as i32; 3], 1), "{x}: {:x} for {want}", at(&shot, x, 2));
        assert_eq!(at(&shot, x, 0), 0xff00_0000, "the interface");
    }
    let mut plain = Pass::new(&gpu.device).unwrap();
    plain.wanted = || PLAIN;
    let ten_bits = DXGI_FORMAT_R10G10B10A2_UNORM;
    let [bright, want] = [&mut pass, &mut plain].map(|p| drawn(&gpu, p, SIZE, ten_bits, 100.0, &under, false, None));
    assert_eq!(bright.rows, want.rows);
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// On a screen in HDR: the engine's picture is made for it, the interface is not.
#[test]
fn an_interface_for_an_ordinary_screen_is_brought_to_a_bright_one() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [16, 4];
    const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R10G10B10A2_UNORM;
    let textures = Textures::new(&gpu.device).unwrap();
    let scene = |x: u32, y: u32| 3 << 30 | x * 60 | y * 200 << 10 | 700 << 20;
    // White, grey, colours; one that covers half of what is under it, one that is not there.
    let colours = [0xffff_ffffu32, 0xff80_8080, 0xff10_90e0, 0xffff_0000, 0x8040_2010, 0];
    let under = texture(&gpu, &textures, 0x100, SIZE, 24, scene);
    let over = texture(&gpu, &textures, 0x200, SIZE, 28, |x, _| *colours.get(x as usize).unwrap_or(&0));
    let mut pass = Pass::new(&gpu.device).unwrap();
    // SAFETY: a target of the test's with its view; lists run before anything goes.
    let mut drawn = |white: f32, under: &Tex, bright: bool, over: Option<&Tex>| unsafe {
        let desc = D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: SIZE[0].into(),
            Height: SIZE[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let device: ID3D12Device10 = gpu.device.cast().unwrap();
        let mut target: Option<ID3D12Resource> = None;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        device
            .CreateCommittedResource3(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_BARRIER_LAYOUT_RENDER_TARGET, None, None, None, &mut target)
            .unwrap();
        let target = target.unwrap();
        let views = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default() };
        let views: ID3D12DescriptorHeap = gpu.device.CreateDescriptorHeap(&views).unwrap();
        let view = views.GetCPUDescriptorHandleForHeapStart();
        gpu.device.CreateRenderTargetView(&target, None, view);
        let mut read = None;
        gpu.run(|l| {
            let part = |t: &'static ID3D12Resource, format: u32, bright| Part { texture: t, format: DXGI_FORMAT(format as i32), bright };
            // (They outlive the call.)
            let lent = |t: &Tex| std::mem::transmute::<&ID3D12Resource, &'static ID3D12Resource>(&t.resource);
            let laid = Laid { under: part(lent(under), under.format, bright), over: over.map(|o| part(lent(o), o.format, false)), moves: None, bars: 0.0, white };
            pass.draw(&gpu.device, l, 0, view, Canvas::of(SIZE, None), SIZE, FORMAT, &laid, true).unwrap();
            barrier(l, &target, Use::Target, Use::CopiedFrom);
            read = Some(read_back(&gpu.device, l, &target).unwrap());
        });
        let (bytes, rows) = read.unwrap();
        Shot { size: SIZE, format: FORMAT, pitch: rows.RowPitch as usize, rows: mapped(&bytes).unwrap(), white }
    };
    // 100 nits are 0.50808 of the scale, in every colour.
    let shot = drawn(100.0, &under, true, Some(&over));
    assert_eq!(ten(at(&shot, 0, 0)), [520; 3], "white");
    // Seen as an ordinary screen shows it, the interface has its own colours again, and the picture is as it was where nothing covers it.
    let seen = plain_up_to(&shot, 1.0).unwrap();
    for (x, c) in colours.iter().enumerate().take(4) {
        let there = u32::from_le_bytes(seen[4 * x..4 * x + 4].try_into().unwrap());
        assert!(near(eight(there), eight(*c), 2), "{x}: {there:x} for {c:x}");
    }
    for y in 0..4 {
        assert_eq!(at(&shot, 5, y) & 0x3fff_ffff, scene(5, y) & 0x3fff_ffff);
        assert_eq!(at(&shot, 15, y) & 0x3fff_ffff, scene(15, y) & 0x3fff_ffff);
    }
    // Half a colour over half of what is under it: what it would be alone, as much of it as covers.
    let nits = |c: f64| {
        let p = (c / 10000.0).powf(0.1593017578125);
        ((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p)).powf(78.84375)
    };
    let covers = 128.0 / 255.0;
    let l = [0x10, 0x20, 0x40].map(|c| (f64::from(c) / 128.0).powf(2.2));
    let wide = [[0.6274039, 0.3292830, 0.0433131], [0.0690973, 0.9195404, 0.0113623], [0.0163914, 0.0880133, 0.8955953]]
        .map(|m| m.iter().zip(l).map(|(m, l)| m * l).sum::<f64>());
    let under_it = ten(scene(4, 2));
    let want: [i32; 3] =
        std::array::from_fn(|i| (nits(wide[i] * 100.0) * covers * 1023.0 + f64::from(under_it[i]) * (1.0 - covers)).round() as i32);
    assert!(near(ten(at(&shot, 4, 2)), want, 2), "{:?} for {want:?}", ten(at(&shot, 4, 2)));
    // A picture that is not made for such a screen (its menus while it starts) is brought there as well.
    let shot = drawn(100.0, &over, false, None);
    assert_eq!(ten(at(&shot, 0, 0)), [520; 3]);
    // And on an ordinary screen nothing is done to anything.
    let shot = drawn(0.0, &under, false, None);
    assert_eq!(at(&shot, 7, 3), scene(7, 3));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// The driver's own library makes pictures between ours and the window shows them all, in turn. Only with `HUSTLER_DLSSG=1` (the library stays for the
/// whole process), on a card that has it; `HUSTLER_DLSSG=neural`: of what neural rendering makes of ours; `HUSTLER_DLSSG=fsr`: by AMD's library, from
/// the folder `DARNER_FSR_PATH` names; `HUSTLER_DLSSG=xess`: by Intel's, from the folder `DARNER_XESS_PATH` names, at the window's own present.
#[test]
fn a_library_makes_pictures_between_those_of_a_window() {
    use super::super::{dlss, fsr, generate, neural, nvidia_files};
    let how = std::env::var("HUSTLER_DLSSG").unwrap_or_default();
    let (neural_too, amds) = (how == "neural", how == "fsr");
    let intels = how == "xess";
    if how != "1" && !neural_too && !amds && !intels {
        return;
    }
    const SIZE: [u32; 2] = [1280, 720];
    let gpu = Gpu::get().unwrap();
    if amds {
        fsr::install(&gpu.device);
        generate::ask_generator(Some(2));
    } else if intels {
        xess::install();
        generate::ask_generator(Some(5));
    } else {
        println!("{:?}", dlss::prepare(&gpu.device, &nvidia_files::folders()));
    }
    neural::ask(neural_too);
    generate::ask(std::env::var("HUSTLER_DLSSG_EACH").ok().and_then(|n| n.parse().ok()).unwrap_or(1));
    let each = generate::wanted().unwrap();
    assert!(each > 0);
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures.clone(), Box::new(Never), hidden, |_| Vec::new()).unwrap();
    let make = |object: usize, format, flags| textures.of(object, &[3, 0, 0, 0, SIZE[0], 0, SIZE[1], 1 | 1 << 16, format, 1, 0, 0, flags, 0]).unwrap();
    let (scene, over) = (0x100usize, 0x200usize);
    let _held = [make(scene, 24, 5), make(over, 28, 5)];
    let (depth, vectors) = (make(0x300, 40, 2), make(0x400, 34, 5));
    let show = |planes: &[Plane]| unsafe { screen.show(planes.len() as u32, planes.as_ptr()) };
    let planes = [plane(&scene, 0), plane(&over, 0)];
    for n in 0..40u64 {
        // (Now and then a tick's frame is never drawn, and a menu's have none.)
        if intels && !(20..30).contains(&n) {
            if n % 7 == 3 {
                super::super::reflex::a_tick(false);
            }
            super::super::reflex::a_tick(true);
        }
        // (Ten in the middle are a menu's.)
        if !(20..30).contains(&n) {
            let mut inputs = None;
            gpu.run(|l| inputs = generate::copied(l, &depth, &vectors, generate::tests::SAID_LARGE));
            let mut inputs = inputs.unwrap_or_else(|| panic!("{:?}", generate::wanted()));
            inputs.view = Some(generate::tests::view_at(n as f32 * 0.1));
            if neural_too {
                let mut same = None;
                gpu.run(|l| same = neural::copied(l, &depth, &vectors, generate::tests::SAID_LARGE, Some(&inputs.copies)));
                neural::recorded(1 << 40 | n, same.unwrap());
                neural::ran(1 << 40 | n);
            }
            generate::recorded(1 << 40 | n, inputs);
            generate::ran(1 << 40 | n);
        }
        show(&planes);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let shown = frames::with_generated();
    if intels {
        let s = lock(&screen.0);
        println!("{} of the engine's, {shown:?} shown in the last second; {:?}; {:?}; {}", s.shown, s.whys, s.chain.as_ref().and_then(|c| c.intel.as_ref()).map(xess::Proxy::line), generate::status());
        assert!(s.shown == 40 && s.whys.is_empty() && s.chain.as_ref().is_some_and(|c| c.intel.is_some()), "{:?}", s.whys);
        drop(s);
        let told = super::super::reflex::line();
        println!("{told:?}");
        assert!(told.is_some_and(|l| l.starts_with("XeLL: ") && l.ends_with("; 0 calls refused")));
        // Another one is chosen, and it again: the window's buffers are made anew each time.
        for who in [2, 5, 2, 5] {
            generate::ask_generator(Some(who));
            (0..3).for_each(|_| show(&planes));
            assert_eq!(lock(&screen.0).chain.as_ref().is_some_and(|c| c.intel.is_some()), who == 5);
        }
        // A wider window: black beside the picture, in buffers of another size.
        generate::ask_generator(Some(5));
        lock(&screen.0).inside = Some([1720, 720]);
        for n in 0..12u64 {
            let mut inputs = None;
            gpu.run(|l| inputs = generate::copied(l, &depth, &vectors, generate::tests::SAID_LARGE));
            let mut inputs = inputs.unwrap_or_else(|| panic!("{:?}", generate::wanted()));
            inputs.view = Some(generate::tests::view_at(n as f32 * 0.1));
            generate::recorded(2 << 40 | n, inputs);
            generate::ran(2 << 40 | n);
            show(&planes);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let s = lock(&screen.0);
        let line = s.chain.as_ref().and_then(|c| c.intel.as_ref()).map(xess::Proxy::line);
        println!("with black beside it: {line:?}; {:?}", s.whys);
        drop(s);
        generate::ask(0);
        (0..3).for_each(|_| show(&planes));
        let s = lock(&screen.0);
        assert!(s.whys.is_empty() && s.chain.as_ref().is_some_and(|c| c.intel.is_none()), "{:?}", s.whys);
        drop(s);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
        return;
    }
    let s = lock(&screen.0);
    println!("{} of the engine's, {} made, {shown:?} shown in the last second; {:?}", s.shown, s.generated.made(), s.whys);
    // The first of all and the first after the menu have nothing before them.
    assert_eq!((s.shown, s.generated.made()), (40, 28 * u64::from(each)), "{:?}", s.whys);
    assert!(s.whys.is_empty(), "{:?}", s.whys);
    drop(s);
    if neural_too {
        assert_eq!(neural::tests::state(), ("it works on the picture as shown".to_owned(), 30));
        neural::ask(false);
    }
    println!("{}", generate::status());
    // Off: all of it goes, and frames are shown as they are.
    generate::ask(0);
    show(&planes);
    assert_eq!(lock(&screen.0).generated.made(), 28 * u64::from(each));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// A card that has all it can do, with the processor two frames ahead of it as the engine is: the pictures between two frames come in even steps all the
/// same. `HUSTLER_DLSSG_EACH`: so many to a frame; `HUSTLER_DLSSG_LOAD`: milliseconds of the card's to a frame; `HUSTLER_DLSSG_LONG`: half of them are
/// programs that take so many milliseconds in one piece, as large effects do.
#[test]
#[ignore = "keeps the card busy for some seconds, on one with DLSS frame generation: by name, alone"]
fn generated_pictures_come_evenly_on_a_busy_card() {
    let each = std::env::var("HUSTLER_DLSSG_EACH").ok().and_then(|n| n.parse().ok()).unwrap_or(2);
    busy(&|_| each);
}

/// The player goes from 2x to 3x and back every few frames, on a card that is behind: pictures are on their way each time, on the queue that is left.
#[test]
#[ignore = "keeps the card busy for some seconds, on one with DLSS frame generation: by name, alone"]
fn the_number_of_generated_pictures_changes_while_some_are_on_their_way() {
    busy(&|n| 1 + (n / 7 % 2) as u32);
}

/// `asks`: so many pictures are asked for at each frame.
fn busy(asks: &dyn Fn(u64) -> u32) {
    use super::super::{dlss, nvidia_files};
    // (As the program does: else Windows wakes the thread that shows them every 15.6 ms, and they are left out.)
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(period: u32) -> u32;
    }
    // SAFETY: a plain call.
    assert_eq!(unsafe { timeBeginPeriod(1) }, 0);
    let number = |name: &str, or: u32| std::env::var(name).ok().and_then(|n| n.parse().ok()).unwrap_or(or);
    let (each, load) = (asks(0), f64::from(number("HUSTLER_DLSSG_LOAD", 26)));
    const AHEAD: usize = 2;
    const LISTS: usize = AHEAD + 2;
    let gpu = Gpu::get().unwrap();
    println!("{:?}", dlss::prepare(&gpu.device, &nvidia_files::folders()));
    generate::ask(each);
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures.clone(), Box::new(Never), hidden, |_| Vec::new()).unwrap();
    let make = |object: usize, size: [u32; 2], format, flags| textures.of(object, &[3, 0, 0, 0, size[0], 0, size[1], 1 | 1 << 16, format, 1, 0, 0, flags, 0]).unwrap();
    let (scene, over) = (0x100usize, 0x200usize);
    let _held = [make(scene, [1920, 1080], 28, 5), make(over, [1920, 1080], 28, 5)];
    let (depth, vectors) = (make(0x300, [1280, 720], 40, 2), make(0x400, [1280, 720], 34, 5));
    // The work: copies in the card's own memory, as many as take so long.
    const BYTES: u64 = 64 << 20;
    let [from, to] = [0; 2].map(|_| committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, BYTES, D3D12_RESOURCE_FLAG_NONE));
    let works = |l: &ID3D12GraphicsCommandList7, times: u32| {
        // SAFETY: copies inside both buffers, which live longer than the card has them.
        (0..times).for_each(|_| unsafe { l.CopyBufferRegion(&to, 0, &from, 0, BYTES) });
    };
    let mut takes = 0.0;
    for _ in 0..3 {
        let began = Instant::now();
        gpu.run(|l| works(l, 100));
        takes = began.elapsed().as_secs_f64() * 10.0;
    }
    let long = f64::from(number("HUSTLER_DLSSG_LONG", 5));
    let slow = (long > 0.0).then(|| Slow::new(&gpu, long)).flatten();
    let pieces = if slow.is_some() { (load / 2.0 / long).round().max(1.0) as u32 } else { 0 };
    let times = ((load - f64::from(pieces) * long) / takes).round().max(1.0) as u32;
    // SAFETY: plain creations.
    let (fence, lists): (ID3D12Fence, Vec<(ID3D12CommandAllocator, ID3D12GraphicsCommandList7)>) = unsafe {
        let list = |_| {
            let a: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let l: ID3D12GraphicsCommandList = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &a, None).unwrap();
            l.Close().unwrap();
            (a, l.cast().unwrap())
        };
        (gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap(), (0..LISTS).map(list).collect())
    };
    let began = Instant::now();
    const FRAMES: u64 = 200;
    let (mut changes, mut on_their_way) = (0, 0);
    for n in 0..FRAMES {
        if n > 0 && asks(n) != asks(n - 1) {
            generate::ask(asks(n));
            changes += 1;
        }
        // SAFETY: lists of ours, begun again once the card is through with them.
        let inputs = unsafe {
            if n >= AHEAD as u64 {
                fence.SetEventOnCompletion(n + 1 - AHEAD as u64, Default::default()).unwrap();
            }
            let (a, l) = &lists[n as usize % LISTS];
            a.Reset().unwrap();
            l.Reset(a, None).unwrap();
            works(l, times);
            (0..pieces).for_each(|_| slow.iter().for_each(|s| s.record(l)));
            let inputs = generate::copied(l, &depth, &vectors, generate::tests::SAID_LARGE);
            l.Close().unwrap();
            gpu.queue.ExecuteCommandLists(&[Some(l.cast().unwrap())]);
            gpu.queue.Signal(&fence, n + 1).unwrap();
            inputs
        };
        if let Some(mut inputs) = inputs {
            inputs.view = Some(generate::tests::view_at(n as f32 * 0.1));
            generate::recorded(1 << 40 | n, inputs);
            generate::ran(1 << 40 | n);
        }
        let planes = [plane(&scene, 0), plane(&over, 0)];
        if n > 0 && asks(n) != asks(n - 1) {
            on_their_way += u32::from(lock(&screen.0).makes());
        }
        // SAFETY: pictures of the test's, there for the call.
        unsafe { screen.show(2, planes.as_ptr()) };
        assert_eq!(lock(&screen.0).beside.is_some(), asks(n) > 1, "frame {n}");
    }
    let took = began.elapsed().as_secs_f64() * 1000.0 / FRAMES as f64;
    // (The card may still be at the last of the lists, which go away with this function.)
    // SAFETY: a fence of ours. (Without an event the call itself waits.)
    unsafe { fence.SetEventOnCompletion(FRAMES, Default::default()) }.unwrap();
    let s = lock(&screen.0);
    let mut gaps = s.generated.gaps();
    let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
    let close = gaps.iter().filter(|&&gap| gap < mean / 2.0).count() * 100 / gaps.len();
    gaps.sort_by(f64::total_cmp);
    let at = |part: usize| gaps[(gaps.len() - 1) * part / 100];
    println!(
        "{}x, {times} copies of {takes:.3} ms, a frame every {took:.1} ms: {} pictures {mean:.1} ms apart, 10 % after less than {:.1}, half after {:.1}, 10 % after more than {:.1}, {close} of 100 too close; {} made; {:?}",
        each + 1, gaps.len(), at(10), at(50), at(90), s.generated.made(), s.whys
    );
    println!("{pieces} pieces of {long} ms; the card was late with {}", s.generated.late());
    let said = gpu.complaints();
    assert!(s.whys.is_empty() && said.is_empty(), "{}", said.join(" | "));
    // The first of all and the first after each change have nothing before them.
    let due: u64 = (1..FRAMES).filter(|&n| asks(n) == asks(n - 1)).map(|n| u64::from(asks(n))).sum();
    assert_eq!(s.generated.made(), due);
    if changes > 0 {
        println!("{changes} changes, with pictures on their way at {on_their_way}");
        assert!(on_their_way > changes / 2);
        return;
    }
    // (Half of them, when they went to the card behind the engine's lists; a fifth at 6x, when they were drawn as late as they were shown.)
    assert!(close <= 10 && gaps.len() as f64 > 0.8 * s.generated.made() as f64, "{close} of 100");
}

/// Intel's library after a heavy stretch: once the card has little to do again the frames come as quickly as before it. Its files are those
/// `DARNER_XESS_PATH` names; `HUSTLER_XESS_LOAD` and `HUSTLER_XESS_HEAVY`: milliseconds of the card's to a frame, before and after and in between.
/// `HUSTLER_XESS_TICK` and `HUSTLER_XESS_DRAW`: the processor's, on the tick's thread and on the one that draws; `HUSTLER_XESS_QUEUE`: so many ticks may
/// wait to be drawn; `HUSTLER_XESS_AHEAD`: so many frames the card may be behind. (On a hidden window: what a screen with a changing refresh does isn't in it.)
#[test]
#[ignore = "keeps the card busy for some seconds, with Intel's files: by name, alone"]
fn intels_pictures_are_quick_again_after_a_heavy_stretch() {
    let number = |name: &str, or: u32| std::env::var(name).ok().and_then(|n| n.parse().ok()).unwrap_or(or);
    let (light, heavy) = (f64::from(number("HUSTLER_XESS_LOAD", 15)), f64::from(number("HUSTLER_XESS_HEAVY", 45)));
    let (ahead, queue, tick, draw) = (number("HUSTLER_XESS_AHEAD", 2) as usize, number("HUSTLER_XESS_QUEUE", 1) as usize, number("HUSTLER_XESS_TICK", 8), number("HUSTLER_XESS_DRAW", 8));
    let works = |ms: u32| {
        let began = Instant::now();
        while began.elapsed().as_millis() < ms.into() {
            std::hint::spin_loop();
        }
    };
    let gpu = Gpu::get().unwrap();
    xess::install();
    generate::ask_generator(Some(5));
    generate::ask(1);
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures.clone(), Box::new(Never), hidden, |_| Vec::new()).unwrap();
    let make = |object: usize, size: [u32; 2], format, flags| textures.of(object, &[3, 0, 0, 0, size[0], 0, size[1], 1 | 1 << 16, format, 1, 0, 0, flags, 0]).unwrap();
    let (scene, over) = (0x100usize, 0x200usize);
    let _held = [make(scene, [1920, 1080], 28, 5), make(over, [1920, 1080], 28, 5)];
    let (depth, vectors) = (make(0x300, [1280, 720], 40, 2), make(0x400, [1280, 720], 34, 5));
    let slow = Slow::new(&gpu, 5.0).expect("a compiler");
    // SAFETY: plain creations.
    let (fence, lists): (ID3D12Fence, Vec<(ID3D12CommandAllocator, ID3D12GraphicsCommandList7)>) = unsafe {
        let list = |_| {
            let a: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let l: ID3D12GraphicsCommandList = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &a, None).unwrap();
            l.Close().unwrap();
            (a, l.cast().unwrap())
        };
        (gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap(), (0..ahead + 2).map(list).collect())
    };
    const FRAMES: u64 = 420;
    const HEAVY: std::ops::Range<u64> = 120..150;
    // (The engine's ticks are of another thread, so many frames before the one that draws.)
    let (posts, comes) = std::sync::mpsc::sync_channel(queue);
    let ticks = std::thread::spawn(move || {
        for _ in 0..FRAMES {
            super::super::reflex::a_tick_posts(true, || works(tick));
            posts.send(()).unwrap();
        }
    });
    let (mut at, mut each) = (Instant::now(), Vec::new());
    for n in 0..FRAMES {
        comes.recv().unwrap();
        super::super::reflex::a_frame_begins();
        works(draw);
        let load = if HEAVY.contains(&n) { heavy } else { light };
        // SAFETY: lists of ours, begun again once the card is through with them.
        let inputs = unsafe {
            if n >= ahead as u64 {
                fence.SetEventOnCompletion(n + 1 - ahead as u64, Default::default()).unwrap();
            }
            let (a, l) = &lists[n as usize % (ahead + 2)];
            a.Reset().unwrap();
            l.Reset(a, None).unwrap();
            (0..(load / 5.0).round() as u32).for_each(|_| slow.record(l));
            let inputs = generate::copied(l, &depth, &vectors, generate::tests::SAID_LARGE);
            l.Close().unwrap();
            gpu.queue.ExecuteCommandLists(&[Some(l.cast().unwrap())]);
            gpu.queue.Signal(&fence, n + 1).unwrap();
            inputs
        };
        let mut inputs = inputs.unwrap_or_else(|| panic!("{:?}", generate::wanted()));
        inputs.view = Some(generate::tests::view_at(n as f32 * 0.1));
        generate::recorded(1 << 40 | n, inputs);
        generate::ran(1 << 40 | n);
        let planes = [plane(&scene, 0), plane(&over, 0)];
        // SAFETY: pictures of the test's, there for the call.
        unsafe { screen.show(2, planes.as_ptr()) };
        each.push(at.elapsed().as_secs_f64() * 1000.0);
        at = Instant::now();
    }
    // SAFETY: a fence of ours. (Without an event the call itself waits.)
    unsafe { fence.SetEventOnCompletion(FRAMES, Default::default()) }.unwrap();
    ticks.join().unwrap();
    let half = |of: std::ops::Range<usize>| {
        let mut of = each[of].to_vec();
        of.sort_by(f64::total_cmp);
        of[of.len() / 2]
    };
    let s = lock(&screen.0);
    let line = s.chain.as_ref().and_then(|c| c.intel.as_ref()).map(xess::Proxy::line);
    println!("{line:?}; {:?}; {:?}", super::super::reflex::line(), s.whys);
    for (n, of) in each.chunks(20).enumerate() {
        println!("{:>4}: {}", n * 20, of.iter().map(|ms| format!("{ms:.1}")).collect::<Vec<_>>().join(" "));
    }
    let (before, after) = (half(60..120), half(300..420));
    println!("half of the frames took less than {before:.1} ms before it, {:.1} in it, {after:.1} after it", half(130..150));
    assert!(s.whys.is_empty(), "{:?}", s.whys);
    assert!(after < before * 1.15 + 1.0, "{after:.1} ms after it, {before:.1} before");
}

/// One long piece of work for the card.
struct Slow {
    signature: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    into: ID3D12Resource,
    rounds: u32,
}

impl Slow {
    const GROUPS: u32 = 2048;

    /// One that takes `ms`; nothing without a compiler here.
    fn new(gpu: &Gpu, ms: f64) -> Option<Slow> {
        let code = super::super::pipelines::tests::compiled(
            "cs_6_0",
            "[RootSignature(\"UAV(u0), RootConstants(num32BitConstants=1, b0)\")] [numthreads(64, 1, 1)]
            void main(uint3 at : SV_DispatchThreadID) { float x = at.x; for (uint n = 0; n < rounds; ++n) x = sin(x) * 1.7 + n; to.Store(at.x * 4, asuint(x)); }"
                .replacen("[Root", "RWByteAddressBuffer to : register(u0); cbuffer C : register(b0) { uint rounds; }; [Root", 1)
                .as_str(),
        )?;
        let into = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(Self::GROUPS) * 256, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        // SAFETY: plain creations; the program holds its own signature, and lives for the calls.
        let mut slow = unsafe {
            let signature = gpu.device.CreateRootSignature(0, &code).unwrap();
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC { CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() }, ..Default::default() };
            Slow { signature, pipeline: gpu.device.CreateComputePipelineState(&desc).unwrap(), into, rounds: 1000 }
        };
        // (The card needs a moment until it runs at its full clock.)
        for _ in 0..6 {
            let began = Instant::now();
            gpu.run(|l| (0..8).for_each(|_| slow.record(l)));
            let took = began.elapsed().as_secs_f64() * 1000.0 / 8.0;
            slow.rounds = (f64::from(slow.rounds) * (ms / took).clamp(0.1, 10.0)).round().max(1.0) as u32;
        }
        Some(slow)
    }

    fn record(&self, l: &ID3D12GraphicsCommandList7) {
        // SAFETY: an open list; all of it lives longer than the card has it.
        unsafe {
            l.SetComputeRootSignature(&self.signature);
            l.SetPipelineState(&self.pipeline);
            l.SetComputeRootUnorderedAccessView(0, self.into.GetGPUVirtualAddress());
            l.SetComputeRoot32BitConstant(1, self.rounds, 0);
            l.Dispatch(Self::GROUPS, 1, 1);
            l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
        }
    }
}

/// Streamline itself, on a window nobody sees: it makes pictures at our presents, stops and begins again, takes buffers of another size, and once it is
/// left alone the same window shows pictures without it, and our own generator goes on. It stays for the whole process, so this runs by itself:
/// `DARNER_STREAMLINE_DIR` and `DARNER_DLSS_PATH` name the folder with its files, on a card with DLSS frame generation.
#[test]
#[ignore = "loads NVIDIA's Streamline into the process: by name, alone"]
fn streamline_makes_pictures_and_leaves_the_window_to_ours() {
    use super::super::{dlss, nvidia_files};
    darner_core::logging::init();
    // SAFETY: plain questions.
    let card = unsafe { CreateDXGIFactory1::<IDXGIFactory1>().unwrap().EnumAdapters1(0).unwrap().GetDesc1().unwrap() };
    let name = String::from_utf16_lossy(&card.Description).trim_end_matches('\0').to_owned();
    generate::ask(1);
    streamline::tests::in_front();
    streamline::before_device(&card, &name);
    println!("{name}: {}", streamline::status());
    let mut gpu = Gpu::get().unwrap();
    gpu.queue = streamline::device_made(&gpu.device).expect("Streamline's queue");
    // (As at a start: our own NGX comes after its.)
    println!("{:?}", dlss::prepare(&gpu.device, &nvidia_files::folders()));
    let textures = Arc::new(Textures::new(&gpu.device).unwrap());
    let screen = Screen::new(&gpu.device, gpu.queue.clone(), textures.clone(), Box::new(Never), hidden, |_| Vec::new()).unwrap();
    let make = |object: usize, size: [u32; 2], format, flags| textures.of(object, &[3, 0, 0, 0, size[0], 0, size[1], 1 | 1 << 16, format, 1, 0, 0, flags, 0]).unwrap();
    let (scene, over, large) = (0x100usize, 0x200usize, 0x500usize);
    let _held = [make(scene, [1280, 720], 24, 5), make(over, [1280, 720], 28, 5), make(large, [1920, 1080], 24, 5)];
    let (depth, vectors) = (make(0x300, [1280, 720], 40, 2), make(0x400, [1280, 720], 34, 5));
    let mut n = 0u64;
    // How many of so many presents generated.
    let mut goes = |of: &usize, times: u32, world: bool| {
        (0..times).filter(|_| {
            if world {
                let mut inputs = None;
                gpu.run(|l| inputs = generate::copied(l, &depth, &vectors, generate::tests::SAID_LARGE));
                if let Some(mut inputs) = inputs {
                    inputs.view = Some(generate::tests::view_at(n as f32 * 0.1));
                    generate::recorded(1 << 40 | n, inputs);
                    generate::ran(1 << 40 | n);
                }
            }
            n += 1;
            let planes = [plane(of, 0), plane(&over, 0)];
            // SAFETY: pictures of the test's, there for the call.
            unsafe { screen.show(2, planes.as_ptr()) };
            std::thread::sleep(std::time::Duration::from_millis(10));
            streamline::on()
        })
        .count()
    };
    let world = goes(&scene, 70, true);
    println!("in the world: {world} of 70; {:?}; {:?}", streamline::line(), streamline::does());
    let menu = goes(&scene, 5, false);
    generate::ask(0);
    let off = goes(&scene, 5, true);
    generate::ask(1);
    let larger = goes(&large, 20, true);
    println!("menu {menu}, off {off}, larger {larger}; {:?}", streamline::line());
    // A window of another shape: black above and below the picture, then beside it, then none.
    let mut barred = [[1280, 800], [1600, 720], [1280, 720]].map(|inside| {
        lock(&screen.0).inside = Some(inside);
        let on = goes(&scene, 80, true);
        println!("in a window of {inside:?}: {on} of 80; {:?}; {}", streamline::line(), streamline::status());
        on
    });
    barred.sort_unstable();
    let state = || {
        let s = lock(&screen.0);
        (s.chain.as_ref().map(|c| (c.through, c.buffers)), s.generated.made(), s.whys.clone())
    };
    let through = state();
    streamline::retire("the test says so");
    let after = goes(&scene, 20, true);
    let own = state();
    println!("through {through:?}, after it {after}, ours {own:?}, our own way: {:?}", generate::wanted());
    let said = gpu.complaints();
    assert_eq!((through.0, menu, off, after), (Some((true, streamline::BUFFERS)), 0, 0, 0));
    assert!(world >= 60 && larger >= 15 && barred[0] >= 70, "{world} {larger} {barred:?}");
    assert_eq!(own.0, Some((false, BUFFERS)));
    assert!(own.1 > 0 || generate::wanted().is_err(), "ours makes them");
    assert!(own.2.is_empty() && said.is_empty(), "{:?} {}", own.2, said.join(" | "));
}

/// Whoever shows pictures ends the game when the card's device is gone, and only then. (In a process of its own, which ends by it, and on Windows' own
/// software card.)
#[test]
fn the_game_ends_when_the_device_is_gone() {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4};
    const CHILD: &str = "DARNER_TEST_GONE";
    if std::env::var_os(CHILD).is_none() {
        let name = std::thread::current().name().unwrap().to_owned();
        let ended = std::process::Command::new(std::env::current_exe().unwrap()).args([&name, "--exact", "--nocapture"]).env(CHILD, "1").output().unwrap();
        let said = String::from_utf8_lossy(&ended.stdout);
        assert!(said.contains("there: goes on") && !said.contains("gone: goes on"), "{said}");
        assert_eq!(ended.status.code(), Some(0x887A_0005_u32 as i32), "{said}");
        return;
    }
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: plain creations.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
        let soft: IDXGIAdapter = factory.EnumWarpAdapter().unwrap();
        D3D12CreateDevice(&soft, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
    }
    let device = device.unwrap();
    ends_if_gone(&device, "a test's failure");
    println!("there: goes on");
    // SAFETY: a device of this process alone, which has no other use for it.
    unsafe { device.cast::<ID3D12Device5>().unwrap().RemoveDevice() };
    ends_if_gone(&device, "a test's failure");
    println!("gone: goes on");
}

/// And when the window goes on taking pictures of a card that is gone, as Streamline's does: once a list of ours has found that out.
#[test]
fn the_game_ends_though_the_window_takes_pictures_of_a_card_that_is_gone() {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4};
    const CHILD: &str = "DARNER_TEST_GONE_UNSAID";
    if std::env::var_os(CHILD).is_none() {
        let name = std::thread::current().name().unwrap().to_owned();
        let ended = std::process::Command::new(std::env::current_exe().unwrap()).args([&name, "--exact", "--nocapture"]).env(CHILD, "1").output().unwrap();
        let said = String::from_utf8_lossy(&ended.stdout);
        assert!(said.contains("not known yet: goes on") && !said.contains("known: ends not"), "{said}");
        assert_eq!(ended.status.code(), Some(0x887A_0005_u32 as i32), "{said}");
        return;
    }
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: plain creations.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap();
        let soft: IDXGIAdapter = factory.EnumWarpAdapter().unwrap();
        D3D12CreateDevice(&soft, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
    }
    let device = device.unwrap();
    ends_if_stopped(&device);
    // SAFETY: a device of this process alone, which has no other use for it.
    unsafe { device.cast::<ID3D12Device5>().unwrap().RemoveDevice() };
    ends_if_stopped(&device);
    println!("not known yet: goes on");
    super::super::crash::stops();
    ends_if_stopped(&device);
    println!("known: ends not");
}

/// Sky and water by day were one white in the file, though the screen showed them.
#[test]
fn a_bright_picture_keeps_what_is_above_white() {
    let code = |nits: f64| {
        let p = (nits / 10000.0f64).powf(0.1593017578125);
        ((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p)).powf(78.84375)
    };
    let grey = |nits: f64, top: f64| dimmed([code(nits); 3], 100.0, top)[1];
    // (Nothing above white: every one as it is.)
    assert!((grey(100.0, 1.0) - 1.0).abs() < 1e-3 && (grey(300.0, 1.0) - 1.0).abs() < 1e-9);
    // Up to half of white nothing changes, above it brighter stays brighter, and the brightest is white.
    assert!((grey(40.0, 4.0) - grey(40.0, 1.0)).abs() < 1e-9);
    let steps = [50.0, 100.0, 200.0, 300.0, 400.0].map(|nits| grey(nits, 4.0));
    assert!(steps.windows(2).all(|s| s[1] > s[0] + 0.02), "{steps:?}");
    assert!((steps[4] - 1.0).abs() < 1e-3, "{steps:?}");
    // How bright it gets: a tenth of the picture is at four times white; a single texel does not count.
    let shot = |bright: usize| {
        let word = |nits: f64| (0..3).fold(0u32, |w, i| w | ((code(nits) * 1023.0).round() as u32) << (10 * i));
        let rows = (0..34_000).flat_map(|i| word(if i < bright { 400.0 } else { 20.0 }).to_le_bytes()).collect();
        Shot { size: [340, 100], format: DXGI_FORMAT_R10G10B10A2_UNORM, pitch: 4 * 340, rows, white: 100.0 }
    };
    assert!((brightest(&shot(3_400)) - 4.0).abs() < 0.1, "{}", brightest(&shot(3_400)));
    assert_eq!(brightest(&shot(1)), 1.0);
    assert_eq!(brightest(&Shot { white: 0.0, ..shot(3_400) }), 1.0);
}
