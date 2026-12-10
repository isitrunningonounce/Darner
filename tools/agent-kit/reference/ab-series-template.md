# {{ROW}} bench-kit series

**This file is the kit's one home for bench-kit series.** The project's rules are AGENTS.md "Benchmarks" and the
ROADMAP's "Measuring" paragraph; this sheet is how the kit follows them. Part 1 is the sheet: copy it into the task's
notes folder as `ab-series.md`, fill every `{{...}}`, delete the lines of the case that doesn't apply (one build or two),
and agree it with your user before the first run: the runs need their PC, untouched, for the whole series. Part 2 is
why the sheet says what it says: read it before filling the sheet, and leave it out of the copy.

Any change to an agreed sheet (another arm, more runs, a rerun) is a new sheet.

---

## Part 1: the sheet

Build under test: {{ROW}} `{{HEAD}}` (branch `{{BRANCH}}`, on `main` {{MAIN}}). {{ONE_EXE_OR_TWO_BUILDS}}.
For an S1 test of someone else's PR: the PR's head merged locally onto `main` in its own worktree, never pushed.

Time: {{RUNS}} runs of about 4.5 min, about {{TOTAL_MIN}} min in all; the PR or the results are due {{DUE_AT}}Z.

Runs start only after the gates or tests have finished (no cargo job during a game run).

1. **Posts first.** Post anything the task needs (claims, questions, the `testing` reply, comments) before this step,
   or after step 11. Close other programs (AGENTS.md "Benchmarks"). No mouse, keyboard or controller input during runs.
