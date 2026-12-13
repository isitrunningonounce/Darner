//! Local Store details, painted only when opened/changed or the output resizes.
//! The sunset and palms are original geometry, with no assets
//! to fetch, decode or distribute. Input and purchases belong to the caller.

use super::painted::canvas::{Align, Canvas};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edition {
    Ultimate,
    Vintage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    View,
    Confirm,
    Saving,
}

#[derive(Debug, Clone)]
pub struct Details {
    pub title: String,
    pub description: String,
    pub edition: Edition,
    pub owned: bool,
    pub phase: Phase,
    pub note: Option<String>,
}

/// A noninteractive hero and ambience around the title's existing catalogue.
/// Card positions, hit targets, navigation and View remain native.
#[derive(Debug, Clone)]
pub struct Catalogue {
    pub title: String,
    pub description: String,
    pub edition: Edition,
    pub owned: bool,
}

impl Catalogue {
    pub fn painter(self) -> super::Painter {
        std::sync::Arc::new(move |w, h| paint_catalogue(&self, w, h))
    }
}

const W: f32 = 1120.0;
const H: f32 = 660.0;
const WHITE: [u8; 3] = [255, 241, 245];
const MUTED: [u8; 3] = [185, 167, 194];
const INK: [u8; 3] = [27, 12, 49];
const VIOLET: [u8; 3] = [0x3b, 0x14, 0x6b];
const PURPLE: [u8; 3] = [0x7b, 0x20, 0x8f];
const MAGENTA: [u8; 3] = [0xc9, 0x34, 0x9b];
const CORAL: [u8; 3] = [0xf8, 0x75, 0x72];
const ORANGE: [u8; 3] = [0xff, 0x9b, 0x55];
const PINK: [u8; 3] = [0xf3, 0x6a, 0x78];
const WARM: [u8; 3] = [0xff, 0xb4, 0x58];

fn ownership_label(owned: bool) -> &'static str {
    if owned { "UNLOCKED" } else { "AVAILABLE" }
}

impl Details {
    pub fn painter(self) -> super::Painter {
        std::sync::Arc::new(move |w, h| paint(&self, w, h))
    }

    fn action(&self) -> &'static str {
        match self.phase {
            Phase::Saving => "Saving...",
            Phase::Confirm => "Confirm unlock",
            Phase::View if self.owned => "Close",
            Phase::View => "Unlock",
        }
    }

    fn features(&self) -> [&'static str; 3] {
        match self.edition {
            Edition::Ultimate => [
                "Premium vehicles & collections",
                "Personalized weapons",
                "Outfits, styles & special destinations",
            ],
            Edition::Vintage => [
                "Classic sedan & beachside garage",
                "Retro outfits & hairstyles",
                "Tropical weapon pattern",
            ],
        }
    }
}

struct Art {
    c: Canvas,
    k: f32,
}

