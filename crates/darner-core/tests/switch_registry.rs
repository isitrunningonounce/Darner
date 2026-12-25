//! The switch registry check: `docs/environment-variables.md` is the list of `DARNER_*` switches,
//! and this test keeps it and the Rust source in step, both ways.
//!
//! - (a) Every `DARNER_` name the non-test code reads as a whole string literal has a row in the
//!   doc, unless it is in [`EXEMPT`] (build-time names, with a reason) or in [`NOT_YET_DOCUMENTED`].
//! - (b) Every name in the doc is read in the code, unless it is in [`BUILT`] (names the code
//!   builds with `format!`, so no literal holds them).
//! - (c) The ratchet: every name in [`NOT_YET_DOCUMENTED`] must still be read and still be
//!   undocumented. When that stops being true the test says to remove it from the list.
//!
//! **`NOT_YET_DOCUMENTED` may only shrink.** A new switch gets its row in the doc in the PR that
//! adds it; never add a name to the list. Write the row and take the name off instead.
//!
//! A doc name is any `DARNER_` name in the first cell of a table row of the doc, plus the names
//! in the paragraph that lists the dimmed F1 rows (they have no row of their own).
//! The scan reads only whole string literals (`"DARNER_X"`), so a name that only appears in a
//! log text or a comment does not count, and a name that ends in `_` (a prefix) is not a switch.
//! Std only: darner-core has no `walkdir`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const DOC: &str = "docs/environment-variables.md";

/// Read in non-test code, but not a switch of the running layer. Each has its reason.
const EXEMPT: &[(&str, &str)] = &[
    ("DARNER_COMMIT", "build.rs input: the commit the build is made from"),
    ("DARNER_COMMIT_BUILT", "set by the build for the header's text, not read from the user's environment"),
    ("DARNER_BUILD", "set by the build for the header's text, not read from the user's environment"),
];

/// Documented names that no literal holds, because the code builds them. Keep it honest: the
/// test checks that the `format!` that makes them is still where it is said to be.
///
/// `crates/darner-gpu/src/overlay/panels.rs` `var(key)` reads `format!("DARNER_{}", key.to_ascii_uppercase())`
/// for `hud_side` (and for `panel_color`, `panel_corner`, `panel_opacity`, which F1's tables also name
/// as literals), so `DARNER_HUD_SIDE` has no literal of its own.
const BUILT: &[&str] = &["DARNER_HUD_SIDE"];

/// The `format!` patterns that make the [`BUILT`] names, and the file each is in.
const BUILT_PATTERNS: &[(&str, &str)] =
    &[("crates/darner-gpu/src/overlay/panels.rs", "format!(\"DARNER_{}\", key.to_ascii_uppercase())")];

/// Documented names that are read nowhere in `crates/` or `apps/` and are meant to be. A name
/// goes here only with its reason (for example "read by a launcher script only").
const DOCUMENTED_NOT_IN_SOURCE: &[(&str, &str)] = &[
    ("DARNER_DS_SPEAKER", "read by the native program alone (`native/crates/darner-input`)"),
    ("DARNER_DS_SPEAKER_VOLUME", "read by the native program alone (`native/crates/darner-input`)"),
    ("DARNER_PC_CONTROLS", "read by the native program alone (`native/crates/darner-input`)"),
];

/// Names the non-test code reads that have no row in the doc yet. **May only shrink.** To remove
/// a name, write its row in `docs/environment-variables.md` from what its reader does.
/// Sorted.
const NOT_YET_DOCUMENTED: &[&str] = &[
    "DARNER_MENU_CONSOLE",
    "DARNER_MENU_DLSS",
    "DARNER_MENU_FG_TYPE",
    "DARNER_MENU_FPS",
    "DARNER_MENU_FRAMEGEN",
    "DARNER_MENU_PRESET",
    "DARNER_MENU_RES",
    "DARNER_MENU_S_RES",
    "DARNER_NATIVE_OUTPUT",
    "DARNER_NATIVE_SIZE",
    "DARNER_PAINTED_EVERY",
    "DARNER_PIPELINE_WORKERS",
    "DARNER_TEXTURE_ROOM_PERCENT",
];

/// Where a name was seen.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct Usage {
    test: bool,
    other: bool,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// Drops string and char literal contents so braces inside them do not count.
fn strip_literals(line: &str) -> String {
    let mut out = String::new();
    let mut in_str = false;
    let mut prev = ' ';
    for c in line.chars() {
        if c == '"' && prev != '\\' {
            in_str = !in_str;
        } else if !in_str && c != '\'' {
            out.push(c);
        }
        prev = c;
    }
    out
}

