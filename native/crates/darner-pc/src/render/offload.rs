//! Offloaded D3D12 command-list recording (`DARNER_PC_RENDER_OFFLOAD=1`).
//!
//! Profiling Vice City on stock `v2026.12.28.01` shows `lighting` is the last recording job to
//! finish on ~80–88% of frames (`7.1–8.6 ms` single-threaded), leaving the GPU idle for
//! `1.6–2.1 ms` per frame (`with no list there`) under Reflex.
//!
//! When enabled (`DARNER_PC_RENDER_OFFLOAD=1`, or `DARNER_PC_RENDER_OFFLOAD=<workers>` in `1..=6`, default `3`),
//! each [`super::recorder::Recorder`] pushes compact POD D3D12 commands into a pre-allocated
//! lock-free ring buffer (`Channel`) and a small pool of worker threads executes the COM calls
//! onto the `ID3D12GraphicsCommandList7` in parallel while the engine's recording thread advances
//! to the next draw/dispatch/barrier.
//!
//! Design properties:
//! - **Strictly single-threaded D3D12 access:** an atomic `owner` state machine (`CLOSED`, `IDLE`,
//!   `QUEUED`, `WORKER`, `PRODUCER`) plus a per-list `generation` counter guarantees at most one
//!   thread ever invokes methods on a given `ID3D12GraphicsCommandList7` and no yielded worker can
//!   reclaim a channel after `finish()` or across a `begin()` rebind.
//! - **Zero wakeup tax on small lists:** lists with fewer than `WAKE_THRESHOLD` commands drain
//!   inline at `end()`/`flush()` without ever waking a worker.
//! - **Zero-stall inline fallback:** if the ring fills while no worker has claimed the channel,
//!   the producer drains a batch inline immediately.
//! - **Zero heap allocations per command:** fixed-size POD rings (`Cmd`, texture barriers,
//!   32-bit root constants, RTVs, vertex buffer views) are allocated once per recorder.
use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL};
use windows::core::Interface;

const CMD_CAP: usize = 1024;
const CMD_MASK: usize = CMD_CAP - 1;
const TEX_CAP: usize = 1024;
const TEX_MASK: usize = TEX_CAP - 1;
const WORD_CAP: usize = 4096;
const WORD_MASK: usize = WORD_CAP - 1;
const RTV_CAP: usize = 2048;
const RTV_MASK: usize = RTV_CAP - 1;
const VB_CAP: usize = 1024;
const VB_MASK: usize = VB_CAP - 1;
const COPY_TEX_CAP: usize = 256;
const COPY_TEX_MASK: usize = COPY_TEX_CAP - 1;

/// Commands accumulated before waking a worker (small lists drain inline at `end()`).
const WAKE_THRESHOLD: usize = 24;
/// Batch size for producer `tail` publication and worker `head` publication.
const PUBLISH_BATCH: usize = 16;
const DRAIN_BATCH: usize = 32;
/// Brief spin iterations a worker holds a hot channel between batches before yielding.
const WORKER_SPIN: usize = 512;

const IDLE: u8 = 0;
const QUEUED: u8 = 1;
const WORKER: u8 = 2;
const PRODUCER: u8 = 3;
const CLOSED: u8 = 4;

static OFFLOADED_CMDS: AtomicU64 = AtomicU64::new(0);
static INLINE_CMDS: AtomicU64 = AtomicU64::new(0);
static FLUSH_COUNT: AtomicU64 = AtomicU64::new(0);
static LISTS_OFFLOADED: AtomicU64 = AtomicU64::new(0);

/// `DARNER_PC_RENDER_OFFLOAD=1` (default `0`): number of worker threads (`0` = disabled).
pub(super) fn workers() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        let raw = std::env::var("DARNER_PC_RENDER_OFFLOAD").ok();
        let n = match raw.as_deref().map(str::trim) {
            Some("1") => 3,
            Some(s) => s.parse::<usize>().ok().filter(|&k| (2..=6).contains(&k)).unwrap_or(0),
            None => 0,
        };
        if n > 0 {
            tracing::info!("PC renderer: command-list recording offload is on (DARNER_PC_RENDER_OFFLOAD, {n} workers)");
            pool(n);
        }
        n
    })
}

#[inline]
pub(super) fn enabled() -> bool {
    workers() > 0
}

#[allow(dead_code)]
pub(super) fn stats() -> (u64, u64, u64, u64) {
    (
        OFFLOADED_CMDS.load(Relaxed),
        INLINE_CMDS.load(Relaxed),
        FLUSH_COUNT.load(Relaxed),
        LISTS_OFFLOADED.load(Relaxed),
    )
}

struct Pool {
    queue: Mutex<VecDeque<Arc<Channel>>>,
    wake: Condvar,
}

fn pool(n: usize) -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| {
        let p = Pool { queue: Mutex::new(VecDeque::with_capacity(32)), wake: Condvar::new() };
        for i in 0..n {
            let _ = std::thread::Builder::new().name(format!("pc-offload-{i}")).spawn(move || {
                // SAFETY: current thread priority hint.
                unsafe {
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
                }
                worker_loop();
            });
        }
        p
    })
}

fn worker_loop() {
    let p = pool(0);
    loop {
        let ch = {
            let mut q = p.queue.lock().unwrap_or_else(|e| e.into_inner());
            while q.is_empty() {
                q = p.wake.wait(q).unwrap_or_else(|e| e.into_inner());
            }
            q.pop_front().unwrap()
        };
        ch.worker_run();
    }
}

/// POD payload for `CopyTextureRegion` stored in the `copy_tex` side ring.
#[derive(Clone, Copy)]
struct TexCopyLoc {
    resource: usize,
    footprint: Option<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
    subresource: u32,
}

impl TexCopyLoc {
    #[inline]
    unsafe fn to_api(&self) -> D3D12_TEXTURE_COPY_LOCATION {
        D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: raw pointer kept alive by `Sink::keep_res` or `Tracker`'s `Arc<Tex>` until `finish()`.
            pResource: unsafe {
                std::mem::transmute::<usize, std::mem::ManuallyDrop<Option<ID3D12Resource>>>(self.resource)
            },
            Type: if self.footprint.is_some() {
                D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT
            } else {
                D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX
            },
            Anonymous: match self.footprint {
                Some(f) => D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: f },
                None => D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: self.subresource },
            },
        }
    }
}

#[derive(Clone, Copy)]
struct CopyTexCmd {
    dst: TexCopyLoc,
    src: TexCopyLoc,
    dst_x: u32,
    dst_y: u32,
    dst_z: u32,
    src_box: Option<D3D12_BOX>,
}

/// Compact, `Copy` POD representation of hot-path `ID3D12GraphicsCommandList7` calls.
#[derive(Clone, Copy)]
enum Cmd {
    SetDescriptorHeaps { ptrs: [usize; 2], count: u8 },
    SetPso(usize),
    SetGraphicsRootSig(usize),
    SetComputeRootSig(usize),
    SetGraphicsRootCbv { param: u32, va: u64 },
    SetGraphicsRootSrv { param: u32, va: u64 },
    SetGraphicsRootUav { param: u32, va: u64 },
    SetGraphicsRootTable { param: u32, ptr: u64 },
    SetComputeRootCbv { param: u32, va: u64 },
    SetComputeRootSrv { param: u32, va: u64 },
    SetComputeRootUav { param: u32, va: u64 },
    SetComputeRootTable { param: u32, ptr: u64 },
    SetGraphicsRootConstants { param: u32, start: u32, count: u32 },
    SetComputeRootConstants { param: u32, start: u32, count: u32 },
    OmSetRenderTargets { rtv_start: u32, count: u32, has_dsv: bool, dsv: usize },
    ClearRtv { rtv: usize, color: [f32; 4] },
    ClearDsv { dsv: usize, flags: i32, depth: f32, stencil: u8 },
    RsSetViewport(D3D12_VIEWPORT),
    RsSetScissor(RECT),
    RsSetShadingRate { base: i32, has_comb: bool, comb: [i32; 2] },
    OmSetBlendFactor([f32; 4]),
    OmSetStencilRef(u32),
    OmSetDepthBounds(f32, f32),
    IaSetTopology(i32),
    IaSetIndexBuffer { has: bool, loc: u64, size: u32, r32: bool },
    IaSetVertexBuffers { start: u32, count: u32 },
    DrawInstanced(u32, u32, u32, u32),
    DrawIndexedInstanced(u32, u32, u32, i32, u32),
    DispatchMesh(u32, u32, u32),
    Dispatch(u32, u32, u32),
    ExecuteIndirect { sig: usize, buf: usize, offset: u64 },
    CopyBufferRegion { dst: usize, dst_off: u64, src: usize, src_off: u64, bytes: u64 },
    CopyResource { dst: usize, src: usize },
    CopyTextureRegion(u32),
    BeginQuery { heap: usize, kind: i32, index: u32 },
    EndQuery { heap: usize, kind: i32, index: u32 },
    ResolveQueryData { heap: usize, kind: i32, start: u32, count: u32, dst: usize, offset: u64 },
    Barrier { memory: bool, tex_start: u32, tex_count: u32 },
}

