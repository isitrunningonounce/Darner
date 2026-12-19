// Darner's part of the co-op engine's config: included into `config.rs`. Written for Darner.

/// Where the engine keeps its files (its player id, its settings); Darner's `online\` folder
/// instead of Menyoo's `menyooStuff\` beside the exe. Before the engine first reads it.
pub fn darner_set_stuff_dir(dir: PathBuf) {
    let _ = DEFAULT_STUFF_DIR.set(dir);
}
