# Troubleshooting, Exit Codes & Crash Address Self-Diagnosis

Use this guide to diagnose any startup error, exit code, or mid-game crash using the play log and `crashes.log`.

Both are in the Darner folder: `%LOCALAPPDATA%\darner`, unless you picked another one in **F1 > Tools > Darner folder**.
- Play logs: `logs\darner-play-<date>-<time>-<pid>.log` (the 24 newest are kept). This page calls the newest one `play.log`.
- Native's own log is beside it, `...-native.log`. If Native could not write there, it is `native\logs\native.log` in the game folder. If
  `play.log` says that Native left no log, something else ended it before it began, a security program for example, or lets it write nowhere.
- If `play.log` says that Windows holds a folder "for untrusted", the game folder carries Windows' label "Low", and `native\darner.exe` took it over:
  such a program can write nowhere, on no drive. Close the game and run the `icacls` command that stands in the same line, in the Terminal or in the
  command prompt. If the label comes back after a restart of the PC, some program sets it.
- Crash log: `data\7952987A\crashes.log`. The title's settings are beside it in `settings.ini`.

---

## 1. Quick Exit Code Lookup Table

| Exit Code (Decimal) | Hex Code | Meaning | Primary Fix |
|---|---|---|---|
| **`-2005270523`** | `0x887A0005` | `DXGI_ERROR_DEVICE_REMOVED` (GPU hung / driver reset). darner also ends with this code after any host GPU failure (`darner: host GPU failure: ...` in `crashes.log`). | **NVIDIA:** the shader heap, see section 2A.<br>**AMD / Low VRAM:** **F1 > Picture > Console**: Series S, **F1 > Memory > Streaming budget**, **F1 > Shaders > Clear shader cache**. |
| **`-2005270522`** | `0x887A0006` | `DXGI_ERROR_DEVICE_HUNG` | See section 2A. Include the removal reason and DRED output from `play.log` when reporting the hang. |
| **`-1073741819`** | `0xC0000005` | Access violation | If `crashes.log` names `amdxc64.dll` during shader compilation on Windows Radeon, see section 2B. |
| **`-1073740791`** | `0xC0000409` | Abort | Check the last diagnostic in `play.log` or `crashes.log` first. If it says `(WaterTarget): no host copy of the texture; stopping`, follow section 2C. |
| **`1`** | `0x1` | The start failed with an error, for example no `game_scarlett_master.exe` beside `darner.exe` | See section 2E. |
| **`78`** | `0x4E` | darner's own stop: the GPU lacks something the game needs (`host device: unsupported GPU` in `play.log`): DirectX ray tracing, mesh shaders (SM 6.6) or `SV_Barycentrics` | Not supported (see the GTX 10-Series entry in section 4). For a GPU with no DXR only, `DARNER_ALLOW_NO_RT=1` runs anyway; expect a crash in 3D scenes. Under Wine/Proton, check `VKD3D_CONFIG` for `nodxr`. |
| **`79`** | `0x4F` | darner's own stop under Proton 11.0-3 on NVIDIA: its vkd3d-proton translates some of the game's shaders wrongly and the driver crashes on them (a box says so) | Use Proton Experimental. See [linux-proton.md](linux-proton.md). |
| **`-2147483645`** | `0x80000003` | Engine breakpoint / assertion (`int3`) | Check the `+0x...` offset in `crashes.log` against **Section 3** below! (Usually a missing `ttdb_graphics.ttpf`.) |

---

## 2. Detailed Fixes for Common Errors

