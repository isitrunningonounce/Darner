//! Indirect execution's arguments, bounded before the GPU reads them. The
//! title's own compute passes write most of them; a pass we drop or
//! translate wrongly leaves whatever the memory held, and a draw of four
//! billion vertices or a dispatch past the host's limits runs until the
//! host resets the display driver. So active records are copied and clamped
//! on the GPU into a device-local scratch buffer, just before execution, by a
//! compute shader of ours (HLSL compiled by the system's compiler; a 5.1
//! shader with its root signature inside), leaving the title's argument and
//! count buffers untouched.
//!
//! Each clamp of a recording writes a place of the list's scratch buffer
//! of its own (`HostList::indirect_slot`), which stays in the common state
//! as the host copies do: what orders the record's write before the
//! clamp's read is the title's barrier to execute-indirect, widened to the
//! clamp's compute read (`crate::barriers` `Read::widen`), and the clamp's
//! write before the fetch one global barrier after it
//! (`crate::barriers::Wait::ClampAfter`). The budget's words are touched
//! by atomics only (in the source below), between clamps unordered. The
//! executions that read the scratch record no barrier of their own.
//!
//! When a count buffer is given, threads at or past `min(max, count)` return
//! immediately without charging the list's budget or reading uninitialized
//! tail slots. Each list has a budget (2^27 vertex instances or threads,
//! groups counted as 64 threads, mesh groups as 128): active records past it
//! run empty, saturating without 32-bit wraparound so a list of thousands of
//! garbage records cannot run for seconds either.
//!
//! A draw record of 2^23 or more vertices or indices an instance, and a
//! mesh record over 65,535 groups, is a slot the title has not filled (it
//! leaves all ones there): such a record runs empty and charges nothing.
//!
//! shortcut: the bounds (below 2^23 vertices an instance, 2^26 vertex
//! instances, 65,535 groups per dimension and 2^20 per dispatch,
//! one-dimensional mesh dispatches, the budget) cut legitimate work beyond them; raise them if
//! the title needs more.

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

use crate::host::{HostList, host};

// Written for both compilers `D3DCompile` may be: Microsoft's and, under
// Wine, vkd3d-shader's, which lacks `ByteAddressBuffer`/`RWByteAddressBuffer`
// methods, `[allow_uav_condition]`, and embedded `[RootSignature(...)]`.
// Root SRVs/UAVs take structured word buffers identically.
const SOURCE: &str = r#"
cbuffer Record : register(b0) {
    uint kind;
    uint stride;
    uint records;
    uint args_offset;
    // Bit 0: a count buffer bounds the records. Bit 2: one dispatch,
    // written as SPLIT records of at most 65,535 groups in x each. Bit 3:
    // the check below.
    uint has_count;
    // (In the check: the program's tag.)
    uint count_offset;
};
StructuredBuffer<uint> src_args : register(t0);
StructuredBuffer<uint> count_buf : register(t1);
RWStructuredBuffer<uint> dst_args : register(u0);
// The list's work so far (vertex instances, threads): past the budget,
// records run empty.
RWStructuredBuffer<uint> budget : register(u1);
static const uint BUDGET = 1u << 27;
// The vertices or indices an instance from which a draw record runs empty.
static const uint MOST_DRAW = 1u << 23;
// Groups of one dispatch; more run empty.
static const uint GROUPS = 1u << 20;
static const uint SPLIT = 4;
// Each group charges the budget once: the costs of its records go here,
// one thread charges their sum, saturating as each record would in lane
// order, and every thread then reads whether its own record fitted. A
// compare and swap per record, 64 threads racing for one word, cost a
// round for each record, and in memory the CPU maps (where the
// budget was) every atomic crosses the bus on a card of its own.
groupshared uint costs[64];
groupshared uint fits[64];
groupshared uint group_all_fit;
groupshared uint largest_asked;
groupshared uint all_asked;
groupshared uint changed_count;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID, uint gi : SV_GroupIndex) {
    uint eff_count = records;
    // Bit 3: the check of one dispatch record executed as made (one group,
    // diagnostics): budget word 7 counts a record that asks more than
    // 65,535 groups in a dimension, word 8 takes the largest x, word 9 the
    // highest tag of a program whose record did, word 10 the lowest, its bits
    // turned over (0: none). No record is active then: nothing else is
    // charged or written.
    if ((has_count & 8u) != 0) {
        if (id.x == 0) {
            uint at = args_offset / 4u;
            uint3 given = uint3(src_args[at], src_args[at + 1u], src_args[at + 2u]);
            uint was;
            if (max(given.x, max(given.y, given.z)) > 65535u) {
                InterlockedAdd(budget[7], 1u, was);
                InterlockedMax(budget[9], count_offset, was);
                InterlockedMax(budget[10], ~count_offset, was);
            }
            InterlockedMax(budget[8], given.x, was);
        }
        eff_count = 0;
    }
    bool split = (has_count & 4u) != 0;
    if ((has_count & 1u) != 0) {
        eff_count = min(eff_count, count_buf[count_offset / 4u]);
    }
    // Threads past the records take part in the group's charge (cost 0)
    // and store nothing.
    bool active = id.x < eff_count;
    uint stride_words = stride / 4u;
    uint src_at = (args_offset / 4u) + id.x * stride_words;
    uint dst_at = id.x * stride_words;
    uint rkind = kind;
    uint cost = 0;
    uint asked = 0;
    uint2 draw_counts = uint2(0, 0);
    uint3 groups = uint3(0, 0, 0);
    uint3 orig = uint3(0, 0, 0);
    if (gi == 0) {
        largest_asked = 0;
        all_asked = 0;
        changed_count = 0;
        group_all_fit = 0;
    }
    if (active && rkind <= 1) {
        // Draws: vertex or index count, then instances.
        uint2 want = uint2(src_args[src_at], src_args[src_at + 1u]);
        orig = uint3(want.x, want.y, 0u);
        // A record of MOST_DRAW vertices or indices an instance, or more, is
        // no draw of the title's (a slot it has not filled): it runs empty
        // and charges nothing (a window checker found 90 records of 2^24
        // vertices in one list).
        if (want.x >= MOST_DRAW) {
            want = uint2(0, 0);
        }
        uint count = want.x;
        uint instances = min(want.y, (1u << 26) / max(count, 1u));
        cost = count * instances;
        draw_counts = uint2(count, instances);
    } else if (active && rkind == 2) {
        uint3 given = uint3(src_args[src_at], src_args[src_at + 1u], src_args[src_at + 2u]);
        orig = given;
        uint3 g = min(given, uint3(65535u, 65535u, 65535u));
        // In parts: one dimension, and not the garbage of an argument
        // nothing wrote.
        // Over what the parts hold (above 3840x2160), they run full.
        if (split && g.y <= 1u && g.z <= 1u && given.x <= GROUPS) {
            g.x = min(given.x, SPLIT * 65535u);
        }
        // x * y fits 32 bits; the whole count may not.
        if (g.z != 0 && g.x * g.y > GROUPS / g.z) {
            g = uint3(0, 0, 0);
        }
        // A dispatch in parts is not charged to the list's budget: it is
        // bounded above (GROUPS, and SPLIT times 65,535 in x), and a list with
        // many of them at a large render size must not run the last empty.
        cost = split ? 0u : g.x * g.y * g.z * 64u;
        groups = g;
    } else if (active) {
        // Mesh dispatches: the console's are one-dimensional.
        uint3 g = uint3(src_args[src_at], src_args[src_at + 1u], src_args[src_at + 2u]);
        orig = g;
        // A record over the most a dispatch runs is a slot the title has
        // not filled (all ones): empty, and not counted as asked either.
        // As 65,535 groups, its meshlets would read through the garbage
        // beside it, past every buffer.
        if (g.x > 65535u) {
            g = uint3(0, 0, 0);
        }
        asked = g.x;
        g = uint3(g.x, min(g.y, 1u), min(g.z, 1u));
        cost = g.x * g.y * g.z * 128u;
        groups = g;
    }
    costs[gi] = cost;
    GroupMemoryBarrierWithGroupSync();
    if (active && rkind > 2 && asked != 0) {
        // Diagnostics, in the budget buffer's next words (below): the
        // largest group count a mesh record asked for, and the groups
        // asked in all.
        uint was;
        InterlockedMax(largest_asked, asked, was);
        InterlockedAdd(all_asked, min(asked, 1u << 24), was);
    }
    // The group's own records: none for a group past a count buffer's
    // count (an execution may ask for thousands and count a few), which
    // touches the budget not at all, as its threads did not before.
    uint first = id.x - gi;
    uint n = eff_count > first ? min(64u, eff_count - first) : 0u;
    if (gi == 0 && n > 0) {
        // Pre-sum the group's cost once, breaking immediately with sticky
        // `BUDGET + 1u` on overflow so `BUDGET - total_cost` can never
        // underflow or wrap 32-bit unsigned arithmetic. When the whole group
        // fits, the CAS retries in O(1) and skips the per-record `fits[]`
        // pass; otherwise we fall back to the exact lane-order saturating walk.
        uint total_cost = 0;
        for (uint j = 0; j < n; j++) {
            uint c = costs[j];
            if (c > BUDGET - total_cost) {
                total_cost = BUDGET + 1u;
                break;
            }
            total_cost += c;
        }
        if (total_cost == 0) {
            group_all_fit = 1u;
        } else {
            uint before;
            InterlockedOr(budget[0], 0, before);
            bool all_fit = false;
            while (before < BUDGET) {
                uint next;
                if (total_cost <= BUDGET - before) {
                    next = before + total_cost;
                    all_fit = true;
                } else {
                    all_fit = false;
                    next = before;
                    for (uint j = 0; j < n; j++) {
                        uint c = costs[j];
                        if (c > 0 && next < BUDGET) {
                            next = (BUDGET - next <= c) ? BUDGET : (next + c);
                        }
                    }
                }
                if (next == before) break;
                uint prev;
                InterlockedCompareExchange(budget[0], before, next, prev);
                if (prev == before) break;
                before = prev;
            }
            if (all_fit && before < BUDGET) {
                group_all_fit = 1u;
            } else {
                uint at = before;
                for (uint k = 0; k < n; k++) {
                    uint c = costs[k];
                    uint fit = 1;
                    if (c > 0) {
                        fit = (at < BUDGET && BUDGET - at >= c) ? 1u : 0u;
                        at = (at >= BUDGET || BUDGET - at <= c) ? BUDGET : (at + c);
                    }
                    fits[k] = fit;
                }
            }
        }
    }
    GroupMemoryBarrierWithGroupSync();
    bool over = active && group_all_fit == 0u && fits[gi] == 0u;
    if (active) {
        // Diagnostics, budget words 5 and 6: aggregate changed records in
        // group-shared memory instead of issuing per-thread global atomics,
        // reusing the cached original words instead of re-reading src_args.
        bool changed;
        if (rkind <= 1) {
            uint2 out2 = over ? uint2(0, 0) : draw_counts;
            changed = out2.x != orig.x || out2.y != orig.y;
        } else {
            uint3 out3 = over ? uint3(0, 0, 0) : groups;
            changed = out3.x != orig.x || out3.y != orig.y || out3.z != orig.z;
        }
        if (changed) {
            uint was;
            InterlockedAdd(changed_count, 1u, was);
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (gi == 0 && n > 0) {
        uint was;
        if (rkind > 2 && all_asked != 0) {
            InterlockedMax(budget[1], largest_asked, was);
            InterlockedAdd(budget[2], all_asked, was);
        }
        InterlockedAdd(budget[6], n, was);
        if (changed_count != 0) {
            InterlockedAdd(budget[5], changed_count, was);
        }
    }
    if (!active) {
        return;
    }
    if (rkind <= 1) {
        if (over) {
            draw_counts = uint2(0, 0);
        }
        dst_args[dst_at] = draw_counts.x;
        dst_args[dst_at + 1u] = draw_counts.y;
        for (uint off = 2u; off < stride_words; off += 1u) {
            dst_args[dst_at + off] = src_args[src_at + off];
        }
    } else {
        if (over) {
            groups = uint3(0, 0, 0);
        }
        if (split) {
            for (uint part = 0; part < SPLIT; part++) {
                uint before = part * 65535u;
                uint x = groups.x > before ? min(groups.x - before, 65535u) : 0u;
                dst_args[dst_at + part * 3u] = x;
                dst_args[dst_at + part * 3u + 1u] = groups.y;
                dst_args[dst_at + part * 3u + 2u] = groups.z;
            }
            return;
        }
        dst_args[dst_at] = groups.x;
        dst_args[dst_at + 1u] = groups.y;
        dst_args[dst_at + 2u] = groups.z;
        for (uint off = 3u; off < stride_words; off += 1u) {
            dst_args[dst_at + off] = src_args[src_at + off];
        }
    }
}
"#;

struct Clamp {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Clamp {}
// SAFETY: as above.
unsafe impl Sync for Clamp {}

fn clamp() -> Option<&'static Clamp> {
    static CLAMP: std::sync::OnceLock<Option<Clamp>> = std::sync::OnceLock::new();
    CLAMP
        .get_or_init(|| match make() {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::warn!(error = %e, "no argument clamp: indirect execution dropped");
                None
            }
        })
        .as_ref()
}

/// A clamp pipeline made on `device`, before [`host`] is set: for what the
/// host says of itself in its cached blob while the host device is made
/// (`crate::pipeline::blobs::refuse_broken_vkd3d`).
pub(crate) fn pipeline_on(device: &ID3D12Device) -> Option<ID3D12PipelineState> {
    make_for(device).ok().map(|c| c.pso)
}

/// The clamp's pipeline: one of our own that any run can make, for what
/// the host says of itself in a pipeline's cached blob
/// (`crate::pipeline::blobs`).
pub(crate) fn own_pipeline() -> Option<&'static ID3D12PipelineState> {
    clamp().map(|c| &c.pso)
}

