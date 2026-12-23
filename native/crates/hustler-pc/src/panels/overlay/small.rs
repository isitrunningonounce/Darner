//! The small panel, as Darner's (its `overlay/painted/`): one line over a light shade, how many frames a second, how long one takes and the slowest
//! hundredth of the last minute's.
use windows_sys::Win32::Graphics::Gdi::*;

use super::super::page::Colour;
use super::super::paint::Canvas;
use super::draw::{wide, width};

const WHITE: Colour = [255, 255, 255];
const LABEL: Colour = [213, 162, 212];
const SHOWN: Colour = [253, 116, 175];
/// It is laid out for a screen so many lines high.
const LINES: f32 = 941.0;
/// How large its text is there, how much larger the figures are, and the room at both ends.
const SIZE: f32 = 18.0;
const FIGURES: f32 = 1.18;
const PAD: f32 = 14.0;

/// What it says.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Said {
    words: Vec<(String, Kind)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Figure,
    /// ... of the pictures a second with generated ones.
    Shown,
    Label,
    /// A label its figure follows.
    Before,
}

impl Said {
    /// `frame`, `slow`: milliseconds; `shown`: pictures a second, if some are generated; `detail`: more than how fast it is.
    pub(super) fn of(frame: Option<f32>, slow: Option<f32>, shown: Option<u32>, detail: bool) -> Said {
        let rate = |ms: f32| format!("{:.0}", 1000.0 / ms.max(0.001));
        let mut words = vec![(frame.map_or("-".into(), rate), Kind::Figure), ("FPS".into(), Kind::Label)];
        if let Some(n) = shown {
            words.extend([("FG".into(), Kind::Before), (n.to_string(), Kind::Shown)]);
        }
        if let Some(ms) = frame.filter(|_| detail) {
            words.extend([(format!("{ms:.1}"), Kind::Figure), ("ms".into(), Kind::Label)]);
        }
        if let Some(ms) = slow.filter(|_| detail) {
            words.extend([("1%".into(), Kind::Before), (rate(ms), Kind::Figure)]);
        }
        Said { words }
    }

    /// Its size and texels for a picture so many lines high, `scale` times as large as usual. The shade: how strong it is, and its colours at the
    /// corners (top left, top right, bottom left, bottom right).
    pub(super) fn paint(&self, pen: &mut Pen, height: u32, scale: f32, strength: f32, colours: &[Colour; 4]) -> ([u32; 2], Vec<u32>) {
        let k = (height as f32 / LINES).max(0.5) * scale;
        let (mut x, mut before, mut drawn) = (PAD, None, Vec::new());
        for (text, kind) in &self.words {
            let figure = matches!(kind, Kind::Figure | Kind::Shown);
            x += match before {
                None => 0.0,
                Some(Kind::Label) if figure => 14.0,
                _ => 6.0,
            };
            before = Some(*kind);
            // (Every text's middle on the line's; the figures' letters sit a little lower than the others'.)
            let (size, lift) = if figure { (SIZE * FIGURES, 1.5) } else { (SIZE, 0.0) };
            let y = (17.0 - lift - size * 0.62) * k + if figure { size * k * 0.08 } else { 0.0 };
            let colour = match kind {
                Kind::Figure => WHITE,
                Kind::Shown => SHOWN,
                _ => LABEL,
            };
            let mask = pen.write(text, size * k, figure);
            let wide = mask.size[0] as f32;
            drawn.push(([(x * k).round() as i32, y.round() as i32], mask, colour, ((size * k) / 14.0).round().max(1.0) as i32));
            x += wide / k;
        }
        let size = [((x + PAD) * k).ceil() as u32, (34.0 * k).ceil() as u32];
        let mut laid = Laid { size, texels: vec![[0; 4]; (size[0] * size[1]) as usize] };
        for (at, mask, colour, off) in &drawn {
            // (A dark halo, so that it can be read over a bright picture too.)
            const BLACK: Colour = [0; 3];
            let off = *off;
            for (by, colour, covers) in
                [([off, off], BLACK, 0.8), ([off, 0], BLACK, 0.55), ([0, off], BLACK, 0.55), ([-off, 0], BLACK, 0.3), ([0, -off], BLACK, 0.3), ([0, 0], *colour, 1.0)]
            {
                laid.put([at[0] + by[0], at[1] + by[1]], mask, colour, covers);
            }
        }
        laid.shade(strength, colours);
        (size, laid.texels.iter().map(|&[r, g, b, a]| u32::from_be_bytes([a, r, g, b])).collect())
    }
}

/// Texels: red, green, blue, all multiplied by the fourth, how much they cover.
struct Laid {
    size: [u32; 2],
    texels: Vec<[u8; 4]>,
}

impl Laid {
    fn put(&mut self, at: [i32; 2], mask: &Mask, [r, g, b]: Colour, covers: f32) {
        for (i, &m) in mask.covers.iter().enumerate().filter(|(_, m)| **m > 0) {
            let [x, y] = [at[0] + (i as u32 % mask.size[0]) as i32, at[1] + (i as u32 / mask.size[0]) as i32];
            if x < 0 || y < 0 || x >= self.size[0] as i32 || y >= self.size[1] as i32 {
                continue;
            }
            let a = covers * f32::from(m) / 255.0;
            let texel = &mut self.texels[y as usize * self.size[0] as usize + x as usize];
            for (old, new) in texel.iter_mut().zip([r, g, b, 255]) {
                *old = (f32::from(new) * a + f32::from(*old) * (1.0 - a)).round() as u8;
            }
        }
    }

