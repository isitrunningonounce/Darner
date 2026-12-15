//! The motion of reflected objects for Ray Reconstruction's specular motion vectors
//! (`DARNER_RR_OBJECT_MOTION=0`: the camera's motion alone): for each instance of the top level
//! the opaque reflection rays trace, its transform at this upscaling and at the one before.
//!
//! The in-place structure builder gives each build of that top level ([`built`]), the reflection
//! trace names the top level and its hit words ([`traced`]), and the specular motion pass reads
//! the pair of transforms of the instance a pixel's ray hit ([`prepare`]). A top level's instance
//! transforms are relative to the eye, in world axes: an instance at rest moves by the eye's
//! step between two upscalings.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

use super::View;
use crate::host::HostList;

/// The instances at most: a hit word names its instance in 15 bits, all set for none.
const MOST: u64 = 32767;
/// A top level's instances: the count and the build's number, then 64 bytes an instance. (One
/// more than [`MOST`]: the passes run for 32768 instances, and a compiler may place a read ahead of
/// the test that leaves it out.)
const INSTANCE_BYTES: u64 = 16 + (MOST + 1) * 64;
/// The count, then two 3x4 transforms an instance: at this upscaling and at the one before. Behind
/// them a dword for each instance of the upscaling before (who takes it as its partner), a dword
/// for each instance of this one (whom it asks for), a next-link dword per instance and the
/// bottom-level hash buckets used to match moved or reordered instances in constant time.
const HASH_BUCKETS: u64 = 65536;
const PAIR_BYTES: u64 = 16 + (MOST + 1) * (96 + 4 + 4 + 4) + HASH_BUCKETS * 4;

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=4, b0), SRV(t0), UAV(u0), UAV(u1), UAV(u2)"
cbuffer Constants : register(b0) {
    float3 eye_step;
    uint count_or_history;
};
ByteAddressBuffer built : register(t0);
RWStructuredBuffer<uint> now : register(u0);
RWStructuredBuffer<uint> before : register(u1);
RWStructuredBuffer<uint> pairs : register(u2);
// Dwords of structured buffers at byte addresses (multiples of 4), not RWByteAddressBuffer: Wine's
// own compiler (vkd3d-shader) has no Load on it, so Ray Reconstruction's motion passes were not
// made under Proton. Bound as the same root UAVs, which take raw and structured buffers alike.
#define LD(b, a) b[(a) >> 2]
#define LD2(b, a) uint2(b[(a) >> 2], b[((a) >> 2) + 1])
#define LD4(b, a) uint4(b[(a) >> 2], b[((a) >> 2) + 1], b[((a) >> 2) + 2], b[((a) >> 2) + 3])
#define ST(b, a, v) b[(a) >> 2] = (v)
#define ST2(b, a, v) { uint2 st_v = (v); uint st_a = (a) >> 2; b[st_a] = st_v.x; b[st_a + 1] = st_v.y; }
#define ST4(b, a, v) { uint4 st_v = (v); uint st_a = (a) >> 2; b[st_a] = st_v.x; b[st_a + 1] = st_v.y; b[st_a + 2] = st_v.z; b[st_a + 3] = st_v.w; }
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
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void take(uint3 id : SV_DispatchThreadID) {
    uint count = min(count_or_history, MOST);
    if (id.x == 0) {
        ST2(now, 0, uint2(count, LD(now, 4) + 1));
    }
    if (id.x >= count) {
        return;
    }
    // (Read inside the build's instances whatever the compiler does with the test above.)
    uint from = 64 * min(id.x, count - 1);
    for (uint part = 0; part < 64; part += 16) {
        ST4(now, 16 + 64 * id.x + part, built.Load4(from + part));
    }
}

float distance_to(uint2 blas, float3 at, uint other) {
    uint4 name = LD4(before, 16 + 64 * other + 48);
    if (any(name.zw != blas)) {
        return REACH;
    }
    float3 was = float3(asfloat(LD(before, 16 + 64 * other + 12)), asfloat(LD(before, 16 + 64 * other + 28)),
        asfloat(LD(before, 16 + 64 * other + 44)));
    return length(at - was - eye_step);
}