fn make() -> windows::core::Result<Clamp> {
    let device = &host().ok_or_else(windows::core::Error::empty)?.device;
    make_for(device)
}

fn make_for(device: &ID3D12Device) -> windows::core::Result<Clamp> {
    make_from(device, SOURCE)
}

/// The clamp compiled from `source`.
fn make_from(device: &ID3D12Device, source: &str) -> windows::core::Result<Clamp> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; out pointers ours.
    let compiled = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("clamp"),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = compiled {
        if let Some(errors) = errors {
            // SAFETY: the blob's own bytes.
            let text = unsafe {
                std::slice::from_raw_parts(
                    errors.GetBufferPointer().cast::<u8>(),
                    errors.GetBufferSize(),
                )
            };
            tracing::warn!("argument clamp: its shader did not compile: {}", String::from_utf8_lossy(text));
        }
        return Err(e);
    }
    let code = code.ok_or_else(windows::core::Error::empty)?;
    let root = root_signature(device)?;
    // SAFETY: the blob's own bytes.
    unsafe {
        let bytes =
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        let pso = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: bytes.as_ptr().cast(),
                BytecodeLength: bytes.len(),
            },
            ..Default::default()
        })?;
        Ok(Clamp { root, pso })
    }
}

/// Constants b0 (six words), SRVs t0..t1, and UAVs u0..u1.
fn root_signature(device: &ID3D12Device) -> windows::core::Result<ID3D12RootSignature> {
    crate::host::root_signature_from_params(
        device,
        &[
            crate::host::root_param_constants(0, 6),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 1),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
            crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 1),
        ],
    )
}

/// Minimum record byte stride for a supported PC indirect argument `kind`.
fn min_stride(kind: u32) -> Option<u32> {
    match kind {
        0 => Some(16),
        1 => Some(20),
        2 | 10 => Some(12),
        _ => None,
    }
}

/// Validates record alignment and returns the scratch byte size `stride * records`.
fn validate_layout(
    (kind, stride, records): (u32, u32, u32),
    src_offset: u64,
    count_offset: Option<u64>,
) -> Option<u64> {
    let min = min_stride(kind)?;
    if stride < min || !stride.is_multiple_of(4) || !src_offset.is_multiple_of(4) {
        return None;
    }
    if count_offset.is_some_and(|off| !off.is_multiple_of(4)) {
        return None;
    }
    let bytes = u64::from(stride).checked_mul(u64::from(records))?;
    (bytes <= u64::from(u32::MAX)).then_some(bytes)
}

/// The parts [`bound_split`] makes of a dispatch, the most groups of each,
/// and the bytes between them. Four: the final gather runs up to eight
/// groups per 16x16 tile (four in checkerboard mode), 259,200 at a native
/// 3840x2160 render (261,120 padded to 2176 lines). With two parts
/// (131,070) a full-rate gather there fell back to one clamped part and
/// most of the screen kept stale indirect light: a dark overlay at native
/// 4K, seen in rain. Each extra part costs an ExecuteIndirect even when
/// empty. Must match `SPLIT` in [`SOURCE`].
pub(crate) const SPLIT: u32 = 4;
pub(crate) const PART: u32 = 65_535;
pub(crate) const PART_BYTES: u64 = 12;

/// Records, in `list`, the non-destructive clamp of the record at `src` of
/// one dispatch that a program with a group base runs
/// (`darner_shader::emit::USER_GROUP_BASE`), one of [`OVER`], into a
/// device-local scratch buffer ([`record_clamp_at`]): [`SPLIT`]
/// records follow each
/// other in the scratch buffer, of which the first has the first [`PART`]
/// groups in x and the next the ones after (empty if there are none). The
/// console runs 115,200 groups in one dispatch (the title's final
/// gather of indirect light: 8 for each 16x16 tile of 2560x1440); clamped
/// to what the host runs, the tiles at the bottom of the screen kept what
/// they showed before. The scratch buffer, and where in it the records are.
pub(crate) fn bound_split(list: &HostList, src: (&ID3D12Resource, u64)) -> Option<(ID3D12Resource, u64)> {
    let spec = (2, 12, 1);
    validate_layout(spec, src.1, None)?;
    let (c, budget) = (clamp()?, list.budget()?);
    let bytes = u64::from(SPLIT) * PART_BYTES;
    let (dst, at) = list.indirect_slot(bytes)?;
    clamp_into_at(list, c, (&dst, at), budget, src, None, spec, IN_PARTS).then_some((dst, at))
}

/// Bits of the clamp's `has_count`.
const IN_PARTS: u32 = 4;
/// The check of a record executed as made ([`record_check`]).
#[cfg(feature = "diagnostics")]
const CHECK: u32 = 8;

/// Why an indirect dispatch of a program with a group base is executed as
/// the title made it, not in parts ([`bounded`]): what keeps its record at
/// or below [`PART`] groups in x at every render size the layer gives (at
/// most 3840x2160: 240 x 136 tiles of 16 pixels), or that nothing read
/// says it can pass them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Bound {
    /// The CPU writes the count and caps it: the batch cull's blocks
    /// (at most 17 and 1,024).
    Cpu = 0,
    /// The writer adds a fixed amount once per group of a dispatch of its
    /// own (the classified gathers, at most 9,180 at 2160p; the
    /// reconstruction, 1,170 at 1080p; the water simulation, 1,024).
    Writer = 1,
    /// The writer adds once per 16x16 tile of the screen (at most 32,640).
    Screen = 2,
    /// No bound is read for it, and nothing read says its record can pass
    /// the limit (it is not one of [`OVER`]); a diagnostics build checks
    /// every such record ([`record_check`]).
    Unread = 3,
    /// One of [`OVER`] whose record's bound follows from the size of the
    /// images it works on, which at this dispatch keep it at or below
    /// [`PART`] ([`SIZED`]).
    Size = 4,
}

/// Where the size that bounds the record of a program of [`OVER`] is read
/// ([`SIZED`]): the most groups its record has for each tile of the screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct BySize {
    /// A tile's width and height in pixels.
    tile: u32,
    /// The most groups for each tile.
    groups: u32,
    /// The byte offset, in the program's second table, of the view of an
    /// image it reads or writes at the pixels of its tiles.
    pub(crate) image: u64,
    /// The image is read or written at the pixels of the traced picture, and
    /// each group works on its own part of it: the image's size alone bounds
    /// the record, at half-size tracing (where a tile has a quarter of the
    /// groups) as at full size. So it does for the final gathers, whose tile
    /// list is sized from the render size, rounded up to whole tiles.
    traced: bool,
}

/// The byte offset of the full-size scene depth's view in the scene's table,
/// the first of the programs of [`SIZED`]. Where no texture is there, the
/// size is not known and the dispatch is split.
pub(crate) const SCENE_DEPTH: u64 = 752 * 4;

