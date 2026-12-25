# The bench kit

A repeatable benchmark for Darner. One command starts the title from a fixed save, flies a camera through the city
streets along a fixed route (about 170 s: a fast part at car speed, 20 m/s, and a slow part at 5 m/s, 8 m above the
street), records every frame, closes the title and puts your own saves back. Nobody touches the controller.

The same test runs on both engines in `darner.exe`: `-Engine native` (the default in `kit-config.example.json`) and
`-Engine classic`. The save, the button presses, the character over the camera, the wait for loading, the route, the
record and the report are the same for both; what differs is under "Native and Classic" below.

Compare numbers only with runs from the same PC, the same save and the same settings.

## Rule #1 still holds

Nothing from the game goes into the repository: not your save, not the kit's records of your runs, not pictures
(`-Shots`), not logs. That is why the kit runs from a **copy outside the repository** (step 1 below); it refuses to
run from `tools\bench-kit`. Post numbers (the scorecard, the report) as text; leave the pictures on your PC.

## What you need

| Thing | Notes |
|---|---|
| Windows 10/11 and Windows PowerShell 5.1 | the scripts are PowerShell 5.1 (the one built into Windows). |
| Your own copy of the title | the build Darner targets: its cached image is `darner-image-b99f876b74d4a77f*.dll` in your cache folder. The tools use fixed memory offsets of that build. Not included. |
| Darner built **with `bench-remote`** | see "Build" below. A build without the feature has no remote block and no camera: the flight never starts. Releases do not have it. |
| NVIDIA's DLSS / Streamline files | only with `"Dlss"` other than `"off"` or with frame generation; `darner get-dlss` fetches them. |
| Python 3 (64-bit) | with `numpy` (needed) and `Pillow` (only for `-Shots`): `python -m pip install numpy pillow` |
| Plenty of memory | a large page file helps. |

The tools read and write the title's memory from outside (Windows `ReadProcessMemory` / `WriteProcessMemory`) and
through Darner's shared remote block. Some anti-virus programs may dislike that.

## Set-up, step by step

