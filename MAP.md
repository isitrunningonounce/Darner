# Map of the repository

An index of what is where. Search this file for a topic word, then open the path: the file or folder itself is the source of truth, and this map only points at it. Each line is a path, what it holds, and the topics to search for.

A PR that adds, moves or removes a crate, app, tool, top-level doc or `docs/` page updates this map in the same PR. `crates/darner-core/tests/repo_map.rs` checks it.

## Rules and status

- `AGENTS.md`: rules for contributors and agents. Topics: invariants, issues, duplicates, PR gate, project goals, non-goals, reviews, verdicts, release candidates, Forgejo API.
- `CONTRIBUTING.md`: PR rules and the checks to run before a PR. Topics: cargo checks, tests, platform gating, cache impact, maintainers, triage queues.
- `.github/PULL_REQUEST_TEMPLATE.md`: the PR description form. Topics: should this land, cache impact, evidence, testing boxes.
- `.github/ISSUE_TEMPLATE/`: issue forms. Topics: bug report form, feature request form.
- `.github/CODEOWNERS`: who reviews which paths. Topics: code owners, reviewers, admin-only paths.
- `CARRY.md`: earlier Darner features still to bring to `base-next`. Topics: port PRs, carry list, switches.
- `PARITY.md`: checks before `base-next` replaces `main`. Topics: parity checklist, switch-over.
- `README.md`: overview and building from source. Topics: build, runtime files, Agility SDK, DLSS, FSR, SDL3, data and cache folders, licence.
- `README.tr.md`: README.md in Turkish. Topics: Turkish, translation.
- `NOTICE.md`: upstream projects and licences. Topics: licence, upstream, attribution.
- `CREDITS.md`: contributors. Topics: credits, authors.
- `THIRD-PARTY-NOTICES.md`: licence texts for code adapted from other projects. Topics: licence, BCPack BC2, attribution.

## Code

- `native/crates/darner-pc/shaders/programs/same-surface/`: compiled variants for Shade behind leaves. Topics: distant ray-traced shadows, temporal history.
- `native/crates/darner-pc/src/engine/fast_sim/` holds opt-in Fast Simulation, including entity update rates, crowds, vehicles, the sound clock, simulation jobs and hook checks.
- `native/crates/darner-pc/src/television/` shows a Steam game of the player's own on the game's televisions and consoles: its window's picture, who has the pad, and how it is started and closed.
- `native/crates/darner-pc/src/render/vipt/`: VIPT, path traced light (experimental, off by default), with `vipt.rs` beside it. Topics: path tracing, ReSTIR, light cache, lamps, sun shadows, Ray Reconstruction guides, profiles.
- `native/crates/darner-pc/shaders/vipt/`: its programs, which `build_vipt.rs` compiles. Topics: path tracing, HLSL, DXC.
- `apps/darner/`: the `darner` command and app. Topics: commands, start, preload, F1 rows, profiles, mods, translate, zip-logs, play log, SDK downloads.
- `crates/darner-archive/`: every shader of the title out of the player's own game files. Topics: shader archive, shader containers.
- `crates/darner-core/`: shared plumbing. Topics: config, user folders, cache folders, source-tree guard, logging, switches, switch registry, locales loading, supersampling, run info.
- `crates/darner-coop/`: F1 > Online's multiplayer, Menyoo DX12's co-op engine. Topics: online, co-op, sessions, players, chat.
- `crates/darner-formats/`: console data formats. Topics: texture layouts, tiling, compressed textures, audio codecs.
- `crates/darner-game/`: title-specific code. Topics: containers, build identities, hooks, signatures, title settings, button prompts.
- `crates/darner-gpu/`: D3D12.X on host D3D12. Topics: command lists, GPU memory, heaps, descriptors, pipelines, PSO blobs, shader cache, upscalers, DLSS, FSR, frame generation, ray tracing, HDR, overlay, F1 drawing, device removal, residency, texture streaming, memory budgets, Reflex, latency, screenshots.
- `crates/darner-hle/`: the console system API. Topics: system modules, input, mouse, audio, saves, storage, DirectStorage, Bink video, networking, kernel, achievements, profiles, trainer.
- `crates/darner-loader/`: runs the title's x86-64 image in-process. Topics: loading, relocation, imports, thunks, TLS, threads, title patches, detours, crash handling.
- `crates/darner-mp/`: the multiplayer wire protocol and sync engine. Topics: online, protocol, synchronisation.
- `crates/darner-mp-relay/`: the room-code relay and hole-punching server. Topics: online, room codes, relay, NAT.
- `crates/darner-pack/`: makes the native program's `render.pack` from the player's own game files. Topics: native shaders, pack, making.
- `crates/darner-pe/`: PE32+ image reading. Topics: PE layout, sections, imports, import libraries.
- `crates/darner-pipeline/`: offline conversion of game data. Topics: asset conversion, conversion cache.
- `crates/darner-setup/`: the window that fetches NVIDIA's, AMD's and Intel's files at the first start, or with `darner setup`. Topics: installer, downloads, NFO, credits, music.
- `crates/darner-shader/`: shader translation. Topics: DXBC, DXIL, translator, rules by hash, shader cache key, cache invalidation.
- `crates/darner-tracy/`: profiler hooks. Topics: Tracy, profiling, zones.
- `native/crates/darner-input/src/engine/`: native input hooks. Topics: PS5 adaptive speed limiter, throttle, braking.
- `shaders/`: replacement shaders. Topics: replacement HLSL, shaders by hash.
- `locales/`: translated UI strings. Topics: translations, languages, i18n.

