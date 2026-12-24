// How what is mirrored moves in the picture, for DLSS Ray Reconstruction (src/render/rr/motion.rs): from Darner.
//
//   dxc -T cs_6_0 -E main -Fo rr_motion.dxil rr_motion.hlsl
//
// The point a mirror shows lies as far behind its surface as the ray went; where that point was in the picture before is what moves. If the ray hit a
// thing that moved by itself, that is added, mirrored at the surface.
#define finite(x) isfinite(x)
cbuffer Constants : register(b0) {
    uint2 size;
    float2 motion_scale;
    float2 jitter;
    float depth_bias;
    float depth_scale;
    float2 projection_scale;
    float2 rough_range;
    row_major float4x4 clip_to_previous;
    row_major float3x4 world_to_view;
    float3 eye_step;
    // The texels of the hit words; 0: none, no reflected object's motion is read.
    uint hit_texels;
};
Texture2D<float> depth_in : register(t0);
Texture2D<float2> motion_in : register(t1);
Texture2D<float> hit_distance_in : register(t2);
Texture2D<float4> normal_in : register(t3);
RWTexture2D<float2> motion_out : register(u0);
static const float2 ndc_to_uv = float2(0.5, -0.5);

// `moved`: where the virtual point was at the upscaling before, from where it is, in view axes.
float2 virtual_motion(uint2 texel, float hardware_depth, float distance, float2 primary, float3 moved) {
    float2 ndc = ((float2(texel) + 0.5) / size - 0.5) / ndc_to_uv + jitter;
    // The inverse projection maps this clip point to a direction with world w = 0.
    float4 clip = float4(ndc, -depth_bias, 1.0);
    if (distance != 65504.0 && distance != asfloat(0x7f7fffff)) {
        if (!finite(distance) || distance <= 0.0 || distance >= 65504.0
                || !finite(hardware_depth) || hardware_depth < 0.0 || hardware_depth > 1.0) {
            return primary;
        }
        float primary_z = depth_scale / (hardware_depth + depth_bias);
        if (!finite(primary_z) || primary_z <= 0.0) {
            return primary;
        }
        float ray_length = length(float3(ndc / projection_scale, 1.0));
        float virtual_z = primary_z + distance / ray_length;
        clip = float4(ndc * virtual_z, depth_scale - depth_bias * virtual_z, virtual_z)
            + float4(moved.xy * projection_scale, moved.z * depth_bias, -moved.z);
    }
    float4 previous = mul(clip, clip_to_previous);
    if (!all(finite(previous)) || previous.w <= 1e-6) {
        return primary;
    }
    float2 delta = previous.xy / previous.w - ndc;
    float2 motion = delta * ndc_to_uv / motion_scale;
    return all(finite(motion)) ? motion : primary;
}

Texture2D<float> scene_depth_in : register(t4);
// Three words for each point: what the engine's rays hit.
ByteAddressBuffer hit_words : register(t0, space1);
// How many instances, then where each is now and was at the picture before (rr_objects.hlsl).
ByteAddressBuffer instance_pairs : register(t1, space1);

