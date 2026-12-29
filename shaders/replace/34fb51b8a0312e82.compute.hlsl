// 34fb51b8a0312e82, compute: Temporal GI reprojection & accumulation (diffuse, specular, translucent, half-res RGB565).
// Runs every frame in 23/24 windows (0.207 ms avg / 0.318 ms max).
//
// Interface (matches translation 1:1):
// - b0, space0: UserData (8 dwords): ud[1].x = tab0, ud[1].y = tab1
// - t252, space1: descriptor table slot lists
// - t253, space1: per-slot raw buffer view byte shifts
// - s0, s1, space0: immediate static samplers
// - ResourceDescriptorHeap: CBVs, raw SRVs, Texture2D<float4>, Texture2D<uint4> via tab0 / tab1
// - RWTexture2D<float4> outputs through the same lists
//
// Optimizations vs translated DXIL (2,110 IR insts, 83 raw loads, 155 selects, 98 branches):
// - Native [WaveSize(32)] [numthreads(8, 4, 1)] (1 exact Ampere wave per thread group).
// - `open_views` opens every view once at the start, one list word a view.
// - Vectorizes all 4 bilateral reprojection taps into branchless float4 SIMD + single uniform normal check.
// - Skips 5 history/AO texture gathers + HDR blend when disoccluded (wSum <= 0).
// - Replaces branchy gather/shift/surface-class logic with branchless select+dot4.
// - Eliminates redundant CBV/raw/texture re-loads (cbMain+32 4x->1x, cbMain+256 5x->1x,
//   prevExp 3x->1x, cbTonemap+672 3x->1x, expLut/cbTonemap+144 2x->1x).
// - Unifies early-clear path and lazily skips view-ray alignment math unless specular/translucent blends.
//
// From Vodka (skuza, GPL-3.0-or-later), its bindings by nerofrizzy (Whiskey). There the views are bound in
// the root signature; here `open_views` takes each from the descriptor heap by the title's table lists,
// as a translated program does.
// The reflection history's sign test is Darner's (`emit/lower/reflection_color.rs`).

#include "view_heap_layout.hlsli"

cbuffer UserData : register(b0, space0)
{
    uint4 ud[2];
};

// With DARNER_PACK_TABLES (the native renderer's pack): the views, constants and raw buffers at the registers `34fb51b8a0312e82.compute.tabled`
// names, bound by the root signature; the words of how early a raw view begins are in a user-data dword, two bits each. Of three outputs only one or
// two are there in a frame, so those stay in the heap, by table 1's list.
#ifdef DARNER_PACK_TABLES
cbuffer Main : register(b128, space1) { uint4 cbMain_d_rows[33]; };
uint4 cbMain_d(uint i) { return cbMain_d_rows[i]; }
cbuffer Tonemap : register(b129, space1) { uint4 cbTonemap_d_rows[43]; };
uint4 cbTonemap_d(uint i) { return cbTonemap_d_rows[i]; }
cbuffer Tile : register(b130, space1) { uint4 cbTile_d_rows[158]; };
uint4 cbTile_d(uint i) { return cbTile_d_rows[i]; }
cbuffer PrevVP : register(b131, space1) { uint4 cbPrevVP_d_rows[30]; };
uint4 cbPrevVP_d(uint i) { return cbPrevVP_d_rows[i]; }

ByteAddressBuffer camBuf : register(t128, space1);
ByteAddressBuffer prevExpBuf : register(t129, space1);
ByteAddressBuffer expBuf : register(t130, space1);
uint begins_early(uint k) { return ((ud[1].z >> (2u * k)) & 3u) << 2u; }
#define camBuf_shift begins_early(0u)
#define prevExpBuf_shift begins_early(1u)
#define expBuf_shift begins_early(2u)

Texture2D<float4> prevSpecTex : register(t0, space2);
Texture2D<float4> prevDiffTex : register(t1, space2);
Texture2D<float4> prevTransTex : register(t2, space2);
Texture2D<float4> expLutTex : register(t3, space2);
Texture2D<float4> halfDepthAoTex : register(t4, space2);
Texture2D<float4> prevNormTex : register(t5, space2);
Texture2D<uint4> tileMaskTex : register(t6, space2);
Texture2D<uint4> gbufMatTex : register(t7, space2);
Texture2D<float4> mvTex : register(t8, space2);
Texture2D<float4> depthTex : register(t9, space2);
Texture2D<float4> prevDepthTex : register(t10, space2);
Texture2D<float4> gbufNormTex : register(t11, space2);
Texture2D<float4> curTransTex : register(t12, space2);
Texture2D<float4> prevMetaTex : register(t13, space2);
Texture2D<uint4> gbufRoughTex : register(t14, space2);
Texture2D<uint4> giFlagsTex : register(t15, space2);
Texture2D<uint4> prevHalfTex : register(t16, space2);
Texture2D<float4> curSpecTex : register(t17, space2);
Texture2D<uint4> curHalfTex : register(t18, space2);
Texture2D<float4> curDiffTex : register(t19, space2);
RWTexture2D<float4> uavTab1_640 : register(u0, space2);
RWTexture2D<float4> uavTab1_672 : register(u1, space2);
RWTexture2D<float4> uavTab1_512 : register(u2, space2);
RWTexture2D<float4> uavTab1_576 : register(u3, space2);
RWTexture2D<float4> uavTab1_544 : register(u4, space2);
RWTexture2D<float4> uavTab1_608 : register(u5, space2);
RWTexture2D<float4> uavTab1_768 : register(u6, space2);
RWTexture2D<float4> uavTab1_800 : register(u7, space2);

ByteAddressBuffer t_tables : register(t252, space1);
RWTexture2D<float4> listed(uint b)
{
    RWTexture2D<float4> r = ResourceDescriptorHeap[t_tables.Load(((ud[1].y + b) >> 5u) << 2u) & 0x0fffffffu];
    return r;
}
#define uavTab1_704 listed(704u)
#define uavTab1_736 listed(736u)
#define uavTab1_832 listed(832u)
void open_views() {}
#else

static ByteAddressBuffer cbMain_d_view; static uint cbMain_d_at;
uint4 cbMain_d(uint i) { return cbMain_d_view.Load4(cbMain_d_at + (i << 4u)); }

static ByteAddressBuffer cbTile_d_view; static uint cbTile_d_at;
uint4 cbTile_d(uint i) { return cbTile_d_view.Load4(cbTile_d_at + (i << 4u)); }

static ByteAddressBuffer cbPrevVP_d_view; static uint cbPrevVP_d_at;
uint4 cbPrevVP_d(uint i) { return cbPrevVP_d_view.Load4(cbPrevVP_d_at + (i << 4u)); }

static ByteAddressBuffer cbTonemap_d_view; static uint cbTonemap_d_at;
uint4 cbTonemap_d(uint i) { return cbTonemap_d_view.Load4(cbTonemap_d_at + (i << 4u)); }

static ByteAddressBuffer camBuf; static uint camBuf_shift;
static ByteAddressBuffer expBuf; static uint expBuf_shift;
static ByteAddressBuffer prevExpBuf; static uint prevExpBuf_shift;

static Texture2D<float4> depthTex;
static Texture2D<uint4> tileMaskTex;
static Texture2D<float4> gbufNormTex;
static Texture2D<uint4> gbufRoughTex;
static Texture2D<float4> curDiffTex;
static Texture2D<uint4> gbufMatTex;
static Texture2D<float4> mvTex;
static Texture2D<float4> prevDepthTex;
static Texture2D<float4> prevNormTex;
static Texture2D<float4> prevMetaTex;
static Texture2D<float4> prevDiffTex;
static Texture2D<float4> halfDepthAoTex;
static Texture2D<uint4> giFlagsTex;
static Texture2D<float4> expLutTex;
static Texture2D<float4> curSpecTex;
static Texture2D<float4> prevSpecTex;
static Texture2D<float4> curTransTex;
static Texture2D<float4> prevTransTex;
static Texture2D<uint4> curHalfTex;
static Texture2D<uint4> prevHalfTex;

// Output textures, one per entry of table 1 the program stores to (uavTab1_<byte offset of the entry>).
static RWTexture2D<float4> uavTab1_512;
static RWTexture2D<float4> uavTab1_544;
static RWTexture2D<float4> uavTab1_576;
static RWTexture2D<float4> uavTab1_608;
static RWTexture2D<float4> uavTab1_640;
static RWTexture2D<float4> uavTab1_672;
static RWTexture2D<float4> uavTab1_704;
static RWTexture2D<float4> uavTab1_736;
static RWTexture2D<float4> uavTab1_768;
static RWTexture2D<float4> uavTab1_800;
static RWTexture2D<float4> uavTab1_832;

