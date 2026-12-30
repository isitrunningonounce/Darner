// The steady and hold rules of the temporal GI resolve (34fb51b8a0312e82), in the builds that define DARNER_STEADY
// (the native renderer's `steady_light`).
//
// The rules under STEADY_* and HOLD_* are ported from Beer's `shaders/opt-in/34fb51b8a0312e82.compute.hlsl`
// (GPL-3.0-or-later; `NOTICE.md`), without its test variants for foliage, gloss, far leaves and still surfaces; the
// measurements behind those numbers are in that file. The rules under PAN_*, WIDE_*, NEW_RATIO, GRAIN_* and GLOSS_*
// are Darner's own additions, with numbers chosen by eye in the game and in simulations.
//
// The program includes this after `decode_oct`, `pack_rgb9e5`, `tonemap_fwd`, `LUMA_WEIGHTS` and the sampler `s1`.

// Frames of history kept wherever the reprojection holds.
#define STEADY_FRAMES 8

// History length up to which a pixel's gather is averaged with its neighbours' (below).
#ifndef STEADY_FILL
#define STEADY_FILL 3
#endif
// The floor where the surface itself moves (motionFactor 1: a car's own pixels, not the road under a
// moving view, whose motion is the view's), and the motion below which the search runs.
#ifndef STEADY_MOVING
#define STEADY_MOVING 2
#endif
#ifndef STEADY_STILL
#define STEADY_STILL 0.5f
#endif
// What the rules take for the surface's own motion (`steadyMotion`, where motionFactor is made). `motionFactor` is 1
// from a thousandth of the screen a frame, and a leaf's motion carries its sway, so a leaf in the wind was a moving
// surface like a car. A pixel with the leaf mark is judged by its sway in thousandths of the screen's height per
// frame, 1 at LEAF_SWAY.
#ifndef LEAF_SWAY
#define LEAF_SWAY 6.0f
#endif
#define STEADY_MOTION steadyMotion
// How far the floor's history may lie from this frame's light around the pixel before the title's own
// length is used there: STEADY_CLIP standard errors of the like pixels' mean (their spread over the
// root of their number: the mean of nine gathers is three times surer than one gather, and a range of
// whole spreads let a car's old shade through wherever the grain was strong), plus STEADY_CLIP_REL of
// that mean, in the blend's compressed space. And the like pixels the test needs: with fewer (thin cover such
// as foliage) the floor holds as before.
#ifndef STEADY_CLIP
#define STEADY_CLIP 2.5f
#endif
#ifndef STEADY_CLIP_REL
#define STEADY_CLIP_REL 0.1f
#endif
#ifndef STEADY_CLIP_MIN
#define STEADY_CLIP_MIN 5.0f
#endif

uint steady_class(uint m)
{
    uint id3 = m & 7u;
    return select((m & 3u) == 1u, 1u, select(id3 == 2u, 2u, select((id3 == 3u) | ((m & 64u) != 0u), 3u, 0u)));
}

// The blend's compressed space (one bright sample does not spread) and back.
float3 steady_comp(float3 c)
{
    return select(c > 1.0f, sqrt(c), c);
}

float3 steady_expand(float3 m)
{
    return select(m > 1.0f, m * m, m);
}

// The gather at `at` and eight neighbours two pixels apart (a 5 x 5 footprint), each taken only
// where it is the same class of surface at a like depth, in the compressed space: their mean, their
// spread (standard deviation) and how many were taken (the centre always is).
void steady_moments(Texture2D<float4> diffTex, Texture2D<float4> zTex, Texture2D<uint4> matTex,
                    int2 at, int2 last, float3 centre, float z, float2 zParams, uint cls, float scale,
                    out float3 mean, out float3 spread, out float n)
{
    static const int2 OFFS[8] = {
        int2(-2, -2), int2(0, -2), int2(2, -2), int2(-2, 0),
        int2(2, 0),   int2(-2, 2), int2(0, 2),  int2(2, 2)
    };
    float3 c0 = steady_comp(centre);
    float3 sum = c0;
    float3 sq = c0 * c0;
    n = 1.0f;
    float  invZ = 1.0f / max(9.99999975e-06f, z);
    [unroll]
    for (uint i = 0u; i < 8u; i++)
    {
        int3  p = int3(clamp(at + OFFS[i], int2(0, 0), last), 0);
        float d = zTex.Load(p).x;
        float nz = zParams.x / ((zParams.y + 1.0f) - d);
        bool  ok = (d != 0.0f) & (abs(nz - z) * invZ < 0.0500000007f) &
                   (steady_class(matTex.Load(p).y) == cls);
        float3 c = steady_comp(diffTex.Load(p).xyz * scale);
        sum += select(ok, c, 0.0f);
        sq += select(ok, c * c, 0.0f);
        n += select(ok, 1.0f, 0.0f);
    }
    mean = sum / n;
    spread = sqrt(max(sq / n - mean * mean, 0.0f));
}

