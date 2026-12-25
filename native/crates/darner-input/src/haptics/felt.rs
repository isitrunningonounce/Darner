//! What a DualSense's actuators get of the game's haptic sound: felt, and hardly heard. (Ported from VODKA's `gameinput/haptics.rs`,
//! GPL-3.0-or-later; the filter in it after Chris346logo's `dualsense-ps5-parity` 1.3, GPL-3.0-or-later.)
//!
//! - The pad takes every 16th sample of the 48 kHz stream and does not filter it first, so a tone above 1.5 kHz folds back below it as another one.
//!   A PlayStation 5 sends 3 kHz samples, which hold nothing above that. So each channel is low-passed first ([`FILTER`]).
//! - Above a few hundred hertz the actuators sound like a small speaker. A steady sound above [`SPLIT_HZ`] (a car's haptics are the sound of its
//!   engine) is played as a rumble as strong as it was; a hit stays as it is, sharp ([`Felt`]).
//! - The game's own gain for a PlayStation 5 often goes past full. [`Limit`] turns the whole down as far as its loudest part needs, in place of
//!   cutting the tops off, which buzzes; [`fuller`] gives the low part back what that takes.
//! - The motors' part ([`super::motors`]) goes through the same limit.

use std::sync::LazyLock;

use super::RATE;
use super::motors::{self, Motors};

/// The filter's length: a Kaiser-windowed sinc cut at 1.3 kHz, 4 ms late. Flat to 1.1 kHz, and at least 53 dB down from 1.5 kHz on.
const TAPS: usize = 385;
const CUTOFF_HZ: f64 = 1300.0;
const BETA: f64 = 5.0;
/// 48 kHz to the pad's 3 kHz.
pub(super) const DOWN: usize = 16;

static FILTER: LazyLock<[f32; TAPS]> = LazyLock::new(|| {
    // The zeroth-order modified Bessel function of the first kind.
    let i0 = |x: f64| {
        let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
        while term > 1e-12 * sum {
            term *= (x / (2.0 * k)).powi(2);
            sum += term;
            k += 1.0;
        }
        sum
    };
    let middle = (TAPS - 1) as f64 / 2.0;
    let cut = 2.0 * CUTOFF_HZ / f64::from(RATE);
    let taps: [f64; TAPS] = std::array::from_fn(|n| {
        let m = n as f64 - middle;
        let turn = std::f64::consts::PI * cut * m;
        let sinc = if m == 0.0 { 1.0 } else { turn.sin() / turn };
        sinc * i0(BETA * (1.0 - (m / middle).powi(2)).sqrt()) / i0(BETA)
    });
    let sum: f64 = taps.iter().sum();
    taps.map(|tap| (tap / sum) as f32)
});

/// One stream's way to the pad, for both channels.
pub(super) struct Band {
    /// Each channel's last [`TAPS`] samples, twice over, so that a window of them is one slice, the oldest first.
    history: Box<[[f32; 2 * TAPS]; 2]>,
    at: usize,
    felt: Box<[Felt; 2]>,
    limit: Box<[Limit<3>; 2]>,
    /// Holds what the low part, made fuller, and a hit come to together.
    last: Box<[Limit<1>; 2]>,
    motors: Motors,
}

impl Band {
    pub(super) fn new() -> Self {
        Self {
            history: Box::new([[0.0; 2 * TAPS]; 2]),
            at: 0,
            felt: Box::new([Felt::new(), Felt::new()]),
            limit: Box::new([Limit::new(LIMIT), Limit::new(LIMIT)]),
            last: Box::new([Limit::new(LAST_LIMIT), Limit::new(LAST_LIMIT)]),
            motors: Motors::default(),
        }
    }

    /// Makes of the game's haptic sound what the pad is to play: at `gain`, with the motors in it.
    pub(super) fn play(&mut self, frames: &mut [[f32; 2]], gain: f32) {
        let motors = motors::asked();
        for frame in frames {
            *frame = self.push(frame.map(|x| x * gain), motors);
        }
    }

