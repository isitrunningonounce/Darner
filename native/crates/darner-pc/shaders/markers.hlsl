// The signs of the interface that go with the world (waypoints, what the map knows around the player) in the pictures of frame generation. The
// interface is drawn once to a frame of the engine's, so they stood still in every picture between. Here its parts are found, each is looked for in
// the interface of the frame before, and what it moved by is told to screen.hlsl, which draws it on its way there. What is not found again, or did
// not move, or is large (the radar, a menu) lies where the engine drew it. So does all that leaves a doubt: two that could be each other, what
// changes in its place (a number, a bar that fills), what goes another way than before, a list that scrolls.
// Nine programs, one after the other (src/render/markers.rs). Compiled: dxc -T cs_6_0 -E <name> -Fo markers_<name>.dxil markers.hlsl
cbuffer C : register(b0) {
    // From where the camera sees a place to where that of the frame before did.
    row_major float4x4 to_earlier;
    // Of the interface, and the squares of 8 x 8 texels on it.
    uint2 size, cells;
    // Whether there was an interface before.
    uint known;
    // How wide the interface is, in widths of the picture; where the picture's depth ends.
    float wide, farthest;
    // How much of the way back to the frame before a part is drawn at.
    float share;
};
Texture2D<float4> laid : register(t0);
SamplerState stretch : register(s0);

// What is in a square: how many texels (and between which), and sums over them: how much they cover, where, and their colours.
struct Cell { uint n, covers, x, y, r, g, b, unused; };
// The same of a part, at the square it is known by; `part`: its place in the table, 0: none.
struct Sum { uint n, covers, x, y, r, g, b, x0, y0, x1, y1, part; };
// `at`: its middle. `moved`: to where it was before. `id`: of those that moved, from 1 on. The first of a table has their numbers in `n` and `id`;
// behind the parts those that moved are there once more. `seen`: what it moved by, whether it is drawn on its way or not. (The first has in `root`
// how many were left for a doubt.) Until they are settled `moved` is LEFT for those that did not stand still, and nobody knows how they moved.
struct Part { float2 at, from, box, moved, seen; float3 colour; uint n, root, id; };

RWStructuredBuffer<Cell> squares : register(u0, space1);
globallycoherent RWStructuredBuffer<uint> roots : register(u1, space1);
RWStructuredBuffer<Sum> sums : register(u2, space1);
RWStructuredBuffer<Part> parts : register(u3, space1);
RWStructuredBuffer<Part> before : register(u4, space1);
// For screen.hlsl: by how much each of those that moved is drawn elsewhere, then a word to a square: the part that is in it and moved (8 bits),
// and up to three that are drawn there.
RWByteAddressBuffer moves : register(u5, space1);
// For the log, over all frames: how many there were, parts, those drawn on their way, those left for a doubt, and frames in which too many moved.
RWByteAddressBuffer tally : register(u6, space1);

static const uint NONE = ~0u, MOST = 512, MOVING = 64;
static const float LEFT = 1e6;

uint place(uint2 cell) {
    return cell.y * cells.x + cell.x;
}

[numthreads(8, 8, 1)]
void squares_of(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= cells))
        return;
    Cell c = (Cell)0;
    // (Nearly all of it is empty, and four texels are asked at once for how much they cover.)
    float any_of_them = 0;
    for (uint q = 0; q < 16; q++) {
        float4 four = laid.GatherAlpha(stretch, float2(id.xy * 8 + uint2(q & 3, q >> 2) * 2 + 1) / float2(size));
        any_of_them = max(any_of_them, max(max(four.x, four.y), max(four.z, four.w)));
    }
    if (any_of_them * 255 + 0.5 < 25) {
        squares[place(id.xy)] = c;
        return;
    }
    uint2 least = 7, most = 0;
    for (uint y = 0; y < 8; y++)
        for (uint x = 0; x < 8; x++) {
            // (Beside it there is nothing.)
            uint4 t = uint4(saturate(laid.Load(int3(id.xy * 8 + uint2(x, y), 0))) * 255 + 0.5);
            if (t.a <= 24)
                continue;
            c.n++;
            c.covers += t.a;
            c.x += t.a * x;
            c.y += t.a * y;
            c.r += t.r;
            c.g += t.g;
            c.b += t.b;
            least = min(least, uint2(x, y));
            most = max(most, uint2(x, y));
        }
    c.n |= least.x << 8 | least.y << 11 | most.x << 14 | most.y << 17;
    squares[place(id.xy)] = c;
}

