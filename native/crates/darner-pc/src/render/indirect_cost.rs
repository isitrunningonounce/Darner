//! Times for people: what a dispatch whose numbers the card reads costs when there is nothing to do (a measurement, not a test of anything).
use windows::Win32::Graphics::Direct3D12::*;

use super::barriers_cost::signature;
use super::pipelines::tests::compiled;
use super::testgpu::{Gpu, committed};

const EACH: u64 = 2000;

#[test]
#[ignore = "a measurement"]
fn what_calls_with_nothing_to_do_cost() {
    let Some(gpu) = Gpu::get() else { return };
    let d = &gpu.device;
    let code = |n: u32| {
        compiled("cs_6_6", &format!("RWStructuredBuffer<uint> o : register(u0); [numthreads(8, 8, 1)] void main(uint3 i : SV_DispatchThreadID) {{ o[(i.x + i.y * 64) & 4095] = i.x * {n}; }}"))
    };
    let (Some(one), Some(two)) = (code(3), code(5)) else { return };
    let root = signature(d);
    // SAFETY: plain creations and lists of our own, run to their end; the buffers hold what the calls read.
    unsafe {
        let made = |code: &[u8]| -> ID3D12PipelineState {
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let state = d.CreateComputePipelineState(&desc).unwrap();
            std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
            state
        };
        let states = [made(&one), made(&two)];
        let argument = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
        let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &argument, NodeMask: 0 };
        let mut calls: Option<ID3D12CommandSignature> = None;
        d.CreateCommandSignature(&desc, None, &mut calls).unwrap();
        let calls = calls.unwrap();
        let written = committed(d, D3D12_HEAP_TYPE_DEFAULT, 65536, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let numbers = committed(d, D3D12_HEAP_TYPE_DEFAULT, EACH * 24, D3D12_RESOURCE_FLAG_NONE);
        // The first half says nought, the second one group.
        let words: Vec<u8> = (0..EACH * 6).flat_map(|i| u32::from(i >= EACH * 3).to_le_bytes()).collect();
        gpu.write_buffer(&numbers, 0, &words);
        let mut queries: Option<ID3D12QueryHeap> = None;
        d.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut queries).unwrap();
        let (queries, times) = (queries.unwrap(), committed(d, D3D12_HEAP_TYPE_DEFAULT, 16, D3D12_RESOURCE_FLAG_NONE));
        let rate = gpu.queue.GetTimestampFrequency().unwrap() as f64;
        for (name, direct, half, other_state, view) in [
            ("a plain call of one group", true, 1, false, false),
            ("read by the card, one group", false, 1, false, false),
            ("read by the card, nothing", false, 0, false, false),
            ("  the same, a root view set before each", false, 0, false, true),
            ("  the same, another state before each", false, 0, true, true),
            ("a plain call of nothing, another state before each", true, 0, true, true),
        ] {
            let mut least = f64::MAX;
            for _ in 0..5 {
                gpu.run(|l| {
                    l.SetComputeRootSignature(&root);
                    l.SetPipelineState(&states[0]);
                    l.SetComputeRootUnorderedAccessView(0, written.GetGPUVirtualAddress());
                    l.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                    for i in 0..EACH {
                        if other_state {
                            l.SetPipelineState(&states[i as usize & 1]);
                        }
                        if view {
                            l.SetComputeRootUnorderedAccessView(0, written.GetGPUVirtualAddress() + 256 * (i & 7));
                        }
                        if direct {
                            l.Dispatch(half as u32, 1, 1);
                        } else {
                            l.ExecuteIndirect(&calls, 1, &numbers, half * EACH * 12 + i * 12, None, 0);
                        }
                    }
                    l.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                    l.ResolveQueryData(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &times, 0);
                });
                let t: Vec<u64> = gpu.read_buffer(&times, 0, 16).chunks(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
                least = least.min((t[1] - t[0]) as f64 / rate * 1e6 / EACH as f64);
            }
            println!("  {least:7.3} us  {name}");
        }
    }
    let said = gpu.complaints();
    println!("{} complaints{}", said.len(), said.first().map_or(String::new(), |s| format!(": {s}")));
}

