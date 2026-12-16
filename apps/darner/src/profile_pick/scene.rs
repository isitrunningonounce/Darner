use super::{COLOURS, State, avatar, layout};
use std::time::Instant;

pub(super) fn scale(w: i32, h: i32) -> f32 {
    (h as f32 / 1080.).min(w as f32 / 1500.).max(0.25)
}

fn smooth(x: f32) -> f32 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn mix(base: u32, tint: [f32; 3], alpha: f32) -> u32 {
    let channel = |shift: u32, c: f32| {
        let a = ((base >> shift) & 255) as f32;
        ((a + (c - a) * alpha).clamp(0., 255.) as u32) << shift
    };
    channel(16, tint[0]) | channel(8, tint[1]) | channel(0, tint[2])
}
fn backdrop(w: usize, h: usize) -> Vec<u32> {
    let mut out = vec![0; w * h];
    for (y, row) in out.chunks_exact_mut(w).enumerate() {
        let v = y as f32 / h as f32;
        for (x, p) in row.iter_mut().enumerate() {
            let u = x as f32 / w as f32;
            let haze = |x: f32, y: f32, a: f32, b: f32| {
                (-((u - x) * a).powi(2) - ((v - y) * b).powi(2)).exp()
            };
            let blue = haze(0.45, 0.48, 2.9, 2.5) + 0.6 * haze(0.99, 1., 4., 3.);
            let sky = haze(0.1, 0.18, 3.3, 3.);
            let sun = haze(-0.01, -0.04, 6.4, 6.2);
            let grain = ((x.wrapping_mul(73) ^ y.wrapping_mul(151)) & 3) as f32;
            let r = 3. + blue * 9. + sky * 34. + sun * 180. + grain;
            let g = 7. + blue * 32. + sky * 36. + sun * 133. + grain;
            let b = 16. + blue * 65. + sky * 43. + sun * 86. + grain;
            *p = (r as u32) << 16 | (g as u32) << 8 | b as u32;
        }
    }
    out
}
struct Mote {
    x: f32,
    y: f32,
    r: f32,
    phase: f32,
    speed: f32,
}
fn dust() -> Vec<Mote> {
    let mut seed = 3719u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f32 / u32::MAX as f32
    };
    (0..630)
        .map(|i| {
            let dist = rand().powi(2);
            let (x, y) = if i < 500 {
                (rand() * 0.48 * dist, rand() * 0.54 * dist)
            } else {
                (1. - rand() * 0.56, 1. - rand() * 0.32)
            };
            Mote {
                x,
                y,
                r: 0.8 + rand().powi(7) * 12.,
                phase: rand() * 6.28,
                speed: 0.16 + rand() * 0.43,
            }
        })
        .collect()
}
struct Portrait {
    id: String,
    image: Option<Vec<u8>>,
    focus: f32,
}
pub(super) struct Scene {
    pub launch: Option<f32>,
    start: Instant,
    last: f32,
    size: (usize, usize),
    sky: Vec<u32>,
    dust: Vec<Mote>,
    faces: Vec<Portrait>,
    pub places: Vec<(i32, i32, i32)>,
}
impl Default for Scene {
    fn default() -> Self {
        Self {
            launch: None,
            start: Instant::now(),
            last: 0.,
            size: (0, 0),
            sky: vec![],
            dust: dust(),
            faces: vec![],
            places: vec![],
        }
    }
}
impl Scene {
    pub fn time(&self) -> f32 {
        self.start.elapsed().as_secs_f32()
    }
    pub fn clear_images(&mut self) {
        self.faces.clear();
    }
    pub fn photo(&self, i: usize) -> bool {
        self.faces[i].image.is_some()
    }
    pub fn focus(&self, i: usize) -> f32 {
        self.faces[i].focus
    }
    pub fn draw(&mut self, pixels: &mut [u32], w: usize, h: usize, s: &State, time: f32) -> f32 {
        if self.size != (w, h) {
            self.sky = backdrop(w, h);
            self.size = (w, h);
        }
        let k = scale(w as i32, h as i32);
        if !self
            .faces
            .iter()
            .map(|p| &p.id)
            .eq(s.profiles.iter().map(|p| &p.id))
        {
            self.faces = s
                .profiles
                .iter()
                .enumerate()
                .map(|(i, p)| Portrait {
                    id: p.id.clone(),
                    image: avatar::portrait(&s.data, &p.id),
                    focus: if i == s.selected { 1. } else { 0. },
                })
                .collect();
        }
        let follow = 1. - (-16. * (time - self.last).max(0.)).exp();
        self.last = time;
        let intro = smooth(time / 0.54);
        self.places = layout(w as i32, h as i32, k, self.faces.len(), s.selected);
        let progress = self
            .launch
            .map_or(0., |start| smooth((time - start) / 0.48));
        let mut shapes = Vec::with_capacity(self.faces.len());
        for (i, face) in self.faces.iter_mut().enumerate() {
            let target = if i == s.selected { 1. } else { 0. };
            face.focus += (target - face.focus) * follow;
            let (x, y, outer) = self.places[i];
            let reveal = smooth((time - 0.04 * i as f32) / 0.42);
            let radius = (outer as f32 / (if i == s.selected { 1.4 } else { 1. })
                * (1. + 0.4 * face.focus)
                * (0.85 + 0.15 * reveal))
                .round()
                .max(1.) as i32;
            let center = y + ((1. - reveal) * 32. * k) as i32;
            let (x, center, radius) = if i == s.selected {
                let lerp = |from: i32, to: f32| {
                    (from as f32 + (to - from as f32) * progress).round() as i32
                };
                (
                    lerp(x, w as f32 * 0.5),
                    lerp(center, h as f32 * 0.43),
                    lerp(radius, 105. * k),
                )
            } else {
                (
                    x,
                    center + (progress * 60. * k) as i32,
                    (radius as f32 * (1. - progress * 2.).max(0.)) as i32,
                )
            };
            self.places[i] = (x, center, radius);
            if radius == 0 {
                continue;
            }
            let rgb = COLOURS[s.profiles[i].colour as usize % COLOURS.len()];
            shapes.push((i, x, center, radius, rgb, face.focus));
        }
        let discs: Vec<Disc<'_>> = shapes
            .into_iter()
            .map(|(i, x, center, radius, rgb, a)| Disc { x, center, radius, rgb, a, image: self.faces[i].image.as_deref() })
            .collect();
        let pulse = 0.85 + 0.15 * (time * 2.).sin();
        // The picture is painted in bands of rows on several threads: on one, a 4K frame took
        // 35 ms (1440p 16 ms) on an idle PC, and the screen and its sound stuttered while the
        // game loaded beside it.
        let sky = &self.sky;
        let dust = &self.dust;
        let bands = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
        let rows_each = h.div_ceil(bands).max(1);
        std::thread::scope(|scope| {
            for (band, rows) in pixels.chunks_mut(rows_each * w).enumerate() {
                let discs = &discs;
                scope.spawn(move || {
                    let y0 = band * rows_each;
                    paint_band(rows, y0, w, h, sky, dust, discs, k, time, progress, pulse);
                });
            }
        });
        intro
    }
}

