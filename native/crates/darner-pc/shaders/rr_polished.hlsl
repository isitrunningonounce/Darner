// The way surfaces face and how rough they are as the engine's rays had it, over what the surfaces' own targets say (src/render/rr/polished.rs).
//
//   dxc -T cs_6_0 -E main -Fo rr_polished.dxil rr_polished.hlsl
//
// Rain and puddles are not in those targets: the engine wets its surfaces in between.
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    // How the material's view puts its four numbers.
    uint mapping;
};
Texture2D<float4> material_in : register(t0);
Texture2D<uint> rays : register(t1);
RWTexture2D<float4> normals_out : register(u0);

float3 decode_normal(uint p) {
    float2 o = float2(p & 0xfffu, (p >> 12) & 0xfffu) * (2.0 / 4095.0) - 1.0;
    float z = 1.0 - abs(o.x) - abs(o.y);
    float t = saturate(-z);
    o.x += (o.x >= 0.0) ? -t : t;
    o.y += (o.y >= 0.0) ? -t : t;
    return normalize(float3(o.x, o.y, z));
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= width || id.y >= height) {
        return;
    }
    uint word = rays[id.xy];
    // (A ray of this picture, or one left out for its budget.)
    if (word == 0xffffffffu || (word & 0x80000000u) == 0u) {
        return;
    }
    float4 m = material_in[id.xy];
    float from[6] = { m.x, m.y, m.z, m.w, 0.0, 1.0 };
    float4 s = float4(from[min(mapping & 7u, 5u)], from[min((mapping >> 3) & 7u, 5u)], from[min((mapping >> 6) & 7u, 5u)], from[min((mapping >> 9) & 7u, 5u)]);
    uint3 b = uint3(saturate(s.rgb) * 255.0 + 0.5);
    normals_out[id.xy] = float4(decode_normal(b.r | (b.g << 8) | (b.b << 16)), saturate(s.a));
}
