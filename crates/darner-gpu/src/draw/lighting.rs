//! The draws' and dispatches' share of the stand-ins for traced light (Darner's F1 Lighting
//! rows, `crate::ambient` and `crate::mirror`): which title program a dispatch or draw is,
//! the views of its tables the stand-in's passes read and write, and the reflections' miss
//! program left out when the title's rays find nothing.
//!
//! As Darner's `draw.rs` has them, with what this base does otherwise:
//! - the views are found by the program's tables only (`t.used`): a pass of ours reads only
//!   what the title's program just used, so every texture is in a layout the title's own
//!   barriers made for that use (`crate::barriers`: the layer changes no title texture's
//!   layout). Darner's last look for the picture's depth, at places of the frame's table the
//!   miss program does not read, is not taken: nothing says that texture is readable there;
//! - a mirror's light writes only the lit image the title's own sky draw renders into next,
//!   and reads the colour only where it is still in the layout the mask's draw read it in
//!   (`colour_readable`).

use std::sync::atomic::AtomicU64;

use darner_shader::{ResourceType, RootType};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;

use super::{Root, State};
use crate::ambient::{AIR, ALPHA, DEPTH, LIGHT, MISS_DEPTH, MISS_LIGHT, MissNote, RADIANCE, Role, Views};
use crate::descriptor::View;
use crate::host::HostList;
use crate::object::This;
use crate::pipeline::host::HostPipeline;

macro_rules! once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::info!($($arg)*));
    }};
}

/// Whether the reflections' miss program for opaque surfaces is left out: `keep` is
/// `DARNER_RAYMISS_KEEP` (`1` runs it always, `0` never); unset, it is left out while the
/// title's rays find nothing, unless the reflection stand-in follows it (`estimated`).
fn miss_left_out(keep: Option<bool>, rays_found: bool, estimated: impl FnOnce() -> bool) -> bool {
    match keep {
        Some(keep) => !keep,
        None => !rays_found && !estimated(),
    }
}

/// `DARNER_RAYMISS_ESTIMATED=1` (off by default): the miss program runs with ray tracing off
/// too, while the reflection stand-in follows it.
fn miss_estimated_asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("DARNER_RAYMISS_ESTIMATED").is_ok_and(|v| v.trim() == "1"))
}

fn alpha_specular_asked(value: Option<&str>) -> bool {
    !value.is_some_and(|v| v.trim() == "0")
}

/// Whether the alpha miss layer is also handled by the reflection stand-in
/// (on by default unless `DARNER_AMBIENT_SPECULAR_ALPHA=0`).
fn alpha_too_asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| alpha_specular_asked(std::env::var("DARNER_AMBIENT_SPECULAR_ALPHA").ok().as_deref()))
}

/// Whether a miss dispatch for `layer` is left out instead of letting raw
/// sky-cubemap reflections run unguarded with ray tracing off.
fn layer_miss_left_out(
    layer: u32,
    keep: Option<bool>,
    rays_found: bool,
    opaque_estimated: impl FnOnce() -> bool,
    alpha_estimated: impl FnOnce() -> bool,
) -> bool {
    if layer == crate::ambient::MISS_OPAQUE {
        miss_left_out(keep, rays_found, opaque_estimated)
    } else if layer == crate::ambient::MISS_ALPHA {
        miss_left_out(keep, rays_found, alpha_estimated)
    } else {
        false
    }
}

/// `DARNER_RAYMISS_CLEAR=0` turns off (on by default): where the miss program is left out
/// ([`State::sky_miss_left_out`]) its image is cleared to zero instead, so the rays that found
/// nothing reflect nothing, not earlier frames' or other targets' bytes (those tiles are written
/// only by it): with ray tracing off, red, green and yellow specks on glass, paint and rims.
fn miss_clear_asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| clear_asked(std::env::var("DARNER_RAYMISS_CLEAR").ok().as_deref()))
}

