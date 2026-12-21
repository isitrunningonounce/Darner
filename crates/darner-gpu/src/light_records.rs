//! Light for things without the title's rays: a floor under the light the
//! title measures at places of its choosing.
//!
//! A compute program of the title reads its cache of traced light at a short
//! list of places and stores, for each, the light arriving there (a 56-byte
//! record: nine coefficients of three colours as half floats, the first
//! three the mean of each colour). The title reads the records back and
//! chooses from them how bright some things are, a phone's screen among them.
//! Nothing fills that cache while the title's rays find nothing, so
//! indoors the records are close to black, and the phone's screen with them
//! (#1160).
//!
//! Here, right after that program, a pass of ours raises the mean of each
//! record to the light around, the slow mean of what the picture sends out
//! ([`crate::ambient::around`]), at the stand-in's own share. It is the mean with the
//! lamps and windows whole: they light a room however little of it they fill, and
//! a phone held up is seen against the floor, often the darkest of it. A record that
//! has more light than that keeps it, and the rest of a record (where the
//! light comes from) is left as it is.
//!
//! `DARNER_LIGHT_RECORDS=<multiple>` of that light (default 3; `0`: off). At 1 a phone
//! in a sunlit room was readable but about half as bright on screen as with the
//! title's rays; at 3 it is at about two thirds, and still far from its brightest.
//! Nothing is done while the stand-in for the indirect light is off or has
//! kept no frame yet, nor while the title's rays run.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

use crate::descriptor::View;
use crate::host::{HostList, host};
use crate::program_text::Text;

macro_rules! once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!($($arg)*));
    }};
}

/// The program's name in its container ([`crate::program_text`]).
const PROGRAM: Text = Text::new(32, 0xEC79_1F01_6123_7010);

/// The bytes of a record.
const RECORD: u64 = 56;
/// Records raised by one group of the pass.
const GROUP: u32 = 32;
/// Where the program stores the records: root parameter and place in its table, in dwords.
pub(crate) const RECORDS: (usize, u64) = (1, 24);
/// Its root constants; the first is how many records it fills.
pub(crate) const COUNT: usize = 2;

/// Whether the container is the program that stores the records.
pub(crate) fn is_program(container: &[u8]) -> bool {
    PROGRAM.is_in(container)
}

/// The multiple unless `DARNER_LIGHT_RECORDS` is set.
const DEFAULT: f32 = 3.0;

/// `DARNER_LIGHT_RECORDS`: the multiple of the light around the records are raised to.
fn level() -> f32 {
    static LEVEL: OnceLock<f32> = OnceLock::new();
    *LEVEL.get_or_init(|| parse(std::env::var("DARNER_LIGHT_RECORDS").ok().as_deref()))
}

fn parse(set: Option<&str>) -> f32 {
    match set.map(str::trim) {
        None | Some("") => DEFAULT,
        Some(v) => v.parse::<f32>().ok().filter(|l| l.is_finite() && *l >= 0.0).unwrap_or(DEFAULT).min(16.0),
    }
}

/// The records to raise: how many the program filled, and no more than its view holds.
fn records(filled: u32, bytes: u64) -> u32 {
    filled.min(u32::try_from(bytes / RECORD).unwrap_or(u32::MAX))
}

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=4, b0), UAV(u0), UAV(u1)"
#define CELLS (64 * 36)
// The slow mean before the lamps are held down (`crate::ambient`'s source).
#define WHOLE (103 * CELLS + 1)
cbuffer Set : register(b0) { float level; float constant; uint count; uint spare; };
RWByteAddressBuffer records : register(u0);
RWStructuredBuffer<float4> cells : register(u1);
[RootSignature(RS)]
[numthreads(32, 1, 1)]
void raise(uint3 id : SV_DispatchThreadID) {
    if (id.x >= count) return;
    float3 around = float3(1.0, 0.98, 0.94) * constant;
    if (constant == 0.0) {
        float3 room = cells[WHOLE].rgb;
        if (cells[CELLS].a == 0.0 || any(isnan(room)) || any(isinf(room))) return;
        around = max(room, 0.0) * level;
    }
    // The first coefficient of light that is the same from everywhere: the light over
    // the first harmonic, 1 / (2 * sqrt(pi)).
    float3 least = min(around * 3.5449077, 65000.0);
    uint2 was = records.Load2(id.x * 56);
    float3 mean = float3(f16tof32(was.x), f16tof32(was.x >> 16), f16tof32(was.y));
    mean = float3(isnan(mean.x) ? 0.0 : mean.x, isnan(mean.y) ? 0.0 : mean.y, isnan(mean.z) ? 0.0 : mean.z);
    uint3 now = f32tof16(max(mean, least));
    records.Store2(id.x * 56, uint2(now.x | now.y << 16, now.z | (was.y & 0xffff0000)));
}
"#;

