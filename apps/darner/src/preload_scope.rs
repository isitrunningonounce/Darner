//! Which pipelines the preload a start runs builds before the game starts.
//!
//! The start always passes `--all`: every pipeline an earlier run listed
//! (`created-pipelines.bin`, 77k to 89k), most of them cheap, about 6 % of them carrying about
//! 70 % of the compile time.
//!
//! `DARNER_PRELOAD_EARLY_FIRST=1` (default off): the start passes `--used` instead, so the
//! game can start after the pipelines earlier runs drew with (`drawn-pipelines.txt`) and every
//! compute pipeline. The rest is not left for play: the title creates nearly all its pipelines
//! before its world, and its loading screen stays until every one of those is made
//! (`darner_gpu`, `pipeline::make::wait_until_all_made`), so the rest moves from the preload into
//! that loading screen. Only `DARNER_SHORT_HOLD=1` lets the world start before it is made.
//! `darner preload --all` (or an `--all` run from a shell) still builds everything. Without a list
//! of drawn pipelines (written by earlier runs) `--used` would build only the compute ones, so the
//! start keeps `--all` then. The mark of a finished preload is written as before: it means "the preload
//! this start asked for is done", not "every pipeline is made".

/// The switch. Read here, not in a hot path: it only picks the preload's argument.
pub(crate) const SWITCH: &str = "DARNER_PRELOAD_EARLY_FIRST";

/// Whether the switch is on (`1`).
pub(crate) fn early_first_asked() -> bool {
    std::env::var_os(SWITCH).is_some_and(|v| v == "1")
}

/// The preload argument for the start: `--used` when early-first is asked for and a list of
/// drawn pipelines exists, else `--all` (what the start always passed).
pub(crate) fn argument(early_first: bool, early_list_recorded: bool) -> &'static str {
    if early_first && early_list_recorded { "--used" } else { "--all" }
}

/// The argument for this start: reads the switch and the list of drawn pipelines in `dir`.
pub(crate) fn current_argument(dir: &std::path::Path) -> &'static str {
    let asked = early_first_asked();
    // Only looked at when asked for: a read error counts as no list, so `--all` stays.
    let recorded = asked && crate::preload::used_pipelines_recorded(dir).unwrap_or(false);
    let arg = argument(asked, recorded);
    if asked {
        println!(
            "{SWITCH}=1: preloading with {arg}{}",
            if arg == "--used" {
                " (the rest is made on the loading screen, or beside play with DARNER_SHORT_HOLD=1)"
            } else {
                " (no list of drawn pipelines yet)"
            }
        );
    }
    arg
}

#[cfg(test)]
mod tests {
    use super::argument;

    #[test]
    fn off_is_all_whatever_the_list() {
        assert_eq!(argument(false, false), "--all");
        assert_eq!(argument(false, true), "--all");
    }

    #[test]
    fn on_with_a_list_builds_only_the_used_set() {
        assert_eq!(argument(true, true), "--used");
    }

    #[test]
    fn on_without_a_list_keeps_all_since_used_would_build_too_little() {
        assert_eq!(argument(true, false), "--all");
    }
}