// The gather at `at` averaged with its like neighbours (steady_moments). For pixels with next to no
// history, such as ground a vehicle has just uncovered: there the title's rule shows one sample.
float3 steady_fill(Texture2D<float4> diffTex, Texture2D<float4> zTex, Texture2D<uint4> matTex,
                   int2 at, int2 last, float3 centre, float z, float2 zParams, uint cls, float scale)
{
    float3 mean;
    float3 spread;
    float  n;
    steady_moments(diffTex, zTex, matTex, at, last, centre, z, zParams, cls, scale, mean, spread, n);
    return steady_expand(mean);
}

// With none of the reprojection's four taps on this pixel's surface, the last frame's pixels around
// them are looked through for it: six by six, each put to the taps' own three tests (class of
// surface, depth, normal), and of those that pass the one taken that is nearest and has the most
// frames of history. Thin cover whose normal at one pixel turns from frame to frame, foliage above
// all, fails the normal test at its own pixel every frame or two while a like leaf is a pixel or two
// away. Left to the title's rule such a pixel starts over from one sample of the gather each time,
// and that sample is dark at most pixels and very bright at a few: lit foliage pulses.
bool steady_search(Texture2D<float4> zTex, Texture2D<float4> nTex, Texture2D<float4> mTex,
                   int2 base, float2 at, int2 last, float z, float3 N, uint cls,
                   float depthScale, float depthBias,
                   out int2 found, out float foundRelDz, out float foundNdot, out uint foundMeta)
{
    found = base;
    foundRelDz = 0.0f;
    foundNdot = 0.0f;
    foundMeta = 0u;
    float best = 0.0f;
    float invZ = 1.0f / max(9.99999975e-06f, z);
    [loop]
    for (int oy = -2; oy <= 3; oy++)
    {
        [loop]
        for (int ox = -2; ox <= 3; ox++)
        {
            int2 p = base + int2(ox, oy);
            [branch]
            if (all(p >= 0) & all(p < last))
            {
                float  d = abs(zTex.Load(int3(p, 0)).x);
                uint   m = asuint(mTex.Load(int3(p, 0)).x);
                float  dz = d - z;
                float  rel = min(abs(dz), abs(dz + depthBias)) * invZ;
                float2 off = float2(p) - at;
                float  score = (1.0f - saturate(rel * depthScale)) * (1.0f + (float)(m & 15u)) / (1.0f + dot(off, off));
                [branch]
                if ((d != 0.0f) & ((m >> 6u) == cls) & (score > best))
                {
                    float ndot = dot(decode_oct(mad(nTex.Load(int3(p, 0)).xy, 2.0f, -1.0f)), N);
                    if (ndot >= 0.75f)
                    {
                        best = score;
                        found = p;
                        foundRelDz = rel;
                        foundNdot = ndot;
                        foundMeta = m;
                    }
                }
            }
        }
    }
    return best > 0.0f;
}

// HOLD_ROUND: a threshold in [0, 1) that differs from pixel to pixel and from frame to frame: by the new light's own
// digits and by the pixel's depth. Where the new light is exactly nothing in many frames its digits do not change, and
// one pixel would get one threshold every time; the depth changes with the jitter on every surface that does not face
// the camera squarely, and comes round again with it (after 32 frames with Ray Reconstruction, 18 without at DLSS
// Quality, 16 at DLAA), so such a pixel gets that many thresholds in turn.
float hold_dice(uint2 p, float3 seed, float z)
{
    uint3 s = asuint(seed);
    uint h = (p.x * 2654435761u) ^ (p.y * 2246822519u) ^ (s.x * 3266489917u) ^ (s.y * 668265263u) ^ (s.z * 374761393u);
    h ^= asuint(z) * 2869860233u;
    h ^= h >> 15u;
    h *= 739982445u;
    h ^= h >> 12u;
    h *= 695872825u;
    h ^= h >> 15u;
    return (float)(h >> 8u) * 5.96046448e-08f;
}

