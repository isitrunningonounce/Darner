//! Supersampling (F1 > Picture > Supersampling, `DARNER_SUPERSAMPLING`): the
//! title renders its output above the window's size and Darner filters it
//! down to the window.
//!
//! With a 2560x1440 Resolution and a factor of 1.5 the title's output is
//! 3840x2160 (its targets, its back buffer, the upscaler's output), while
//! the window and the swap chain stay 2560x1440. Darner's present pass then
//! averages every window pixel over the output pixels it covers (an area,
//! or box, filter in linear light), instead of the swap chain's stretch.
//!
//! The output keeps the window's 16:9 shape and is capped at what the title
//! and the card allow: [`TITLE_MAX`] (the title's largest console output),
//! [`SERIES_S_MAX`] with the Series S profile (the one 8 GB cards get).
//! `DARNER_SUPERSAMPLING_MAX` raises or lowers the cap (a 16:9 size).
//!
//! This module holds the size maths and the run's choice; the start
//! (`apps/darner` `run`) makes the choice ([`plan`], [`set`]), the settings
//! write the output into the title's settings, the window hook keeps the
//! window at its size and the present pass filters ([`active`]).

use std::sync::OnceLock;

/// The factors F1 offers (Off is none).
pub const FACTORS: [f32; 3] = [1.25, 1.5, 2.0];

/// The largest factor taken from `DARNER_SUPERSAMPLING`.
pub const MOST: f32 = 2.0;

/// The title's largest output: its 4K console mode. Larger outputs are
/// untested (the title's pools and its native scene are sized up to it).
pub const TITLE_MAX: (u32, u32) = (3840, 2160);

/// The cap with the Series S profile (cards of 8 GB): its targets at
/// 2560x1440 are as much as it is given memory for.
pub const SERIES_S_MAX: (u32, u32) = (2560, 1440);

/// The run's supersampling: the window's size, the title's output and the
/// factor between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Supersample {
    /// The factor asked (F1 or `DARNER_SUPERSAMPLING`).
    pub factor: f32,
    /// The window's and the swap chain's size: the Resolution asked.
    pub window: (u32, u32),
    /// The title's output: the window's size times the factor, capped.
    pub output: (u32, u32),
    /// The cap made the output smaller than the factor asks.
    pub capped: bool,
}

impl Supersample {
    /// The factor the output has over the window, each way (after the cap).
    pub fn effective(&self) -> f32 {
        self.output.1 as f32 / self.window.1.max(1) as f32
    }
}

/// What the start does with supersampling.
#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    /// Not asked.
    Off,
    /// On, at these sizes.
    On(Supersample),
    /// Asked but left out, and why.
    LeftOut(String),
}

/// A factor from its text (`1.25`, `1.5x`, `2`): one above 1 and up to
/// [`MOST`]; `None` for off (`off`, `0`, `1`, empty) and for anything else.
pub fn factor_of(text: &str) -> Option<f32> {
    let t = text.trim().to_ascii_lowercase();
    let t = t.strip_suffix('x').unwrap_or(&t).trim();
    let f = t.parse::<f32>().ok()?;
    (f.is_finite() && f > 1.0 && f <= MOST).then_some(f)
}

/// A size from its text, `WIDTHxHEIGHT`.
pub fn size_of(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.trim().to_ascii_lowercase().split_once('x').map(|(w, h)| (w.trim().parse().ok(), h.trim().parse().ok()))?;
    Some((w?, h?)).filter(|&(w, h)| w > 0 && h > 0)
}

/// Whether `size` has the 16:9 shape exactly.
pub fn sixteen_by_nine((w, h): (u32, u32)) -> bool {
    h > 0 && u64::from(w) * 9 == u64::from(h) * 16
}

/// The title's output for a `window` of 16:9 at `factor`, capped at `cap`:
/// the height rounded to the nearest multiple of 18 lines (so the width,
/// 16/9 of it, is a whole multiple of 32 pixels and the shape stays exact),
/// then lowered to the cap. `None` where the window is not 16:9 or the
/// output would not be larger than the window.
pub fn output_for(window: (u32, u32), factor: f32, cap: (u32, u32)) -> Option<((u32, u32), bool)> {
    if !sixteen_by_nine(window) || !factor.is_finite() || factor <= 1.0 {
        return None;
    }
    let asked = ((f64::from(window.1) * f64::from(factor) / 18.0).round() as u32) * 18;
    // The cap's height, lowered to a multiple of 18 and to its width's 9/16.
    let cap_h = (cap.1.min((u64::from(cap.0) * 9 / 16) as u32) / 18) * 18;
    let h = asked.min(cap_h);
    if h <= window.1 {
        return None;
    }
    Some(((h / 9 * 16, h), h < asked))
}

