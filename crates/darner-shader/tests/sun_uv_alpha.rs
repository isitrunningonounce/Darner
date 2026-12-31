//! The sun's ray traced shadows cut leaves out of their cards. Each quality and each kind of tile is a program of its own with its own copy of the
//! walk's body, 256 in 20 programs, so one that was forgotten shows as solid trees at one setting only.
//! (What the test itself answers: `renewed/leaves.rs` in the native renderer, on the card.)
use std::fs;
use std::path::{Path, PathBuf};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace")
}

#[test]
fn sun_shadow_record_branches_test_the_candidate_uv_before_commit() {
    let (mut regular, mut distant, mut sites) = (0, 0, 0);
    for entry in fs::read_dir(dir()).unwrap() {
        let name = entry.unwrap().path();
        if !name.to_string_lossy().ends_with(".compute.hlsl") {
            continue;
        }
        let source = fs::read_to_string(&name).unwrap();
        let header = source.lines().next().unwrap();
        if header.contains("compute: CS_RTDistantShadowTrace") {
            // Far shadows have no such body.
            assert!(!source.contains("sun_uv_alpha"), "{header}");
            distant += 1;
        }
        if !header.contains("compute: RTShadowTrace32") {
            continue;
        }
        regular += 1;
        assert!(source.contains("#include \"sun_uv_alpha.hlsli\""), "{header}");
        let queries = source.matches(".CommitNonOpaqueTriangleHit();").count();
        let args = "rq.CandidatePrimitiveIndex(), rq.CandidateTriangleBarycentrics()";
        assert_eq!(source.matches(args).count(), queries, "{header}");
        let mut bodies = 0;
        let mut lines = source.lines().map(str::trim);
        while let Some(line) = lines.next() {
            if line.contains("3u == (7u & asuint(asfloat(heap_") {
                let decision = line.split_whitespace().next().unwrap();
                let next = lines.next().unwrap();
                assert!(next.starts_with(&format!("{decision} = sun_uv_alpha_casts(")), "{header} {line}");
                assert!(next.ends_with(&format!(", {decision} != 0u) ? 4294967295u : 0u;")), "{header} {next}");
                bodies += 1;
            }
        }
        assert_eq!(bodies, queries, "{header}");
        assert_eq!(source.matches("sun_uv_alpha_casts(").count(), queries, "{header}");
        sites += bodies;
    }
    assert_eq!((regular, sites, distant), (20, 256, 4));
}
