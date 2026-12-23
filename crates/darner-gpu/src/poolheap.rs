//! The title's alias pool on the host: its resources' host copies share
//! memory where the title has them share physical pages.
//!
//! The title's render targets, the other textures its passes write and its
//! pass-lifetime buffers lie in one reservation, the alias pool, whose
//! address pages show few physical pages: resources whose passes do not
//! overlap are given the same pages.
//! A drive as a Series S had 1,739 MiB of addresses over 360 MiB of pages.
//! A host copy of memory of its own for each resource holds what the
//! addresses come to, not what the pages do: 1,072 MiB for the 530
//! resources used in one run, 1,645 for all 644.
//!
//! Here the pool's resources are placed in one heap, and two of them
//! overlap in it only if the title has them share a physical page. That
//! restriction is what makes the title's own records enough: the title
//! takes a resource into use by a barrier from the undefined layout, with
//! the discard flag or a clear behind it for a texture, and at that barrier
//! puts every resource that shares a page with it back to undefined
//! (`crate::barriers` passes them unchanged), which is what D3D12 asks of
//! resources that share memory. Two resources the title does not have
//! share get no such barriers between them, however far apart their passes
//! are, so they never overlap here. The title's pages cannot be followed
//! page by page: it gives a resource pages that are not next to each
//! other, and a placed resource is one range of its heap. So the layer
//! packs them itself under the restriction, which came to 387 MiB for
//! those 530 resources and 476 for the 644.
//!
//! **The members** are the title's objects at addresses in the pool
//! ([`member`], at `crate::resource` `create_at_address`; [`gone`] at their
//! end). The title places the pool and creates every object of it before
//! any is used, at start-up and again at a frame reset, where it frees the
//! reservation and takes a new one.
//!
//! **The layout** of a reservation is made at the first host copy asked
//! for in it ([`texture`], [`buffer`]): each member's size and alignment
//! from the device, the physical pages under it from `darner_hle`
//! (`crate::regions::pool_pages`), the members packed largest first at the
//! lowest offset where everything they would overlap shares a page with
//! them, and a heap of what that comes to. A host whose heaps hold one kind
//! of resource gets a heap for targets, one for other textures and one for
//! buffers. A member made after the layout, or whose description is not
//! the one laid out, gets memory of its own as before (counted).
//!
//! A placed resource holds its heap (private data), so a layout whose
//! reservation the title freed is dropped here and its heap goes with the
//! last resource in it.
//!
//! **How much two may overlap** (`DARNER_ALIAS_LIMITS`, on unless `0`): two
//! members that share a page mostly share a part of their bytes, and the title
//! goes on reading what lies in the rest. So they overlap by no more than the
//! bytes they share on the console, scaled to their host sizes
//! ([`allowed_overlap`]), and a pair of float formats of the shoreline's that
//! shares a part not at all ([`incompatible_float_alias`]). Where that takes
//! more than the card has for it ([`room_limits`]), only the pair is kept
//! apart, and where that does too, nothing ([`choose`]); where the host refuses
//! the heap, the layout is made without limits.
//!
//! The R11G11B10 textures (the scene's light, of this frame and the last)
//! overlap nothing where the card has room for that ([`room_apart`]): a later
//! pass that takes the same pages leaves nothing of a picture the title still
//! reads. Without room they share as the others do. On a budget between the
//! two under which the pool shares, both rooms are smaller ([`room_most`]).
//!
//! Sharing is for a card that has no room for a host copy each
//! (`crate::cardmem::share_pool`); with room, nothing here is used.
//!
//! Lock order: [`STATE`] is taken under a texture's own lock
//! (`crate::resource` `hosted`); a buffer's copy asks for its place with no
//! lock of `crate::shadow`'s held. Under it only the reservations' lock
//! (`crate::regions`) is taken, and `darner_hle`'s table of pages is
//! asked without waiting for it. A place is fixed per member and nothing
//! is reserved by asking: a copy made and let go unused (another thread's
//! was stored first) leaves nothing behind.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_D3D12_OPTIONS, D3D12_FEATURE_DATA_D3D12_OPTIONS, D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_FLAGS, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_HEAP_TIER_2, ID3D12Heap,
    ID3D12Resource,
};

const PAGE: usize = 64 << 10;

/// A title object at an address of the pool.
struct Member {
    /// The object (several may be made at one address; the last is the
    /// member).
    object: usize,
    /// The end of its title memory.
    end: usize,
    /// Its host copy's description (a buffer's: its bytes on 64 KiB), and
    /// the formats a texture's host copy is made castable to
    /// (`crate::formatviews::casts_for`).
    desc: D3D12_RESOURCE_DESC,
    casts: Box<[u32]>,
}

/// Where a member's host copy lies.
struct Place {
    heap: usize,
    offset: u64,
    desc: D3D12_RESOURCE_DESC,
    /// Whether another member's place overlaps it.
    shared: bool,
}

/// A reservation's layout.
struct Layout {
    range: (usize, usize),
    /// Which placement of the pool it is of
    /// (`crate::regions::pool_placements`).
    placement: u64,
    heaps: Vec<ID3D12Heap>,
    places: HashMap<usize, Place>,
}

