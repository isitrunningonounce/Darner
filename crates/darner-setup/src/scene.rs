//! What the window shows: a still ground made once, and over it whatever moves.
use crate::canvas::*;
use crate::{Item, State, say};

pub const W: usize = 1600;
pub const H: usize = 1000;
const PINK: Colour = [255, 46, 170];
const CYAN: Colour = [40, 235, 240];
const GOLD: Colour = [255, 206, 70];
const GREEN: Colour = [70, 255, 170];
const VIOLET: Colour = [140, 70, 255];
const ORANGE: Colour = [255, 130, 40];
const WHITE: Colour = [240, 236, 255];
const GREY: Colour = [170, 180, 215];
const RED: Colour = [255, 80, 80];
/// The picture, the list beside it and the meters below that.
const ART: [i32; 4] = [36, 168, 1024, 576];
const LIST: [i32; 4] = [1090, 165, 473, 392];
const METER: [i32; 4] = [1090, 580, 473, 167];
const NEWS: [i32; 4] = [36, 770, 1527, 72];
const BAR: [i32; 4] = [330, 858, 1233, 34];
const ROW: i32 = 36;
pub const BANDS: usize = 22;

const NFO: &str = include_str!("darner.nfo");
/// Whose pull requests are in Darner: how many, and the name, as of 2026-12-30.
const CREDITS: &str = include_str!("credits.txt");
/// What stands on the picture, as such a window always had it. ("Cracked by" is the joke: nothing is cracked here. The rest is true.)
const INFO: [(&str, &str); 6] = [
    ("PRODUCT", "DARNER"),
    ("PLATFORM", "WiNDOWS / NATiVE"),
    ("TYPE", "COMPAT LAYER"),
    ("CRACKED BY", "TRUSTNO1 TEAM"),
    ("SUPPLiER", "NViDiA, AMD, iNTEL, MiCROSOFT"),
    ("PROTECTiON", "NONE. THE SOURCE iS OPEN"),
];
const SCROLL: &str = "+++ DARNER +++ the sunset coast on your own PC +++ everything here comes straight from whoever makes it +++ greetz fly out to everybody who ever sent a pull request +++ turn it up +++ ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Go,
    Music,
    Nfo,
    About,
    Exit,
    Row(usize),
    /// The head, by which the window is moved.
    Head,
    Art,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Art,
    Nfo,
    About,
}

/// What of the window is not in the list's items.
pub struct Now<'a> {
    /// Seconds since the window came, and since the page did.
    pub time: f32,
    pub page_time: f32,
    pub page: Page,
    pub nfo_at: i32,
    pub over: Option<Hit>,
    pub down: bool,
    pub music: Option<bool>,
    pub bands: [f32; BANDS],
    pub items: &'a [Item],
    pub news: [String; 2],
    pub label: String,
    /// How far everything is, 0 to 1; and the words on the first button.
    pub far: f32,
    pub go: String,
    pub busy: bool,
}

struct Fonts {
    big: Font,
    row: Font,
    mid: Font,
    small: Font,
    nfo: Font,
    name: Font,
}

pub struct Scene {
    pub canvas: Canvas,
    ground: Vec<u32>,
    logo: Vec<[u8; 2]>,
    logo_w: usize,
    logo_h: usize,
    film: Option<Film>,
    art: Canvas,
    shown: usize,
    nfo: Canvas,
    credits: Canvas,
    stars: Vec<(f32, usize, usize)>,
    fonts: Fonts,
    scroll: i32,
}

fn buttons() -> [(Hit, [i32; 4]); 5] {
    let w = (1527 - 4 * 16) / 5;
    let at = |k: i32| [36 + k * (w + 16), 906, w, 38];
    [(Hit::Go, at(0)), (Hit::Music, at(1)), (Hit::Nfo, at(2)), (Hit::About, at(3)), (Hit::Exit, at(4))]
}

fn inside([x, y, w, h]: [i32; 4], px: i32, py: i32) -> bool {
    (x..x + w).contains(&px) && (y..y + h).contains(&py)
}

