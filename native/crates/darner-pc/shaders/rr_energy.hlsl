// The light of traced reflections as bright as the engine makes it, for each point's own ray of this picture (src/render/rr/energy.rs): from Darner.
//
//   dxc -T cs_6_0 -E main -Fo rr_energy.dxil rr_energy.hlsl
//
// The engine presses its samples together with x / (1 + s * Y(x)), takes their mean and spreads it again: a mean in which bright samples weigh
// less. DLSS would take the plain one of the samples themselves, which is brighter. So each sample is scaled by its weight among its neighbours,
// first in a small group of them (s1), then that group's mean in a window (s2).
cbuffer Constants : register(b0) {
    // Of the frame's constants, and how many neighbours the engine takes.
    float s1_const;
    float s2_const;
    float spatial_taps;
    // How the material's view puts its four numbers.
    uint mapping;
    // The engine's two scales, if no memory of the card's has them.
    float in_scale_const;
    float out_scale_const;
    uint scales_const;
};
Texture2D<float4> samples : register(t0);
Texture2D<uint> rays : register(t1);
Texture2D<float4> material_in : register(t2);
Texture2D<float4> exposure : register(t3);
ByteAddressBuffer scales : register(t0, space1);
RWTexture2D<uint> lit : register(u0);

static const uint win_radius = 4;
static const float max_rough_diff = 0.1;

float4 material(uint2 at) {
    float4 m = material_in[at];
    float from[6] = { m.x, m.y, m.z, m.w, 0.0, 1.0 };
    return float4(from[min(mapping & 7u, 5u)], from[min((mapping >> 3) & 7u, 5u)], from[min((mapping >> 6) & 7u, 5u)], from[min((mapping >> 9) & 7u, 5u)]);
}

static const float3 LUMA = float3(0.2125, 0.7154, 0.0721);

groupshared float2 tile_yr[1024];
groupshared uint tile_n[1024];
groupshared float w2_tile[576];
groupshared float w1m_tile[256];
groupshared uint tile_has_traced;

uint hash_u32(uint x) {
    x ^= x >> 16;
    x *= 0x7feb352du;
    x ^= x >> 15;
    x *= 0x846ca68bu;
    x ^= x >> 16;
    return x;
}

float3 decode_normal(uint p) {
    float2 o = float2(p & 0xfffu, (p >> 12) & 0xfffu) * (2.0 / 4095.0) - 1.0;
    float z = 1.0 - abs(o.x) - abs(o.y);
    float t = saturate(-z);
    o.x += (o.x >= 0.0) ? -t : t;
    o.y += (o.y >= 0.0) ? -t : t;
    return normalize(float3(o.x, o.y, z));
}

// A direction in three signed numbers of 10 bits.
uint pack_n10(float3 n) {
    int3 q = int3(round(clamp(n, -1.0, 1.0) * 511.0));
    return (uint(q.x) & 1023u) | ((uint(q.y) & 1023u) << 10) | ((uint(q.z) & 1023u) << 20);
}

int3 unpack_n10(uint p) {
    return int3(int(p << 22) >> 22, int(p << 12) >> 22, int(p << 2) >> 22);
}

// 0.9 * 511 * 511.
static const int NORMAL_DOT_MIN = 235009;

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

// Whether a ray of this picture is behind it: there is one, and it is not one the engine left out for its budget (bits 31 and 29).
bool traced(uint word) {
    return word != 0xffffffffu && (word & 0xa0000000u) != 0xa0000000u;
}

