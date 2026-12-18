# AGENTS.md — Contributor & AI Agent Rules for `TrustNo1/Darner`

Keep work focused, verified, and lightweight. All AI agents (Claude Code, Codex, Cursor, Copilot, custom harnesses) and contributors must follow these rules before creating issues, opening PRs, or posting reviews.

## Forge & Tools
- **The repository is on Forgejo, not GitHub:** issues, pull requests and releases are at https://git.gtahub.st/TrustNo1/Darner. `gh` talks to GitHub and does not work here.
- **Read through the Forgejo API:** no token needed, at most 50 items a page, and `q` matches titles and bodies. From PowerShell:
  ```powershell
  $R = 'https://git.gtahub.st/api/v1/repos/TrustNo1/Darner'
  # search open and closed issues (type=pulls for pull requests), words joined by +
  (Invoke-RestMethod "$R/issues?type=issues&state=all&q=<words>&limit=50") | % { "#$($_.number) [$($_.state)] $($_.title)" }
  # one issue or pull request, then its comments
  Invoke-RestMethod "$R/issues/<n>"
  (Invoke-RestMethod "$R/issues/<n>/comments") | % { "$($_.user.login): $($_.body)" }
  ```
- **Post on the site:** new issues through the forms at https://git.gtahub.st/TrustNo1/Darner/issues/new/choose, comments and pull requests in the web UI. An agent posting for someone uses that person's access token (Settings, Applications) and never writes it into a file, commit, log or comment.
- **There is no CI:** nothing runs on a push or a pull request. Run the checks in `CONTRIBUTING.md` Rule 4 yourself and say in the PR which ones you ran, on which commit.

## 1. Hard Invariants (Never Violate)
- **PSO blob scoping (`crates/darner-gpu/src/pipeline/blobs.rs`):** Never weaken native Windows per-adapter / per-driver / per-PIX scoping. `legacy_windows_blobs_are_ignored_and_incomplete_identity_reuses_only_memory` must pass.
- **Platform gating (`CONTRIBUTING.md` Rule 2):** AMD-only and Linux/Wine-only workarounds must be gated behind `is_amd()` / `on_wine()` so they never break Windows NVIDIA on `main`.
- **No binaries or copyrighted assets:** Never commit `.exe`, `.dll`, `.pdb`, `.zip`, game dumps, proprietary SDKs, or trademarked game titles.
- **Valid `locales/*.json`:** Every locale file must parse as valid UTF-8 JSON. No CI checks it, so run `node -e "for (const f of require('fs').readdirSync('locales')) JSON.parse(require('fs').readFileSync('locales/' + f, 'utf8'))"` before pushing a locale change.
- **Shader cache impact:** A PR that touches `crates/darner-shader/`, `shaders/`, or `crates/darner-gpu/src/shader_cache.rs` invalidates players' caches: mark it `PARTIAL` or `FULL` in the PR template, and `NONE` otherwise. Any new `crates/darner-shader/src/` module outside `emit/by_hash/*.rs` and `emit/sites/table.rs` must be registered in `darner_shader::sources()` (`crates/darner-shader/src/lib.rs`) so stale translations are never silently reused.

## 2. Issues & Bug Reports (NEVER Create Duplicates)
- **Start here:** #698 says how to tag issues and pull requests; the pinned #693 (the ROADMAP, paused) and #697 (roadmap ideas) say how tasks are proposed.
- **Claim before you start:** Comment `claim` on the issue and start once the maintainer replies `assigned to @<you>`. Comment `unclaim` to give it back.
- **Mandatory search before filing:** Before opening a new issue, **always search** open and closed issues and pull requests (see *Forge & Tools*).
- **Append to existing issues instead of opening a new one:** If a matching open issue already exists (same crash code, same GPU/driver symptom, or same feature), **post your hardware, build commit, and logs as a comment on that existing issue**. Do NOT open a duplicate.
- **Required fields for bug reports:** Exact **DARNER version/commit**, **cache state (`fresh cache` vs `existing cache` from which prior version)**, GPU + driver, OS/Proton, profile (`series-s` / `series-x`), env vars/mods, and `bin\darner.exe zip-logs` (plus `DARNER_D3D12_DRED=1` for `0x887A0005` / `0x887A0006` GPU hangs).
- **Stay strictly on-topic:** No speculative threads, off-topic chat, or logless one-liners.

