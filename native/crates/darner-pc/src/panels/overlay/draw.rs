//! What the figures are drawn with, whichever size of them is shown: the canvas, the letters and the colours of Darner's menu
//! ([`super::super::f1::overlay::dfont`]), on a ground one sees through, with round corners.
use super::super::f1::overlay::dfont::{Canvas, Face as Letters, Rgb};
pub(super) use super::super::f1::overlay::dfont::{border, layout_scale, s, shadow, text_px};
use super::super::page::Colour;

/// The colours of every box: the menu's.
pub(super) mod theme {
    use super::super::super::f1::overlay::dfont::theme as menu;
    use super::{Colour, Rgb};
    const fn of(c: Rgb) -> Colour {
        [c.0, c.1, c.2]
    }
    pub const BG: Colour = of(menu::BG);
    /// The ground's other end: it is a little more violet to the right.
    pub const BG_FAR: Colour = of(menu::ROW_HI);
    pub const BORDER: Colour = of(menu::BORDER);
    /// Behind graphs, bars and meters. (Darker than any of the ground: what has a colour of the ground is seen through as that is.)
    pub const GRAPH_BG: Colour = [12, 8, 21];
    /// The bar on top runs from one to the other.
    pub const PINK: Colour = of(menu::PINK);
    pub const CYAN: Colour = of(menu::CYAN);
    /// On; changed; too much.
    pub const MINT: Colour = of(menu::MINT);
    pub const AMBER: Colour = of(menu::AMBER);
    pub const CORAL: Colour = of(menu::CORAL);
    /// A value, the name beside it, and what matters less.
    pub const TEXT: Colour = of(menu::TEXT);
    pub const LABEL: Colour = of(menu::LABEL);
    /// (Lighter than the menu's: the letters are smaller, and there may be a bright sky under them.)
    pub const MUTED: Colour = [172, 163, 197];
    pub const SHADOW: Colour = of(menu::SHADOW);
}

/// The scale of a box in percent for a picture so many lines high.
pub(super) fn scale_for(height: u32) -> u32 {
    super::super::f1::overlay::dfont::scale_for(height, None)
}

/// How a text looks: its height in texels, and whether it is bold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Face(pub(super) u32, pub(super) bool);

impl Face {
    fn letters(self, even: bool) -> Letters {
        if even { Letters::mono(self.0, self.1) } else { Letters::ui(self.0, self.1) }
    }
}

const fn rgb([r, g, b]: Colour) -> Rgb {
    (r, g, b)
}

/// The ground of a box: its colours at the corners (top left, top right, bottom left, bottom right), and how much of it covers (0 to 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ground {
    pub(super) colours: [Colour; 4],
    pub(super) covers: f32,
    /// What is written on it has letters all as wide as each other (Consolas), as Darner's display had them at first.
    pub(super) even: bool,
}

/// A box that is drawn.
pub(super) struct Sheet {
    canvas: Canvas,
    pub(super) size: [u32; 2],
    /// Its ground before anything lay on it, how much of that covers, and how round the corners are.
    bare: Vec<u8>,
    covers: f32,
    round: f32,
    /// How far a text's shadow lies from it.
    shadow: i32,
    even: bool,
}

impl Sheet {
    /// A box with its ground, a line around it, and the coloured bar along its top, at so many percent.
    pub(super) fn new(size: [u32; 2], ground: &Ground, pct: u32) -> Result<Sheet, String> {
        let [w, h] = size.map(|n| n.max(1));
        let mut canvas = Canvas::new(w, h).ok_or_else(|| format!("Windows has no room for a panel of {w}x{h}"))?;
        let [a, b, c, d] = ground.colours.map(|colour| colour.map(f32::from));
        let (wide, last) = (w as f32, h.saturating_sub(1).max(1) as f32);
        if ground.colours[..2] == ground.colours[2..] {
            canvas.shade((0.0, 0.0, wide, h as f32), rgb(ground.colours[0]), rgb(ground.colours[1]), 1.0, 1.0);
        } else {
            for y in 0..h {
                let mixed = |top: [f32; 3], low: [f32; 3]| {
                    let [r, g, b] = [0, 1, 2].map(|i| (top[i] + (low[i] - top[i]) * y as f32 / last).round() as u8);
                    (r, g, b)
                };
                canvas.shade((0.0, y as f32, wide, (y + 1) as f32), mixed(a, c), mixed(b, d), 1.0, 1.0);
            }
        }
        let scale = layout_scale(pct);
        let round = s(6, scale) as f32;
        let bare = canvas.pixels().to_vec();
        let line = rgb(theme::BORDER);
        canvas.round_rect((0.0, 0.0, wide, h as f32), round, line, line, 1.0, Some(border(pct) as f32));
        canvas.shade((0.0, 0.0, wide, s(3, scale).max(2) as f32), rgb(theme::PINK), rgb(theme::CYAN), 1.0, 1.0);
        Ok(Sheet { canvas, size: [w, h], bare, covers: ground.covers.clamp(0.0, 1.0), round, shadow: shadow(pct), even: ground.even })
    }

