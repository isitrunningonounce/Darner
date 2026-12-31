//! The car's and player-on-foot's mark each frame and the distortion field made
//! of it (`shaders/fgcar/mask_0.dxil` .. `mask_11.dxil`, compiled from
//! `shaders/fgcar/mask.hlsl`), from our copies of the frame's depth, stencil,
//! and motion vectors.
//!
//! Ported from LarpCity v1.4.2's `crates/larp-gpu/src/fgcar/mask.rs` (GPL-3.0-or-later).

use std::mem::ManuallyDrop;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// Precompiled from `shaders/fgcar/mask.hlsl` (`cs_6_0`, `-DPASS=0..11`).
const PASS_CODE: [&[u8]; PASSES] = [
    include_bytes!("../../../shaders/fgcar/mask_0.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_1.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_2.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_3.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_4.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_5.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_6.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_7.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_8.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_9.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_10.dxil"),
    include_bytes!("../../../shaders/fgcar/mask_11.dxil"),
];

/// The shader's PASS numbers.
const NEAREST: usize = 0;
const MARK: usize = 1;
const ROWS: usize = 2;
const COLUMNS: usize = 3;
const FIELD: usize = 4;
const LINES: usize = 5;
const UNDER: usize = 6;
const CLEAR: usize = 7;
const FEET: usize = 8;
const PERSON: usize = 9;
const FIGURE: usize = 10;
const LIMBS: usize = 11;
const PASSES: usize = 12;

/// Rounds of spreading the mark along rows, then columns, at most.
const SPREADS: usize = 4;
/// The longest line a spread takes (256 threads of 16 pixels).
const LONGEST: u32 = 4096;

/// Arguments of ROWS, COLUMNS, UNDER, and (PERSON, FIGURE, LIMBS) indirect dispatches.
const ARGUMENTS: u64 = size_of::<D3D12_DISPATCH_ARGUMENTS>() as u64;
const LINES_BYTES: u64 = 4 * ARGUMENTS;

/// t0-t3: stencil, motion, depth, previous mark; u0-u3: mark, field, nearest seed, box.
/// (u4, the lines buffer, is a root UAV descriptor.)
const TABLE: u32 = 8;
const SRVS: u32 = 4;
/// Ring of descriptor tables in the shared shader-visible heap.
const TABLES: u32 = 32;

/// Stencil: any vehicle part, and a vehicle's body (`stencil & BODY_MASK == BODY`).
const VEHICLE_STENCIL: u32 = 0x40;
const BODY_MASK: u32 = 0x43;
const BODY: u32 = 0x42;

/// The car the camera follows goes at most this share of the road's way from one frame to the next, once it is fast.
const FOLLOWED: f32 = 0.2;
/// The same for the player on foot: whoever goes further is somebody the player runs past.
const ON_FOOT: f32 = 0.25;

const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

#[repr(C)]
#[derive(Clone, Copy)]
struct Settings {
    size: [u32; 2],
    motion_size: [u32; 2],
    motion_scale: [f32; 2],
    stencil_bits: u32,
    seed_mask: u32,
    seed_value: u32,
    depth_inverted: u32,
    before_valid: u32,
    unit: f32,
    zone_unit: f32,
    shadow_zone: u32,
    zoom: f32,
    follow_share: f32,
    foot_share: f32,
}
const SETTINGS: u32 = (size_of::<Settings>() / 4) as u32;
const _: () = assert!(size_of::<Settings>() == 68);

struct Shared {
    root: ID3D12RootSignature,
    pipelines: Vec<ID3D12PipelineState>,
    indirect: ID3D12CommandSignature,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

fn shared(device: &ID3D12Device) -> Result<&'static Shared, String> {
    static SHARED: OnceLock<Result<Shared, String>> = OnceLock::new();
    SHARED.get_or_init(|| Shared::new(device)).as_ref().map_err(Clone::clone)
}

