//! F1's Online tab (`crate::online`): its rows, what Enter does on each, and
//! `online.ini` beside `settings.ini` (the name and the port to host on).
//!
//! F1 has no text box, so a row that needs text (Join, Name, Say) takes it from
//! the clipboard: copy the host's address or room code, then Enter on JOIN.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use darner_core::i18n::text as t;

/// The rows before the players'.
pub(super) const NAME: usize = 0;
/// Host direct (becomes Leave in a session).
pub(super) const HOST: usize = 1;
/// Host with a room code (shown with no session).
pub(super) const ROOM: usize = 2;
pub(super) const JOIN: usize = 3;
pub(super) const SAY: usize = 4;
/// The first player's row; one a player.
pub(super) const PLAYERS: usize = 5;

struct Config {
    name: String,
    port: u16,
}

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<Config>> {
    CONFIG.lock().unwrap_or_else(|e| e.into_inner())
}

fn file(settings: &Path) -> PathBuf {
    settings.with_file_name("online.ini")
}

/// `name = ...` and `port = ...`; anything else is left out.
pub(super) fn parse(text: &str) -> (String, u16) {
    let mut name = String::from("Player");
    let mut port = darner_mp::DEFAULT_COOP_PORT;
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "name" if !v.trim().is_empty() => name = v.trim().chars().take(12).collect(),
            "port" => port = v.trim().parse().unwrap_or(port),
            _ => {}
        }
    }
    (name, port)
}

fn config(settings: &Path) -> (String, u16) {
    let mut g = lock();
    let c = g.get_or_insert_with(|| {
        let (name, port) = parse(&std::fs::read_to_string(file(settings)).unwrap_or_default());
        Config { name, port }
    });
    (c.name.clone(), c.port)
}

fn save(settings: &Path, name: &str, port: u16) -> Result<(), String> {
    *lock() = Some(Config { name: name.to_owned(), port });
    std::fs::write(file(settings), format!("name = {name}\r\nport = {port}\r\n")).map_err(|e| e.to_string())
}

/// The clipboard's text, one line, trimmed.
fn clipboard() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    // SAFETY: the clipboard is opened and closed here; the handle's memory is read
    // only while locked and up to its NUL.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        let mut out = None;
        if !h.is_null() {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 && n < 4096 {
                    n += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        out.map(|s| s.lines().next().unwrap_or("").trim().to_owned()).filter(|s| !s.is_empty())
    }
}

/// The tab's rows: the fixed ones, then a player each.
pub(super) fn rows() -> impl Iterator<Item = usize> {
    let players = if crate::online::active() { crate::online::players().len() } else { 0 };
    let fixed: &[usize] = if crate::online::active() { &[NAME, HOST, SAY] } else { &[NAME, HOST, ROOM, JOIN] };
    fixed.to_vec().into_iter().chain((0..players).map(|i| PLAYERS + i))
}

pub(super) fn label(row: usize) -> String {
    match row {
        NAME => t("online.name.label").to_owned(),
        HOST if crate::online::active() => t("online.leave.label").to_owned(),
        HOST => t("online.host.label").to_owned(),
        ROOM => t("online.room.label").to_owned(),
        JOIN => t("online.join.label").to_owned(),
        SAY => t("online.say.label").to_owned(),
        i => crate::online::players().get(i - PLAYERS).map_or_else(String::new, |p| p.name.clone()),
    }
}

/// The row's value as shown.
pub(super) fn value(settings: &Path, row: usize) -> String {
    match row {
        NAME => config(settings).0,
        HOST => crate::online::status(),
        ROOM => String::new(),
        JOIN | SAY => t("online.from_clipboard").to_owned(),
        i => crate::online::players().get(i - PLAYERS).map_or_else(String::new, |p| format!("{}% · {:.0}, {:.0}", p.health_pct, p.pos[0], p.pos[1])),
    }
}

/// The row's help, and the notes under it (the chat, on every row).
pub(super) fn about(row: usize) -> (String, Vec<String>) {
    let help = match row {
        NAME => "online.name.about",
        HOST if crate::online::active() => "online.leave.about",
        HOST => "online.host.about",
        ROOM => "online.room.about",
        JOIN => "online.join.about",
        SAY => "online.say.about",
        _ => "online.player.about",
    };
    (t(help).to_owned(), crate::online::chat())
}

/// Enter on a row: what it did, for the menu's note.
pub(super) fn run(settings: &Path, row: usize) -> String {
    let (name, port) = config(settings);
    match row {
        NAME => match clipboard() {
            Some(n) => match save(settings, &n.chars().take(12).collect::<String>(), port) {
                Ok(()) => darner_core::i18n::format("online.done.named", &[&config(settings).0]),
                Err(e) => e,
            },
            None => t("online.done.clipboard_empty").to_owned(),
        },
        HOST if crate::online::active() => {
            crate::online::leave();
            t("online.done.left").to_owned()
        }
        HOST => match crate::online::host(settings, port, &name) {
            Ok(at) => darner_core::i18n::format("online.done.hosting", &[&at]),
            Err(e) => e,
        },
        ROOM => match crate::online::host_room(settings, &name) {
            Ok(()) => t("online.done.room").to_owned(),
            Err(e) => e,
        },
        JOIN => match clipboard() {
            Some(text) => match crate::online::join(settings, &text, &name) {
                Ok(()) => darner_core::i18n::format("online.done.joining", &[&text]),
                Err(e) => e,
            },
            None => t("online.done.clipboard_empty").to_owned(),
        },
        SAY => match clipboard() {
            Some(text) if crate::online::say(&text) => t("online.done.said").to_owned(),
            _ => t("online.done.clipboard_empty").to_owned(),
        },
        i => match crate::online::players().get(i - PLAYERS) {
            Some(p) if crate::online::teleport_to(p.id) => darner_core::i18n::format("online.done.teleporting", &[&p.name]),
            _ => t("online.done.gone").to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_gives_the_name_and_port_and_defaults_otherwise() {
        assert_eq!(parse(""), ("Player".to_owned(), darner_mp::DEFAULT_COOP_PORT));
        assert_eq!(parse("name = Dave\r\nport = 9000\r\n"), ("Dave".to_owned(), 9000));
        assert_eq!(parse("name =   \nport = x"), ("Player".to_owned(), darner_mp::DEFAULT_COOP_PORT));
        assert_eq!(parse("name = abcdefghijklmnopq").0, "abcdefghijkl");
    }

    #[test]
    fn with_no_session_the_tab_offers_name_both_hosts_and_join() {
        crate::online::leave();
        assert_eq!(rows().collect::<Vec<_>>(), [NAME, HOST, ROOM, JOIN]);
    }
}
