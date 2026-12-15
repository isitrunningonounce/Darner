# Linux / Proton: running Darner through Steam

Releases ship `darner.exe` alone, and it runs under Proton as it is: no scripts and no extra DLLs.
Tested on v2026.12.14.01 with an NVIDIA RTX 5080 (driver 620.85), Arch Linux, Proton Experimental.

1. **Install Proton Experimental** in Steam (Library, search "Proton Experimental", Install).
2. **Put `darner.exe` in your game folder**, next to `game_scarlett_master.exe`. Started with nothing after its name,
   darner finds the game beside it and runs it.
3. **Add it to Steam:** Games > Add a Non-Steam Game to My Library > Browse > that `darner.exe`.
4. **NVIDIA only, launch options** (Properties > General):
   ```
   __GL_SHADER_DISK_CACHE_SIZE=4294967295 %command%
   ```
   The game's driver shader cache is about 1.2 GB, over the driver's default limit (about 1 GB). Without this the
   driver can drop it and every start compiles again (CPU at 100% while loading). 4294967295 is the largest value
   the driver reads.
5. **Compatibility** (Properties > Compatibility): tick "Force the use of a specific Steam Play compatibility tool"
   and pick **Proton Experimental**.
6. **Play.** The first start preloads every shader in its window (about 20 minutes on a fast CPU). Let it finish.

## Good to know
- **Proton 11.0-3 (stable) does not run Darner on NVIDIA** (#1003): its vkd3d-proton translates some of the game's shaders wrongly and the driver crashes on them. Up to v2026.12.13.02 the game just closed right after the start (exit code 3); since v2026.12.14.01 it stops with a box saying so (exit code 79). Use Proton Experimental.
- **Changing the shortcut's Target resets its compatibility tool.** Pick Proton Experimental again after editing it.
- **Quit with darner's own quit, not Steam's Stop.** Stop kills the game while the NVIDIA driver may still be
  writing its shader cache; the driver then throws that cache away and the next start compiles everything again.
- **Steam drops text after `%command%`** in a non-Steam shortcut's launch options (it ends up in front of the
  command). Environment variables go before `%command%`; arguments for darner do not work there.
- **Saves and caches** are in the shortcut's Proton prefix:
  `~/.local/share/Steam/steamapps/compatdata/<id>/pfx/drive_c/users/steamuser/AppData/Local/darner/`.
- **DLSS and FSR files:** the first start that would use them asks in a Yes/No box whether to download them
  (NVIDIA's from github.com/NVIDIA-RTX/Streamline, AMD's from AMD's FidelityFX SDK; once). A "no" is kept; picking
  DLSS or FSR in F1 later asks again. Without the files the game runs with its own upscaler.
- **Microsoft's `d3dcompiler_47.dll` is not needed** on this release with NVIDIA: without it Wine's own compiler
  builds the helper shaders, since v2026.12.14.01 also the menu overlay's blend pass (before, the F1 menu was drawn solid).