impl Shared {
    fn new(device: &ID3D12Device) -> Result<Shared, String> {
        let range = |kind, count, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: count,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        let ranges = [
            range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, SRVS, 0),
            range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, TABLE - SRVS, SRVS),
        ];
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: SETTINGS },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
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
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: TABLE - SRVS, RegisterSpace: 0 },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            ..Default::default()
        };
        let (mut blob, mut error) = (None, None);
        // SAFETY: plain root signature serialization.
        let serialized = unsafe { D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1_0, &mut blob, Some(&mut error)) };
        if let Err(e) = serialized {
            let msg = error.map(|b| unsafe { std::ffi::CStr::from_ptr(b.GetBufferPointer().cast()).to_string_lossy().into_owned() }).unwrap_or_default();
            return Err(format!("its root signature ({e} {msg})"));
        }
        let blob = blob.ok_or("its root signature (no blob)")?;
        // SAFETY: live blob bytes.
        let bytes = unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()) };
        // SAFETY: valid serialized root signature.
        let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, bytes) }.map_err(|e| format!("its root signature ({e})"))?;

        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // SAFETY: plain creation.
        let views: ID3D12DescriptorHeap = unsafe {
            device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: TABLE * TABLES,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
        }
        .map_err(|e| format!("its heap ({e})"))?;

        let mut pipelines = Vec::with_capacity(PASSES);
        for (pass, code) in PASS_CODE.iter().enumerate() {
            // SAFETY: the description points at the live code and root signature through the call.
            let pso = unsafe {
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: ManuallyDrop::new(Some(root.clone())),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                })
            }
            .map_err(|e| format!("its pass {pass}'s pipeline ({e})"))?;
            pipelines.push(pso);
        }

        let dispatch = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
        let indirect_desc = D3D12_COMMAND_SIGNATURE_DESC {
            ByteStride: size_of::<D3D12_DISPATCH_ARGUMENTS>() as u32,
            NumArgumentDescs: 1,
            pArgumentDescs: &dispatch,
            NodeMask: 0,
        };
        let mut signature: Option<ID3D12CommandSignature> = None;
        // SAFETY: valid description and out pointer.
        unsafe { device.CreateCommandSignature(&indirect_desc, None, &mut signature) }
            .map_err(|e| format!("its indirect dispatch ({e})"))?;
        let indirect = signature.ok_or("its indirect dispatch (none was made)")?;

        // SAFETY: plain queries of a live heap and device.
        unsafe {
            Ok(Shared {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                root,
                pipelines,
                indirect,
                next: AtomicU32::new(0),
            })
        }
    }
}

fn transition(resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer: a barrier never releases what it names.
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

fn plane_views(format: DXGI_FORMAT) -> Option<(DXGI_FORMAT, DXGI_FORMAT)> {
    match format {
        DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT => {
            Some((DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS, DXGI_FORMAT_X32_TYPELESS_G8X24_UINT))
        }
        DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_D24_UNORM_S8_UINT => {
            Some((DXGI_FORMAT_R24_UNORM_X8_TYPELESS, DXGI_FORMAT_X24_TYPELESS_G8_UINT))
        }
        _ => None,
    }
}

pub(crate) fn motion_view(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match format {
        DXGI_FORMAT_R16G16_TYPELESS | DXGI_FORMAT_R16G16_FLOAT => Some(DXGI_FORMAT_R16G16_FLOAT),
        DXGI_FORMAT_R32G32_TYPELESS | DXGI_FORMAT_R32G32_FLOAT => Some(DXGI_FORMAT_R32G32_FLOAT),
        _ => None,
    }
}

/// One frame's inputs, in [`REST`].
pub(crate) struct Inputs<'a> {
    pub depth: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    pub render: [u32; 2],
    pub vectors_size: [u32; 2],
    pub vectors_scale: [f32; 2],
    pub depth_inverted: bool,
    pub reset: bool,
    pub fov: f32,
}

fn seed_groups(height: u32) -> u32 {
    (height * 3).div_ceil(10).saturating_add(4).div_ceil(8)
}

fn sane_fov(fov: f32) -> bool {
    fov > 0.01 && fov < 3.1
}

fn zoom(before: f32, now: f32) -> f32 {
    if !sane_fov(now) {
        return 1.0;
    }
    ((before / 2.0).tan() / (now / 2.0).tan()).clamp(0.9, 1.1)
}

fn texture(device: &ID3D12Device, size: [u32; 2], format: DXGI_FORMAT, state: D3D12_RESOURCE_STATES, what: &str) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0].max(1)),
        Height: size[1].max(1),
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut resource = None;
    // SAFETY: valid committed resource creation (zeroed by D3D12).
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut resource) }
        .map_err(|e| format!("{what} could not be made ({e})"))?;
    resource.ok_or_else(|| format!("{what} could not be made"))
}