// HOLD_ROUND: pack_rgb9e5 that rounds up or down by the remainder against the threshold u instead of to the nearest
// step, so the mean over the frames is the unrounded value (a step is the 512th of the brightest colour's power of
// two; the largest value stays at 511 steps).
uint pack_rgb9e5_dice(float3 rgb, float u)
{
    float3 c = min(max(rgb, 0.0f), 65408.0f);
    float maxC = max(1.52587891e-05f, max(c.x, max(c.y, c.z)));
    uint e = (asuint(maxC) + 125845504u) & 2139095040u;
    float bias = asfloat(e);
    float step = bias * 1.1920929e-07f;
    c = clamp(mad(u - 0.5f, step, c), 0.0f, 511.25f * step);
    uint r = asuint(bias + c.x) & 511u;
    uint g = asuint(bias + c.y);
    uint b = asuint(bias + c.z);
    return ((e << 4u) + 268435456u) | (b << 18u) | (g << 9u) | r;
}

// HOLD_ROUND: a colour on the grid of the 11/11/10-bit picture (six, six and five digits under the leading one),
// rounded up or down by the remainder against the threshold u. The picture's own conversion cuts off downward; a
// value on its grid passes unchanged.
float3 hold_round_copy(float3 c, float u)
{
    float3 v = max(c, 0.0f);
    float3 ulp = asfloat(asuint(v) & 2139095040u) * float3(0.015625f, 0.015625f, 0.03125f);
    ulp = max(ulp, float3(9.53674316e-07f, 9.53674316e-07f, 1.90734863e-06f));
    return floor(v / ulp + u) * ulp;
}

// The hold: one rule for the matte, the glossy and the translucent light of a pixel the view rests on.
//
// Drawn at fewer points than shown, a leaf and what lies behind it take turns under a pixel with the jitter, and the
// probes' light changes by a third from frame to frame over patches of 32 pixels. With a few frames of memory whole
// patches go up and down: the light boils. So where the view moves less than HOLD_VIEW pixels a frame by the camera's
// matrices and the surface less than HOLD_OWN by its motion vector:
// - a history is only taken from the same class of surface at a like depth. With none of the pixel's own taps like it,
//   the best like pixel of each quarter of the six by six around them is taken (hold_search); one that faces elsewhere
//   counts HOLD_TIER;
// - a whole history is blended over HOLD_FRAMES frames: the matte light, the glossy light on a wide lobe (rough4 from
//   HOLD_ROUGH) and the translucent light;
// - a light that really changes: the mean new light of the like pixels around is held against the mean history of the
//   same pixels. A frame HOLD_RATIO brighter counts one up, a darker one one down; HOLD_UP up or HOLD_DOWN down give
//   the history up, HOLD_OPEN frames are left, and it grows whole again;
// - beside a small lamp the probes find it in few frames, and one patch passes that test again and again while its
//   neighbours do not. So where the near pixels differ by WIDE_RATIO, the like pixels up to 48 away are asked too, and
//   only a change they share counts. The history is then not given up but brought to the new brightness, by the ratio of
//   those pixels' means: a start from two frames would show one patch's chance light for seconds. Past WIDE_MOST (a lamp
//   goes on in the dark) the rule above holds. With fewer than WIDE_MIN like pixels (a small far ceiling) the history is
//   not given up, only blended over HOLD_COUNT frames while the difference lasts.
// The count lives in the four bits of the history's length: 1 to 6 frames, 7 whole, 8 to 10 whole with one to three
// frames up, 11 to 15 with one to five down. Every pixel is counted so, also where the view moves.
// Where held, the stores are rounded up or down by their remainder, so that a move of less than half a step a frame is
// not lost (and the 11/11/10-bit copy, which is cut off downward, does not darken).
#define HOLD_FRAMES 96
#define HOLD_VIEW 1.5f
#define HOLD_OWN 1.5f
#define HOLD_ROUGH 0.8f
#define HOLD_TIER 0.05f
#define HOLD_UP 4
#define HOLD_DOWN 6
#define HOLD_OPEN 2
#define HOLD_RATIO 2.0f

