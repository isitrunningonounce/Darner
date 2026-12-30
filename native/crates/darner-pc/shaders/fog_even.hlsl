// Evens out the pattern of the engine's fog and smoke (src/render/smooth/fog.rs). After PengVIn's external/fog.comp (GPL-3.0-or-later).
//
//   dxc -T cs_6_0 -E main -Fo fog_even.dxil fog_even.hlsl
//
// The engine traces one point in four of its fog in a frame and takes the others from the frames before. Where the light in it moves, new and old
// differ in a pattern that comes again every four points. Five points in a row with these shares have it no more. Run twice: along a row, then
// down a column, and the same two again for the blocks that remain in beams.
//
// A point far before or behind counts for nothing, so the edges of what stands in the fog stay: each neighbour is weighted by how close its
// depth is to this point's, `strict` of the depth (0.02 is a fiftieth), and falls to nothing at that difference. A weight of all or nothing
// cut the beams' own smoothing at every change of depth; the smooth fall-off keeps them evened out and still keeps a beam behind a person off them.
cbuffer Constants : register(b0) {
    int2 along;
    float strict;
    // Not nought: a point is no brighter or darker than all those around it (AROUND), for dots that one card makes.
    int held;
};
Texture2D<uint> light : register(t0);
Texture2D<float4> clear : register(t1);
Texture2D<float> depths : register(t2);
RWTexture2D<uint> light_out : register(u0);
RWTexture2D<float4> clear_out : register(u1);

// Where the others are that a point is held to. The dots come again every 16 points across and 8 down. In players' pictures one is up to 7.5 wide and
// about 4 high, for the frames before are taken along. Half the way to the next, 8 across or 4 down, is past the widest dot that can be told from what is
// between the dots. Those between the four ways are there for slanting beams.
static const int2 AROUND[8] = { int2(8, 0), int2(8, 2), int2(8, -2), int2(8, 4), int2(4, 4), int2(0, 4), int2(-4, 4), int2(-8, 4) };

static const float SHARES[5] = { 0.125, 0.25, 0.25, 0.25, 0.125 };
// At least this far apart (metres) a point counts as another surface, whatever `strict` says.
static const float LEAST = 0.05;
// So far away it is the sky, wherever it is.
static const float SKY = 1e4;

// R9G9B9E5, as the engine has it.
float3 unpacked(uint p) {
    return float3((uint3(p, p >> 9, p >> 18)) & 511u) * asfloat(((p >> 27) + 103u) << 23);
}

uint packed(float3 c) {
    c = clamp(c, 0.0, 65408.0);
    float peak = max(asfloat(0x37800000u), max(c.r, max(c.g, c.b)));
    uint bias = (asuint(peak) + 0x07804000u) & 0x7f800000u;
    precise float3 mantissa = c + asfloat(bias);
    uint3 m = asuint(mantissa) & 511u;
    return m.r | (m.g << 9) | (m.b << 18) | ((bias << 4) + 0x10000000u);
}

// What is at a point, held to those around it if that is asked for.
//
// With the way there is more light in the fog and less is seen through it. So one as far away or farther says how bright a point may be at most, and one as
// far or nearer how dark. The others say nothing: around a leaf before the bright sky there is only sky, and held to that it was a white spot.
void at(int2 p, int2 last, out float3 lit, out float3 through) {
    lit = unpacked(light[p]);
    through = clear[p].rgb;
    if (held == 0) return;
    float depth = depths[p], reach = max(depth * strict, LEAST);
    float3 least = 65504.0, most = 0.0, thinnest = 1.0, clearest = 0.0;
    bool nearer = false, farther = false;
    for (int i = 0; i < 8; ++i) {
        for (int side = -1; side <= 1; side += 2) {
            int2 q = p + AROUND[i] * side;
            // (Not the nearest at the edge instead: that may be the dot itself.)
            if (any(q < 0) || any(q > last)) continue;
            float3 l = unpacked(light[q]), c = clear[q].rgb;
            float there = depths[q];
            bool sky = min(there, depth) > SKY;
            if (sky || there >= depth - reach) {
                most = max(most, l);
                thinnest = min(thinnest, c);
                farther = true;
            }
            if (sky || there <= depth + reach) {
                least = min(least, l);
                clearest = max(clearest, c);
                nearer = true;
            }
        }
    }
    if (farther) {
        lit = min(lit, most);
        through = max(through, thinnest);
    }
    if (nearer) {
        lit = max(lit, least);
        through = min(through, clearest);
    }
}

[numthreads(8, 8, 1)]
void main(uint2 id : SV_DispatchThreadID) {
    uint2 size;
    light.GetDimensions(size.x, size.y);
    if (any(id >= size)) return;
    int2 q = int2(id), last = int2(size) - 1;
    float depth = depths[q], reach = max(depth * strict, LEAST);
    float4 own = clear[q];
    float3 lit = 0.0, through = 0.0;
    float total = 0.0;
    [unroll] for (int i = -2; i <= 2; ++i) {
        int2 p = clamp(q + along * i, int2(0, 0), last);
        float there = depths[p];
        float weight = 1.0;
        if (i != 0 && !(min(there, depth) > SKY))
        {
            // (One that is no number is near nothing.)
            float apart = abs(there - depth);
            if (!(apart < reach)) continue;
            float x = apart / reach;
            weight = 1.0 - x * x;
        }
        float share = SHARES[i + 2] * weight;
        float3 l, c;
        at(p, last, l, c);
        lit += share * l;
        through += share * c;
        total += share;
    }
    light_out[q] = packed(lit / total);
    // (The last number says how sure the engine is of a point, and is its own.)
    clear_out[q] = float4(through / total, own.a);
}
