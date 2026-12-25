// The picture as Ray Reconstruction gets it while the reflections are raw, and where it should not trust earlier frames (src/render/rr/light.rs).
// From larp-more-better v0.8.1 and VODKA, whose raw reflections are by Beer (GPL-3.0-or-later).
//
//   dxc -T cs_6_0 -E main -Fo rr_light.dxil rr_light.hlsl
//
// A value no light has (not a number, endless, less than nothing) would stay in what the library keeps of earlier frames and spread there. And a
// lone bright spark among dark points is one lucky ray: the mask says not to keep it.
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    // The engine has a mask of its own: that is taken.
    uint has_mask;
};
Texture2D<float4> color_in : register(t0);
Texture2D<float> mask_in : register(t1);
RWTexture2D<float4> color_out : register(u0);
RWTexture2D<unorm float> mask_out : register(u1);

// The light from which a point can be a spark, and how much more makes it a whole one.
static const float SPARK = 4.0;
static const float WHOLE = 12.0;

float clean(float v) {
    // (By its bits: a compiler may take every number for a finite one.)
    bool finite = (asuint(v) & 0x7f800000u) != 0x7f800000u;
    return finite && v > 0.0 ? min(v, 65000.0) : 0.0;
}

float3 light(int2 at) {
    float3 c = color_in.Load(int3(at, 0)).rgb;
    return float3(clean(c.r), clean(c.g), clean(c.b));
}

float bright(float3 c) {
    return dot(c, float3(0.2126, 0.7152, 0.0722));
}

float spark(int2 id, float here) {
    if (here <= SPARK) {
        return 0.0;
    }
    float sum = 0.0;
    float count = 0.0;
    for (int y = -1; y <= 1; ++y) {
        for (int x = -1; x <= 1; ++x) {
            int2 q = id + int2(x, y);
            if ((x == 0 && y == 0) || any(q < 0) || q.x >= int(width) || q.y >= int(height)) {
                continue;
            }
            sum += bright(light(q));
            count += 1.0;
        }
    }
    float contrast = saturate((here / max(sum / max(count, 1.0), 0.25) - 2.5) / 1.5);
    return saturate((here - SPARK) / WHOLE) * 0.85 * contrast;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= width || id.y >= height) {
        return;
    }
    float3 c = light(int2(id.xy));
    color_out[id.xy] = float4(c, 1.0);
    mask_out[id.xy] = has_mask != 0u ? saturate(mask_in[id.xy]) : spark(int2(id.xy), bright(c));
}
