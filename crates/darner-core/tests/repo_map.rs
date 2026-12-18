//! The repository map check: `MAP.md` names every crate, app, tool, top-level doc and `docs/`
//! page, and names nothing that is gone.
//!
//! - (a) Every folder under `crates/` or `apps/` with a `Cargo.toml`, every entry of `tools/`,
//!   every `docs/*.md` and every top-level `*.md` has a line in the map.
//! - (b) Every path the map names exists, as a folder when it ends in `/`, else as a file.
//!
//! A map line is `- `path`: ...`. The map is free to name other paths too (`shaders/`, the PR
//! template); those are only checked by (b). The test lists every path that fails, so one run
//! shows all of them. Std only: darner-core has no `walkdir`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const MAP: &str = "MAP.md";

fn repo_root() -> PathBuf {
    // crates/darner-core -> workspace root
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// The paths the map names, in the form `- `path`: ...`.
fn mapped_paths(map: &str) -> BTreeSet<String> {
    map.lines()
        .filter_map(|line| line.strip_prefix("- `"))
        .filter_map(|rest| rest.split_once("`:").map(|(path, _)| path.to_string()))
        .collect()
}

/// Names in `dir`, sorted, with `/` added to folders so they read as the map writes them.
fn entries(root: &Path, dir: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = fs::read_dir(root.join(dir))
        .unwrap_or_else(|e| panic!("reading {dir}: {e}"))
        .map(|entry| {
            let entry = entry.expect("directory entry");
            let is_dir = entry.file_type().expect("file type").is_dir();
            (entry.file_name().to_string_lossy().into_owned(), is_dir)
        })
        .collect();
    out.sort();
    out
}

/// What the map must name, found on disk rather than listed here, so a new crate or page is
/// caught without anyone remembering to update this test.
fn required_paths(root: &Path) -> BTreeSet<String> {
    let mut required = BTreeSet::new();
    for dir in ["crates", "apps"] {
        for (name, is_dir) in entries(root, dir) {
            if is_dir && root.join(dir).join(&name).join("Cargo.toml").is_file() {
                required.insert(format!("{dir}/{name}/"));
            }
        }
    }
    for (name, is_dir) in entries(root, "tools") {
        required.insert(if is_dir {
            format!("tools/{name}/")
        } else {
            format!("tools/{name}")
        });
    }
    for (dir, prefix) in [("docs", "docs/"), (".", "")] {
        for (name, is_dir) in entries(root, dir) {
            // The map does not list itself.
            if !is_dir && name.ends_with(".md") && name != MAP {
                required.insert(format!("{prefix}{name}"));
            }
        }
    }
    required
}

#[test]
fn map_names_every_crate_tool_and_doc_and_nothing_missing() {
    let root = repo_root();
    let map = fs::read_to_string(root.join(MAP)).expect("MAP.md at the repository root");
    let mapped = mapped_paths(&map);

    let missing: Vec<String> = required_paths(&root).difference(&mapped).cloned().collect();
    let gone: Vec<String> = mapped
        .iter()
        .filter(|path| match path.strip_suffix('/') {
            Some(dir) => !root.join(dir).is_dir(),
            None => !root.join(path.as_str()).is_file(),
        })
        .cloned()
        .collect();

    let mut problems = Vec::new();
    for path in &missing {
        problems.push(format!(
            "not in MAP.md: {path} (add a line: what it holds and its topics)"
        ));
    }
    for path in &gone {
        problems.push(format!("MAP.md names a path that does not exist: {path}"));
    }
    assert!(
        problems.is_empty(),
        "MAP.md is out of date:\n  {}",
        problems.join("\n  ")
    );
}

#[test]
fn map_lines_are_read_as_paths() {
    let map = "# Map\n- `crates/a/`: What?\n- `README.md`: Why?\nnot a line\n- `x` no colon\n";
    let got: Vec<String> = mapped_paths(map).into_iter().collect();
    assert_eq!(got, ["README.md", "crates/a/"]);
}
