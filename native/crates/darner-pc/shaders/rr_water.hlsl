// What DLSS wants to know where water stands before what the engine's surfaces say, for its Ray Reconstruction (src/render/rr/water.rs): from Darner.
//
//   dxc -T cs_6_0 -E main -Fo rr_water.dxil rr_water.hlsl
//
// EnvBRDFApprox2 as in guides.hlsl.
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    uint camera;
    float rough_bias;
    float3 right;
    float scale_x;
    float3 up;
    float scale_y;
    float3 back;
    uint has_owner;
};
Texture2D<float4> water_in : register(t0);
Texture2D<float> water_depth_in : register(t1);
Texture2D<float> depth_in : register(t2);
Texture2D<float2> water_hit_in : register(t3);
Texture2D<uint> water_owner_in : register(t4);
RWTexture2D<float4> specular_out : register(u0);
RWTexture2D<float4> normals_out : register(u1);
RWTexture2D<float> hit_out : register(u2);

float3 EnvBRDFApprox2(float3 SpecularColor, float alpha, float NoV) {
    NoV = abs(NoV);
    float4 X;
    X.x = 1.f;
    X.y = NoV;
    X.z = NoV * NoV;
    X.w = NoV * X.z;
    float4 Y;
    Y.x = 1.f;
    Y.y = alpha;
    Y.z = alpha * alpha;
    Y.w = alpha * Y.z;
    float2x2 M1 = float2x2(0.99044f, -1.28514f, 1.29678f, -0.755907f);
    float3x3 M2 = float3x3(1.f, 2.92338f, 59.4188f, 20.3225f, -27.0302f, 222.592f, 121.563f, 626.13f, 316.627f);
    float2x2 M3 = float2x2(0.0365463f, 3.32707f, 9.0632f, -9.04756f);
    float3x3 M4 = float3x3(1.f, 3.59685f, -1.36772f, 9.04401f, -16.3174f, 9.22949f, 5.56589f, 19.7886f, -20.2123f);
    float bias = dot(mul(M1, X.xy), Y.xy) * rcp(dot(mul(M2, X.xyw), Y.xyw));
    float scale = dot(mul(M3, X.xy), Y.xy) * rcp(dot(mul(M4, X.xzw), Y.xyw));
    bias *= saturate(SpecularColor.g * 50);
    return mad(SpecularColor, max(0, scale), max(0, bias));
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= width || id.y >= height) {
        return;
    }
    float4 water = water_in[id.xy];
    float water_depth = water_depth_in[id.xy];
    // (Nearer is more. The water is before the surface, or is it.)
    uint mask = (uint)round(saturate(water.a) * 255.0) & 63;
    if (!any(water.rgb) || mask == 0 || !(water_depth > 0.0) || water_depth < depth_in[id.xy] * 0.999) {
        return;
    }
    uint3 b = (uint3)round(saturate(water.rgb) * 255.0);
    uint p = b.x | (b.y << 8) | (b.z << 16);
    // (x in the lower 12 bits, as the dispatch that begins the rays of water reads it.)
    float2 e = float2((float)(p & 0xfff), (float)((p >> 12) & 0xfff)) / 2047.5 - 1.0;
    float3 n = float3(e, 1.0 - abs(e.x) - abs(e.y));
    float t = saturate(-n.z);
    n.x -= n.x >= 0.0 ? t : -t;
    n.y -= n.y >= 0.0 ? t : -t;
    n = normalize(n);
    float bias = isfinite(rough_bias) ? rough_bias : 0.0;
    float roughness = saturate(mask / 63.0 + bias);
    float n_dot_v = 0.5;
    if (camera != 0) {
        float2 ndc = float2(((float)id.x + 0.5) / width * 2.0 - 1.0, 1.0 - ((float)id.y + 0.5) / height * 2.0);
        float3 ray = normalize(ndc.x / scale_x * right + ndc.y / scale_y * up - back);
        n_dot_v = saturate(dot(n, -ray));
    }
    uint hw, hh;
    water_hit_in.GetDimensions(hw, hh);
    int2 grid = int2(hw, hh);
    int2 step = (hw == width && hh == height) ? int2(1, 1) : int2(2, 2);
    int2 center = (hw == width && hh == height) ? int2(id.xy) : int2(id.xy >> 1);
    float distance = water_hit_in[center].x;
    // (What is no distance is looked for beside it, as where there was no ray.)
    if (!isfinite(distance)) {
        distance = 0.0;
    }
    bool center_traced = has_owner != 0u
        ? (water_owner_in[center] != 0xffffffffu && (water_owner_in[center] & 0x20000000u) == 0u)
        : (distance != 0.0);
    if (!center_traced || distance == 0.0) {
        distance = 0.0;
        const int2 offsets[24] = {
            int2(-1, 0), int2(1, 0), int2(0, -1), int2(0, 1),
            int2(-1, -1), int2(1, -1), int2(-1, 1), int2(1, 1),
            int2(-2, 0), int2(2, 0), int2(0, -2), int2(0, 2),
            int2(-2, -1), int2(-2, 1), int2(2, -1), int2(2, 1),
            int2(-1, -2), int2(1, -2), int2(-1, 2), int2(1, 2),
            int2(-2, -2), int2(2, -2), int2(-2, 2), int2(2, 2)
        };
        float best_sep = 16.0;
        [loop]
        for (uint i = 0u; i < 24u; ++i) {
            if (i == 8u && distance != 0.0) {
                break;
            }
            int2 sp = center + offsets[i];
            if (any(sp < 0) || any(sp >= grid)) {
                continue;
            }
            if (has_owner != 0u) {
                uint ow = water_owner_in[sp];
                if (ow == 0xffffffffu || (ow & 0x20000000u) != 0u) {
                    continue;
                }
            }
            float d = water_hit_in[sp].x;
            if (d == 0.0 || !isfinite(d)) {
                continue;
            }
            int2 wp = int2(id.xy) + offsets[i] * step;
            if (any(wp < 0) || any(wp >= int2(width, height))) {
                continue;
            }
            float4 nw = water_in[wp];
            uint nmask = (uint)round(saturate(nw.a) * 255.0) & 63;
            if (!any(nw.rgb) || nmask == 0) {
                continue;
            }
            float sep = dot(float2(offsets[i]), float2(offsets[i]));
            if (sep < best_sep) {
                distance = d;
                best_sep = sep;
            }
        }
    }
    specular_out[id.xy] = float4(EnvBRDFApprox2(0.02, roughness * roughness, n_dot_v), 1.0);
    normals_out[id.xy] = float4(n, roughness);
    hit_out[id.xy] = distance < 0.0 ? 65504.0 : (distance > 0.0 ? distance : 0.0);
}
