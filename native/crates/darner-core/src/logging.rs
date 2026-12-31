//! One tracing setup for every binary.
//!
//! Filter with `DARNER_LOG` (falls back to `RUST_LOG`), e.g.
//! `DARNER_LOG=darner_loader=trace,info`. A plain release build logs info
//! and above whatever the filter asks for; a build with the `diagnostics`
//! feature can log every level and by default logs the layer's own debug
//! lines too. Set `DARNER_LOG_FILE` to an absolute path to mirror the same
//! events to a plain-text file, replacing the previous run's log. If that
//! file cannot be made, `logs\native.log` beside the program takes its place.
//!
//! # Levels
//!
//! - `error`: something failed and has consequences the layer cannot
//!   cover (the device is removed, a call with no fallback fails).
//! - `warn`: something went wrong or is not supported and the layer fell
//!   back in a way that may show (a feature refused, a file missing, a view
//!   left null). Once per kind, with a count if it repeats; never for an
//!   expected event.
//! - `info`, what a release build shows: what is running (build, console,
//!   title, device, the settings and switches in effect, the upscaler),
//!   milestones (the world is running, the title exited), and the periodic
//!   frame line with the presents' timing. A few dozen lines at the start,
//!   then a few lines each report.
//! - `debug`, what a diagnostics build shows: the periodic reports of
//!   counters, once-per-kind notes, the debugging switches' states, and
//!   events that come at most a few hundred times a run.
//! - `trace`: one line per object, call or frame beyond that; shown only
//!   when `DARNER_LOG` asks for it.
//!
//! # Form
//!
//! - A message starts with its subject and a colon (`copy queue: ...`,
//!   `pipelines: ...`): the thing it is about, in plain words, not the
//!   module, which the target already names.
//! - Then what happened, in plain words. A report says what it counts and
//!   over what (`per frame`, `since the last line`).
//! - Every number has a label and a unit (`sent 12.3 MB/frame`,
//!   `waited 0.4 ms`); identifiers are fields (`hash=...`).
//! - No history and no commentary: no "as before", run names, or why the
//!   code is as it is. That is for comments.
//! - A count that shows a wrong premise when it is not 0 says `expected 0`.
//! - A long report continues on lines indented two spaces; no line much
//!   past 200 characters.

use std::fs::File;
use std::path::{Path, PathBuf};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::log_behind::Behind;
pub use crate::log_behind::{go as write_behind, stop as write_at_once, written};

/// The most verbose level this build can log.
const CAP: LevelFilter = if cfg!(feature = "diagnostics") {
    LevelFilter::TRACE
} else {
    LevelFilter::INFO
};

/// The filter without `DARNER_LOG`: info, and in a diagnostics build the
/// debug lines of the layer's own crates (every target starting `darner`).
const DEFAULT: &str = if cfg!(feature = "diagnostics") {
    "info,darner=debug"
} else {
    "info"
};

pub fn init() {
    let filter = std::env::var("DARNER_LOG")
        .or_else(|_| std::env::var("RUST_LOG"))
        .ok()
        .and_then(|v| EnvFilter::try_new(v).ok())
        .unwrap_or_else(|| EnvFilter::new(DEFAULT));
    let wanted = std::env::var_os("DARNER_LOG_FILE").filter(|path| !path.is_empty()).map(PathBuf::from);
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(BESIDE)));
    let (path, why) = place(wanted, beside);
    let _ = subscriber(filter, path.as_deref()).try_init();
    if let Some(why) = why {
        tracing::warn!("the log: it could not be made where it was wanted: {why}");
    }
}

/// The log's place beside the program, for when the one asked for cannot be had. (Without a log nobody learns why the game did not start: Darner, which
/// starts it, gives its other output to nobody. One name, so that no more than one lies there. Darner looks for it: `native.rs`, `LOG_BESIDE`.)
const BESIDE: &str = "logs/native.log";

/// Where the log goes, and why it is not where it was wanted.
fn place(wanted: Option<PathBuf>, beside: Option<PathBuf>) -> (Option<PathBuf>, Option<String>) {
    let Some(wanted) = wanted else { return (None, None) };
    let Err(why) = open_log(&wanted) else { return (Some(wanted), None) };
    let made = |path: &PathBuf| path.parent().is_some_and(|folder| std::fs::create_dir_all(folder).is_ok()) && open_log(path).is_ok();
    let why = format!("{}: {why:#}", wanted.display());
    (Some(beside.filter(made).unwrap_or(wanted)), Some(why))
}