#[repr(align(64))]
struct AlignedUsize(AtomicUsize);

struct Channel {
    owner: AtomicU8,
    closing: AtomicBool,
    generation: AtomicU64,
    list: UnsafeCell<Option<ID3D12GraphicsCommandList7>>,
    #[cfg(test)]
    on_yield: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    head: AlignedUsize,
    tail: AlignedUsize,
    tex_head: AlignedUsize,
    word_head: AlignedUsize,
    rtv_head: AlignedUsize,
    vb_head: AlignedUsize,
    copy_tex_head: AlignedUsize,
    cmds: Box<[UnsafeCell<MaybeUninit<Cmd>>]>,
    tex_barriers: Box<[UnsafeCell<MaybeUninit<D3D12_TEXTURE_BARRIER>>]>,
    words: Box<[UnsafeCell<u32>]>,
    rtvs: Box<[UnsafeCell<D3D12_CPU_DESCRIPTOR_HANDLE>]>,
    vbs: Box<[UnsafeCell<D3D12_VERTEX_BUFFER_VIEW>]>,
    copy_tex: Box<[UnsafeCell<MaybeUninit<CopyTexCmd>>]>,
}

// SAFETY: `owner` atomic state machine guarantees strictly one thread touches `list` and consumes
// `[head..tail)` while producer only writes `[tail..head+CAP)` and binds/resets while `owner == CLOSED`.
unsafe impl Send for Channel {}
unsafe impl Sync for Channel {}

impl Channel {
    fn new() -> Arc<Self> {
        let alloc_uninit = |n: usize| -> Box<[UnsafeCell<MaybeUninit<Cmd>>]> {
            (0..n).map(|_| UnsafeCell::new(MaybeUninit::uninit())).collect::<Vec<_>>().into_boxed_slice()
        };
        let alloc_tex = |n: usize| -> Box<[UnsafeCell<MaybeUninit<D3D12_TEXTURE_BARRIER>>]> {
            (0..n).map(|_| UnsafeCell::new(MaybeUninit::uninit())).collect::<Vec<_>>().into_boxed_slice()
        };
        Arc::new(Self {
            owner: AtomicU8::new(CLOSED),
            closing: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            list: UnsafeCell::new(None),
            #[cfg(test)]
            on_yield: Mutex::new(None),
            head: AlignedUsize(AtomicUsize::new(0)),
            tail: AlignedUsize(AtomicUsize::new(0)),
            tex_head: AlignedUsize(AtomicUsize::new(0)),
            word_head: AlignedUsize(AtomicUsize::new(0)),
            rtv_head: AlignedUsize(AtomicUsize::new(0)),
            vb_head: AlignedUsize(AtomicUsize::new(0)),
            copy_tex_head: AlignedUsize(AtomicUsize::new(0)),
            cmds: alloc_uninit(CMD_CAP),
            tex_barriers: alloc_tex(TEX_CAP),
            words: (0..WORD_CAP).map(|_| UnsafeCell::new(0)).collect::<Vec<_>>().into_boxed_slice(),
            rtvs: (0..RTV_CAP).map(|_| UnsafeCell::new(D3D12_CPU_DESCRIPTOR_HANDLE::default())).collect::<Vec<_>>().into_boxed_slice(),
            vbs: (0..VB_CAP).map(|_| UnsafeCell::new(D3D12_VERTEX_BUFFER_VIEW::default())).collect::<Vec<_>>().into_boxed_slice(),
            copy_tex: (0..COPY_TEX_CAP).map(|_| UnsafeCell::new(MaybeUninit::uninit())).collect::<Vec<_>>().into_boxed_slice(),
        })
    }