### A. Device removed (`0x887A0005`) or device hung (`0x887A0006`)
- **On NVIDIA GPUs:** Almost always caused by NVIDIA's default **512 MiB shader heap** filling up.
  - **Fix:** the start sets it for you. With the heap below 1024 MiB, darner raises it to 2048 MiB, or 1024 MiB on an 8 GB card (Windows asks for an administrator's yes) and starts again. If you answered no, a `nv-heap-declined` file in the Darner folder stops further tries: delete it, or set **F1 > Memory > NVIDIA shader heap** (it also asks for Administrator rights; takes effect at the next start). A size chosen there is kept, 512 or 768 MiB too: that may leave a small card a little more room, and a lost device is then the sign to go back to 1024.
  - By hand, from **PowerShell as Administrator**:
    ```powershell
    & "C:\path\to\game\darner.exe" nv-profile --mb 2048
    ```
    *(Use `--mb 1024` on 8 GB cards.)* Verify it applied by running `& "C:\path\to\game\darner.exe" nv-profile`. `DARNER_NV_HEAP_OFFER=0` keeps the start from trying.
  - Make sure **Resizable BAR** is enabled in BIOS and Windows **Hardware-Accelerated GPU Scheduling (HAGS)** is on.
- **NVIDIA, removal minutes into play with the shader heap already set:** the log line `no breadcrumbs (... 0x887A0004)` is *not* the reason (it only means device-removed data was off); the reason is the `0x887A0005` after it. To find which part of the layer goes with the removal, run one change at a time from a `cmd` window in the game folder (the `set` line, then `darner.exe`), each until it crashes or clearly outlasts the usual time:
  1. `set DARNER_D3D12_DRED=1` — no change in behaviour; the log then names the command and faulting address. Attach that log zip to the issue. If it says no list was in flight and no page fault, the device was removed outside darner's command lists: check the shader heap above first.
  2. `set DARNER_BYTE_VIEWS=0` — buffer views by element instead of the byte-offset views.
  3. `set DARNER_SHADER_REPLACE=0` — no replacement shaders (first start rebuilds the affected pipelines).
  Then **F1 > Picture > Console**: Series S. The first switch that makes the removal go away names the suspect. The log also names Windows' TDR settings (`TdrLevel`, `TdrDelay`, `TdrDdiDelay`), and warns when a GPU hang would freeze the PC or blue-screen it instead of ending the run with a device removal.
- **On AMD GPUs (e.g., RX 6700 XT / 6900 XT / 7000 / 9000):**
  - Set **F1 > Picture > Console** to **Series S** first (Series X mode allocates significantly larger heaps and ray-tracing pools). It is taken at the next start.
  - Use **F1 > Shaders > Clear shader cache** after updating drivers.
  - Set **F1 > Memory > Streaming budget** to `2500 MB` (for 8–12 GB cards) to prevent VRAM eviction hangs during world entry. On its default, a card under 10 GiB is sized automatically: an 8 GB card keeps the game's own budget, a 6 GB card or smaller gets about a third of its memory.
- **Which D3D12 runtime runs:** darner.exe writes the Agility SDK runtime it carries (1.620) into `D3D12\` beside itself and asks Windows for it. If that `D3D12Core.dll` is another version, darner uses that version (or Windows' own runtime), and says so in the log (`D3D12 runtime: asking Windows for SDK version ...`). To bisect a device removal, `set DARNER_AGILITY=0` runs on Windows' own D3D12 runtime instead (it also turns byte-offset buffer views off).

### B. `exit -1073741819` (`0xC0000005`) on AMD RX 9060 XT / RX 9070 / RX 9070 XT
- **Cause:** AMD's `amdxc64.dll` shader compiler had null-pointer crashes on RDNA 3/4 drivers:
  1. When a buffer's `getDimensions` size query shared a uniform heap handle with the buffer's loads.
  2. When compiling pixel shader `cad3ecfdcdcf2a7d` (breakable-glass alpha prepass). darner leaves it out on every AMD card (`DARNER_AMD_GLASS_PREPASS=1` keeps it).
  3. At `amdxc64.dll+0x861b9f` (read 0x8) a few seconds into every start on RX 9000 (Adrenalin 26.11.2), when compiling compute shader `a567b9ef845fb680`, `878933b499cfa14d` or `c1eee35dbc50a9ef`. darner leaves these three out on RX 9000 cards (device ids `0x75xx`).
- **Fix:**
  1. Use the newest release's `darner.exe` from the [Releases page](https://git.gtahub.st/TrustNo1/Darner/releases). The workarounds above are automatic.
  2. Use **F1 > Shaders > Clear shader cache** once after updating, so no pipeline cached before the fix is fed to `amdxc64.dll` again.
  3. If it still crashes, the report in `crashes.log` has a `this thread was making:` line that names the pipeline being compiled (for example `[compute a567b9ef845fb680]`). Attach the log zip. To skip that shader yourself, set `DARNER_LEAVE_OUT=<16-char-hex-hash>` (several separated by commas).

### C. `exit -1073740791` (`(WaterTarget): no host copy of the texture; stopping`)
- **First check host-device initialization.** The final `WaterTarget` message means the CPU readback path has no usable host copy; by itself it does **not** prove VRAM exhaustion. Inspect the earlier startup lines in `play.log`:
  - `host device: no D3D12 device; command lists will not run` marks host-device initialization failure. Use the attached `error` field and the preceding adapter lines to distinguish missing enhanced-barrier support or interfaces (`D3D12_OPTIONS12.EnhancedBarriersSupported`, `ID3D12Device10`, or `ID3D12GraphicsCommandList7`), a failed `D3D12CreateDevice` call (the default-adapter fallback can report an earlier candidate's error), and command-queue or fence creation failing after adapter selection. If the error points to missing capabilities, verify that your GPU meets the D3D12 requirements and update its driver.
  - `host device: skipping adapter without enhanced barriers` or `host device: skipping adapter (D3D12CreateDevice failed)` only means that candidate adapter was rejected; check whether `host device: selected high-performance adapter` appears afterward. Note that if all enumerated candidates are skipped and the default-adapter fallback succeeds without logging `selected`, startup continues normally — `host device: no D3D12 device; command lists will not run` is the definitive host-initialization failure line.
- **If a host device was created successfully**, investigate why the texture/readback copy could not be made:
  - Scroll up above the final `ERROR` in `play.log` for a `WARN` line saying `no host texture`, which includes the creation error, resource description, and layout; include that line in bug reports.
  - **Laptops & desktop CPUs with an iGPU:** pick the dedicated card in **F1 > Picture > GPU**, or set `darner.exe` to **High Performance** in **Windows Settings > System > Display > Graphics** so Windows does not route it to integrated graphics.
  - **Tight VRAM on 6–8 GB GPUs:** set **F1 > Picture > Console** to **Series S**, keep **F1 > Memory > Streaming budget** at default (sized for cards under 10 GiB, see section 2A) or set `2500 MB` for 8–12 GB cards (avoid overly low values unless testing 6 GB cards), and close VRAM-heavy background apps (web browsers, animated wallpapers, hardware-accelerated overlays).
  - **Windows commit pressure:** press `Win+R`, run `SystemPropertiesPerformance.exe`, then open **Advanced > Virtual memory** and choose **System managed size** on an SSD with free space.

### D. `Error: no replacement shaders: none of these folders exists`
- **Cause:** `darner.exe` carries its replacement shaders and writes them once to `shader-replace\` in the Darner folder. This error means that folder could not be used: the start's lines say `the replacement shaders could not be written to ...` with the reason, or `DARNER_SHADER_REPLACE` names a folder that does not exist.
- **Fix:** make sure the Darner folder can be written (free space, no antivirus block), and remove `DARNER_SHADER_REPLACE` from your environment unless you mean to use your own folder. A `shader-replace` folder beside `darner.exe` (an older package's) is not used. To run a source build's `target\release\darner.exe` in place, see [Running a source build in place](../README.md#running-a-source-build-in-place).

### E. The Window Opens and Closes Immediately
- **Cause:** usually `darner.exe` is not beside `game_scarlett_master.exe`. Started with nothing after its name, darner looks for the game there (else in the folder `DARNER_GAME_DIR` names), then asks for the game's folder once.
- **Fix:** put `darner.exe` into the game's folder, beside `game_scarlett_master.exe`, and start it again, or choose the game's folder when the start asks for it. On a double click the window stays open with the error (`No game_scarlett_master.exe beside this program ...`) until you press Enter. To read any other start error, run `darner.exe` from an open Command Prompt window in the game folder.

---

## 3. Diagnosing `exit -2147483645` (`0x80000003`) by Exact Crash Offset

Whenever the game exits with **`-2147483645`**, open **`crashes.log`** in Notepad and look at the last report, at the end of the file:
```text
darner: unhandled exception 0x80000003 at darner-image-b99f876b74d4a77f.dll+0x3e42541
```
Match the **`+0x...`** offset after `dll` to the table below:

### `+0x3e42541` — Crashes a Few Seconds After the Title Screen
- **Registers:** `rcx = 0x1f31873945e`, `rsi = 0xf98c39ca2f0cd62a`, `rdi = 0x29db39a8e9fc1f17`
- **Exact Cause:** Your game folder is missing **`data\ttdb\graphics\ttdb_graphics.ttpf`** (exact size **`34,411,776` bytes**). Incomplete game dumps sometimes only have `ttdb_peds.ttpf`, `ttdb_props.ttpf`, and `textures_loose.ttpf` inside `data\ttdb\` with no `graphics\` subfolder. When the game looks up a graphics texture database key while entering the world, it hits this exact breakpoint.
- **Fix:** Check `<game folder>\data\ttdb\graphics\ttdb_graphics.ttpf`. Restore/recheck that file from a complete game package, and make sure `darner.exe` is in that complete game folder.

### `+0x247af2d` — Crashes Immediately at Startup (`System Init, Frame 0`) After Changing Resolution
- **Exact Cause:** The title's UI render-target pool is sized for the console preset's native output (`3840x2160` on Series X, `1920x1080` on Series S), and it asserts at `+0x247af2d` when another output size does not fit. On the retail game build (b99f876b) darner sizes the pool (`+0x247AD4A` / `+0x247AD45`) for the resolution you pick, so this now only triggers on another game build.
- **Fix:**
  1. Set **F1 > Picture > Resolution** back to the console default, or delete `resolution = ...` from `settings.ini`.
  2. You can also keep output resolution higher and lower **F1 > Picture > DLSS/FSR4** (`quality` / `balanced` / `performance`) to reduce internal rendering load.

### `+0x2219650` — Crashes During Boot Screens on Series S
- **Registers:** `rdx = rdi = 0x882000`, `r8 = rsi = 0x10000`
- **Exact Cause:** Series S mode does not support native `1920x1080` DLAA (`upscaler_mode = native`).
- **Fix:** Set **F1 > Picture > DLSS/FSR4** to `quality` or `performance` (or change `upscaler_mode` in `settings.ini`), or set **F1 > Picture > Console** to Series X.

### `+0x2237178` or `+0x2237320` — Crashes Within 1 Second (`System Init, Frame 0`)
- **Exact Cause:** Package mount failure — `appdata0.rpf` is missing, corrupted, renamed (e.g. `appdata0 (1).rpf`), or `game_scarlett_master.exe` is in a parent folder above the `.rpf` files.
- **Fix:** Keep `game_scarlett_master.exe` (and `darner.exe` beside it) in the exact same directory as `appdata0.rpf` and the other `.rpf` archives.

### `+0x1ce6e13` or `+0x29defb1` — Crashes During Boot or 1–4 Minutes Into Loading Screen
- **Exact Cause:** Truncated or zero-filled `.rpf` files (often `pack\story000_restofworld\story000_restofworld.rpf` or `levels.rpf` from an interrupted copy/extraction that still shows the expected file size).
- **Fix:** Re-verify file integrity and re-copy any corrupted `.rpf` files from your original backup.

### `+0x2473e88` — Stops at Every Start at 3840x2160 DLAA With Quality Options on Ultra
- **Registers:** `rax` = the bytes needed at one time, `rcx` = the bytes there are (`0x80000000` = 2 GiB)
- **Exact Cause:** The picture's render targets need more room at one time than the game was given: 2406 MiB at 3840x2160 with every quality option at its most. Up to v2026.12.24.04 that was 2 GiB.
- **Fix:** A lower DLSS mode (`quality` instead of `native`), or lower quality options.

### `+0x4dcbc9d` — Crashes About 15 Seconds After Launch (`Frame: 82`)
- **Registers:** `rax = 0x17fb0`, `rbx = 0x50`, `rsi = r8 = 0x6c0`
- **Exact Cause:** The game could not set up your default playback device (it uses Windows spatial audio, `ISpatialAudioClient`, on it) and went on without an audio output. In that mode its audio mix takes the audio stream lock and returns without giving it back (a bug in the game that a console never reaches). The audio thread then waits on that lock forever, nothing empties the effect command buffers the game fills every tick, and the game breaks when one is full.
- **Fix:** Fixed in darner: the game's early return now goes through its own unlocking exit, so the game keeps running, and darner falls back to another spatial render endpoint when the default one fails. If there is still no output, the game has no sound and the log says so (`audio: the title found no audio output it could use`); it may stay silent until the playback device changes or you restart the game. What may help: on the one PC where this was seen, the default playback device had never had its spatial sound set, and setting it once (**Settings → System → Sound → your device → Spatial sound → Windows Sonic for Headphones**, then back to **Off** if you like) made the game's setup succeed from then on. Which step of the setup failed there is not known.

### `+0x2215c35`, `+0x23cf683` or `+0x390e0c0` — Freeze for 30 Seconds Followed by Crash
- **Exact Cause:** The title's 30-second hang watchdog fired because the main loop stalled (usually heavy first-time shader compilation or disk I/O stall). darner feeds the watchdog while a draw waits for its pipeline, so the stall was somewhere else.
- **To see what stalled:** `set DARNER_STACKS_AT_KILL=1` prints every thread's stack at the kill. **To ride out a stall:** `set DARNER_TITLE_WATCHDOG=0` tells the watchdog to quit (a real hang then no longer ends by itself).
- **Fix:** Simply relaunch — already-compiled pipelines in the shader cache are kept, so the next start picks up right where it left off.

---

## 4. Visual, Audio & Input Quirks

- **First Start Takes Long:**
  - The first start of each new `darner.exe` preloads shaders in Darner's preload window before the game (progress and time left; **PLAY NOW** starts the game at once, and what was made is kept). Let it finish for the smoothest play. **F1 > Shaders > Preload shaders** runs it again at the next start.
- **Controller / Keyboard / Mouse Doesn't Respond:**
  - Close **Steam** (Steam Input takes controllers) and **DS4Windows** (not needed — DualSense & DS4 work natively in `darner.exe`). Check **F1 > Controls > Input mode**.
- **Grey Screen After Loading:**
  - Expected and not a hang: the title is sitting on its idle screen (IIS), which renders as a plain grey screen until it receives a Start press. Press **Enter** (keyboard) or **Start**/**A** (controller) and the title menu appears. The process is mostly idle and `play.log` shows no errors.
  - If the screen stays grey/black for minutes with audio playing but no picture ever appearing (no logos, no menu), that is a different fault — attach the log zip (see section 5) instead of clearing the cache.
- **1440p Monitor Shows a White Picture When Pressing `Alt+Enter` on Series X:**
  - Known quirk when stretching a `3840x2160` Series X swapchain via `Alt+Enter` on certain `2560x1440` displays (opening the pause menu temporarily restores it).
  - **Workaround:** Play in the normal window (Windows DWM scales it cleanly without white-out), set **F1 > Picture > Resolution** to your display's size, or set **F1 > Picture > Console** to Series S.
- **Red, Green or Yellow Specks on Glass, Paint and Rims With Ray Tracing Off:**
  - Fixed in darner: where the reflections' miss pass is left out, its image is cleared, so rays that find nothing reflect nothing. `DARNER_RAYMISS_CLEAR=0` turns the clear off (for comparisons only).
- **Missing Voices / Audio During Phone Calls:**
  - darner converts the game's Opus and PCM voice streams itself (`DECODE_CONVERT_OPUS`, `CONVERT_PCM`). Use the newest release; if voices are still missing, attach the log zip.
  - *(Note: if the caller icon or subtitles shimmer/flicker while Frame Generation is enabled, try **F1 > Frame generation > Frame generation**: off.)*
- **Frame Generation Jumps to 6x (or Only Comes On After Clicking the Window):**
  - The NVIDIA app's **DLSS Override - Frame Generation** for `darner.exe` overrides the multiplier picked in F1, and the driver applies it only while the window is in front: alt-tabbed shows your pick, back in the game shows the override. In the NVIDIA app, open **Graphics > Program settings > darner.exe** and set that override to off (use the application's setting).
- **Windows Defender Flagging `darner.exe`:**
  - False positive: `darner.exe` is an unsigned Rust compatibility layer that maps and patches an Xbox PE executable in memory, which triggers generic heuristic detections. Full GPL-3.0 source is in this repository if you prefer to audit and run `cargo build --release -p darner` yourself.
- **GTX 10-Series (Pascal, e.g., GTX 1080 Ti) / Older GPUs Without DXR or Mesh Shaders:**
  - The game heavily uses DirectX 12 Ultimate features (Shader Model 6.6, hardware ray tracing / DXR, tiled resources). Cards without mesh shaders (GTX 10-series, RX 5000 / RDNA 1, Vega, many integrated GPUs) are not supported. A card that has them but no ray tracing 1.1 (GTX 16-series) runs the game with ray tracing off.
  - On a card that lacks what the game needs the start ends with a window that says what is missing. Reinstalling the game or clearing its texture cache cannot add these D3D12 features. Under Wine/Proton what a card has comes from vkd3d-proton: make sure `VKD3D_CONFIG` has no `nodxr`.
- **Linux / Proton (`vkd3d-proton`):**
  - **Setup:** see [linux-proton.md](linux-proton.md) (Steam, Proton Experimental, `darner.exe` in the game folder). Releases ship `darner.exe` alone, with no Linux zip or `linux/` scripts.
  - **Proton 11.0-3 on NVIDIA** stops with a box and exit code 79: use Proton Experimental.
  - Black world/models but UI fine: install Microsoft's `d3dcompiler_47.dll` into the game's Proton prefix (`winetricks -q d3dcompiler_47`). With NVIDIA it is not needed: since v2026.12.14.01 Wine's own compiler builds the helper shaders, the menu overlay's blend pass included.
  - **NVIDIA GPUs with 12 GB VRAM running Series X:** if card memory is exhausted while entering the world, try `DARNER_WINE_NO_SPARSE=0` for one run (in the launch options, before `%command%`). This restores reserved/tiled buffers; one RTX 5070 12 GB A/B report measured about 0.2–0.6 GiB less whole-card use ([#897](https://git.gtahub.st/TrustNo1/Darner/issues/897)). Treat this as a per-system workaround, not a new default: no reserved buffers stays the default under Wine, to avoid a known Proton/vkd3d-proton GPU-VA mapping failure on NVIDIA (`intermapRegisterDmaMapping`). If that failure appears, remove the variable again.
  - **AMD RDNA 2 / RADV warm-cache corruption (`#732`):** set `DARNER_PIPELINE_BLOBS=0` in the launch options (before `%command%`) (skips darner's pipeline blobs on disk while keeping Mesa's cache).
  - **AMD RADV copy queue (opt-in, `#498`):** Mesa's own `RADV_EXPERIMENTAL=transfer_queue` (darner's old `DARNER_RADV_TRANSFER_QUEUE` is gone) — reported ~2x frame-time improvement on RX 7900 XTX.
  - `Unable to read VR Path Registry ... openvrpaths.vrpath` (`#472`) is harmless on non-VR setups — do not install SteamVR; inspect earlier `play.log` lines for the actual error.
