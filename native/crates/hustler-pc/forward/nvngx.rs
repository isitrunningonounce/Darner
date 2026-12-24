//! `hustler_nvngx.dll`, compiled by `build.rs`: makes the calls into `nvngx_dlssnr.dll`, whose
//! init answers only a caller whose file's path holds `nvngx.dll`. The file itself is not changed. From Darner (GPL-3.0-or-later).
//! `black_box` on each result keeps the call from becoming a jump, which would leave
//! the program as the caller the library sees.

use std::ffi::c_void;
use std::hint::black_box;

type Init = unsafe extern "C" fn(u64, *const u16, *mut c_void, u32, *const c_void) -> u32;
type Create = unsafe extern "C" fn(*mut c_void, i32, *mut c_void, *mut *mut c_void) -> u32;
type Evaluate = unsafe extern "C" fn(*mut c_void, *const c_void, *const c_void, *const c_void) -> u32;
type Release = unsafe extern "C" fn(*mut c_void) -> u32;

#[no_mangle]
pub unsafe extern "C" fn hustler_nr_init(f: Init, app: u64, path: *const u16, device: *mut c_void, version: u32, params: *const c_void) -> u32 {
    black_box(unsafe { f(app, path, device, version, params) })
}

#[no_mangle]
pub unsafe extern "C" fn hustler_nr_create(f: Create, list: *mut c_void, feature: i32, params: *mut c_void, handle: *mut *mut c_void) -> u32 {
    black_box(unsafe { f(list, feature, params, handle) })
}

#[no_mangle]
pub unsafe extern "C" fn hustler_nr_evaluate(f: Evaluate, list: *mut c_void, handle: *const c_void, params: *const c_void, progress: *const c_void) -> u32 {
    black_box(unsafe { f(list, handle, params, progress) })
}

#[no_mangle]
pub unsafe extern "C" fn hustler_nr_release(f: Release, handle: *mut c_void) -> u32 {
    black_box(unsafe { f(handle) })
}