    fn push(&mut self, frame: [f32; 2], motors: [u16; 2]) -> [f32; 2] {
        for (history, x) in self.history.iter_mut().zip(frame) {
            // (Louder than this is held at full all the same.)
            let x = if x.is_finite() { x.clamp(-1000.0, 1000.0) } else { 0.0 };
            history[self.at] = x;
            history[self.at + TAPS] = x;
        }
        self.at = (self.at + 1) % TAPS;
        let motors = self.motors.next(motors);
        std::array::from_fn(|side| {
            let below = dot(&self.history[side][self.at..self.at + TAPS], &FILTER[..]);
            let [low, engine, hit] = self.felt[side].push(below);
            let ([low, engine, hit], gain) = self.limit[side].push([low + motors[side], engine, hit]);
            let ([sum], _) = self.last[side].push([fuller(low, gain) + engine + hit]);
            // The limits keep it below full; this is for their last rounding.
            sum.clamp(-1.0, 1.0)
        })
    }

    /// Whether a motor turns still, or is about to.
    pub(super) fn rumbling(&self) -> bool {
        self.motors.playing()
    }
}

/// `a . b`, in eight lanes.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0f32; 8];
    let (a8, b8) = (a.chunks_exact(8), b.chunks_exact(8));
    let tail: f32 = a8.remainder().iter().zip(b8.remainder()).map(|(x, y)| x * y).sum();
    for (x, y) in a8.zip(b8) {
        for i in 0..8 {
            lanes[i] += x[i] * y[i];
        }
    }
    lanes.iter().sum::<f32>() + tail
}

/// Where the haptics are split. Below, they are felt more than heard, and go as they are.
const SPLIT_HZ: f64 = 200.0;
/// The rumble that stands for a steady sound above the split: from the first to the second as the sound's pitch goes from the one end of [`PITCH_HZ`]
/// to the other.
const RUMBLE_HZ: [f64; 2] = [55.0, 110.0];
const PITCH_HZ: [f64; 2] = [200.0, 1300.0];
/// A hit above the split: its level over [`FAST_S`] is this many times the level over [`SLOW_S`]. From the first on, wholly from the second.
const HIT_RATIO: [f64; 2] = [1.6, 3.0];
const FAST_S: f64 = 0.003;
const SLOW_S: f64 = 0.12;
/// The rumble's level follows over the first, its pitch over the second.
const LEVEL_S: f64 = 0.015;
const PITCH_S: f64 = 0.04;
/// A hit passes for so long after it is no longer told: its body.
const HIT_S: f64 = 0.06;
/// The sound is so far behind its measure (2 ms), so that a hit passes from its very start.
const AHEAD: usize = 96;

/// The part of the way to a new value that a one-pole filter goes with each sample, for a time constant of `seconds`.
pub(super) fn pole(seconds: f64) -> f64 {
    1.0 - (-1.0 / (f64::from(RATE) * seconds)).exp()
}

/// A first- or second-order filter section (transposed direct form II).
#[derive(Clone, Copy)]
struct Section {
    b: [f64; 3],
    a: [f64; 2],
    s: [f64; 2],
}

impl Section {
    /// The low and the high half of a fifth-order Butterworth split at [`SPLIT_HZ`]. Together they pass everything (a hit stays whole), and at each
    /// frequency their powers add up to what went in (the rumble is as strong as what it stands for).
    fn split() -> ([Section; 3], [Section; 3]) {
        let k = (std::f64::consts::PI * SPLIT_HZ / f64::from(RATE)).tan();
        let section = |b: [f64; 3], a: [f64; 2]| Section { b, a, s: [0.0; 2] };
        let one = 1.0 / (1.0 + k);
        let first = |b: [f64; 3]| section(b, [(k - 1.0) * one, 0.0]);
        // The pairs of poles at 36 and 72 degrees from the real axis.
        let pair = |degrees: f64, high: bool| {
            let q = 1.0 / (2.0 * degrees.to_radians().cos());
            let n = 1.0 / (1.0 + k / q + k * k);
            let b = if high { [n, -2.0 * n, n] } else { [k * k * n, 2.0 * k * k * n, k * k * n] };
            section(b, [2.0 * (k * k - 1.0) * n, (1.0 - k / q + k * k) * n])
        };
        (
            [first([k * one, k * one, 0.0]), pair(36.0, false), pair(72.0, false)],
            [first([one, -one, 0.0]), pair(36.0, true), pair(72.0, true)],
        )
    }

