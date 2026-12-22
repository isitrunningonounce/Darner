//! Host textures for the textures the title places, cut from heaps that
//! stay.
//!
//! A committed texture is an allocation of the graphics kernel's on
//! Microsoft's runtime, and the title places textures by the thousand a
//! second while it streams: a capture of a drive had 171,774 of them in
//! 150 s at 0.31 ms each on the title's render thread, 72% of the time of
//! its long frames. A texture placed in a heap that
//! is there already asks the kernel for nothing.
//!
//! The heaps and their pieces are D3D12 Memory Allocator's (`d3d12ma/`,
//! built by `build.rs`), behind the functions here: heaps of [`BLOCK`]
//! bytes in two pools of the layer's, by what they may hold
//! (`d3d12ma/shim.cpp` has why the pools are the layer's and their heaps of
//! one size), and a piece taken back when the host destroys the texture
//! placed in it (the piece is the texture's private data).
//!
//! Whether a heap may be made for a texture is the budget's word
//! (`crate::cardmem::may_grow`): while the card's use with one more heap is
//! at or under the target, it may; from there a texture takes free space of
//! the heaps there are, which `crate::mips` holds free by dropping kept
//! textures. A texture that finds no room there has a heap made all the
//! same, counted: it is one the title shows. A texture larger than a heap
//! has a heap of its own, counted.
//!
//! A texture that takes 128 KiB or less at the default 64 KiB is placed
//! on 4 KiB instead where the host allows it and it then takes less
//! (`d3d12ma/shim.cpp` `on_4k`): the title streams tens of thousands of
//! textures smaller than 64 KiB, and at the default each takes that. They
//! have heaps of their own, so that their coming and going leaves the
//! larger textures' heaps whole spaces.
//! Counted with the budget's line (`crate::cardmem`).
//!
//! The layer lets a texture go only once the submissions that name
//! it have finished, so a piece is not taken again while the card may use
//! it. A piece holds what the texture before it held: the levels a
//! placement shows are uploaded before they are read
//! (`crate::texevents`).

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_DESC, D3D12_RESOURCE_STATES, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4};
use windows::core::{HRESULT, Interface};

unsafe extern "C" {
    fn darner_d3d12ma_create(
        device: *mut c_void,
        adapter: *mut c_void,
        block: u64,
        ram_blocks: u32,
        ram_way: *mut u32,
        heaps: *mut *mut c_void,
    ) -> HRESULT;
    fn darner_d3d12ma_texture(
        heaps: *mut c_void,
        device: *mut c_void,
        desc: *const D3D12_RESOURCE_DESC,
        state: i32,
        grow: i32,
        texture: *mut *mut c_void,
        bytes: *mut u64,
        how: *mut u32,
        saved: *mut u64,
    ) -> HRESULT;
    fn darner_d3d12ma_bytes(heaps: *mut c_void, all: *mut u64, taken: *mut u64);
    fn darner_d3d12ma_blocks(heaps: *mut c_void, count: *mut u64, bytes: *mut u64);
    fn darner_d3d12ma_ram(heaps: *mut c_void, count: *mut u64, bytes: *mut u64, taken: *mut u64);
    fn darner_d3d12ma_heap_of(texture: *mut c_void) -> u64;
    fn darner_d3d12ma_sparse(heaps: *mut c_void, most: u64, sparse: *mut u64, cap: u64, count: *mut u64, free: *mut u64);
    fn darner_d3d12ma_relocate(
        heaps: *mut c_void,
        device: *mut c_void,
        old: *mut c_void,
        state: i32,
        texture: *mut *mut c_void,
        bytes: *mut u64,
    ) -> HRESULT;
}

