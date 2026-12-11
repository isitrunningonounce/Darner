# Linux / Proton: running Darner through Steam

Releases ship `darner.exe` alone, and it runs under Proton as it is: no scripts and no extra DLLs.
Tested on v2026.12.10.05 with an NVIDIA RTX 5080 (driver 620.85), Arch Linux, Proton Experimental.

1. **Install Proton Experimental** in Steam (Library, search "Proton Experimental", Install).
2. **Put `darner.exe` in your game folder**, next to `game_scarlett_master.exe`. Started with nothing after its name,
   darner finds the game beside it and runs it.
3. **Add it to Steam:** Games > Add a Non-Steam Game to My Library > Browse > that `darner.exe`.
4. **NVIDIA only, launch options** (Properties > General):
   ```
   VKD3D_CONFIG=no_descriptor_heap __GL_SHADER_DISK_CACHE_SIZE=4294967295 %command%
   ```
   - `VKD3D_CONFIG=no_descriptor_heap`: with vkd3d-proton's descriptor heap (Proton Experimental's default) every
     start compiled again (game at ~12 cores, driver cache +24 MB in 20 s on v2026.12.10.05); with it off the second
     start loaded at once (~1.3 cores, +1.3 MB in 30 s).
   - `__GL_SHADER_DISK_CACHE_SIZE`: the game's driver shader cache is over the driver's default limit (about 1 GB);
     without this the driver can drop it. 4294967295 is the largest value the driver reads.
5. **Compatibility** (Properties > Compatibility): tick "Force the use of a specific Steam Play compatibility tool"
   and pick **Proton Experimental**.
6. **Play.** The first start preloads every shader in its window (about 20 minutes on a fast CPU). Let it finish.

## Good to know
- **Proton 11.0-3 (stable) closes right after the start** (exit code 3) on v2026.12.10.05; use Proton Experimental.
- **Changing the shortcut's Target resets its compatibility tool.** Pick Proton Experimental again after editing it.
- **Quit with darner's own quit, not Steam's Stop.** Stop kills the game while the NVIDIA driver may still be
  writing its shader cache; the driver then throws that cache away and the next start compiles everything again.
- **Steam drops text after `%command%`** in a non-Steam shortcut's launch options (it ends up in front of the
  command). Environment variables go before `%command%`; arguments for darner do not work there.
- **Saves and caches** are in the shortcut's Proton prefix:
  `~/.local/share/Steam/steamapps/compatdata/<id>/pfx/drive_c/users/steamuser/AppData/Local/darner/`.
- **DLSS:** the start-up download (`darner get-dlss`) runs Windows PowerShell, which Proton does not have, so it
  fails there. Without NVIDIA's files the game runs with its own upscaler.
- **Microsoft's `d3dcompiler_47.dll` is not needed** on this release with NVIDIA: without it Wine's own compiler
  builds every helper shader but the menu overlay's blend pass (`overlay: no blend pass, the menu is drawn solid`).
