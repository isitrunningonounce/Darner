//! Base FOV at the title's final camera handoff, build b99f876b: one angle each through the
//! character's eyes and from behind, on foot and in a vehicle (`darner_game::settings::Fov`).
//! The view is the title's actual mode (2 first person, 0 third person); in a vehicle is
//! `darner_input::player_in_vehicle`, read only when the two angles of that view differ.
//!
//! References (MIT, no code imported): ChuangHoward902's FOV-wheel study,
//! commit 83a740dc, README (nominal vertical FOV and lens scaling), and
//! erfet/VI-FirstPerson, 03f6642e, src/main.cpp (final frame vs feedback).
//! The director selection and stack call site below come from the local build.
//! See also larpcity/larp#490 for the horizontal 16:9 convention.

use darner_game::settings::Fov;
use darner_loader::callhook::{self, Regs};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const PUBLISH_CALL: usize = 0x00c6_cb20;
const PUBLISH: usize = 0x00f5_1cb0;
const STACK_FRAME: usize = 0x1d0;
const FOV: usize = 0x50;
const VIEW_STATE: usize = 0x0507_3c20;
const VIEW_VTABLE: usize = 0x065b_7d70;
const VIEW_MODE: usize = 0x98;
const THIRD_PERSON: u32 = 0;
const FIRST_PERSON: u32 = 2;
const GAMEPLAY_VTABLE: usize = 0x065b_6020;
const GAMEPLAY: usize = 0x099f_ece8;
const DIRECTOR: usize = 0x098c_14e8;
const DIRECTORS: usize = 0x098c_14f4;
const CAMERA: usize = 0x098c_1580;
const CAMERA_CLASS: usize = 0x098c_1590;
const CAMERAS: usize = 0x098c_15b4;
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The angle the player asks for in each view of [`Fov::ALL`], in degrees from side to side (a float; 0: the engine's own; [`FOLLOWS`]:
/// the angle on foot of the same view).
static ASKED: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
const FOLLOWS: f32 = -1.0;

/// What the player asks for one view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Asked {
    /// The engine's own angle.
    Game,
    /// This angle, in degrees from side to side of a 16:9 picture.
    Degrees(f32),
    /// The angle on foot of the same view.
    AsOnFoot,
}

impl Asked {
    /// The setting's value for `view`: `None` is its default, which in a vehicle through the eyes is the angle on foot (as when one
    /// angle held for both); `0` is the game's own.
    pub fn from_setting(view: Fov, value: Option<f64>) -> Asked {
        match value {
            None if view == Fov::FirstInVehicle => Asked::AsOnFoot,
            Some(v) if v > 0.0 => Asked::Degrees(v as f32),
            _ => Asked::Game,
        }
    }
}

/// The angle for `view`.
pub fn set(view: Fov, asked: Asked) {
    let bits = match asked {
        Asked::Game => 0.0,
        Asked::Degrees(v) => v,
        Asked::AsOnFoot => FOLLOWS,
    };
    ASKED[view as usize].store(bits.to_bits(), Ordering::Release);
}

fn asked(view: Fov) -> f32 {
    f32::from_bits(ASKED[view as usize].load(Ordering::Acquire))
}

/// The angle asked for the title's view `mode`, 0 for the engine's own. `in_vehicle` is asked
/// only when it decides something: the view has a different angle in a vehicle than on foot.
fn angle_for(mode: u32, asked: impl Fn(Fov) -> f32, in_vehicle: impl FnOnce() -> bool) -> f32 {
    let (foot, vehicle) = match mode {
        FIRST_PERSON => (Fov::FirstOnFoot, Fov::FirstInVehicle),
        THIRD_PERSON => (Fov::ThirdOnFoot, Fov::ThirdInVehicle),
        _ => return 0.0,
    };
    let on_foot = asked(foot);
    let in_a_vehicle = Some(asked(vehicle)).filter(|&v| v != FOLLOWS).unwrap_or(on_foot);
    if on_foot.to_bits() == in_a_vehicle.to_bits() || !in_vehicle() { on_foot } else { in_a_vehicle }
}

