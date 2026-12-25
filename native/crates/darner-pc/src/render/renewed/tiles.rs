//! The program that sorts the screen's tiles for projected decals, on the card and on WARP: made-up tiles, against the same sorting done here.
use std::collections::BTreeSet;
use std::mem::ManuallyDrop;

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};

use super::super::testgpu::{Gpu, committed};

pub(super) const HASH: u64 = 0x0e90_505e_ff27_4aa4;
/// Tiles across and down, and pixels: the last row and column of tiles are cut.
const TILES: [u32; 2] = [24, 16];
const SIZE: [u32; 2] = [TILES[0] * 8 - 3, TILES[1] * 8 - 5];
const PLACES: usize = (TILES[0] * TILES[1]) as usize;
/// Where the two fields lie in an object's flags.
const FIELDS: [u32; 2] = [0x0001_ff00, 0x00e0_0000];
const NOTHING: u32 = 0x5a5a_5a5a;

/// An object as the program sees it: its number, its list of decals and its two fields.
#[derive(Clone, Copy, PartialEq)]
struct Object {
    number: u32,
    decals: u32,
    fields: [u32; 2],
}

/// The first five take decals, each with another key; the others take none: no number, no list, a field past its end.
const OBJECTS: [Object; 8] = [
    Object { number: 3, decals: 7, fields: [5, 1] },
    Object { number: 4, decals: 8, fields: [5, 1] },
    Object { number: 5, decals: 7, fields: [6, 1] },
    Object { number: 6, decals: 7, fields: [5, 2] },
    Object { number: 7, decals: 0, fields: [0, 0] },
    Object { number: 0, decals: 9, fields: [5, 1] },
    Object { number: 9, decals: u32::MAX, fields: [5, 1] },
    Object { number: 10, decals: 7, fields: [64, 1] },
];
const BARE: usize = 8;

fn takes(object: usize) -> bool {
    object < 5
}

/// What each pixel shows: an object, or [`BARE`].
fn picture() -> Vec<usize> {
    let mut all = vec![BARE; (TILES[0] * TILES[1] * 64) as usize];
    let mut dice = 0x2545_f491u32;
    let mut roll = |n: usize| {
        dice ^= dice << 13;
        dice ^= dice >> 17;
        dice ^= dice << 5;
        dice as usize % n
    };
    for tile in 0..PLACES {
        let (a, b, pixel) = (roll(5), roll(5), roll(64));
        for i in 0..64 {
            all[tile * 64 + i] = match tile % 8 {
                0 => a,
                // The upper four rows one object, the lower four another.
                1 => if i < 32 { 0 } else { 1 + a % 4 },
                // The same, with pixels between that take nothing.
                2 => if roll(3) == 0 { 5 + roll(4) } else if i < 32 { a } else { b },
                // One pixel of another.
                3 => if i == pixel { b } else { a },
                4 => 5 + roll(4),
                // One half without any.
                5 => if i < 32 { a } else { BARE },
                6 => roll(9),
                _ => if i % 8 < 4 { a } else { b },
            };
        }
    }
    all
}

/// The tiles of one key, and those of more.
fn reckoned(picture: &[usize]) -> [BTreeSet<u32>; 2] {
    let mut sorted = [BTreeSet::new(), BTreeSet::new()];
    for tile in 0..PLACES as u32 {
        let (x, y) = (tile % TILES[0], tile / TILES[0]);
        let there = (0..64).filter(|i| x * 8 + i % 8 < SIZE[0] && y * 8 + i / 8 < SIZE[1]);
        let keys: BTreeSet<usize> = there.map(|i| picture[(tile * 64 + i) as usize]).filter(|&o| takes(o)).collect();
        if !keys.is_empty() {
            sorted[usize::from(keys.len() > 1)].insert(y << 16 | x);
        }
    }
    sorted
}

