//! The area of the back buffer FSR frame generation works on (FidelityFX's
//! `generationRect`: "the area of the backbuffer that should be used for frame
//! generation in case only a part of the screen is active (e.g. due to movie
//! bars)", `ffx_framegeneration.h`). Off by default: the rectangle is the
//! whole back buffer, as before.
//!
//! `DARNER_FG_RECT=<top>,<bottom>`: a fixed rectangle (full width) in pixels
//! or percent of the display height (`140,940`, `12%,88%`). Empty, `0` or
//! `off`: the whole back buffer. (Main's `auto` mode, which looks for the bars
//! in a read-back of the depth and motion vectors, is not ported here.)
//!
//! Port of the manual mode of `crates/darner-gpu/src/streamline/fg_rect.rs`
//! on `trustno1/main` (present since its first commit 02c896968); the rectangle is in the same
//! `left, top, width, height` order as the configuration's.

use std::sync::OnceLock;

/// Rows `top..bottom` of the display (bottom not included).
pub(crate) type Band = (u32, u32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Edge {
    Px(u32),
    Percent(f32),
}

impl Edge {
    fn rows(self, height: u32) -> u32 {
        match self {
            Edge::Px(p) => p.min(height),
            Edge::Percent(p) => ((p / 100.0) * height as f32).round().clamp(0.0, height as f32) as u32,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mode {
    Off,
    Manual(Edge, Edge),
}

fn edge(text: &str) -> Result<Edge, String> {
    let text = text.trim();
    if let Some(p) = text.strip_suffix('%') {
        let v: f32 = p.trim().parse().map_err(|_| format!("'{text}' is not a percentage"))?;
        if !(0.0..=100.0).contains(&v) {
            return Err(format!("'{text}' is outside 0..100%"));
        }
        Ok(Edge::Percent(v))
    } else {
        text.parse().map(Edge::Px).map_err(|_| format!("'{text}' is not a row count"))
    }
}

/// `DARNER_FG_RECT`: empty, `0`, `off`: off; `<top>,<bottom>`.
pub(crate) fn parse(text: &str) -> Result<Mode, String> {
    let text = text.trim();
    if text.is_empty() || text == "0" || text.eq_ignore_ascii_case("off") {
        return Ok(Mode::Off);
    }
    let (top, bottom) = text.split_once(',').ok_or("expected <top>,<bottom> (auto is not ported)")?;
    Ok(Mode::Manual(edge(top)?, edge(bottom)?))
}

/// The band of a manual rectangle on a display `height` rows high; `None`
/// (the whole back buffer) when it is empty or the whole.
pub(crate) fn manual_band(top: Edge, bottom: Edge, height: u32) -> Option<Band> {
    let (t, b) = (top.rows(height), bottom.rows(height));
    (t < b && (t, b) != (0, height)).then_some((t, b))
}

/// The configuration's rectangle (`left, top, width, height`) for a band on a
/// display `size` (width, height); the whole display without a band.
pub(crate) fn rect(band: Option<Band>, size: [u32; 2]) -> [i32; 4] {
    let (top, bottom) = band.filter(|&(t, b)| t < b && b <= size[1]).unwrap_or((0, size[1]));
    [0, top as i32, size[0] as i32, (bottom - top) as i32]
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let Ok(text) = std::env::var("DARNER_FG_RECT") else { return Mode::Off };
        parse(&text).unwrap_or_else(|why| {
            tracing::warn!(%why, "DARNER_FG_RECT ignored: the whole back buffer is used");
            Mode::Off
        })
    })
}

/// The rectangle FSR frame generation works on for a display `size`.
pub(crate) fn generation_rect(size: [u32; 2]) -> [i32; 4] {
    let band = match mode() {
        Mode::Off => None,
        Mode::Manual(top, bottom) => manual_band(top, bottom, size[1]),
    };
    rect(band, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        assert_eq!(parse(""), Ok(Mode::Off));
        assert_eq!(parse(" OFF "), Ok(Mode::Off));
        assert_eq!(parse("0"), Ok(Mode::Off));
        assert_eq!(parse("140,940"), Ok(Mode::Manual(Edge::Px(140), Edge::Px(940))));
        assert_eq!(parse("12%, 88%"), Ok(Mode::Manual(Edge::Percent(12.0), Edge::Percent(88.0))));
        assert!(parse("auto").is_err());
        assert!(parse("120%,5").is_err());
        assert!(parse("a,b").is_err());
    }

    #[test]
    fn manual_bands() {
        assert_eq!(manual_band(Edge::Px(140), Edge::Px(940), 1080), Some((140, 940)));
        assert_eq!(manual_band(Edge::Percent(12.5), Edge::Percent(87.5), 1080), Some((135, 945)));
        // Empty, inverted and whole: no band.
        assert_eq!(manual_band(Edge::Px(500), Edge::Px(500), 1080), None);
        assert_eq!(manual_band(Edge::Px(900), Edge::Px(100), 1080), None);
        assert_eq!(manual_band(Edge::Px(0), Edge::Percent(100.0), 1080), None);
        // A bottom past the display is cut to it.
        assert_eq!(manual_band(Edge::Px(100), Edge::Px(5000), 1080), Some((100, 1080)));
    }

    #[test]
    fn rectangles() {
        assert_eq!(rect(None, [1920, 1080]), [0, 0, 1920, 1080]);
        assert_eq!(rect(Some((140, 940)), [1920, 1080]), [0, 140, 1920, 800]);
        // A band that does not fit the display is ignored.
        assert_eq!(rect(Some((140, 2000)), [1920, 1080]), [0, 0, 1920, 1080]);
        assert_eq!(rect(Some((500, 500)), [1920, 1080]), [0, 0, 1920, 1080]);
    }
}