    fn worker_run(&self) {
        if self.owner.compare_exchange(QUEUED, WORKER, AcqRel, Relaxed).is_err() {
            return;
        }
        let my_gen = self.generation.load(Acquire);
        LISTS_OFFLOADED.fetch_add(1, Relaxed);
        let mut total = 0u64;
        loop {
            let drained = self.drain_locked(usize::MAX);
            total += drained as u64;
            if self.closing.load(Acquire) {
                // One final drain after observing `closing` (producer stopped writing before setting `closing`).
                total += self.drain_locked(usize::MAX) as u64;
                self.owner.store(IDLE, Release);
                break;
            }
            // Spin briefly to stay hot on a long list (e.g. `lighting`) without kernel sleep.
            let mut got_more = false;
            let cur_h = self.head.0.load(Relaxed);
            for _ in 0..WORKER_SPIN {
                std::hint::spin_loop();
                if self.tail.0.load(Acquire) != cur_h || self.closing.load(Acquire) {
                    got_more = true;
                    break;
                }
            }
            if got_more {
                continue;
            }
            // Yield channel cleanly; double-check after releasing `owner` to prevent missed wakeups.
            // `finish()` transitions `owner` to `CLOSED` (never `IDLE`), and `begin()` bumps `generation`
            // before publishing `IDLE`, so a preempted worker can never reclaim an unbound or rebound channel.
            self.owner.store(IDLE, Release);
            #[cfg(test)]
            if let Some(hook) = self.on_yield.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                hook();
            }
            if self.generation.load(Acquire) == my_gen
                && self.tail.0.load(Acquire) != cur_h
                && !self.closing.load(Acquire)
                && self.owner.compare_exchange(IDLE, WORKER, AcqRel, Relaxed).is_ok()
            {
                if self.generation.load(Acquire) == my_gen {
                    continue;
                }
                self.owner.store(IDLE, Release);
            }
            break;
        }
        if total > 0 {
            OFFLOADED_CMDS.fetch_add(total, Relaxed);
        }
    }

    /// Execute up to `max_cmds` queued commands. Caller MUST hold `owner` (`WORKER` or `PRODUCER`).
    fn drain_locked(&self, max_cmds: usize) -> usize {
        let mut h = self.head.0.load(Relaxed);
        if max_cmds == 0 || h == self.tail.0.load(Acquire) {
            return 0;
        }
        // SAFETY: caller exclusively owns `list` via `owner` state machine.
        let list = unsafe { (*self.list.get()).as_ref().expect("offload list bound") };
        let mut th = self.tex_head.0.load(Relaxed);
        let mut wh = self.word_head.0.load(Relaxed);
        let mut rh = self.rtv_head.0.load(Relaxed);
        let mut vh = self.vb_head.0.load(Relaxed);
        let mut ch = self.copy_tex_head.0.load(Relaxed);
        let mut done = 0usize;

        while done < max_cmds {
            let t = self.tail.0.load(Acquire);
            if h == t {
                break;
            }
            let batch_end = t.min(h + (max_cmds - done).min(DRAIN_BATCH));
            while h < batch_end {
                // SAFETY: slot `h & CMD_MASK` was initialized before `tail` Release.
                let cmd = unsafe { (*self.cmds[h & CMD_MASK].get()).assume_init_read() };
                h = h.wrapping_add(1);
                done += 1;
                // SAFETY: all COM pointers and descriptors were kept alive by `Sink` until `finish()`.
                unsafe {
                    self.exec(list, cmd, &mut th, &mut wh, &mut rh, &mut vh, &mut ch);
                }
            }
            self.tex_head.0.store(th, Release);
            self.word_head.0.store(wh, Release);
            self.rtv_head.0.store(rh, Release);
            self.vb_head.0.store(vh, Release);
            self.copy_tex_head.0.store(ch, Release);
            self.head.0.store(h, Release);
        }
        done
    }

    #[inline(always)]
    unsafe fn exec(
        &self,
        list: &ID3D12GraphicsCommandList7,
        cmd: Cmd,
        th: &mut usize,
        wh: &mut usize,
        rh: &mut usize,
        vh: &mut usize,
        ch: &mut usize,
    ) {
        unsafe {
            match cmd {
                Cmd::SetDescriptorHeaps { ptrs, count } => {
                    let mut heaps: [Option<ID3D12DescriptorHeap>; 2] = [None, None];
                    for i in 0..usize::from(count) {
                        let raw: std::mem::ManuallyDrop<Option<ID3D12DescriptorHeap>> =
                            std::mem::transmute(ptrs[i]);
                        // Clone increments refcount cleanly; dropped right after call.
                        heaps[i] = (*raw).clone();
                    }
                    list.SetDescriptorHeaps(&heaps[..usize::from(count)]);
                }
                Cmd::SetPso(ptr) => {
                    let pso: std::mem::ManuallyDrop<ID3D12PipelineState> = std::mem::transmute(ptr);
                    list.SetPipelineState(&*pso);
                }
                Cmd::SetGraphicsRootSig(ptr) => {
                    let rs: std::mem::ManuallyDrop<ID3D12RootSignature> = std::mem::transmute(ptr);
                    list.SetGraphicsRootSignature(&*rs);
                }
                Cmd::SetComputeRootSig(ptr) => {
                    let rs: std::mem::ManuallyDrop<ID3D12RootSignature> = std::mem::transmute(ptr);
                    list.SetComputeRootSignature(&*rs);
                }
                Cmd::SetGraphicsRootCbv { param, va } => list.SetGraphicsRootConstantBufferView(param, va),
                Cmd::SetGraphicsRootSrv { param, va } => list.SetGraphicsRootShaderResourceView(param, va),
                Cmd::SetGraphicsRootUav { param, va } => list.SetGraphicsRootUnorderedAccessView(param, va),
                Cmd::SetGraphicsRootTable { param, ptr } => {
                    list.SetGraphicsRootDescriptorTable(param, D3D12_GPU_DESCRIPTOR_HANDLE { ptr });
                }
                Cmd::SetComputeRootCbv { param, va } => list.SetComputeRootConstantBufferView(param, va),
                Cmd::SetComputeRootSrv { param, va } => list.SetComputeRootShaderResourceView(param, va),
                Cmd::SetComputeRootUav { param, va } => list.SetComputeRootUnorderedAccessView(param, va),
                Cmd::SetComputeRootTable { param, ptr } => {
                    list.SetComputeRootDescriptorTable(param, D3D12_GPU_DESCRIPTOR_HANDLE { ptr });
                }
                Cmd::SetGraphicsRootConstants { param, start, count } => {
                    let mut buf = [0u32; 64];
                    let n = (count as usize).min(64);
                    for (i, dst) in buf.iter_mut().take(n).enumerate() {
                        *dst = *self.words[(start as usize + i) & WORD_MASK].get();
                    }
                    *wh = wh.wrapping_add(n);
                    list.SetGraphicsRoot32BitConstants(param, n as u32, buf.as_ptr().cast(), 0);
                }
                Cmd::SetComputeRootConstants { param, start, count } => {
                    let mut buf = [0u32; 64];
                    let n = (count as usize).min(64);
                    for (i, dst) in buf.iter_mut().take(n).enumerate() {
                        *dst = *self.words[(start as usize + i) & WORD_MASK].get();
                    }
                    *wh = wh.wrapping_add(n);
                    list.SetComputeRoot32BitConstants(param, n as u32, buf.as_ptr().cast(), 0);
                }
                Cmd::OmSetRenderTargets { rtv_start, count, has_dsv, dsv } => {
                    let mut handles = [D3D12_CPU_DESCRIPTOR_HANDLE::default(); 8];
                    let n = (count as usize).min(8);
                    for (i, dst) in handles.iter_mut().take(n).enumerate() {
                        *dst = *self.rtvs[(rtv_start as usize + i) & RTV_MASK].get();
                    }
                    *rh = rh.wrapping_add(n);
                    let dsv_h = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: dsv };
                    list.OMSetRenderTargets(
                        n as u32,
                        (n != 0).then_some(handles.as_ptr()),
                        false,
                        has_dsv.then_some(&raw const dsv_h),
                    );
                }
                Cmd::ClearRtv { rtv, color } => {
                    list.ClearRenderTargetView(D3D12_CPU_DESCRIPTOR_HANDLE { ptr: rtv }, &color, None);
                }
                Cmd::ClearDsv { dsv, flags, depth, stencil } => {
                    list.ClearDepthStencilView(
                        D3D12_CPU_DESCRIPTOR_HANDLE { ptr: dsv },
                        D3D12_CLEAR_FLAGS(flags),
                        depth,
                        stencil,
                        None::<&[RECT]>,
                    );
                }
                Cmd::RsSetViewport(vp) => list.RSSetViewports(&[vp]),
                Cmd::RsSetScissor(rect) => list.RSSetScissorRects(&[rect]),
                Cmd::RsSetShadingRate { base, has_comb, comb } => {
                    let c = [D3D12_SHADING_RATE_COMBINER(comb[0]), D3D12_SHADING_RATE_COMBINER(comb[1])];
                    list.RSSetShadingRate(D3D12_SHADING_RATE(base), has_comb.then_some(c.as_ptr()));
                }
                Cmd::OmSetBlendFactor(f) => list.OMSetBlendFactor(Some(&f)),
                Cmd::OmSetStencilRef(s) => list.OMSetStencilRef(s),
                Cmd::OmSetDepthBounds(a, b) => list.OMSetDepthBounds(a, b),
                Cmd::IaSetTopology(t) => list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(t)),
                Cmd::IaSetIndexBuffer { has, loc, size, r32 } => {
                    if has {
                        let view = D3D12_INDEX_BUFFER_VIEW {
                            BufferLocation: loc,
                            SizeInBytes: size,
                            Format: if r32 {
                                windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT
                            } else {
                                windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT
                            },
                        };
                        list.IASetIndexBuffer(Some(&raw const view));
                    } else {
                        list.IASetIndexBuffer(None);
                    }
                }
                Cmd::IaSetVertexBuffers { start, count } => {
                    let mut views = [D3D12_VERTEX_BUFFER_VIEW::default(); 16];
                    let n = (count as usize).min(16);
                    for (i, dst) in views.iter_mut().take(n).enumerate() {
                        *dst = *self.vbs[(start as usize + i) & VB_MASK].get();
                    }
                    *vh = vh.wrapping_add(n);
                    if n != 0 {
                        list.IASetVertexBuffers(0, Some(&views[..n]));
                    }
                }
                Cmd::DrawInstanced(v, i, sv, si) => list.DrawInstanced(v, i, sv, si),
                Cmd::DrawIndexedInstanced(ic, inst, si, bv, sil) => {
                    list.DrawIndexedInstanced(ic, inst, si, bv, sil);
                }
                Cmd::DispatchMesh(x, y, z) => list.DispatchMesh(x, y, z),
                Cmd::Dispatch(x, y, z) => list.Dispatch(x, y, z),
                Cmd::ExecuteIndirect { sig, buf, offset } => {
                    let s: std::mem::ManuallyDrop<ID3D12CommandSignature> = std::mem::transmute(sig);
                    let b: std::mem::ManuallyDrop<ID3D12Resource> = std::mem::transmute(buf);
                    list.ExecuteIndirect(&*s, 1, &*b, offset, None, 0);
                }
                Cmd::CopyBufferRegion { dst, dst_off, src, src_off, bytes } => {
                    let d: std::mem::ManuallyDrop<ID3D12Resource> = std::mem::transmute(dst);
                    let s: std::mem::ManuallyDrop<ID3D12Resource> = std::mem::transmute(src);
                    list.CopyBufferRegion(&*d, dst_off, &*s, src_off, bytes);
                }
                Cmd::CopyResource { dst, src } => {
                    let d: std::mem::ManuallyDrop<ID3D12Resource> = std::mem::transmute(dst);
                    let s: std::mem::ManuallyDrop<ID3D12Resource> = std::mem::transmute(src);
                    list.CopyResource(&*d, &*s);
                }
                Cmd::CopyTextureRegion(idx) => {
                    let c = (*self.copy_tex[(idx as usize) & COPY_TEX_MASK].get()).assume_init_read();
                    *ch = ch.wrapping_add(1);
                    let dst_loc = c.dst.to_api();
                    let src_loc = c.src.to_api();
                    list.CopyTextureRegion(
                        &dst_loc,
                        c.dst_x,
                        c.dst_y,
                        c.dst_z,
                        &src_loc,
                        c.src_box.as_ref().map(std::ptr::from_ref),
                    );
                }
                Cmd::BeginQuery { heap, kind, index } => {
                    let h: std::mem::ManuallyDrop<ID3D12QueryHeap> = std::mem::transmute(heap);
                    list.BeginQuery(&*h, D3D12_QUERY_TYPE(kind), index);
                }
                Cmd::EndQuery { heap, kind, index } => {
                    let h: std::mem::ManuallyDrop<ID3D12QueryHeap> = std::mem::transmute(heap);
                    list.EndQuery(&*h, D3D12_QUERY_TYPE(kind), index);
                }
                Cmd::ResolveQueryData { heap, kind, start, count, dst, offset } => {
                    let h: std::mem::ManuallyDrop<ID3D12QueryHeap> = std::mem::transmute(heap);
                    let d: std::mem::ManuallyDrop<ID3D12Resource> = std::mem::transmute(dst);
                    list.ResolveQueryData(&*h, D3D12_QUERY_TYPE(kind), start, count, &*d, offset);
                }
                Cmd::Barrier { memory, tex_start, tex_count } => {
                    let n = tex_count as usize;
                    let mut stack_buf: [MaybeUninit<D3D12_TEXTURE_BARRIER>; 32] =
                        [const { MaybeUninit::uninit() }; 32];
                    let mut heap_buf: Vec<D3D12_TEXTURE_BARRIER>;
                    let tex_ptr: *const D3D12_TEXTURE_BARRIER = if n == 0 {
                        std::ptr::null()
                    } else if n <= 32 {
                        for (i, dst) in stack_buf.iter_mut().take(n).enumerate() {
                            std::ptr::copy_nonoverlapping(
                                (*self.tex_barriers[(tex_start as usize + i) & TEX_MASK].get()).as_ptr(),
                                dst.as_mut_ptr(),
                                1,
                            );
                        }
                        stack_buf.as_ptr().cast()
                    } else {
                        heap_buf = Vec::with_capacity(n);
                        for i in 0..n {
                            let mut tmp = MaybeUninit::<D3D12_TEXTURE_BARRIER>::uninit();
                            std::ptr::copy_nonoverlapping(
                                (*self.tex_barriers[(tex_start as usize + i) & TEX_MASK].get()).as_ptr(),
                                tmp.as_mut_ptr(),
                                1,
                            );
                            heap_buf.push(tmp.assume_init());
                        }
                        heap_buf.as_ptr()
                    };
                    *th = th.wrapping_add(n);

                    let all = D3D12_GLOBAL_BARRIER {
                        SyncBefore: D3D12_BARRIER_SYNC_ALL,
                        SyncAfter: D3D12_BARRIER_SYNC_ALL,
                        AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
                        AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
                    };
                    let global = D3D12_BARRIER_GROUP {
                        Type: D3D12_BARRIER_TYPE_GLOBAL,
                        NumBarriers: 1,
                        Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &all },
                    };
                    let texture = D3D12_BARRIER_GROUP {
                        Type: D3D12_BARRIER_TYPE_TEXTURE,
                        NumBarriers: n as u32,
                        Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: tex_ptr },
                    };
                    let groups = [global, texture];
                    match (memory, n != 0) {
                        (true, true) => list.Barrier(&groups),
                        (true, false) => list.Barrier(&groups[..1]),
                        (false, true) => list.Barrier(&groups[1..]),
                        (false, false) => {}
                    }
                }
            }
        }
    }
}

