// Whether what an earlier frame saw is the surface that is seen now: for the sun's far shadows, traced where its maps end
// (17829ac71aab4e8d, a1b20bc47e3c9597, e8c962358d862e3f, afeea48bbb9913ad), with DARNER_SAME_SURFACE.
//
// The title takes an earlier point's light where that point lies within so many pixels of this one, and does not count how far
// apart they are along the sun's direction. A wall in the shade so took the light of the leaves many metres in front of it, and
// where no point would do, that of the nearest ray, whichever surface it had started from; beside leaves this counted as an
// earlier point in the next frame, and stayed for as long as the view rested. The wall shone white between the leaves.
//
// Here the point also has to lie in the plane of the surface. (Its depth alone says too little: along a wall seen at a slant
// it changes from pixel to pixel.) Leaves use the distance in any direction.

struct Surface
{
    float3 normal;
    float away;     // from the camera
    bool leaf;
};

// `packed` is a texel of the title's picture of normals: twice 12 bits in its last three bytes, an octahedron's.
Surface surface_at(float4 packed, float away, bool leaf)
{
    uint3 b = uint3(packed.yzw * 255.0f);
    uint low = b.y << 8u | b.x;
    float2 n = float2(low & 4095u, (b.z << 16u | low) >> 12u & 4095u) * 0.0004884005174972116947174072265625f - 1.0f;
    float z = 1.0f - abs(n.x) - abs(n.y);
    float fold = max(-z, 0.0f);
    n += float2(n.x >= 0.0f ? -fold : fold, n.y >= 0.0f ? -fold : fold);
    Surface s;
    s.normal = normalize(float3(n, z));
    s.away = abs(away);
    s.leaf = leaf;
    return s;
}

// `apart`: from this surface's point to the earlier one.
bool lies_on(Surface s, float3 apart)
{
    return s.leaf ? length(apart) < 0.08f * s.away : abs(dot(apart, s.normal)) < 0.02f * s.away;
}

// The same for the two programs that blend those texels, of half the picture's size, into the sun's shadow in tiles
// (191ecaed66eea3b1, ab5455fc6abb804f). A pixel takes the mean light of those of four texels around it that lie at its own
// distance. Where none does, the title takes the texel at its place, whatever that shows: between leaves, a leaf's.
// Here it then looks further, and counts little of a texel whose light is still a neighbour's ray (it is the mean of no frame).

// `texel`: the light in bits 0 to 7, the frames it is the mean of in bits 8 to 11.
float settled(uint texel)
{
    return (texel & 0xf00u) != 0u ? 1.0f : 0.015625f;
}

// The mean light of the texels within two of pixel `at` that lie at its distance `away`; `otherwise` where there are none.
float light_beside(Texture2D<float4> depths, Texture2D<uint4> lights, uint2 at, uint2 active_size, float away, float otherwise)
{
    // Dynamic resolution may leave old texels beyond the active picture.
    int2 active_texels = int2((active_size + 1u) >> 1u);
    float sum = 0.0f, all = 0.0f;
    for (int y = -2; y <= 2; y++)
    {
        for (int x = -2; x <= 2; x++)
        {
            int3 q = int3(int2(at >> 1u) + int2(x, y), 0);
            if (any(q.xy < 0) || any(q.xy >= active_texels)) continue;
            uint texel = lights.Load(q).x;
            float light = float(texel & 0xffu) / 255.0f;
            float w = abs(away / abs(depths.Load(q).x) - 1.0f) < 0.075f ? settled(texel) : 0.0f;
            sum += w * light * light;
            all += w;
        }
    }
    return all > 0.0f ? sum / all : otherwise;
}
