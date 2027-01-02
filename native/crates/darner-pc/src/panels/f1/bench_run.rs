//! F1's benchmark: the plan page's run, and what came of it. `crate::scene::bench` measures, in a game begun anew with a copy of the player's saves
//! and settings; that game begins the player's again, where the result goes into a settings slot and onto the results page. Darner's job
//! (`base/optimise.rs`) says how a result is judged, named and shown.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use super::State;
use super::base::core::i18n;
use super::base::game::settings::SETTINGS;
use super::base::optimise::{self, DLSS5_KEY, Job, Measure, Outcome, Trial};
use super::look::studio::{self, Choices};
use super::{file, menu, share};
use crate::scene::bench;

fn tr(key: &'static str) -> &'static str {
    i18n::text(key)
}

fn fmt(key: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    i18n::format(key, args)
}

/// What the player asked for, until its result is taken.
fn job_file(s: &State) -> PathBuf {
    s.path.with_file_name("benchmark-job.ini")
}

/// Starts the run: the game begins anew for it. `replace`: the slot the result may take when all six are full.
pub(super) fn begin(s: &mut State, goal: usize, series_s: bool, c: &Choices, replace: Option<usize>) -> Result<(), String> {
    // (The game takes a second or more to end. Another press meanwhile made the copy of the saves anew, and the game ended in the middle of it: a run
    // without the latest save, that stood at the game's first notices.)
    static BEGUN: AtomicBool = AtomicBool::new(false);
    if BEGUN.load(Relaxed) {
        return Ok(());
    }
    if !crate::system::saves_settle(Duration::from_secs(5)) {
        return Err(tr("bench.fail.saving").into());
    }
    if bench::no_save() {
        return Err(tr("bench.run.no_save").into());
    }
    let mut job = studio::bench_job(s, goal, series_s, c, super::base::profiles::MAIN);
    job.replace = replace;
    let with = bench::ready(goal)?;
    let copy = bench::copied().ok_or_else(|| tr("bench.fail.no_data"))?;
    // The copy's files get what every measure has; the player's stay as they are.
    let said = |e: std::io::Error| format!("{}: {e}", copy.display());
    let settings = copy.join("settings.ini");
    let mut ini = file::File::parse(&super::read_text(&settings).unwrap_or_default());
    let mut own = super::read_text(&super::menu_path(&s.path)).unwrap_or_default();
    for (key, value) in job.settings_for(&job.picks_of(&Trial::Base)) {
        if let Some(row) = key.strip_prefix('+') {
            own = optimise::with_menu_value(&own, row, &value);
            continue;
        }
        let key = if key == DLSS5_KEY { "neural_rendering" } else { &key };
        if let Some(def) = SETTINGS.iter().find(|def| def.key == key) {
            ini.set(def.key, &value, def.page);
        }
    }
    if !menu::console_fixed() {
        own = optimise::with_menu_value(&own, "console", if series_s { "series-s" } else { "series-x" });
    }
    super::save(&settings, &ini.text()).map_err(said)?;
    super::save(&super::menu_path(&settings), &own).map_err(said)?;
    match std::fs::copy(optimise::dlss5_file(&s.path.with_file_name("")), copy.join("dlss5.ini")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(said(e)),
        _ => {}
    }
    super::save(&job_file(s), &job.render()).map_err(|e| e.to_string())?;
    tracing::info!("settings       menu: benchmark {}", job.name());
    s.menu.note = Some(tr("bench.run.restarting").to_owned());
    BEGUN.store(true, Relaxed);
    crate::system::again(with, Vec::new());
    Ok(())
}

/// In the run itself: F1 or Esc ends it, or a pad's way to open the menu or go back, and the player's keys and pads do nothing else. In the player's game: takes a result that waits, once.
/// Whether the title and the menu get nothing of this poll.
pub(super) fn tick(s: &mut State, fresh_keys: &[u8], fresh_actions: u32) -> bool {
    static BEGUN: AtomicBool = AtomicBool::new(false);
    let first = !BEGUN.swap(true, Relaxed);
    if bench::runs() {
        if first {
            crate::panels::notice("Benchmark", tr("bench.run.loading").to_owned());
        }
        if ends_it(fresh_keys, fresh_actions) {
            bench::cancel();
        }
        return true;
    }
    if first {
        take(s);
    }
    false
}

/// Shows how far the run is: the player stands in the city for minutes, and nothing else tells that something happens.
pub(crate) fn goes_on(told: &bench::Told) {
    crate::panels::notice("Benchmark", says(told));
}

fn says(told: &bench::Told) -> String {
    // (Crowd and traffic are one step, as on the plan.)
    let named = |&(key, value): &(&str, &str)| {
        let def = SETTINGS.iter().find(|def| def.key == key)?;
        let label = if key == "crowd_density" { tr("bench.step.density") } else { menu::setting_label(def) };
        Some(format!("{label}: {}", super::display_choice(def.target, value)))
    };
    let what = match told.tries.first().and_then(named) {
        Some(what) => what,
        None if told.checks => tr("bench.trial.check").to_owned(),
        None => tr("bench.trial.base").to_owned(),
    };
    fmt("bench.run.progress", &[&told.nth, &told.of, &what, &told.left_ms.div_ceil(60_000).max(1)])
}

/// Whether the player wants the run to end: keys and actions of the menu's that were not held before.
fn ends_it(keys: &[u8], actions: u32) -> bool {
    const ESC: u8 = 0x1b;
    const F1: u8 = 0x70;
    keys.iter().any(|key| [ESC, F1].contains(key)) || actions & (menu::TOGGLE | menu::BACK) != 0
}

/// What the player is told of a run that did not get to its end.
fn told(cut: &bench::Cut) -> String {
    match cut {
        bench::Cut::Cancelled => tr("bench.run.cancelled").to_owned(),
        bench::Cut::NoWorld => tr("bench.run.no_world").to_owned(),
        bench::Cut::Stopped(why) => fmt("bench.run.stopped", &[&stop_reason(why)]),
    }
}

/// The run's own reasons in the player's language. (What the scene says stays as it is.)
fn stop_reason(why: &str) -> String {
    match why {
        "the benchmark has too few frames of its first values" => tr("bench.why.few_first").to_owned(),
        "the benchmark has too few frames of what it picked" => tr("bench.why.few_picked").to_owned(),
        _ => match why.strip_prefix("step ").and_then(|rest| rest.strip_suffix(" minutes")).and_then(|rest| rest.split_once(" did not end within ")) {
            Some((step, minutes)) => fmt("bench.why.stuck", &[&step, &minutes]),
            None => why.to_owned(),
        },
    }
}

/// A line's measure: `<fps> fps, 99 of 100 frames within <ms> ms, the longest <ms> ms`.
fn measure(text: &str) -> Option<Measure> {
    let (fps, rest) = text.split_once(" fps, 99 of 100 frames within ")?;
    let (p99, worst) = rest.split_once(" ms, the longest ")?;
    Some(Measure { fps: fps.trim().parse().ok()?, p99: p99.parse().ok()?, worst: worst.trim().strip_suffix(" ms")?.parse().ok()?, frames: 0 })
}

/// Puts what the run measured into its job.
fn record(job: &mut Job, text: &str) {
    let pairs = |line: &str| -> Vec<(String, String)> { line.split(", ").filter_map(|p| p.split_once(" = ")).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).collect() };
    let picked: Vec<_> = text.lines().filter(|line| !line.starts_with('#')).flat_map(pairs).collect();
    let mut check = None;
    for (name, m) in text.lines().filter_map(|line| line.strip_prefix("# ")?.rsplit_once(": ")).filter_map(|(name, m)| Some((name, measure(m)?))) {
        match name {
            "picked" => check = Some(m),
            "the best picture" => job.done.push((Trial::Base, Outcome::Measured(m))),
            _ => {
                let of = pairs(name);
                let at = job.steps.iter().enumerate().find_map(|(i, step)| Some((i, step.values.iter().position(|v| v.settings == of)?)));
                if let Some((i, v)) = at {
                    job.done.push((Trial::Step(i, v), Outcome::Measured(m)));
                }
            }
        }
    }
    if let Some(m) = check {
        let picks = job.steps.iter().map(|step| step.values.iter().position(|v| v.settings.iter().all(|pair| picked.contains(pair))).unwrap_or(0)).collect();
        job.done.push((Trial::Check(picks), Outcome::Measured(m)));
    }
}