/// The whole string literals on one line that are a `DARNER_[A-Z0-9_]+` name (not a prefix that
/// ends in `_`).
fn names_in_line(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find("\"DARNER_") {
        let tail = &rest[at + 1..];
        let end = tail.find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')).unwrap_or(tail.len());
        let name = &tail[..end];
        if tail[end..].starts_with('"') && name.len() > "DARNER_".len() && !name.ends_with('_') {
            found.push(name.to_string());
        }
        rest = &tail["DARNER_".len()..];
    }
    found
}

/// Names in one source file, each with whether that occurrence is test code. Comment-only lines
/// are skipped; `#[cfg(test)]` items count as test code.
fn scan_source(text: &str, test_file: bool) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut pending = false; // saw `#[cfg(test)]`, item not opened yet
    let mut depth = 0i32; // brace depth inside a cfg(test) item
    for line in text.lines() {
        let trimmed = line.trim_start();
        let is_comment = trimmed.starts_with("//");
        let code = strip_literals(line);
        let mut in_test = test_file || pending || depth > 0;
        if !is_comment {
            if trimmed.starts_with("#[cfg(test)]") {
                pending = true;
                in_test = true;
            }
            if pending && !trimmed.starts_with("#[") {
                let opens = code.matches('{').count() as i32;
                let closes = code.matches('}').count() as i32;
                if opens > 0 {
                    depth = opens - closes;
                    pending = false;
                } else if code.trim_end().ends_with(';') {
                    pending = false;
                }
            } else if depth > 0 {
                depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
            }
            for name in names_in_line(line) {
                out.push((name, in_test));
            }
        }
    }
    out
}

fn is_test_file(path: &Path) -> bool {
    let in_tests_dir = path.components().any(|c| matches!(c.as_os_str().to_str(), Some("tests" | "benches")));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    in_tests_dir || stem == "tests" || stem.starts_with("test_") || stem.ends_with("_test") || stem.ends_with("_tests")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn collect(root: &Path) -> BTreeMap<String, Usage> {
    let mut names: BTreeMap<String, Usage> = BTreeMap::new();
    let mut files = Vec::new();
    for dir in ["crates", "apps"] {
        rust_files(&root.join(dir), &mut files);
    }
    for path in files {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let rel = path.strip_prefix(root).unwrap_or(&path);
        // This file holds the names it checks; its own literals prove nothing.
        if rel.ends_with("darner-core/tests/switch_registry.rs") {
            continue;
        }
        for (name, in_test) in scan_source(&text, is_test_file(rel)) {
            let usage = names.entry(name).or_default();
            if in_test {
                usage.test = true;
            } else {
                usage.other = true;
            }
        }
    }
    names
}

/// Every `DARNER_[A-Z0-9_]+` token in `text`.
fn tokens(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("DARNER_") {
        let tail = &rest[at..];
        let end = tail.find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')).unwrap_or(tail.len());
        let name = &tail[..end];
        if name.len() > "DARNER_".len() && !name.ends_with('_') {
            found.push(name.to_string());
        }
        rest = &tail["DARNER_".len()..];
    }
    found
}

/// The documented names: the first cell of each table row that starts with a backticked
/// `DARNER_` name, and the names of the paragraph that lists the dimmed F1 rows.
fn doc_names(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for line in text.lines() {
        if line.starts_with("| `DARNER_") {
            let cell = line.split('|').nth(1).unwrap_or("");
            names.extend(tokens(cell));
        } else if line.starts_with("Rows of the tab shown dimmed") {
            names.extend(tokens(line));
        }
    }
    names
}

fn list(names: &[String]) -> String {
    names.iter().map(|n| format!("    {n}")).collect::<Vec<_>>().join("\n")
}

#[test]
fn every_read_switch_is_documented_and_every_documented_one_is_read() {
    let root = repo_root();
    let code = collect(&root);
    let doc = doc_names(&std::fs::read_to_string(root.join(DOC)).expect("docs/environment-variables.md"));
    let exempt: BTreeSet<&str> = EXEMPT.iter().map(|e| e.0).collect();
    let built: BTreeSet<&str> = BUILT.iter().copied().collect();
    let allowed: BTreeSet<&str> = DOCUMENTED_NOT_IN_SOURCE.iter().map(|e| e.0).collect();
    let owed: BTreeSet<&str> = NOT_YET_DOCUMENTED.iter().copied().collect();

    let mut sorted = NOT_YET_DOCUMENTED.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, NOT_YET_DOCUMENTED, "NOT_YET_DOCUMENTED must be sorted and without repeats");

    // (a) read, so documented
    let undocumented: Vec<String> = code
        .iter()
        .filter(|(name, usage)| usage.other && !doc.contains(*name) && !exempt.contains(name.as_str()) && !owed.contains(name.as_str()))
        .map(|(name, _)| name.clone())
        .collect();

    // (b) documented, so read
    let unread: Vec<String> = doc
        .iter()
        .filter(|name| !code.contains_key(*name) && !built.contains(name.as_str()) && !allowed.contains(name.as_str()))
        .cloned()
        .collect();

    // The `format!` patterns that make the BUILT names are still there.
    let missing_patterns: Vec<String> = BUILT_PATTERNS
        .iter()
        .filter(|(file, pattern)| !std::fs::read_to_string(root.join(file)).is_ok_and(|t| t.contains(pattern)))
        .map(|(file, pattern)| format!("{file}: {pattern}"))
        .collect();

    // (c) the ratchet
    let stale: Vec<String> = NOT_YET_DOCUMENTED
        .iter()
        .filter(|name| doc.contains(**name) || !code.get(**name).is_some_and(|u| u.other))
        .map(|n| (*n).to_owned())
        .collect();

    let mut message = String::new();
    if !undocumented.is_empty() {
        message += &format!(
            "\nread in the code, no row in {DOC} (add a row with its values, default and what it does; \
             do not add it to NOT_YET_DOCUMENTED):\n{}\n",
            list(&undocumented)
        );
    }
    if !unread.is_empty() {
        message += &format!(
            "\ndocumented in {DOC}, but no `\"DARNER_X\"` literal in crates/ or apps/ (remove the row, or, if the \
             code builds the name, put it in BUILT, or list it in DOCUMENTED_NOT_IN_SOURCE with a reason):\n{}\n",
            list(&unread)
        );
    }
    if !missing_patterns.is_empty() {
        message += &format!("\nthe format! that makes the BUILT names moved or went (update BUILT_PATTERNS and BUILT):\n{}\n", missing_patterns.join("\n"));
    }
    if !stale.is_empty() {
        message += &format!("\nin NOT_YET_DOCUMENTED but now documented, or no longer read: remove it from the list:\n{}\n", list(&stale));
    }
    assert!(message.is_empty(), "{message}");
}