/// RRB (`DARNER_RRB=1`, off by default): the most of the PC's memory, MB, that textures may be
/// placed in (`DARNER_RRB_MB`, 8192 by default, 64 to 16384); 0: off. Module comment of
/// `d3d12ma/shim.cpp`: every texture that is no target goes there first while it has room.
fn rrb_mb() -> u64 {
    static MB: OnceLock<u64> = OnceLock::new();
    *MB.get_or_init(|| {
        if !crate::rrb::on() {
            return 0;
        }
        std::env::var("DARNER_RRB_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(8192).clamp(64, 16384)
    })
}

/// Textures RRB placed in the PC's memory, for its lines.
static RRB_PLACED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The size of a heap of the pools': textures of up to this are cut from
/// such heaps (the allocator's own default size for its heaps).
pub(crate) const BLOCK: u64 = 64 << 20;

/// The allocator and its pools (the shim's `Heaps`), kept for the run.
struct Allocator(*mut c_void);
// SAFETY: D3D12 Memory Allocator's allocator is made for use from any
// thread (its own locks).
unsafe impl Send for Allocator {}
// SAFETY: as above.
unsafe impl Sync for Allocator {}

static ALLOCATOR: OnceLock<Option<Allocator>> = OnceLock::new();

fn allocator(host: &crate::host::Host) -> Option<&'static Allocator> {
    ALLOCATOR
        .get_or_init(|| {
            // SAFETY: plain queries and object creation; the allocator
            // holds the device and the adapter it is given.
            let made = unsafe {
                (|| -> windows::core::Result<Allocator> {
                    let adapter: IDXGIAdapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))?
                        .EnumAdapterByLuid(host.device.GetAdapterLuid())?;
                    let mut allocator = std::ptr::null_mut();
                    let ram_blocks = u32::try_from(rrb_mb().div_ceil(BLOCK >> 20)).unwrap_or(u32::MAX);
                    let mut way = 0u32;
                    darner_d3d12ma_create(host.device.as_raw(), adapter.as_raw(), BLOCK, ram_blocks, &mut way, &mut allocator)
                        .ok()?;
                    if ram_blocks > 0 {
                        match way {
                            0 => tracing::warn!("Reverse ReBAR: the device takes no texture heap in the PC's memory: it is off"),
                            w => tracing::info!(
                                rrb = "on",
                                most_mb = u64::from(ram_blocks) * (BLOCK >> 20),
                                way = if w == 1 { "no CPU access" } else { "write-combined" },
                                "Reverse ReBAR: streamed textures past its line go to the PC's memory, up to this much \
                                 (DARNER_RRB, DARNER_RRB_MB)"
                            ),
                        }
                    }
                    Ok(Allocator(allocator))
                })()
            };
            match made {
                Ok(allocator) => {
                    tracing::info!(
                        "placed textures: host textures cut from D3D12 Memory Allocator's heaps of {} MB in the \
                         layer's pools, a heap made while the card's budget allows",
                        BLOCK >> 20
                    );
                    Some(allocator)
                }
                Err(e) => {
                    tracing::error!(error = %e, "placed textures: no allocator for their host textures: none is made");
                    None
                }
            }
        })
        .as_ref()
}

/// A host texture of `desc` (the host's layout) in `state`, placed in a
/// piece of a heap of the allocator's (module comment: whether one may be
/// made for it). `None`, said once, if the allocator or the host refuses
/// it.
#[track_caller]
pub(crate) fn texture(
    host: &crate::host::Host,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let allocator = allocator(host)?;
    let mut texture = std::ptr::null_mut();
    let (mut bytes, mut how, mut saved) = (0u64, 0u32, 0u64);
    // Reverse ReBAR (`crate::rrb`): no new card heap past its line; the texture goes to the PC's memory.
    let grow = crate::cardmem::may_grow(BLOCK) && (!crate::rrb::on() || crate::cardmem::rrb_room(BLOCK, false));
    // SAFETY: the allocator and the device are live; `desc` is a whole
    // description the caller holds; the out pointers are ours.
    let made = unsafe {
        darner_d3d12ma_texture(
            allocator.0,
            host.device.as_raw(),
            desc,
            state.0,
            grow.into(),
            &mut texture,
            &mut bytes,
            &mut how,
            &mut saved,
        )
    };
    if made.is_err() || texture.is_null() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::error!(
                error = %windows::core::Error::from(made),
                bytes,
                "placed textures: a host texture could not be placed in a heap: none is made (said once)"
            );
        });
        return None;
    }
    if how & 8 != 0 {
        let n = RRB_PLACED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if n == 1 || n.is_power_of_two() {
            let [heaps, mb, taken] = rrb().unwrap_or_default();
            tracing::info!(textures = n, heaps, heaps_mb = mb >> 20, in_use_mb = taken >> 20, "Reverse ReBAR: a texture placed in the PC's memory");
        }
    }
    match how & 3 {
        1 => crate::cardmem::add(crate::cardmem::PAST_TARGET, 1),
        2 => crate::cardmem::add(crate::cardmem::OWN_HEAP, 1),
        _ => {}
    }
    crate::cardmem::add(crate::cardmem::PLACED, 1);
    if how & 4 != 0 {
        crate::cardmem::add(crate::cardmem::PLACED_SMALL, 1);
        crate::cardmem::add(crate::cardmem::PLACED_SMALL_SAVED, saved);
    }
    crate::made::at("texture placed in a heap", bytes);
    // SAFETY: a reference the call gave us.
    Some(unsafe { ID3D12Resource::from_raw(texture) })
}