pub(super) fn texture(device: &ID3D12Device, format: DXGI_FORMAT, size: [u32; 2], flags: D3D12_RESOURCE_FLAGS) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: size[0].into(),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    };
    let at_home = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe { device.CreateCommittedResource(&at_home, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.unwrap();
    made.unwrap()
}

/// Runs what `records` dispatches of a program that binds as a pack's do: the user data, the root's constants, and what it reads and writes, each a
/// raw buffer or a texture, from register 0 on.
pub(super) fn launch(
    gpu: &Gpu,
    code: &[u8],
    user: [u32; 8],
    root: &ID3D12Resource,
    [read, written]: [&[&ID3D12Resource]; 2],
    records: impl FnOnce(&ID3D12GraphicsCommandList7),
) {
    // SAFETY: plain creations and a list that runs to its end before what it uses goes; the descriptions outlive the calls.
    unsafe {
        let heap: ID3D12DescriptorHeap = gpu
            .device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 8, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 })
            .unwrap();
        let step = gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let place = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + i * step };
        let words = |b: &ID3D12Resource| (b.GetDesc().Width / 4) as u32;
        let raw = |b: &ID3D12Resource| b.GetDesc().Dimension == D3D12_RESOURCE_DIMENSION_BUFFER;
        for (i, b) in read.iter().enumerate() {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D12_BUFFER_SRV { NumElements: words(b), Flags: D3D12_BUFFER_SRV_FLAG_RAW, ..Default::default() } },
            };
            gpu.device.CreateShaderResourceView(*b, raw(b).then_some(&raw const desc), place(i));
        }
        for (i, b) in written.iter().enumerate() {
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Buffer: D3D12_BUFFER_UAV { NumElements: words(b), Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() } },
            };
            gpu.device.CreateUnorderedAccessView(*b, None, raw(b).then_some(&raw const desc), place(read.len() + i));
        }

        let ranges = [(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, read.len() as u32, 0), (D3D12_DESCRIPTOR_RANGE_TYPE_UAV, written.len() as u32, read.len() as u32)].map(|(kind, count, at)| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: count,
            BaseShaderRegister: 0,
            RegisterSpace: 2,
            OffsetInDescriptorsFromTableStart: at,
        });
        let parameters = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 8 } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
                Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 128, RegisterSpace: 1 } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 2, pDescriptorRanges: ranges.as_ptr() } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC { NumParameters: 3, pParameters: parameters.as_ptr(), ..Default::default() };
        let mut blob = None;
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None).unwrap();
        let blob = blob.unwrap();
        let signature: ID3D12RootSignature =
            gpu.device.CreateRootSignature(0, std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())).unwrap();
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(signature.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let pipeline: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).unwrap();
        ManuallyDrop::drop(&mut desc.pRootSignature);
        gpu.run(|l| {
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            l.SetComputeRootSignature(&signature);
            l.SetPipelineState(&pipeline);
            l.SetComputeRoot32BitConstants(0, 8, user.as_ptr().cast(), 0);
            l.SetComputeRootConstantBufferView(1, root.GetGPUVirtualAddress());
            l.SetComputeRootDescriptorTable(2, heap.GetGPUDescriptorHandleForHeapStart());
            records(l);
        });
    }
}