    fn through(half: &mut [Section; 3], x: f64) -> f64 {
        half.iter_mut().fold(x, |x, section| section.run(x))
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.s[0];
        self.s[0] = self.b[1] * x - self.a[0] * y + self.s[1];
        self.s[1] = self.b[2] * x - self.a[1] * y;
        // No denormals once the sound is over.
        if y.abs() < 1e-30 && self.s[0].abs() < 1e-30 {
            self.s = [0.0; 2];
        }
        y
    }
}

/// One channel's haptics in their three parts.
struct Felt {
    low: [Section; 3],
    high: [Section; 3],
    /// The upper part's power over [`FAST_S`], [`SLOW_S`] and [`LEVEL_S`], and how often it crosses nought.
    fast: f64,
    slow: f64,
    level: f64,
    crossings: f64,
    last: f64,
    /// How much of the upper part is a hit, 0 to 1.
    hit: f64,
    /// The rumble's phase, in turns.
    phase: f64,
    /// The low and the high part, [`AHEAD`] samples late.
    late: [[f64; 2]; AHEAD],
    at: usize,
}

impl Felt {
    fn new() -> Self {
        let (low, high) = Section::split();
        Self {
            low,
            high,
            fast: 0.0,
            slow: 0.0,
            level: 0.0,
            crossings: 0.0,
            last: 0.0,
            hit: 0.0,
            phase: 0.0,
            late: [[0.0; 2]; AHEAD],
            at: 0,
        }
    }

    /// The low part, the steady upper part as a rumble, and the hits.
    fn push(&mut self, x: f32) -> [f32; 3] {
        static POLES: LazyLock<[f64; 5]> = LazyLock::new(|| [pole(FAST_S), pole(SLOW_S), pole(LEVEL_S), pole(PITCH_S), 1.0 - pole(HIT_S)]);
        let [fast, slow, level, pitch, hold] = *POLES;
        let x = f64::from(x);
        let (low, high) = (Section::through(&mut self.low, x), Section::through(&mut self.high, x));
        let power = high * high;
        self.fast += (power - self.fast) * fast;
        self.slow += (power - self.slow) * slow;
        self.level += (power - self.level) * level;
        let crossed = (high > 0.0) != (self.last > 0.0) && high != 0.0;
        self.crossings += (f64::from(u8::from(crossed)) - self.crossings) * pitch;
        self.last = high;
        let ratio = if self.slow > 1e-18 { (self.fast / self.slow).sqrt() } else { 0.0 };
        let t = ((ratio - HIT_RATIO[0]) / (HIT_RATIO[1] - HIT_RATIO[0])).clamp(0.0, 1.0);
        self.hit = (t * t * (3.0 - 2.0 * t)).max(self.hit * hold);
        if self.hit < 1e-9 {
            self.hit = 0.0;
        }
        if self.fast < 1e-30 && self.slow < 1e-30 && self.level < 1e-30 {
            (self.fast, self.slow, self.level) = (0.0, 0.0, 0.0);
        }
        let [low, high] = std::mem::replace(&mut self.late[self.at], [low, high]);
        self.at = (self.at + 1) % AHEAD;
        // Two crossings to a wave.
        let heard = self.crossings * f64::from(RATE) / 2.0;
        let along = ((heard - PITCH_HZ[0]) / (PITCH_HZ[1] - PITCH_HZ[0])).clamp(0.0, 1.0);
        self.phase = (self.phase + (RUMBLE_HZ[0] + along * (RUMBLE_HZ[1] - RUMBLE_HZ[0])) / f64::from(RATE)).fract();
        // A sine's power is half its peak's square.
        let rumble = (2.0 * self.level).sqrt() * (std::f64::consts::TAU * self.phase).sin();
        // The hit and the rumble are apart, so their powers add up.
        [low as f32, ((1.0 - self.hit).sqrt() * rumble) as f32, (self.hit.sqrt() * high) as f32]
    }
}