/// The programs of [`OVER`] whose record is bounded by the render size, by
/// hash, in order. Read in the programs that write their records:
/// - The reflections' passes run a list of 16x16 tiles, 4 groups for each (1
///   where they trace at half size; the resolves always 4, but for the second
///   water resolve, `9a33a94e28209a2f`: 1 there, on an image of the full
///   size). One group of the list's writer covers one tile and appends it at
///   most once. The shader bin builder, the rays that are not binned and the
///   resolves of traced hits have groups of half the size: 8 for each (2 at
///   half size).
/// - The reflections' blur and history passes run a list of 8x8 tiles, one
///   group for each, which the opaque resolves write.
/// - The final gathers run a list of 16x16 tiles, 8 groups for each (4 in
///   checkerboard mode, which is not known here). The material tile
///   classifier (`bad01f53f53248e5`) puts each tile in one class's list.
/// - The transmission volumetrics run lists of 8x8 tiles, one group for each.
///   Their writer (`1aa247ed3653b616`) adds a tile at most once to each, from
///   a mask of a bit a tile. The mask's size is not read: here it is taken as
///   the picture's, rounded up to 128 pixels, the coarsest tile of the pass
///   that clears it. Their temporal pass has the reflections' list: 4 groups
///   for each 16x16 tile (1 at half size).
/// - The decal passes run a list of 8x8 tiles, one group for each. One group
///   of the classifier covers one tile and adds it to one of two lists; the
///   passes between only take tiles out.
///
/// One is here without its writer read, `731a39171b568298`, the heat haze: 4
/// groups for each entry of a list of 16x16 tiles, whose writer was not found.
/// That it names a tile once is likely, not read. Up to 2560x1440 it runs as
/// made, as it always did; above, it is split.
///
/// The other programs of [`OVER`] are always split. Ten are counted by
/// content: the shadow mask denoiser, the checkerboard shadow-ray tracer and
/// the ray tracers that run binned rays (up to 32 of them a group, and for
/// each bin a group that is not full: the bins' size is not known here). For
/// the transmission pass the writer of the tile list was not found. A bound
/// that is wrong shows as black tiles (issue 666), so add a program that is
/// split today only with its writer read.
const SIZED: &[(&str, BySize)] = &[
    ("03e3e26783a5799b", BySize { tile: 16, groups: 4, image: 288, traced: false }), // The ray budget cull (binned)
    ("049459e0c78e0d50", BySize { tile: 16, groups: 4, image: 448, traced: true }), // The water ray pre-pass without screen-space tracing
    ("068786c4b7e04851", BySize { tile: 16, groups: 4, image: 320, traced: false }), // The alpha temporal resolve (another form)
    ("09a73f5bcb3ee2e8", BySize { tile: 16, groups: 4, image: 128, traced: true }), // The ray budget fill
    ("0fa0a1fcb90a8d21", BySize { tile: 16, groups: 8, image: 512, traced: true }), // The visibility-buffer rays (shader binning)
    ("0ffd3b911e35e7d0", BySize { tile: 16, groups: 4, image: 544, traced: false }), // The first opaque temporal resolve with frame statistics
    ("1069ceb574bc92ca", BySize { tile: 16, groups: 4, image: 320, traced: false }), // The plain alpha resolve
    ("11276d0c8bbe180a", BySize { tile: 16, groups: 4, image: 448, traced: true }), // The water ray pre-pass
    ("1f1fbd86759b3da2", BySize { tile: 8, groups: 1, image: 32, traced: false }), // The decal classification reducer (scalar form)
    ("2d16a9b30ad8b6bb", BySize { tile: 8, groups: 1, image: 96, traced: false }), // The reflection blur and history update
    ("2dc364df5d3278b8", BySize { tile: 16, groups: 8, image: 480, traced: true }), // The final gather (form 0110)
    ("3257f01e42c55983", BySize { tile: 16, groups: 8, image: 320, traced: true }), // The voxel resolve of traced hits
    ("34992f2b65a789a5", BySize { tile: 16, groups: 4, image: 544, traced: false }), // The alpha temporal resolve
    ("381b0f5373ee35d4", BySize { tile: 16, groups: 8, image: 320, traced: true }), // The resolve of traced hits from the visibility buffer
    ("381ef16494cc782d", BySize { tile: 16, groups: 8, image: 512, traced: true }), // The visibility-buffer rays (shader binning, far field)
    ("3b91b8b7fbd36f87", BySize { tile: 16, groups: 8, image: 384, traced: true }), // The water resolve of traced hits from the G-buffer
    ("3c9d23fa83d63d43", BySize { tile: 16, groups: 4, image: 480, traced: false }), // The opaque temporal resolve (second form)
    ("4031c6c05fa7ec48", BySize { tile: 16, groups: 4, image: 480, traced: false }), // The plain opaque resolve
    ("441c0b3940ddfa2d", BySize { tile: 16, groups: 4, image: 320, traced: false }), // The plain water resolve
    ("526c84818961beb6", BySize { tile: 16, groups: 8, image: 512, traced: true }), // The voxel rays
    ("5bd8c98d531f1ffb", BySize { tile: 16, groups: 4, image: 320, traced: false }), // The opaque upscale
    ("5dc3b25986622949", BySize { tile: 128, groups: 256, image: 480, traced: false }), // The transmission volumetrics
    ("6547aeeef562cc81", BySize { tile: 16, groups: 4, image: 544, traced: false }), // The first opaque temporal resolve
    ("6f225b641c5b0708", BySize { tile: 128, groups: 256, image: 480, traced: false }), // The transmission volumetrics (local lights)
    ("6fad2980c2774c90", BySize { tile: 8, groups: 1, image: 96, traced: false }), // The reflection history update
    ("70b205a9bd63b9f0", BySize { tile: 16, groups: 4, image: 224, traced: false }), // The alpha upscale
    ("7168dd781ca7efb9", BySize { tile: 16, groups: 4, image: 448, traced: false }), // The opaque ray pre-pass
    ("71883e40620a567a", BySize { tile: 16, groups: 4, image: 544, traced: false }), // The opaque temporal resolve with frame statistics
    ("731a39171b568298", BySize { tile: 16, groups: 4, image: 384, traced: false }), // The heat haze (its writer not found)
    ("780546beec578f2c", BySize { tile: 16, groups: 4, image: 320, traced: false }), // The water temporal resolve (another form)
    ("81c535cf85fd9fd5", BySize { tile: 16, groups: 4, image: 480, traced: false }), // The plain opaque resolve without frame statistics
    ("8673201660135e58", BySize { tile: 16, groups: 4, image: 192, traced: true }), // The water sky fallback
    ("88def822f75bd744", BySize { tile: 16, groups: 4, image: 288, traced: true }), // The ray budget cull
    ("89ed0b981f99573c", BySize { tile: 16, groups: 4, image: 320, traced: true }), // The volumetrics resolve
    ("940c2635dc1312f4", BySize { tile: 16, groups: 8, image: 480, traced: true }), // The final gather (form 1110)
    ("9a33a94e28209a2f", BySize { tile: 16, groups: 4, image: 512, traced: false }), // The second water temporal resolve
    ("a1e398046e064c21", BySize { tile: 16, groups: 4, image: 224, traced: false }), // The water upscale with blur
    ("a6478bc7f3711c07", BySize { tile: 16, groups: 8, image: 384, traced: true }), // The opaque resolve of traced hits from the G-buffer
    ("b1ef93ea4cf24e66", BySize { tile: 16, groups: 4, image: 320, traced: false }), // The opaque upscale (another form)
    ("b7953a05b189dfc1", BySize { tile: 16, groups: 4, image: 192, traced: true }), // The alpha sky fallback
    ("b96880482a17f632", BySize { tile: 8, groups: 1, image: 32, traced: false }), // The decal classification reducer (vector form)
    ("bb85ae39b74872a7", BySize { tile: 16, groups: 8, image: 384, traced: true }), // The alpha resolve of traced hits from the G-buffer
    ("c2e79432ea3aa5fe", BySize { tile: 16, groups: 4, image: 320, traced: false }), // The opaque upscale (another form)
    ("c4183d3cbee28e8e", BySize { tile: 8, groups: 1, image: 192, traced: false }), // The projected-decal resolve (vector form)
    ("c6e25bcbf786246b", BySize { tile: 16, groups: 4, image: 320, traced: false }), // The opaque upscale (another form)
    ("c7fd991b910dc7fe", BySize { tile: 16, groups: 4, image: 352, traced: true }), // The transmission volumetrics' temporal pass
    ("cdaa46da629ca631", BySize { tile: 16, groups: 4, image: 544, traced: false }), // The first water temporal resolve
    ("d2b169b82f67ec5b", BySize { tile: 16, groups: 4, image: 448, traced: false }), // The alpha ray pre-pass
    ("dce085c07b9414b6", BySize { tile: 8, groups: 1, image: 96, traced: false }), // The reflection blur
    ("dd411d22d78b3625", BySize { tile: 16, groups: 4, image: 96, traced: false }), // The ray bin builder
    ("e4a9f58e3acfcf7b", BySize { tile: 8, groups: 1, image: 192, traced: false }), // The projected-decal resolve (scalar form)
    ("edb8e66237fc38e6", BySize { tile: 16, groups: 4, image: 448, traced: true }), // The alpha ray pre-pass with screen-space tracing
    ("efa08e9c39dd660b", BySize { tile: 16, groups: 4, image: 288, traced: false }), // The water upscale
    ("f41afb810c1e29c6", BySize { tile: 16, groups: 8, image: 96, traced: true }), // The shader bin builder
    ("fd8393c7f4e0e3da", BySize { tile: 16, groups: 4, image: 448, traced: true }), // The plain opaque ray pre-pass
];

/// How the render size bounds the record of program `hash`, if it does.
pub(crate) fn sized(hash: &str) -> Option<BySize> {
    SIZED.binary_search_by(|(h, _)| (*h).cmp(hash)).ok().map(|i| SIZED[i].1)
}

impl BySize {
    /// The most groups of a record for a `width` x `height` screen. A pixel
    /// is added to both, for a size that was rounded down on its way; not to
    /// an image that itself holds every pixel the groups work on.
    fn most(self, (width, height): (u64, u32)) -> u64 {
        let more = u64::from(!self.traced);
        let tiles = |n: u64| n.saturating_add(more).div_ceil(u64::from(self.tile));
        tiles(width).saturating_mul(tiles(u64::from(height))).saturating_mul(u64::from(self.groups))
    }