// Where the view moves over a surface that does not move itself, a whole history of the matte light is blended over
// PAN_FRAMES frames. The floor's few let the light boil as long as the camera turned. It is given up at once where the
// like pixels' new light and the history are more than PAN_RATIO apart, unless the like pixels further off say that
// nothing changed (WIDE_RATIO): then PAN_CHANCE frames stay. A history that is not whole yet grows by the same test, one
// frame at a time: beside a lamp the floor's guard sent it back to the title's few frames again and again, so that none
// grew whole until the view came to rest. Else the floor's rules hold. A pixel without a whole history shows little more
// than this frame's gather, so that is kept within NEW_RATIO of the light further off.
#define PAN_FRAMES 64
#define PAN_CHANCE 32
#define NEW_RATIO 1.3f
#define PAN_RATIO 1.6f
#define PAN_CONF 0.2f
// The faster the view moves, the less exactly the motion vectors and the matrices agree: a surface counts as at rest
// if they are apart by less than this part of the view's own step.
#define PAN_OWN 0.25f
// What moves takes its shade along. A shade that passes is less than the rules above take for a change, or the ground further
// off says that nothing changed, and either way a long memory kept it: a car drew a dark trail over the road for seconds.
// So ground with something near it that moves by itself keeps MOVER_KEEPS frames, and begins again from them once that
// has gone. MOVER_NEAR: how far apart in depth the two may be, as a part of it (else the shade falls elsewhere). Looked for
// in eight directions at four distances, in rows of a picture 1080 high, one place by each of a group's 32 points: what one
// of them finds counts for all. Leaves that sway do not count.
#define MOVER_KEEPS 2
#define MOVER_NEAR 0.3f
static const float MOVER_AWAY[4] = { 16.0f, 40.0f, 80.0f, 140.0f };

static const int HOLD_WHOLE = 7;
static const int HOLD_COUNT = 15;

// The stored value of a whole history with `run` failing frames (above 0 up, below 0 down), and back.
int hold_store(int run)
{
    int kept = clamp(run, 1 - HOLD_DOWN, HOLD_UP - 1);
    return HOLD_WHOLE + select(kept < 0, HOLD_UP - 1 - kept, kept);
}

int hold_run(int stored)
{
    int past = max(stored - HOLD_WHOLE, 0);
    return select(past >= HOLD_UP, HOLD_UP - 1 - past, past);
}

// The frames a stored value stands for.
float4 hold_frames(uint4 stored)
{
    return select(stored >= (uint)HOLD_WHOLE, (float)HOLD_COUNT, (float4)stored);
}

// As steady_search, but the best like pixel of each quarter of the six by six is kept (x: left, right; y: upper,
// lower), with its score as its weight.
bool hold_search(Texture2D<float4> zTex, Texture2D<float4> nTex, Texture2D<float4> mTex,
                 int2 base, float2 at, int2 last, float z, float3 N, uint cls,
                 float depthScale, float depthBias,
                 out int4 foundX, out int4 foundY, out float4 foundW, out float4 foundRelDz, out float4 foundNdot,
                 out uint4 foundMeta)
{
    // (a quarter with no like pixel keeps a place inside the picture and no weight)
    foundX = clamp(base.x, 0, last.x);
    foundY = clamp(base.y, 0, last.y);
    foundW = 0.0f;
    foundRelDz = 0.0f;
    foundNdot = 0.0f;
    foundMeta = 0u;
    float invZ = 1.0f / max(9.99999975e-06f, z);
    [loop]
    for (int oy = -2; oy <= 3; oy++)
    {
        [loop]
        for (int ox = -2; ox <= 3; ox++)
        {
            int2 p = base + int2(ox, oy);
            [branch]
            if (all(p >= 0) & all(p < last))
            {
                float  d = abs(zTex.Load(int3(p, 0)).x);
                uint   m = asuint(mTex.Load(int3(p, 0)).x);
                float  dz = d - z;
                float  rel = min(abs(dz), abs(dz + depthBias)) * invZ;
                float2 off = float2(p) - at;
                float  score = (1.0f - saturate(rel * depthScale)) * (1.0f + hold_frames(m & 15u).x) / (1.0f + dot(off, off));
                bool4  quarter = (int4(0, 1, 2, 3) == (select(ox >= 1, 1, 0) + select(oy >= 1, 2, 0)));
                float  best = dot(select(quarter, foundW, 0.0f), 1.0f);
                [branch]
                if ((d != 0.0f) & ((m >> 6u) == cls) & (score > best))
                {
                    float ndot = dot(decode_oct(mad(nTex.Load(int3(p, 0)).xy, 2.0f, -1.0f)), N);
                    score = select(ndot >= 0.75f, score, score * HOLD_TIER);
                    if (score > best)
                    {
                        foundW = select(quarter, score, foundW);
                        foundX = select(quarter, p.x, foundX);
                        foundY = select(quarter, p.y, foundY);
                        foundRelDz = select(quarter, rel, foundRelDz);
                        foundNdot = select(quarter, ndot, foundNdot);
                        foundMeta = select(quarter, m, foundMeta);
                    }
                }
            }
        }
    }
    return any(foundW > 0.0f);
}