/// A profile's disc as this frame draws it (`Scene::draw`).
struct Disc<'a> {
    x: i32,
    center: i32,
    radius: i32,
    rgb: (u8, u8, u8),
    a: f32,
    image: Option<&'a [u8]>,
}

/// Paints rows `y0..y0 + rows.len() / w` of the frame: the backdrop, the dust and the discs.
#[allow(clippy::too_many_arguments)]
fn paint_band(
    rows: &mut [u32],
    y0: usize,
    w: usize,
    h: usize,
    sky: &[u32],
    dust: &[Mote],
    discs: &[Disc<'_>],
    k: f32,
    time: f32,
    progress: f32,
    pulse: f32,
) {
    let y1 = y0 + rows.len() / w;
    rows.copy_from_slice(&sky[y0 * w..y1 * w]);
    for m in dust {
        let phase = time * m.speed + m.phase;
        let x = m.x * w as f32 + k * (phase.sin() * 17. + 4.);
        let y = m.y * h as f32 + k * ((phase * 0.72).cos() * 22. + 3.);
        let r = m.r * k;
        let strength = (0.58 + 0.35 * (phase * 1.8).sin()) * (1. - m.r * 0.052);
        let shade = if m.x > 0.48 { [149., 181., 242.] } else { [255., 199., 128.] };
        let top = ((y - r - 1.).max(0.) as usize).max(y0);
        let bottom = ((y + r + 1.) as usize).min(h).min(y1);
        for yy in top..bottom {
            for xx in ((x - r - 1.).max(0.) as usize)..((x + r + 1.) as usize).min(w) {
                let d = ((xx as f32 - x).powi(2) + (yy as f32 - y).powi(2)) / (r * r);
                let p = &mut rows[(yy - y0) * w + xx];
                *p = mix(*p, shade, strength * (1. - smooth(d)));
            }
        }
    }
    for disc in discs {
        let Disc { x, center, radius, rgb, a, image } = *disc;
        let rr = radius as f32;
        let reach = radius + (k * 75.) as i32;
        {
            for yy in (center - reach).max(y0 as i32)..(center + reach).min(h as i32).min(y1 as i32) {
                let dy = (yy - center) as f32;
                for xx in (x - reach).max(0)..(x + reach).min(w as i32) {
                    let dx = (xx - x) as f32;
                    let d = (dx * dx + dy * dy).sqrt();
                    let p = &mut rows[(yy as usize - y0) * w + xx as usize];
                    if d < rr + 0.5 {
                        let light = (0.83 - 0.28 * dy / rr) * (0.76 + a * 0.24);
                        let mut c = [
                            rgb.0 as f32 * light,
                            rgb.1 as f32 * light,
                            rgb.2 as f32 * light,
                        ];
                        if let Some(img) = image {
                            let coord = |z: f32| {
                                (((z / rr + 1.) * 0.5 * avatar::SIDE as f32) as usize)
                                    .min(avatar::SIDE - 1)
                            };
                            let idx = (coord(dy) * avatar::SIDE + coord(dx)) * 4;
                            for j in 0..3 {
                                c[j] += (img[idx + 2 - j] as f32 * (0.8 + 0.2 * a) - c[j])
                                    * img[idx + 3] as f32
                                    / 255.;
                            }
                        }
                        *p = mix(*p, c, (rr + 0.5 - d).min(1.));
                    } else if a > 0.002 {
                        let t = (d - rr) / k;
                        if progress > 0. && (t - 19.).abs() < 3. {
                            let arc = (dy.atan2(dx) - time * 3.8).rem_euclid(std::f32::consts::TAU);
                            *p = mix(
                                *p,
                                [255., 212., 142.],
                                progress
                                    * (2.6 - (t - 19.).abs()).clamp(0., 1.)
                                    * (arc / 6.2831855).powi(4),
                            );
                        }
                        let glow = (1. - t / 74.).max(0.).powi(3) * a * pulse;
                        *p = mix(*p, [52., 120., 225.], 0.34 * glow);
                        let ring = (1.9 - (t - 7.).abs()).clamp(0., 1.);
                        let hair = (1.2 - (t - 2.5).abs()).clamp(0., 1.) * 0.52;
                        *p = mix(*p, [250., 253., 255.], a * (ring + hair));
                    }
                }
            }
        }
    }
}