#[derive(Default)]
struct State {
    /// By address.
    members: BTreeMap<usize, Member>,
    layouts: Vec<Layout>,
    /// Reservations (with their placement) no heap could be made for: not
    /// tried again.
    refused: Vec<(usize, usize, u64)>,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

// Since the start.
const LAID_OUT: usize = 0;
const PLACED_TEXTURES: usize = 1;
const PLACED_BUFFERS: usize = 2;
/// A host copy asked for at a pool address that the layout does not have
/// (made after it), and one whose description is not the one laid out.
const LATE: usize = 3;
const UNLIKE: usize = 4;
/// The pages could not be asked without waiting; a heap was refused; a
/// placement was refused (the caller then makes the copy on its own).
const BUSY: usize = 5;
const NO_HEAP: usize = 6;
const REFUSED: usize = 7;
const COUNTS: usize = 8;
static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// Of the layout made last: members, the bytes of a host copy each, the
/// heaps' bytes.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The title made `object`, of host description `desc`, at `[address,
/// end)` (a buffer's: its bytes on 64 KiB): a member, if the address is in
/// the pool.
/// `casts`: the formats a texture's host copy is made castable to.
pub(crate) fn member(object: usize, address: usize, end: usize, desc: D3D12_RESOURCE_DESC, casts: Box<[u32]>) {
    if crate::regions::pool_range_of(address).is_none() {
        return;
    }
    state().get_or_insert_with(State::default).members.insert(address, Member { object, end, desc, casts });
}

/// `object` at `address` ended.
pub(crate) fn gone(object: usize, address: usize) {
    let mut g = state();
    let Some(s) = g.as_mut() else { return };
    if s.members.get(&address).is_some_and(|m| m.object == object) {
        s.members.remove(&address);
    }
}

/// Where the host copy of the texture at `address`, of host description
/// `desc`, is placed: the heap and the offset. `None`: it is made with
/// memory of its own.
pub(crate) fn texture(address: usize, desc: &D3D12_RESOURCE_DESC) -> Option<(ID3D12Heap, u64)> {
    let found = place(address, desc);
    if found.is_some() {
        COUNT[PLACED_TEXTURES].fetch_add(1, Relaxed);
    }
    found
}

/// As [`texture`], for the host copy of the buffer at `address` of `size`
/// bytes (on 64 KiB).
pub(crate) fn buffer(address: usize, size: u64) -> Option<(ID3D12Heap, u64)> {
    let found = place(address, &buffer_desc(size));
    if found.is_some() {
        COUNT[PLACED_BUFFERS].fetch_add(1, Relaxed);
    }
    found
}

/// Whether the place of the member at `address`, in the layout there is now,
/// overlaps another's: for a host copy just placed there. One that overlaps
/// nothing has memory of its own although it lies in the pool's heap.
pub(crate) fn overlaps(address: usize) -> bool {
    let Some(range) = crate::regions::pool_range_of(address) else { return false };
    let placement = crate::regions::pool_placements();
    state().as_ref().is_some_and(|s| {
        s.layouts
            .iter()
            .find(|l| l.range == range && l.placement == placement)
            .and_then(|l| l.places.get(&address))
            .is_some_and(|p| p.shared)
    })
}

/// A placement the host refused: the caller made the copy on its own.
pub(crate) fn refused() {
    COUNT[REFUSED].fetch_add(1, Relaxed);
}

/// `resource`, placed in `heap`, holds it until the host destroys it.
/// `false` where it cannot be made to (said once): the caller lets the
/// resource go and makes the copy on its own.
pub(crate) fn hold(resource: &ID3D12Resource, heap: &ID3D12Heap) -> bool {
    // {8E0B2F64-6C1D-4E57-9A33-51D0C7A4E2B9}
    const KEY: windows::core::GUID = windows::core::GUID::from_u128(0x8e0b2f64_6c1d_4e57_9a33_51d0c7a4e2b9);
    // SAFETY: a plain call on a live object; the host takes a reference of
    // its own to the heap and releases it when it destroys the resource.
    match unsafe { resource.SetPrivateDataInterface(&KEY, heap) } {
        Ok(()) => true,
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!(error = %e, "alias pool: a resource placed in its heap could not be made to hold the heap: made on its own (said once)"));
            false
        }
    }
}

/// The description of a host buffer of `size` bytes, as
/// `Host::uav_buffer_from` makes it.
pub(crate) fn buffer_desc(size: u64) -> D3D12_RESOURCE_DESC {
    use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    }
}

fn same(a: &D3D12_RESOURCE_DESC, b: &D3D12_RESOURCE_DESC) -> bool {
    (a.Dimension, a.Width, a.Height, a.DepthOrArraySize, a.MipLevels, a.Format, a.SampleDesc.Count, a.SampleDesc.Quality, a.Flags)
        == (b.Dimension, b.Width, b.Height, b.DepthOrArraySize, b.MipLevels, b.Format, b.SampleDesc.Count, b.SampleDesc.Quality, b.Flags)
}

