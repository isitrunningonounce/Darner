//! What runs of the game usually draw with (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! A start makes what this PC drew with before ([`super::ahead`]). What a run draws with for the first time comes from disk in the middle of play, and
//! waits at the lock of Windows' file when that is just being written. But other runs have been there before: this program carries the names of what
//! those drew with whose lists were there when it was built (`DARNER_NATIVE_USUAL`), first what most of them have.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use super::ahead::{Wanted, name_of};
use super::compiled::Name;
use super::created;

/// The names, sixteen bytes each. A build may have none.
const NAMES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/usual.bin"));

/// The pipelines of `lists` that have these names, but for those of `before`; in the names' order.
pub(super) fn wanted(lists: &[PathBuf], before: &[Wanted]) -> Vec<Wanted> {
    named(NAMES, lists, before)
}

fn named(names: &[u8], lists: &[PathBuf], before: &[Wanted]) -> Vec<Wanted> {
    let had: HashSet<Name> = before.iter().map(|(of, quad)| name_of(of, *quad)).collect();
    let names = names.as_chunks::<16>().0.iter().map(|n| Name::from_le_bytes(*n)).enumerate();
    let mut left: HashMap<Name, usize> = names.filter(|(_, name)| !had.contains(name)).map(|(at, name)| (name, at)).collect();
    let mut found = Vec::new();
    for list in lists {
        if left.is_empty() {
            break;
        }
        for of in created::pipelines(list).unwrap_or_default() {
            // (The quad mask is of no account for what does not draw.)
            for quad in [false, true].into_iter().take(1 + usize::from(of.graphics.is_some())) {
                if let Some(at) = left.remove(&name_of(&of, quad)) {
                    found.push((at, (of.clone(), quad)));
                }
            }
        }
    }
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::ahead::tests::{compute, drew, of, pair};
    use crate::render::compiled::tests::folder;

    #[test]
    fn what_runs_usually_draw_with_is_found_in_the_lists_in_its_order() {
        let at = folder("usual");
        std::fs::create_dir_all(&at).unwrap();
        let write = |file: &str, all: &[Vec<u8>]| {
            let records = all.iter().flat_map(|r| [&(r.len() as u32).to_le_bytes()[..], r].concat());
            std::fs::write(at.join(file), created::TAG.iter().copied().chain(records).collect::<Vec<u8>>()).unwrap();
            at.join(file)
        };
        let lists = [write("a", &[compute(7), pair(1, 2), pair(3, 4)]), at.join("none"), write("b", &[pair(1, 2), compute(8), compute(9)])];
        let usual = [(compute(8), false), (pair(1, 2), true), (compute(5), false), (pair(3, 4), false), (compute(7), false)];
        let names: Vec<u8> = usual.iter().flat_map(|(w, quad)| name_of(&of(w), *quad).to_le_bytes()).collect();
        let hashes = |all: Vec<Wanted>| all.iter().map(|(p, quad)| (p.compute.or(p.vertex).unwrap(), *quad)).collect::<Vec<_>>();
        assert_eq!(hashes(named(&names, &lists, &[])), [(8, false), (1, true), (3, false), (7, false)]);
        // This PC drew with two of them itself, one only in the other form.
        assert_eq!(hashes(named(&names, &lists, &[(of(&pair(1, 2)), false), (of(&compute(8)), false)])), [(1, true), (3, false), (7, false)]);
        assert!(named(&[], &lists, &[]).is_empty());
        let _ = std::fs::remove_dir_all(&at);
    }

    /// Writes the names for a build to `HUSTLER_TEST_USUAL`, from the lists of what runs drew with (`HUSTLER_TEST_DRAWN`, `;` between them).
    /// `HUSTLER_TEST_LISTS`: those a start looks in, to see how many it finds and how long that takes.
    #[test]
    #[ignore = "makes the names for a build from lists of what runs drew with"]
    fn the_names_for_a_build() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name}"));
        let mut all: HashMap<Name, (usize, usize)> = HashMap::new();
        for file in var("HUSTLER_TEST_DRAWN").split(';') {
            for (at, (p, quad)) in drew(&std::fs::read(file).expect("a list")).iter().enumerate() {
                let one = all.entry(name_of(p, *quad)).or_insert((0, at));
                *one = (one.0 + 1, one.1.min(at));
            }
        }
        let mut names: Vec<_> = all.into_iter().collect();
        names.sort_by_key(|(name, (runs, at))| (std::cmp::Reverse(*runs), *at, *name));
        let bytes: Vec<u8> = names.iter().flat_map(|n| n.0.to_le_bytes()).collect();
        std::fs::write(var("HUSTLER_TEST_USUAL"), &bytes).unwrap();
        let lists: Vec<PathBuf> = var("HUSTLER_TEST_LISTS").split(';').map(PathBuf::from).collect();
        let began = std::time::Instant::now();
        let found = named(&bytes, &lists, &[]);
        println!("{} names, {} of them found in the lists, in {:?}", names.len(), found.len(), began.elapsed());
    }
}