impl Art {
    fn put(&mut self, x: i32, y: i32, colour: [u8; 3]) {
        if x >= 0 && y >= 0 && x < self.c.w as i32 && y < self.c.h as i32 {
            let at = ((y as u32 * self.c.w + x as u32) * 4) as usize;
            self.c.px[at..at + 4].copy_from_slice(&[colour[0], colour[1], colour[2], 255]);
        }
    }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, colour: [u8; 3]) {
        let k = self.k;
        for py in (y * k).round() as i32..((y + h) * k).round() as i32 {
            for px in (x * k).round() as i32..((x + w) * k).round() as i32 {
                self.put(px, py, colour);
            }
        }
    }
    fn line(&mut self, a: (f32, f32), b: (f32, f32), thick: f32, colour: [u8; 3]) {
        let steps = ((a.0 - b.0).abs().max((a.1 - b.1).abs()) * self.k * 1.5)
            .ceil()
            .max(1.0) as u32;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            self.rect(
                a.0 + (b.0 - a.0) * t - thick / 2.0,
                a.1 + (b.1 - a.1) * t - thick / 2.0,
                thick,
                thick,
                colour,
            );
        }
    }
    fn circle(&mut self, x: f32, y: f32, r: f32, colour: [u8; 3]) {
        let k = self.k;
        for py in ((y - r) * k).floor() as i32..=((y + r) * k).ceil() as i32 {
            for px in ((x - r) * k).floor() as i32..=((x + r) * k).ceil() as i32 {
                if (px as f32 / k - x).powi(2) + (py as f32 / k - y).powi(2) <= r * r {
                    self.put(px, py, colour);
                }
            }
        }
    }
    fn text(&mut self, x: f32, y: f32, size: f32, weight: i32, colour: [u8; 3], text: &str) {
        self.c.text(
            x * self.k,
            y * self.k,
            size * self.k,
            weight,
            colour,
            1.0,
            Align::Left,
            text,
        );
    }
    fn wrapped(
        &mut self,
        at: (f32, f32),
        size: f32,
        width: f32,
        limit: usize,
        text: &str,
        colour: [u8; 3],
    ) {
        let k = self.k;
        let lines = wrap(text, width * k, limit, |s| {
            self.c
                .text(0.0, 0.0, size * k, 400, colour, 0.0, Align::Left, s)
        });
        for (i, line) in lines.iter().enumerate() {
            self.text(
                at.0,
                at.1 + i as f32 * (size + 8.0),
                size,
                400,
                colour,
                line,
            );
        }
    }
    fn palm(&mut self, root: (f32, f32), tall: f32, lean: f32) {
        let head = (root.0 + lean, root.1 - tall);
        for i in 0..40 {
            let t = i as f32 / 40.0;
            self.rect(
                root.0 + lean * t * t,
                root.1 - tall * t,
                8.0 - 4.0 * t,
                tall / 38.0,
                INK,
            );
        }
        for (dx, dy) in [
            (-72.0, 24.0),
            (-66.0, -18.0),
            (-35.0, -38.0),
            (30.0, -35.0),
            (67.0, -12.0),
            (72.0, 32.0),
            (12.0, 45.0),
        ] {
            let mut from = head;
            for i in 1..=14 {
                let t = i as f32 / 14.0;
                let to = (head.0 + dx * t, head.1 + dy * t + 25.0 * t * t);
                self.line(from, to, 6.0 * (1.0 - t) + 1.0, INK);
                from = to;
            }
        }
    }
}

