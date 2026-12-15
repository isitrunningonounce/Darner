//! Mirrored borders for the warp: the picture and its depth are reflected a few pixels out
//! at each edge, warped at that larger size and cropped back, so a turn shows a reflected
//! edge where the warp would otherwise smear one row of pixels. It cannot show what lies
//! beyond the camera's field of view.

use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use crate::dlssfg::View;
use crate::host::transition;

const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
const WRITE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
/// Descriptor ranges, each leased to one list until it has run.
const SLOTS: usize = 8;
const VIEWS: u32 = 4;
const DEPTH: DXGI_FORMAT = DXGI_FORMAT_R32_FLOAT;

const SHADER: &str = r#"
cbuffer Bounds : register(b0) {
    int2 colorSize, depthSize;
    int2 colorPad, depthPad;
};
Texture2D<float4> colorIn : register(t0);
Texture2D<float> depthIn : register(t1);
RWTexture2D<float4> colorOut : register(u0);
RWTexture2D<float> depthOut : register(u1);

// The margin on either side never exceeds the source extent.
int2 mirrorPixel(int2 p, int2 size) {
    return min(max(p, -1 - p), 2 * size - 1 - p);
}

[numthreads(8, 8, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    int2 p = int2(tid.xy);
    if (all(p < colorSize + 2 * colorPad))
        colorOut[p] = colorIn.Load(int3(mirrorPixel(p - colorPad, colorSize), 0));
    if (all(p < depthSize + 2 * depthPad))
        depthOut[p] = depthIn.Load(int3(mirrorPixel(p - depthPad, depthSize), 0));
}
"#;

/// The sizes and formats of one mirrored warp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layout {
    size: [u32; 2],
    depth: [u32; 2],
    pad: u32,
    depth_pad: [u32; 2],
    pub(super) format: DXGI_FORMAT,
    depth_srv: DXGI_FORMAT,
}

impl Layout {
    /// For `color` and its warp's `output` (one size), `depth` of which `render` is used,
    /// and `pad` pixels a side; `None` where it cannot be done (then the plain warp runs).
    pub(super) fn new(
        color: &D3D12_RESOURCE_DESC,
        depth: &D3D12_RESOURCE_DESC,
        output: &D3D12_RESOURCE_DESC,
        render: [u32; 2],
        pad: u32,
    ) -> Option<Self> {
        let plain = |d: &D3D12_RESOURCE_DESC| {
            d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D && d.DepthOrArraySize == 1 && d.SampleDesc.Count == 1 && d.MipLevels == 1
        };
        if !(1..=256).contains(&pad)
            || !plain(color)
            || !plain(depth)
            || !plain(output)
            || color.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
            || depth.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
            || !output.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
            || (color.Width, color.Height) != (output.Width, output.Height)
            || u64::from(render[0]) > depth.Width
            || render[1] > depth.Height
        {
            return None;
        }
        // The stored values as they are: a typed sRGB view would decode them before the
        // UNORM store, and integer views cannot be read here.
        let format = match color.Format {
            DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM => DXGI_FORMAT_R8G8B8A8_UNORM,
            DXGI_FORMAT_B8G8R8A8_TYPELESS | DXGI_FORMAT_B8G8R8A8_UNORM => DXGI_FORMAT_B8G8R8A8_UNORM,
            DXGI_FORMAT_R10G10B10A2_TYPELESS | DXGI_FORMAT_R10G10B10A2_UNORM => DXGI_FORMAT_R10G10B10A2_UNORM,
            DXGI_FORMAT_R16G16B16A16_TYPELESS | DXGI_FORMAT_R16G16B16A16_FLOAT => DXGI_FORMAT_R16G16B16A16_FLOAT,
            _ => return None,
        };
        if format != output.Format {
            return None;
        }
        // Plane zero of a typeless depth-stencil texture is the depth; a fully typed depth
        // texture cannot be read as a shader resource.
        let depth_srv = match depth.Format {
            DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_R32_FLOAT => DEPTH,
            DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_R16_UNORM => DXGI_FORMAT_R16_UNORM,
            DXGI_FORMAT_R24G8_TYPELESS => DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
            DXGI_FORMAT_R32G8X24_TYPELESS => DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
            _ => return None,
        };
        let size = [u32::try_from(color.Width).ok()?, color.Height];
        let limit = D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION;
        let mut depth_pad = [0; 2];
        for i in 0..2 {
            if size[i] < pad || size[i] > limit - 2 * pad || !(1..=limit).contains(&render[i]) {
                return None;
            }
            // Each axis on its own, to the nearest depth texel.
            let n = (pad * render[i] + size[i] / 2) / size[i];
            if n == 0 || n > render[i] || render[i] + 2 * n > limit {
                return None;
            }
            depth_pad[i] = n;
        }
        let plan = Self { size, depth: render, pad, depth_pad, format, depth_srv };
        let pixels = |[w, h]: [u32; 2]| u64::from(w) * u64::from(h);
        let bpp = if format == DXGI_FORMAT_R16G16B16A16_FLOAT { 8 } else { 4 };
        let bytes = 2 * bpp * pixels(plan.wide()) + 4 * pixels(plan.wide_depth());
        // A bound even for a legal but huge texture.
        (bytes <= 256 * 1024 * 1024).then_some(plan)
    }