// The step of the mirror image of the point the texel's reflection ray hit, back to the upscaling
// before, in view axes: the hit instance's own motion, mirrored at the reflecting surface (after
// RTXPT, Rtxpt/Shaders/PathTracer/PathTracerDenoisingLayersHandleHit.hlsli:275-291). Zero where
// the instance rests, behind glass, and where there is no hit.
float3 reflected_object_motion(uint2 texel, float hardware_depth, float distance, float3 world_normal) {
    if (hit_texels == 0 || !(distance > 0.0) || distance >= 65504.0
            || scene_depth_in.Load(int3(texel, 0)) != hardware_depth) {
        return 0.0;
    }
    // (Each read lies inside its buffer whatever the compiler does with the tests around it: the
    // pairs hold 32768 instances.)
    uint3 hit = hit_words.Load3(12 * min(texel.y * size.x + texel.x, max(hit_texels, 1) - 1));
    uint instance = hit.y >> 17;
    if ((hit.z & 0xa0000000) != 0x80000000 || instance >= instance_pairs.Load(0)) {
        return 0.0;
    }
    float z = depth_scale / (hardware_depth + depth_bias);
    float3x3 to_view = (float3x3)world_to_view;
    float3 normal = mul(world_normal, to_view);
    float squared = dot(normal, normal);
    if (!finite(z) || z <= 0.0 || !(squared > 0.5)) {
        return 0.0;
    }
    normal /= sqrt(squared);
    float2 ndc = ((float2(texel) + 0.5) / size - 0.5) / ndc_to_uv + jitter;
    float3 surface = float3(ndc * z / projection_scale, -z);
    float3 ray = normalize(surface);
    if (dot(ray, normal) >= 0.0) {
        return 0.0;
    }
    // The hit, from the eye in world axes: the space of the top level's instances.
    float3 at = mul(to_view, surface + reflect(ray, normal) * distance);
    uint pair = 16 + 96 * instance;
    float4 now[3], before[3];
    for (uint r = 0; r < 3; ++r) {
        now[r] = asfloat(instance_pairs.Load4(pair + 16 * r));
        before[r] = asfloat(instance_pairs.Load4(pair + 48 + 16 * r));
    }
    float3 offset = at - float3(now[0].w, now[1].w, now[2].w);
    float3 c0 = cross(now[1].xyz, now[2].xyz);
    float volume = dot(now[0].xyz, c0);
    if (!(abs(volume) > 1e-12)) {
        return 0.0;
    }
    float3 local = (c0 * offset.x + cross(now[2].xyz, now[0].xyz) * offset.y + cross(now[0].xyz, now[1].xyz) * offset.z) / volume;
    float3 was = float3(dot(before[0].xyz, local) + before[0].w, dot(before[1].xyz, local) + before[1].w,
        dot(before[2].xyz, local) + before[2].w);
    float3 shift = was - at + eye_step;
    float reach = length(shift);
    if (!(reach > 1e-4 * (1.0 + length(at))) || reach > 4.0) {
        return 0.0;
    }
    float3 seen = mul(shift, to_view);
    return seen - 2.0 * normal * dot(normal, seen);
}

groupshared uint tile_has_specular;
groupshared float sm_d[144];
groupshared float sm_z[144];
groupshared float3 sm_n[144];

// The mean distance of the 5x5 neighbours on the same surface (depth within 2 %, normals within
// 25 degrees), after RTXPT's DenoiseSpecHitT (Rtxpt/ProcessingPasses/DenoisingGuidesBaker.hlsl:61-125):
// one sampled ray per pixel gives each pixel its own distance, and the vectors made from them
// differ from pixel to pixel. A pixel without a distance takes the neighbours' mean. The far value
// wins where most neighbours have it.
float neighbourhood_distance(uint2 texel, uint2 local, float hardware_depth, float3 n, float distance) {
    float z = depth_scale / (hardware_depth + depth_bias);
    float nn = dot(n, n);
    if (!finite(z) || z <= 0.0 || nn < 0.5) {
        return distance;
    }
    float3 view_n = mul(n, (float3x3)world_to_view);
    float2 ndc = ((float2(texel) + 0.5) / size - 0.5) / ndc_to_uv + jitter;
    float3 view_ray = normalize(float3(ndc * z / projection_scale, -z));
    float n_dot_v = abs(dot(view_n, view_ray)) * rsqrt(max(dot(view_n, view_n), 1e-6));
    float depth_tol = (0.02 / max(n_dot_v, 0.15)) * z;
    float sum = 0.0;
    uint count = 0;
    uint far = 0;
    for (int dy = -2; dy <= 2; ++dy) {
        for (int dx = -2; dx <= 2; ++dx) {
            uint lx = uint(int(local.x) + dx);
            uint ly = uint(int(local.y) + dy);
            float d = sm_d[ly * 12u + lx];
            if (!(d > 0.05)) {
                continue;
            }
            float zq = sm_z[ly * 12u + lx];
            float3 nq = sm_n[ly * 12u + lx];
            if (!finite(zq) || abs(zq - z) > depth_tol || dot(n, nq) < 0.9 * sqrt(nn * dot(nq, nq))) {
                continue;
            }
            if (d >= 65504.0) {
                ++far;
            } else {
                sum += d;
                ++count;
            }
        }
    }
    if (far > count) {
        return 65504.0;
    }
    return count > 0 ? sum / count : distance;
}