    /// Whether no record can pass [`PART`] groups with images of these sizes
    /// (the scene's depth and the program's own image). The larger decides:
    /// the program's may be of half the size its tiles are counted at. False,
    /// so the dispatch is split, if a size is not known.
    pub(crate) fn fits(self, sizes: [Option<(u64, u32)>; 2]) -> bool {
        sizes.iter().all(|size| {
            size.is_some_and(|(w, h)| w != 0 && h != 0 && self.most((w, h)) <= u64::from(PART))
        })
    }

    /// Whether no record can pass [`PART`] groups with a scene depth of size
    /// `scene` and the program's own image of size `image`. An image of the
    /// traced picture bounds the record alone.
    pub(crate) fn whole(self, scene: Option<(u64, u32)>, image: Option<(u64, u32)>) -> bool {
        self.fits([if self.traced { image } else { scene }, image])
    }
}

/// The programs whose indirect dispatches are executed in parts
/// ([`bound_split`]): by their writer's arithmetic the record can pass
/// [`PART`] groups in x at a render size the layer gives.
/// Those of [`SIZED`] are split only while the images they work on are large
/// enough for that.
/// The six marked "with the screen" are the reflection and screen-probe passes whose
/// records grow with the render size; they run a few times a frame. Every other program without a read bound
/// runs as the title made it ([`unread_in_parts`]).
/// Those marked "with Ray Reconstruction" were seen to run with it on, some of them in
/// place of the title's denoising passes. It traces reflections at full size, where the
/// writers of their tile lists add 4 groups for each 16x16 tile, and 8 for the shader bin
/// builder.
/// By hash, in order.
const OVER: &[&str] = &[
    "03e3e26783a5799b", // The ray budget cull (binned): with the screen at full-rate reflections
    "049459e0c78e0d50", // The water ray pre-pass without screen-space tracing: 129,600 at 2160p
    "068786c4b7e04851", // The alpha temporal resolve (another form): 129,600 at 2160p
    "0873f80dd84a3c5c", // The shadow rays (mixed): by content
    "08e50a381bf0a55d", // The visibility-buffer rays (binned, shared): by content
    "09a73f5bcb3ee2e8", // The ray budget fill, with Ray Reconstruction: 129,600 at 2160p
    "0ea6fac38d096770", // The shadow mask denoiser (packed LDS form): by content
    "0fa0a1fcb90a8d21", // The visibility-buffer rays (shader binning): 115,200 at 1440p
    "0ffd3b911e35e7d0", // The first opaque temporal resolve with frame statistics: 129,600 at 2160p
    "1069ceb574bc92ca", // The plain alpha resolve, with Ray Reconstruction: 129,600 at 2160p
    "11276d0c8bbe180a", // The water ray pre-pass, with Ray Reconstruction: 129,600 at 2160p
    "1f1fbd86759b3da2", // The decal classification reducer (scalar form): 129,600 at 2160p
    "2d16a9b30ad8b6bb", // The reflection blur and history update: 129,600 at 2160p
    "2dc364df5d3278b8", // The final gather (form 0110): 115,200 at 1440p
    "3257f01e42c55983", // The voxel resolve of traced hits: 115,200 at 1440p
    "34992f2b65a789a5", // The alpha temporal resolve: 129,600 at 2160p
    "381b0f5373ee35d4", // The resolve of traced hits from the visibility buffer: 115,200 at 1440p
    "381ef16494cc782d", // The visibility-buffer rays (shader binning, far field): 115,200 at 1440p
    "3b91b8b7fbd36f87", // The water resolve of traced hits from the G-buffer: 115,200 at 1440p
    "3c9d23fa83d63d43", // The opaque temporal resolve (second form): 129,600 at 2160p
    "4031c6c05fa7ec48", // The plain opaque resolve, with Ray Reconstruction: 129,600 at 2160p
    "41d9434155880e8a", // The visibility-buffer rays (binned, mixed): by content
    "441c0b3940ddfa2d", // The plain water resolve, with Ray Reconstruction: 129,600 at 2160p
    "51ada146938b49a2", // The shadow rays (shared): by content
    "526c84818961beb6", // The voxel rays: 115,200 at 1440p
    "559d9f0184e15fe3", // The checkerboard shadow-ray tracer: by content
    "5bd8c98d531f1ffb", // The opaque upscale: 129,600 at 2160p
    "5dc3b25986622949", // The transmission volumetrics: 129,600 at 2160p
    "6547aeeef562cc81", // The first opaque temporal resolve: 129,600 at 2160p
    "697f2629f7dc5be0", // The voxel rays (binned): by content
    "6d7fe7745ab9c6d8", // The visibility-buffer rays (binned, mixed, far field): with the screen
    "6f225b641c5b0708", // The transmission volumetrics (local lights): 129,600 at 2160p
    "6fad2980c2774c90", // The reflection history update: 129,600 at 2160p
    "70b205a9bd63b9f0", // The alpha upscale: 129,600 at 2160p
    "7168dd781ca7efb9", // The opaque ray pre-pass: with the screen
    "71883e40620a567a", // The opaque temporal resolve with frame statistics: 129,600 at 2160p
    "731a39171b568298", // The heat haze's scattering: 129,600 at 2160p if it fills the screen
    "780546beec578f2c", // The water temporal resolve (another form): 129,600 at 2160p
    "81c535cf85fd9fd5", // The plain opaque resolve without frame statistics: 129,600 at 2160p
    "8673201660135e58", // The water sky fallback, with Ray Reconstruction: 129,600 at 2160p
    "88def822f75bd744", // The ray budget cull: 129,600 at 2160p
    "89ed0b981f99573c", // The volumetrics resolve: 129,600 at 2160p
    "8e5d070d8d4793ea", // The visibility-buffer rays (binned, shared, far field): by content
    "940c2635dc1312f4", // The final gather (form 1110): 115,200 at 1440p
    "9a33a94e28209a2f", // The second water temporal resolve: 129,600 at 2160p
    "a1e398046e064c21", // The water upscale with blur: 129,600 at 2160p
    "a6478bc7f3711c07", // The opaque resolve of traced hits from the G-buffer: 115,200 at 1440p
    "b1ef93ea4cf24e66", // The opaque upscale (another form): 129,600 at 2160p
    "b7953a05b189dfc1", // The alpha sky fallback, with Ray Reconstruction: 129,600 at 2160p
    "b96880482a17f632", // The decal classification reducer (vector form)
    "bb85ae39b74872a7", // The alpha resolve of traced hits from the G-buffer: 115,200 at 1440p
    "c2e79432ea3aa5fe", // The opaque upscale (another form): 129,600 at 2160p
    "c4183d3cbee28e8e", // The projected-decal resolve (vector form)
    "c6e25bcbf786246b", // The opaque upscale (another form): 129,600 at 2160p
    "c7fd991b910dc7fe", // The transmission volumetrics' temporal pass: 129,600 at 2160p
    "cad2edef5ecea3ba", // The transmission pass: 129,600 at 2160p
    "cdaa46da629ca631", // The first water temporal resolve: 129,600 at 2160p
    "d2b169b82f67ec5b", // The alpha ray pre-pass: with the screen
    "dce085c07b9414b6", // The reflection blur: 129,600 at 2160p
    "dd411d22d78b3625", // The ray bin builder: with the screen
    "e4a9f58e3acfcf7b", // The projected-decal resolve (scalar form)
    "edb8e66237fc38e6", // The alpha ray pre-pass with screen-space tracing: 129,600 at 2160p
    "efa08e9c39dd660b", // The water upscale: 129,600 at 2160p
    "f22a76fcb967ee59", // The screen-probe rays (binned, mixed, far field): with the screen
    "f41afb810c1e29c6", // The shader bin builder, with Ray Reconstruction: 115,200 at 1440p
    "fd8393c7f4e0e3da", // The plain opaque ray pre-pass, with Ray Reconstruction: 129,600 at 2160p
];

