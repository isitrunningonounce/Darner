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