    /// From one corner to before the other, as far as it lies in the box.
    pub(super) fn fill(&mut self, [x0, y0]: [u32; 2], [x1, y1]: [u32; 2], colour: Colour) {
        self.canvas.fill_rect(x0, y0, x1, y1, rgb(colour));
    }

    /// A line that fades into the ground, between two parts.
    pub(super) fn divide(&mut self, [x0, x1]: [u32; 2], y: u32, thick: u32) {
        let colour = rgb(theme::LABEL);
        self.canvas.shade((x0 as f32, y as f32, x1 as f32, (y + thick) as f32), colour, colour, 0.22, 0.06);
    }

    /// The same with round ends, in a colour that runs from `left` to `right`.
    pub(super) fn pill(&mut self, [x0, y0]: [f32; 2], [x1, y1]: [f32; 2], left: Colour, right: Colour) {
        self.canvas.round_rect((x0, y0, x1, y1), (y1 - y0) / 2.0, rgb(left), rgb(right), 1.0, None);
    }

    pub(super) fn width(&mut self, text: &str, face: Face) -> i32 {
        self.canvas.text_width(text, face.letters(self.even))
    }

    /// As much of a text from its beginning as fits.
    pub(super) fn fitted<'a>(&mut self, text: &'a str, face: Face, room: i32) -> &'a str {
        let mut left = text;
        while !left.is_empty() && self.width(left, face) > room {
            left = &left[..left.char_indices().next_back().map_or(0, |(at, _)| at)];
        }
        left
    }

    /// A text with its middle at that height, its left end there or (`from_right`) its right one, over its shadow. How wide it is.
    pub(super) fn text(&mut self, [x, mid]: [i32; 2], text: &str, face: Face, colour: Colour, from_right: bool) -> i32 {
        let by = self.shadow;
        self.canvas.text_mid(x + by, mid + by, text, face.letters(self.even), rgb(theme::SHADOW), from_right);
        self.canvas.text_mid(x, mid, text, face.letters(self.even), rgb(colour), from_right)
    }

    /// The same without a shadow, for what lies on a coloured part.
    pub(super) fn plain(&mut self, [x, mid]: [i32; 2], text: &str, face: Face, colour: Colour, from_right: bool) {
        self.canvas.text_mid(x, mid, text, face.letters(self.even), rgb(colour), from_right);
    }

    /// The box as [`super::Pane`] has it: all of it covers but its bare ground, and what lies outside of its round corners is not there.
    pub(super) fn texels(&self) -> Vec<u32> {
        let ([w, h], r) = (self.size, self.round);
        let corner = |x: u32, y: u32| {
            let beyond = |at: u32, all: u32| (r - at as f32 - 0.5).max(at as f32 + 0.5 - (all as f32 - r)).max(0.0);
            let (dx, dy) = (beyond(x, w), beyond(y, h));
            if dx > 0.0 && dy > 0.0 { (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) } else { 1.0 }
        };
        let texel = |(i, (now, bare)): (usize, (&[u8], &[u8]))| {
            let covers = if now[..3] == bare[..3] { self.covers } else { 1.0 };
            let a = (covers * corner(i as u32 % w, i as u32 / w) * 255.0).round() as u32;
            let part = |c: u8| (u32::from(c) * a + 127) / 255;
            a << 24 | part(now[2]) << 16 | part(now[1]) << 8 | part(now[0])
        };
        self.canvas.pixels().chunks_exact(4).zip(self.bare.chunks_exact(4)).enumerate().map(texel).collect()
    }
}