fn open_log(path: &Path) -> anyhow::Result<File> {
    anyhow::ensure!(path.is_absolute(), "expected an absolute log path");
    crate::ensure_outside_repo(path)?;
    Ok(File::create(path)?)
}

/// Errors that went into the log, by what they are about.
static ERRORS: std::sync::Mutex<std::collections::BTreeMap<&'static str, u32>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// What the log had errors about since the start, and how many. (None while somebody else looks.)
pub fn errors() -> Option<Vec<(&'static str, u32)>> {
    ERRORS.try_lock().ok().map(|all| all.iter().map(|(&about, &n)| (about, n)).collect())
}

/// Counts them.
struct Errors;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Errors {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if *event.metadata().level() == tracing::Level::ERROR {
            *ERRORS.lock().unwrap_or_else(|e| e.into_inner()).entry(event.metadata().target()).or_default() += 1;
        }
    }
}

fn subscriber(filter: EnvFilter, path: Option<&Path>) -> impl tracing::Subscriber + Send + Sync {
    // Proton can lose stderr. Keep both outputs under the same level and target filters.
    let file_layer =
        path.filter(|path| !path.as_os_str().is_empty())
            .and_then(|path| match open_log(path) {
                Ok(file) => Some(
                    tracing_subscriber::fmt::layer()
                        .with_ansi(false)
                        .with_writer(Behind::new(crate::masked::Masked::new(file))),
                ),
                Err(error) => {
                    eprintln!("logging: cannot open {path:?}: {error}, continuing with stderr");
                    None
                }
            });
    tracing_subscriber::registry()
        .with(CAP)
        .with(filter)
        .with(Errors)
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(true)
                .with_writer(Behind::new(std::io::stderr())),
        )
        .with(file_layer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scratch;
    use std::fs;

    #[test]
    fn log_mirrors_filtered_events_as_plain_text_for_the_current_run() {
        let dir = Scratch::new("log");
        let path = dir.0.join("last run.log");
        fs::write(&path, "previous run").unwrap();
        let sub = subscriber(EnvFilter::new("warn"), Some(&path));
        tracing::subscriber::with_default(sub, || {
            tracing::info!("filtered out");
            tracing::warn!("current run");
        });
        let log = fs::read_to_string(&path).unwrap();
        assert!(log.contains("current run"));
        assert!(!log.contains("previous run"));
        assert!(!log.contains("filtered out"));
        assert!(!log.contains('\x1b'));
    }

    #[test]
    fn a_log_that_cannot_be_made_lies_beside_the_program() {
        let dir = Scratch::new("log-beside");
        let (good, bad) = (dir.0.join("play.log"), dir.0.join("not there").join("play.log"));
        let beside = dir.0.join("logs").join("native.log");
        assert_eq!(place(Some(good.clone()), Some(beside.clone())), (Some(good), None));
        assert!(!beside.exists());
        let (path, why) = place(Some(bad.clone()), Some(beside.clone()));
        assert_eq!(path.as_deref(), Some(&*beside));
        assert!(why.unwrap().starts_with(&bad.display().to_string()) && beside.is_file());
        // Neither: as without the second place.
        assert_eq!(place(Some(bad.clone()), Some(dir.0.clone())).0, Some(bad));
        assert_eq!(place(None, Some(beside)), (None, None));
    }

    #[test]
    fn disabled_or_unavailable_log_keeps_stderr_enabled() {
        let dir = Scratch::new("log-fallback");
        let path = dir.0.join("last-run.log");
        fs::write(&path, "keep").unwrap();
        for dest in [None, Some(Path::new("")), Some(dir.0.as_path())] {
            let sub = subscriber(EnvFilter::new("info"), dest);
            tracing::subscriber::with_default(sub, || {
                assert!(tracing::enabled!(tracing::Level::INFO))
            });
        }
        fs::write(dir.0.join(crate::policy::ROOT_MARKER), "").unwrap();
        assert!(open_log(&path).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "keep");
    }
}
