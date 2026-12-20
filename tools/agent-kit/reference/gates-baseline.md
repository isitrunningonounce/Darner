# Darner gates: how to run and report them

**The list of failures on unchanged `main` is data:** `gates-baseline.md` in the kit's data folder
(`~/.claude/darner-agent-kit-data`, outside the repo; the README has its template). Never blame a PR for a failure on
that list; never call a failure "known" without comparing it file by file.

The gates are AGENTS.md's (there is no CI, and "CI passed" is never written), with two flags added so one failure
doesn't hide the rest:

```
cargo clippy --workspace --all-targets --locked --keep-going -- -D warnings                  # gate 1
cargo clippy --workspace --all-targets --all-features --locked --keep-going -- -D warnings   # gate 2
cargo test --workspace --locked --no-fail-fast                                               # gate 3
```

Copy them as written. Run them one at a time, in the background, never while `darner.exe` runs. Without
`--keep-going`, clippy stops at the first crate with errors and never lints the crates after it; without
`--no-fail-fast`, tests stop at the first failing binary.

**Counting a log for the comparison** (Git Bash, from the notes folder):

```bash
grep -A1 -E '^error(\[|:)' gate1.log | grep -oE -- '--> [^:]+' | sort | uniq -c   # clippy errors per file (same for gate2.log)
grep -E 'could not compile' gate1.log                                              # per-crate totals
grep -E '^ +Running |^test result' gate3.log                                       # each test binary and its counts
grep -E 'FAILED|^POLICY:' gate3.log                                                # failing tests, and the files the policy test names
```

**Known false failure:** `darner-loader`'s `load_probe` (`loads_binds_and_calls_probe`) fails when its test binary is a
stale one built in another worktree that no longer exists (it keeps that worktree's `CARGO_MANIFEST_DIR`). Touch
`crates/darner-loader/tests/load_probe.rs`, run `cargo test -p darner-loader --locked --test load_probe`, and say in the
PR that it was rerun and why. It counts against the PR only if it still fails.

- **Who and when:** the task session runs them, on the orchestrator's `REVIEWS AGREE at <sha>: run the gates` message
  and on that commit (a gate run beside a review goes stale when the review finds something). The orchestrator checks the
  logs with the counting commands above. With no task session left, the orchestrator runs them.
- **Where:** on a local merge of the PR's head into the current `upstream/main`, in a detached worktree (what would land).
  The head itself is enough only if, after `git fetch upstream`, `git merge-base HEAD upstream/main` prints the same
  commit as `git rev-parse upstream/main` (the branch already holds all of `main`).
- **A baseline file the PR changes:** compare the error lines themselves, `main` against the merge (the data file lists
  them as `lint | file:line | first code line`). The count alone can hide one error fixed and one added.
- **`main` moved past the data file's commit:** for every failure not on the list, run the same gate on unchanged
  `upstream/main` in another detached worktree. It is the PR's only if it fails on the merge and passes on `main`. Then
  update the data file from that run (commit, date, list, error lines).
- **No Rust, Cargo or build files changed** (scripts, docs): `cargo xtask policy` only; the PR says why the gates didn't run.
  Its failures are compared with the data file like the gates' (unchanged `main` may already fail on files listed there).

## How to report it in a PR

> Gates run on that revision: the three from AGENTS.md (clippy with `--keep-going`, tests with `--no-fail-fast`), on <the merge with `main` <commit>>. Each fails exactly as unchanged `main` <commit> does: (the list, condensed). <One of: "None of the failures is in this PR's files." / "`<file>` is on that list and this PR changes it: its error lines are the same on both sides.">

Fill every `<...>`: markdown hides one that is left in, and `check_draft.py` reports it.