fn trace_lens() -> bool {
    static TRACE: OnceLock<bool> = OnceLock::new();
    *TRACE.get_or_init(|| std::env::var("DARNER_TRACE_FOV").as_deref() == Ok("1"))
}

/// The reference is approximate. Apply a constant magnification change to
/// the actual lens so a zoom, including its easing, keeps the same ratio.
/// The frame copy at 0x53afaa0 accepts 1..=130 vertical degrees.
fn adjusted(native: f32, horizontal: f32) -> Option<f32> {
    if !(70.0..=120.0).contains(&horizontal) || !(1.0..=130.0).contains(&native) {
        return None;
    }
    let half_tan = |degrees: f32| (f64::from(degrees).to_radians() * 0.5).tan();
    let scale = half_tan(horizontal) * (9.0 / 16.0) / half_tan(54.0);
    let vertical = (2.0 * (half_tan(native) * scale).atan()).to_degrees() as f32;
    (1.0..=130.0).contains(&vertical).then_some(vertical)
}

#[derive(Clone, Copy)]
struct Selection {
    gameplay: usize,
    director: usize,
    directors: u32,
    camera: usize,
    cameras: u32,
    class: u32,
}

impl Selection {
    // The title's exclusive gameplay check (0x34fbb0), plus the camera
    // list built at 0xc6c7d9. Only accept the two gameplay classes tested
    // at 0xc6c67c and 0xc6c699. Skip blends and separate optical cameras.
    fn gameplay_only(self) -> bool {
        self.directors == 1
            && self.gameplay != 0
            && self.director == self.gameplay
            && self.cameras == 1
            && self.camera != 0
            && matches!(self.class, 0x1f13_c983 | 0xa2e9_2989)
    }

    /// The lens and the view mode (first or third person) it is for.
    ///
    /// # Safety
    /// A live gameplay selection with its director and a live or null view.
    unsafe fn lens(self, base: usize, view: usize) -> Option<(f32, u32)> {
        let director = self.director;
        // SAFETY: the live gameplay director's vtable, render state (0x5406d30),
        // contributing camera (0x53af744) and current child (0x420d51a).
        unsafe {
            if (director as *const usize).read() != base + GAMEPLAY_VTABLE
                || ((director + 0x258) as *const u32).read() != 1
                || ((director + 0x25e) as *const u8).read() != 0
                || ((director + 0x238) as *const usize).read() != self.camera
                || ((director + 0x910) as *const usize).read() != self.camera
            {
                return None;
            }
        }

        // Require the actual mode, 2 or 0, never the requested mode or its fallback.
        // SAFETY: the accessor returns a live view component or null. The
        // director's independent output frame was copied at 0x53af717.
        unsafe {
            if view == 0 || (view as *const usize).read() != base + VIEW_VTABLE {
                return None;
            }
            let mode = ((view + VIEW_MODE) as *const u32).read();
            if mode != FIRST_PERSON && mode != THIRD_PERSON {
                return None;
            }
            Some((((director + 0x180 + FOV) as *const f32).read(), mode))
        }
    }
}

// SAFETY: called synchronously by the camera thread between selection
// and publication, with the verified image mapped. The title holds both
// winning objects alive here. No object pointer survives this call.
unsafe fn gameplay_lens(base: usize) -> Option<(f32, u32)> {
    // SAFETY: the list counts, winners and class have just been committed
    // by 0xc6c9a7..0xc6caf5. All globals are in this build's mapped data.
    let selected = unsafe {
        Selection {
            gameplay: ((base + GAMEPLAY) as *const usize).read(),
            director: ((base + DIRECTOR) as *const usize).read(),
            directors: ((base + DIRECTORS) as *const u32).read(),
            camera: ((base + CAMERA) as *const usize).read(),
            cameras: ((base + CAMERAS) as *const u32).read(),
            class: ((base + CAMERA_CLASS) as *const u32).read(),
        }
    };
    if trace_lens() {
        static PREVIOUS: AtomicUsize = AtomicUsize::new(0);
        let state = ((selected.directors as usize) << 48)
            | ((selected.cameras as usize) << 32)
            | selected.class as usize;
        if PREVIOUS.swap(state, Ordering::Relaxed) != state {
            tracing::info!(
                "view FOV: directors={} cameras={} class={:08x} gameplay={}",
                selected.directors,
                selected.cameras,
                selected.class,
                selected.gameplay_only()
            );
        }
    }
    if !selected.gameplay_only() {
        return None;
    }

    // SAFETY: same zero-argument accessor as the F7 selector.
    let view_state =
        unsafe { std::mem::transmute::<usize, extern "C" fn() -> usize>(base + VIEW_STATE) };
    // SAFETY: selected is the live gameplay selection and the accessor
    // returns a live view component or null.
    unsafe { selected.lens(base, view_state()) }
}

