// The cutout of leaves in the sun's ray traced shadows (RTShadowTrace32*, 20 programs).
//
// A leaf is a card with its shape in a texture. For a hit on one whose record has bit 5 of +4 clear, the body of the
// sun's walk goes by the record's type alone and takes type 3 as solid: a tree throws the shadow of its cards. The walk
// of the local lights reads the same records and does test the texture (trace_shadow_rays.hlsli, shadow_rays_body_at,
// alpha test 1). This is that test for the sun. A record of another kind than that test reads stays the solid hit it was;
// so does what the local lights' second test (by a palette) would drop, as the sun's programs have no palette bound.
//
// Type 0 is the other way round: the sun's walk lets every ray through it. Most of it is opaque and never comes here, but
// some steel is not (the beams of bridges, with a cutoff of 0.1), and threw no shadow while the bolted plates between
// them did (issue 1368). The local lights test it like any other. So does this now: it holds the sun back where its
// texture is there. One this test cannot read stays without a shadow, as it was.
//
// It binds nothing the programs did not bind before. (What it answers is tried on the card in the native renderer's
// render/renewed/leaves.rs.)
#include "view_heap_layout.hlsli"

uint sun_vertex_index(ByteAddressBuffer indices, uint offset)
{
    uint pair = indices.Load(offset & ~3u);
    return (offset & 2u) ? pair >> 16u : pair & 0xffffu;
}

// Packed triangles (the title's index stream of its ray tracing geometry). Check counts against the
// remaining bytes before multiplying, including the whole last index dword.
bool sun_triangle_indices(ByteAddressBuffer indices, uint shift, uint bytes, uint primitive, out uint3 ids)
{
    ids = 0u;
    uint2 header = indices.Load2(shift);
    uint blocks = header.x & 0x1ffffu;
    uint triangles = 12u + blocks * 16u;
    if (triangles > bytes || header.y > ((bytes - triangles) >> 2u) || primitive >= header.y)
        return false;

    uint tri = indices.Load(shift + triangles + primitive * 4u);
    uint block_id = tri >> 21u;
    if (block_id >= blocks)
        return false;

    uint2 block = indices.Load2(shift + 12u + block_id * 16u);
    uint3 corners = uint3(tri, tri >> 7u, tri >> 14u) & 127u;
    uint last = max(corners.x, max(corners.y, corners.z));
    uint first = ((block.x << 2u) & 0x10000u) | (block.y & 0xffffu);
    uint stream = triangles + header.y * 4u;
    if (((first + last) & ~1u) * 2u + 4u > bytes - stream)
        return false;

    uint3 offsets = shift + stream + (first + corners) * 2u;
    ids = uint3(sun_vertex_index(indices, offsets.x),
                sun_vertex_index(indices, offsets.y),
                sun_vertex_index(indices, offsets.z));
    return true;
}

float2 sun_vertex_uv(ByteAddressBuffer vertices, uint at, bool is_float, float scale)
{
    if (is_float)
        return asfloat(vertices.Load2(at));

    uint packed = vertices.Load(at);
    int2 components = int2(packed << 16u, packed) >> 16;
    precise float2 uv = scale * max(float2(components) / 32767.0f, -1.0f);
    return uv;
}

// Local test 1 (_12253.._12286) uses 7 + log2(2 * radius) and caps
// the mip so the smaller dimension stays at least 64 texels. The sun's
// equivalent of the light's size is its angular radius by the ray's length. (A ray that goes on behind a hit
// counts from there, which reads a finer level than the whole way would, never a coarser one.)
float sun_alpha_mip(uint smaller, float radius)
{
    if (radius <= 1.0f / 256.0f)
        return 0.0f;
    return log2(max(1.0f, min(256.0f * radius, float(smaller) / 64.0f)));
}

