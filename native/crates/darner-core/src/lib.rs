//! Shared plumbing for every crate here and tool.
//!
//! * [`config`]: where the user's files live (never inside the repository).
//! * [`i18n`]: Darner's texts in the player's language (`locales/` of the repository).
//! * [`policy`]: the runtime half of rule #1, refusing to write
//!   game-derived data into the source tree.
//! * [`logging`]: one tracing setup for all binaries.
//! * [`patience`]: files somebody else has open for a moment.
//! * [`text`]: text files players write in.

pub mod config;
pub mod i18n;
mod log_behind;
pub mod logging;
#[path = "../../../../crates/darner-core/src/masked.rs"]
pub mod masked;
pub mod pad;
pub mod patience;
pub mod policy;
pub mod switch;
pub mod text;

pub use config::Config;
pub use policy::{PolicyError, ensure_outside_repo};

/// Temporary test directory. Never remove a pre-existing folder.
#[cfg(test)]
struct Scratch(std::path::PathBuf);

#[cfg(test)]
impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("darner-core-{name}-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

#[cfg(test)]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
