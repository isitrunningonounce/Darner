//! Packs the moving picture of the window: the `.jpg` files of the folder `art` beside this file, in the order of their names. Without it the
//! window draws a picture of its own (`src/scene.rs`); no picture is kept in this repository (`.gitignore`).
use std::{env, fs, path::Path};

fn main() {
    let folder = Path::new(&env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR")).join("art");
    println!("cargo:rerun-if-changed={}", folder.display());
    println!("cargo:rerun-if-changed=build.rs");
    let mut out = Vec::new();
    if folder.is_dir() {
        let mut files: Vec<_> = fs::read_dir(&folder).expect("the folder art").map(|e| e.expect("entry").path()).collect();
        files.retain(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")));
        files.sort();
        for file in files {
            let bytes = fs::read(&file).expect("a picture");
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend(bytes);
        }
    }
    fs::write(Path::new(&env::var_os("OUT_DIR").expect("OUT_DIR")).join("art.bin"), out).expect("writing art.bin");
}