/// Per-[`super::recorder::Recorder`] producer end of an offload channel.
pub(crate) struct Sink {
    ch: Arc<Channel>,
    active: bool,
    local_tail: usize,
    published_tail: usize,
    cached_head: usize,
    tex_tail: usize,
    word_tail: usize,
    rtv_tail: usize,
    vb_tail: usize,
    copy_tex_tail: usize,
    /// Owned COM handles kept alive until the worker finishes draining (`flush` / `finish`).
    keep_pso: Vec<ID3D12PipelineState>,
    keep_rs: Vec<ID3D12RootSignature>,
    keep_res: Vec<ID3D12Resource>,
    keep_query: Vec<ID3D12QueryHeap>,
    last_pso: usize,
    last_rs: usize,
    last_res: [usize; 2],
    last_query: usize,
}

#[derive(Clone, Copy)]
enum Ring {
    Cmd,
    Tex,
    Word,
    Rtv,
    Vb,
    CopyTex,
}

impl Sink {
    pub(super) fn new() -> Self {
        Self {
            ch: Channel::new(),
            active: false,
            local_tail: 0,
            published_tail: 0,
            cached_head: 0,
            tex_tail: 0,
            word_tail: 0,
            rtv_tail: 0,
            vb_tail: 0,
            copy_tex_tail: 0,
            keep_pso: Vec::with_capacity(64),
            keep_rs: Vec::with_capacity(32),
            keep_res: Vec::with_capacity(64),
            keep_query: Vec::with_capacity(16),
            last_pso: 0,
            last_rs: 0,
            last_res: [0; 2],
            last_query: 0,
        }
    }

    /// Bind a fresh `ID3D12GraphicsCommandList7` for a newly opened list.
    pub(super) fn begin(&mut self, list: ID3D12GraphicsCommandList7) {
        debug_assert!(!self.active);
        debug_assert_eq!(self.ch.owner.load(Acquire), CLOSED);
        self.local_tail = 0;
        self.published_tail = 0;
        self.cached_head = 0;
        self.tex_tail = 0;
        self.word_tail = 0;
        self.rtv_tail = 0;
        self.vb_tail = 0;
        self.copy_tex_tail = 0;
        self.ch.head.0.store(0, Relaxed);
        self.ch.tail.0.store(0, Relaxed);
        self.ch.tex_head.0.store(0, Relaxed);
        self.ch.word_head.0.store(0, Relaxed);
        self.ch.rtv_head.0.store(0, Relaxed);
        self.ch.vb_head.0.store(0, Relaxed);
        self.ch.copy_tex_head.0.store(0, Relaxed);
        self.ch.closing.store(false, Relaxed);
        // SAFETY: `owner == CLOSED`, no worker can acquire the channel until we publish `IDLE`.
        unsafe {
            *self.ch.list.get() = Some(list);
        }
        self.ch.generation.fetch_add(1, Release);
        self.ch.owner.store(IDLE, Release);
        self.active = true;
    }

    /// Drain all queued commands synchronously onto the bound list (required before direct raw
    /// `&ID3D12GraphicsCommandList7` access). Keeps the list bound for further offloaded commands.
    pub(super) fn flush(&mut self) {
        if !self.active {
            return;
        }
        FLUSH_COUNT.fetch_add(1, Relaxed);
        self.drain_all(false);
        self.clear_kept();
    }

    /// Drain all queued commands and unbind the command list (called in `Recorder::end()`).
    pub(super) fn finish(&mut self) {
        if !self.active {
            return;
        }
        self.drain_all(true);
        self.clear_kept();
        self.active = false;
    }

    fn clear_kept(&mut self) {
        self.keep_pso.clear();
        self.keep_rs.clear();
        self.keep_res.clear();
        self.keep_query.clear();
        self.last_pso = 0;
        self.last_rs = 0;
        self.last_res = [0; 2];
        self.last_query = 0;
    }

    #[inline]
    fn keep_resource(&mut self, res: &ID3D12Resource) -> usize {
        let raw = res.as_raw() as usize;
        if raw != self.last_res[0] && raw != self.last_res[1] {
            self.keep_res.push(res.clone());
            self.last_res[1] = self.last_res[0];
            self.last_res[0] = raw;
        }
        raw
    }

    #[inline]
    fn keep_query_heap(&mut self, heap: &ID3D12QueryHeap) -> usize {
        let raw = heap.as_raw() as usize;
        if raw != self.last_query {
            self.keep_query.push(heap.clone());
            self.last_query = raw;
        }
        raw
    }