- **AMD Radeon `0x887A0006` / `0x887A0005` (`-2005270523`) at World Entry:**
  - Use the newest release, follow the AMD steps in section 2A, and if it still occurs, run once with `DARNER_D3D12_DRED=1` and attach the log zip.
- **240Hz+ DSC Monitor Shows "No Signal" in Borderless Fullscreen:**
  - **Fixed (`#804`)** — use the newest release.
- **`controls.ini` Seems Ignored / Wrong Keys:**
  - **F1 > Controls** edits the keys and saves them to `controls.ini` beside `darner.exe` (or to the file `DARNER_CONTROLS_INI` names). When a `controls.ini` is read, `play.log` says `loaded custom controls.ini` with its path. `DARNER_CONTROLS_INI` is looked at first; other places include beside `darner.exe` and beside `settings.ini`, and the first file found wins.
- **Pipelines Compile Again on Every Launch (Same Version):**
  - Each new `darner.exe` preloads once (see First Start above). If the same one still recompiles: (1) the shader cache was moved or deleted — it lives in `%LOCALAPPDATA%\darner\cache-next` (or the folder picked in **F1 > Tools > Shader cache folder**, or `DARNER_CACHE_DIR`), and antivirus cleanup or disk cleaners can delete it; (2) **F1 > Shaders > Clear shader cache** was used. Move the Darner folder or the cache with **F1 > Tools** (the next start moves the files) rather than by hand.