// A history's four values: of the reprojection's four pixels (a gather), or of the four the search found.
void hold_taps(Texture2D<float4> tex, float2 gatherUV, bool spread, int4 x, int4 y,
               out float4 r, out float4 g, out float4 b)
{
    [branch]
    if (spread)
    {
        float3 t0 = tex.Load(int3(x.x, y.x, 0)).xyz;
        float3 t1 = tex.Load(int3(x.y, y.y, 0)).xyz;
        float3 t2 = tex.Load(int3(x.z, y.z, 0)).xyz;
        float3 t3 = tex.Load(int3(x.w, y.w, 0)).xyz;
        r = float4(t0.x, t1.x, t2.x, t3.x);
        g = float4(t0.y, t1.y, t2.y, t3.y);
        b = float4(t0.z, t1.z, t2.z, t3.z);
    }
    else
    {
        r = tex.GatherRed(s1, gatherUV);
        g = tex.GatherGreen(s1, gatherUV);
        b = tex.GatherBlue(s1, gatherUV);
    }
}

// The like neighbours the guard looks at, two pixels away: the four corners first, then the four sides.
#ifndef HOLD_NEAR
#define HOLD_NEAR 8
#endif
static const int2 HOLD_OFFS[8] = {
    int2(-2, -2), int2(2, -2), int2(-2, 2), int2(2, 2),
    int2(0, -2),  int2(-2, 0), int2(2, 0),  int2(0, 2)
};

// As steady_moments, and beside the new light's mean the mean of the last frame's light (`histTex`, at the same
// pixels: the view rests) over the neighbours that were this depth then too (a leaf's neighbour may have shown the
// sky), and this pixel's own history. `mask` has a bit for each like neighbour.
void hold_moments(Texture2D<float4> diffTex, Texture2D<float4> histTex, Texture2D<float4> zTex, Texture2D<uint4> matTex,
                  Texture2D<float4> histZTex, int2 at, int2 last, float3 centre, float3 centreHist, float z, float2 zParams,
                  uint cls, float scale, float histScale,
                  out float3 mean, out float3 spread, out float3 nowMean, out float3 histMean, out float n, out uint mask)
{
    float3 c0 = steady_comp(centre);
    float3 sum = c0;
    float3 sq = c0 * c0;
    float3 now = c0;
    float3 hist = steady_comp(centreHist);
    float  both = 1.0f;
    n = 1.0f;
    mask = 0u;
    float  invZ = 1.0f / max(9.99999975e-06f, z);
    [unroll]
    for (uint i = 0u; i < (uint)HOLD_NEAR; i++)
    {
        int3  p = int3(clamp(at + HOLD_OFFS[i], int2(0, 0), last), 0);
        float d = zTex.Load(p).x;
        float nz = zParams.x / ((zParams.y + 1.0f) - d);
        bool  ok = (d != 0.0f) & (abs(nz - z) * invZ < 0.0500000007f) &
                   (steady_class(matTex.Load(p).y) == cls);
        bool  was = ok & (abs(abs(histZTex.Load(p).x) - z) * invZ < 0.0500000007f);
        float3 c = steady_comp(diffTex.Load(p).xyz * scale);
        float3 h = steady_comp(histTex.Load(p).xyz * histScale);
        sum += select(ok, c, 0.0f);
        sq += select(ok, c * c, 0.0f);
        n += select(ok, 1.0f, 0.0f);
        now += select(was, c, 0.0f);
        hist += select(was, h, 0.0f);
        both += select(was, 1.0f, 0.0f);
        mask |= select(ok, 1u << i, 0u);
    }
    mean = sum / n;
    spread = sqrt(max(sq / n - mean * mean, 0.0f));
    nowMean = now / both;
    histMean = hist / both;
}

