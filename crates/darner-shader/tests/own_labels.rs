//! The rule tables by hash name each program with a label of our own (what the program does),
//! not with the title's name for it (ROADMAP C12). These files are data, outside the
//! translator's identity (`darner_shader::sources()`), so a label changes no cache key.

use std::path::Path;

/// A title program name: a stage prefix (`CS_`, `PS_`, `VS_`), then a capital and a small
/// letter, as in the title's own names. Our constants (`PS_INPUTS`) do not match.
fn title_names(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for at in 0..bytes.len().saturating_sub(4) {
        let starts_word =
            at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
        let prefix = &bytes[at..at + 3];
        if starts_word
            && matches!(prefix, b"CS_" | b"PS_" | b"VS_")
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

#[test]
fn the_pattern_finds_title_names_and_not_our_constants() {
    assert_eq!(title_names("// CS_ExampleBlur (8 x 8)"), ["CS_ExampleBlur"]);
    assert_eq!(title_names("\"0123 PS_Example_1\","), ["PS_Example_1"]);
    assert!(title_names("const PS_INPUTS: usize = 0x24; ABCS_Example").is_empty());
}

#[test]
fn rule_tables_use_our_own_labels() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/emit");
    let mut files: Vec<_> = std::fs::read_dir(src.join("by_hash"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .collect();
    files.push(src.join("sites/table.rs"));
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
        "title program names in the rule tables:\n{}",
        left.join("\n")
    );
}
