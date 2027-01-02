# Setup, Quick Start & Save Migration Guide

> **Important:** This repository (**Darner**, [`git.gtahub.st/TrustNo1/Darner`](https://git.gtahub.st/TrustNo1/Darner)) contains **only** the open-source `darner.exe` compatibility layer (`GPL-3.0-or-later`). It contains **no** game files, assets, or proprietary SDK DLLs.

Playing on Linux through Steam / Proton? See [Linux / Proton](linux-proton.md); this page is for Windows.

---

## 1. What you need

1. **Your unpacked game folder** with `game_scarlett_master.exe`, the `.rpf` archives (`appdata0.rpf`, `common.rpf`, `levels.rpf`, ...) and `data\ttdb\graphics\ttdb_graphics.ttpf` (`34,411,776` bytes).
2. **`darner.exe`**. Releases ship this one file and nothing else: no zip, no `.cmd` or `.ps1` files, no `shader-replace\` folder (the replacement shaders are inside the exe). See [Releases](releases.md) for where to get it.
3. The [Visual C++ 2015-2022 x64 Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe). Without it `darner.exe` does not start.
4. A graphics card with mesh shaders and Shader Model 6.6 (NVIDIA GTX 16 or RTX, AMD RX 6000 or newer, Intel Arc). With DirectX ray tracing tier 1.1 (RTX, RX 6000 and newer, Arc) the game has its ray-traced light; without it the game runs with ray tracing off. Intel Arc is not proven: in the reports so far the game often closed around the moment the world appears (issue 1474).

---

## 2. First start

### Step 1: Put `darner.exe` in the game folder
Copy `darner.exe` into your game folder, beside `game_scarlett_master.exe`, and double-click it. Started with nothing after its name, darner looks for `game_scarlett_master.exe` beside itself (else in the folder `DARNER_GAME_DIR` names) and starts the game. No launcher file is needed.

The launcher opens first: a screen of its own with the same settings as the F1 menu, a button that opens the installer of the DLSS, FSR and XeSS files, one that updates Darner, and **PLAY** (F5, or the Menu button of a pad). To go straight into the game, turn off **Show launcher on startup** at its top right; F1 > Display and info > **Show launcher on startup** is the same switch.

`darner.exe` can also have a folder of its own. Its first start then asks where the game is and keeps the answer in `game-folder.txt` in the Darner folder (`%LOCALAPPDATA%\darner`); delete that file to be asked again. The folders `native`, `logs`, `mods` and `dlss` are then beside `darner.exe`, not in the game's folder.

If no folder with the game is chosen, the window says so and stays open until you press Enter.

You can also start it from PowerShell, for example to choose the console:

```powershell
& "C:\Games\TheGame\darner.exe" run "C:\Games\TheGame\game_scarlett_master.exe" --execute --console series-s
```

`--console` on the command line wins over the F1 menu's **Console** row.

### Step 2: Say yes to the questions of the first start
- **NVIDIA shader heap (NVIDIA cards).** The driver keeps the game's shaders in a 512 MiB heap by default, which leads to `0x887A0005` "device removed" crashes. When the heap is below 1024 MiB, the start sets it to 2048 MiB (1024 MiB on an 8 GB card): Windows asks for administrator permission, and the game then starts again by itself. If you say no, a file `nv-heap-declined` is left in the Darner folder (`%LOCALAPPDATA%\darner`) and later starts only warn; delete it to be asked again. You can also set it yourself from an **Administrator** PowerShell:
  ```powershell
  & "C:\path\to\darner.exe" nv-profile --mb 2048
  ```
  `darner.exe nv-profile` without `--mb` shows the current value (no admin needed). It is also shown in **F1 > Memory > NVIDIA shader heap**. You do not need NVIDIA Profile Inspector.

  The same profile sets NVIDIA's power management mode for `darner.exe` to **Prefer maximum performance**, so the card keeps its clocks up in scenes where the CPU limits the frame rate. A heap that was already set before this came in does not get it by itself: run `nv-profile --mb 2048` again (as administrator) to add it. `darner.exe nv-profile` shows both.
- **DLSS and FSR files.** NVIDIA's DLSS / frame generation files and AMD's FSR files are not part of darner. When the start would use them and they are missing, a window lists them and downloads what you tick from NVIDIA's, AMD's and Intel's GitHub (276, 88 and 77 MB, checksums checked), then the game starts. Under Wine the question is asked in the console or a box. `darner.exe setup` opens the window at any time. A "no" is remembered; `darner.exe get-dlss` and `darner.exe get-fsr` fetch them later.

### Step 3: Laptops and PCs with two graphics cards
darner takes the high-performance card first. To pick another card, use **F1 > Picture > GPU**. If Windows still runs `darner.exe` on the integrated GPU:
1. Open **Windows Settings > System > Display > Graphics**.
2. Click **Add desktop app** and select your `darner.exe`.
3. Set it to **High performance** (your dedicated GPU).

### Step 4: Shader preparation
- **A new `darner.exe`'s first start** preloads the shaders that earlier runs used, in a **Preparing shaders** window, before the game starts. It can take a long time, depending mostly on the processor. **Play now** starts the game with what is built so far, **Quit** stops; what is done is kept and the next preload goes on from there.
- **Your very first run** does the same: `darner.exe` brings the list of what the game draws with, and everything on it is built on your PC before play, which takes some minutes. With **Play now** the rest is built after you close the game, and that session can stutter.
- **F1 > Shaders** has **Preload shaders** (restart and preload everything) and **Clear shader cache**.

After the logos, the game's idle screen can look like a plain grey screen waiting for a **Start** press. That is expected, not a hang: press **Enter** (keyboard) or **Start** / **A** (controller).

---

## 3. Settings: the F1 menu

Press **F1** in game (on a controller: **Create** / **View** + **Options** / **Menu**). Almost everything is set there, and it is saved as you change it. A row's description says whether it applies at once or at the next start; **Save and restart now** (in the **Save** button's menu) restarts with the new settings.

- **Tabs:** Quick, Picture, Screen effects, Lighting, Shadows, Memory, Frame generation, Display and info, Stats panel (F3), Controls, Trainer, Tools, Advanced (for tests). Q / E (LB / RB) switch tabs.
- **Search:** press **/** and type to search every setting.
- **Bar under the list:** **Profile** (players), **Settings** (import, export, auto-detect again, reset all), **Save data** (import / export a save, play a shared one), **Shaders** (preload, clear), **Zip logs for a bug report**, **Close**, **Save**.
- **Quitting to Windows:** open the **Save** button's menu (the arrow beside it) and pick **Save and close game**. Use this rather than ending the process: a killed game can lose the shader cache the driver was still writing, and the next start compiles again.

### What the first start picks
The first start picks the console, resolution, upscaler mode, frame generation and texture quality from your card's video memory, your RAM and your monitor. It only fills rows you have not set; **F1 > Settings > Auto-detect: run again** applies it again and lists each change, with undo.

| Card's video memory | Picked |
|---|---|
| under 6 GB | Series S, 1920x1080, DLSS Ultra performance, textures 2 levels down |
| 8 GB | Series S, 1920x1080, DLSS Performance, textures 1 level down |
| 10-12 GB | Series X, 2560x1440 (1920x1080 on a monitor of fewer lines), DLSS Quality; RTX 20 / 30 cards: textures 1 level down |
| 16-20 GB | Series X, 2560x1440, DLSS Quality |
| 24 GB and more | Series X, native (DLAA); 3840x2160 only on a 4K monitor, else 2560x1440 |

With 16 GB of RAM or less, or a laptop card, it stays at the 8 GB row; RTX 20 / 30 cards stay at most at the 10-12 GB row. A card without DLSS (AMD, Intel, GTX) plays Series S, 1920x1080, upscaled from 1280x720.

### Picture rows worth knowing
- **Resolution** (output size): 1280x720 up to 3840x2160, plus 3440x1440 and 5120x1440. Takes effect at the next start.
- **Upscaler**: DLSS, FSR (FSR 4 on the AMD cards that have it, else FSR 3.1), or **Off**. Off draws the scene at the full output size on Series X (up to 3840x2160, with the game's own anti-aliasing); on Series S the game's own two thirds.
- **Upscaler mode** (the **DLSS/FSR4** row): **native AA** is the upscaler at the full output size (anti-aliasing only; with DLSS that is DLAA); quality, balanced, performance and so on render smaller and upscale.
- **Presets**: Ultra performance up to Max set resolution, console, DLSS, ray tracing and light at once.
- **Ray tracing**: hardware (default), software, or off for weaker cards. Takes effect at the next start.

### Automatic benchmark
**F1 > Quick tools (T) > Settings advisor > Run benchmark** first shows a plan: the console profile (Series X or Series S, your choice), every setting it will test with its values, and about how long it takes. It then flies a city route once per value: upscaler mode, texture quality, draw distance, crowd and traffic, ray tracing and distant RT shadows. It picks the settings for the goal, and saves them as a named settings profile (such as `Balanced - Series S`). At the end F1 opens on the results. See [F1 benchmark](f1-benchmark.md).

### Memory for cards with less video memory
- 8 GB cards keep the game's own streaming budget. Cards of 6 GB and less get a lower one by themselves.
- **F1 > Memory > Streaming budget** (2000 to 6000 MB) lowers it by hand; **Video memory limit** caps what the game aims to use; **Texture quality** (Memory tab) takes textures 1 or 2 levels down.
- The same budgets as command-line options: `--stream-budget <MB>` and `--card-budget <MB>` on `darner.exe run`.

### AMD RX 9000 cards
On RX 9060 XT / 9070 / 9070 XT, AMD's shader compiler crashed a few seconds into every start. darner leaves out the few shaders it crashes on, by itself; nothing to set. The log names it as "AMD RX 9000 shader compiler crash workaround".

### Profiles (several players)
**F1 > Profile > Add profile** adds a player with their own game saves and game settings (up to 8). With more than one profile, each start asks **Who's playing?**; rename one on that screen (Triangle, Y or F2) or delete one (Square, X or Delete, then again to confirm). A deleted profile's saves go to the Recycle Bin; the first profile cannot be deleted. **Switch profile** restarts to that screen.

### Controller bindings and the Trainer
- **F1 > Controls > Controller bindings**: give any pad button (also back paddles, Guide / PS and Share / mute) another job: another button, the F1 menu, the F3 panel, first / third person, a macro, or a Trainer option. **Find a button** jumps to the row of the button you press. Combinations work with a modifier held (**Create** / **View**, L3 or R3) and then a button. Create / View + Options (F1 menu) and + touchpad (first / third person) are fixed.
- **Macros** (`macro_1` to `macro_4`) are written in `settings.ini`, section `[controller]`, for example `macro_1 = lb 400, lb+a 100`.
- **F1 > Keyboard/Mouse**: the keys on a picture of the keyboard and the mouse. Click one to change it. See [Controls & Input](controls-and-input.md).
- **F1 > Trainer**: player, vehicle, weapons, world, teleport and more, each option with its own hotkey (**Set hotkey**: Triangle / Y, F or H on its row). **Don't tempt me** takes the tab away until `dont_tempt_me = off` is set in `trainer.ini` (beside `settings.ini`).

---

## 4. Folders

- **Saves and settings:** `%LOCALAPPDATA%\darner\data\7952987A\` (`saves\`, `storage\`, `settings.ini`). The same place as earlier Darner builds, so saves carry over.
- **Shader cache:** `%LOCALAPPDATA%\darner\cache-next` (several GB). Deleting it never touches your saves. The shaders of versions before v2026.12.25.01 are deleted from it by themselves once nothing has written to them for 14 days.
- **Logs:** `%LOCALAPPDATA%\darner\logs` (the ten newest play logs).
- **Moving them:** **F1 > Tools > Folders** (Darner folder, Shader cache folder); the next start moves the files. `DARNER_HOME`, `DARNER_DATA_DIR`, `DARNER_CACHE_DIR` and `DARNER_PIPELINE_CACHE_DIR` set in Windows win over the menu. `darner.exe config` prints the folders in use.
- **Driver updates:** the compiled pipelines are kept per card and driver, so a driver update starts a fresh set; you can delete old ones to free disk space.

---

## 5. Migrating Game Saves

Saves from earlier Darner builds and other ports of the title use the same Xbox save container format.

**Through the F1 menu (simplest):**
1. Put the save into a folder named **`Saves`** in your game folder: a zip made by **Export save**, a zip of the `saves` and `storage` folders, or the save folder itself.
2. In game: **F1 > Save data > Import save**, pick it, and press Enter twice. The game restarts and puts it in place. Your old save is zipped into `Saves` first, and your game settings are kept.

**A save another player shared:** put it into `Saves` the same way, but pick it in **F1 > Save data > Play a shared save**. The game restarts with it in a profile of its own, **Community**. Your own saves are not touched: **F1 > Profile** switches back to them. From then on each start asks who plays. Picking another one zips what was played in that profile into `Saves` first.

**By hand:**
1. **Close the game completely.**
2. In the source, open the `7952987A` folder (earlier Darner builds: `%LOCALAPPDATA%\darner\data\7952987A\`; old launcher packages: `<their folder>\data\7952987A\`; other ports: their own `data\7952987A\`).
3. Copy **both** the **`saves`** and the **`storage`** folders.
4. Paste both into `%LOCALAPPDATA%\darner\data\7952987A\` (or `<data_dir>\7952987A\` if you moved the data folder; `darner.exe config` shows it). With several profiles, every profile but the first has its own folder, `7952987A\profiles\<id>\`.

> [!IMPORTANT]
> If you only copy `saves` without `storage`, or create an extra nested folder (`7952987A\7952987A\saves`), the game treats the profile as empty, starts from scratch, and overwrites it. Do **not** copy `settings.ini` or `temp\` from another port. Keep a backup copy first.

---

## 6. MFG Unlocker and Streamline DLSS Frame Generation

**F1 > Frame generation > MFG Unlocker** (or `DARNER_MFG_UNLOCKER=1`) turns on darner's built-in multi-frame generation unlocker (2x to 6x) on RTX 40 and RTX 50 cards; no extra DLL is needed there.

On RTX 20 / 30 cards an external unlocker DLL can be used. It hooks NVIDIA Streamline, not darner's default path:

1. **Unlocker DLL.** darner loads the first `winmm.dll` or `MFGUnlocker.dll` it finds in an `mfg\` or `mfg-unlocker\` folder: in the Darner folder (`DARNER_HOME`, else `%LOCALAPPDATA%\darner`), beside `darner.exe`, or one folder above it; else a `winmm.dll` beside `darner.exe`. Or set `DARNER_MFG_UNLOCKER_DLL` to the DLL's full path.
2. **Streamline DLLs (NVIDIA-signed):** `sl.interposer.dll`, `sl.common.dll`, `sl.dlss_g.dll`, `sl.reflex.dll`, `sl.pcl.dll` and `nvngx_dlssg.dll` in one folder: `DARNER_STREAMLINE_DIR`, else a `streamline\` or `dlss\` folder beside `darner.exe`, `DARNER_DLSS_PATH`, or the folder `darner.exe get-dlss` filled. darner checks the signature of `sl.interposer.dll` first.
3. With both there, darner picks the Streamline backend by itself (**F1 > Frame generation > Frame generation pacing**, or `DARNER_FG_BACKEND`, overrides it; on darner's own path an external unlocker refuses DLSS's generated frames). If a file is missing, the log names it and the folders searched.
4. **In game:** set the frame generator to DLSS and turn frame generation on in F1, then pick the multiplier in the unlocker's own menu.

On some setups an external unlocker stays at 2x, for example on RTX 30 cards. On RTX 20 / 30 its hooks can also make DLSS upscaling fail (`0xBAD00004`) while Streamline frame generation still works; a warning is logged. All switches are in [Switches](environment-variables.md).