/// Bound layout by the actual font metrics, including long words and Unicode.
fn wrap(text: &str, width: f32, limit: usize, mut measure: impl FnMut(&str) -> f32) -> Vec<String> {
    if width <= 0.0 || limit == 0 {
        return vec![];
    }
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if measure(&candidate) <= width {
            line = candidate;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        for c in word.chars() {
            let mut next = line.clone();
            next.push(c);
            if measure(&next) > width && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            line.push(c);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.len() > limit {
        lines.truncate(limit);
        let last = lines.last_mut().unwrap();
        while !last.is_empty() && measure(&format!("{last}...")) > width {
            last.pop();
        }
        if measure(&format!("{last}...")) <= width {
            last.push_str("...");
        }
    }
    lines
}

fn sunset(t: f32) -> [u8; 3] {
    let stops = [VIOLET, PURPLE, MAGENTA, PINK, CORAL, ORANGE, WARM];
    let at = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let i = (at as usize).min(stops.len() - 2);
    let f = at - i as f32;
    std::array::from_fn(|n| {
        (f32::from(stops[i][n]) + (f32::from(stops[i + 1][n]) - f32::from(stops[i][n])) * f).round()
            as u8
    })
}

fn paint(details: &Details, width: u32, height: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    if width == 0 || height == 0 {
        return None;
    }
    let k = (width as f32 * 0.92 / W)
        .min(height as f32 * 0.88 / H)
        .min(1.5);
    let (w, h) = ((W * k).floor() as u32, (H * k).floor() as u32);
    if w == 0 || h == 0 {
        return None;
    }
    let mut p = Art {
        c: Canvas::new(w, h),
        k,
    };
    p.c.k = k;
    for y in 0..h {
        let t = y as f32 / h as f32;
        let colour = [27 + (12.0 * t) as u8, 12, 49 + (22.0 * t) as u8];
        for x in 0..w {
            p.put(x as i32, y as i32, colour);
        }
    }
    let accent = if details.edition == Edition::Vintage {
        WARM
    } else {
        PINK
    };
    p.rect(0.0, 0.0, W, 3.0, PINK);
    p.rect(W * 0.67, 0.0, W * 0.33, 3.0, WARM);
    // Original sunset illustration: warm horizon, dark coast and palm silhouettes.
    for y in 28..632 {
        let t = (y - 28) as f32 / 604.0;
        let colour = sunset(t);
        p.rect(28.0, y as f32, 350.0, 1.1, colour);
    }
    p.circle(230.0, 384.0, 86.0, [255, 193, 152]);
    for y in [392.0, 408.0, 424.0, 440.0] {
        p.rect(138.0, y, 184.0, 5.0, [224, 127, 155]);
    }
    p.rect(28.0, 478.0, 350.0, 154.0, [32, 29, 58]);
    for y in [485.0, 495.0, 511.0, 533.0] {
        p.rect(44.0, y, 318.0, 1.0, [67, 85, 107]);
    }
    p.palm((69.0, 576.0), 210.0, 30.0);
    p.palm((314.0, 590.0), 254.0, -24.0);
    p.rect(42.0, 52.0, 166.0, 27.0, INK);
    p.text(54.0, 57.0, 12.0, 600, WHITE, "THE COLLECTION");
    let (label, small) = if details.edition == Edition::Ultimate {
        ("ULTIMATE", "EDITION UPGRADE")
    } else {
        ("VINTAGE", "VICE CITY PACK")
    };
    p.text(49.0, 124.0, 53.0, 700, WHITE, label);
    p.text(51.0, 190.0, 18.0, 600, WHITE, small);
    p.text(
        51.0,
        579.0,
        13.0,
        400,
        WHITE,
        "SUNSET. STYLE. SOMETHING EXTRA.",
    );
    p.text(422.0, 51.0, 14.0, 600, accent, "ADD-ON COLLECTION");
    p.rect(942.0, 46.0, 145.0, 31.0, [42, 42, 58]);
    p.text(
        955.0,
        52.0,
        13.0,
        600,
        if details.owned { WARM } else { WHITE },
        ownership_label(details.owned),
    );
    // Two title lines leave stable space for longer translated/user titles.
    let title = wrap(&details.title, 640.0 * k, 2, |s| {
        p.c.text(0.0, 0.0, 40.0 * k, 700, WHITE, 0.0, Align::Left, s)
    });
    for (i, line) in title.iter().enumerate() {
        p.text(420.0, 107.0 + i as f32 * 49.0, 40.0, 700, WHITE, line);
    }
    p.wrapped(
        (422.0, 225.0),
        17.0,
        630.0,
        3,
        &details.description,
        [218, 204, 225],
    );
    for (i, feature) in details.features().iter().enumerate() {
        let y = 332.0 + i as f32 * 39.0;
        p.circle(432.0, y + 10.0, 10.0, [51, 37, 68]);
        p.line((428.0, y + 10.0), (431.0, y + 13.0), 2.0, accent);
        p.line((431.0, y + 13.0), (437.0, y + 6.0), 2.0, accent);
        p.text(457.0, y, 16.0, 400, WHITE, feature);
    }
    p.rect(422.0, 466.0, 665.0, 1.0, [65, 44, 77]);
    let status = details.note.as_deref().unwrap_or(match details.phase {
        Phase::Confirm => "Add this item to your collection?",
        Phase::Saving => "Saving your unlock...",
        Phase::View if details.owned => "Already in your collection. Ready when you are.",
        Phase::View => "Make it part of your collection.",
    });
    p.wrapped((422.0, 486.0), 16.0, 650.0, 2, status, WHITE);
    p.rect(
        422.0,
        548.0,
        353.0,
        47.0,
        if details.phase == Phase::Saving {
            MUTED
        } else if details.owned {
            WARM
        } else {
            accent
        },
    );
    p.text(443.0, 559.0, 19.0, 400, INK, details.action());
    p.rect(790.0, 548.0, 297.0, 47.0, [58, 39, 71]);
    p.text(
        814.0,
        560.0,
        17.0,
        400,
        WHITE,
        if details.phase == Phase::Confirm {
            "Back / Escape: Cancel"
        } else {
            "Back / Escape: Close"
        },
    );
    p.text(
        422.0,
        610.0,
        12.0,
        400,
        MUTED,
        "Confirm / Enter to select   |   Local unlock.",
    );
    let rgba =
        p.c.px
            .chunks_exact(4)
            .map(|c| [c[0], c[1], c[2], c[3]])
            .collect();
    Some((w, h, rgba))
}

fn paint_catalogue(view: &Catalogue, width: u32, height: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    if width == 0 || height == 0 || width.checked_mul(height)? > 3840 * 2160 {
        return None;
    }
    let k = (width as f32 / 1920.0).min(height as f32 / 1080.0);
    let mut p = Art {
        c: Canvas::new(width, height),
        k,
    };
    p.c.k = k;
    let rw = width as f32 / k;
    let rh = height as f32 / k;
    // The title keeps the cards and footer at their original locations. The
    // ambience is deliberately faint there, preserving native text/contrast.
    for y in 0..height {
        let t = y as f32 / height as f32;
        let colour = sunset(t * 0.8);
        for x in 0..width {
            p.put(x as i32, y as i32, colour);
        }
    }
    let hx = rw * 0.60;
    let hy = rh * 0.12;
    let hw = rw * 0.35;
    let hh = rh * 0.32;
    for y in 0..(hh as u32) {
        p.rect(hx, hy + y as f32, hw, 1.1, sunset(y as f32 / hh * 0.68));
    }
    p.circle(hx + hw - 107.0, hy + hh - 62.0, 63.0, WARM);
    p.palm((hx + hw - 43.0, hy + hh - 4.0), 163.0, -13.0);
    // A dark left portion keeps all copy readable over the sunset artwork.
    p.rect(hx, hy, hw * 0.64, hh, INK);
    let accent = if view.edition == Edition::Vintage {
        WARM
    } else {
        PINK
    };
    p.rect(hx, hy, hw, 4.0, accent);
    p.text(hx + 26.0, hy + 24.0, 17.0, 600, accent, "THE COLLECTION");
    p.wrapped(
        (hx + 26.0, hy + 72.0),
        25.0,
        hw * 0.59 - 26.0,
        2,
        &view.title,
        WHITE,
    );
    p.wrapped(
        (hx + 26.0, hy + 155.0),
        15.0,
        hw * 0.59 - 26.0,
        4,
        &view.description,
        [230, 217, 239],
    );
    p.text(
        hx + 26.0,
        hy + hh - 36.0,
        15.0,
        600,
        accent,
        ownership_label(view.owned),
    );
    // A colour ribbon at the very top frames the whole native page.
    for x in 0..width {
        let colour = sunset(x as f32 / width as f32);
        for y in 0..(4.0 * k).ceil() as i32 {
            p.put(x as i32, y, colour);
        }
    }
    let pixels =
        p.c.px
            .chunks_exact(4)
            .enumerate()
            .map(|(i, c)| {
                let x = (i as u32 % width) as f32 / k;
                let y = (i as u32 / width) as f32 / k;
                let hero = x >= hx && x < hx + hw && y >= hy && y < hy + hh;
                let alpha = if y < 4.0 {
                    255
                } else if hero {
                    245
                } else if y > rh * 0.85 {
                    0
                } else {
                    22
                };
                [c[0], c[1], c[2], alpha]
            })
            .collect();
    Some((width, height, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_and_catalogue_preserve_native_controls_and_output_bounds() {
        let palette = [VIOLET, PURPLE, MAGENTA, PINK, CORAL, ORANGE, WARM];
        for (i, colour) in palette.iter().enumerate() {
            assert_eq!(sunset(i as f32 / 6.0), *colour);
        }
        let view = Catalogue {
            title: "Ultimate Edition Upgrade".into(),
            description: "Premium vehicles, weapons and styles.".into(),
            edition: Edition::Ultimate,
            owned: true,
        };
        for (w, h) in [(640, 480), (1920, 1080), (3440, 1440), (3840, 2160)] {
            let (pw, ph, pixels) = paint_catalogue(&view, w, h).unwrap();
            assert_eq!((pw, ph), (w, h));
            assert_eq!(pixels.len(), (w * h) as usize);
            // Native footer stays untouched; the cards remain visible through
            // the very light tint, with no replacement hit targets or buttons.
            assert!(
                pixels[((h * 9 / 10) * w) as usize..]
                    .iter()
                    .all(|p| p[3] == 0)
            );
            assert_eq!(pixels[((h / 2) * w + w / 4) as usize][3], 22);
        }
        assert!(paint_catalogue(&view, 0, 1080).is_none());
        assert!(paint_catalogue(&view, 1920, 0).is_none());
        assert!(paint_catalogue(&view, u32::MAX, 2).is_none());
        assert!(paint_catalogue(&view, 7680, 4320).is_none());
    }

    #[test]
    fn wrapping_keeps_unicode_words_and_bounds_long_tokens_and_ellipsis() {
        let measure = |s: &str| s.chars().count() as f32;
        assert_eq!(wrap("one two three", 7.0, 3, measure), ["one two", "three"]);
        assert_eq!(wrap("abcdefghij", 4.0, 4, measure), ["abcd", "efgh", "ij"]);
        let lines = wrap("café 京都 collection extra", 8.0, 2, measure);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|s| s.chars().count() <= 8));
        assert!(lines[1].ends_with("..."));
        assert!(wrap("hello", 0.0, 2, measure).is_empty());
        assert!(wrap("hello", 10.0, 0, measure).is_empty());
    }

    #[test]
    fn ownership_and_purchase_phase_have_distinct_actions() {
        assert_eq!(ownership_label(false), "AVAILABLE");
        assert_eq!(ownership_label(true), "UNLOCKED");
        let mut d = Details {
            title: "Upgrade".into(),
            description: "Description".into(),
            edition: Edition::Ultimate,
            owned: false,
            phase: Phase::View,
            note: None,
        };
        assert_eq!(d.action(), "Unlock");
        d.phase = Phase::Confirm;
        assert_eq!(d.action(), "Confirm unlock");
        d.phase = Phase::Saving;
        assert_eq!(d.action(), "Saving...");
        d.phase = Phase::View;
        d.owned = true;
        assert_eq!(d.action(), "Close");
    }

    #[test]
    fn painted_details_fit_supported_outputs() {
        for (i, edition) in [Edition::Ultimate, Edition::Vintage]
            .into_iter()
            .enumerate()
        {
            let d = Details { title: if i == 0 { "Ultimate Edition Upgrade" } else { "Vintage Vice City Pack" }.into(), description: "Expand your collection with new vehicles, personalized weapons and fresh styles.".into(), edition, owned: i == 0, phase: Phase::View, note: None };
            assert!(paint(&d, 0, 1080).is_none());
            assert!(paint(&d, 1920, 0).is_none());
            for (width, height) in [
                (640, 480),
                (1280, 720),
                (1920, 1080),
                (3440, 1440),
                (3840, 2160),
            ] {
                let (w, h, pixels) = paint(&d, width, height).unwrap();
                assert!(w <= width && h <= height);
                assert_eq!(pixels.len(), (w * h) as usize);
                assert!(pixels.iter().all(|p| p[3] == 255));
            }
        }
    }
}