/// The programs whose record's bound is read ([`Bound`]), by hash, in
/// order.
const BOUNDED: &[(&str, Bound)] = &[
    ("0184869d6e47e5fa", Bound::Writer), // The classified gather, class 8
    ("037ba4fa5aecbf89", Bound::Writer), // The classified gather, class 15
    ("06796b9a23b4a7b1", Bound::Writer), // The ray-marched local-light gather, class 13
    ("0a4eca09cad151c0", Bound::Writer), // The classified gather, class 31
    ("0d6e8ac93ccea91b", Bound::Writer), // The ray-marched local-light gather, class 6
    ("13f18b271bfdaca6", Bound::Writer), // The ray-marched local-light gather, class 28
    ("1ac5f63486c4698b", Bound::Writer), // The ray-marched local-light gather, class 30
    ("20ab5ea44cad8dca", Bound::Writer), // The ray-marched local-light gather, class 3
    ("26cf79a814c4a7c8", Bound::Writer), // The classified gather, class 25
    ("2854b7f2e22168ed", Bound::Screen), // The near-plane tile classifier (early out)
    ("2862e80ae0bfbd1f", Bound::Writer), // The classified gather, class 5
    ("2d1a812e23c2b70f", Bound::Writer), // The ray-marched local-light gather, class 11
    ("2dc1a06791036e46", Bound::Writer), // The ray-marched local-light gather, class 8
    ("374e035a642e7955", Bound::Screen), // The near-plane tile classifier (bounds check, early out)
    ("38c735dff962d023", Bound::Writer), // The sweep pass
    ("3b471c122be79b3e", Bound::Cpu), // The meshlet batch culler
    ("481d8caa494c661c", Bound::Writer), // The classified gather, class 22
    ("4a88a9732b2f30c4", Bound::Writer), // The ray-marched local-light gather, class 10
    ("4c97c2ac777ebc3c", Bound::Writer), // The ray-marched local-light gather, class 5
    ("4c9cd93d98b9347f", Bound::Writer), // The ray-marched local-light gather, class 15
    ("4fed4bf6248dbea2", Bound::Writer), // The ray-marched local-light gather, class 29
    ("542917a7b1af4dcd", Bound::Writer), // The ray-marched local-light gather, class 21
    ("5b919f378a79b1a1", Bound::Writer), // The ray-marched local-light gather, class 19
    ("5d31643ffcd84085", Bound::Writer), // The classified gather, class 27
    ("5d6ccbb896943e8f", Bound::Screen), // The near-plane tile classifier
    ("5e197ce95da2d6ad", Bound::Writer), // The ray-marched local-light gather, class 22
    ("63381c3250b287fa", Bound::Screen), // The spatial filter (standard form)
    ("6697dff15287e544", Bound::Writer), // The ray-marched local-light gather, class 16
    ("6f47c21364591991", Bound::Screen), // The near-plane tile classifier (bounds check)
    ("7398df71d31fc190", Bound::Writer), // The ray-marched local-light gather, class 4
    ("756fa3f4e4b4e935", Bound::Writer), // The classified gather, class 29
    ("764ca63daec9c616", Bound::Cpu), // The meshlet batch culler (paraboloid shadows)
    ("776d835da5ffa646", Bound::Writer), // The classified gather, class 18
    ("782e8e19cfa21ce1", Bound::Writer), // The ray-marched local-light gather, class 12
    ("7a071f906f98311b", Bound::Writer), // The ray-marched local-light gather, class 20
    ("7c1419b5888b6d38", Bound::Writer), // The classified gather, class 4
    ("7cd148448c6f5f5e", Bound::Screen), // The tile clear
    ("84eafa50504bc9ef", Bound::Writer), // The classified gather, class 16
    ("85f8e9aba7fde2a6", Bound::Writer), // The classified gather, class 20
    ("87df99711607dd60", Bound::Writer), // The classified gather, class 19
    ("8a7b68076089f7a8", Bound::Writer), // The classified gather, class 17
    ("8bbcbda6008eaa37", Bound::Writer), // The classified gather, class 2
    ("8d0899ce5fcf72a7", Bound::Writer), // The ray-marched local-light gather, class 9
    ("90f66a7ce8cd6085", Bound::Writer), // The classified gather, class 7
    ("9146291b38ea9ce1", Bound::Cpu), // The batch cull's argument set-up
    ("915ed81ea580a276", Bound::Writer), // The classified gather, class 3
    ("919bafe017d59512", Bound::Writer), // The classified gather, class 11
    ("95233550c259a69e", Bound::Writer), // The ray-marched local-light gather, class 31
    ("962a7cfc5520cf4f", Bound::Writer), // The ray-marched local-light gather, class 7
    ("982f3cccd5c04294", Bound::Writer), // The classified ray-march reconstruction (no alpha)
    ("9c15f00bc28065f6", Bound::Writer), // The ray-marched local-light gather, class 0
    ("9c6637ef8c1f1d96", Bound::Writer), // The classified gather, class 13
    ("a76402b7158613cf", Bound::Writer), // The classified gather, class 23
    ("a9983f75e1e974a1", Bound::Writer), // The ray-marched local-light gather, class 14
    ("aa1b3f9d32f16240", Bound::Screen), // The tile fill
    ("ab8bd5a9904baf76", Bound::Writer), // The ray-marched local-light gather, class 2
    ("b3077d23eaff71b8", Bound::Writer), // The classified gather, class 14
    ("b461734931c923ed", Bound::Writer), // The ray-marched local-light gather, class 18
    ("b4939788e50c1ed7", Bound::Writer), // The classified gather, class 12
    ("b90ad53ea8b086b0", Bound::Writer), // The ray-marched local-light gather, class 26
    ("bba90b2f0ff2eada", Bound::Writer), // The classified gather, class 9
    ("bc6ca78d5425c179", Bound::Writer), // The classified gather, class 1
    ("c33149466b5352ed", Bound::Writer), // The classified gather, class 28
    ("c5c4a7e31b5aa399", Bound::Writer), // The ray-marched local-light gather, class 27
    ("c7feccae4e01e454", Bound::Writer), // The classified gather, class 0
    ("ce30cb330ef34306", Bound::Writer), // The classified gather, class 10
    ("d1934235b4c1a802", Bound::Writer), // The ray-marched local-light gather, class 17
    ("d6328cc01ebc6026", Bound::Screen), // The tile fill (bounds check)
    ("d650520811a54b13", Bound::Screen), // The tile clear (bounds check)
    ("d9978c76c746d809", Bound::Writer), // The classified ray-march reconstruction (full)
    ("dafaedf3b3cf3c09", Bound::Writer), // The ray-marched local-light gather, class 1
    ("db18772fff8e2c62", Bound::Writer), // The classified gather, class 21
    ("dd1a1a8167ae636e", Bound::Writer), // The classified gather, class 24
    ("df3aef23e6df0b24", Bound::Writer), // The classified gather, class 6
    ("e1efefa86dc88889", Bound::Writer), // The time-step computation
    ("e5008781a83e9e6d", Bound::Writer), // The classified gather, class 26
    ("e510f34f4e2abadb", Bound::Writer), // The ray-marched local-light gather, class 23
    ("e71c92f2a86c8760", Bound::Writer), // The ray-marched local-light gather, class 24
    ("e8dae012dd07a9ba", Bound::Cpu), // The meshlet batch culler (paraboloid shadows, last frame)
    ("ede59e0c382bd4d9", Bound::Writer), // The classified gather, class 30
    ("fb251bdc3c450bd3", Bound::Writer), // The ray-marched local-light gather, class 25
    ("fc5e66f8f873d3bb", Bound::Cpu), // The meshlet batch culler (last frame)
    ("ff6fdf23ce0b9048", Bound::Screen), // The spatial filter
];

/// `DARNER_UNREAD_PARTS=1` (off by default): an indirect dispatch of a program whose record's
/// bound nothing read ([`Bound::Unread`]) is executed in parts, as from PR 704 until now.
/// Each such dispatch then costs a clamp pass, a barrier and [`SPLIT`] executions, and the
/// title makes hundreds a frame (the particle update, the draw batch builder): measured at
/// about 5 ms of the card's time a frame at 2560x1440. Off, they run as the title made them;
/// the programs known to pass [`PART`] groups ([`OVER`]) are still split, where their size
/// asks for it ([`SIZED`]).
pub(crate) fn unread_in_parts() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("DARNER_UNREAD_PARTS").is_ok_and(|v| matches!(v.trim(), "1" | "on"));
        tracing::info!(on, "indirect dispatches of programs without a read bound run in parts (DARNER_UNREAD_PARTS=1)");
        on
    })
}

/// Whether an indirect dispatch of program `hash` is executed as the title
/// made it at every size, and why: every program but those of [`OVER`] (for
/// which the size at the dispatch may still say so: [`sized`]).
pub(crate) fn bounded(hash: &str) -> Option<Bound> {
    if OVER.binary_search(&hash).is_ok() {
        return None;
    }
    Some(BOUNDED.binary_search_by(|(h, _)| (*h).cmp(hash)).map_or(Bound::Unread, |i| BOUNDED[i].1))
}

/// Diagnostics: in `list`, before the execution of the record at `src` of a
/// program [`bounded`] exempts, one group of the clamp's pipeline that reads
/// the record and notes in the list's budget words whether a dimension
/// passes [`PART`] (word 7), the largest x (word 8) and the highest and the
/// lowest `tag` of those that pass (words 9 and 10). It writes no record
/// and charges no budget: no barrier after it. The title's barrier that
/// orders the clamp's read of a record (`crate::barriers` `Read::widen`)
/// orders it. Replaces the list's compute root signature and pipeline
/// (callers bind theirs after). False, with nothing recorded, if the
/// record or the clamp is not there.
#[cfg(feature = "diagnostics")]
pub(crate) fn record_check(list: &HostList, (src, src_offset): (&ID3D12Resource, u64), tag: u32) -> bool {
    let Some(bytes) = validate_layout((2, 12, 1), src_offset, None) else { return false };
    let (Some(c), Some(budget)) = (clamp(), list.budget()) else { return false };
    // SAFETY: a live D3D12 buffer resource.
    let base = unsafe { src.GetGPUVirtualAddress() };
    let (src_gpu, args_offset) = match src_offset.checked_add(bytes).filter(|&end| end <= u64::from(u32::MAX)) {
        Some(_) => (base, src_offset as u32),
        None => (base + src_offset, 0),
    };
    if !src_gpu.is_multiple_of(4) || !budget.is_multiple_of(4) {
        return false;
    }
    list.note_op(|| "check (ours, the group counts of a record executed as made by its count's bound)".to_owned());
    let constants = [2u32, 12, 1, args_offset, CHECK, tag];
    // SAFETY: an open list; our root signature and pipeline; the record's
    // buffer and the list's budget words, live. Nothing is written but the
    // budget's words 7 to 10, by atomics.
    unsafe {
        let l = &list.list;
        l.SetComputeRootSignature(&c.root);
        l.SetPipelineState(&c.pso);
        l.SetComputeRootUnorderedAccessView(4, budget);
        l.SetComputeRoot32BitConstants(0, 6, constants.as_ptr().cast(), 0);
        l.SetComputeRootShaderResourceView(1, src_gpu);
        l.SetComputeRootShaderResourceView(2, src_gpu);
        // Not written in the check mode.
        l.SetComputeRootUnorderedAccessView(3, budget);
        l.Dispatch(1, 1, 1);
    }
    true
}

/// Diagnostics, from the budget words of a list's last run (word 7: exempt
/// records that asked more than [`PART`] groups in a dimension; word 8: the
/// largest x one asked; word 9: the highest tag of a program one of them was
/// of, its hash's first eight digits; word 10: the lowest, its bits turned
/// over), since the last report ([`over_programs`]).
#[cfg(feature = "diagnostics")]
pub(crate) static EXEMPT_ASKED: [std::sync::atomic::AtomicU64; 4] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// The programs [`EXEMPT_ASKED`] names, from its words 9 and 10: one, or the
/// lowest and the highest of two or more (those between are not named).
#[cfg(any(test, feature = "diagnostics"))]
pub(crate) fn over_programs(highest: u32, lowest_turned: u32) -> String {
    let lowest = !lowest_turned;
    if lowest == highest {
        format!("{highest:08x}")
    } else {
        format!("{lowest:08x} and {highest:08x} (the lowest and the highest; any between are not named)")
    }
}

