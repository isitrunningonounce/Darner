# Setup, Quick Start & Save Migration Guide

> **Important:** This repository (**Darner**, `github.com/TrustNo1/Darner`) contains **only** the open-source `darner.exe` compatibility layer (`GPL-3.0-or-later`). It contains **no** game files, assets, or proprietary SDK DLLs.

---

## 1. Prerequisites & Folder Layout

> [!NOTE]
> **Current releases ship a single `darner.exe`.** Put it in any folder you like — that folder is what this document and older packages call `Darner\bin\`. There are no `.cmd` or `launch.ps1` files in current releases; set `DARNER_*` variables in PowerShell before running `darner.exe`, or change settings in the **F1** menu.
>
> Example: `$env:DARNER_DISPLAY_MODE = 'borderless'; & "C:\Games\Darner\darner.exe" run ...`
>
> The FULL.zip layout below (with `configure.cmd`, `series-s.cmd`, `series-x.cmd`, and `launch.ps1`) remains valid for older packages; new installs only need the single exe and the files `darner.exe get-dlss` / `get-fsr` fetch.

To run the game, you need **two things**:
1. **Your unpacked game folder** containing `game_scarlett_master.exe`, the `.rpf` archives (`appdata0.rpf`, `common.rpf`, `levels.rpf`, etc.), and `data\ttdb\graphics\ttdb_graphics.ttpf` (`34,411,776` bytes).
2. **`darner.exe`** (current releases: a single exe; older FULL.zip packages: the full `Darner\` folder with `configure.cmd`, `series-s.cmd`, `series-x.cmd`, `options.ini`, `bin\dlss\`, `bin\fsr\`, and `bin\shader-replace\`).

> [!WARNING]
> **If using an older FULL.zip package, download a `...-FULL.zip` release package (not "Source code (zip)")!**
> Running `darner.exe` outside a `Darner\bin\` folder without `shader-replace\` will fail immediately with:
> `Error: no replacement shaders: none of these folders exists: ...\shader-replace`
> Download the **`...-FULL.zip`** for your channel from [**Releases**](https://git.gtahub.st/TrustNo1/Darner/releases/latest) for a first install, or extract **`...-UPDATE.zip`** over an existing `Darner\` folder to update without losing saves or caches.

Expected `Darner\` folder layout:
```text
Darner\
├── configure.cmd
├── series-s.cmd
├── series-x.cmd
├── options.ini
├── controls.ini          (optional — see docs/controls.example.ini)
├── game-dir.txt          (created by configure.cmd)
├── mods\                 (optional — drop .dll / .asi trainers here)
├── mfg\                  (optional — drop external winmm.dll / MFGUnlocker.dll here; also needs bin\streamline\ and DARNER_MFG_UNLOCKER=1)
└── bin\
    ├── darner.exe          <-- replace this with the Darner release binary
    ├── launch.ps1
    ├── SDL3.dll          (optional — not in the package; for Switch Pro, 8BitDo and generic pads, see docs/controls-and-input.md §3)
    ├── dlss\               (DLSS; can also hold the Streamline DLLs)
    ├── streamline\         (optional — NVIDIA Streamline: sl.interposer.dll, sl.common.dll, sl.dlss_g.dll, sl.reflex.dll, sl.pcl.dll; needed by MFG Unlocker, also used when DARNER_FG_BACKEND=streamline)
    ├── fsr\
    ├── mfg\                (optional — MFG Unlocker winmm.dll, alternative to Darner\mfg\)
    └── shader-replace\