/// The heap a texture made by [`texture`] lies in, as a number, where its
/// textures may move ([`relocate`]); 0 otherwise.
pub(crate) fn heap_of(texture: &ID3D12Resource) -> u64 {
    // SAFETY: a live texture; its private data is read, no more.
    unsafe { darner_d3d12ma_heap_of(texture.as_raw()) }
}

/// The heaps that hold at most `most_milli` thousandths of their size,
/// least first (at most `cap`), and the free bytes of the others.
pub(crate) fn sparse(most_milli: u64, cap: usize) -> Option<(Vec<u64>, u64)> {
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let mut heaps = vec![0u64; cap];
    let (mut count, mut free) = (0u64, 0u64);
    // SAFETY: the allocator is live for the run; `heaps` has room for `cap`.
    unsafe { darner_d3d12ma_sparse(allocator.0, most_milli, heaps.as_mut_ptr(), cap as u64, &mut count, &mut free) };
    heaps.truncate(count as usize);
    Some((heaps, free))
}

/// A texture like `old`, in the copy-destination state, in the free space of
/// a heap that holds more than `old`'s, and its bytes: no heap is made for
/// it. `None`: no such room. `old` is left as it is: the caller copies it
/// and lets it go, and its heap goes with its last texture.
pub(crate) fn relocate(host: &crate::host::Host, old: &ID3D12Resource) -> Option<(ID3D12Resource, u64)> {
    use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_STATE_COPY_DEST;
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let (mut texture, mut bytes) = (std::ptr::null_mut(), 0u64);
    // SAFETY: the allocator, the device and `old` are live; the out pointers
    // are ours.
    let made = unsafe {
        darner_d3d12ma_relocate(
            allocator.0,
            host.device.as_raw(),
            old.as_raw(),
            D3D12_RESOURCE_STATE_COPY_DEST.0,
            &mut texture,
            &mut bytes,
        )
    };
    if made.is_err() || texture.is_null() {
        return None;
    }
    // SAFETY: a reference the call gave us.
    Some((unsafe { ID3D12Resource::from_raw(texture) }, bytes))
}