/// The clamp into `list`'s scratch buffer `dst` from `at` bytes on, a place
/// no earlier clamp of the recording wrote (`HostList::indirect_slot`):
/// the scratch stays common, nothing orders the clamp's write after earlier
/// work (the title's barrier, widened, orders the record it reads), and one
/// global barrier orders it before the fetch.
#[allow(clippy::too_many_arguments)]
fn clamp_into_at(
    list: &HostList,
    c: &Clamp,
    (dst, at): (&ID3D12Resource, u64),
    budget: u64,
    src: (&ID3D12Resource, u64),
    count: Option<(&ID3D12Resource, u64)>,
    spec: (u32, u32, u32),
    how: u32,
) -> bool {
    // Only with `DARNER_CLAMP_DRAIN=1`; the layout is checked first, so a
    // clamp refused for its layout records no wait before it either.
    let drain = clamp_drain() && validate_layout(spec, src.1, count.map(|(_, off)| off)).is_some();
    if drain {
        crate::barriers::wait(list, crate::barriers::Wait::ClampBefore);
    }
    let recorded = record_clamp_at(c, &list.list, (dst, at), budget, src, count, spec, how);
    if recorded {
        crate::barriers::wait(list, crate::barriers::Wait::ClampAfter);
    }
    recorded
}

/// `DARNER_CLAMP_DRAIN=1` (off by default; diagnostic, for GPU hang
/// reports): a global barrier that waits for everything earlier in the
/// list before each clamp ([`crate::barriers::Wait::ClampBefore`]). A hang
/// at the wait after the clamp that moves to this one is earlier work's
/// (a title program that never ends); one that stays is the clamp's.
pub(crate) fn clamp_drain() -> bool {
    clamp_switches().0
}

/// `DARNER_CLAMP_LEGACY=1` (off by default; diagnostic, for GPU hang
/// reports): the clamp's waits are recorded as a legacy UAV barrier of no
/// resource instead of an enhanced global barrier
/// (`crate::barriers` `Wait::legacy_uav`), to rule out the driver's
/// handling of the global barrier to execute-indirect.
pub(crate) fn clamp_legacy() -> bool {
    clamp_switches().1
}

/// The two clamp switches, read once (at the device's making,
/// `crate::host`), with an info line when either is on.
pub(crate) fn clamp_switches() -> (bool, bool) {
    static ON: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = (
            darner_core::switch::on("DARNER_CLAMP_DRAIN"),
            darner_core::switch::on("DARNER_CLAMP_LEGACY"),
        );
        if let Some(line) = switches_line(on) {
            tracing::info!("{line}");
        }
        on
    })
}

/// The start line for the clamp switches `(drain, legacy)`, if either is on.
fn switches_line((drain, legacy): (bool, bool)) -> Option<String> {
    let mut on = Vec::new();
    if drain {
        on.push("DARNER_CLAMP_DRAIN: a wait for all earlier work before each indirect clamp");
    }
    if legacy {
        on.push("DARNER_CLAMP_LEGACY: the clamp's waits as legacy UAV barriers of no resource");
    }
    (!on.is_empty()).then(|| format!("indirect clamp diagnostics on ({})", on.join("; ")))
}

#[cfg(test)]
mod sized_tests {
    use super::*;

    const REFLECTIONS: &str = "71883e40620a567a";
    const DECALS: &str = "e4a9f58e3acfcf7b";

    fn whole(hash: &str, size: (u64, u32)) -> bool {
        sized(hash).unwrap().fits([Some(size), Some(size)])
    }

    #[test]
    fn the_tables_are_in_order_and_every_sized_program_is_one_that_can_pass_the_limit() {
        assert!(OVER.windows(2).all(|w| w[0] < w[1]));
        assert!(SIZED.windows(2).all(|w| w[0].0 < w[1].0));
        for (hash, _) in SIZED {
            assert_eq!(bounded(hash), None, "{hash}");
        }
    }

    #[test]
    fn programs_without_a_proven_bound_are_split_at_every_size() {
        for hash in [
            "0873f80dd84a3c5c",
            "08e50a381bf0a55d",
            "0ea6fac38d096770",
            "41d9434155880e8a",
            "51ada146938b49a2",
            "559d9f0184e15fe3",
            "697f2629f7dc5be0",
            "6d7fe7745ab9c6d8",
            "8e5d070d8d4793ea",
            "cad2edef5ecea3ba",
            "f22a76fcb967ee59",
        ] {
            assert!(OVER.contains(&hash) && sized(hash).is_none(), "{hash}");
        }
        assert_eq!(OVER.len(), SIZED.len() + 11);
    }

    #[test]
    fn the_bound_covers_every_tile_of_the_screen() {
        let (reflections, decals) = (sized(REFLECTIONS).unwrap(), sized(DECALS).unwrap());
        for (width, height) in [(1712u64, 960u32), (1920, 1080), (2560, 1440), (3440, 1440), (3840, 2160)] {
            let tiles = |n: u64| width.div_ceil(n) * u64::from(height).div_ceil(n);
            assert!(reflections.most((width, height)) >= 4 * tiles(16));
            assert!(decals.most((width, height)) >= tiles(8));
        }
        assert_eq!(reflections.most((2560, 1440)), 161 * 91 * 4);
        assert_eq!(decals.most((2560, 1440)), 321 * 181);
    }

    #[test]
    fn split_only_where_the_size_can_pass_the_limit() {
        for hash in [REFLECTIONS, DECALS] {
            for size in [(1280, 720), (1712, 960), (1920, 1080), (2560, 1440)] {
                assert!(whole(hash, size), "{hash} {size:?}");
            }
            for size in [(3440, 1440), (3840, 2160), (3840, 2176), (u64::MAX, u32::MAX)] {
                assert!(!whole(hash, size), "{hash} {size:?}");
            }
        }
    }

    #[test]
    fn an_unknown_or_empty_size_is_split() {
        let s = sized(REFLECTIONS).unwrap();
        let known = Some((1920, 1080));
        for sizes in [[None, None], [known, None], [None, known], [known, Some((0, 1080))], [Some((1920, 0)), known]] {
            assert!(!s.fits(sizes), "{sizes:?}");
        }
    }

    #[test]
    fn the_larger_image_decides() {
        let s = sized(REFLECTIONS).unwrap();
        assert!(!s.fits([Some((3840, 2160)), Some((1920, 1080))]));
        assert!(!s.fits([Some((1920, 1080)), Some((3840, 2160))]));
        assert!(s.fits([Some((2560, 1440)), Some((1280, 720))]));
    }

    #[test]
    fn an_image_of_the_traced_picture_decides_alone() {
        let whole = |hash: &str, image| sized(hash).unwrap().whole(Some((3840, 2160)), image);
        // Half-size tracing at 2160p: the bin builder's record is a quarter,
        // the resolve's is not.
        assert!(whole("f41afb810c1e29c6", Some((1920, 1080))));
        assert!(!whole("1069ceb574bc92ca", Some((1920, 1080))));
        assert!(!whole("f41afb810c1e29c6", Some((3840, 2160))));
        assert!(!whole("f41afb810c1e29c6", None));
    }

    #[test]
    fn the_final_gathers_run_whole_up_to_1080p() {
        for hash in ["2dc364df5d3278b8", "940c2635dc1312f4"] {
            // (The scene's depth is of no account.)
            let whole = |image| sized(hash).unwrap().whole(None, Some(image));
            assert!(OVER.contains(&hash) && whole((1280, 720)) && whole((1712, 960)), "{hash}");
            assert!(whole((1920, 1080)) && whole((1920, 1088)), "{hash}");
            assert!(!whole((1936, 1088)) && !whole((2560, 1440)), "{hash}");
        }
    }

    #[test]
    fn the_transmission_volumetrics_run_whole_up_to_1440p() {
        for hash in ["5dc3b25986622949", "6f225b641c5b0708", "c7fd991b910dc7fe"] {
            assert!(OVER.contains(&hash) && whole(hash, (1920, 1080)) && whole(hash, (2560, 1440)), "{hash}");
            assert!(!whole(hash, (3440, 1440)) && !whole(hash, (3840, 2160)), "{hash}");
        }
    }

    #[test]
    fn the_heat_haze_runs_whole_up_to_1440p() {
        let hash = "731a39171b568298";
        assert!(OVER.contains(&hash) && whole(hash, (1920, 1080)) && whole(hash, (2560, 1440)));
        assert!(!whole(hash, (3440, 1440)) && !whole(hash, (3840, 2160)));
        assert!(!sized(hash).unwrap().fits([None, Some((2560, 1440))]));
    }

    #[test]
    fn the_reflection_blur_is_split_above_1440p() {
        for hash in ["2d16a9b30ad8b6bb", "6fad2980c2774c90", "dce085c07b9414b6"] {
            assert!(OVER.contains(&hash) && whole(hash, (2560, 1440)), "{hash}");
            assert!(!whole(hash, (3440, 1440)) && !whole(hash, (3840, 2160)), "{hash}");
        }
    }
}

#[cfg(test)]
mod switch_tests {
    use super::switches_line;

    #[test]
    fn a_line_names_each_switch_on_and_none_when_both_are_off() {
        assert_eq!(switches_line((false, false)), None);
        let drain = switches_line((true, false)).unwrap();
        assert!(drain.contains("DARNER_CLAMP_DRAIN") && !drain.contains("DARNER_CLAMP_LEGACY"));
        let legacy = switches_line((false, true)).unwrap();
        assert!(legacy.contains("DARNER_CLAMP_LEGACY") && !legacy.contains("DARNER_CLAMP_DRAIN"));
        let both = switches_line((true, true)).unwrap();
        assert!(both.contains("DARNER_CLAMP_DRAIN") && both.contains("DARNER_CLAMP_LEGACY"));
    }
}