// Each instance asks for the instance of its bottom level that was nearest to it at the upscaling
// before. An instance of the upscaling before goes to the nearest that asks for it.
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void ask(uint3 id : SV_DispatchThreadID) {
    uint2 head = LD2(now, 0);
    uint2 old = LD2(before, 0);
    if (id.x >= min(head.x, MOST)) {
        return;
    }
    uint at = 16 + 64 * id.x;
    uint2 blas = LD4(now, at + 48).zw;
    float3 place = float3(asfloat(LD(now, at + 12)), asfloat(LD(now, at + 28)), asfloat(LD(now, at + 44)));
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
            uint entry = LD(pairs, HEADS + 4 * blas_bucket(blas));
            for (uint step = 0; step < 512 && entry != 0; ++step) {
                uint other = entry - 1;
                float d = distance_to(blas, place, other);
                if (d < best) {
                    best = d;
                    found = other;
                }
                entry = LD(pairs, NEXT + 4 * other);
            }
        }
    }
    uint millimetres = uint(best * 1000.0);
    ST(pairs, ASKED + 4 * id.x, (millimetres << 15) | found);
    if (found != MOST) {
        uint ignored;
        InterlockedMin(pairs[(TAKERS + 4 * found) >> 2], (millimetres << 15) | id.x, ignored);
    }
}

// Each instance with the transform of its partner; without one, as an instance at rest.
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void pair(uint3 id : SV_DispatchThreadID) {
    uint count = min(LD(now, 0), MOST);
    if (id.x == 0) {
        ST(pairs, 0, count);
    }
    if (id.x >= count) {
        return;
    }
    uint at = 16 + 64 * id.x;
    float4 rows[3] = { asfloat(LD4(now, at)), asfloat(LD4(now, at + 16)), asfloat(LD4(now, at + 32)) };
    uint asked = LD(pairs, ASKED + 4 * id.x);
    uint found = asked & MOST;
    if (found != MOST && (LD(pairs, TAKERS + 4 * found) & MOST) != id.x) {
        found = MOST;
    }
    uint out_at = 16 + 96 * id.x;
    for (uint r = 0; r < 3; ++r) {
        ST4(pairs, out_at + 16 * r, asuint(rows[r]));
        // (Both sides of the choice are read: the read is of an instance there is.)
        float4 was = asfloat(LD4(before, 16 + 64 * (found != MOST ? found : id.x) + 16 * r));
        if (found == MOST) {
            was = float4(rows[r].xyz, rows[r].w - eye_step[r]);
        }
        ST4(pairs, out_at + 48 + 16 * r, asuint(was));
    }
}

// Clears the hash buckets and partner claims ahead of `keep`.
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void reset(uint3 id : SV_DispatchThreadID) {
    if (id.x < HASH_BUCKETS / 4) {
        ST4(pairs, HEADS + 16 * id.x, uint4(0, 0, 0, 0));
    }
    if (id.x < (MOST + 1) / 4) {
        ST4(pairs, TAKERS + 16 * id.x, uint4(0xffffffff, 0xffffffff, 0xffffffff, 0xffffffff));
    }
}

// The instances of this upscaling, for the next one, indexed by bottom-level address.
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void keep(uint3 id : SV_DispatchThreadID) {
    uint2 head = LD2(now, 0);
    if (id.x == 0) {
        ST2(before, 0, head);
    }
    if (id.x >= min(head.x, MOST)) {
        return;
    }
    uint at = 16 + 64 * id.x;
    for (uint part = 0; part < 64; part += 16) {
        ST4(before, at + part, LD4(now, at + part));
    }
    uint2 blas = LD4(now, at + 48).zw;
    if (any(blas != 0)) {
        uint prev;
        InterlockedExchange(pairs[(HEADS + 4 * blas_bucket(blas)) >> 2], id.x + 1, prev);
        ST(pairs, NEXT + 4 * id.x, prev);
    }
}
"#;

struct Store {
    root: ID3D12RootSignature,
    /// [`SOURCE`]'s `take`, `ask`, `pair`, `reset` and `keep`.
    stages: [ID3D12PipelineState; 5],
    now: ID3D12Resource,
    before: ID3D12Resource,
    pairs: ID3D12Resource,
}

// SAFETY: immutable, free-threaded D3D12 objects; lists record their uses in the card's order.
unsafe impl Send for Store {}
// SAFETY: as above.
unsafe impl Sync for Store {}