/// What lies at a place of the picture, with `rows` in the list.
pub fn hit(x: i32, y: i32, rows: usize) -> Option<Hit> {
    if let Some((what, _)) = buttons().into_iter().find(|(_, at)| inside(*at, x, y)) {
        return Some(what);
    }
    if inside([LIST[0], LIST[1] + 24, LIST[2], ROW * rows as i32], x, y) {
        return Some(Hit::Row(((y - LIST[1] - 24) / ROW) as usize));
    }
    if y < 143 {
        return Some(Hit::Head);
    }
    inside(ART, x, y).then_some(Hit::Art)
}

/// How long the moving picture takes to come round, in seconds.
const ROUND: f32 = 4.2;

/// Which of its `all` pictures is shown at that moment.
fn film_at(time: f32, all: usize) -> usize {
    (time / ROUND * all as f32) as usize % all.max(1)
}

/// Whether the moving picture is shown: before and after the downloads. While they run, the sunset is.
fn filmed(busy: bool) -> bool {
    !busy
}

/// The three-fold mean over 2r+1 pixels in both directions, which is as good as a bell curve.
fn blur(px: &mut Vec<[f32; 3]>, w: usize, h: usize, r: usize) {
    let mut other = vec![[0.0; 3]; px.len()];
    for _ in 0..3 {
        for (n, step, lines, long) in [(1, 1, h, w), (w, w, w, h)] {
            let next = if n == 1 { w } else { 1 };
            for line in 0..lines {
                let from = line * next;
                let mut sum = [0.0_f32; 3];
                for i in 0..long + r {
                    for c in 0..3 {
                        if i < long {
                            sum[c] += px[from + i * step][c];
                        }
                        if i > 2 * r {
                            sum[c] -= px[from + (i - 2 * r - 1) * step][c];
                        }
                        if i >= r {
                            other[from + (i - r) * step][c] = sum[c] / (2 * r + 1) as f32;
                        }
                    }
                }
            }
            std::mem::swap(px, &mut other);
        }
    }
}

/// The name in heavy slanted letters: for each pixel how much of the letter and of the dark edge around it is there.
fn logo(text: &str) -> Option<(Vec<[u8; 2]>, usize, usize)> {
    let font = Font::new(HEAVY, 124, 400, true);
    let mut c = Canvas::new(560, 170)?;
    c.text(&font, 280, 12, 1, [255; 3], text);
    let (w, h) = (c.w, c.h);
    let letter: Vec<u8> = c.px().iter().map(|p| (p & 255) as u8).collect();
    let mut out = vec![[0; 2]; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut edge = 0;
            for dy in -7_i32..=7 {
                for dx in -7_i32..=7 {
                    let (px, py) = (x as i32 + dx, y as i32 + dy);
                    if dx * dx + dy * dy <= 52 && (0..w as i32).contains(&px) && (0..h as i32).contains(&py) {
                        edge = edge.max(letter[py as usize * w + px as usize]);
                    }
                }
            }
            out[y * w + x] = [letter[y * w + x], edge];
        }
    }
    Some((out, w, h))
}

/// A page of text on black, as high as it has to be.
fn nfo_page(font: &Font) -> Option<Canvas> {
    let lines: Vec<&str> = NFO.lines().collect();
    let mut c = Canvas::new(ART[2] as usize, lines.len() * 18 + 40)?;
    let x = (ART[2] - c.wide(font, &"M".repeat(78))) / 2;
    for (n, line) in lines.iter().enumerate() {
        let y = 20 + n as i32 * 18;
        let colour = if n < 26 { blend(PINK, GOLD, n as f32 / 26.0) } else { GREEN };
        c.text(font, x, y, 0, colour, line);
    }
    Some(c)
}

