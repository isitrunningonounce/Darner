// One curve through what the places of rim_measure.hlsl say: the logarithm of the light at the distance d from the middle (half the square of it,
// 1 in the corners) is a * d + b * d * d. Places that do not fit it count for little, and it follows slowly. Behind it is the curve before it.
// Compiled: dxc -T cs_6_0 -E main -Fo rim_solve.dxil rim_solve.hlsl
cbuffer Frame : register(b0) {
    // Whether what there was counts for nothing.
    uint anew;
};
Texture2D<float4> told : register(t0);
Texture2D<float4> last : register(t1);
RWTexture2D<float4> curve : register(u0);

// Each of 64 lanes goes through a column of the places; the first adds up what they found, and all go on with that.
groupshared float4 sums[64];
groupshared float3 more[64];
groupshared float level;
groupshared float2 fit;
groupshared float sure, many, all;

[numthreads(64, 1, 1)]
void main(uint lane : SV_GroupIndex) {
    if (lane == 0)
        level = sure = 0;
    // How much lighter or darker all of it got: a fade, or the exposure. What hardly changed its distance from the middle says that.
    for (int round = 0; round < 3; round++) {
        GroupMemoryBarrierWithGroupSync();
        float4 sum = 0;
        for (int y = 0; y < 36; y++) {
            float4 t = told.Load(int3(lane, y, 0));
            float off = (t.z - level) / 0.04;
            float w = t.w * saturate(1 - abs(t.x) * 30) * (round == 0 ? 1 : 1 / (1 + off * off));
            sum.xy += float2(w * t.z, w);
        }
        sums[lane] = sum;
        GroupMemoryBarrierWithGroupSync();
        if (lane == 0) {
            for (int i = 1; i < 64; i++)
                sum += sums[i];
            sure = sum.y;
            level = sum.y > 0 ? sum.x / sum.y : 0;
        }
    }
    if (lane == 0) {
        fit = 0;
        many = all = 0;
    }
    for (int turn = 0; turn < 4; turn++) {
        GroupMemoryBarrierWithGroupSync();
        float4 sum = 0;
        float3 also = 0;
        for (int y = 0; y < 36; y++) {
            float4 t = told.Load(int3(lane, y, 0));
            if (t.w == 0)
                continue;
            t.z -= level;
            float off = (t.z - dot(fit, t.xy)) / 0.04;
            float counts = saturate(abs(t.x) * 20);
            float w = (turn == 0 ? 1 / (1 + abs(t.z) / 0.1) : 1 / (1 + off * off)) * counts;
            sum += w * float4(t.x * t.x, t.x * t.y, t.y * t.y, t.x * t.z);
            also += float3(w * t.y * t.z, w, counts);
        }
        sums[lane] = sum;
        more[lane] = also;
        GroupMemoryBarrierWithGroupSync();
        if (lane == 0) {
            for (int i = 1; i < 64; i++) {
                sum += sums[i];
                also += more[i];
            }
            // (Drawn a little to nothing.)
            float aa = sum.x + 0.02, ab = sum.y, bb = sum.z + 0.02;
            fit = float2(sum.w * bb - also.x * ab, also.x * aa - sum.w * ab) / max(aa * bb - ab * ab, 1e-9);
            many = also.y;
            all = also.z;
        }
    }
    if (lane != 0)
        return;
    float4 old = anew ? 0 : last.Load(int3(0, 0, 0));
    // While all of it gets lighter or darker, parts of it do so sooner than others, which looks like a rim: what is known stays.
    if (abs(level) > 0.02) {
        curve[uint2(0, 0)] = old.xyxy;
        return;
    }
    // Darker towards the rim all the way, never by more than a rim is, and most places say so. If not, nothing is known, and what was is soon forgotten:
    // it was measured in another light. (Slowly from nothing and back to it: the library takes a picture that is suddenly darker for another scene, and
    // makes nothing of it for some frames.)
    bool sane = many > 40 && many > 0.4 * all && sure > 10 && abs(level) < 0.15 && fit.x + fit.y < 0.02 && fit.x + fit.y > -3.5 && fit.x < 0.1 && fit.x + 2 * fit.y < 0.1;
    // (At speed the corners have a tenth of the light. What few places say counts for less.)
    curve[uint2(0, 0)] = float4(lerp(old.xy, sane ? fit : 0, sane ? 0.1 * saturate((many - 40) / 100) : 0.2), old.xy);
}
