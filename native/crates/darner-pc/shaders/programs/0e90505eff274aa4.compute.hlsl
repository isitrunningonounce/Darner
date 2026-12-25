// 0e90505eff274aa4, compute: the projected decals' classifier. One group per tile of 8 x 8 pixels. A tile in which every
// pixel that can take a decal has the same key (its object's decal list and mask) goes to the front of the list of tiles,
// and the next program takes one mask for all of it; a tile with more than one key goes to the back, pixel by pixel.
//
// The console runs the group as one wave of 64. The translation compares each pixel with the first of its own wave, so on a
// card with waves of 32 a tile whose upper four rows are one object and whose lower four are another counted as one: the
// whole tile then took the first object's decals (squares of 8 x 8 without a stain). Here all 64 leave the lowest and the
// highest key in group memory, whatever the size of a wave: where these two are the same there is one key.
//
// (And no loop over the 64: with a form that had one, the compiler of one driver took minutes and all of the PC's memory
// before it gave up.)
//
// This is the form with its views, constants and raw buffers at the registers the native renderer's packs bind.
cbuffer UserData : register(b0, space0) { uint4 ud[2]; };
cbuffer Root : register(b128, space1) { uint4 root[4096]; };
ByteAddressBuffer list_of : register(t0, space2);
ByteAddressBuffer instances : register(t1, space2);
Texture2D<uint4> visibility : register(t2, space2);
RWByteAddressBuffer objects : register(u0, space2);
RWByteAddressBuffer tiles : register(u1, space2);
RWByteAddressBuffer groups_a : register(u2, space2);
RWByteAddressBuffer groups_b : register(u3, space2);

static const uint MAX_BYTE = 2147483584u;

groupshared uint lowest;
groupshared uint highest;

// How many bytes a raw view begins before the console's: two bits each in the user data.
uint early(uint bit) { return (ud[1].z >> bit) & 12u; }
uint at(uint off, uint begins) { return min(max(off, off + begins), MAX_BYTE); }

[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint t : SV_GroupIndex) {
    if (t == 0u) {
        lowest = 0xffffffffu;
        highest = 0u;
    }
    GroupMemoryBarrierWithGroupSync();
    uint2 size = root[0].xy;
    uint2 pixel = group.xy * 8u + uint2(t & 7u, t >> 3u);
    if (all(pixel < size)) {
        uint vis = visibility.Load(int3(pixel, 0)).y;
        if (vis != 0u) {
            uint object = instances.Load((vis >> 16u) * 48u + 32u + early(26u)) & 0xffffu;
            uint flags = objects.Load(at(((vis & 0xffffu) - 1u) * 12u + 8u, early(24u)));
            uint2 field = root[1].xy;
            uint kind = (flags & field.x) >> (firstbitlow(field.x) & 31u);
            uint more = (flags & field.y) >> (firstbitlow(field.y) & 31u);
            uint decals = list_of.Load(object * 8u + early(28u));
            uint key = decals | (kind << 16u) | (more << 24u);
            if (object != 0u && kind < 64u && decals != 0xffffffffu) {
                InterlockedMin(lowest, key);
                InterlockedMax(highest, key);
            }
        }
    }
    GroupMemoryBarrierWithGroupSync();
    // (Nobody takes any: both are as they were at first.)
    if (t != 0u || lowest > highest) return;

    bool one = lowest == highest;
    uint counter = one ? 0u : 32u, slot, unused;
    groups_a.InterlockedAdd(counter + early(20u), 1u, slot);
    groups_b.InterlockedAdd(counter + early(18u), 1u, unused);
    uint place = one ? slot : root[0].z * root[0].w - 1u - slot;
    tiles.Store(at(place << 2u, early(22u)), (group.y << 16u) | (group.x & 0xffffu));
}
