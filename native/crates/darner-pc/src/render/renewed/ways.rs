//! The programs a pack has with one way out of their loops too (`darner_pack::ONE_WAY`), in both forms over the same made-up things: what they write is
//! the same to the bit. Needs the pack, as the programs are the title's.
use std::mem::ManuallyDrop;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::desc::Stage;
use super::super::pack::{Pack, tests::real};
use super::super::testgpu::{Gpu, committed};

/// Every picture is so wide and high, and a picture with layers or of three dimensions so deep.
const SIZE: u32 = 64;
const DEEP: u32 = 4;
/// Every buffer has so many bytes: as many as a view of constants shows.
const BYTES: u64 = 65536;
const RGBA: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
const WORDS: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_UINT;
/// Where every list of the title's tables shows to: a picture, behind what the registers show.
const LISTED: u32 = 200;

/// What a program declares: kind (`PSVResourceType`), space, register, and what it is (`DxilResourceKind`).
#[derive(Clone, Copy, Debug)]
struct Bound {
    kind: u32,
    space: u32,
    register: u32,
    what: u32,
}

/// [`super::declared`] with what each is.
fn bound(code: &[u8]) -> Vec<Bound> {
    let data = super::part(code, b"PSV0").unwrap();
    let word = |at| super::word(data, at).unwrap();
    let list = 4 + word(0) as usize;
    let (count, size) = (word(list) as usize, word(list + 4) as usize);
    (0..count).map(|n| list + 8 + n * size).map(|at| Bound { kind: word(at), space: word(at + 4), register: word(at + 8), what: word(at + 16) }).collect()
}

/// Numbers one after the other that look like any.
struct Any(u32);

impl Any {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// From 0 to 1.
    fn part(&mut self) -> f32 {
        (self.next() >> 8) as f32 / 16_777_216.0
    }

    /// Of the kinds that stand in the title's buffers: parts of one with either sign, lengths, and small whole numbers.
    fn word(&mut self, whole: u32) -> u32 {
        match self.next() >> 8 & 7 {
            0..4 => self.part().to_bits(),
            4 => (-self.part()).to_bits(),
            5 => (self.part() * 64.0).to_bits(),
            _ => self.next() >> 8 & whole,
        }
    }
}

/// Everything one run is given, the same for both forms.
struct Given {
    user: [u32; 8],
    seed: u32,
    /// Of small whole numbers the bits that may be set.
    whole: u32,
    /// The picture the lists show to is one it writes.
    writes_listed: bool,
    /// Words of the buffers in the root: register, which word, and what it is.
    words: Vec<(u32, usize, u32)>,
    /// The register of the list of tiles, eight by eight of them, each by its first point.
    tiles: Option<u32>,
}

