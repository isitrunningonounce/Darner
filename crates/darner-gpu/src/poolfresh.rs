//! Textures in shared memory whose writer is left out.
//!
//! Where the host copies of the title's alias pool share memory
//! (`crate::poolheap`), a texture the title takes into use holds what the
//! last user of its memory left there, until a pass writes it. A pass the
//! layer leaves out or drops writes nothing, and what reads its output then
//! shows another texture's bytes: blocks of colour, a black screen of the
//! phone. With memory of its own the texture holds its own last picture or
//! zeros, and nothing is done.
//!
//! **What is cleared, and where.** The clear is not recorded where the pass
//! was left out: another texture may own the memory at that place of the
//! list, and other passes may have written parts of the output before it. The
//! place is the title's own barrier that takes the texture into use, from
//! UNDEFINED with the discard flag: from there to the barrier that gives it
//! up the memory is this texture's by the title's word, and nothing in it is
//! kept by D3D12's. So:
//! - a pass left out notes the textures it would have written
//!   ([`left_unwritten`]), if their memory is shared;
//! - for some frames after the last note, each such barrier of the texture is
//!   followed by a clear to zero ([`due`], [`clear`]): [`KEPT`] for a pass that
//!   never runs, which renews the note whenever the title asks it;
//!   [`KEPT_DROPPED`] for one dropped (its pipeline still being made, a view
//!   missing), whose note ends with it.
//!
//! While many pipelines are being made, many draws are dropped, most into
//! targets other draws fill: calls that clear for those alone are bounded to
//! [`MOST`] a frame. The passes that never run are few, and not bounded.
//!
//! The first frame of a pass left out is thus not covered. Nor is a texture
//! taken into use without the discard flag (the title clears it itself, or
//! goes on reading it: counted), nor one taken mip by mip (counted), nor one taken for a use that is neither
//! unordered access nor a target, nor a buffer: the title's buffer barriers
//! do not say where one's life begins.
//!
//! **The clear** is in the layout the title's barrier leaves the texture in,
//! between two barriers that keep the layout and order everything (the
//! title's own barrier names the stages of its pass, a clear is none of
//! them). An unordered access clear needs a format the host clears
//! ([`clear_format`]) and a heap of ours on the list: the caller has the next
//! dispatch or draw set the title's again. It costs a fill of the texture a
//! frame, and a wait for the work before it.
//!
//! Diagnostics builds also count, in shared memory only, textures read
//! before anything wrote them since they were taken into use, and textures the
//! layer copies at a submission after the title gave them up ([`report`]).

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use crate::barriers::{LAYOUT_DIRECT_UNORDERED_ACCESS, LAYOUT_RENDER_TARGET, LAYOUT_UNORDERED_ACCESS};
use crate::host::HostList;
use crate::object::This;
use crate::resource::HostTexture;

/// Frames a texture is cleared for after a pass that writes it and never runs
/// was last asked.
const KEPT: u64 = 8;
/// As [`KEPT`], after a pass was dropped: the frame after it, and one more for
/// a list recorded ahead.
const KEPT_DROPPED: u64 = 2;
/// Title barrier calls a frame with clears for dropped passes alone: each is
/// two waits for all work before it.
const MOST: u64 = 16;

/// Whether a texture that shares memory was made: the way out for every other
/// run.
static ANY: AtomicBool = AtomicBool::new(false);

/// A texture that shares memory was made.
pub(crate) fn made() {
    ANY.store(true, Relaxed);
}

/// Whether any texture shares memory.
#[inline(always)]
pub(crate) fn any() -> bool {
    ANY.load(Relaxed)
}

/// A pass that writes title texture `resource` was left out: one that `never`
/// runs, or one dropped. (A texture with no host copy yet has nothing to
/// clear.)
pub(crate) fn left_unwritten(resource: usize, never: bool) {
    if let Some(copy) = crate::resource::host_copy_made(resource as This)
        && copy.shared()
    {
        copy.left_unwritten(never, until(crate::frame::current(), never));
    }
}

/// The last frame a texture is cleared in for a pass left out at `now`: never
/// 0, which is no note.
fn until(now: u64, never: bool) -> u64 {
    now + if never { KEPT } else { KEPT_DROPPED }
}