fn place(address: usize, desc: &D3D12_RESOURCE_DESC) -> Option<(ID3D12Heap, u64)> {
    let range = crate::regions::pool_range_of(address)?;
    if !crate::cardmem::share_pool() {
        return None;
    }
    let placement = crate::regions::pool_placements();
    // (Asked with no lock of this module's held.)
    let room = limits().then(|| Room::of(crate::cardmem::figures()));
    let mut g = state();
    let s = g.as_mut()?;
    if !s.layouts.iter().any(|l| l.range == range && l.placement == placement) {
        // The layouts of placements before this one go, and of reservations
        // the title freed: their heaps stay with what is still placed in
        // them.
        let live = crate::regions::pool_ranges();
        s.layouts.retain(|l| l.placement == placement && live.contains(&l.range));
        s.refused.retain(|r| r.2 == placement && live.contains(&(r.0, r.1)));
        if s.refused.contains(&(range.0, range.1, placement)) {
            return None;
        }
        let mut made = lay_out(&s.members, range, placement, room);
        if room.is_some() && matches!(made, Err(Why::NoHeap)) {
            // Once more with the smallest layout, before every member gets
            // memory of its own on a card that has none to spare.
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::info!("alias pool: no heap with the overlap limits: tried without them (said once)"));
            made = lay_out(&s.members, range, placement, None);
        }
        match made {
            Ok(layout) => s.layouts.push(layout),
            Err(Why::Busy) => {
                COUNT[BUSY].fetch_add(1, Relaxed);
                return None;
            }
            Err(Why::NoHeap) => {
                COUNT[NO_HEAP].fetch_add(1, Relaxed);
                tracing::warn!("alias pool: each host copy gets memory of its own");
                s.refused.push((range.0, range.1, placement));
                return None;
            }
        }
    }
    let layout = s.layouts.iter().find(|l| l.range == range && l.placement == placement)?;
    let Some(place) = layout.places.get(&address) else {
        COUNT[LATE].fetch_add(1, Relaxed);
        return None;
    };
    if !same(&place.desc, desc) {
        COUNT[UNLIKE].fetch_add(1, Relaxed);
        return None;
    }
    Some((layout.heaps[place.heap].clone(), place.offset))
}

enum Why {
    Busy,
    NoHeap,
}

/// Which heap a resource of `desc` goes in on a host whose heaps hold one
/// kind: targets, other textures, buffers.
fn kind(desc: &D3D12_RESOURCE_DESC) -> usize {
    if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
        2
    } else if (desc.Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)).0 != 0 {
        0
    } else {
        1
    }
}

/// Whether an overlap is bounded by what the pair shares on the console
/// (module comment). `DARNER_ALIAS_LIMITS=0` gives the layout without the
/// bounds, to compare; the switch goes once measured.
fn limits() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("DARNER_ALIAS_LIMITS").as_deref().map(str::trim) != Ok("0"));
    *ON
}

/// The most host bytes two members may overlap by that share `common` bytes
/// on the console, of `bytes_a` and `bytes_b` there and of `size_a` and
/// `size_b` on the host: the share of each member the common bytes are, of
/// its host size, the smaller of the two.
fn allowed_overlap(common: u64, bytes_a: u64, size_a: u64, bytes_b: u64, size_b: u64) -> u64 {
    let scaled =
        |bytes: u64, size: u64| (u128::from(common.min(bytes)) * u128::from(size) / u128::from(bytes.max(1))) as u64;
    scaled(bytes_a, size_a).min(scaled(bytes_b, size_b))
}

/// Whether two members of these descriptions and console bytes, `common` of
/// them shared, must not overlap although they share pages: the shoreline's
/// RGBA32F texture, written by one program (691c456b95e4519f) and read by a
/// later one (ee153b918d4ef2c9), and an R11G11B10 target that lies on a part
/// of it. The host's layouts of the two are its own, so no part of one is
/// known to be clear of the other: a blue fringe along the water. Where each
/// covers the other whole, the title keeps nothing in either across the other.
fn incompatible_float_alias(
    (a, bytes_a): (&D3D12_RESOURCE_DESC, u64),
    (b, bytes_b): (&D3D12_RESOURCE_DESC, u64),
    common: u64,
) -> bool {
    use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT};
    if common >= bytes_a && common >= bytes_b {
        return false;
    }
    let (storage, target) = if a.Format == DXGI_FORMAT_R32G32B32A32_FLOAT { (a, b) } else { (b, a) };
    storage.Format == DXGI_FORMAT_R32G32B32A32_FLOAT
        && target.Format == DXGI_FORMAT_R11G11B10_FLOAT
        && storage.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && target.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && storage.Flags == D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
        && target.Flags == (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
}

/// Whether a texture of `desc` is one kept apart where there is room: the
/// scene's light in R11G11B10.
fn kept_apart(desc: &D3D12_RESOURCE_DESC) -> bool {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R11G11B10_FLOAT;
    desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER && desc.Format == DXGI_FORMAT_R11G11B10_FLOAT
}

/// How a layout lets two members overlap that share a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    /// Any two, whole: the smallest layout.
    Pages,
    /// As that, but the shoreline's pair not ([`incompatible_float_alias`]).
    Pair,
    /// As that, by no more than the bytes shared ([`allowed_overlap`]).
    Limits,
    /// As that, but the scene's light not ([`kept_apart`]).
    Apart,
}

/// The bytes the pool's heaps may take over the layout without limits
/// ([`Rule::Pages`]), whose size is what sharing is for.
#[derive(Clone, Copy)]
struct Room {
    /// With [`Rule::Limits`] or [`Rule::Pair`].
    limits: u64,
    /// With [`Rule::Apart`].
    apart: u64,
}

impl Room {
    fn of(memory: Option<crate::cardmem::Figures>) -> Self {
        Room { limits: room_limits(memory), apart: room_apart(memory) }
    }
}

/// [`Room::limits`]: a thirty-second of the budget, at most half the margin
/// the layer keeps under it (`Figures::target`): a picture fault is less than
/// a card over its budget. No more than [`room_most`]. [`LIMITS_LEAST`]
/// without figures.
fn room_limits(memory: Option<crate::cardmem::Figures>) -> u64 {
    memory.map_or(LIMITS_LEAST, |f| (f.budget / 32).min(room_most(f.budget)))
}

