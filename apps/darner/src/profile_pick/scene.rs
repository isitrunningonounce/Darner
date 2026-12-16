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
// Cached translucent panes slide together as one rigid layer.
fn metro(w: usize, h: usize) -> Vec<u32> {
    let margin = w / 16;
    let stride = w + 2 * margin;
    let mut out = vec![0; stride * h];
    for (y, row) in out.chunks_exact_mut(stride).enumerate() {
        let v = y as f32 / h as f32;
        for (x, p) in row.iter_mut().enumerate() {
            let u = (x as f32 - margin as f32) / w as f32;
            let mut green = 0.;
            for (cx, cy, hw, hh, power) in [
                (0.79, 0.03, 0.14, 0.25, 0.84),
                (0.94, 0.40, 0.13, 0.17, 0.62),
                (0.71, 0.38, 0.21, 0.28, 0.26),
                (0.59, 0.19, 0.11, 0.058, 0.38),
                (0.89, 0.76, 0.19, 0.12, 0.44),
                (0.62, 0.81, 0.10, 0.13, 0.23),
                (0.03, 0.70, 0.11, 0.15, 0.65),
                (0.17, 0.76, 0.11, 0.057, 0.39),
            ] {
                let dx = (u - cx + 0.19 * (v - cy)) / hw;
                let dy = (v - cy - 0.34 * (u - cx)) / hh;
                let d = dx.abs().max(dy.abs());
                if d < 1. {
                    green +=
                        power * (0.50 - 0.29 * dx + 0.21 * dy + 0.32 * smooth((d - 0.987) * 80.));
                }
            }
            green *= 1. - 0.83 * smooth((v - 0.73) * 5.);
            let grain = ((x * 31 ^ y * 113) & 3) as f32;
            *p = ((10. + grain + green * 13.) as u32) << 16
                | ((14. + grain + green * 107.) as u32) << 8
                | (14. + grain + green * 16.) as u32;
        }
    }
    out
}

pub(super) fn metro_row(w: i32, h: i32, n: usize) -> (i32, i32, i32) {
    let k = scale(w, h);
    let left = w / 22;
    let slots = n as f32
        + if n < darner_hle::profiles::MOST {
            0.68
        } else {
            0.
        };
    let gap = (365. * k).min((w - 2 * left) as f32 / slots) as i32;
    (left, gap, left + n as i32 * gap + gap / 3)
}

#[test]
fn metro_tiles_fit() {
    for (w, h) in [(1280, 720), (3440, 1440), (1024, 768)] {
        for n in 1..=8 {
            let (left, gap, add) = metro_row(w, h, n);
            assert!(left + gap * n as i32 <= w - left);
            if n < 8 {
                assert!(add + gap * 3 / 10 <= w - left);
            }
        }
    }
}

