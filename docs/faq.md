# Frequently Asked Questions (Community Q&A)

Answers to the most common questions from players on Fluxer and in the repository's issues.

---

### 1. How does `darner` handle the console's shared memory?
Console titles expect a 16 GB **Unified Memory Architecture (UMA)** where CPU and GPU share the same physical RAM. Comparing, guarding and mirroring memory pages every frame costs a lot of CPU and PCIe time; `darner` avoids it in four ways:
1. **Graphics heap feed (`heapfeed.rs`):** the title's graphics heap is one buffer in the card's memory. Each range the title says it wrote is copied up over the copy queue; no page guards, no byte-by-byte comparing, nothing read back.
2. **Reserved (tiled) buffers (`sparse.rs`):** ray tracing structures, triangle position pools and streamed geometry get card memory only where it is used, in 64 KiB tiles.
3. **Pooled placed textures (`texheap.rs`):** textures are cut from heaps that stay, instead of asking Windows for each one.
4. **Pipelines released to disk (`pipeline/make.rs`):** a graphics pipeline made before any draw needs it is kept only as its blob on disk and made again from it, in milliseconds, at its first draw. Keeping all ~95,000 alive held about 11.7 GB of RAM in one run. The pipelines earlier runs drew with (`drawn-pipelines.txt`) stay resident (`DARNER_KEEP_DRAWN_PIPELINES=0` turns that off).

---

