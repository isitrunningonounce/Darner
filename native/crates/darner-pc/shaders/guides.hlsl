// What DLSS wants to know of a picture to take the noise out of its rays, made of the engine's own targets (src/render/rr.rs): from Darner.
//
//   dxc -T cs_6_0 -E main -Fo guides.dxil guides.hlsl
//
// EnvBRDFApprox2 is the one NVIDIA's guide for it gives (after Ray Tracing Gems, chapter 32).
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    float nov;
    uint camera;
    float3 right;
    float scale_x;
    float3 up;
    float scale_y;
    float3 back;
    // 1: how far mirrored light went is known. 2: with a ray for each pixel, whose words say what became of it (`sent`).
    uint hit;
    float depth_scale;
    float depth_bias;
};
Texture2D<float4> albedo_in : register(t0);
Texture2D<float4> normals_in : register(t1);
Texture2D<float4> rough_in : register(t2);
Texture2D<float4> specular_in : register(t3);
Texture2D<float2> hit_in : register(t4);
Texture2D<uint> owner_in : register(t5);
Texture2D<float> depth_in : register(t6);
RWTexture2D<float4> albedo_out : register(u0);
RWTexture2D<float4> specular_out : register(u1);
RWTexture2D<float4> normals_out : register(u2);
RWTexture2D<float> hit_out : register(u3);

// Title G-buffer normal: x in the lower and y in the upper 12 bits of g | b << 8 | a << 16,
// each q / 2047.5 - 1, folded as an octahedron. (The title's pass before its rays and its material masks
// read it so: the lower number goes with the axis along which its rays have x.)
float3 oct24(float3 gba) {
    uint3 b = (uint3)round(saturate(gba) * 255.0);
    uint p = b.x | (b.y << 8) | (b.z << 16);
    float2 e = float2((float)(p & 0xfff), (float)((p >> 12) & 0xfff)) / 2047.5 - 1.0;
    float3 n = float3(e, 1.0 - abs(e.x) - abs(e.y));
    float t = saturate(-n.z);
    n.x -= n.x >= 0.0 ? t : -t;
    n.y -= n.y >= 0.0 ? t : -t;
    return n;
}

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

// Whether a ray of this picture went from here. Bit 29: the engine left it out for its budget. With a ray for each pixel bit 31 says that there
// was one, and all bits that there was none.
bool sent(uint word) {
    return (word & 0x20000000) == 0 && ((hit & 2u) == 0 || (word & 0x80000000) != 0);
}

groupshared uint tile_need_halo;
groupshared float sm_hit[144];
groupshared float sm_z[144];
groupshared float3 sm_n[144];