ByteAddressBuffer t_tables : register(t252, space1);
ByteAddressBuffer view_shifts : register(t253, space1);

uint list_word(uint t, uint b) { return t_tables.Load((((t == 0u ? ud[1].x : ud[1].y) + b) >> 5u) << 2u); }

void open_cbv(uint e, out ByteAddressBuffer view, out uint at)
{
    bool placed = (e >> 31u) != 0u;
    ByteAddressBuffer r = ResourceDescriptorHeap[min(placed ? HEAP_VIEW_SLOT : e, NULL_SLOT)];
    view = r;
    at = placed ? (e << 4u) : 0u;
}

void open_views()
{
    open_cbv(list_word(1u, 896u), cbMain_d_view, cbMain_d_at);
    open_cbv(list_word(0u, 3936u), cbTile_d_view, cbTile_d_at);
    open_cbv(list_word(1u, 864u), cbPrevVP_d_view, cbPrevVP_d_at);
    open_cbv(list_word(0u, 3840u), cbTonemap_d_view, cbTonemap_d_at);
    { uint e = list_word(1u, 0u); ByteAddressBuffer r = ResourceDescriptorHeap[min(e, NULL_SLOT)]; camBuf = r; camBuf_shift = view_shifts.Load(min(e, 2097151u) << 2u); }
    { uint e = list_word(0u, 736u); ByteAddressBuffer r = ResourceDescriptorHeap[min(e, NULL_SLOT)]; expBuf = r; expBuf_shift = view_shifts.Load(min(e, 2097151u) << 2u); }
    { uint e = list_word(0u, 1216u); ByteAddressBuffer r = ResourceDescriptorHeap[min(e, NULL_SLOT)]; prevExpBuf = r; prevExpBuf_shift = view_shifts.Load(min(e, 2097151u) << 2u); }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(0u, 2752u), NULL_SLOT)]; depthTex = r; }
    { Texture2D<uint4> r = ResourceDescriptorHeap[min(list_word(0u, 1792u), NULL_SLOT)]; tileMaskTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 64u), NULL_SLOT)]; gbufNormTex = r; }
    { Texture2D<uint4> r = ResourceDescriptorHeap[min(list_word(1u, 192u), NULL_SLOT)]; gbufRoughTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 480u), NULL_SLOT)]; curDiffTex = r; }
    { Texture2D<uint4> r = ResourceDescriptorHeap[min(list_word(0u, 1856u), NULL_SLOT)]; gbufMatTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(0u, 2080u), NULL_SLOT)]; mvTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 32u), NULL_SLOT)]; prevDepthTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 448u), NULL_SLOT)]; prevNormTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 128u), NULL_SLOT)]; prevMetaTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 288u), NULL_SLOT)]; prevDiffTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 224u), NULL_SLOT)]; halfDepthAoTex = r; }
    { Texture2D<uint4> r = ResourceDescriptorHeap[min(list_word(1u, 256u), NULL_SLOT)]; giFlagsTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(0u, 2560u), NULL_SLOT)]; expLutTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 352u), NULL_SLOT)]; curSpecTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 160u), NULL_SLOT)]; prevSpecTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 96u), NULL_SLOT)]; curTransTex = r; }
    { Texture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 416u), NULL_SLOT)]; prevTransTex = r; }
    { Texture2D<uint4> r = ResourceDescriptorHeap[min(list_word(1u, 384u), NULL_SLOT)]; curHalfTex = r; }
    { Texture2D<uint4> r = ResourceDescriptorHeap[min(list_word(1u, 320u), NULL_SLOT)]; prevHalfTex = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 512u), NULL_SLOT)]; uavTab1_512 = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 544u), NULL_SLOT)]; uavTab1_544 = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 576u), NULL_SLOT)]; uavTab1_576 = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 608u), NULL_SLOT)]; uavTab1_608 = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 640u), NULL_SLOT)]; uavTab1_640 = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 672u), NULL_SLOT)]; uavTab1_672 = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 704u), NULL_SLOT)]; uavTab1_704 = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 736u), NULL_SLOT)]; uavTab1_736 = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 768u), NULL_SLOT)]; uavTab1_768 = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 800u), NULL_SLOT)]; uavTab1_800 = r; }
    { RWTexture2D<float4> r = ResourceDescriptorHeap[min(list_word(1u, 832u), NULL_SLOT)]; uavTab1_832 = r; }
}
#endif


SamplerState s0 : register(s0, space0);
SamplerState s1 : register(s1, space0);


static const float3 LUMA_WEIGHTS = float3(0.212500006f, 0.715399981f, 0.0720999986f);

uint srv_bias(uint idx)
{ if (idx == 0u) return camBuf_shift; if (idx == 1u) return expBuf_shift; if (idx == 2u) return prevExpBuf_shift; return 0u; }

uint table_word_at(uint table_dw_base, uint entry_byte_off)
{
    return t_tables.Load(table_dw_base + (entry_byte_off >> 3u));
}

float3 decode_oct(float2 e)
{
    float nz = 1.0f - abs(e.x) - abs(e.y);
    float t  = saturate(-nz);
    float2 xy = e + select(e >= 0.0f, -t, t);
    return normalize(float3(xy, nz));
}

float2 encode_oct_unorm(float3 n)
{
    float invL1 = 1.0f / (abs(n.x) + abs(n.y) + abs(n.z));
    float2 oct = n.xy * invL1;
    float negZ = saturate(-n.z * invL1);
    oct += select(oct >= 0.0f, negZ, -negZ);
    return oct * 0.5f + 0.5f;
}

uint pack_rgb9e5(float3 rgb)
{
    float3 c = min(max(rgb, 0.0f), 65408.0f);
    float maxC = max(1.52587891e-05f, max(c.x, max(c.y, c.z)));
    uint e = (asuint(maxC) + 125845504u) & 2139095040u;
    float bias = asfloat(e);
    uint r = asuint(bias + c.x) & 511u;
    uint g = asuint(bias + c.y);
    uint b = asuint(bias + c.z);
    return ((e << 4u) + 268435456u) | (b << 18u) | (g << 9u) | r;
}

float3 tonemap_fwd(float3 c, float s)
{
    return c / mad(s, dot(c, LUMA_WEIGHTS), 1.0f);
}

float3 tonemap_inv(float3 c, float s)
{
    return c / mad(-dot(c, LUMA_WEIGHTS), s, 1.0f);
}

float3 weighted_gather_rgb(float4 w, float4 gR, float4 gG, float4 gB)
{
    bool4 pos = (w > 0.0f);
    return float3(
        dot(select(pos, gR, 0.0f), w),
        dot(select(pos, gG, 0.0f), w),
        dot(select(pos, gB, 0.0f), w));
}
#ifdef DARNER_STEADY
#include "gi_steady.hlsli"

// Whether something in one place near this pixel moves by itself: its motion vector and the camera's matrices put it apart.
// Which of the places it is goes by the pixel's own in its group.
bool mover_near(uint2 pix, float z, float4 screenParams, float4 cam8, float4 cam24, float3 cam40, float2 mvScale)
{
    uint ring = pix.y & 3u;
    float turn = ((float)(pix.x & 7u) + 0.5f * (float)(ring & 1u)) * 0.785398163f;
    float away = MOVER_AWAY[ring] * max(screenParams.y / 1080.0f, 0.5f);
    int2 q = int2(pix) + int2(round(float2(cos(turn), sin(turn)) * away));
    bool moves = false;
    [branch]
    if (all(q >= 0) & all(q < int2(screenParams.xy)))
    {
        int3  p = int3(q, 0);
        float d = depthTex.Load(p).x;
        float qz = cam8.x / ((cam8.y + 1.0f) - d);
        uint  flags = gbufMatTex.Load(p).y;
        [branch]
        if ((d != 0.0f) & (abs(qz - z) < MOVER_NEAR * min(qz, z)) & ((flags & 8u) == 0u) & (steady_class(flags) != 3u))
        {
            float2 uv = (float2(q) + 0.5f) * screenParams.zw;
            float2 ndc = float2(mad(uv.x, 2.0f, -1.0f), mad(uv.y, -2.0f, 1.0f));
            float3 pos = qz * float3(mad(cam8.z, ndc.x, mad(cam8.w, ndc.y, cam24.x)), mad(cam24.y, ndc.x, mad(cam24.z, ndc.y, cam24.w)),
                                     mad(cam40.x, ndc.x, mad(cam40.y, ndc.y, cam40.z)));
            float3 clip = pos.x * asfloat(cbPrevVP_d(26)).xyw + pos.y * asfloat(cbPrevVP_d(27)).xyw + pos.z * asfloat(cbPrevVP_d(28)).xyw +
                          asfloat(cbPrevVP_d(29)).xyw;
            float2 was = float2(mad(0.5f, clip.x / clip.z, 0.5f), mad(-0.5f, clip.y / clip.z, 0.5f));
            float2 view = (was - uv) * screenParams.xy;
            float2 own = mad(mvScale, mvTex.Load(p).xy, uv - was) * screenParams.xy;
            moves = dot(own, own) >= max(HOLD_OWN * HOLD_OWN, PAN_OWN * PAN_OWN * dot(view, view));
        }
    }
    return moves;
}
#endif

