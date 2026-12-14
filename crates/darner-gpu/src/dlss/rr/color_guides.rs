//! HDR scene-colour mid-frame snapshots and delta guides for DLSS Ray Reconstruction:
//!
//! 1. `DLSSD.ColorBeforeTransparency` (`DARNER_RR_BEFORE_TRANSPARENCY=off|non_glass|all|particles`,
//!    default `off`): opt-in same-format (`R16G16B16A16_FLOAT`) snapshot of the upscaler's HDR
//!    scene-colour target taken right before forward transparency draws. `non_glass` preserves
//!    RT-reflective glass pixels from `Color` (via `glass_layer` + a 1-pixel border margin) so
//!    DLSS-RR keeps denoising sparse RT glass reflections while isolating non-RT alpha.
//! 2. `DLSSD.DepthOfFieldGuide` (`DARNER_RR_DOF_GUIDE=0|1`, default `0`):
//!    opt-in single-channel `R16_FLOAT` luminance delta `(r + 2g + b) / 4` between the HDR colour
//!    before and after the render-resolution depth-of-field composite (`crate::dof::Role::Composite`).
//! 3. `DLSSD.ScreenSpaceSubsurfaceScatteringGuide` (`DARNER_RR_SSS_GUIDE=1|0`, default `1`):
//!    single-channel `R16_FLOAT` luminance delta between the HDR colour before the first
//!    subsurface-scattering resolve tile draw and after the last resolve draw on that list.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;
use crate::object::This;
use crate::pipeline::host::{HostPipeline, RrPassKind};

/// Snapshot ring depth for single-pass channels (SSS, DoF) and multi-list transparency.
const RING_SINGLE: usize = 4;
const RING_TRANSP: usize = 8;

/// Maximum entries retained in the pending/submitted tables per channel.
const MAX_ENTRIES: usize = 24;

/// Cut point for `DLSSD.ColorBeforeTransparency`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransparencyCut {
    /// Disabled (`0`, `off`, `false`, `no`).
    Off,
    /// Snapshot before forward alpha and merge RT-reflective glass from `Color` so DLSS-RR keeps
    /// denoising sparse RT glass reflections while still isolating particles/fog/non-RT alpha
    /// (NVIDIA Guide 3.4.11; default).
    NonGlass,
    /// Raw snapshot before all forward alpha draws (excludes RT glass too; diagnostic override).
    All,
    /// Snapshot at the first particle/dual-source alpha draw (also preserves RT glass from `Color`).
    Particles,
}

fn parse_transparency_cut(value: Option<&str>) -> TransparencyCut {
    let Some(v) = value else {
        return TransparencyCut::Off;
    };
    match v.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" | "false" | "no" => TransparencyCut::Off,
        "all" | "raw" => TransparencyCut::All,
        "particles" | "ptfx" | "vfx" => TransparencyCut::Particles,
        _ => TransparencyCut::NonGlass,
    }
}

pub(crate) fn transparency_cut() -> TransparencyCut {
    static CUT: OnceLock<TransparencyCut> = OnceLock::new();
    *CUT.get_or_init(|| {
        let cut = parse_transparency_cut(std::env::var("DARNER_RR_BEFORE_TRANSPARENCY").ok().as_deref());
        tracing::info!(cut = ?cut, "Ray Reconstruction: ColorBeforeTransparency mode (DARNER_RR_BEFORE_TRANSPARENCY)");
        cut
    })
}

fn parse_flag_default_on(name: &str) -> bool {
    !std::env::var(name)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

fn parse_flag_default_off(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

pub(crate) fn dof_guide_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        parse_flag_default_off("DARNER_RR_DOF_GUIDE") && !darner_shader::emit::postfx_asked().dof
    })
}

pub(crate) fn sss_guide_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| parse_flag_default_on("DARNER_RR_SSS_GUIDE"))
}

/// Whether draw-time HDR colour-buffer hooks should run.
#[inline]
pub(crate) fn wanted() -> bool {
    super::asked()
        && COLOR_SERIAL.load(Relaxed) != 0
        && (transparency_cut() != TransparencyCut::Off || dof_guide_enabled() || sss_guide_enabled())
}

/// Host-texture serial of the title's upscaler HDR `Color` target and primary `Depth` target.
static COLOR_SERIAL: AtomicU64 = AtomicU64::new(0);
static PRIMARY_DEPTH_SERIAL: AtomicU64 = AtomicU64::new(0);

#[inline]
pub(super) fn color_serial() -> u64 {
    COLOR_SERIAL.load(Relaxed)
}

#[inline]
pub(super) fn primary_depth_serial() -> u64 {
    PRIMARY_DEPTH_SERIAL.load(Relaxed)
}

/// Records the host-texture serials of the upscaler's HDR `Color` and `Depth` inputs.
pub(crate) fn note_targets(color_title: This, depth_title: usize) {
    if let Some(serial) = crate::resource::host_copy_made(color_title).map(|h| h.serial)
        && COLOR_SERIAL.swap(serial, Relaxed) != serial
    {
        tracing::info!(serial, "Ray Reconstruction: tracking HDR colour target for optional guides");
    }
    let depth_serial = depth_serial_of(depth_title);
    if depth_serial != 0 {
        PRIMARY_DEPTH_SERIAL.store(depth_serial, Relaxed);
    }
}

/// Per-list snapshot ids carried by [`HostList`] and promoted on submission.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ListSnapshots {
    pub before_transp: u64,
    pub before_dof: u64,
    pub after_dof: u64,
    pub before_sss: u64,
    pub after_sss: u64,
}

impl ListSnapshots {
    pub(crate) fn is_empty(self) -> bool {
        self.before_transp == 0
            && self.before_dof == 0
            && self.after_dof == 0
            && self.before_sss == 0
            && self.after_sss == 0
    }
}

/// A recorded copy of the HDR scene-colour buffer.
#[derive(Clone)]
struct Snapshot {
    id: u64,
    list_id: u64,
    frame: u64,
    color_serial: u64,
    /// Primary depth host-texture serial bound at the draw (0 when none or non-primary).
    depth_serial: u64,
    size: [u32; 2],
    format: i32,
    texture: ID3D12Resource,
}