[numthreads(8, 8, 1)]
void main(uint3 gid : SV_GroupID, uint3 gtid : SV_GroupThreadID, uint3 id : SV_DispatchThreadID) {
    uint corner = gtid.y * 8u + gtid.x;
    if (corner == 0u) {
        tile_need_halo = 0u;
    }
    GroupMemoryBarrierWithGroupSync();

    bool in_bounds = id.x < width && id.y < height;
    float4 normal_texel = 0.0;
    float3 albedo = 0.0;
    float3 specular = 0.0;
    bool is_unwritten = false;
    float3 n = float3(0.0, 0.0, 1.0);
    float length_squared = 0.0;
    float n_dot_v = nov;
    float depth_tol = 0.1;
    float z = 0.0;
    float hit_distance = 0.0;
    bool hit_valid = false;
    bool full = false;
    bool need_halo = false;
    uint2 grid = uint2(0, 0);

    if (in_bounds) {
        normal_texel = normals_in[id.xy];
        albedo = albedo_in[id.xy].rgb;
        specular = specular_in[id.xy].rgb;
        // A texel no G-buffer shader wrote (the sky; the targets are cleared to zero): the values
        // NVIDIA asks for there, not what zero decodes to.
        is_unwritten = !any(normal_texel.rgb) && !any(albedo) && !any(specular);
        if (!is_unwritten) {
            n = oct24(normal_texel.gba);
            length_squared = dot(n, n);
            n = length_squared > 1e-12 ? n * rsqrt(length_squared) : float3(0.0, 0.0, 1.0);
            // N·V: the pixel's view ray from the title's camera (its axes in world space, the view
            // looking down -z, and the projection's scales), which needs no depth; `nov` without it.
            if (camera != 0) {
                float2 ndc = float2(((float)id.x + 0.5) / width * 2.0 - 1.0, 1.0 - ((float)id.y + 0.5) / height * 2.0);
                float3 ray = normalize(ndc.x / scale_x * right + ndc.y / scale_y * up - back);
                n_dot_v = saturate(dot(n, -ray));
            }
            depth_tol = 0.01 / max(n_dot_v, 0.1);
            hit_valid = hit != 0 && length_squared > 1e-12;
            if (hit_valid) {
                hit_in.GetDimensions(grid.x, grid.y);
                full = all(grid == uint2(width, height));
                z = depth_scale / (depth_in[id.xy] + depth_bias);
                if (full && isfinite(z) && z > 0.0) {
                    uint packed_owner = owner_in[id.xy];
                    bool left_out = (hit & 2u) != 0 && packed_owner != 0xffffffff && (packed_owner & 0xa0000000) == 0xa0000000;
                    if (sent(packed_owner)) {
                        float distance = hit_in[id.xy].x;
                        if ((hit & 2u) != 0 && distance < 0.0) {
                            // (It left the scene.)
                            hit_distance = 65504.0;
                        } else if (isfinite(distance) && distance > 0.0 && distance < 65504.0 && any(normal_texel.rgb)) {
                            hit_distance = distance;
                        } else {
                            need_halo = true;
                        }
                    } else if (left_out) {
                        need_halo = true;
                    }
                }
            }
        }
    }

    if (need_halo) {
        tile_need_halo = 1u;
    }
    GroupMemoryBarrierWithGroupSync();

    // Full-grid tiles with at least one reflective pixel without a hit cooperatively cache the
    // 12x12 halo of traced distances, linear depths, and unit normals in groupshared memory.
    if (tile_need_halo != 0u) {
        int2 tile_base = int2(gid.xy) * 8 - 2;
        for (uint idx = corner; idx < 144u; idx += 64u) {
            uint ty = idx / 12u;
            uint tx = idx - ty * 12u;
            int2 at = tile_base + int2(tx, ty);
            float sh = 0.0;
            float sz = 0.0;
            float3 sn = 0.0;
            if (at.x >= 0 && at.y >= 0 && at.x < int(width) && at.y < int(height)) {
                uint po = owner_in[at];
                if (sent(po)) {
                    float d = hit_in[at].x;
                    bool gone = (hit & 2u) != 0 && d < 0.0;
                    if (gone || (isfinite(d) && d > 0.0 && d < 65504.0)) {
                        float oz = depth_scale / (depth_in[at] + depth_bias);
                        if (isfinite(oz) && oz > 0.0) {
                            float4 nt = normals_in[at];
                            if (any(nt.rgb)) {
                                float3 on = oct24(nt.gba);
                                float ol = dot(on, on);
                                if (ol > 1e-12) {
                                    sh = gone ? 65504.0 : d;
                                    sz = oz;
                                    sn = on * rsqrt(ol);
                                }
                            }
                        }
                    }
                }
            }
            sm_hit[ty * 12u + tx] = sh;
            sm_z[ty * 12u + tx] = sz;
            sm_n[ty * 12u + tx] = sn;
        }
        GroupMemoryBarrierWithGroupSync();
    }

    if (!in_bounds) {
        return;
    }
    if (is_unwritten) {
        albedo_out[id.xy] = float4(0.5, 0.5, 0.5, 1.0);
        specular_out[id.xy] = float4(0.0, 0.0, 0.0, 1.0);
        normals_out[id.xy] = float4(0.0, 0.0, 0.0, 0.0);
        hit_out[id.xy] = 65504.0;
        return;
    }

    if (need_halo) {
        const int2 offsets[24] = {
            int2(-1, 0), int2(1, 0), int2(0, -1), int2(0, 1),
            int2(-1, -1), int2(-1, 1), int2(1, -1), int2(1, 1),
            int2(-2, 0), int2(2, 0), int2(0, -2), int2(0, 2),
            int2(-2, -1), int2(-2, 1), int2(2, -1), int2(2, 1),
            int2(-1, -2), int2(1, -2), int2(-1, 2), int2(1, 2),
            int2(-2, -2), int2(-2, 2), int2(2, -2), int2(2, 2)
        };
        float best = 32.0;
        int2 local = int2(gtid.xy) + int2(2, 2);
        [loop]
        for (uint i = 0u; i < 24u; ++i) {
            if (i == 8u && hit_distance > 0.0) {
                break;
            }
            int2 at = local + offsets[i];
            float sh = sm_hit[at.y * 12u + at.x];
            if (!(sh > 0.0)) {
                continue;
            }
            float2 delta = float2(offsets[i]);
            float separation = dot(delta, delta);
            float oz = sm_z[at.y * 12u + at.x];
            if (separation >= best || abs(z - oz) > depth_tol * min(z, oz)) {
                continue;
            }
            if (dot(n, sm_n[at.y * 12u + at.x]) > 0.95) {
                hit_distance = sh;
                best = separation;
            }
        }
    } else if (hit_valid && !full && isfinite(z) && z > 0.0) {
        const int2 offsets[9] = {
            int2(0, 0),
            int2(-1, 0), int2(1, 0), int2(0, -1), int2(0, 1),
            int2(-1, -1), int2(-1, 1), int2(1, -1), int2(1, 1)
        };
        float best = 32.0;
        [loop]
        for (uint i = 0u; i < 9u; ++i) {
            int2 sample_pos = int2(id.xy / 2) + offsets[i];
            if (any(sample_pos < 0) || any(sample_pos >= int2(grid))) {
                continue;
            }
            float distance = hit_in[sample_pos].x;
            uint packed_owner = owner_in[sample_pos];
            uint2 owner = uint2(sample_pos * 2) + ((packed_owner >> uint2(24, 25)) & 1);
            bool traced = (packed_owner & 0x20000000) == 0;
            if (!traced || any(owner >= uint2(width, height))
                    || !isfinite(distance) || distance <= 0.0 || distance >= 65504.0) {
                continue;
            }
            float2 delta = float2(owner) - float2(id.xy);
            float separation = dot(delta, delta);
            float owner_z = depth_scale / (depth_in[owner] + depth_bias);
            if (separation >= best || !isfinite(owner_z) || owner_z <= 0.0
                    || abs(z - owner_z) > depth_tol * min(z, owner_z)) {
                continue;
            }
            float4 owner_texel = normals_in[owner];
            float3 owner_n = oct24(owner_texel.gba);
            float owner_length = dot(owner_n, owner_n);
            if (any(owner_texel.rgb) && owner_length > 1e-12 && dot(n, owner_n) > 0.95 * sqrt(owner_length)) {
                hit_distance = distance;
                best = separation;
                if (i == 0u) {
                    break;
                }
            }
        }
    }
    hit_out[id.xy] = hit_distance;
    float roughness = saturate(rough_in[id.xy].r);
    roughness = 1.0 - roughness;
    float3 x2 = specular * specular;
    specular = x2 * (2.0 - x2);
    specular = EnvBRDFApprox2(specular, roughness * roughness, n_dot_v);
    albedo_out[id.xy] = float4(albedo, 1.0);
    specular_out[id.xy] = float4(specular, 1.0);
    normals_out[id.xy] = float4(n, roughness);
}
