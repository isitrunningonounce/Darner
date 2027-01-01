//! What is changed in the engine itself, apart from the functions that reached for the console (those are [`crate::render`]'s, [`crate::system`]'s
//! and the sound's): mistakes of its own that a PC brings out, sizes it has for one screen only, and what the player's settings ask of it.
//!
//! All of it is of one build of the game. Every change compares the bytes it replaces first; one that does not fit stops the start, for then the
//! program is not the one these tables are of.
use std::sync::atomic::AtomicUsize;

use darner_game::hooks::{Function, Hooks};

pub mod arrival;
pub mod budget;
pub mod car_detail;
pub mod crowds;
pub mod cutscene_bars;
pub(crate) mod cutscene_question;
pub mod finer;
pub mod effects;
mod event_room;
mod fast_sim;
pub mod first_person;
mod hair_shadow;
mod instance_list;
pub(crate) mod jobs;
pub(crate) mod looks;
mod lost_reaction;
pub mod map_cursor;
pub(crate) mod job_room;
pub(crate) mod object_room;
pub(crate) mod order;
pub(crate) mod parallel;
pub mod rain;
mod rain_range;
mod ranges;
mod record_guard;
mod record_room;
mod reflection_tiles;
mod requests;
pub mod shapes;
mod shared_shader;
mod small;
pub(crate) mod splits;
mod tables;
mod textures;
pub mod threads;
mod uploads;
pub mod view_angle;
pub(crate) mod water_order;
mod weather;
mod weathers;
pub mod wide_interface;

pub use small::leave_out_levels;

/// Where the engine has its functions and data.
pub fn places() -> Result<&'static Hooks, String> {
    darner_game::hooks::hooks(crate::title::BUILD).ok_or_else(|| "the engine: no table for this build of the game".into())
}

/// What a table must have for this build.
fn known<T>(entry: Option<T>, what: &str) -> Result<T, String> {
    entry.ok_or_else(|| format!("the engine: {what} is not in the table for this build"))
}

/// Puts `ours` before a function of the engine's, which can be called through `original` from then on.
///
/// # Safety
/// `f` is of the program mapped at `base`, of which nothing runs yet, and `ours` has the function's signature.
unsafe fn before(base: usize, f: &Function, ours: usize, original: &AtomicUsize, what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    unsafe { darner_loader::detour(base + f.rva, f.entry, f.rip_relative, ours, original) }.map_err(|e| format!("the engine: {what} at +{:#x}: {e}", f.rva))
}

/// Changes some bytes of the engine's code.
///
/// # Safety
/// `rva` is in the program mapped at `base`, and nobody runs that code now.
unsafe fn change(base: usize, rva: usize, old: &[u8], new: &[u8], what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    unsafe { darner_loader::patch(base + rva, old, new) }.map_err(|e| format!("the engine: {what} at +{rva:#x}: {e}"))
}

/// The same for what only keeps the engine from an error of its own, and on which nothing else of ours rests. Where a mod has changed the place already
/// (some mend the same errors), its change stays, and the game starts.
///
/// # Safety
/// As [`change`].
unsafe fn mend(base: usize, rva: usize, old: &[u8], new: &[u8], what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    match unsafe { darner_loader::patch(base + rva, old, new) } {
        Err(darner_loader::DetourError::OtherCode(_)) => {
            tracing::warn!("the engine: {what}: something, a mod perhaps, has changed the place at +{rva:#x} before us; that stays, ours is left out");
            Ok(())
        }
        done => done.map_err(|e| format!("the engine: {what} at +{rva:#x}: {e}")),
    }
}

/// The calling thread's block of the program's thread-local data (nought: it has none).
pub(crate) fn thread_block() -> usize {
    let array: usize;
    // SAFETY: the thread's own pointer to its array of blocks.
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
    match darner_loader::title_tls_index() {
        // SAFETY: the array has a place for every module with such data.
        Some(slot) if array != 0 => unsafe { ((array + slot as usize * 8) as *const usize).read() },
        _ => 0,
    }
}

/// Puts all of them in place.
///
/// # Safety
/// The program of this build ([`crate::title::BUILD`]) is mapped at `base` and nothing of it runs yet; the settings are loaded.
pub unsafe fn install(base: usize) -> Result<(), String> {
    let hooks = places()?;
    // SAFETY: by contract.
    unsafe {
        ranges::install(base, hooks)?;
        tables::install(base, hooks)?;
        textures::install(base)?;
        small::install(base, hooks)?;
        jobs::install(base)?;
        if splits::wanted()
            && let Some(sub) = hooks.subrender
        {
            let run_phases_hooked = threads::ensure_run_phases_detoured(base, sub.run_phases);
            splits::install(base, sub.run_phases, run_phases_hooked);
        }
        order::install(base, hooks)?;
        effects::install(base)?;
        first_person::install(base, hooks)?;
        view_angle::install(base);
        crowds::install(base, hooks)?;
        car_detail::install(base, hooks)?;
        rain_range::install(base, hooks)?;
        reflection_tiles::install(base, hooks)?;
        weathers::install(base)?;
        requests::install(base)?;
        uploads::install(base)?;
        object_room::install(base)?;
        job_room::install(base)?;
        event_room::install(base)?;
        shared_shader::install(base)?;
        water_order::install(base)?;
        hair_shadow::install(base)?;
        arrival::install(base)?;
    }
    cutscene_bars::install(base);
    // SAFETY: by contract.
    unsafe { cutscene_question::install(base) };
    // SAFETY: as above.
    unsafe { looks::install(base) };
    // SAFETY: by contract.
    unsafe { finer::install(base) };
    // (Ends of the game players met, kept from happening.)
    record_guard::install(crate::title::BUILD, base);
    record_room::install(crate::title::BUILD, base);
    instance_list::install(crate::title::BUILD, base);
    // SAFETY: by contract.
    unsafe { lost_reaction::install(base) };
    // SAFETY: all engine sites are still idle. Abort startup on a partial installation.
    unsafe { fast_sim::install(base)? };
    // (These two only if they are asked for: `DARNER_WEATHER_FIX=1`, `DARNER_RAIN_FIX=1` or the setting.)
    weather::install(base);
    rain::install(base, weather::installed());
    tracing::info!("the engine: every change is in place");
    Ok(())
}
