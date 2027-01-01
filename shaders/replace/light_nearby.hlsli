#ifndef DARNER_LIGHT_NEARBY_INCLUDED
#define DARNER_LIGHT_NEARBY_INCLUDED

// For the program that gathers the indirect light over the frames (34fb51b8a0312e82), whose views and samplers these name as it does.
//
// The title looks for a point's light in the four texels of the frame before that it came from. Where none of them fits it shows this frame's few
// rays as they are; and it keeps a light for a frame or two only where that of the nearest probe is unsteady (the four bits its gathering leaves
// for each point). Leaves have both all the time, for they move, are thin, and have probes on them that do the same. By day the sky lights
// them evenly and nobody sees it; at night, by a few lamps, they flicker.
//
// Darner's own, for the diffuse light alone. Leaves keep what the title finds in its four texels for `LEAVES_KEEP` frames; where it finds nothing,
// they take light of the frame before from a texel or two further on (`light_nearby`). All else, and leaves without any, take the mean of this
// frame's round the point (`light_round`).
//
// For all else that is so not in the first frame alone, but as long as the light is of `EARLY` frames or fewer: of two frames half is still this
// frame's few rays, and of three a third. A road a moving car uncovers has no more than that beside the car, and showed them as dark grain.
//
// Light from nearby is for leaves alone. The ground a wheel has just left finds some within those two texels only along the wheel's edge as it was,
// and has none further in: with it a thin ring stood where the wheel had been. (That the ring is gone so was seen in the game by pixzl, who found the
// cause as well and whose patch has the mean for all else.)

/// The kind of surface leaves are.
static const uint LEAVES = 3u;
static const int LEAVES_KEEP = 8;
/// So many frames light from nearby counts at most; the second for a point with reflections, whose own frames go by the same number.
static const int NEARBY_KEEPS = 8;
static const int NEARBY_KEEPS_MIRRORED = 4;
/// So many frames a light that is not on leaves is evened out with those round it, the last two of them less and less.
// (1, a test: the first frame alone, by nine points, as it was in v2026.12.27.01.)
#ifndef DARNER_LIGHT_EARLY
#define DARNER_LIGHT_EARLY 6
#endif
static const int EARLY = DARNER_LIGHT_EARLY;

/// Light as the title mixes it: what is brighter than one counts for less.
float3 light_pressed(float3 c) { return select(c > 1.0f, sqrt(c), c); }
float3 light_released(float3 c) { return select(c > 1.0f, c * c, c); }

/// The mean of the last frame's light (pressed) in the texels round the four whose upper left one is `corner`, by depth, kind and direction as the
/// title tests them; w: of how many frames it is, 0 if there is none.
float4 light_nearby(float2 from, float2 corner, float2 texel, float2 last, uint kind, float3 N, float z, float depthScale, float depthBias, float exposure)
{
    // The four themselves first: a leaf turns, so for leaves a direction that is far from the same will do.
    static const float2 PLACES[5] = { float2(0.0f, 0.0f), float2(-2.0f, -2.0f), float2(2.0f, 2.0f), float2(2.0f, -2.0f), float2(-2.0f, 2.0f) };
    const float least = select(kind == LEAVES, 0.0f, 0.75f);
    const float invZ = 1.0f / max(9.99999975e-06f, z);
    float4 sum = 0.0f;
    float weights = 0.0f;
    for (uint i = 0u; i < 5u; ++i)
    {
        const float2 at = corner + PLACES[i];
        const float2 uv = (at + 1.0f) * texel;
        // (Gather order: the lower left, the lower right, the upper right, the upper left.)
        const float4 x = at.x + float4(0.0f, 1.0f, 1.0f, 0.0f);
        const float4 y = at.y + float4(1.0f, 1.0f, 0.0f, 0.0f);
        const float4 depths = abs(prevDepthTex.GatherRed(s0, uv));
        const uint4 meta = asuint(prevMetaTex.GatherRed(s0, uv));
        const bool4 there = and(and(and(x >= 0.0f, x < last.x), and(y >= 0.0f, y < last.y)), and(depths != 0.0f, (meta >> 6u) == kind));
        const float4 off = depths - z;
        float4 w = select(there, 1.0f - saturate(min(abs(off), abs(off + depthBias)) * invZ * depthScale), 0.0f);
        if (!any(w > 0.0f))
        {
            continue;
        }
        const float4 ex = mad(prevNormTex.GatherRed(s0, uv), 2.0f, -1.0f);
        const float4 ey = mad(prevNormTex.GatherGreen(s0, uv), 2.0f, -1.0f);
        const float4 nz = 1.0f - abs(ex) - abs(ey);
        const float4 t = saturate(-nz);
        const float4 ox = ex + select(ex >= 0.0f, -t, t);
        const float4 oy = ey + select(ey >= 0.0f, -t, t);
        const float4 alike = (ox * N.x + oy * N.y + nz * N.z) * rsqrt(ox * ox + oy * oy + nz * nz);
        const float4 dx = x - from.x;
        const float4 dy = y - from.y;
        w = select(alike >= least, w / (1.0f + dx * dx + dy * dy), 0.0f);
        const float all = w.x + w.y + w.z + w.w;
        if (all > 0.0f)
        {
            // (What is no number counts as dark here, and does not spread.)
            const float4 r = max(prevDiffTex.GatherRed(s1, uv) * exposure, 0.0f);
            const float4 g = max(prevDiffTex.GatherGreen(s1, uv) * exposure, 0.0f);
            const float4 b = max(prevDiffTex.GatherBlue(s1, uv) * exposure, 0.0f);
            sum.x += dot(w, select(r > 1.0f, sqrt(r), r));
            sum.y += dot(w, select(g > 1.0f, sqrt(g), g));
            sum.z += dot(w, select(b > 1.0f, sqrt(b), b));
            sum.w += dot(w, (float4)(meta & 15u));
            weights += all;
        }
        if (i == 0u && weights > 0.25f)
        {
            break;
        }
    }
    return weights > 0.0f ? sum / weights : 0.0f;
}

