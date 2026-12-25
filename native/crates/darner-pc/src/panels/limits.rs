//! What limits the frames (F2), and what the player can do about it. From Darner's overlay (`overlay/display.rs`, `advice`).
use super::figures::Figures;
use super::page::*;

/// What is known besides the figures.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Also {
    /// So many frames a second are wanted at the most.
    pub(super) most: Option<u32>,
    /// Because the screen shows no more, and the player wants it so.
    pub(super) for_screen: bool,
    /// What Windows can still promise: memory and page file.
    pub(super) promise: Option<u64>,
    /// Milliseconds Reflex holds each frame back, if it is on.
    pub(super) reflex: Option<f32>,
    /// The memory runs slower than it is made for.
    pub(super) slow_memory: Option<(u16, u16)>,
}

impl Also {
    pub(super) fn now() -> Also {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: a question with a structure that says how large it is.
        let promise = unsafe {
            let mut all: MEMORYSTATUSEX = std::mem::zeroed();
            all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            (GlobalMemoryStatusEx(&mut all) != 0).then_some(all.ullAvailPageFile)
        };
        Also { most: crate::render::frames::most(), for_screen: crate::render::frames::screen_holds(), promise, reflex: crate::render::reflex::holds(), slow_memory: crate::advice::slow_memory() }
    }
}

/// Each thing, and what helps, the gravest first.
fn causes(f: &Figures, also: &Also) -> Vec<(String, &'static str)> {
    /// The card counts as busy all the time from here on (percent).
    const BUSY: f32 = 93.0;
    /// From here on a frame is hardly longer than the card's work in it.
    const NEARLY: f32 = 80.0;
    /// Held back for so much of a frame, the processor has time left: it is the card that is waited for.
    const HELD: f32 = 0.25;
    let mut all = Vec::new();
    let Some(frame) = f.frame.filter(|&ms| ms > 0.0) else { return all };
    if let Some(left) = also.promise.filter(|&left| left < 2 << 30) {
        all.push((format!("Windows has only {:.1} GB of memory left to give", left as f64 / f64::from(1 << 30)), "Close other programs, or make room for the page file"));
    }
    let most = also.most.filter(|&most| 1000.0 / frame >= 0.95 * most as f32);
    if f.waiting > 0 {
        all.push((format!("Pipelines are being made ({})", f.waiting), "It passes by itself"));
    }
    match (most, f.card) {
        (Some(most), _) if also.for_screen => {
            all.push((format!("The screen's rate: {most} real frames a second"), "A lower frame generation, or \"Stay under the screen's rate\" off"));
        }
        (Some(most), _) => all.push((format!("The limit of {most} frames a second"), "Set a higher limit")),
        (None, Some(busy)) if busy >= BUSY => all.push((format!("The graphics card, busy {busy:.0}%"), "A lower render size or upscaler mode, or less ray tracing")),
        (None, Some(busy)) if busy >= NEARLY && also.reflex.is_some_and(|ms| ms >= HELD * frame) => {
            let held = also.reflex.unwrap_or_default();
            all.push((format!("The graphics card, busy {busy:.0}%: Reflex holds each frame back {held:.0} ms for it"), "A lower render size or upscaler mode, or less ray tracing"));
        }
        (None, Some(busy)) if busy >= NEARLY => {
            all.push((format!("The graphics card and the processor: the card is busy {busy:.0}%"), "A lower render size helps a little, frame generation more"));
        }
        (None, Some(busy)) if f.waiting == 0 => {
            all.push((format!("The processor: the card is busy only {busy:.0}%"), "Frame generation, or fewer programs beside the game; a lower render size will not help"));
        }
        _ => {}
    }
    // (What only stays on the card for later goes as soon as anything needs the room.)
    if let Some([has, may]) = f.card_memory.filter(|&[has, may]| may > 0 && has.saturating_sub(f.card_later) >= may / 100 * 97) {
        let [has, may] = [has, may].map(|n| n as f64 / f64::from(1 << 30));
        all.push((format!("The card's memory is nearly full ({has:.1} of {may:.1} GB)"), "Lower textures, a higher memory limit, or close what else uses the card"));
    }
    if let Some((runs, made_for)) = also.slow_memory {
        all.push((format!("The memory runs at {runs} MT/s and is made for {made_for}"), "Turn on XMP or EXPO in the BIOS"));
    }
    all
}

pub(super) fn page(f: &Figures, also: &Also) -> Page {
    const WIDTH: f32 = 34.0;
    const MARGIN: f32 = 0.9;
    const INSIDE: f32 = WIDTH - 2.0 * MARGIN;
    let mut p = Page::wide(WIDTH);
    p.more(0.35);
    let y = p.more(1.7);
    let rate = f.frame.filter(|&ms| ms > 0.0).map_or("- fps".into(), |ms| format!("{:.0} fps   {ms:.1} ms", 1000.0 / ms));
    p.words([MARGIN, y], [INSIDE, 1.7], "What limits the frames", How::of(VALUE).bold());
    p.words([MARGIN, y], [INSIDE, 1.7], rate, How::of(TEXT).at(Side::Right));
    let causes = causes(f, also);
    if causes.is_empty() {
        let y = p.more(1.45);
        p.words([MARGIN, y], [INSIDE, 1.45], "Not known yet", How::of(QUIET));
    }
    for (what, helps) in causes {
        let y = p.more(1.45);
        p.words([MARGIN, y], [INSIDE, 1.45], what, How::of(TEXT));
        let y = p.more(1.45);
        p.words([MARGIN + 0.8, y], [INSIDE - 0.8, 1.45], helps, How::of(QUIET).em(0.85));
    }
    p.more(0.5);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_is_named() {
        let first = |f: &Figures, also: &Also| causes(f, also).first().map(|(what, _)| what.clone()).unwrap_or_default();
        let f = Figures { frame: Some(20.0), card: Some(98.0), ..Figures::default() };
        assert!(first(&f, &Also::default()).starts_with("The graphics card"));
        assert!(first(&Figures { card: Some(60.0), ..f.clone() }, &Also::default()).starts_with("The processor"));
        assert!(first(&Figures { card: Some(88.0), ..f.clone() }, &Also::default()).starts_with("The graphics card and the processor"));
        let nearly = Figures { card: Some(88.0), ..f.clone() };
        assert!(first(&nearly, &Also { reflex: Some(12.0), ..Also::default() }).starts_with("The graphics card, busy 88%: Reflex holds"));
        assert!(first(&nearly, &Also { reflex: Some(1.0), ..Also::default() }).starts_with("The graphics card and the processor"));
        assert!(first(&f, &Also { most: Some(50), ..Also::default() }).starts_with("The limit of 50"));
        assert!(first(&f, &Also { most: Some(50), for_screen: true, ..Also::default() }).starts_with("The screen's rate: 50"));
        assert!(first(&f, &Also { most: Some(60), ..Also::default() }).starts_with("The graphics card"));
        assert!(first(&f, &Also { promise: Some(1 << 30), ..Also::default() }).starts_with("Windows has only 1.0 GB"));
        let full = Figures { waiting: 3, card_memory: Some([98, 100].map(|n| n << 26)), ..f };
        let all = causes(&full, &Also::default());
        assert_eq!((all.len(), all[0].0.as_str()), (3, "Pipelines are being made (3)"));
        assert_eq!(causes(&Figures { card_later: 2 << 26, ..full }, &Also::default()).len(), 2, "two of the hundred only stay for later");
        // (Without a frame nothing is known.)
        assert!(page(&Figures::default(), &Also::default()).text().contains(&"Not known yet"));
    }
}
