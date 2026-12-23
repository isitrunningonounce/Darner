//! Keys and sticks taken from the game before it reads them: the keys bound to the trainer's options, and, while its noclip or free camera flies,
//! the left stick, the triggers and the keys that steer. From Darner's `gameinput.rs` (`trainer_keys`) and `gameinput/bindings.rs`.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::keys::{self, Keys};
use crate::pad::PadState;

/// Noclip's keys (W A S D, Space, Ctrl and Shift, either side).
const STEERING: [u8; 11] = [0x57, 0x41, 0x53, 0x44, 0x20, 0x11, 0xA2, 0xA3, 0x10, 0xA0, 0xA1];

/// Told of the keys down in a frame, and whether a panel of ours has the input; the answer is what of them the game is not given.
type Taker = fn(&[u8], bool) -> Vec<u8>;
static TAKER: OnceLock<Taker> = OnceLock::new();
static FLIES: AtomicBool = AtomicBool::new(false);

/// Every frame's keys go by `taker` first. Once, before the first frame.
pub fn first_ask(taker: Taker) {
    let _ = TAKER.set(taker);
}

/// Keeps the steering from the game (`true`) or gives it back.
pub fn hold(on: bool) {
    FLIES.store(on, Relaxed);
}

/// The pads' left stick and triggers: `[x, y, right, left]`, also while they are kept from the game.
pub fn axes() -> [f32; 4] {
    let pad = crate::pads_now();
    [pad.left_x, pad.left_y, pad.right_trigger, pad.left_trigger]
}

/// What the game's part of the frame's keys is. `out`: a panel of ours has the input.
pub(crate) fn keys(out: bool, down: Keys) -> Keys {
    let mut taken: Keys = if FLIES.load(Relaxed) { STEERING.into_iter().collect() } else { Keys::default() };
    if let Some(taker) = TAKER.get() {
        // (A key pressed and let go between two frames counts too.)
        let mut heard: Vec<u8> = down.or(if out { Keys::default() } else { keys::pressed() }).iter().collect();
        // Shift, Ctrl and Alt go by either side.
        for either in 0x10..=0x12u8 {
            if sides(either).iter().any(|side| heard.contains(side)) {
                heard.push(either);
            }
        }
        for vk in taker(&heard, out) {
            taken.insert(vk);
            sides(vk).into_iter().for_each(|side| taken.insert(side));
        }
    }
    if !taken.is_empty() {
        keys::forget(taken);
    }
    down.without(taken)
}

/// The keys Windows tells apart that `vk` stands for.
fn sides(vk: u8) -> [u8; 2] {
    if (0x10..=0x12).contains(&vk) { [0xA0 + 2 * (vk - 0x10), 0xA1 + 2 * (vk - 0x10)] } else { [vk; 2] }
}

/// The game's part of what the pads read.
pub(crate) fn pad(pad: PadState) -> PadState {
    if FLIES.load(Relaxed) { PadState { left_x: 0.0, left_y: 0.0, left_trigger: 0.0, right_trigger: 0.0, ..pad } } else { pad }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taken_keys_and_the_steering_do_not_reach_the_game() {
        if !crate::alone("hustler_input::flight::tests::taken_keys_and_the_steering_do_not_reach_the_game", &[]) {
            return;
        }
        let of = |vks: &[u8]| vks.iter().copied().collect::<Keys>();
        first_ask(|down, out| if out { Vec::new() } else { down.iter().copied().filter(|&vk| vk == 0x48 || vk == 0x11).collect() });
        assert_eq!(keys(false, of(&[0x48, 0x57])), of(&[0x57]));
        assert_eq!(keys(false, of(&[0xA3, 0x57])), of(&[0x57]), "Ctrl is either of the two");
        assert_eq!(keys(true, of(&[0x48])), of(&[0x48]), "a panel has it");
        // A tap no frame saw goes to the taker and not to the game.
        keys::press(0x48);
        assert!(keys(false, Keys::default()).is_empty() && !keys::pressed().has(0x48));
        let moved = PadState { left_x: 0.5, right_trigger: 1.0, right_x: 0.25, ..PadState::REST };
        assert_eq!(pad(moved), moved);
        hold(true);
        assert_eq!(keys(false, of(&[0x57, 0x45, 0xA0])), of(&[0x45]));
        assert_eq!(pad(moved), PadState { right_x: 0.25, ..PadState::REST });
        hold(false);
        assert_eq!(keys(false, of(&[0x57])), of(&[0x57]));
    }
}
