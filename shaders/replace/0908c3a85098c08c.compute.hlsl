// 0908c3a85098c08c, compute: the clouds' density volume. One thread per voxel of a 3D texture, four channels a
// voxel: each looks a cloud map's value up in a table by that value and the voxel's height, and, where its
// radius is above 0, takes the mean of that and of four diagonal neighbours.
//
// Interface (a part of the translation's):
// - b0, space0: UserData (8 dwords): ud[1].x = table 0, ud[1].y = table 1
// - t252, space1: the lists of host view slots the tables are read through
// - s0, s1, space0: immediate samplers (s0 the maps, s1 the lookup table)
// - ResourceDescriptorHeap: the constants (table 0 +0xca0), the two maps (+0x880, +0x760), the lookup table
//   (+0x7c0), the volume written (table 1 +0)
//
// Against the translation, which walks channel by channel and samples both maps and all four channels'
// lookups at each neighbour, then keeps one channel's:
// - a channel's neighbours sample only what that channel is made of;
// - the third channel is 0 in the upper half of the volume and the fourth in the lower half: their neighbours
//   (all 0) are not sampled there, nor is the second map in the lower half.
// Every sample kept has the translation's coordinates and every sum its order. The coordinates are `precise`:
// the translation divides and multiplies them without fast-math flags. No wave operation: any wave size.
// A radius is tested as there too: one that is no number takes the neighbours in.
//
// From Vodka (skuza, GPL-3.0-or-later), checked against the translation here. Changed: the neighbours'
// coordinates are rounded as the translation's, and the constants and views are opened as the other files here do.

#include "view_heap_layout.hlsli"

cbuffer UserData : register(b0, space0)
{
    uint4 ud[2];
};

SamplerState s0 : register(s0, space0);
SamplerState s1 : register(s1, space0);

ByteAddressBuffer t_tables : register(t252, space1);

// The neighbours, in the order they are added.
static const float2 AROUND[4] = {
    float2( 1.0f,  1.0f),
    float2(-1.0f,  1.0f),
    float2(-1.0f, -1.0f),
    float2( 1.0f, -1.0f),
};

uint list_word(uint t, uint b) { return t_tables.Load(((t + b) >> 5u) << 2u); }

void open_cbv(uint e, out ByteAddressBuffer view, out uint at)
{
    bool placed = (e >> 31u) != 0u;
    ByteAddressBuffer r = ResourceDescriptorHeap[min(placed ? HEAP_VIEW_SLOT : e, NULL_SLOT)];
    view = r;
    at = placed ? (e << 4u) : 0u;
}

// Neighbour i's place on the maps, `radius` texels of the volume away.
float2 around(int i, float radius, float2 texel, float2 uv)
{
    precise float2 p = mad(AROUND[i] * radius, texel, uv);
    return p;
}

// The first channel: the larger of two lookups, 0 where neither map value is above 0.
float larger(Texture2D<float4> lut, float2 v, float h)
{
    float r = 0.0f;
    [branch]
    if (v.x > 0.0f || v.y > 0.0f)
        r = max(lut.SampleLevel(s1, float2(v.x, h), 0.0f).x, lut.SampleLevel(s1, float2(v.y, h), 0.0f).y);
    return r;
}

// The other channels: one lookup, 0 where the map's value is not above 0.
float4 looked_up(Texture2D<float4> lut, float v, float h)
{
    float4 r = 0.0f;
    [branch]
    if (v > 0.0f)
        r = lut.SampleLevel(s1, float2(v, h), 0.0f);
    return r;
}

[numthreads(4, 4, 4)]
void main(uint3 id : SV_DispatchThreadID)
{
    ByteAddressBuffer cb;
    uint at;
    open_cbv(list_word(ud[1].x, 3232u), cb, at);
    Texture2D<float4> map_a = ResourceDescriptorHeap[min(list_word(ud[1].x, 2176u), NULL_SLOT)];
    Texture2D<float4> map_b = ResourceDescriptorHeap[min(list_word(ud[1].x, 1888u), NULL_SLOT)];
    Texture2D<float4> lut = ResourceDescriptorHeap[min(list_word(ud[1].x, 1984u), NULL_SLOT)];
    RWTexture3D<float4> volume = ResourceDescriptorHeap[min(list_word(ud[1].y, 0u), NULL_SLOT)];

    // The voxel's place in the volume, 0 to 1, and on the maps: moved with the height.
    precise float3 texel = 1.0f / float3(cb.Load3(at + 2276u));
    precise float3 uvw = (float3(id) + 0.5f) * texel;
    float2 lean = asfloat(cb.Load2(at + 2840u));
    float h = uvw.z;
    precise float2 uv = mad(lean, h, uvw.xy);

    float4 a = saturate(map_a.SampleLevel(s0, uv, 0.0f));
    float c0 = larger(lut, a.xy, h);
    float c1 = looked_up(lut, a.z, h).z;
    float c2 = 0.0f;
    float c3 = 0.0f;

    float r0 = asfloat(cb.Load(at + 3012u));
    [branch]
    if (!(r0 <= 0.0f))
    {
        [unroll]
        for (int i = 0; i < 4; ++i)
            c0 += larger(lut, saturate(map_a.SampleLevel(s0, around(i, r0, texel.xy, uv), 0.0f).xy), h);
        c0 *= 0.2f;
    }

    float r1 = asfloat(cb.Load(at + 3124u));
    [branch]
    if (!(r1 <= 0.0f))
    {
        [unroll]
        for (int i = 0; i < 4; ++i)
            c1 += looked_up(lut, saturate(map_a.SampleLevel(s0, around(i, r1, texel.xy, uv), 0.0f).z), h).z;
        c1 *= 0.2f;
    }

    [branch]
    if (h < 0.5f)
    {
        c2 = looked_up(lut, a.w, h).w;
        float r2 = asfloat(cb.Load(at + 3236u));
        [branch]
        if (!(r2 <= 0.0f))
        {
            [unroll]
            for (int i = 0; i < 4; ++i)
                c2 += looked_up(lut, saturate(map_a.SampleLevel(s0, around(i, r2, texel.xy, uv), 0.0f).w), h).w;
            c2 *= 0.2f;
        }
    }
    else
    {
        c3 = looked_up(lut, saturate(map_b.SampleLevel(s0, uv, 0.0f).x), h).w;
        float r3 = asfloat(cb.Load(at + 3348u));
        [branch]
        if (!(r3 <= 0.0f))
        {
            [unroll]
            for (int i = 0; i < 4; ++i)
                c3 += looked_up(lut, saturate(map_b.SampleLevel(s0, around(i, r3, texel.xy, uv), 0.0f).x), h).w;
            c3 *= 0.2f;
        }
    }

    volume[id] = float4(c0, c1, c2, c3);
}