/// Runs `code`, each raw view beginning `early` words before what it is of: the tiles it says have one key, and more.
fn run(gpu: &Gpu, code: &[u8], picture: &[usize], early: [u32; 6]) -> [BTreeSet<u32>; 2] {
    let buffer = |words: &[u32]| {
        let b = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, words.len() as u64 * 4, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        gpu.write_buffer(&b, 0, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        b
    };
    let [lists_at, instances_at, objects_at, tiles_at, a_at, b_at] = early.map(|e| e as usize);
    let (mut lists, mut instances, mut objects) = (vec![0; 64], vec![0; 200], vec![0; 64]);
    for (i, o) in OBJECTS.iter().enumerate() {
        instances[instances_at + i * 12 + 8] = 0xabcd_0000 | o.number;
        objects[objects_at + i * 3 + 2] = o.fields[0] << 8 | o.fields[1] << 21 | 0x8000_0001;
        lists[lists_at + o.number as usize * 2] = o.decals;
    }
    let mut root = vec![0u32; 16384];
    root[..6].copy_from_slice(&[SIZE[0], SIZE[1], TILES[0], TILES[1], FIELDS[0], FIELDS[1]]);
    let [lists, instances, objects, root] = [lists, instances, objects, root].map(|w| buffer(&w));
    let tiles = buffer(&vec![NOTHING; PLACES + 4]);
    let [a, b] = [buffer(&[0; 16]), buffer(&[0; 16])];
    let shifts = [(28, early[0]), (26, early[1]), (24, early[2]), (22, early[3]), (20, early[4]), (18, early[5])].iter().fold(0, |all, (at, e)| all | e << at);
    // (A view's words early are the two bits above the two that a byte offset of words has.)
    let user = [0u32, 0, 0, 0, 0, 0, shifts << 2, 0];

    let mut pixels = vec![0u32; (TILES[0] * 8 * TILES[1] * 8 * 4) as usize];
    for (i, &o) in picture.iter().enumerate() {
        let (tile, i) = ((i / 64) as u32, (i % 64) as u32);
        let at = ((tile / TILES[0] * 8 + i / 8) * TILES[0] * 8 + tile % TILES[0] * 8 + i % 8) as usize * 4;
        // (The instance above, the object below, counted from one.)
        pixels[at + 1] = if o == BARE { 0 } else { (o as u32) << 16 | (o as u32 + 1) };
    }
    let size = [TILES[0] * 8, TILES[1] * 8];
    let seen = texture(&gpu.device, DXGI_FORMAT_R32G32B32A32_UINT, size, D3D12_RESOURCE_FLAG_NONE);
    let pitch = size[0] * 16;
    assert_eq!(pitch % 256, 0);
    gpu.copy_rows(&seen, &buffer(&pixels), DXGI_FORMAT_R32G32B32A32_UINT, size, pitch, true);
    launch(gpu, code, user, &root, [&[&lists, &instances, &seen], &[&objects, &tiles, &a, &b]], |l| {
        // SAFETY: a list that is being recorded.
        unsafe { l.Dispatch(TILES[0], TILES[1], 1) };
    });
    let read = |b: &ID3D12Resource, at: usize, n: usize| gpu.read_buffer(b, at as u64 * 4, n as u64 * 4).as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect::<Vec<_>>();
    let counts = [a_at, a_at + 8].map(|at| read(&a, at, 1)[0] as usize);
    assert_eq!(counts, [b_at, b_at + 8].map(|at| read(&b, at, 1)[0] as usize), "both counts of groups");
    let listed = read(&tiles, tiles_at, PLACES);
    // From the front those of one key, from the back the others, and nothing between.
    let (front, rest) = listed.split_at(counts[0]);
    let (between, back) = rest.split_at(rest.len() - counts[1]);
    assert!(between.iter().all(|&w| w == NOTHING));
    let sorted = [front, back].map(|l| l.iter().copied().collect::<BTreeSet<_>>());
    assert_eq!([sorted[0].len(), sorted[1].len()], counts, "a tile twice");
    sorted
}

fn warp() -> Gpu {
    // SAFETY: plain creations.
    unsafe {
        let adapter: IDXGIAdapter1 = CreateDXGIFactory1::<IDXGIFactory4>().unwrap().EnumWarpAdapter().unwrap();
        let mut device: Option<ID3D12Device> = None;
        D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_1, &mut device).unwrap();
        let device = device.unwrap();
        let queue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).unwrap();
        Gpu { device, queue }
    }
}

#[test]
fn a_tile_of_two_objects_is_not_taken_for_one_whatever_the_size_of_a_wave() {
    let picture = picture();
    let want = reckoned(&picture);
    assert!(want.iter().all(|w| w.len() > 100));
    let code = super::RENEWED.iter().find(|r| r.0 == HASH).unwrap().1[0];
    for gpu in Gpu::get().into_iter().chain([warp()]) {
        for early in [[0; 6], [1, 2, 3, 1, 2, 3], [3, 1, 2, 2, 3, 1]] {
            assert!(run(&gpu, code, &picture, early) == want, "{early:?}");
        }
    }
}

/// `HUSTLER_TILES_CODE`: another program for the same work, to see what it does with the same tiles.
#[test]
#[ignore = "needs a program to look at"]
fn what_another_program_makes_of_them() {
    let picture = picture();
    let want = reckoned(&picture);
    let code = std::fs::read(std::env::var("HUSTLER_TILES_CODE").unwrap()).unwrap();
    let [one, more] = run(&Gpu::get().unwrap(), &code, &picture, [0; 6]);
    println!("of one key: {}, should be {}; of more: {}, should be {}", one.len(), want[0].len(), more.len(), want[1].len());
    println!("taken for one though they have more: {}; the other way: {}", one.intersection(&want[1]).count(), more.intersection(&want[0]).count());
    println!("neither, or without a decal: {}", want.iter().flatten().filter(|t| !one.contains(t) && !more.contains(t)).count() + one.union(&more).filter(|t| !want.iter().any(|w| w.contains(t))).count());
}
