//! Darner's settings for the optional native NGX neural pass.
use darner_gpu::dlss::neural::{self as nr, DEFAULTS, Options};
use std::path::Path;
use std::sync::Mutex;

static CURRENT: Mutex<Options> = Mutex::new(DEFAULTS);
const ROWS: &[(&str, &str, &str)] = &[
    (
        "enabled",
        "Enable DLSS 5",
        "Experimental. Applies only when DLSS is the active upscaler. If NVIDIA declines neural rendering, standard DLSS continues.",
    ),
    (
        "preset",
        "NR Preset",
        "Neural rendering preset. Changing it recreates the NGX feature.",
    ),
    (
        "style",
        "NR Style",
        "Style index passed to NVIDIA neural rendering.",
    ),
    (
        "intensity",
        "NR Intensity",
        "Strength of the neural effect.",
    ),
    (
        "tone",
        "NR Local Tone",
        "Influence of neural tone adjustments.",
    ),
    (
        "structure",
        "NR Local Structure",
        "Strength of local structure changes.",
    ),
    (
        "skin",
        "NR Skin Structure",
        "Separate skin structure strength. Auto uses the runtime default.",
    ),
    (
        "mask",
        "NR Automatic Mask",
        "Ask neural rendering to generate a mask.",
    ),
    (
        "ui",
        "NR UI Correction",
        "Request correction for interface content in the scene.",
    ),
];
pub(super) fn rows() -> impl Iterator<Item = &'static str> {
    ROWS.iter().map(|r| r.0)
}
fn idx(k: &str) -> usize {
    ROWS.iter().position(|r| r.0 == k).expect("known NR row")
}
pub(super) fn label(k: &str) -> String {
    ROWS[idx(k)].1.into()
}
fn choices(k: &str) -> Vec<String> {
    match k {
        "preset" | "style" => (0..4).map(|i| i.to_string()).collect(),
        "enabled" | "mask" | "ui" => vec!["Off".into(), "On".into()],
        _ => {
            let mut result = Vec::new();
            if k == "skin" {
                result.push("Auto".into())
            }
            result.extend((0..=20).map(|n| format!("{}%", n * 5)));
            result
        }
    }
}
fn get(o: Options, k: &str) -> usize {
    let level = |v: f32| (v * 20.).round() as usize;
    match k {
        "enabled" => o.enabled as usize,
        "preset" => o.preset as usize,
        "style" => o.style as usize,
        "intensity" => level(o.intensity),
        "tone" => level(o.tone),
        "structure" => level(o.structure),
        "skin" => {
            if o.skin < 0. {
                0
            } else {
                1 + level(o.skin)
            }
        }
        "mask" => o.mask as usize,
        "ui" => o.ui as usize,
        _ => 0,
    }
}
fn put(o: &mut Options, k: &str, i: usize) -> bool {
    if !rows().any(|r| r == k) || i >= choices(k).len() {
        return false;
    }
    let v = i as f32 / 20.;
    match k {
        "enabled" => o.enabled = i == 1,
        "preset" => o.preset = i as u32,
        "style" => o.style = i as u32,
        "intensity" => o.intensity = v,
        "tone" => o.tone = v,
        "structure" => o.structure = v,
        "skin" => o.skin = if i == 0 { -1. } else { (i - 1) as f32 / 20. },
        "mask" => o.mask = i == 1,
        "ui" => o.ui = i == 1,
        _ => return false,
    }
    true
}

pub(super) struct Row {
    pub values: Vec<String>,
    pub at: usize,
    pub help: String,
}
pub(super) fn default_index(key:&str)->usize {get(DEFAULTS,key)}
pub(super) fn row(key: &str) -> Row {
    let o = *CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    Row {
        values: choices(key),
        at: get(o, key),
        help: ROWS[idx(key)].2.into(),
    }
}
fn encode(o: Options) -> String {
    rows()
        .map(|k| format!("{k} = {}\n", choices(k)[get(o, k)]))
        .collect()
}
fn decode(s: &str) -> Options {
    let mut o = DEFAULTS;
    for line in s.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if let Some(i) = choices(k)
                .iter()
                .position(|item| item.eq_ignore_ascii_case(v.trim()))
            {
                put(&mut o, k, i);
            }
        }
    }
    o
}
pub(super) fn load(path: &Path) {
    let o = std::fs::read_to_string(path.with_file_name("dlss5.ini"))
        .map(|s| decode(&s))
        .unwrap_or(DEFAULTS);
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = o;
    nr::configure(o);
}
pub(super) fn set(path: &Path, key: &str, index: Option<usize>) -> Result<(), String> {
    let mut guard = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    let mut o = *guard;
    if !put(&mut o, key, index.unwrap_or_else(|| get(DEFAULTS, key))) {
        return Err("Invalid neural option".into());
    }
    super::save(&path.with_file_name("dlss5.ini"), &encode(o))
        .map_err(|e| format!("Cannot save DLSS 5 settings: {e}"))?;
    *guard = o;
    nr::configure(o);
    Ok(())
}
#[test]
fn every_neural_choice_round_trips() {
    for k in rows() {
        for i in 0..choices(k).len() {
            let mut o = DEFAULTS;
            assert!(put(&mut o, k, i));
            assert_eq!(decode(&encode(o)), o);
            assert_eq!(get(o, k), i);
        }
    }
    assert_eq!(
        decode("skin = nan\nintensity = 500%\npreset = 99"),
        DEFAULTS
    );
}