struct Pass {
    root: ID3D12RootSignature,
    raise: ID3D12PipelineState,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn make(device: &ID3D12Device) -> windows::core::Result<Pass> {
    let code = crate::host::compile(SOURCE, s!("raise"), s!("cs_5_1"))?;
    // SAFETY: plain creations.
    unsafe {
        let root: ID3D12RootSignature = crate::root_text::make(device, SOURCE, &code)?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let raise = device.CreateComputePipelineState(&desc)?;
        Ok(Pass { root, raise })
    }
}

fn pass() -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        make(&host()?.device).inspect_err(|e| tracing::warn!(error = %e, "no floor under the light the title measures")).ok()
    })
    .as_ref()
}

fn dispatch(l: &ID3D12GraphicsCommandList, pass: &Pass, at: u64, cells: u64, words: [u32; 4]) {
    let barrier = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
    // SAFETY: an open list; addresses of live buffers in the unordered access state.
    unsafe {
        l.ResourceBarrier(std::slice::from_ref(&barrier));
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.raise);
        l.SetComputeRoot32BitConstants(0, 4, words.as_ptr().cast(), 0);
        l.SetComputeRootUnorderedAccessView(1, at);
        l.SetComputeRootUnorderedAccessView(2, cells);
        l.Dispatch(words[2].div_ceil(GROUP), 1, 1);
        l.ResourceBarrier(std::slice::from_ref(&barrier));
    }
}

