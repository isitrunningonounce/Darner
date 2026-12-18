# Contributing to darner

Thank you for helping improve `darner`! Because this project moves fast across Windows NVIDIA, Windows AMD, and Linux/Proton, please follow these guidelines so maintainers can review and merge your work quickly and safely.

## Pull Request Rules
1. **Keep PRs small and focused.** One PR = one bug fix, optimization, or feature. Large multi-feature PRs are hard to bisect and will be asked to split.
2. **Never break Windows NVIDIA Stable (`main`).** Any AMD-only or Linux/Wine-only workaround must be cleanly vendor-gated (`is_amd()`, `on_wine()`).
3. **State cache impact honestly.** Any change to `crates/darner-shader/` or `shaders/` invalidates users' compiled shader/pipeline caches — note `NONE`, `PARTIAL`, or `FULL` in the PR template.
4. **Add tests that fail without the fix, and report real hardware honestly.** Undo the fix and check that the new test fails before you open the PR. Always run:
   ```pwsh
   cargo test --workspace
   cargo check --workspace --features diagnostics
   cargo build --release -p darner
   ```
   Clearly state whether a change was tested in-game (and on which GPU/driver/OS) or unit-tested only.
5. **Respect `blobs.rs` scoping.** Native Windows PSO blobs must stay scoped by adapter, driver version, and PIX mode (`legacy_windows_blobs_are_ignored_and_incomplete_identity_reuses_only_memory` must pass).
6. **Zero copyrighted or binary files.** Never commit `.exe`, `.dll`, `.pdb`, game files, dumps, keys, or piracy/repack links. All contributions are licensed under **GPL-3.0-or-later**.
7. **Keep `MAP.md` current.** A PR that adds, moves or removes a crate, folder or doc updates `MAP.md` in the same PR; `crates/darner-core/tests/repo_map.rs` checks it.

## Becoming a Triage or Subsystem Maintainer
Active contributors with a track record of clean, well-tested PRs or accurate log triage may be invited to:
1. **Triage role:** label issues, request missing `zip-logs`, close verified duplicates.
2. **Subsystem Reviewer / Maintainer:** review PRs in your area of expertise (GPU/D3D12, Shaders, AMD, Linux/Proton, Audio, Input). There is no CI, so every merge to `main` needs a PR review and the checks in Rule 4 run by hand; release tags (`v*`) remain repository-admin only.

### Maintainer Triage Queues
Filter by label on https://git.gtahub.st/TrustNo1/Darner (the labels are explained in #698):
- **Pull requests waiting for a tester:** the `status/needs-test-report` label
- **Pull requests ready for review:** the `status/ready-for-review` label
- **Issues waiting on the reporter:** the `needs-info` and `needs-logs` labels
