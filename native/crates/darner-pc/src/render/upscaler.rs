//! Who makes the engine's picture as large as the screen, and how large the engine draws for it: what the player chose, changed while the game runs.
//!
//! The engine asks which upscaler it has and how large to draw at its start and whenever it makes its targets anew (its frame reset). So what is
//! wished ([`ask`], [`ask_part`]) counts from the moment the reset sets its sizes ([`resetting`]): every size it reads is a new one, and none before.
//! A reset is asked for the way the engine's own settings do it, by a byte, and on the thread that begins the engine's frames ([`frame_begins`]): the
//! engine looks at that byte twice at a frame's end, and a reset it only finds the second time runs beside the making of the next frame, which then
//! holds what the reset let go of. The upscaler itself is told anew by every reset, so a change of it is only a context of another kind
//! ([`super::dlss`]). All from Darner's `dlss.rs` (GPL-3.0-or-later).
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::*};
use std::time::{Duration, Instant};

use darner_game::hooks::Hooks;

/// Who does it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    /// The engine's own; [`crate::scale`] has it draw as large as is wished.
    Own,
    Dlss,
    Fsr,
}

impl Who {
    /// Whether it is to be had.
    fn there(self) -> bool {
        match self {
            Who::Own => true,
            Who::Dlss => super::dlss::there(),
            Who::Fsr => super::fsr::there(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Who::Own => "the engine's own",
            Who::Dlss => "DLSS",
            Who::Fsr => "FSR",
        }
    }
}

/// Those of ours, the best first.
const OURS: [Who; 2] = [Who::Dlss, Who::Fsr];

/// Whether there is one of ours at all.
pub(super) fn any() -> bool {
    OURS.into_iter().any(Who::there)
}

/// An upscaler and how much of the output's width and height is drawn for it (bits of a float).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Choice {
    who: Who,
    part: u32,
}

/// How much is drawn if nothing is said. (F1 names it in `Target::layer_default`.)
const PART: f32 = 2.0 / 3.0;

pub(crate) fn part_unsaid() -> f64 {
    f64::from(PART)
}

const NOTHING: u32 = u32::MAX;
/// The number of the choice in the settings.
static ASKED: AtomicU32 = AtomicU32::new(NOTHING);
static ASKED_PART: AtomicU32 = AtomicU32::new(PART.to_bits());
/// What the engine was told; nothing before it asks.
static TAKEN: Mutex<Option<Choice>> = Mutex::new(None);

/// An upscaler by its number in the settings (none: the best there is).
pub(crate) fn ask(which: Option<u32>) {
    ASKED.store(which.unwrap_or(NOTHING), Relaxed);
}

pub(crate) fn ask_part(part: Option<f64>) {
    ASKED_PART.store((part.unwrap_or(f64::from(PART)).clamp(0.2, 1.0) as f32).to_bits(), Relaxed);
}

/// Whether the player wants one of ours, as far as is known before there is a card: whether it is to be had shows later.
pub(super) fn may_be_ours() -> bool {
    matches!(ASKED.load(Relaxed), NOTHING | 1 | 2)
}

/// Who that number means: one that is not to be had leaves the engine's own.
fn meant(which: u32, there: impl Fn(Who) -> bool) -> Who {
    let one = match which {
        NOTHING => OURS.into_iter().find(|&w| there(w)),
        1 => Some(Who::Dlss),
        2 => Some(Who::Fsr),
        _ => None,
    };
    one.filter(|&w| there(w)).unwrap_or(Who::Own)
}

fn asked() -> Choice {
    let who = meant(ASKED.load(Relaxed), Who::there);
    Choice { who, part: if who == Who::Own { crate::scale::wished() } else { ASKED_PART.load(Relaxed) } }
}

/// How much of the output's width is drawn if it goes as the player wishes; none: the engine's own upscaler has the say.
pub(super) fn part() -> Option<f32> {
    let wish = asked();
    (wish.who != Who::Own).then(|| f32::from_bits(wish.part))
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}, the engine draws {:.3} of the output's width and height", self.who.name(), f32::from_bits(self.part))
    }
}