fn credits_page(f: &Fonts) -> Option<Canvas> {
    let names: Vec<(&str, &str)> = CREDITS.lines().filter_map(|l| l.split_once(' ')).collect();
    let (many, few): (Vec<_>, Vec<_>) = names.into_iter().partition(|(n, _)| n.parse().is_ok_and(|n: u32| n >= 10));
    let (some, one): (Vec<_>, Vec<_>) = few.into_iter().partition(|(n, _)| *n != "1");
    let high = 620 + many.len() * 58 + some.len().div_ceil(2) * 40 + one.len().div_ceil(3) * 34 + 520;
    let mut c = Canvas::new(ART[2] as usize, high)?;
    let mid = ART[2] / 2;
    let mut y = 30;
    let title = |c: &mut Canvas, y: &mut i32, t: &str| {
        c.text(&f.mid, mid, *y, 1, ORANGE, t);
        *y += 42;
    };
    title(&mut c, &mut y, "D A R N E R");
    y += 30;
    title(&mut c, &mut y, "created and directed by");
    c.text(&f.big, mid, y, 1, GOLD, "TrustNo1");
    y += 120;
    title(&mut c, &mut y, "starring");
    for (n, name) in many {
        c.text(&f.name, mid, y, 1, WHITE, name);
        c.text(&f.small, mid, y + 34, 1, CYAN, &format!("{n} pull requests"));
        y += 58;
    }
    y += 50;
    title(&mut c, &mut y, "with");
    for two in some.chunks(2) {
        for (k, (n, name)) in two.iter().enumerate() {
            let x = mid + if two.len() == 1 { 0 } else { [-210, 210][k] };
            c.text(&f.row, x, y, 1, WHITE, &format!("{name}  x{n}"));
        }
        y += 40;
    }
    y += 50;
    title(&mut c, &mut y, "and introducing");
    for three in one.chunks(3) {
        for (k, (_, name)) in three.iter().enumerate() {
            c.text(&f.row, mid + (2 * k as i32 + 1 - three.len() as i32) * 165, y, 1, GREY, name);
        }
        y += 34;
    }
    y += 70;
    title(&mut c, &mut y, "and everybody who tested, reported and translated");
    y += 60;
    c.text(&f.name, mid, y, 1, PINK, "no shaders were harmed in the making of this layer");
    Some(c)
}

