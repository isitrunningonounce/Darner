//! The files truekeys writes beside the game: the run log's name and pruning, and the status file.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;

pub const RUN_LOGS_KEPT: usize = 10;
pub const LOG_WAIT_MAX: usize = 256 * 1024;

/// The run number after the newest `truekeys-run<N>.log` in `names`, and the runs to delete so
/// that, with the new one, [`RUN_LOGS_KEPT`] are left.
pub fn next_run_log(names: &[String]) -> (u32, Vec<u32>) {
    let mut runs: Vec<u32> = names
        .iter()
        .filter_map(|n| {
            let l = n.to_ascii_lowercase();
            l.strip_prefix("truekeys-run")?.strip_suffix(".log")?.parse().ok()
        })
        .collect();
    runs.sort_unstable();
    let next = runs.last().map_or(1, |n| n + 1);
    let drop = runs.len().saturating_sub(RUN_LOGS_KEPT - 1);
    (next, runs[..drop].to_vec())
}

pub const STATUS_FILE: &str = "truekeys-status.txt";

/// `truekeys-status.txt`: one small file, replaced (never added to) each time truekeys.ini is
/// read. The truekeys app reads it to see
/// that a save was taken and whether it had problems, with the log off.
pub fn status_text(loads: u32, notes: &[String]) -> String {
    let mut t = alloc::format!(
        "# truekeys status: replaced each time truekeys.ini is read, and every few seconds while the game runs.\nversion {}\nloads {loads}\nproblems {}\n",
        env!("CARGO_PKG_VERSION"),
        notes.len()
    );
    for n in notes.iter().take(40) {
        let _ = writeln!(t, "note {}", n.replace(['\r', '\n'], " "));
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn run_logs_continue_and_keep_the_newest() {
        let names: Vec<String> = (1..=14).map(|n| alloc::format!("truekeys-run{n}.log")).chain(["truekeys.log".to_string(), "TRUEKEYS-RUN15.LOG".to_string()]).collect();
        let (next, old) = next_run_log(&names);
        assert_eq!(next, 16);
        assert_eq!(old, (1..=6).collect::<Vec<u32>>()); // 7..=15 stay: 9 + the new one = 10
        assert_eq!(next_run_log(&[]), (1, Vec::new()));
    }

    #[test]
    fn status_says_loads_and_problems() {
        let t = status_text(3, &["line 4: no key \"Foo\"\nsecond".to_string()]);
        assert!(t.contains("\nloads 3\n"));
        assert!(t.contains("\nproblems 1\n"));
        assert!(t.contains("note line 4: no key \"Foo\" second\n"));
    }
}