#define WIDE_RATIO 1.6f
#define WIDE_MOST 8.0f
#define WIDE_MIN 4.0f
static const int2 WIDE_OFFS[12] = {
    int2(-24, -24), int2(0, -24), int2(24, -24), int2(-24, 0), int2(24, 0), int2(-24, 24), int2(0, 24), int2(24, 24),
    int2(-48, 0), int2(48, 0), int2(0, -48), int2(0, 48)
};

// The new light and the last frame's over the like pixels further off, with the near ones' means as one more; how many
// were alike in both. `shift` is from this frame's pixels to the last frame's. `fresh` is the new light's mean over all
// that are alike now, the near ones' with them, and `alike` how many those are.
float hold_wide(Texture2D<float4> diffTex, Texture2D<float4> histTex, Texture2D<float4> zTex, Texture2D<uint4> matTex,
                Texture2D<float4> histZTex, int2 at, int2 last, float z, float2 zParams, uint cls, float scale,
                float histScale, int2 shift, inout float3 now, inout float3 hist, out float3 fresh, out float alike)
{
    float n = 0.0f;
    fresh = now;
    alike = 0.0f;
    float invZ = 1.0f / max(9.99999975e-06f, z);
    [loop]
    for (uint i = 0u; i < 12u; i++)
    {
        int2 q = at + WIDE_OFFS[i];
        [branch]
        if (all(q >= 0) & all(q <= last))
        {
            int3  p = int3(q, 0);
            float d = zTex.Load(p).x;
            float nz = zParams.x / ((zParams.y + 1.0f) - d);
            bool  like = (d != 0.0f) & (abs(nz - z) * invZ < 0.0500000007f) & (steady_class(matTex.Load(p).y) == cls);
            int3  o = int3(q + shift, 0);
            bool  ok = like & all(o.xy >= 0) & all(o.xy <= last) &
                       (abs(abs(histZTex.Load(o).x) - z) * invZ < 0.0500000007f);
            float3 c = steady_comp(diffTex.Load(p).xyz * scale);
            fresh += select(like, c, 0.0f);
            alike += select(like, 1.0f, 0.0f);
            now += select(ok, c, 0.0f);
            hist += select(ok, steady_comp(histTex.Load(o).xyz * histScale), 0.0f);
            n += select(ok, 1.0f, 0.0f);
        }
    }
    now /= n + 1.0f;
    hist /= n + 1.0f;
    fresh /= alike + 1.0f;
    return n;
}

// Beside a small lamp each pixel's gather is chance, and a part of the chance comes round again with the jitter: no
// number of frames takes it away, and it stands on far ceilings as dots of a pixel. So the more the like pixels of the
// 5 x 5 around differ (from GRAIN_FROM of their mean on, whole at GRAIN_FULL), the more of their mean is taken in place
// of the pixel's own gather. Even light keeps every pixel's own; leaves do too, whose light does differ so.
#define GRAIN_FROM 0.15f
#define GRAIN_FULL 0.4f
float3 grain_smooth(float3 own, float3 mean, float3 spread, float n, bool leaf)
{
    float part = saturate((dot(spread, LUMA_WEIGHTS) / max(dot(mean, LUMA_WEIGHTS), 9.99999975e-06f) - GRAIN_FROM) /
                          (GRAIN_FULL - GRAIN_FROM));
    return select((n >= STEADY_CLIP_MIN) & !leaf, steady_expand(lerp(steady_comp(own), mean, part)), own);
}

