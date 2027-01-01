//! What the launcher says in place of the menu's texts: no game runs yet, so nothing in it waits for a start, and nothing takes effect at once.
use std::collections::HashMap;
use std::sync::Mutex;

use darner_core::i18n;

use crate::panels::lock;

/// The sentences, in every language, that say when a change takes effect.
const WHEN: &str = include_str!("when.txt");

/// Texts that speak of a running game or of where a change is kept, and of nothing else.
const UNSAID: &[&str] = &[
    "look.console.next",
    "look.bind.saved",
    "look.bind.saved_truekeys",
    "look.padbind.saved",
    "look.padbind.while_menu",
    "look.padmap.saved",
    "look.share.effect",
    "look.pending_restart",
    "look.start.pause_entries.changed",
    "menu.status.no_hooks",
    "menu.status.this_run",
    "menu.effect.now",
    "menu.effect.reset",
    "menu.effect.start",
    "share.restart",
];

/// The launcher's text for `key`, where it is not the menu's.
pub(super) fn of(key: &str) -> Option<&'static str> {
    if !super::on() || key.starts_with("launcher.") {
        return None;
    }
    if UNSAID.contains(&key) {
        return Some("");
    }
    static KEPT: Mutex<Option<HashMap<(&'static str, String), Option<&'static str>>>> = Mutex::new(None);
    *lock(&KEPT).get_or_insert_default().entry((i18n::language(), key.to_owned())).or_insert_with(|| {
        let own = i18n::plain(&format!("launcher.{key}"));
        own.or_else(|| {
            let text = i18n::plain(key)?;
            let less = without_when(text);
            calm(i18n::language(), less.as_deref().unwrap_or(text)).or(less).map(|text| &*Box::leak(text.into_boxed_str()))
        })
    })
}

/// `text` without the sentences of [`WHEN`]; none if it has none of them.
fn without_when(text: &str) -> Option<String> {
    let mut left = String::new();
    let (mut rest, mut dropped, mut begins) = (text, false, false);
    while !rest.is_empty() {
        let (sentence, after) = rest.split_at(end_of(rest));
        rest = after;
        if WHEN.lines().any(|line| line == sentence.trim()) {
            (dropped, begins) = (true, true);
            continue;
        }
        let mut letters = sentence.chars();
        match letters.next().filter(|_| std::mem::take(&mut begins)) {
            Some(first) => left.extend(first.to_uppercase().chain(letters)),
            None => left.push_str(sentence),
        }
    }
    let left = left.trim_end();
    dropped.then(|| match left.chars().last() {
        Some(';') => format!("{}.", left[..left.len() - 1].trim_end()),
        Some(last @ '；') => format!("{}。", &left[..left.len() - last.len_utf8()]),
        _ => left.to_owned(),
    })
}

/// Names and short forms that keep their letters in [`calm`], as they are written.
const NAMES: &[&str] = &[
    "FPS", "GPU", "CPU", "VRAM", "RAM", "DLSS", "DLAA", "FSR", "XeSS", "HDR", "HUD", "MFG", "RTX", "AMD", "NVIDIA", "Intel", "NVAPI", "CVV", "ReBAR", "TV", "PC", "UI", "AI", "BIOS",
    "XMP", "EXPO", "FG", "RT", "RR", "NIS", "CAS", "VSync", "FreeSync", "DualSense", "Windows", "Darner", "Steam", "Series", "Xbox", "MB", "GB", "MT", "SWAT", "USB", "KI", "GTX",
];

