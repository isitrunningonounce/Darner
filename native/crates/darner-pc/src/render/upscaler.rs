//! Who makes the engine's picture as large as the screen, and how large the engine draws for it: what the player chose, changed while the game runs.
//!
//! The engine asks which upscaler it has and how large to draw at its start and whenever it makes its targets anew (its frame reset). So what is
//! wished ([`ask`], [`ask_part`]) counts from the moment the reset sets its sizes ([`resetting`]): every size it reads is a new one, and none before.
//! A reset is asked for the way the engine's own settings do it, by a byte, and on the thread that begins the engine's frames ([`frame_begins`]): the
//! engine looks at that byte twice at a frame's end, and a reset it only finds the second time runs beside the making of the next frame, which then
//! holds what the reset let go of. The upscaler itself is told anew by every reset, so a change of it is only a context of another kind
//! ([`super::dlss`]). All from Darner's `dlss.rs` (GPL-3.0-or-later).
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*};
use std::time::{Duration, Instant};

use darner_game::hooks::Hooks;

/// Who does it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    /// The engine's own; [`crate::scale`] has it draw as large as is wished.
    Own,
    Dlss,
    Fsr,
    Xess,
}

impl Who {
    /// Whether it is to be had.
    fn there(self) -> bool {
        match self {
            Who::Own => true,
            Who::Dlss => super::dlss::there(),
            Who::Fsr => super::fsr::there(),
            Who::Xess => super::xess_scaled::there(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Who::Own => "the engine's own",
            Who::Dlss => "DLSS",
            Who::Fsr => "FSR",
            Who::Xess => "XeSS",
        }
    }
}

/// Those of ours that are taken unasked, the best first. (XeSS is for whoever chooses it.)
const OURS: [Who; 2] = [Who::Dlss, Who::Fsr];

/// Whether there is one of ours at all.
pub(super) fn any() -> bool {
    OURS.into_iter().chain([Who::Xess]).any(Who::there)
}

/// An upscaler and how much of the output's width and height is drawn for it (bits of a float).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Choice {
    who: Who,
    part: u32,
}

/// How much `who` draws if nothing is said: DLSS all of it (DLAA), the others two thirds each way.
fn usual_part(who: Who) -> f32 {
    if who == Who::Dlss { 1.0 } else { 2.0 / 3.0 }
}

/// The same for the upscaler that is chosen now. (F1 names it.)
pub(crate) fn part_unsaid() -> f64 {
    f64::from(usual_part(meant(ASKED.load(Relaxed), Who::there)))
}

const NOTHING: u32 = u32::MAX;
/// The number of the choice in the settings.
static ASKED: AtomicU32 = AtomicU32::new(NOTHING);
/// How much is to be drawn, as the bits of a float; [`NOTHING`]: as the upscaler does by itself.
static ASKED_PART: AtomicU32 = AtomicU32::new(NOTHING);
/// What the engine was told; nothing before it asks.
static TAKEN: Mutex<Option<Choice>> = Mutex::new(None);

/// An upscaler by its number in the settings (none: the best there is).
pub(crate) fn ask(which: Option<u32>) {
    ASKED.store(which.unwrap_or(NOTHING), Relaxed);
}

pub(crate) fn ask_part(part: Option<f64>) {
    ASKED_PART.store(part.map_or(NOTHING, |part| (part.clamp(0.2, 1.0) as f32).to_bits()), Relaxed);
}

/// Whether the player wants one of ours, as far as is known before there is a card: whether it is to be had shows later.
pub(super) fn may_be_ours() -> bool {
    matches!(ASKED.load(Relaxed), NOTHING | 1 | 2 | 4)
}

/// Who that number means: one that is not to be had leaves the engine's own.
fn meant(which: u32, there: impl Fn(Who) -> bool) -> Who {
    let one = match which {
        NOTHING => OURS.into_iter().find(|&w| there(w)),
        1 => Some(Who::Dlss),
        2 => Some(Who::Fsr),
        4 => Some(Who::Xess),
        _ => None,
    };
    one.filter(|&w| there(w)).unwrap_or(Who::Own)
}

fn asked() -> Choice {
    let who = meant(ASKED.load(Relaxed), Who::there);
    Choice { who, part: if who == Who::Own { crate::scale::wished() } else { part_for(who, ASKED_PART.load(Relaxed)) } }
}