// What a light in the blend's space is multiplied by to lie within NEW_RATIO of the light further off.
float wide_limit(float3 near, float3 fresh, float alike)
{
    float a = dot(near, LUMA_WEIGHTS);
    float b = dot(fresh, LUMA_WEIGHTS);
    return select((alike >= WIDE_MIN) & (a > 9.99999975e-06f), clamp(a, b / NEW_RATIO, b * NEW_RATIO) / max(a, 9.99999975e-06f), 1.0f);
}

// The mean of `tex` over this pixel (`centre`, already in the blend's space) and the like neighbours in `mask` that
// have this light at all, in the space the glossy and the translucent light are blended in.
float3 hold_fill(Texture2D<float4> tex, int2 at, int2 last, float3 centre, uint mask, float scale, float tonemapScale)
{
    float3 sum = centre;
    float  n = 1.0f;
    [unroll]
    for (uint i = 0u; i < (uint)HOLD_NEAR; i++)
    {
        float3 c = tex.Load(int3(clamp(at + HOLD_OFFS[i], int2(0, 0), last), 0)).xyz * scale;
        bool   ok = (((mask >> i) & 1u) != 0u) & ((c.x + c.y + c.z) > 0.0f);
        sum += select(ok, tonemap_fwd(c, tonemapScale), 0.0f);
        n += select(ok, 1.0f, 0.0f);
    }
    return sum / n;
}

// The glossy light of a rough surface. Each pixel takes it from one probe of those around it, by chance, and the title
// keeps few frames of it: far ceilings beside a lit window stood full of dots, and changed as a whole while the view
// moved. From GLOSS_ROUGH on, the like pixels' mean (two rings around, that face about the same way: a rough wall's
// bumps differ) stands in for a pixel's own where they differ. A whole history is blended over GLOSS_FRAMES frames, at
// rest or not, as long as the surface itself does not move, and through every jump of the light: beside a lamp that is
// the probes' chance. A real change therefore takes about a second. While short,
// the second lobe's history is blended over GLOSS_SECOND frames at the most.
// While the history is short, twice its length is kept. The more the new light and the history then differ over the like
// pixels, the further off with them, the fewer: from GLOSS_SAME times on, down to GLOSS_LEAST at GLOSS_OTHER times.
// Where somebody walked past, the wall behind begins with a guess, and a long memory would keep that as a trail. So
// a pixel without a whole history begins within NEW_RATIO of the light the like pixels further off have had, and a
// history that agrees neither with those nor with the new light around it is left within GLOSS_TRAIL frames.
#define GLOSS_ROUGH 0.25f
#define GLOSS_FRAMES 32.0f
#define GLOSS_LEAST 12.0f
#define GLOSS_SECOND 24.0f
// A view at rest takes the same probes for the same pixel again and again, so its dots stood in the history until the
// view moved. This part of the neighbours' history is mixed in every frame.
#define GLOSS_MIX 0.15f
#define GLOSS_SAME 2.0f
#define GLOSS_OTHER 8.0f
#define GLOSS_FACING 0.7f
#define GLOSS_TRAIL 4.0f
#define GLOSS_APART 1.25f
#define GLOSS_AWAY 2.0f

float gloss_apart(float a, float b)
{
    return max(a, b) / max(min(a, b), 9.99999975e-06f);
}

// The frames to keep of a history as bright as `own`.
float gloss_trail(float frames, float own, float around, float had)
{
    float apart = min(gloss_apart(own, around), gloss_apart(own, had));
    float part = saturate((apart - GLOSS_APART) / (GLOSS_AWAY - GLOSS_APART));
    return select(had > 0.0f, lerp(frames, min(frames, GLOSS_TRAIL), part), frames);
}