#include "light_nearby.hlsli"

[WaveSize(32)]
[numthreads(8, 4, 1)]
void main(uint3 dtid : SV_DispatchThreadID)
{
    open_views();
    const uint2 pix = dtid.xy;
    const float2 pixF = float2(pix);
    const uint t1Base = (ud[1].y >> 5u) << 2u;

    // 1. Load main CBV and screen-bounds early-out.
    float4 screenParams = asfloat(cbMain_d(1));
    float2 maxCoord = screenParams.xy - 1.0f;
    if ((pixF.x > maxCoord.x) | (pixF.y > maxCoord.y))
    {
        return;
    }

    uint4 cbMain32 = cbMain_d(2);
    const uint enableReproj = cbMain32.x;
    const uint packFlag     = cbMain32.w;

    const uint camBias = srv_bias(0u);

    // 2. Depth == 0 or optional 16x16 tile skip mask -> unified early clear.
    float depth = depthTex.Load(int3(pix, 0)).x;
    bool doClear = (depth == 0.0f);
    if (!doClear)
    {
        uint2 tileEnable = cbTile_d(157).zw; // +2512 .zw
        if ((tileEnable.x != 0u) & (tileEnable.y != 0u))
        {
            doClear = (tileMaskTex.Load(int3(pix >> 4u, 0)).x != 0u);
        }
    }

    if (doClear)
    {
        if (packFlag != 0u)
        {
            RWTexture2D<float4> outDiffP = uavTab1_736;
            RWTexture2D<float4> outSpecP = uavTab1_640;
            outDiffP[pix] = 0.0f;
            outSpecP[pix] = 0.0f;
        }
        else
        {
            RWTexture2D<float4> outDiffU = uavTab1_704;
            RWTexture2D<float4> outSpecU = uavTab1_672;
            outDiffU[pix] = 0.0f;
            outSpecU[pix] = 0.0f;
        }

        float clearDepth = asfloat(camBuf.Load(camBias + 56u));
        RWTexture2D<float4> outLinearDepth = uavTab1_512;
        RWTexture2D<float4> outNormalOct   = uavTab1_576;
        outLinearDepth[pix] = clearDepth.xxxx;
        outNormalOct[pix]   = 0.0f;
        return;
    }

    // 3. The pixel's place on the screen (`open_views` has opened every view already).
    const float2 uv = saturate((pixF + 0.5f) * screenParams.zw);

    // 4. Load current G-buffer, exposure, camera basis, and motion vector.
    float2 expCur = asfloat(expBuf.Load2(srv_bias(1u)));

    float3 normRGB   = gbufNormTex.Load(int3(pix, 0)).xyz;
    uint   roughWord = gbufRoughTex.Load(int3(pix, 0)).x;
    uint   matFlags  = gbufMatTex.Load(int3(pix, 0)).y;
    float3 curDiff   = curDiffTex.Load(int3(pix, 0)).xyz * expCur.x;
    float2 mv        = mvTex.SampleLevel(s0, uv, 0.0f).xy;

    float4 cam8    = asfloat(camBuf.Load4(camBias + 8u));
    float4 cam24   = asfloat(camBuf.Load4(camBias + 24u));
    float3 cam40   = asfloat(camBuf.Load3(camBias + 40u));
    float2 mvScale = asfloat(camBuf.Load2(camBias + 76u));

    // Decode 24-bit packed 12+12 octahedral normal.
    uint3 n8 = uint3(255.0f * normRGB);
    uint n24 = n8.x | (n8.y << 8u) | (n8.z << 16u);
    float2 octRaw = mad(0.000488400517f, float2(n24 & 4095u, (n24 >> 12u) & 4095u), -1.0f);
    float3 N = decode_oct(octRaw);

    // Decode roughness and material surface class (branchless).
    uint roughBits3 = (roughWord >> 4u) & 7u;
    uint roughBits4 = roughWord & 15u;
    bool roughBit7  = ((roughWord >> 7u) & 1u) != 0u;
    float rough3 = (float)roughBits3 * 0.142857149f;
    float rough4 = (float)roughBits4 * 0.0666666701f;

    uint matId3 = matFlags & 7u;
    uint matId2 = matFlags & 3u;
    bool isMat1 = (matId2 == 1u);
    bool isMat2 = (matId3 == 2u);
    bool isMat1Or2 = isMat1 | isMat2;
    uint surfaceClass = select(isMat1, 1u,
        select(isMat2, 2u,
        select((matId3 == 3u) | ((matFlags & 64u) != 0u), 3u, 0u)));

    // Reconstruct linear depth and view/world-relative position.
    float2 ndc = float2(mad(uv.x, 2.0f, -1.0f), mad(uv.y, -2.0f, 1.0f));
    float linearZ = cam8.x / ((cam8.y + 1.0f) - depth);
    float3 rayDir = float3(
        mad(cam8.z,  ndc.x, mad(cam8.w,  ndc.y, cam24.x)),
        mad(cam24.y, ndc.x, mad(cam24.z, ndc.y, cam24.w)),
        mad(cam40.x, ndc.x, mad(cam40.y, ndc.y, cam40.z)));
    float3 pos = rayDir * linearZ;
    // What the ray is more by, a point further to the right and one further down.
    const float3 rayRight = 2.0f * screenParams.z * float3(cam8.z, cam24.y, cam40.x);
    const float3 rayDown = -2.0f * screenParams.w * float3(cam8.w, cam24.z, cam40.y);

    // Reprojected UV and gather coordinates.
    float2 prevUV = mad(mvScale, mv, uv);
    float2 prevPixF = mad(screenParams.xy, prevUV, -0.5f);
    float2 gatherUV = (floor(prevPixF) + 1.0f) * screenParams.zw;

    // 5. Temporal reprojection and diffuse GI accumulation.
    float4 reprojW = 0.0f;
    float3 diffOut = curDiff;
    float  blendFactor = 0.0f;
    float  specHistFactor = 1.0f;
    int    effHistCount = 1;
    int    lightFrames = 1; // of the diffuse light: Darner's (`light_nearby.hlsli`)
    bool   lightFound = false;
    bool   lightNearby = false;
    float  negMaxPrevDepth = asfloat(0x80000000u);
    float  prevExp = 0.0f;
    bool4  prevProbe = false;
#ifdef DARNER_STEADY
    bool   steadyBlended = false;
    bool   held = false;
    bool   panned = false;
    float  panFrames = PAN_FRAMES;
    bool   holdSpread = false;
    int4   holdX = 0;
    int4   holdY = 0;
    int    holdStored = 1;
    uint   holdMask = 0u;
    float  holdBlend = 0.0f;
    bool   glossKept = false;
    float  glossFrames = GLOSS_LEAST;
    float  histZ = 0.0f;
    bool   glossYoung = true;
    bool   along = false;
    bool   glossFirm = false;
    // (Here, before the points part ways: a group is one wave.)
    bool   moverNear = WaveActiveAnyTrue(mover_near(pix, linearZ, screenParams, cam8, cam24, cam40, mvScale));
#endif

    bool reprojInBounds = (enableReproj != 0u) &
        (abs(mad(prevUV.x, 2.0f, -1.0f)) < 1.0f) &
        (abs(mad(prevUV.y, -2.0f, 1.0f)) < 1.0f);

    if (reprojInBounds)
    {
        float4 gPrevSigned = prevDepthTex.GatherRed(s0, gatherUV);
        float4 gPrevDepth = abs(gPrevSigned);
        prevProbe = gPrevSigned < 0.0f;
        float4 gPrevNormX = prevNormTex.GatherRed(s0, gatherUV);
        float4 gPrevNormY = prevNormTex.GatherGreen(s0, gatherUV);
        uint4  gPrevMeta  = asuint(prevMetaTex.GatherRed(s0, gatherUV));

        // Reproject current position through previous view-projection to gauge parallax speed.
        float4 r0 = asfloat(cbPrevVP_d(26));
        float4 r1 = asfloat(cbPrevVP_d(27));
        float4 r2 = asfloat(cbPrevVP_d(28));
        float4 r3 = asfloat(cbPrevVP_d(29));

        float3 clipXYW = pos.x * r0.xyw + pos.y * r1.xyw + pos.z * r2.xyw + r3.xyw;
        float2 clipNdc = clipXYW.xy / clipXYW.z;
        float du = mad(-0.5f, clipNdc.x, prevUV.x - 0.5f);
        float dv = prevUV.y - mad(clipNdc.y, -0.5f, 0.5f);
        float uvDiff = sqrt(du * du + dv * dv);
        float motionFactor = saturate(999.999939f * uvDiff);
        float normalMotionTerm = saturate(250.0f * uvDiff);
#ifdef DARNER_STEADY
        // A leaf by its sway in thousandths of the screen's height (see STEADY_MOTION); never stricter than motionFactor.
        float swayRows = length(float2(du, dv) * screenParams.xy) * screenParams.w;
        float steadyMotion = select((matFlags & 8u) != 0u,
                                    min(motionFactor, saturate(swayRows * (1000.0f / LEAF_SWAY))), motionFactor);
        // The view rests on this pixel: by the camera's matrices its point lay within HOLD_VIEW pixels of it in the
        // last frame, and the motion vector puts it within HOLD_OWN pixels of where the matrices do.
        float2 viewStep = (float2(mad(0.5f, clipNdc.x, 0.5f), mad(clipNdc.y, -0.5f, 0.5f)) - uv) * screenParams.xy;
        float2 ownStep = float2(du, dv) * screenParams.xy;
        held = (dot(viewStep, viewStep) < HOLD_VIEW * HOLD_VIEW) & (dot(ownStep, ownStep) < HOLD_OWN * HOLD_OWN);
#endif

        float maxPrevDepth = max(max(gPrevDepth.w, gPrevDepth.z), max(gPrevDepth.x, gPrevDepth.y));
        negMaxPrevDepth = -maxPrevDepth;

        float2 cbMain256 = asfloat(cbMain_d(16).zw); // +256 .zw
        float  depthRejSlow = asfloat(cbMain_d(7).w); // +112 .w
        float  depthRejScale = select(motionFactor > 0.5f, cbMain256.x, depthRejSlow);
        float  depthBias = cbMain256.y;

        uint3 cbMain128 = cbMain_d(8).yzw; // +128 .yzw
        int   maxHistA = asint(cbMain128.x);
        int   maxHistB = asint(cbMain128.y);
        float normalRejParam = asfloat(cbMain128.z);

        // Vectorized 4-tap bilateral reprojection weights (Gather order: .w=(0,0), .z=(1,0), .x=(0,1), .y=(1,1)).
        int2 basePos = int2(prevPixF);
        int2 maxCoordI = int2(maxCoord);
        bool x0Ok = (basePos.x >= 0) & (basePos.x < maxCoordI.x);
        bool x1Ok = ((basePos.x + 1) >= 0) & ((basePos.x + 1) < maxCoordI.x);
        bool y0Ok = (basePos.y >= 0) & (basePos.y < maxCoordI.y);
        bool y1Ok = ((basePos.y + 1) >= 0) & ((basePos.y + 1) < maxCoordI.y);
        bool4 tapValid = and(bool4(x0Ok & y1Ok, x1Ok & y1Ok, x1Ok & y0Ok, x0Ok & y0Ok), (gPrevDepth != 0.0f));

        float invSafeZ = 1.0f / max(9.99999975e-06f, linearZ);
        float4 dz = gPrevDepth - linearZ;
        float4 relDz = min(abs(dz), abs(dz + depthBias)) * invSafeZ;
#ifdef DARNER_STEADY
        // A turn of the view alone changes how deep a point lies: on a surface at rest the depth it had then counts as well.
        along = dot(ownStep, ownStep) < max(HOLD_OWN * HOLD_OWN, PAN_OWN * PAN_OWN * dot(viewStep, viewStep));
        bool   turned = !held & along;
        histZ = select(turned, abs(clipXYW.z), linearZ);
        relDz = select(turned, min(relDz, abs(gPrevDepth - histZ) * invSafeZ), relDz);
#endif
        uint4  tapClass = gPrevMeta >> 6u;
        float4 tapRough2 = (float4)((gPrevMeta >> 4u) & 3u) * 0.333333343f;
        float4 tapHist = (float4)(gPrevMeta & 15u);

        float4 disocc = select(tapClass == surfaceClass, saturate(relDz * depthRejScale), 1.0f);
        float accNormalConf = 0.0f;

        if (normalRejParam > 0.0f)
        {
            float4 ex = mad(gPrevNormX, 2.0f, -1.0f);
            float4 ey = mad(gPrevNormY, 2.0f, -1.0f);
            float4 nz = 1.0f - abs(ex) - abs(ey);
            float4 t  = saturate(-nz);
            float4 ox = ex + select(ex >= 0.0f, -t, t);
            float4 oy = ey + select(ey >= 0.0f, -t, t);
            float4 invL = rsqrt(ox * ox + oy * oy + nz * nz);
            float4 ndot = (ox * N.x + oy * N.y + nz * N.z) * invL;
            disocc = select(ndot < 0.75f, 1.0f, disocc);

            float normalMotionScale = normalRejParam * normalMotionTerm;
            float4 nConf = select(tapValid, saturate(100.0f * ((0.00999999978f - normalMotionScale) + ndot)), 0.0f);
            float maxNConf = max(max(nConf.x, nConf.y), max(nConf.z, nConf.w));
            accNormalConf = select((surfaceClass - 1u) < 2u, maxNConf, select(any(tapValid), 1.0f, 0.0f));
        }

        float2 f = frac(prevPixF);
        float2 omf = 1.0f - f;
        float4 bilinW = float4(omf.x * f.y, f.x * f.y, f.x * omf.y, omf.x * omf.y);
        reprojW = select(tapValid, bilinW * (1.0f - disocc), 0.0f);

        float wSum = reprojW.x + reprojW.y + reprojW.z + reprojW.w;
#ifdef DARNER_STEADY
        // None of the four taps is this surface: the pixels around them are looked through, and what is found stands in
        // for the taps, with its own depth signs for the reflection history's test. Not while the view moves on: the road
        // a car has just uncovered would take the history of the shade beside it.
        bool searched = false;
        [branch]
        if (held & (wSum <= 0.0f) & (normalRejParam > 0.0f))
        {
            float4 foundW;
            float4 foundRelDz;
            float4 foundNdot;
            uint4  foundMeta;
            if (hold_search(prevDepthTex, prevNormTex, prevMetaTex, basePos, prevPixF, maxCoordI, linearZ, N, surfaceClass,
                            depthRejScale, depthBias, holdX, holdY, foundW, foundRelDz, foundNdot, foundMeta))
            {
                holdSpread = true;
                reprojW = foundW;
                wSum = foundW.x + foundW.y + foundW.z + foundW.w;
                relDz = foundRelDz;
                tapHist = (float4)(foundMeta & 15u);
                tapRough2 = (float4)((foundMeta >> 4u) & 3u) * 0.333333343f;
                prevProbe = float4(prevDepthTex.Load(int3(holdX.x, holdY.x, 0)).x, prevDepthTex.Load(int3(holdX.y, holdY.y, 0)).x,
                                   prevDepthTex.Load(int3(holdX.z, holdY.z, 0)).x, prevDepthTex.Load(int3(holdX.w, holdY.w, 0)).x) < 0.0f;
                float4 foundNConf = select(foundW > 0.0f,
                                           saturate(100.0f * ((0.00999999978f - normalRejParam * normalMotionTerm) + foundNdot)), 0.0f);
                accNormalConf = select((surfaceClass - 1u) < 2u,
                                       max(max(foundNConf.x, foundNConf.y), max(foundNConf.z, foundNConf.w)), 1.0f);
                negMaxPrevDepth = min(negMaxPrevDepth, -1.0f);
            }
        }
        [branch]
        if (!held & (wSum <= 0.0f) & (normalRejParam > 0.0f) & (STEADY_MOTION < STEADY_STILL))
        {
            int2  foundAt;
            float foundRelDz;
            float foundNdot;
            uint  foundMeta;
            searched = steady_search(prevDepthTex, prevNormTex, prevMetaTex, basePos, prevPixF, maxCoordI, linearZ, N, surfaceClass,
                                     depthRejScale, depthBias, foundAt, foundRelDz, foundNdot, foundMeta);
            if (searched)
            {
                gatherUV = (float2(foundAt) + 1.0f) * screenParams.zw;
                reprojW = float4(0.0f, 0.0f, 0.0f, 1.0f);
                wSum = 1.0f;
                relDz = foundRelDz;
                tapHist = (float)(foundMeta & 15u);
                tapRough2 = (float)((foundMeta >> 4u) & 3u) * 0.333333343f;
                prevProbe = prevDepthTex.GatherRed(s0, gatherUV) < 0.0f;
                float foundNConf = saturate(100.0f * ((0.00999999978f - normalRejParam * normalMotionTerm) + foundNdot));
                accNormalConf = select((surfaceClass - 1u) < 2u, foundNConf, 1.0f);
                // (only its direction is used, by the view alignment below: never a zero length)
                negMaxPrevDepth = min(negMaxPrevDepth, -1.0f);
            }
        }
#endif
#ifndef DARNER_STEADY
        if (!(wSum > 0.0f) && surfaceClass != LEAVES)
        {
            // This frame's light, evened out below (`light_nearby.hlsli` says why).
        }
        else
#endif
        if (!(wSum > 0.0f))
        {
#ifdef DARNER_STEADY
            // Leaves alone: the search above and the neighbours' mean below serve the rest.
            [branch]
            if (surfaceClass == LEAVES)
#endif
            {
            float4 nearby = light_nearby(prevPixF, floor(prevPixF), screenParams.zw, maxCoord, surfaceClass, N, linearZ, depthRejScale, depthBias,
                asfloat(prevExpBuf.Load(srv_bias(2u))));
            lightNearby = nearby.w > 0.0f;
            lightFound = lightNearby;
            if (lightNearby)
            {
                lightFrames = clamp((int)(nearby.w + 0.5f) + 1, 2, max(2, min(select(isMat1Or2, maxHistB, maxHistA), NEARBY_KEEPS)));
                diffOut = light_released(lerp(light_pressed(curDiff), nearby.xyz, 1.0f - 1.0f / (float)lightFrames));
            }
            }
        }
        else
        {
            lightFound = true;
            float invWSum = 1.0f / wSum;
            reprojW *= invWSum;

            float histSum = dot(reprojW, tapHist);
            int histCount = (int)mad(histSum, 1.0f, 0.5f) + 1;
#ifdef DARNER_STEADY
            // A count cannot be averaged over the four pixels: the one with the most weight gives it.
            float  topW = max(max(reprojW.x, reprojW.y), max(reprojW.z, reprojW.w));
            int    holdTop = (int)select(reprojW.w == topW, tapHist.w,
                                  select(reprojW.z == topW, tapHist.z, select(reprojW.x == topW, tapHist.x, tapHist.y)));
            holdTop = select(moverNear & (surfaceClass != LEAVES), min(holdTop, MOVER_KEEPS), holdTop);
            histCount = select(holdTop + 1 >= HOLD_WHOLE, HOLD_COUNT, holdTop + 1);
#endif

            float4 depthPenalty = mad(-0.5f * saturate(64.0f * relDz), motionFactor, 1.0f);
            float reprojConf = dot(reprojW, depthPenalty) * accNormalConf;

            // Load previous exposure, previous diffuse history, and half-res bilateral AO.
            prevExp = asfloat(prevExpBuf.Load(srv_bias(2u)));

#ifdef DARNER_STEADY
            float4 gDiffR;
            float4 gDiffG;
            float4 gDiffB;
            hold_taps(prevDiffTex, gatherUV, holdSpread, holdX, holdY, gDiffR, gDiffG, gDiffB);
#else
            float4 gDiffR = prevDiffTex.GatherRed(s1, gatherUV);
            float4 gDiffG = prevDiffTex.GatherGreen(s1, gatherUV);
            float4 gDiffB = prevDiffTex.GatherBlue(s1, gatherUV);
#endif
            float3 prevDiff = weighted_gather_rgb(reprojW, gDiffR, gDiffG, gDiffB) * prevExp;

            float3 cbMain512 = asfloat(cbMain_d(32).xyz);
            float  useRoughDisocc = asfloat(cbMain_d(13).w); // +208 .w
            float  specHistScale  = asfloat(cbMain_d(30).z); // +480 .z

            float conf = reprojConf;
            if (((matFlags & 23u) != 3u) & (useRoughDisocc > 0.0f) & !roughBit7 & (matId3 != 5u))
            {
                float4 gHalfZ = halfDepthAoTex.GatherGreen(s1, uv);
                float2 halfF = frac(mad(cbMain512.xy, uv, -0.5f));
                float2 halfOmf = 1.0f - halfF;
                float invSafeZ2 = 1.0f / max(0.00100000005f, linearZ);

                float4 halfPass = select(abs(gHalfZ - linearZ) * invSafeZ2 < 0.0500000007f, 1.0f, 0.0f);
                float4 hw = halfPass * float4(
                    halfF.y * halfOmf.x,
                    halfF.x * halfF.y,
                    halfF.x * halfOmf.y,
                    halfOmf.x * halfOmf.y);

                float halfAo = 1.0f;
                if (any(hw > 0.0f))
                {
                    float4 gHalfAo = halfDepthAoTex.GatherRed(s1, uv);
                    halfAo = dot(gHalfAo, hw) / (hw.x + hw.y + hw.z + hw.w);
                }

                float ao1 = saturate(halfAo);
                float ao2 = ao1 * ao1;
                float ao4 = ao2 * ao2;
                float prevRough2 = dot(reprojW, tapRough2);
                float2 cbMain176 = asfloat(cbMain_d(11).zw); // +176 .zw
                float invDenom = 1.0f / (cbMain176.x - cbMain176.y);
                invDenom = select(isinf(invDenom), abs(invDenom), invDenom);
                float roughRamp = saturate((abs(rough3 - prevRough2) - cbMain176.y) * invDenom);
                float roughMod = mad(cbMain512.z, rough3 - 1.0f, 1.0f);
                conf = (reprojConf * ao4) * roughRamp * roughMod;
            }

            float2 cbMain400 = asfloat(cbMain_d(25).xy);
            float roughMod4 = select(isMat1Or2 & (cbMain400.x > 0.0f), mad(cbMain400.y, 1.0f - rough4, rough4), rough4);

            specHistFactor = specHistScale * roughMod4;
            effHistCount = min((int)max(1.0f, 16.0f * conf * specHistFactor), histCount);
#ifndef DARNER_STEADY
            int maxHist = select(isMat1Or2, maxHistB, maxHistA);
            int clampedHist = min(maxHist, effHistCount);
            blendFactor = 1.0f - (1.0f / (float)clampedHist);
            // Leaves keep their diffuse light for longer than the title says; all else is mixed as before.
            lightFrames = surfaceClass == LEAVES ? max(effHistCount, min(LEAVES_KEEP, histCount)) : effHistCount;
            float lightFactor = 1.0f - (1.0f / (float)min(maxHist, lightFrames));
#else
            // Where the last frame reprojects onto this surface, at least STEADY_FRAMES frames of it are kept (scaled by
            // how well it reprojects, and never more than there are); on a surface that itself moves, STEADY_MOVING.
            int titleHist = effHistCount;
            float steadyFrames = lerp((float)STEADY_FRAMES, (float)STEADY_MOVING, saturate(STEADY_MOTION));
            int steady = (int)(steadyFrames * saturate(reprojConf));
            effHistCount = max(effHistCount, min(histCount, steady));
            // A history the search found is a pixel or two off: the floor's frames of it at most.
            effHistCount = select(searched, min(effHistCount, STEADY_FRAMES), effHistCount);
            // The floor holds only a history that still matches this frame's light: where it lies outside the like
            // pixels' gathers, the title's own length is used, with the history drawn into that range. Without this a
            // moving car's shade stayed on the road as a trail.
            steadyBlended = true;
            float3 curUse = curDiff;
            float3 prevUse = prevDiff;
            bool floorUp = effHistCount > titleHist;
            bool still = along;
            bool panWhole = holdTop >= HOLD_WHOLE;
            bool pan = !held & !searched & (holdTop >= 1) & (reprojConf >= PAN_CONF) & still;
            glossKept = held | pan;
            glossYoung = !panWhole;
            // Light that jumps is the probes' chance: a whole history is kept through it, at rest or not.
            glossFirm = glossKept & panWhole;
            glossFrames = select(panWhole, GLOSS_FRAMES, (float)max(4, 2 * (holdTop + 1)));
            [branch]
            if (!held & (pan | floorUp | (effHistCount <= STEADY_FILL)))
            {
                float3 mean;
                float3 spread;
                float  n;
                steady_moments(curDiffTex, depthTex, gbufMatTex, int2(pix), int2(maxCoord), curDiff, linearZ, cam8.xy, surfaceClass, expCur.x,
                               mean, spread, n);
                float3 prevC = steady_comp(prevDiff);
                float  light = dot(mean, LUMA_WEIGHTS);
                float  was = dot(prevC, LUMA_WEIGHTS);
                panned = pan & panWhole & (n >= STEADY_CLIP_MIN) & (light <= mad(PAN_RATIO, was, 9.99999975e-05f)) &
                         (was <= mad(PAN_RATIO, light, 9.99999975e-05f));
                [branch]
                if (!panned & still)
                {
                    float3 wideNow = mean;
                    float3 wideHist = prevC;
                    float3 fresh;
                    float  alike;
                    float  likes = hold_wide(curDiffTex, prevDiffTex, depthTex, gbufMatTex, prevDepthTex, int2(pix), int2(maxCoord),
                                             linearZ, cam8.xy, surfaceClass, expCur.x, prevExp,
                                             int2(floor(prevPixF + 0.5f)) - int2(pix), wideNow, wideHist, fresh, alike);
                    float  a = dot(wideNow, LUMA_WEIGHTS);
                    float  b = dot(wideHist, LUMA_WEIGHTS);
                    panned = pan & (likes >= WIDE_MIN) & (a <= mad(WIDE_RATIO, b, 9.99999975e-05f)) &
                             (b <= mad(WIDE_RATIO, a, 9.99999975e-05f));
                    panFrames = select(panWhole, (float)PAN_CHANCE, (float)(holdTop + 1));
                    float  limit = select(panned & panWhole, 1.0f, wide_limit(mean, fresh, alike));
                    mean *= limit;
                    curUse = steady_expand(steady_comp(curUse) * limit);
                }
                float3 room = mad(STEADY_CLIP * rsqrt(n), spread, mad(STEADY_CLIP_REL, mean, 9.99999975e-05f));
                if (floorUp & (n >= STEADY_CLIP_MIN) & any(abs(prevC - mean) > room))
                {
                    effHistCount = titleHist;
                    prevUse = steady_expand(clamp(prevC, mean - room, mean + room));
                }
                curUse = grain_smooth(curUse, mean, spread, n, (matFlags & 8u) != 0u);
                // With next to no history even so, the gather is averaged over its neighbours.
                if (effHistCount <= STEADY_FILL)
                {
                    curUse = steady_expand(mean);
                }
            }
            bool holdLong = false;
            [branch]
            if (held)
            {
                // A light that changes: the like pixels' new light against their history.
                float3 mean;
                float3 spread;
                float3 nowMean;
                float3 histMean;
                float  n;
                hold_moments(curDiffTex, prevDiffTex, depthTex, gbufMatTex, prevDepthTex, int2(pix), int2(maxCoord), curDiff, prevDiff,
                             linearZ, cam8.xy, surfaceClass, expCur.x, prevExp, mean, spread, nowMean, histMean, n, holdMask);
                float light = dot(nowMean, LUMA_WEIGHTS);
                float was = dot(histMean, LUMA_WEIGHTS);
                bool  fails = (n >= 2.0f) & ((light > mad(HOLD_RATIO, was, 9.99999975e-05f)) |
                                             (was > mad(HOLD_RATIO, light, 9.99999975e-05f)));
                bool   agreed = false;
                bool   alone = false;
                float3 toNew = 1.0f;
                [branch]
                if ((n >= 2.0f) & ((light > mad(WIDE_RATIO, was, 9.99999975e-05f)) | (was > mad(WIDE_RATIO, light, 9.99999975e-05f))))
                {
                    float3 wideNow = nowMean;
                    float3 wideHist = histMean;
                    float3 fresh;
                    float  alike;
                    float  likes = hold_wide(curDiffTex, prevDiffTex, depthTex, gbufMatTex, prevDepthTex, int2(pix), int2(maxCoord),
                                             linearZ, cam8.xy, surfaceClass, expCur.x, prevExp, int2(0, 0), wideNow, wideHist, fresh, alike);
                    float  a = dot(wideNow, LUMA_WEIGHTS);
                    float  b = dot(wideHist, LUMA_WEIGHTS);
                    alone = likes < WIDE_MIN;
                    [branch]
                    if (likes >= WIDE_MIN)
                    {
                        fails = select(light > was, a > mad(WIDE_RATIO, b, 9.99999975e-05f), b > mad(WIDE_RATIO, a, 9.99999975e-05f));
                        agreed = (a <= WIDE_MOST * b) & (b <= WIDE_MOST * a);
                        toNew = clamp(wideNow / max(wideHist, 9.99999975e-06f), 1.0f / WIDE_MOST, WIDE_MOST);
                    }
                }
                int   run = hold_run(holdTop);
                run = select(fails, run + select(light > was, 1, -1), run - sign(run));
                bool  whole = holdTop >= HOLD_WHOLE;
                bool  opened = whole & fails & ((run >= HOLD_UP) | (run <= -HOLD_DOWN));

                bool  brought = opened & agreed;
                // A surface too small to ask further off (a far ceiling) does not start over: its history is only
                // blended over fewer frames while the difference lasts.
                bool  eased = opened & alone;
                opened = opened & !agreed & !alone;
                run = select(brought, 0, run);

                // The history's own length, whatever the title's rule made of it.
                effHistCount = clamp(select(opened, HOLD_OPEN, histCount), 1, HOLD_COUNT);
                holdStored = select(opened, HOLD_OPEN, select(whole, hold_store(run), min(holdTop + 1, HOLD_WHOLE)));
                holdStored = select((effHistCount < HOLD_WHOLE) & (holdStored > effHistCount), effHistCount, holdStored);
                holdLong = (effHistCount >= HOLD_COUNT) & !eased;
                prevUse = select(brought, steady_expand(steady_comp(prevDiff) * toNew), prevDiff);
                curUse = select(effHistCount <= STEADY_FILL, steady_expand(mean),
                                grain_smooth(curDiff, mean, spread, n, (matFlags & 8u) != 0u));
            }
            else
            {
                holdStored = select(pan, min(holdTop + 1, HOLD_WHOLE), min(effHistCount, HOLD_WHOLE));
                // Leaves keep their matte light for longer than the title says here too (`light_nearby.hlsli`).
                if (surfaceClass == LEAVES)
                {
                    lightFrames = max(effHistCount, min(LEAVES_KEEP, histCount));
                    holdStored = max(holdStored, min(lightFrames, HOLD_WHOLE));
                }
            }
            int maxHist = select(isMat1Or2, maxHistB, maxHistA);
            int clampedHist = min(maxHist, effHistCount);
            blendFactor = 1.0f - (1.0f / (float)clampedHist);
            // The half-size picture keeps this length; the three lights of a whole history at rest are blended over
            // HOLD_FRAMES.
            holdBlend = blendFactor;
            blendFactor = select(holdLong, max(blendFactor, 1.0f - 1.0f / (float)HOLD_FRAMES), blendFactor);
            float lightFactor = max(blendFactor, 1.0f - (1.0f / (float)min(maxHist, lightFrames)));
#endif

            // Perceptually compressed HDR temporal blend for diffuse GI.
#ifdef DARNER_STEADY
            float3 prevComp = steady_comp(select(panned, prevDiff, prevUse));
            float3 curComp  = steady_comp(curUse);
            float  matteBlend = select(panned, max(lightFactor, 1.0f - 1.0f / panFrames), lightFactor);
#else
            float3 prevComp = select(prevDiff > 1.0f, sqrt(prevDiff), prevDiff);
            float3 curComp  = select(curDiff  > 1.0f, sqrt(curDiff),  curDiff);
            if (EARLY > 1 && surfaceClass != LEAVES && lightFrames <= EARLY)
            {
                curComp = light_round(int2(pix), int2(maxCoord), surfaceClass, N, pos, linearZ, rayDir, rayRight, rayDown, cam8.xy, curComp, expCur.x, lightFrames);
            }
            float  matteBlend = lightFactor;
#endif
            float3 blended  = lerp(curComp, prevComp, matteBlend);
            diffOut = select(blended > 1.0f, blended * blended, blended);
        }
    }
#ifdef DARNER_STEADY
    // No history at all (off screen last frame, or just uncovered): the neighbours' average.
    [branch]
    if (!steadyBlended & !lightNearby)
    {
        float3 near = steady_comp(steady_fill(curDiffTex, depthTex, gbufMatTex, int2(pix), int2(maxCoord), curDiff, linearZ, cam8.xy,
                                              surfaceClass, expCur.x));
        float3 wideNow = near;
        float3 wideHist = near;
        float3 fresh;
        float  alike;
        hold_wide(curDiffTex, prevDiffTex, depthTex, gbufMatTex, prevDepthTex, int2(pix), int2(maxCoord), linearZ, cam8.xy, surfaceClass,
                  expCur.x, prevExp, int2(0, 0), wideNow, wideHist, fresh, alike);
        diffOut = steady_expand(near * wide_limit(near, fresh, alike));
    }
#else
    if ((enableReproj != 0u) & !lightFound)
    {
        diffOut = light_released(light_round(int2(pix), int2(maxCoord), surfaceClass, N, pos, linearZ, rayDir, rayRight, rayDown, cam8.xy, light_pressed(curDiff), expCur.x, 1));
    }
#endif

    // 6. Store diffuse GI, signed linear depth, octahedral normal, and packed history metadata.
    float3 diffFinal = diffOut * expCur.y;
    uint giFlags = giFlagsTex.Load(int3(pix, 0)).y;
    bool hasSpec  = ((giFlags >> 2u) & 1u) != 0u;
    bool hasTrans = (giFlags & 8u) != 0u;

    if (packFlag != 0u)
    {
        RWTexture2D<float4> outDiffP = uavTab1_736;
#ifdef DARNER_STEADY
        // Where held or panned: up or down by the remainder, so that a move of less than half a step a frame is not lost.
        outDiffP[pix] = asfloat(select(held | panned, pack_rgb9e5_dice(diffFinal, hold_dice(uint2(pix), curDiff, linearZ)),
                                       pack_rgb9e5(diffFinal))).xxxx;
#else
        outDiffP[pix] = asfloat(pack_rgb9e5(diffFinal)).xxxx;
#endif
    }
    else
    {
        RWTexture2D<float4> outDiffU = uavTab1_704;
        outDiffU[pix] = float4(diffFinal, 0.0f);
    }

    RWTexture2D<float4> outLinearDepth = uavTab1_512;
    RWTexture2D<float4> outMeta        = uavTab1_544;
    RWTexture2D<float4> outNormalOct   = uavTab1_576;

    outLinearDepth[pix] = select(hasSpec, -linearZ, linearZ).xxxx;
    outNormalOct[pix]   = float4(encode_oct_unorm(N), 0.0f, 0.0f);

    uint rough2Packed = (uint)(0.428571463f * (float)roughBits3);
    if (lightNearby & (hasSpec | hasTrans))
    {
        lightFrames = min(lightFrames, NEARBY_KEEPS_MIRRORED);
    }
#ifdef DARNER_STEADY
    // (A light from nearby is not a whole history: that number has another meaning.)
    holdStored = select(lightNearby, min(lightFrames, HOLD_WHOLE - 1), holdStored);
    uint metaWord = (surfaceClass << 6u) | (rough2Packed << 4u) | (uint)clamp(holdStored, 1, 15);
#else
    uint metaWord = (surfaceClass << 6u) | (rough2Packed << 4u) | (uint)min(15, lightFrames);
#endif
    outMeta[pix] = asfloat(metaWord).xxxx;

    // Lazily compute shared tonemap parameters and view-ray alignment only when needed.
    uint packSpecFlag = cbTonemap_d(42).x;

    float tonemapScale = 0.0f;
    float viewAlign = 0.0f;
#ifdef DARNER_STEADY
    // (A leaf's neighbours differ by themselves.)
    bool gloss = (rough4 >= GLOSS_ROUGH) & ((matFlags & 8u) == 0u);
    glossKept = glossKept & gloss;
    bool glossHist = (blendFactor > 0.0f) | glossKept;
    // (One just uncovered may still look at what those further off have had.)
    bool glossSees = reprojInBounds & gloss;
    [branch]
    if (glossSees)
    {
        prevExp = asfloat(prevExpBuf.Load(srv_bias(2u)));
    }
    int2 glossShift = int2(floor(prevPixF + 0.5f)) - int2(pix);
    if (hasSpec | (hasTrans & (glossHist | gloss)))
#else
    if (hasSpec | (hasTrans & (blendFactor > 0.0f)))
#endif
    {
        tonemapScale = asfloat(cbTonemap_d(9).x) * expLutTex.Load(int3(0, 0, 0)).x;

#ifdef DARNER_STEADY
        if (glossHist)
#else
        if (blendFactor > 0.0f)
#endif
        {
            float3 pr0 = asfloat(cbMain_d(21).xyz);
            float3 pr1 = asfloat(cbMain_d(22).xyz);
            float3 pr2 = asfloat(cbMain_d(23).xyz);
            float2 prevNdc = float2(mad(prevUV.x, 2.0f, -1.0f), mad(prevUV.y, -2.0f, 1.0f));
            float3 prevRay = float3(
                mad(pr0.x, prevNdc.x, mad(pr0.y, prevNdc.y, pr0.z)),
                mad(pr1.x, prevNdc.x, mad(pr1.y, prevNdc.y, pr1.z)),
                mad(pr2.x, prevNdc.x, mad(pr2.y, prevNdc.y, pr2.z)));
            float3 prevDir = normalize(prevRay * negMaxPrevDepth);
            float3 curDir  = normalize(pos);
            viewAlign = saturate((-dot(curDir, prevDir) - 0.995000005f) * 200.000198f);
        }
    }

    // 7. Specular GI temporal accumulation.
    if (hasSpec)
    {
        float3 curSpec = curSpecTex.Load(int3(pix, 0)).xyz * expCur.x;
        float3 tmSpec  = tonemap_fwd(curSpec, tonemapScale);

#ifdef DARNER_STEADY
        // Under the hold, on a wide lobe: the like neighbours' mean while the history is short, as the matte light.
        bool holdGloss = held & (rough4 >= HOLD_ROUGH);
        [branch]
        if (holdGloss & (effHistCount <= STEADY_FILL) & (holdMask != 0u))
        {
            tmSpec = hold_fill(curSpecTex, int2(pix), int2(maxCoord), tmSpec, holdMask, expCur.x, tonemapScale);
        }
        float specFrames = glossFrames;
        float specAround = 0.0f;
        float specHad = 0.0f;
        float3 specBeside = -1.0f;
        [branch]
        if (gloss)
        {
            tmSpec = gloss_smooth(curSpecTex, prevSpecTex, depthTex, gbufMatTex, gbufNormTex, prevDepthTex, int2(pix), int2(maxCoord),
                                  tmSpec, N, linearZ, histZ, cam8.xy, surfaceClass, expCur.x, prevExp, tonemapScale, glossShift, glossSees,
                                  true, glossYoung, specFrames, specAround, specHad, specBeside);
        }
        if (glossHist)
#else
        if (blendFactor > 0.0f)
#endif
        {
#ifdef DARNER_STEADY
            float4 gSpecR;
            float4 gSpecG;
            float4 gSpecB;
            hold_taps(prevSpecTex, gatherUV, holdSpread, holdX, holdY, gSpecR, gSpecG, gSpecB);
#else
            float4 gSpecR = prevSpecTex.GatherRed(s1, gatherUV);
            float4 gSpecG = prevSpecTex.GatherGreen(s1, gatherUV);
            float4 gSpecB = prevSpecTex.GatherBlue(s1, gatherUV);
#endif
            // The previous depth's sign says whose colour the history holds: below 0 the probes', else
            // a ray's. Only the probes' may be blended here, or a ray's colour stays as a stain. Taps
            // that are all the probes' keep their weights; with none left the current sample is taken.
            float4 specW = select(prevProbe, reprojW, 0.0f);
            float  specSum = specW.x + specW.y + specW.z + specW.w;
            bool   anyProbe = specSum > 0.0f;
            specW = select(all(prevProbe), specW, specW / select(anyProbe, specSum, 1.0f));
            float3 prevSpec = weighted_gather_rgb(specW, gSpecR, gSpecG, gSpecB) * prevExp;
            float3 tmPrevSpec = tonemap_fwd(prevSpec, tonemapScale);
#ifdef DARNER_STEADY
            // The matte light's own length, not cut by the title's factor for the glossy history.
            float specKeep = (holdBlend * specHistFactor) * viewAlign;
            specKeep = select(holdGloss, max(specKeep, blendFactor * viewAlign), specKeep);
            tmPrevSpec = select(glossKept & (specBeside.x >= 0.0f), lerp(tmPrevSpec, specBeside, GLOSS_MIX), tmPrevSpec);
            specFrames = select(glossFirm, GLOSS_FRAMES, gloss_trail(specFrames, dot(tmPrevSpec, LUMA_WEIGHTS), specAround, specHad));
            specKeep = select(glossKept, max(specKeep * select(specFrames < GLOSS_LEAST, 0.0f, 1.0f), (1.0f - 1.0f / specFrames) * saturate(4.0f * viewAlign)), specKeep);
            tmSpec = lerp(tmSpec, tmPrevSpec, select(anyProbe, specKeep, 0.0f));
#else
            tmSpec = lerp(tmSpec, tmPrevSpec, select(anyProbe, (blendFactor * specHistFactor) * viewAlign, 0.0f));
#endif
        }

        float3 specFinal = tonemap_inv(tmSpec, tonemapScale) * expCur.y;
#ifdef DARNER_STEADY
        // Onto the 11/11/10-bit copy's grid by the remainder: the copy comes back as the next frame's history, and its
        // own conversion would cut the value off downward every frame.
        specFinal = select(holdGloss | glossKept, hold_round_copy(specFinal, hold_dice(uint2(pix), curSpec, linearZ)), specFinal);
#endif

        if (packSpecFlag != 0u)
        {
            RWTexture2D<float4> outSpec2P = uavTab1_608;
            outSpec2P[pix] = asfloat(pack_rgb9e5(specFinal)).xxxx;
        }
        else
        {
            RWTexture2D<float4> outSpec2U = uavTab1_800;
            outSpec2U[pix] = float4(specFinal, 0.0f);
        }

        RWTexture2D<float4> outSpecAlways = uavTab1_768;
        outSpecAlways[pix] = float4(specFinal, 0.0f);
    }

    // 8. Secondary specular / translucent GI temporal accumulation.
    float3 transFinal = 0.0f;
#ifdef DARNER_STEADY
    float  transDice = 0.5f;
#endif
    if (hasTrans)
    {
        float3 transVal = curTransTex.Load(int3(pix, 0)).xyz * expCur.x;

#ifdef DARNER_STEADY
        transDice = hold_dice(uint2(pix), transVal, linearZ);
        [branch]
        if (held & (effHistCount <= STEADY_FILL) & (holdMask != 0u) & (blendFactor > 0.0f))
        {
            transVal = tonemap_inv(hold_fill(curTransTex, int2(pix), int2(maxCoord), tonemap_fwd(transVal, tonemapScale), holdMask,
                                             expCur.x, tonemapScale), tonemapScale);
        }
        float transFrames = min(glossFrames, GLOSS_SECOND);
        float transAround = 0.0f;
        float transHad = 0.0f;
        float3 transBeside = -1.0f;
        [branch]
        if (gloss)
        {
            transVal = tonemap_inv(gloss_smooth(curTransTex, prevTransTex, depthTex, gbufMatTex, gbufNormTex, prevDepthTex, int2(pix),
                                                int2(maxCoord), tonemap_fwd(transVal, tonemapScale), N, linearZ, histZ, cam8.xy, surfaceClass,
                                                expCur.x, prevExp, tonemapScale, glossShift, glossSees, false, glossYoung, transFrames,
                                                transAround, transHad, transBeside), tonemapScale);
        }
        if (glossHist)
#else
        if (blendFactor > 0.0f)
#endif
        {
#ifdef DARNER_STEADY
            float4 gTR;
            float4 gTG;
            float4 gTB;
            hold_taps(prevTransTex, gatherUV, holdSpread, holdX, holdY, gTR, gTG, gTB);
#else
            float4 gTR = prevTransTex.GatherRed(s1, gatherUV);
            float4 gTG = prevTransTex.GatherGreen(s1, gatherUV);
            float4 gTB = prevTransTex.GatherBlue(s1, gatherUV);
#endif
            float4 tw = select((gTR + gTG + gTB) > 0.0f, reprojW, 0.0f);
            float twSum = tw.x + tw.y + tw.z + tw.w;
            if (twSum > 0.0f)
            {
                float3 prevTransRaw = weighted_gather_rgb(tw, gTR, gTG, gTB) / twSum;
                if (any(prevTransRaw > 0.0f))
                {
                    float3 tmTrans     = tonemap_fwd(transVal, tonemapScale);
                    float3 tmPrevTrans = tonemap_fwd(prevTransRaw * prevExp, tonemapScale);
#ifdef DARNER_STEADY
                    float transKeep = (holdBlend * specHistFactor) * viewAlign;
                    transKeep = select(held, max(transKeep, blendFactor * viewAlign), transKeep);
                    tmPrevTrans = select(glossKept & (transBeside.x >= 0.0f), lerp(tmPrevTrans, transBeside, GLOSS_MIX), tmPrevTrans);
                    transFrames = select(glossFirm, GLOSS_FRAMES, gloss_trail(transFrames, dot(tmPrevTrans, LUMA_WEIGHTS), transAround, transHad));
                    transKeep = select(glossKept, max(transKeep * select(transFrames < GLOSS_LEAST, 0.0f, 1.0f), (1.0f - 1.0f / transFrames) * saturate(4.0f * viewAlign)), transKeep);
                    tmTrans = lerp(tmTrans, tmPrevTrans, transKeep);
#else
                    tmTrans = lerp(tmTrans, tmPrevTrans, (blendFactor * specHistFactor) * viewAlign);
#endif
                    transVal = tonemap_inv(tmTrans, tonemapScale);
                }
            }
        }

        transFinal = transVal * expCur.y;
    }

    if (packSpecFlag != 0u)
    {
        RWTexture2D<float4> outSpecP = uavTab1_640;
#ifdef DARNER_STEADY
        // Where held: by the remainder, as the matte light.
        uint transPacked = select(held | glossKept, pack_rgb9e5_dice(transFinal, transDice), pack_rgb9e5(transFinal));
        outSpecP[pix] = select(hasTrans, asfloat(transPacked).xxxx, 0.0f);
#else
        outSpecP[pix] = select(hasTrans, asfloat(pack_rgb9e5(transFinal)).xxxx, 0.0f);
#endif
    }
    else
    {
        RWTexture2D<float4> outSpecU = uavTab1_672;
        outSpecU[pix] = float4(transFinal, 0.0f);
    }

    // 9. Half-resolution 6-5-5 temporal accumulation (even pixels only).
    if (((pix.x | pix.y) & 1u) == 0u)
    {
        uint2 halfPix = pix >> 1u;
        uint cur16 = curHalfTex.Load(int3(halfPix, 0)).x;
        float3 c = float3(
            saturate((float)(cur16 & 63u) * 0.0158730168f),
            saturate((float)((cur16 >> 6u) & 31u) * 0.0322580636f),
            saturate((float)((cur16 >> 11u) & 31u) * 0.0322580636f));

        if ((saturate(prevUV.x) == prevUV.x) & (saturate(prevUV.y) == prevUV.y))
        {
            uint2 prevHalfPix = uint2(round(prevPixF * 0.5f));
            uint prev16 = prevHalfTex.Load(int3(prevHalfPix, 0)).x;
            float3 p = float3(
                saturate((float)(prev16 & 63u) * 0.0158730168f),
                saturate((float)((prev16 >> 6u) & 31u) * 0.0322580636f),
                saturate((float)((prev16 >> 11u) & 31u) * 0.0322580636f));
#ifdef DARNER_STEADY
            c = lerp(c, p, holdBlend);
#else
            c = lerp(c, p, blendFactor);
#endif
        }

        uint p0 = (uint)(63.0f * saturate(c.x));
        uint p1 = (uint)(31.0f * saturate(c.y));
        uint p2 = (uint)(31.0f * saturate(c.z));
        uint packed16 = p0 | (p1 << 6u) | (p2 << 11u);

        RWTexture2D<float4> outHalfTex = uavTab1_832;
        outHalfTex[halfPix] = asfloat(packed16).xxxx;
    }
}
