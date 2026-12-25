// What DLSS wants to know where glass stands before what the engine's surfaces say, for its Ray Reconstruction (src/render/rr/glass.rs): from Darner.
//
//   dxc -T cs_6_0 -E main -Fo rr_glass.dxil rr_glass.hlsl
//
// EnvBRDFApprox2 as in guides.hlsl.
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    uint camera;
    float depth_bias;
    float3 right;
    float scale_x;
    float3 up;
    float scale_y;
    float3 back;
    float depth_scale;
    uint distance_width;
    uint distance_height;
    uint has_owner;
    uint unused;
};
Texture2D<uint2> layer_in : register(t0);
Texture2D<float> depth_in : register(t1);
Texture2D<float2> distance_in : register(t2);
Texture2D<uint> owner_in : register(t3);
RWTexture2D<float4> specular_out : register(u0);
RWTexture2D<float4> normals_out : register(u1);
RWTexture2D<float> hit_out : register(u2);
RWTexture2D<float> reflector_out : register(u3);
RWTexture2D<float4> albedo_out : register(u4);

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
    uint2 layer = layer_in[id.xy];
    float glass_depth = asfloat(layer.y);
    float depth = depth_in[id.xy];
    reflector_out[id.xy] = depth;
    // (Nearer is more. The glass is before the surface, or is it.)
    if ((layer.x & 0xffffff) == 0 || !(glass_depth > 0.0) || glass_depth < depth * 0.999) {
        return;
    }
    uint p = layer.x & 0xffffff;
    float2 e = float2((float)(p & 0xfff), (float)((p >> 12) & 0xfff)) / 2047.5 - 1.0;
    float3 n = float3(e, 1.0 - abs(e.x) - abs(e.y));
    float t = saturate(-n.z);
    n.x -= n.x >= 0.0 ? t : -t;
    n.y -= n.y >= 0.0 ? t : -t;
    n = normalize(n);
    float roughness = (float)((layer.x >> 24) & 31) / 31.0;
    float2 ndc = float2(((float)id.x + 0.5) / width * 2.0 - 1.0, 1.0 - ((float)id.y + 0.5) / height * 2.0);
    float n_dot_v = 0.5;
    if (camera != 0) {
        float3 ray = ndc.x / scale_x * right + ndc.y / scale_y * up - back;
        n_dot_v = saturate(dot(n, -normalize(ray)));
    }
    uint2 grid = uint2(distance_width, distance_height);
    int2 center = int2(min(id.xy * grid / uint2(width, height), grid - 1));
    float distance = distance_in[center].x;
    // (What is no distance is looked for beside it, as where there was no ray.)
    if (!isfinite(distance)) {
        distance = 0.0;
    }
    bool center_traced = has_owner != 0u
        ? (owner_in[center] != 0xffffffffu && (owner_in[center] & 0xa0000000u) == 0x80000000u)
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
            if (any(sp < 0) || any(sp >= int2(grid))) {
                continue;
            }
            if (has_owner != 0u) {
                uint ow = owner_in[sp];
                if (ow == 0xffffffffu || (ow & 0xa0000000u) != 0x80000000u) {
                    continue;
                }
            }
            float d = distance_in[sp].x;
            if (d == 0.0 || !isfinite(d)) {
                continue;
            }
            int2 lp = int2(id.xy) + offsets[i];
            if (any(lp < 0) || any(lp >= int2(width, height))) {
                continue;
            }
            uint2 nlayer = layer_in[lp];
            float ngdepth = asfloat(nlayer.y);
            if ((nlayer.x & 0xffffff) == 0 || !(ngdepth > 0.0)) {
                continue;
            }
            uint np = nlayer.x & 0xffffff;
            float2 ne = float2((float)(np & 0xfff), (float)((np >> 12) & 0xfff)) / 2047.5 - 1.0;
            float3 nn = float3(ne, 1.0 - abs(ne.x) - abs(ne.y));
            float nt = saturate(-nn.z);
            nn.x -= nn.x >= 0.0 ? nt : -nt;
            nn.y -= nn.y >= 0.0 ? nt : -nt;
            nn = normalize(nn);
            float sep = dot(float2(offsets[i]), float2(offsets[i]));
            if (sep < best_sep && dot(n, nn) > 0.95) {
                distance = d;
                best_sep = sep;
            }
        }
    }
    float hit = distance > 0.0 ? distance : (distance == 0.0 ? 0.0 : 65504.0);
    float3 spec = EnvBRDFApprox2(0.04, roughness * roughness, n_dot_v);
    specular_out[id.xy] = float4(spec, 1.0);
    normals_out[id.xy] = float4(n, roughness);
    hit_out[id.xy] = hit;
    reflector_out[id.xy] = glass_depth;
    // What lies behind the pane counts less, the more the pane mirrors, so that its edges are not looked for in what is mirrored
    // (NVIDIA's guide for Ray Reconstruction, 3.4.1).
    float fresnel = saturate(max(spec.r, max(spec.g, spec.b)));
    float keep = saturate(1.0 - saturate(fresnel * 2.5 + 0.35 * (1.0 - roughness)));
    float4 a = albedo_out[id.xy];
    albedo_out[id.xy] = float4(a.rgb * keep, a.a);
}