struct Ring {
    size: [u32; 2],
    format: i32,
    textures: Vec<ID3D12Resource>,
}

struct Channel {
    ring_len: usize,
    next_id: AtomicU64,
    ring: Mutex<Option<Ring>>,
    pending: Mutex<Vec<Snapshot>>,
    submitted: Mutex<Vec<Snapshot>>,
}

/// Lookup criteria for selecting a frame-matched HDR snapshot.
#[derive(Clone, Copy)]
struct MatchKey {
    color_serial: u64,
    depth_serial: u64,
    render: [u32; 2],
    format: i32,
    now: u64,
    fresh: u64,
}

impl Channel {
    const fn new(ring_len: usize) -> Self {
        Self {
            ring_len,
            next_id: AtomicU64::new(0),
            ring: Mutex::new(None),
            pending: Mutex::new(Vec::new()),
            submitted: Mutex::new(Vec::new()),
        }
    }

    fn alloc_slot(&self, src: &ID3D12Resource, id: u64) -> Option<(ID3D12Resource, [u32; 2], i32)> {
        // SAFETY: live D3D12 texture.
        let desc = unsafe { src.GetDesc() };
        let plain = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && desc.DepthOrArraySize == 1
            && desc.MipLevels == 1
            && desc.SampleDesc.Count == 1;
        if !plain {
            return None;
        }
        let size = [desc.Width as u32, desc.Height];
        let format = desc.Format.0;
        let mut guard = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_none_or(|r| r.size != size || r.format != format) {
            let device = &crate::host::host()?.device;
            let mut ours = desc;
            ours.Flags = D3D12_RESOURCE_FLAG_NONE;
            ours.Alignment = 0;
            let rest = D3D12_RESOURCE_STATES(super::convert::STATE as i32);
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let mut made = Vec::with_capacity(self.ring_len);
            for _ in 0..self.ring_len {
                let mut res: Option<ID3D12Resource> = None;
                // SAFETY: plain committed texture matching source format and dimensions.
                unsafe {
                    device
                        .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &ours, rest, None, &mut res)
                        .ok()?;
                }
                made.push(res?);
            }
            *guard = Some(Ring { size, format, textures: made });
        }
        let textures = &guard.as_ref()?.textures;
        // Strict FIFO slot assignment: keeps the most recent `ring_len` snapshots disjoint.
        let idx = (id as usize) % textures.len();
        Some((textures[idx].clone(), size, format))
    }

    fn alloc_r16f_slot(&self, src: &ID3D12Resource, id: u64) -> Option<(ID3D12Resource, [u32; 2], DXGI_FORMAT)> {
        // SAFETY: live D3D12 texture.
        let desc = unsafe { src.GetDesc() };
        let plain = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && desc.DepthOrArraySize == 1
            && desc.MipLevels == 1
            && desc.SampleDesc.Count == 1;
        if !plain {
            return None;
        }
        let size = [desc.Width as u32, desc.Height];
        let format = DXGI_FORMAT_R16_FLOAT.0;
        let mut guard = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_none_or(|r| r.size != size || r.format != format) {
            let device = &crate::host::host()?.device;
            let mut made = Vec::with_capacity(self.ring_len);
            for _ in 0..self.ring_len {
                let res = super::convert::texture(device, size, DXGI_FORMAT_R16_FLOAT).ok()?;
                made.push(res);
            }
            *guard = Some(Ring { size, format, textures: made });
        }
        let textures = &guard.as_ref()?.textures;
        let idx = (id as usize) % textures.len();
        Some((textures[idx].clone(), size, desc.Format))
    }

    fn record_sss_before(&self, list: &HostList, target: This, color_serial: u64) -> u64 {
        let Some(host_texture) = crate::resource::host_copy(target) else { return 0 };
        let Some(layout) = list.layout_now(&host_texture) else { return 0 };
        let src = &host_texture.texture;
        let id = self.next_id.fetch_add(1, Relaxed) + 1;
        let Some((dst, size, src_fmt)) = self.alloc_r16f_slot(src, id) else { return 0 };
        if !run_sss_luminance(list, size, src, src_fmt, layout, &dst, 0) {
            return 0;
        }
        list.keep(&dst);
        list.hold(Box::new(host_texture));

        let snap = Snapshot {
            id,
            list_id: list.id(),
            frame: crate::queue::presented() + 1,
            color_serial,
            depth_serial: 0,
            size,
            format: DXGI_FORMAT_R16_FLOAT.0,
            texture: dst,
        };
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        while pending.len() >= MAX_ENTRIES {
            pending.remove(0);
        }
        pending.push(snap);
        id
    }

    fn record_sss_after(
        &self,
        before: &Channel,
        before_id: u64,
        list: &HostList,
        target: This,
        color_serial: u64,
    ) -> u64 {
        let Some(pre) = before.find_by_id(before_id) else { return 0 };
        let Some(host_texture) = crate::resource::host_copy(target) else { return 0 };
        let Some(layout) = list.layout_now(&host_texture) else { return 0 };
        let src = &host_texture.texture;
        // SAFETY: live D3D12 texture.
        let desc = unsafe { src.GetDesc() };
        let size = [desc.Width as u32, desc.Height];
        if size != pre.size {
            return 0;
        }
        if !run_sss_luminance(list, size, src, desc.Format, layout, &pre.texture, 1) {
            return 0;
        }
        list.keep(&pre.texture);
        list.hold(Box::new(host_texture));

        let id = self.next_id.fetch_add(1, Relaxed) + 1;
        let snap = Snapshot {
            id,
            list_id: list.id(),
            frame: pre.frame,
            color_serial,
            depth_serial: 0,
            size,
            format: DXGI_FORMAT_R16_FLOAT.0,
            texture: pre.texture,
        };
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        while pending.len() >= MAX_ENTRIES {
            pending.remove(0);
        }
        pending.push(snap);
        id
    }

    fn select_latest_r16f(&self, same_list_id: u64, key: MatchKey) -> Option<Snapshot> {
        if let Some(s) = self.find_by_id(same_list_id)
            && s.color_serial == key.color_serial
            && s.size == key.render
            && s.format == DXGI_FORMAT_R16_FLOAT.0
        {
            return Some(s);
        }
        let min_frame = key.now.saturating_sub(key.fresh);
        let max_frame = key.now.saturating_add(1);
        let fits = |s: &Snapshot| {
            s.color_serial == key.color_serial
                && s.size == key.render
                && s.format == DXGI_FORMAT_R16_FLOAT.0
                && (min_frame..=max_frame).contains(&s.frame)
        };
        let submitted = self.submitted.lock().unwrap_or_else(|e| e.into_inner());
        let pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let rank = |f: u64| if f == key.now { u64::MAX } else { f };
        let mut best: Option<&Snapshot> = None;
        for s in pending.iter().rev().chain(submitted.iter().rev()) {
            if !fits(s) {
                continue;
            }
            best = match best {
                None => Some(s),
                Some(cur) => {
                    let r_new = rank(s.frame);
                    let r_cur = rank(cur.frame);
                    if r_new > r_cur || (r_new == r_cur && s.id > cur.id) {
                        Some(s)
                    } else {
                        Some(cur)
                    }
                }
            };
        }
        best.cloned()
    }

    fn record_copy(
        &self,
        list: &HostList,
        target: This,
        color_serial: u64,
        depth_serial: u64,
    ) -> u64 {
        let Some(host_texture) = crate::resource::host_copy(target) else { return 0 };
        let Some(layout) = list.layout_now(&host_texture) else { return 0 };
        let src = &host_texture.texture;
        let id = self.next_id.fetch_add(1, Relaxed) + 1;
        let Some((dst, size, format)) = self.alloc_slot(src, id) else { return 0 };
        let rest = D3D12_RESOURCE_STATES(super::convert::STATE as i32);
        let copy_dest = D3D12_RESOURCE_STATE_COPY_DEST;
        let [to, back] = crate::barriers::around(src, crate::barriers::WHOLE, layout, crate::barriers::ACCESS_COPY_SOURCE);
        crate::barriers::record_known(&list.list7, std::slice::from_ref(&to));
        // SAFETY: `list` is open; `src` is in COPY_SOURCE via enhanced barrier; `dst` rests in
        // `convert::STATE` and is bracketed into COPY_DEST and back; formats and sizes match.
        unsafe {
            list.list.ResourceBarrier(&[crate::host::transition(&dst, rest, copy_dest)]);
            list.list.CopyResource(&dst, src);
            list.list.ResourceBarrier(&[crate::host::transition(&dst, copy_dest, rest)]);
        }
        crate::barriers::record_known(&list.list7, std::slice::from_ref(&back));
        list.keep(&dst);
        list.hold(Box::new(host_texture));

        let snap = Snapshot {
            id,
            list_id: list.id(),
            frame: crate::queue::presented() + 1,
            color_serial,
            depth_serial,
            size,
            format,
            texture: dst,
        };
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        while pending.len() >= MAX_ENTRIES {
            pending.remove(0);
        }
        pending.push(snap);
        id
    }

    fn promote(&self, id: u64) {
        if id == 0 {
            return;
        }
        let moved = {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            pending.iter().position(|s| s.id == id).map(|i| pending.remove(i))
        };
        if let Some(snap) = moved {
            let mut submitted = self.submitted.lock().unwrap_or_else(|e| e.into_inner());
            while submitted.len() >= MAX_ENTRIES {
                submitted.remove(0);
            }
            submitted.push(snap);
        }
    }

    fn find_by_id(&self, id: u64) -> Option<Snapshot> {
        if id == 0 {
            return None;
        }
        if let Some(s) = self.pending.lock().unwrap_or_else(|e| e.into_inner()).iter().rev().find(|s| s.id == id) {
            return Some(s.clone());
        }
        self.submitted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .rev()
            .find(|s| s.id == id)
            .cloned()
    }

    /// Selects the earliest matching snapshot for the current frame (`key.now`), preferring:
    /// 1. Same command list (`same_list_id`),
    /// 2. Earliest snapshot (lowest `id`) of the latest available frame `<= key.now + 1` matching
    ///    `(color_serial, depth_serial)` across both `pending` and `submitted` (because the title
    ///    records `dlss::dispatch` before submitting the frame's command list batch),
    /// 3. Same fallback without the `depth_serial` filter.
    fn select_earliest_current(&self, same_list_id: u64, key: MatchKey) -> Option<Snapshot> {
        if let Some(s) = self.find_by_id(same_list_id)
            && s.color_serial == key.color_serial
            && s.size == key.render
            && s.format == key.format
        {
            return Some(s);
        }
        let min_frame = key.now.saturating_sub(key.fresh);
        let max_frame = key.now.saturating_add(1);
        let fits = |s: &Snapshot| {
            s.color_serial == key.color_serial
                && s.size == key.render
                && s.format == key.format
                && (min_frame..=max_frame).contains(&s.frame)
        };
        let submitted = self.submitted.lock().unwrap_or_else(|e| e.into_inner());
        let pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let pick = |require_depth: bool| -> Option<Snapshot> {
            let mut best: Option<&Snapshot> = None;
            for s in submitted.iter().chain(pending.iter()) {
                if !fits(s) || (require_depth && s.depth_serial != key.depth_serial) {
                    continue;
                }
                best = match best {
                    None => Some(s),
                    Some(cur) => {
                        // Prefer exact current frame (`key.now`), else newest frame; within the
                        // same frame, pick the earliest snapshot (lowest `id`) so multi-list
                        // transparency captures before the first alpha list runs.
                        let rank = |f: u64| if f == key.now { u64::MAX } else { f };
                        let r_new = rank(s.frame);
                        let r_cur = rank(cur.frame);
                        if r_new > r_cur || (r_new == r_cur && s.id < cur.id) {
                            Some(s)
                        } else {
                            Some(cur)
                        }
                    }
                };
            }
            best.cloned()
        };
        if key.depth_serial != 0
            && let Some(s) = pick(true)
        {
            return Some(s);
        }
        pick(false)
    }

    /// Selects the current-frame `(before, after)` pair from the SAME command list across both
    /// `pending` and `submitted` (preferring `frame == key.now` so guides have zero frame lag).
    fn select_pair(
        before: &Channel,
        after: &Channel,
        same_ids: [u64; 2],
        key: MatchKey,
    ) -> Option<(Snapshot, Snapshot)> {
        if same_ids[0] != 0
            && same_ids[1] != 0
            && let (Some(b), Some(a)) = (before.find_by_id(same_ids[0]), after.find_by_id(same_ids[1]))
            && b.color_serial == key.color_serial
            && a.color_serial == key.color_serial
            && b.size == key.render
            && a.size == key.render
        {
            return Some((b, a));
        }
        let min_frame = key.now.saturating_sub(key.fresh);
        let max_frame = key.now.saturating_add(1);
        let fits = |s: &Snapshot| {
            s.color_serial == key.color_serial
                && s.size == key.render
                && (min_frame..=max_frame).contains(&s.frame)
        };
        let a_sub = after.submitted.lock().unwrap_or_else(|e| e.into_inner());
        let a_pen = after.pending.lock().unwrap_or_else(|e| e.into_inner());
        let b_sub = before.submitted.lock().unwrap_or_else(|e| e.into_inner());
        let b_pen = before.pending.lock().unwrap_or_else(|e| e.into_inner());
        let match_before = |a: &Snapshot| {
            b_pen
                .iter()
                .rev()
                .chain(b_sub.iter().rev())
                .find(|b| fits(b) && b.list_id == a.list_id && b.frame == a.frame)
                .cloned()
        };
        let rank = |f: u64| if f == key.now { u64::MAX } else { f };
        let mut best: Option<(Snapshot, Snapshot)> = None;
        for a in a_pen.iter().rev().chain(a_sub.iter().rev()) {
            if !fits(a) {
                continue;
            }
            let Some(b) = match_before(a) else { continue };
            let replace = match &best {
                None => true,
                Some((_, cur_a)) => {
                    let r_new = rank(a.frame);
                    let r_cur = rank(cur_a.frame);
                    r_new > r_cur || (r_new == r_cur && a.id > cur_a.id)
                }
            };
            if replace {
                best = Some((b, a.clone()));
            }
        }
        best
    }
}