/// The most either room may be on a budget from `SHARE_UNDER` up to
/// `SHARE_UNDER_TRIAL` of `crate::cardmem` (cards of 12 GB): a sixty-fourth of it, 160 to 192
/// MiB. Sharing is expected to save about 750 MB there, and 512 MB is what
/// takes such a card out of about half its moments over the budget: so what
/// is given back stays under the 238 MB between. Both rooms are counted over
/// the same layout, so the larger is all that is given back. The figures do
/// not tell: the first layout is made before the world is on the card. On
/// any other budget, no bound.
fn room_most(budget: u64) -> u64 {
    use crate::cardmem::{SHARE_UNDER, SHARE_UNDER_TRIAL};
    if (SHARE_UNDER..SHARE_UNDER_TRIAL).contains(&budget) { budget / 64 } else { u64::MAX }
}

/// What the limits may take where the card's budget is not known: enough for
/// the shoreline's pair.
const LIMITS_LEAST: u64 = 64 << 20;

/// The rule of the layout to take: the strictest whose heaps take no more than
/// `room` over `least`, the bytes of [`Rule::Pages`]. `size`: the bytes of a
/// rule's layout, asked only where the answer hangs on it.
fn choose(room: Room, least: u64, mut size: impl FnMut(Rule) -> u64) -> Rule {
    let mut fits = |rule, room| size(rule).saturating_sub(least) <= room;
    if fits(Rule::Limits, room.limits) {
        if room.apart > 0 && fits(Rule::Apart, room.apart) { Rule::Apart } else { Rule::Limits }
    } else if fits(Rule::Pair, room.limits) {
        Rule::Pair
    } else {
        Rule::Pages
    }
}

/// The least budget textures are kept apart with.
const APART_LEAST: u64 = 8 << 30;

/// [`Room::apart`]: what the card has free under its target, less the free
/// space the streamed textures are held at; and no more than [`room_limits`],
/// since the first layout is made before the world is on the card and nothing
/// gives the bytes back (a sixteenth of the budget, as it was, is 590 MB on a
/// card of 10 GB, most of what sharing is for). For that reason none
/// under [`APART_LEAST`] either; none without figures.
fn room_apart(memory: Option<crate::cardmem::Figures>) -> u64 {
    memory.filter(|f| f.budget >= APART_LEAST).map_or(0, |f| {
        let free = f.target().saturating_sub(f.used).saturating_sub(f.reserve());
        free.min(room_limits(memory))
    })
}

/// A member's part of a physical page: which member, from and to in the page.
type Part = (usize, usize, usize);

/// Of `n` members, by the parts they have of each physical page: whether each
/// pair shares a page, and the console bytes it shares. A page a member shows
/// at two of its addresses gives the member two parts of it, and each byte
/// counts once.
fn shared_bytes(n: usize, pages: impl Iterator<Item = Vec<Part>>) -> (Vec<Vec<bool>>, Vec<Vec<u64>>) {
    let mut shares = vec![vec![false; n]; n];
    let mut common = vec![vec![0u64; n]; n];
    for mut there in pages {
        there.sort_unstable();
        // Parts of one member that meet are one.
        there.dedup_by(|next, last| {
            let meet = next.0 == last.0 && next.1 <= last.2;
            if meet {
                last.2 = last.2.max(next.2);
            }
            meet
        });
        for &(i, from, to) in &there {
            for &(j, other_from, other_to) in &there {
                if i != j {
                    shares[i][j] = true;
                    common[i][j] += to.min(other_to).saturating_sub(from.max(other_from)) as u64;
                }
            }
        }
    }
    (shares, common)
}

/// A member to be placed: its host size and alignment, its heap, and its
/// address on the console (the order among members of one size).
struct Packed {
    size: u64,
    alignment: u64,
    heap: usize,
    address: usize,
}

/// Each member's offset, and each heap's members as (from, to, which).
type Packing = (Vec<u64>, Vec<Vec<(u64, u64, usize)>>);

/// Places `ones` in `heaps` heaps: largest first, each at the lowest offset
/// (0, or the end of one placed) where it overlaps every one placed by no
/// more than `allow` says of the two (0: not at all). Each one's offset, and
/// each heap's members as (from, to, which). There is always such an offset:
/// behind the last end nothing lies.
fn pack(ones: &[Packed], heaps: usize, allow: impl Fn(usize, usize) -> u64) -> Packing {
    let mut order: Vec<usize> = (0..ones.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(ones[i].size), ones[i].address));
    let mut placed: Vec<Vec<(u64, u64, usize)>> = vec![Vec::new(); heaps];
    let mut ends: Vec<Vec<u64>> = vec![vec![0]; heaps];
    let mut offsets = vec![0u64; ones.len()];
    for &i in &order {
        let one = &ones[i];
        let there = &mut placed[one.heap];
        let at = ends[one.heap]
            .iter()
            .map(|&end| end.next_multiple_of(one.alignment))
            .find(|&at| {
                there.iter().all(|&(from, to, j)| {
                    to <= at || from >= at + one.size || to.min(at + one.size) - from.max(at) <= allow(i, j)
                })
            })
            .unwrap_or(0);
        offsets[i] = at;
        there.push((at, at + one.size, i));
        let end = at + one.size;
        let ends = &mut ends[one.heap];
        if let Err(spot) = ends.binary_search(&end) {
            ends.insert(spot, end);
        }
    }
    (offsets, placed)
}