/// The result that waits: judged, saved to a slot and shown.
fn take(s: &mut State) {
    let path = job_file(s);
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    // (Once: whatever comes of it.)
    if let Err(e) = std::fs::remove_file(&path) {
        tracing::warn!("settings       menu: {}: {e}", path.display());
    }
    let Some(mut job) = Job::parse(&text) else { return };
    let found = bench::results();
    if let Some(cut) = found.as_deref().and_then(bench::cut) {
        let theirs = matches!(cut, bench::Cut::Cancelled);
        return if theirs { say(s, told(&cut)) } else { nothing_saved(s, &job, told(&cut), tr("bench.results.why_cut")) };
    }
    record(&mut job, found.as_deref().unwrap_or_default());
    let name = job.name();
    let Some((picks, m)) = job.winner() else {
        let (note, why) = match job.best_measure() {
            Some(m) if optimise::is_stable(job.goal) => {
                let held = optimise::stable_fps(job.goal);
                (
                    fmt("bench.results.stable_fail", &[&format!("{:.1}", m.fps), &format!("{:.1}", m.p99), &format!("{:.1}", m.worst), &held]),
                    fmt("bench.results.why_goal", &[&held]),
                )
            }
            _ => (fmt("bench.results.no_result", &[&name]), tr("bench.results.why_none").to_owned()),
        };
        // (Without it a card that is far too slow gets no hint at what to change.)
        let on = still_on(&job);
        let note = if job.best_measure().is_none() || on.is_empty() { note } else { format!("{note}. {}", fmt("bench.results.still_on_tip", &[&on])) };
        return nothing_saved(s, &job, note, &why);
    };
    let summary = fmt("bench.results.fps", &[&format!("{:.1}", m.fps), &format!("{:.0}", m.p99)]);
    let names: [Option<String>; 6] = std::array::from_fn(|i| menu::value(s, &format!("profile_name_{i}")));
    let used: [bool; 6] = std::array::from_fn(|i| studio::slot(s, i).is_file());
    let replaced = optimise::pick_slot(&names, &used, &name).is_none().then(|| job.replace.and_then(|r| names[r].clone())).flatten();
    let profile = profile(s, &job, &picks);
    let (slot, note, saved_as) = match optimise::slot_for(&names, &used, &name, job.replace) {
        Some(n) => match studio::write(s, studio::slot(s, n), &profile) {
            Ok(()) => {
                menu::set_value(s, &format!("profile_name_{n}"), Some(&name));
                let note = match &replaced {
                    Some(old) => fmt("bench.results.replaced", &[&name, &(n + 1), old, &summary]),
                    None => fmt("bench.results.saved", &[&name, &(n + 1), &summary]),
                };
                (Some(n), note, fmt("bench.results.slot", &[&(n + 1), &name]))
            }
            Err(e) => (None, fmt("bench.results.not_saved", &[&name, &summary, &e]), fmt("bench.results.not_saved_short", &[&e])),
        },
        None => (None, fmt("bench.results.full", &[&name, &summary]), tr("bench.results.full_short").to_owned()),
    };
    let rows = results_text(&job, &picks, &m, slot, &saved_as);
    say(s, note.clone());
    studio::show_results(s, &rows);
    s.menu.note = Some(note);
}