static BEFORE_TRANSP: Channel = Channel::new(RING_TRANSP);
static BEFORE_DOF: Channel = Channel::new(RING_SINGLE);
static AFTER_DOF: Channel = Channel::new(RING_SINGLE);
static BEFORE_SSS: Channel = Channel::new(RING_SINGLE);
static AFTER_SSS: Channel = Channel::new(RING_SINGLE);

/// Resolves the host-texture serial of a bound depth resource (0 when none).
fn depth_serial_of(depth: usize) -> u64 {
    if depth == 0 {
        return 0;
    }
    crate::resource::host_copy_made(depth as This).map_or(0, |h| h.serial)
}

/// Checks if `targets` is a single render target matching the tracked HDR scene colour buffer.
#[inline]
fn matching_color_target(targets: &[usize]) -> Option<(This, u64)> {
    let &[target] = targets else { return None };
    let expected = COLOR_SERIAL.load(Relaxed);
    if expected == 0 || target == 0 {
        return None;
    }
    let serial = crate::resource::host_copy_made(target as This)?.serial;
    (serial == expected).then_some((target as This, serial))
}

/// Outcome of [`before_draw`] for `draw.rs` state tracking.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BeforeDraw {
    /// Whether an `after_dof` copy must run immediately after the draw.
    pub after_dof: bool,
    /// Whether a mid-list compute dispatch ran (requiring `draw.rs` to rebind heaps/roots/PSO).
    pub clobbered_compute: bool,
}