    /// The mirrored picture's size, and its depth's.
    pub(super) fn wide(self) -> [u32; 2] {
        self.size.map(|n| n + 2 * self.pad)
    }

    pub(super) fn wide_depth(self) -> [u32; 2] {
        [0, 1].map(|i| self.depth[i] + 2 * self.depth_pad[i])
    }

    fn constants(self) -> [u32; 8] {
        let [w, h] = self.size;
        let [dw, dh] = self.depth;
        let [dx, dy] = self.depth_pad;
        [w, h, dw, dh, self.pad, self.pad, dx, dy]
    }

    /// The picture's part of the mirrored one.
    pub(super) fn crop(self) -> D3D12_BOX {
        D3D12_BOX { left: self.pad, top: self.pad, front: 0, right: self.pad + self.size[0], bottom: self.pad + self.size[1], back: 1 }
    }

    /// `view` with its projection widened to the mirrored picture.
    pub(super) fn camera(self, view: &View) -> View {
        let mut wide = *view;
        // Rows are vectors: the projection's columns scale, its inverse's rows.
        for i in 0..2 {
            let scale = f64::from(self.size[i]) / f64::from(self.wide()[i]);
            for j in 0..4 {
                wide.to_clip[j][i] *= scale;
                wide.from_clip[i][j] /= scale;
            }
        }
        wide
    }
}

struct Pass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    heap: ID3D12DescriptorHeap,
    slots: [Arc<()>; SLOTS],
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        let range = |kind, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: 2,
            OffsetInDescriptorsFromTableStart: at,
            ..Default::default()
        };
        let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 2)];
        let root = crate::host::root_signature_from_params(
            device,
            &[
                crate::host::root_param_constants(0, 8),
                D3D12_ROOT_PARAMETER {
                    ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                    Anonymous: D3D12_ROOT_PARAMETER_0 {
                        DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                            NumDescriptorRanges: ranges.len() as u32,
                            pDescriptorRanges: ranges.as_ptr(),
                        },
                    },
                    ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
                },
            ],
        )?;
        let code = crate::host::compile(SHADER, s!("main"), s!("cs_5_1"))?;
        // SAFETY: the description borrows the root and the code for the creation.
        unsafe {
            let pipeline = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })?;
            let heap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: SLOTS as u32 * VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(Self { root, pipeline, heap, slots: std::array::from_fn(|_| Arc::new(())) })
        }
    }

    fn dispatch(&self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList, slot: usize, color: &ID3D12Resource, depth: &ID3D12Resource, targets: &Targets) {
        let layout = targets.layout;
        let constants = layout.constants();
        let [x, y] = [0, 1].map(|i| layout.wide()[i].max(layout.wide_depth()[i]).div_ceil(8));
        // SAFETY: the slot is this list's alone until it has run; both inputs are in READ;
        // only our two textures change state here, and go back.
        unsafe {
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            let offset = slot as u32 * VIEWS * step;
            let cpu = |i: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.heap.GetCPUDescriptorHandleForHeapStart().ptr + (offset + i * step) as usize };
            let gpu = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.heap.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(offset) };
            for (i, src, dst, format) in [(0, color, &targets.color, layout.format), (1, depth, &targets.depth, layout.depth_srv)] {
                let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
                };
                device.CreateShaderResourceView(src, Some(&srv), cpu(i));
                // Our own typed, single-level textures.
                device.CreateUnorderedAccessView(dst, None, None, cpu(i + 2));
            }
            list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRoot32BitConstants(0, 8, constants.as_ptr().cast(), 0);
            list.SetComputeRootDescriptorTable(1, gpu);
            let barriers = |from, to| [transition(&targets.color, from, to), transition(&targets.depth, from, to)];
            list.ResourceBarrier(&barriers(READ, WRITE));
            list.Dispatch(x, y, 1);
            list.ResourceBarrier(&barriers(WRITE, READ));
        }
    }
}