// Every square that has something, or is beside one that has, is a part of its own at first.
[numthreads(8, 8, 1)]
void seeds(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= cells))
        return;
    bool near = false;
    for (int y = -1; y <= 1; y++)
        for (int x = -1; x <= 1; x++) {
            int2 at = int2(id.xy) + int2(x, y);
            if (all(at >= 0) && all(at < int2(cells)))
                near = near || (squares[place(at)].n & 255) != 0;
        }
    uint here = place(id.xy);
    roots[here] = near ? here : NONE;
    Sum none = (Sum)0;
    none.x0 = none.y0 = NONE;
    sums[here] = none;
    if (here == 0)
        parts[0] = (Part)0;
}

uint root_of(uint at) {
    for (uint up = roots[at]; up != at; up = roots[at])
        at = up;
    return at;
}

// Neighbours are one part: the one that is further on gets the other for its root.
[numthreads(8, 8, 1)]
void joins(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= cells) || roots[place(id.xy)] == NONE)
        return;
    static const int2 BESIDE[4] = { int2(-1, 0), int2(-1, -1), int2(0, -1), int2(1, -1) };
    for (int i = 0; i < 4; i++) {
        int2 at = int2(id.xy) + BESIDE[i];
        if (any(at < 0) || at.x >= int(cells.x) || roots[place(at)] == NONE)
            continue;
        uint a = place(id.xy), b = place(at);
        for (;;) {
            a = root_of(a);
            b = root_of(b);
            if (a == b)
                break;
            uint high = max(a, b), low = min(a, b), was;
            InterlockedMin(roots[high], low, was);
            if (was == high)
                break;
            a = was;
            b = low;
        }
    }
}

[numthreads(8, 8, 1)]
void adds(uint3 id : SV_DispatchThreadID) {
    uint here = place(id.xy);
    if (any(id.xy >= cells) || roots[here] == NONE)
        return;
    uint root = root_of(here);
    roots[here] = root;
    Cell c = squares[here];
    if ((c.n & 255) == 0)
        return;
    uint2 first = id.xy * 8;
    // (From half the largest part left of its root on. What does not fit belongs to one that is too large, and nobody looks.)
    uint2 away = uint2(clamp(int2(first) - int2(root % cells.x * 8, root / cells.x * 8) + int2(512, 0), 0, 1023));
    InterlockedAdd(sums[root].n, c.n & 255);
    InterlockedAdd(sums[root].covers, c.covers);
    InterlockedAdd(sums[root].x, (c.covers * away.x + c.x + 32) / 64);
    InterlockedAdd(sums[root].y, (c.covers * away.y + c.y + 32) / 64);
    InterlockedAdd(sums[root].r, c.r);
    InterlockedAdd(sums[root].g, c.g);
    InterlockedAdd(sums[root].b, c.b);
    InterlockedMin(sums[root].x0, first.x + (c.n >> 8 & 7));
    InterlockedMin(sums[root].y0, first.y + (c.n >> 11 & 7));
    InterlockedMax(sums[root].x1, first.x + (c.n >> 14 & 7));
    InterlockedMax(sums[root].y1, first.y + (c.n >> 17 & 7));
}