/// Whether `copy`, just taken into use from UNDEFINED with the discard flag
/// to host layout `layout`, is to be cleared, and if so whether for a pass
/// that never runs.
pub(crate) fn due(copy: &HostTexture, layout: u32) -> Option<bool> {
    const DEPTH: u32 = 0x2;
    let taken = copy.shared()
        && copy.flags() & DEPTH == 0
        && matches!(layout, LAYOUT_UNORDERED_ACCESS | LAYOUT_DIRECT_UNORDERED_ACCESS | LAYOUT_RENDER_TARGET);
    if taken { still(copy.unwritten(), crate::frame::current()) } else { None }
}

/// Whether one of a texture's notes counts at frame `now`, and if so whether
/// the one for a pass that never runs does.
fn still([dropped, never]: [u64; 2], now: u64) -> Option<bool> {
    let counts = |until: u64| until != 0 && now <= until;
    if counts(never) { Some(true) } else { counts(dropped).then_some(false) }
}

/// The calls of the frame that clear for dropped passes alone.
struct Calls {
    frame: AtomicU64,
    made: AtomicU64,
}

impl Calls {
    /// Whether one more may be made in frame `now`. (Two threads that begin a
    /// frame together may lose a count: a call more.)
    fn take(&self, now: u64) -> bool {
        if self.frame.swap(now, Relaxed) != now {
            self.made.store(0, Relaxed);
        }
        self.made.fetch_add(1, Relaxed) < MOST
    }
}

static CALLS: Calls = Calls { frame: AtomicU64::new(0), made: AtomicU64::new(0) };

/// The format an unordered access view of a texture of `format` clears it to
/// zero in, and whether as integers; `None` if there is none. `casts`: the
/// formats the texture was made castable to.
fn clear_format(format: u32, casts: &[u32]) -> Option<(u32, bool)> {
    Some(match format {
        // FLOAT, UNORM and SNORM: 32 and 16 bits by four, 32 by two,
        // R10G10B10A2, R11G11B10, R8G8B8A8, 16 by two, R32, 8 by two, R16, R8.
        2 | 10 | 11 | 13 | 16 | 24 | 26 | 28 | 31 | 34 | 35 | 37 | 41 | 49 | 51 | 54 | 56 | 58 | 61 | 63 => (format, false),
        // UINT and SINT of the same.
        3 | 4 | 12 | 14 | 17 | 18 | 25 | 30 | 32 | 36 | 38 | 42 | 43 | 50 | 52 | 57 | 59 | 62 | 64 => (format, true),
        // TYPELESS: its UINT.
        1 => (3, true),
        9 => (12, true),
        15 => (17, true),
        23 => (25, true),
        27 => (30, true),
        33 => (36, true),
        39 => (42, true),
        48 => (50, true),
        53 => (57, true),
        60 => (62, true),
        // R9G9B9E5, which has no such view of its own: as R32_UINT.
        67 if casts.contains(&42) => (42, true),
        _ => return None,
    })
}

/// The view of mip `mip` of a texture of `desc`, all its slices, in `format`.
/// `None` for a shape not cleared here.
fn whole_mip(desc: &D3D12_RESOURCE_DESC, mip: u32, format: u32) -> Option<D3D12_UNORDERED_ACCESS_VIEW_DESC> {
    let (dimension, anonymous) = match desc.Dimension {
        D3D12_RESOURCE_DIMENSION_TEXTURE2D if desc.SampleDesc.Count > 1 => return None,
        D3D12_RESOURCE_DIMENSION_TEXTURE2D if desc.DepthOrArraySize > 1 => (
            D3D12_UAV_DIMENSION_TEXTURE2DARRAY,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2DArray: D3D12_TEX2D_ARRAY_UAV {
                    MipSlice: mip,
                    FirstArraySlice: 0,
                    ArraySize: u32::from(desc.DepthOrArraySize),
                    PlaneSlice: 0,
                },
            },
        ),
        D3D12_RESOURCE_DIMENSION_TEXTURE2D => (
            D3D12_UAV_DIMENSION_TEXTURE2D,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: mip, PlaneSlice: 0 } },
        ),
        D3D12_RESOURCE_DIMENSION_TEXTURE3D => (
            D3D12_UAV_DIMENSION_TEXTURE3D,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture3D: D3D12_TEX3D_UAV { MipSlice: mip, FirstWSlice: 0, WSize: u32::MAX },
            },
        ),
        _ => return None,
    };
    Some(D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: DXGI_FORMAT(format as i32), ViewDimension: dimension, Anonymous: anonymous })
}

/// Slots of the two heaps the clears' views are written into, used in turn:
/// more than the frames under way record.
const SLOTS: u32 = 4096;

