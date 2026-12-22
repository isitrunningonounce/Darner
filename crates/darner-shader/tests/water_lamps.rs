//! The replacements of the water's light and transmittance: `6871d6e4b3ac9a10` over the full
//! grid, `6f225b641c5b0708` in the tiles that local lamps reach. Both are one body
//! (`water_transmission.hlsli`); what sets the tiled one apart is read from its text.

const BODY: &str = include_str!("../../../shaders/replace/water_transmission.hlsli");
const GRID: &str = include_str!("../../../shaders/replace/6871d6e4b3ac9a10.compute.hlsl");
const TILES: &str = include_str!("../../../shaders/replace/6f225b641c5b0708.compute.hlsl");

/// The lines of `source` without comments and indentation, empty ones left out.
fn code(source: &str) -> Vec<&str> {
    source
        .lines()
        .map(|l| l.split("//").next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .collect()
}

/// The body's lines as one of the two programs has them.
fn body(tiled: bool) -> Vec<&'static str> {
    let mut kept = Vec::new();
    let mut part = None;
    for line in code(BODY) {
        match line {
            "#ifdef WATER_LAMP_TILES" => {
                assert_eq!(part, None, "a condition inside a condition");
                part = Some(true);
            }
            "#else" => part = part.map(|p| !p),
            "#endif" => part = None,
            _ => {
                if part.is_none_or(|p| p == tiled) {
                    kept.push(line);
                }
            }
        }
    }
    assert_eq!(part, None, "a condition that does not close");
    kept
}

fn count(lines: &[&str], line: &str) -> usize {
    lines.iter().filter(|l| **l == line).count()
}

/// The build looks for the heap layout's include in each program's own file: one without it
/// gets no variant for the wide heap, and the whole run falls back to the narrow one.
#[test]
fn both_programs_name_the_heap_layout_and_share_the_body() {
    let includes = [
        "#include \"view_heap_layout.hlsli\"",
        "#include \"water_transmission.hlsli\"",
    ];
    assert_eq!(code(GRID), includes);
    assert_eq!(
        code(TILES),
        ["#define WATER_LAMP_TILES", includes[0], includes[1]]
    );
    for slot in ["999999", "606782", "606783"] {
        assert!(
            !code(BODY).iter().any(|l| l.contains(slot)),
            "a slot of one heap size: {slot}"
        );
    }
}

#[test]
fn the_tiles_come_from_the_list() {
    let tiled = body(true);
    for line in [
        "cbuffer UserData : register(b0, space0) { uint4 ud[3]; };",
        "uint tbl_b(uint b) { return entry(ud[1].y, b < 0x40u ? b : b + 0x20u); }",
        "Buffer<float4> tiles = ResourceDescriptorHeap[min(entry(ud[1].y, 0x40u), NULL_SLOT)];",
        "uint slot = cbv_u(frame, 0xbcu) - 1u - (gid.x + ud[2].x);",
        "K = setup(lx, ly, uint3((origin & 0xffffu) >> 3u, origin >> 19u, 0u));",
        "bool selected = live && K.front == (ud[1].z == 0u);",
        "run_copy(selected && !K.dry, lx, ly);",
    ] {
        assert_eq!(count(&tiled, line), 1, "{line}");
        assert_eq!(count(&body(false), line), 0, "in the full grid: {line}");
    }
    assert_eq!(
        tiled.iter().filter(|l| l.starts_with("run_copy(")).count(),
        1
    );
}

#[test]
fn the_full_grid_keeps_its_two_copies_and_its_views() {
    let grid = body(false);
    for line in [
        "cbuffer UserData : register(b0, space0) { uint4 ud[2]; };",
        "uint tbl_b(uint b) { return entry(ud[1].y, b); }",
        "run_copy(copy1, lx, ly);",
        "run_copy(copy2, lx, ly);",
    ] {
        assert_eq!(count(&grid, line), 1, "{line}");
        assert_eq!(count(&body(true), line), 0, "in the tiles: {line}");
    }
}

/// The title's vote takes every lane of the copy; the full grid's takes the marching ones.
#[test]
fn each_program_has_its_own_vote() {
    let key = |lines: &[&str]| -> Vec<String> {
        let at = lines
            .iter()
            .position(|l| l.starts_with("InterlockedMin(g_lds[1]"))
            .expect("the vote");
        lines[at - 1..=at + 1]
            .iter()
            .map(|l| (*l).to_string())
            .collect()
    };
    assert_eq!(
        key(&body(true)),
        [
            "if (inc) {",
            "InterlockedMin(g_lds[1], (f16_bits(K.z21) << 16u) | key);",
            "InterlockedMax(g_lds[0], (f16_bits(K.dist) << 16u) | key);",
        ]
    );
    let grid = body(false);
    assert_eq!(count(&grid, "if (inc) {"), 1, "the outputs alone");
    assert_eq!(
        count(
            &grid,
            "InterlockedMin(g_lds[1], (f16_bits(kz21) << 16u) | key);"
        ),
        1
    );
}

#[test]
fn both_programs_keep_the_safeguards() {
    for lines in [body(false), body(true)] {
        for line in [
            "#define P precise",
            "bool ok = act && all(isfinite(s)) && all(isfinite(t));",
            "int z = max(lo, 0);",
            "top = min(top, 67);",
            "if (z > top || !(count > 0.0f)) return;",
        ] {
            assert_eq!(count(&lines, line), 1, "{line}");
        }
    }
}

#[test]
fn they_are_named_by_labels_of_our_own() {
    for source in [BODY, GRID, TILES] {
        for prefix in ["CS_", "PS_", "VS_", "MS_"] {
            assert!(!source.contains(prefix), "a title program name: {prefix}");
        }
    }
}