- **Pipelines That Were Compiled Before Hitch on First Use Again (Suspect Warm Manifest):**
  - The start skips pipelines whose compiled file is already on disk using `warm-manifest-<id>.bin` beside the pipeline blobs in the shader cache (or under `DARNER_PIPELINE_CACHE_DIR`). There is one for each set of shaders, driver, D3D12 runtime, translation setting, or any other `DARNER_`/`VKD3D_` setting except runtime-only ones (`DARNER_LOG`, `DARNER_PRELOAD*`, `DARNER_KEEP_*`, `DARNER_QUAD_PREWARM`, ...), and an entry whose file is missing is compiled as usual. If you still suspect it, close darner and delete just the `warm-manifest-*.bin` files (the next start translates every listed pipeline once and writes it again), or run once with `DARNER_WARM_MANIFEST=verify` and look for `pipeline warm manifest: an entry names another blob` in `play.log`. `DARNER_WARM_MANIFEST=0` turns it off. Do not clear the rest of the cache for this.
- **Stuck in First-Person View After an Update:**
  - It's a saved setting, not your save file: press **F7** to toggle it back, or turn **F1 > Controls > First-person view** off (`first_person = off` in `settings.ini`). An accidental F7 press is the usual cause.
- **Pixelated / Blocky Shadows (Worse Above 1080p):**
  - Try in order: **F1 > Shadows > Ray-traced local shadows** on **low**, **F1 > Picture > Console**: Series S (its shadow setup differs), and **F1 > Memory > Texture quality** at full. If the blocks appear only while pipelines are still compiling at launch and clear after a minute, that's pipeline warm-up, not settings. Still blocky afterwards? Attach the log zip — we need the first `refused`/`dropped` lines.
  - **NVIDIA sun-shadow workaround (e.g. RTX 3080 Ti, Series X & S):** if coarse square shadow blocks persist on sunlit surfaces, set in **F1 > Shadows**: *Sun screen-space shadows* `0`, *Ray-traced sun shadows* `low` and *Soft shadows* `low` (`directional_screen_space_shadow_quality`, `rt_directional_shadows`, `shadow_soft_shadows` in `settings.ini`).
