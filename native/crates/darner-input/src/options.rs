//! What the player chose for a PlayStation controller, in the menu or by a variable, that the game's own menus do not have. From Vodka's
//! `modules/gameinput/options.rs`.

use std::sync::atomic::{AtomicU32, Ordering};

/// The options. What a value means is said where it is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum ControllerOption {
    /// The game's police lights on the light bar.
    LightBar,
    /// The phone and the police radio on the controller: 0 off, 1 on it alone, 2 on the main output too.
    Speaker,
    CopScanner,
    /// 0 what is there, 1 Bluetooth, 2 the cable.
    Connection,
    /// Times that.
    HapticsBoost,
    /// 0 off, 1 the map, 2 the map and swipes, 3 swipes.
    Touchpad,
    TouchInvert,
    TouchSpeed,
    /// The controller's own number, 64 to 100.
    SpeakerVolume,
    /// 1: a press moves the speaker's sounds to the main output, or back.
    MuteButton,
    /// 0 to 20 (10: as on a PlayStation 5).
    TriggerStrength,
    /// 1 blue, 2 red, 3 amber, 4 magenta, 5 green, 6 purple, 7 white.
    LightBarColor,
    PhoneSpeaker,
    /// What a swipe on the touchpad presses, 0 nothing, else 1 to 16 ([`crate::touchpad`]).
    SwipeUp,
    SwipeDown,
    SwipeLeft,
    SwipeRight,
    SwipeHoldUp,
    SwipeHoldDown,
    SwipeHoldLeft,
    SwipeHoldRight,
    /// The colour while the player is the first or the second of the game's two people.
    FirstLightBar,
    SecondLightBar,
    WantedStars,
    AimTrigger,
    ShootTrigger,
    BrakeTrigger,
    GasTrigger,
    /// 0 to 10.
    AlwaysOnStiffness,
}

const COUNT: usize = ControllerOption::AlwaysOnStiffness as usize + 1;

/// No choice made: the default.
const NONE: u32 = u32::MAX;
/// The choices, as `f32` bits (none of which is [`NONE`]).
static CHOSEN: [AtomicU32; COUNT] = [const { AtomicU32::new(NONE) }; COUNT];

/// What was chosen; `None` leaves the default.
pub(crate) fn chosen(option: ControllerOption) -> Option<f32> {
    let bits = CHOSEN[option as usize].load(Ordering::Relaxed);
    (bits != NONE).then(|| f32::from_bits(bits))
}

/// Whether one of the switches is on.
pub(super) fn on(option: ControllerOption) -> bool {
    chosen(option) != Some(0.0)
}

/// Sets `option`, at once.
pub(crate) fn set(option: ControllerOption, value: Option<f32>) {
    CHOSEN[option as usize].store(value.filter(|v| v.is_finite()).map_or(NONE, f32::to_bits), Ordering::Relaxed);
    if option == ControllerOption::MuteButton && value != Some(1.0) {
        super::speaker::unmute();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_on_until_turned_off_and_apart() {
        assert!(on(ControllerOption::LightBar));
        set(ControllerOption::LightBar, Some(0.0));
        assert!(!on(ControllerOption::LightBar) && on(ControllerOption::CopScanner));
        set(ControllerOption::LightBar, Some(1.0));
        assert!(on(ControllerOption::LightBar));
        set(ControllerOption::LightBar, None);
        assert_eq!(chosen(ControllerOption::LightBar), None);
    }

    #[test]
    fn each_option_is_kept_apart_until_cleared() {
        // One the other tests leave alone.
        let option = ControllerOption::Connection;
        set(option, Some(0.0));
        assert_eq!(chosen(option), Some(0.0));
        set(option, Some(f32::NAN));
        assert_eq!(chosen(option), None);
    }
}
