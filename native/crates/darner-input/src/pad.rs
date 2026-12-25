//! A gamepad's state as this crate keeps it, however it was made: an Xbox pad, a PlayStation pad, or keys and mouse. How several of them become the
//! one pad the game sees, and which kind of device the player used last.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

use crate::keys::Keys;

/// The buttons, a bit each.
pub const MENU: u32 = 0x1;
pub const VIEW: u32 = 0x2;
pub const A: u32 = 0x4;
pub const B: u32 = 0x8;
pub const X: u32 = 0x10;
pub const Y: u32 = 0x20;
pub const UP: u32 = 0x40;
pub const DOWN: u32 = 0x80;
pub const LEFT: u32 = 0x100;
pub const RIGHT: u32 = 0x200;
pub const LEFT_SHOULDER: u32 = 0x400;
pub const RIGHT_SHOULDER: u32 = 0x800;
pub const LEFT_STICK: u32 = 0x1000;
pub const RIGHT_STICK: u32 = 0x2000;

/// The buttons an Xbox pad does not have, where the pad and the way it is read give them. They are ours, never the game's.
///
/// A PlayStation pad's Create (its touchpad's click is the game's View), and that click itself.
pub const CREATE: u32 = 0x4000_0000;
pub const TOUCHPAD: u32 = 0x2000_0000;
/// The Xbox or PS button; an Xbox Series pad's Share, a DualSense's mute.
pub const GUIDE: u32 = 0x0100_0000;
pub const MISC: u32 = 0x0200_0000;
/// The buttons on the back, as SDL names them: the upper one under each hand, then the lower.
pub const PADDLE_R1: u32 = 0x0001_0000;
pub const PADDLE_L1: u32 = 0x0002_0000;
pub const PADDLE_R2: u32 = 0x0004_0000;
pub const PADDLE_L2: u32 = 0x0008_0000;
pub const EXTRA: u32 = GUIDE | MISC | PADDLE_R1 | PADDLE_L1 | PADDLE_R2 | PADDLE_L2;
/// Taken off before the game reads the buttons.
pub const OURS: u32 = CREATE | TOUCHPAD | EXTRA;

/// The places Windows has for Xbox pads.
pub(crate) const PADS: usize = 4;

/// The keyboard's stand-in gamepad while `bindings.ini` is off (virtual key, button).
/// Sticks: W/A/S/D left, I/J/K/L right; triggers Z and C.
const FALLBACK_BUTTONS: [(u8, u32); 14] = [
    (0x1B, MENU), // Esc
    (0x09, VIEW), // Tab
    (0x0D, A),    // Enter
    (0x08, B),    // Backspace
    (b'X', X),
    (b'Y', Y),
    (0x26, UP), // arrows
    (0x28, DOWN),
    (0x25, LEFT),
    (0x27, RIGHT),
    (b'Q', LEFT_SHOULDER),
    (b'E', RIGHT_SHOULDER),
    (b'F', LEFT_STICK),
    (b'H', RIGHT_STICK),
];

/// What a pad reads: triggers 0 to 1, sticks -1 to 1 (up positive).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PadState {
    pub buttons: u32,
    pub left_trigger: f32,
    pub right_trigger: f32,
    pub left_x: f32,
    pub left_y: f32,
    pub right_x: f32,
    pub right_y: f32,
}

impl PadState {
    pub(crate) const REST: Self = Self {
        buttons: 0,
        left_trigger: 0.0,
        right_trigger: 0.0,
        left_x: 0.0,
        left_y: 0.0,
        right_x: 0.0,
        right_y: 0.0,
    };

    /// Whether anything on the pad is pressed or held off its rest.
    pub(crate) fn pressed(&self) -> bool {
        self.buttons != 0
            || [self.left_trigger, self.right_trigger, self.left_x, self.left_y, self.right_x, self.right_y]
                .iter()
                .any(|v| v.abs() > 0.25)
    }
}

/// The pad the keys make by the fixed table.
pub(crate) fn fallback(keys: Keys) -> PadState {
    let on = |vk: u8| if keys.has(vk) { 1.0 } else { 0.0 };
    PadState {
        buttons: FALLBACK_BUTTONS
            .iter()
            .filter(|(vk, _)| on(*vk) != 0.0)
            .fold(0, |all, (_, bit)| all | bit),
        left_trigger: on(b'Z'),
        right_trigger: on(b'C'),
        left_x: on(b'D') - on(b'A'),
        left_y: on(b'W') - on(b'S'),
        right_x: on(b'L') - on(b'J'),
        right_y: on(b'I') - on(b'K'),
    }
}