/// [`SOURCE`]'s root signature and its `take`, `ask`, `pair`, `reset` and `keep`.
fn passes(device: &ID3D12Device) -> Option<(ID3D12RootSignature, [ID3D12PipelineState; 5])> {
    let mut root = None;
    let mut stages = Vec::new();
    for entry in ["take", "ask", "pair", "reset", "keep"] {
        let code = super::compile_cs(SOURCE, entry)
            .inspect_err(|error| tracing::warn!(%error, "Ray Reconstruction: reflected object motion has no {entry} pass"))
            .ok()?;
        // SAFETY: the code outlives both calls.
        unsafe {
            if root.is_none() {
                root = crate::root_text::make(&device, SOURCE, &code).ok();
            }
            stages.push(device.CreateComputePipelineState::<ID3D12PipelineState>(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(root.as_ref()?),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            }).ok()?);
        }
    }
    Some((root?, stages.try_into().ok()?))
}

fn store() -> Option<&'static Store> {
    static STORE: OnceLock<Option<Store>> = OnceLock::new();
    STORE.get_or_init(|| {
        let host = crate::host::host()?;
        let (root, stages) = passes(&host.device)?;
        Some(Store {
            root,
            stages,
            now: super::uav_buffer(&host.device, INSTANCE_BYTES)?,
            before: super::uav_buffer(&host.device, INSTANCE_BYTES)?,
            pairs: super::uav_buffer(&host.device, PAIR_BYTES)?,
        })
    }).as_ref()
}

/// Active whenever Ray Reconstruction is enabled.
pub(crate) fn on() -> bool {
    super::asked()
}

/// The host address of the top level the opaque reflection rays trace.
static TRACED: AtomicU64 = AtomicU64::new(0);
/// The builds of it taken ([`built`]).
static TAKEN: AtomicU32 = AtomicU32::new(0);
/// The instance count of the latest build of the traced top level, clamped to [`MOST`].
static LAST_COUNT: AtomicU32 = AtomicU32::new(0);
/// The hit words of each reflection trace, by the title's texture of the hits' owners: the host
/// copy, the words' offset in it and their bytes.
static WORDS: Mutex<Vec<(usize, ID3D12Resource, u64, u64)>> = Mutex::new(Vec::new());

/// The reflection trace binds the top level at host address `top_level` and writes three hit
/// words a texel into the buffer `words` views; `owners` is the title's texture of its hits.
pub(crate) fn traced(top_level: u64, owners: usize, words: &crate::descriptor::View) {
    let Some((copy, address, bytes)) = crate::descriptor::host::buffer_copy(words) else { return };
    if TRACED.swap(top_level, Relaxed) != top_level {
        tracing::info!(top_level, "Ray Reconstruction: reflected object motion follows the instances of this top level");
    }
    let mut known = WORDS.lock().unwrap_or_else(|e| e.into_inner());
    let entry = (owners, copy.buffer.clone(), copy.offset(address), bytes);
    known.retain(|k| k.0 != owners);
    if known.len() == 4 {
        known.remove(0);
    }
    known.push(entry);
}

/// A build of the top level at host address `top_level` is recorded on `list`, of `count`
/// instances at card address `instances`, readable as a shader resource there.
pub(crate) fn built(list: &HostList, top_level: u64, instances: u64, count: u32) {
    if top_level == 0 || instances == 0 || count == 0 || top_level != TRACED.load(Relaxed) || !on() {
        return;
    }
    let Some(store) = store() else { return };
    let words = [0, 0, 0, count];
    // SAFETY: an open list; the store lives as long as the process, the instances as long as the build's.
    unsafe {
        list.list.SetComputeRootSignature(&store.root);
        list.list.SetPipelineState(&store.stages[0]);
        list.list.SetComputeRoot32BitConstants(0, 4, words.as_ptr().cast(), 0);
        list.list.SetComputeRootShaderResourceView(1, instances);
        for (i, buffer) in [&store.now, &store.before, &store.pairs].into_iter().enumerate() {
            list.list.SetComputeRootUnorderedAccessView(2 + i as u32, buffer.GetGPUVirtualAddress());
        }
        list.list.ResourceBarrier(&[super::uav_barrier(&store.now)]);
        list.list.Dispatch(count.div_ceil(64), 1, 1);
        list.list.ResourceBarrier(&[super::uav_barrier(&store.now)]);
    }
    LAST_COUNT.store(count.min(MOST as u32), Relaxed);
    if TAKEN.fetch_add(1, Relaxed) == 0 {
        tracing::info!(count, "Ray Reconstruction: instances of the traced top level taken at its build");
    }
}

