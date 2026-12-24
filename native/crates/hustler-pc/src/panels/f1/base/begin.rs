//! Rows of the menu's own file that a part of this program reads when it begins, from the variable that is its switch: the menu's file says it unless
//! somebody has said it outside. They count from the next start on.
use std::path::Path;

/// The rows, the variables, and what the variable gets for a value of the row where that is another text.
const ROWS: &[(&str, &str, &[(&str, &str)])] = &[
    ("hdr_paper_white", "LARP_HDR_PAPER_WHITE", &[]),
    ("hdr_max_nits", "LARP_HDR_MAX_NITS", &[]),
    ("perf_overlay", "LARP_PERF_OVERLAY", &[]),
    ("cutscene_bars", "LARP_CUTSCENE_BARS", &[]),
    ("tearing", "LARP_NO_TEARING", &[("0", "1"), ("1", "0")]),
    ("achievements", "LARP_ACHIEVEMENTS", &[]),
    ("record_guard", "LARP_RECORD_GUARD", &[]),
    ("recording_threads", "LARP_SUBRENDER_WORKERS", &[("title", "5")]),
    ("stream_budget", "LARP_STREAM_BUDGET_MB", &[]),
];

pub(crate) fn has(row: &str) -> bool {
    ROWS.iter().any(|r| r.0 == row)
}

/// What the row's variable gets.
fn said(row: usize, value: &str) -> String {
    let (.., texts) = ROWS[row];
    texts.iter().find(|(of, _)| *of == value).map_or(value, |(_, text)| text).to_owned()
}

/// Before those parts begin: the rows as the menu's file has them.
pub(crate) fn rows(settings: &Path) {
    let kept = super::super::menu_values(settings);
    for (i, &(row, variable, _)) in ROWS.iter().enumerate() {
        let outside = std::env::var_os(variable).is_some_and(|v| !v.is_empty()) && !super::super::by_menu(variable);
        let Some(value) = kept.get(row).filter(|_| !outside) else { continue };
        let value = said(i, value);
        tracing::info!("menu: {row} is kept: {variable}={value}");
        // SAFETY: Windows has a lock of its own for these.
        unsafe { std::env::set_var(variable, value) };
        super::super::set_by_menu(variable);
    }
    super::engine::choose(kept.get("engine").map_or("native", String::as_str));
    crate::render::generate::rest_in_cutscenes(kept.get("cutscene_gate").is_some_and(|v| v == "1"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_there_and_say_what_the_parts_read() {
        for (row, ..) in ROWS {
            assert!(super::super::super::extra::start(row).is_some(), "{row}");
        }
        let of = |row: &str, value| said(ROWS.iter().position(|r| r.0 == row).unwrap(), value);
        assert_eq!((of("tearing", "0"), of("recording_threads", "title"), of("stream_budget", "3000")), ("1".into(), "5".into(), "3000".into()));
    }
}