fn apply(lens: &mut f32, native: f32, horizontal: f32) {
    // A different value is a later override or a reused, already adjusted
    // frame. Never derive a new angle from our previous output.
    if lens.to_bits() == native.to_bits()
        && let Some(value) = adjusted(native, horizontal)
    {
        *lens = value;
    }
}

unsafe extern "C" fn before_publish(regs: *mut Regs) {
    if Fov::ALL.iter().all(|&view| asked(view) <= 0.0) {
        return;
    }
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: callhook stores the original return slot at the end of Regs.
    let regs = unsafe { &*regs };
    let caller_sp = std::ptr::addr_of!(regs.ret) as usize + size_of::<u64>();
    if base == 0
        || regs.ret as usize != base + PUBLISH_CALL + 5
        || regs.rcx as usize != caller_sp + STACK_FRAME
    {
        return;
    }
    // SAFETY: checked publisher call, during the camera update.
    if let Some((native, mode)) = unsafe { gameplay_lens(base) } {
        let horizontal = angle_for(mode, asked, darner_input::player_in_vehicle);
        if horizontal == 0.0 {
            return;
        }
        // SAFETY: RCX points at the caller's aligned, private stack frame.
        // Only this field changes. The title publishes it at 0xf5202a.
        let lens = unsafe { &mut *((regs.rcx as usize + FOV) as *mut f32) };
        let before = *lens;
        apply(lens, native, horizontal);
        if trace_lens() {
            static FRAMES: AtomicUsize = AtomicUsize::new(0);
            let n = FRAMES.fetch_add(1, Ordering::Relaxed);
            if n < 3 || n.is_multiple_of(30) {
                tracing::info!(
                    "view FOV: frame={n} mode={mode} requested={horizontal} native={native:.3} input={before:.3} output={lens:.3}"
                );
            }
        }
    }
}

/// The program's file is the right one ([`super::install`]), so other code in one of these places is a mod's, mostly one for the field of view, which
/// gets into the program before this. The game starts all the same then: the angle is the mod's, and F1's rows for it do nothing.
///
/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) {
    // SAFETY: the caller's.
    if let Err(e) = unsafe { hook(base) } {
        tracing::warn!("{e}: a mod changed it. The field of view is left to that mod, and F1's rows for it do nothing");
    }
}

/// The first place that has not the bytes it should.
///
/// # Safety
/// All of them can be read.
unsafe fn changed(base: usize, checks: &[(usize, &[u8])]) -> Option<usize> {
    // SAFETY: the caller's.
    checks.iter().find(|(rva, expected)| unsafe { std::slice::from_raw_parts((base + rva) as *const u8, expected.len()) } != *expected).map(|c| c.0)
}