/// The bytes the heaps of a packing take.
fn tops(placed: &[Vec<(u64, u64, usize)>]) -> u64 {
    placed.iter().map(|there| there.iter().map(|p| p.1).max().unwrap_or(0)).sum()
}

/// The layout of reservation `range`, the pool's `placement`th, for
/// `members` (module comment).
/// `room`: what the limits may cost; `None`: without them.
fn lay_out(
    members: &BTreeMap<usize, Member>,
    range: (usize, usize),
    placement: u64,
    room: Option<Room>,
) -> Result<Layout, Why> {
    let host = crate::host::host().ok_or(Why::NoHeap)?;
    let pages = crate::regions::pool_pages(range.0, range.1).ok_or(Why::Busy)?;
    struct One {
        address: usize,
        desc: D3D12_RESOURCE_DESC,
        size: u64,
        alignment: u64,
        heap: usize,
        /// Its bytes on the console.
        bytes: u64,
    }
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    // SAFETY: a plain query into a structure of the size given.
    let one_heap = unsafe {
        host.device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            (&raw mut options).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
        )
    }
    .is_ok()
        && options.ResourceHeapTier.0 >= D3D12_RESOURCE_HEAP_TIER_2.0;
    let mut ones: Vec<One> = Vec::new();
    // By physical page: the members on it, each with the part of the page
    // that is its own.
    let mut by_page: HashMap<[usize; 2], Vec<Part>> = HashMap::new();
    for (&address, m) in members.range(range.0..range.1) {
        // (The pages come in address order.)
        let first = pages.partition_point(|p| p.0 < address & !(PAGE - 1));
        let spans: Vec<([usize; 2], usize, usize)> = pages[first..]
            .iter()
            .take_while(|p| p.0 < m.end)
            .map(|p| (p.1, address.max(p.0) - p.0, m.end.min(p.0 + PAGE) - p.0))
            .collect();
        // One the title gave no pages has no memory of the pool's.
        if spans.is_empty() {
            continue;
        }
        let (size, alignment) = if m.desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
            (m.desc.Width.next_multiple_of(PAGE as u64), PAGE as u64)
        } else {
            // SAFETY: a plain query on a live device.
            let info = unsafe { host.device.GetResourceAllocationInfo(0, &[m.desc]) };
            if info.SizeInBytes == u64::MAX || info.Alignment == 0 {
                continue;
            }
            // What it takes made castable, where the host says: no less
            // than that.
            let castable = castable_info(host, &m.desc, &m.casts);
            (
                info.SizeInBytes.max(castable.map_or(0, |c| c.0)),
                info.Alignment.max(castable.map_or(0, |c| c.1)).max(PAGE as u64),
            )
        };
        for (page, from, to) in spans {
            by_page.entry(page).or_default().push((ones.len(), from, to));
        }
        ones.push(One {
            address,
            desc: m.desc,
            size,
            alignment,
            heap: if one_heap { 0 } else { kind(&m.desc) },
            bytes: (m.end - address) as u64,
        });
    }
    let (shares, common) = shared_bytes(ones.len(), by_page.into_values());
    let heaps_n = if one_heap { 1 } else { 3 };
    let packed: Vec<Packed> =
        ones.iter().map(|o| Packed { size: o.size, alignment: o.alignment, heap: o.heap, address: o.address }).collect();
    let allow = |rule: Rule, i: usize, j: usize| {
        let (a, b) = (&ones[i], &ones[j]);
        let unlike = || incompatible_float_alias((&a.desc, a.bytes), (&b.desc, b.bytes), common[i][j]);
        if !shares[i][j]
            || rule != Rule::Pages && unlike()
            || rule == Rule::Apart && (kept_apart(&a.desc) || kept_apart(&b.desc))
        {
            0
        } else if matches!(rule, Rule::Pages | Rule::Pair) {
            u64::MAX
        } else {
            allowed_overlap(common[i][j], a.bytes, a.size, b.bytes, b.size)
        }
    };
    let packing = |rule: Rule| pack(&packed, heaps_n, |i, j| allow(rule, i, j));
    let mut made: Vec<(Rule, Packing)> = vec![(Rule::Pages, packing(Rule::Pages))];
    let mut rule = Rule::Pages;
    if let Some(mut room) = room {
        if !ones.iter().any(|o| kept_apart(&o.desc)) {
            room.apart = 0;
        }
        let least = tops(&made[0].1.1);
        rule = choose(room, least, |rule| {
            let one = packing(rule);
            let size = tops(&one.1);
            made.push((rule, one));
            size
        });
    }
    // Said where it is another than the last.
    static LAST_RULE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);
    if LAST_RULE.swap(rule as u8, Relaxed) != rule as u8 {
        let sizes: Vec<String> = made.iter().map(|(rule, one)| format!("{rule:?} {} MB", tops(&one.1) >> 20)).collect();
        tracing::info!(
            "alias pool: layout {rule:?} taken, of {} (the limits may take {} MB over the first, the light apart {} MB)",
            sizes.join(", "),
            room.map_or(0, |r| r.limits) >> 20,
            room.map_or(0, |r| r.apart) >> 20,
        );
    }
    let taken = made.iter().position(|m| m.0 == rule).unwrap_or(0);
    let (offsets, placed) = made.swap_remove(taken).1;
    let flags: [D3D12_HEAP_FLAGS; 3] = if one_heap {
        [D3D12_HEAP_FLAG_NONE; 3]
    } else {
        [D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS]
    };
    let mut heaps: Vec<ID3D12Heap> = Vec::new();
    let mut held = 0u64;
    for (n, there) in placed.iter().enumerate() {
        let top = there.iter().map(|p| p.1).max().unwrap_or(0).max(PAGE as u64).next_multiple_of(PAGE as u64);
        let alignment = there.iter().map(|p| ones[p.2].alignment).max().unwrap_or(PAGE as u64);
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: top.next_multiple_of(alignment),
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Alignment: alignment,
            Flags: flags[n],
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: plain creation.
        let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
        let Some(heap) = made.as_ref().ok().and(heap) else {
            tracing::warn!(
                error = ?made.err(),
                bytes = desc.SizeInBytes,
                "alias pool: no heap for its host copies"
            );
            return Err(Why::NoHeap);
        };
        // As targets with memory of their own have it (`resource.rs`): a full card lets streamed
        // textures go before these. What is placed in a heap has no priority of its own.
        let priority = if one_heap || n == 0 { crate::residency::Priority::Critical } else { crate::residency::Priority::Elevated };
        crate::residency::set_heap(&host.device, &heap, priority);
        crate::hostmem::heap(crate::hostmem::Pool::AliasPool, &heap);
        crate::host::name(&heap, || format!("the alias pool {:#x}+{:#x}, heap {n}", range.0, range.1 - range.0));
        held += desc.SizeInBytes;
        heaps.push(heap);
    }
    let own: u64 = ones.iter().map(|o| o.size).sum();
    COUNT[LAID_OUT].fetch_add(1, Relaxed);
    LAST[0].store(ones.len() as u64, Relaxed);
    LAST[1].store(own, Relaxed);
    LAST[2].store(held, Relaxed);
    tracing::debug!(
        "alias pool: {:#x}+{:#x} laid out on the host: {} members of {} with pages under them, {} MB with memory of its \
         own each, {} MB in {} heap(s), members overlapping only where the title has them share a page (rule {rule:?})",
        range.0,
        range.1 - range.0,
        ones.len(),
        members.range(range.0..range.1).count(),
        own >> 20,
        held >> 20,
        heaps.len(),
    );
    let overlapped = |i: usize| {
        let (from, to) = (offsets[i], offsets[i] + ones[i].size);
        placed[ones[i].heap].iter().any(|&(f, t, j)| j != i && f < to && t > from)
    };
    let places = ones
        .iter()
        .enumerate()
        .map(|(i, o)| (o.address, Place { heap: o.heap, offset: offsets[i], desc: o.desc, shared: overlapped(i) }))
        .collect();
    Ok(Layout { range, placement, heaps, places })
}