/// Records the clamp, the records written from `dst_at` bytes into `dst`,
/// with no barrier and no transition ([`record_passes`]). `how`:
/// [`IN_PARTS`], one dispatch in parts ([`bound_split`]); 0, not. False,
/// with nothing recorded, if the layout or the addresses do not fit the
/// clamp.
#[allow(clippy::too_many_arguments)]
fn record_clamp_at(
    c: &Clamp,
    l: &ID3D12GraphicsCommandList,
    (dst, dst_at): (&ID3D12Resource, u64),
    budget: u64,
    (src, src_offset): (&ID3D12Resource, u64),
    count: Option<(&ID3D12Resource, u64)>,
    (kind, stride, records): (u32, u32, u32),
    how: u32,
) -> bool {
    let Some(bytes) = validate_layout(
        (kind, stride, records),
        src_offset,
        count.map(|(_, off)| off),
    ) else {
        return false;
    };
    // SAFETY: live D3D12 buffer resources.
    let (src_base, dst_gpu) = unsafe { (src.GetGPUVirtualAddress(), dst.GetGPUVirtualAddress() + dst_at) };
    if !src_base.is_multiple_of(4) || !dst_gpu.is_multiple_of(4) || !budget.is_multiple_of(4) {
        return false;
    }
    let (src_gpu, args_offset) = match src_offset
        .checked_add(bytes)
        .filter(|&end| end <= u64::from(u32::MAX))
    {
        Some(_) => (src_base, src_offset as u32),
        None => {
            let Some(rebased) = src_base.checked_add(src_offset) else {
                return false;
            };
            (rebased, 0)
        }
    };
    let (count_gpu, has_count, count_offset) = match count {
        Some((buf, off)) => {
            // SAFETY: a live D3D12 buffer resource.
            let base = unsafe { buf.GetGPUVirtualAddress() };
            if !base.is_multiple_of(4) {
                return false;
            }
            match off.checked_add(4).filter(|&end| end <= u64::from(u32::MAX)) {
                Some(_) => (base, 1u32, off as u32),
                None => {
                    let Some(rebased) = base.checked_add(off) else {
                        return false;
                    };
                    (rebased, 1u32, 0u32)
                }
            }
        }
        None => (src_gpu, 0u32, 0u32),
    };
    let constants = [kind, stride, records, args_offset, has_count | how, count_offset];
    record_passes(c, l, budget, &[(src_gpu, count_gpu, dst_gpu, constants, records)]);
    true
}

/// One pass of the clamp: the source, count (or table) and destination
/// GPU addresses, its constants, and its records.
type Pass = (u64, u64, u64, [u32; 6], u32);

/// Records `passes` into `l`, the passes alone (the caller orders them,
/// [`clamp_into_at`]).
fn record_passes(c: &Clamp, l: &ID3D12GraphicsCommandList, budget: u64, passes: &[Pass]) {
    // Diagnostics: counted.
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(crate::copystat::C::IndirectBounded, 1);
    // SAFETY: an open list; our root signature and pipeline; live source,
    // count, scratch destination, and budget buffers. `src` and `count` stay
    // in `COMMON` / `GENERIC_READ` via implicit buffer promotion, and the
    // scratch destination stays `COMMON`, as the host copies do.
    unsafe {
        let mut bound = false;
        for &(src_gpu, count_gpu, dst_gpu, constants, records) in passes {
            if records == 0 {
                continue;
            }
            if !bound {
                l.SetComputeRootSignature(&c.root);
                l.SetPipelineState(&c.pso);
                l.SetComputeRootUnorderedAccessView(4, budget);
                bound = true;
            }
            l.SetComputeRoot32BitConstants(0, 6, constants.as_ptr().cast(), 0);
            l.SetComputeRootShaderResourceView(1, src_gpu);
            l.SetComputeRootShaderResourceView(2, count_gpu);
            l.SetComputeRootUnorderedAccessView(3, dst_gpu);
            l.Dispatch(records.div_ceil(64), 1, 1);
        }
    }
}

#[cfg(test)]
mod full_size_reflection_tests {
    use super::{PART, SPLIT, bounded, sized};

    /// Reflection passes of the full-size trace, and the groups each has for a 16x16 tile.
    const PASSES: [(&str, u32); 36] = [
        ("049459e0c78e0d50", 4),
        ("068786c4b7e04851", 4),
        ("09a73f5bcb3ee2e8", 4),
        ("0fa0a1fcb90a8d21", 8),
        ("0ffd3b911e35e7d0", 4),
        ("1069ceb574bc92ca", 4),
        ("11276d0c8bbe180a", 4),
        ("3257f01e42c55983", 8),
        ("381b0f5373ee35d4", 8),
        ("381ef16494cc782d", 8),
        ("3b91b8b7fbd36f87", 8),
        ("3c9d23fa83d63d43", 4),
        ("4031c6c05fa7ec48", 4),
        ("441c0b3940ddfa2d", 4),
        ("526c84818961beb6", 8),
        ("5bd8c98d531f1ffb", 4),
        ("6547aeeef562cc81", 4),
        ("70b205a9bd63b9f0", 4),
        ("780546beec578f2c", 4),
        ("81c535cf85fd9fd5", 4),
        ("8673201660135e58", 4),
        ("88def822f75bd744", 4),
        ("89ed0b981f99573c", 4),
        ("9a33a94e28209a2f", 4),
        ("a1e398046e064c21", 4),
        ("a6478bc7f3711c07", 8),
        ("b1ef93ea4cf24e66", 4),
        ("b7953a05b189dfc1", 4),
        ("bb85ae39b74872a7", 8),
        ("c2e79432ea3aa5fe", 4),
        ("c6e25bcbf786246b", 4),
        ("cdaa46da629ca631", 4),
        ("edb8e66237fc38e6", 4),
        ("efa08e9c39dd660b", 4),
        ("f41afb810c1e29c6", 8),
        ("fd8393c7f4e0e3da", 4),
    ];

    #[test]
    fn full_size_reflection_passes_run_in_parts_that_cover_native_4k() {
        // Padded 3840x2176.
        let tiles = (3840 / 16) * (2176 / 16);
        for (hash, groups) in PASSES {
            assert!(tiles * groups > PART, "{hash} can pass the limit");
            assert!(tiles * groups <= SPLIT * PART, "{hash} fits its parts");
            assert_eq!(bounded(hash), None, "{hash} is split");
        }
    }

    #[test]
    fn they_run_whole_where_their_images_are_small_enough() {
        let whole = |hash: &str, size| sized(hash).unwrap().fits([Some(size), Some(size)]);
        for (hash, groups) in PASSES {
            assert_eq!(sized(hash).unwrap().groups, groups, "{hash}");
            assert!(whole(hash, (1280, 720)) && whole(hash, (1712, 960)), "{hash}");
            assert_eq!(whole(hash, (2560, 1440)), groups == 4, "{hash}");
            assert!(!whole(hash, (3440, 1440)) && !whole(hash, (3840, 2160)), "{hash}");
        }
        // Full size at 1080p, and half-size tracing at 2160p: 65,280 groups.
        for size in [(1920, 1080), (1920, 1088)] {
            assert!(whole("f41afb810c1e29c6", size), "{size:?}");
        }
        assert!(!whole("f41afb810c1e29c6", (1936, 1088)));
    }
}

