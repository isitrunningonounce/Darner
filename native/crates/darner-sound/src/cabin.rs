//! In a car in first person the game hears from a point beside the car's middle, so the engine and the exhaust come from one side. With the row on
//! (F1, "Centred car sound") that point is moved sideways onto the car's middle, after the game has placed it; which way it faces and how far forward
//! it is stay the game's. Everything near is heard from there, not the engine alone, so it is off as it comes.
//!
//! The cause, the place and the way are oQualy's (issue 1437), ported from their `QualyInteriorAudioFix` 0.2.
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Threading::GetCurrentProcess;

/// The one call that asks where the listener is, and the function it calls.
const SITE: (usize, [u8; 5]) = (0xB4_28A7, [0xE8, 0x94, 0x09, 0x00, 0x00]);
const PLACES: usize = 0xB4_3240;
/// What says that the places read below are where they are thought to be.
const EXPECTED: &[(usize, &[u8])] = &[
    (PLACES, &[0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0x80, 0, 0, 0, 0x48, 0x8B, 0x9C, 0x24, 0xC0, 0, 0, 0, 0x48, 0x89, 0xD6, 0x85, 0xC9, 0x75, 0x69]),
    (0x93_4BF5, &[0xC5, 0xF8, 0x28, 0x40, 0x70, 0x48, 0x8D, 0x5C, 0x24, 0x50]),
    (0xC4_9B5D, &[0xC5, 0xF8, 0x28, 0x70, 0x50, 0xC5, 0xC0, 0x57, 0xFF]),
    (0x4DD_7510, &[0x48, 0x83, 0xEC, 0x28, 0xE8, 0x27, 0, 0, 0, 0x48, 0x85, 0xC0, 0x74, 0x0F, 0xF6, 0x40, 0x10, 0x20]),
];
const GAMEPLAY: usize = 0x99F_ECE8;
const DOMINANT: usize = 0x98C_14E8;
const LOCAL_PLAYER: usize = 0xAB5_6E38;
const PED_STRIDE: usize = 0xABB_EECC;
const PED_MAP: usize = 0xABB_EED8;
const PED_POOLS: usize = 0xABB_EEE8;
/// The game is paused, by any of the three.
const PAUSED: [usize; 3] = [0x984_8C01, 0xABB_E2E0, 0xABB_E2E1];

static ON: AtomicBool = AtomicBool::new(false);
/// Where the program begins, once the call is ours.
static BASE: AtomicUsize = AtomicUsize::new(0);

/// The row in the menu: at once.
pub fn car_center(on: bool) {
    ON.store(on, Relaxed);
    if on && BASE.load(Acquire) == 0 {
        tracing::warn!("sound: the car's sound cannot be centred in this build of the game");
    }
}

/// Puts ours in the place of the call, where the program is the one all of this was read in.
///
/// # Safety
/// `base` is where the program is mapped, and nothing of it runs yet.
pub(crate) unsafe fn install(base: usize) {
    // SAFETY: inside the program's code, by contract.
    let same = |&(rva, bytes): &(usize, &[u8])| unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) } == bytes;
    if !EXPECTED.iter().all(same) {
        tracing::info!("sound: the car's sound is left as the game places it: the program is another there");
        return;
    }
    BASE.store(base, Release);
    // SAFETY: a call of five bytes, and ours has the signature of what it called.
    if let Err(e) = unsafe { darner_loader::call_site(base + SITE.0, &SITE.1, listener as *const () as usize) } {
        BASE.store(0, Release);
        tracing::warn!("sound: the car's sound is left as the game places it: {e}");
    }
}

type Places = unsafe extern "system" fn(u32, *const f32, u32, u32, *mut f32);

unsafe extern "system" fn listener(selector: u32, offset: *const f32, opt: u32, extra: u32, result: *mut f32) {
    let base = BASE.load(Acquire);
    // SAFETY: the function the call had, with what it was given.
    unsafe { std::mem::transmute::<usize, Places>(base + PLACES)(selector, offset, opt, extra, result) };
    if !ON.load(Relaxed) || selector != 0 || offset.is_null() || result.is_null() {
        return;
    }
    // SAFETY: four numbers, which the function just read.
    if unsafe { std::slice::from_raw_parts(offset, 4) } != [-1.0; 4] {
        return;
    }
    crate::guard((), || {
        let read = |at: usize, into: &mut [u8]| readable(at, into);
        let Some(car) = car_in_first_person(&read, base) else { return };
        let Some(pose) = floats(&read, car + 0x40) else { return };
        // SAFETY: sixteen numbers the function just wrote for the caller.
        let heard = unsafe { &mut *result.cast::<[f32; 16]>() };
        center(heard, &pose);
    });
}

/// The game's memory, where there may be none: whether it was read.
fn readable(at: usize, into: &mut [u8]) -> bool {
    let mut got = 0;
    // SAFETY: a buffer of ours and its length; Windows says when there is nothing at `at`.
    unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const c_void, into.as_mut_ptr().cast(), into.len(), Some(&mut got)) }.is_ok() && got == into.len()
}

type Read<'a> = dyn Fn(usize, &mut [u8]) -> bool + 'a;

fn bytes<const N: usize>(read: &Read, at: usize) -> Option<[u8; N]> {
    let mut b = [0; N];
    ((0x1_0000..0x7FFF_FFFF_0000).contains(&at) && read(at, &mut b)).then_some(b)
}
fn byte(read: &Read, at: usize) -> Option<u8> {
    bytes::<1>(read, at).map(|b| b[0])
}
fn word(read: &Read, at: usize) -> Option<u32> {
    bytes(read, at).map(u32::from_le_bytes)
}
fn pointer(read: &Read, at: usize) -> Option<usize> {
    bytes(read, at).map(u64::from_le_bytes).map(|p| p as usize).filter(|p| (0x1_0000..0x7FFF_FFFF_0000).contains(p))
}
fn floats(read: &Read, at: usize) -> Option<[f32; 16]> {
    let b = bytes::<64>(read, at)?;
    Some(std::array::from_fn(|i| f32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]])))
}