    fn drain_all(&mut self, unbind: bool) {
        if self.local_tail != self.published_tail {
            self.ch.tail.0.store(self.local_tail, Release);
            self.published_tail = self.local_tail;
        }
        let target = self.local_tail;
        // Fast path for `flush` when already drained and idle.
        if !unbind && self.ch.head.0.load(Acquire) == target && self.ch.owner.load(Acquire) == IDLE {
            self.cached_head = target;
            return;
        }
        // Acquire exclusive `PRODUCER` ownership (guaranteed race-free against `worker_run`).
        self.ch.closing.store(true, Release);
        let mut spins = 0u32;
        loop {
            if self.ch.owner.compare_exchange(IDLE, PRODUCER, AcqRel, Acquire).is_ok()
                || self.ch.owner.compare_exchange(QUEUED, PRODUCER, AcqRel, Acquire).is_ok()
            {
                break;
            }
            if spins < 256 {
                std::hint::spin_loop();
                spins += 1;
            } else {
                std::thread::yield_now();
            }
        }
        // Under exclusive `PRODUCER` ownership: drain any remainder, unbind if finishing, clear `closing`.
        if self.ch.head.0.load(Relaxed) != target {
            let n = self.ch.drain_locked(usize::MAX);
            if n > 0 {
                INLINE_CMDS.fetch_add(n as u64, Relaxed);
            }
        }
        if unbind {
            // SAFETY: exclusive `PRODUCER` ownership; leaving `owner = CLOSED` prevents any
            // preempted worker from reclaiming the channel until the next `begin()`.
            unsafe {
                *self.ch.list.get() = None;
            }
            self.ch.closing.store(false, Release);
            self.cached_head = self.ch.head.0.load(Relaxed);
            self.ch.owner.store(CLOSED, Release);
        } else {
            self.ch.closing.store(false, Release);
            self.cached_head = self.ch.head.0.load(Relaxed);
            self.ch.owner.store(IDLE, Release);
        }
    }

    #[inline]
    fn ensure_cmd_space(&mut self) {
        if self.local_tail.wrapping_sub(self.cached_head) < CMD_CAP {
            return;
        }
        self.cached_head = self.ch.head.0.load(Acquire);
        if self.local_tail.wrapping_sub(self.cached_head) < CMD_CAP {
            return;
        }
        self.make_room(Ring::Cmd, self.local_tail, CMD_CAP, 1);
        self.cached_head = self.ch.head.0.load(Acquire);
    }

    fn make_room(&mut self, ring: Ring, tail: usize, cap: usize, need: usize) {
        // Publish pending commands so a worker (or inline drain) can make progress.
        if self.local_tail != self.published_tail {
            self.ch.tail.0.store(self.local_tail, Release);
            self.published_tail = self.local_tail;
        }
        let load_head = |ch: &Channel| -> usize {
            match ring {
                Ring::Cmd => ch.head.0.load(Acquire),
                Ring::Tex => ch.tex_head.0.load(Acquire),
                Ring::Word => ch.word_head.0.load(Acquire),
                Ring::Rtv => ch.rtv_head.0.load(Acquire),
                Ring::Vb => ch.vb_head.0.load(Acquire),
                Ring::CopyTex => ch.copy_tex_head.0.load(Acquire),
            }
        };
        let mut spins = 0u32;
        while tail.wrapping_sub(load_head(&self.ch)) + need > cap {
            // Zero-stall inline fallback if no worker owns the channel.
            if self.ch.owner.compare_exchange(IDLE, PRODUCER, AcqRel, Acquire).is_ok()
                || self.ch.owner.compare_exchange(QUEUED, PRODUCER, AcqRel, Acquire).is_ok()
            {
                let n = self.ch.drain_locked(CMD_CAP / 2);
                if n > 0 {
                    INLINE_CMDS.fetch_add(n as u64, Relaxed);
                }
                self.ch.owner.store(IDLE, Release);
                continue;
            }
            if spins < 256 {
                std::hint::spin_loop();
                spins += 1;
            } else {
                std::thread::yield_now();
            }
        }
    }

    #[inline]
    fn push(&mut self, cmd: Cmd, hint_publish: bool) {
        self.ensure_cmd_space();
        // SAFETY: slot `local_tail & CMD_MASK` is free and unshared until `tail` Release.
        unsafe {
            (*self.ch.cmds[self.local_tail & CMD_MASK].get()).write(cmd);
        }
        self.local_tail = self.local_tail.wrapping_add(1);
        let unpublished = self.local_tail.wrapping_sub(self.published_tail);
        if unpublished >= PUBLISH_BATCH || (hint_publish && unpublished >= 4) {
            self.ch.tail.0.store(self.local_tail, Release);
            self.published_tail = self.local_tail;
            // Wake a worker only once the list has accumulated enough work to amortize handoff.
            let pending = self.local_tail.wrapping_sub(self.cached_head);
            if pending >= WAKE_THRESHOLD
                && self.ch.owner.load(Relaxed) == IDLE
                && self.ch.owner.compare_exchange(IDLE, QUEUED, AcqRel, Relaxed).is_ok()
            {
                let p = pool(0);
                p.queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(self.ch.clone());
                p.wake.notify_one();
            }
        }
    }

    // ---- High-level command emitters ----

    pub(super) fn set_descriptor_heaps(&mut self, heaps: &[Option<ID3D12DescriptorHeap>]) {
        let mut ptrs = [0usize; 2];
        let count = heaps.len().min(2);
        for (i, h) in heaps.iter().take(count).enumerate() {
            ptrs[i] = h.as_ref().map_or(0, |x| x.as_raw() as usize);
        }
        self.push(Cmd::SetDescriptorHeaps { ptrs, count: count as u8 }, false);
    }

    pub(super) fn set_pso(&mut self, pso: &ID3D12PipelineState) {
        let raw = pso.as_raw() as usize;
        if raw != self.last_pso {
            self.keep_pso.push(pso.clone());
            self.last_pso = raw;
        }
        self.push(Cmd::SetPso(raw), false);
    }

    pub(super) fn set_root_signature(&mut self, compute: bool, rs: &ID3D12RootSignature) {
        let raw = rs.as_raw() as usize;
        if raw != self.last_rs {
            self.keep_rs.push(rs.clone());
            self.last_rs = raw;
        }
        self.push(if compute { Cmd::SetComputeRootSig(raw) } else { Cmd::SetGraphicsRootSig(raw) }, false);
    }

    #[inline]
    pub(super) fn set_root_arg(&mut self, compute: bool, kind: u8, param: u32, value: u64) {
        // kind: 0=Constants(CBV), 1=Shader(SRV), 2=Unordered(UAV), 3=Views(Table)
        let cmd = match (compute, kind) {
            (false, 0) => Cmd::SetGraphicsRootCbv { param, va: value },
            (false, 1) => Cmd::SetGraphicsRootSrv { param, va: value },
            (false, 2) => Cmd::SetGraphicsRootUav { param, va: value },
            (false, _) => Cmd::SetGraphicsRootTable { param, ptr: value },
            (true, 0) => Cmd::SetComputeRootCbv { param, va: value },
            (true, 1) => Cmd::SetComputeRootSrv { param, va: value },
            (true, 2) => Cmd::SetComputeRootUav { param, va: value },
            (true, _) => Cmd::SetComputeRootTable { param, ptr: value },
        };
        self.push(cmd, false);
    }

    pub(super) fn set_root_constants(&mut self, compute: bool, param: u32, words: &[u32]) {
        let n = words.len().min(64);
        if n == 0 {
            return;
        }
        if self.word_tail.wrapping_sub(self.ch.word_head.0.load(Acquire)) + n > WORD_CAP {
            self.make_room(Ring::Word, self.word_tail, WORD_CAP, n);
        }
        let start = self.word_tail;
        for (i, &w) in words.iter().take(n).enumerate() {
            // SAFETY: reserved range in word ring.
            unsafe {
                *self.ch.words[(start + i) & WORD_MASK].get() = w;
            }
        }
        self.word_tail = self.word_tail.wrapping_add(n);
        self.push(
            if compute {
                Cmd::SetComputeRootConstants { param, start: start as u32, count: n as u32 }
            } else {
                Cmd::SetGraphicsRootConstants { param, start: start as u32, count: n as u32 }
            },
            false,
        );
    }

    pub(super) fn om_set_render_targets(&mut self, rtvs: &[D3D12_CPU_DESCRIPTOR_HANDLE], dsv: Option<D3D12_CPU_DESCRIPTOR_HANDLE>) {
        let n = rtvs.len().min(8);
        if n > 0 && self.rtv_tail.wrapping_sub(self.ch.rtv_head.0.load(Acquire)) + n > RTV_CAP {
            self.make_room(Ring::Rtv, self.rtv_tail, RTV_CAP, n);
        }
        let start = self.rtv_tail;
        for (i, &h) in rtvs.iter().take(n).enumerate() {
            // SAFETY: reserved range in rtv ring.
            unsafe {
                *self.ch.rtvs[(start + i) & RTV_MASK].get() = h;
            }
        }
        self.rtv_tail = self.rtv_tail.wrapping_add(n);
        self.push(
            Cmd::OmSetRenderTargets {
                rtv_start: start as u32,
                count: n as u32,
                has_dsv: dsv.is_some(),
                dsv: dsv.map_or(0, |d| d.ptr),
            },
            false,
        );
    }