/// The view of an unordered access clear in a heap shaders see (the GPU
/// handle) and in one they do not (the CPU handle).
struct Views {
    visible: ID3D12DescriptorHeap,
    hidden: ID3D12DescriptorHeap,
    step: usize,
    next: AtomicU64,
}

fn views() -> Option<&'static Views> {
    static VIEWS: OnceLock<Option<Views>> = OnceLock::new();
    VIEWS
        .get_or_init(|| {
            let host = crate::host::host()?;
            let make = |flags| {
                let desc = D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: SLOTS,
                    Flags: flags,
                    NodeMask: 0,
                };
                // SAFETY: a plain creation.
                unsafe { host.device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&desc) }
            };
            let made = || -> windows::core::Result<Views> {
                Ok(Views {
                    visible: make(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)?,
                    hidden: make(D3D12_DESCRIPTOR_HEAP_FLAG_NONE)?,
                    // SAFETY: a plain query.
                    step: unsafe { host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) } as usize,
                    next: AtomicU64::new(0),
                })
            };
            made().inspect_err(|error| tracing::warn!(%error, "alias pool: no clears for the outputs of passes left out")).ok()
        })
        .as_ref()
}

/// How a texture is cleared.
enum How {
    Target,
    /// Through views of this format, as integers or not.
    Unordered(&'static Views, u32, bool),
}

/// How `copy`, of `desc`, is cleared in `layout`; `None` if it cannot be.
fn how(copy: &HostTexture, desc: &D3D12_RESOURCE_DESC, layout: u32) -> Option<How> {
    if layout == LAYOUT_RENDER_TARGET {
        // Its first mip (a target of the pool has one). A view with no
        // description takes the texture's format: not a typeless one.
        let typeless = matches!(desc.Format.0, 1 | 9 | 15 | 23 | 27 | 33 | 39 | 48 | 53 | 60 | 90 | 92);
        let target = (desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET).0 != 0;
        return (target && !typeless && desc.MipLevels == 1).then_some(How::Target);
    }
    if (desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS).0 == 0 {
        return None;
    }
    let (format, integer) = clear_format(desc.Format.0 as u32, copy.casts())?;
    whole_mip(desc, 0, format)?;
    Some(How::Unordered(views()?, format, integer))
}

/// A texture to clear: the layout it is in, and whether for a pass that never
/// runs ([`due`]).
pub(crate) type Due = (Arc<HostTexture>, u32, bool);

/// Clears the textures of `due` in `list`, right behind the title's barrier
/// that took them into use (which the list holds them by). Nothing is
/// recorded for one that cannot be cleared. Whether the list's descriptor
/// heaps were replaced: the caller then sets the title's again
/// (`crate::draw::State::heaps_lost`).
pub(crate) fn clear(list: &HostList, due: &[Due]) -> bool {
    let Some(host) = crate::host::host() else { return false };
    let ones: Vec<(&Due, D3D12_RESOURCE_DESC, How)> = due
        .iter()
        .filter_map(|one| {
            // SAFETY: a plain query on a live resource.
            let desc = unsafe { one.0.texture.GetDesc() };
            let how = how(&one.0, &desc, one.1);
            #[cfg(feature = "diagnostics")]
            if how.is_none() {
                glass::saw(&one.0, glass::NO_CLEAR);
            }
            Some((one, desc, how?))
        })
        .collect();
    #[cfg(feature = "diagnostics")]
    count::add(count::NOT_CLEARED, (due.len() - ones.len()) as u64);
    if ones.is_empty() {
        return false;
    }
    if !ones.iter().any(|(one, ..)| one.2) && !CALLS.take(crate::frame::current()) {
        #[cfg(feature = "diagnostics")]
        {
            count::add(count::OVER, ones.len() as u64);
            ones.iter().for_each(|(one, ..)| glass::saw(&one.0, glass::OVER));
        }
        return false;
    }
    let order: Vec<crate::barriers::Texture> =
        ones.iter().map(|(one, ..)| crate::barriers::ordered(&one.0.texture, one.1)).collect();
    crate::barriers::record_known(&list.list7, &order);
    let mut replaced = false;
    for ((copy, ..), desc, how) in &ones {
        match *how {
            How::Target => {
                let view = host.rtv(0, Some(&copy.texture), None);
                // SAFETY: an open list, a target in the target layout, a view of it.
                unsafe { list.list.ClearRenderTargetView(view, &[0.0; 4], None) };
            }
            How::Unordered(views, format, integer) => {
                if !replaced {
                    // SAFETY: an open list; the heap lives for the process.
                    unsafe { list.list.SetDescriptorHeaps(&[Some(views.visible.clone())]) };
                    replaced = true;
                }
                unordered(host, list, &copy.texture, desc, views, (format, integer));
            }
        }
        #[cfg(feature = "diagnostics")]
        {
            count::add(count::CLEARED, 1);
            glass::saw(copy, glass::CLEARED);
            list.filled(copy);
        }
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::info!(
                width = desc.Width,
                height = desc.Height,
                format = desc.Format.0,
                "alias pool: the output of a pass left out is cleared where the title takes it into use (said once)"
            );
        });
    }
    crate::barriers::record_known(&list.list7, &order);
    replaced
}