fn lines(device: &ID3D12Device) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: LINES_BYTES,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut resource = None;
    // SAFETY: valid committed buffer creation.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut resource) }
        .map_err(|e| format!("the box's lines could not be made ({e})"))?;
    resource.ok_or_else(|| "the box's lines could not be made".to_owned())
}

pub(crate) struct Mask {
    size: [u32; 2],
    marks: [ID3D12Resource; 2],
    next: usize,
    before_valid: bool,
    fov_before: Option<f32>,
    nearest: ID3D12Resource,
    bounds: ID3D12Resource,
    lines: ID3D12Resource,
    field: ID3D12Resource,
}

// SAFETY: D3D12 resources are free-threaded.
unsafe impl Send for Mask {}

impl Mask {
    pub(crate) fn new(device: &ID3D12Device, size: [u32; 2]) -> Result<Mask, String> {
        shared(device)?;
        if size[0] > LONGEST || size[1] > LONGEST {
            return Err(format!("render size {}x{} is past the spread's {LONGEST}", size[0], size[1]));
        }
        Ok(Mask {
            size,
            marks: [
                texture(device, size, DXGI_FORMAT_R32_UINT, REST, "a mark")?,
                texture(device, size, DXGI_FORMAT_R32_UINT, REST, "a mark")?,
            ],
            next: 0,
            before_valid: false,
            fov_before: None,
            nearest: texture(device, [1, 1], DXGI_FORMAT_R32_UINT, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, "the nearest seed")?,
            bounds: texture(device, [14, 1], DXGI_FORMAT_R32_UINT, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, "the mark's box")?,
            lines: lines(device)?,
            field: texture(device, size, DXGI_FORMAT_R16G16_FLOAT, REST, "the distortion field")?,
        })
    }

    pub(crate) fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Clears stale history when a frame's mask recording is skipped.
    pub(crate) fn reset_history(&mut self) {
        self.before_valid = false;
        self.fov_before = None;
    }

