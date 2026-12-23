//! In-process display language. Protocol text and saved option values are kept in English.

use std::borrow::Cow;
use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const LANGUAGE: &str = "LARP_LANGUAGE";

struct Catalog {
    tag: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    messages: &'static [(&'static str, &'static str)],
}

impl Catalog {
    fn message(&self, key: &str) -> Option<&'static str> {
        let index = self.messages.binary_search_by_key(&key, |&(key, _)| key).ok()?;
        Some(self.messages[index].1)
    }
}

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

const UNSET: usize = usize::MAX;
static SELECTED: AtomicUsize = AtomicUsize::new(UNSET);

fn find_index(tag: &str) -> Option<usize> {
    let tag = tag.trim().split(['.', '@']).next().unwrap_or_default();
    let tag = if tag.contains('_') { Cow::Owned(tag.replace('_', "-")) } else { Cow::Borrowed(tag) };
    let mut candidate = tag.as_ref();
    loop {
        if let Some(index) = CATALOGS
            .iter()
            .position(|locale| {
                locale.tag.eq_ignore_ascii_case(candidate)
                    || locale.aliases.iter().any(|alias| alias.eq_ignore_ascii_case(candidate))
            })
        {
            return Some(index);
        }
        (candidate, _) = candidate.rsplit_once('-')?;
    }
}

pub fn languages() -> impl Iterator<Item = (&'static str, &'static str)> {
    CATALOGS.iter().map(|locale| (locale.tag, locale.name))
}

pub fn language_tag(tag: &str) -> Option<&'static str> {
    find_index(tag).map(|idx| CATALOGS[idx].tag)
}

pub fn language_name(tag: &str) -> Option<&'static str> {
    find_index(tag).map(|idx| CATALOGS[idx].name)
}

fn select_index<T: AsRef<str>>(
    explicit: Option<&str>,
    env: Option<&str>,
    system: impl IntoIterator<Item = T>,
) -> usize {
    fn non_empty(s: Option<&str>) -> Option<&str> {
        s.map(str::trim).filter(|tag| !tag.is_empty())
    }
    let idx = match non_empty(explicit).or_else(|| non_empty(env)) {
        Some(tag) if !tag.eq_ignore_ascii_case("auto") && !tag.eq_ignore_ascii_case("system") => find_index(tag),
        _ => system.into_iter().find_map(|tag| find_index(tag.as_ref())),
    };
    idx.unwrap_or(ENGLISH)
}

pub fn initialize(explicit: Option<&str>) {
    let specified = explicit.map(str::trim).filter(|tag| !tag.is_empty());
    let env = specified.is_none().then(|| std::env::var(LANGUAGE).ok()).flatten();
    let system = std::iter::once_with(system_languages).flatten();
    let idx = select_index(specified, env.as_deref(), system);
    SELECTED.store(idx, Ordering::Release);
}

/// Switches the active language at runtime (for example from the F10 settings menu).
/// Passing `None`, `"auto"`, or `"system"` falls back to the OS language.
pub fn set_language(tag: Option<&str>) {
    let idx = match tag.map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) if !t.eq_ignore_ascii_case("auto") && !t.eq_ignore_ascii_case("system") => {
            find_index(t).unwrap_or(ENGLISH)
        }
        _ => system_languages().into_iter().find_map(|t| find_index(&t)).unwrap_or(ENGLISH),
    };
    SELECTED.store(idx, Ordering::Release);
}

#[cfg(windows)]
fn system_languages() -> Vec<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserPreferredUILanguages(flags: u32, count: *mut u32, names: *mut u16, size: *mut u32) -> i32;
    }

    const MUI_LANGUAGE_NAME: u32 = 8;
    let (mut count, mut size) = (0, 0);
    // SAFETY: a null buffer queries the required count of UTF-16 units.
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut size) } == 0 {
        return Vec::new();
    }
    let mut names = vec![0; size as usize];
    // SAFETY: the UTF-16 output buffer contains size units.
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, names.as_mut_ptr(), &mut size) } == 0 {
        return Vec::new();
    }
    names
        .split(|&unit| unit == 0)
        .take_while(|tag| !tag.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

#[cfg(not(windows))]
fn system_languages() -> Vec<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok().filter(|tag| !tag.is_empty()))
        .into_iter()
        .collect()
}

thread_local! {
    /// Whether this thread reads English whatever language is shown ([`in_english`]).
    static IN_ENGLISH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What `f` gives with every text it asks for in English, on this thread alone.
/// The language shown stays as it is.
pub fn in_english<R>(f: impl FnOnce() -> R) -> R {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            IN_ENGLISH.set(self.0);
        }
    }
    let _back = Back(IN_ENGLISH.replace(true));
    f()
}

fn current_catalog() -> &'static Catalog {
    if IN_ENGLISH.get() {
        return &CATALOGS[ENGLISH];
    }
    let idx = SELECTED.load(Ordering::Acquire);
    if idx < CATALOGS.len() {
        &CATALOGS[idx]
    } else {
        &CATALOGS[ENGLISH]
    }
}

pub fn language() -> &'static str {
    current_catalog().tag
}

pub fn lookup(key: &str) -> Option<&'static str> {
    lookup_in(current_catalog(), key)
}

pub fn text(key: &str) -> &str {
    lookup(key).unwrap_or(key)
}

fn lookup_in(selected: &'static Catalog, key: &str) -> Option<&'static str> {
    selected.message(key).or_else(|| CATALOGS[ENGLISH].message(key))
}

fn format_template(mut message: &str, args: &[&dyn Display]) -> String {
    use std::fmt::Write;

    let mut out = String::with_capacity(message.len());
    while let Some((before, rest)) = message.split_once('{') {
        out.push_str(before);
        if let Some((index, after)) = rest.split_once('}')
            && let Ok(index) = index.parse::<usize>()
            && let Some(value) = args.get(index)
        {
            write!(out, "{value}").unwrap();
            message = after;
        } else {
            out.push('{');
            message = rest;
        }
    }
    out.push_str(message);
    out
}

pub fn format(key: &str, args: &[&dyn Display]) -> String {
    format_template(text(key), args)
}

/// Terminal / overlay column width of a single Unicode scalar value:
/// 2 for CJK / full-width characters, 1 for ASCII and European Latin.
pub fn char_width(c: char) -> usize {
    let cp = c as u32;
    if matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3040..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFD
    ) {
        2
    } else {
        1
    }
}

/// Total overlay column width of `text`.
pub fn display_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}