/// Clears every mip of `texture`, of `desc`, through views of `format`, as
/// integers or not. The heap of `views` is set on the list.
fn unordered(
    host: &crate::host::Host,
    list: &HostList,
    texture: &ID3D12Resource,
    desc: &D3D12_RESOURCE_DESC,
    views: &Views,
    (format, integer): (u32, bool),
) {
    for mip in 0..u32::from(desc.MipLevels) {
        let Some(view) = whole_mip(desc, mip, format) else { return };
        let slot = (views.next.fetch_add(1, Relaxed) % u64::from(SLOTS)) as usize;
        // SAFETY: plain queries of live heaps.
        let (visible, hidden, gpu) = unsafe {
            (
                D3D12_CPU_DESCRIPTOR_HANDLE { ptr: views.visible.GetCPUDescriptorHandleForHeapStart().ptr + slot * views.step },
                D3D12_CPU_DESCRIPTOR_HANDLE { ptr: views.hidden.GetCPUDescriptorHandleForHeapStart().ptr + slot * views.step },
                D3D12_GPU_DESCRIPTOR_HANDLE {
                    ptr: views.visible.GetGPUDescriptorHandleForHeapStart().ptr + (slot * views.step) as u64,
                },
            )
        };
        // SAFETY: an open list with our heap set; a live texture in an
        // unordered access layout, which the list holds; a slot of each heap.
        unsafe {
            host.device.CreateUnorderedAccessView(texture, None::<&ID3D12Resource>, Some(&view), visible);
            host.device.CreateUnorderedAccessView(texture, None::<&ID3D12Resource>, Some(&view), hidden);
            if integer {
                list.list.ClearUnorderedAccessViewUint(gpu, hidden, texture, &[0; 4], &[]);
            } else {
                list.list.ClearUnorderedAccessViewFloat(gpu, hidden, texture, &[0.0; 4], &[]);
            }
        }
    }
}

/// Diagnostics: what is counted, since the start.
#[cfg(feature = "diagnostics")]
pub(crate) mod count {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    pub(crate) const CLEARED: usize = 0;
    pub(crate) const NOT_CLEARED: usize = 1;
    /// Taken into use from UNDEFINED without the discard flag.
    pub(crate) const KEEPS: usize = 2;
    pub(crate) const READ_FIRST: usize = 3;
    pub(crate) const GIVEN_UP: usize = 4;
    /// Due, but taken into use in part (mip by mip): not cleared.
    pub(crate) const IN_PARTS: usize = 5;
    /// Due for dropped passes alone, past the frame's bound: not cleared.
    pub(crate) const OVER: usize = 6;
    const COUNTS: usize = 7;
    static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

    pub(crate) fn add(c: usize, n: u64) -> u64 {
        COUNT[c].fetch_add(n, Relaxed)
    }

    pub(super) fn all() -> [u64; COUNTS] {
        std::array::from_fn(|i| COUNT[i].load(Relaxed))
    }
}

/// Diagnostics: what becomes of the glass resolve's two outputs
/// (`crate::lighting_passes::GLASS_RESOLVE`), whether the pass runs or not: whether
/// a clear reaches them where it does not.
#[cfg(feature = "diagnostics")]
pub(crate) mod glass {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use crate::object::This;
    use crate::resource::HostTexture;

