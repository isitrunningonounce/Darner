# Releases

Darner releases are announced on [git.gtahub.st/TrustNo1/Darner/releases](https://git.gtahub.st/TrustNo1/Darner/releases). Old GitHub, Codeberg and CodeFloe links are out of date.

- **What a release is:** `darner.exe` alone. There is no zip, no Linux package and no launcher scripts; the replacement shaders are inside the exe. NVIDIA's DLSS and AMD's FSR files are downloaded by the first start when you say yes (or later with `darner.exe get-dlss` / `darner.exe get-fsr`).
- **Where to get it:** `darner.exe` is attached to each release page, and posted in the #releases channel on the Darner Fluxer server ([fluxer.gg/tvbi7U5D](https://fluxer.gg/tvbi7U5D)).
- **Names:** releases are named by date, `vYYYY.MM.DD.NN` (for example `v2026.12.14.02`). The first lines of a log name the build.
- **New versions:** darner does not look for updates by itself. The release page and the #releases channel say when there is one; **Update Darner** in the launcher (or `darner.exe update`) asks the release page when you press it, downloads the latest `darner.exe`, checks it against the SHA-256 the release names and puts it in place. The one before stays beside it as `darner.exe.old`.

## Updating

1. Close the game.
2. Replace `darner.exe` in your game folder with the new one.
3. Start it. The first start of a new `darner.exe` preloads the shaders earlier runs used (the **Preparing shaders** window); let it finish, or press **Play now**.

Saves, settings, profiles and the shader cache stay where they are (`%LOCALAPPDATA%\darner`, or the folders picked in **F1 > Tools > Folders**). Setup for a first install: [Setup and quick start](setup-and-quickstart.md). Linux: [Linux / Proton](linux-proton.md).

## Reporting a problem

Use **F1 > Zip logs for a bug report** (or `darner.exe zip-logs`), check the zip, and attach it to an issue at [git.gtahub.st/TrustNo1/Darner/issues](https://git.gtahub.st/TrustNo1/Darner/issues) or post it on the Fluxer server. Say which release you play.
