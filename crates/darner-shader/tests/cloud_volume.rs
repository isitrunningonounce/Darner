//! The replacement of the clouds' density volume, `0908c3a85098c08c`: what makes it the
//! translation's picture and what makes it cheaper, read from its text.

const SOURCE: &str = include_str!("../../../shaders/replace/0908c3a85098c08c.compute.hlsl");

/// The lines of the source without comments and indentation, empty ones left out.
fn code() -> Vec<&'static str> {
    SOURCE
        .lines()
        .map(|l| l.split("//").next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .collect()
}

/// The lines that add a neighbour to channel `c`.
fn neighbours(c: &str) -> Vec<&'static str> {
    let start = format!("{c} += ");
    code().into_iter().filter(|l| l.starts_with(&start)).collect()
}

#[test]
fn each_channel_samples_its_own_map_and_radius() {
    for (channel, sampled, radius, map, lookup) in [
        ("c0", "map_a.", "r0", ".xy)", "larger("),
        ("c1", "map_a.", "r1", ".z)", ".z;"),
        ("c2", "map_a.", "r2", ".w)", ".w;"),
        ("c3", "map_b.", "r3", ".x)", ".w;"),
    ] {
        let lines = neighbours(channel);
        assert_eq!(lines.len(), 1, "{channel}: {lines:?}");
        let line = lines[0];
        let around = format!("around(i, {radius}, texel.xy, uv)");
        for part in [sampled, around.as_str(), map, lookup] {
            assert!(line.contains(part), "{channel} without {part}: {line}");
        }
        assert_eq!(line.matches("SampleLevel").count(), 1, "{line}");
    }
}

/// Read from the translation's listing: where each figure and view is, and which half of the
/// volume has which channel.
#[test]
fn it_reads_the_places_the_translation_reads() {
    let code = code();
    for line in [
        "open_cbv(list_word(ud[1].x, 3232u), cb, at);",
        "Texture2D<float4> map_a = ResourceDescriptorHeap[min(list_word(ud[1].x, 2176u), NULL_SLOT)];",
        "Texture2D<float4> map_b = ResourceDescriptorHeap[min(list_word(ud[1].x, 1888u), NULL_SLOT)];",
        "Texture2D<float4> lut = ResourceDescriptorHeap[min(list_word(ud[1].x, 1984u), NULL_SLOT)];",
        "RWTexture3D<float4> volume = ResourceDescriptorHeap[min(list_word(ud[1].y, 0u), NULL_SLOT)];",
        "precise float3 texel = 1.0f / float3(cb.Load3(at + 2276u));",
        "float2 lean = asfloat(cb.Load2(at + 2840u));",
        "float r0 = asfloat(cb.Load(at + 3012u));",
        "float r1 = asfloat(cb.Load(at + 3124u));",
        "float r2 = asfloat(cb.Load(at + 3236u));",
        "float r3 = asfloat(cb.Load(at + 3348u));",
        "if (!(r0 <= 0.0f))",
        "if (!(r1 <= 0.0f))",
        "if (!(r2 <= 0.0f))",
        "if (!(r3 <= 0.0f))",
        "if (h < 0.5f)",
        "[numthreads(4, 4, 4)]",
    ] {
        assert_eq!(code.iter().filter(|l| **l == line).count(), 1, "{line}");
    }
}

#[test]
fn the_coordinates_are_precise() {
    let code = code();
    for start in [
        "precise float3 texel = 1.0f / ",
        "precise float3 uvw = ",
        "precise float2 uv = mad(",
        "precise float2 p = mad(AROUND[i] * radius, texel, uv);",
    ] {
        assert_eq!(code.iter().filter(|l| l.starts_with(start)).count(), 1, "{start}");
    }
}

#[test]
fn it_depends_on_no_wave_size_and_writes_once() {
    let code = code().join("\n");
    assert!(!code.contains("Wave"), "a wave operation or WaveSize");
    assert_eq!(code.matches("volume[id] = ").count(), 1);
}

#[test]
fn it_is_named_by_a_label_of_our_own() {
    for prefix in ["CS_", "PS_", "VS_", "MS_"] {
        assert!(!SOURCE.contains(prefix), "a title program name: {prefix}");
    }
}