## Tools

- `tools/agent-kit/`: an opt-in Claude Code plugin for the ROADMAP loop. Topics: agents, roadmap, contributor tooling.
- `tools/audio-tests/`: audio tests that run away from Windows. Topics: audio, codecs, tests.
- `tools/bench-kit/`: the bench kit, one repeatable camera flight on native or Classic. Topics: benchmark, A/B, benchmark save, routes.
- `tools/descriptor_locks.rs`: descriptor lock benchmark. Topics: lock contention, descriptors.
- `tools/frame-report/`: compares frame timing windows from a log. Topics: frame times, percentiles, compare runs.
- `tools/measure/`: turns a measured scene run into a report. Topics: measurement, PresentMon, redacted report.
- `tools/pr-groups/`: groups open PRs to review together. Topics: PR review, overlap.
- `tools/queue-report/`: when GPU work was recorded and submitted. Topics: queue timing, submission.

## Player and developer docs

- `docs/setup-and-quickstart.md`: Windows setup. Topics: install, folders, consoles, laptop GPU, save migration.
- `docs/linux-proton.md`: playing through Steam on Linux. Topics: Proton, Steam, Steam Deck.
- `docs/building-on-linux.md`: building and testing on Linux. Topics: cargo-xwin, cross-compile, Wine tests.
- `docs/releases.md`: releases. Topics: what a release is, downloads, release names, updating, new versions, bug reports, zip-logs.
- `docs/controls-and-input.md`: controls. Topics: mouse and keyboard, pads, DualSense, SDL, `controls.ini`, mods folder, trainer.
- `docs/controls-actions.md`: game actions and keys. Topics: key bindings, shared buttons.
- `docs/controls.example.ini`: an example `controls.ini`. Topics: controls file.
- `docs/launchers/`: optional Windows launcher scripts. Topics: launchers, shortcuts, batch files.
- `docs/environment-variables.md`: commands and switches. Topics: `darner.exe` commands, `DARNER_*` switches, options.
- `docs/troubleshooting-and-crashes.md`: troubleshooting. Topics: exit codes, crash addresses, logs, `crashes.log`, device removal.
- `docs/faq.md`: common player questions. Topics: FAQ.
- `docs/kept-shaders.md`: which kept shaders an update makes again. Topics: shader pack, `shader-prints`, `CONVERTER`, `programs.txt`, preload mark.
- `docs/achievements.md`: achievements. Topics: unlocks, progress, pause menu.
- `docs/f1-benchmark.md`: the F1 settings benchmark. Topics: settings advisor, tuning, settings profiles.
- `docs/dstorage-submit-benchmark.md`: a DirectStorage benchmark. Topics: pending commands, capacity.
