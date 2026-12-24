//! Native, isolated-process coverage for an external MFG Unlocker's DXGI hooks.
//! Run with the same MFG/Streamline paths as gameplay, using `--ignored --exact
//! mods::graphics_tests::mfg_preload_matches_gameplay_cache_identity`. No game is
//! started. Each probe uses a temporary cache and loads no general mods.
//! Enable `GpuNameOverride=1` under `[Compatibility]` in `RTX40MFG-UI.ini`
//! beside the test executable so the negative control reproduces the mismatch.

use std::path::Path;
use std::process::Command;

use darner_gpu::pipeline::preload as pipelines;

#[test]
fn the_built_in_unlocker_takes_an_rtx_40_to_darners_own_path_unless_a_backend_is_named() {
    use super::builtin_takes_own_path;
    use darner_hle::mfg::Arch;
    assert!(builtin_takes_own_path(Arch::Ada, false));
    assert!(!builtin_takes_own_path(Arch::Ada, true));
    // (An RTX 50 makes several by itself, through Streamline too.)
    assert!(!builtin_takes_own_path(Arch::Blackwell, false));
}

#[test]
#[ignore = "requires native Windows, NVIDIA and an external MFG Unlocker/Streamline runtime"]
fn mfg_preload_matches_gameplay_cache_identity() {
    let root = std::env::temp_dir().join(format!("darner-mfg-identity-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let mut identities = Vec::new();
    for role in ["gameplay", "coordinator", "worker", "without_hooks"] {
        let result = root.join(format!("{role}.txt"));
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "mods::graphics_tests::graphics_identity_probe",
                "--nocapture",
            ])
            .env("GRAPHICS_PROBE_ROLE", role)
            .env("GRAPHICS_PROBE_RESULT", &result)
            .env("DARNER_CACHE_DIR", root.join("cache"))
            .env("DARNER_NO_MODS", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{role}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let identity = std::fs::read_to_string(&result).unwrap();
        println!("{role}: {identity}");
        assert_eq!(
            identity.starts_with("external=true\n"),
            role != "without_hooks",
            "only the negative-control probe omits MFG Unlocker: {identity}"
        );
        identities.push(identity);
    }
    assert_eq!(
        identities[0], identities[1],
        "coordinator must use gameplay's adapter/driver cache and translator"
    );
    assert_eq!(
        identities[0], identities[2],
        "worker must use gameplay's adapter/driver cache and translator"
    );
    assert_ne!(
        identities[0].lines().skip(1).collect::<Vec<_>>(),
        identities[3].lines().skip(1).collect::<Vec<_>>(),
        "negative control must reproduce the cache mismatch when graphics hooks are omitted"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "subprocess entry point for mfg_preload_matches_gameplay_cache_identity"]
fn graphics_identity_probe() {
    darner_core::logging::init();
    crate::agility::choose();
    let role =
        std::env::var("GRAPHICS_PROBE_ROLE").expect("run through the parent regression test");
    let result = std::env::var_os("GRAPHICS_PROBE_RESULT").unwrap();
    match role.as_str() {
        "gameplay" => {
            super::load_graphics(crate::host_name::apply());
            super::load_all(crate::host_name::apply());
        }
        "coordinator" | "worker" => crate::preload::prepare_graphics(None),
        "without_hooks" => {}
        _ => panic!("unknown probe role"),
    }
    let cfg = darner_core::Config::load().unwrap();
    let dir = cfg.cache_subdir("pipelines").unwrap();
    if role != "gameplay" {
        pipelines::begin(dir.clone());
    }
    darner_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders").unwrap(), dir);
    let base = pipelines::made_for_base();
    assert!(
        !base.is_empty(),
        "native adapter/driver identity must be complete"
    );
    let scope = Path::new(&base).file_name().unwrap().to_string_lossy();
    let fingerprint = pipelines::fingerprint();
    let (card, _) = darner_gpu::smallcard::card_and_driver().expect("selected native GPU");
    std::fs::write(
        result,
        format!(
            "external={}\ncache={scope}\nfingerprint={fingerprint}\ncard={card}\n",
            super::mfg_loaded()
        ),
    )
    .unwrap();
}
