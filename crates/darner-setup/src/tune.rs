//! The window's music: a loop of 32 bars in the manner of the action games of the eighties, written for this and made here from what their
//! sound chip had: pulse waves, a triangle of sixteen steps and noise. No sample, no file.

pub const RATE: usize = 44_100;
/// A sixteenth at 176 beats a minute, in frames.
const STEP: usize = 3_760;
const BARS: usize = 32;
/// The loop's length in frames.
pub const FRAMES: usize = STEP * 16 * BARS;

const EM: [u8; 4] = [28, 64, 67, 71];
const C: [u8; 4] = [36, 64, 67, 72];
const D: [u8; 4] = [38, 62, 66, 69];
const B: [u8; 4] = [35, 63, 66, 71];
const G: [u8; 4] = [31, 62, 67, 71];
const AM: [u8; 4] = [33, 64, 69, 72];
/// Each bar's chord, the bass note and three above, as MIDI numbers: how it begins (4 bars), the tune (8), its second part (8), a rest (4) and
/// the tune in two voices (8).
const CHORDS: [[u8; 4]; BARS] = [
    EM, EM, C, D, EM, C, D, EM, EM, C, D, B, C, D, EM, G, C, D, B, B, AM, C, D, B, EM, C, D, EM, EM, C, D, B,
];
/// The tune, eight bars: note and length in sixteenths.
const TUNE: &[(u8, usize)] = &[
    (76, 2), (79, 2), (83, 3), (81, 1), (79, 2), (78, 2), (79, 4), (84, 3), (83, 3), (79, 2), (76, 4), (79, 2), (81, 2),
    (81, 3), (78, 3), (74, 2), (78, 4), (81, 2), (83, 2), (83, 6), (79, 1), (81, 1), (83, 2), (86, 2), (88, 4),
    (88, 3), (86, 1), (83, 2), (79, 2), (83, 4), (81, 2), (79, 2), (79, 3), (81, 1), (79, 2), (76, 2), (72, 4), (76, 2), (79, 2),
    (78, 3), (79, 1), (81, 2), (78, 2), (74, 2), (78, 2), (81, 2), (86, 2), (83, 4), (87, 4), (90, 2), (87, 2), (83, 4),
];
/// Its second part, eight bars.
const SECOND: &[(u8, usize)] = &[
    (88, 6), (86, 2), (84, 4), (79, 4), (86, 6), (84, 2), (81, 4), (78, 4), (83, 4), (79, 2), (83, 2), (88, 6), (86, 2), (86, 8), (83, 4), (79, 4),
    (84, 3), (83, 3), (84, 2), (88, 4), (84, 4), (86, 3), (84, 3), (86, 2), (90, 4), (86, 4),
    (87, 2), (83, 2), (78, 2), (83, 2), (87, 2), (90, 2), (87, 2), (90, 2), (87, 4), (90, 4), (95, 8),
];

/// The second voice under a note: the nearest note of the bar's chord at least a third below it.
fn under(note: u8, chord: [u8; 4]) -> u8 {
    (40..=note - 3).rev().find(|n| chord[1..].iter().any(|c| c % 12 == n % 12)).unwrap_or(note)
}

fn hz(note: f32) -> f32 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

/// A pulse wave whose steps are rounded a little (PolyBLEP), so that high notes do not hiss.
fn pulse(phase: f32, step: f32, width: f32) -> f32 {
    let blep = |t: f32| {
        if t < step {
            let t = t / step;
            t + t - t * t - 1.0
        } else if t > 1.0 - step {
            let t = (t - 1.0) / step;
            t * t + t + t + 1.0
        } else {
            0.0
        }
    };
    (if phase < width { 1.0 } else { -1.0 }) + blep(phase) - blep((phase - width).rem_euclid(1.0))
}

struct Mix(Vec<[f32; 2]>);

impl Mix {
    /// Adds a voice from the frame `at`; what goes over the end begins the loop again.
    fn add(&mut self, at: usize, frames: usize, pan: f32, mut voice: impl FnMut(usize) -> f32) {
        for i in 0..frames {
            let v = voice(i);
            let to = &mut self.0[(at + i) % FRAMES];
            to[0] += v * (1.0 - pan);
            to[1] += v * pan;
        }
    }