1. **Copy the kit out of the repository**, to a folder whose path has no spaces and no commas, from the repository's
   root: `robocopy tools\bench-kit C:\bench\darner-bench-kit /E`. Run the same line again after you update `main`;
   it brings the shipped save (`save\bench-base`) along and leaves your `kit-config.json`, other `save\` folders,
   results and backups alone.
2. **Build**, from the repository's root. Classic alone needs only the last line; native's program is a workspace of
   its own and goes into `darner.exe`. Set `DARNER_NATIVE_LIST` too (`docs/environment-variables.md`): without that list
   native makes its pipelines during the flight:
   ```powershell
   cargo build --release --locked --manifest-path native\Cargo.toml --features darner-native/bench-remote
   $env:DARNER_NATIVE_DIR = "$PWD\native\target\release"
   cargo build --release --locked -p darner --features bench-remote
   ```
3. Fill in `kit-config.json` in your copy (the first run of any kit script makes it from `kit-config.example.json`):
   - `GameExe`: the full path of the title's executable
   - `LayerDir`: your Darner checkout (the folder that holds `target\release\darner.exe`)
   - `CacheDir`: a folder for Darner's caches, outside the repository (a few GB; created if missing)
   - `Python`: empty (or `python`, `py`) if Python is on your PATH; otherwise the full path of `python.exe`
   In JSON, write every `\` as `\\`. Paths may use `%LOCALAPPDATA%`. A relative path means "inside the kit copy".
4. **Make the shaders first.** A new build compiles its pipelines before the world is there, which takes longer than
   `bench.ps1` waits (300 s):
   `powershell -ExecutionPolicy Bypass -File C:\bench\darner-bench-kit\tools\preload.ps1 -Engine native`, and the same with
   `classic`. After every new build. Native's needs `native\darner.exe` beside the built `darner.exe`, which its first
   start makes; Classic's live saves folder is made by its first start.
5. **The fixed save is already there.** Every run starts from the same save: `save\bench-base\saves`, the owner's
   save, shipped with the kit (owner's decision, 2026-12-06; `save\README.md`). The character loads seated at the
   beach bar and "Bottom Right Prompts" is already Off; the file `save\bench-base\seated` makes `bench.ps1` add the
   stand-up push by itself. Nothing to copy: step 1 brought it along. Where the character starts does not matter
   for the route: the tools carry him there (the camera flight holds him 90 m above the camera from the route's
   first point on; `-InGame` holds him at the first point until he is there).
   Use your own save only when a task needs another spot, in its own folder (`save\mine\saves`, run with
   `-Base mine`), never over `bench-base`: `save\README.md` says how. Results from another save are not comparable,
   so name the save when you post them.
6. If PowerShell refuses to run scripts: `Set-ExecutionPolicy -Scope CurrentUser RemoteSigned`, or start each run
   with `powershell -ExecutionPolicy Bypass -File ...` as below.

## The one command

Close the title first (or add `-Restart`, which closes it for you), then:

```powershell
powershell -ExecutionPolicy Bypass -File C:\bench\darner-bench-kit\tools\bench.ps1 -Restart -NoPanel -Engine native
```

Before it touches your saves or starts the title, `bench.ps1` checks that `kit-config.json` is filled in, that the
title and `darner.exe` exist, that Python runs and has `numpy`, and that the live saves folder exists. If not, it
prints `REFUSED: ...` lines and `Nothing was changed.`

Useful extras: `-Shots` takes 5 pictures along the route (their frames are left out of the report); `-NoPanel` hides
the numbers panel; `-NoRecord` skips the per-frame record; `-KeepOpen` leaves the title running at the end (your
saves are then put back by the next run without `-KeepOpen`); `-Base <name>` uses `save\<name>\saves`;
`-Test <route>` flies `routes\<route>.txt`.

`-InGame` lets Darner itself fly the route (`route.rs`, `DARNER_BENCH_ROUTE`): nothing outside the process reads or
writes the title's memory during the flight. Runs with and without `-InGame` are not compared with each other. Native
has the code for it, but it has not been flown there.

## Native and Classic

- **Saves and settings.** Native has a Darner folder of the kit's own (`native\`): your saves are not touched, and every
  run starts with the kit's `settings.ini`. Classic uses your live settings (F1) and sets your saves aside during the run.
  To compare the two engines, make the settings in both the same yourself.
- **Drawing size.** With `"Dlss": "off"` native would draw 2/3 of the width and height, as the title does. The kit sets
  `DARNER_PC_SCALE=1`, so both draw every pixel.
- **Keyboard and mouse.** While the remote block is open they do not reach the native program, and the kit starts it
  with `DARNER_MNK=0`: TrueKeys counts a pad only while the game's window is in front, and the start would wait for ever.
- **What native has no figure for** (preparing, copies, card time) is 0 in the scorecard and missing in its record.
- `tools\check-kit.ps1` checks the scripts and paths of both without the game.

## What the summary gives

At the end `bench.ps1` prints, and keeps:

| What | Where |
|---|---|
| The scorecard: for the whole flight and each part, fps, frame times, where the time went, memory, read from Darner's log for exactly the flight's window | the PowerShell window |
| The per-frame report (`bench-report.py`): per part, fps (overall, median, slowest tenth), frame time median/p95/p99/worst, the share of each stage (preparing, copies, textures, card), how far texture loading fell behind, memory | the PowerShell window |
| One row per part per run, for comparing runs | `results\results2.csv` |
| The per-frame record (one CSV row per presented frame; columns: the top of `crates\darner-gpu\src\bench.rs`, native's in `native\crates\darner-pc\src\bench_remote\record.rs`) | `results\records\cam-city-<engine>-<date>-<time>.csv` |
| Memory before the launch, at the flight's start and end | the PowerShell window (`mem-snapshot.ps1`) |
| Pictures (`-Shots`) | `tools\bench-shot-<date>-<time>-NNNs.png`: for your eyes, not for the repository |

A run takes 4 to 5 minutes. Don't use the mouse or controller in the title's window during it. Run each side of an
A/B at least twice; the first run of a new `darner.exe` translates shaders and is slower, so compare from the second.

To re-read a record later, from the kit copy: `python tools\bench-report.py results\records\<record>.csv --segments
results\records\segments.txt` (set `DARNER_BENCH_RS` to your checkout's `crates\darner-gpu\src\bench.rs` for
`--selftest`).

## Putting the title back

Every way out of `bench.ps1` closes the title and copies your saves back. If you stopped it yourself (Ctrl+C, closed
the window): close the title (or run `bench.ps1 -Restart` again, which first puts things right). Your saves wait in
`<kit>\save-backups\before-bench\saves`; the next run copies them back at its end. By hand: copy that folder over your
`LiveSavesDir`, then delete `<kit>\save-backups\bench-in-progress.txt`.

The tools never edit the title's files, and nothing they change in memory survives closing the title.

## What is known to work, and what is not

- Flown on one PC (RTX 5070 Ti, driver 621.47): both engines clean over the whole route (camera drawn 100 % of the
  time, character held 100 %, route end reached).
- It is tied to one build of the title (above). Another build will most likely fail at the start:
  `FAILED: the character never left its seat` or `FAILED: camera route not clean`.
- Your own save: any open-world, on-foot save should do, as above. Report on the pull request or in an issue if yours
  does not.
- The fixed timings (title-screen presses until 44 s) suit a normal load. A much slower load may need changes in
  `tools\start-game-car.ps1`.
- Classic: the F1 menu's saved choices still apply except resolution, upscaler, frame rate, frame generation, HDR, window
  and controls; keep them the same between the two sides of an A/B.

## How it works (short)

- **The camera.** The title still builds its developers' camera "directors", but their working code was compiled out;
  one of them is an empty shell. The tools mark it as drawing and write their own camera frame (position, direction,
  field of view, focus far) into it every frame, through Darner's remote block. Nothing in the title's code changes.
- **The character above the camera.** The title fills traffic and people only around the character, so
  `cam-hover.py` holds him 90 m straight above the camera the whole time: the streets fill up and he is out of view.
- **Timing.** Darner applies the tools' values at the same point of every frame and writes one CSV row per frame,
  tagged with the camera's place and the route's part.

## The route format

`routes\cam-city.txt` is plain text:
- `SECONDS X Y Z [OVER]`: a keyframe. Seconds from the route's start; X, Y, Z = the camera's position in world metres,
  Z up; OVER = the height over the street, only written into the record. The camera moves in straight lines between
  keyframes; its heading follows the direction of travel, smoothed over 1.5 s. Anything after `#` is a comment.