/// What the start knows when it decides.
#[derive(Clone, Copy, Debug)]
pub struct Asked<'a> {
    /// `DARNER_SUPERSAMPLING`'s text, if set (F1's row sets it).
    pub factor: Option<&'a str>,
    /// The Resolution asked (F10/F1 or `DARNER_RESOLUTION`), after F1's aspect ratio.
    pub window: Option<(u32, u32)>,
    /// The Series S profile runs.
    pub series_s: bool,
    /// `DARNER_SUPERSAMPLING_MAX`'s text, if set.
    pub max: Option<&'a str>,
    /// Streamline generates the frames (`DARNER_FG_BACKEND=streamline`) and
    /// `DARNER_SUPERSAMPLING_STREAMLINE=0` leaves supersampling out with it.
    pub streamline: bool,
}

/// The cap for this run: [`TITLE_MAX`], [`SERIES_S_MAX`] on Series S, or
/// `DARNER_SUPERSAMPLING_MAX` (a 16:9 size) in place of either.
pub fn cap(series_s: bool, max: Option<&str>) -> (u32, u32) {
    match max.and_then(size_of).filter(|&s| sixteen_by_nine(s)) {
        Some(size) => size,
        None if series_s => SERIES_S_MAX,
        None => TITLE_MAX,
    }
}

/// Whether `text` asks for no supersampling in so many words (`off`, `0`,
/// `1`, `1x`), as opposed to a factor or a value that is refused.
pub fn is_off(text: &str) -> bool {
    matches!(text.trim().to_ascii_lowercase().as_str(), "off" | "0" | "1" | "1x")
}

/// The run's supersampling from what is asked.
pub fn plan(a: Asked) -> Plan {
    let Some(text) = a.factor.map(str::trim).filter(|t| !t.is_empty()) else { return Plan::Off };
    let Some(factor) = factor_of(text) else {
        return if is_off(text) {
            Plan::Off
        } else {
            Plan::LeftOut(format!("`{text}` is not a factor (1.25, 1.5 or 2; above 1, at most {MOST})"))
        };
    };
    let Some(window) = a.window else {
        return Plan::LeftOut("it needs a Resolution set (F1 > Picture > Resolution or DARNER_RESOLUTION): the window keeps that size".to_owned());
    };
    if !sixteen_by_nine(window) {
        return Plan::LeftOut(format!(
            "it needs a 16:9 Resolution and Aspect ratio 16:9; {}x{} is another shape",
            window.0, window.1
        ));
    }
    if a.streamline {
        return Plan::LeftOut(
            "left out with Streamline's frame generation (DARNER_FG_BACKEND=streamline), as DARNER_SUPERSAMPLING_STREAMLINE=0 asks"
                .to_owned(),
        );
    }
    let cap = cap(a.series_s, a.max);
    match output_for(window, factor, cap) {
        // The title stops at its start (a breakpoint of its own) with an output between the
        // window and its largest: 3200x1800, 2400x1350 and 2880x1620 all did, 3840x2160 never.
        // Such a factor is left out instead of ending the game at every start, where F1 can
        // no longer be reached to change it. `DARNER_SUPERSAMPLING_MAX` set: as asked.
        Some((output, _)) if output != cap && a.max.is_none() => Plan::LeftOut(format!(
            "{factor}x of {}x{} is {}x{}, a size the title does not start at: only a factor that gives its largest output, {}x{}, runs (here {:.2}x)",
            window.0,
            window.1,
            output.0,
            output.1,
            cap.0,
            cap.1,
            f64::from(cap.0) / f64::from(window.0)
        )),
        Some((output, capped)) => Plan::On(Supersample { factor, window, output, capped }),
        None => Plan::LeftOut(format!(
            "{}x{} is already at the cap of {}x{}{}",
            window.0,
            window.1,
            cap.0,
            cap.1,
            if a.series_s { " (Series S)" } else { " (the title's largest output)" }
        )),
    }
}

static ACTIVE: OnceLock<Supersample> = OnceLock::new();

/// The run's supersampling, set once at the start, before the title runs.
pub fn set(s: Supersample) {
    let _ = ACTIVE.set(s);
}