/// What the program wrote: each thing it may write, whole.
fn run(gpu: &Gpu, code: &[u8], uints: &[u32], given: &Given) -> Vec<Vec<u32>> {
    let all = bound(code);
    let mut any = Any(given.seed);
    let device = &gpu.device;
    // SAFETY: plain creations and lists that run to their end before what they use goes; the descriptions outlive the calls.
    unsafe {
        let buffer = |any: &mut Any, written: bool, listed: bool, of: Option<u32>| {
            let flags = if written { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE };
            let b = committed(device, D3D12_HEAP_TYPE_DEFAULT, BYTES, flags);
            let mut words: Vec<u32> = (0..BYTES / 4).map(|_| if listed { LISTED } else if written { 0 } else { any.word(given.whole) }).collect();
            given.words.iter().filter(|w| of == Some(w.0)).for_each(|&(_, at, word)| words[at] = word);
            gpu.write_buffer(&b, 0, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
            b
        };
        let picture = |any: &mut Any, what: u32, format: DXGI_FORMAT, written: bool| {
            let deep = if matches!(what, 4 | 7) { DEEP } else { 1 };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: if what == 4 { D3D12_RESOURCE_DIMENSION_TEXTURE3D } else { D3D12_RESOURCE_DIMENSION_TEXTURE2D },
                Width: SIZE.into(),
                Height: SIZE,
                DepthOrArraySize: deep as u16,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: if written { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE },
                ..Default::default()
            };
            let home = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let mut made: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(&home, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made).unwrap();
            let t = made.unwrap();
            let texels = SIZE * SIZE * deep;
            let words: Vec<u8> = (0..texels * 4)
                .flat_map(|_| match (written, format) {
                    (true, _) => 0,
                    (_, WORDS) => any.next() >> 8 & 0xffff,
                    _ => any.part().to_bits(),
                }
                .to_le_bytes())
                .collect();
            let up = committed(device, D3D12_HEAP_TYPE_UPLOAD, words.len() as u64, D3D12_RESOURCE_FLAG_NONE);
            let mut at = std::ptr::null_mut();
            up.Map(0, None, Some(&mut at)).unwrap();
            std::ptr::copy_nonoverlapping(words.as_ptr(), at.cast::<u8>(), words.len());
            up.Unmap(0, None);
            copies(gpu, &t, &up, what, format, true);
            t
        };
        let heap: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 256, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 })
            .unwrap();
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let place = |i: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + i as usize * step };
        let (mut kept, mut wrote) = (Vec::new(), Vec::new());
        let mut root: Vec<(D3D12_ROOT_PARAMETER_TYPE, u32, ID3D12Resource)> = Vec::new();
        // (Registers of space 2: what is read from slot 0 on, what is written from 64 on.)
        for b in &all {
            // (`PSVResourceType`: 1 a sampler, 2 constants, 3 to 5 read, 6 on written; `DxilResourceKind`: 2 a picture, 4 one of three dimensions, 7 one
            // with layers, 10 a typed buffer, 11 a raw one.)
            let (written, slot) = (b.kind >= 6, b.register + if b.kind >= 6 { 64 } else { 0 });
            match (b.kind, b.space) {
                (1, _) | (2, 0) => {}
                (2, 1) => root.push((D3D12_ROOT_PARAMETER_TYPE_CBV, b.register, buffer(&mut any, false, false, Some(b.register)))),
                (3..=5, 1) => root.push((D3D12_ROOT_PARAMETER_TYPE_SRV, b.register, buffer(&mut any, false, b.register == 252, Some(b.register)))),
                (_, 2) if matches!(b.what, 10 | 11) => {
                    let r = buffer(&mut any, written, false, None);
                    if !written && given.tiles == Some(b.register) {
                        let tiles: Vec<u8> = (0..BYTES as u32 / 16).flat_map(|n| [(n / 8 % 8) << 19 | (n % 8) << 3; 4]).flat_map(u32::to_le_bytes).collect();
                        gpu.write_buffer(&r, 0, &tiles);
                    }
                    let raw = b.what == 11;
                    let (format, each) = if raw { (DXGI_FORMAT_R32_TYPELESS, 4) } else { (RGBA, 16) };
                    let elements = (BYTES / each) as u32;
                    if written {
                        let view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                            Format: format,
                            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                                Buffer: D3D12_BUFFER_UAV { NumElements: elements, Flags: if raw { D3D12_BUFFER_UAV_FLAG_RAW } else { D3D12_BUFFER_UAV_FLAG_NONE }, ..Default::default() },
                            },
                        };
                        device.CreateUnorderedAccessView(&r, None, Some(&view), place(slot));
                        wrote.push((r, 0));
                    } else {
                        let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
                            Format: format,
                            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                                Buffer: D3D12_BUFFER_SRV { NumElements: elements, Flags: if raw { D3D12_BUFFER_SRV_FLAG_RAW } else { D3D12_BUFFER_SRV_FLAG_NONE }, ..Default::default() },
                            },
                        };
                        device.CreateShaderResourceView(&r, Some(&view), place(slot));
                        kept.push(r);
                    }
                }
                (_, 2) => {
                    let format = if !written && uints.contains(&b.register) { WORDS } else { RGBA };
                    let t = picture(&mut any, b.what, format, written);
                    if written {
                        device.CreateUnorderedAccessView(&t, None, None, place(slot));
                        wrote.push((t, b.what));
                    } else {
                        device.CreateShaderResourceView(&t, None, place(slot));
                        kept.push(t);
                    }
                }
                _ => panic!("{b:?}"),
            }
        }
        let listed = picture(&mut any, 2, RGBA, given.writes_listed);
        if given.writes_listed {
            device.CreateUnorderedAccessView(&listed, None, None, place(LISTED));
            wrote.push((listed, 2));
        } else {
            device.CreateShaderResourceView(&listed, None, place(LISTED));
            kept.push(listed);
        }

        let range = |kind, count, at| D3D12_DESCRIPTOR_RANGE { RangeType: kind, NumDescriptors: count, BaseShaderRegister: 0, RegisterSpace: 2, OffsetInDescriptorsFromTableStart: at };
        let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 64, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 16, 64)];
        let mut parameters = vec![
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 8 } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 2, pDescriptorRanges: ranges.as_ptr() } },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        parameters.extend(root.iter().map(|&(kind, register, _)| D3D12_ROOT_PARAMETER {
            ParameterType: kind,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: register, RegisterSpace: 1 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        }));
        let samplers = std::array::from_fn::<_, 2, _>(|i| D3D12_STATIC_SAMPLER_DESC {
            Filter: if i == 0 { D3D12_FILTER_MIN_MAG_MIP_LINEAR } else { D3D12_FILTER_MIN_MAG_MIP_POINT },
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            MaxLOD: D3D12_FLOAT32_MAX,
            ShaderRegister: i as u32,
            ..Default::default()
        });
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: parameters.len() as u32,
            pParameters: parameters.as_ptr(),
            NumStaticSamplers: 2,
            pStaticSamplers: samplers.as_ptr(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED,
        };
        let mut blob = None;
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None).unwrap();
        let blob = blob.unwrap();
        let signature: ID3D12RootSignature = device.CreateRootSignature(0, std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())).unwrap();
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(signature.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let pipeline: ID3D12PipelineState = device.CreateComputePipelineState(&desc).unwrap();
        ManuallyDrop::drop(&mut desc.pRootSignature);
        gpu.run(|l| {
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            l.SetComputeRootSignature(&signature);
            l.SetPipelineState(&pipeline);
            l.SetComputeRoot32BitConstants(0, 8, given.user.as_ptr().cast(), 0);
            l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
            for (i, (kind, _, b)) in (2..).zip(&root) {
                match *kind {
                    D3D12_ROOT_PARAMETER_TYPE_CBV => l.SetComputeRootConstantBufferView(i, b.GetGPUVirtualAddress()),
                    _ => l.SetComputeRootShaderResourceView(i, b.GetGPUVirtualAddress()),
                }
            }
            l.Dispatch(8, 8, 1);
        });
        let words = |bytes: Vec<u8>| bytes.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect::<Vec<_>>();
        wrote
            .iter()
            .map(|(r, what)| {
                if *what == 0 {
                    return words(gpu.read_buffer(r, 0, BYTES));
                }
                let bytes = u64::from(SIZE * SIZE * 16);
                let to = committed(device, D3D12_HEAP_TYPE_DEFAULT, bytes, D3D12_RESOURCE_FLAG_NONE);
                copies(gpu, r, &to, *what, RGBA, false);
                words(gpu.read_buffer(&to, 0, bytes))
            })
            .collect()
    }
}