- `# part: NAME FROM TO`: a scored part, from and to in route seconds; the record tags every frame with its part.
- `# shots: 15 40 64`: route seconds for pictures with `-Shots`. `# over-street: 8.0`: OVER for lines without one.

`routes\cam-city60.txt` is the first 65 s; `routes\cam-still.txt` holds the camera still at the start (for
flight-against-still A/Bs). To find a street's height for a new route, stand on it with the title running and run
`python tools\noclip.py where` from the kit copy.

## Settings (`kit-config.json`)

| Key | Default | Meaning |
|---|---|---|
| `GameExe` | (must set) | the title's executable |
| `Engine` | `native` | `native` or `classic`; `-Engine` of `bench.ps1` and `preload.ps1` wins |
| `LayerDir` | (must set) | your Darner checkout (holds `target\release\darner.exe`, built with `bench-remote`) |
| `CacheDir` | (must set) | Darner's cache folder for bench runs, outside the repository |
| `Python` | `python` from PATH | a bare name is looked up on PATH; anything with `\` is a path |
| `StreamlineDir` | `<LayerDir>\nvidia-sdk\Streamline\bin\x64` | NVIDIA's Streamline / DLSS files |
| `LiveSavesDir` | `%LOCALAPPDATA%\darner\data\7952987A\saves` | where Darner keeps the title's saves, if you moved them (`DARNER_HOME`, `darner.toml`). Read and restored, never moved |
| `LogsDir` | `%LOCALAPPDATA%\darner\logs` | where Darner writes its logs (the scorecard is read from them) |
| `ResultsDir` | `results` | records and `results2.csv` |
| `SaveBackupDir` | `save-backups` | where your own saves wait during a run |
| `Res`, `Dlss`, `FrameGen` | `1440`, `off`, `0` | resolution (`2160` or `4k`, `1440`, `1080`, `720`), DLSS mode (`off`, `dlaa`, `quality`, `balanced`, `performance`), frame generation (0 = off, 2-6; the fps counted are rendered frames either way) |
| `LayerSettings` | none | extra `DARNER_*=value` switches for every run  |
| `Native` | the kit's `native\` | what native keeps elsewhere: the same keys as above and `DataDir`. The folders for data, saves, logs and save backups must be set (a native run is refused without them); an empty `CacheDir` takes the key above |
| `AltLayerDir`, `AltCacheDir` | empty | a second build for `bench.ps1 -Build new`; set both (a second build needs its own cache) |

## What is in the kit

| Path | What it is |
|---|---|
| `kit-config.example.json` | the settings template; your copy's `kit-config.json` is made from it |
| `kit-config.ps1` | reads `kit-config.json` for the scripts, fills in defaults, refuses to run inside the repository |
| `tools\bench.ps1` | the one command: saves, launch, carrier, flight, scorecard, report, results, clean-up |
| `tools\start-game-car.ps1` | writes the controller replay (title-screen presses, optional stand-up) and starts the title through `play.ps1` |
| `settings.ini` | what every native run starts with |
| `tools\preload.ps1` | makes the shaders and pipelines of a new build, for one engine |
| `tools\check-kit.ps1` | checks the scripts and paths without the game |
| `tools\tape-remote.py` | plays the start's button presses through the remote block |
| `tools\play.ps1` | the launcher: Darner with the title, the cache, DLSS and the settings; optional RAM cap (off in benchmarks) |
| `tools\foot-ready.py` | waits until the character can be moved |
| `tools\cam-hover.py` | the carrier: holds the character 90 m above the camera along the route |
| `tools\cam-bench.py` | flies the camera along the route, tags every frame, takes pictures, checks the run was clean |
| `tools\camfly.py` | the free camera: takes over the empty debug director and pins the camera frame |
| `tools\foot.py` | finds the character's objects in memory and holds him through the remote block's pins |
| `tools\noclip.py` | memory access to the title (find the process, read/write, world positions) |
| `tools\route-go.py` | `-InGame`: asks Darner to fly the route and waits for it (needs `route.rs`) |
| `tools\vremote.py`, `tools\rclient.py` | client for Darner's remote block (pins, pads, tags, pictures, frame counter) |
| `tools\camloop.py` | the replay-table camera loop, imported by `noclip.py` |
| `tools\shot.ps1` | a picture of the title's window |
| `tools\score-run.ps1` | the scorecard from Darner's log for a time window |
| `tools\mem-snapshot.ps1` | free RAM, commit and the title's memory in one line |
| `tools\bench-report.py` | the per-part report of a per-frame record (standard library only) |
| `routes\` | the routes and the part names for the report |

The car flight of an earlier kit is left out (`-Car` is refused).
