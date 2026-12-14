# Windows Launcher Templates (KB+M, Xbox, PlayStation)

Optional, pure-ASCII `.bat` launchers. You do not need them: double-clicking `darner.exe` in the game folder starts the game, and the input mode, button prompts and console are rows of the **F1** menu (see [Setup](../setup-and-quickstart.md)). These files are for players who want one shortcut per controller.

Put them **in the same folder as `darner.exe`**, best the game folder beside `game_scarlett_master.exe`. Each play launcher pairs an input mode (`DARNER_CONTROLS`) with matching on-screen button prompts (`DARNER_PROMPTS`), starts in borderless fullscreen, and runs `darner.exe run ... --console series-s` or `series-x`. Variables a launcher sets win over the matching F1 rows for that start.

Saves, settings, the shader cache and the logs stay in the Darner folder (`%LOCALAPPDATA%\darner`, or the folders picked in **F1 > Tools > Folders**), the same as a double-click start. When the game ends with a code other than `0`, a play launcher runs `darner.exe zip-logs` and prints the path of the zip to attach to a report.

## Quick Usage

1. **`1-Select-Game-Folder.bat`** *(only if `darner.exe` is not in the game folder)*: opens a folder picker for the directory containing `game_scarlett_master.exe` and writes `game-dir.txt` beside it. The play launchers use the game beside `darner.exe` first, else that file.
   - *Creating `game-dir.txt` by hand:* put the full path of the game folder on the first line and save the file as UTF-8 without a BOM (Notepad: **UTF-8**, not *UTF-8 with BOM* or *ANSI*), the same way the folder picker writes it. With another encoding, letters outside English (e.g. Cyrillic) can be misread.
2. **`2-Fix-NVIDIA-ShaderHeap-RunAsAdmin.bat`** *(NVIDIA GPUs only, optional, run as Administrator)*: sets the NVIDIA driver shader heap (`2048 MiB` or `1024 MiB`) with `darner.exe nv-profile`. `darner.exe` also sets `2048 MiB` by itself at a start when the heap is below 1024 MiB (Windows asks for administrator permission).
   - *Optional:* **`2b-Optional-Defender-Exclusion-RunAsAdmin.bat`** *(run as Administrator)*: excludes only the pipeline cache (`%LOCALAPPDATA%\darner\cache-next\pipelines`, or the folder `DARNER_PIPELINE_CACHE_DIR` / `DARNER_CACHE_DIR` / `DARNER_HOME` gives) from Windows Defender real-time scanning, or removes that exclusion again. The first start writes about 75,000 small files there; Defender used about 4.5% of all processor time during a measured first compilation, so the gain is a few percent at most.
3. **Launch normally (NOT as Administrator)** using the file that matches your console profile and controller:

| Launcher | Profile | Input Mode | On-Screen Prompts | Notes |
|---|---|---|---|---|
| `3-Play-SeriesS-KBM.bat` / `3-Play-SeriesX-KBM.bat` | Series S / X | `DARNER_CONTROLS=mnk` | PC key caps (`DARNER_PROMPTS=keys`) | Direct 1:1 mouse (`DARNER_MOUSE_CAMERA=direct`), `DARNER_KEYBOARD_DRIVING=1`, `DARNER_VEHICLE_AUTO_CENTER=0`, key bindings from F1 > Controls (`controls.ini`) |
| `4-Play-SeriesS-Gamepad-Xbox.bat` / `4-Play-SeriesX-Gamepad-Xbox.bat` | Series S / X | `DARNER_CONTROLS=pad` | Xbox (`A/B/X/Y`, `DARNER_PROMPTS=xbox`) | Pure gamepad mode, mouse cursor stays free |
| `5-Play-SeriesS-Gamepad-PS.bat` / `5-Play-SeriesX-Gamepad-PS.bat` | Series S / X | `DARNER_CONTROLS=pad` | PlayStation (`DARNER_PROMPTS=playstation`) | Native DualSense / DualShock 4 over USB & Bluetooth (no DS4Windows needed) + `DARNER_DS_TRIGGERS=1` adaptive triggers |

Once in the game: **F1** settings, **F3** stats panel, **F7** first / third person, **Alt + Enter** window / fullscreen.

> [!NOTE]
> Launchers from older packages expect `darner.exe` in a `bin\` folder and point darner at `bin\dlss`, `bin\fsr`, `bin\shader-replace`, `cache\` and `data\` beside them. With today's single `darner.exe` those folders do not exist, so replace old launchers with these. Saves an old launcher kept in its `data\7952987A\` folder can be moved over as in [Migrating Game Saves](../setup-and-quickstart.md#5-migrating-game-saves).

## Optional: External MFG Unlocker (RTX 20/30)

RTX 40 and RTX 50 GPUs use `darner`'s built-in MFG unlocker (**F1 > Frame generation > MFG Unlocker**, or `DARNER_MFG_UNLOCKER=1`) without any external DLL.

If you use an external `MFGUnlocker.dll` or `winmm.dll` (on RTX 20/30, with NVIDIA's Streamline DLLs in a `streamline\` folder beside `darner.exe`):

1. **Auto-discovery (recommended):** place it in an `mfg\` or `mfg-unlocker\` folder beside `darner.exe` or in the Darner folder (`DARNER_HOME`, else `%LOCALAPPDATA%\darner`), and turn on **F1 > Frame generation > MFG Unlocker** (or `DARNER_MFG_UNLOCKER=1`).
2. **Another folder:** set `DARNER_MFG_UNLOCKER_DLL` to the DLL's full path. In a `.bat` launcher from this folder (before the `darner.exe run` line), a path beside `darner.exe` looks like this:
   ```bat
   set "DARNER_MFG_UNLOCKER=1"
   set "DARNER_MFG_UNLOCKER_DLL=%DARNER_ROOT%\mfg-unlocker\MFGUnlocker.dll"
   ```

More in [Setup §6](../setup-and-quickstart.md#6-mfg-unlocker-and-streamline-dlss-frame-generation).

> [!NOTE]
> On RTX 20/30, an external unlocker's hooks can break DLSS upscaling (`0xBAD00004`) while Streamline frame generation keeps working; see [docs/environment-variables.md](../environment-variables.md) for details.