#[cfg(test)]
mod clamp_shader_tests {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_12_0, ID3DBlob};
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    use windows::core::{Interface, PCSTR, s};

    use super::{IN_PARTS, PART, SOURCE, SPLIT, make_for, over_programs, record_clamp_at};

    #[test]
    fn four_parts_cover_a_full_rate_final_gather_at_native_4k() {
        assert!(SOURCE.contains(&format!("static const uint SPLIT = {SPLIT};")), "shader and host agree");
        // Eight groups per 16x16 tile, padded 3840x2176.
        assert!((3840 / 16) * (2176 / 16) * 8 <= SPLIT * PART);
    }

    #[test]
    fn a_record_over_the_four_parts_fills_them() {
        // 460,800 groups at 5120x2880, 8 for each tile: one part ran.
        assert!((5120 / 16) * (2880 / 16) * 8 <= 1 << 20);
        assert!(SOURCE.contains("static const uint GROUPS = 1u << 20;"));
        assert!(SOURCE.contains("given.x <= GROUPS) {\n            g.x = min(given.x, SPLIT * 65535u);"));
    }

    #[test]
    fn the_check_names_the_lowest_and_the_highest_program_over_the_limit() {
        assert!(SOURCE.contains(
            "InterlockedMax(budget[9], count_offset, was);\n                InterlockedMax(budget[10], ~count_offset, was);"
        ));
        // The two words as the shader's maxima leave them.
        let named = |tags: &[u32]| {
            let most = |of: fn(u32) -> u32| tags.iter().map(|&t| of(t)).max().unwrap();
            over_programs(most(|t| t), most(|t| !t))
        };
        assert_eq!(named(&[0x66d8f8f6]), "66d8f8f6");
        for tags in [[0xcb6adcc6, 0x66d8f8f6], [0x66d8f8f6, 0xcb6adcc6]] {
            assert!(named(&tags).starts_with("66d8f8f6 and cb6adcc6 "));
        }
    }

    #[test]
    fn clamp_shader_compiles_and_uses_group_aggregated_atomics() {
        assert!(SOURCE.contains("InterlockedAdd(budget[6], n, was)"));
        assert!(SOURCE.contains("InterlockedAdd(budget[5], changed_count, was)"));
        assert!(!SOURCE.contains("InterlockedAdd(budget[6], 1u"));
        assert!(!SOURCE.contains("InterlockedAdd(budget[5], 1u"));
        assert!(SOURCE.contains("if (c > BUDGET - total_cost) {\n                total_cost = BUDGET + 1u;\n                break;\n            }"));

        let mut code: Option<ID3DBlob> = None;
        let mut errors: Option<ID3DBlob> = None;
        // SAFETY: static source string and entry/target literals live for the call.
        let res = unsafe {
            D3DCompile(
                SOURCE.as_ptr().cast(),
                SOURCE.len(),
                PCSTR::null(),
                None,
                None,
                s!("main"),
                s!("cs_5_1"),
                0,
                0,
                &mut code,
                Some(&mut errors),
            )
        };
        assert!(res.is_ok(), "indirect clamp shader failed to compile: {res:?}");
        let blob = code.expect("compiled DXBC blob");
        // SAFETY: valid COM blob returned by D3DCompile.
        assert!(unsafe { blob.GetBufferSize() } > 0);
    }

    #[test]
    #[ignore = "requires a D3D12 device"]
    fn clamp_shader_executes_bit_exact_on_hardware() {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain device creation on the default adapter.
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }
            .expect("D3D12CreateDevice failed");
        let device = device.expect("D3D12 device");
        let clamp = make_for(&device).expect("compile clamp pipeline");

        // Helper for a mapped shared UAV buffer (CPU write-back + GPU read/write).
        let make_shared = |bytes: u64| -> (ID3D12Resource, *mut u32) {
            let heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            let mut buf: Option<ID3D12Resource> = None;
            let mut ptr = std::ptr::null_mut();
            // SAFETY: plain creation and mapping of a CPU-accessible UAV buffer.
            unsafe {
                device
                    .CreateCommittedResource(
                        &heap,
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COMMON,
                        None,
                        &mut buf,
                    )
                    .expect("CreateCommittedResource failed");
                let b = buf.unwrap();
                b.Map(0, None, Some(&mut ptr)).expect("Map failed");
                std::ptr::write_bytes(ptr.cast::<u8>(), 0, bytes as usize);
                (b, ptr.cast::<u32>())
            }
        };

        // 1. Multi-group draw clamping fast path (70 records across 2 groups: 69 valid + 1 sentinel).
        let (src, src_p) = make_shared(4096);
        let (dst, dst_p) = make_shared(4096);
        let (budget, budget_p) = make_shared(256);
        // SAFETY: writing within the 4096-byte mapped src buffer (70 * 16 = 1120 bytes).
        unsafe {
            for i in 0..70u32 {
                let base = (i * 4) as usize;
                if i == 5 {
                    // Unfilled sentinel slot (>= 2^23) -> clamped to (0, 0), changed = true.
                    *src_p.add(base) = 1 << 24;
                    *src_p.add(base + 1) = 1;
                } else {
                    *src_p.add(base) = 100;
                    *src_p.add(base + 1) = 3;
                }
                *src_p.add(base + 2) = 7;
                *src_p.add(base + 3) = 11;
            }
        }

        // 1b. Single-group budget saturation slow path (deterministic lane order).
        let (ov_src, ov_src_p) = make_shared(256);
        let (ov_dst, ov_dst_p) = make_shared(256);
        let (ov_budget, ov_budget_p) = make_shared(256);
        // SAFETY: writing 4 draw records (64 bytes) and pre-seeding budget[0].
        unsafe {
            for i in 0..4u32 {
                let base = (i * 4) as usize;
                *ov_src_p.add(base) = if i == 3 { 0 } else { 500 };
                *ov_src_p.add(base + 1) = if i == 3 { 0 } else { 2 }; // cost = 1000 each
                *ov_src_p.add(base + 2) = i;
                *ov_src_p.add(base + 3) = i + 10;
            }
            // Room for 2,500 -> records 0 & 1 fit (2,000), record 2 overflows (1,000 > 500),
            // record 3 has cost 0 so still passes unchanged.
            *ov_budget_p.add(0) = (1u32 << 27) - 2_500;
        }

        // 2. Test compute split (IN_PARTS) for 115,200 groups in x.
        let (split_src, split_src_p) = make_shared(256);
        let (split_dst, split_dst_p) = make_shared(256);
        let (split_budget, split_budget_p) = make_shared(256);
        // SAFETY: writing 3 dwords into 256-byte buffer.
        unsafe {
            *split_src_p.add(0) = 115_200;
            *split_src_p.add(1) = 1;
            *split_src_p.add(2) = 1;
        }

        // 3. Test mesh indirect (rkind = 10) with 3 records: 2 valid (10, 50) + 1 invalid (0xFFFF_FFFF).
        let (mesh_src, mesh_src_p) = make_shared(256);
        let (mesh_dst, mesh_dst_p) = make_shared(256);
        let (mesh_budget, mesh_budget_p) = make_shared(256);
        // SAFETY: writing 9 dwords into 256-byte buffer.
        unsafe {
            *mesh_src_p.add(0) = 10;
            *mesh_src_p.add(1) = 1;
            *mesh_src_p.add(2) = 1;
            *mesh_src_p.add(3) = 50;
            *mesh_src_p.add(4) = 1;
            *mesh_src_p.add(5) = 1;
            *mesh_src_p.add(6) = u32::MAX;
            *mesh_src_p.add(7) = 1;
            *mesh_src_p.add(8) = 1;
        }

        // 4. Upper-bound saturation stress test: 64 active draw records each at the
        // max per-record draw cost (vertex_count = 1, instance_count = 1 << 26 -> cost = 2^26).
        // Combined with the source invariant check above, verifies that only the first 2
        // records (2 * 2^26 == BUDGET == 2^27) pass and records 2..64 are clamped to 0.
        let (wrap_src, wrap_src_p) = make_shared(4096);
        let (wrap_dst, wrap_dst_p) = make_shared(4096);
        let (wrap_budget, wrap_budget_p) = make_shared(256);
        // SAFETY: writing 64 * 16 = 1024 bytes into 4096-byte buffer.
        unsafe {
            for i in 0..64u32 {
                let base = (i * 4) as usize;
                *wrap_src_p.add(base) = 1;
                *wrap_src_p.add(base + 1) = 1u32 << 26;
                *wrap_src_p.add(base + 2) = i;
                *wrap_src_p.add(base + 3) = i + 1;
            }
        }

        // SAFETY: plain D3D12 command queue/list execution and fence sync.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .expect("CreateCommandQueue");
            let alloc: ID3D12CommandAllocator = device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .expect("CreateCommandAllocator");
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .expect("CreateCommandList");

            assert!(record_clamp_at(
                &clamp,
                &list,
                (&dst, 0),
                budget.GetGPUVirtualAddress(),
                (&src, 0),
                None,
                (0, 16, 70),
                0,
            ));
            assert!(record_clamp_at(
                &clamp,
                &list,
                (&ov_dst, 0),
                ov_budget.GetGPUVirtualAddress(),
                (&ov_src, 0),
                None,
                (0, 16, 4),
                0,
            ));
            assert!(record_clamp_at(
                &clamp,
                &list,
                (&split_dst, 0),
                split_budget.GetGPUVirtualAddress(),
                (&split_src, 0),
                None,
                (2, 12, 1),
                IN_PARTS,
            ));
            assert!(record_clamp_at(
                &clamp,
                &list,
                (&mesh_dst, 0),
                mesh_budget.GetGPUVirtualAddress(),
                (&mesh_src, 0),
                None,
                (10, 12, 3),
                0,
            ));
            assert!(record_clamp_at(
                &clamp,
                &list,
                (&wrap_dst, 0),
                wrap_budget.GetGPUVirtualAddress(),
                (&wrap_src, 0),
                None,
                (0, 16, 64),
                0,
            ));

            list.Close().expect("Close");
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("CreateFence");
            let event = CreateEventW(None, false, false, None).expect("CreateEventW");
            queue.Signal(&fence, 1).expect("Signal");
            fence.SetEventOnCompletion(1, event).expect("SetEventOnCompletion");
            WaitForSingleObject(event, INFINITE);
            let _ = CloseHandle(event);

            // Verify Case 1 (70 draws across 2 groups: record 5 sentinel -> 0, all 69 valid preserved).
            assert_eq!((*dst_p.add(0), *dst_p.add(1), *dst_p.add(2), *dst_p.add(3)), (100, 3, 7, 11));
            assert_eq!((*dst_p.add(5 * 4), *dst_p.add(5 * 4 + 1)), (0, 0));
            assert_eq!((*dst_p.add(69 * 4), *dst_p.add(69 * 4 + 1)), (100, 3));
            assert_eq!(*budget_p.add(0), 69 * 300);
            assert_eq!(*budget_p.add(1), 0, "non-mesh dispatch must not touch largest_asked");
            assert_eq!(*budget_p.add(2), 0, "non-mesh dispatch must not touch all_asked");
            assert_eq!(*budget_p.add(5), 1, "only sentinel draw changed");
            assert_eq!(*budget_p.add(6), 70, "all 70 draw records counted");

            // Verify Case 1b (budget saturation slow path).
            assert_eq!((*ov_dst_p.add(0), *ov_dst_p.add(1)), (500, 2));
            assert_eq!((*ov_dst_p.add(4), *ov_dst_p.add(5)), (500, 2));
            assert_eq!((*ov_dst_p.add(8), *ov_dst_p.add(9)), (0, 0));
            assert_eq!((*ov_dst_p.add(12), *ov_dst_p.add(13)), (0, 0));
            assert_eq!(*ov_budget_p.add(0), 1u32 << 27, "budget should saturate cleanly");
            assert_eq!(*ov_budget_p.add(5), 1, "only record 2 overflowed");
            assert_eq!(*ov_budget_p.add(6), 4, "all 4 records counted");

            // Verify Case 2 (compute split: 65535 + 49665 = 115200).
            assert_eq!((*split_dst_p.add(0), *split_dst_p.add(1), *split_dst_p.add(2)), (65_535, 1, 1));
            assert_eq!((*split_dst_p.add(3), *split_dst_p.add(4), *split_dst_p.add(5)), (49_665, 1, 1));
            assert_eq!((*split_dst_p.add(6), *split_dst_p.add(9)), (0, 0), "parts past the groups run empty");
            assert_eq!(*split_budget_p.add(0), 0, "a dispatch in parts is not charged to the budget");
            assert_eq!(*split_budget_p.add(5), 0);
            assert_eq!(*split_budget_p.add(6), 1);

            // Verify Case 3 (mesh: 10 + 50 valid, u32::MAX clamped to 0).
            assert_eq!((*mesh_dst_p.add(0), *mesh_dst_p.add(1), *mesh_dst_p.add(2)), (10, 1, 1));
            assert_eq!((*mesh_dst_p.add(3), *mesh_dst_p.add(4), *mesh_dst_p.add(5)), (50, 1, 1));
            assert_eq!((*mesh_dst_p.add(6), *mesh_dst_p.add(7), *mesh_dst_p.add(8)), (0, 0, 0));
            assert_eq!(*mesh_budget_p.add(0), 60 * 128);
            assert_eq!(*mesh_budget_p.add(1), 50, "largest_asked = 50");
            assert_eq!(*mesh_budget_p.add(2), 60, "all_asked = 10 + 50");
            assert_eq!(*mesh_budget_p.add(5), 1, "1 mesh sentinel record changed");
            assert_eq!(*mesh_budget_p.add(6), 3, "all 3 mesh records counted");

            // Verify Case 4 (64 * 2^26 upper-bound saturation stress test: only records 0 and 1 fit).
            for i in 0..64usize {
                let expected = if i < 2 { (1, 1u32 << 26) } else { (0, 0) };
                assert_eq!(
                    (*wrap_dst_p.add(i * 4), *wrap_dst_p.add(i * 4 + 1)),
                    expected,
                    "record {i} mismatch in 64x2^26 upper-bound saturation test"
                );
            }
            assert_eq!(*wrap_budget_p.add(0), 1u32 << 27, "budget must saturate at BUDGET");
            assert_eq!(*wrap_budget_p.add(5), 62, "records 2..64 (62 records) must be clamped");
            assert_eq!(*wrap_budget_p.add(6), 64, "all 64 records counted");
        }
    }
}