/// The run's supersampling, if on.
pub fn active() -> Option<Supersample> {
    ACTIVE.get().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(factor: &str, window: (u32, u32)) -> Asked<'_> {
        Asked { factor: Some(factor), window: Some(window), series_s: false, max: None, streamline: false }
    }

    #[test]
    fn factors_are_read_from_their_text() {
        assert_eq!(factor_of("1.25"), Some(1.25));
        assert_eq!(factor_of(" 1.5x "), Some(1.5));
        assert_eq!(factor_of("2"), Some(2.0));
        assert_eq!(factor_of("2X"), Some(2.0));
        for off in ["", "off", "0", "1", "1x", "2.5", "-2", "nan", "inf", "x"] {
            assert_eq!(factor_of(off), None, "{off}");
        }
    }

    #[test]
    fn the_output_is_the_window_times_the_factor_at_16_9() {
        let x = TITLE_MAX;
        assert_eq!(output_for((2560, 1440), 1.25, x), Some(((3200, 1800), false)));
        assert_eq!(output_for((2560, 1440), 1.5, x), Some(((3840, 2160), false)));
        assert_eq!(output_for((1920, 1080), 1.25, x), Some(((2400, 1350), false)));
        assert_eq!(output_for((1920, 1080), 1.5, x), Some(((2880, 1620), false)));
        assert_eq!(output_for((1920, 1080), 2.0, x), Some(((3840, 2160), false)));
        assert_eq!(output_for((1280, 720), 2.0, x), Some(((2560, 1440), false)));
        assert_eq!(output_for((1664, 936), 1.25, x), Some(((2080, 1170), false)));
        // Every output keeps the shape exactly, with an even size.
        for window in [(1280, 720), (1664, 936), (1920, 1080), (2560, 1440)] {
            for f in FACTORS {
                let ((w, h), _) = output_for(window, f, (16384, 9216)).unwrap();
                assert!(sixteen_by_nine((w, h)) && w % 32 == 0 && h % 18 == 0, "{window:?} {f}: {w}x{h}");
                assert!((h as f32 / window.1 as f32 - f).abs() < 0.02, "{window:?} {f}: {h}");
            }
        }
    }

    #[test]
    fn the_cap_lowers_the_output_and_says_so() {
        // The task's example: 2x of 1440p is 5120x2880, capped at the title's 3840x2160.
        assert_eq!(output_for((2560, 1440), 2.0, TITLE_MAX), Some(((3840, 2160), true)));
        assert_eq!(output_for((2560, 1440), 2.0, (5120, 2880)), Some(((5120, 2880), false)));
        // Nothing above the window: no supersampling.
        assert_eq!(output_for((3840, 2160), 1.25, TITLE_MAX), None);
        assert_eq!(output_for((2560, 1440), 1.5, SERIES_S_MAX), None);
        assert_eq!(output_for((1920, 1080), 2.0, SERIES_S_MAX), Some(((2560, 1440), true)));
        // A cap of another shape is taken at 16:9 inside it.
        assert_eq!(output_for((1920, 1080), 2.0, (5120, 1440)), Some(((2560, 1440), true)));
    }

    #[test]
    fn other_shapes_are_left_alone() {
        assert_eq!(output_for((3440, 1440), 1.5, TITLE_MAX), None);
        assert_eq!(output_for((2304, 1440), 1.5, TITLE_MAX), None);
        assert_eq!(output_for((0, 0), 1.5, TITLE_MAX), None);
        assert_eq!(output_for((2560, 1440), 1.0, TITLE_MAX), None);
    }

    #[test]
    fn the_plan_says_what_it_does_and_why_not() {
        assert_eq!(plan(Asked { factor: None, ..asked("", (2560, 1440)) }), Plan::Off);
        assert_eq!(plan(asked("off", (2560, 1440))), Plan::Off);
        assert_eq!(plan(asked("1", (2560, 1440))), Plan::Off);
        assert_eq!(
            plan(asked("1.5", (2560, 1440))),
            Plan::On(Supersample { factor: 1.5, window: (2560, 1440), output: (3840, 2160), capped: false })
        );
        let Plan::On(s) = plan(asked("2", (2560, 1440))) else { panic!() };
        assert!(s.capped && s.output == (3840, 2160) && (s.effective() - 1.5).abs() < 1e-6);
        assert!(matches!(plan(asked("3", (2560, 1440))), Plan::LeftOut(why) if why.contains("not a factor")));
        assert!(matches!(plan(Asked { window: None, ..asked("1.5", (0, 0)) }), Plan::LeftOut(why) if why.contains("Resolution")));
        assert!(matches!(plan(asked("1.5", (3440, 1440))), Plan::LeftOut(why) if why.contains("16:9")));
        assert!(matches!(plan(asked("1.25", (3840, 2160))), Plan::LeftOut(why) if why.contains("cap")));
        // A size between the window and the title's largest output: left out, not run.
        assert!(matches!(plan(asked("1.25", (2560, 1440))), Plan::LeftOut(why) if why.contains("3200x1800")));
        assert!(matches!(plan(asked("1.5", (1920, 1080))), Plan::LeftOut(why) if why.contains("2880x1620")));
        assert!(matches!(plan(asked("2", (1920, 1080))), Plan::On(s) if s.output == (3840, 2160)));
        assert!(matches!(plan(Asked { streamline: true, ..asked("1.5", (2560, 1440)) }), Plan::LeftOut(why) if why.contains("Streamline")));
        assert!(matches!(plan(Asked { series_s: true, ..asked("1.5", (2560, 1440)) }), Plan::LeftOut(why) if why.contains("Series S")));
        assert_eq!(
            plan(Asked { max: Some("5120x2880"), ..asked("2", (2560, 1440)) }),
            Plan::On(Supersample { factor: 2.0, window: (2560, 1440), output: (5120, 2880), capped: false })
        );
    }

    #[test]
    fn the_cap_is_the_title_s_the_series_s_or_the_variable_s() {
        assert_eq!(cap(false, None), TITLE_MAX);
        assert_eq!(cap(true, None), SERIES_S_MAX);
        assert_eq!(cap(true, Some("3840x2160")), (3840, 2160));
        // Not 16:9, or not a size: the default.
        assert_eq!(cap(false, Some("5120x1440")), TITLE_MAX);
        assert_eq!(cap(false, Some("big")), TITLE_MAX);
    }
}
