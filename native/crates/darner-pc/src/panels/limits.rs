//! What limits the frames (F2), and what the player can do about it. From Darner's overlay (`overlay/display.rs`, `advice`).
use super::f1::i18n::{format as tf, text as t};
use super::figures::Figures;
use super::page::*;

/// The catalog keys of what the panel says, each with the number of values its text takes.
mod said {
    pub(super) const TITLE: &str = "limits.title";
    pub(super) const RATE: &str = "limits.rate";
    pub(super) const NO_RATE: &str = "limits.rate.none";
    pub(super) const UNKNOWN: &str = "limits.unknown";
    pub(super) const PROMISE: &str = "limits.memory_left";
    pub(super) const PROMISE_HELP: &str = "limits.memory_left.help";
    pub(super) const PIPELINES: &str = "limits.pipelines";
    pub(super) const PIPELINES_HELP: &str = "limits.pipelines.help";
    pub(super) const SCREEN: &str = "limits.screen_rate";
    pub(super) const SCREEN_HELP: &str = "limits.screen_rate.help";
    pub(super) const LIMIT: &str = "limits.frame_limit";
    pub(super) const LIMIT_HELP: &str = "limits.frame_limit.help";
    pub(super) const CARD: &str = "limits.card";
    pub(super) const CARD_HELP: &str = "limits.card.help";
    pub(super) const REFLEX: &str = "limits.card_reflex";
    pub(super) const BOTH: &str = "limits.card_and_processor";
    pub(super) const BOTH_HELP: &str = "limits.card_and_processor.help";
    pub(super) const PROCESSOR: &str = "limits.processor";
    pub(super) const PROCESSOR_HELP: &str = "limits.processor.help";
    pub(super) const CARD_MEMORY: &str = "limits.card_memory";
    pub(super) const CARD_MEMORY_HELP: &str = "limits.card_memory.help";
    pub(super) const SLOW_MEMORY: &str = "limits.slow_memory";
    pub(super) const SLOW_MEMORY_HELP: &str = "limits.slow_memory.help";
    #[cfg(test)]
    pub(super) const ALL: [(&str, usize); 23] = [(TITLE, 0), (RATE, 2), (NO_RATE, 0), (UNKNOWN, 0), (PROMISE, 1), (PROMISE_HELP, 0), (PIPELINES, 1), (PIPELINES_HELP, 0), (SCREEN, 1), (SCREEN_HELP, 1), (LIMIT, 1), (LIMIT_HELP, 0), (CARD, 1), (CARD_HELP, 0), (REFLEX, 2), (BOTH, 1), (BOTH_HELP, 0), (PROCESSOR, 1), (PROCESSOR_HELP, 0), (CARD_MEMORY, 2), (CARD_MEMORY_HELP, 0), (SLOW_MEMORY, 2), (SLOW_MEMORY_HELP, 0)];
}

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
fn causes(f: &Figures, also: &Also) -> Vec<(String, String)> {
    /// The card counts as busy all the time from here on (percent).
    const BUSY: f32 = 93.0;
    /// From here on a frame is hardly longer than the card's work in it.
    const NEARLY: f32 = 80.0;
    /// Held back for so much of a frame, the processor has time left: it is the card that is waited for.
    const HELD: f32 = 0.25;
    let mut all = Vec::new();
    let Some(frame) = f.frame.filter(|&ms| ms > 0.0) else { return all };
    let help = |key| t(key).to_owned();
    if let Some(left) = also.promise.filter(|&left| left < 2 << 30) {
        all.push((tf(said::PROMISE, &[&format!("{:.1}", left as f64 / f64::from(1 << 30))]), help(said::PROMISE_HELP)));
    }
    let most = also.most.filter(|&most| 1000.0 / frame >= 0.95 * most as f32);
    if f.waiting > 0 {
        all.push((tf(said::PIPELINES, &[&f.waiting]), help(said::PIPELINES_HELP)));
    }
    let percent = |busy: f32| format!("{busy:.0}");
    match (most, f.card) {
        (Some(most), _) if also.for_screen => {
            all.push((tf(said::SCREEN, &[&most]), tf(said::SCREEN_HELP, &[&t("setting.stay_under_screen.label")])));
        }
        (Some(most), _) => all.push((tf(said::LIMIT, &[&most]), help(said::LIMIT_HELP))),
        (None, Some(busy)) if busy >= BUSY => all.push((tf(said::CARD, &[&percent(busy)]), help(said::CARD_HELP))),
        (None, Some(busy)) if busy >= NEARLY && also.reflex.is_some_and(|ms| ms >= HELD * frame) => {
            let held = format!("{:.0}", also.reflex.unwrap_or_default());
            all.push((tf(said::REFLEX, &[&percent(busy), &held]), help(said::CARD_HELP)));
        }
        (None, Some(busy)) if busy >= NEARLY => {
            all.push((tf(said::BOTH, &[&percent(busy)]), help(said::BOTH_HELP)));
        }
        (None, Some(busy)) if f.waiting == 0 => {
            all.push((tf(said::PROCESSOR, &[&percent(busy)]), help(said::PROCESSOR_HELP)));
        }
        _ => {}
    }
    // (What only stays on the card for later goes as soon as anything needs the room.)
    if let Some([has, may]) = f.card_memory.filter(|&[has, may]| may > 0 && has.saturating_sub(f.card_later) >= may / 100 * 97) {
        let [has, may] = [has, may].map(|n| format!("{:.1}", n as f64 / f64::from(1 << 30)));
        all.push((tf(said::CARD_MEMORY, &[&has, &may]), help(said::CARD_MEMORY_HELP)));
    }
    if let Some((runs, made_for)) = also.slow_memory {
        all.push((tf(said::SLOW_MEMORY, &[&runs, &made_for]), help(said::SLOW_MEMORY_HELP)));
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
    let rate = f.frame.filter(|&ms| ms > 0.0).map_or_else(
        || t(said::NO_RATE).to_owned(),
        |ms| tf(said::RATE, &[&format!("{:.0}", 1000.0 / ms), &format!("{ms:.1}")]),
    );
    p.words([MARGIN, y], [INSIDE, 1.7], t(said::TITLE), How::of(VALUE).bold());
    p.words([MARGIN, y], [INSIDE, 1.7], rate, How::of(TEXT).at(Side::Right));
    let causes = causes(f, also);
    if causes.is_empty() {
        let y = p.more(1.45);
        p.words([MARGIN, y], [INSIDE, 1.45], t(said::UNKNOWN), How::of(QUIET));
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
    fn what_the_panel_says_is_in_the_catalog_with_its_values() {
        for (key, values) in said::ALL {
            let text = crate::panels::f1::i18n::lookup(key).unwrap_or_else(|| panic!("{key} is not in the catalog"));
            for at in 0..=values {
                assert_eq!(text.contains(&format!("{{{at}}}")), at < values, "{key}: {text}");
            }
        }
    }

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
