use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const PLAY: &str = "darner-play-20261211-010203-42.log";
const MARKER: &str = "fixture play line";

struct Fixture {
    root: PathBuf,
    exe: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("darner-zip-home-{name}-{}-{stamp}", std::process::id()));
        let bin = root.join("package/bin");
        fs::create_dir_all(&bin).unwrap();
        let exe = bin.join(format!("darner{}", std::env::consts::EXE_SUFFIX));
        fs::hard_link(env!("CARGO_BIN_EXE_darner"), &exe)
            .or_else(|_| fs::copy(env!("CARGO_BIN_EXE_darner"), &exe).map(|_| ()))
            .unwrap();
        Self { root, exe }
    }

    fn put(&self, path: impl AsRef<Path>, data: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn zip(&self, home: Option<&Path>) -> (String, Vec<u8>) {
        let mut cmd = Command::new(&self.exe);
        cmd.arg("zip-logs").current_dir(&self.root);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().to_ascii_uppercase().starts_with("DARNER_") {
                cmd.env_remove(key);
            }
        }
        cmd.env("LOCALAPPDATA", self.root.join("profile"))
            .env("USERPROFILE", self.root.join("profile"))
            .env("DARNER_DATA_DIR", self.root.join("unused-data"))
            .env("DARNER_CACHE_DIR", self.root.join("unused-cache"));
        if let Some(home) = home {
            cmd.env("DARNER_HOME", home);
        }
        let output = cmd.output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let stdout = String::from_utf8(output.stdout).unwrap();
        let location = stdout.lines().find(|line| line.starts_with("Logs zipped (")).unwrap();
        let path = location.split_once("): ").unwrap().1;
        let zip = fs::read(path).unwrap();
        (stdout, zip)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn assert_entry(out: &str, name: &str) {
    assert!(out.lines().any(|line| line == format!("in the zip: {name}")), "{out}");
}

#[test]
fn default_profile_log_is_in_the_zip_and_redacted() {
    let f = Fixture::new("default");
    f.put(format!("profile/darner/logs/{PLAY}"), &format!(r"{MARKER} C:\Users\FixtureName\file"));
    f.put("profile/darner/logs/previous.zip", "not a log");
    let (out, zip) = f.zip(None);
    assert_entry(&out, &format!("home/logs/{PLAY}"));
    assert!(!out.contains("previous.zip"));
    let zip = String::from_utf8_lossy(&zip);
    assert!(zip.contains(MARKER));
    assert!(zip.contains(r"C:\Users\<user>\file"));
    assert!(!zip.contains("FixtureName"));
}

#[test]
fn configured_home_wins_and_distinct_package_logs_are_preserved() {
    let f = Fixture::new("configured");
    let home = f.root.join("chosen");
    let saved = f.root.join("saved");
    f.put("profile/darner/folders.txt", &format!("DARNER_HOME={}", saved.display()));
    f.put("saved/logs/wrong.txt", "not this home");
    for folder in ["package/logs", "package/bin/logs", "chosen/logs"] {
        f.put(format!("{folder}/{PLAY}"), folder);
    }
    let (out, _) = f.zip(Some(&home));
    for prefix in ["logs", "bin/logs", "home/logs"] {
        assert_entry(&out, &format!("{prefix}/{PLAY}"));
    }
    assert!(!out.contains("wrong.txt"));
}

#[test]
fn standalone_collection_reads_saved_picks_without_moving_them() {
    let f = Fixture::new("saved");
    let saved = f.root.join("saved");
    let old = f.root.join("old");
    f.put("saved/logs/new.log", MARKER);
    f.put("old/logs/old.log", MARKER);
    let pick = format!("DARNER_HOME={}\n", saved.display());
    f.put("profile/darner/folders.txt", &pick);
    let (out, _) = f.zip(None);
    assert_entry(&out, "home/logs/new.log");
    assert!(!out.contains("old.log"));

    let pending = format!("{pick}MOVE_HOME_FROM={}\n", old.display());
    f.put("profile/darner/folders.txt", &pending);
    let (out, _) = f.zip(None);
    assert_entry(&out, "home/logs/old.log");
    assert_eq!(fs::read_to_string(f.root.join("profile/darner/folders.txt")).unwrap(), pending);
}

#[test]
fn portable_home_collects_the_same_directory_once() {
    let f = Fixture::new("portable");
    f.put(format!("package/logs/{PLAY}"), MARKER);
    let (out, _) = f.zip(Some(&f.root.join("package/bin/..")));
    assert_entry(&out, &format!("logs/{PLAY}"));
    assert_eq!(out.lines().filter(|line| line.ends_with(PLAY)).count(), 1, "{out}");
}
