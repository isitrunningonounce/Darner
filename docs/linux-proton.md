# Linux / Proton: running Darner through Steam

Releases ship `darner.exe` alone, and it runs under Proton as it is: no scripts and no extra DLLs.
Tested on v2026.12.14.08 with an NVIDIA RTX 5080 (driver 620.85), Arch Linux, Proton Experimental.

1. **Install Proton Experimental** in Steam (Library, search "Proton Experimental", Install).
2. **Put `darner.exe` in your game folder**, next to `game_scarlett_master.exe`. Started with nothing after its name,
   darner finds the game beside it and runs it.
3. **Add it to Steam:** Games > Add a Non-Steam Game to My Library > Browse > that `darner.exe`.
4. **NVIDIA only, launch options** (Properties > General):
   ```
   __GL_SHADER_DISK_CACHE_SIZE=4294967295 %command%
   ```
   The game's driver shader cache is about 1.7 GB, over the driver's default limit (about 1 GB). Without this the
   driver can drop it and every start compiles again. 4294967295 is the largest value the driver reads.
   That limit counts for everything in the folder, and all your games share one. If every start still compiles again, look
   how large the folder is (`du -sh ~/.cache/nvidia`): near 4.3 GB, give Darner one of its own. Make it first
   (`mkdir -p ~/.cache/darner-nvidia`), then, with your own name:
   ```
   __GL_SHADER_DISK_CACHE_PATH=/home/<name>/.cache/darner-nvidia __GL_SHADER_DISK_CACHE_SIZE=4294967295 %command%
   ```
   The first start with it compiles once more. (One player's starts went from minutes of compiling to under 3 seconds that way.)
5. **Compatibility** (Properties > Compatibility): tick "Force the use of a specific Steam Play compatibility tool"
   and pick **Proton Experimental**.
6. **Play.** The first start preloads every shader in its window (about 20 minutes on a fast CPU). Let it finish.

## Good to know
- **Proton 11.0-3 (stable) does not run Darner on NVIDIA** (#1003): its vkd3d-proton translates some of the game's shaders wrongly and the driver crashes on them. Up to v2026.12.13.02 the game just closed right after the start (exit code 3); since v2026.12.14.01 it stops with a box saying so (exit code 79). Use Proton Experimental.
- **Changing the shortcut's Target resets its compatibility tool.** Pick Proton Experimental again after editing it.
- **Quit with darner's own quit (F1 > the arrow beside Save > Save and close game), not Steam's Stop.** Stop kills the game while the NVIDIA driver may still be
  writing its shader cache; the driver then throws that cache away and the next start compiles everything again.
- **Steam drops text after `%command%`** in a non-Steam shortcut's launch options (it ends up in front of the
  command). Environment variables go before `%command%`; arguments for darner do not work there.
- **Saves and caches** are in the shortcut's Proton prefix:
  `~/.local/share/Steam/steamapps/compatdata/<id>/pfx/drive_c/users/steamuser/AppData/Local/darner/`.
- **To update, keep the shortcut and replace `darner.exe` in the same place.** A second shortcut gets a new `<id>` and with it an empty
  prefix: the game then asks for a new game, and the shaders are made again. The old saves are still in the first one's prefix, as long as
  nobody deletes it. Start the old shortcut again, or copy `data/7952987A/` (its `saves` **and** `storage` folders) from the old prefix into the new
  one with the game closed. "Logs for a bug report" below shows how to find the `<id>`s.
- **DLSS and FSR files:** the first start that would use them asks in a Yes/No box whether to download them
  (NVIDIA's from github.com/NVIDIA-RTX/Streamline, AMD's from AMD's FidelityFX SDK; once). A "no" is kept; picking
  DLSS or FSR in F1 later asks again. Without the files the game runs with its own upscaler.

## Logs for a bug report
`darner zip-logs` cannot be started from a Steam shortcut (Steam drops arguments after `%command%`). By default,
the play logs are plain files in the prefix:
`~/.local/share/Steam/steamapps/compatdata/<id>/pfx/drive_c/users/steamuser/AppData/Local/darner/logs/`.
If you moved the Darner folder in F1 or set `DARNER_HOME`, open the `logs` folder there. If Darner could not
write to its home, also check the `logs` folder beside `darner.exe`.
Attach the newest `darner-play-*.log` (the run that showed the problem), zipped if it is large. Paths in it show
your Linux home folder (`Z:\home\<name>\...`); replace your name if you like.

To find the `<id>`: `ls -d ~/.local/share/Steam/steamapps/compatdata/*/pfx/drive_c/users/steamuser/AppData/Local/darner`.

## Other graphics cards
Only NVIDIA is tested here. Darner checks at start that the card has mesh shaders (shader model 6.6) and
`SV_Barycentrics`, and stops (the log says which is missing) when it has not. Under Proton these come from the Vulkan driver
through vkd3d-proton:
- **AMD (RADV, Mesa):** RDNA2 and newer (RX 6000 and up) have mesh shaders. RDNA1 (RX 5000) has none (#630).
  Faces could be deformed there (jaws hanging open), most likely because the program that works out their animation reads
  old values between its steps. On AMD cards under Wine and Proton, the game runs a program of ours in its place; everybody else
  keeps the one they had. It is tested on other cards only, and not yet seen to help on such a PC.
  No report on the current release yet; one is welcome.
- **Steam Deck:** RDNA2, so the check should pass; untested (memory and speed are another question).
- **Intel Arc:** reports were from an older release (#980, #1029).
