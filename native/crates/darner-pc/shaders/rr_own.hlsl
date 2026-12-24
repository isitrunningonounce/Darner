// What glass and water mirror, each point by its own ray of this picture (src/render/rr/own.rs): from Darner.
//
//   dxc -T cs_6_0 -E main -Fo rr_own.dxil rr_own.hlsl
cbuffer Constants : register(b0) {
    // The bits of a ray's word with which a point keeps what the engine wrote.
    uint filled;
};
Texture2D<float4> samples : register(t0);
Texture2D<uint> rays : register(t1);
RWTexture2D<uint> lit : register(u0);

// R9G9B9E5.
uint packed(float3 colour) {
    colour = clamp(colour, 0.0, 65408.0);
    float top = max(colour.r, max(colour.g, colour.b));
    int exponent = max(-16, int(floor(log2(max(top, 1e-30))))) + 16;
    float unit = exp2(float(exponent) - 24.0);
    if (floor(top / unit + 0.5) >= 512.0) {
        exponent += 1;
        unit *= 2.0;
    }
    uint3 mantissa = uint3(floor(colour / unit + 0.5));
    return mantissa.r | (mantissa.g << 9) | (mantissa.b << 18) | (uint(exponent) << 27);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint width, height;
    lit.GetDimensions(width, height);
    if (id.x >= width || id.y >= height) {
        return;
    }
    uint word = rays[id.xy];
    if (word == 0xffffffffu || (word & filled) != 0u) {
        return;
    }
    // One point far brighter than those around it would be smeared over the picture: it gets as bright as they are, or 48 (Darner's limit).
    // A sunlit cloud is brighter than that in all of them, and stays. (It was black here.)
    float around = 0.0;
    float count = 0.0;
    for (int dy = -1; dy <= 1; ++dy) {
        for (int dx = -1; dx <= 1; ++dx) {
            int2 at = int2(id.xy) + int2(dx, dy);
            if ((dx == 0 && dy == 0) || any(at < 0) || at.x >= int(width) || at.y >= int(height)) {
                continue;
            }
            uint near = rays[at];
            float3 c = samples[at].rgb;
            if (near == 0xffffffffu || (near & filled) != 0u || !all(isfinite(c))) {
                continue;
            }
            around += min(max(c.r, max(c.g, c.b)), 1024.0);
            count += 1.0;
        }
    }
    float limit = max(48.0, count > 0.0 ? around / count : 0.0);
    float3 colour = samples[id.xy].rgb;
    colour = select(isnan(colour), 0.0, clamp(colour, 0.0, 65408.0));
    float top = max(colour.r, max(colour.g, colour.b));
    lit[id.xy] = packed(top > limit ? colour * (limit / top) : colour);
}