/// Several pads as one: every button held on any of them, each trigger
/// its furthest press, each stick the one pushed furthest. It is how the
/// game itself joins the devices of one player, so a second pad in the
/// player's hands, or lying on the desk, acts as it would there.
pub(crate) fn merged(pads: &[Option<PadState>]) -> PadState {
    let reach = |x: f32, y: f32| x * x + y * y;
    let mut all = PadState::default();
    for pad in pads.iter().flatten() {
        all.buttons |= pad.buttons;
        all.left_trigger = all.left_trigger.max(pad.left_trigger);
        all.right_trigger = all.right_trigger.max(pad.right_trigger);
        if reach(pad.left_x, pad.left_y) > reach(all.left_x, all.left_y) {
            (all.left_x, all.left_y) = (pad.left_x, pad.left_y);
        }
        if reach(pad.right_x, pad.right_y) > reach(all.right_x, all.right_y) {
            (all.right_x, all.right_y) = (pad.right_x, pad.right_y);
        }
    }
    all
}

/// A pad with the keyboard's stand-in state on top: its buttons added, and
/// a trigger or stick the keys drive taking the keys' value while held.
pub(crate) fn with_keys(pad: PadState, keys: &PadState) -> PadState {
    let or = |pad: f32, key: f32| if key != 0.0 { key } else { pad };
    PadState {
        buttons: pad.buttons | keys.buttons,
        left_trigger: or(pad.left_trigger, keys.left_trigger),
        right_trigger: or(pad.right_trigger, keys.right_trigger),
        left_x: or(pad.left_x, keys.left_x),
        left_y: or(pad.left_y, keys.left_y),
        right_x: or(pad.right_x, keys.right_x),
        right_y: or(pad.right_y, keys.right_y),
    }
}

/// The kind of device the player used last, which the prompts on the screen follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LastInput {
    /// A key, a mouse button/wheel, or deliberate mouse movement.
    KeyboardMouse,
    /// A pad read through XInput.
    Pad,
    /// A DualSense, DualSense Edge or DualShock 4, read by ourselves.
    PlayStationPad,
}

/// [`LastInput`] encoded as a u8; 0 until any input is seen.
static LAST_INPUT: AtomicU8 = AtomicU8::new(0);
/// The same of the pads alone: a keyboard or a mouse used after one does not change it.
static LAST_PAD: AtomicU8 = AtomicU8::new(0);
/// A pad that is not read by [`crate::playstation`] is connected.
static OTHER_PAD: AtomicBool = AtomicBool::new(false);

impl LastInput {
    const fn code(self) -> u8 {
        match self {
            Self::KeyboardMouse => 1,
            Self::Pad => 2,
            Self::PlayStationPad => 3,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::KeyboardMouse),
            2 => Some(Self::Pad),
            3 => Some(Self::PlayStationPad),
            _ => None,
        }
    }
}

pub(crate) fn note_input(input: LastInput) {
    LAST_INPUT.store(input.code(), Relaxed);
    if input != LastInput::KeyboardMouse {
        LAST_PAD.store(input.code(), Relaxed);
    }
}

/// Whether a pad other than a PlayStation's is there. Said every frame.
pub(crate) fn note_other_pad(there: bool) {
    OTHER_PAD.store(there, Relaxed);
}

/// Whether a PlayStation pad is not the one in use: the keyboard and mouse are, or another pad that is still there. It then neither shakes nor
/// stiffens its triggers, and its speaker is silent.
pub(crate) fn playstation_aside() -> bool {
    playstation_aside_of(last_input(), OTHER_PAD.load(Relaxed))
}

fn playstation_aside_of(last: Option<LastInput>, other: bool) -> bool {
    match last {
        Some(LastInput::KeyboardMouse) => true,
        Some(LastInput::Pad) => other,
        Some(LastInput::PlayStationPad) | None => false,
    }
}

/// Whether another pad, still connected, is the pad used last, also while the keyboard and mouse are used after it. The PlayStation's ways with
/// the game's rumble (`ps5_rumble`, `engine_haptics`) are off then: the other pad gets the game's own.
pub(crate) fn other_pad_in_use() -> bool {
    other_pad_in_use_of(LastInput::from_code(LAST_PAD.load(Relaxed)), OTHER_PAD.load(Relaxed))
}

fn other_pad_in_use_of(last: Option<LastInput>, other: bool) -> bool {
    last == Some(LastInput::Pad) && other
}

/// The kind of device the player used last; `None` until any input is seen.
pub(crate) fn last_input() -> Option<LastInput> {
    LastInput::from_code(LAST_INPUT.load(Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_playstation_pad_steps_aside_for_the_keyboard_and_for_another_pad_in_use() {
        assert!(playstation_aside_of(Some(LastInput::KeyboardMouse), false) && playstation_aside_of(Some(LastInput::Pad), true));
        // The other pad gone: the PlayStation pad is all there is.
        assert!(!playstation_aside_of(Some(LastInput::Pad), false) && !playstation_aside_of(Some(LastInput::PlayStationPad), true));
        assert!(!playstation_aside_of(None, true));
        assert!(other_pad_in_use_of(Some(LastInput::Pad), true) && !other_pad_in_use_of(Some(LastInput::Pad), false));
        assert!(!other_pad_in_use_of(Some(LastInput::PlayStationPad), true) && !other_pad_in_use_of(None, true));
    }
}