/// Called from `draw.rs` right before a draw/mesh/indirect-draw into `targets`.
pub(crate) fn before_draw(
    list: &HostList,
    targets: &[usize],
    depth: usize,
    pipeline: &HostPipeline,
) -> BeforeDraw {
    if !wanted() {
        return BeforeDraw::default();
    }
    let Some((target, color_serial)) = matching_color_target(targets) else {
        return BeforeDraw::default();
    };
    let kind = pipeline.rr_pass;
    let mut clobbered_compute = false;

    // If this list was accumulating SSS resolve draws and we hit any other draw into the HDR
    // colour buffer, compute the in-place R16F luminance delta right before the next pass runs.
    if kind != RrPassKind::SssResolve {
        let sss_target = list.take_rr_sss_target();
        let before_id = list.rr_before_sss();
        if sss_target != 0 && before_id != 0 && sss_guide_enabled() {
            let id = AFTER_SSS.record_sss_after(&BEFORE_SSS, before_id, list, sss_target as This, color_serial);
            if id != 0 {
                list.mark_rr_after_sss(id);
                clobbered_compute = true;
            }
        }
    }

    match kind {
        RrPassKind::SssResolve => {
            if sss_guide_enabled() {
                if list.rr_before_sss() == 0 {
                    let id = BEFORE_SSS.record_sss_before(list, target, color_serial);
                    if id != 0 {
                        list.mark_rr_before_sss(id);
                        clobbered_compute = true;
                    }
                }
                list.set_rr_sss_target(target as usize);
            }
            BeforeDraw { after_dof: false, clobbered_compute }
        }
        RrPassKind::DofComposite => {
            if dof_guide_enabled() {
                if list.rr_before_dof() == 0 {
                    let id = BEFORE_DOF.record_copy(list, target, color_serial, 0);
                    if id != 0 {
                        list.mark_rr_before_dof(id);
                    }
                }
                return BeforeDraw { after_dof: list.rr_before_dof() != 0, clobbered_compute };
            }
            BeforeDraw { after_dof: false, clobbered_compute }
        }
        RrPassKind::MeshAlpha | RrPassKind::ParticleAlpha => {
            let cut = transparency_cut();
            let trigger = match cut {
                TransparencyCut::Off => false,
                TransparencyCut::NonGlass | TransparencyCut::All => true,
                TransparencyCut::Particles => kind == RrPassKind::ParticleAlpha,
            };
            if trigger && list.rr_before_transp() == 0 {
                let depth_serial = depth_serial_of(depth);
                let primary_depth = PRIMARY_DEPTH_SERIAL.load(Relaxed);
                // Only snapshot lists bound to the primary render depth buffer (skips secondary
                // depth mid-frame alpha worker lists that execute after glass already drew).
                if primary_depth == 0 || depth_serial == primary_depth {
                    let id = BEFORE_TRANSP.record_copy(list, target, color_serial, depth_serial);
                    if id != 0 {
                        list.mark_rr_before_transp(id);
                        super::once!(
                            info,
                            cut = ?cut,
                            pass = ?kind,
                            pipeline = %pipeline.name,
                            "Ray Reconstruction: captured ColorBeforeTransparency snapshot"
                        );
                    }
                }
            }
            BeforeDraw { after_dof: false, clobbered_compute }
        }
        RrPassKind::Other => BeforeDraw { after_dof: false, clobbered_compute },
    }
}