impl Scene {
    pub fn new(film: &'static [u8]) -> Option<Scene> {
        let fonts = Fonts {
            big: Font::new(HEAVY, 64, 400, false),
            row: Font::new(MONO, 21, 700, false),
            mid: Font::new(MONO, 22, 700, false),
            small: Font::new(MONO, 16, 400, false),
            nfo: Font::new(MONO, 18, 400, false),
            name: Font::new(MONO, 28, 700, false),
        };
        let mut canvas = Canvas::new(W, H)?;
        // What glows, on black; blurred it is the light around the same thing drawn sharp.
        let glows = |c: &mut Canvas| {
            for ([x, y, w, h], wide, colour) in [
                ([14, 14, 1572, 972], 3, PINK),
                ([ART[0] - 3, ART[1] - 3, ART[2] + 6, ART[3] + 6], 3, CYAN),
                (LIST, 2, PINK),
                (METER, 2, VIOLET),
                (NEWS, 2, GREEN),
                (BAR, 2, CYAN),
            ] {
                c.frame(x, y, w, h, wide, colour);
            }
        };
        canvas.px().fill(0);
        glows(&mut canvas);
        let mut light: Vec<[f32; 3]> = canvas.px().iter().map(|p| unpack(*p)).collect();
        blur(&mut light, W, H, 7);
        for (n, p) in canvas.px().iter_mut().enumerate() {
            let y = (n / W) as f32 / H as f32;
            let under = [10.0 + 38.0 * y * y, 3.0 + 4.0 * y, 26.0 + 34.0 * y * y];
            *p = pack(std::array::from_fn(|c| (under[c] + light[n][c] * 2.6).min(255.0) as u8));
        }
        glows(&mut canvas);
        canvas.frame(21, 21, 1558, 958, 1, CYAN);
        canvas.fill(24, 143, 1552, 2, CYAN);
        let title = format!("[ {} ]", say("setup.list"));
        canvas.fill(LIST[0] + 18, LIST[1] - 10, canvas.wide(&fonts.row, &title) + 16, 24, [12, 4, 28]);
        canvas.text(&fonts.row, LIST[0] + 26, LIST[1] - 11, 0, CYAN, &title);
        canvas.text(&fonts.small, METER[0] + 22, METER[1] + 10, 0, GREEN, "NOW PLAYiNG: SUNSET COAST, made in code");
        let ground = canvas.px().to_vec();
        let (logo, logo_w, logo_h) = logo("DARNER")?;
        let mut seed = 77_u32;
        let mut any = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize
        };
        let stars = (0..170).map(|_| ((any() % W) as f32, any() % H, [1, 1, 2, 3][any() % 4])).collect();
        let scroll = canvas.wide(&fonts.row, SCROLL);
        Some(Scene { ground, logo, logo_w, logo_h, film: Film::open(film), art: Canvas::new(ART[2] as usize, ART[3] as usize)?, shown: usize::MAX, nfo: nfo_page(&fonts.nfo)?, credits: credits_page(&fonts)?, stars, scroll, canvas, fonts })
    }

    /// How far the NFO can be moved.
    pub fn nfo_most(&self) -> i32 {
        self.nfo.h as i32 - ART[3]
    }

    pub fn draw(&mut self, now: &Now) {
        let t = now.time;
        self.canvas.px().copy_from_slice(&self.ground);
        self.stars_and_head(t);
        self.page(now);
        let c = &mut self.canvas;
        let f = &self.fonts;
        // The list.
        for (n, item) in now.items.iter().enumerate() {
            let y = LIST[1] + 24 + n as i32 * ROW;
            if now.over == Some(Hit::Row(n)) {
                c.fill(LIST[0] + 6, y, LIST[2] - 12, ROW - 4, [46, 14, 74]);
            }
            // (What comes with another one is as far as that is.)
            let item = &Item { name: item.name.clone(), from: item.from.clone(), with: item.with, ..now.items[item.with.unwrap_or(n)].clone() };
            let (word, colour) = match &item.state {
                State::Ready => (say("setup.ready"), GREEN),
                State::Missing if item.picked && item.with.is_some() => (say("setup.included"), GOLD),
                State::Missing if item.picked => (size(item.bytes), GOLD),
                State::Missing => (say("setup.skip"), GREY),
                State::Waiting => (say("setup.next"), GREY),
                State::Working(far) => (format!("{:.0}%", far * 100.0), CYAN),
                State::Done => (say("setup.done"), GREEN),
                State::Failed(_) => (say("setup.failed"), RED),
                State::ByHand => (say("setup.by_hand"), ORANGE),
            };
            let on = match item.state {
                State::Missing => item.picked,
                State::ByHand | State::Failed(_) => false,
                _ => true,
            };
            c.frame(LIST[0] + 20, y + 1, 18, 18, 2, if matches!(item.state, State::Missing) { GOLD } else { VIOLET });
            if on {
                c.fill(LIST[0] + 25, y + 6, 8, 8, colour);
            }
            c.text(&f.row, LIST[0] + 50, y - 3, 0, WHITE, &item.name);
            c.text(&f.row, LIST[0] + LIST[2] - 18, y - 3, 2, colour, &word);
            c.text(&f.small, LIST[0] + 50, y + 18, 0, GREY, &item.from);
        }
        // The meters: what the music is made of just now.
        let wide = (METER[2] - 44) / BANDS as i32;
        for (k, v) in now.bands.iter().enumerate() {
            for j in 0..((v * 13.0) as i32).max(1) {
                c.fill(METER[0] + 24 + k as i32 * wide, METER[1] + METER[3] - 18 - j * 9, wide - 4, 6, blend(CYAN, PINK, j as f32 / 12.0));
            }
        }
        c.text(&f.mid, W as i32 / 2, NEWS[1] + 11, 1, GREEN, &format!("-=[ {} ]=-", crate::style(&now.news[0])));
        c.text(&f.small, W as i32 / 2, NEWS[1] + 43, 1, GREY, &now.news[1]);
        // The bar.
        c.text(&f.row, 36, BAR[1] + 6, 0, GOLD, &now.label);
        let (cells, room) = (52, BAR[2] - 96);
        for k in 0..cells {
            let x = |k: i32| BAR[0] + 8 + room * k / cells;
            let lit = (now.far * cells as f32) as i32;
            if k < lit || (now.busy && k == lit && t.fract() < 0.6) {
                let shine = if now.busy { (1.0 - ((k as f32 - (t * 40.0) % 80.0) / 5.0).powi(2)).max(0.0) } else { 0.0 };
                c.fill(x(k), BAR[1] + 7, x(k + 1) - x(k) - 4, BAR[3] - 14, blend(blend(PINK, GOLD, k as f32 / cells as f32), WHITE, shine * 0.7));
            }
        }
        c.text(&f.mid, BAR[0] + BAR[2] - 12, BAR[1] + 5, 2, WHITE, &format!("{:.0}%", now.far * 100.0));
        // The buttons.
        for (what, [x, y, w, h]) in buttons() {
            let (over, main) = (now.over == Some(what), what == Hit::Go);
            let pressed = over && now.down;
            let open = what == Hit::Nfo && now.page == Page::Nfo || what == Hit::About && now.page == Page::About;
            let beat = if main && !now.busy { 0.5 + 0.5 * (t * 4.0).sin() } else { 0.0 };
            c.fill(x, y, w, h, blend(if main { [92, 20, 96] } else { [34, 18, 66] }, PINK, if pressed { 0.7 } else if over { 0.4 } else { beat * 0.25 }));
            let (light, dark) = if pressed { ([10, 4, 24], PINK) } else { (if main || over || open { PINK } else { [170, 150, 230] }, [10, 4, 24]) };
            c.fill(x, y, w, 2, light);
            c.fill(x, y, 2, h, light);
            c.fill(x, y + h - 2, w, 2, dark);
            c.fill(x + w - 2, y, 2, h, dark);
            let word = match what {
                Hit::Go => &now.go,
                Hit::Music => match now.music {
                    Some(true) => &say("setup.music_on"),
                    _ => &say("setup.music_off"),
                },
                Hit::Nfo => "NFO",
                Hit::About => &say("setup.credits"),
                _ => &say("setup.skip"),
            };
            c.text(&f.row, x + w / 2, y + 8 + i32::from(pressed) * 2, 1, if main || open { GOLD } else { WHITE }, &format!("[ {word} ]"));
        }
        // The line that runs along the foot.
        c.fill(24, 950, 1552, 26, [16, 4, 34]);
        let (font, long) = (&f.row, self.scroll);
        c.within(24, 950, 1552, 26, |c| {
            let mut x = 24 - (t * 130.0) as i32 % long;
            while x < 1576 {
                c.text(font, x, 952, 0, PINK, SCROLL);
                x += long;
            }
        });
        // An old screen's lines.
        for row in c.px().chunks_exact_mut(W).step_by(3) {
            for p in row {
                *p -= (*p >> 3) & 0x1f_1f1f;
            }
        }
    }

    fn stars_and_head(&mut self, t: f32) {
        let px = self.canvas.px();
        for &(x, y, s) in &self.stars {
            let light = 90 + 50 * s as u8;
            let x = (x - t * 14.0 * s as f32).rem_euclid(W as f32) as usize;
            for x in x..(x + s).min(W) {
                px[y * W + x] = pack([light, light, light.saturating_add(40)]);
            }
        }
        let waves: [(f32, Colour); 6] = std::array::from_fn(|k| (59.0 + 44.0 * (t * 1.5 + k as f32 * std::f32::consts::TAU / 6.0).sin(), [PINK, ORANGE, GOLD, GREEN, CYAN, VIOLET][k]));
        for y in 0..118 {
            let mut sum = [5.0, 2.0, 14.0_f32];
            for (at, colour) in &waves {
                let light = (-((y as f32 - at) / 6.5).powi(2)).exp();
                (0..3).for_each(|c| sum[c] += light * f32::from(colour[c]));
            }
            px[(24 + y) * W + 24..(24 + y) * W + W - 24].fill(pack(sum.map(|v| v.min(255.0) as u8)));
        }
        const RAMP: [(f32, Colour); 6] = [(0.0, [255, 250, 190]), (0.42, [255, 190, 40]), (0.52, [120, 20, 110]), (0.57, [255, 70, 150]), (0.95, [255, 170, 90]), (1.0, [255, 220, 160])];
        let shine = (t * 0.28).fract() * 1_500.0 - 200.0;
        for y in 0..self.logo_h.min(140) {
            let at = ((y as f32 - 24.0) / 112.0).clamp(0.0, 1.0);
            let k = RAMP.windows(2).position(|r| at <= r[1].0).unwrap_or(4);
            let base = blend(RAMP[k].1, RAMP[k + 1].1, (at - RAMP[k].0) / (RAMP[k + 1].0 - RAMP[k].0));
            for x in 0..self.logo_w {
                let [letter, edge] = self.logo[y * self.logo_w + x];
                if edge == 0 {
                    continue;
                }
                let to = &mut px[(y + 2) * W + (W - self.logo_w) / 2 + x];
                let under = unpack(*to).map(|v| v as u8);
                let gloss = (-((x as f32 + y as f32 * 0.6 - shine) / 24.0).powi(2)).exp();
                *to = pack(blend(blend(under, [22, 4, 48], f32::from(edge) / 255.0), blend(base, [255; 3], gloss), f32::from(letter) / 255.0));
            }
        }
    }

    /// What is in the big frame.
    fn page(&mut self, now: &Now) {
        let (x0, y0, wide, high) = (ART[0] as usize, ART[1] as usize, ART[2] as usize, ART[3] as usize);
        match now.page {
            Page::Nfo => {
                let from = now.nfo_at.clamp(0, self.nfo_most().max(0)) as usize;
                let lines = self.nfo.px().to_vec();
                let px = self.canvas.px();
                for y in 0..high {
                    let row = lines.get((from + y) * wide..(from + y + 1) * wide).unwrap_or(&[]);
                    px[(y0 + y) * W + x0..][..row.len()].copy_from_slice(row);
                }
                let all = self.nfo_most() + ART[3];
                let long = ART[3] * ART[3] / all;
                self.canvas.fill(ART[0] + ART[2] - 10, ART[1] + from as i32 * (ART[3] - long) / self.nfo_most().max(1), 6, long, PINK);
            }
            Page::About => {
                self.sunset(now.time);
                let lines = self.credits.px().to_vec();
                let long = lines.len() / wide;
                // From below, once through, and again.
                let up = (now.page_time * 62.0) as usize % (long + high);
                let px = self.canvas.px();
                // (Darker, so that every name can be read.)
                for y in 0..high {
                    px[(y0 + y) * W + x0..][..wide].iter_mut().for_each(|p| *p = (*p >> 2) & 0x3f_3f3f);
                }
                for y in 0..high {
                    let Some(line) = (y + up).checked_sub(high).filter(|l| *l < long) else { continue };
                    // Coming and going softly at the edges.
                    let soft = (y.min(high - 1 - y) as f32 / 70.0).min(1.0);
                    for x in 0..wide {
                        let from = unpack(lines[line * wide + x]);
                        if from != [0.0; 3] {
                            let to = &mut px[(y0 + y) * W + x0 + x];
                            let under = unpack(*to);
                            let much = from[0].max(from[1]).max(from[2]) / 255.0 * soft;
                            *to = pack(std::array::from_fn(|c| (under[c] * (1.0 - much) + from[c] * soft).min(255.0) as u8));
                        }
                    }
                }
            }
            Page::Art => {
                if let Some(film) = self.film.as_ref().filter(|_| filmed(now.busy)) {
                    let n = film_at(now.time, film.len());
                    if n != self.shown {
                        film.read(n, &mut self.art);
                        self.shown = n;
                    }
                    let from = self.art.px();
                    let px = self.canvas.px();
                    for y in 0..high {
                        px[(y0 + y) * W + x0..][..wide].copy_from_slice(&from[y * wide..][..wide]);
                    }
                } else {
                    self.sunset(now.time);
                }
                self.info();
            }
        }
    }

    /// What this is, at the foot of the picture.
    fn info(&mut self) {
        let (w, h) = (500, INFO.len() as i32 * 24 + 26);
        let (x, y) = (ART[0] + 18, ART[1] + ART[3] - h - 16);
        for row in self.canvas.px().chunks_exact_mut(W).skip(y as usize).take(h as usize) {
            row[x as usize..][..w as usize].iter_mut().for_each(|p| *p = (*p >> 2) & 0x3f_3f3f);
        }
        self.canvas.frame(x, y, w, h, 1, PINK);
        for (n, (what, says)) in INFO.iter().enumerate() {
            let y = y + 13 + n as i32 * 24;
            self.canvas.text(&self.fonts.nfo, x + 16, y, 0, CYAN, &format!("{what} {}", ".".repeat(12 - what.len())));
            self.canvas.text(&self.fonts.nfo, x + 160, y, 0, GOLD, says);
        }
    }

    /// A picture of our own: the sun over a grid that comes nearer.
    fn sunset(&mut self, t: f32) {
        let (wide, high) = (ART[2] as usize, ART[3] as usize);
        let px = self.canvas.px();
        let sky = 330.0_f32;
        for y in 0..high {
            let row = &mut px[(ART[1] as usize + y) * W + ART[0] as usize..][..wide];
            let v = y as f32;
            if v < sky {
                let up = v / sky;
                let base = blend([14, 4, 40], [150, 22, 120], up * up);
                let cut = v > 190.0 && (v - 190.0) % 22.0 < (v - 190.0) / 11.0;
                let half = (150.0_f32.powi(2) - (v - 235.0).powi(2)).max(0.0).sqrt();
                for (x, p) in row.iter_mut().enumerate() {
                    let from = (x as f32 - 512.0).abs();
                    *p = pack(if from < half && !cut { blend([255, 225, 90], [255, 40, 140], (v - 85.0) / 245.0) } else { blend(base, [255, 90, 160], (0.35 - (from - half).max(0.0) / 500.0).max(0.0) * up) });
                }
            } else {
                let far = 60.0 / (v - sky + 1.0);
                let line = ((far * 6.0 + t * 0.9).fract() - 0.5).abs() > 0.5 - (0.02 + far * 0.07).min(0.4);
                for (x, p) in row.iter_mut().enumerate() {
                    let side = ((x as f32 - 512.0) * far / 60.0).rem_euclid(1.0);
                    let on = line || side < 0.012 + far * 0.012;
                    *p = pack(blend([16, 3, 40], [235, 50, 220], if on { (1.1 - far * 0.35).clamp(0.12, 1.0) } else { 0.0 }));
                }
            }
        }
    }
}