    /// A line of pulse notes from a bar on, its loudness falling in the chip's fifteen steps.
    fn line(&mut self, bar: usize, notes: &[(u8, usize)], under_it: bool, late: usize, [loud, pan, width]: [f32; 3]) {
        let mut at = bar * 16;
        for &(note, long) in notes {
            let note = if under_it { under(note, CHORDS[at / 16]) } else { note };
            let frames = long * STEP;
            let mut p = 0.0_f32;
            self.add(at * STEP + late, frames, pan, |i| {
                let t = i as f32 / RATE as f32;
                let sway = (t * 38.0).sin() * 0.22 * ((t - 0.16) * 6.0).clamp(0.0, 1.0);
                let step = hz(f32::from(note) + sway) / RATE as f32;
                p = (p + step).fract();
                // A hard beginning, then thinner; and a short gap before the next.
                let width = if t < 0.03 { 0.5 } else { width };
                let fall = ((1.0 - 0.45 * (t * 3.0).min(1.0)) * 15.0).round() / 15.0;
                pulse(p, step, width) * loud * fall * ((frames - i) as f32 / 260.0).min(1.0) * (i as f32 / 30.0).min(1.0)
            });
            at += long;
        }
    }
}

/// The loop, two channels in turns.
pub fn make() -> Vec<i16> {
    let mut mix = Mix(vec![[0.0; 2]; FRAMES]);
    let mut seed = 0x1234_5678_u32;
    // The chip's noise: a value held for some frames, the longer the deeper it sounds.
    let mut noise = move |held: &mut f32, i: usize, deep: usize| {
        if i.is_multiple_of(deep) {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *held = if seed & 1 == 0 { 1.0 } else { -1.0 };
        }
        *held
    };
    for bar in 0..BARS {
        let [bass, chord @ ..] = CHORDS[bar];
        let rest = (20..24).contains(&bar);
        // The last bar of each part leads into the next.
        let fill = matches!(bar, 3 | 11 | 19 | 23 | 31);
        for s in 0..16 {
            let at = (bar * 16 + s) * STEP;
            // The bass gallops, with its octave on the second and fourth beat.
            let up = match s {
                0 | 2 | 3 | 6 | 7 | 8 | 10 | 11 => Some(0),
                4 | 12 | 15 => Some(12),
                14 => Some(7),
                _ => None,
            };
            let up = if rest { [Some(0), None, None, None, None, None, Some(0), None, Some(12), None, None, None, None, None, Some(7), None][s] } else { up };
            if let Some(up) = up {
                let note = f32::from(bass + up + if bass < 33 { 12 } else { 0 });
                let long = if rest || s == 0 || s == 4 || s == 8 || s == 12 { STEP * 2 } else { STEP };
                let (step, mut p) = (hz(note) / RATE as f32, 0.0_f32);
                mix.add(at, long, 0.5, |i| {
                    p = (p + step).fract();
                    let stairs = ((4.0 * (p - 0.5).abs() - 1.0) * 7.5).round() / 7.5;
                    stairs * 0.36 * ((long - i) as f32 / 400.0).min(1.0) * (i as f32 / 60.0).min(1.0)
                });
            }
            // The chord as one voice, its notes in turns sixty times a second.
            if bar >= 4 && !rest && matches!(s, 0 | 3 | 6 | 10 | 12) {
                let mut p = 0.0_f32;
                mix.add(at, STEP * 2, if s % 4 == 0 { 0.25 } else { 0.75 }, |i| {
                    let step = hz(f32::from(chord[i / 735 % 3])) / RATE as f32;
                    p = (p + step).fract();
                    pulse(p, step, 0.125) * 0.075 * (1.0 - i as f32 / (STEP * 2) as f32) * (i as f32 / 40.0).min(1.0)
                });
            }
            // How it begins, and the rest: broken chords that run.
            if bar < 4 || rest {
                let note = if bar < 4 { [76, 64, 64, 79, 64, 64, 78, 64, 76, 64, 74, 64, 71, 64, 74, 76][s] + if bar == 2 { 0 } else if bar == 3 { 2 } else { 0 } } else { chord[[0, 1, 2, 1][s % 4]] + [12, 24][s / 8] };
                for (late, loud, pan) in [(0, 0.14, 0.4), (3 * STEP, 0.055, 0.85), (6 * STEP, 0.03, 0.15)] {
                    let (step, mut p) = (hz(f32::from(note)) / RATE as f32, 0.0_f32);
                    mix.add(at + late, STEP, pan, |i| {
                        p = (p + step).fract();
                        pulse(p, step, 0.25) * loud * (1.0 - 0.8 * i as f32 / STEP as f32) * (i as f32 / 30.0).min(1.0)
                    });
                }
            }
            // The drums.
            let kick = if rest { s == 0 } else { matches!(s, 0 | 6 | 8 | 11) };
            if kick && !(fill && s >= 8) {
                let mut p = 0.0_f32;
                mix.add(at, STEP * 2, 0.5, |i| {
                    let t = i as f32 / RATE as f32;
                    p += (50.0 + 260.0 * (-t * 42.0).exp()) / RATE as f32;
                    (p * std::f32::consts::TAU).sin() * 0.62 * (-t * 16.0).exp()
                });
            }
            if s % 8 == 4 && !rest || fill && matches!(s, 8 | 10 | 11 | 13 | 14 | 15) || bar == 23 {
                let loud = if bar == 23 { 0.05 + 0.012 * s as f32 } else { 0.22 };
                let mut held = 0.0;
                let mut p = 0.0_f32;
                mix.add(at, STEP * 2, 0.5, |i| {
                    p += 190.0 / RATE as f32;
                    (noise(&mut held, i, 3) + (p * std::f32::consts::TAU).sin() * 0.8) * loud * (-(i as f32) / 1_900.0).exp()
                });
            }
            if !rest && (s % 2 == 0 || bar >= 12) {
                let loud = if s % 4 == 2 { 0.055 } else { 0.03 };
                let mut held = 0.0;
                mix.add(at, STEP, 0.62, |i| noise(&mut held, i, 1) * loud * (-(i as f32) / if s % 4 == 2 { 1_100.0 } else { 420.0 }).exp());
            }
            // A crash where a part begins.
            if s == 0 && matches!(bar, 0 | 4 | 12 | 20 | 24) {
                let mut held = 0.0;
                mix.add(at, STEP * 14, 0.4, |i| noise(&mut held, i, 2) * 0.10 * (-(i as f32) / 11_000.0).exp());
            }
        }
    }
    // The tune with its echo; its second part and its return in two voices.
    for (bar, notes, second) in [(4, TUNE, false), (12, SECOND, true), (24, TUNE, true)] {
        mix.line(bar, notes, false, 0, [0.20, 0.42, 0.25]);
        if second {
            mix.line(bar, notes, true, 0, [0.125, 0.68, 0.5]);
        } else {
            mix.line(bar, notes, false, 3 * STEP, [0.06, 0.88, 0.25]);
        }
    }
    mix.0.iter().flatten().map(|v| ((v * 1.45).tanh() * 21_000.0) as i16).collect()
}

