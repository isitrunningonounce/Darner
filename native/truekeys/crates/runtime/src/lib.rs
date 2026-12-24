//! truekeys-runtime: the keyboard & mouse plug-in's code, linked into Darner, which calls
//! [`truekeys_start`] before the game's own entry runs (the boot-time UI included).
//!
//! - keycaps in prompts and our icon library, from start-up ([`glyphs`]);
//! - the controls (truekeys-controls, built on truekeys-host), started on the game's first UI file lookup:
//!   a game thread, after the game's own start-up code has filled its tables.
//!
//! Written from the public PE / Win32 documentation; no third-party code.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

#[path = "../../controls/src/config.rs"]
#[allow(dead_code)]
mod config;
mod glyphs;
mod icons;

use truekeys_host::{fs, hook, hooks, lock, log, win};

/// Puts the keycaps in and has the controls start with the game (Darner's: TrueKeys begins with the program it is linked into, whose
/// `folder` has its files, and which says when it wants the mouse and the keys for itself).
///
/// # Safety
/// `image_base` is the mapped supported game, bound, and nothing of it runs yet.
pub unsafe fn truekeys_start(image_base: usize, folder: alloc::vec::Vec<u16>, held_out: fn() -> bool, says: fn(&str)) -> bool {
    if !hooks::set_game_base(image_base) {
        return false;
    }
    truekeys_host::darner::set(folder, held_out, says);
    win::init(image_base, (0, 0));
    log::open();
    log::line(format_args!("TrueKeys {}, the game at {image_base:#x}", env!("CARGO_PKG_VERSION")));
    if !win::report() {
        log::line(format_args!("Windows functions are missing; TrueKeys stays off"));
        return false;
    }
    fs::init();
    glyphs::install(image_base);
    true
}

/// Starts the controls (once; from the glyph hooks, on a game thread).
pub(crate) fn start_controls() {
    if truekeys_controls::runtime::start() {
        log::line(format_args!("controls: started (their log: truekeys-run<N>.log)"));
    }
}