    /// Records this frame's mask and returns the distortion field resting in [`REST`].
    pub(crate) fn record(&mut self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, f: &Inputs) -> Result<ID3D12Resource, String> {
        let before_valid = std::mem::take(&mut self.before_valid) && !f.reset;
        let previous_fov = self.fov_before.take().filter(|_| before_valid);
        let shared = shared(device)?;
        if f.render != self.size {
            return Err(format!("the frame's render size {:?} is not the mark's {:?}", f.render, self.size));
        }
        // SAFETY: live resources.
        let (depth_desc, vectors_desc) = unsafe { (f.depth.GetDesc(), f.vectors.GetDesc()) };
        let (depth_format, stencil_format) = plane_views(depth_desc.Format)
            .ok_or_else(|| format!("the depth (format {}) has no stencil", depth_desc.Format.0))?;
        let motion_format = motion_view(vectors_desc.Format)
            .ok_or_else(|| format!("motion vectors of format {}", vectors_desc.Format.0))?;
        if depth_desc.Width < u64::from(f.render[0]) || depth_desc.Height < f.render[1] {
            return Err("the depth is smaller than the render size".to_owned());
        }
        if vectors_desc.Width < u64::from(f.vectors_size[0]) || vectors_desc.Height < f.vectors_size[1] {
            return Err("the motion vectors are smaller than their size in use".to_owned());
        }

        let zoom = previous_fov.map_or(1.0, |before| zoom(before, f.fov));
        self.fov_before = sane_fov(f.fov).then_some(f.fov);
        let write = self.next;
        let before = 1 - write;
        let foot = super::foot_on();
        let settings = Settings {
            size: f.render,
            motion_size: [f.vectors_size[0].max(1), f.vectors_size[1].max(1)],
            motion_scale: f.vectors_scale.map(|v| if v == 0.0 { 1.0 } else { v }),
            stencil_bits: VEHICLE_STENCIL,
            seed_mask: BODY_MASK,
            seed_value: BODY,
            depth_inverted: u32::from(f.depth_inverted),
            before_valid: u32::from(before_valid),
            unit: super::field_unit(f.render),
            zone_unit: super::zone_unit(f.render),
            shadow_zone: 1,
            zoom,
            follow_share: if super::follow_on() { FOLLOWED } else { 0.0 },
            foot_share: if foot { ON_FOOT } else { 0.0 },
        };

        let table_index = shared.next.fetch_add(1, Relaxed) % TABLES;
        let slot = table_index * TABLE;
        let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: shared.cpu + ((slot + at) * shared.step) as usize };
        let table = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: shared.gpu + u64::from(slot * shared.step) };
        let srv = |resource: &ID3D12Resource, format: DXGI_FORMAT, plane: u32, at: u32| {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, PlaneSlice: plane, ..Default::default() },
                },
            };
            // SAFETY: live resource and slot in our heap.
            unsafe { device.CreateShaderResourceView(resource, Some(&desc), cpu(at)) };
        };
        let uav = |resource: &ID3D12Resource, format: DXGI_FORMAT, at: u32| {
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
            };
            // SAFETY: live resource and slot in our heap.
            unsafe { device.CreateUnorderedAccessView(resource, None::<&ID3D12Resource>, Some(&desc), cpu(at)) };
        };
        srv(f.depth, stencil_format, 1, 0);
        srv(f.vectors, motion_format, 0, 1);
        srv(f.depth, depth_format, 0, 2);
        srv(&self.marks[before], DXGI_FORMAT_R32_UINT, 0, 3);
        uav(&self.marks[write], DXGI_FORMAT_R32_UINT, 4);
        uav(&self.field, DXGI_FORMAT_R16G16_FLOAT, 5);
        uav(&self.nearest, DXGI_FORMAT_R32_UINT, 6);
        uav(&self.bounds, DXGI_FORMAT_R32_UINT, 7);

        let all_uav = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
        let groups = [self.size[0].div_ceil(8), self.size[1].div_ceil(8)];
        // SAFETY: open command list; resources live and in REST.
        unsafe {
            list.ResourceBarrier(&[
                transition(&self.marks[write], REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
                transition(&self.field, REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
            ]);
            list.SetDescriptorHeaps(&[Some(shared.views.clone())]);
            list.SetComputeRootSignature(&shared.root);
            list.SetComputeRoot32BitConstants(0, SETTINGS, (&raw const settings).cast(), 0);
            list.SetComputeRootDescriptorTable(1, table);
            list.SetComputeRootUnorderedAccessView(2, self.lines.GetGPUVirtualAddress());
            let dispatch = |pass: usize, x: u32, y: u32| {
                list.SetPipelineState(&shared.pipelines[pass]);
                list.Dispatch(x, y, 1);
                list.ResourceBarrier(std::slice::from_ref(&all_uav));
            };
            let in_box = |pass: usize, at: u64| {
                dispatch(LINES, 1, 1);
                let (written, read) = (D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
                list.ResourceBarrier(&[transition(&self.lines, written, read)]);
                list.SetPipelineState(&shared.pipelines[pass]);
                list.ExecuteIndirect(&shared.indirect, 1, &self.lines, at, None::<&ID3D12Resource>, 0);
                list.ResourceBarrier(&[all_uav.clone(), transition(&self.lines, read, written)]);
            };
            let seeds = seed_groups(self.size[1]);
            dispatch(CLEAR, groups[0], groups[1]);
            dispatch(NEAREST, seeds, seeds);
            dispatch(MARK, seeds, seeds);
            if foot {
                dispatch(FEET, 1, 1);
                let (written, read) = (D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
                list.ResourceBarrier(&[transition(&self.lines, written, read)]);
                for pass in [PERSON, FIGURE, LIMBS] {
                    list.SetPipelineState(&shared.pipelines[pass]);
                    list.ExecuteIndirect(&shared.indirect, 1, &self.lines, 3 * ARGUMENTS, None::<&ID3D12Resource>, 0);
                    list.ResourceBarrier(std::slice::from_ref(&all_uav));
                }
                list.ResourceBarrier(&[transition(&self.lines, read, written)]);
            }
            for _ in 0..SPREADS {
                in_box(ROWS, 0);
                in_box(COLUMNS, ARGUMENTS);
            }
            in_box(UNDER, 2 * ARGUMENTS);
            dispatch(FIELD, groups[0], groups[1]);
            list.ResourceBarrier(&[
                transition(&self.marks[write], D3D12_RESOURCE_STATE_UNORDERED_ACCESS, REST),
                transition(&self.field, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, REST),
            ]);
        }
        self.next = before;
        self.before_valid = true;
        Ok(self.field.clone())
    }
}
