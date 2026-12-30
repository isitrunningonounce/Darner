//! Hair of strands one drawn pixel wide where DLSS makes the picture, and no blur over it close by.
//!
//! The engine draws no strand narrower than two pixels of its own picture, thins them out by an even pattern of dots, and blurs all hair behind its
//! upscaler, for the dots of that one. DLSS makes soft hair with small waves of it. So the two programs that do it (`emit/strands.rs` in the converter)
//! are told here how wide a strand is to be at least, as a part of those two pixels. For the engine's own upscaler, and FSR, all stays as the title
//! has it. Found out and measured by LarpSandwich Native (MochaMishu, GPL-3.0-or-later).
//!
//! F1's row "Hair" (`DARNER_PC_RENDER_HAIR`) says which: `fine` as above, `softer` with strands of a pixel and a half, for whom that is too sharp, or
//! `game`, the title's own way with DLSS too. It counts from the next frame.
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// What the row can be, and how much of two pixels a strand is wide at least then (nought: the title's own way).
pub(crate) const CHOICES: &[&str] = &["fine", "softer", "game"];
const WIDE: [f32; 3] = [0.5, 0.75, 0.0];

static ASKED: AtomicU32 = AtomicU32::new(WIDE[0].to_bits());

/// The row has one of [`CHOICES`] now.
pub(crate) fn set(choice: &str) -> bool {
    let Some(i) = CHOICES.iter().position(|c| *c == choice) else { return false };
    ASKED.store(WIDE[i].to_bits(), Relaxed);
    true
}

/// The word both programs ask for: nought is the title's own way.
pub(super) fn strands() -> u32 {
    word(ASKED.load(Relaxed), super::upscaler::is_dlss())
}

fn word(asked: u32, dlss: bool) -> u32 {
    if dlss { asked } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The choice is one for all.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn strands_are_narrow_with_dlss_alone_and_one_word_brings_back_the_games() {
        let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut words = CHOICES.iter().map(|c| {
            assert!(set(c));
            f32::from_bits(word(ASKED.load(Relaxed), true))
        });
        assert_eq!([words.next(), words.next(), words.next()], [Some(0.5), Some(0.75), Some(0.0)]);
        assert!(!set("none") && set("fine"));
        assert_eq!(word(ASKED.load(Relaxed), false), 0);
    }
}
