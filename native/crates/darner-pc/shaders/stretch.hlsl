// dxc -T cs_6_0 -E main -Fo stretch.dxil stretch.hlsl
//
// The engine's picture made as large as the screen from this frame alone, for the few frames in which who makes the others lacks something
// (src/render/stretch.rs). Catmull-Rom over 4 by 4 texels; nothing gets darker or brighter than the four texels around a place, so light far
// above the rest leaves no dark ring.
cbuffer cb : register(b0) {
    uint2 from;    // the part of the picture the engine drew
    uint2 to;      // how large it is to be
    float2 jitter; // where in its pixels the engine drew this frame
};
Texture2D in_texture : register(t0);
RWTexture2D<float4> out_texture : register(u0);

float3 load(int2 at) {
    return in_texture.Load(int3(clamp(at, int2(0, 0), int2(from) - 1), 0)).rgb;
}

// What the texels at -1, 0, 1 and 2 weigh for a place `t` beyond the second.
float4 weights(float t) {
    float t2 = t * t, t3 = t2 * t;
    return float4(-0.5 * t3 + t2 - 0.5 * t, 1.5 * t3 - 2.5 * t2 + 1.0, -1.5 * t3 + 2.0 * t2 + 0.5 * t, 0.5 * t3 - 0.5 * t2);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= to)) return;
    float2 place = (float2(id.xy) + 0.5) * float2(from) / float2(to) + jitter - 0.5;
    float2 first = floor(place), part = place - first;
    float4 across = weights(part.x), down = weights(part.y);
    float3 all = 0.0, least = 3.4e38, most = 0.0;
    for (int y = 0; y < 4; y++) {
        for (int x = 0; x < 4; x++) {
            float3 c = max(load(int2(first) + int2(x - 1, y - 1)), 0.0);
            all += c * (across[x] * down[y]);
            if ((x == 1 || x == 2) && (y == 1 || y == 2)) {
                least = min(least, c);
                most = max(most, c);
            }
        }
    }
    out_texture[id.xy] = float4(clamp(all, least, most), 1.0);
}