/// A run without a result to keep: the page says so. (A notice alone is gone before the world is there, and the page was empty.)
fn nothing_saved(s: &mut State, job: &Job, note: String, why: &str) {
    say(s, note.clone());
    studio::show_results(s, &rows_without_result(job, why));
    s.menu.note = Some(note);
}

/// What the player left on that costs the card much and that no step of the run turns off, the dearest first: only what the plan page can turn off.
fn still_on(job: &Job) -> String {
    let fixed = |key: &str, on: &str| job.fixed.iter().any(|(k, v)| k == key && v == on);
    [
        (job.dlss5() == Some(true), "bench.plan.dlss5"),
        (fixed("+ray_reconstruction", "1"), "look.start.ray_reconstruction.label"),
        (fixed("+ray_tracing", "hardware"), "look.start.ray_tracing.label"),
    ]
    .into_iter()
    .filter_map(|(on, label)| on.then(|| tr(label)))
    .collect::<Vec<_>>()
    .join(", ")
}

/// `why`: in a few words, why there is no profile to load.
fn rows_without_result(job: &Job, why: &str) -> String {
    let measured = job.best_measure().map(|m| format!("{}\t{}\n", tr("bench.results.measured"), numbers(&m)));
    let saved = fmt("bench.results.not_saved_short", &[&why]);
    let on = still_on(job);
    let on = if measured.is_none() || on.is_empty() { String::new() } else { format!("{}\t{on}\n", tr("bench.results.still_on")) };
    format!("{}\t{}\n{}\t{saved}\n{}{on}", tr("bench.results.goal"), job.name(), tr("bench.results.saved_as"), measured.unwrap_or_default())
}