/// A text that is all capitals written as any other; none if it is not, or if its language has nouns that would lose theirs.
fn calm(language: &str, text: &str) -> Option<String> {
    let loud = text.chars().filter(|c| c.is_uppercase()).count();
    if loud < 4 || text.chars().any(char::is_lowercase) || matches!(language, "de" | "tr") || text.split(|c: char| !c.is_alphanumeric()).all(|word| name(word).is_some()) {
        return None;
    }
    let (mut out, mut word, mut begins, mut quoted) = (String::new(), String::new(), true, false);
    for letter in text.chars().chain(['\0']) {
        if letter.is_alphanumeric() {
            word.push(letter);
            continue;
        }
        if !word.is_empty() {
            match name(&word).filter(|_| !quoted) {
                Some(name) => out.push_str(name),
                // (F1, 4K, INT8; and the consoles' letters.)
                None if word.chars().any(|c| c.is_ascii_digit()) || word == "X" || word == "S" && !quoted => out.push_str(&word),
                None if begins => out.extend(word.chars().take(1).chain(word.to_lowercase().chars().skip(1))),
                None => out.push_str(&word.to_lowercase()),
            }
            word.clear();
            begins = false;
        }
        begins |= matches!(letter, '.' | '!' | '?');
        quoted = matches!(letter, '\'' | '’');
        if letter != '\0' {
            out.push(letter);
        }
    }
    Some(out)
}

/// The one of [`NAMES`] that `word` is, whatever its letters.
fn name(word: &str) -> Option<&'static str> {
    NAMES.iter().copied().find(|name| name.eq_ignore_ascii_case(word))
}

/// Where the first sentence (or a part of one before a semicolon) ends, with the space after it.
fn end_of(text: &str) -> usize {
    let mut all = text.char_indices().peekable();
    while let Some((at, letter)) = all.next() {
        let next = all.peek().map(|&(_, next)| next);
        if matches!(letter, '。' | '！' | '？' | '；') || matches!(letter, '.' | '!' | '?' | ';') && next.is_some_and(char::is_whitespace) {
            let end = at + letter.len_utf8();
            return text[end..].find(|c: char| !c.is_whitespace()).map_or(text.len(), |space| end + space);
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_says_when_is_left_out() {
        assert_eq!(without_when("Less of it. Applies at once."), Some("Less of it.".into()));
        assert_eq!(without_when("Off by default; takes effect at the next start."), Some("Off by default.".into()));
        assert_eq!(without_when("More people. Applies at once to the people who come next; nobody goes."), Some("More people. Nobody goes.".into()));
        assert_eq!(without_when("更少。立即生效。"), Some("更少。".into()));
        assert_eq!(without_when("At 1.5 it is right. Applies to all."), None);
        assert_eq!(without_when("Applies at once."), Some(String::new()));
    }

    #[test]
    fn capitals_are_calmed() {
        let of = |text| calm("en", text);
        assert_eq!(of("WHAT LIMITS FPS").as_deref(), Some("What limits FPS"));
        assert_eq!(of("OFF (SOLID)").as_deref(), Some("Off (solid)"));
        assert_eq!(of("THE GAME'S CARD (SERIES X OR S). F2 TURNS IT ON.").as_deref(), Some("The game's card (Series X or S). F2 turns it on."));
        assert_eq!(calm("fr", "L'IMAGE ÉTIRÉE DU PC").as_deref(), Some("L'image étirée du PC"));
        assert_eq!((of("DLSS"), of("Off: DLSS FSR"), of("2X"), calm("de", "WAS DIE FPS BREMST")), (None, None, None, None));
    }

    /// Of what a player reads beside a setting nothing speaks of a restart or of the next start any more.
    #[test]
    fn no_setting_speaks_of_a_restart() {
        for key in include_str!("../../../../../../locales/en.json").lines().filter_map(|line| line.trim().strip_prefix('"')?.split_once("\": ")).map(|(key, _)| key) {
            if !key.contains(".about") || !(key.starts_with("look.start.") || key.starts_with("setting.")) {
                continue;
            }
            let Some(text) = i18n::in_english(|| i18n::plain(&format!("launcher.{key}")).or_else(|| i18n::plain(key))) else { continue };
            let text = without_when(text).unwrap_or_else(|| text.to_owned()).to_lowercase();
            for word in ["restart", "takes effect", "applies at once", "changes at once", "without restarting"] {
                assert!(!text.contains(word), "{key}: {text}");
            }
        }
    }
}