pub fn size(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1_000_000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_and_row_is_hit_where_it_is_drawn() {
        for (what, [x, y, w, h]) in buttons() {
            assert_eq!(hit(x, y, 8), Some(what));
            assert_eq!(hit(x + w - 1, y + h - 1, 8), Some(what));
            assert_ne!(hit(x + w, y, 7), Some(what));
        }
        for n in 0..10 {
            assert_eq!(hit(LIST[0] + 5, LIST[1] + 24 + n * ROW, 10), Some(Hit::Row(n as usize)));
        }
        assert_eq!(hit(LIST[0] + 5, LIST[1] + 24 + 3 * ROW, 3), None);
        assert!(24 + 10 * ROW <= LIST[3], "ten rows fit");
        assert_eq!(hit(800, 60, 7), Some(Hit::Head));
    }

    #[test]
    fn the_moving_picture_goes_round_and_makes_way_for_the_sunset_while_it_fetches() {
        assert_eq!([0.0, 2.11, 4.19, 4.21, 4.2 * 900.0 + 0.1].map(|t| film_at(t, 53)), [0, 26, 52, 0, 1]);
        assert_eq!(film_at(3.0, 0), 0);
        assert_eq!([false, true, false].map(filmed), [true, false, true]);
    }

    #[test]
    fn the_credits_name_everybody_once() {
        let names: Vec<&str> = CREDITS.lines().map(|l| l.split_once(' ').expect("a number and a name").1).collect();
        assert!(names.len() > 50);
        assert_eq!(names.iter().collect::<std::collections::BTreeSet<_>>().len(), names.len());
    }

    #[test]
    fn the_nfo_is_as_wide_as_its_page() {
        assert!(NFO.lines().all(|l| l.chars().count() <= 78));
    }
}
