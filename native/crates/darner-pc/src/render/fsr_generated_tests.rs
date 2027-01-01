//! What the library gets for a frame: one of our own keeps it. And AMD's, where a folder with it is named.
use std::sync::{Arc, Mutex};

use super::super::super::generate::{self, Copies, plain};
use super::super::super::testgpu::{Gpu, committed};
use super::*;

const OF: For = For { size: [128, 64], format: DXGI_FORMAT_R10G10B10A2_UNORM, render: [64, 32] };

/// What was called, in order: the kind, the frame's number, whether it begins anew.
static CALLS: Mutex<Vec<(u64, u64, bool)>> = Mutex::new(Vec::new());
/// The textures of a frame: which, its format and what it is at.
static TEXTURES: Mutex<Vec<(usize, u32, u32)>> = Mutex::new(Vec::new());
static GONE: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" fn create(to: *mut *mut c_void, desc: *mut Header, _: *const c_void) -> u32 {
    // SAFETY: the chain under test, and the place for the answer.
    unsafe {
        let create = &*desc.cast::<Create>();
        assert_eq!((create.header.kind, create.display, create.render, create.format), (0x2_0001, OF.size, OF.render, 17));
        if create.flags & HDR != 0 {
            return 3;
        }
        let version = &*create.header.next.cast::<Version>();
        assert_eq!((version.header.kind, version.version), (0x2_000E, 0x100_0002));
        let backend = &*version.header.next.cast::<Backend>();
        assert!(backend.header.kind == BACKEND && !backend.device.is_null() && backend.header.next.is_null());
        to.write(0x55 as *mut c_void);
    }
    0
}

unsafe extern "C" fn destroy(context: *mut *mut c_void, _: *const c_void) -> u32 {
    // SAFETY: what was given out above.
    GONE.fetch_add(unsafe { *context } as u64, Relaxed);
    0
}

unsafe extern "C" fn query(_: *mut *mut c_void, _: *mut Header) -> u32 {
    2
}

unsafe extern "C" fn configure(context: *mut *mut c_void, desc: *const Header) -> u32 {
    // SAFETY: a description under test.
    let of = unsafe { &*desc.cast::<Configure>() };
    // SAFETY: what was given out above.
    assert_eq!(unsafe { *context } as usize, 0x55);
    assert!(of.enabled && !of.aside && !of.only_generated && of.without_interface == NONE && of.calls.iter().all(|c| c.is_null()));
    assert_eq!((of.swap_chain as usize, of.flags, of.part), (0x99, NO_SWAP_CHAIN, [0, 0, 128, 64]));
    CALLS.lock().unwrap().push((of.header.kind, of.frame, false));
    0
}

unsafe extern "C" fn dispatch(_: *mut *mut c_void, desc: *const Header) -> u32 {
    let named = |t: &Named| (t.resource as usize, t.format, t.state);
    // SAFETY: a description under test, by its kind.
    unsafe {
        match (*desc).kind {
            PREPARE => {
                let of = &*desc.cast::<Prepare>();
                assert_eq!((of.flags, of.render, of.jitter, of.vectors_scale), (NO_SWAP_CHAIN, OF.render, [0.25, -0.5], [1.0, 32.0]));
                assert_eq!((of.planes, of.fov, of.milliseconds, of.at, of.forward), ([900.0, 0.2], 1.0, 20.0, [3.0, 0.0, 0.0], [0.0, 0.0, -1.0]));
                TEXTURES.lock().unwrap().extend([named(&of.depth), named(&of.vectors)]);
                CALLS.lock().unwrap().push((PREPARE, of.frame, of.reset));
            }
            GENERATE => {
                let of = &*desc.cast::<Generate>();
                assert_eq!((of.count, of.colours, of.part), (1, SRGB, [0, 0, 128, 64]));
                assert!(of.into[1..].iter().all(|t| *t == NONE));
                TEXTURES.lock().unwrap().extend([named(&of.picture), named(&of.into[0])]);
                CALLS.lock().unwrap().push((GENERATE, of.frame, of.reset));
                // (The third frame's picture is refused.)
                return if of.frame == 2 { 7 } else { 0 };
            }
            kind => panic!("{kind:#x}"),
        }
    }
    0
}

fn said() -> Said {
    Said { render: OF.render, vectors_size: OF.render, vectors_scale: [0.0, 32.0], jitter: [0.25, -0.5], ..generate::tests::SAID_SMALL }
}

#[test]
fn a_context_is_marked_with_what_its_pictures_are_like() {
    let (sdr, hdr) = (DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT);
    assert_eq!(marks(&said(), sdr, false), DEPTH_INVERTED);
    assert_eq!(marks(&Said { vectors_size: OF.size, vectors_jittered: true, inverted: false, ..said() }, sdr, true), VECTORS_AT_OUTPUT | VECTORS_JITTERED | HDR);
    assert_eq!(marks(&said(), hdr, true), DEPTH_INVERTED | HDR);
    // Ten bits are PQ only on a screen in HDR; eight never are.
    assert_eq!(colours(sdr, true), (PQ, [0.0, 10_000.0]));
    assert_eq!(colours(sdr, false), (SRGB, [0.0; 2]));
    assert_eq!(colours(DXGI_FORMAT_R8G8B8A8_UNORM, true), (SRGB, [0.0; 2]));
    assert_eq!(colours(hdr, true), (SCRGB, [0.0, 80.0]));
}

#[test]
fn a_picture_with_bars_is_made_between_them() {
    let of = |said| between(said).map(|edges| rows(edges, [1920, 1080]));
    let whole = Some([0, 0, 1920, 1080]);
    assert_eq!(["", " OFF ", "0", "0,1080", "900,140"].map(of), [whole; 5]);
    assert_eq!(of("140,940"), Some([0, 140, 1920, 800]));
    assert_eq!(of("12.5%, 87.5%"), Some([0, 135, 1920, 810]));
    assert_eq!(["auto", "1,x", "10%,200%"].map(of), [None; 3]);
}

#[test]
fn a_frame_is_three_calls_of_one_number_and_a_refusal_says_which() {
    let Some(gpu) = Gpu::get() else { return };
    let library: &'static Library = Box::leak(Box::new(Library { create, destroy, query, dispatch, configure }));
    let why = Generation::of(library, &gpu.device, OF, HDR).err().unwrap();
    assert!(why.starts_with("FSR refuses") && why.ends_with("(3)"), "{why}");
    let made = Generation::of(library, &gpu.device, OF, marks(&said(), OF.format, false)).unwrap();
    let texture = |size, format, flags| generate::texture(&gpu.device, &plain(size, format, flags)).unwrap();
    let copies = Arc::new(Copies::for_tests(
        texture(OF.render, DXGI_FORMAT_R32_FLOAT, D3D12_RESOURCE_FLAG_NONE),
        texture(OF.render, DXGI_FORMAT_R16G16_FLOAT, D3D12_RESOURCE_FLAG_NONE),
    ));
    let picture = texture(OF.size, OF.format, D3D12_RESOURCE_FLAG_NONE);
    let into = [texture(OF.size, OF.format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)];
    let view = generate::tests::view_at(3.0);
    let inputs = Inputs { copies: copies.clone(), said: said(), view: Some(view), consumed: Default::default() };
    let mut answers = Vec::new();
    for reset in [true, false, false] {
        let work = Work { swap_chain: 0x99 as *mut c_void, picture: &picture, into: &into, inputs: &inputs, view: &view, earlier: None, milliseconds: 20.0, reset, bright: false };
        // SAFETY: an open list; the library of ours records nothing.
        gpu.run(|list| answers.push(unsafe { made.record(list, &work) }));
    }
    assert_eq!(answers, [Ok(()), Ok(()), Err("FSR refuses a picture (7)".to_owned())]);
    let want: Vec<_> = [true, false, false].into_iter().zip(0..).flat_map(|(reset, n)| [(CONFIGURE, n, false), (PREPARE, n, reset), (GENERATE, n, reset)]).collect();
    assert_eq!(*CALLS.lock().unwrap(), want);
    let at = |t: &ID3D12Resource| t.as_raw() as usize;
    // (The picture and what is made of it are ours, without the darker rim.)
    let ours = made.rim.as_ref().unwrap().lock().unwrap().plain[0].1.clone();
    assert!(ours.iter().all(|t| ![at(&picture), at(&into[0])].contains(&at(t))));
    let one = [(at(&copies.depth), 28, READ), (at(&copies.vectors), 18, READ), (at(&ours[0]), 17, READ), (at(&ours[1]), 17, WRITTEN)];
    assert_eq!(*TEXTURES.lock().unwrap(), [one, one, one].concat());
    drop(made);
    assert_eq!(GONE.load(Relaxed), 0x55);
}