/// What `who` draws where `said` was asked for.
fn part_for(who: Who, said: u32) -> u32 {
    if said == NOTHING { usual_part(who).to_bits() } else { said }
}

/// Those of ours were looked for: one that is not there will not come in this start.
static LOOKED: AtomicBool = AtomicBool::new(false);

/// For the menu: that the one chosen is not to be had. Nothing where it works, or where nothing certain is known.
pub(crate) fn status() -> String {
    if !LOOKED.load(Relaxed) {
        return String::new();
    }
    let which = ASKED.load(Relaxed);
    not_there(which, Who::there, if which == 4 { super::xess_scaled::is_file_missing() } else { super::dlss::is_file_missing() })
}

fn not_there(which: u32, there: impl Fn(Who) -> bool, file: bool) -> String {
    let said = match which {
        1 if there(Who::Dlss) => "",
        1 if file => "DLSS is not in use: its file is missing (`darner get-dlss` fetches it). The game's own upscaler works instead.",
        1 if there(Who::Fsr) => "DLSS is not in use: it does not start on this card. The game's own upscaler works instead. FSR works here.",
        1 => "DLSS is not in use: it does not start on this card. The game's own upscaler works instead.",
        4 if there(Who::Xess) => "",
        4 if file => "XeSS is not in use: its file is missing (`darner get-xess` fetches it). The game's own upscaler works instead.",
        4 => "XeSS is not in use: it does not start on this card. The game's own upscaler works instead.",
        2 if !there(Who::Fsr) => "FSR is not in use: its library was not loaded. The game's own upscaler works instead.",
        _ => "",
    };
    said.into()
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
    *held(&TAKEN).get_or_insert_with(|| {
        let first = asked();
        super::rr::made_by(first.who == Who::Dlss);
        first
    })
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

/// What the engine has by now, for the report of a lost card. (Nothing is chosen by asking.)
pub(super) fn name_now() -> &'static str {
    (*held(&TAKEN)).map_or("not chosen yet", |taken| taken.who.name())
}