    /// Lays the shade under it all.
    fn shade(&mut self, strength: f32, colours: &[Colour; 4]) {
        let [w, h] = self.size;
        for (i, texel) in self.texels.iter_mut().enumerate() {
            let [x, y] = [(i as u32 % w) as f32 / (w.max(2) - 1) as f32, (i as u32 / w) as f32 / (h.max(2) - 1) as f32];
            let under = strength.clamp(0.0, 1.0) * (1.0 - f32::from(texel[3]) / 255.0);
            for c in 0..3 {
                let [a, b, d, e] = colours.map(|colour| f32::from(colour[c]));
                let (top, bottom) = (a + (b - a) * x, d + (e - d) * x);
                texel[c] = (f32::from(texel[c]) + under * (top + (bottom - top) * y)).round() as u8;
            }
            texel[3] = (f32::from(texel[3]) + under * 255.0).round() as u8;
        }
    }
}

/// How much a text covers of each texel (0 to 255).
struct Mask {
    size: [u32; 2],
    covers: Vec<u8>,
}

/// Draws words larger than they are wanted and makes them smaller: Windows fits small letters to the texels, which leaves holes in words.
pub(super) struct Pen(Canvas);

impl Pen {
    const ROOM: [u32; 2] = [4096, 512];

    pub(super) fn new() -> Result<Pen, String> {
        Ok(Pen(Canvas::new(Self::ROOM.map(|n| n as usize))?))
    }

    fn write(&mut self, text: &str, size: f32, figure: bool) -> Mask {
        let size = size.round().max(1.0) as u32;
        let times = (Self::ROOM[1] / (size * 2)).clamp(1, 4);
        let (name, weight) = if figure { ("Bahnschrift SemiBold Condensed\0", FW_SEMIBOLD) } else { ("Verdana\0", FW_NORMAL) };
        let (name, text) = (wide(name), wide(text));
        self.0.texels().fill(0);
        let dc = self.0.dc();
        // SAFETY: the canvas's own; the letters are made and let go here; texts are as long as is said, or end with a nought.
        let wide = unsafe {
            let (set, precision, clip) = (DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32);
            let family = u32::from(VARIABLE_PITCH | FF_SWISS);
            let font = CreateFontW(-((size * times) as i32), 0, 0, 0, weight as i32, 0, 0, 0, set, precision, clip, ANTIALIASED_QUALITY as u32, family, name.as_ptr());
            let before = SelectObject(dc, font);
            SetTextColor(dc, 0xff_ffff);
            TextOutW(dc, 0, 0, text.as_ptr(), text.len() as i32);
            let wide = width(dc, &text);
            SelectObject(dc, before);
            DeleteObject(font);
            wide.max(1) as u32
        };
        // (A little room for what reaches beyond the text's own.)
        let [w, h] = [(wide.div_ceil(times) + 4).min(Self::ROOM[0] / times), (size * 3 / 2).min(Self::ROOM[1] / times)];
        let mut sums = vec![0u32; (w * h) as usize];
        for (y, row) in self.0.texels().chunks_exact(Self::ROOM[0] as usize).take((h * times) as usize).enumerate() {
            for (x, &t) in row[..(w * times) as usize].iter().enumerate() {
                let covers = (t & 255).max(t >> 8 & 255).max(t >> 16 & 255);
                sums[y / times as usize * w as usize + x / times as usize] += covers;
            }
        }
        // (Thin strokes made smaller look faint: they are lifted a little.)
        let lifted = |sum: u32| ((sum as f32 / (times * times * 255) as f32).powf(0.8) * 255.0).round() as u8;
        Mask { size: [w, h], covers: sums.into_iter().map(lifted).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_what_is_known() {
        let words = |said: Said| said.words.into_iter().map(|w| w.0).collect::<Vec<_>>().join(" ");
        assert_eq!(words(Said::of(Some(16.7), Some(20.0), None, true)), "60 FPS 16.7 ms 1% 50");
        assert_eq!(words(Said::of(Some(16.7), None, Some(118), true)), "60 FPS FG 118 16.7 ms");
        assert_eq!(words(Said::of(Some(16.7), Some(20.0), None, false)), "60 FPS");
        assert_eq!(words(Said::of(None, None, None, true)), "- FPS");
    }

    #[test]
    fn its_shade_is_light_and_its_words_are_not() {
        let said = Said::of(Some(16.7), Some(20.0), None, true);
        let mut pen = Pen::new().unwrap();
        let ([w, h], texels) = said.paint(&mut pen, 1080, 1.0, 0.45, &[[0; 3]; 4]);
        assert_eq!((h, texels.len()), (40, (w * h) as usize));
        assert_eq!(texels[0], 115 << 24, "black, multiplied by how much it covers");
        assert!(texels.iter().filter(|&&t| t == u32::MAX).count() > 50, "the figures are white");
        let (large, _) = said.paint(&mut pen, 1080, 2.0, 0.45, &[[0; 3]; 4]);
        assert!(large[1] == 79 || large[1] == 78, "{large:?}");
    }
}