[numthreads(8, 8, 1)]
void main(uint3 gid : SV_GroupID, uint3 gtid : SV_GroupThreadID, uint3 id : SV_DispatchThreadID) {
    uint flat = gtid.y * 8u + gtid.x;
    if (flat == 0u) {
        tile_has_specular = 0u;
    }
    GroupMemoryBarrierWithGroupSync();

    bool in_bounds = all(id.xy < size);
    float2 surface_mv = 0.0;
    float depth = 0.0;
    float4 normal = 0.0;
    float surface = 1.0;
    if (in_bounds) {
        float2 primary = motion_in.Load(int3(id.xy, 0));
        primary = all(finite(primary)) ? primary : 0.0;
        depth = depth_in.Load(int3(id.xy, 0));
        float scene_depth = scene_depth_in.Load(int3(id.xy, 0));
        bool is_glass = scene_depth != depth;
        // On glass, `primary` is the room behind the pane; reproject the pane itself as the surface fallback.
        surface_mv = is_glass ? virtual_motion(id.xy, depth, 1e-4, primary, 0.0) : primary;
        normal = normal_in.Load(int3(id.xy, 0));
        // Roughness from rough_range.x to rough_range.y moves from the virtual-point motion to the
        // surface motion.
        surface = rough_range.y > rough_range.x
            ? saturate((normal.w - rough_range.x) / (rough_range.y - rough_range.x)) : (normal.w >= rough_range.x ? 1.0 : 0.0);
        if (surface < 1.0) {
            tile_has_specular = 1u;
        }
    }
    GroupMemoryBarrierWithGroupSync();

    // Matte and sky 8x8 tiles skip the 12x12 hit-distance/depth/normal halo load completely.
    if (tile_has_specular == 0u) {
        if (in_bounds) {
            motion_out[id.xy] = surface_mv;
        }
        return;
    }

    int2 tile_base = int2(gid.xy) * 8 - 2;
    for (uint idx = flat; idx < 144u; idx += 64u) {
        uint ty = idx / 12u;
        uint tx = idx - ty * 12u;
        int2 at = tile_base + int2(tx, ty);
        if (at.x >= 0 && at.y >= 0 && at.x < int(size.x) && at.y < int(size.y)) {
            float d = hit_distance_in.Load(int3(at, 0));
            sm_d[ty * 12u + tx] = d;
            if (d > 0.05) {
                sm_z[ty * 12u + tx] = depth_scale / (depth_in.Load(int3(at, 0)) + depth_bias);
                sm_n[ty * 12u + tx] = normal_in.Load(int3(at, 0)).xyz;
            } else {
                sm_z[ty * 12u + tx] = 0.0;
                sm_n[ty * 12u + tx] = 0.0;
            }
        } else {
            sm_d[ty * 12u + tx] = 0.0;
            sm_z[ty * 12u + tx] = 0.0;
            sm_n[ty * 12u + tx] = 0.0;
        }
    }
    GroupMemoryBarrierWithGroupSync();

    if (!in_bounds) {
        return;
    }
    if (!(surface < 1.0)) {
        motion_out[id.xy] = surface_mv;
        return;
    }
    float distance = sm_d[(gtid.y + 2u) * 12u + (gtid.x + 2u)];
    distance = neighbourhood_distance(id.xy, gtid.xy + uint2(2, 2), depth, normal.xyz, distance);
    float3 moved = reflected_object_motion(id.xy, depth, distance, normal.xyz);
    motion_out[id.xy] = lerp(virtual_motion(id.xy, depth, distance, surface_mv, moved), surface_mv, surface);
}