/// How loud each of `N` bands is around the frame `at`, 0 to 1, from low to high.
pub fn bands<const N: usize>(loop_: &[i16], at: usize) -> [f32; N] {
    const LONG: usize = 1_024;
    std::array::from_fn(|n| {
        let turn = 70.0 * 100.0_f32.powf(n as f32 / N as f32) / RATE as f32 * std::f32::consts::TAU;
        let (k, mut a, mut b) = (2.0 * turn.cos(), 0.0_f32, 0.0_f32);
        for i in 0..LONG {
            let f = (at + i) % FRAMES * 2;
            let window = 0.5 - 0.5 * (i as f32 / LONG as f32 * std::f32::consts::TAU).cos();
            let v = (f32::from(loop_[f]) + f32::from(loop_[f + 1])) / 65_536.0 * window + k * a - b;
            b = a;
            a = v;
        }
        let power = (a * a + b * b - k * a * b).max(0.0).sqrt() / LONG as f32 * 4.0;
        ((power * (1.6 + n as f32 * 0.55)).max(1e-5).log10() / 2.6 + 1.12).clamp(0.0, 1.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_melody_fills_its_eight_bars_and_the_loop_has_no_seam() {
for part in [TUNE, SECOND] {
            assert_eq!(part.iter().map(|l| l.1).sum::<usize>(), 8 * 16);
        }
        // Every long note of the tune fits its bar's chord or the scale.
        for (first, part) in [(4, TUNE), (12, SECOND)] {
            let mut at = first * 16;
            for &(note, long) in part {
                let scale = if CHORDS[at / 16] == B { [11, 1, 3, 4, 6, 8, 10] } else { [4, 6, 7, 9, 11, 0, 2] };
                assert!(scale.contains(&(note % 12)), "{note} in bar {}", at / 16);
                assert!(at % 16 + long <= 16, "a note goes over the end of bar {}", at / 16);
                at += long;
            }
        }
        let tune = make();
        assert_eq!(tune.len(), FRAMES * 2);
        let most = tune.iter().map(|v| v.unsigned_abs()).max().unwrap();
        assert!((6_000..32_000).contains(&most), "{most}");
        // The step over the seam is no bigger than those the music has anyway.
        let step = |a: usize, b: usize| (i32::from(tune[a]) - i32::from(tune[b])).abs();
        let biggest = (2..tune.len()).map(|i| step(i, i - 2)).max().unwrap();
        assert!(step(0, tune.len() - 2) <= biggest);
    }

    #[test]
    fn a_band_answers_to_its_own_pitch() {
        let tone: Vec<i16> = (0..FRAMES).flat_map(|i| [((i as f32 * 1_000.0 / RATE as f32 * std::f32::consts::TAU).sin() * 12_000.0) as i16; 2]).collect();
        let b = bands::<22>(&tone, 0);
        let loudest = (0..22).max_by(|&x, &y| b[x].total_cmp(&b[y])).unwrap();
        // 70 * 100^(n/22) = 1000 at n = 12.7.
        assert!((11..=14).contains(&loudest), "{loudest}: {b:?}");
    }
}
