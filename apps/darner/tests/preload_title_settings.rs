use std::{fs, process::Command};

#[test]
fn manual_preload_uses_the_titles_translation_settings_and_worker_limit() {
    let root = std::env::temp_dir().join(format!("darner-preload-settings-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let data = root.join("data");
    // No manifest: the synthetic title has id zero.
    let title = data.join("00000000");
    fs::create_dir_all(&title).unwrap();
    fs::write(
        title.join("menu_style.ini"),
        "early_depth=0\npreload_workers=2\n",
    )
    .unwrap();

    let mut command = Command::new(env!("CARGO_BIN_EXE_darner"));
    command
        .args(["preload", "game.exe", "--used"])
        .current_dir(&root)
        .env("LOCALAPPDATA", &root)
        .env("DARNER_HOME", root.join("home"))
        .env("DARNER_DATA_DIR", data)
        .env("DARNER_CACHE_DIR", root.join("cache"))
        .env("DARNER_PIPELINE_CACHE_DIR", root.join("pipelines"))
        .env("DARNER_SHADER_REPLACE", "0");
    for var in [
        "DARNER_HOME_PICKED",
        "DARNER_DATA_DIR_PICKED",
        "DARNER_CACHE_DIR_PICKED",
        "DARNER_EARLY_DEPTH",
        "DARNER_PRELOAD_JOBS",
    ] {
        command.env_remove(var);
    }
    let menu = command.output().unwrap();
    let blank = command
        .env("DARNER_EARLY_DEPTH", " ")
        .env("DARNER_PRELOAD_JOBS", " ")
        .output()
        .unwrap();
    let explicit = command
        .env("DARNER_EARLY_DEPTH", "1")
        .env("DARNER_PRELOAD_JOBS", "3")
        .args(["--jobs", "1"])
        .output()
        .unwrap();
    fs::remove_dir_all(&root).unwrap();

    assert!(menu.status.success() && blank.status.success() && explicit.status.success());
    let menu = String::from_utf8_lossy(&menu.stdout);
    assert!(menu.contains("menu: DARNER_EARLY_DEPTH=0"), "{menu}");
    assert!(menu.contains("Preloading on 2 threads"), "{menu}");
    let blank = String::from_utf8_lossy(&blank.stdout);
    assert!(blank.contains("menu: DARNER_EARLY_DEPTH=0"), "{blank}");
    assert!(blank.contains("Preloading on 2 threads"), "{blank}");
    let explicit = String::from_utf8_lossy(&explicit.stdout);
    assert!(
        !explicit.contains("menu: DARNER_EARLY_DEPTH="),
        "{explicit}"
    );
    assert!(explicit.contains("Preloading on 1 threads"), "{explicit}");
}
