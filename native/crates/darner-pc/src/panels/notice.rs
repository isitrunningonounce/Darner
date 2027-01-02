//! Words that come over the picture by themselves for a few seconds: an achievement, a picture taken.
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::f1::i18n;
use super::page::*;
use super::{Event, lock, tell};

/// How long each is seen.
const STAYS: Duration = Duration::from_secs(6);
/// How long one is seen that says why the game may not go on: it can come while somebody waits for the game to begin and looks away.
const LASTS: Duration = Duration::from_secs(40);
/// How long what a key just did is seen.
const BRIEF: Duration = Duration::from_millis(1800);
/// So many may wait; what comes then is only in the log.
const MOST: usize = 16;

/// A text of the catalog that is put into the player's language when it is read.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Said {
    key: &'static str,
    args: Vec<String>,
    /// Places that are themselves texts of the catalog.
    keys: Vec<(usize, &'static str)>,
}

impl Said {
    pub(crate) fn new(key: &'static str) -> Said {
        Said { key, args: Vec::new(), keys: Vec::new() }
    }

    /// With what stands in the next of its places.
    pub(crate) fn with(mut self, arg: impl ToString) -> Said {
        self.args.push(arg.to_string());
        self
    }

    /// With a text of the catalog in the next of its places.
    pub(crate) fn with_key(mut self, key: &'static str) -> Said {
        self.keys.push((self.args.len(), key));
        self.with("")
    }

    pub(crate) fn words(&self) -> String {
        let mut args: Vec<&dyn std::fmt::Display> = self.args.iter().map(|arg| arg as &dyn std::fmt::Display).collect();
        let looked_up: Vec<(usize, String)> = self.keys.iter().map(|&(at, key)| (at, i18n::text(key).to_owned())).collect();
        for (at, words) in &looked_up {
            args[*at] = words;
        }
        i18n::format(self.key, &args)
    }
}

/// What one says: a line in small letters, and what it is about.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Notice {
    /// (Nothing: only the text, and for a shorter time.)
    head: String,
    text: String,
    stays: Duration,
    /// Heading and text of the catalog. They are read when the notice is seen: one may come before the menu's language is known.
    said: Option<[Said; 2]>,
}

static WAITING: Mutex<VecDeque<Notice>> = Mutex::new(VecDeque::new());
static AT_ONCE: Mutex<Option<Notice>> = Mutex::new(None);

/// Shows it as soon as those before it have been seen. From any thread; it does not wait.
pub(crate) fn show(head: impl Into<String>, text: impl Into<String>) {
    put(Notice { head: head.into(), text: text.into(), stays: STAYS, said: None });
}

/// The same for what may keep the game from going on: it is seen for longer.
pub(crate) fn lasting(head: impl Into<String>, text: impl Into<String>) {
    put(Notice { head: head.into(), text: text.into(), stays: LASTS, said: None });
}

/// [`show`] in the player's language.
pub(crate) fn show_said(head: Said, text: Said) {
    put(Notice { head: String::new(), text: String::new(), stays: STAYS, said: Some([head, text]) });
}

/// [`lasting`] in the player's language.
pub(crate) fn lasting_said(head: Said, text: Said) {
    put(Notice { head: String::new(), text: String::new(), stays: LASTS, said: Some([head, text]) });
}

/// A notice of words that are put together (heading, text). `words` is asked in English for the log and again for the screen.
pub(crate) fn made(lasts: bool, words: impl Fn() -> [String; 2]) {
    let [head, text] = darner_core::i18n::in_english(&words);
    tracing::info!("notice: {head}: {text}");
    let [head, text] = words();
    queue(Notice { head, text, stays: if lasts { LASTS } else { STAYS }, said: None });
}

/// Whether one waits to be seen. (One may come before there is anybody to show it.)
pub(super) fn waits() -> bool {
    !lock(&WAITING).is_empty()
}

fn put(notice: Notice) {
    match &notice.said {
        // (The log is in English whatever language is shown.)
        Some([head, text]) => darner_core::i18n::in_english(|| tracing::info!("notice: {}: {}", head.words(), text.words())),
        None => tracing::info!("notice: {}: {}", notice.head, notice.text),
    }
    queue(notice);
}

fn queue(notice: Notice) {
    let mut waiting = lock(&WAITING);
    if waiting.len() < MOST {
        waiting.push_back(notice);
        drop(waiting);
        tell(Event::Changed);
    }
}

/// Shows what a key just did, at once and in the place of what is seen: that comes again afterwards, unless it was one of these.
pub(crate) fn brief(text: &str) {
    tracing::info!("notice: {text}");
    at_once(text.into());
}

/// [`brief`] in the player's language.
pub(crate) fn brief_said(said: Said) {
    darner_core::i18n::in_english(|| tracing::info!("notice: {}", said.words()));
    at_once(said.words());
}

fn at_once(text: String) {
    *lock(&AT_ONCE) = Some(Notice { head: String::new(), text, stays: BRIEF, said: None });
    tell(Event::Changed);
}

/// The one that is seen, and until when.
#[derive(Default)]
pub(super) struct Notices {
    now: Option<(Notice, Instant)>,
}