/// Direct3D promises 65535 groups in x; the title asks for up to 259200 at once (its gather of light at 3840x2160). What the card makes of that.
#[test]
#[ignore = "a measurement"]
fn how_many_groups_of_a_large_call_run() {
    let Some(gpu) = Gpu::get() else { return };
    let d = &gpu.device;
    let Some(code) = compiled(
        "cs_6_6",
        "RWStructuredBuffer<uint> o : register(u0); [numthreads(1, 1, 1)] void main(uint3 g : SV_GroupID) { uint was; InterlockedAdd(o[0], 1, was); InterlockedMax(o[1], g.x, was); \
         InterlockedAdd(o[2 + (g.x >> 16)], 1, was); }",
    ) else {
        return;
    };
    let root = signature(d);
    // SAFETY: plain creations and lists of our own, run to their end.
    unsafe {
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let state: ID3D12PipelineState = d.CreateComputePipelineState(&desc).unwrap();
        std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
        let argument = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
        let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &argument, NodeMask: 0 };
        let mut calls: Option<ID3D12CommandSignature> = None;
        d.CreateCommandSignature(&desc, None, &mut calls).unwrap();
        let calls = calls.unwrap();
        for n in [65_535u32, 65_536, 65_537, 115_200, 131_072, 259_200] {
            let written = committed(d, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
            let numbers = committed(d, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
            gpu.write_buffer(&written, 0, &[0; 256]);
            gpu.write_buffer(&numbers, 0, &[n, 1, 1].iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>());
            gpu.run(|l| {
                l.SetComputeRootSignature(&root);
                l.SetPipelineState(&state);
                l.SetComputeRootUnorderedAccessView(0, written.GetGPUVirtualAddress());
                l.ExecuteIndirect(&calls, 1, &numbers, 0, None, 0);
            });
            let got: Vec<u32> = gpu.read_buffer(&written, 0, 32).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
            println!("  asked for {n}: {} ran, the last {}, by 65536: {:?}", got[0], got[1], &got[2..6]);
        }
    }
    println!("{:?}", gpu.complaints());
}

/// The same with groups of the sizes the title's programs have: whether the card counts groups or threads, and what it does past the most.
#[test]
#[ignore = "a measurement"]
fn how_many_threads_of_a_large_call_run() {
    let Some(gpu) = Gpu::get() else { return };
    let d = &gpu.device;
    let root = signature(d);
    for (size, threads) in [("8, 4, 1", 32u32), ("8, 8, 1", 64), ("64, 1, 1", 64)] {
        let Some(code) = compiled(
            "cs_6_6",
            &format!(
                "RWStructuredBuffer<uint> o : register(u0); [WaveSize(32)] [numthreads({size})] void main(uint3 g : SV_GroupID, uint i : SV_GroupIndex) {{ uint was; \
                 if (i == 0) {{ InterlockedAdd(o[0], 1, was); InterlockedMax(o[1], g.x, was); }} InterlockedAdd(o[2], 1, was); }}"
            ),
        ) else {
            return;
        };
        // SAFETY: plain creations and lists of our own, run to their end.
        unsafe {
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let state: ID3D12PipelineState = d.CreateComputePipelineState(&desc).unwrap();
            std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
            let argument = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
            let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &argument, NodeMask: 0 };
            let mut calls: Option<ID3D12CommandSignature> = None;
            d.CreateCommandSignature(&desc, None, &mut calls).unwrap();
            let calls = calls.unwrap();
            for n in [65_535u32, 65_536, 65_537, 115_200, 131_072, 131_073, 153_920, 259_200] {
                let written = committed(d, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
                let numbers = committed(d, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
                gpu.write_buffer(&written, 0, &[0; 256]);
                gpu.write_buffer(&numbers, 0, &[n, 1, 1].iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>());
                gpu.run(|l| {
                    l.SetComputeRootSignature(&root);
                    l.SetPipelineState(&state);
                    l.SetComputeRootUnorderedAccessView(0, written.GetGPUVirtualAddress());
                    l.ExecuteIndirect(&calls, 1, &numbers, 0, None, 0);
                });
                let got: Vec<u32> = gpu.read_buffer(&written, 0, 12).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
                println!("  [{size}] asked for {n}: {} groups ran, the last {}, {} threads of {}", got[0], got[1], got[2], n * threads);
            }
        }
    }
    println!("{:?}", gpu.complaints());
}
