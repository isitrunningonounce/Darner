//! What the game's PlayStation 5 program does in another way for a DualSense, while one has the haptics here. (Ported from VODKA's `gameinput/haptics.rs`,
//! `ps5_rumble.rs` and `engine_haptics.rs`, which are after Chris346logo's `dualsense-ps5-parity` 1.3; all GPL-3.0-or-later.)
//!
//! - **The haptics' level.** The program gives the haptic sounds the level `Haptics_XBOX_Gain` of the game's sound settings, 0 dB. The settings have the
//!   PlayStation 5's too, +20 dB, and that is asked for here. (Nothing but such a pad ever plays them.)
//! - **The motors' levels.** Both programs work out a rumble in the same way up to three small functions, which share a strength out between the two
//!   motors of their own pad:
//!   - the curve `0x43A2BA0`, for a rumble with one strength and for the scripts' shakes: below 0.1 a PlayStation 5 turns the light motor alone, never
//!     slower than 0.42; from there the heavy one, and from 0.9 both. (This program: the light one from 0.004 on, and from 0.5 the heavy one as well.);
//!   - the shake `0x112D920`, for vehicles, weapons and impacts: a PlayStation 5 turns both the same. (This program: the light one alone below 0.2.);
//!   - its copy `0x2234860`, for the rumble that some sounds carry (engine, driving, burnout). A PlayStation 5 has none of it: its pad plays those sounds'
//!     haptics. Both together would be the same thing twice, so it is left out.
//! - **A car's engine.** How strong its haptics are follows a curve of the sound settings, looked up by the kind of vehicle (`0x83CA10`). The two programs
//!   ask for other curves: with this one's the haptics fade as the revs and the speed go up, with the PlayStation 5's a floored car is at its strongest.
//!
//! Without a DualSense that has the haptics, and while another pad is in the player's hands, all of it but the level is the program's own.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

/// `mov edx, "Haptics_XBOX_Gain"` as the sound settings' names are made known, and the same with `Haptics_PS5_Gain`. (Their hashes.)
const GAIN: usize = 0x5AD_0DD4;
const XBOX_GAIN: [u8; 5] = [0xBA, 0x1B, 0x18, 0x13, 0xF6];
const PS5_GAIN: [u8; 5] = [0xBA, 0x79, 0xF1, 0x2A, 0xE4];

/// `vmovss xmm0, [rip+..]; vxorps xmm2, xmm2, xmm2; vminss xmm0, xmm0, xmm1`.
const CURVE: usize = 0x43A_2BA0;
const CURVE_ENTRY: [u8; 16] = [0xC5, 0xFA, 0x10, 0x05, 0x30, 0x43, 0xC2, 0x01, 0xC5, 0xE8, 0x57, 0xD2, 0xC5, 0xFA, 0x5D, 0xC1];
/// `sub rsp, 0x38; vmulss xmm0, xmm1, [rip+..]`, twice.
const SHAKE: usize = 0x112_D920;
const SHAKE_ENTRY: [u8; 12] = [0x48, 0x83, 0xEC, 0x38, 0xC5, 0xF2, 0x59, 0x05, 0x64, 0xA8, 0x71, 0x05];
const TRACKS: usize = 0x223_4860;
const TRACKS_ENTRY: [u8; 12] = [0x48, 0x83, 0xEC, 0x38, 0xC5, 0xF2, 0x59, 0x05, 0x24, 0x39, 0x61, 0x04];
/// What the two hand their levels to, the object they do it with, and the factor that the player's strength is there: what [`SHAKE_ENTRY`] multiplies by.
pub(crate) const SUBMIT: usize = 0x112_D9D0;
const SHAKES: usize = 0xAB7_78D0;
pub(crate) const FACTOR: usize = 0x684_8190;

/// `dec ecx; cmp ecx, 4`, and what it asks for the settings with the name in `ecx`.
const VEHICLE: usize = 0x83_CA10;
const VEHICLE_ENTRY: [u8; 5] = [0xFF, 0xC9, 0x83, 0xF9, 0x04];
pub(crate) const FIND: usize = 0x83_CA40;
/// The PlayStation 5's names for the kinds of vehicle 1, 2, 3 and 5. (The fourth has none in either program.)
const VEHICLES: [u32; 5] = [0xB021_20B1, 0x95E6_2057, 0x9FEE_C5BD, 0, 0x8097_C4C8];

static BASE: AtomicUsize = AtomicUsize::new(0);
static OWN_CURVE: AtomicUsize = AtomicUsize::new(0);
static OWN_SHAKE: AtomicUsize = AtomicUsize::new(0);
static OWN_TRACKS: AtomicUsize = AtomicUsize::new(0);
static OWN_VEHICLE: AtomicUsize = AtomicUsize::new(0);