fn held<T>(lock: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

fn taken() -> Choice {
    *held(&TAKEN).get_or_insert_with(asked)
}

/// How much of the output's width and height the engine draws for its own upscaler, as the bits of a number.
pub(crate) fn own_part() -> u32 {
    let taken = taken();
    if taken.who == Who::Own { taken.part } else { crate::scale::wished() }
}

/// How much of the output's width and height is drawn now, whoever makes it as large as that. (All of it before the engine has asked.)
pub(crate) fn drawn_part() -> f32 {
    (*held(&TAKEN)).map_or(1.0, |taken| f32::from_bits(taken.part))
}

/// Who does it now.
pub(crate) fn who() -> Who {
    taken().who
}

/// Whether that is DLSS; before the engine asks: whether it would be.
pub(super) fn is_dlss() -> bool {
    let taken = *held(&TAKEN);
    taken.unwrap_or_else(asked).who == Who::Dlss
}

/// The engine makes its picture as large as the screen by itself. (Not before it has asked.)
pub(super) fn is_own() -> bool {
    (*held(&TAKEN)).is_some_and(|taken| taken.who == Who::Own)
}

/// Which one in the place of the engine's own it has, and the size it draws in for a picture so large (none: its own, or nobody has asked yet).
pub(super) fn draws_for([width, height]: [u32; 2]) -> Option<(&'static str, [u32; 2])> {
    let Choice { who, part } = (*held(&TAKEN)).filter(|taken| taken.who != Who::Own)?;
    Some((who.name(), [width, height].map(|n| drawn(n as i32, f32::from_bits(part)) as u32)))
}

/// How long a wish stands before a reset is asked for: the card holds all the old targets until it is through with them, and somebody who goes
/// through the menu's list means the last one.
const SETTLES: Duration = Duration::from_millis(1200);
/// With so much given up for want of room the engine does not make everything anew.
const GIVEN_UP: u64 = 512 << 20;

/// Whether `wish` has stood long enough; `since`: what stood, and from when.
fn settled(since: &mut Option<(Choice, Instant)>, wish: Choice, now: Instant) -> bool {
    match *since {
        Some((was, at)) if was == wish => now.saturating_duration_since(at) >= SETTLES,
        _ => {
            *since = Some((wish, now));
            false
        }
    }
}

/// The byte that asks for a reset, as an address.
static REQUEST: AtomicUsize = AtomicUsize::new(0);

/// The engine's thread for drawing begins a frame. (Called by [`super::reflex`], which takes the place of the function for that.)
pub(crate) fn frame_begins() {
    static SINCE: Mutex<Option<(Choice, Instant)>> = Mutex::new(None);
    let request = REQUEST.load(Relaxed);
    let Some(taken) = *held(&TAKEN) else { return };
    let (wish, mut since) = (asked(), held(&SINCE));
    if wish == taken || request == 0 {
        *since = None;
        return;
    }
    // (Before the world is there the engine has not made all that a reset calls.)
    if settled(&mut since, wish, Instant::now()) && super::frames::world_drawn() && super::pictures_given_up() < GIVEN_UP {
        // SAFETY: a byte of the engine's, which its own code sets to 1 for this.
        unsafe { (request as *mut u8).write_volatile(1) };
    }
}

// The engine's functions this takes the place of.
static PICK: AtomicUsize = AtomicUsize::new(0);
static SIZE: AtomicUsize = AtomicUsize::new(0);
static RESET: AtomicUsize = AtomicUsize::new(0);
/// What the device can do, as an address of the engine's.
static ABLE: AtomicUsize = AtomicUsize::new(0);

/// Which upscaler the engine is told: 7, whose calls come to us, or its own (6). Its program for 7 is only the console's.
fn told(picked: u32, able: u8, ours: bool) -> u32 {
    match picked {
        6 if ours && able & 0x40 != 0 => 7,
        7 if !ours => 6,
        other => other,
    }
}

extern "system" fn pick() -> u32 {
    // SAFETY: the function whose place this took.
    let engine: extern "system" fn() -> u32 = unsafe { std::mem::transmute(PICK.load(Acquire)) };
    let picked = engine();
    // SAFETY: a byte of the engine's, which its function has just filled.
    let able = unsafe { (ABLE.load(Relaxed) as *const u8).read_volatile() };
    told(picked, able, who() != Who::Own)
}

/// The engine draws in multiples of 8 this way.
const GRID: i32 = 8;

fn drawn(output: i32, part: f32) -> i32 {
    let steps = (f64::from(output) * f64::from(part) / f64::from(GRID) + 0.5).floor() as i32;
    steps.min(output / GRID).max(1) * GRID
}

extern "system" fn size(fsr: usize, width: *mut i32, height: *mut i32, of_width: i32, of_height: i32) -> i32 {
    // SAFETY: the function whose place this took, called as it was.
    let engine: extern "system" fn(usize, *mut i32, *mut i32, i32, i32) -> i32 = unsafe { std::mem::transmute(SIZE.load(Acquire)) };
    let said = engine(fsr, width, height, of_width, of_height);
    let Choice { who, part } = taken();
    if who == Who::Own {
        return said;
    }
    let part = f32::from_bits(part);
    let (w, h) = (drawn(of_width, part), drawn(of_height, part));
    // SAFETY: the two answers the engine's function has just written.
    unsafe {
        width.write(w);
        height.write(h);
    }
    h
}

/// The engine's reset is about to set its sizes: what is wished counts from here on.
extern "system" fn resetting() {
    let wish = asked();
    let was = held(&TAKEN).replace(wish);
    if was != Some(wish) {
        tracing::info!("upscaler: from now on {wish}");
    }
    // SAFETY: the function whose place this took; it takes nothing and answers nothing.
    let engine: extern "system" fn() = unsafe { std::mem::transmute(RESET.load(Acquire)) };
    engine();
}

/// Gets those of ours ready that are to be had, and has the engine ask us. `kept`: its own stays whatever is chosen, and nothing of others' is loaded.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub unsafe fn install(base: usize, hooks: &'static Hooks, kept: bool) -> Result<(), String> {
    let mode = hooks.upscaler_mode.as_ref().ok_or("the engine: the choice of the upscaler is not in the table for this build")?;
    if !kept && let Some(card) = super::card::get() {
        super::dlss::install(&card.device);
        super::fsr::install(&card.device);
    }
    super::generate::camera_is(base, hooks);
    ABLE.store(base + mode.caps, Relaxed);
    for (f, ours, original, what) in [
        (&mode.render_size, size as *const () as usize, &SIZE, "the size drawn for an upscaler"),
        (&mode.pick, pick as *const () as usize, &PICK, "the choice of the upscaler"),
    ] {
        // SAFETY: by contract; the bytes are compared.
        unsafe { darner_loader::detour(base + f.rva, f.entry, f.rip_relative, ours, original) }.map_err(|e| format!("the engine: {what} at +{:#x}: {e}", f.rva))?;
    }
    tracing::info!("upscaler: {}", asked());
    if asked().who == Who::Dlss && super::rr::on() {
        // SAFETY: by contract.
        unsafe { super::rr::filters_off(base) };
    }
    // (Without this a choice counts at the next start.)
    // SAFETY: by contract; the bytes are compared.
    match unsafe { darner_loader::detour(base + mode.reset_sizes.rva, mode.reset_sizes.entry, mode.reset_sizes.rip_relative, resetting as *const () as usize, &RESET) } {
        Ok(_) => REQUEST.store(base + mode.reset_request, Relaxed),
        Err(e) => tracing::warn!("upscaler: a change counts at the next start only: the engine's reset at +{:#x}: {e}", mode.reset_sizes.rva),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_in_steps_of_eight_and_never_more_than_the_output() {
        assert_eq!((drawn(2560, 1.0), drawn(1440, 1.0)), (2560, 1440));
        assert_eq!((drawn(2560, 2.0 / 3.0), drawn(1440, 2.0 / 3.0)), (1704, 960));
        assert_eq!((drawn(1080, 1.0), drawn(4, 0.5)), (1080, 8));
    }

    #[test]
    fn a_program_of_the_consoles_is_never_chosen() {
        assert_eq!([7, 6, 2].map(|picked| told(picked, 0x40, false)), [6, 6, 2]);
        assert_eq!([7, 6, 2].map(|picked| told(picked, 0x40, true)), [7, 7, 2]);
        assert_eq!(told(6, 0, true), 6);
    }

    #[test]
    fn one_that_is_not_to_be_had_leaves_the_engine_s_own() {
        let all = [NOTHING, 0, 1, 2, 3];
        assert_eq!(all.map(|n| meant(n, |_| true)), [Who::Dlss, Who::Own, Who::Dlss, Who::Fsr, Who::Own]);
        assert_eq!(all.map(|n| meant(n, |w| w == Who::Fsr)), [Who::Fsr, Who::Own, Who::Own, Who::Fsr, Who::Own]);
        assert_eq!(all.map(|n| meant(n, |_| false)), [Who::Own; 5]);
    }

    #[test]
    fn a_wish_has_to_stand_for_a_while() {
        let [one, other] = [1.0f32, 0.5].map(|part| Choice { who: Who::Dlss, part: part.to_bits() });
        let (mut since, start) = (None, Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        let steps = [(one, 0), (one, 1199), (other, 1200), (other, 2300), (other, 2400), (one, 2500)];
        assert_eq!(steps.map(|(wish, ms)| settled(&mut since, wish, at(ms))), [false, false, false, false, true, false]);
    }
}
