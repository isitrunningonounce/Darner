//! The title's idle camera comes when nobody touches the controls; the scene
//! hold keeps it away with a step too small to see. This runs the same step
//! without a scene, for VIrage runs and any mod or bench without
//! `DARNER_SCENE`.
//!
//! Off by default: the idle camera is the title's own behaviour for an idle
//! player. `DARNER_IDLE_CAMERA=1` (or `on`) turns it on, and so does "Compare a change" in F1 while it
//! measures ([`crate::compare`]): a camera that wanders off shows another picture in every turn.
//!
//! The keeper holds back while the player is in a menu, a cutscene, without a
//! ped, or while a scene of ours runs (two steppers would add up).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use crate::scripthook::{self, Native};

const SET_CONTROL_VALUE_NEXT_FRAME: Native = Native { rva: 0x4BD_5E70, hash: 0x045C_4FA1_175D_A798 };
const IS_CINEMATIC_IDLE_CAM_RENDERING: Native = Native { rva: 0x3CD_3DC0, hash: 0x7A1B_32DF_74B5_2D9A };
const IS_CUTSCENE_PLAYING: Native = Native { rva: 0x4BF_56C0, hash: 0x5729_0336_25ED_A6F2 };

const NATIVES: [Native; 3] = [SET_CONTROL_VALUE_NEXT_FRAME, IS_CINEMATIC_IDLE_CAM_RENDERING, IS_CUTSCENE_PLAYING];

/// The player is walked this often so the idle camera does not come.
const STEP_EVERY: u32 = 120;
/// So many ticks the stick is held for one.
const STEP_TICKS: u32 = 4;
/// Of 1; the least that keeps the idle camera away.
const LEAST: f32 = 0.01;
/// The walk controls: `INPUT_MOVE_UP_ONLY` (0 to 1) and `INPUT_MOVE_DOWN_ONLY` (-1 is forward).
const WALK: [(u32, f32); 2] = [(0x8FD0_15D8, 1.0), (0xFDA8_3190, -1.0)];
/// The player has the controls until this long after the last touch.
const THEIRS: Duration = Duration::from_secs(10);
/// The player ped's pointer in the title's data (`scene/natives.rs`).
const PLAYER_PED: usize = 0xAB5_6E38;

static WANTED: OnceLock<bool> = OnceLock::new();
static TICKS: AtomicU32 = AtomicU32::new(0);
static LAST_FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
static IDLE: AtomicBool = AtomicBool::new(false);
/// Whether the last tick was held back (for the transition line).
static HELD: AtomicBool = AtomicBool::new(false);

/// Whether the keeper is on (`DARNER_IDLE_CAMERA`).
pub(crate) fn wanted_of(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes")
}

/// The switch, logged once.
fn wanted() -> bool {
    *WANTED.get_or_init(|| {
        let on = std::env::var("DARNER_IDLE_CAMERA").map(|v| wanted_of(&v)).unwrap_or(false);
        tracing::info!(on, "idle camera keeper: DARNER_IDLE_CAMERA");
        on
    })
}

/// Whether the title's idle camera is up, as far as the keeper sees: it looks only while it runs.
pub(crate) fn is_up() -> bool {
    IDLE.load(Ordering::Relaxed)
}

/// After [`scripthook::install`]; the keeper runs only when wanted, or while something is compared.
pub(crate) fn install() {
    _ = wanted();
    if !scripthook::check(&NATIVES) {
        tracing::warn!("idle camera keeper: the script update is not hooked or a script function is not where it should be; no stepping");
        return;
    }
    if !crate::engine::cutscene_question::safe() {
        tracing::warn!("idle camera keeper: the cutscene question is not hooked; no stepping");
        return;
    }
    scripthook::each_update(tick);
    if wanted() {
        tracing::info!("idle camera keeper: the player steps without a scene");
    }
}

/// One script update: once per frame, never inside a scene, menu, cutscene or without a ped.
fn tick() {
    if !wanted() && !crate::compare::runs() {
        IDLE.store(false, Ordering::Relaxed);
        return;
    }
    if crate::scene::running() {
        held("scene");
        return;
    }
    let frame = crate::render::frames::now();
    if LAST_FRAME.swap(frame, Ordering::Relaxed) == frame {
        return;
    }
    if let Some(why) = held_back(menu(), cutscene(), ped()) {
        held(why);
        return;
    }
    released();
    let ticks = TICKS.fetch_add(1, Ordering::Relaxed);
    let theirs = darner_input::untouched_for().is_some_and(|ago| ago < THEIRS);
    // SAFETY: on the script thread, after its update; the function was checked in `install`.
    let idle = unsafe { scripthook::call(IS_CINEMATIC_IDLE_CAM_RENDERING, &[])[0] & 0xFF != 0 };
    if idle != IDLE.load(Ordering::Relaxed) {
        IDLE.store(idle, Ordering::Relaxed);
        tracing::info!("idle camera keeper: the title's idle camera {}", if idle { "came: the player steps until it goes" } else { "is gone" });
    }
    if let Some(forward) = step_of(ticks, idle, theirs) {
        step(forward);
    }
}

