//! The program that works out animation graphs, on the card and on WARP: made-up graphs with every operation, several rounds, groups and
//! dispatches, and a workspace longer than what the program keeps in group memory, against the same sums done here.
use std::mem::ManuallyDrop;

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_1;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};

use super::super::testgpu::{Gpu, committed};
use super::ROUNDS_ON_RADV;

const GROUP: u32 = 1024;
/// Words of each buffer, those of them that are looked at (a place has 16 bits), and what one holds that nothing writes.
const ALL: u32 = 1 << 18;
const WORDS: usize = 1 << 16;
const UNTOUCHED: u16 = 0x5a5a;
/// Where in their buffers the graph, its workspace, its output, controls and constants begin, in steps of 8 words; and its table's first entry.
const GRAPH: u32 = 3;
const WORK: u32 = 5;
const OUTPUT: u32 = 7;
const CONTROLS: u32 = 9;
const CONSTANTS: u32 = 400;
const TABLE: u32 = 6;

/// Where an operand is, for a lane of a stream.
#[derive(Clone, Copy)]
enum From {
    /// An input, another for each lane.
    Input(u32),
    /// The lane's own result of an operation before (its place), or its neighbour's.
    Own(u32),
    Next(u32),
}

struct Op {
    code: u8,
    to: u32,
    from: [From; 2],
}

struct Graph {
    width: u32,
    streams: u32,
    controls: u32,
    constants: u32,
    /// Words of a stream's results.
    span: u32,
    rounds: Vec<Vec<Op>>,
}

fn half(bits: u16) -> f32 {
    let sign = if bits >> 15 != 0 { -1.0 } else { 1.0 };
    let (e, m) = (i32::from(bits >> 10 & 31), f32::from(bits & 1023));
    sign * match e {
        0 => m * 2f32.powi(-24),
        31 if m == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1024.0 + m) * 2f32.powi(e - 25),
    }
}

/// The bits of a number that is a half exactly.
fn bits(x: f32) -> u16 {
    (0..=u16::MAX).find(|&b| half(b).to_bits() == x.to_bits()).expect("a half")
}

impl Graph {
    /// Every operation, each on what the round before made: 3 to 14 and, last, 2.
    fn every(width: u32, streams: u32, controls: u32, constants: u32) -> Graph {
        let start = (controls.div_ceil(4) + constants.div_ceil(4)) * 4;
        let area = |n: u32| start + n / 4 * 4 * width + n % 4;
        let op = |code, to, a, b| Op { code, to: area(to), from: [a, b] };
        let (own, next) = (|n| From::Own(area(n)), |n| From::Next(area(n)));
        let mut rounds = vec![
            vec![op(3, 0, From::Input(0), From::Input(5)), op(4, 1, From::Input(1), From::Input(9)), op(5, 2, From::Input(2), From::Input(controls))],
            vec![op(9, 3, own(0), next(1)), op(10, 4, next(2), own(1)), op(8, 5, next(0), own(0))],
            vec![op(7, 6, own(3), own(3)), op(6, 7, own(4), next(5)), op(11, 8, next(3), own(0))],
            vec![op(14, 9, next(6), own(0)), op(12, 10, own(5), own(0)), op(13, 11, own(1), own(0))],
        ];
        let out = |code: u8, n: u32| Op { code, to: 0, from: [From::Input(n), From::Own(area(n))] };
        rounds.push((0..12).map(|n| out(2, n)).collect());
        Graph { width, streams, controls, constants, span: 12 * width, rounds }
    }

    fn inputs(&self) -> u32 {
        (self.controls.div_ceil(4) + self.constants.div_ceil(4)) * 4
    }

    fn place(&self, from: From, stream: u32, lane: u32) -> u32 {
        match from {
            From::Input(n) => (lane * 7 + stream + n) % self.inputs(),
            From::Own(at) => at + stream * self.span + 4 * lane,
            From::Next(at) => at + stream * self.span + 4 * (lane ^ 1),
        }
    }

    fn output(&self, n: u32, stream: u32, lane: u32) -> u32 {
        (n * self.streams + stream) * self.width + lane
    }