// `own` (in the blend's space) with the like pixels' mean in its place where they differ. `frames` is made less where
// the light changed; `kept` says whether there is a history to look at, `signs` whether its depth's sign tells the
// probes' colour from a ray's. `histZ` is how far off this point was in the last frame.
// `around` is the new light near by, `had` what the like pixels further off have had (0: nobody knows) and `beside` the
// near ones' history (below 0: too few).
float3 gloss_smooth(Texture2D<float4> tex, Texture2D<float4> histTex, Texture2D<float4> zTex, Texture2D<uint4> matTex,
                    Texture2D<float4> normTex, Texture2D<float4> histZTex, int2 at, int2 last, float3 own, float3 N, float z,
                    float histZ, float2 zParams, uint cls, float scale, float histScale, float tonemapScale, int2 shift, bool kept,
                    bool signs, bool young, inout float frames, out float around, out float had, out float3 beside)
{
    float3 sum = own;
    float  l0 = dot(own, LUMA_WEIGHTS);
    float  lum = l0;
    float  sq = l0 * l0;
    float  n = 1.0f;
    float  now = 0.0f;
    float  was = 0.0f;
    float  both = 0.0f;
    float  farHad = 0.0f;
    float  farBoth = 0.0f;
    float  nearBoth = 0.0f;
    beside = 0.0f;
    float  invZ = 1.0f / max(9.99999975e-06f, z);
    [loop]
    for (uint i = 0u; i < 40u; i++)
    {
        bool near = i < 16u;
        int2 q = at + select(near, HOLD_OFFS[i & 7u] * select(i < 8u, 1, 3), WIDE_OFFS[select(near, 0u, (i - 16u) % 12u)] * select(i < 28u, 1, 2));
        [branch]
        if (all(q >= 0) & all(q <= last) & (near | kept))
        {
            int3   p = int3(q, 0);
            float  d = zTex.Load(p).x;
            float  nz = zParams.x / ((zParams.y + 1.0f) - d);
            float3 c = tex.Load(p).xyz * scale;
            uint3  n8 = uint3(255.0f * normTex.Load(p).xyz);
            uint   n24 = n8.x | (n8.y << 8u) | (n8.z << 16u);
            float3 facing = decode_oct(mad(0.000488400517f, float2(n24 & 4095u, (n24 >> 12u) & 4095u), -1.0f));
            bool   like = (d != 0.0f) & (abs(nz - z) * invZ < 0.0500000007f) & (steady_class(matTex.Load(p).y) == cls) &
                          (dot(facing, N) >= GLOSS_FACING) & ((c.x + c.y + c.z) > 0.0f);
            [branch]
            if (like)
            {
                float3 t = tonemap_fwd(c, tonemapScale);
                float  l = dot(t, LUMA_WEIGHTS);
                sum += select(near, t, 0.0f);
                lum += select(near, l, 0.0f);
                sq += select(near, l * l, 0.0f);
                n += select(near, 1.0f, 0.0f);
                int3  o = int3(q + shift, 0);
                float oz = histZTex.Load(o).x;
                if (kept & all(o.xy >= 0) & all(o.xy <= last) & (abs(abs(oz) - histZ) * invZ < 0.0500000007f) & (!signs | (oz < 0.0f)))
                {
                    now += l;
                    float3 ht = tonemap_fwd(histTex.Load(o).xyz * histScale, tonemapScale);
                    float  h = dot(ht, LUMA_WEIGHTS);
                    beside += select(i < 8u, ht, 0.0f);
                    nearBoth += select(i < 8u, 1.0f, 0.0f);
                    was += h;
                    both += 1.0f;
                    farHad += select(near, 0.0f, h);
                    farBoth += select(near, 0.0f, 1.0f);
                }
            }
        }
    }
    beside = select(nearBoth >= 3.0f, beside / max(nearBoth, 1.0f), -1.0f);
    float ratio = max(now, was) / max(min(now, was), 9.99999975e-06f);
    float other = select(both >= WIDE_MIN, saturate((ratio - GLOSS_SAME) / (GLOSS_OTHER - GLOSS_SAME)), 0.0f);
    frames = max(min(frames, GLOSS_LEAST), lerp(frames, GLOSS_LEAST, other));
    float mean = lum / n;
    float spread = sqrt(max(sq / n - mean * mean, 0.0f));
    float part = saturate((spread / max(mean, 9.99999975e-06f) - GRAIN_FROM) / (GRAIN_FULL - GRAIN_FROM));
    float3 light = select(n >= STEADY_CLIP_MIN, lerp(own, sum / n, select(young, 1.0f, part)), own);
    around = mean;
    had = select(farBoth >= WIDE_MIN, farHad / max(farBoth, 1.0f), 0.0f);
    float bright = dot(light, LUMA_WEIGHTS);
    float limit = clamp(bright, had / NEW_RATIO, had * NEW_RATIO) / max(bright, 9.99999975e-06f);
    return light * select(young & (had > 0.0f) & (bright > 9.99999975e-06f), limit, 1.0f);
}