[numthreads(16, 16, 1)]
void main(uint3 gid : SV_GroupID, uint3 gtid : SV_GroupThreadID, uint3 dtid : SV_DispatchThreadID) {
    uint width, height;
    lit.GetDimensions(width, height);
    int2 dims = int2(width, height);
    int2 base = int2(gid.xy) * 16 - 8;

    float in_scale = in_scale_const;
    float out_scale = out_scale_const;
    if (scales_const == 0u) {
        in_scale = asfloat(scales.Load(0u));
        out_scale = asfloat(scales.Load(4u));
    }
    float exp_v = exposure[uint2(0, 0)].r;
    bool valid_params = isfinite(exp_v) && exp_v > 0.0
        && isfinite(in_scale) && in_scale > 0.0
        && isfinite(out_scale) && out_scale > 0.0
        && isfinite(s1_const) && s1_const >= 0.0
        && isfinite(s2_const) && s2_const > 0.0
        // (Each may be a number and their product none, which every point would then be.)
        && isfinite(in_scale * out_scale) && isfinite(s1_const * in_scale * exp_v) && isfinite(s2_const * in_scale * exp_v);
    float s1 = valid_params ? max(s1_const * in_scale * exp_v, 0.0) : 0.0;
    float s2 = valid_params ? max(s2_const * in_scale * exp_v, 0.0) : 0.0;
    float out_mul = valid_params ? (in_scale * out_scale) : 1.0;
    uint group_size = (isfinite(spatial_taps) && spatial_taps >= 1.0)
        ? (1u + min(uint(round(spatial_taps)), 24u))
        : 3u;

    uint tid = gtid.y * 16u + gtid.x;
    if (tid == 0u) {
        tile_has_traced = 0u;
    }
    GroupMemoryBarrierWithGroupSync();

    // 32 x 32 points: how bright and rough they are, and which way they face. Moved by 8, so that the first one of a thread is its own.
    float3 own_rgb = 0.0;
    [unroll]
    for (uint oy = 0; oy < 32; oy += 16) {
        [unroll]
        for (uint ox = 0; ox < 32; ox += 16) {
            uint lx = (gtid.x + 8u + ox) & 31u;
            uint ly = (gtid.y + 8u + oy) & 31u;
            int2 coord = base + int2(lx, ly);
            bool inside = coord.x >= 0 && coord.y >= 0 && coord.x < dims.x && coord.y < dims.y;
            float2 yr = float2(0.0, -1.0);
            uint npack = 0u;
            if (inside) {
                if (traced(rays[uint2(coord)])) {
                    float3 c = samples[uint2(coord)].rgb;
                    c = select(isfinite(c), max(c, 0.0), 0.0);
                    if (ox == 0u && oy == 0u) {
                        own_rgb = c;
                        tile_has_traced = 1u;
                    }
                    float4 mat = material(uint2(coord));
                    uint3 b = uint3(saturate(mat.rgb) * 255.0 + 0.5);
                    yr = float2(dot(c, LUMA), mat.a);
                    npack = pack_n10(decode_normal(b.r | (b.g << 8) | (b.b << 16)));
                }
            }
            tile_yr[ly * 32u + lx] = yr;
            tile_n[ly * 32u + lx] = npack;
        }
    }
    GroupMemoryBarrierWithGroupSync();

    // (Nothing traced here: the engine's stays.)
    if (tile_has_traced == 0u) {
        return;
    }

    // The second weight of the 24 x 24 in the middle, and the mean of the first for our own 16 x 16.
    for (uint idx = tid; idx < 576u; idx += 256u) {
        uint wy = idx / 24u;
        uint wx = idx - wy * 24u;
        uint lx = wx + 4u;
        uint ly = wy + 4u;
        float2 yr0 = tile_yr[ly * 32u + lx];
        if (yr0.y < 0.0) {
            w2_tile[wy * 24u + wx] = -1.0;
            continue;
        }
        float y0 = yr0.x;
        float r0 = yr0.y;
        int3 n0 = unpack_n10(tile_n[ly * 32u + lx]);
        float w1_0 = 1.0 / (1.0 + s1 * y0);
        float sum_wy = w1_0 * y0;
        float sum_w1 = w1_0;
        uint cnt = 1u;

        int2 gpos = base + int2(lx, ly);
        uint h0 = hash_u32(uint(gpos.x) * 1973u ^ uint(gpos.y) * 9277u ^ 17u);
        uint start = h0 % 81u;
        uint stride = 11u + 3u * ((h0 >> 8) & 15u);

        for (uint step = 0u; step < 81u && cnt < group_size; ++step) {
            uint k = (start + step * stride) % 81u;
            if (k == 40u)
                continue;
            int dy = int(k / 9u) - 4;
            int dx = int(k % 9u) - 4;
            uint nx = uint(int(lx) + dx);
            uint ny = uint(int(ly) + dy);
            float2 yrn = tile_yr[ny * 32u + nx];
            if (yrn.y < 0.0 || abs(yrn.y - r0) > max_rough_diff)
                continue;
            if (dot(unpack_n10(tile_n[ny * 32u + nx]), n0) < NORMAL_DOT_MIN)
                continue;
            float w1n = 1.0 / (1.0 + s1 * yrn.x);
            sum_wy += w1n * yrn.x;
            sum_w1 += w1n;
            cnt += 1u;
        }
        float a = sum_wy / sum_w1;
        w2_tile[wy * 24u + wx] = 1.0 / (1.0 + s2 * a);
        if (wx >= 4u && wx < 20u && wy >= 4u && wy < 20u) {
            w1m_tile[(wy - 4u) * 16u + (wx - 4u)] = sum_w1 / float(cnt);
        }
    }
    GroupMemoryBarrierWithGroupSync();

    // The mean of the second over the window, and the point's own sample by its weights.
    if (!valid_params || dtid.x >= width || dtid.y >= height)
        return;
    uint lx = gtid.x + 8u;
    uint ly = gtid.y + 8u;
    uint wx = gtid.x + 4u;
    uint wy = gtid.y + 4u;
    float2 yr0 = tile_yr[ly * 32u + lx];
    if (yr0.y < 0.0) {
        return;
    }
    float y0 = yr0.x;
    float r0 = yr0.y;
    int3 n0 = unpack_n10(tile_n[ly * 32u + lx]);
    int wr = int(min(win_radius, 4u));
    float sum_w2 = 0.0;
    float cnt_w2 = 0.0;
    for (int dy = -wr; dy <= wr; ++dy) {
        for (int dx = -wr; dx <= wr; ++dx) {
            float w2n = w2_tile[(uint(int(wy) + dy)) * 24u + (uint(int(wx) + dx))];
            if (w2n <= 0.0)
                continue;
            uint nx = uint(int(lx) + dx);
            uint ny = uint(int(ly) + dy);
            if (abs(tile_yr[ny * 32u + nx].y - r0) > max_rough_diff)
                continue;
            if (dot(unpack_n10(tile_n[ny * 32u + nx]), n0) < NORMAL_DOT_MIN)
                continue;
            sum_w2 += w2n;
            cnt_w2 += 1.0;
        }
    }
    float w1_0 = 1.0 / (1.0 + s1 * y0);
    float w1_m = w1m_tile[gtid.y * 16u + gtid.x];
    float w2_0 = w2_tile[wy * 24u + wx];
    float w2_m = cnt_w2 > 0.0 ? (sum_w2 / cnt_w2) : w2_0;
    float factor = (w1_0 / w1_m) * (w2_0 / w2_m) * out_mul;
    lit[dtid.xy] = packed(own_rgb * factor);
}