- **Stutter / Progressive Slowdown & Audio Crackle Over Time:**
  - Use the newest release, and try **F1 > Memory > Keep audio in RAM** (`DARNER_AUDIO_LOCK=1`), which keeps the game's audio memory from being paged out in long sessions.
  - For shader-compile hitches while driving, launch with `DARNER_PIPELINE_WAIT_MS=8`, keep your Windows pagefile on an SSD with room, and check pacing data in the stats panel (**F3**; **F2** shows what limits fps).

---

## 5. How to Report a Bug Properly (ZIP LOGS)

If your issue isn't solved above, bundle your logs. The zip masks common Windows and Linux profile paths in text. Review file names and contents for personal information before sharing.

1. In the game, open **F1** and press **ZIP LOGS FOR A BUG REPORT** on the menu's bar. File Explorer opens with the zip.
   - If the game does not get that far, run from PowerShell or Command Prompt:
     ```powershell
     & "C:\path\to\game\darner.exe" zip-logs
     ```
     It prints the zip's path (`Logs zipped (... KB): <path>`).
2. Open a new issue at **[git.gtahub.st/TrustNo1/Darner/issues](https://git.gtahub.st/TrustNo1/Darner/issues)** and attach:
   - The `darner-logs-*.zip` file
   - Your **GPU model + VRAM**, **driver version**, **CPU**, and **RAM** (the log's first lines already have them, see below)
   - Which console you run as (**F1 > Picture > Console**: Series X or Series S)

**What the zip holds:** every `*.log` and `*.txt` in the Darner folder's `logs\` (and in a `logs\` beside or above `darner.exe`, if there is one), `controls.ini`, `truekeys.ini` with TrueKeys' own logs of the last two runs (`truekeys-run<N>.log`, written only with `log = on` in it), each title's `crashes.log`, `settings.ini`, `menu_style.ini` (F1's other rows) and `trainer.ini` (the trainer's switches and keys), and the text files beside the compiled pipelines (`static-samplers.txt`, `quad-pipelines.txt`, `drawn-pipelines.txt`, under `cache/pipelines/` in the zip). Compiled pipelines, saves and Aftermath dumps are not included.

### A picture defect: the bug bundle

Stand where the defect shows and press **Ctrl+F12** (or **F1 > Folders > Bug bundle for a picture defect**). A note says where the zip was written: `darner-bug-bundle-<date>.zip`, in the same folder as the log zip. Plain **F12** still takes a screenshot. The zip stays on your PC until you attach it yourself.

- `summary.txt`: version, card, driver, resolution, the picture settings, camera, place, clock, weather, whether Ray Reconstruction and frame generation are on, what was left out and why.
- `picture.png`: the finished picture, without Darner's menu and notes. With DLSS or FSR frame generation it is also without the game's interface.
- `scene.txt`: a scene that goes back to the spot. Set `DARNER_SCENE` to its path.
- `frame/`: one of the frames right after the picture, written down: `list.txt` has every draw with its programs, its textures and their sizes, `targets.txt` and `targets<N>.png` what the renderer draws into, small. The game stands still for a moment while it is made. It has no game files.
- `logs/` and the settings files: what the log zip takes, with your account name and computer name masked.

This zip is at most 45 MiB, so it can be attached where 50 MB is the limit. Saves are never included.

A second zip beside it, `darner-bug-bundle-<date>-upscaler.zip`, has what DLSS or FSR was given for that frame (`color`, `depth`, `motion`) and what it made (`output`), as raw rows in `.bin` with a `.json` that says size and format. It can be up to 160 MiB: attach it when somebody asks for it. With the game's own upscaler there is none.

### What the first lines of `play.log` say

Each run starts its log with which darner it is and what it runs on, so a report can be read without asking:

```
darner         build v2026.12.14.02 (release line not named by the build), commit 0123456789ab
exe            darner.exe 41234432 bytes, SHA-256 <64 hex digits>
os             Windows 10.0 build 26100
cpu            AMD Ryzen 7 7800X3D 8-Core Processor, 16 logical processors
memory         32768 MB of RAM; commit limit 40960 MB (RAM and page file)
launch         --console series-s --execute; DARNER_CONTROLS=mnk DARNER_DATA_DIR=<path> ...
```

- `darner`: the release the program was built as. If it is not the version you meant to install, an older copy is being started.
- `exe`: compare the SHA-256 with the release's file to rule out a damaged or modified `darner.exe`.
- `os`: under Wine or Proton it names Wine's version and the host's kernel.
- `launch`: the options of `darner run` and every `DARNER_*` variable set. A variable whose value is a path is listed by name only.
- `gpu` follows a few lines later, once the D3D12 device is made: the card's name, vendor and device id, driver version, its memory and the budget Windows gives the game.

No computer name, account name or serial number is written.

### "does not translate" lines

`shader: 29 of the title's 29 compute programs without a DXIL part did not translate ... (known, harmless, see #81)` is expected on every run that translates shaders and is not a crash cause. A `WARN ... shader: does not translate` line with a `hash=` is a different program: include it in a report.
