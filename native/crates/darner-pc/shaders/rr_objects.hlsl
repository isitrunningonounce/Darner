// Where each thing of the traced scene is and was at the picture before, for rr_motion.hlsl (src/render/rr/objects.rs): from Darner.
//
//   dxc -T cs_6_0 -E take -Fo rr_objects_take.dxil rr_objects.hlsl
//
// and the same for ask, pair, reset and keep.
cbuffer Constants : register(b0) {
    float3 eye_step;
    uint count_or_history;
};
ByteAddressBuffer built : register(t0, space1);
RWByteAddressBuffer now : register(u0, space1);
RWByteAddressBuffer before : register(u1, space1);
RWByteAddressBuffer pairs : register(u2, space1);
static const uint MOST = 32767;
static const int NEAR = 4;
// An instance that moved farther between two upscalings is another one.
static const float REACH = 4.0;
static const uint HASH_BUCKETS = 65536;
static const uint HASH_MASK = HASH_BUCKETS - 1;
static const uint TAKERS = 16 + 96 * 32768;
static const uint ASKED = TAKERS + 4 * 32768;
static const uint NEXT = ASKED + 4 * 32768;
static const uint HEADS = NEXT + 4 * 32768;

uint blas_bucket(uint2 blas) {
    uint h = blas.x ^ (blas.y * 0x9e3779b9u);
    h ^= h >> 16;
    h *= 0x7feb352du;
    h ^= h >> 15;
    return h & HASH_MASK;
}

// A build of the traced top level: its instances as the host builds them.
[numthreads(64, 1, 1)]
void take(uint3 id : SV_DispatchThreadID) {
    uint count = min(count_or_history, MOST);
    if (id.x == 0) {
        now.Store2(0, uint2(count, now.Load(4) + 1));
    }
    if (id.x >= count) {
        return;
    }
    // (Read inside the build's instances whatever the compiler does with the test above.)
    uint from = 64 * min(id.x, count - 1);
    for (uint part = 0; part < 64; part += 16) {
        now.Store4(16 + 64 * id.x + part, built.Load4(from + part));
    }
}

float distance_to(uint2 blas, float3 at, uint other) {
    uint4 name = before.Load4(16 + 64 * other + 48);
    if (any(name.zw != blas)) {
        return REACH;
    }
    float3 was = float3(asfloat(before.Load(16 + 64 * other + 12)), asfloat(before.Load(16 + 64 * other + 28)),
        asfloat(before.Load(16 + 64 * other + 44)));
    return length(at - was - eye_step);
}

// Each instance asks for the instance of its bottom level that was nearest to it at the upscaling
// before. An instance of the upscaling before goes to the nearest that asks for it.
[numthreads(64, 1, 1)]
void ask(uint3 id : SV_DispatchThreadID) {
    uint2 head = now.Load2(0);
    uint2 old = before.Load2(0);
    if (id.x >= min(head.x, MOST)) {
        return;
    }
    uint at = 16 + 64 * id.x;
    uint2 blas = now.Load4(at + 48).zw;
    float3 place = float3(asfloat(now.Load(at + 12)), asfloat(now.Load(at + 28)), asfloat(now.Load(at + 44)));
    float best = REACH;
    uint found = MOST;
    if (count_or_history != 0 && old.y != head.y && any(blas != 0)) {
        uint last = min(old.x, MOST);
        int first = max(0, int(id.x) - NEAR);
        int end = min(int(last), int(id.x) + NEAR + 1);
        for (int near = first; near < end; ++near) {
            float d = distance_to(blas, place, near);
            if (d < best) {
                best = d;
                found = near;
            }
        }
        // (An instance at rest is found beside its own index; one that moved or shifted is
        // looked up in the hash bucket of its bottom-level address.)
        if (best > 0.002) {
            uint entry = pairs.Load(HEADS + 4 * blas_bucket(blas));
            for (uint step = 0; step < 512 && entry != 0; ++step) {
                uint other = entry - 1;
                float d = distance_to(blas, place, other);
                if (d < best) {
                    best = d;
                    found = other;
                }
                entry = pairs.Load(NEXT + 4 * other);
            }
        }
    }
    uint millimetres = uint(best * 1000.0);
    pairs.Store(ASKED + 4 * id.x, (millimetres << 15) | found);
    if (found != MOST) {
        uint ignored;
        pairs.InterlockedMin(TAKERS + 4 * found, (millimetres << 15) | id.x, ignored);
    }
}

// Each instance with the transform of its partner; without one, as an instance at rest.
[numthreads(64, 1, 1)]
void pair(uint3 id : SV_DispatchThreadID) {
    uint count = min(now.Load(0), MOST);
    if (id.x == 0) {
        pairs.Store(0, count);
    }
    if (id.x >= count) {
        return;
    }
    uint at = 16 + 64 * id.x;
    float4 rows[3] = { asfloat(now.Load4(at)), asfloat(now.Load4(at + 16)), asfloat(now.Load4(at + 32)) };
    uint asked = pairs.Load(ASKED + 4 * id.x);
    uint found = asked & MOST;
    if (found != MOST && (pairs.Load(TAKERS + 4 * found) & MOST) != id.x) {
        found = MOST;
    }
    uint out_at = 16 + 96 * id.x;
    for (uint r = 0; r < 3; ++r) {
        pairs.Store4(out_at + 16 * r, asuint(rows[r]));
        // (Both sides of the choice are read: the read is of an instance there is.)
        float4 was = asfloat(before.Load4(16 + 64 * (found != MOST ? found : id.x) + 16 * r));
        if (found == MOST) {
            was = float4(rows[r].xyz, rows[r].w - eye_step[r]);
        }
        pairs.Store4(out_at + 48 + 16 * r, asuint(was));
    }
}

// Clears the hash buckets and partner claims ahead of `keep`.
[numthreads(64, 1, 1)]
void reset(uint3 id : SV_DispatchThreadID) {
    if (id.x < HASH_BUCKETS / 4) {
        pairs.Store4(HEADS + 16 * id.x, uint4(0, 0, 0, 0));
    }
    if (id.x < (MOST + 1) / 4) {
        pairs.Store4(TAKERS + 16 * id.x, uint4(0xffffffff, 0xffffffff, 0xffffffff, 0xffffffff));
    }
}

// The instances of this upscaling, for the next one, indexed by bottom-level address.
[numthreads(64, 1, 1)]
void keep(uint3 id : SV_DispatchThreadID) {
    uint2 head = now.Load2(0);
    if (id.x == 0) {
        before.Store2(0, head);
    }
    if (id.x >= min(head.x, MOST)) {
        return;
    }
    uint at = 16 + 64 * id.x;
    for (uint part = 0; part < 64; part += 16) {
        before.Store4(at + part, now.Load4(at + part));
    }
    uint2 blas = now.Load4(at + 48).zw;
    if (any(blas != 0)) {
        uint prev;
        pairs.InterlockedExchange(HEADS + 4 * blas_bucket(blas), id.x + 1, prev);
        pairs.Store(NEXT + 4 * id.x, prev);
    }
}