```

---

## 2. Step-by-Step First Launch

### Step 1 — Point Darner to your game folder
Double-click **`configure.cmd`** inside your `Darner\` folder and select your unpacked game directory (the folder containing `game_scarlett_master.exe`). This writes `game-dir.txt`.

### Step 2 — Apply the NVIDIA Shader Heap Fix (NVIDIA GPUs only)
By default, NVIDIA's D3D12 driver limits the shader heap to **512 MiB**, which causes **`exit -2005270523` (`0x887A0005` Device Removed)** right after the loading screen.

With Darner's `darner.exe`, you **do not** need NVIDIA Profile Inspector. Open **Windows PowerShell as Administrator** and run **one** line (replace the path with your actual `Darner\bin\darner.exe` path):

- **For 12 GB+ VRAM cards** (RTX 3060 12GB, 3080 12GB, 3090, 4070+, 5070+, 5080, 5090):
  ```powershell
  & "C:\path\to\Darner\bin\darner.exe" nv-profile --mb 2048
  ```
- **For 8–10 GB VRAM cards** (RTX 3060 Ti, 3070, 3070 Ti, 3080 10GB, 4060, 4060 Ti 8GB):
  ```powershell
  & "C:\path\to\Darner\bin\darner.exe" nv-profile --mb 1024
  ```

*(You can check the current setting anytime without admin rights using `& "C:\path\to\Darner\bin\darner.exe" nv-profile`.)*

### Step 3 — Laptop / Dual-GPU Users: Dedicated GPU Selection
Since **v1.1.8 (#852)**, `darner.exe` automatically prefers high-performance hardware D3D12 adapters that support Enhanced Barriers and skips integrated GPUs that lack it. If your laptop still routes `darner.exe` to an iGPU (e.g., `exit -1073740791` / `WaterTarget`), also set it manually:
1. Open **Windows Settings > System > Display > Graphics**.
2. Click **Add desktop app** and select `Darner\bin\darner.exe`.
3. Set GPU preference to **High Performance** (your dedicated RTX / Radeon GPU).

### Step 4 — Choose `series-s.cmd` or `series-x.cmd` by VRAM

| GPU VRAM | Recommended Launcher | Recommended `options.ini` | Recommended `F10` Menu Settings |
|---|---|---|---|
| **16–32 GB** (RTX 4080/4090/5070 Ti/5080/5090, RX 7900/9070 XT) | `series-x.cmd` | `stream_budget = default` | DLSS/FSR Quality, Frame Gen 2x–4x, Reflex On |
| **12 GB** (RTX 3060 12GB, 4070, 5070, RX 6700 XT / 9060 XT) | `series-s.cmd` *(or `series-x.cmd` w/ budget)* | `stream_budget = 3000` (if Series X) | DLSS/FSR Quality or Balanced, Frame Gen 2x |
| **8–10 GB** (RTX 3070, 3070 Ti, 3080 10GB, 4060 Ti 8GB) | **`series-s.cmd`** | `stream_budget = 2500` (8 GB cards: auto ≈2500 if unset) | DLSS Quality or Balanced, Frame Gen 2x, Texture Detail Default/-1 |
| **6 GB** (RTX 2060, 3060 Laptop, 4050 Laptop — *tight!*) | **`series-s.cmd`** | `stream_budget = 1500` | DLSS Performance, Texture Detail -2, close browsers/overlays |

> [!NOTE]
> **Do I always launch via `series-s.cmd` or `series-x.cmd`?**
> Yes! Do **not** double-click `darner.exe` directly — `series-s.cmd` and `series-x.cmd` set `DARNER_CACHE_DIR`, `DARNER_DATA_DIR`, `DARNER_DLSS_PATH`, and `DARNER_FSR_PATH`. You can right-click `series-s.cmd` or `series-x.cmd` and click **Send to > Desktop (create shortcut)** for one-click launching.
>
> **Prefer separate one-click launchers for KB+M, Xbox, and PlayStation gamepads?** See [docs/launchers/README.md](launchers/README.md) for pure-ASCII `.bat` templates with matching on-screen prompts (`keys` / `xbox` / `playstation` + DualSense adaptive triggers).

### Step 5 — Wait for Shader Precompilation at Startup!
On first launch (or after clearing `Darner\cache`), **all keyboard, mouse, and controller input is intentionally held** until the pipeline compilation counter at the top of the window reaches 100%. Once `play.log` prints:
```text
pipelines: every queued one is made, the title gets its input
```
your controller, keyboard, and mouse will immediately work!

Right after the counter reaches 100%, the title lands on its idle screen, which can look like a plain grey screen that waits for a **Start** press — that is expected, not a hang. Press **Enter** (keyboard) or **Start**/**A** (controller) to continue to the title menu.

---

## 3. Updating GPU Drivers, Moving the Cache, or Updating `darner.exe`

- **Driver updates (v1.1.7+):** Native Windows pipeline caches are automatically scoped by adapter, driver version, D3D12 runtime and PIX mode (`cache\pipelines\blobs-windows-v2-<adapter>-<driver>-<runtime>-plain`, PR #376), so driver updates safely create a fresh folder without colliding with old blobs, and a release (which carries Microsoft's Agility SDK runtime) and a source build (Windows' own runtime) keep separate folders instead of replacing each other's pipelines. The first start after this change takes over the older `blobs-windows-v1-...` folder. You can delete older driver folders (or the legacy `cache\pipelines\blobs\` folder) to reclaim ~6 GB of disk space.
- **Move pipeline cache to another drive (#512):** Set `DARNER_PIPELINE_CACHE_DIR=D:\darner-pipelines` or add `pipeline_cache_dir = D:\darner-pipelines` in `data\7952987A\settings.ini`.
- **Faster first compilation on Windows:** Optionally run `2b-Optional-Defender-Exclusion-RunAsAdmin.bat` (included in Windows zips) to exclude `cache\pipelines` from real-time antivirus scans.
- **Deleting `Darner\cache` never touches your saves** — saves always live in `Darner\data\`.

---

## 4. Migrating Game Saves

Saves from earlier Darner builds and other ports of the title are compatible because they use the same Xbox save container format — **as long as you copy BOTH `saves` and `storage` into the exact folder level**:

1. **Close the game completely.**
2. Open your source save directory:
   - **Earlier Darner builds:** `%LOCALAPPDATA%\darner\data\7952987A\`
   - **Other ports:** their own `data\7952987A\` folder
3. Copy **both** the **`saves`** folder and the **`storage`** folder.
4. Paste both folders into the active data directory's `7952987A` folder:
   - **Bundled-launcher example** (`series-s.cmd` / `series-x.cmd`): `Darner\data\7952987A\saves\` and `Darner\data\7952987A\storage\`, because those launchers set `DARNER_DATA_DIR` to the package's `data` folder.
   - **Custom launcher / custom data directory**: `<data_dir>\7952987A\saves\` and `<data_dir>\7952987A\storage\`, where `<data_dir>` is the effective `DARNER_DATA_DIR` value. Run `darner.exe config` in the same environment to see it.



> [!IMPORTANT]
> If you only copy `saves` without `storage`, or accidentally create an extra nested folder (`Darner\data\7952987A\7952987A\saves`), the game will treat the profile as empty, start from scratch, and overwrite it! Always keep a backup copy first.

---

## 5. Using `darner` Inside AmericasLauncher (Optional)

Darner does not require an external launcher, but if you want to build and launch Darner from **AmericasLauncher** (credit to `u/xI_AM_AFRICAx`):

1. Close **AmericasLauncher**.
2. Open `<AmericasLauncher>\Data\runners.json` in Notepad.
3. Add a comma `,` after the last `}` entry before the closing `]`, and add:
   ```json
   {
     "id": "darner",
     "name": "Darner",
     "gitUrl": "https://git.gtahub.st/TrustNo1/Darner.git",
     "dependencies": [
       { "name": "Git", "wingetId": "Git.Git", "check": "command:git" },
       { "name": "Visual Studio Build Tools (C++)", "wingetId": "Microsoft.VisualStudio.2022.BuildTools", "check": "vsbuildtools" },
       { "name": "Rust (rustup)", "wingetId": "Rustlang.Rustup", "check": "command:rustup" }
     ],
     "buildCommands": [
       "cargo build --release -p darner"
     ],
     "exe": "target\\release\\darner.exe",
     "launchArgs": "run \"{gameExe}\" --execute",
     "notes": "Darner (git.gtahub.st/TrustNo1/Darner).",
     "recommended": {}
   }
   ```
4. To skip the intro video as the package's `series-x.cmd` / `series-s.cmd` do, end `launchArgs` with ` -- -skipToIIS`: `"launchArgs": "run \"{gameExe}\" --execute -- -skipToIIS"` (everything after `--` goes to the game). Leave it out to keep the intro.
5. Note that when launching outside `Darner\bin\`, you must also point `DARNER_SHADER_REPLACE`, `DARNER_DLSS_PATH`, and `DARNER_FSR_PATH` to the folders from the Darner runtime package.

---

## 6. MFG Unlocker and Streamline DLSS Frame Generation

Use this when you want DLSS Frame Generation / Multi-Frame Generation through [MFG Unlocker](https://github.com/dashdogy/MFG-Unlocker) (typically on RTX 30-series cards), or the built-in unlocker on RTX 40/50. An external unlocker hooks NVIDIA Streamline, not darner's default NGX path. The Streamline backend was merged in #133; from v1.1.7 it is picked automatically for the unlocker when the files are there (#492, #438, #473).

Set this in `Darner\bin\launch.ps1` (or in the shell before `darner.exe run`), or turn on **Start → MFG Unlocker** in the `F10` menu:

```powershell
$env:DARNER_MFG_UNLOCKER = '1'
```

You do not also have to set `DARNER_FG_BACKEND=streamline`. If that variable is unset, and the Streamline DLLs plus an external unlocker DLL are found, darner picks the Streamline backend itself and logs `frame generation: Streamline backend picked for MFG Unlocker`. If a file is missing, the log names it and the folders searched, and the backend stays as it is (the default NGX path, which the unlocker does not hook). When Streamline is missing, the external unlocker DLL is also not loaded, so NGX does not fail with `0xBAD00001`. Setting `DARNER_FG_BACKEND` yourself, including to `ngx`, always wins over that pick.

On RTX 40 Ada and RTX 50 Blackwell, `DARNER_MFG_UNLOCKER=1` enables darner's built-in unlocker (`2x`–`6x`) when no external DLL is present; no `winmm.dll` is required then.

1. **Unlocker DLL (external).** With `DARNER_MFG_UNLOCKER=1`, darner loads the first of these that exists, before the D3D12 device or Streamline starts. In each folder it looks for `winmm.dll`, then `MFGUnlocker.dll`:
   - `<Darner folder>\mfg\` and `<Darner folder>\mfg-unlocker\` (`DARNER_HOME`, else `%LOCALAPPDATA%\darner`; the same place Darner's main line kept it)
   - `<exe dir>\mfg\` (for example `Darner\bin\mfg\`)
   - `<exe dir>\..\mfg\` and `<exe dir>\..\mfg-unlocker\` (for example `Darner\mfg\`)
   - `%LOCALAPPDATA%\darner\mfg\` and `%LOCALAPPDATA%\darner\mfg-unlocker\`
   - then `<exe dir>\winmm.dll` (beside `darner.exe`)

   Or set `DARNER_MFG_UNLOCKER_DLL` to the full path of that DLL (this alone is enough; `DARNER_MFG_UNLOCKER=1` is then not required). A `winmm.dll` beside `darner.exe` is also the delay-loaded proxy; if that file is already loaded, it is reused as the unlocker.

2. **Streamline DLLs (NVIDIA-signed).** Put all of these in one folder:
   `sl.interposer.dll`, `sl.common.dll`, `sl.dlss_g.dll`, `sl.reflex.dll`, `sl.pcl.dll`, and `nvngx_dlssg.dll`.

   The folder is `DARNER_STREAMLINE_DIR` if that is set; otherwise the first of `<exe dir>\streamline`, `<exe dir>\dlss`, and `DARNER_DLSS_PATH` that holds `sl.interposer.dll`. darner checks the Authenticode signature of `sl.interposer.dll` before loading it (`DARNER_STREAMLINE_VERIFY=0` skips the check). Anything missing: a warning, and darner's plain present stays (the unlocker then typically stays on "Waiting for an active DLSS-G wrapper").

   The DLSS Super Resolution model (`nvngx_dlss.dll`) can stay in the usual `bin\dlss` folder even if Streamline is in `bin\streamline`: Streamline is also given that model folder as a plugin search path (#1080, #1250).

3. **In game.** In the `F10` menu, set the frame generator to DLSS and turn frame generation on. Then choose the multiplier in the **MFG Unlocker menu** (Backspace by default), not only in `F10`.

On some setups an external unlocker stays at 2x even when a higher multiplier is asked for — for example an RTX 30-series card when the title is not on NVIDIA's list. That cap comes from the unlocker / DLSS-G, not from a darner switch. On RTX 20/30, an external unlocker's NGX detours can also make darner's DLSS Super Resolution fail with `0xBAD00004` while Streamline frame generation still works (#818, #1080); a warning is logged.

`DARNER_FG_BACKEND` also accepts `sl` as a synonym of `streamline`.
