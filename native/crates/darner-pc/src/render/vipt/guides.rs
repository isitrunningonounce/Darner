//! What Ray Reconstruction is told of the surfaces where the light is ours (`shaders/vipt/guides.hlsl`): how far our mirrored rays went, the varnish of
//! paint and wet things, sheen, the sun's shadows in water. It reads the guides [`rr::guides`](super::super::rr) made and writes others, so those stay as
//! they are; right before NVIDIA's call, in its list.
use std::ffi::CStr;
use std::sync::Mutex;
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12GraphicsCommandList7, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::passes::{Is, Pass, plain, texture, turn};
use super::super::rr::View;
use super::{HERE, held, programs, settings, world};

const READ: usize = 7;
const WRITTEN: usize = 8;
const WORDS: usize = 16;
const FULL: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;

/// Ours, by the register each is written at: the name the library knows it by, and its format.
const OUTPUTS: [(&CStr, DXGI_FORMAT); WRITTEN] = [
    (c"DLSS.Input.DiffuseAlbedo", FULL),
    (c"DLSS.Input.SpecularAlbedo", FULL),
    (c"GBuffer.Normals", FULL),
    (c"GBuffer.Roughness", DXGI_FORMAT_R16_FLOAT),
    (c"DLSSD.SpecularHitDistance", DXGI_FORMAT_R16_FLOAT),
    (c"DLSS.Input.Bias.Current.Color.Mask", DXGI_FORMAT_R8_UNORM),
    (c"Color", FULL),
    (c"DLSSD.ResponsivityMask", DXGI_FORMAT_R16_FLOAT),
];
const ROUGHNESS: usize = 3;
const COLOUR: usize = 6;
/// How little it is to go by earlier frames. Only ours say so: where they do not, nothing may be left of it.
pub(in crate::render) const RESPONSE: &CStr = OUTPUTS[7].0;

/// What the engine's picture has for them.
pub(in crate::render) struct Given<'a> {
    /// Colours, what is mirrored head on, normals with how rough it is, how far the engine's rays went.
    pub(in crate::render) guides: &'a [ID3D12Resource; 4],
    /// The points whose earlier frames count for little.
    pub(in crate::render) mask: Option<&'a ID3D12Resource>,
    pub(in crate::render) colour: &'a ID3D12Resource,
    pub(in crate::render) view: &'a View,
}

pub(super) struct Made {
    /// Which of [`world::SIZES`] the program is for.
    level: usize,
    pass: Pass,
    size: [u32; 2],
    textures: [ID3D12Resource; WRITTEN],
}
// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Made {}

static MADE: Mutex<Option<Made>> = Mutex::new(None);
/// What lists on their way may still use.
static OLD: Mutex<Vec<(Instant, Made)>> = Mutex::new(Vec::new());

fn retire(made: Option<Made>) {
    held(&OLD).extend(made.map(|m| (Instant::now(), m)));
}
/// Nobody needs them now.
pub(super) fn leave() {
    retire(held(&MADE).take());
}
/// Lets go of what the card is through with. Whether anything is left.
pub(super) fn frame(through: impl Fn(Instant) -> bool) -> bool {
    let mut old = held(&OLD);
    old.retain(|(since, _)| !through(*since));
    !old.is_empty() || held(&MADE).is_some()
}

fn make(device: &ID3D12Device, level: usize, size: [u32; 2]) -> Result<Made, String> {
    let pass = Pass::with_buffers(device, programs::code("guides", level)?, WORDS as u32, READ as u32, WRITTEN as u32, [0, 1])?;
    let textures = OUTPUTS.iter().map(|(_, format)| texture(device, size, *format)).collect::<Result<Vec<_>, _>>()?;
    // (As what the game draws into, and before the textures of its files.)
    super::super::stale::count_most(&textures.iter().collect::<Vec<_>>());
    Ok(Made { level, pass, size, textures: textures.try_into().map_err(|_| "not as many textures as there are guides")? })
}

/// The constants of the program (`Constants` in `guides.hlsl`).
fn words([w, h]: [u32; 2], mask: bool, view: &View) -> [u32; WORDS] {
    const HIT: u32 = 1;
    const MASK: u32 = 2;
    const QUICK: u32 = 8;
    const DROWNS: u32 = 16;
    const CAMERA: u32 = 64;
    let part = |v: f32, at: u32| ((v * 255.0) as u32).min(255) << at;
    let mut words = [0u32; WORDS];
    (words[0], words[1]) = (w, h);
    words[2] = HIT | DROWNS | if mask { MASK } else { 0 } | QUICK | part(settings::QUICK, 8) | part(settings::RELIEF, 24);
    let (of_world, clip) = (view.of_world(), view.projection);
    if clip[0][0] > 0.0 && clip[1][1] > 0.0 {
        words[2] |= CAMERA;
        for axis in 0..3 {
            for j in 0..3 {
                words[4 + axis * 4 + j] = of_world[j][axis].to_bits();
            }
        }
        (words[7], words[11]) = (clip[0][0].to_bits(), clip[1][1].to_bits());
    }
    words
}

/// What the library is given in place of what it has.
pub(in crate::render) struct Told {
    pub(in crate::render) names: Vec<(&'static CStr, ID3D12Resource)>,
    pub(in crate::render) colour: ID3D12Resource,
}

/// Records ours into the list of the upscaler, where the light of this picture is ours. `None`: it is not, or something is refused; the library keeps
/// what it was told.
///
/// # Safety
/// An open list, with the textures given at home in it.
pub(in crate::render) unsafe fn tell(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, frames: u64, render: [u32; 2], given: &Given) -> Option<Told> {
    if !super::open() || !HERE.runs(frames) || render.contains(&0) {
        return None;
    }
    let tracer = HERE.tracer().filter(|e| world::pixels(render) <= world::SIZES[e.level])?;
    let mut made = held(&MADE);
    if made.as_ref().is_none_or(|m| m.size != render || m.level != tracer.level) {
        retire(made.take());
        *made = make(device, tracer.level, render).inspect_err(|why| tracing::warn!("VIPT: Ray Reconstruction is not told of its light: {why}")).ok();
    }
    let made = made.as_mut()?;
    // SAFETY: a plain query.
    let seen = |t: &'_ ID3D12Resource| plain(unsafe { t.GetDesc() }.Format);
    let [albedo, specular, normals, hit] = given.guides;
    let reads = [Some(albedo), Some(specular), Some(normals), None, Some(hit), given.mask, Some(given.colour)].map(|t| t.map(|t| (t, seen(t))));
    let writes: [_; WRITTEN] = std::array::from_fn(|i| (&made.textures[i], OUTPUTS[i].1));
    made.textures.iter().for_each(|t| turn(list, t, Is::Home, Is::Written));
    super::tracer::all_is_seen(list);
    let words = words(render, given.mask.is_some(), given.view);
    made.pass.run_with(device, list, &words, &reads, &writes, &[tracer.world_at()], render.map(|s| s.div_ceil(8)));
    made.textures.iter().for_each(|t| turn(list, t, Is::Written, Is::Home));
    HERE.counts.count(&HERE.counts.guides);
    // (How rough it is stands with the normals.)
    let names = (0..WRITTEN).filter(|i| ![ROUGHNESS, COLOUR].contains(i)).map(|i| (OUTPUTS[i].0, made.textures[i].clone())).collect();
    Some(Told { names, colour: made.textures[COLOUR].clone() })
}