/// All of a picture from a buffer or (not `into`) into one. (A row has 1,024 bytes, so they lie as close as they can.)
fn copies(gpu: &Gpu, t: &ID3D12Resource, b: &ID3D12Resource, what: u32, format: DXGI_FORMAT, into: bool) {
    let layers = if what == 7 { DEEP } else { 1 };
    let depth = if what == 4 { DEEP } else { 1 };
    for layer in 0..layers {
        let rows = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: u64::from(layer * SIZE * SIZE * 16),
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: SIZE, Height: SIZE, Depth: depth, RowPitch: SIZE * 16 },
        };
        let mut picture = D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(t.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: layer },
        };
        let mut buffer = D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(b.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: rows },
        };
        // SAFETY: a texture and a buffer with room for it, both there until the list has run. (Both come to the copy by themselves from the common state.)
        unsafe {
            gpu.run(|l| {
                let (to, from) = if into { (&picture, &buffer) } else { (&buffer, &picture) };
                l.CopyTextureRegion(to, 0, 0, 0, from, None);
            });
            ManuallyDrop::drop(&mut picture.pResource);
            ManuallyDrop::drop(&mut buffer.pResource);
        }
    }
}

/// On this PC's card. With `HUSTLER_WARP=1` on the software device, but one alone: two are for waves of 64 lanes, which that refuses, and it crashes in
/// the usual form of the screen probes'. (What stands in `Given` is chosen so that lanes leave the loops by each way: with a value taken from the wrong
/// one, each of the four programs wrote something else.)
#[test]
#[ignore = "needs a pack for AMD's RX 6000 cards (`HUSTLER_TEST_PACK`)"]
fn both_forms_write_the_same() {
    let Some(gpu) = Gpu::get() else { return };
    let pack = Pack::open(&real()).unwrap();
    // (With the registers whose pictures have whole numbers.)
    let programs: [(u64, &[u32]); 4] = [(0x8cb2_7ccf_2d50_c606, &[]), (0x5772_4872_8544_d74b, &[9]), (0xe9f0_44cc_2135_ac16, &[9]), (0x743d_2704_6a43_14fb, &[14, 15, 25])];
    let software = std::env::var("HUSTLER_WARP").is_ok_and(|v| v == "1");
    let mut said = Vec::new();
    for (hash, uints) in programs.into_iter().filter(|p| !software || p.0 == 0x743d_2704_6a43_14fb) {
        let [usual, one_way] = [false, true].map(|one_way| pack.program_in(hash, Stage::Compute, one_way).unwrap().code);
        assert!(*usual != *one_way, "{hash:016x}: the pack has it in one form");
        let (mut wrote, mut different) = (0, 0);
        for round in 0..24u32 {
            let mut any = Any(0x1234_5678 ^ round.wrapping_mul(0x9e37_79b9));
            // What decides whether there is anything to do: the picture's size, the tiles' list, the probes' grid, and how many lamps there are.
            let (size, lamps) = ((SIZE as f32).to_bits(), 1 + round % 5);
            let (words, tiles) = match hash {
                0x743d_2704_6a43_14fb => (vec![(128, 4, size), (128, 5, size), (128, 125, lamps), (128, 126, round / 5 % 2)], Some(23)),
                0x8cb2_7ccf_2d50_c606 => (vec![(128, 449, 8), (128, 450, 8), (128, 451, 8), (128, 125, lamps)], None),
                // (How deep a point is by its depth's texel, near and beside what the smaller picture says; and from where on all counts as far.)
                _ => {
                    let texel = (1.0 / SIZE as f32).to_bits();
                    let deep = [0.1f32, 0.3, 0.6, 1.0, 2.5][round as usize % 5].to_bits();
                    (vec![(128, 2, deep), (128, 3, 0), (128, 14, 1e9f32.to_bits()), (128, 19, texel), (128, 20, texel), (131, 225, SIZE), (131, 226, SIZE)], None)
                }
            };
            let given = Given { words, tiles, user: std::array::from_fn(|n| if n < 6 { any.next() & 12 } else { 0 }), seed: any.next() | 1, whole: [1, 3, 15, 63][round as usize % 4], writes_listed: hash == 0x8cb2_7ccf_2d50_c606 };
            let [a, b] = [&usual, &one_way].map(|code| run(&gpu, code, uints, &given));
            assert_eq!(a.len(), b.len());
            for (n, (a, b)) in a.iter().zip(&b).enumerate() {
                let off = a.iter().zip(b).filter(|(a, b)| a != b).count();
                wrote += a.iter().filter(|&&w| w != 0).count();
                different += off;
                if off != 0 {
                    println!("{hash:016x} round {round}, output {n}: {off} of {} words differ", a.len());
                }
            }
        }
        println!("{hash:016x}: {wrote} words written, {different} differ");
        said.push((hash, wrote, different));
    }
    assert!(said.iter().all(|&(_, wrote, different)| wrote > 2_000 && different == 0), "{said:x?}");
}