## 3. Opening Pull Requests ("Should This Land?" Gate)
- **Check existing PRs first:** Search open and closed PRs (see *Forge & Tools*) before opening a competing PR; list any overlapping PRs in the description and explain why yours is needed or how it stacks.
- **Tag the title:** Start it with exactly one PR type tag, then `[MULDER]` if an agent opened it, then every area tag that applies, e.g. `[pr-fix][MULDER][memory][NVIDIA] Short description`. A bot turns each tag into a label (the list is in #698); check the labels appeared after posting.
- **Serve one Project Goal:** Every PR should clearly serve one of the 8 active goals. Name it in the PR template; goals are not labels.
  1. **shader-compile-speed:** Faster cold shader translation & pipeline compilation (bit-exact DXIL, zero visual regression)
  2. **pipeline-caching:** Reliable pipeline/blob caching & fewer rebuilds (preserving the blob scoping above)
  3. **stability-crashes:** Fixing crashes, hangs, watchdogs, DXGI device removals, and VRAM/RAM leaks
  4. **frame-pacing-perf:** Measurable CPU/GPU frame-time p99 & hitch reductions (backed by before/after A/B numbers)
  5. **visual-accuracy:** Fixing confirmed shadow/lighting/reflection/upscaler bugs (with before/after screenshots)
  6. **amd-linux-parity:** Bringing Windows AMD Radeon and Linux/Proton/SteamOS to parity cleanly behind runtime gates
  7. **input-audio-ux:** Fixing controller/KBM input bugs, audio stutter/crackle, and clean F10/launcher UX
  8. **security-ci:** Supply-chain hardening, CI speed/reliability, and anti-malware defenses
- **Explicit Non-Goals (will be declined or parked):**
  - **Env-var sprawl:** No new `DARNER_*` environment variables or `options.ini` switches unless the PR states a concrete plan to either promote it to default or remove it.
  - **Game mods / DMCA risk:** This repo is strictly a compatibility layer. Requests or PRs involving game content mods, copyrighted assets, trademarked icons/logos, or third-party repacks are off the table.
  - **Unmeasured micro-optimizations:** Perf PRs that add locks, `unsafe`, or code complexity without real before/after benchmarks or frame-time p99 numbers will be parked/declined.
  - **Blind prompt-driven PRs (no issue or reproduction):** Do not open PRs from vague prompts (e.g., "fix audio cracks", "optimize CPU") without a linked issue and concrete reproduction steps, log evidence, or a profiler hotspot on current `main`.
  - **Mega-PR bundles & speculative refactors:** One focused change per PR so `git bisect` stays clean.
- **Keep `MAP.md` current:** A PR that adds, moves or removes a crate, folder or doc updates `MAP.md` in the same PR. `crates/darner-core/tests/repo_map.rs` fails until it does.
- **State net cost:** In the PR body, state approximate lines added/removed, any new `DARNER_*` flags, and any new hot-path work.
- **Before / After evidence required for `perf`, `shader`, and `gpu` PRs:** Include measured numbers (`darner translate --jobs 8 <path>` wall time — pass the same input path for both measurements, or use the same `DARNER_GAME_DIR` when omitting the path — DXIL byte delta, FPS / frame-time p99, or VRAM/RAM delta). For `darner-shader/`, confirm both **wave32 (NVIDIA)** and **wave64 (AMD)** impact. For `darner-gpu/` / RT, check D3D12/Vulkan spec validity (Debug Layer / validation / DRED).
- **Regression test required (code/bugfix PRs):** Add a unit test covering the fixed edge case or invariant (not required for pure `docs/` or `locales/*.json` PRs).
- **Honest verification:** Only check build/test/hardware boxes you actually ran.
- **The test must fail without the fix:** Undo the fix, run the new test, and see it fail before you put the fix back. Say in the PR that you did. A test that still passes with the fix undone does not cover the bug.
- **Test the sequence, not one event:** When a fix queues, defers or caches input or state (clicks, keys, menu layout, settings), test a second event that arrives after the first one changed that state and before the next update, and input that arrives while it is suppressed (rebind, dialog) and is then let go.

## 4. Reviewing Pull Requests (Humans & Review Agents)
- **Step 1 — "Should This Land?" Gate (BEFORE line-by-line code review):**
  Ask first: *(1) Do we actually need this — is there a linked issue plus a real reproduction or profiled hotspot on `main`? (2) Does it add bloat, unnecessary complexity, or env-var sprawl? (3) Is it overengineered (could a smaller targeted fix do the job)? (4) Are there overlapping open PRs?*
  Every reviewer (human or AI) has 4 explicit verdicts:
  - **`APPROVE`** — Passes both "Should This Land?" and correctness/safety checks (with hardware A/B evidence when required).
  - **`REQUEST-CHANGES`** — Wanted change, needs concrete fixes or missing A/B hardware benchmarks.
  - **`PARK`:** Potentially useful, but missing proof, superseded by an active stack, or stale/unresponsive author; close with a clear summary so it can be reopened cleanly later (staff may add `status/superseded` or `status/stale`).
  - **`DECLINE`** (`wontfix` label): Fails the "Should This Land?" gate (non-goal, blind/unreproduced fix, bloat/overengineering, env-var sprawl, unmeasured complexity, or duplicate of a better PR); close rather than nitpicking forever.
- **Review related PRs together, merge separately:** When multiple open PRs touch the same issue, area, or non-hub files, review the group together, pick the merge order, and park/close duplicates — do **not** squash unrelated PRs into one mega-PR (keep `git bisect` intact).
- **Always read all existing reviews and comments first** so you never repeat already-raised points or miss fixes pushed in later commits.
- **Verify against the exact PR head SHA** and real source lines — never guess line numbers or spec rules.
- **Check that the new test catches the bug:** Undo the fix on the PR head and run the test. If it still passes, say so and say what you changed.
- **A reproduced bug blocks the merge:** When a review reproduces a bug on the PR head, the author fixes it or answers it on the PR before it merges.
- **Be concrete and concise:** Cite `file:line`, explain the exact bug/spec rule, and use `COMMENT` (not `APPROVE`) if runtime/hardware checks are still needed.
- **Build safety:** Building a PR runs its `**/build.rs` and applies its `**/.cargo/` and `**/Cargo.toml` changes on your machine. Read every changed line in those, and in launcher/shell scripts, before you build or run a first-time contributor's PR.

## 5. Release Candidates & Revert-First Policy
- **Soak before tagging stable:** Test release candidates on Windows NVIDIA, Windows AMD, and Linux/Proton (pre-release channels) before cutting a stable tag.
- **Revert first on regressions:** When a merged PR causes a confirmed visual, crash, or performance regression, **revert it first** cleanly instead of stacking speculative band-aid fixes on top of a broken commit.
