//! Shared plumbing for every darner crate and tool.
//!
//! * [`config`]: where the user's files live (never inside the repository).
//! * [`folders`]: the Darner and shader cache folders picked in F1 (Tools).
//! * [`policy`]: the runtime half of rule #1, refusing to write
//!   game-derived data into the source tree.
//! * [`logging`]: one tracing setup for all binaries.
//! * [`runinfo`]: facts about the run that the log's summaries repeat.
//! * [`live`]: start variables F1 changes while the title runs.

pub mod config;
pub mod console;
pub mod folders;
pub mod i18n;
pub mod live;
pub mod logging;
pub mod masked;
pub mod pad;
pub mod policy;
pub mod runinfo;
pub mod supersample;
pub mod switch;

pub use config::Config;
pub use policy::{PolicyError, ensure_outside_repo};

/// The title draws its scene at its output's size, so its own temporal
/// pass only anti-aliases and upscales nothing (`apps/darner`
/// `native_1440p`, before the title runs): with no upscaler of the layer's
/// answering, the F3 panel says the upscaler is off only then, and "the
/// title's own" while the title still scales a smaller scene up.
pub static TITLE_SCENE_NATIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Native ultrawide output selected and verified by the runner before GPU startup.
pub static NATIVE_OUTPUT: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();