/// Up to the first the haptics go as they are. Above, the limit bends them towards the second, just below full, which they never pass.
const LIMIT: [f32; 2] = [0.8, 0.98];
/// The same after [`fuller`], whose waves are at full already.
const LAST_LIMIT: [f32; 2] = [0.95, 0.995];
/// The limit's gain at which [`fuller`] is wholly on: 3 dB past full.
const FULL_FROM: f32 = 0.7;
/// The limit sees so far ahead (1 ms) and turns down within it, keeps its level for the second time (a slow wave's whole period, so that it does not go
/// up and down within one), and then turns up over the third.
const LOOK: usize = 48;
const LIMIT_HOLD_S: f64 = 0.03;
const LIMIT_UP_S: f64 = 0.08;

/// Holds a channel below full by turning it down as a whole, as far as its loudest part ahead needs: the waves keep their shape.
struct Limit<const N: usize> {
    knee: f32,
    top: f32,
    /// The parts of the sound, turned down together by what their sum needs.
    late: [[f32; N]; LOOK],
    needs: [f32; LOOK],
    at: usize,
    gain: f32,
    /// The samples left before it may turn up.
    held: u32,
}

impl<const N: usize> Limit<N> {
    fn new([knee, top]: [f32; 2]) -> Self {
        Self { knee, top, late: [[0.0; N]; LOOK], needs: [1.0; LOOK], at: 0, gain: 1.0, held: 0 }
    }

    /// `level`, bent above the knee: the same slope there, and never past the top.
    fn bent(&self, level: f32) -> f32 {
        if level <= self.knee {
            return level;
        }
        self.knee + (self.top - self.knee) * ((level - self.knee) / (self.top - self.knee)).tanh()
    }

    /// The parts, held below full, and by how much.
    fn push(&mut self, x: [f32; N]) -> ([f32; N], f32) {
        static UP: LazyLock<f32> = LazyLock::new(|| pole(LIMIT_UP_S) as f32);
        const DOWN: f32 = 8.0 / LOOK as f32;
        const HOLD: u32 = (LIMIT_HOLD_S * RATE as f64) as u32;
        let level = x.iter().sum::<f32>().abs();
        let need = if level > self.knee { self.bent(level) / level } else { 1.0 };
        let want = self.needs.iter().fold(need, |least, &need| least.min(need));
        let out = std::mem::replace(&mut self.late[self.at], x);
        self.needs[self.at] = need;
        self.at = (self.at + 1) % LOOK;
        if want < self.gain {
            self.gain += (want - self.gain) * DOWN;
            self.held = HOLD;
        } else if want < self.gain * 1.02 {
            self.held = HOLD;
        } else if self.held > 0 {
            self.held -= 1;
        } else {
            self.gain += (want - self.gain) * *UP;
        }
        (out.map(|x| x * self.gain), self.gain)
    }
}

/// The low part `x`, which the limit turned down to `gain`, as strong as a wave below full can be: rounder at its top, which gives a tone 15 % more than
/// its own full. A PlayStation 5 cuts the tops off there, which is a little more, and buzzes. Below full nothing is changed.
fn fuller(x: f32, gain: f32) -> f32 {
    let part = ((1.0 - gain) / (1.0 - FULL_FROM)).clamp(0.0, 1.0);
    let x = x.clamp(-1.0, 1.0);
    // The sine's third harmonic, a sixth of it, taken off its top.
    let round = 3f32.sqrt() * (x - 4.0 / 9.0 * x * x * x);
    x + (round - x) * part
}

#[cfg(test)]
mod tests {
    use super::*;

    const STILL: [u16; 2] = [0, 0];

    fn through(x: impl Fn(usize) -> f32, n: usize) -> Vec<f32> {
        let mut band = Band::new();
        (0..n).map(|i| band.push([x(i); 2], STILL)[0]).collect()
    }

    fn tone(hz: f64, amplitude: f64) -> impl Fn(usize) -> f32 {
        move |i| (amplitude * (std::f64::consts::TAU * hz * i as f64 / f64::from(RATE)).sin()) as f32
    }