/// What the specular motion pass reads for the motion of reflected objects.
pub(in crate::dlss) struct Pairs {
    /// The card address of the hit words; the pairs' where there are none.
    pub words: u64,
    /// The card address of the pairs of transforms.
    pub pairs: u64,
    /// The texels the hit words hold: those of this render size, or none.
    pub texels: u32,
    /// The eye's step in world axes since the upscaling before.
    pub eye_step: [f32; 3],
}

/// Records the pairs of transforms for the upscaling with camera `current` on `host`, and keeps
/// this upscaling's instances for the next. `previous`: the camera of the upscaling before, where
/// that one was the upscaling before. `owners`: the title's texture of the hits' owners.
pub(in crate::dlss) fn prepare(host: &HostList, render: [u32; 2], current: &View, previous: Option<&View>, owners: Option<usize>) -> Option<Pairs> {
    let store = store()?;
    // SAFETY: a live buffer.
    let pairs = unsafe { store.pairs.GetGPUVirtualAddress() };
    let words = owners.filter(|_| on() && TAKEN.load(Relaxed) != 0).and_then(|owners| {
        let known = WORDS.lock().unwrap_or_else(|e| e.into_inner());

        let (_, buffer, offset, bytes) = known.iter().find(|k| k.0 == owners)?;
        (*bytes == u64::from(render[0]) * u64::from(render[1]) * 12).then(|| {
            host.keep(buffer);
            // SAFETY: a live buffer.
            unsafe { buffer.GetGPUVirtualAddress() + offset }
        })
    });
    let step: [f32; 3] = std::array::from_fn(|k| previous.map_or(0.0, |old| current.position[k] - old.position[k]));
    let constants = [step[0].to_bits(), step[1].to_bits(), step[2].to_bits(), u32::from(previous.is_some())];
    let count = LAST_COUNT.load(Relaxed).min(MOST as u32);
    let groups = count.div_ceil(64);
    let reset_groups = ((HASH_BUCKETS as u32) / 4).div_ceil(64);
    // SAFETY: an open list; the store lives as long as the process.
    unsafe {
        if groups > 0 {
            let list = &host.list;
            list.SetComputeRootSignature(&store.root);
            list.SetComputeRoot32BitConstants(0, 4, constants.as_ptr().cast(), 0);
            // (No pass here reads the shader resource: any live buffer.)
            list.SetComputeRootShaderResourceView(1, pairs);
            for (i, buffer) in [&store.now, &store.before, &store.pairs].into_iter().enumerate() {
                list.SetComputeRootUnorderedAccessView(2 + i as u32, buffer.GetGPUVirtualAddress());
            }
            let settled = [&store.now, &store.before, &store.pairs].map(super::uav_barrier);
            if words.is_some() {
                for stage in &store.stages[1..3] {
                    list.ResourceBarrier(&settled);
                    list.SetPipelineState(stage);
                    list.Dispatch(groups, 1, 1);
                }
            }
            list.ResourceBarrier(&settled);
            list.SetPipelineState(&store.stages[3]);
            list.Dispatch(reset_groups, 1, 1);
            list.ResourceBarrier(&settled);
            list.SetPipelineState(&store.stages[4]);
            list.Dispatch(groups, 1, 1);
            list.ResourceBarrier(&settled);
        }
    }
    if words.is_some() {
        super::once!(info, "Ray Reconstruction: specular motion vectors follow reflected objects");
    }
    let texels = if words.is_some() { render[0] * render[1] } else { 0 };
    Some(Pairs { words: words.unwrap_or(pairs), pairs, texels, eye_step: step })
}

#[cfg(all(test, windows))]
mod tests {
    use super::SOURCE;

    #[test]
    fn the_source_avoids_what_wines_compiler_cannot_build() {
        // vkd3d-shader (Proton's d3dcompiler_47) has no Load on RWByteAddressBuffer and no isfinite
        // in shader model 5: Ray Reconstruction's motion passes were not made under Proton.
        let code: String = super::SOURCE.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
        assert!(!code.contains("RWByteAddressBuffer"));
        assert!(!code.contains("isfinite("));
    }

    #[test]
    fn compiles_reflected_object_motion_shaders() {
        for entry in ["take", "ask", "pair", "reset", "keep"] {
            let bytecode = super::super::compile_cs(SOURCE, entry)
                .unwrap_or_else(|e| panic!("object_motion {entry} HLSL must compile: {e}"));
            assert!(!bytecode.is_empty());
            crate::root_text::check::compute(SOURCE, &[&bytecode]);
        }
    }
}
