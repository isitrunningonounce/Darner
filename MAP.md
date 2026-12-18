# Map of the repository

Where each kind of answer lives. Each line points at a file or folder and says what it answers; the answer itself is only in that file. A PR that adds, moves or removes a crate, app, tool, top-level doc or `docs/` page updates this map in the same PR. `crates/darner-core/tests/repo_map.rs` checks it.

## Rules and status

- `README.md`: What is Darner, how do I build it from source, and which runtime files does a source build need?
- `AGENTS.md`: What must every contributor and agent do before filing an issue, opening a PR or reviewing one? Which invariants must never break?
- `CONTRIBUTING.md`: Which checks do I run before a PR, and how do I become a triage or subsystem maintainer?
- `CARRY.md`: Which earlier Darner features does `base-next` still lack, and how is each one carried over?
- `PARITY.md`: What must be shown working before `base-next` replaces `main`?
- `NOTICE.md`: Which upstream projects does Darner's code come from, and under which licences?
- `CREDITS.md`: Who has worked on Darner?
- `.github/PULL_REQUEST_TEMPLATE.md`: What does a PR description have to say?

## Code

- `apps/darner/`: What does each `darner` command do? Where are startup, F1 rows and profiles?
- `crates/darner-core/`: Where do the user's files and caches live? What stops game data being written into the source tree?
- `crates/darner-formats/`: How are console texture layouts and data formats decoded?
- `crates/darner-game/`: What is specific to the title: its containers, build identities and code hooks?
- `crates/darner-gpu/`: How do D3D12.X commands and GPU memory run on host D3D12? Where are compiled pipelines cached on disk?
- `crates/darner-hle/`: How is the console's system API provided: input, audio, saves, storage?
- `crates/darner-loader/`: How is the title's x86-64 image loaded and run in-process, and where are its patches?
- `crates/darner-pe/`: How are PE32+ images and import libraries read?
- `crates/darner-pipeline/`: How is the user's game data converted offline into host formats?
- `crates/darner-shader/`: How are console shaders translated to host shaders, and what invalidates the shader cache?
- `crates/darner-tracy/`: How do I profile Darner with Tracy?
- `shaders/`: Where are the replacement shaders, and how is each one made?
- `locales/`: Where are the translated UI strings?

## Tools

- `tools/audio-tests/`: How do I run the audio tests away from Windows?
- `tools/bench-kit/`: Which save and route does a repeatable benchmark use?
- `tools/descriptor_locks.rs`: How does descriptor lock contention compare across modes?
- `tools/frame-report/`: How do two frame timing windows from a log compare?
- `tools/measure/`: How is one measured scene run turned into a shareable report?
- `tools/offline-store/`: How are the Offline Store launchers packaged?
- `tools/pr-groups/`: Which open PRs should be reviewed together?
- `tools/queue-report/`: When were GPU commands recorded and submitted?

## Player and developer docs

- `docs/setup-and-quickstart.md`: How do I set up Darner on Windows and move my saves?
- `docs/linux-proton.md`: How do I run Darner through Steam on Linux?
- `docs/building-on-linux.md`: How do I build and test Darner on Linux?
- `docs/releases.md`: Where do releases come from and what is in one?
- `docs/controls-and-input.md`: How do mouse and keyboard, pads and `controls.ini` work?
- `docs/controls-actions.md`: Which key does each game action have, and how do I rebind it?
- `docs/controls.example.ini`: What does a `controls.ini` look like?
- `docs/launchers/`: Which Windows launchers exist, and when would I use one?
- `docs/environment-variables.md`: Which `darner.exe` commands and `DARNER_*` switches exist, and what does each do?
- `docs/troubleshooting-and-crashes.md`: What does an exit code or crash address mean, and where are the logs?
- `docs/faq.md`: What do players ask most often?
- `docs/achievements.md`: How do achievements unlock and where is progress kept?
- `docs/f1-benchmark.md`: How does the F1 benchmark pick settings?
- `docs/dstorage-submit-benchmark.md`: How do I run the pending-command capacity benchmark?
- `docs/offline-store.md`: What does the Offline Store do for a player?
- `docs/offline-store-api.md`: How is the Offline Store built and integrated?