    pub(super) fn rs_set_viewport(&mut self, vp: D3D12_VIEWPORT) {
        self.push(Cmd::RsSetViewport(vp), false);
    }

    pub(super) fn rs_set_scissor(&mut self, rect: RECT) {
        self.push(Cmd::RsSetScissor(rect), false);
    }

    pub(super) fn rs_set_shading_rate(
        &mut self,
        base: D3D12_SHADING_RATE,
        comb: Option<[D3D12_SHADING_RATE_COMBINER; 2]>,
    ) {
        let (has_comb, raw) = match comb {
            Some([c0, c1]) => (true, [c0.0, c1.0]),
            None => (false, [0, 0]),
        };
        self.push(Cmd::RsSetShadingRate { base: base.0, has_comb, comb: raw }, false);
    }

    pub(super) fn om_set_blend_factor(&mut self, factor: [f32; 4]) {
        self.push(Cmd::OmSetBlendFactor(factor), false);
    }

    pub(super) fn om_set_stencil_ref(&mut self, stencil: u32) {
        self.push(Cmd::OmSetStencilRef(stencil), false);
    }

    pub(super) fn om_set_depth_bounds(&mut self, min: f32, max: f32) {
        self.push(Cmd::OmSetDepthBounds(min, max), false);
    }

    pub(super) fn ia_set_topology(&mut self, card: i32) {
        self.push(Cmd::IaSetTopology(card), false);
    }

    pub(super) fn ia_set_index_buffer(&mut self, loc: u64, size: u32, r32: bool) {
        self.push(Cmd::IaSetIndexBuffer { has: loc != 0, loc, size, r32 }, false);
    }

    pub(super) fn ia_set_vertex_buffers(&mut self, views: &[D3D12_VERTEX_BUFFER_VIEW]) {
        let n = views.len().min(16);
        if n == 0 {
            return;
        }
        if self.vb_tail.wrapping_sub(self.ch.vb_head.0.load(Acquire)) + n > VB_CAP {
            self.make_room(Ring::Vb, self.vb_tail, VB_CAP, n);
        }
        let start = self.vb_tail;
        for (i, &v) in views.iter().take(n).enumerate() {
            // SAFETY: reserved range in vb ring.
            unsafe {
                *self.ch.vbs[(start + i) & VB_MASK].get() = v;
            }
        }
        self.vb_tail = self.vb_tail.wrapping_add(n);
        self.push(Cmd::IaSetVertexBuffers { start: start as u32, count: n as u32 }, false);
    }

    pub(super) fn draw_instanced(&mut self, v: u32, i: u32, sv: u32, si: u32) {
        self.push(Cmd::DrawInstanced(v, i, sv, si), true);
    }

    pub(super) fn draw_indexed_instanced(&mut self, ic: u32, inst: u32, si: u32, bv: i32, sil: u32) {
        self.push(Cmd::DrawIndexedInstanced(ic, inst, si, bv, sil), true);
    }

    pub(super) fn dispatch_mesh(&mut self, x: u32, y: u32, z: u32) {
        self.push(Cmd::DispatchMesh(x, y, z), true);
    }