2. Refresh the kit copy from `{{KIT_SOURCE}}` (the worktree at the commit named above; for a row that changes the kit
   itself, say which side's kit both arms use): `robocopy {{KIT_SOURCE}}\tools\bench-kit C:\bench\darner-bench-kit /E`.
   Robocopy's exit codes 1 to 7 mean it copied; 8 and above are errors.
3. Back up `C:\bench\darner-bench-kit\kit-config.json` (hash recorded), copy in the clean base
   `kit-config.base.json` from the data folder, and set only:
   - **One build, a switch on and off:** `LayerDir` = `{{WORKTREE}}`, `CacheDir` = {{CACHE_DIR}}. `LayerSettings`: off
     arm `{{OFF_SWITCHES}}`; on arm `{{ON_SWITCHES}}`. Both arms share one exe and one cache, so their cache states are
     equal. The play-warmed cache is fine only when the row changes no shader, pipeline or cache code; otherwise a new,
     empty folder in the notes folder, warmed as in step 6.
   - **Two builds (main against a branch, or against a PR):** `LayerDir` = `{{MAIN_WORKTREE}}` with `CacheDir` =
     `{{NOTES}}\cache-main`, and `AltLayerDir` = `{{BRANCH_WORKTREE}}` with `AltCacheDir` = `{{NOTES}}\cache-new`. Both
     folders are new and empty. **Never the play-warmed cache (`DARNER_CACHE_DIR`, else `cache` in `DARNER_HOME` or `%LOCALAPPDATA%\darner`) on one side.** Record the
     play-warmed cache's file count and size before and after; it must not change.
   - The default path: {{DEFAULT_PATH_NOTE}} (for example `DARNER_THIN=0` on both arms when the change is bypassed with
     thin lists on, and the PR says so).
4. Build: `cargo build --release --locked -p darner --features bench-remote` (record each exe's SHA-256).
5. Back up the live saves and `darner-settings.txt` with a SHA-256 list (their paths: `this-pc.md` in the data folder).
   Write the settings file's lines into `ab-details.md`: the results must say what the F1 choices were.
6. Runs, each `powershell -ExecutionPolicy Bypass -File C:\bench\darner-bench-kit\tools\bench.ps1 -Restart` (the
   branch's build adds `-Build new`):
   - **Warm-ups, not counted.** One build on the play-warmed cache: one warm-up for the new exe. A new cache (two builds,
     or one build on its own cache): a cold run and then more warm-ups until one ends clean, at most {{MAX_WARMUPS}}
     runs a side (3 is usual). A run on a cold cache often ends `FAILED: camera route not clean`: that is expected for
     a warm-up, and the stop rule in step 10 doesn't apply to it. If the last allowed warm-up still isn't clean, stop
     and report.
   - **Gate before counting (two builds):** each side's last warm-up ended clean, and their "pipelines made in flight"
     are within {{GATE_RANGE}} of each other. That figure is always `pipe_made` in `bench-report.py`'s "all tagged rows"
     (rerun on the record when the printed report is cut short), never a sum of segments. Otherwise stop and report.
   - Counted runs {{FIRST}}-{{LAST}}: {{ORDER}} (alternating the arms, at least two a side). The last pair adds
     `-Shots` (5 pictures each at the same spots, both sides in the same cache state).
7. **Proof the change ran:**
   - Your own change: the "on" arm's warm-up or first run shows {{LOG_LINE_OR_COUNTER}}. Without it, stop before the
     counted runs and report.
   - Someone else's PR that adds no log line or counter (S1): prove the build ran instead. Each log names the right exe
     and cache folder, and the build's own cache fills. The report states as a gap that no log shows the changed path.
8. Ray tracing on (AGENTS.md "Benchmarks"; if the PC can't, see Part 2).
   Other F1 settings unchanged and the same for every run. Check each run's log for the arm's switches, exe and cache
   folder.
9. Before each run: no cargo, rustc, clippy-driver or other darner running.
10. Stop at the first counted run that is not clean, FAILED, REFUSED, crashes or hangs, and report; no rerun without a
    new sheet. After each run, one line to the orchestrator: log name, exe and cache folder, ray tracing, clean or not,
    loaded and made-in-flight pipelines.
11. Afterwards: copy the base config back, check the saves and settings against their hashes. Your user compares the
    last pair's pictures (`tools\bench-shot-*.png` in the kit copy; they stay on the PC, AGENTS.md Rule #1) for the
    one line on the picture. Both sides drop draws while pipelines are still being made, so a missing object alone
    isn't a finding.
12. Report only the kit's own figures (AGENTS.md "Benchmarks", "What to post"); full outputs in `ab-details.md`, each
    run in a collapsed `<details>` block.
    - Two measures, labelled: `bench-report.py` leaves out the picture frames (`--exclude-presents <record>.shots.txt`);
      the scorecard row in `results2.csv` doesn't.
    - Two builds: per counted run, the kit runs its cache had before it, pipelines loaded (the last `host pipelines all
      made` line), pipelines made in flight, and dropped draws (`draws dropped for pipelines not made yet`, whole log).
    - Per arm, the min-max spread. A difference smaller than the noise floor or the spread of either arm is no
      difference (AGENTS.md "What counts"). The floor measured on this PC and its cache state: `this-pc.md`.

---

## Part 2: the rules behind the sheet (not copied into it)

**Which tool**
- **Benchmarks and every A/B: the bench kit** (AGENTS.md "Benchmarks"). ROADMAP "Measuring" says which tasks need it.
- **`scripts\bench.ps1`** only for what the kit doesn't measure (flicker, crash records, private bytes/commit soak,
  `summary.json`). Its numbers are never compared with the kit's.
- **Other game checks** (not benchmarks: crashes, logs, a switch seen working): launcher-style runs with the kit's
  `unattended-runs.ps1` (a `runs.psd1` from the README's example, then `-DryRun`, then the real run), builds in a run
  folder outside the repo. Always in the background. List every new exe under `Warmup` in the config: its first start
  preloads shaders for many minutes even with `-Preload no`. Your user must not press PLAY while a series runs.
  Afterwards check that `<Root>\rig-launcher.json.before-<Name>` is gone; if it is still there, the restore didn't
  happen: run `unattended-runs.ps1 -Config <the same runs.psd1> -Restore` before anything else.

**What leaves the PC**
- Read logs only after the process exited. Logs leave the PC only with user names, PC names and tokens removed
  (AGENTS.md "Opening an issue"). Pictures and records stay on the PC.
- `check_draft.py` looks for user-folder paths and the PC's name in a draft before it is posted.

**Ray tracing**
- On, as AGENTS.md "Benchmarks" says.
- If the PC can't run a series with it on, ask staff on #693 before the series, and say so in the results.

**The changed code must be shown to run**
- The warm-up of the "on" arm (or its first run) needs a log line or counter from the changed code; if there is none,
  stop the series and tell your user. A default such as `DARNER_THIN=1` can route around the changed code entirely.
- Plan that evidence with the code: a counter or a once-per-kind info line, not one that stops after the first few calls.

**Runs and caches**
- Re-copy the kit after every pull; it keeps `kit-config.json` and results.
- `kit-config.json` starts from the clean base in the data folder, never from what the last task left (a leftover
  switch or a `LayerDir` pointing at a deleted folder spoils a series). `Res` `1440`, `Dlss` `off` come from the base
  (AGENTS.md "The settings for ROADMAP tasks"). Copy the base back after the series.
- Each side at least twice, counting from the second run of a new exe (AGENTS.md "Like with like"). The kit sets
  `DARNER_CACHE_DIR`, so a new exe has no first-start preload window.
- One build with a switch on and off: change `LayerSettings` between runs, alternating the arms; both share one cache.
- **Why two builds both get new caches:** `bench.ps1` ends the game with `Stop-Process -Force` (no save at exit), and
  under host memory pressure darner saves its pipeline library at most every 600 s (`pipeline/library.rs`,
  `SAVE_EVERY_PRESSURED`). So kit runs may never warm a cache to a play-warmed level, and a new cache against a
  play-warmed one compares pipeline building, not the change. Say in one line, when you show the sheet, that both sides
  start cold.
- **Warm-ups on a new cache:** a cold run often ends `FAILED: camera route not clean`. Plan up to three uncounted
  warm-ups a side until one ends clean. The stop rule applies to counted runs.
- `{{GATE_RANGE}}` has no settled value: propose one with the sheet and say what the last warm-ups showed.
- **Pictures:** `-Shots` on the last counted pair, both sides in the same cache state; your user looks at them.
- Back up the saves and settings with hashes; the kit swaps the saves for its own and puts them back, so check the
  hashes after the series.

**Reporting**
- Only the kit's own figures: each run's scorecard, `bench-report.py` output and `results\results2.csv` rows. Never
  numbers from a script of the session's own: they disagree with the scorecard.
- When the printed report is cut short, rerun `bench-report.py` on the record.