/// The size and alignment of a texture of `desc` made castable to `casts`,
/// where there are any and the host has the call that says.
fn castable_info(host: &crate::host::Host, desc: &D3D12_RESOURCE_DESC, casts: &[u32]) -> Option<(u64, u64)> {
    use windows::Win32::Graphics::Direct3D12::{D3D12_MIP_REGION, D3D12_RESOURCE_DESC1, ID3D12Device12};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
    use windows::core::Interface;
    if casts.is_empty() {
        return None;
    }
    let device: ID3D12Device12 = host.device.cast().ok()?;
    let desc1 = D3D12_RESOURCE_DESC1 {
        Dimension: desc.Dimension,
        Alignment: desc.Alignment,
        Width: desc.Width,
        Height: desc.Height,
        DepthOrArraySize: desc.DepthOrArraySize,
        MipLevels: desc.MipLevels,
        Format: desc.Format,
        SampleDesc: desc.SampleDesc,
        Layout: desc.Layout,
        Flags: desc.Flags,
        SamplerFeedbackMipRegion: D3D12_MIP_REGION::default(),
    };
    let formats: Vec<DXGI_FORMAT> = casts.iter().map(|&f| DXGI_FORMAT(f as i32)).collect();
    let (count, list) = (formats.len() as u32, formats.as_ptr());
    // SAFETY: one description, its one list of `count` formats.
    let info = unsafe { device.GetResourceAllocationInfo3(0, 1, &desc1, Some(&count), Some(&list), None) };
    (info.SizeInBytes != u64::MAX && info.Alignment != 0).then_some((info.SizeInBytes, info.Alignment))
}

/// The diagnostics report's line.
#[cfg(feature = "diagnostics")]
pub(crate) fn report() {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].load(Relaxed));
    let members = state().as_ref().map_or(0, |s| s.members.len());
    tracing::debug!(
        "memory of the alias pool, shared on the host (on: {}): {members} title objects in it now; layouts made {}, the last \
         of {} members, {} MB with memory of its own each, {} MB in its heaps; host copies placed in a heap since the start: \
         {} textures, {} buffers; made with memory of their own: {} not in the layout (made after it), {} of another \
         description than laid out, {} whose placement the host refused (each expected 0); layouts put off because the \
         pages' table was busy {}, heaps refused {}",
        u8::from(crate::cardmem::share_pool()),
        c[LAID_OUT],
        LAST[0].load(Relaxed),
        LAST[1].load(Relaxed) >> 20,
        LAST[2].load(Relaxed) >> 20,
        c[PLACED_TEXTURES],
        c[PLACED_BUFFERS],
        c[LATE],
        c[UNLIKE],
        c[REFUSED],
        c[BUSY],
        c[NO_HEAP],
    );
    crate::poolfresh::report();
}

#[cfg(test)]
mod overlap_tests {
    use super::{Packed, allowed_overlap, incompatible_float_alias, kept_apart, pack, room_apart, room_limits, shared_bytes, tops};
    use super::{Room, Rule, choose, room_most};
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    const MIB: u64 = 1 << 20;