/// This frame's light (pressed) of a point whose light is of `frames` frames, with that round it of what is of its kind; `own`: the point's.
/// Leaves take what is at their depth, nine points. All else takes what lies in its plane and faces as it does: twenty-five points in the first two
/// frames, then nine, for this frame's light counts for less and the points cost most where much of the picture is new at once. `pos`: the point from the camera, as `ray` times its depth `z`; `right` and `down`: what the ray is
/// more by, a point further on.
float3 light_round(int2 pix, int2 last, uint kind, float3 N, float3 pos, float z, float3 ray, float3 right, float3 down, float2 toDepth, float3 own, float exposure,
    int frames)
{
    const bool leaves = kind == LEAVES;
    const int side = leaves || frames > 2 || EARLY == 1 ? 3 : 5;
    const int apart = leaves || frames > 2 || EARLY == 1 ? 2 : 3;
    const float invZ = 1.0f / max(9.99999975e-06f, z);
    float4 sum = float4(own, 1.0f);
    // (Row and column apart, as the one index was split before: the same points in the same order, without a division an iteration.)
    for (int y = 0; y < side; ++y)
    {
        for (int x = 0; x < side; ++x)
        {
            const int2 off = apart * (int2(x, y) - side / 2);
            const int2 at = pix + off;
            if (all(off == 0) || any(at < 0) || any(at > last))
            {
                continue;
            }
            const float depth = depthTex.Load(int3(at, 0)).x;
            const uint flags = gbufMatTex.Load(int3(at, 0)).y;
            const uint low = flags & 7u;
            const uint its = (low & 3u) == 1u ? 1u : low == 2u ? 2u : (low == 3u || (flags & 64u) != 0u) ? 3u : 0u;
            if (depth == 0.0f || its != kind)
            {
                continue;
            }
            const float away = toDepth.x / ((toDepth.y + 1.0f) - depth);
            float w;
            if (leaves)
            {
                w = 1.0f - saturate(20.0f * invZ * abs(away - z));
            }
            else
            {
                // (Two hundredths of the depth out of the plane is too far, and so is a direction sixty degrees off.)
                const float3 there = away * (ray + (float)off.x * right + (float)off.y * down);
                const uint3 n8 = uint3(255.0f * gbufNormTex.Load(int3(at, 0)).xyz);
                const uint n24 = n8.x | (n8.y << 8u) | (n8.z << 16u);
                const float alike = dot(N, decode_oct(mad(0.000488400517f, float2(n24 & 4095u, (n24 >> 12u) & 4095u), -1.0f)));
                w = (1.0f - saturate(50.0f * invZ * abs(dot(N, there - pos)))) * saturate(4.0f * alike - 2.0f);
            }
            if (w > 0.0f)
            {
                sum += w * float4(light_pressed(max(curDiffTex.Load(int3(at, 0)).xyz * exposure, 0.0f)), 1.0f);
            }
        }
    }
    return lerp(own, sum.xyz / sum.w, leaves || EARLY == 1 ? 1.0f : saturate((float)(EARLY + 1 - frames) / 3.0f));
}

#endif
