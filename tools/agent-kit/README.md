# darner-agent-kit

An opt-in [Claude Code](https://claude.com/claude-code) plugin for Darner ROADMAP work: the procedure an orchestrator
session follows for a row (claim, plan, task session, reviews, gates, bench-kit runs, PR, read-back, watch), a brief
template for the task sessions it starts, read-only forge scripts, a reviewer agent, and a clean-room guard.

**AGENTS.md is the only source of the project's rules.** The kit holds procedure and points to AGENTS.md for every rule;
where they differ, AGENTS.md wins. The kit follows AGENTS.md on what an agent may do unattended and tells the agent to
ask its user where the user wants more approval than that.

**Opt-in.** Nothing under `.claude/` uses it, and AGENTS.md and CLAUDE.md don't mention it: it does nothing until you
install it in your own Claude Code.

| Part | Path |
|---|---|
| Skill: the orchestrator's loop (session start, 13 steps, deadlines, work that isn't a row, S1 tests, clean rooms) | `skills/darner-roadmap/SKILL.md` |
| Skill: the task-session brief, with fix-PR, resume-a-PR and S1-test variants and a clean-room block | `skills/darner-subsession-brief/SKILL.md` |
| Agent: a read-only reviewer that knows the gate baseline, with a clean-room mode | `agents/darner-reviewer.md` |
| Hook: `cleanroom-guard` (see below) | `hooks/hooks.json`, `hooks/cleanroom_guard.py` |
| Reference: the forge (reading, posting, opening a PR, read-back, the PR body) | `reference/forge.md` |
| Reference: the bench-kit series sheet and the reasons behind it | `reference/ab-series-template.md` |
| Reference: how to run, count and report the gates | `reference/gates-baseline.md` |
| Reference: PowerShell, shell, session and guard pitfalls | `reference/pitfalls.md` |
| Script: ROADMAP #693 free rows, claims and deadlines, comments, one row; `-Feedback`, `-Tests`, `-TaskPr`, `-Overlap`, `-WaitFor` | `scripts/roadmap.ps1` |
| Script: a draft check before every post (CR, BOM, mojibake, placeholders, personal data, Claude Code line, SHA-256); `--live` read-back; `--pr` structure and title tags; `--brief` | `scripts/check_draft.py` |
| Script: a PR's title and body files from the draft, with hashes and the `--pr` checks | `scripts/pr-bodies.ps1` |
| Script: a results comment's final text (picture line, Claude Code line, LF, SHA-256) | `scripts/comment-body.ps1` |
| Script: how fresh a graphify graph is, and whether to suggest an update | `scripts/graph-check.ps1` |
| Script: launcher-style game checks (not benchmarks) with warm-ups, backups, header checks and a CSV; `-Restore` after a killed series | `scripts/unattended-runs.ps1` |

The scripts only read the forge's API (GET, no token), as AGENTS.md's own commands do, and post nothing. Posting and
pushing are described in `reference/forge.md` and done the AGENTS.md way.

## Requirements

- Claude Code, on Windows (the scripts are Windows PowerShell 5.1 or PowerShell 7).
- **Python 3.8 or newer** as `python` on the `PATH` (tested with 3.14), for the hook and `check_draft.py`. Standard
  library only; everything runs with `python -I`.
- Git Bash, which Claude Code uses for hooks on Windows. Without Python the hook can't start, and Claude Code then lets
  the call through: the guard is off, which the canary below shows.

## Install

From a checkout of Darner (the plugin loads in place from the checkout, so a `git pull` updates it at the next session
start or `/reload-plugins`):

```powershell
claude plugin marketplace add <checkout>\tools\agent-kit
claude plugin install darner-agent-kit@darner-agent-kit
```

Off again: `claude plugin disable darner-agent-kit@darner-agent-kit`. Removed: `claude plugin uninstall
darner-agent-kit@darner-agent-kit`, then `claude plugin marketplace remove darner-agent-kit`. The data folder below is
yours and stays.

## The data folder

`~/.claude/darner-agent-kit-data` (outside the repo) holds what belongs to you and your PC. Create it, and each file when
you first need it, from these templates:

- `config.json`: your forge login, the default of `roadmap.ps1 -User`:
  ```json
  { "user": "<your forge login>" }
  ```