/// The car the player sits in, while the view is through their eyes and nothing is paused. Cars only: no bikes, boats or aircraft.
fn car_in_first_person(read: &Read, base: usize) -> Option<usize> {
    let view = pointer(read, base + GAMEPLAY)?;
    if pointer(read, base + DOMINANT)? != view || byte(read, view + 0xBEC)? != 1 || PAUSED.iter().any(|&p| byte(read, base + p) != Some(0)) {
        return None;
    }
    let player = pointer(read, base + LOCAL_PLAYER)?;
    let handle = word(read, player + 0x9C)? as usize;
    if byte(read, player + 0x30)? != 3 || handle & 0x003E_0000 != 0x6_0000 || handle & 0x1_FFFF >= 0x1_0000 {
        return None;
    }
    let stride = word(read, base + PED_STRIDE)? as usize;
    if stride <= 0x47 || stride > 0x400 {
        return None;
    }
    let (map, pools) = (pointer(read, base + PED_MAP).filter(|m| m & 1 == 0)?, pointer(read, base + PED_POOLS)?);
    // (The player's part that knows the vehicle, and an older one that does too.)
    [(0x47, 0x10, 0x20, 0x898), (0x46, 0xDB2, 1, 0xDA0)].into_iter().find_map(|(id, flags_at, flag, vehicle_at)| {
        let slot = u16::from_le_bytes(bytes(read, map + 2 * ((handle & 0x1_FFFF) * stride + id))?);
        let size = word(read, pools + 16 * id + 8)? as usize;
        if slot == 0xFFFF || size < vehicle_at + 8 || size > 0x4_0000 {
            return None;
        }
        let part = pointer(read, pools + 16 * id)? + usize::from(slot) * size;
        if byte(read, part + flags_at)? & flag == 0 {
            return None;
        }
        let vehicle = pointer(read, part + vehicle_at)? & !0xF;
        let model = pointer(read, vehicle + 0x20)?;
        let car = byte(read, vehicle + 0x30)? == 2 && byte(read, model + 0x99)? & 7 == 5 && word(read, model + 0x1DC)? == 0;
        car.then_some(vehicle)
    })
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Three rows at right angles, each of length one.
fn upright(m: &[f32; 16]) -> bool {
    let rows = [&m[0..3], &m[4..7], &m[8..11]];
    (0..3).all(|i| (i..3).all(|j| (dot(rows[i], rows[j]) - f32::from(u8::from(i == j))).abs() < 0.06))
}

/// Moves `heard` (a pose: three rows, then where) along the car's sideways axis onto its middle. The car's place is in two parts: metres, and in the
/// last word the cells of 32 m across and along. How far it was moved; nothing where the numbers are not those of somebody inside the car.
fn center(heard: &mut [f32; 16], car: &[f32; 16]) -> Option<f32> {
    if !upright(car) || !upright(heard) {
        return None;
    }
    let cells = car[15].to_bits();
    let middle = [car[12] + 32.0 * f32::from(cells as u16 as i16), car[13] + 32.0 * f32::from((cells >> 16) as u16 as i16), car[14]];
    let from = [heard[12] - middle[0], heard[13] - middle[1], heard[14] - middle[2]];
    // (Further than 6 m: not this car. NaN fails too.)
    if !(dot(&from, &from) <= 36.0) {
        return None;
    }
    let aside = dot(&from, &car[0..3]) / dot(&car[0..3], &car[0..3]);
    if !(0.02..=1.5).contains(&aside.abs()) {
        return None;
    }
    for i in 0..3 {
        heard[12 + i] -= aside * car[i];
    }
    Some(-aside)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(at: [f32; 3], cells: [i16; 2]) -> [f32; 16] {
        let packed = u32::from(cells[0] as u16) | u32::from(cells[1] as u16) << 16;
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, at[0], at[1], at[2], f32::from_bits(packed)]
    }

    #[test]
    fn the_listener_goes_to_the_cars_middle_and_no_further() {
        // Two cells across and one back: the car is at (69, -29, 4).
        let car = pose([5.0, 3.0, 4.0], [2, -1]);
        let mut heard = pose([69.4, -29.3, 4.9], [0, 0]);
        let moved = center(&mut heard, &car).expect("somebody inside");
        assert!((moved + 0.4).abs() < 1e-3 && (heard[12] - 69.0).abs() < 1e-3);
        // Forward and up stay.
        assert_eq!((heard[13], heard[14]), (-29.3, 4.9));
        // Far from this car, or beside it: left as the game has it.
        for at in [[90.0, -29.0, 4.0], [71.0, -29.0, 4.0]] {
            let mut heard = pose(at, [0, 0]);
            assert_eq!(center(&mut heard, &car), None);
            assert_eq!(heard[12], at[0]);
        }
        assert_eq!(center(&mut pose([69.4, -29.0, 4.0], [0, 0]), &[0.0; 16]), None);
        assert_eq!(center(&mut pose([f32::NAN, -29.0, 4.0], [0, 0]), &car), None);
    }

    #[test]
    fn nothing_is_taken_for_a_car_where_there_is_no_game() {
        assert_eq!(car_in_first_person(&|_, _| false, 0x1_4000_0000), None);
        assert!(!readable(0x10, &mut [0; 4]));
    }
}
