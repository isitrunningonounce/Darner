//! What the library gets for what the engine says: a library of our own keeps it.
use std::sync::Mutex;

use super::super::passes::{Is, texture, turn};
use super::super::testgpu::Gpu;
use super::*;

/// The kinds of a chain, the version in it, and the device; a picture.
static MADE: Mutex<(Vec<u64>, u32, usize)> = Mutex::new((Vec::new(), 0, 0));
static PICTURE: Mutex<Vec<(usize, u32, u32)>> = Mutex::new(Vec::new());
static GONE: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" fn create(to: *mut *mut c_void, desc: *mut Header, _: *const c_void) -> u32 {
    let (mut kinds, mut version, mut device, mut next) = (Vec::new(), 0, 0, desc);
    while !next.is_null() {
        // SAFETY: the chain under test.
        unsafe {
            kinds.push((*next).kind);
            match (*next).kind {
                VERSION => version = (*next.cast::<Version>()).version,
                BACKEND => device = (*next.cast::<Backend>()).device as usize,
                _ => assert!((*next.cast::<Create>()).message.is_some()),
            }
            next = (*next).next;
        }
    }
    *MADE.lock().unwrap() = (kinds, version, device);
    // SAFETY: the place for the answer.
    unsafe { to.write(0x77 as *mut c_void) };
    0
}

unsafe extern "C" fn destroy(context: *mut *mut c_void, _: *const c_void) -> u32 {
    // SAFETY: what was given out above.
    GONE.fetch_add(unsafe { *context } as u64, Relaxed);
    0
}

unsafe extern "C" fn query(_: *mut *mut c_void, desc: *mut Header) -> u32 {
    // SAFETY: a question under test.
    unsafe {
        assert!((*desc).next.is_null());
        if (*desc).kind != 0x1_0004 {
            return 2;
        }
        desc.cast::<u64>().add(3).cast::<*mut i32>().read().write(18);
    }
    0
}

unsafe extern "C" fn dispatch(_: *mut *mut c_void, desc: *const Header) -> u32 {
    // SAFETY: the picture under test.
    let picture = unsafe { &*desc.cast::<Picture>() };
    assert!(picture.header.next.is_null() && !picture.list.is_null());
    assert_eq!((picture.render, picture.output, picture.sharpen, picture.sharpness), ([64, 32], [128, 64], 1, 0.5));
    *PICTURE.lock().unwrap() = picture.textures.iter().map(|t| (t.resource as usize, t.format, t.state)).collect();
    0
}

unsafe extern "C" fn configure(_: *mut *mut c_void, _: *const Header) -> u32 {
    unreachable!("nothing is configured for an upscaler")
}

#[test]
fn the_engine_s_calls_go_on_with_our_device_list_and_textures() {
    let Some(gpu) = Gpu::get() else { return };
    assert!(FSR.set(Library { create, destroy, query, dispatch, configure }).is_ok());
    // (The console's device is of a kind nobody here knows, and there is a version behind it.)
    let mut version = Version { header: alone(VERSION), version: 0x40_1000 };
    let mut console = Backend { header: Header { kind: 0x99, next: &mut version.header }, device: std::ptr::null_mut() };
    let desc = Create { header: Header { kind: CREATE, next: &mut console.header }, flags: 1, most: [64, 32], output: [128, 64], message: None };
    // SAFETY: a description as the engine's.
    let mut context = unsafe { Context::new(&gpu.device, (&raw const desc).cast()) }.unwrap();
    assert_eq!(*MADE.lock().unwrap(), (vec![CREATE, BACKEND, VERSION], 0x40_1000, gpu.device.as_raw() as usize));

    let mut count = 0i32;
    let ask = [0x1_0004u64, 0x1234, 64 | 128 << 32, &raw mut count as u64];
    // SAFETY: a question with a place for the answer; the chain in it is nobody's.
    assert_eq!((unsafe { context.query(ask.as_ptr().cast()) }, count), (Some(0), 18));

    let [color, out] = [[64, 32], [128, 64]].map(|size| texture(&gpu.device, size, DXGI_FORMAT_R16G16B16A16_FLOAT).unwrap());
    // SAFETY: a structure of plain numbers.
    let mut picture: Picture = unsafe { std::mem::zeroed() };
    (picture.header.kind, picture.render, picture.output) = (0x1_0001, [64, 32], [128, 64]);
    picture.textures[3].resource = 0x5555 as *mut c_void;
    gpu.run(|list| {
        turn(list, &color, Is::Home, Is::Read);
        turn(list, &out, Is::Home, Is::Written);
        // SAFETY: a description as the engine's, an open list.
        unsafe { context.record(list, (&raw const picture).cast(), [Some(&color), None, None, None, None, None, Some(&out)], 0.5) }.unwrap();
        turn(list, &color, Is::Read, Is::Home);
        turn(list, &out, Is::Written, Is::Home);
    });
    let mut want = vec![(0, 0, 0); 7];
    (want[0], want[OUT]) = ((color.as_raw() as usize, 4, READ), (out.as_raw() as usize, 4, WRITTEN));
    assert_eq!(*PICTURE.lock().unwrap(), want);
    drop(context);
    assert_eq!(GONE.load(Relaxed), 0x77);
}

#[test]
fn the_player_s_upscaler_takes_the_place_of_amd_s_in_a_copy() {
    let root = std::env::temp_dir().join(format!("hustler-fsr-own-{}", std::process::id()));
    let (home, amd) = (root.join("home"), root.join("fsr"));
    std::fs::create_dir_all(&amd).unwrap();
    std::fs::write(amd.join(LIBRARY), "loader").unwrap();
    std::fs::write(amd.join(UPSCALER), "amd's").unwrap();
    assert!(with_own(&home, &amd).unwrap_err().contains("is not there"));
    std::fs::create_dir_all(home.join("fsr4-int8")).unwrap();
    // (Of the same length: it is the bytes that count.)
    for theirs in ["own 1", "own 2"] {
        std::fs::write(home.join("fsr4-int8").join(UPSCALER), theirs).unwrap();
        let made = with_own(&home, &amd).unwrap();
        assert_eq!([LIBRARY, UPSCALER].map(|n| std::fs::read_to_string(made.join(n)).unwrap()), ["loader", theirs]);
    }
    assert_eq!(std::fs::read_to_string(amd.join(UPSCALER)).unwrap(), "amd's");
    // From another folder of AMD's: nothing of the first one's stays. And from the copy itself, which stays as it is.
    let (other, made) = (root.join("other"), home.join("amd-fidelityfx-int8"));
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join(LIBRARY), "another").unwrap();
    std::fs::write(amd.join("amd_fidelityfx_more_dx12.dll"), "more").unwrap();
    with_own(&home, &amd).unwrap();
    assert!(made.join("amd_fidelityfx_more_dx12.dll").is_file());
    for from in [&other, &made] {
        assert_eq!(with_own(&home, from).unwrap(), made);
        assert_eq!([LIBRARY, UPSCALER].map(|n| std::fs::read_to_string(made.join(n)).unwrap()), ["another", "own 2"]);
        assert!(!made.join("amd_fidelityfx_more_dx12.dll").exists());
    }
    std::fs::remove_dir_all(&root).unwrap();
}