[numthreads(8, 8, 1)]
void lists(uint3 id : SV_DispatchThreadID) {
    uint here = place(id.xy);
    if (any(id.xy >= cells) || roots[here] != here)
        return;
    Sum s = sums[here];
    if (s.n < 24 || s.x1 - s.x0 >= 512 || s.y1 - s.y0 >= 512)
        return;
    uint n;
    InterlockedAdd(parts[0].n, 1, n);
    if (++n > MOST)
        return;
    Part p = (Part)0;
    p.at = float2(s.x, s.y) * 64 / s.covers + float2(id.xy * 8) - float2(512, 0);
    p.from = float2(s.x0, s.y0);
    p.box = float2(s.x1 - s.x0, s.y1 - s.y0) + 1;
    p.colour = float3(s.r, s.g, s.b) / s.covers;
    p.n = s.n;
    p.root = here;
    parts[n] = p;
    sums[here].part = n;
}

// Where something far away at this place of the interface was in the frame before.
float2 turned(float2 at) {
    float2 p = (at / float2(size) * 2 - 1) * float2(wide, -1);
    float4 was = mul(float4(p, farthest, 1), to_earlier);
    return was.w > 0 ? (was.xy / was.w * float2(1 / wide, -1) + 1) * 0.5 * float2(size) : at;
}

// How far one of the frame before is from where this one would have been: on the screen, in the world, or if it went on as it did. A large number: it
// is another.
float apart(Part now, float2 world, Part was) {
    float scale = size.y / 2160.0;
    bool same = abs(float(now.n) - float(was.n)) <= 0.12 * max(now.n, was.n) && all(abs(now.colour - was.colour) < 0.12) && all(abs(now.box - was.box) <= 14 * scale);
    float d = min(distance(now.at, was.at), min(distance(world, was.at), distance(now.at + was.seen, was.at)));
    return same && distance(now.at, was.at) < 800 * scale && d < 400 * scale ? d : 1e9;
}

// Whether the camera's turn says that it was there.
bool turns(float2 world, float2 at, float2 moved) {
    float scale = size.y / 2160.0, far = length(moved);
    return far >= 3 * scale && distance(world, at + moved) <= max(1.5 * scale, 0.15 * far);
}

// What a part moved by from one side to the other: nought where a side stands still, as of a bar that fills. `whole`: its sides and its middle went
// the same way, but for a little: an arrow turns as it goes along the edge. Those of a number that changes do not.
float2 moved_by(Part now, Part was, out bool whole) {
    float2 all_of_it = was.at - now.at, first = was.from - now.from, last = was.from + was.box - now.from - now.box;
    all_of_it *= step(0.5, abs(first)) * step(0.5, abs(last));
    float most = 2 * size.y / 2160.0 + 0.05 * length(all_of_it);
    whole = all(abs(first - all_of_it) <= most) && all(abs(last - all_of_it) <= most);
    return all_of_it;
}

[numthreads(64, 1, 1)]
void finds(uint3 id : SV_DispatchThreadID) {
    uint n = id.x + 1, all_now = min(parts[0].n, MOST), all_before = known ? min(before[0].n, MOST) : 0;
    if (n > all_now)
        return;
    Part p = parts[n];
    float2 world = turned(p.at);
    float best = 1e8, near = 400 * size.y / 2160.0;
    uint found = 0, alike = 0;
    for (uint i = 1; i <= all_before; i++) {
        float d = apart(p, world, before[i]);
        // (What stands still on the screen does so, whatever else looks like it.)
        if (d < 1e8 && distance(p.at, before[i].at) < 0.75)
            return;
        alike += d < 1e8 && distance(p.at, before[i].at) < near;
        if (d < best) {
            best = d;
            found = i;
        }
    }
    parts[n].moved = known ? LEFT : 0;
    if (found == 0)
        return;
    Part was = before[found];
    bool whole;
    float2 moved = moved_by(p, was, whole);
    if (whole && length(moved) < 1) {
        parts[n].moved = 0;
        return;
    }
    // Where another that looks like it is near, in this frame or the one before, it could be that one. Then only the camera's turn says which it is,
    // or that it goes on very much as it did.
    bool twin = alike > 1, explained = turns(world, p.at, moved);
    for (uint o = 1; o <= all_now; o++)
        twin = twin || (o != n && distance(p.at, parts[o].at) < near && apart(parts[o], turned(parts[o].at), was) < 1e8);
    bool same = any(was.seen != 0) && distance(moved, was.seen) <= max(0.01 * near, 0.25 * length(moved));
    if (whole && (!twin || explained || same)) {
        parts[n].seen = moved;
        // It went that way before, or the camera's turn says so. Once alone is a jump: a mark that goes to the next row. And where it turns back, half
        // of the way is not where it was.
        bool back = dot(moved, was.seen) < 0, goes_on = dot(moved, was.seen) > 0;
        if (!back && (goes_on || explained)) {
            parts[n].moved = moved;
            return;
        }
    }
    uint unused;
    InterlockedAdd(parts[0].root, 1, unused);
}