    /// The graph as the program reads it: its head, where each stream begins, and the streams' rounds of operations.
    fn written(&self) -> Vec<u16> {
        let mut all = vec![0u16; 8 + self.streams as usize];
        all[..4].copy_from_slice(&[self.controls, self.constants, self.width, self.rounds.len() as u32].map(|v| v as u16));
        for stream in 0..self.streams {
            all.resize(all.len().next_multiple_of(8), 0);
            all[8 + stream as usize] = u16::try_from(all.len()).unwrap();
            all.push(self.rounds.len() as u16);
            for round in &self.rounds {
                all.push(round.len() as u16);
                for op in round {
                    all.resize(all.len().next_multiple_of(8), 0);
                    let mut b = vec![op.code];
                    let to = if op.code == 2 { 0 } else { op.to + stream * self.span };
                    b.extend(u16::try_from(to).unwrap().to_le_bytes());
                    b.extend((self.width as u16).to_le_bytes());
                    for lane in 0..self.width {
                        for (k, from) in op.from.iter().enumerate().take(if matches!(op.code, 7 | 8 | 11..=14) { 1 } else { 2 }) {
                            let at = match (op.code, k, from) {
                                (2, 0, From::Input(n)) => self.output(*n, stream, lane),
                                _ => self.place(*from, stream, lane),
                            };
                            b.extend(u16::try_from(at).unwrap().to_le_bytes());
                        }
                    }
                    b.push(0);
                    all.extend(b.as_chunks::<2>().0.iter().map(|w| u16::from_le_bytes(*w)));
                }
            }
        }
        all
    }

    /// What the workspace and the output hold after it, NaN where nothing is written; and by place, which operation wrote it.
    fn reckoned(&self, inputs: &[u16]) -> (Vec<(f32, u8)>, Vec<(f32, u8)>) {
        let mut work = vec![(f32::NAN, 0u8); WORDS];
        let mut output = work.clone();
        for (w, i) in work.iter_mut().zip(inputs) {
            *w = (half(*i), 1);
        }
        for op in self.rounds.iter().flatten() {
            for (stream, lane) in (0..self.streams).flat_map(|s| (0..self.width).map(move |l| (s, l))) {
                let [a, b] = op.from.map(|f| self.place(f, stream, lane) as usize);
                if let (2, From::Input(n)) = (op.code, op.from[0]) {
                    output[self.output(n, stream, lane) as usize] = work[b];
                    continue;
                }
                let (x, y) = (work[a].0, work[b].0);
                let made = match op.code {
                    3 => x + y,
                    4 => x - y,
                    5 => x * y,
                    6 => x / y,
                    7 => x.abs(),
                    8 => -x,
                    9 => x.min(y),
                    10 => x.max(y),
                    11 => x.sin(),
                    12 => x.cos(),
                    13 => x.tan(),
                    _ => x.sqrt(),
                };
                work[(op.to + stream * self.span + 4 * lane) as usize] = (made, op.code);
            }
        }
        (work, output)
    }
}

