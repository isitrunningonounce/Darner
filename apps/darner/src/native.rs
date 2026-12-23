//! The game as a Windows program of its own (`native/`, from Hustler by CoinTosser, GPL-3.0-or-later): where the folder `native` beside `darner.exe` has
//! its parts, a start without arguments makes that program from the player's own copy of the game and starts it instead of loading the console's.
//!
//! The folder holds `darner_native.dll` and `darner-native.exe` (built from `native/`), Microsoft's `D3D12\D3D12Core.dll`, and `render.pack` with
//! `render.pipelines`. What is made there from the game stays on the player's computer.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

/// What has to be there.
const PARTS: [&str; 5] = ["darner_native.dll", "darner-native.exe", "render.pack", "render.pipelines", "D3D12/D3D12Core.dll"];
/// The program made: NVIDIA's profile goes by this name.
const PROGRAM: &str = "darner.exe";

/// The folder with the parts, beside the program in `beside`. `Err`: it is there and lacks some.
fn folder(beside: &Path) -> Result<Option<PathBuf>> {
    let folder = beside.join("native");
    if !folder.is_dir() {
        return Ok(None);
    }
    let missing: Vec<_> = PARTS.into_iter().filter(|part| !folder.join(part).is_file()).collect();
    if !missing.is_empty() {
        bail!("{} lacks {}", folder.display(), missing.join(", "));
    }
    Ok(Some(folder))
}

/// Starts the game's Windows program, if its parts are here. `false`: they are not, and the game starts as ever. `log`: this start's; the program's
/// own lies beside it.
pub(crate) fn start(game: &Path, log: Option<&Path>) -> Result<bool> {
    let beside = std::env::current_exe()?.parent().context("the program's own folder")?.to_path_buf();
    let Some(folder) = folder(&beside)? else { return Ok(false) };
    let program = folder.join(PROGRAM);
    let made = Command::new(folder.join("darner-native.exe"))
        .arg("pc-program")
        .args([game, &program])
        .arg(crate::header::build_name())
        .output()
        .context("making the game's Windows program")?;
    if !made.status.success() {
        bail!("the game's Windows program was not made: {}", String::from_utf8_lossy(&made.stderr).trim());
    }
    let config = darner_core::Config::load()?;
    let mut run = Command::new(&program);
    run.current_dir(&folder)
        .env("DARNER_GAME_DIR", game.parent().context("the game's folder")?)
        .env("DARNER_DATA_DIR", &config.data_dir)
        .env("DARNER_CACHE_DIR", &config.cache_dir);
    let models = beside.join("dlss");
    if std::env::var_os("DARNER_DLSS_PATH").is_none() && models.is_dir() {
        run.env("DARNER_DLSS_PATH", models);
    }
    let its = log.map(|log| log.with_file_name(format!("{}-native.log", log.file_stem().unwrap_or_default().to_string_lossy())));
    if let Some(its) = &its {
        run.env("DARNER_LOG_FILE", its);
    }
    // (Not our pipes: they end with this process.)
    run.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut game = run.spawn().with_context(|| format!("starting {}", program.display()))?;
    println!("native         {}", program.display());
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(10) {
        if let Some(ended) = game.try_wait()? {
            if ended.success() {
                return Ok(true);
            }
            bail!("the game ended while starting ({ended}); its log: {}", its.map_or_else(|| "none".into(), |its| its.display().to_string()));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_counts_only_whole() {
        let at = std::env::temp_dir().join(format!("darner-native-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        assert!(folder(&at).unwrap().is_none());
        std::fs::create_dir_all(at.join("native/D3D12")).unwrap();
        assert!(folder(&at).unwrap_err().to_string().contains("render.pack"));
        PARTS.iter().for_each(|part| std::fs::write(at.join("native").join(part), b"").unwrap());
        assert_eq!(folder(&at).unwrap(), Some(at.join("native")));
        std::fs::remove_dir_all(&at).unwrap();
    }
}