impl Notices {
    pub(super) fn until(&self) -> Option<Instant> {
        self.now.as_ref().map(|&(_, until)| until)
    }

    /// Goes on to the next one when it is time. Whether another is seen now, or none any more.
    pub(super) fn turn(&mut self, now: Instant) -> bool {
        let at_once = lock(&AT_ONCE).take();
        let mut waiting = lock(&WAITING);
        if let Some(brief) = at_once {
            self.interrupt(brief, &mut waiting, now);
            return true;
        }
        self.turn_with(&mut waiting, now)
    }

    fn interrupt(&mut self, brief: Notice, waiting: &mut VecDeque<Notice>, now: Instant) {
        if let Some((seen, until)) = self.now.replace((brief, now + BRIEF))
            && !seen.head.is_empty()
            && now < until
        {
            waiting.push_front(seen);
        }
    }

    fn turn_with(&mut self, waiting: &mut VecDeque<Notice>, now: Instant) -> bool {
        if self.until().is_some_and(|until| now < until) {
            return false;
        }
        let before = self.now.take().is_some();
        self.now = waiting.pop_front().map(|mut notice| {
            if let Some([head, text]) = notice.said.take() {
                (notice.head, notice.text) = (head.words(), text.words());
            }
            let until = now + notice.stays;
            (notice, until)
        });
        before || self.now.is_some()
    }

    pub(super) fn page(&self) -> Option<Page> {
        const MARGIN: f32 = 1.0;
        let (notice, _) = self.now.as_ref()?;
        let letters = notice.text.chars().count().max(notice.head.chars().count()) as f32;
        let wide = (0.62 * letters + 2.0 * MARGIN).clamp(16.0, 44.0);
        let mut p = Page::wide(wide);
        p.more(0.5);
        if !notice.head.is_empty() {
            let y = p.more(1.4);
            p.words([MARGIN, y], [wide - 2.0 * MARGIN, 1.4], &*notice.head, How::of(VALUE).em(0.85).bold());
        }
        let y = p.more(1.7);
        p.words([MARGIN, y], [wide - 2.0 * MARGIN, 1.7], &*notice.text, How::of(TEXT).bold());
        p.more(0.5);
        p.fill([0.0, 0.0], [0.24, p.size[1]], ACCENT);
        Some(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_after_the_other_each_for_its_time() {
        let of = |text: &str| Notice { head: "head".into(), text: text.into(), stays: STAYS, said: None };
        let mut waiting = VecDeque::from([of("first"), of("second")]);
        let (mut notices, t) = (Notices::default(), Instant::now());
        assert!(notices.page().is_none());
        assert!(notices.turn_with(&mut waiting, t));
        assert_eq!(notices.page().unwrap().text(), ["head", "first"]);
        assert!(!notices.turn_with(&mut waiting, t + STAYS / 2));
        assert!(notices.turn_with(&mut waiting, t + STAYS));
        assert_eq!(notices.page().unwrap().text(), ["head", "second"]);
        assert!(notices.turn_with(&mut waiting, t + 2 * STAYS));
        assert!(notices.page().is_none() && !notices.turn_with(&mut waiting, t + 3 * STAYS));
        // One that matters more is still there when others would be gone.
        waiting.push_back(Notice { stays: LASTS, ..of("third") });
        assert!(notices.turn_with(&mut waiting, t + 4 * STAYS));
        assert!(!notices.turn_with(&mut waiting, t + 6 * STAYS) && notices.page().unwrap().text() == ["head", "third"]);
        assert!(notices.turn_with(&mut waiting, t + 4 * STAYS + LASTS) && notices.page().is_none());
    }

    #[test]
    fn a_notice_of_the_catalog_is_read_when_it_is_seen() {
        let said = [Said::new("notice.memory"), Said::new("notice.memory.slow").with(4800).with(6000)];
        let mut waiting = VecDeque::from([Notice { head: String::new(), text: String::new(), stays: STAYS, said: Some(said) }]);
        let mut notices = Notices::default();
        assert!(notices.turn_with(&mut waiting, Instant::now()));
        assert_eq!(notices.page().unwrap().text(), ["Memory", "It runs at 4800 MT/s and is made for 6000: XMP or EXPO is off in the BIOS."]);
    }

    #[test]
    fn what_a_key_did_is_seen_at_once_and_the_last_of_it_only() {
        let of = |head: &str, text: &str| Notice { head: head.into(), text: text.into(), stays: if head.is_empty() { BRIEF } else { STAYS }, said: None };
        let mut waiting = VecDeque::from([of("head", "first")]);
        let (mut notices, t) = (Notices::default(), Instant::now());
        notices.turn_with(&mut waiting, t);
        notices.interrupt(of("", "on"), &mut waiting, t + STAYS / 2);
        notices.interrupt(of("", "off"), &mut waiting, t + STAYS / 2);
        assert_eq!(notices.page().unwrap().text(), ["off"]);
        assert!(!notices.turn_with(&mut waiting, t + STAYS / 2 + BRIEF / 2));
        assert!(notices.turn_with(&mut waiting, t + STAYS / 2 + BRIEF));
        assert_eq!(notices.page().unwrap().text(), ["head", "first"]);
    }
}