// Of those that moved: what goes up or down, not with the camera, and has another above or below it that goes with it or was left is a list (two
// rows of it may be one part in this frame and two in the next). The rest is drawn on its way.
[numthreads(64, 1, 1)]
void settles(uint3 id : SV_DispatchThreadID) {
    uint n = id.x + 1, all_now = min(parts[0].n, MOST), had;
    if (n > all_now)
        return;
    Part p = parts[n];
    if (all(p.moved == 0) || p.moved.x == LEFT)
        return;
    bool list = abs(p.moved.x) < 0.75 && !turns(turned(p.at), p.at, p.moved);
    for (uint o = 1; o <= all_now && list; o++) {
        Part q = parts[o];
        bool below = abs(q.from.x - p.from.x) <= 1.5 || abs(q.at.x - p.at.x) <= 1.5;
        if (o != n && below && any(q.moved != 0) && (q.moved.x == LEFT || all(abs(q.moved - p.moved) < float2(0.75, 1.5)))) {
            InterlockedAdd(parts[0].root, 1, had);
            return;
        }
    }
    InterlockedAdd(parts[0].id, 1, had);
    if (++had > MOVING)
        return;
    parts[n].id = had;
    p.id = had;
    parts[MOST + had] = p;
}

[numthreads(1, 1, 1)]
void tells() {
    Part all_of_them = parts[0];
    bool many = all_of_them.id > MOVING;
    tally.Store4(0, tally.Load4(0) + uint4(1, min(all_of_them.n, MOST), many ? 0 : all_of_them.id, all_of_them.root));
    tally.Store(16, tally.Load(16) + many);
}

// Once for each picture between.
[numthreads(8, 8, 1)]
void lays(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= cells))
        return;
    uint here = place(id.xy), word = 0;
    // (Where that many move at once it is no longer a few signs: a list that is pushed up, a menu that flies in.)
    uint moving = parts[0].id > MOVING ? 0 : parts[0].id;
    // (There are more squares than these.)
    if (here < MOVING)
        moves.Store2(here * 8, asuint(here < moving ? round(parts[MOST + 1 + here].moved * share) : 0));
    if (moving > 0) {
        uint root = roots[here];
        if (root != NONE && sums[root].part != 0)
            word = parts[sums[root].part].id;
        uint slot = 8;
        for (uint i = 1; i <= moving && slot < 32; i++) {
            Part p = parts[MOST + i];
            float2 first = float2(id.xy * 8) - round(p.moved * share);
            if (any(first + 8 <= p.from) || any(first >= p.from + p.box))
                continue;
            bool there = false;
            for (uint c = 0; c < 4; c++) {
                int2 at = int2(floor((first + float2(c & 1, c >> 1) * 7) / 8));
                if (all(at >= 0) && all(at < int2(cells)))
                    there = there || roots[place(at)] == p.root;
            }
            if (there) {
                word |= i << slot;
                slot += 8;
            }
        }
    }
    moves.Store((MOVING * 2 + here) * 4, word);
}