/// Records the pass right after a dispatch of the program, which stored `filled` records in
/// `view`. The dispatch bound that view: its host copy is held by the list and what shaders
/// write there is already declared to come back to the title. It leaves a compute root
/// signature and pipeline of ours on the list. False if nothing was recorded.
pub(crate) fn after(list: &HostList, view: &View, filled: u32) -> bool {
    let multiple = level();
    if multiple == 0.0 || filled == 0 || crate::rt::rays_found() {
        return false;
    }
    let Some((cells, _, share, constant)) = crate::ambient::around() else {
        return false;
    };
    let (Some((at, bytes)), Some((from, len))) = (crate::descriptor::host::buffer_range(view), crate::descriptor::host::buffer_extent(view)) else {
        once!("light records: not raised, the view is not of a buffer");
        return false;
    };
    let count = records(filled, bytes);
    // (The copy the bind found: asked for by the whole buffer the view is of.)
    let Some(copy) = crate::descriptor::host::find_in_list(from, len) else {
        once!("light records: not raised, no host copy");
        return false;
    };
    if count == 0
        || copy.host_shape().1.0 & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0 == 0
        || copy.offset_in(at).is_none()
        || copy.left(at) < u64::from(count) * RECORD
    {
        once!(count, "light records: not raised, outside the host copy");
        return false;
    }
    let Some(pass) = pass() else {
        return false;
    };
    let (level, constant) = (share * multiple, constant * multiple);
    list.keep(cells);
    // SAFETY: a live buffer.
    let cells = unsafe { cells.GetGPUVirtualAddress() };
    dispatch(&list.list, pass, copy.gpu(at), cells, [level.to_bits(), constant.to_bits(), count, 0]);
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Relaxed) < 3 {
        tracing::info!(count, level, constant, "the light the title measures is raised to the light around (DARNER_LIGHT_RECORDS)");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_a_multiple_and_nonsense_is_the_default() {
        assert_eq!(parse(None), DEFAULT);
        assert_eq!(parse(Some("")), DEFAULT);
        assert_eq!(parse(Some("0")), 0.0);
        assert_eq!(parse(Some(" 0.5 ")), 0.5);
        assert_eq!(parse(Some("99")), 16.0);
        for bad in ["-1", "x", "nan", "inf"] {
            assert_eq!(parse(Some(bad)), DEFAULT, "{bad}");
        }
    }

    #[test]
    fn no_record_past_the_view_is_raised() {
        assert_eq!(records(3, 56 * 10), 3);
        assert_eq!(records(12, 56 * 10), 10);
        assert_eq!(records(12, 55), 0);
        assert_eq!(records(0, 560), 0);
    }

    /// Where the pass reads the whole mean is where the stand-in's source keeps it.
    #[test]
    fn the_whole_mean_is_read_where_it_is_kept() {
        for line in [
            "#define SHARES (2 * CELLS + 1)",
            "#define WHERE (SHARES + 25 * CELLS)",
            "#define DEPTHS (WHERE + CELLS)",
            "#define WHOLE (DEPTHS + 75 * CELLS)",
        ] {
            assert!(crate::ambient::SOURCE.contains(line), "{line}: moved, so WHOLE here is another place");
        }
    }

    #[test]
    fn another_program_is_not_taken_for_it() {
        assert!(!is_program(b""));
        assert!(!is_program(b"DXBC some other program that measures light at places"));
    }

    /// The pass on a device: dark records are raised to the light around, brighter ones and the
    /// rest of every record stay, and records past the count are left alone.
    #[test]
    fn dark_records_are_raised_and_nothing_else_changes() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain creation.
        if unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_err() {
            eprintln!("no device: skipped");
            return;
        }
        let device = device.expect("a device");
        let pass = make(&device).expect("the pass");
        let buffer = |heap, bytes: u64, flags, state| -> ID3D12Resource {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: flags,
                ..Default::default()
            };
            let mut made = None;
            let heap = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
            // SAFETY: a plain creation.
            unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.expect("a buffer");
            made.expect("a buffer")
        };
        const ROOM: usize = 64 * 36;
        // Four records: black, bright, black with a direction, and one past the count.
        let mut words = [0u32; 4 * 14];
        let bright = 0x4900u32; // 10.0
        words[14] = bright | bright << 16;
        words[15] = bright;
        words[29] = 0x1234_0000;
        words[41] = 0x3c00_3c00;
        const WHOLE: usize = 103 * ROOM + 1;
        let mut cells = vec![[0f32; 4]; WHOLE + 1];
        cells[ROOM] = [0.01, 0.01, 0.01, 1.0];
        cells[WHOLE] = [0.5, 0.25, 0.125, 0.0];
        let (record_bytes, cell_bytes) = (size_of_val(&words) as u64, (cells.len() * 16) as u64);
        let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let none = D3D12_RESOURCE_FLAG_NONE;
        let up = buffer(D3D12_HEAP_TYPE_UPLOAD, record_bytes + cell_bytes, none, D3D12_RESOURCE_STATE_GENERIC_READ);
        let back = buffer(D3D12_HEAP_TYPE_READBACK, record_bytes, none, D3D12_RESOURCE_STATE_COPY_DEST);
        let records = buffer(D3D12_HEAP_TYPE_DEFAULT, record_bytes, uav, D3D12_RESOURCE_STATE_COMMON);
        let room = buffer(D3D12_HEAP_TYPE_DEFAULT, cell_bytes, uav, D3D12_RESOURCE_STATE_COMMON);
        let mut got = [0u32; 4 * 14];
        // SAFETY: everything lives until the fence says the card is done.
        unsafe {
            let mut to = std::ptr::null_mut();
            up.Map(0, None, Some(&mut to)).expect("mapped");
            std::ptr::copy_nonoverlapping(words.as_ptr().cast::<u8>(), to.cast::<u8>(), record_bytes as usize);
            std::ptr::copy_nonoverlapping(cells.as_ptr().cast::<u8>(), to.cast::<u8>().add(record_bytes as usize), cell_bytes as usize);
            up.Unmap(0, None);
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).expect("a queue");
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).expect("a list");
            let turn = |r: &ID3D12Resource, before, after| {
                let mut barrier = D3D12_RESOURCE_BARRIER {
                    Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                    Anonymous: D3D12_RESOURCE_BARRIER_0 {
                        Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                            pResource: std::mem::ManuallyDrop::new(Some(r.clone())),
                            Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                            StateBefore: before,
                            StateAfter: after,
                        }),
                    },
                    ..Default::default()
                };
                list.ResourceBarrier(std::slice::from_ref(&barrier));
                std::mem::ManuallyDrop::drop(&mut (*barrier.Anonymous.Transition).pResource);
            };
            let (dest, unordered) = (D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            list.CopyBufferRegion(&records, 0, &up, 0, record_bytes);
            list.CopyBufferRegion(&room, 0, &up, record_bytes, cell_bytes);
            turn(&records, dest, unordered);
            turn(&room, dest, unordered);
            dispatch(&list, &pass, records.GetGPUVirtualAddress(), room.GetGPUVirtualAddress(), [1f32.to_bits(), 0, 3, 0]);
            turn(&records, unordered, D3D12_RESOURCE_STATE_COPY_SOURCE);
            list.CopyBufferRegion(&back, 0, &records, 0, record_bytes);
            list.Close().expect("closed");
            queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(&list).expect("a list"))]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
            queue.Signal(&fence, 1).expect("signalled");
            fence.SetEventOnCompletion(1, Default::default()).expect("waited");
            let mut from = std::ptr::null_mut();
            back.Map(0, None, Some(&mut from)).expect("mapped");
            std::ptr::copy_nonoverlapping(from.cast::<u32>(), got.as_mut_ptr(), got.len());
        }
        let half = |h: u32| {
            let (e, m) = ((h >> 10 & 31) as i32, (h & 1023) as f32);
            if e == 0 { m / 1024.0 * 2f32.powi(-14) } else { (1.0 + m / 1024.0) * 2f32.powi(e - 15) }
        };
        for record in [0, 28] {
            let mean = [half(got[record] & 0xffff), half(got[record] >> 16), half(got[record + 1] & 0xffff)];
            for (is, room) in mean.iter().zip([0.5f32, 0.25, 0.125]) {
                assert!((is / (room * 3.544_907_7) - 1.0).abs() < 0.002, "record at {record}: {mean:?}");
            }
        }
        assert_eq!(got[29] >> 16, 0x1234, "what shares a word with blue stays");
        assert_eq!(got[2..14], words[2..14]);
        assert_eq!(got[14..28], words[14..28], "a brighter record stays");
        assert_eq!(got[30..], words[30..], "the rest, and the record past the count, stay");
    }
}