fn numbers(m: &Measure) -> String {
    fmt("bench.results.numbers", &[&format!("{:.1}", m.fps), &format!("{:.1}", m.p99), &format!("{:.1}", m.worst)])
}

fn say(s: &mut State, note: String) {
    tracing::info!("settings       menu: benchmark: {note}");
    crate::panels::notice("Benchmark", note.clone());
    studio::set_result(s, &note);
}

/// The player's settings with the run's picks and the goal's own on top. What was fixed for measuring only stays as the player has it.
fn profile(s: &State, job: &Job, picks: &[usize]) -> String {
    let steps = |key: &str| job.steps.iter().any(|step| step.values.iter().any(|v| v.settings.iter().any(|pair| pair.0 == key)));
    let chosen = job.settings_for(picks).into_iter().filter(|(key, _)| steps(key) || key.starts_with(['+', '~']));
    let console = (!menu::console_fixed()).then(|| ("+console".to_owned(), if job.series_s { "series-s" } else { "series-x" }.to_owned()));
    let mut entries = share::snapshot(s);
    for (key, value) in chosen.chain(job.keep.iter().cloned()).chain(console) {
        let (section, key) = match key.strip_prefix('+') {
            Some(row) => (share::MENU_SECTION, row),
            None if key == DLSS5_KEY => (share::SETTINGS_SECTION, "neural_rendering"),
            None => (share::SETTINGS_SECTION, key.as_str()),
        };
        match entries.iter_mut().find(|e| e.section == section && e.key == key) {
            Some(e) => e.value = value,
            None => entries.push(share::Entry { section, key: key.to_owned(), value }),
        }
    }
    share::render(&entries)
}