/// Called from `draw.rs` immediately after a DoF composite draw that requested a post-draw snapshot.
pub(crate) fn after_dof_draw(list: &HostList, targets: &[usize]) {
    let Some((target, color_serial)) = matching_color_target(targets) else {
        return;
    };
    let id = AFTER_DOF.record_copy(list, target, color_serial, 0);
    if id != 0 {
        list.mark_rr_after_dof(id);
        super::once!(info, "Ray Reconstruction: captured pre/post DoF HDR colour snapshots");
    }
}

/// Called from `list.rs` right before closing a host list: flushes any pending `after_sss` pass.
pub(crate) fn before_list_close(list: &HostList) {
    let sss_target = list.take_rr_sss_target();
    let before_id = list.rr_before_sss();
    if sss_target == 0 || before_id == 0 || !sss_guide_enabled() {
        return;
    }
    let color_serial = COLOR_SERIAL.load(Relaxed);
    if color_serial == 0 {
        return;
    }
    let id = AFTER_SSS.record_sss_after(&BEFORE_SSS, before_id, list, sss_target as This, color_serial);
    if id != 0 {
        list.mark_rr_after_sss(id);
        super::once!(info, "Ray Reconstruction: captured in-place R16F pre/post SSS luminance guide");
    }
}

/// Called from `host.rs` when a host command list is submitted to the GPU queue.
pub(crate) fn submitted(snaps: ListSnapshots) {
    if snaps.is_empty() {
        return;
    }
    BEFORE_TRANSP.promote(snaps.before_transp);
    BEFORE_DOF.promote(snaps.before_dof);
    AFTER_DOF.promote(snaps.after_dof);
    BEFORE_SSS.promote(snaps.before_sss);
    AFTER_SSS.promote(snaps.after_sss);
}

/// Two-phase in-place `R16_FLOAT` luminance extract (`mode = 0`) and subtract (`mode = 1`) for
/// `DLSSD.ScreenSpaceSubsurfaceScatteringGuide`. Eliminates both full-screen `RGBA16F` snapshot
/// copies and the `dlss::dispatch` diff pass (saving ~121 MB VRAM and >55% bandwidth).
const SSS_LUM_SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=4, b0), DescriptorTable(SRV(t0, numDescriptors=1), UAV(u0, numDescriptors=1))"
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    float epsilon;
    uint mode;
};
Texture2D<float4> color_tex : register(t0);
RWTexture2D<float> guide_io : register(u0);

[RootSignature(RS)]
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= width || id.y >= height) {
        return;
    }
    float3 c = color_tex[id.xy].rgb;
    float lum = (c.r + 2.0 * c.g + c.b) * 0.25;
    lum = isfinite(lum) ? clamp(lum, -65504.0, 65504.0) : 0.0;
    if (mode == 0u) {
        guide_io[id.xy] = lum;
        return;
    }
    // Round through fp16 to match the value stored in `guide_io` so untouched bright HDR pixels
    // cancel to exact 0.0 instead of fp16 quantization residuals.
    float after_lum = f16tof32(f32tof16(lum));
    float before_lum = guide_io[id.xy];
    float d = after_lum - before_lum;
    if (!isfinite(d) || abs(d) <= epsilon) {
        d = 0.0;
    }
    guide_io[id.xy] = d;
}
"#;

fn sss_lum_pipeline(device: &ID3D12Device) -> Result<&'static DiffPipeline, String> {
    static MADE: OnceLock<Result<DiffPipeline, String>> = OnceLock::new();
    MADE.get_or_init(|| {
        let code = super::compile_cs(SSS_LUM_SOURCE, "main")
            .map_err(|e| format!("colour guide SSS luminance shader: {e}"))?;
        let bytes = code.as_slice();
        // SAFETY: the compiled compute shader, alive through the creations.
        unsafe {
            let root: ID3D12RootSignature = crate::root_text::make(&device, SSS_LUM_SOURCE, bytes)
                .map_err(|e| format!("colour guide SSS luminance root: {e}"))?;
            let pso: ID3D12PipelineState = device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: bytes.as_ptr().cast(),
                        BytecodeLength: bytes.len(),
                    },
                    ..Default::default()
                })
                .map_err(|e| format!("colour guide SSS luminance pso: {e}"))?;
            Ok(DiffPipeline { root, pso })
        }
    })
    .as_ref()
    .map_err(Clone::clone)
}

