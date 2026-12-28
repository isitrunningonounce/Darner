//! Where AMD's files for FSR are looked for, which the player has: this program brings none.
//!
//! In this order: the folder `DARNER_FSR_PATH` names; `fsr` beside this program; `fsr` beside `darner.exe`, which is one folder above `native`,
//! where it puts this program; and the folder `darner get-fsr` fills, once every file of that is there. The first with what it takes is it.
use std::path::{Path, PathBuf};

use super::{LIBRARY, UPSCALER, generated::PART};

/// What it takes to make a picture larger.
const USED: [&str; 2] = [LIBRARY, UPSCALER];
/// What `darner get-fsr` fetches: only with all of them did it come to its end.
const FETCHED: [&str; 3] = [LIBRARY, UPSCALER, PART];

/// Where Intel's for its frame generation are looked for: the same places, by other names.
pub(in super::super) fn places_of_intels(home: Option<&Path>) -> Vec<Place> {
    use super::super::xess::{LATENCY, PART};
    intels(home, &[PART, LATENCY])
}

/// The same for its upscaler, which is a file for itself.
pub(in super::super) fn places_of_intels_upscaler(home: Option<&Path>) -> Vec<Place> {
    intels(home, &[super::super::xess_scaled::LIBRARY])
}

fn intels(home: Option<&Path>, files: &'static [&'static str]) -> Vec<Place> {
    let program = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from));
    let fetched = Place { what: "what darner get-xess fetches", folder: home.map(|h| h.join("intel-xess")), files };
    beside(Place { what: "DARNER_XESS_PATH", folder: of("DARNER_XESS_PATH"), files }, "xess", program.as_deref(), fetched)
}

/// A folder to look in, what it is, and the files it has to have.
pub(in super::super) struct Place {
    what: &'static str,
    folder: Option<PathBuf>,
    files: &'static [&'static str],
}

fn of(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The Darner folder: `darner.exe` sets `DARNER_HOME` where the player has moved it.
pub(in super::super) fn home() -> Option<PathBuf> {
    of("DARNER_HOME").or_else(|| Some(of("LOCALAPPDATA")?.join("darner")))
}

pub(super) fn places(home: Option<&Path>) -> Vec<Place> {
    let program = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from));
    all(of("DARNER_FSR_PATH"), program.as_deref(), home)
}

fn all(named: Option<PathBuf>, program: Option<&Path>, home: Option<&Path>) -> Vec<Place> {
    let fetched = Place { what: "what darner get-fsr fetches", folder: home.map(|h| h.join("amd-fidelityfx")), files: &FETCHED };
    beside(Place { what: "DARNER_FSR_PATH", folder: named, files: &USED }, "fsr", program, fetched)
}

/// The folder that is `named`, those called `folder` beside the program and beside `darner.exe`, and the one with what was `fetched`.
fn beside(named: Place, folder: &str, program: Option<&Path>, fetched: Place) -> Vec<Place> {
    let files = named.files;
    let above = program.filter(|p| p.file_name().is_some_and(|name| name.eq_ignore_ascii_case("native"))).and_then(Path::parent);
    let mut all = vec![named, Place { what: "beside the program", folder: program.map(|p| p.join(folder)), files }];
    if let Some(above) = above {
        all.push(Place { what: "beside darner.exe", folder: Some(above.join(folder)), files });
    }
    all.push(fetched);
    all
}

/// The first folder with its files, and in words those before it that are there without them; or in words where it was looked for.
pub(in super::super) fn first(places: &[Place]) -> Result<(PathBuf, String), String> {
    let (mut looked, mut passed) = (Vec::new(), Vec::new());
    for Place { what, folder, files } in places {
        let Some(folder) = folder else {
            looked.push(format!("{what} (not set)"));
            continue;
        };
        let lacks: Vec<_> = files.iter().copied().filter(|file| !folder.join(file).is_file()).collect();
        if lacks.is_empty() {
            return Ok((folder.clone(), passed.join(", ")));
        }
        if folder.is_dir() {
            passed.push(format!("{} ({what}: lacks {})", folder.display(), lacks.join(" and ")));
            looked.extend(passed.last().cloned());
        } else {
            looked.push(format!("{} ({what}: no such folder)", folder.display()));
        }
    }
    Err(looked.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(folder: &Path, files: &[&str]) {
        std::fs::create_dir_all(folder).unwrap();
        files.iter().for_each(|f| std::fs::write(folder.join(f), b"x").unwrap());
    }

    #[test]
    fn the_first_folder_with_all_it_takes_is_it() {
        let root = std::env::temp_dir().join(format!("hustler-fsr-files-{}", std::process::id()));
        let (program, home, named) = (root.join("darner").join("native"), root.join("home"), root.join("named"));
        let (beside, above, fetched) = (program.join("fsr"), root.join("darner").join("fsr"), home.join("amd-fidelityfx"));
        let look = |named: Option<&PathBuf>| first(&all(named.cloned(), Some(&program), Some(&home)));
        // Nowhere: it says every place.
        let said = look(None).unwrap_err();
        assert!(said.starts_with("DARNER_FSR_PATH (not set)"), "{said}");
        for folder in [&beside, &above, &fetched] {
            assert!(said.contains(&format!("{} (", folder.display())), "{said}");
        }
        // Half a fetch is none, also with what the upscaler takes.
        put(&fetched, &USED);
        let said = look(None).unwrap_err();
        assert!(said.contains("lacks amd_fidelityfx_framegeneration_dx12.dll"), "{said}");
        put(&fetched, &FETCHED);
        assert_eq!(look(None), Ok((fetched.clone(), String::new())));
        // From the last to the first; one with the loader alone is passed by, and named.
        for (folder, next) in [(&above, &fetched), (&beside, &above), (&named, &beside)] {
            let given = (folder == &named).then_some(&named);
            put(folder, &[LIBRARY]);
            let (found, passed) = look(given).unwrap();
            assert_eq!(&found, next);
            assert!(passed.contains(&folder.display().to_string()) && passed.contains(UPSCALER), "{passed}");
            put(folder, &USED);
            assert_eq!(look(given), Ok((folder.clone(), String::new())));
        }
        // Only `native` has darner.exe above it.
        assert_eq!(all(None, Some(&root), None).len(), 3);
        assert_eq!(all(None, Some(&program), None).len(), 4);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
