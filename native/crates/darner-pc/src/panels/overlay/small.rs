//! The small panel: one line, how many frames a second, how long one takes and the slowest hundredth of the last minute's. Without the last two it is
//! also the box with the frame rate while no panel is open ([`super::line`]).
use super::super::page::Colour;
use super::draw::{Face, Ground, Sheet, layout_scale, s, text_px, theme};

/// What it says: parts with a line between them, each of texts.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Said {
    parts: Vec<Vec<(String, Kind)>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// How many frames a second there are.
    Rate,
    /// ... pictures, with generated ones.
    Shown,
    Figure,
    Label,
}

/// Darner's word for one of its figures. (Its texts have a colon at the end.)
fn word(key: &str) -> String {
    darner_core::i18n::text(key).trim_end_matches([':', '\u{ff1a}', ' ']).to_owned()
}

impl Said {
    /// `frame`, `slow`: milliseconds; `shown`: pictures a second, if some are generated; `detail`: more than how fast it is.
    pub(super) fn of(frame: Option<f32>, slow: Option<f32>, shown: Option<u32>, detail: bool) -> Said {
        let rate = |ms: f32| format!("{:.0}", 1000.0 / ms.max(0.001));
        let mut parts = vec![vec![(frame.map_or("-".into(), rate), Kind::Rate), (word("hud.fps"), Kind::Label)]];
        parts.extend(shown.map(|n| vec![(word("hud.frame_generation"), Kind::Label), (n.to_string(), Kind::Shown)]));
        parts.extend(frame.filter(|_| detail).map(|ms| vec![(format!("{ms:.1}"), Kind::Figure), ("ms".into(), Kind::Label)]));
        parts.extend(slow.filter(|_| detail).map(|ms| vec![(darner_core::i18n::text("perf.1pct_low").to_owned(), Kind::Label), (rate(ms), Kind::Figure)]));
        Said { parts }
    }

    /// Its size and texels at a scale in percent.
    pub(super) fn paint(&self, pct: u32, ground: &Ground) -> Result<([u32; 2], Vec<u32>), String> {
        let of = |base| s(base, layout_scale(pct));
        let look = |kind: Kind| -> (Face, Colour) {
            match kind {
                Kind::Rate => (Face(text_px(19, pct), true), theme::CYAN),
                Kind::Shown => (Face(text_px(16, pct), true), theme::MINT),
                Kind::Figure => (Face(text_px(16, pct), true), theme::TEXT),
                Kind::Label => (Face(text_px(13, pct), false), theme::LABEL),
            }
        };
        let (pad, gap, apart, high) = (of(11), of(4), of(9), of(31));
        // (It is as wide as its words are, so they are measured first.)
        let mut measure = Sheet::new([1, 1], ground, pct)?;
        let wide: Vec<Vec<u32>> = self.parts.iter().map(|part| part.iter().map(|(text, kind)| measure.width(text, look(*kind).0).max(0) as u32).collect()).collect();
        let inside: u32 = wide.iter().map(|part| part.iter().sum::<u32>() + gap * (part.len() as u32 - 1)).sum();
        let size = [inside + 2 * pad + 2 * apart * (self.parts.len() as u32 - 1), high];
        let mut c = Sheet::new(size, ground, pct)?;
        let (mut x, mid) = (pad, (high + of(3)) / 2);
        for (i, (part, wide)) in self.parts.iter().zip(&wide).enumerate() {
            if i > 0 {
                x += apart;
                c.fill([x, mid - of(7)], [x + 1, mid + of(7)], theme::BORDER);
                x += apart;
            }
            for (k, ((text, kind), wide)) in part.iter().zip(wide).enumerate() {
                x += if k > 0 { gap } else { 0 };
                let (face, colour) = look(*kind);
                c.text([x as i32, mid as i32], text, face, colour, false);
                x += wide;
            }
        }
        Ok((c.size, c.texels()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::look::Look;
    use super::*;

    #[test]
    fn it_says_what_is_known() {
        let words = |said: Said| said.parts.into_iter().map(|p| p.into_iter().map(|w| w.0).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" | ");
        assert_eq!(words(Said::of(Some(16.7), Some(20.0), None, true)), "60 FPS | 16.7 ms | 1% low 50");
        assert_eq!(words(Said::of(Some(16.7), None, Some(118), true)), "60 FPS | FG 118 | 16.7 ms");
        assert_eq!(words(Said::of(Some(16.7), Some(20.0), Some(118), false)), "60 FPS | FG 118");
        assert_eq!(words(Said::of(None, None, None, true)), "- FPS");
    }

    #[test]
    fn one_sees_through_its_ground_and_not_its_words() {
        let said = Said::of(Some(16.7), Some(20.0), None, true);
        let ([w, h], texels) = said.paint(117, &Look::default().ground()).unwrap();
        assert_eq!((h, texels.len()), (36, (w * h) as usize));
        assert_eq!(texels[0] >> 24, 0, "round corners");
        assert_eq!(texels[(w * h / 2 + 4) as usize] >> 24, 191);
        assert!(texels.iter().filter(|&&t| t == 0xff5c_ebff).count() > 50, "how fast it is, in the menu's colour");
        let (large, _) = said.paint(234, &Look::default().ground()).unwrap();
        assert!(large[1] == 73 && large[0] > w * 18 / 10, "{large:?}");
    }
}
