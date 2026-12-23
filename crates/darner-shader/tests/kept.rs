//! The numbers kept translations go by (`darner_shader::revision`) were settled for the converter's
//! source as it is now.

use darner_shader::revision;

#[test]
fn the_kept_translations_were_checked_against_this_converter() {
    let kept = include_str!("../kept/converter.txt");
    let mut lines = kept.lines().filter(|l| !l.starts_with('#'));
    let (number, digest) = lines.next().and_then(|l| l.split_once(' ')).expect("`<number> <digest>`");
    assert_eq!(number.parse(), Ok(revision::CONVERTER), "CONVERTER was raised: run `darner shader-prints --kept` once more");
    assert_eq!(
        digest.trim(),
        revision::source_digest(),
        "the converter's source changed. Players keep the translations they have, so name those that \
         come out changed: `darner shader-prints <created-shaders.bin> <new> --against <prints before> \
         --kept crates/darner-shader/kept` (docs/kept-shaders.md)"
    );
}

#[test]
fn the_named_programs_read_back() {
    assert!(revision::parse(include_str!("../kept/programs.txt")).is_some());
}

/// A table left out would change translations under a mark that says nothing did.
#[test]
fn every_table_of_rules_counts() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/emit");
    let tables = std::fs::read_dir(src.join("by_hash")).unwrap().map(|e| e.unwrap().path());
    for path in tables.chain([src.join("sites/table.rs")]) {
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(revision::RULES.contains(&text.as_str()), "{}: not in revision::RULES", path.display());
    }
}