fn run_sss_luminance(
    host: &HostList,
    render: [u32; 2],
    color_src: &ID3D12Resource,
    color_fmt: DXGI_FORMAT,
    src_layout: u32,
    guide_io: &ID3D12Resource,
    mode: u32,
) -> bool {
    let Some(device) = crate::host::host().map(|h| &h.device) else {
        return false;
    };
    let pipe = match sss_lum_pipeline(device) {
        Ok(p) => p,
        Err(why) => {
            super::once!(warn, %why, "Ray Reconstruction: SSS luminance pipeline unavailable");
            return false;
        }
    };
    let Ok(slice) = super::alloc_descriptors(device, 2) else {
        return false;
    };
    let [to, back] = crate::barriers::around(
        color_src,
        crate::barriers::WHOLE,
        src_layout,
        crate::barriers::ACCESS_SHADER_RESOURCE,
    );
    crate::barriers::record_known(&host.list7, std::slice::from_ref(&to));
    // SAFETY: `color_src` is bracketed into `ACCESS_SHADER_RESOURCE`; `guide_io` rests in
    // `convert::STATE` and is bracketed into `UNORDERED_ACCESS` and back; `slice` is disjoint.
    unsafe {
        let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: color_fmt,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
            },
        };
        device.CreateShaderResourceView(color_src, Some(&srv), slice.at(0));
        let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R16_FLOAT,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV::default() },
        };
        device.CreateUnorderedAccessView(guide_io, None, Some(&uav), slice.at(1));

        let rest = D3D12_RESOURCE_STATES(super::convert::STATE as i32);
        let write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let words: [u32; 4] = [render[0], render[1], 1e-6f32.to_bits(), mode];
        let list = &host.list;
        list.ResourceBarrier(&[crate::host::transition(guide_io, rest, write)]);
        list.SetDescriptorHeaps(&[Some(slice.heap.clone())]);
        list.SetComputeRootSignature(&pipe.root);
        list.SetPipelineState(&pipe.pso);
        list.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
        list.SetComputeRootDescriptorTable(1, slice.gpu_handle());
        list.Dispatch(render[0].div_ceil(8), render[1].div_ceil(8), 1);
        list.ResourceBarrier(&[crate::host::transition(guide_io, write, rest)]);
    }
    crate::barriers::record_known(&host.list7, std::slice::from_ref(&back));
    true
}

/// Luminance-difference compute shader (`R16_FLOAT`) per NVIDIA DLSS-RR Guide §4.1.12 / §4.1.13:
/// `luminance(after - before)` with `luminance(s) = (s.r + 2 * s.g + s.b) / 4`.
const DIFF_SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=4, b0), DescriptorTable(SRV(t0, numDescriptors=2), UAV(u0, numDescriptors=1))"
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    float epsilon;
    uint flags;
};
Texture2D<float4> before_tex : register(t0);
Texture2D<float4> after_tex : register(t1);
RWTexture2D<float> guide_out : register(u0);

[RootSignature(RS)]
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= width || id.y >= height) {
        return;
    }
    float3 b = before_tex[id.xy].rgb;
    float3 a = after_tex[id.xy].rgb;
    float3 d = a - b;
    float lum = (d.r + 2.0 * d.g + d.b) * 0.25;
    if (!isfinite(lum) || abs(lum) <= epsilon) {
        lum = 0.0;
    }
    guide_out[id.xy] = lum;
}
"#;

struct DiffPipeline {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

// SAFETY: immutable D3D12 objects created once and read during command recording.
unsafe impl Send for DiffPipeline {}
// SAFETY: as above.
unsafe impl Sync for DiffPipeline {}

fn diff_pipeline(device: &ID3D12Device) -> Result<&'static DiffPipeline, String> {
    static MADE: OnceLock<Result<DiffPipeline, String>> = OnceLock::new();
    MADE.get_or_init(|| {
        let code = super::compile_cs(DIFF_SOURCE, "main")
            .map_err(|e| format!("colour guide diff shader: {e}"))?;
        let bytes = code.as_slice();
        // SAFETY: the compiled compute shader, alive through the creations.
        unsafe {
            let root: ID3D12RootSignature = crate::root_text::make(&device, DIFF_SOURCE, bytes)
                .map_err(|e| format!("colour guide diff root: {e}"))?;
            let pso: ID3D12PipelineState = device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: bytes.as_ptr().cast(),
                        BytecodeLength: bytes.len(),
                    },
                    ..Default::default()
                })
                .map_err(|e| format!("colour guide diff pso: {e}"))?;
            Ok(DiffPipeline { root, pso })
        }
    })
    .as_ref()
    .map_err(Clone::clone)
}

fn run_luminance_diff(
    host: &HostList,
    render: [u32; 2],
    before: &ID3D12Resource,
    after: &ID3D12Resource,
    cache: &Mutex<Option<([u32; 2], ID3D12Resource)>>,
    label: &str,
) -> Option<ID3D12Resource> {
    let device = &crate::host::host()?.device;
    let pipe = match diff_pipeline(device) {
        Ok(p) => p,
        Err(why) => {
            super::once!(warn, label, %why, "Ray Reconstruction: luminance diff pipeline unavailable");
            return None;
        }
    };
    let output = {
        let mut slot = cache.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some((size, tex)) if *size == render => tex.clone(),
            _ => {
                let tex = super::convert::texture(device, render, DXGI_FORMAT_R16_FLOAT).ok()?;
                *slot = Some((render, tex.clone()));
                tex
            }
        }
    };
    let slice = super::alloc_descriptors(device, 3).ok()?;
    // SAFETY: `before` and `after` are live textures resting in `convert::STATE`; `output` is
    // our `R16_FLOAT` texture resting in `convert::STATE`; `slice` is a disjoint descriptor range.
    unsafe {
        let before_fmt = before.GetDesc().Format;
        let after_fmt = after.GetDesc().Format;
        let srv = |format: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
            },
        };
        device.CreateShaderResourceView(before, Some(&srv(before_fmt)), slice.at(0));
        device.CreateShaderResourceView(after, Some(&srv(after_fmt)), slice.at(1));
        let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R16_FLOAT,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV::default() },
        };
        device.CreateUnorderedAccessView(&output, None, Some(&uav), slice.at(2));

        let rest = D3D12_RESOURCE_STATES(super::convert::STATE as i32);
        let write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let words: [u32; 4] = [render[0], render[1], 1e-6f32.to_bits(), 0];
        let list = &host.list;
        list.ResourceBarrier(&[crate::host::transition(&output, rest, write)]);
        list.SetDescriptorHeaps(&[Some(slice.heap.clone())]);
        list.SetComputeRootSignature(&pipe.root);
        list.SetPipelineState(&pipe.pso);
        list.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
        list.SetComputeRootDescriptorTable(1, slice.gpu_handle());
        list.Dispatch(render[0].div_ceil(8), render[1].div_ceil(8), 1);
        list.ResourceBarrier(&[crate::host::transition(&output, write, rest)]);
        host.keep(before);
        host.keep(after);
        host.keep(&output);
    }
    Some(output)
}

