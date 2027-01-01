// A frame's depth as the camera of the frame before saw it. AMD's frame generation takes a place to have been as far away in the last frame as it
// is now; the road that comes out from under a car driving on is nearer by then than the car, so it was before it, for the library, and is drawn with
// the car's back on it. What stands still was where the two cameras say; what moved otherwise by its movement keeps its depth.
// A shadow under a car lies on the road and has the road's movement, but goes with the car: by that movement it is drawn once more behind it. So where
// the picture before does not fit by the road's movement, and does by that of what drives above the place or above and beside it, the place gets the
// latter.
// Compiled: dxc -T cs_6_0 -E main -Fo earlier_depth.dxil earlier_depth.hlsl
cbuffer Frame : register(b0) {
    row_major float4x4 to_earlier;
    // What was drawn, the part of the movements' texture that is used, and what makes pixels of that of a movement.
    uint2 size, vectors_size;
    float2 scale;
    // Of the two pictures; nought: there is none before.
    uint2 shown;
};
Texture2D<float> depth_in : register(t0);
Texture2D<float2> vectors : register(t1);
Texture2D<float4> picture : register(t2);
Texture2D<float4> before : register(t3);
RWTexture2D<float> depth_out : register(u0);
RWTexture2D<float2> vectors_out : register(u1);

float2 raw(float2 uv) {
    return vectors.Load(int3(uv * float2(vectors_size), 0));
}

// In pixels of what was drawn.
float2 moves(float2 v) {
    return v * scale / float2(vectors_size) * float2(size);
}

bool stands_still(float2 uv, float depth, out float was_depth) {
    float4 was = mul(float4(uv.x * 2 - 1, 1 - uv.y * 2, depth, 1), to_earlier);
    float2 stands = (was.xy / was.w * float2(0.5, -0.5) + 0.5 - uv) * float2(size);
    was_depth = saturate(was.z / was.w);
    // (The picture itself is moved by parts of a pixel, and a movement has few digits.)
    return was.w > 0 && distance(stands, moves(raw(uv))) <= 1 + 0.06 * length(stands);
}

float light(Texture2D<float4> from, float2 uv) {
    float3 c = max(from.Load(int3(clamp(uv, 0, 0.99999) * float2(shown), 0)).rgb, 0);
    float l = dot(c, float3(0.25, 0.5, 0.25));
    // (With more light than white has, too.)
    return l > 1 ? 2 - 1 / l : l;
}

// Whether the road at a place of the picture is much lighter than it was (1), much darker (-1) or neither: by its own movement there, for what is
// nearer goes further. A stripe's edge, seen a little aside, is neither: it has its light again two pixels on along the way.
int other_light(float2 uv) {
    float2 way = moves(raw(clamp(uv, 0, 0.99999)));
    float2 from = uv + way / float2(size);
    if (any(uv < 0) || any(uv >= 1) || any(from < 0) || any(from >= 1))
        return 0;
    float2 aside = way * 2 / max(length(way), 0.001) / float2(size);
    float now = 0;
    float3 was = 0;
    for (int b = -1; b <= 1; b += 2)
        for (int a = -1; a <= 1; a += 2) {
            float2 off = float2(a, b) * 2 / float2(size);
            now += light(picture, uv + off);
            was += float3(light(before, from + off), light(before, from + off - aside), light(before, from + off + aside));
        }
    return max(was.x, max(was.y, was.z)) <= 0.7 * now ? 1 : now <= 0.7 * min(was.x, min(was.y, was.z)) ? -1 : 0;
}