fn backdrop(w: usize, h: usize, xbox: bool) -> Vec<u32> {
    if xbox {
        return metro(w, h);
    }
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
    size: (usize, usize, bool),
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
            size: (0, 0, false),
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
        let xbox = !s.playstation;
        if self.size != (w, h, xbox) {
            self.sky = backdrop(w, h, xbox);
            self.size = (w, h, xbox);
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
        if xbox {
            let n = self.faces.len() as i32;
            let (left, spacing, _) = metro_row(w as i32, h as i32, n as usize);
            for (i, place) in self.places.iter_mut().enumerate() {
                let selected = i == s.selected;
                *place = (
                    left + spacing / 2 + i as i32 * spacing,
                    h as i32 * 49 / 100,
                    (spacing as f32 * 0.375 * if selected { 1.4 } else { 1. }) as i32,
                );
            }
        }
        let progress = self
            .launch
            .map_or(0., |start| smooth((time - start) / 0.48));
        let mut shapes = Vec::with_capacity(self.faces.len());
        for (i, face) in self.faces.iter_mut().enumerate() {
            let target = if i == s.selected && !s.add { 1. } else { 0. };
            face.focus += (target - face.focus) * follow;
            let (x, y, outer) = self.places[i];
            let reveal = smooth((time - 0.04 * i as f32) / 0.42);
            let radius = (outer as f32 / (if i == s.selected { 1.4 } else { 1. })
                * (1. + (if xbox { 0.09 } else { 0.4 }) * face.focus)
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
            .map(|(i, x, center, radius, rgb, a)| Disc {
                x,
                center,
                radius,
                rgb,
                a,
                image: self.faces[i].image.as_deref(),
            })
            .collect();
        let pulse = 0.85 + 0.15 * (time * 2.).sin();
        // The picture is painted in bands of rows on several threads: on one, a 4K frame took
        // 35 ms (1440p 16 ms) on an idle PC, and the screen and its sound stuttered while the
        // game loaded beside it.
        let sky = &self.sky;
        let dust: &[Mote] = if xbox { &[] } else { &self.dust };
        let bands = std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .clamp(1, 8);
        let rows_each = h.div_ceil(bands).max(1);
        std::thread::scope(|scope| {
            for (band, rows) in pixels.chunks_mut(rows_each * w).enumerate() {
                let discs = &discs;
                scope.spawn(move || {
                    let y0 = band * rows_each;
                    paint_band(
                        rows, y0, w, h, sky, dust, discs, k, time, progress, pulse, xbox,
                    );
                });
            }
        });
        if xbox && self.launch.is_none() && s.typing.is_none() && !s.deleting {
            let px = |v: f32| (v * k).round() as i32;
            let mut shape = |cx: i32, cy: i32, rx: i32, ry: i32, c: u32, round: bool| {
                for y in (cy - ry).max(0)..(cy + ry).min(h as i32) {
                    for x in (cx - rx).max(0)..(cx + rx).min(w as i32) {
                        if !round || (x - cx).pow(2) + (y - cy).pow(2) <= rx * rx {
                            pixels[y as usize * w + x as usize] = c;
                        }
                    }
                }
            };
            let (left, gap, add) = metro_row(w as i32, h as i32, s.profiles.len());
            if s.profiles.len() < darner_hle::profiles::MOST {
                let y = h as i32 * 54 / 100;
                let r = (gap / 7).min(px(42.));
                if s.add {
                    shape(add, y, gap * 3 / 10, px(98.), 0xffffff, false);
                    shape(add, y, gap * 3 / 10 - px(4.), px(94.), 0x107c10, false);
                }
                shape(add, y - px(20.), r, r, 0xffffff, true);
                shape(
                    add,
                    y - px(20.),
                    r - px(3.),
                    r - px(3.),
                    if s.add { 0x107c10 } else { 0x0d1710 },
                    true,
                );
                shape(add, y - px(20.), r / 2, px(2.), 0xffffff, false);
                shape(add, y - px(20.), px(2.), r / 2, 0xffffff, false);
            }
            for (i, c) in [0x107c10, 0xd13438, 0x0078d4, 0xffc928]
                .into_iter()
                .enumerate()
            {
                if s.add && i >= 2 {
                    break;
                }
                shape(
                    left + px(18. + i as f32 * 270.),
                    h as i32 * 93 / 100,
                    px(18.),
                    px(18.),
                    c,
                    true,
                );
            }
        }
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
    xbox: bool,
) {
    let y1 = y0 + rows.len() / w;
    if xbox {
        let margin = w / 16;
        let stride = w + 2 * margin;
        for (y, row) in (y0..y1).zip(rows.chunks_exact_mut(w)) {
            let shift = 0.8 * (time * 0.32).sin();
            let start = y * stride + ((1. + shift) * margin as f32).round() as usize;
            row.copy_from_slice(&sky[start..start + w]);
        }
    } else {
        rows.copy_from_slice(&sky[y0 * w..y1 * w]);
    }
    for m in dust {
        let phase = time * m.speed + m.phase;
        let x = m.x * w as f32 + k * (phase.sin() * 17. + 4.);
        let y = m.y * h as f32 + k * ((phase * 0.72).cos() * 22. + 3.);
        let r = m.r * k;
        let strength = (0.58 + 0.35 * (phase * 1.8).sin()) * (1. - m.r * 0.052);
        let shade = if m.x > 0.48 {
            [149., 181., 242.]
        } else {
            [255., 199., 128.]
        };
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
    if xbox {
        let (left, gap, _) = metro_row(w as i32, h as i32, discs.len().max(1));
        let logo_r = (30. * k).max(1.) as i32;
        for yy in (y0 as i32).max(h as i32 / 13 - logo_r)..(y1 as i32).min(h as i32 / 13 + logo_r) {
            let fy = (yy - h as i32 / 13) as f32 / logo_r as f32;
            for xx in left..(left + 2 * logo_r).min(w as i32) {
                let fx = ((xx - left - logo_r) as f32 / logo_r as f32).abs();
                let slit = (fx - (fy + 0.21).abs() * (0.86 - 0.18 * fy)).abs();
                if fx * fx + fy * fy < 1. && slit > 0.18 * (1. - fy.abs().powi(2)) {
                    rows[(yy as usize - y0) * w + xx as usize] = 0xffffff;
                }
            }
        }
        for disc in discs {
            let opacity = disc.a * (1. - progress * 2.).max(0.);
            if opacity < 0.005 {
                continue;
            }
            let half = (gap as f32 * (0.44 + 0.035 * opacity)) as i32;
            let height = (gap as f32 * 0.68) as i32;
            let mid = disc.center + gap / 6;
            let border = (4. * k).round().max(1.) as i32;
            for yy in (mid - height).max(y0 as i32)..(mid + height).min(y1 as i32) {
                let dy = yy - mid;
                let fill = [9., 119. - dy as f32 / height as f32 * 24., 20.];
                for xx in (disc.x - half).max(0)..(disc.x + half).min(w as i32) {
                    let rim = half - (xx - disc.x).abs() <= border || height - dy.abs() <= border;
                    let p = &mut rows[(yy as usize - y0) * w + xx as usize];
                    *p = mix(*p, if rim { [255.; 3] } else { fill }, opacity);
                }
            }
        }
    }
    for disc in discs {
        let Disc {
            x,
            center,
            radius,
            rgb,
            a,
            image,
        } = *disc;
        let rr = radius as f32;
        let reach = radius + (k * 75.) as i32;
        {
            for yy in (center - reach).max(y0 as i32)..(center + reach).min(h as i32).min(y1 as i32)
            {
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
                    } else if a > 0.002 && (!xbox || progress > 0.) {
                        let t = (d - rr) / k;
                        if progress > 0. && (t - 19.).abs() < 3. {
                            let arc = (dy.atan2(dx) - time * 3.8).rem_euclid(std::f32::consts::TAU);
                            *p = mix(
                                *p,
                                if xbox {
                                    [160., 255., 83.]
                                } else {
                                    [255., 212., 142.]
                                },
                                progress
                                    * (2.6 - (t - 19.).abs()).clamp(0., 1.)
                                    * (arc / 6.2831855).powi(4),
                            );
                        }
                        let glow = (1. - t / 74.).max(0.).powi(3) * a * pulse;
                        *p = mix(
                            *p,
                            if xbox {
                                [35., 240., 65.]
                            } else {
                                [52., 120., 225.]
                            },
                            0.34 * glow,
                        );
                        let ring = (if xbox { 3.2 } else { 1.9 } - (t - 7.).abs()).clamp(0., 1.);
                        let hair = (1.2 - (t - 2.5).abs()).clamp(0., 1.) * 0.52;
                        *p = mix(
                            *p,
                            if xbox {
                                [126., 255., 77.]
                            } else {
                                [250., 253., 255.]
                            },
                            a * (ring + hair),
                        );
                    }
                }
            }
        }
    }
}
