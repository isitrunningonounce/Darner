//! The achievements page's pictures (`src/achievements/pictures.rs`), built into the program from a folder outside the repository:
//! `DARNER_EMBED_ACH_ICONS_DIR`, with `1.png` to `54.png` and `background.png`, or the same as `.jpg`. Without the folder none are, and the page
//! reads Darner's folder or draws a mark. (Darner's `darner-hle/build.rs`, GPL-3.0-or-later.)

/// `<name>.jpg` in `dir`, else `<name>.png`.
fn picture(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    ["jpg", "png"].iter().find_map(|kind| {
        let file = dir.join(format!("{name}.{kind}"));
        let found = file.canonicalize().ok().filter(|p| p.is_file())?;
        println!("cargo:rerun-if-changed={}", file.display());
        Some(found)
    })
}

pub fn write() {
    println!("cargo:rerun-if-changed=build_pictures.rs");
    println!("cargo:rerun-if-env-changed=DARNER_EMBED_ACH_ICONS_DIR");
    let asked = std::env::var_os("DARNER_EMBED_ACH_ICONS_DIR").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    let dir = asked.clone().unwrap_or_default();
    if asked.is_some() && !dir.is_dir() {
        panic!("DARNER_EMBED_ACH_ICONS_DIR {} is not a folder", dir.display());
    }
    let mut out = String::from("pub(super) const EMBEDDED: [Option<&[u8]>; 54] = [");
    let mut found = 0;
    for id in 1..=54 {
        match asked.as_ref().and_then(|dir| picture(dir, &id.to_string())) {
            Some(path) => {
                let path = path.to_str().expect("icon path must be UTF-8");
                out.push_str(&format!("Some(include_bytes!({path:?})),"));
                found += 1;
            }
            None => out.push_str("None,"),
        }
    }
    out.push_str("];\n");
    match asked.as_ref().and_then(|dir| picture(dir, "background")) {
        Some(path) => {
            let path = path.to_str().expect("background path must be UTF-8");
            out.push_str(&format!("pub(super) const EMBEDDED_BACKGROUND: Option<&[u8]> = Some(include_bytes!({path:?}));\n"));
        }
        None => out.push_str("pub(super) const EMBEDDED_BACKGROUND: Option<&[u8]> = None;\n"),
    }
    if asked.is_some() && found == 0 {
        panic!("DARNER_EMBED_ACH_ICONS_DIR {} holds none of 1.png to 54.png (or .jpg)", dir.display());
    }
    let target = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("achievement_icons.rs");
    std::fs::write(target, out).expect("write the achievement icons manifest");
}