/// Runs `code` on the graph, a dispatch for each run of groups: the words of the workspace and of the output after it.
fn run(gpu: &Gpu, code: &[u8], graph: &Graph, inputs: &[u16], dispatches: &[[u32; 2]]) -> [Vec<u16>; 2] {
    let buffer = |at: u32, words: &[u16]| {
        let mut all = vec![UNTOUCHED; ALL as usize];
        all[at as usize * 8..][..words.len()].copy_from_slice(words);
        let b = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, all.len() as u64 * 2, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        gpu.write_buffer(&b, 0, &all.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        b
    };
    let split = graph.controls.next_multiple_of(4) as usize;
    let program = buffer(GRAPH, &graph.written());
    let [work, output] = [buffer(0, &[]), buffer(0, &[])];
    let [controls, constants] = [buffer(CONTROLS, &inputs[..split]), buffer(CONSTANTS, &inputs[split..])];
    // (Views 0 and 3 are of the same memory, and so are 1 and 6.)
    let views = [(&work, 4), (&program, 4), (&constants, 4), (&work, 1), (&controls, 4), (&output, 1), (&program, 1)];
    let words = |words: &[u32]| {
        let b = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
        gpu.write_buffer(&b, 0, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        b
    };
    // The lists' words with bits above the slot's, as the engine's can have.
    let mut list = [0u32; 32];
    (0..7).for_each(|i| list[(TABLE + i) as usize] = 0x1000_0000 | (i + 2));
    let list = words(&list);
    let rows = words(&[OUTPUT, 0, CONTROLS, CONSTANTS, GRAPH, WORK, 0, 0]);
    // SAFETY: plain creations and a list that runs to its end before what it uses goes; the descriptions outlive the calls.
    unsafe {
        let heap: ID3D12DescriptorHeap = gpu
            .device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 1_000_000,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
            .unwrap();
        let step = gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        for (i, (buffer, lanes)) in views.iter().enumerate() {
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: if *lanes == 4 { DXGI_FORMAT_R16G16B16A16_UINT } else { DXGI_FORMAT_R16_UINT },
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV { NumElements: ALL / lanes, ..Default::default() },
                },
            };
            let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + (i + 2) * step };
            gpu.device.CreateUnorderedAccessView(*buffer, None, Some(&desc), at);
        }
        let root = |kind, register, space| D3D12_ROOT_PARAMETER1 {
            ParameterType: kind,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR1 { ShaderRegister: register, RegisterSpace: space, Flags: D3D12_ROOT_DESCRIPTOR_FLAG_NONE },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let mut parameters = [root(D3D12_ROOT_PARAMETER_TYPE_CBV, 128, 1), root(D3D12_ROOT_PARAMETER_TYPE_SRV, 252, 1), D3D12_ROOT_PARAMETER1::default()];
        parameters[2].ParameterType = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
        parameters[2].Anonymous.Constants = D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 8 };
        let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
            Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
            Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                    NumParameters: 3,
                    pParameters: parameters.as_ptr(),
                    Flags: D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED,
                    ..Default::default()
                },
            },
        };
        let mut blob = None;
        D3D12SerializeVersionedRootSignature(&desc, &mut blob, None).unwrap();
        let blob = blob.unwrap();
        let blob = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        let signature: ID3D12RootSignature = gpu.device.CreateRootSignature(0, blob).unwrap();
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(signature.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        // (The driver takes it: it is signed, and binds nothing the signature lacks.)
        let pipeline: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).unwrap();
        ManuallyDrop::drop(&mut desc.pRootSignature);
        gpu.run(|l| {
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            l.SetComputeRootSignature(&signature);
            l.SetPipelineState(&pipeline);
            l.SetComputeRootConstantBufferView(0, rows.GetGPUVirtualAddress());
            l.SetComputeRootShaderResourceView(1, list.GetGPUVirtualAddress());
            for [first, groups] in dispatches {
                let user = [0, 0, 0, 0, 32 * TABLE, *first, 0, 0u32];
                l.SetComputeRoot32BitConstants(2, 8, user.as_ptr().cast(), 0);
                l.Dispatch(*groups, 1, 1);
                l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
            }
        });
    }
    [(&work, WORK), (&output, OUTPUT)].map(|(b, at)| {
        let bytes = gpu.read_buffer(b, u64::from(at) * 16, WORDS as u64 * 2);
        bytes.as_chunks::<2>().0.iter().map(|w| u16::from_le_bytes(*w)).collect()
    })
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

fn graphs() -> [(Graph, Vec<[u32; 2]>); 3] {
    [
        // One group, all of it in the words kept.
        (Graph::every(256, 1, 30, 10), vec![[0, 1]]),
        // Results on both sides of the last word kept, streams over several groups, in two dispatches.
        (Graph::every(1500, 2, 1201, 1200), vec![[0, 1], [1, 2]]),
        // More inputs than words kept.
        (Graph::every(700, 3, 3000, 3000), vec![[0, 3]]),
    ]
}

/// Inputs whose sums and products are halves exactly: quarters from -4 to 4.
fn quarters(graph: &Graph) -> Vec<u16> {
    (0..graph.inputs()).map(|i| bits(((i * 37 + i / 32) % 33) as f32 / 4.0 - 4.0)).collect()
}

#[test]
fn it_works_out_every_operation_over_rounds_groups_and_the_end_of_the_words_kept() {
    let near = |code: u8, is: f32, want: f32| match code {
        // (By approximations of the card's.)
        6 | 14 => is == want || (is - want).abs() <= want.abs() / 256.0,
        11 | 12 => (is - want).abs() <= 0.02,
        // Near its poles a tangent says nothing.
        13 => want.abs() > 4.0 || (is - want).abs() <= 0.1,
        _ => is == want,
    };
    for gpu in Gpu::get().into_iter().chain([warp()]) {
        for (graph, dispatches) in graphs() {
            assert!(graph.width * graph.streams <= dispatches.iter().map(|d| d[1]).sum::<u32>() * GROUP);
            let inputs = quarters(&graph);
            let made = run(&gpu, ROUNDS_ON_RADV.1[0], &graph, &inputs, &dispatches);
            let (work, output) = graph.reckoned(&inputs);
            for (what, made, want) in [("workspace", &made[0], work), ("output", &made[1], output)] {
                for (i, (is, (want, code))) in made.iter().zip(want).enumerate() {
                    let right = match code {
                        0 => *is == UNTOUCHED,
                        _ if want.is_nan() => half(*is).is_nan(),
                        _ => near(code, half(*is), want),
                    };
                    assert!(right, "{what} {i} of {} lanes, operation {code}: {} ({is:#x}), not {want}", graph.width, half(*is));
                }
            }
        }
    }
}