    /// Named by a dispatch of the pass: with memory shared, and of its own.
    const SHARED: usize = 0;
    const OWN: usize = 1;
    /// Taken into use whole with the discard flag: where a clear goes.
    pub(crate) const WHOLE: usize = 2;
    pub(crate) const CLEARED: usize = 3;
    /// Taken into use without the discard flag, and with it in part.
    pub(crate) const KEEPS: usize = 4;
    pub(crate) const IN_PARTS: usize = 5;
    /// Due, but with no clear for it, or past the frame's bound.
    pub(crate) const NO_CLEAR: usize = 6;
    pub(crate) const OVER: usize = 7;
    const WHAT: [&str; 8] = [
        "written by a dispatch asked, in shared memory",
        "written by a dispatch asked, in memory of its own",
        "taken into use whole with the discard flag",
        "cleared",
        "taken into use without the discard flag",
        "taken into use in part",
        "due, no clear for its format or shape",
        "due, past the frame's bound",
    ];
    /// By their entry in the pass's table (in dwords).
    const OUTPUTS: [(u32, &str); 2] = [(136, "glass resolve output A (dword 136)"), (152, "glass resolve output B (dword 152)")];
    static SEEN: [[AtomicU64; 8]; 2] = [const { [const { AtomicU64::new(0) }; 8] }; 2];

    /// A dispatch of the pass is asked that writes title texture `resource`
    /// through the table's entry at `offset`.
    pub(crate) fn asked(resource: usize, offset: u32) {
        let Some(n) = OUTPUTS.iter().position(|o| o.0 == offset) else { return };
        let Some(copy) = crate::resource::host_copy_made(resource as This) else { return };
        copy.glass.store(n as u8 + 1, Relaxed);
        saw(&copy, if copy.shared() { SHARED } else { OWN });
    }

    /// `what` happened to `copy`: counted if it is an output, the first said.
    pub(crate) fn saw(copy: &HostTexture, what: usize) {
        let Some(n) = usize::from(copy.glass.load(Relaxed)).checked_sub(1) else { return };
        if SEEN[n][what].fetch_add(1, Relaxed) == 0 {
            // SAFETY: a plain query on a live resource.
            let d = unsafe { copy.texture.GetDesc() };
            tracing::info!(
                width = d.Width,
                height = d.Height,
                format = d.Format.0,
                "alias pool: {}: {} (the first time)",
                OUTPUTS[n].1,
                WHAT[what],
            );
        }
    }

    pub(super) fn report() {
        for (n, seen) in SEEN.iter().enumerate() {
            let all: Vec<String> = seen.iter().zip(WHAT).map(|(c, what)| format!("{what} {}", c.load(Relaxed))).collect();
            tracing::debug!("  {}, times: {}", OUTPUTS[n].1, all.join("; "));
        }
    }
}

/// How many of each count are named in the log.
#[cfg(feature = "diagnostics")]
const NAMED: u64 = 16;

/// Diagnostics: a command reads `copy`, which shares memory, and nothing
/// wrote it since the title took it into use: it reads what another texture
/// left. (`HostList::uses` inside a list, `HostList::layouts_submitted`
/// across lists.) A command that reads and writes it counts as a write.
#[cfg(feature = "diagnostics")]
pub(crate) fn read_first(copy: &HostTexture, across: bool) {
    if count::add(count::READ_FIRST, 1) < NAMED {
        // SAFETY: a plain query on a live resource.
        let d = unsafe { copy.texture.GetDesc() };
        tracing::warn!(
            texture = ?copy.texture,
            width = d.Width,
            height = d.Height,
            format = d.Format.0,
            flags = format_args!("{:#x}", d.Flags.0),
            across_lists = across,
            "alias pool: a texture in shared memory is read before anything wrote it (the first {NAMED} are said)"
        );
    }
}

/// Diagnostics: the layer takes `copy`, which shares memory, from UNDEFINED to
/// a layout of its own at a submission (`crate::barriers::bracket`): the title
/// gave it up, and another texture may own the memory.
#[cfg(feature = "diagnostics")]
pub(crate) fn given_up(copy: &HostTexture, at: &'static std::panic::Location<'static>) {
    if count::add(count::GIVEN_UP, 1) < NAMED {
        // SAFETY: a plain query on a live resource.
        let d = unsafe { copy.texture.GetDesc() };
        tracing::warn!(
            texture = ?copy.texture,
            width = d.Width,
            height = d.Height,
            format = d.Format.0,
            at = %at,
            "alias pool: the layer uses a texture in shared memory the title gave up (the first {NAMED} are said)"
        );
    }
}