/// The results page's rows (`label<TAB>value` lines; a first `#slot N` line names the slot saved to), as Darner has them.
fn results_text(job: &Job, picks: &[usize], m: &Measure, slot: Option<usize>, saved_as: &str) -> String {
    let mut rows = Vec::new();
    if let Some(n) = slot {
        rows.push(format!("#slot {n}"));
    }
    rows.push(format!("{}\t{}", tr("bench.results.goal"), job.name()));
    rows.push(format!("{}\t{saved_as}", tr("bench.results.saved_as")));
    rows.push(format!("{}\t{}", tr("bench.results.measured"), numbers(m)));
    if let Some(b) = job.base() {
        rows.push(format!("{}\t{}", tr("bench.results.baseline"), fmt("bench.results.baseline_value", &[&format!("{:.1}", b.fps)])));
    }
    for (i, (step, &p)) in job.steps.iter().zip(picks).enumerate() {
        let value = &step.values[p].label;
        let text = match job.ratio(i, p) {
            _ if p == 0 => fmt("bench.results.best", &[value]),
            Some((f, ..)) => fmt("bench.results.gain", &[value, &format!("{:+.0}%", (f - 1.0) * 100.0)]),
            None => value.clone(),
        };
        rows.push(format!("{}\t{text}", step.label));
    }
    rows.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_pads_end_the_run() {
        assert!(ends_it(&[0x1b], 0) && ends_it(&[0x41, 0x70], 0) && ends_it(&[], menu::TOGGLE) && ends_it(&[], menu::BACK));
        assert!(!ends_it(&[], 0) && !ends_it(&[0x41], menu::UP));
    }

    #[test]
    fn the_player_reads_what_is_tried_and_how_long_it_takes() {
        let told = |nth, tries: &[(&'static str, &'static str)], checks, left_ms| says(&bench::Told { nth, of: 33, tries: tries.to_vec(), checks, left_ms });
        let crowd = [("crowd_density", "65%"), ("traffic_density", "65%")];
        assert!(told(3, &[("draw_distance", "80%")], false, 61_000).contains("80%"));
        assert!(told(12, &crowd, false, 60_000).contains(tr("bench.step.density")));
        assert_eq!(told(1, &[], false, 0), fmt("bench.run.progress", &[&1, &33, &tr("bench.trial.base"), &1]));
        assert_eq!(told(33, &[], true, 61_000), fmt("bench.run.progress", &[&33, &33, &tr("bench.trial.check"), &2]));
    }

    #[test]
    fn the_player_hears_why_a_run_ended() {
        let said = told(&bench::Cut::Stopped("go stop1: never started".into()));
        assert!(said.contains("go stop1: never started"), "{said}");
        assert_ne!(told(&bench::Cut::NoWorld), told(&bench::Cut::Cancelled));
    }

    #[test]
    fn the_runs_own_reasons_are_known() {
        // (In English they read as the run writes them.)
        for why in ["the benchmark has too few frames of its first values", "the benchmark has too few frames of what it picked", "step 2 did not end within 5 minutes", "go stop1: never started"] {
            assert_eq!(darner_core::i18n::in_english(|| stop_reason(why)), why);
        }
    }

    #[test]
    fn a_run_without_a_result_has_a_page_too() {
        let mut job = Job::new(0, false, "", Vec::new(), Vec::new(), Vec::new());
        let of = |job: &Job| rows_without_result(job, "too slow").lines().map(|l| l.split_once('\t').unwrap().0.to_owned()).collect::<Vec<_>>();
        assert_eq!(of(&job), [tr("bench.results.goal"), tr("bench.results.saved_as")]);
        job.done.push((Trial::Base, Outcome::Measured(Measure { fps: 34.7, p99: 39.7, worst: 49.5, frames: 0 })));
        assert_eq!(of(&job), [tr("bench.results.goal"), tr("bench.results.saved_as"), tr("bench.results.measured")]);
        let page = rows_without_result(&job, "too slow");
        assert!(page.contains("34.7") && page.contains("too slow"), "{page}");
    }

    #[test]
    fn a_run_too_slow_names_what_it_never_turned_off() {
        let fixed = |pairs: &[(&str, &str)]| pairs.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())).collect::<Vec<_>>();
        let job = |pairs| Job::new(0, true, "main", fixed(pairs), Vec::new(), Vec::new());
        let mut all = job(&[("+ray_tracing", "hardware"), ("+ray_reconstruction", "1"), (DLSS5_KEY, "on")]);
        // (As the job comes back from its file.)
        all = Job::parse(&all.render()).unwrap();
        let names = [tr("bench.plan.dlss5"), tr("look.start.ray_reconstruction.label"), tr("look.start.ray_tracing.label")].join(", ");
        assert_eq!(still_on(&all), names);
        assert!(!rows_without_result(&all, "cut").contains(&names), "nothing was measured");
        all.done.push((Trial::Base, Outcome::Measured(Measure { fps: 21.8, p99: 89.5, worst: 97.3, frames: 0 })));
        assert!(rows_without_result(&all, "too slow").ends_with(&format!("{}\t{names}\n", tr("bench.results.still_on"))));
        assert_eq!(still_on(&job(&[("+ray_tracing", "off"), ("+ray_reconstruction", "0"), (DLSS5_KEY, "off")])), "");
        assert_eq!(still_on(&job(&[])), "");
    }
}
