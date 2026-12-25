//! The motors' part of a DualSense's vibration, for while its haptics play. It has no motors: it makes the classic rumble on its actuators, and only
//! while the sound of the haptics is off, so that each rumble of the game (hits, shots, the scripts' shakes) silenced them. So the pad that plays
//! the haptics is not told of the motors; what they would do is played here as part of the sound. (From VODKA's `gameinput/haptics/rumble.rs`,
//! GPL-3.0-or-later.)

use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};

use super::RATE;

/// The left, heavy motor's wave and the right, light one's: both low enough to be felt and not heard.
const HZ: [f64; 2] = [62.0, 150.0];
/// The levels follow over this long, so that no effect begins with a click.
const FOLLOW_S: f64 = 0.004;
/// Below it a motor stands still.
const STILL: f32 = 1e-3;

/// The speeds asked for: the left in the upper half, the right in the lower.
static ASKED: AtomicU32 = AtomicU32::new(0);

/// The motors' speeds from now on.
pub(crate) fn ask((left, right): (u16, u16)) {
    ASKED.store(u32::from(left) << 16 | u32::from(right), Ordering::Relaxed);
}

#[derive(Default)]
pub(super) struct Motors {
    level: [f32; 2],
    phase: [f64; 2],
}

impl Motors {
    /// Makes of the haptic sound what the pad is to play: at its gain, and the motors in it.
    pub(super) fn mix(&mut self, frames: &mut [[f32; 2]], gain: f32) {
        let asked = ASKED.load(Ordering::Relaxed);
        self.mix_at(frames, gain, [(asked >> 16) as u16, asked as u16]);
    }

    fn mix_at(&mut self, frames: &mut [[f32; 2]], gain: f32, asked: [u16; 2]) {
        for frame in frames {
            let motors = self.next(asked);
            *frame = std::array::from_fn(|side| (frame[side] * gain + motors[side]).clamp(-1.0, 1.0));
        }
    }

    /// The motors' next sample on the left and the right.
    fn next(&mut self, asked: [u16; 2]) -> [f32; 2] {
        static FOLLOW: LazyLock<f32> = LazyLock::new(|| (1.0 - (-1.0 / (FOLLOW_S * f64::from(RATE))).exp()) as f32);
        std::array::from_fn(|i| {
            let to = f32::from(asked[i]) / f32::from(u16::MAX);
            self.level[i] += (to - self.level[i]) * *FOLLOW;
            if to == 0.0 && self.level[i] < STILL {
                (self.level[i], self.phase[i]) = (0.0, 0.0);
                return 0.0;
            }
            self.phase[i] = (self.phase[i] + HZ[i] / f64::from(RATE)).fract();
            self.level[i] * (std::f64::consts::TAU * self.phase[i]).sin() as f32
        })
    }

    /// Whether one turns still, or is about to.
    pub(super) fn playing(&self) -> bool {
        ASKED.load(Ordering::Relaxed) != 0 || self.level != [0.0; 2]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_motor_turns_on_its_side_at_its_speed_without_a_click() {
        let mut motors = Motors::default();
        let (mut last, mut most) = ([0f32; 2], [0f32; 2]);
        for i in 0..48_000 {
            let now = motors.next(if i < 24_000 { [65535, 0] } else { [0, 32768] });
            // The steepest step of the light motor's own wave.
            let steepest = (std::f64::consts::TAU * HZ[1] / f64::from(RATE)) as f32 + 0.006;
            assert!((0..2).all(|s| (now[s] - last[s]).abs() < steepest), "{i}: {last:?} {now:?}");
            if i < 24_000 {
                assert_eq!(now[1], 0.0);
                most[0] = most[0].max(now[0].abs());
            } else if i > 26_400 {
                assert_eq!(now[0], 0.0);
                most[1] = most[1].max(now[1].abs());
            }
            last = now;
        }
        assert!((most[0] - 1.0).abs() < 0.01 && (most[1] - 0.5).abs() < 0.01, "{most:?}");
        for _ in 0..4800 {
            motors.next([0, 0]);
        }
        assert_eq!(motors.level, [0.0; 2]);
    }

    #[test]
    fn the_haptic_sound_is_felt_beside_a_motor_that_turns() {
        let sound = |n: usize| (n as f32 * 0.02).sin() * 0.1;
        let mut frames: Vec<[f32; 2]> = (0..9600).map(|n| [sound(n); 2]).collect();
        let mut alone = vec![[0.0; 2]; 9600];
        Motors::default().mix_at(&mut frames, 2.0, [16384, 0]);
        Motors::default().mix_at(&mut alone, 2.0, [16384, 0]);
        for (n, (both, motor)) in frames.iter().zip(&alone).enumerate() {
            assert!((both[0] - motor[0] - 2.0 * sound(n)).abs() < 1e-5 && (both[1] - 2.0 * sound(n)).abs() < 1e-6, "{n}");
        }
        // Nothing asked for: the sound alone. More than full: full.
        let mut frames = [[0.25, -3.0]];
        Motors::default().mix_at(&mut frames, 2.0, [0, 0]);
        assert_eq!(frames, [[0.5, -1.0]]);
    }
}
