//! Meditation shows both script axis pairs after its two trigger gauges. Other activities use
//! the same script actions, so their reads alone must never take over the camera.
pub const RIGHT_X: usize = 0x2BB;
pub const RIGHT_Y: usize = 0x2BC;
pub const AXES: [usize; 4] = [0x2B9, 0x2BA, RIGHT_X, RIGHT_Y];

const LEFT: &str = "INPUTHC_0x1f8eef84,INPUTHC_0x5418d8ab";
const RIGHT: &str = "INPUTHC_0xa6b769e9,INPUTHC_0x27a5ebc0";

#[derive(Default)]
pub struct Gauges {
    slots: [Option<(usize, u32)>; 2],
}

impl Gauges {
    pub const fn new() -> Self {
        Self { slots: [None; 2] }
    }

    pub fn observe(&mut self, component: usize, slot: usize, token: Option<&str>, frame: u32) {
        if token == Some([LEFT, RIGHT][slot]) {
            self.slots[slot] = Some((component, frame));
        } else if self.slots[slot].is_some_and(|(owner, _)| owner == component) {
            self.slots[slot] = None;
        }
    }

    /// The HUD updates the two slots separately. Their exact tokens start capture;
    /// subsequent axis reads sustain it even if the neutral right stick isn't polled.
    pub fn active(&self, frame: u32, was_active: bool, axis_read: bool) -> bool {
        let [Some((_, left)), Some((_, right))] = self.slots else { return false };
        // The HUD appears before the script begins polling. Allow that transition
        // only after both cues have started capture.
        let grace = if was_active { 60 } else { 12 };
        (frame.wrapping_sub(left) <= grace && frame.wrapping_sub(right) <= grace)
            || (was_active && axis_read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staggered_gauges_arm_once_and_left_axis_reads_sustain_capture() {
        let mut g = Gauges::new();
        g.observe(1, 0, Some(LEFT), 100);
        g.observe(2, 1, Some("SCRIPT_RT"), 100);
        assert!(!g.active(100, false, true));
        g.observe(2, 1, Some(RIGHT), 101);
        assert!(g.active(101, false, false));
        g.observe(3, 0, None, 102);
        assert!(g.active(150, true, false));
        assert!(g.active(162, true, true));
        assert!(!g.active(163, true, false));
        assert!(!g.active(164, false, true));
        g.observe(2, 1, None, 165);
        assert!(!g.active(165, true, true));
    }
}
