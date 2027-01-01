//! `docs/all_settings.ini`: every setting that can stand in a file, with what it takes and what it is as it comes. Made here from the rows themselves,
//! so that it cannot fall behind them. After a change: `DARNER_TEST_WRITE_DOCS=1 cargo test -p darner-pc --lib the_list_of_all_settings`.
use super::base::core::i18n;
use super::extra::{self, STARTS, Store};
use std::fmt::Write as _;

const HEAD: &str = "\
; The settings of F1 that are kept in a file, with the values it takes and the one it has as it comes.
;
; This is a list to look things up in. Do not put it in place of a file of yours: change what you want in F1, or
; put single lines into the file named above them while the game is closed. The files are in
; %LOCALAPPDATA%\\darner\\data\\<title>\\ (F1's Zip logs has them too). A line that is not there counts as the default.
; What an environment variable does is in environment-variables.md.
; Not in this list: DLSS 5's own rows, the trainer's, and the keys (truekeys.ini).
";

/// `text` as lines of a comment, at most 110 letters wide.
fn comment(out: &mut String, text: &str) {
    for line in text.lines() {
        let mut width = 0;
        for word in line.split_whitespace() {
            if width > 0 && width + 1 + word.chars().count() <= 110 {
                out.push(' ');
                width += 1;
            } else {
                out.push_str(if out.ends_with('\n') { "; " } else { "\n; " });
                width = 0;
            }
            out.push_str(word);
            width += word.chars().count();
        }
        out.push('\n');
    }
}

fn text() -> String {
    let english = |key: &str| i18n::lookup(key).map_or_else(|| key.to_owned(), str::to_owned);
    let mut out = String::from(HEAD);
    out.push_str("\n;;;;;;;;;; settings.ini ;;;;;;;;;;\n\n");
    out.push_str(&crate::settings::usual_file());
    for (store, file) in [(Store::Menu, "menu_style.ini"), (Store::Controls, "controls.ini")] {
        let _ = write!(out, "\n;;;;;;;;;; {file} ;;;;;;;;;;\n");
        for o in STARTS.iter().filter(|o| o.store == store && super::base::ready::start(o.key) && o.key != "compare") {
            // (No file keeps what is compared.)
            let label = english(&format!("look.start.{}.label", o.key));
            let about = i18n::lookup(&format!("look.start.{}.about", o.key)).unwrap_or_default();
            let word = |&(kept, name): &(&str, &str)| {
                let name = english(name);
                match kept {
                    "" => format!("(no line: {name})"),
                    _ if kept.eq_ignore_ascii_case(&name) => kept.to_owned(),
                    _ => format!("{kept} ({name})"),
                }
            };
            let usual = o.values[extra::default_of(o)];
            out.push('\n');
            comment(&mut out, &format!("{label}. {about}"));
            comment(&mut out, &format!("Values: {}. Default: {}.", o.values.iter().map(word).collect::<Vec<_>>().join(", "), word(&usual)));
            let _ = writeln!(out, "{}{} = {}", if usual.0.is_empty() { ";" } else { "" }, o.key, usual.0);
        }
    }
    out
}

#[test]
fn the_list_of_all_settings_is_what_the_rows_say() {
    let at = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/all_settings.ini");
    let now = i18n::in_english(text);
    if std::env::var_os("DARNER_TEST_WRITE_DOCS").is_some() {
        std::fs::write(&at, &now).unwrap();
    }
    let kept = std::fs::read_to_string(&at).unwrap_or_default().replace("\r\n", "\n");
    let differs = now.lines().zip(kept.lines()).find(|(a, b)| a != b);
    assert!(kept == now, "docs/all_settings.ini is out of date (DARNER_TEST_WRITE_DOCS=1 writes it): {differs:?}");
}
