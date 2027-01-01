// How much darker the picture gets towards its rim, measured: what stands still is in two pictures at two places of the screen, and is as much
// darker in one as the rim there is. Each of 64 x 36 places says by how much, and between which two places.
// Compiled: dxc -T cs_6_0 -E main -Fo rim_measure.dxil rim_measure.hlsl
cbuffer Frame : register(b0) {
    row_major float4x4 to_earlier;
    uint2 size, vectors_size;
    float2 scale;
    // Of the two pictures; nought: there is none before.
    uint2 shown;
};
Texture2D<float> depth_in : register(t0);
Texture2D<float2> vectors : register(t1);
Texture2D<float4> picture : register(t2);
Texture2D<float4> before : register(t3);
RWTexture2D<float4> told : register(u0);

static const uint2 PLACES = uint2(64, 36);

// The mean of a small square, and how uneven it is.
float2 light(Texture2D<float4> from, float2 uv) {
    float sum = 0, least = 1e9, most = 0;
    for (int y = -2; y <= 2; y++)
        for (int x = -2; x <= 2; x++) {
            float3 c = from.Load(int3(clamp(uv * float2(shown) + float2(x, y) * 2, 0, float2(shown) - 1), 0)).rgb;
            float l = dot(c, float3(0.25, 0.5, 0.25));
            sum += l;
            least = min(least, l);
            most = max(most, l);
        }
    return float2(sum / 25, most - least);
}

float away(float2 uv) {
    float2 q = uv * 2 - 1;
    return dot(q, q) * 0.5;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= PLACES))
        return;
    told[id.xy] = 0;
    if (shown.x == 0)
        return;
    uint2 at = (id.xy * 2 + 1) * size / (PLACES * 2);
    float2 uv = (float2(at) + 0.5) / float2(size);
    float2 moved = vectors.Load(int3(uv * float2(vectors_size), 0)) * scale / float2(vectors_size);
    float4 was = mul(float4(uv.x * 2 - 1, 1 - uv.y * 2, depth_in.Load(int3(at, 0)), 1), to_earlier);
    float2 stands = was.xy / was.w * float2(0.5, -0.5) + 0.5 - uv;
    float2 from = uv + moved;
    if (was.w <= 0 || distance(stands * size, moved * size) > 1 + 0.06 * length(stands * size) || any(from < 0.01) || any(from > 0.99))
        return;
    float2 now = light(picture, uv), then = light(before, from);
    if (min(now.x, then.x) < 0.06 || max(now.x, then.x) > 0.93 || max(now.y, then.y) > 0.35 * now.x)
        return;
    float a = away(uv), b = away(from);
    told[id.xy] = float4(a - b, a * a - b * b, log(now.x / then.x), 1);
}