// How far the picture around a place is from the one before, moved by so many pixels.
float differs(float2 uv, float2 moved) {
    float all = 0;
    for (int y = -1; y <= 1; y++)
        for (int x = -1; x <= 1; x++) {
            float2 at = uv + float2(x, y) * 2 / float2(size);
            all += abs(light(picture, at) - light(before, at + moved / float2(size)));
        }
    return all / 9;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size))
        return;
    float depth = depth_in.Load(int3(id.xy, 0));
    float2 uv = (float2(id.xy) + 0.5) / float2(size);
    float was_depth;
    bool still = stands_still(uv, depth, was_depth);
    float2 vector_here = raw(uv);
    depth_out[id.xy] = still ? was_depth : depth;
    vectors_out[id.xy] = vector_here;
    float2 moved = moves(vector_here);
    // A shadow lies on the ground, a guard rail beside the car does not: one over the distance, which the depth is, is even over a plane, and over the
    // ground it grows downwards alone.
    int2 last = int2(size) - 1, here = int2(id.xy);
    float2 slope = float2(depth_in.Load(int3(min(here.x + 4, last.x), here.y, 0)) - depth_in.Load(int3(max(here.x - 4, 0), here.y, 0)),
                          depth_in.Load(int3(here.x, min(here.y + 4, last.y), 0)) - depth_in.Load(int3(here.x, max(here.y - 4, 0), 0)));
    if (slope.y <= 0 || abs(slope.x) > 0.35 * slope.y)
        return;
    if (!still || shown.x == 0 || length(moved) < 2)
        return;
    // (What was not on the picture before cannot be compared with it.)
    float2 from = uv + moved / float2(size);
    if (any(from < 0) || any(from >= 1))
        return;
    // A shadow comes or goes: one of the two is much darker. Stains of a road, its blur and the picture's darker rim are not that.
    // (A stripe of paint beside the car is as dark and as light, but keeps its light where the road goes: what ends and lands asks that, too.)
    // Or it ends within the way the road makes: what is still in it by both pictures is in it by the car's.
    float2 both = 0;
    float next = 0, midway = 0, here_before = 0, midway_before = 0;
    float2 half_way = uv + moved * 0.5 / float2(size);
    float2 on = uv - moved / float2(size);
    for (int b = -1; b <= 1; b += 2)
        for (int a = -1; a <= 1; a += 2) {
            float2 off = float2(a, b) * 2 / float2(size);
            both += float2(light(picture, uv + off), light(before, from + off));
            next += light(picture, on + off);
            midway += light(picture, half_way + off);
            here_before += light(before, uv + off);
            midway_before += light(before, half_way + off);
        }
    bool comes = other_light(uv) != 0;
    bool ends = max(both.x, here_before) <= 0.7 * next && other_light(on) > 0;
    bool lands = max(midway, midway_before) <= 0.7 * both.x && other_light(uv - moved * 0.5 / float2(size)) > 0;
    if (!comes && !ends && !lands)
        return;
    // (By the light there is: at night a little is much.)
    float road = max(differs(uv, moved), (ends || lands ? 0.64 : 0.1) * max(both.x, next) / 4);
    // What drives is above its shadow, or, where that is wider or falls to a side, above and beside it: up to a fifth of the picture.
    // The way up first, then further and further to both sides; what fits best counts.
    static const float LEANS[5] = { 0, -0.5, 0.5, -1, 1 };
    float best = 0.4 * road;
    for (int l = 0; l < 5; l++) {
        for (int i = 1; i <= 20; i++) {
            float2 up = uv - float2(LEANS[l] * float(size.y) / float(size.x), 1) * i * 0.01;
            if (up.y < 0 || up.x < 0 || up.x >= 1)
                break;
            float there = depth_in.Load(int3(up * float2(size), 0)), unused;
            if (stands_still(up, there, unused))
                continue;
            // (What is much nearer or further away throws no shadow here.)
            if (there < depth * 0.4 || there > depth * 1.6)
                break;
            float2 its = raw(up);
            float fits = differs(uv, moves(its));
            if (fits < best) {
                best = fits;
                depth_out[id.xy] = depth;
                vectors_out[id.xy] = its;
            }
            break;
        }
    }
}
