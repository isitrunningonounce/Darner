//! Packs the moving picture of the window: the `.jpg` files of the folder `art` beside this file, in the order of their names. While
//! it fetches, and where the folder is not there, the window draws a picture of its own (`src/scene.rs`).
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
        let mut last = Vec::new();
        for file in files {
            let bytes = fs::read(&file).expect("a picture");
            // (One that is the same as the one before it is packed as nothing.)
            let new = if bytes == last { &[][..] } else { &bytes[..] };
            out.extend((new.len() as u32).to_le_bytes());
            out.extend(new);
            last = bytes;
        }
    }
    fs::write(Path::new(&env::var_os("OUT_DIR").expect("OUT_DIR")).join("art.bin"), out).expect("writing art.bin");
}