/// # Safety
/// See [`super::install`].
unsafe fn hook(base: usize) -> Result<(), String> {
    // lea rcx,[rsp+1d0h] immediately before the sole call to the publisher.
    // Check the stack argument, the publisher's copy and the FOV store.
    const CHECKS: &[(usize, &[u8])] = &[
        (PUBLISH_CALL - 8, &[0x48, 0x8d, 0x8c, 0x24, 0xd0, 1, 0, 0]),
        (0x00f5_202a, &[0xe8, 0x81, 0xd8, 0x45, 0x04]),
        (0x053a_fac5, &[0xc5, 0xfa, 0x11, 0x41, 0x50]),
        (VIEW_STATE, &[0x48, 0x83, 0xec, 0x28, 0xe8, 0xa7, 0, 0, 0]),
    ];
    // SAFETY: the hash pins all four ranges to mapped title code.
    if let Some(rva) = unsafe { changed(base, CHECKS) } {
        return Err(format!("the engine: the view's angle: other code at +{rva:#x}"));
    }

    // SAFETY: verified idle image. redirect_call also checks the original
    // call target and preserves the publisher's ABI and registers.
    unsafe { callhook::redirect_call(base + PUBLISH_CALL, base + PUBLISH, before_publish) }
        .map_err(|e| format!("the engine: the view's angle at +{PUBLISH_CALL:#x}: {e}"))?;
    BASE.store(base, Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: Selection = Selection {
        gameplay: 1,
        director: 1,
        directors: 1,
        camera: 2,
        cameras: 1,
        class: 0x1f13_c983,
    };

    #[test]
    fn a_place_a_mod_changed_is_named_and_the_rest_is_not() {
        let mut code = *b"abcdefgh";
        let checks: &[(usize, &[u8])] = &[(0, b"ab"), (3, b"def")];
        // SAFETY: both places are inside the text.
        assert_eq!(unsafe { changed(code.as_ptr() as usize, checks) }, None);
        code[4] = 0xe9;
        // SAFETY: as above.
        assert_eq!(unsafe { changed(code.as_ptr() as usize, checks) }, Some(3));
    }

    #[test]
    fn only_the_single_gameplay_camera_qualifies() {
        assert!(GAME.gameplay_only());
        assert!(
            Selection {
                class: 0xa2e9_2989,
                ..GAME
            }
            .gameplay_only()
        );
        for other in [
            Selection {
                director: 3,
                ..GAME
            },
            Selection {
                gameplay: 0,
                director: 0,
                ..GAME
            },
            Selection {
                directors: 2,
                ..GAME
            },
            Selection { camera: 0, ..GAME },
            Selection { cameras: 2, ..GAME },
            Selection { class: 0, ..GAME },
        ] {
            assert!(!other.gameplay_only());
        }
    }

    #[test]
    fn requires_a_current_first_or_third_person_view_and_matching_child() {
        let mut director = [0usize; 0x918 / 8];
        let mut view = [0usize; 0x100 / 8];
        director[0] = GAMEPLAY_VTABLE;
        director[0x258 / 8] = 1;
        director[0x238 / 8] = GAME.camera;
        director[0x910 / 8] = GAME.camera;
        director[(0x180 + FOV) / 8] = 54.0f32.to_bits() as usize;
        view[0] = VIEW_VTABLE;
        let read = |director: &[usize], view: &[usize]| {
            let address = director.as_ptr() as usize;
            let selected = Selection {
                director: address,
                gameplay: address,
                ..GAME
            };
            // SAFETY: aligned local arrays covering all the fields above.
            unsafe { selected.lens(0, view.as_ptr() as usize) }
        };
        for mode in [1, 3, 4] {
            view[VIEW_MODE / 8] = mode;
            assert_eq!(read(&director, &view), None);
        }
        view[VIEW_MODE / 8] = 0;
        assert_eq!(read(&director, &view), Some((54.0, THIRD_PERSON)));
        view[VIEW_MODE / 8] = 2;
        assert_eq!(read(&director, &view), Some((54.0, FIRST_PERSON)));
        for offset in [0, 0x238, 0x258, 0x910] {
            let mut other = director;
            other[offset / 8] = 0;
            assert_eq!(read(&other, &view), None);
        }
        view[0] = 0;
        assert_eq!(read(&director, &view), None);
    }

    #[test]
    fn each_view_takes_its_own_angle_and_asks_for_the_vehicle_only_when_it_matters() {
        let angles = |view| match view {
            Fov::FirstOnFoot => 90.0,
            Fov::FirstInVehicle => 100.0,
            Fov::ThirdOnFoot => 75.0,
            Fov::ThirdInVehicle => 0.0,
        };
        let never = || -> bool { panic!("the vehicle was asked for") };
        assert_eq!(angle_for(FIRST_PERSON, angles, || false), 90.0);
        assert_eq!(angle_for(FIRST_PERSON, angles, || true), 100.0);
        assert_eq!(angle_for(THIRD_PERSON, angles, || false), 75.0);
        // (The engine's own lens behind a vehicle, though one is set on foot.)
        assert_eq!(angle_for(THIRD_PERSON, angles, || true), 0.0);
        // Neither of the other modes has an angle, and none asks.
        for mode in [1, 3, 4] {
            assert_eq!(angle_for(mode, angles, never), 0.0);
        }
        // The same angle (or none) in both: no question about the vehicle.
        let same = |view| if matches!(view, Fov::FirstOnFoot | Fov::FirstInVehicle) { 95.0 } else { 0.0 };
        assert_eq!(angle_for(FIRST_PERSON, same, never), 95.0);
        assert_eq!(angle_for(THIRD_PERSON, same, never), 0.0);
    }

    #[test]
    fn the_settings_reach_their_own_view() {
        for (i, &view) in Fov::ALL.iter().enumerate() {
            set(view, Asked::Degrees(70.0 + i as f32));
        }
        assert_eq!(Fov::ALL.map(asked), [70.0, 71.0, 72.0, 73.0]);
        set(Fov::ThirdOnFoot, Asked::Game);
        assert_eq!(asked(Fov::ThirdOnFoot), 0.0);
        assert_eq!(asked(Fov::FirstOnFoot), 70.0);
        for view in Fov::ALL {
            set(view, Asked::Game);
        }
    }

    #[test]
    fn in_a_vehicle_through_the_eyes_the_angle_on_foot_holds_until_one_is_chosen() {
        // (A file from before, with only `first_person_fov`: its angle still holds in a vehicle.)
        assert_eq!(Asked::from_setting(Fov::FirstInVehicle, None), Asked::AsOnFoot);
        assert_eq!(Asked::from_setting(Fov::FirstInVehicle, Some(0.0)), Asked::Game);
        assert_eq!(Asked::from_setting(Fov::FirstInVehicle, Some(95.0)), Asked::Degrees(95.0));
        for view in [Fov::FirstOnFoot, Fov::ThirdOnFoot, Fov::ThirdInVehicle] {
            assert_eq!(Asked::from_setting(view, None), Asked::Game);
        }
        let angles = |follows: f32| {
            move |view| match view {
                Fov::FirstOnFoot => 90.0,
                Fov::FirstInVehicle => follows,
                _ => 0.0,
            }
        };
        let never = || -> bool { panic!("the vehicle was asked for") };
        // As on foot: the same angle in the vehicle, and nobody asks where the player is.
        assert_eq!(angle_for(FIRST_PERSON, angles(FOLLOWS), never), 90.0);
        // The game's own, chosen: the engine's lens in the vehicle.
        assert_eq!(angle_for(FIRST_PERSON, angles(0.0), || true), 0.0);
        assert_eq!(angle_for(FIRST_PERSON, angles(0.0), || false), 90.0);
    }

    #[test]
    fn horizontal_reference_and_relative_zoom_are_preserved() {
        for degrees in 70..=120 {
            let requested = degrees as f32;
            let normal = adjusted(54.0, requested).unwrap();
            let zoom = adjusted(27.0, requested).unwrap();
            let tangent = |v: f32| (v.to_radians() * 0.5).tan();
            let horizontal = (2.0 * (tangent(normal) * (16.0 / 9.0)).atan()).to_degrees();
            assert!((horizontal - requested).abs() < 0.0001);
            assert!(
                (tangent(zoom) / tangent(normal) - tangent(27.0) / tangent(54.0)).abs() < 0.00001
            );
        }
    }

    #[test]
    fn never_rescales_a_reused_frame_or_replaces_an_override() {
        let mut frame = 54.0;
        let expected = adjusted(54.0, 110.0).unwrap();
        for _ in 0..100 {
            apply(&mut frame, 54.0, 110.0);
            assert_eq!(frame, expected);
        }
        let mut other = 24.0;
        apply(&mut other, 54.0, 110.0);
        assert_eq!(other, 24.0);
    }

    #[test]
    fn invalid_lenses_are_untouched() {
        for native in [0.0, -1.0, 131.0, f32::NAN, f32::INFINITY] {
            assert_eq!(adjusted(native, 90.0), None);
        }
        for target in [0.0, 69.0, 121.0, f32::NAN, f32::INFINITY] {
            assert_eq!(adjusted(54.0, target), None);
        }
        assert_eq!(adjusted(130.0, 120.0), None);
    }
}