    /// The shoreline's written texture and the target on a part of it.
    fn shoreline() -> [D3D12_RESOURCE_DESC; 2] {
        let storage = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let target = D3D12_RESOURCE_DESC {
            Format: DXGI_FORMAT_R11G11B10_FLOAT,
            Flags: storage.Flags | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..storage
        };
        [storage, target]
    }

    #[test]
    fn the_shorelines_float_pair_does_not_share_a_part() {
        let [storage, target] = shoreline();
        let (full, part) = (4 * MIB, 960 << 10);
        assert!(incompatible_float_alias((&storage, full), (&target, part), part));
        assert!(incompatible_float_alias((&target, part), (&storage, full), part));
        assert!(!incompatible_float_alias((&storage, full), (&target, full), full));
        let mask = D3D12_RESOURCE_DESC { Format: DXGI_FORMAT_R8_UNORM, ..target };
        assert!(!incompatible_float_alias((&storage, full), (&mask, part), part));
        let sampled = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, ..target };
        assert!(!incompatible_float_alias((&storage, full), (&sampled, part), part));
        assert!(!incompatible_float_alias((&target, full), (&target, part), part));
    }

    #[test]
    fn an_overlap_is_the_shared_console_bytes_at_the_host_size() {
        // 1 MiB of a member of 4 (host 4) and of one of 2 (host 3): 1 MiB and 1.5, so 1.
        assert_eq!(allowed_overlap(MIB, 4 * MIB, 4 * MIB, 2 * MIB, 3 * MIB), MIB);
        // Pages touched with no byte shared: none.
        assert_eq!(allowed_overlap(0, 4 * MIB, 4 * MIB, 2 * MIB, 2 * MIB), 0);
        // All of the smaller: its host size.
        assert_eq!(allowed_overlap(2 * MIB, 4 * MIB, 4 * MIB, 2 * MIB, 2 * MIB), 2 * MIB);
    }

    #[test]
    fn a_member_overlaps_another_by_what_the_pair_allows() {
        let one = |size: u64, address: usize| Packed { size: size * MIB, alignment: 1 << 16, heap: 0, address };
        // (Members of 4, 3 and 2 MiB; the first two share 1 MiB, the last lies whole on the first.)
        let ones = [one(4, 0), one(3, 1), one(2, 2)];
        let allowed = |i: usize, j: usize| match (i.min(j), i.max(j)) {
            (0, 1) => MIB,
            (0, 2) => 2 * MIB,
            _ => 0,
        };
        let (offsets, placed) = pack(&ones, 1, allowed);
        // The second would cover 3 MiB of the first at 0: behind it. The third fits on the first.
        assert_eq!(offsets, [0, 4 * MIB, 0]);
        assert_eq!(placed[0].iter().map(|p| p.1).max(), Some(7 * MIB));
        // With no limit where a page is shared (`DARNER_ALIAS_LIMITS=0`), the second lies on the first.
        let (offsets, _) = pack(&ones, 1, |i, j| if allowed(i, j) > 0 { u64::MAX } else { 0 });
        assert_eq!(offsets, [0, 0, 3 * MIB]);
    }

    #[test]
    fn the_scenes_light_is_kept_apart_and_other_formats_are_not() {
        let [storage, target] = shoreline();
        assert!(kept_apart(&target));
        assert!(!kept_apart(&storage));
        assert!(!kept_apart(&super::buffer_desc(MIB)));
        // Three members on the same pages; the first is kept apart: the others still share.
        let descs = [target, storage, storage];
        let ones: Vec<Packed> =
            (0..3).map(|address| Packed { size: 2 * MIB, alignment: 1 << 16, heap: 0, address }).collect();
        let (offsets, placed) =
            pack(&ones, 1, |i, j| if kept_apart(&descs[i]) || kept_apart(&descs[j]) { 0 } else { 2 * MIB });
        assert_eq!(offsets, [0, 2 * MIB, 2 * MIB]);
        assert_eq!(tops(&placed), 4 * MIB);
    }

    #[test]
    fn room_to_keep_textures_apart_leaves_the_streamed_textures_theirs() {
        use crate::cardmem::Figures;
        const GIB: u64 = 1 << 30;
        assert_eq!(room_apart(None), 0);
        // An empty card of 10 GB: the bound, not all that is free.
        let empty = Figures { system: 9 * GIB, budget: 9 * GIB, used: GIB };
        assert_eq!(room_apart(Some(empty)), 9 * GIB / 32);
        // One of 8 GB: none, however empty.
        assert_eq!(room_apart(Some(Figures { budget: 7 * GIB, ..empty })), 0);
        // Near the target: what is left over the reserve.
        let near = Figures { used: empty.target() - empty.reserve() - 48 * MIB, ..empty };
        assert_eq!(room_apart(Some(near)), 48 * MIB);
        // In the reserve, and over the budget: none.
        assert_eq!(room_apart(Some(Figures { used: empty.target() - MIB, ..empty })), 0);
        assert_eq!(room_apart(Some(Figures { used: 10 * GIB, ..empty })), 0);
    }

    #[test]
    fn the_limits_may_cost_a_part_of_the_budget() {
        use crate::cardmem::Figures;
        let card = Figures { system: 6 << 30, budget: 5 << 30, used: 1 << 30 };
        assert_eq!(room_limits(Some(card)), 160 * MIB);
        // By the budget alone, whatever is free now.
        assert_eq!(room_limits(Some(Figures { used: 5 << 30, ..card })), 160 * MIB);
        // Not known: enough for the shoreline's pair.
        assert_eq!(room_limits(None), 64 * MIB);
    }

    #[test]
    fn a_card_of_12_gb_keeps_most_of_what_sharing_saves() {
        use crate::cardmem::Figures;
        // At the first layout: next to nothing on the card yet.
        let rooms = |budget_mb: u64| {
            let budget = budget_mb * MIB;
            let room = Room::of(Some(Figures { system: budget, budget, used: 1 << 30 }));
            (budget, room.limits, room.apart)
        };
        for mb in [10_240, 10_637, 11_264, 12_287] {
            let (budget, limits, apart) = rooms(mb);
            assert_eq!((limits, apart), (budget / 64, budget / 64), "{mb}");
            assert!(750 * MIB - limits.max(apart) >= 512 * MIB, "{mb}");
        }
        // Every other budget: as without the bound.
        for mb in [9_216, 10_239, 12_288, 15_200] {
            let (budget, limits, apart) = rooms(mb);
            assert_eq!((limits, apart), (budget / 32, budget / 32), "{mb}");
            assert_eq!(room_most(budget), u64::MAX, "{mb}");
        }
        let (budget, limits, apart) = rooms(7_300);
        assert_eq!((limits, apart), (budget / 32, 0));
        // A card that is full already: nothing for the light, as before.
        let full = Figures { system: 11 << 30, budget: 11 << 30, used: 11 << 30 };
        assert_eq!(room_apart(Some(full)), 0);
    }

    #[test]
    fn the_strictest_layout_that_fits_is_taken() {
        // The layout without limits takes 400 MiB; the others what is given here.
        let rule = |room: Room, pair: u64, limits: u64, apart: u64| {
            choose(room, 400 * MIB, |rule| {
                MIB * match rule {
                    Rule::Pages => 400,
                    Rule::Pair => pair,
                    Rule::Limits => limits,
                    Rule::Apart => apart,
                }
            })
        };
        let room = Room { limits: 100 * MIB, apart: 0 };
        assert_eq!(rule(room, 410, 500, 500), Rule::Limits);
        assert_eq!(rule(room, 410, 501, 501), Rule::Pair);
        assert_eq!(rule(room, 500, 900, 900), Rule::Pair);
        assert_eq!(rule(room, 501, 900, 900), Rule::Pages);
        // A stricter one may pack smaller.
        assert_eq!(rule(room, 501, 390, 390), Rule::Limits);
        // The light apart: over the layout without limits, so what the limits took counts.
        let room = Room { apart: 200 * MIB, ..room };
        assert_eq!(rule(room, 410, 500, 600), Rule::Apart);
        assert_eq!(rule(room, 410, 500, 601), Rule::Limits);
        // Not where the limits alone are too much.
        assert_eq!(rule(room, 410, 501, 501), Rule::Pair);
    }

    #[test]
    fn a_pair_shares_the_bytes_both_have_of_a_page() {
        const PAGE: usize = super::PAGE;
        // 0 and 1 share half of a page, 0 and 2 touch one page and no byte of it.
        let pages = [vec![(0, 0, PAGE), (1, 0, PAGE / 2)], vec![(0, 0, 4096), (2, 4096, PAGE)], vec![(2, 0, PAGE)]];
        let (shares, common) = shared_bytes(3, pages.into_iter());
        assert_eq!((shares[0][1], common[0][1]), (true, PAGE as u64 / 2));
        assert_eq!((shares[1][0], common[1][0]), (true, PAGE as u64 / 2));
        assert_eq!((shares[0][2], common[0][2]), (true, 0));
        assert_eq!((shares[1][2], common[1][2]), (false, 0));
        assert!((0..3).all(|i| !shares[i][i] && common[i][i] == 0));
    }

    #[test]
    fn a_page_shown_at_two_addresses_of_a_member_counts_once() {
        const PAGE: usize = super::PAGE;
        let common = |parts: &[super::Part]| {
            let (_, common) = shared_bytes(2, std::iter::once(parts.to_vec()));
            assert_eq!(common[0][1], common[1][0]);
            common[0][1]
        };
        assert_eq!(common(&[(0, 0, PAGE), (1, 0, PAGE), (0, 0, PAGE)]), PAGE as u64);
        assert_eq!(common(&[(1, 0, PAGE), (0, 0, PAGE), (1, 0, PAGE), (0, 0, PAGE)]), PAGE as u64);
        // Parts of it that overlap, and parts that do not meet.
        assert_eq!(common(&[(0, 0, 100), (0, 50, 200), (1, 60, 300)]), 140);
        assert_eq!(common(&[(0, 20, 30), (0, 0, 10), (1, 0, 30)]), 20);
    }

    #[test]
    fn members_that_share_nothing_never_overlap() {
        let sizes = [5u64, 3, 3, 2, 1, 1];
        let ones: Vec<Packed> = sizes
            .iter()
            .enumerate()
            .map(|(address, &size)| Packed { size: size * MIB, alignment: 1 << 16, heap: address % 2, address })
            .collect();
        let (offsets, placed) = pack(&ones, 2, |_, _| 0);
        for (heap, there) in placed.iter().enumerate() {
            for &(from, to, i) in there {
                assert_eq!((ones[i].heap, offsets[i], to - from), (heap, from, ones[i].size));
                assert!(there.iter().all(|&(f, t, j)| i == j || t <= from || f >= to));
            }
        }
    }
}