/// AMD's own library puts what moved in the middle of its way. Only where `DARNER_FSR_PATH` names a folder that has it.
#[test]
fn the_library_makes_the_picture_between_two() {
    let Some(folder) = std::env::var_os("DARNER_FSR_PATH").map(PathBuf::from).filter(|f| f.join(PART).is_file()) else { return };
    let Some(gpu) = Gpu::get() else { return };
    let library: &'static Library = Box::leak(Box::new(load(&folder).unwrap().0));
    println!("{:?}", versions(library, &gpu.device, CREATE));
    const SIZE: [u32; 2] = [1280, 720];
    const PITCH: u32 = SIZE[0] * 4;
    const BYTES: u64 = PITCH as u64 * SIZE[1] as u64;
    let format = DXGI_FORMAT_R10G10B10A2_UNORM;
    let texture = |format, flags| generate::texture(&gpu.device, &plain(SIZE, format, flags)).unwrap();
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, BYTES, D3D12_RESOURCE_FLAG_NONE);
    let filled = |t: &ID3D12Resource, format, value: &dyn Fn(u32, u32) -> u32| {
        let rows: Vec<u8> = (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y))).flat_map(|(x, y)| value(x, y).to_le_bytes()).collect();
        gpu.write_buffer(&buffer, 0, &rows);
        gpu.copy_rows(t, &buffer, format, SIZE, PITCH, true);
        // (That copy leaves it where a copy writes.)
        // SAFETY: an open list, a texture that is there.
        gpu.run(|list| unsafe { old(list, &[t], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
    };
    let copies = Arc::new(Copies::for_tests(texture(DXGI_FORMAT_R32_FLOAT, D3D12_RESOURCE_FLAG_NONE), texture(DXGI_FORMAT_R16G16_FLOAT, D3D12_RESOURCE_FLAG_NONE)));
    let picture = texture(format, D3D12_RESOURCE_FLAG_NONE);
    let into = [texture(format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)];
    // A light square of 160 before something dark, nearer than that; it goes 32 to the right with every frame.
    const STEP: u32 = 32;
    let inside = |x: u32, y: u32, left: u32| (left..left + 160).contains(&x) && (280..440).contains(&y);
    let view = generate::tests::view_at(0.0);
    let said = Said { render: SIZE, vectors_size: SIZE, ..generate::tests::SAID_LARGE };
    let made = Generation::of(library, &gpu.device, For { size: SIZE, format, render: SIZE }, marks(&said, format, false)).unwrap();
    let mut left = 400;
    for n in 0..6 {
        left += STEP;
        filled(&copies.depth, DXGI_FORMAT_R32_FLOAT, &|x, y| if inside(x, y, left) { 0.05f32 } else { 0.001 }.to_bits());
        // (To where it was: -32 as half a float.)
        filled(&copies.vectors, DXGI_FORMAT_R16G16_FLOAT, &|x, y| if inside(x, y, left) { 0xD000 } else { 0 });
        filled(&picture, format, &|x, y| if inside(x, y, left) { 900 | 900 << 10 | 900 << 20 | 3 << 30 } else { 100 | 100 << 10 | 100 << 20 | 3 << 30 });
        let inputs = Inputs { copies: copies.clone(), said, view: Some(view), consumed: Default::default() };
        let work = Work { swap_chain: std::ptr::null_mut(), picture: &picture, into: &into, inputs: &inputs, view: &view, earlier: None, milliseconds: 20.0, reset: n == 0, bright: false };
        let mut done = Ok(());
        // SAFETY: an open list; everything lives until it has run.
        gpu.run(|list| done = unsafe { made.record(list, &work) });
        done.unwrap();
    }
    gpu.copy_rows(&into[0], &buffer, format, SIZE, PITCH, false);
    let row = gpu.read_buffer(&buffer, u64::from(PITCH) * 360, PITCH.into());
    let light: Vec<usize> = row.chunks_exact(4).enumerate().filter(|(_, t)| u32::from_le_bytes([t[0], t[1], t[2], t[3]]) & 1023 > 500).map(|(x, _)| x).collect();
    let (from, to) = (light[0], light[light.len() - 1]);
    println!("the square was at {}, is at {left}, and lies from {from} to {to} between", left - STEP);
    let middle = (left - STEP / 2) as usize;
    assert!(from.abs_diff(middle) <= 4 && to.abs_diff(middle + 159) <= 4, "{from} to {to}, not {middle} to {}", middle + 159);
    drop(made);
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{}", complaints.join(" | "));
}

/// A road under a camera that drives on above it, 2 m with every frame, and the back of a car that stays where it is before it: as they are at a place
/// of the picture (parts of its size), how bright and how far away. The road has soft stripes across.
struct Road {
    /// How far the camera is, and how far it was the frame before.
    at: [f32; 2],
}

const HIGH: f32 = 1.6;
const PLANES: [f32; 2] = [10_000.0, 0.05];
const DEGREES: f32 = 50.0;
const ASPECT: f32 = 16.0 / 9.0;

impl Road {
    fn frame(n: u32) -> Road {
        Road { at: [n as f32 * 2.0, (n as f32 - 1.0) * 2.0] }
    }

    fn sees(&self, x: f32, y: f32) -> (f32, f32, bool) {
        let tan = (DEGREES.to_radians() / 2.0).tan();
        let (right, up) = ((x * 2.0 - 1.0) * tan * ASPECT, (1.0 - y * 2.0) * tan);
        if (right * 5.0).abs() < 1.0 && (0.4..1.2).contains(&(HIGH + up * 5.0)) {
            return (0.9, 5.0, false);
        }
        let far = -HIGH / up;
        if up > -0.01 { (0.3, PLANES[0], false) } else { (0.2 + 0.05 * ((far + self.at[0]) * 3.0).sin(), far, true) }
    }

    fn view(&self, which: usize) -> View {
        generate::tests::view_with([0.0, HIGH, -self.at[which]], PLANES[1], PLANES[0], DEGREES, ASPECT)
    }

    /// The depth and movement at every place, and the depth the camera before saw there.
    fn gives(&self, [wide, high]: [u32; 2]) -> [Vec<u32>; 3] {
        let depth = |far: f32| ((PLANES[1] * PLANES[0] / far - PLANES[1]) / (PLANES[0] - PLANES[1])).to_bits();
        let mut all = [Vec::new(), Vec::new(), Vec::new()];
        for (y, x) in (0..high).flat_map(|y| (0..wide).map(move |x| (y, x))) {
            let (x, y) = ((x as f32 + 0.5) / wide as f32, (y as f32 + 0.5) / high as f32);
            let (_, far, road) = self.sees(x, y);
            let was = if road { far + self.at[0] - self.at[1] } else { far };
            let moved = [(x - 0.5) * (far / was - 1.0) * wide as f32, (y - 0.5) * (far / was - 1.0) * high as f32];
            all.iter_mut().zip([depth(far), half(moved[0]) | half(moved[1]) << 16, depth(was)]).for_each(|(all, v)| all.push(v));
        }
        all
    }
}

fn half(v: f32) -> u32 {
    let bits = v.to_bits();
    let power = (bits >> 23 & 0xFF) as i32 - 112;
    (bits >> 16 & 0x8000) | if power > 0 { (power as u32) << 10 | bits >> 13 & 0x3FF } else { 0 }
}

/// Fills a texture of four bytes a place, which is at home before and behind it.
fn fill(gpu: &Gpu, texture: &ID3D12Resource, format: DXGI_FORMAT, size: [u32; 2], all: &[u32]) {
    let bytes: Vec<u8> = all.iter().flat_map(|v| v.to_le_bytes()).collect();
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&buffer, 0, &bytes);
    gpu.copy_rows(texture, &buffer, format, size, size[0] * 4, true);
    // SAFETY: an open list, a texture that is there.
    gpu.run(|list| unsafe { old(list, &[texture], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
}

fn words(gpu: &Gpu, texture: &ID3D12Resource, format: DXGI_FORMAT, size: [u32; 2]) -> Vec<u32> {
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(size[0] * size[1] * 4), D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(texture, &buffer, format, size, size[0] * 4, false);
    gpu.read_buffer(&buffer, 0, u64::from(size[0] * size[1] * 4)).chunks_exact(4).map(|t| u32::from_le_bytes([t[0], t[1], t[2], t[3]])).collect()
}

fn copies(gpu: &Gpu, size: [u32; 2]) -> Arc<Copies> {
    let texture = |format| generate::texture(&gpu.device, &plain(size, format, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    Arc::new(Copies::for_tests(texture(DXGI_FORMAT_R32_FLOAT), texture(DXGI_FORMAT_R16G16_FLOAT)))
}

#[test]
fn a_depth_is_what_the_camera_before_saw_of_what_stands_still() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [320, 180];
    let copies = copies(&gpu, SIZE);
    let picture = generate::texture(&gpu.device, &plain(SIZE, DXGI_FORMAT_R10G10B10A2_UNORM, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let road = Road::frame(3);
    let [now, moved, was] = road.gives(SIZE);
    fill(&gpu, &copies.depth, DXGI_FORMAT_R32_FLOAT, SIZE, &now);
    fill(&gpu, &copies.vectors, DXGI_FORMAT_R16G16_FLOAT, SIZE, &moved);
    let said = Said { render: SIZE, vectors_size: SIZE, ..generate::tests::SAID_LARGE };
    let mut distances = Distances::default();
    let mut made = Err(String::new());
    let words_of = |to: &View| distance_words(&said, &road.view(0), to).unwrap();
    gpu.run(|list| made = distances.record(list, &copies, &picture, &words_of(&road.view(1)), SIZE, None));
    let got = words(&gpu, &made.unwrap()[0], DXGI_FORMAT_R32_FLOAT, SIZE);
    let off = |got: &[u32], want: &[u32]| got.iter().zip(want).filter(|(g, w)| (f32::from_bits(**g) - f32::from_bits(**w)).abs() > 2e-3 * f32::from_bits(**w).max(1e-4)).count();
    assert!(off(&now, &was) > 10_000, "the two are the same");
    // (In the middle of the picture nothing seems to move: there the car's back passes for something that stands still.)
    let few = off(&got, &was);
    assert!(few < 400, "{few} are others");
    // The same camera twice: nothing changes.
    let still = vec![0; now.len()];
    fill(&gpu, &copies.vectors, DXGI_FORMAT_R16G16_FLOAT, SIZE, &still);
    let mut made = Err(String::new());
    gpu.run(|list| made = distances.record(list, &copies, &picture, &words_of(&road.view(0)), SIZE, None));
    assert_eq!(off(&words(&gpu, &made.unwrap()[0], DXGI_FORMAT_R32_FLOAT, SIZE), &now), 0);
    assert_eq!(distances.depths.len(), 1);
    // The engine's has a stencil too, and is made for drawing.
    let flags = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    let engines = Arc::new(Copies::for_tests(generate::texture(&gpu.device, &plain(SIZE, DXGI_FORMAT_R32G8X24_TYPELESS, flags)).unwrap(), copies.vectors.clone()));
    let bytes: Vec<u8> = now.iter().flat_map(|v| v.to_le_bytes()).collect();
    // (Rows for a texture begin at multiples of 256: these do.)
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&buffer, 0, &bytes);
    // SAFETY: an open list, a texture that is there.
    gpu.run(|list| unsafe {
        generate::turn(list, &[&engines.depth], generate::Lie::Home, generate::Lie::CopiedInto);
        Gpu::records_rows(list, &engines.depth, &buffer, DXGI_FORMAT_R32_TYPELESS, SIZE, SIZE[0] * 4, true);
        generate::turn(list, &[&engines.depth], generate::Lie::CopiedInto, generate::Lie::Home);
    });
    fill(&gpu, &copies.vectors, DXGI_FORMAT_R16G16_FLOAT, SIZE, &moved);
    let mut made = Err(String::new());
    gpu.run(|list| made = distances.record(list, &engines, &picture, &words_of(&road.view(1)), SIZE, None));
    assert_eq!(off(&words(&gpu, &made.unwrap()[0], DXGI_FORMAT_R32_FLOAT, SIZE), &was), few);
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{}", complaints.join(" | "));
}

/// The road that has just come out from under the car does not get the car's back. Only where `DARNER_FSR_PATH` names AMD's folder.
#[test]
fn the_library_draws_no_second_car_on_the_road() {
    let Some(folder) = std::env::var_os("DARNER_FSR_PATH").map(PathBuf::from).filter(|f| f.join(PART).is_file()) else { return };
    let Some(gpu) = Gpu::get() else { return };
    let library: &'static Library = Box::leak(Box::new(load(&folder).unwrap().0));
    const SIZE: [u32; 2] = [1280, 720];
    let format = DXGI_FORMAT_R10G10B10A2_UNORM;
    let texture = |flags| generate::texture(&gpu.device, &plain(SIZE, format, flags)).unwrap();
    let (copies, picture, into) = (copies(&gpu, SIZE), texture(D3D12_RESOURCE_FLAG_NONE), [texture(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)]);
    let said = Said { render: SIZE, vectors_size: SIZE, planes: PLANES, fov: DEGREES.to_radians(), ..generate::tests::SAID_LARGE };
    // How many places below the car are as bright as it.
    let bright = |with: bool| {
        let made = Generation::of(library, &gpu.device, For { size: SIZE, format, render: SIZE }, marks(&said, format, false)).unwrap();
        for n in 0..5 {
            let road = Road::frame(n);
            let [depth, moved, _] = road.gives(SIZE);
            fill(&gpu, &copies.depth, DXGI_FORMAT_R32_FLOAT, SIZE, &depth);
            fill(&gpu, &copies.vectors, DXGI_FORMAT_R16G16_FLOAT, SIZE, &moved);
            let grey = |i: u32| ((road.sees(((i % SIZE[0]) as f32 + 0.5) / SIZE[0] as f32, ((i / SIZE[0]) as f32 + 0.5) / SIZE[1] as f32).0 * 1023.0) as u32) * 0x10_0401 | 3 << 30;
            fill(&gpu, &picture, format, SIZE, &(0..SIZE[0] * SIZE[1]).map(grey).collect::<Vec<_>>());
            let (view, last) = (road.view(0), road.view(1));
            let inputs = Inputs { copies: copies.clone(), said, view: Some(view), consumed: Default::default() };
            let earlier = Some(&last).filter(|_| with);
            let work = Work { swap_chain: std::ptr::null_mut(), picture: &picture, into: &into, inputs: &inputs, view: &view, earlier, milliseconds: 25.0, reset: n == 0, bright: false };
            let mut done = Ok(());
            // SAFETY: an open list; everything lives until it has run.
            gpu.run(|list| done = unsafe { made.record(list, &work) });
            done.unwrap();
        }
        // (The car's back ends at row 545.)
        words(&gpu, &into[0], format, SIZE)[(560 * SIZE[0]) as usize..].iter().filter(|v| **v & 1023 > 400).count()
    };
    let (without, with) = (bright(false), bright(true));
    println!("bright below the car: {without}, and {with} with the depth the camera before saw");
    assert!(without > 5000, "the library needs no such depth any more: {without}");
    assert!(with < 100, "{with}");
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{}", complaints.join(" | "));
}

/// The shadow under the car stays there, and is not drawn again on the road behind it. Only where `DARNER_FSR_PATH` names AMD's folder.
#[test]
fn the_library_leaves_a_cars_shadow_under_it() {
    let Some(folder) = std::env::var_os("DARNER_FSR_PATH").map(PathBuf::from).filter(|f| f.join(PART).is_file()) else { return };
    let Some(gpu) = Gpu::get() else { return };
    let library: &'static Library = Box::leak(Box::new(load(&folder).unwrap().0));
    const SIZE: [u32; 2] = [1280, 720];
    let format = DXGI_FORMAT_R10G10B10A2_UNORM;
    let texture = |flags| generate::texture(&gpu.device, &plain(SIZE, format, flags)).unwrap();
    let (copies, picture, into) = (copies(&gpu, SIZE), texture(D3D12_RESOURCE_FLAG_NONE), [texture(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)]);
    let said = Said { render: SIZE, vectors_size: SIZE, planes: PLANES, fov: DEGREES.to_radians(), ..generate::tests::SAID_LARGE };
    // How many places below the car are as bright as it.
    let shade = |road: &Road, x: f32, y: f32| {
        let tan = (DEGREES.to_radians() / 2.0).tan();
        let right = (x * 2.0 - 1.0) * tan * ASPECT;
        let (light, far, on) = road.sees(x, y);
        if on && (4.9..6.7).contains(&far) && (right * far).abs() < 1.1 { 0.03 } else if on { light + 0.3 } else { light }
    };
    let look = |with: bool, step: f32| {
        let made = Generation::of(library, &gpu.device, For { size: SIZE, format, render: SIZE }, marks(&said, format, false)).unwrap();
        for n in 0..5 {
            let road = Road { at: [n as f32 * step, (n as f32 - 1.0) * step] };
            let [depth, moved, _] = road.gives(SIZE);
            fill(&gpu, &copies.depth, DXGI_FORMAT_R32_FLOAT, SIZE, &depth);
            fill(&gpu, &copies.vectors, DXGI_FORMAT_R16G16_FLOAT, SIZE, &moved);
            let grey = |i: u32| ((shade(&road, ((i % SIZE[0]) as f32 + 0.5) / SIZE[0] as f32, ((i / SIZE[0]) as f32 + 0.5) / SIZE[1] as f32) * 1023.0) as u32) * 0x10_0401 | 3 << 30;
            fill(&gpu, &picture, format, SIZE, &(0..SIZE[0] * SIZE[1]).map(grey).collect::<Vec<_>>());
            let (view, last) = (road.view(0), road.view(1));
            let inputs = Inputs { copies: copies.clone(), said, view: Some(view), consumed: Default::default() };
            let earlier = Some(&last).filter(|_| with);
            let work = Work { swap_chain: std::ptr::null_mut(), picture: &picture, into: &into, inputs: &inputs, view: &view, earlier, milliseconds: 25.0, reset: n == 0, bright: false };
            let mut done = Ok(());
            // SAFETY: an open list; everything lives until it has run.
            gpu.run(|list| done = unsafe { made.record(list, &work) });
            done.unwrap();
        }
        // (It ends at row 611. Before the car's middle, which is as wide as the shadow there.)
        let dark = |all: &[u32], rows: std::ops::Range<u32>| rows.flat_map(|y| (560..720).map(move |x| (y * SIZE[0] + x) as usize)).filter(|&i| all[i] & 1023 < 350).count();
        let (made, real) = (words(&gpu, &into[0], format, SIZE), words(&gpu, &picture, format, SIZE));
        println!("{step} m a frame, the camera before {with}: dark under the car {} of {}, behind its shadow {}", dark(&made, 550..606), dark(&real, 550..606), dark(&made, 620..720));
        [dark(&made, 550..606), dark(&real, 550..606), dark(&made, 620..720)]
    };
    assert!(look(false, 1.0)[2] > 2000, "the library sees to shadows itself by now");
    for step in [0.3f32, 0.6, 1.0, 2.0] {
        let [under, real, behind] = look(true, step);
        assert!(under * 100 > real * 97 && behind < 100, "{step}: {under} of {real}, {behind}");
    }
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{}", complaints.join(" | "));
}

/// A street with posts and houses on both sides, stains on its road and a car's shadow, as a camera behind the car sees it: with the blur of what
/// moves and a rim that is darker, as in the game. What lies between two pictures is known.
#[derive(Clone, Copy)]
struct Street {
    /// Metres and degrees a frame.
    step: f32,
    turn: f32,
    /// How much darker the corners are, and half how wide the shadow is, in metres.
    rim: f32,
    wide: f32,
    light: Light,
    /// A guard rail stands beside the car, 1.8 m to the left.
    rail: bool,
    /// Stripes are painted across the road beside the car.
    paint: bool,
}

/// What lights the street.
#[derive(Clone, Copy, PartialEq)]
enum Light {
    Day,
    /// Night, with street lamps: round places on the road with an edge, and dark between them.
    Lamps,
    /// Night, with the car's own lights alone: they go along, before it.
    Own,
}

/// Where the camera is: to the side, onwards, and how it is turned.
type Eye = [f32; 3];

fn noise(a: f32, b: f32) -> f32 {
    let (i, j) = (a.floor(), b.floor());
    let at = |x: i32, y: i32| {
        let mut h = ((i as i32 + x) as u32).wrapping_mul(0x9E37_79B1) ^ ((j as i32 + y) as u32).wrapping_mul(0x85EB_CA6B);
        h = (h ^ h >> 15).wrapping_mul(0x2C1B_3C6D);
        h = (h ^ h >> 12).wrapping_mul(0x297A_2D39);
        ((h ^ h >> 15) & 0xFFFF) as f32 / 65535.0
    };
    let [u, v] = [a - i, b - j].map(|t| t * t * (3.0 - 2.0 * t));
    (at(0, 0) * (1.0 - u) + at(1, 0) * u) * (1.0 - v) + (at(0, 1) * (1.0 - u) + at(1, 1) * u) * v
}

/// To the right and up of a place of the picture, for each metre onwards.
fn way(x: f32, y: f32) -> (f32, f32) {
    let tan = (DEGREES.to_radians() / 2.0).tan();
    ((x * 2.0 - 1.0) * tan * ASPECT, (1.0 - y * 2.0) * tan)
}

fn places([wide, high]: [u32; 2]) -> impl Iterator<Item = (f32, f32)> {
    (0..wide * high).map(move |i| (((i % wide) as f32 + 0.5) / wide as f32, ((i / wide) as f32 + 0.5) / high as f32))
}

impl Street {
    fn eye(&self, n: f32) -> Eye {
        let yaw = ((n - 5.0) * self.turn).to_radians();
        [(5.0 - n) * self.step * (yaw / 2.0).sin(), 3.0 + n * self.step, yaw]
    }

    fn view(&self, n: f32) -> View {
        let e = self.eye(n);
        generate::tests::view_turned([e[0], HIGH, -e[1]], e[2], PLANES[1], PLANES[0], DEGREES, ASPECT)
    }

    /// The light, how far it is, and whether it stands still.
    fn sees(&self, eye: Eye, x: f32, y: f32) -> (f32, f32, bool) {
        let (right, up) = way(x, y);
        let (r, h) = (right * 5.0, HIGH + up * 5.0);
        if r.abs() < 1.0 && (0.4..1.5).contains(&h) {
            return (if r.abs() > 0.7 && (0.8..1.0).contains(&h) { 0.8 } else { 0.45 + 0.1 * noise(r * 8.0, h * 8.0) }, 5.0, false);
        }
        let (s, c) = eye[2].sin_cos();
        let (side, on) = (right * c - s, right * s + c);
        let ground = if up < -0.01 { -HIGH / up } else { f32::MAX };
        let wall = if side.abs() > 0.001 { (7.0 * side.signum() - eye[0]) / side } else { f32::MAX };
        let mut post = (eye[1] / 10.0).ceil() * 10.0;
        while post - eye[1] < 60.0 {
            let far = (post - eye[1]) / on;
            if far > 0.3 && far < ground && ((eye[0] + side * far).abs() - 4.0).abs() < 0.12 && HIGH + up * far < 5.0 {
                return (0.75, far, true);
            }
            post += 10.0;
        }
        let rail = if self.rail && side < -0.001 { (-1.8 - eye[0]) / side } else { f32::MAX };
        if rail < ground && rail < 100.0 && (0.4..0.9).contains(&(HIGH + up * rail)) {
            let (w, h) = (rail * on + eye[1], HIGH + up * rail);
            return (if (w * 1.3 + 100.0).fract() < 0.4 { 0.25 } else { 0.7 } + 0.2 * (noise(w * 7.0, h * 20.0) - 0.5), rail, true);
        }
        if wall < ground && wall < 300.0 && HIGH + up * wall < 9.0 {
            let (w, h) = (wall * on + eye[1], HIGH + up * wall);
            let pane = (w * 0.5 + 100.0).fract() > 0.35 && (h * 0.4).fract() > 0.4;
            let fade = (1.0 - wall / 80.0).max(0.0);
            if self.light != Light::Day {
                return (0.1 + 0.03 * fade * noise(w * 5.0, h * 5.0), wall, true);
            }
            return (0.4 + fade * (if pane { -0.25 } else { 0.1 } + 0.12 * (noise(w * 5.0, h * 5.0) - 0.5)), wall, true);
        }
        if ground > 2000.0 {
            return (if self.light == Light::Day { 0.7 } else { 0.05 }, PLANES[0], true);
        }
        let (w, r) = (ground * on + eye[1], eye[0] + side * ground);
        let fade = (1.0 - ground / 40.0).max(0.0);
        let stains = 0.10 * (noise(w * 9.0, r * 9.0) - 0.5) + 0.22 * (noise(w * 0.35, r * 0.9 + 40.0) - 0.5) + 0.12 * (noise(w * 0.4, r * 5.0) - 0.5);
        let mut light = 0.55 + fade * stains;
        if (w / 9.0 + 100.0).fract() < 0.02 {
            light *= 0.8;
        }
        if (r.abs() - 1.6).abs() < 0.07 && (w / 6.0 + 100.0).fract() < 0.5 {
            light = 0.8;
        }
        if self.paint && r.abs() > 1.15 && (w / 5.0 + 100.0).fract() < 0.2 {
            light = 0.95;
        }
        let soft = |from: f32, to: f32, at: f32| {
            let t = ((at - from) / (to - from)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        light *= match self.light {
            Light::Day => 1.0,
            Light::Lamps => {
                let along = (w / 14.0).round() * 14.0 - w;
                0.2 + 0.8 * soft(4.2, 3.6, along.hypot(r.abs() - 3.0))
            }
            Light::Own => 0.12 + 0.88 * soft(3.5, 1.0, (right * ground).abs()) * soft(30.0, 10.0, ground),
        };
        if (4.9..6.7).contains(&ground) && (right * ground).abs() < self.wide {
            light *= 0.25;
        }
        (light, ground, true)
    }

    /// Where on the picture before a place of this one was.
    fn was(&self, n: f32, x: f32, y: f32) -> [f32; 2] {
        let (eye, was) = (self.eye(n), self.eye(n - 1.0));
        let (_, far, still) = self.sees(eye, x, y);
        if !still {
            return [x, y];
        }
        let (right, up) = way(x, y);
        let (s, c) = eye[2].sin_cos();
        let (a, b) = (eye[0] + (right * c - s) * far - was[0], eye[1] + (right * s + c) * far - was[1]);
        let (s, c) = was[2].sin_cos();
        let (r, f) = (a * c + b * s, b * c - a * s);
        let tan = (DEGREES.to_radians() / 2.0).tan();
        [(r / f / tan / ASPECT + 1.0) / 2.0, (1.0 - up * far / f / tan) / 2.0]
    }

    /// The picture, with a blur along half of each place's way.
    fn paint(&self, n: f32, size: [u32; 2]) -> Vec<u32> {
        const LOOKS: usize = 12;
        let (eye, dx, dy) = (self.eye(n), 0.25 / size[0] as f32, 0.25 / size[1] as f32);
        let one = |&(x, y): &(f32, f32)| {
            let [px, py] = self.was(n, x, y);
            let look = |k: usize| {
                let (a, b, t) = ([-dx, dx, -dx, dx][k % 4], [-dy, -dy, dy, dy][k % 4], 0.5 * ((k as f32 + 0.5) / LOOKS as f32 - 0.5));
                self.sees(eye, x + a + (px - x) * t, y + b + (py - y) * t).0
            };
            let far = ((x - 0.5).powi(2) + (y - 0.5).powi(2)) * 2.0;
            ((0..LOOKS).map(look).sum::<f32>() / LOOKS as f32 * (1.0 - self.rim * far) * 1023.0) as u32 * 0x10_0401 | 3 << 30
        };
        let all: Vec<_> = places(size).collect();
        std::thread::scope(|t| {
            let parts: Vec<_> = all.chunks(all.len().div_ceil(8)).map(|part| t.spawn(move || part.iter().map(one).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
        })
    }

    /// Puts a frame's depth, movements and picture where they are looked for, and says the movements.
    fn give(&self, gpu: &Gpu, n: f32, size: [u32; 2], copies: &Copies, picture: &ID3D12Resource) -> Vec<u32> {
        let (mut depth, mut moved) = (Vec::new(), Vec::new());
        for (x, y) in places(size) {
            let (far, [px, py]) = (self.sees(self.eye(n), x, y).1, self.was(n, x, y));
            depth.push(((PLANES[1] * PLANES[0] / far - PLANES[1]) / (PLANES[0] - PLANES[1])).to_bits());
            moved.push(half((px - x) * size[0] as f32) | half((py - y) * size[1] as f32) << 16);
        }
        fill(gpu, &copies.depth, DXGI_FORMAT_R32_FLOAT, size, &depth);
        fill(gpu, &copies.vectors, DXGI_FORMAT_R16G16_FLOAT, size, &moved);
        fill(gpu, picture, DXGI_FORMAT_R10G10B10A2_UNORM, size, &self.paint(n, size));
        moved
    }
}

/// Where a car's shadow is wider than the car, no car is above it: it goes with the car all the same. Stains on the road go with the road.
#[test]
fn a_shadow_wider_than_its_car_goes_with_it_and_a_stain_does_not() {
    let Some(gpu) = Gpu::get() else { return };
    let mut wrong = Vec::new();
    for light in [Light::Day, Light::Lamps] {
        for step in [0.5, 1.0, 2.0] {
            let [shadow, road] = go_with_the_car(&gpu, step, light);
            println!("{step} m a frame{}: go with the car: {:.1} % of the shadow beside it, {:.1} % of the road", if light == Light::Day { "" } else { ", lamps" }, shadow * 100.0, road * 100.0);
            // (Under lamps parts of the shadow have no light around that they could be seen by.)
            if shadow < if light != Light::Day { 0.0 } else if step < 1.0 { 0.5 } else { 0.9 } || road > 0.03 {
                wrong.push((step, shadow, road));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{}", complaints.join(" | "));
}

/// How much of a wide shadow beside the car, and of the road further out, gets another movement than the road's, over some frames.
fn go_with_the_car(gpu: &Gpu, step: f32, light: Light) -> [f32; 2] {
    const SIZE: [u32; 2] = [640, 360];
    let street = Street { step, turn: 0.0, rim: 0.0, wide: 1.5, light, rail: false, paint: false };
    let copies = copies(gpu, SIZE);
    let picture = generate::texture(&gpu.device, &plain(SIZE, DXGI_FORMAT_R10G10B10A2_UNORM, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let said = Said { render: SIZE, vectors_size: SIZE, planes: PLANES, fov: DEGREES.to_radians(), ..generate::tests::SAID_LARGE };
    let mut distances = Distances::default();
    let mut all = [[0f32; 2]; 2];
    for n in 1..9 {
        let moved = street.give(gpu, n as f32, SIZE, &copies, &picture);
        let to = distance_words(&said, &street.view(n as f32), &street.view(n as f32 - 1.0)).unwrap();
        let mut made = Err(String::new());
        gpu.run(|list| {
            made = distances.record(list, &copies, &picture, &to, SIZE, None);
            distances.keep(list, &picture).unwrap();
        });
        // (The first has none before it.)
        if n == 1 {
            continue;
        }
        let got = words(gpu, &made.unwrap()[1], DXGI_FORMAT_R16G16_FLOAT, SIZE);
        for (i, (x, y)) in places(SIZE).enumerate() {
            let (right, up) = way(x, y);
            let far = if up < -0.01 { -HIGH / up } else { continue };
            let aside = (right * far).abs();
            for (sum, _) in all.iter_mut().zip([(5.0..6.6).contains(&far) && (1.15..1.4).contains(&aside), (4.5..12.0).contains(&far) && (1.9..3.5).contains(&aside)]).filter(|(_, of)| *of) {
                sum[0] += f32::from(u8::from(got[i] != moved[i]));
                sum[1] += 1.0;
            }
        }
    }
    all.map(|[others, of]| others / of)
}

/// Paint on the road beside the car stays on the road: a stripe's edge is as dark and as light as a shadow's, but it goes with the road.
#[test]
fn paint_beside_the_car_does_not_go_with_it() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [640, 360];
    let copies = copies(&gpu, SIZE);
    let picture = generate::texture(&gpu.device, &plain(SIZE, DXGI_FORMAT_R10G10B10A2_UNORM, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let said = Said { render: SIZE, vectors_size: SIZE, planes: PLANES, fov: DEGREES.to_radians(), ..generate::tests::SAID_LARGE };
    let mut wrong = Vec::new();
    for light in [Light::Day, Light::Lamps] {
        // (At half as much again, and under lamps, some of it still does: the blur of so long a way is another in either picture.)
        for step in [0.5, 1.0] {
            let street = Street { step, turn: 0.0, rim: 0.0, wide: 1.1, light, rail: false, paint: true };
            let mut distances = Distances::default();
            let (mut others, mut of) = (0, 0);
            for n in 1..9 {
                let moved = street.give(&gpu, n as f32, SIZE, &copies, &picture);
                let to = distance_words(&said, &street.view(n as f32), &street.view(n as f32 - 1.0)).unwrap();
                let mut made = Err(String::new());
                gpu.run(|list| {
                    made = distances.record(list, &copies, &picture, &to, SIZE, None);
                    distances.keep(list, &picture).unwrap();
                });
                // (The first has none before it.)
                if n == 1 {
                    continue;
                }
                let got = words(&gpu, &made.unwrap()[1], DXGI_FORMAT_R16G16_FLOAT, SIZE);
                for (i, (x, y)) in places(SIZE).enumerate() {
                    let (right, up) = way(x, y);
                    let far = if up < -0.01 { -HIGH / up } else { continue };
                    if (4.0..8.0).contains(&far) && (1.25..2.2).contains(&(right * far).abs()) {
                        others += u32::from(got[i] != moved[i]);
                        of += 1;
                    }
                }
            }
            println!("{step} m a frame{}: {others} of {of} places of the painted road go with the car", if light == Light::Day { "" } else { ", lamps" });
            if others * 500 > of {
                wrong.push((step, others, of));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{}", complaints.join(" | "));
}

/// A guard rail beside the car is no shadow, whatever its light is like, and its movement is its own.
#[test]
fn a_rail_beside_the_car_does_not_go_with_it() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [640, 360];
    let copies = copies(&gpu, SIZE);
    let picture = generate::texture(&gpu.device, &plain(SIZE, DXGI_FORMAT_R10G10B10A2_UNORM, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let said = Said { render: SIZE, vectors_size: SIZE, planes: PLANES, fov: DEGREES.to_radians(), ..generate::tests::SAID_LARGE };
    for step in [0.5, 1.0, 2.0] {
        let street = Street { step, turn: 0.0, rim: 0.0, wide: 1.1, light: Light::Day, rail: true, paint: false };
        let mut distances = Distances::default();
        let (mut others, mut of) = (0, 0);
        for n in 1..9 {
            let moved = street.give(&gpu, n as f32, SIZE, &copies, &picture);
            let to = distance_words(&said, &street.view(n as f32), &street.view(n as f32 - 1.0)).unwrap();
            let mut made = Err(String::new());
            gpu.run(|list| {
                made = distances.record(list, &copies, &picture, &to, SIZE, None);
                distances.keep(list, &picture).unwrap();
            });
            let got = words(&gpu, &made.unwrap()[1], DXGI_FORMAT_R16G16_FLOAT, SIZE);
            let bare = Street { rail: false, ..street };
            for (i, (x, y)) in places(SIZE).enumerate() {
                let eye = street.eye(n as f32);
                if n > 1 && street.sees(eye, x, y).1 != bare.sees(eye, x, y).1 {
                    of += 1;
                    others += i32::from(got[i] != moved[i]);
                }
            }
        }
        println!("{step} m a frame: {others} of the rail's {of} places go with the car");
        assert!(of > 10_000 && others * 200 < of, "{step} m: {others} of {of}");
    }
}

/// How much of its light a place half way to a corner has left, and one in it, by what is known of the rim.
fn left_of_light(gpu: &Gpu, rim: &Rim) -> [f32; 2] {
    if rim.anew {
        return [1.0; 2];
    }
    let curve = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&rim.curves[rim.now], &curve, DXGI_FORMAT_R32G32B32A32_FLOAT, [1, 1], 256, false);
    let c: Vec<f32> = gpu.read_buffer(&curve, 0, 8).chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    [0.5f32, 1.0].map(|d| (c[0] * d + c[1] * d * d).exp())
}

/// The rim stays in the pictures while a pass of the library's is swapped for ours, and where the screen shows HDR.
#[test]
fn the_rim_is_left_to_our_own_passes() {
    use super::super::super::fgcar::swap::Wanted;
    assert!(without_rim(DXGI_FORMAT_R8G8B8A8_UNORM, false, Wanted::default()));
    assert!(!without_rim(DXGI_FORMAT_R8G8B8A8_UNORM, false, Wanted { car: false, edge: true }));
    assert!(!without_rim(DXGI_FORMAT_R8G8B8A8_UNORM, false, Wanted { car: true, edge: false }));
    assert!(!without_rim(DXGI_FORMAT_R10G10B10A2_UNORM, true, Wanted::default()));
}

/// The rim is found in the pictures of a drive, and what is taken out of a picture comes back as it was, white corners too.
#[test]
fn the_darker_rim_is_measured_and_taken_out_and_laid_back() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [640, 360];
    let street = Street { step: 1.0, turn: 0.0, rim: 0.45, wide: 1.1, light: Light::Day, rail: false, paint: false };
    let copies = copies(&gpu, SIZE);
    let texture = |flags| generate::texture(&gpu.device, &plain(SIZE, FINER, flags)).unwrap();
    let (picture, back) = (texture(D3D12_RESOURCE_FLAG_NONE), texture(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS));
    let said = Said { render: SIZE, vectors_size: SIZE, planes: PLANES, fov: DEGREES.to_radians(), ..generate::tests::SAID_LARGE };
    let (mut distances, mut rim) = (Distances::default(), Rim::default());
    for n in 0..40 {
        street.give(&gpu, n as f32, SIZE, &copies, &picture);
        let to = distance_words(&said, &street.view(n as f32), &street.view(n as f32 - 1.0)).unwrap();
        gpu.run(|list| {
            distances.record(list, &copies, &picture, &to, SIZE, Some(&mut rim)).unwrap();
            distances.keep(list, &picture).unwrap();
        });
    }
    let [half_way, corner] = left_of_light(&gpu, &rim);
    println!("half way to a corner {half_way:.3} of the light (truly 0.775), in it {corner:.3} (0.55)");
    assert!((half_way - 0.775).abs() < 0.03 && (corner - 0.55).abs() < 0.05, "{half_way} {corner}");
    let white = |x: f32, y: f32| (x - 0.5).abs() > 0.4 && (y - 0.5).abs() > 0.4;
    let given: Vec<u32> = places(SIZE).map(|(x, y)| {
        let far = ((x - 0.5).powi(2) + (y - 0.5).powi(2)) * 2.0;
        (if white(x, y) { 1023 } else { (600.0 * (1.0 - 0.45 * far)) as u32 }) * 0x10_0401 | 3 << 30
    }).collect();
    fill(&gpu, &picture, FINER, SIZE, &given);
    let [without, _] = rim.plain(&gpu.device, SIZE).unwrap();
    gpu.run(|list| {
        rim.lay(&gpu.device, list, (&picture, FINER), (&without, FINER), SIZE, false);
        rim.lay(&gpu.device, list, (&without, FINER), (&back, FINER), SIZE, true);
    });
    let even: Vec<u32> = words(&gpu, &without, FINER, SIZE).iter().zip(places(SIZE)).filter(|(_, (x, y))| !white(*x, *y)).map(|(v, _)| v & 1023).collect();
    let (least, most) = (*even.iter().min().unwrap(), *even.iter().max().unwrap());
    let off = words(&gpu, &back, FINER, SIZE).iter().zip(&given).map(|(g, w)| (g & 1023).abs_diff(w & 1023)).max().unwrap();
    println!("without the rim from {least} to {most}; laid back at most {off} of 1023 off");
    assert!((most - least) * 100 < most * 8, "{least} to {most}");
    assert!(off <= 4, "{off} of 1023 off");
    // After a cut nothing is known, and nothing is done.
    rim.anew = true;
    gpu.run(|list| rim.lay(&gpu.device, list, (&picture, FINER), (&without, FINER), SIZE, false));
    assert!(words(&gpu, &without, FINER, SIZE).iter().zip(&given).all(|(g, w)| (g & 1023).abs_diff(w & 1023) <= 1));
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{}", complaints.join(" | "));
}

/// At speed the title darkens its corners to about a tenth.
#[test]
fn a_rim_as_dark_as_at_speed_is_measured() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [640, 360];
    let street = Street { step: 1.0, turn: 0.0, rim: 0.88, wide: 1.1, light: Light::Day, rail: false, paint: false };
    let (distances, rim) = (&mut Distances::default(), &mut Rim::default());
    (0..40).for_each(|n| look(&gpu, &street, n, SIZE, distances, rim));
    let [half_way, corner] = left_of_light(&gpu, rim);
    println!("half way to a corner {half_way:.3} of the light (truly 0.56), in it {corner:.3} (0.12)");
    assert!((half_way - 0.56).abs() < 0.08 && corner < 0.25, "{half_way} {corner}");
}

/// One more picture of a drive is looked at.
fn look(gpu: &Gpu, street: &Street, n: i32, size: [u32; 2], distances: &mut Distances, rim: &mut Rim) {
    let copies = copies(gpu, size);
    let picture = generate::texture(&gpu.device, &plain(size, FINER, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let said = Said { render: size, vectors_size: size, planes: PLANES, fov: DEGREES.to_radians(), ..generate::tests::SAID_LARGE };
    street.give(gpu, n as f32, size, &copies, &picture);
    let to = distance_words(&said, &street.view(n as f32), &street.view(n as f32 - 1.0)).unwrap();
    gpu.run(|list| {
        distances.record(list, &copies, &picture, &to, size, Some(&mut *rim)).unwrap();
        distances.keep(list, &picture).unwrap();
    });
}

/// While more and more of the rim is known, it is taken out of two pictures by two curves. What is made half way between them has the light of both all
/// the same.
#[test]
fn a_picture_between_two_has_their_light_while_the_rim_is_being_learnt() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [640, 360];
    let street = Street { step: 1.0, turn: 0.0, rim: 0.45, wide: 1.1, light: Light::Day, rail: false, paint: false };
    let texture = || generate::texture(&gpu.device, &plain(SIZE, FINER, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)).unwrap();
    let (given, between, back) = (texture(), texture(), texture());
    const GREY: u32 = 800;
    fill(&gpu, &given, FINER, SIZE, &vec![GREY * 0x10_0401 | 3 << 30; (SIZE[0] * SIZE[1]) as usize]);
    let (distances, rim) = (&mut Distances::default(), &mut Rim::default());
    let mut last: Option<Vec<u32>> = None;
    let mut worst = 0;
    for n in 0..12 {
        look(&gpu, &street, n, SIZE, distances, rim);
        let [without, _] = rim.plain(&gpu.device, SIZE).unwrap();
        gpu.run(|list| rim.lay(&gpu.device, list, (&given, FINER), (&without, FINER), SIZE, false));
        let now = words(&gpu, &without, FINER, SIZE);
        if let Some(last) = last.replace(now.clone()) {
            let half_way: Vec<u32> = now.iter().zip(&last).map(|(a, b)| ((a & 1023) + (b & 1023)).div_ceil(2) * 0x10_0401 | 3 << 30).collect();
            fill(&gpu, &between, FINER, SIZE, &half_way);
            gpu.run(|list| rim.lay(&gpu.device, list, (&between, FINER), (&back, FINER), SIZE, true));
            worst = words(&gpu, &back, FINER, SIZE).iter().map(|v| (v & 1023).abs_diff(GREY)).max().unwrap().max(worst);
        }
    }
    println!("at most {worst} of {GREY} off");
    assert!(left_of_light(&gpu, rim)[1] < 0.9, "nothing was learnt");
    assert!(worst * 100 < GREY, "{worst} of {GREY} off");
}

/// Where the pictures do not say what the rim is, there is soon none for us, and never a stronger one than there is.
#[test]
fn a_rim_that_cannot_be_told_is_forgotten() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [640, 360];
    let copies = copies(&gpu, SIZE);
    let picture = generate::texture(&gpu.device, &plain(SIZE, FINER, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let said = Said { render: SIZE, vectors_size: SIZE, planes: PLANES, fov: DEGREES.to_radians(), ..generate::tests::SAID_LARGE };
    let day = Street { step: 1.0, turn: 0.0, rim: 0.45, wide: 1.1, light: Light::Day, rail: false, paint: false };
    // By day for 30 pictures, then 25 of something else: what its light is multiplied by, by its number.
    let bright = |_: i32| 1.0f32;
    let ways: [(&str, Street, &dyn Fn(i32) -> f32, f32); 6] = [
        ("a fade to black", day, &|k| (1.0 - k as f32 / 15.0).max(0.0), 0.9),
        ("light that comes back", day, &|k| 0.3 + 0.7 * (k as f32 / 20.0).min(1.0), 0.0),
        ("it stands still", Street { step: 0.0, ..day }, &bright, 0.97),
        ("night, lights of its own", Street { light: Light::Own, rim: 0.0, ..day }, &bright, 0.9),
        ("night, lamps", Street { light: Light::Lamps, rim: 0.0, ..day }, &bright, 0.9),
        ("no rim", Street { rim: 0.0, ..day }, &bright, 0.95),
    ];
    let mut wrong = Vec::new();
    for (name, then, light, least) in ways {
        let (mut distances, mut rim) = (Distances::default(), Rim::default());
        let mut corners = Vec::new();
        for n in 0..55 {
            let k = n - 30;
            let street = if k < 0 { day } else { then };
            street.give(&gpu, n as f32, SIZE, &copies, &picture);
            if k >= 0 && light(k) != 1.0 {
                let all: Vec<u32> = street.paint(n as f32, SIZE).iter().map(|v| ((v & 1023) as f32 * light(k)) as u32 * 0x10_0401 | 3 << 30).collect();
                fill(&gpu, &picture, FINER, SIZE, &all);
            }
            let to = distance_words(&said, &street.view(n as f32), &street.view(n as f32 - 1.0)).unwrap();
            gpu.run(|list| {
                distances.record(list, &copies, &picture, &to, SIZE, Some(&mut rim)).unwrap();
                distances.keep(list, &picture).unwrap();
            });
            if k >= 0 {
                corners.push(left_of_light(&gpu, &rim)[1]);
            }
        }
        let (darkest, last) = (corners.iter().copied().fold(1.0, f32::min), corners[24]);
        println!("{name}: a corner has {:.2} of its light, at the least {darkest:.2}, and {last:.2} in the end", corners[0]);
        if last < least || darkest < 0.5 {
            wrong.push(name);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Driving fast, the picture between two is near the true one behind the car, where its shadow was left on the road, and at the sides, where a frame of
/// light stood. Only where `DARNER_FSR_PATH` names AMD's folder.
#[test]
fn the_library_leaves_no_trail_and_no_frame_of_light() {
    let Some(folder) = std::env::var_os("DARNER_FSR_PATH").map(PathBuf::from).filter(|f| f.join(PART).is_file()) else { return };
    let Some(gpu) = Gpu::get() else { return };
    let library: &'static Library = Box::leak(Box::new(load(&folder).unwrap().0));
    const SIZE: [u32; 2] = [1280, 720];
    let texture = |flags| generate::texture(&gpu.device, &plain(SIZE, FINER, flags)).unwrap();
    let (copies, picture, into) = (copies(&gpu, SIZE), texture(D3D12_RESOURCE_FLAG_NONE), [texture(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)]);
    let said = Said { render: SIZE, vectors_size: SIZE, planes: PLANES, fov: DEGREES.to_radians(), ..generate::tests::SAID_LARGE };
    let mut wrong = Vec::new();
    for (step, turn, light) in [(1.0, 0.0, Light::Day), (2.5, 0.0, Light::Day), (1.5, 1.5, Light::Day), (1.0, 0.0, Light::Lamps)] {
        let street = Street { step, turn, rim: 0.45, wide: 1.1, light, rail: false, paint: false };
        let made = Generation::of(library, &gpu.device, For { size: SIZE, format: FINER, render: SIZE }, marks(&said, FINER, false)).unwrap();
        // Behind the car, at the sides, and on the road beside the car: what is off, of 255; how many places are by more than 20; how many there are.
        let mut sums = [[0f64; 3]; 3];
        // (The rim is known after about 20 pictures.)
        for n in -22..7 {
            street.give(&gpu, n as f32, SIZE, &copies, &picture);
            let (view, last) = (street.view(n as f32), street.view(n as f32 - 1.0));
            let inputs = Inputs { copies: copies.clone(), said, view: Some(view), consumed: Default::default() };
            let work = Work { swap_chain: std::ptr::null_mut(), picture: &picture, into: &into, inputs: &inputs, view: &view, earlier: Some(&last), milliseconds: 33.0, reset: n == -22, bright: false };
            let mut done = Ok(());
            // SAFETY: an open list; everything lives until it has run.
            gpu.run(|list| done = unsafe { made.record(list, &work) });
            done.unwrap();
            if n < 3 {
                continue;
            }
            let (got, truth) = (words(&gpu, &into[0], FINER, SIZE), street.paint(n as f32 - 0.5, SIZE));
            for (i, (g, t)) in got.iter().zip(&truth).enumerate() {
                let (x, y) = (i as u32 % SIZE[0], i as u32 / SIZE[0]);
                let off = f64::from((g & 1023).abs_diff(t & 1023)) / 4.0;
                for (sum, _) in sums.iter_mut().zip([(440..840).contains(&x) && y >= 560, !(80..1200).contains(&x), y >= 400 && !(440..840).contains(&x)]).filter(|(_, inside)| *inside) {
                    sum.iter_mut().zip([off, f64::from(u8::from(off > 20.0)), 1.0]).for_each(|(s, v)| *s += v);
                }
            }
        }
        let [(behind, trail), (sides, _), (road, spots)] = sums.map(|[off, many, of]| (off / of, 100.0 * many / of));
        println!("{step} m, {turn} degrees a frame{}: behind the car {behind:.1} of 255 off, {trail:.1} % by more than 20; at the sides {sides:.1}; on the road {road:.1}, {spots:.1} %", if light == Light::Day { "" } else { ", lamps" });
        // (Under a lamp the car's shadow is as dark as the road between lamps in places.)
        if trail > if light == Light::Day { 1.0 } else { 3.0 } || sides > 3.0 {
            wrong.push((step, turn, trail, sides));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{}", complaints.join(" | "));
}

/// Times for people: what the parts beside AMD's own take, driving and standing still.
#[test]
#[ignore = "a measurement"]
fn what_the_shadow_and_the_rim_cost() {
    let Some(gpu) = Gpu::get() else { return };
    const RENDER: [u32; 2] = [1280, 720];
    const SIZE: [u32; 2] = [1920, 1080];
    let copies = copies(&gpu, RENDER);
    let texture = |size, flags| generate::texture(&gpu.device, &plain(size, FINER, flags)).unwrap();
    let (small, last, picture, into) = (texture(RENDER, D3D12_RESOURCE_FLAG_NONE), texture(SIZE, D3D12_RESOURCE_FLAG_NONE), texture(SIZE, D3D12_RESOURCE_FLAG_NONE), texture(SIZE, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS));
    let said = Said { render: RENDER, vectors_size: RENDER, planes: PLANES, fov: DEGREES.to_radians(), ..generate::tests::SAID_LARGE };
    let mut queries: Option<ID3D12QueryHeap> = None;
    // SAFETY: a plain creation.
    unsafe { gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 6, NodeMask: 0 }, &mut queries) }.unwrap();
    let (queries, times) = (queries.unwrap(), committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 48, D3D12_RESOURCE_FLAG_NONE));
    // SAFETY: a plain question.
    let rate = unsafe { gpu.queue.GetTimestampFrequency() }.unwrap() as f64;
    for (name, step) in [("standing still", 0.0), ("1 m a frame", 1.0), ("2.5 m a frame", 2.5)] {
        let street = Street { step, turn: 0.0, rim: 0.45, wide: 1.1, light: Light::Day, rail: false, paint: false };
        let (mut distances, mut rim) = (Distances::default(), Rim::default());
        let to = distance_words(&said, &street.view(2.0), &street.view(1.0)).unwrap();
        street.give(&gpu, 2.0, RENDER, &copies, &small);
        fill(&gpu, &last, FINER, SIZE, &street.paint(1.0, SIZE));
        fill(&gpu, &picture, FINER, SIZE, &street.paint(2.0, SIZE));
        let [without, _] = rim.plain(&gpu.device, SIZE).unwrap();
        let mut all: Vec<[f64; 5]> = Vec::new();
        for _ in 0..200 {
            gpu.run(|list| {
                // SAFETY: an open list, and places for the times.
                let mark = |n| unsafe { list.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, n) };
                // (The picture before is there for one look.)
                distances.keep(list, &last).unwrap();
                mark(0);
                distances.record(list, &copies, &picture, &to, RENDER, None).unwrap();
                mark(1);
                distances.keep(list, &last).unwrap();
                mark(2);
                distances.record(list, &copies, &picture, &to, RENDER, Some(&mut rim)).unwrap();
                mark(3);
                rim.lay(&gpu.device, list, (&picture, FINER), (&without, FINER), SIZE, false);
                mark(4);
                rim.lay(&gpu.device, list, (&without, FINER), (&into, FINER), SIZE, true);
                mark(5);
                // SAFETY: as above.
                unsafe { list.ResolveQueryData(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, 6, &times, 0) };
            });
            let t: Vec<u64> = gpu.read_buffer(&times, 0, 48).chunks(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
            all.push(std::array::from_fn(|i| (t[i + 1] - t[i]) as f64 / rate * 1000.0));
        }
        let middle: [f64; 5] = std::array::from_fn(|i| {
            let mut of: Vec<f64> = all.iter().map(|t| t[i]).collect();
            of.sort_by(f64::total_cmp);
            of[of.len() / 2]
        });
        println!("{name}: depth and shadows {:.3} ms, the rim measured {:.3}, taken out {:.3}, laid back {:.3}", middle[0], middle[2] - middle[0], middle[3], middle[4]);
    }
}