/// The diagnostics report's line.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    if !any() {
        return;
    }
    let c = count::all();
    tracing::debug!(
        "  textures in shared memory since the start: {} cleared where a pass that writes them is left out; not cleared \
         though due: {} (a format or shape with no clear), {} parts (taken into use mip by mip), {} for dropped passes past \
         the frame's bound; {} times taken into use without the discard flag; {} read before anything \
         wrote them; {} used by the layer at a submission after the title gave them up (the last two expected 0)",
        c[count::CLEARED],
        c[count::NOT_CLEARED],
        c[count::IN_PARTS],
        c[count::OVER],
        c[count::KEEPS],
        c[count::READ_FIRST],
        c[count::GIVEN_UP],
    );
    glass::report();
}

#[cfg(test)]
mod tests {
    use super::{AtomicU64, Calls, KEPT, KEPT_DROPPED, MOST, clear_format, still, until, whole_mip};
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

    #[test]
    fn a_note_ends_some_frames_after_the_last_pass_left_out() {
        assert_eq!(still([0, 0], 0), None);
        assert_eq!(still([0, 0], 100), None);
        for (never, kept) in [(true, KEPT), (false, KEPT_DROPPED)] {
            let mut notes = [0; 2];
            notes[usize::from(never)] = until(100, never);
            assert_eq!(still(notes, 100), Some(never));
            assert_eq!(still(notes, 100 + kept), Some(never));
            assert_eq!(still(notes, 101 + kept), None);
        }
        // In the first frame too there is a note.
        assert_eq!(still([until(0, false), 0], 0), Some(false));
        // A pass dropped later takes nothing from the note of one that never runs, and lasts past it.
        let both = [until(100 + KEPT, false), until(100, true)];
        assert_eq!(still(both, 100 + KEPT), Some(true));
        assert_eq!(still(both, 101 + KEPT), Some(false));
    }

    #[test]
    fn dropped_passes_have_so_many_calls_a_frame() {
        let calls = Calls { frame: AtomicU64::new(0), made: AtomicU64::new(0) };
        for frame in [0, 7, 8] {
            assert!((0..MOST).all(|_| calls.take(frame)));
            assert!(!calls.take(frame));
        }
    }

    #[test]
    fn a_shared_exponent_texture_is_cleared_only_as_integers_it_casts_to() {
        assert_eq!(clear_format(67, &[42]), Some((42, true)));
        assert_eq!(clear_format(67, &[]), None);
        assert_eq!(clear_format(26, &[]), Some((26, false)));
        assert_eq!(clear_format(42, &[]), Some((42, true)));
        assert_eq!(clear_format(27, &[]), Some((30, true)));
        // sRGB, a depth format and a block format have no such view.
        for format in [29, 40, 71, 0] {
            assert_eq!(clear_format(format, &[42]), None);
        }
    }

    #[test]
    fn a_view_covers_every_slice_of_its_mip() {
        let desc = |dimension, depth: u16, samples| D3D12_RESOURCE_DESC {
            Dimension: dimension,
            Width: 64,
            Height: 64,
            DepthOrArraySize: depth,
            MipLevels: 2,
            SampleDesc: DXGI_SAMPLE_DESC { Count: samples, Quality: 0 },
            ..Default::default()
        };
        let plain = whole_mip(&desc(D3D12_RESOURCE_DIMENSION_TEXTURE2D, 1, 1), 1, 26).expect("a 2D texture");
        assert_eq!((plain.ViewDimension, plain.Format.0), (D3D12_UAV_DIMENSION_TEXTURE2D, 26));
        // SAFETY: the member the dimension names.
        assert_eq!(unsafe { plain.Anonymous.Texture2D.MipSlice }, 1);
        let array = whole_mip(&desc(D3D12_RESOURCE_DIMENSION_TEXTURE2D, 6, 1), 0, 26).expect("an array");
        assert_eq!(array.ViewDimension, D3D12_UAV_DIMENSION_TEXTURE2DARRAY);
        // SAFETY: as above.
        assert_eq!(unsafe { array.Anonymous.Texture2DArray.ArraySize }, 6);
        let volume = whole_mip(&desc(D3D12_RESOURCE_DIMENSION_TEXTURE3D, 32, 1), 0, 26).expect("a volume");
        assert_eq!(volume.ViewDimension, D3D12_UAV_DIMENSION_TEXTURE3D);
        assert!(whole_mip(&desc(D3D12_RESOURCE_DIMENSION_TEXTURE2D, 1, 4), 0, 26).is_none());
        assert!(whole_mip(&desc(D3D12_RESOURCE_DIMENSION_BUFFER, 1, 1), 0, 26).is_none());
    }
}