    pub(super) fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        self.push(Cmd::Dispatch(x, y, z), true);
    }

    pub(super) fn execute_indirect(&mut self, sig: &ID3D12CommandSignature, buf: &ID3D12Resource, offset: u64) {
        let raw_buf = self.keep_resource(buf);
        self.push(Cmd::ExecuteIndirect { sig: sig.as_raw() as usize, buf: raw_buf, offset }, true);
    }

    pub(super) fn clear_rtv(&mut self, rtv: D3D12_CPU_DESCRIPTOR_HANDLE, color: [f32; 4]) {
        self.push(Cmd::ClearRtv { rtv: rtv.ptr, color }, true);
    }

    pub(super) fn clear_dsv(&mut self, dsv: D3D12_CPU_DESCRIPTOR_HANDLE, flags: D3D12_CLEAR_FLAGS, depth: f32, stencil: u8) {
        self.push(Cmd::ClearDsv { dsv: dsv.ptr, flags: flags.0, depth, stencil }, true);
    }

    pub(super) fn copy_buffer_region(
        &mut self,
        dst: &ID3D12Resource,
        dst_off: u64,
        src: &ID3D12Resource,
        src_off: u64,
        bytes: u64,
    ) {
        let d = self.keep_resource(dst);
        let s = self.keep_resource(src);
        self.push(Cmd::CopyBufferRegion { dst: d, dst_off, src: s, src_off, bytes }, true);
    }

    pub(super) fn copy_resource(&mut self, dst: &ID3D12Resource, src: &ID3D12Resource) {
        let d = self.keep_resource(dst);
        let s = self.keep_resource(src);
        self.push(Cmd::CopyResource { dst: d, src: s }, true);
    }

    fn push_copy_tex(&mut self, payload: CopyTexCmd) {
        if self.copy_tex_tail.wrapping_sub(self.ch.copy_tex_head.0.load(Acquire)) + 1 > COPY_TEX_CAP {
            self.make_room(Ring::CopyTex, self.copy_tex_tail, COPY_TEX_CAP, 1);
        }
        let idx = self.copy_tex_tail;
        // SAFETY: reserved slot in `copy_tex` ring.
        unsafe {
            (*self.ch.copy_tex[idx & COPY_TEX_MASK].get()).write(payload);
        }
        self.copy_tex_tail = self.copy_tex_tail.wrapping_add(1);
        self.push(Cmd::CopyTextureRegion(idx as u32), true);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn copy_texture_region(
        &mut self,
        dst: &ID3D12Resource,
        dst_footprint: Option<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
        dst_subresource: u32,
        dst_x: u32,
        dst_y: u32,
        dst_z: u32,
        src: &ID3D12Resource,
        src_footprint: Option<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
        src_subresource: u32,
        src_box: Option<D3D12_BOX>,
    ) {
        let d = self.keep_resource(dst);
        let s = self.keep_resource(src);
        self.push_copy_tex(CopyTexCmd {
            dst: TexCopyLoc { resource: d, footprint: dst_footprint, subresource: dst_subresource },
            src: TexCopyLoc { resource: s, footprint: src_footprint, subresource: src_subresource },
            dst_x,
            dst_y,
            dst_z,
            src_box,
        });
    }

    /// Subresource-to-subresource `CopyTextureRegion` using raw `ID3D12Resource` pointers kept alive
    /// by `Tracker` until after `finish()` (used by twin-texture `hand_over`).
    pub(super) fn copy_texture_subresource_raw(&mut self, dst: usize, dst_sub: u32, src: usize, src_sub: u32) {
        self.push_copy_tex(CopyTexCmd {
            dst: TexCopyLoc { resource: dst, footprint: None, subresource: dst_sub },
            src: TexCopyLoc { resource: src, footprint: None, subresource: src_sub },
            dst_x: 0,
            dst_y: 0,
            dst_z: 0,
            src_box: None,
        });
    }

    pub(super) fn begin_query(&mut self, heap: &ID3D12QueryHeap, kind: D3D12_QUERY_TYPE, index: u32) {
        let h = self.keep_query_heap(heap);
        self.push(Cmd::BeginQuery { heap: h, kind: kind.0, index }, false);
    }

    pub(super) fn end_query(&mut self, heap: &ID3D12QueryHeap, kind: D3D12_QUERY_TYPE, index: u32) {
        let h = self.keep_query_heap(heap);
        self.push(Cmd::EndQuery { heap: h, kind: kind.0, index }, false);
    }

    pub(super) fn resolve_query_data(
        &mut self,
        heap: &ID3D12QueryHeap,
        kind: D3D12_QUERY_TYPE,
        start: u32,
        count: u32,
        dst: &ID3D12Resource,
        offset: u64,
    ) {
        let h = self.keep_query_heap(heap);
        let d = self.keep_resource(dst);
        self.push(Cmd::ResolveQueryData { heap: h, kind: kind.0, start, count, dst: d, offset }, true);
    }

    pub(super) fn barrier(&mut self, memory: bool, textures: &[D3D12_TEXTURE_BARRIER]) -> bool {
        if !memory && textures.is_empty() {
            return false;
        }
        let n = textures.len();
        if n > TEX_CAP {
            // Extremely large barrier batch: flush and emit synchronously via caller fallback.
            return false;
        }
        if n > 0 && self.tex_tail.wrapping_sub(self.ch.tex_head.0.load(Acquire)) + n > TEX_CAP {
            self.make_room(Ring::Tex, self.tex_tail, TEX_CAP, n);
        }
        let start = self.tex_tail;
        for (i, tb) in textures.iter().enumerate() {
            // SAFETY: reserved range in texture barrier ring; `pResource` is a borrowed raw pointer
            // kept alive by `Tracker`'s `Arc<Tex>` until after `finish()`.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    tb as *const D3D12_TEXTURE_BARRIER,
                    (*self.ch.tex_barriers[(start + i) & TEX_MASK].get()).as_mut_ptr(),
                    1,
                );
            }
        }
        self.tex_tail = self.tex_tail.wrapping_add(n);
        self.push(Cmd::Barrier { memory, tex_start: start as u32, tex_count: n as u32 }, true);
        true
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use super::*;
    use crate::render::testgpu::Gpu;

    /// Deterministic GPU-free test for the yield race between `worker_run()` releasing `owner = IDLE`
    /// and the producer running `finish()` (or `finish()` + `begin()`).
    #[test]
    fn worker_yield_pause_cannot_race_finish_or_rebind() {
        // Case A: worker pauses right after `owner.store(IDLE)` while producer runs `finish()` (leaves `owner = CLOSED`).
        {
            let ch = Channel::new();
            ch.generation.store(1, Release);
            ch.head.0.store(10, Relaxed);
            ch.tail.0.store(10, Relaxed);
            ch.owner.store(QUEUED, Release);

            let paused = Arc::new(Barrier::new(2));
            let resume = Arc::new(Barrier::new(2));
            {
                let p = paused.clone();
                let r = resume.clone();
                *ch.on_yield.lock().unwrap() = Some(Box::new(move || {
                    p.wait();
                    r.wait();
                }));
            }

            let w_ch = ch.clone();
            let worker = std::thread::spawn(move || w_ch.worker_run());

            // Wait until worker has stored `IDLE` and is paused right before rechecking `tail`/`closing`.
            paused.wait();

            // Simulate `finish()`: claim `PRODUCER`, advance `tail` (so `tail != cur_h`), clear `list` & `closing`, store `CLOSED`.
            assert_eq!(ch.owner.compare_exchange(IDLE, PRODUCER, AcqRel, Acquire), Ok(IDLE));
            ch.tail.0.store(20, Release);
            ch.closing.store(false, Release);
            ch.owner.store(CLOSED, Release);

            resume.wait();
            worker.join().expect("worker must exit cleanly without reclaiming CLOSED channel");
            assert_eq!(ch.owner.load(Acquire), CLOSED);
        }

        // Case B: worker pauses right after `owner.store(IDLE)` while producer runs `finish()` AND `begin()` on a new list
        // (resetting counters, bumping `generation`, publishing `owner = IDLE`, and queueing new commands so `tail != cur_h`).
        {
            let ch = Channel::new();
            ch.generation.store(1, Release);
            ch.head.0.store(10, Relaxed);
            ch.tail.0.store(10, Relaxed);
            ch.owner.store(QUEUED, Release);

            let paused = Arc::new(Barrier::new(2));
            let resume = Arc::new(Barrier::new(2));
            {
                let p = paused.clone();
                let r = resume.clone();
                *ch.on_yield.lock().unwrap() = Some(Box::new(move || {
                    p.wait();
                    r.wait();
                }));
            }

            let w_ch = ch.clone();
            let worker = std::thread::spawn(move || w_ch.worker_run());

            paused.wait();

            // Simulate `finish()` -> `CLOSED` -> `begin()` (new generation, `head=0, tail=5`, `list=None` so any stale drain panics!).
            assert_eq!(ch.owner.compare_exchange(IDLE, PRODUCER, AcqRel, Acquire), Ok(IDLE));
            ch.owner.store(CLOSED, Release);
            ch.head.0.store(0, Relaxed);
            ch.tail.0.store(5, Release);
            ch.closing.store(false, Relaxed);
            ch.generation.fetch_add(1, Release);
            ch.owner.store(IDLE, Release);

            resume.wait();
            worker.join().expect("stale worker must observe new generation and exit without touching rebound channel");
            assert_eq!(ch.owner.load(Acquire), IDLE);
            assert_eq!(ch.head.0.load(Acquire), 0);
        }
    }

    #[test]
    fn offload_drains_many_commands_and_barriers_on_real_device() {
        let Some(gpu) = Gpu::get() else { return };
        pool(2);
        let alloc: ID3D12CommandAllocator =
            unsafe { gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }.unwrap();
        let list: ID3D12GraphicsCommandList =
            unsafe { gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None) }.unwrap();
        let list7: ID3D12GraphicsCommandList7 = list.cast().unwrap();

        let mut sink = Sink::new();
        sink.begin(list7.clone());
        // Push >2x CMD_CAP commands to stress ring wraparound, worker offload, and inline fallback.
        for i in 0..2500u32 {
            sink.rs_set_viewport(D3D12_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: 256.0 + (i & 15) as f32,
                Height: 256.0,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            });
            sink.rs_set_scissor(RECT { left: 0, top: 0, right: 256, bottom: 256 });
            sink.om_set_stencil_ref(i & 0xff);
            if i % 64 == 0 {
                assert!(sink.barrier(true, &[]));
            }
            if i % 500 == 499 {
                sink.flush();
            }
        }
        sink.finish();
        unsafe { list7.Close() }.expect("offloaded command list closes cleanly");
    }

    #[test]
    fn offload_clears_copies_and_queries_match_direct_recording_on_real_device() {
        let Some(gpu) = Gpu::get() else { return };
        pool(2);

        let queue: ID3D12CommandQueue = unsafe {
            gpu.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })
        }
        .unwrap();
        let fence: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();
        let mut fence_val = 0u64;

        let make_buf = |heap_type: D3D12_HEAP_TYPE, size: u64| -> ID3D12Resource {
            let props = D3D12_HEAP_PROPERTIES { Type: heap_type, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: size,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let state = match heap_type {
                D3D12_HEAP_TYPE_UPLOAD => D3D12_RESOURCE_STATE_GENERIC_READ,
                D3D12_HEAP_TYPE_READBACK => D3D12_RESOURCE_STATE_COPY_DEST,
                _ => D3D12_RESOURCE_STATE_COMMON,
            };
            let mut res: Option<ID3D12Resource> = None;
            unsafe {
                gpu.device
                    .CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut res)
                    .unwrap();
            }
            res.unwrap()
        };

        let make_rt = || -> (ID3D12Resource, ID3D12DescriptorHeap, D3D12_CPU_DESCRIPTOR_HANDLE) {
            let mut rt_res: Option<ID3D12Resource> = None;
            unsafe {
                gpu.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                            Width: 64,
                            Height: 64,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM,
                            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                            ..Default::default()
                        },
                        D3D12_RESOURCE_STATE_COMMON,
                        None,
                        &mut rt_res,
                    )
                    .unwrap();
            }
            let rt_res = rt_res.unwrap();
            let rtv_heap: ID3D12DescriptorHeap = unsafe {
                gpu.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: 1,
                    ..Default::default()
                })
            }
            .unwrap();
            let rtv = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
            unsafe { gpu.device.CreateRenderTargetView(&rt_res, None, rtv) };
            (rt_res, rtv_heap, rtv)
        };

        let read_buf = |res: &ID3D12Resource, len: usize| -> Vec<u8> {
            let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let range = D3D12_RANGE { Begin: 0, End: len };
            unsafe { res.Map(0, Some(&range), Some(&mut ptr)) }.unwrap();
            let out = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) }.to_vec();
            let empty = D3D12_RANGE { Begin: 0, End: 0 };
            unsafe { res.Unmap(0, Some(&empty)) };
            out
        };

        // Upload buffer with deterministic pattern.
        let src_buf = make_buf(D3D12_HEAP_TYPE_UPLOAD, 1024);
        {
            let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            unsafe { src_buf.Map(0, None, Some(&mut ptr)) }.unwrap();
            let slice = unsafe { std::slice::from_raw_parts_mut(ptr.cast::<u8>(), 1024) };
            for (i, b) in slice.iter_mut().enumerate() {
                *b = ((i * 37 + 13) & 0xff) as u8;
            }
            unsafe { src_buf.Unmap(0, None) };
        }

        let mut qheap: Option<ID3D12QueryHeap> = None;
        unsafe {
            gpu.device
                .CreateQueryHeap(
                    &D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 8, NodeMask: 0 },
                    &mut qheap,
                )
                .unwrap();
        }
        let qheap = qheap.unwrap();

        let clear_color = [64.0 / 255.0f32, 128.0 / 255.0, 192.0 / 255.0, 1.0];
        let tex_bytes = 64usize * 64 * 4;
        let tex_footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM,
                Width: 64,
                Height: 64,
                Depth: 1,
                RowPitch: 256,
            },
        };

        let mut run_case = |use_offload: bool| -> (Vec<u8>, Vec<u8>, u64) {
            let alloc: ID3D12CommandAllocator =
                unsafe { gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }.unwrap();
            let list: ID3D12GraphicsCommandList =
                unsafe { gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None) }.unwrap();
            let list7: ID3D12GraphicsCommandList7 = list.cast().unwrap();

            let dst_buf = make_buf(D3D12_HEAP_TYPE_DEFAULT, 1024);
            let copy_buf = make_buf(D3D12_HEAP_TYPE_DEFAULT, 1024);
            let rb_buf = make_buf(D3D12_HEAP_TYPE_READBACK, 1024);
            let rb_tex = make_buf(D3D12_HEAP_TYPE_READBACK, tex_bytes as u64);
            let (rt_res, _rtv_heap, rtv) = make_rt();

            let to_rt = D3D12_TEXTURE_BARRIER {
                SyncBefore: D3D12_BARRIER_SYNC_NONE,
                SyncAfter: D3D12_BARRIER_SYNC_RENDER_TARGET,
                AccessBefore: D3D12_BARRIER_ACCESS_NO_ACCESS,
                AccessAfter: D3D12_BARRIER_ACCESS_RENDER_TARGET,
                LayoutBefore: D3D12_BARRIER_LAYOUT_COMMON,
                LayoutAfter: D3D12_BARRIER_LAYOUT_RENDER_TARGET,
                pResource: std::mem::ManuallyDrop::new(Some(rt_res.clone())),
                Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: 0, NumMipLevels: 1, FirstArraySlice: 0, NumArraySlices: 1, FirstPlane: 0, NumPlanes: 1 },
                Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
            };
            let to_copy = D3D12_TEXTURE_BARRIER {
                SyncBefore: D3D12_BARRIER_SYNC_RENDER_TARGET,
                SyncAfter: D3D12_BARRIER_SYNC_COPY,
                AccessBefore: D3D12_BARRIER_ACCESS_RENDER_TARGET,
                AccessAfter: D3D12_BARRIER_ACCESS_COPY_SOURCE,
                LayoutBefore: D3D12_BARRIER_LAYOUT_RENDER_TARGET,
                LayoutAfter: D3D12_BARRIER_LAYOUT_COPY_SOURCE,
                pResource: std::mem::ManuallyDrop::new(Some(rt_res.clone())),
                Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: 0, NumMipLevels: 1, FirstArraySlice: 0, NumArraySlices: 1, FirstPlane: 0, NumPlanes: 1 },
                Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
            };

            if use_offload {
                let mut sink = Sink::new();
                sink.begin(list7.clone());
                assert!(sink.barrier(false, std::slice::from_ref(&to_rt)));
                // Exceed WAKE_THRESHOLD so a background worker executes offloaded commands.
                for i in 0..48u32 {
                    sink.clear_rtv(rtv, clear_color);
                    sink.copy_buffer_region(&dst_buf, 128, &src_buf, 64, 256);
                    sink.end_query(&qheap, D3D12_QUERY_TYPE_TIMESTAMP, i & 7);
                }
                assert!(sink.barrier(true, &[]));
                sink.copy_resource(&copy_buf, &dst_buf);
                assert!(sink.barrier(true, &[]));
                sink.resolve_query_data(&qheap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 1, &copy_buf, 512);
                assert!(sink.barrier(true, std::slice::from_ref(&to_copy)));
                sink.copy_buffer_region(&rb_buf, 0, &copy_buf, 0, 1024);
                sink.copy_texture_region(&rb_tex, Some(tex_footprint), 0, 0, 0, 0, &rt_res, None, 0, None);
                sink.finish();
            } else {
                unsafe {
                    let g_rt = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_TEXTURE, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: &to_rt } };
                    let g_cp = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_TEXTURE, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: &to_copy } };
                    let all = D3D12_GLOBAL_BARRIER { SyncBefore: D3D12_BARRIER_SYNC_ALL, SyncAfter: D3D12_BARRIER_SYNC_ALL, AccessBefore: D3D12_BARRIER_ACCESS_COMMON, AccessAfter: D3D12_BARRIER_ACCESS_COMMON };
                    let g_mem = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &all } };
                    list7.Barrier(&[g_rt]);
                    for i in 0..48u32 {
                        list7.ClearRenderTargetView(rtv, &clear_color, None);
                        list7.CopyBufferRegion(&dst_buf, 128, &src_buf, 64, 256);
                        list7.EndQuery(&qheap, D3D12_QUERY_TYPE_TIMESTAMP, i & 7);
                    }
                    list7.Barrier(&[g_mem]);
                    list7.CopyResource(&copy_buf, &dst_buf);
                    list7.Barrier(&[g_mem]);
                    list7.ResolveQueryData(&qheap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 1, &copy_buf, 512);
                    list7.Barrier(&[g_mem, g_cp]);
                    list7.CopyBufferRegion(&rb_buf, 0, &copy_buf, 0, 1024);
                    let mut dst_loc = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::ManuallyDrop::new(Some(rb_tex.clone())),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: tex_footprint },
                    };
                    let mut src_loc = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: std::mem::ManuallyDrop::new(Some(rt_res.clone())),
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                    };
                    list7.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
                    std::mem::ManuallyDrop::drop(&mut dst_loc.pResource);
                    std::mem::ManuallyDrop::drop(&mut src_loc.pResource);
                }
            }
            // Drop ManuallyDrop refs cleanly.
            unsafe {
                std::mem::ManuallyDrop::drop(&mut { to_rt.pResource });
                std::mem::ManuallyDrop::drop(&mut { to_copy.pResource });
            }

            unsafe { list7.Close() }.unwrap();
            let cl: ID3D12CommandList = list7.cast().unwrap();
            unsafe { queue.ExecuteCommandLists(&[Some(cl)]) };
            fence_val += 1;
            unsafe { queue.Signal(&fence, fence_val) }.unwrap();
            while unsafe { fence.GetCompletedValue() } < fence_val {
                std::thread::yield_now();
            }

            let buf_out = read_buf(&rb_buf, 1024);
            let tex_out = read_buf(&rb_tex, tex_bytes);
            let ts = u64::from_le_bytes(buf_out[512..520].try_into().unwrap());
            (buf_out, tex_out, ts)
        };

        let (direct_buf, direct_tex, direct_ts) = run_case(false);
        let (offload_buf, offload_tex, offload_ts) = run_case(true);

        // Compare copied buffer slice [128..384] byte-for-byte with direct recording and source pattern.
        assert_eq!(&offload_buf[128..384], &direct_buf[128..384], "offloaded CopyBufferRegion/CopyResource bytes must match direct recording");
        let expected: Vec<u8> = (64..320).map(|i| ((i * 37 + 13) & 0xff) as u8).collect();
        assert_eq!(&offload_buf[128..384], expected.as_slice(), "copied bytes must match upload source pattern");

        // Compare cleared render target readback byte-for-byte across all 64x64 pixels.
        assert_eq!(offload_tex, direct_tex, "offloaded ClearRenderTargetView + CopyTextureRegion must match direct recording");
        assert_eq!(&offload_tex[0..4], &[64, 128, 192, 255], "cleared RGBA8 pixel must match [64/255, 128/255, 192/255, 1.0]");

        // Both timestamp queries must resolve to valid non-zero GPU timestamps.
        assert!(direct_ts > 0 && offload_ts > 0, "resolved timestamps must be non-zero: direct={direct_ts}, offload={offload_ts}");
    }
}