/// Exact-format merge pass that copies `Color` into `ColorBeforeTransparency` on RT-reflective
/// glass pixels (plus a 1-pixel 4-neighbor border margin) so DLSS-RR keeps denoising sparse RT
/// glass reflections while preserving pre-transparency colour on particles, fog, and non-RT alpha.
const MERGE_GLASS_SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=4, b0), DescriptorTable(SRV(t0, numDescriptors=4), UAV(u0, numDescriptors=1))"
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    uint flags;
    uint pad;
};
Texture2D<float4> before_in : register(t0);
Texture2D<float4> color_in : register(t1);
Texture2D<uint2> glass_layer_in : register(t2);
Texture2D<float> depth_in : register(t3);
RWTexture2D<float4> cbt_out : register(u0);

bool is_glass(int2 p) {
    if (any(p < 0) || any(p >= int2(width, height))) {
        return false;
    }
    uint2 layer = glass_layer_in[p];
    float gd = asfloat(layer.y);
    float d = depth_in[p];
    return (layer.x & 0xffffffu) != 0u && gd > 0.0 && gd >= d * 0.999;
}

[RootSignature(RS)]
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= width || id.y >= height) {
        return;
    }
    int2 p = int2(id.xy);
    bool keep_color = is_glass(p)
        || is_glass(p + int2(-1, 0))
        || is_glass(p + int2(1, 0))
        || is_glass(p + int2(0, -1))
        || is_glass(p + int2(0, 1));
    cbt_out[id.xy] = keep_color ? color_in[id.xy] : before_in[id.xy];
}
"#;

fn merge_glass_pipeline(device: &ID3D12Device) -> Result<&'static DiffPipeline, String> {
    static MADE: OnceLock<Result<DiffPipeline, String>> = OnceLock::new();
    MADE.get_or_init(|| {
        let code = super::compile_cs(MERGE_GLASS_SOURCE, "main")
            .map_err(|e| format!("colour guide glass merge shader: {e}"))?;
        let bytes = code.as_slice();
        // SAFETY: the compiled compute shader, alive through the creations.
        unsafe {
            let root: ID3D12RootSignature = crate::root_text::make(&device, MERGE_GLASS_SOURCE, bytes)
                .map_err(|e| format!("colour guide glass merge root: {e}"))?;
            let pso: ID3D12PipelineState = device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: bytes.as_ptr().cast(),
                        BytecodeLength: bytes.len(),
                    },
                    ..Default::default()
                })
                .map_err(|e| format!("colour guide glass merge pso: {e}"))?;
            Ok(DiffPipeline { root, pso })
        }
    })
    .as_ref()
    .map_err(Clone::clone)
}

static CBT_MERGED_OUT: Mutex<Option<([u32; 2], DXGI_FORMAT, ID3D12Resource)>> = Mutex::new(None);

fn merge_rt_glass_into_before_transp(
    host: &HostList,
    render: [u32; 2],
    before: &ID3D12Resource,
    color: &ID3D12Resource,
    depth: &ID3D12Resource,
    held: &mut Vec<crate::resource::Held>,
    fresh: u64,
) -> Option<ID3D12Resource> {
    let glass_res = super::glass::latest_layer_resource(fresh)?;
    let (glass_layer, _) = super::prepared_texture(host, glass_res, "cbt glass mask", held, render).ok()?;
    // SAFETY: live textures.
    let (glass_desc, color_desc, depth_desc) = unsafe {
        (glass_layer.GetDesc(), color.GetDesc(), depth.GetDesc())
    };
    if !matches!(glass_desc.Format, DXGI_FORMAT_R32G32_UINT | DXGI_FORMAT_R32G32_TYPELESS) {
        return None;
    }
    let color_fmt = color_desc.Format;
    let depth_fmt = match depth_desc.Format {
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_FLOAT => DXGI_FORMAT_R32_FLOAT,
        DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_D24_UNORM_S8_UINT => DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        _ => DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
    };
    let device = &crate::host::host()?.device;
    let pipe = match merge_glass_pipeline(device) {
        Ok(p) => p,
        Err(why) => {
            super::once!(warn, %why, "Ray Reconstruction: glass merge pipeline unavailable");
            return None;
        }
    };
    let output = {
        let mut slot = CBT_MERGED_OUT.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some((size, fmt, tex)) if *size == render && *fmt == color_fmt => tex.clone(),
            _ => {
                let tex = super::convert::texture(device, render, color_fmt).ok()?;
                *slot = Some((render, color_fmt, tex.clone()));
                tex
            }
        }
    };
    let slice = super::alloc_descriptors(device, 5).ok()?;
    // SAFETY: `before`, `color`, `glass_layer`, `depth` are readable SRV textures; `output` is our
    // exact-format UAV texture resting in `convert::STATE`; `slice` holds 5 disjoint descriptors.
    unsafe {
        let srv = |format: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
            },
        };
        device.CreateShaderResourceView(before, Some(&srv(color_fmt)), slice.at(0));
        device.CreateShaderResourceView(color, Some(&srv(color_fmt)), slice.at(1));
        device.CreateShaderResourceView(&glass_layer, Some(&srv(DXGI_FORMAT_R32G32_UINT)), slice.at(2));
        device.CreateShaderResourceView(depth, Some(&srv(depth_fmt)), slice.at(3));
        let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: color_fmt,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV::default() },
        };
        device.CreateUnorderedAccessView(&output, None, Some(&uav), slice.at(4));

        let rest = D3D12_RESOURCE_STATES(super::convert::STATE as i32);
        let write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let words: [u32; 4] = [render[0], render[1], 0, 0];
        let list = &host.list;
        list.ResourceBarrier(&[crate::host::transition(&output, rest, write)]);
        list.SetDescriptorHeaps(&[Some(slice.heap.clone())]);
        list.SetComputeRootSignature(&pipe.root);
        list.SetPipelineState(&pipe.pso);
        list.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
        list.SetComputeRootDescriptorTable(1, slice.gpu_handle());
        list.Dispatch(render[0].div_ceil(8), render[1].div_ceil(8), 1);
        list.ResourceBarrier(&[crate::host::transition(&output, write, rest)]);
        host.keep(before);
        host.keep(&glass_layer);
        host.keep(&output);
    }
    Some(output)
}