    fn power(x: &[f32]) -> f64 {
        x.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>() / x.len() as f64
    }

    /// The power of `x` at `hz` (Goertzel).
    fn power_at(x: &[f32], hz: f64) -> f64 {
        let w = std::f64::consts::TAU * hz / f64::from(RATE);
        let (mut s1, mut s2) = (0.0, 0.0);
        for &v in x {
            (s2, s1) = (s1, f64::from(v) + 2.0 * w.cos() * s1 - s2);
        }
        let n = x.len() as f64;
        2.0 * (s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2) / (n * n)
    }

    fn db(a: f64, b: f64) -> f64 {
        10.0 * (a / b).log10()
    }

    #[test]
    fn what_the_pad_would_fold_back_is_gone_and_the_rest_as_strong_as_it_was() {
        // Read as the pad reads it: every 16th sample. The tone's own power is 0.125.
        let level = |hz: f64| {
            let picked: Vec<f32> = through(tone(hz, 0.5), 48_000).into_iter().skip(DOWN - 1).step_by(DOWN).collect();
            db(power(&picked[picked.len() / 2..]), 0.125)
        };
        for hz in [30.0, 100.0, 250.0, 500.0, 1000.0] {
            assert!(level(hz).abs() < 0.3, "{hz} Hz: {:.2} dB", level(hz));
        }
        for hz in [1600.0, 2000.0, 2700.0, 3100.0, 4500.0, 9000.0] {
            assert!(level(hz) < -38.0, "{hz} Hz folds back at {:.1} dB", level(hz));
        }
    }

    #[test]
    fn quiet_haptics_pass_as_they_are_and_none_leaves_the_range() {
        assert!(through(|_| 50.0, 2000).iter().all(|s| s.abs() <= 1.0));
        assert!(through(|i| if i % 7 == 0 { f32::NAN } else { f32::INFINITY }, 2000).iter().all(|s| *s == 0.0));
        let peak = |out: &[f32]| out[out.len() / 2..].iter().fold(0f32, |most, x| most.max(x.abs()));
        let quiet = peak(&through(tone(60.0, 0.003), 9600));
        assert!((quiet - 0.003).abs() < 2e-4, "{quiet}");
        let strong = peak(&through(tone(30.0, 0.7), 48_000));
        assert!((strong - 0.7).abs() < 0.01, "{strong}");
    }

    #[test]
    fn a_steady_sound_is_a_rumble_as_strong_and_not_a_tone() {
        let mut pitches = Vec::new();
        for hz in [300.0, 600.0, 1000.0] {
            let out = through(tone(hz, 0.4), 48_000);
            let tail = &out[24_000..];
            assert!(db(power(tail), 0.08).abs() < 0.5, "{hz} Hz: {:.2} dB", db(power(tail), 0.08));
            // Nearly none of it is left at the sound's own pitch or above. (300 Hz is half an octave above the split.)
            let left = db(power_at(tail, hz), power(tail));
            assert!(left < if hz < 500.0 { -16.0 } else { -40.0 }, "{hz} Hz: {left:.1} dB left");
            assert!([2.0, 3.0].iter().all(|n| power_at(tail, hz * n) / power(tail) < 1e-3), "{hz} Hz");
            pitches.push(tail.windows(2).filter(|w| (w[0] > 0.0) != (w[1] > 0.0)).count());
        }
        // Low, and higher for a higher sound, as an engine's revs are. (Crossings in half a second: the pitch.)
        assert!(pitches.iter().all(|hz| (50..=115).contains(hz)) && pitches.is_sorted_by(|a, b| a < b), "{pitches:?}");
    }