### 2. Is Ray Tracing on by default? What does Series S vs Series X change?
- **Ray Tracing:** **F1 > Picture > Ray tracing** is **hardware** by default; **off** is there for weaker cards (takes effect at the next start). It needs DXR tier 1.1. On a card without it the game runs with ray tracing off.
- **Console:** **F1 > Picture > Console** (next start), or `--console series-s` / `--console series-x` on `darner.exe run`, which wins over the menu. Without either, Series X. The first start picks one from your card ([Setup §3](setup-and-quickstart.md#3-settings-the-f1-menu)); 8 GB cards play Series S.
- **Resolution:** **F1 > Picture > Resolution** (next start): `1280x720`, `1664x936`, `1920x1080`, `2560x1440`, `3440x1440`, `5120x1440` or `3840x2160`; Native also has `2560x1080`, `3840x1080`, `3840x1200`, `3840x1600`, `5120x2160` and the sizes of 16:10 screens. Also `$env:DARNER_RESOLUTION`. On Series S without DLSS, keep `1920x1080` or smaller: larger sizes stop at the start.
- **Upscaler Off** draws the scene at the full output size on Series X (up to 3840x2160); on Series S at the game's own two thirds. **native DLAA** in the upscaler mode row is DLSS at the full output size.
- Short on video memory? See [Setup: Memory](setup-and-quickstart.md#memory-for-cards-with-less-video-memory).

---

### 3. How do I go Fullscreen?
- Press **`Alt + Enter`** in game to switch between a window and borderless fullscreen. The choice is kept for the next start.
- Or set **F1 > Display and info > Fullscreen (no border)**, or `$env:DARNER_DISPLAY_MODE = 'borderless'` before starting `darner.exe`.

---

### 4. I don't see `series-s.cmd`, `series-x.cmd`, `configure.cmd` or a zip!
Releases ship `darner.exe` alone. The `.cmd` files, `launch.ps1`, `options.ini`, the FULL / UPDATE zips and the Linux zip were in old packages and are gone. You do not need them:

- **Start:** put `darner.exe` in the game folder, beside `game_scarlett_master.exe`, and double-click it ([Setup](setup-and-quickstart.md)).
- **Series S or X:** **F1 > Picture > Console**, or `--console series-s` / `--console series-x` on `darner.exe run`.
- **Other settings:** the **F1** menu. `DARNER_*` variables set before the start still work and win over the menu ([Switches](environment-variables.md)).
- **Old `darner-settings.txt`:** it is not read any more; set those settings again in F1.
- **Linux:** [Linux / Proton](linux-proton.md).

---

### 5. Do I still need NVIDIA Profile Inspector? Why did Profile Inspector not stop my crashes?
- **No.** When NVIDIA's shader heap is below 1024 MiB, the start sets it to 2048 MiB (1024 MiB on an 8 GB card) itself (Windows asks for administrator permission once). By hand: `& "C:\path\to\darner.exe" nv-profile --mb 2048` from an **Administrator PowerShell**; `nv-profile` alone shows the value.
- **Why manual Profile Inspector failed for many people:** guides copied from older builds added another port's exe instead of **`darner.exe`**, which leaves `darner.exe` at the default 512 MiB heap (the start-up advisor warns you if it still is).
- **Manual NVIDIA Profile Inspector steps (if you want them):**
  1. Open `nvidiaProfileInspector.exe`, click **Create new profile** (sun/star icon), name it `darner`.
  2. Enable the **Show unknown settings** filter icon (top bar) so hidden driver hex keys appear.
  3. Find **`0x001ABC0F`** and set it to **`0x80000000`** (2048 MiB) or **`0x40000000`** (1024 MiB).
  4. Click **Add application to current profile** and select your **`darner.exe`** *(not another port's exe)*.
  5. Click **Apply changes** (top right).
- **If a device-removal crash persists with the heap set:** see the [troubleshooting guide](troubleshooting-and-crashes.md). `DARNER_D3D12_DRED=1` records the command list and faulting GPU address.

---

### 6. Why does my game crash after 5–10 minutes on an 8 GB GPU (e.g., RTX 3070 Laptop / 4060), or have random frame drops while driving?
- **Crashes after 5–10 minutes:**
  1. Check that NVIDIA's shader heap is set for **`darner.exe`**: `darner.exe nv-profile` (or **F1 > Memory > NVIDIA shader heap**) should say `1024` or `2048 MiB`, not `512`.
  2. Lower **F1 > Memory > Streaming budget** (for example `2500` or `2000` MB). 8 GB cards otherwise keep the game's own budget.
  3. Set **F1 > Memory > Texture quality** to **1 level down** (or 2) if the card's memory still fills.
  4. On 16 GB RAM PCs, keep the Windows **pagefile** on, on an SSD (system managed or 16–32 GB).
- **Stutters / frame drops in new areas:**
  - After a new build, let the first start's shader preload finish, or run **F1 > Shaders > Preload shaders**. The pipelines earlier runs drew with stay resident from the next start on.
  - Optional tuning switches: `DARNER_PIPELINE_WAIT_MS=8` (a per-frame wait budget for graphics pipelines), `DARNER_KEPT_MIPS_MB=512` (8–12 GB cards), `DARNER_KEEP_GRAPHICS_PIPELINES=1` (keep *all* warmed graphics pipelines: **64 GB+ RAM only**) and `DARNER_WAIT_SPIN_US=50` (polling for the title's single-object waits; off by default, at most 200 µs; compare the same route, longer spins can hurt). Details in [Switches](environment-variables.md).
  - Keep the game and the shader cache on an **SSD**. **F1 > Tools > Folders > Shader cache folder** moves the cache.

---

### 7. How do I switch between Gamepad and Keyboard/Mouse?
- **Automatic (default):** controllers work; mouse and keyboard stay off until you turn on **F1 > Controls > Mouse and keyboard** (at once, kept in `controls.ini`), after which both work together. **Direct mouse aim** (1:1 camera) is on by default.
- **Gamepad only or keyboard and mouse only:** **F1 > Controls > Input mode** (`Auto`, `Keyboard & Mouse`, `Gamepad`, `DualSense (native)`; next start). Button icons: **Button prompts** (`Auto`, `Xbox`, `PlayStation`, keyboard keys) in the same tab.
- Controller remaps, paddles, macros and Create + button combos: **F1 > Controls > Controller bindings**. See [Controls & Input](controls-and-input.md).

---

### 8. Copying saves crashed Darner or started a new game from scratch!
- **Started from scratch:** saves live in `%LOCALAPPDATA%\darner\data\7952987A\` (or `<data_dir>\7952987A\` if you moved it; `darner.exe config` prints `data_dir`). Copy **both** `saves\` **and** `storage\` there, with no extra nested folder. Old launcher packages kept saves in their own `data\` folder instead. With several profiles, each profile but the first has `7952987A\profiles\<id>\`.
- **Easier:** put the save (zip or folder) into `Saves` in the game folder and use **F1 > Save data > Import save**. It backs up your old save first.
- **Crashed on launch after copying:** do **NOT** copy `settings.ini` or `temp\` from an earlier build or another port, only **`saves`** and **`storage`**. Delete `7952987A\settings.ini` if you copied another port's file.

---

### 9. Where did the source code come from, and what if I don't trust prebuilt `.exe` files?
- Darner's sources and their origins are listed in [NOTICE.md](../NOTICE.md).
- Every change is public in the repository's history at [git.gtahub.st/TrustNo1/Darner](https://git.gtahub.st/TrustNo1/Darner). If you never run prebuilt `.exe` files, install Rust, the Visual Studio C++ Build Tools and the Windows SDK and run `cargo build --release -p darner` yourself (see the [README](../README.md)).

---

### 10. Can I disable lens flares or the vignette effect?
Yes: **F1 > Screen effects** has **Vignette** and **Lens flare** switches (plus aim vignette, depth of field, heat haze and others). Lens flare needs the title's b99f876b executable; the vignette switch translates the shaders again once.

---

### 11. Why does one key trigger two actions (for example, Space both jumps and melees)?
Key bindings are not context-sensitive: if one key is on several actions, every matching controller button is sent while it is held. In `controls.ini`, `sprint` sends **A** (jump / confirm) and `jump` sends **X**, which is melee in this title; a Space on both sends **A + X**. In a vehicle some keys change role (the handbrake key sends **A**). Give each action its own key in **F1 > Controls > Key bindings**, or pick a ready layout there (**Key layout**: Darner, Classic PC, Modern PC). See [Controls & Input](controls-and-input.md).

---

### 12. Where are the cache and data folders, and can I move them?
- **Defaults:** `%LOCALAPPDATA%\darner\data` for saves and settings, `%LOCALAPPDATA%\darner\cache-next` for the shader cache, `%LOCALAPPDATA%\darner\logs` for logs.
- **Moving them:** **F1 > Tools > Folders** (**Darner folder**, **Shader cache folder**); the next start moves the files. `DARNER_HOME`, `DARNER_DATA_DIR`, `DARNER_CACHE_DIR` and `DARNER_PIPELINE_CACHE_DIR` set in Windows win over the menu. `darner.exe config` prints the paths in use.
- **What is safe:** the cache is made again when deleted (**F1 > Shaders > Clear shader cache**); `data` holds saves and must be kept.

---

### 13. How do I report a bug?
Use **F1 > Zip logs for a bug report** (on the bar under the list; or `darner.exe zip-logs`). It zips the newest logs and settings with your user name taken out and shows the zip in File Explorer. Check it, then attach it to an issue at [git.gtahub.st/TrustNo1/Darner/issues](https://git.gtahub.st/TrustNo1/Darner/issues) or post it on the Darner Fluxer server. For a picture defect, press **Ctrl+F12** where it shows and attach the bug bundle instead: it has the picture and the logs ([what is in it](troubleshooting-and-crashes.md#a-picture-defect-the-bug-bundle)).

---

### 14. How do I know a new version is out?
Look at the [Releases](releases.md) page or the #releases channel. Darner does not check for updates itself.

---

### 15. What is path tracing in F1, and why does End change the picture?
**F1 > Graphics > Path tracing** (experimental, off by default; it is VIPT by noasden) replaces the game's own light with path traced light. It needs an NVIDIA RTX card, ray tracing, DLSS and Ray Reconstruction, and costs many FPS. **Asynchronous compute** in F1 has to be **Off**, which counts from the next start. The row says whether it is on, or what is missing.
- **End** turns it off and on again while you play, until the next start. A note at the top says when its light is there: at once within a minute after it was turned off, else after a few seconds (the first time a minute or more). **Shift + End** shows the game's own light on the left half of the picture and the path traced one on the right, and turns path tracing on for that if it is off. The row **Path tracing: compare** does the same.
- Both do nothing until path tracing has been on since the start, while the F1 menu is open, or when you have End for something else (key bindings of either keyboard mode, `controls.ini`, a trainer hotkey, also one with Ctrl or Shift). The number pad's End is never taken.