// Whether a candidate throws a shadow. `solid`: what the walk's own body says by its type.
bool sun_uv_alpha_casts(ByteAddressBuffer records, uint shift, uint record,
                        uint primitive, float2 bary, float radius, SamplerState samp, bool solid)
{
    uint record_bytes;
    records.GetDimensions(record_bytes);
    if ((shift & ~12u) != 0u || record_bytes < shift + 88u || record > record_bytes - shift - 88u)
        return solid;
    record += shift;
    float cutoff = asfloat(records.Load(record + 84u));
    if (!(cutoff > 0.0f))
        return solid;

    // The local-light decoder never sees these flags. Do not drop a sun caster.
    uint flags = records.Load(record);
    if (flags & 0x3c000u)
        return solid;
    if (!solid && (flags & 7u) != 0u)
        return false;

    // The sun's committed-hit path (7ec122fc9eedf367, _15303) can use
    // a typed Buffer<float4> at +12 instead of a packed raw stream.
    uint4 geometry = records.Load4(record + 12u);
    if (geometry.z != 0u && (geometry.w & 0x80000000u) == 0u)
        return solid;

    uint2 slots = geometry.xy & 0x07ffffffu;
    uint texture_slot = records.Load(record + 52u) & 0x07ffffffu;
    if (any(slots >= TITLE_LIMIT) || texture_slot >= TITLE_LIMIT)
        return solid;

    // A raw view has a byte bias of 0, 4, 8 or 12, a texture none.
    uint index_shift = view_shifts.Load(slots.x * 4u);
    uint bias = view_shifts.Load(slots.y * 4u);
    if (((index_shift | bias) & ~12u) != 0u || view_shifts.Load(texture_slot * 4u) != 0u)
        return solid;

    ByteAddressBuffer indices = ResourceDescriptorHeap[NonUniformResourceIndex(slots.x)];
    ByteAddressBuffer vertices = ResourceDescriptorHeap[NonUniformResourceIndex(slots.y)];
    uint index_bytes, vertex_bytes;
    indices.GetDimensions(index_bytes);
    vertices.GetDimensions(vertex_bytes);
    if (index_bytes < index_shift + 12u || vertex_bytes < bias + 16u)
        return solid;

    uint3 ids;
    if (!sun_triangle_indices(indices, index_shift, index_bytes - index_shift, primitive, ids))
        return solid;
    if (records.Load(record + 4u) & 64u)
        ids = ids.zyx;

    uint format = vertices.Load(bias + 12u);
    uint stride = (format >> 3u) & 60u;
    uint base = (format >> 7u) & 0x01fffffcu;
    bool is_float = (format & 15u) == 2u;
    uint width = is_float ? 8u : 4u;
    // 16-bit IDs, a 25-bit base and at most 60 bytes per vertex cannot wrap.
    uint3 offsets = bias + base + ids * stride;
    if (stride < width || any(offsets > vertex_bytes - width) || (!is_float && vertex_bytes < bias + 128u))
        return solid;

    float scale = is_float ? 1.0f : asfloat(vertices.Load(bias + 124u));
    float2 uv0 = sun_vertex_uv(vertices, offsets.x, is_float, scale);
    float2 uv1 = sun_vertex_uv(vertices, offsets.y, is_float, scale);
    float2 uv2 = sun_vertex_uv(vertices, offsets.z, is_float, scale);

    // shadow_rays_trace_at assigns i = bary.x and j = bary.y. Preserve the
    // local-light interpolation order and the record's UV scale and offset.
    precise float w = (1.0f - bary.x) - bary.y;
    precise float2 uv = bary.y * uv2 + (w * uv0 + bary.x * uv1);
    float4 transform = asfloat(records.Load4(record + 68u));
    precise float2 unwrapped = transform.xy * uv + transform.zw;
    // The sampler the sun's programs have does not repeat a texture. Many trees' cards lie outside 0 to 1:
    // clamped they read the empty border, and the whole tree loses its shadow.
    if (!all(isfinite(unwrapped)))
        return solid;
    float2 texcoord = frac(unwrapped);
    Texture2D<float4> material = ResourceDescriptorHeap[NonUniformResourceIndex(texture_slot)];
    uint tex_width, tex_height;
    material.GetDimensions(tex_width, tex_height);
    uint smaller = min(tex_width, tex_height);
    if (smaller == 0u)
        return solid;
    return material.SampleLevel(samp, texcoord, sun_alpha_mip(smaller, radius)).w >= cutoff;
}
