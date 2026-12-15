//! This crate names the title's programs by hash and a label of our own (what the program
//! does), not by the title's name for it (ROADMAP C12).

use std::path::{Path, PathBuf};

/// A title program name: a stage prefix (`CS_`, `PS_`, `VS_`, `GS_`, `MS_`), then a capital
/// and a small letter, as in the title's own names. Our constants (`PS_INPUTS`) do not match.
fn title_names(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for at in 0..bytes.len().saturating_sub(4) {
        let starts_word =
            at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
        let prefix = &bytes[at..at + 3];
        if starts_word
            && matches!(prefix, b"CS_" | b"PS_" | b"VS_" | b"GS_" | b"MS_")
            && bytes[at + 3].is_ascii_uppercase()
            && bytes[at + 4].is_ascii_lowercase()
        {
            let end = bytes[at..]
                .iter()
                .position(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
                .map_or(bytes.len(), |n| at + n);
            found.push(text[at..end].to_string());
        }
    }
    found
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn the_pattern_finds_title_names_and_not_our_constants() {
    assert_eq!(title_names("// GS_ExampleBlur (8 x 8)"), ["GS_ExampleBlur"]);
    assert_eq!(title_names("\"PS_Example_1\","), ["PS_Example_1"]);
    assert!(title_names("const PS_INPUTS: usize = 0x24; ABCS_Example").is_empty());
}

#[test]
fn the_crate_uses_our_own_labels() {
    let mut files = Vec::new();
    rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut left = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        for (n, line) in text.lines().enumerate() {
            for name in title_names(line) {
                left.push(format!("{}:{}: {name}", file.display(), n + 1));
            }
        }
    }
    assert!(
        left.is_empty(),
        "title program names in darner-gpu:\n{}",
        left.join("\n")
    );
}
