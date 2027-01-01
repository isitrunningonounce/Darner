//! The test that cuts leaves out of their cards in the sun's shadows (`shaders/replace/sun_uv_alpha.hlsli`), on the card: made-up records, triangles
//! and a leaf whose left half is there.
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::pipelines::tests::compiled;
use super::super::testgpu::{Gpu, committed};
use super::tiles::{launch, texture};

/// Where the views lie in the heap.
const INDICES: u32 = 2;
const FLOATS: u32 = 3;
const PACKED: u32 = 4;
const LEAF: u32 = 5;
/// The leaf's sides.
const SIDE: u32 = 64;

struct Record {
    flags: u32,
    turned: bool,
    vertices: u32,
    /// What the third and fourth word behind +12 say: not nothing where a view is of another kind.
    other: u32,
    moved: f32,
    cutoff: f32,
}

const CARD: Record = Record { flags: 3, turned: false, vertices: FLOATS, other: 0, moved: 0.0, cutoff: 0.5 };

/// Part of a steel bridge, as one was recorded.
const BEAM: Record = Record { flags: 0x1880_0100, cutoff: 0.1, ..CARD };

impl Record {
    fn words(&self) -> [u32; 29] {
        let mut w = [0; 29];
        (w[0], w[1]) = (self.flags, u32::from(self.turned) << 6);
        (w[3], w[4], w[5]) = (INDICES, self.vertices, self.other);
        w[13] = LEAF;
        (w[17], w[18], w[19]) = (1f32.to_bits(), 1f32.to_bits(), self.moved.to_bits());
        w[21] = self.cutoff.to_bits();
        w
    }
}

