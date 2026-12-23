//! What turns the camera, told to whoever foretells where it will look (`hustler-pc`'s Frame Warp): the mouse's counts as they come, when the
//! game took them, and the right stick of every frame.
use std::sync::OnceLock;

/// Whom to tell. Called on the threads that read; none of them may wait for long.
pub struct Told {
    /// The mouse moved by so many counts (right, down) while they are the camera's.
    pub counts: fn(i32, i32),
    /// The game's camera took all of them so far; by so many radians (right, up) one turns it now.
    pub taken: fn([f32; 2]),
    /// Those it did not take are lost.
    pub dropped: fn(),
    /// The right stick (-1 to 1, up positive), and whether the player sits in a vehicle. Once a frame.
    pub stick: fn(f32, f32, bool),
}

static TOLD: OnceLock<Told> = OnceLock::new();

/// Once.
pub fn tell(told: Told) {
    let _ = TOLD.set(told);
}

/// Whether the player looks through the camera now: the game asked for it lately, and neither a wheel nor a panel of ours has the input.
pub fn looks() -> bool {
    !crate::held_out() && crate::mouselook::looks_now() && !crate::mouselook::radial_wheel_active()
}

pub(crate) fn told() -> Option<&'static Told> {
    TOLD.get()
}