/// Somebody plays: no cutscene, and the player is there. On the script thread only, where the cutscene question is hooked.
pub(crate) fn played() -> bool {
    !cutscene() && ped()
}

/// Why the keeper holds back: the player is in a menu, a cutscene plays, or there is no ped. `None`: the keeper may step.
fn held_back(menu: bool, cutscene: bool, ped: bool) -> Option<&'static str> {
    if menu {
        Some("menu")
    } else if cutscene {
        Some("cutscene")
    } else if !ped {
        Some("no ped")
    } else {
        None
    }
}

/// The player is in a menu: the title's own (pause, map, frontend, shop, modal) or Darner's F1 panel.
fn menu() -> bool {
    darner_input::menu_or_paused().is_some() || darner_input::paused() || crate::panels::open()
}

/// Whether a cutscene plays. The title's cutscene question is hooked (`install` checked `safe()`), so it answers 0 while the world loads.
fn cutscene() -> bool {
    // SAFETY: on the script thread, after its update; the function was checked in `install`.
    unsafe { scripthook::call(IS_CUTSCENE_PLAYING, &[])[0] & 0xFF != 0 }
}

/// Whether the player ped exists (the pointer `scene/natives.rs` reads).
fn ped() -> bool {
    let base = scripthook::base();
    // SAFETY: the title's image is mapped and the pointer is in its data.
    base != 0 && unsafe { ((base + PLAYER_PED) as *const usize).read_volatile() != 0 }
}

/// Log the transition to held and remember it.
fn held(why: &'static str) {
    if !HELD.swap(true, Ordering::Relaxed) {
        tracing::info!("idle camera keeper: held back ({why})");
    }
}

/// Log the transition to free and remember it.
fn released() {
    if HELD.swap(false, Ordering::Relaxed) {
        tracing::info!("idle camera keeper: free again");
    }
}

/// Whether this tick steps, and which way: the scene hold's schedule.
/// `None`: no step (the player has the controls, or the tick is not one).
fn step_of(ticks: u32, idle: bool, theirs: bool) -> Option<bool> {
    if theirs {
        return None;
    }
    let every = if idle { STEP_TICKS } else { STEP_EVERY };
    (ticks % every < STEP_TICKS && (idle || ticks >= STEP_EVERY)).then(|| ticks / every % 2 == 1)
}

fn step(forward: bool) {
    for (control, way) in WALK {
        // (`INPUT_MOVE_UP_ONLY` knows no way back.)
        if forward || way < 0.0 {
            let value = if forward { way * LEAST } else { -way * LEAST };
            // SAFETY: on the script thread, after its update; the function was checked in `install`.
            unsafe {
                scripthook::call(SET_CONTROL_VALUE_NEXT_FRAME, &[0, u64::from(control), u64::from(value.to_bits())]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_steps_now_and_then_but_not_for_whoever_plays() {
        // Nothing before the first step.
        for ticks in 0..STEP_EVERY {
            assert_eq!(step_of(ticks, false, false), None, "tick {ticks}");
        }
        // Four ticks forward from the first.
        for ticks in STEP_EVERY..STEP_EVERY + STEP_TICKS {
            assert_eq!(step_of(ticks, false, false), Some(true), "tick {ticks}");
        }
        // Four ticks back.
        for ticks in 2 * STEP_EVERY..2 * STEP_EVERY + STEP_TICKS {
            assert_eq!(step_of(ticks, false, false), Some(false), "tick {ticks}");
        }
        // And again, in turn.
        assert_eq!(step_of(3 * STEP_EVERY, false, false), Some(true));
        assert_eq!(step_of(4 * STEP_EVERY, false, false), Some(false));
        // Whoever plays goes where they want.
        for ticks in 0..10 * STEP_EVERY + STEP_TICKS {
            assert_eq!(step_of(ticks, false, true), None, "tick {ticks}");
        }
    }

    #[test]
    fn the_player_steps_every_tick_while_the_idle_camera_is_up() {
        for ticks in 0..1000 {
            assert_eq!(step_of(ticks, true, false), Some(ticks / STEP_TICKS % 2 == 1), "tick {ticks}");
        }
        assert_eq!(step_of(7, true, true), None);
    }

    #[test]
    fn the_switch_is_off_unless_it_is_on() {
        for on in ["1", "on", "ON", " true ", "Yes"] {
            assert!(wanted_of(on), "{on:?}");
        }
        for off in ["", "0", "off", "no", "false", "maybe"] {
            assert!(!wanted_of(off), "{off:?}");
        }
    }

    #[test]
    fn the_keeper_holds_back_in_a_menu_a_cutscene_or_without_a_ped() {
        assert_eq!(held_back(false, false, true), None);
        assert_eq!(held_back(true, false, true), Some("menu"));
        assert_eq!(held_back(false, true, true), Some("cutscene"));
        assert_eq!(held_back(false, false, false), Some("no ped"));
        assert_eq!(held_back(true, true, false), Some("menu"), "a menu comes first");
        assert_eq!(held_back(false, true, false), Some("cutscene"), "then a cutscene");
    }
}