/// Puts all of it in place, or nothing.
///
/// # Safety
/// `base` is where the program's image of `size` bytes is mapped, and nothing of it runs yet.
pub(super) unsafe fn install(base: usize, size: usize) -> Result<(), String> {
    let hooks = [
        (CURVE, &CURVE_ENTRY[..], &[4][..], curve as *const () as usize, &OWN_CURVE),
        (SHAKE, &SHAKE_ENTRY[..], &[8][..], shake as *const () as usize, &OWN_SHAKE),
        (TRACKS, &TRACKS_ENTRY[..], &[8][..], tracks as *const () as usize, &OWN_TRACKS),
        (VEHICLE, &VEHICLE_ENTRY[..], &[][..], vehicle as *const () as usize, &OWN_VEHICLE),
    ];
    for (rva, code) in hooks.iter().map(|&(rva, entry, ..)| (rva, entry)).chain([(GAIN, &XBOX_GAIN[..])]) {
        // SAFETY: mapped code, inside the image.
        if rva + code.len() > size || unsafe { std::slice::from_raw_parts((base + rva) as *const u8, code.len()) } != code {
            return Err(format!("the program's code at +{rva:#x} is not as expected"));
        }
    }
    BASE.store(base, Ordering::Release);
    for (rva, entry, relative, hook, own) in hooks {
        // SAFETY: whole instructions at a function's beginning, the operands relative to them named; each hook has its function's signature.
        unsafe { darner_loader::detour(base + rva, entry, relative, hook, own) }.map_err(|why| format!("+{rva:#x}: {why}"))?;
    }
    // SAFETY: one whole instruction for another as long, compared above.
    unsafe { darner_loader::patch(base + GAIN, &XBOX_GAIN, &PS5_GAIN) }.map_err(|why| format!("+{GAIN:#x}: {why}"))
}

/// A PlayStation 5's levels for the strength `x`: the heavy motor's, and the light one's.
fn split(x: f32) -> (f32, f32) {
    // (Not a number: none.)
    let x = x.max(0.0).min(1.0);
    match x {
        0.0 => (0.0, 0.0),
        x if x < 0.1 => (0.0, x * 5.833_333_5 + 0.416_666_7),
        x => (x * 0.925 + 0.075, if x < 0.9 { 0.0 } else { 1.0 }),
    }
}

/// In front of the curve: `object` gets the light level at +0x10 and the heavy one at +0x14.
extern "system" fn curve(object: *mut u8, strength: f32) {
    if super::playing() {
        let (heavy, light) = split(strength);
        // SAFETY: the program's object, as its own function writes it.
        unsafe {
            object.add(0x10).cast::<f32>().write_unaligned(light);
            object.add(0x14).cast::<f32>().write_unaligned(heavy);
        }
        return;
    }
    // SAFETY: the function as it was.
    unsafe { std::mem::transmute::<usize, extern "system" fn(*mut u8, f32)>(OWN_CURVE.load(Ordering::Relaxed))(object, strength) }
}

/// A PlayStation 5's level for a shake of the strength `x`, for both motors, of 256.
fn level(x: f32) -> i32 {
    x.max(0.0).min(1.0).mul_add(254.0, 1.0) as i32
}

/// In front of the shake: milliseconds, strength, and how long until it begins.
extern "system" fn shake(duration: i32, strength: f32, delay: i32) -> usize {
    if super::playing() {
        let base = BASE.load(Ordering::Relaxed);
        // SAFETY: a number in the program's data, which it reads in the same way here; and its function, called as it is called here.
        unsafe {
            let level = level(strength * ((base + FACTOR) as *const f32).read_volatile());
            let submit = std::mem::transmute::<usize, extern "system" fn(usize, i32, i32, i32, i32, i32) -> usize>(base + SUBMIT);
            return submit(base + SHAKES, duration, level, duration, level, delay);
        }
    }
    // SAFETY: the function as it was.
    unsafe { std::mem::transmute::<usize, extern "system" fn(i32, f32, i32) -> usize>(OWN_SHAKE.load(Ordering::Relaxed))(duration, strength, delay) }
}

/// In front of its copy for the sounds' rumble. (Nobody reads what it returns.)
extern "system" fn tracks(duration: i32, strength: f32) -> usize {
    if super::playing() {
        return 0;
    }
    // SAFETY: the function as it was.
    unsafe { std::mem::transmute::<usize, extern "system" fn(i32, f32) -> usize>(OWN_TRACKS.load(Ordering::Relaxed))(duration, strength) }
}

/// In front of the search for a kind of vehicle's settings: where they are, or nought.
extern "system" fn vehicle(kind: u32) -> usize {
    let name = kind.checked_sub(1).and_then(|at| VEHICLES.get(at as usize)).copied().filter(|&name| name != 0);
    if let Some(name) = name.filter(|_| super::playing()) {
        // SAFETY: the program's function, called as its own search calls it.
        let found = unsafe { std::mem::transmute::<usize, extern "system" fn(u32) -> usize>(BASE.load(Ordering::Relaxed) + FIND)(name) };
        static TOLD: AtomicU8 = AtomicU8::new(0);
        let told = 1 << (kind - 1);
        if TOLD.fetch_or(told, Ordering::Relaxed) & told == 0 {
            tracing::info!(kind, found = found != 0, "haptics: the settings of the PlayStation 5's program for a vehicle's engine");
        }
        if found != 0 {
            return found;
        }
    }
    // SAFETY: the function as it was.
    unsafe { std::mem::transmute::<usize, extern "system" fn(u32) -> usize>(OWN_VEHICLE.load(Ordering::Relaxed))(kind) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strength_is_shared_out_as_on_a_playstation_5() {
        let close = |is: (f32, f32), wanted: (f32, f32)| (is.0 - wanted.0).abs() < 1e-4 && (is.1 - wanted.1).abs() < 1e-4;
        // A script's shake of 2 of 256 is one that is felt.
        for (x, wanted) in [
            (0.0, (0.0, 0.0)),
            (-1.0, (0.0, 0.0)),
            (f32::NAN, (0.0, 0.0)),
            (2.0 / 256.0, (0.0, 0.4622)),
            (0.5, (0.5375, 0.0)),
            (0.95, (0.95375, 1.0)),
            (2.0, (1.0, 1.0)),
        ] {
            assert!(close(split(x), wanted), "{x}: {:?}", split(x));
        }
        assert_eq!([0.0, 0.02, 0.5, 2.0, -1.0, f32::NAN].map(level), [1, 6, 128, 255, 1, 1]);
    }
}