static DOF_OUT: Mutex<Option<([u32; 2], ID3D12Resource)>> = Mutex::new(None);

/// Prepared optional HDR-derived guides for one Ray Reconstruction dispatch.
pub(super) struct Prepared {
    pub color_before_transparency: Option<ID3D12Resource>,
    pub dof_guide: Option<ID3D12Resource>,
    pub sss_guide: Option<ID3D12Resource>,
}

/// Gathers `ColorBeforeTransparency`, `DepthOfFieldGuide`, and `ScreenSpaceSubsurfaceScatteringGuide`
/// at `dlss::dispatch` time for `info`.
pub(super) fn prepare(
    host: &HostList,
    info: &super::DispatchInfo<'_>,
    held: &mut Vec<crate::resource::Held>,
    fresh: u64,
) -> Prepared {
    let render = info.render;
    note_targets(info.color_title, info.depth_title);
    let color_serial = COLOR_SERIAL.load(Relaxed);
    if color_serial == 0 {
        return Prepared { color_before_transparency: None, dof_guide: None, sss_guide: None };
    }
    // SAFETY: live D3D12 texture.
    let color_format = unsafe { info.primary_color.GetDesc().Format.0 };
    let depth_serial = depth_serial_of(info.depth_title);
    let now = crate::queue::presented() + 1;

    let key = MatchKey {
        color_serial,
        depth_serial,
        render,
        format: color_format,
        now,
        fresh,
    };

    let cut = transparency_cut();
    let color_before_transparency = if cut != TransparencyCut::Off {
        BEFORE_TRANSP.select_earliest_current(host.rr_before_transp(), key).map(|s| {
            let preserve_rt_glass = matches!(cut, TransparencyCut::NonGlass | TransparencyCut::Particles);
            if preserve_rt_glass {
                crate::cardzones::own(host, "layer: RR CBT glass merge");
                if let Some(merged) = merge_rt_glass_into_before_transp(
                    host,
                    render,
                    &s.texture,
                    info.primary_color,
                    info.primary_depth,
                    held,
                    fresh,
                ) {
                    super::once!(info, "Ray Reconstruction: tagged DLSSD.ColorBeforeTransparency (RT glass preserved)");
                    return merged;
                }
            }
            host.keep(&s.texture);
            super::once!(info, "Ray Reconstruction: tagged DLSSD.ColorBeforeTransparency");
            s.texture
        })
    } else {
        None
    };

    let dof_guide = if dof_guide_enabled() {
        Channel::select_pair(
            &BEFORE_DOF,
            &AFTER_DOF,
            [host.rr_before_dof(), host.rr_after_dof()],
            key,
        )
        .and_then(|(b, a)| {
            crate::cardzones::own(host, "layer: RR DoF guide");
            let tex = run_luminance_diff(host, render, &b.texture, &a.texture, &DOF_OUT, "dof")?;
            super::once!(info, "Ray Reconstruction: tagged DLSSD.DepthOfFieldGuide");
            Some(tex)
        })
    } else {
        None
    };

    let sss_guide = if sss_guide_enabled() {
        AFTER_SSS.select_latest_r16f(host.rr_after_sss(), key).map(|s| {
            host.keep(&s.texture);
            super::once!(info, "Ray Reconstruction: tagged DLSSD.ScreenSpaceSubsurfaceScatteringGuide");
            s.texture
        })
    } else {
        None
    };

    Prepared { color_before_transparency, dof_guide, sss_guide }
}

#[cfg(test)]
mod tests {
    use super::{TransparencyCut, parse_transparency_cut};

    #[test]
    fn parses_transparency_cut_modes() {
        assert_eq!(parse_transparency_cut(None), TransparencyCut::Off);
        assert_eq!(parse_transparency_cut(Some("")), TransparencyCut::Off);
        assert_eq!(parse_transparency_cut(Some("non_glass")), TransparencyCut::NonGlass);
        assert_eq!(parse_transparency_cut(Some("1")), TransparencyCut::NonGlass);
        assert_eq!(parse_transparency_cut(Some("all")), TransparencyCut::All);
        assert_eq!(parse_transparency_cut(Some("raw")), TransparencyCut::All);
        assert_eq!(parse_transparency_cut(Some("particles")), TransparencyCut::Particles);
        assert_eq!(parse_transparency_cut(Some("ptfx")), TransparencyCut::Particles);
        assert_eq!(parse_transparency_cut(Some("0")), TransparencyCut::Off);
        assert_eq!(parse_transparency_cut(Some("off")), TransparencyCut::Off);
    }

    #[cfg(windows)]
    #[test]
    fn compiles_luminance_diff_and_glass_merge_shaders() {
        let diff = super::super::compile_cs(super::DIFF_SOURCE, "main")
            .expect("colour guide diff HLSL must compile");
        assert!(!diff.is_empty());
        crate::root_text::check::compute(super::DIFF_SOURCE, &[&diff]);
        let merge = super::super::compile_cs(super::MERGE_GLASS_SOURCE, "main")
            .expect("colour guide glass merge HLSL must compile");
        assert!(!merge.is_empty());
        crate::root_text::check::compute(super::MERGE_GLASS_SOURCE, &[&merge]);
        let sss = super::super::compile_cs(super::SSS_LUM_SOURCE, "main")
            .expect("colour guide SSS luminance HLSL must compile");
        assert!(!sss.is_empty());
        crate::root_text::check::compute(super::SSS_LUM_SOURCE, &[&sss]);
    }
}