- `this-pc.md`: the card, driver, CPU, RAM and OS (step 1 checks a row's `(needs: ...)` against them); where the saves and
  `darner-settings.txt` live; the bench kit's copy (`C:\bench\darner-bench-kit`); your noise floor (ROADMAP T7) and the
  cache state it was measured in.
- `kit-config.base.json`: a copy of the bench kit's `kit-config.json` set as AGENTS.md "The settings for ROADMAP tasks"
  says, with no task's leftovers. Every series starts from it.
- `gates-baseline.md`: the gate failures on unchanged `main`, so a PR is never blamed for them:
  ```
  # Gate failures on unchanged main <commit> (<date>)
  gate 1: <crate>: <n> errors | lint | file:line | first code line
  gate 2: ...
  gate 3: <test binary>: <failing test> (<why, if known>)
  ```
- `cleanrooms.txt`: one line per clean room: `<worktree> | <the .cleanroom lines, ;-separated> | <PR> | open/closed`.
  `roadmap.ps1 -Feedback` shows only who, what and when on the PRs of the open ones, never their text.
- `watch.txt`: other PRs `roadmap.ps1 -Feedback` should show replies on, one a line: `614  # S1 test, results comment <id>`.

## The clean-room guard

A Claude Code `PreToolUse` hook (not a git hook) on Read, Grep, Glob, Bash, PowerShell, WebFetch and the browsers'
navigate tools. It does nothing unless a worktree has a `.cleanroom` file at its root; then it refuses the calls that
would open that file's `never` paths, other copies of its `rewrite` paths, or its `ref`s: in other checkouts, in git
history (`git show`, `diff`, `log -p`, `blame`, `checkout`...) and in the forge's diff views. Its header in
`hooks/cleanroom_guard.py` describes the format. It is meant for licence rewrites, where the old code must not be read.

- It stays on for the rest of any session that touched a clean-room worktree (cwd or a target path), until that
  `.cleanroom` is removed: such a session's `git diff`/`show`/`log -p` need `-- <paths>` that leave the room's paths out.
- Is it on? In a clean-room worktree, `echo cleanroom-canary` must be refused.
- Input it can't read as JSON is let through; a bug in the guard refuses only where a clean room is in play.
- It matches shell commands heuristically: it refuses broadly and can still miss a command built to hide a path. The
  brief's clean-room rules still apply.

## Self-tests

Run all of them after any edit, from `tools\agent-kit`; each ends with "passed". The PowerShell ones run under both
Windows PowerShell 5.1 (`powershell`, what most players have) and PowerShell 7 (`pwsh`), if you have it.

```powershell
python -I hooks\test_cleanroom_guard.py                                # 106 checks
python -I scripts\check_draft.py --self-test                           # 35
foreach ($sh in 'powershell', 'pwsh') {
    if (-not (Get-Command $sh -ErrorAction SilentlyContinue)) { "$sh is not installed: skipped"; continue }
    & $sh -NoProfile -File scripts\roadmap.ps1 -SelfTest              # parsing only: no forge
    & $sh -NoProfile -File scripts\unattended-runs.ps1 -SelfTest      # the plan and the restore: no game
    & $sh -NoProfile -File scripts\pr-bodies.ps1 -SelfTest
    & $sh -NoProfile -File scripts\comment-body.ps1 -SelfTest
    & $sh -NoProfile -File scripts\graph-check.ps1 -SelfTest
}
```

A stand-in forge in a self-test is only as good as the answer it copies: build it from an answer captured under both
shells (5.1 gets the forge's `null` page as the string `"null"`, 7 as `$null`). A change to how a script reads the
forge also gets one live, read-only run under both. After editing, bump the version in `.claude-plugin/plugin.json`,
`.claude-plugin/marketplace.json` and the line under each skill's heading.

## An `unattended-runs.ps1` config

A `runs.psd1` in the run folder (outside the repo and the game folder). Fill in the SHA-256 from the builds, then
`-DryRun` first.

```powershell
@{
    Name   = 'x1'                                    # used in the backup names
    Root   = 'C:\darner-runs\x1'                     # the run folder: outside the repo and the game folder
    Repo   = 'C:\src\Darner'                         # play-rig.ps1 comes from <Repo>\scripts (default: this kit's checkout)
    # Each build is <Root>\<name>\darner.exe. Label = the DARNER_BUILD_NAME it was built with (the log header's version=).
    Builds = @{
        main = @{ Sha256 = 'FILL-AFTER-BUILD'; Label = 'x1-main-<commit>' }
        new  = @{ Sha256 = 'FILL-AFTER-BUILD'; Label = 'x1-<head>-on-<commit>' }
    }
    Order  = @('main', 'new', 'main', 'new', 'new')
    Set    = @('DARNER_SKIP_START=1')                # every run; DARNER_EXIT_AFTER_WORLD_S is added from ExitAfterWorldS
    ExitAfterWorldS = 60
    RunSet = @{ 5 = @('DARNER_SOME_SWITCH=1') }      # extra switches for single runs (run number = position in Order)
    HeaderRequire = @()                              # regexes the log's first line must match
    HeaderForbid  = @()                              # regexes it must not match
    ParseScript   = 'x1-parse.ps1'                   # optional, in Root: -Log <file> -Object; its properties go to results.csv
    WorldTimeoutMin = 10
    Warmup = @('main', 'new')                        # one uncounted run per build first: a new exe preloads shaders for many minutes
    WarmupTimeoutMin = 20                            # minutes a warm-up may take to reach the world
    SettleS = 30                                     # wait before each run
}
```