#[test]
fn leaves_are_cut_out_of_their_cards() {
    // What is hit: a record, a triangle of its two, and how far towards its second and third corner. Whether the sun is held back there.
    let (there, gap) = (true, false);
    let cases: [(Record, u32, [f32; 2], bool, &str); 25] = [
        (CARD, 1, [0.0, 0.0], there, "the first corner"),
        (CARD, 1, [1.0, 0.0], gap, "the second"),
        (CARD, 1, [0.0, 1.0], gap, "the third"),
        (CARD, 1, [0.25, 0.0], there, "between the first and the second"),
        (CARD, 0, [0.0, 0.0], there, "beyond the texture's end it begins again"),
        (CARD, 0, [1.0, 0.0], gap, "and before its beginning"),
        (Record { turned: true, ..CARD }, 1, [0.0, 0.0], gap, "turned, the third corner is the first"),
        (Record { turned: true, ..CARD }, 1, [0.0, 1.0], there, "and the first the third"),
        (Record { moved: 0.5, ..CARD }, 1, [0.0, 0.0], gap, "moved by half a leaf"),
        (Record { moved: 0.5, ..CARD }, 1, [1.0, 0.0], there, "and past the end"),
        (Record { vertices: PACKED, ..CARD }, 1, [0.0, 0.0], there, "packed corners"),
        (Record { vertices: PACKED, ..CARD }, 1, [1.0, 0.0], gap, "the second of them"),
        // What stays solid: all of these are at a gap.
        (Record { cutoff: 0.0, ..CARD }, 1, [1.0, 0.0], there, "no cutout at all"),
        (Record { flags: 3 | 1 << 14, ..CARD }, 1, [1.0, 0.0], there, "a kind the local lights leave out"),
        (Record { other: 1, ..CARD }, 1, [1.0, 0.0], there, "corners in a view of another kind"),
        (Record { moved: f32::NAN, ..CARD }, 1, [1.0, 0.0], there, "no number"),
        (CARD, 2, [1.0, 0.0], there, "a triangle there is none of"),
        // The type the walk lets through: solid where its texture is, and gone where this cannot read it.
        (BEAM, 1, [0.0, 0.0], there, "a beam"),
        (BEAM, 1, [1.0, 0.0], gap, "a hole in one"),
        (Record { cutoff: 0.0, ..BEAM }, 1, [0.0, 0.0], gap, "a beam with no cutout"),
        (Record { flags: 1 << 14, ..BEAM }, 1, [0.0, 0.0], gap, "one of a kind the local lights leave out"),
        (Record { other: 1, ..BEAM }, 1, [0.0, 0.0], gap, "one with corners in a view of another kind"),
        (Record { flags: 1, ..BEAM }, 1, [0.0, 0.0], gap, "another type"),
        (Record { flags: 2, ..CARD }, 1, [0.0, 0.0], gap, "a car's window"),
        (Record { flags: 4, ..CARD }, 1, [0.0, 0.0], gap, "glass"),
    ];
    let shared = include_str!("../../../../../../shaders/replace/view_heap_layout.hlsli");
    let test = include_str!("../../../../../../shaders/replace/sun_uv_alpha.hlsli").replace("#include \"view_heap_layout.hlsli\"", shared);
    let hits: String = cases.iter().map(|(_, triangle, [i, j], ..)| format!("float3({triangle}, {i:?}, {j:?}), ")).collect();
    let source = format!(
        "ByteAddressBuffer view_shifts : register(t0, space2); ByteAddressBuffer records : register(t1, space2);
        RWByteAddressBuffer said : register(u0, space2); SamplerState clamps : register(s0, space2);
        {test}
        static const float3 HITS[] = {{ {hits} }};
        [numthreads(1, 1, 1)] void main(uint3 at : SV_DispatchThreadID) {{
            float3 hit = HITS[at.x];
            said.Store(at.x * 4u, sun_uv_alpha_casts(records, 0u, at.x * 116u, uint(hit.x), hit.yz, 0.0f, clamps, (records.Load(at.x * 116u) & 7u) == 3u) ? 1u : 2u);
        }}"
    );
    let (Some(gpu), Some(code)) = (Gpu::get(), compiled("cs_6_6", &source)) else { return };
    let buffer = |words: &[u32]| {
        let b = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, words.len() as u64 * 4, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        gpu.write_buffer(&b, 0, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        b
    };
    let records: Vec<u32> = cases.iter().flat_map(|c| c.0.words()).collect();
    // Two blocks: triangle 0 is of corners 3, 4 and 5 out of the second, triangle 1 of 0, 1 and 2 out of the first.
    let indices = [2, 2, 0, 0, 1, 0, 0, 0, 4, 0, 0, 1 << 21 | 1 << 7 | 2 << 14, 1 << 7 | 2 << 14, 7, 1 | 2 << 16, 3 | 4 << 16, 5];
    let corners = [0.25f32, 0.75, 0.75, 1.25, -0.25, 1.25];
    let mut floats = vec![0, 0, 0, 2 | 8 << 3 | 16 << 7];
    floats.extend(corners.iter().flat_map(|u| [u.to_bits(), 0.5f32.to_bits()]));
    // (Half as large, times two.)
    let mut packed = vec![0; 32];
    (packed[3], packed[31]) = (1 | 4 << 3 | 128 << 7, 2f32.to_bits());
    packed.extend(corners.iter().map(|u| u32::from((u / 2.0 * 32767.0) as i16 as u16) | 8192 << 16));
    let leaf = texture(&gpu.device, DXGI_FORMAT_R8G8B8A8_UNORM, [SIDE; 2], D3D12_RESOURCE_FLAG_NONE);
    let texels: Vec<u32> = (0..SIDE * SIDE).map(|n| if n % SIDE < SIDE / 2 { 0xff00_0000 } else { 0 }).collect();
    gpu.copy_rows(&leaf, &buffer(&texels), DXGI_FORMAT_R8G8B8A8_UNORM, [SIDE; 2], SIDE * 4, true);
    let [root, shifts, records, indices, floats, packed, said] =
        [vec![0; 16384], vec![0; 8], records, indices.to_vec(), floats, packed, vec![0; cases.len()]].map(|w| buffer(&w));
    launch(&gpu, &code, [0; 8], &root, [&[&shifts, &records, &indices, &floats, &packed, &leaf], &[&said]], |l| {
        // SAFETY: a list that is being recorded.
        unsafe { l.Dispatch(cases.len() as u32, 1, 1) };
    });
    let said = gpu.read_buffer(&said, 0, cases.len() as u64 * 4);
    for ((.., want, what), said) in cases.iter().zip(said.as_chunks::<4>().0) {
        assert_eq!(u32::from_le_bytes(*said), if *want { 1 } else { 2 }, "{what}");
    }
}