/// The bytes of the heaps on the card and, of them, those in pieces taken
/// (the allocator's own counts); `None` before the first texture. A piece
/// given back is free space of its heap, for the next texture: the heap
/// itself goes back to the system only when it is empty, so letting
/// textures go lowers the second figure and, as a rule, not the card's
/// memory in use.
pub(crate) fn bytes() -> Option<[u64; 2]> {
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let (mut heaps, mut taken) = (0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe { darner_d3d12ma_bytes(allocator.0, &mut heaps, &mut taken) };
    Some([heaps, taken])
}

/// The pools' heaps, their count and bytes, and the bytes of all the
/// allocator's heaps (the rest are heaps of one texture); `None` before
/// the first texture. A pass over the heaps: for a line, not a frame.
pub(crate) fn blocks() -> Option<[u64; 3]> {
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let (mut count, mut pooled, mut all, mut taken) = (0u64, 0u64, 0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe {
        darner_d3d12ma_blocks(allocator.0, &mut count, &mut pooled);
        darner_d3d12ma_bytes(allocator.0, &mut all, &mut taken);
    }
    Some([count, pooled, all])
}

/// RRB's heaps in the PC's memory: their count, bytes and bytes in pieces taken; `None` before the
/// first texture (all zero with RRB off).
pub(crate) fn rrb() -> Option<[u64; 3]> {
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let (mut count, mut bytes, mut taken) = (0u64, 0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe { darner_d3d12ma_ram(allocator.0, &mut count, &mut bytes, &mut taken) };
    Some([count, bytes, taken])
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::CreateDXGIFactory1;

    /// On the software device: textures of 4 MB fill one heap and a quarter of a second one; once
    /// the first has room, the second is the sparse one and its textures move into the first.
    #[test]
    fn a_nearly_empty_heaps_textures_move_to_the_fuller_one() {
        // SAFETY: plain DXGI and device calls.
        let warp: IDXGIAdapter =
            unsafe { CreateDXGIFactory1::<IDXGIFactory4>().expect("factory").EnumWarpAdapter() }.expect("WARP");
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: as above.
        unsafe { D3D12CreateDevice(&warp, D3D_FEATURE_LEVEL_11_0, &mut device) }.expect("device");
        let device = device.expect("device");
        let (mut heaps, mut way) = (std::ptr::null_mut(), 0);
        // SAFETY: live objects and out pointers of ours, here and below. The allocator is left for
        // the process, as in the program.
        unsafe { darner_d3d12ma_create(device.as_raw(), warp.as_raw(), BLOCK, 0, &mut way, &mut heaps) }.ok().expect("heaps");
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 1024,
            Height: 1024,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let state = D3D12_RESOURCE_STATE_COPY_DEST.0;
        let place = || {
            let (mut t, mut bytes, mut how, mut saved) = (std::ptr::null_mut(), 0, 0, 0);
            // SAFETY: as above.
            unsafe {
                darner_d3d12ma_texture(heaps, device.as_raw(), &desc, state, 1, &mut t, &mut bytes, &mut how, &mut saved)
                    .ok()
                    .expect("placed");
                (ID3D12Resource::from_raw(t), bytes)
            }
        };
        let relocate = |old: &ID3D12Resource| {
            let (mut t, mut bytes) = (std::ptr::null_mut(), 0);
            // SAFETY: as above.
            unsafe {
                let made = darner_d3d12ma_relocate(heaps, device.as_raw(), old.as_raw(), state, &mut t, &mut bytes);
                made.is_ok().then(|| (ID3D12Resource::from_raw(t), bytes))
            }
        };
        let sparse = || {
            let (mut found, mut count, mut free) = ([0u64; 4], 0, 0);
            // SAFETY: as above; `found` has room for four.
            unsafe { darner_d3d12ma_sparse(heaps, 300, found.as_mut_ptr(), 4, &mut count, &mut free) };
            (found[..count as usize].to_vec(), free)
        };
        let (first, each) = place();
        let fits = (BLOCK / each) as usize;
        let mut full = vec![first];
        full.extend((1..fits).map(|_| place().0));
        let few: Vec<ID3D12Resource> = (0..fits / 4).map(|_| place().0).collect();
        let (dense, thin) = (heap_of(&full[0]), heap_of(&few[0]));
        assert!(dense != 0 && thin != 0 && dense != thin);
        // The full heap has no room: nothing is offered, and nothing moves.
        assert_eq!(sparse(), (vec![], 0));
        assert!(relocate(&few[0]).is_none());
        full.truncate(fits - few.len());
        assert_eq!(sparse(), (vec![thin], each * few.len() as u64));
        let moved: Vec<_> = few.iter().map(|t| relocate(t).expect("room")).collect();
        assert!(moved.iter().all(|(t, bytes)| heap_of(t) == dense && *bytes == each));
        // Not out of the fuller heap.
        assert!(relocate(&full[0]).is_none());
        drop(few);
        assert_eq!(sparse(), (vec![], 0));
    }
}
