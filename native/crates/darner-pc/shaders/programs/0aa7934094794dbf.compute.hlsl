// The program that works out animation graphs (CS_FormulaOperation): expressions of 16-bit floats, in rounds
// that read what the rounds before wrote. Used on AMD cards under Wine and Proton alone (`src/render/renewed.rs`,
// `ROUNDS_ON_RADV`); every other PC keeps the translation.
//
// By iws322112 (LarpCity #183) and lanjak (LarpCity #5459), brought on by lucasreis1 (vodka-rdna #51) and
// m0rsec (VODKA #1192), GPL-3.0-or-later. What they found: under vkd3d-proton's descriptor heaps RADV can read
// old values from the typed view between two rounds. So the first 4096 words of the workspace are kept in group
// memory too, where each round sees what the one before wrote. Words behind those are read from the view as
// before. The console's program and the translation have a barrier for both kinds of memory at each round.
//
// Found here since: on WARP the translation reads old values between rounds too, where one thread enters the loop
// that copies the inputs and its neighbour does not. It is right there without the limit of that loop's turns, by
// which a thread can leave the program from inside it. This program has no such way out, and is right with or
// without group memory. Whether RADV's old values have the same cause is not known.
//
// Darner's: the bindings of the native renderer's packs, and arithmetic and ends of loops as the translation has
// them. Made as `renewed.rs` says.
#include "view_heap_layout.hlsli"

cbuffer UserData : register(b0, space0) { uint4 user[2]; }
ByteAddressBuffer tables : register(t252, space1);

// The view at an entry of the table (user-data dword 4). The upper bits of a list's word are no part of the slot.
uint descriptor(uint entry) {
    return min(tables.Load(((user[1].x >> 5) + entry) * 4) & 0x0fffffffu, NULL_SLOT);
}

// The renderer binds the constants of entry 7 at a register.
cbuffer Constants : register(b128, space1) { uint4 constantRows[2]; }
void readConstants(out uint4 offsets, out uint4 entry) {
    offsets = constantRows[0];
    entry = constantRows[1];
}

float roundHalf(float x) { return f16tof32(f32tof16(x)); }

// One operation on halves, as their bits.
uint evaluate(uint opcode, uint a, uint b) {
    float x = f16tof32(a);
    float y = f16tof32(b);
    switch (opcode) {
    case 3: return f32tof16(x + y);
    case 4: return f32tof16(x - y);
    case 5: return f32tof16(x * y);
    case 6: return f32tof16(x * roundHalf(1.0 / y));
    case 7: return a & 0x7fff;
    case 8: return a ^ 0x8000;
    case 9: return f32tof16(min(x, y));
    case 10: return f32tof16(max(x, y));
    case 14: return f32tof16(sqrt(x));
    }

    // 11 sine, 12 cosine, 13 tangent: the angle is brought into one turn with halves.
    float invTau = f16tof32(0x3118);
    float cycle = roundHalf(mad(x, invTau, -trunc(roundHalf(x * invTau))));
    float radians = 6.28318530718 * (cycle - round(cycle));
    if (opcode == 11) return f32tof16(sin(radians));
    if (opcode == 12) return f32tof16(cos(radians));
    return f32tof16(roundHalf(sin(radians)) * roundHalf(1.0 / roundHalf(cos(radians))));
}

static const uint GroupSize = 1024;
static const uint SharedWords = 4 * GroupSize;
static const uint ValidWord = 1u << 16;
// The translation's loops end after so many turns, whatever is in the buffers.
static const uint MostTurns = 4096;
groupshared uint sharedWork[SharedWords];

uint readWork(globallycoherent RWBuffer<uint> workspace, uint base, uint index) {
    if (index < SharedWords) {
        uint kept = sharedWork[index];
        if ((kept & ValidWord) != 0) return kept & 0xffffu;
    }
    // Words behind those kept, and words this group never wrote.
    return workspace[base + index] & 0xffffu;
}