/// The mirrored picture and depth of one layout, at rest in READ.
pub(super) struct Targets {
    pub(super) layout: Layout,
    pub(super) color: ID3D12Resource,
    pub(super) depth: ID3D12Resource,
}

impl Targets {
    fn new(device: &ID3D12Device, layout: Layout) -> Option<Self> {
        for (format, write) in [(layout.format, true), (layout.depth_srv, false), (DEPTH, true)] {
            let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: format, ..Default::default() };
            // SAFETY: a plain query into a structure of its size.
            unsafe {
                device
                    .CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut support).cast(), size_of_val(&support) as u32)
                    .ok()?;
            }
            let mut required = D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_SHADER_LOAD;
            if write {
                required |= D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW | D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE;
                if !support.Support2.contains(D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE) {
                    return None;
                }
            }
            if !support.Support1.contains(required) {
                return None;
            }
        }
        let texture = |[width, height]: [u32; 2], format| {
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(width),
                Height: height,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: a checked size and a typed UAV format on the default heap.
            unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, READ, None, &mut made).ok()? };
            made.inspect(|t| crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, t))
        };
        Some(Self { layout, color: texture(layout.wide(), layout.format)?, depth: texture(layout.wide_depth(), DEPTH)? })
    }
}

/// What a list that mirrored keeps until it has run, whatever NGX did after.
pub(super) struct Hold {
    _slot: Arc<()>,
    _pass: Arc<Pass>,
    _targets: Arc<Targets>,
    _resources: [ID3D12Resource; 2],
}

/// A mirror recorded: the targets to warp, and what the list keeps.
pub(super) struct Mirrored {
    pub(super) targets: Arc<Targets>,
    pub(super) hold: Hold,
}

#[derive(Default)]
pub(super) struct Margin {
    pass: Option<Arc<Pass>>,
    targets: [Option<Arc<Targets>>; 2],
    failed: bool,
}

fn free_slot<T>(slots: &[Arc<T>]) -> Option<usize> {
    slots.iter().position(|s| Arc::strong_count(s) == 1)
}

fn target_slot<T>(slots: &[Option<Arc<T>>], matches: impl Fn(&T) -> bool) -> Option<usize> {
    slots
        .iter()
        .position(|s| s.as_deref().is_some_and(&matches))
        .or_else(|| slots.iter().position(|s| s.as_ref().is_none_or(|t| Arc::strong_count(t) == 1)))
}

impl Margin {
    /// No mirror again this run (the plain warp runs); lists in flight keep their own.
    pub(super) fn disable(&mut self) {
        self.failed = true;
        self.targets = [None, None];
        self.pass = None;
    }

    pub(super) fn before_resize(&mut self) {
        // Targets lists still hold stay visible to `target_slot`: at most two sets exist.
        for entry in &mut self.targets {
            if entry.as_ref().is_some_and(|t| Arc::strong_count(t) == 1) {
                *entry = None;
            }
        }
    }

    /// Mirrors `color` and `depth` (both in READ, left there) for `layout`; `None` where
    /// nothing was recorded, so the caller warps the plain picture.
    pub(super) fn record(
        &mut self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        color: &ID3D12Resource,
        depth: &ID3D12Resource,
        layout: Layout,
    ) -> Option<Mirrored> {
        if self.failed {
            return None;
        }
        if self.pass.is_none() {
            match Pass::new(device) {
                Ok(pass) => self.pass = Some(Arc::new(pass)),
                Err(error) => {
                    tracing::warn!(%error, "Frame Warp: the mirrored edge shader is not there, the plain warp runs");
                    self.disable();
                    return None;
                }
            }
        }
        let pass = self.pass.as_ref()?;
        let slot = free_slot(&pass.slots)?;
        let index = target_slot(&self.targets, |t| t.layout == layout)?;
        let entry = &mut self.targets[index];
        if entry.as_ref().is_none_or(|t| t.layout != layout) {
            *entry = None;
            let Some(made) = Targets::new(device, layout) else {
                tracing::warn!(?layout, "Frame Warp: no mirrored edge textures, the plain warp runs");
                self.disable();
                return None;
            };
            tracing::info!(?layout, "Frame Warp: mirrored edge textures made");
            *entry = Some(Arc::new(made));
        }
        let targets = entry.as_ref()?.clone();
        pass.dispatch(device, list, slot, color, depth, &targets);
        let hold = Hold { _slot: pass.slots[slot].clone(), _pass: pass.clone(), _targets: targets.clone(), _resources: [color.clone(), depth.clone()] };
        Some(Mirrored { targets, hold })
    }
}

/// The margins of the whole run.
pub(super) static MARGIN: Mutex<Option<Margin>> = Mutex::new(None);

#[cfg(test)]
mod tests;
