//! truekeys-host: what the keyboard & mouse runtime needs from Windows and from the game image, with
//! no imports of its own (functions are found at run time, see [`win`]).
//!
//! Besides the runtime's plumbing (allocator, files, log, call-site redirects), it offers the
//! small host API the controls (truekeys-controls) are written against: [`hooks`], [`host`], [`sys`],
//! [`keys`], [`hash`] and [`game`]. The controls (truekeys-controls) are written against
//! these.
//!
//! Written from the public PE / Win32 documentation; no third-party code.

#![no_std]

extern crate alloc;

pub mod darner;
pub mod fs;
pub mod hook;
pub mod lock;
pub mod log;
pub mod native;
pub mod win;

pub mod game;
pub mod hash;
pub mod hooks;
pub mod os;
pub mod keys;
pub mod watch;
pub mod sys;