    #[test]
    fn a_hit_passes_sharp_from_its_start_over_a_running_engine() {
        let engine = tone(400.0, 0.05);
        // 600 Hz that die away in 25 ms.
        let crash = |i: usize| {
            let t = i as f64 / f64::from(RATE) - 1.0;
            if t < 0.0 { 0.0 } else { (0.6 * (-t / 0.025).exp() * (std::f64::consts::TAU * 600.0 * t).sin()) as f32 }
        };
        let both = through(|i| engine(i) + crash(i), 72_000);
        let alone = through(&engine, 72_000);
        let late = (TAPS - 1) / 2 + AHEAD + 2 * LOOK;
        let hit: Vec<f32> = (0..2400).map(|i| crash(48_000 + i)).collect();
        let felt: Vec<f32> = (0..2400).map(|i| both[48_000 + late + i] - alone[48_000 + late + i]).collect();
        // Its first 2 ms, and the whole of it.
        for n in [96, 2400] {
            let (strength, pitch) = (db(power(&felt[..n]), power(&hit[..n])), db(power_at(&felt[..n], 600.0), power_at(&hit[..n], 600.0)));
            assert!(strength.abs() < 1.5 && pitch.abs() < 1.5, "first {n}: {strength:.2} dB, {pitch:.2} dB at 600 Hz");
        }
        let early: Vec<f32> = (late - 300..late).map(|i| both[48_000 + i] - alone[48_000 + i]).collect();
        assert!(power(&early) < 0.05 * power(&hit));
    }

    #[test]
    fn past_full_is_held_without_cutting_the_tops_off() {
        for (hz, times) in [(40.0, 1.5), (40.0, 4.0), (60.0, 10.0), (80.0, 10.0), (120.0, 4.0)] {
            let x = tone(hz, times);
            let ours = through(&x, 48_000);
            let cut: Vec<f32> = (0..48_000).map(|i| x(i).clamp(-1.0, 1.0)).collect();
            let at = |out: &[f32], n: f64| power_at(&out[24_000..], hz * n);
            // Within 1.6 dB of a PlayStation 5's, which cuts them off, and without its buzz.
            assert!(db(at(&ours, 1.0), at(&cut, 1.0)) > -1.6, "{hz} Hz x{times}");
            assert!(db(at(&ours, 3.0), at(&ours, 1.0)) < -14.0, "{hz} Hz x{times}");
            assert!([5.0, 7.0, 9.0].iter().all(|&n| db(at(&ours, n), at(&ours, 1.0)) < -35.0), "{hz} Hz x{times}");
        }
    }

    #[test]
    fn the_two_halves_are_the_whole_and_share_its_power() {
        let (mut low, mut high) = Section::split();
        for hz in [50.0, 150.0, 200.0, 260.0, 800.0] {
            let x = tone(hz, 1.0);
            let halves: Vec<[f64; 2]> =
                (0..48_000).map(|i| [Section::through(&mut low, x(i).into()), Section::through(&mut high, x(i).into())]).collect();
            let of = |part: fn(&[f64; 2]) -> f64| halves[24_000..].iter().map(|both| part(both).powi(2)).sum::<f64>() / 24_000.0;
            assert!((of(|b| b[0]) + of(|b| b[1]) - 0.5).abs() < 0.005 && (of(|b| b[0] + b[1]) - 0.5).abs() < 0.005, "{hz} Hz");
        }
    }

    #[test]
    fn a_motor_is_felt_beside_the_haptic_sound_and_not_in_place_of_it() {
        let played = |sound: f64, motors: [u16; 2]| {
            let (mut band, x) = (Band::new(), tone(40.0, sound));
            let out: Vec<[f32; 2]> = (0..48_000).map(|i| band.push([x(i); 2], motors)).collect();
            [0, 1].map(|side| out[24_000..].iter().map(|frame| frame[side]).collect::<Vec<_>>())
        };
        let (alone, both) = (played(0.2, STILL), played(0.2, [16384, 0]));
        assert!(db(power_at(&both[0], 40.0), power_at(&alone[0], 40.0)).abs() < 0.1);
        assert!((power_at(&both[0], 62.0).sqrt() - 0.25 / 2f64.sqrt()).abs() < 0.01, "{}", power_at(&both[0], 62.0));
        assert_eq!(both[1], alone[1]);
        // Both at full: still no more than full.
        assert!(played(10.0, [65535, 65535]).iter().flatten().all(|x| x.abs() <= 1.0));
    }
}
