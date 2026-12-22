//! The replacement shaders read a ray query's committed triangle only behind a committed hit:
//! DXR leaves the triangle and instance getters undefined on a miss, and RDNA 4 reads out of
//! bounds there (the translator's own queries: `emit/rayquery.rs`, `ray_committed`).

const ON_A_HIT: [&str; 7] = [
    ".CommittedTriangleFrontFace(",
    ".CommittedTriangleBarycentrics(",
    ".CommittedInstanceContributionToHitGroupIndex(",
    ".CommittedInstanceIndex(",
    ".CommittedInstanceID(",
    ".CommittedGeometryIndex(",
    ".CommittedPrimitiveIndex(",
];

#[test]
fn replacement_shaders_read_a_committed_triangle_only_on_a_hit() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../shaders/replace");
    let mut read = 0;
    for entry in std::fs::read_dir(dir).expect("the replacement shaders") {
        let path = entry.expect("an entry").path();
        if !path.extension().is_some_and(|e| e == "hlsl" || e == "hlsli") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a shader's text");
        // A getter in the same block as its status read is one no hit test guards.
        let mut unguarded = None;
        for (i, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            if code.contains(".CommittedStatus()") && !code.contains("if (") && !code.contains("if(") {
                unguarded = Some(i + 1);
            } else if code.contains('{') || code.contains('}') {
                unguarded = None;
            } else if ON_A_HIT.iter().any(|g| code.contains(g)) {
                read += 1;
                assert_eq!(unguarded, None, "{}:{}: {line}", path.display(), i + 1);
            }
        }
    }
    assert!(read > 100, "{read}");
}
