//! Whether a question can be put to the player in the console window and answered there.
//!
//! The play log (`darner`'s `play_log`) sends the program's output through a pipe of its own
//! to copy it to a file, so the output stops being a console as far as `is_terminal` can tell,
//! although every line still reaches the console window. It says here, before it does so,
//! that the output was a console ([`output_was_console`]). From v2026.12.10.03 to .05 the
//! offers asked nothing (NVIDIA's DLSS files were never fetched; F1's settings for this PC
//! were never offered) because they looked at the rerouted output.

use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};

static WAS_CONSOLE: AtomicBool = AtomicBool::new(false);

/// The output was a console window before it was sent through the play log's pipe.
pub fn output_was_console() {
    WAS_CONSOLE.store(true, Ordering::Relaxed);
}

/// Whether a question can be asked and answered: a console on both ends (the output's, if the
/// play log took it, as it was before). A launcher that reads the output line by line would
/// show a question without its line's end only later, and the start would wait unseen for an
/// answer.
pub fn can_ask() -> bool {
    std::io::stdin().is_terminal() && (std::io::stdout().is_terminal() || WAS_CONSOLE.load(Ordering::Relaxed))
}