[numthreads(GroupSize, 1, 1)]
void main(uint3 group : SV_GroupID, uint thread : SV_GroupIndex) {
    // (A dispatch can run in parts: dword 5 is the first group of this one.)
    uint groupBase = (group.x + user[1].y) * GroupSize;
    uint id = groupBase + thread;
    uint4 offsets, entry;
    readConstants(offsets, entry);

    RWBuffer<uint4> packedWorkspace = ResourceDescriptorHeap[descriptor(0)];
    RWBuffer<uint4> headers = ResourceDescriptorHeap[descriptor(1)];
    RWBuffer<uint4> constants4 = ResourceDescriptorHeap[descriptor(2)];
    globallycoherent RWBuffer<uint> workspace = ResourceDescriptorHeap[descriptor(3)];
    RWBuffer<uint4> controls4 = ResourceDescriptorHeap[descriptor(4)];
    RWBuffer<uint> output = ResourceDescriptorHeap[descriptor(5)];
    RWBuffer<uint> program = ResourceDescriptorHeap[descriptor(6)];

    uint4 header = headers[entry.x * 2] & 0xffffu;
    uint controls = (header.x + 3) / 4;
    uint constants = (header.y + 3) / 4;
    uint initialGroups = controls + constants;
    // The inputs go to the workspace, each thread its own as in the console's program, and every group keeps
    // the first of them for itself.
    for (uint i = thread; i < max(SharedWords / 4, initialGroups); i += GroupSize) {
        uint4 value = 0;
        if (i < initialGroups) {
            if (i < controls) value = controls4[offsets.z * 2 + i];
            else value = constants4[offsets.w * 2 + i - controls];
            value &= 0xffffu;
            if (i >= groupBase) packedWorkspace[entry.y * 2 + i] = value;
            value |= ValidWord;
        }
        if (i < SharedWords / 4) {
            uint word = i * 4;
            sharedWork[word + 0] = value.x;
            sharedWork[word + 1] = value.y;
            sharedWork[word + 2] = value.z;
            sharedWork[word + 3] = value.w;
        }
    }

    uint width = header.z;
    if (header.w == 0 || width == 0) return;
    uint lane = id % width;
    uint table = entry.x * 8;
    uint start = program[table + 8 + id / width] & 0xffffu;
    uint streamRounds = program[table + start] & 0xffffu;
    uint pc = start + 1;
    uint workBase = entry.y * 8;
    uint rounds = min(header.w, MostTurns);
    for (uint round = 0; round < rounds; ++round) {
        AllMemoryBarrierWithGroupSync();
        if (round >= streamRounds) continue;
        uint operations = min(program[table + pc++] & 0xffffu, MostTurns);
        for (uint n = 0; n < operations; ++n) {
            pc = (pc + 7) & ~7u;
            // An expression begins with an 8-bit operation, the 16-bit place of its first result and the 16-bit
            // number of its lanes; the places of its operands follow.
            uint a = program[table + pc];
            uint b = program[table + pc + 1];
            uint c = program[table + pc + 2];
            uint opcode = a & 255;
            uint dest = ((a >> 8) & 255) | ((b & 255) << 8);
            uint count = ((b >> 8) & 255) | ((c & 255) << 8);
            uint arity = (opcode >= 2 && opcode <= 6) || opcode == 9 || opcode == 10 ? 2 :
                         opcode >= 7 && opcode <= 14 ? 1 : 0;
            if (lane < count && arity != 0) {
                uint cursor = table + pc + 2 + arity * lane;
                uint low = program[cursor];
                uint high = program[cursor + 1];
                uint first = ((low >> 8) & 255) | ((high & 255) << 8);
                uint second = 0;
                if (arity == 2) second = ((high >> 8) & 255) | ((program[cursor + 2] & 255) << 8);
                if (opcode == 2) {
                    output[offsets.x * 8 + first] = readWork(workspace, workBase, second);
                } else {
                    uint x = readWork(workspace, workBase, first);
                    uint y = arity == 2 ? readWork(workspace, workBase, second) : 0;
                    uint index = dest + 4 * lane;
                    uint value = evaluate(opcode, x, y);
                    workspace[workBase + index] = value;
                    if (index < SharedWords) sharedWork[index] = value | ValidWord;
                }
            }
            pc = (pc | 3u) + arity * count;
        }
    }
}