fn clear_asked(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// The miss program's image: the one at its usual place if the program declares it, else the
/// first declared unordered view of a 2D R11G11B10 texture (`others`: view, whether it is one).
fn rays_image<T>(usual: Option<T>, mut others: impl Iterator<Item = (T, bool)>) -> Option<T> {
    usual.or_else(|| others.find(|(_, fits)| *fits).map(|(view, _)| view))
}

/// Mirror lights recorded and held back because a texture was in another layout.
static MIRROR_HELD: AtomicU64 = AtomicU64::new(0);


/// Whether a pass of ours may use title texture `resource` in `list` now in a way the
/// layouts `ok` hold: the list's record of its layout says so, or it has no record of it
/// (a texture of several subresources; as Darner, the title's order is trusted).
fn layout_holds(list: &HostList, resource: usize, ok: &[D3D12_BARRIER_LAYOUT]) -> bool {
    let Some(copy) = crate::resource::host_copy(resource as This) else { return false };
    match list.layout_now(&copy) {
        Some(layout) => ok.iter().any(|l| l.0 as u32 == layout),
        None => true,
    }
}

/// The host layouts in which shaders may read a texture.
const READABLE: [D3D12_BARRIER_LAYOUT; 6] = [
    D3D12_BARRIER_LAYOUT_COMMON,
    D3D12_BARRIER_LAYOUT_GENERIC_READ,
    D3D12_BARRIER_LAYOUT_SHADER_RESOURCE,
    D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON,
    D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_GENERIC_READ,
    D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_SHADER_RESOURCE,
];

/// Whether the mirror light may read the view's colour at the sky's draw.
///
/// The mask's draw read it with a shader, so it was in a readable layout there, and only a
/// barrier of the title's moves it after that. When that draw is in this list, every barrier
/// since is among this list's own entries: `stated_here`, the last of them, decides, and with
/// none the layout is still the one the mask read it in. Otherwise `before` decides
/// (`HostList::layout_now`, as before).
///
/// Asking `layout_now` alone held the light back on nearly every frame (first house's
/// bathroom: lit 1 of 356 sky draws, then 0 of 456). For a texture this list has no entry
/// of, it starts from the lists submitted so far; the title records up to a present ahead,
/// so those often leave out the lists before this one and give another frame's layout.
/// No layout is changed either way.
fn colour_readable(stated_here: Option<u32>, mask_in_this_list: bool, before: impl FnOnce() -> bool) -> bool {
    match stated_here {
        Some(layout) => READABLE.iter().any(|l| l.0 as u32 == layout),
        None if mask_in_this_list => true,
        None => before(),
    }
}

impl State {
    /// Which surfaces a dispatch of the reflections' miss program is of: its first root
    /// constant (`crate::ambient::MISS_OPAQUE`, `MISS_ALPHA`, then water's); `u32::MAX` if
    /// unknown.
    fn miss_layer(&self, p: &HostPipeline) -> u32 {
        p.stages
            .first()
            .map(|s| s.translated())
            .and_then(|t| t.used.iter().find(|u| u.root == RootType::Constants))
            .and_then(|u| match self.roots_ref(true).get(usize::from(u.slot)) {
                Some(Root::Constants(c)) => c.first().copied(),
                _ => None,
            })
            .unwrap_or(u32::MAX)
    }

    /// Whether this dispatch of `p` is the reflections' miss program for opaque or alpha surfaces,
    /// left out when the title's rays find nothing (ray tracing off in F1, [`crate::rt::rays_found`])
    /// and not bounded by the reflection stand-in. Then nearly every ray the screen-space march
    /// does not resolve reaches it, and it gives each the sky's light: on floors seen at a
    /// grazing angle or glass/clear-coat surfaces, blown-out white reflections. Left out, those rays
    /// keep what the screen-space passes found. Water's are kept. With ray tracing on, a ray that
    /// reaches it missed for real: it runs.
    pub(super) fn sky_miss_left_out(&self, p: &HostPipeline) -> bool {
        static KEEP: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
        let Some(Role::Miss) = p.stages.first().and_then(|s| s.shader.lighting.ambient) else {
            return false;
        };
        let keep = *KEEP.get_or_init(|| std::env::var_os("DARNER_RAYMISS_KEEP").map(|v| v != "0"));
        layer_miss_left_out(
            self.miss_layer(p),
            keep,
            crate::rt::rays_found(),
            || {
                (miss_estimated_asked() && crate::ambient::specular_on() || crate::ambient::fill_asked())
                    && crate::ambient::on(Role::Miss)
            },
            || {
                (alpha_too_asked() && crate::ambient::specular_on() || crate::ambient::fill_asked())
                    && crate::ambient::on(Role::Miss)
            },
        )
    }

    /// A left-out dispatch of the miss program `p` (`DARNER_RAYMISS_CLEAR`, on unless `=0`): its image is
    /// cleared to zero. Not done where the list's record says the texture is in a layout
    /// that does not allow it. Whether it was cleared.
    pub(super) fn clear_miss_image(&mut self, list: &HostList, p: &HostPipeline) -> bool {
        if !miss_clear_asked() {
            return false;
        }
        let Some(t) = p.stages.first().map(|s| s.translated()) else { return false };
        let uavs = || t.used.iter().filter(|u| u.kind == ResourceType::Uav && u.root == RootType::Table);
        let resource_at = |(slot, offset): (u8, u32)| {
            let Some(Root::Table(table)) = self.roots_ref(true).get(usize::from(slot)) else { return None };
            let view = crate::descriptor::view(table + u64::from(offset) * 4)?;
            match crate::descriptor::host::placed_texture(&view).unwrap_or(view) {
                View::Unordered(r, ..) => Some(r),
                _ => None,
            }
        };
        let is_image = |r: usize| {
            // SAFETY: a live resource.
            crate::resource::host_resource(r as This)
                .is_some_and(|h| unsafe { h.GetDesc() }.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D && unsafe { h.GetDesc() }.Format.0 == 26)
        };
        let usual = uavs().any(|u| (u.slot, u.table_offset_dwords) == MISS_LIGHT).then(|| resource_at(MISS_LIGHT)).flatten();
        let others = uavs().filter_map(|u| resource_at((u.slot, u.table_offset_dwords))).map(|r| (r, is_image(r)));
        let Some(resource) = rays_image(usual, others) else { return false };
        let Some(host) = crate::resource::host_resource(resource as This) else { return false };
        let ok = [
            D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
            D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_UNORDERED_ACCESS,
            D3D12_BARRIER_LAYOUT_COMMON,
            D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON,
        ];
        if !layout_holds(list, resource, &ok) {
            once!("DARNER_RAYMISS_CLEAR: the miss program's image is in another layout here; not cleared");
            return false;
        }
        if crate::ambient::clear_to_zero(list, host, windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R11G11B10_FLOAT) {
            once!("reflections' miss program's image cleared where the program is left out (DARNER_RAYMISS_CLEAR=0 turns this off)");
            self.after_foreign(list);
            return true;
        }
        false
    }

    /// After a dispatch of `p` of `role` (`crate::ambient`): the stand-in's passes, if they
    /// recorded anything; the next dispatch sets the title's root signature and pipeline again.
    pub(super) fn after_lighting(&mut self, list: &HostList, p: &HostPipeline, role: Role) {
        if !crate::ambient::on(role) {
            crate::ambient::note_role(role, crate::ambient::RoleNote::Off);
            return;
        }
        if self.ambient(list, p, role) {
            self.host_compute_lost();
        }
    }

    /// After a dispatch of `p`: if it is the program that stores the light at places, the floor
    /// under what it stored (`crate::light_records`); the next dispatch sets the title's root
    /// signature and pipeline again.
    pub(super) fn after_light_records(&mut self, list: &HostList, p: &HostPipeline) {
        use crate::light_records::{COUNT, RECORDS, after};
        if !p.stages.first().is_some_and(|s| s.shader.lighting.records) {
            return;
        }
        let roots = self.roots_ref(true);
        let (Some(Root::Table(table)), Some(Root::Constants(constants))) = (roots.get(RECORDS.0), roots.get(COUNT)) else {
            once!("light records: not raised, other root parameters");
            return;
        };
        let filled = constants.first().copied().unwrap_or(0);
        let Some(view) = crate::descriptor::view(table + RECORDS.1 * 4) else {
            once!("light records: not raised, no view");
            return;
        };
        if after(list, &view, filled) {
            self.host_compute_lost();
        }
    }

    /// The stand-in for the indirect light after a dispatch of `p` (`crate::ambient`).
    /// Whether it recorded anything.
    fn ambient(&self, list: &HostList, p: &HostPipeline, role: Role) -> bool {
        let Some(t) = p.stages.first().map(|s| s.translated()) else {
            return false;
        };
        // Which surfaces the miss program's rays are of (its first root constant): water's
        // reflections are left as they are (the depth here is of what lies under it).
        let layer = match role {
            Role::Miss => self.miss_layer(p),
            _ => 0,
        };
        // The alpha layer too unless `DARNER_AMBIENT_SPECULAR_ALPHA=0`.
        let alpha_too = alpha_too_asked();
        if role == Role::Miss && !(layer == crate::ambient::MISS_OPAQUE || (alpha_too && layer == crate::ambient::MISS_ALPHA)) {
            crate::ambient::note_miss(MissNote::Water);
            return false;
        }
        if self.heaps[0] == 0 {
            return false;
        }
        let title_heap = crate::descriptor::heap(self.heaps[0] as This);
        let Some(heap) = title_heap.host() else {
            return false;
        };
        // A view of the program's tables at a place it declares, as the title placed it.
        let entry = |kind: ResourceType, (slot, offset): (u8, u32)| {
            t.used.iter().find(|u| u.kind == kind && u.root == RootType::Table && (u.slot, u.table_offset_dwords) == (slot, offset))?;
            let Some(Root::Table(table)) = self.roots_ref(true).get(usize::from(slot)) else {
                return None;
            };
            // A view of a texture the title placed in its memory is a placed record; its host
            // texture is the one `placed_texture` names.
            let view = crate::descriptor::view(table + u64::from(offset) * 4)?;
            let view = crate::descriptor::host::placed_texture(&view).unwrap_or(view);
            let resource = match view {
                View::Shader(r, _) | View::Unordered(r, ..) => r,
                _ => return None,
            };
            let host = crate::resource::host_resource(resource as This)?;
            // SAFETY: a live resource.
            let desc = unsafe { host.GetDesc() };
            // The host slot the title's program read this entry at: its tables are read through
            // lists of host slots (`State::table_lists`), which name the record's staged view
            // (`crate::descriptor::stage`); the host slot of the same index as the title's is
            // made by nothing else, and the title's heap is larger than the host's. A pass bound
            // there wrote through a null view: with ray tracing off rooms stayed black whatever
            // the estimate. A record not staged: that slot, made from the record now.
            let handle = table + u64::from(offset) * 4;
            if let Some(r) = crate::descriptor::staged_record(handle)
                && let Some(taken) = crate::descriptor::stage::find(&r, &self.live)
            {
                return Some((desc, heap.gpu_handle(taken.index())));
            }
            let index = title_heap.index(handle)?;
            heap.mirror(index, handle, true)?;
            Some((desc, heap.gpu_handle(index)))
        };
        let at = match role {
            Role::Resolve => LIGHT,
            Role::Radiance => RADIANCE,
            Role::Air => AIR,
            Role::Alpha => ALPHA,
            Role::Miss => MISS_LIGHT,
        };
        // A depth-stencil texture's view of its stencil plane is no depth: the estimate made
        // of it puts every point far away with its normal to the camera. (The description's
        // words are D3D12_SHADER_RESOURCE_VIEW_DESC's: a 2D view's plane is word 6.)
        fn stencil_view(view: Option<View>) -> bool {
            let view = view.map(|v| crate::descriptor::host::placed_texture(&v).unwrap_or(v));
            match view {
                Some(View::Shader(_, Some(d))) => matches!(crate::resource::pc_format(d[0]), 22 | 47) || (d[1] == 4 && d[6] == 1),
                _ => false,
            }
        }
        let stencil_at = |(slot, offset): (u8, u32)| {
            let Some(Root::Table(table)) = self.roots_ref(true).get(usize::from(slot)) else {
                return false;
            };
            stencil_view(crate::descriptor::view(table + u64::from(offset) * 4))
        };
        let depth_like = |d: &D3D12_RESOURCE_DESC| {
            use windows::Win32::Graphics::Dxgi::Common::{
                DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_D32_FLOAT_S8X24_UINT, DXGI_FORMAT_R24G8_TYPELESS,
                DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32G8X24_TYPELESS,
            };
            d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
                && matches!(
                    d.Format,
                    DXGI_FORMAT_R32_TYPELESS
                        | DXGI_FORMAT_D32_FLOAT
                        | DXGI_FORMAT_R32G8X24_TYPELESS
                        | DXGI_FORMAT_D32_FLOAT_S8X24_UINT
                        | DXGI_FORMAT_R24G8_TYPELESS
                        | DXGI_FORMAT_D24_UNORM_S8_UINT
                )
        };
        // Variants of a program bind their views at other places of their tables than the
        // one found first: the first declared entry of that kind that fits.
        let scan = |kind: ResourceType, fits: &dyn Fn(&D3D12_RESOURCE_DESC) -> bool| {
            t.used
                .iter()
                .filter(|u| u.kind == kind && u.root == RootType::Table)
                .filter(|u| kind != ResourceType::Srv || !stencil_at((u.slot, u.table_offset_dwords)))
                .filter_map(|u| entry(kind, (u.slot, u.table_offset_dwords)))
                .find(|(desc, _)| fits(desc))
        };
        const R11G11B10_FLOAT: i32 = 26;
        let image = match role {
            Role::Miss => entry(ResourceType::Uav, at).or_else(|| {
                scan(ResourceType::Uav, &|d| d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D && d.Format.0 == R11G11B10_FLOAT)
            }),
            _ => entry(ResourceType::Uav, at),
        };
        // The neutral probe light has no depth dependency.
        let neutral_view = || {
            let Some(Root::Table(table)) = self.roots_ref(true).get(usize::from(at.0)) else { return false };
            let Some(view) = crate::descriptor::view(table + u64::from(at.1) * 4) else { return false };
            match crate::descriptor::host::placed_texture(&view).unwrap_or(view) {
                View::Unordered(_, _, words) => crate::ambient::neutral_uav(words.as_ref()),
                _ => false,
            }
        };
        if role == Role::Resolve
            && crate::ambient::neutral_level().is_some()
            && neutral_view()
            && let Some((desc, handle)) = image.as_ref()
            && crate::ambient::neutral_after(list, role, desc, *handle)
        {
            return true;
        }
        let usual_depth = |at: (u8, u32)| if stencil_at(at) { None } else { entry(ResourceType::Srv, at) };
        let depth = match role {
            Role::Resolve => usual_depth(DEPTH).or_else(|| {
                let size = image.as_ref().map(|(d, _)| (d.Width, d.Height));
                scan(ResourceType::Srv, &|d| depth_like(d) && size == Some((d.Width, d.Height)))
            }),
            Role::Miss => {
                // The picture's depth: twice the rays' image each way.
                let twice = |d: &D3D12_RESOURCE_DESC| {
                    image.as_ref().is_some_and(|(i, _)| {
                        d.Width.abs_diff(i.Width * 2) <= 1 && u64::from(d.Height).abs_diff(u64::from(i.Height) * 2) <= 1
                    })
                };
                usual_depth(MISS_DEPTH).filter(|(d, _)| twice(d)).or_else(|| {
                    use windows::Win32::Graphics::Dxgi::Common::{
                        DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_D32_FLOAT_S8X24_UINT, DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32G8X24_TYPELESS,
                    };
                    scan(ResourceType::Srv, &|d| {
                        depth_like(d)
                            && matches!(
                                d.Format,
                                DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT
                            )
                            && twice(d)
                    })
                })
            }
            Role::Radiance | Role::Air | Role::Alpha => image,
        };
        // The rays' image alone, for a miss program whose tables hold no depth of the picture
        // (`crate::ambient::without_depth`).
        let without_depth = |of: &D3D12_RESOURCE_DESC, image: D3D12_GPU_DESCRIPTOR_HANDLE| {
            role == Role::Miss
                && of.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
                && of.Format.0 == R11G11B10_FLOAT
                && crate::ambient::without_depth(
                    list,
                    &Views { image, depth: image, size: [of.Width as u32, of.Height], slices: 1, depth_size: [of.Width as u32, of.Height] },
                )
        };
        // The light around in every texel of the rays' image, whatever depth the tables hold
        // (`DARNER_AMBIENT_SPECULAR_FILL=1`).
        if role == Role::Miss && crate::ambient::fill_asked() && image.as_ref().is_some_and(|(of, image)| without_depth(of, *image)) {
            crate::ambient::note_miss(MissNote::Bound);
            return true;
        }
        let (Some((of, image)), Some((seen, depth))) = (image, depth) else {
            once!(?role, "no stand-in for the indirect light: other tables");
            crate::ambient::note_role(role, crate::ambient::RoleNote::NoViews);
            let bound = image.is_some_and(|(of, image)| without_depth(&of, image));
            if role == Role::Miss {
                crate::ambient::note_miss(if bound { MissNote::Bound } else { MissNote::NotReady });
            }
            return bound;
        };
        // (R32_UINT holding R9G9B9E5; R11G11B10_FLOAT.)
        let format = if role == Role::Resolve { 42 } else { R11G11B10_FLOAT };
        let volume = of.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        // The miss program's image is of half the picture's size, its depth (32-bit) of the whole.
        let sizes = match role {
            Role::Miss => {
                use windows::Win32::Graphics::Dxgi::Common::{
                    DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_D32_FLOAT_S8X24_UINT, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32_TYPELESS,
                    DXGI_FORMAT_R32G8X24_TYPELESS,
                };
                matches!(
                    seen.Format,
                    DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_R32_FLOAT | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT
                ) && seen.Width >= of.Width
                    && seen.Height >= of.Height
                    && seen.Width <= of.Width * 4
            }
            _ => (seen.Width, seen.Height) == (of.Width, of.Height),
        };
        if of.Format.0 != format || !sizes || volume != matches!(role, Role::Air | Role::Alpha) {
            once!(?role, format = of.Format.0, "no stand-in for the indirect light: another image");
            crate::ambient::note_role(role, crate::ambient::RoleNote::OtherImage);
            if without_depth(&of, image) {
                crate::ambient::note_miss(MissNote::Bound);
                return true;
            }
            if role == Role::Miss {
                crate::ambient::note_miss(MissNote::NotReady);
            }
            return false;
        }
        let ran = crate::ambient::after(
            list,
            role,
            &Views { image, depth, size: [of.Width as u32, of.Height], slices: u32::from(of.DepthOrArraySize), depth_size: [seen.Width as u32, seen.Height] },
        );
        if ran && role == Role::Miss {
            crate::ambient::note_miss(MissNote::Ran(layer));
        }
        crate::ambient::note_role(role, if ran { crate::ambient::RoleNote::Ran } else { crate::ambient::RoleNote::Off });
        ran
    }

    /// Before a draw of `p` (`crate::mirror`): the draw that makes a mirror view's material
    /// mask names the image of its surfaces' colour; right before the sky is drawn into its
    /// lit image the light around is added there.
    pub(super) fn mirror_part(&mut self, list: &HostList, p: &HostPipeline) {
        let Some((stage, part)) = p.stages.iter().find_map(|s| s.shader.lighting.mirror.map(|m| (s, m))) else {
            return;
        };
        crate::mirror::note_program(part, &stage.shader.hash);
        match part {
            crate::mirror::Part::Mask => self.mirror_colour(list, p),
            crate::mirror::Part::Sky => {
                if let Some(outcome) = self.mirror_light(list) {
                    crate::mirror::note(outcome);
                    if outcome == crate::mirror::Outcome::Lit {
                        self.after_foreign(list);
                    }
                }
            }
        }
    }

    /// The draw that makes a mirror view's material mask: the first 2D 8-bit colour texture
    /// among its stages' views is the view's colour.
    fn mirror_colour(&self, list: &HostList, p: &HostPipeline) {
        for stage in &p.stages {
            let t = stage.translated();
            for u in t.used.iter().filter(|u| u.kind == ResourceType::Srv && u.root == RootType::Table) {
                let Some(Root::Table(table)) = self.roots_ref(false).get(usize::from(u.slot)) else {
                    continue;
                };
                let Some(view) = crate::descriptor::view(table + u64::from(u.table_offset_dwords) * 4) else {
                    continue;
                };
                let view = crate::descriptor::host::placed_texture(&view).unwrap_or(view);
                let View::Shader(resource, _) = view else {
                    continue;
                };
                let Some(texture) = crate::resource::host_resource(resource as This) else {
                    continue;
                };
                // SAFETY: a live resource.
                let d = unsafe { texture.GetDesc() };
                if d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D && matches!(d.Format.0, 27..=29) {
                    crate::mirror::note_colour(resource, list.id());
                    return;
                }
            }
        }
    }

    /// Before the sky is drawn into a mirror view's lit image (this draw's first target): the
    /// light around, added there within the draw's scissor. `Lit` if the pass was recorded (it
    /// leaves its own state on the host list); `None` where it is not asked for (off, or the
    /// title's rays run) or the draw has no target.
    fn mirror_light(&self, list: &HostList) -> Option<crate::mirror::Outcome> {
        use crate::mirror::Outcome;
        let &lit = self.targets.first()?;
        if crate::mirror::level() == 0.0 || crate::rt::rays_found() {
            return None;
        }
        let Some(colour) = crate::mirror::colour().filter(|c| c.resource != lit) else {
            return Some(Outcome::NoColour);
        };
        let rect = match (self.scissors.first(), self.viewports.first()) {
            (Some(rect), _) => *rect,
            (None, Some(v)) => RECT {
                left: v.TopLeftX as i32,
                top: v.TopLeftY as i32,
                right: (v.TopLeftX + v.Width) as i32,
                bottom: (v.TopLeftY + v.Height) as i32,
            },
            (None, None) => return Some(Outcome::Refused),
        };
        // The lit image is not asked about: the title's sky draw, right after this, renders
        // into it, so the title's barriers have it in a layout that holds that. The colour is
        // read by our pass only where it is still in the layout the mask read it in
        // ([`colour_readable`]). No layout is changed (CARRY.md row 4).
        let stated_here = crate::resource::host_copy(colour.resource as This)
            .filter(|copy| copy.shape() == [1, 1, 1])
            .and_then(|copy| list.layout_stated(&copy));
        if !colour_readable(stated_here, colour.list == list.id(), || layout_holds(list, colour.resource, &READABLE)) {
            return Some(Outcome::Held);
        }
        Some(if crate::mirror::light(list, lit as This, colour.resource as This, rect) { Outcome::Lit } else { Outcome::Refused })
    }
}

#[cfg(test)]
mod tests {
    use super::{alpha_specular_asked, clear_asked, colour_readable, layer_miss_left_out, miss_left_out, rays_image};
    use crate::ambient::{MISS_ALPHA, MISS_OPAQUE};
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_BARRIER_LAYOUT_GENERIC_READ, D3D12_BARRIER_LAYOUT_RENDER_TARGET, D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
    };

    /// The mask's draw in this list and no barrier of the colour in it since: read, without
    /// asking the lists submitted so far (asked alone, they held the bathroom mirror's light
    /// back on nearly every frame).
    #[test]
    fn a_colour_the_list_did_not_move_since_its_mask_is_read() {
        assert!(colour_readable(None, true, || panic!("not asked")));
    }

    #[test]
    fn a_barrier_of_the_list_decides() {
        let rt = D3D12_BARRIER_LAYOUT_RENDER_TARGET.0 as u32;
        let ua = D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS.0 as u32;
        let read = D3D12_BARRIER_LAYOUT_GENERIC_READ.0 as u32;
        assert!(!colour_readable(Some(rt), true, || panic!("not asked")));
        assert!(!colour_readable(Some(ua), false, || panic!("not asked")));
        assert!(colour_readable(Some(read), false, || panic!("not asked")));
    }

    /// The mask's draw in another list: as before, the layout from the lists submitted so far.
    #[test]
    fn a_mask_in_another_list_asks_as_before() {
        assert!(!colour_readable(None, false, || false));
        assert!(colour_readable(None, false, || true));
    }

    #[test]
    fn an_explicit_keep_decides_and_the_estimate_is_not_asked() {
        assert!(!miss_left_out(Some(true), false, || panic!("not asked")));
        assert!(miss_left_out(Some(false), true, || panic!("not asked")));
    }

    #[test]
    fn unset_it_runs_with_rays_and_with_the_estimate() {
        assert!(!miss_left_out(None, true, || panic!("not asked with rays")));
        assert!(miss_left_out(None, false, || false));
        assert!(!miss_left_out(None, false, || true));
    }

    #[test]
    fn alpha_miss_also_skips_when_rays_and_stand_in_are_off() {
        assert!(layer_miss_left_out(MISS_OPAQUE, None, false, || false, || true));
        assert!(layer_miss_left_out(MISS_ALPHA, None, false, || true, || false));
        assert!(!layer_miss_left_out(MISS_ALPHA, None, false, || false, || true));
        assert!(!layer_miss_left_out(MISS_ALPHA, None, true, || false, || panic!("not asked with rays")));
        assert!(!layer_miss_left_out(MISS_ALPHA, Some(true), false, || false, || false));
        // Water and unknown layers remain untouched.
        assert!(!layer_miss_left_out(2, None, false, || false, || false));
        assert!(!layer_miss_left_out(u32::MAX, None, false, || false, || false));
        assert!(alpha_specular_asked(None));
        assert!(!alpha_specular_asked(Some("0")));
        assert!(!alpha_specular_asked(Some(" 0 ")));
    }

    #[test]
    fn the_clear_is_on_unless_zero() {
        assert!(clear_asked(None) && clear_asked(Some("1")) && clear_asked(Some("yes")));
        assert!(!clear_asked(Some("0")) && !clear_asked(Some(" 0 ")));
    }

    #[test]
    fn the_rays_image_is_the_usual_place_else_the_first_r11g11b10() {
        assert_eq!(rays_image(Some(1), [(2, true)].into_iter()), Some(1));
        assert_eq!(rays_image(None, [(2, false), (3, true), (4, true)].into_iter()), Some(3));
        assert_eq!(rays_image::<u8>(None, [(2, false)].into_iter()), None);
    }
}