/// Which one in the place of the engine's own it has, and the size it draws in for a picture so large (none: its own, or nobody has asked yet).
pub(super) fn draws_for([width, height]: [u32; 2]) -> Option<(&'static str, [u32; 2])> {
    let Choice { who, part } = (*held(&TAKEN)).filter(|taken| taken.who != Who::Own)?;
    Some((who.name(), [width, height].map(|n| drawn_for(who, n as i32, f32::from_bits(part)) as u32)))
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

/// Has the engine make its pictures and passes anew, as its own settings do. False: not now, or not in this build.
pub(crate) fn makes_anew() -> bool {
    let request = REQUEST.load(Relaxed);
    let now = request != 0 && super::frames::world_drawn() && super::pictures_given_up() < GIVEN_UP;
    if now {
        // SAFETY: as in [`frame_begins`].
        unsafe { (request as *mut u8).write_volatile(1) };
    }
    now
}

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

/// The engine sorts its picture into tiles of 16 pixels and keeps some of them in textures of half and a quarter of the size. With half a tile at the
/// edge (1112 lines, Ultra Quality for a screen of 1440) the two did not agree any more: small blocks on skin beside cloth, lines in reflections. So a
/// part of the output is always whole tiles. (Found by Vodka for reflections.)
const GRID: i32 = 16;

/// All of the output is all of it, 1080 lines as well.
fn drawn(output: i32, part: f32) -> i32 {
    if part >= 1.0 {
        return output;
    }
    let steps = (f64::from(output) * f64::from(part) / f64::from(GRID) + 0.5).floor() as i32;
    steps.min(output / GRID).max(1) * GRID
}

/// The same for `who`: XeSS takes nothing under a third of the output, so for it a size is never rounded down.
pub(super) fn drawn_for(who: Who, output: i32, part: f32) -> i32 {
    if who != Who::Xess || part >= 1.0 {
        return drawn(output, part);
    }
    let steps = (f64::from(output) * f64::from(part) / f64::from(GRID) - 0.01).ceil() as i32;
    steps.min(output / GRID).max(1) * GRID
}

/// The size drawn for `output` with such a part, as the menu says it: with the upscaler asked for now.
pub(crate) fn size_of_part((width, height): (u32, u32), part: f64) -> (u32, u32) {
    let who = asked().who;
    let side = |n: u32| drawn_for(who, n.min(1 << 16) as i32, part as f32) as u32;
    (side(width), side(height))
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
    let (w, h) = (drawn_for(who, of_width, part), drawn_for(who, of_height, part));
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
    super::rr::made_by(wish.who == Who::Dlss);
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
        super::xess::install();
        LOOKED.store(true, Relaxed);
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
    // (Without rays it makes no picture, and the engine would keep a ray for each pixel for nothing: that stays until the game ends.)
    if asked().who == Who::Dlss && super::rr::on() && super::light::rays() {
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
    fn sizes_are_whole_tiles_and_never_more_than_the_output() {
        assert_eq!((drawn(2560, 1.0), drawn(1440, 1.0)), (2560, 1440));
        assert_eq!((drawn(2560, 2.0 / 3.0), drawn(1440, 2.0 / 3.0)), (1712, 960));
        assert_eq!((drawn(1920, 2.0 / 3.0), drawn(1080, 2.0 / 3.0)), (1280, 720));
        assert_eq!([2560, 3440, 1440].map(|n| drawn(n, 0.77)), [1968, 2656, 1104]);
        assert_eq!((drawn(1080, 1.0), drawn(4, 0.5)), (1080, 16));
        // (The menu said 1920 x 1088 for all of it.)
        assert_eq!((size_of_part((1920, 1080), 1.0), size_of_part((1920, 1080), 0.5)), ((1920, 1080), (960, 544)));
        for output in [720, 1080, 1440, 1600, 2160, 1280, 1920, 2560, 3440, 3840, 5120] {
            for part in [0.77, 2.0 / 3.0, 0.58, 0.5, 1.0 / 3.0, 0.99] {
                for who in [Who::Dlss, Who::Fsr, Who::Xess] {
                    let n = drawn_for(who, output, part);
                    assert!(n % 16 == 0 && n <= output, "{output} {part}: {n}");
                }
            }
            assert_eq!([Who::Dlss, Who::Xess].map(|who| drawn_for(who, output, 1.0)), [output; 2]);
        }
        // A third of 1080 is 360, and XeSS takes no less.
        assert_eq!([Who::Fsr, Who::Xess].map(|who| drawn_for(who, 1080, 1.0 / 3.0)), [368, 368]);
        assert_eq!([Who::Fsr, Who::Xess].map(|who| drawn_for(who, 1600, 1.0 / 3.0)), [528, 544]);
        assert_eq!([1.0, 0.5].map(|part| drawn_for(Who::Xess, 2560, part)), [2560, 1280]);
    }

    #[test]
    fn unasked_dlss_draws_all_of_the_picture_and_fsr_two_thirds() {
        let drawn = |who, said| f32::from_bits(part_for(who, said));
        assert_eq!((drawn(Who::Dlss, NOTHING), drawn(Who::Fsr, NOTHING)), (1.0, 2.0 / 3.0));
        // What the player chose counts for both.
        let half = 0.5f32.to_bits();
        assert_eq!((drawn(Who::Dlss, half), drawn(Who::Fsr, half)), (0.5, 0.5));
    }

    #[test]
    fn the_menu_says_when_the_one_chosen_is_not_to_be_had() {
        let says = |which, has: &[Who], file| not_there(which, |who| has.contains(&who), file);
        let both = [Who::Dlss, Who::Fsr, Who::Xess];
        for which in [NOTHING, 0, 1, 2, 3, 4] {
            assert_eq!(says(which, &both, false), "", "{which}");
        }
        assert!(says(1, &[Who::Fsr], false).contains("FSR works here"));
        assert!(!says(1, &[], false).contains("FSR"));
        assert!(says(1, &[Who::Fsr], true).contains("get-dlss"));
        assert!(says(2, &[Who::Dlss], false).starts_with("FSR is not in use"));
        assert!(says(4, &[Who::Dlss], true).contains("get-xess") && says(4, &[Who::Dlss], false).contains("this card"));
        // Nothing chosen, or off, asks for none of them.
        assert_eq!((says(NOTHING, &[], false), says(0, &[], false)), (String::new(), String::new()));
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
        // XeSS is there only for who chooses it.
        assert_eq!([NOTHING, 4].map(|n| meant(n, |w| w == Who::Xess)), [Who::Own, Who::Xess]);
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