#[cfg(test)]
mod collector {
    use super::*;

    #[test]
    fn takes_whole_literals_only() {
        assert_eq!(names_in_line(r#"let v = std::env::var("DARNER_A_B1");"#), ["DARNER_A_B1"]);
        assert!(names_in_line(r#"warn!("DARNER_KEEP is not set")"#).is_empty());
        assert!(names_in_line(r#"let p = "DARNER_PRELOAD_";"#).is_empty());
        assert!(names_in_line(r#"format!("DARNER_{}", k)"#).is_empty());
        assert_eq!(names_in_line(r#"f("DARNER_X", "DARNER_Y")"#), ["DARNER_X", "DARNER_Y"]);
    }

    #[test]
    fn skips_comments_and_marks_cfg_test() {
        let text = "// \"DARNER_C\"\nfn a() { v(\"DARNER_A\") }\n#[cfg(test)]\nmod t {\n    fn b() { v(\"DARNER_B\") }\n}\nfn c() { v(\"DARNER_D\") }\n";
        let got = scan_source(text, false);
        assert_eq!(
            got,
            [("DARNER_A".to_owned(), false), ("DARNER_B".to_owned(), true), ("DARNER_D".to_owned(), false)]
        );
    }

    #[test]
    fn test_files() {
        assert!(is_test_file(Path::new("crates/x/tests/a.rs")));
        assert!(is_test_file(Path::new("crates/x/src/buffer_tests.rs")));
        assert!(!is_test_file(Path::new("crates/x/src/host.rs")));
    }

    #[test]
    fn doc_names_take_the_first_cell_and_the_dimmed_paragraph() {
        let doc = "| `DARNER_A`, `DARNER_B` | `0` | x | uses `DARNER_C` |\nRows of the tab shown dimmed: `DARNER_D`.\n| other | `DARNER_E` |\n";
        let got: Vec<String> = doc_names(doc).into_iter().collect();
        assert_eq!(got, ["DARNER_A", "DARNER_B", "DARNER_D"]);
    }
}
