//! NVIDIA's DLSS frame generation, through the same part of the driver as DLSS ([`super::dlss`]). From Darner's `dlssfg.rs` (GPL-3.0-or-later).
//!
//! Its model is `nvngx_dlssg.dll` in one of the folders DLSS's is looked for in. Without one there the driver may take one of its own: that of driver
//! 621.40 (310.2.1) made the feature and then refused every picture (0xbad00005), where 310.9.16 made them all (RTX 5070).
use std::ffi::c_void;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::Interface;

use super::dlss::{Map, NGX, ONE, Params, held, slot, well};
use super::generate::{Inputs, MOST, View, single};
use super::mfg::{Arch, arch};

/// `NVSDK_NGX_Feature_FrameGeneration`.
const FEATURE: i32 = 11;
/// `NVSDK_NGX_Result_FAIL_FeatureNotSupported`: not about these pictures, but about any.
const NOT_HERE: u32 = 0xbad0_0001;
/// How a refusal begins that no other picture would change.
const NEVER: &str = "this card or its driver has none";

/// Whether `why`, from [`Feature::new`], holds for every picture. (The driver's part may have said before that there is one: [`able`].)
pub(super) fn never(why: &str) -> bool {
    why.starts_with(NEVER)
}

/// What the driver's part says of it: how many pictures to a frame at the most, or why none.
pub(super) fn able(can: Map) -> Result<u32, String> {
    let number = |name| can.get(slot::GET_I32, name);
    if number(c"FrameGeneration.NeedsUpdatedDriver").is_some_and(|v| v != 0) {
        let least = [c"FrameGeneration.MinDriverVersionMajor", c"FrameGeneration.MinDriverVersionMinor"].map(|n| can.get(slot::GET_U32, n));
        return Err(format!("the driver is too old for it (at least {least:?})"));
    }
    if number(c"FrameGeneration.Available") != Some(1) {
        let without = arch() == Arch::AmpereTuring && !crate::mods::unlocker_loaded();
        return Err(none(without, super::mfg::needs_streamline(), number(c"FrameGeneration.FeatureInitResult")));
    }
    Ok(can.get(slot::GET_U32, c"DLSSG.MultiFrameCountMax").unwrap_or(1).clamp(1, MOST))
}

/// `without`: the card is of a series NVIDIA makes it for only from the next one on. (The driver says the same of that as of a file that is missing,
/// and a player with a whole one looked for what was broken.) `unlocker`: another maker's library for such a card is there, but was left out this time.
fn none(without: bool, unlocker: bool, why: Option<u32>) -> String {
    if without && unlocker {
        // (The pacing alone is not enough: Streamline is only there if DLSS was to make frames when the game began.)
        return "on this card it needs the MFG Unlocker, which works through Streamline only, and that has to be there from the start. Set Frame generation \
                pacing to auto or Streamline, Frame gen type to DLSS, have frame generation and the upscaler on, and start the game again"
            .into();
    }
    if without {
        return "it needs an RTX 40 or 50, and nothing is missing here. FSR's frame generation runs on this card".into();
    }
    format!("this card, driver or Windows has none, or nvngx_dlssg.dll is missing ({why:x?})")
}

/// What a feature is made for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct For {
    pub(super) size: [u32; 2],
    pub(super) format: DXGI_FORMAT,
    pub(super) render: [u32; 2],
}

/// Goes when the last list that used it has run: whoever records with it keeps it until then.
pub(super) struct Feature {
    handle: usize,
    params: usize,
    pub(super) of: For,
}

impl Drop for Feature {
    fn drop(&mut self) {
        let Some(ngx) = NGX.get() else { return };
        let _one = held(&ONE);
        // SAFETY: made by the library for us; no list uses it any more.
        unsafe {
            (ngx.release)(self.handle as *mut c_void);
            (ngx.destroy)(self.params as *mut Params);
        }
    }
}

impl Feature {
    /// `list` is open.
    pub(super) fn new(list: &ID3D12GraphicsCommandList7, of: For) -> Result<Feature, String> {
        let ngx = NGX.get().ok_or("the driver's part is not there")?;
        let _one = held(&ONE);
        let mut params = std::ptr::null_mut();
        // SAFETY: a place for the answer.
        let said = unsafe { (ngx.allocate)(&mut params) };
        if !well(said) || params.is_null() {
            return Err(format!("no parameters ({said:#x})"));
        }
        let map = Map(params);
        for (name, value) in [
            (c"CreationNodeMask", 1),
            (c"VisibilityNodeMask", 1),
            (c"Width", of.size[0]),
            (c"Height", of.size[1]),
            (c"DLSSG.BackbufferFormat", of.format.0 as u32),
            (c"DLSSG.InternalWidth", of.render[0]),
            (c"DLSSG.InternalHeight", of.render[1]),
            (c"DLSSG.DynamicResolution", 0),
        ] {
            map.u32(name, value);
        }
        super::mfg::try_unlock_loaded_providers();
        let mut handle = std::ptr::null_mut();
        // SAFETY: an open list of ours, the parameters just filled, a place for the answer.
        let said = unsafe { (ngx.create)(list.as_raw(), FEATURE, params, &mut handle) };
        // (The library may have come only now.)
        super::mfg::try_unlock_loaded_providers();
        if !well(said) || handle.is_null() {
            // SAFETY: made just now.
            unsafe { (ngx.destroy)(params) };
            return Err(refusal(of, said));
        }
        tracing::info!("frame generation: DLSS's is made for {of:?}");
        Ok(Feature { handle: handle as usize, params: params as usize, of })
    }
}

fn refusal(of: For, said: u32) -> String {
    if said == NOT_HERE { format!("{NEVER} ({said:#x})") } else { format!("{of:?} is refused ({said:#x})") }
}

#[cfg(test)]
#[test]
fn only_a_want_of_it_on_the_card_holds_for_every_picture() {
    let of = For { size: [1280, 720], format: DXGI_FORMAT(28), render: [856, 480] };
    assert!(never(&refusal(of, 0xbad0_0001)));
    assert!(!never(&refusal(of, 0xbad0_0005)) && !never("no parameters (0xbad00001)"));
}

#[cfg(test)]
#[test]
fn a_card_without_it_is_told_so_and_not_of_a_missing_file() {
    let older = none(true, false, Some(0xbad0_0001));
    assert!(older.contains("RTX 40") && older.contains("FSR") && !older.contains("dll"), "{older}");
    let with_the_mod = none(true, true, Some(0xbad0_0001));
    assert!(with_the_mod.contains("Frame generation pacing") && with_the_mod.contains("Streamline") && !with_the_mod.contains("RTX 40"), "{with_the_mod}");
    for unlocker in [false, true] {
        let other = none(false, unlocker, Some(0xbad0_0001));
        assert!(other.contains("nvngx_dlssg.dll") && other.contains("bad00001"), "{other}");
    }
}

/// What one frame's pictures are made of.
pub(super) struct Work<'a> {
    pub(super) feature: &'a Feature,
    /// The engine's picture without the interface, and where the generated ones go.
    pub(super) picture: &'a ID3D12Resource,
    pub(super) into: &'a [ID3D12Resource],
    pub(super) inputs: &'a Inputs,
    pub(super) view: &'a View,
    pub(super) earlier: &'a View,
    pub(super) reset: bool,
    /// The picture is made for a screen in HDR.
    pub(super) bright: bool,
    /// How the picture was turned after it was drawn ([`super::warp`]).
    pub(super) field: Option<&'a ID3D12Resource>,
}

impl Work<'_> {
    /// Records all of them.
    ///
    /// # Safety
    /// `list` is open; all textures lie for it as the library wants them (what it reads for shaders to read, what it writes for them to write), and
    /// live, as does the feature, until the list has run.
    pub(super) unsafe fn record(&self, list: &ID3D12GraphicsCommandList7) -> Result<(), String> {
        let ngx = NGX.get().ok_or("the driver's part is not there")?;
        let map = Map(self.feature.params as *mut Params);
        let (said, view) = (&self.inputs.said, self.view);
        let (to_clip, from_clip) = (single(&view.to_clip), single(&view.from_clip));
        let (to_earlier, from_earlier) = (single(&view.to(self.earlier)), single(&self.earlier.to(view)));
        let same: [[f32; 4]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| f32::from(u8::from(i == j))));
        let _one = held(&ONE);
        for (name, texture) in [(c"DLSSG.Backbuffer", self.picture), (c"DLSSG.MVecs", &self.inputs.copies.vectors), (c"DLSSG.Depth", &self.inputs.copies.depth)] {
            map.resource(name, texture.as_raw());
        }
        for name in [c"DLSSG.HUDLess", c"DLSSG.UI", c"DLSSG.UIAlpha", c"DLSSG.OutputReal", c"DLSSG.OutputDisableInterpolation"] {
            map.resource(name, std::ptr::null_mut());
        }
        map.resource(c"DLSSG.BidirectionalDistortionField", self.field.map_or(std::ptr::null_mut(), |f| f.as_raw()));
        for (name, matrix) in [
            (c"DLSSG.CameraViewToClip", &to_clip),
            (c"DLSSG.ClipToCameraView", &from_clip),
            (c"DLSSG.ClipToLensClip", &same),
            (c"DLSSG.ClipToPrevClip", &to_earlier),
            (c"DLSSG.PrevClipToClip", &from_earlier),
        ] {
            map.pointer(name, matrix.as_ptr().cast());
        }
        let or_one = |v: f32| if v == 0.0 { 1.0 } else { v };
        let [right, up, forward, at] = view.axes();
        for (name, value) in [
            // (On the screen: twice as much, and upwards.)
            (c"DLSSG.JitterOffsetX", 2.0 * said.jitter[0] / said.render[0].max(1) as f32),
            (c"DLSSG.JitterOffsetY", -2.0 * said.jitter[1] / said.render[1].max(1) as f32),
            (c"DLSSG.MvecScaleX", or_one(said.vectors_scale[0])),
            (c"DLSSG.MvecScaleY", or_one(said.vectors_scale[1])),
            (c"DLSSG.CameraPinholeOffsetX", 0.0),
            (c"DLSSG.CameraPinholeOffsetY", 0.0),
            (c"DLSSG.CameraPosX", at[0]),
            (c"DLSSG.CameraPosY", at[1]),
            (c"DLSSG.CameraPosZ", at[2]),
            (c"DLSSG.CameraUpX", up[0]),
            (c"DLSSG.CameraUpY", up[1]),
            (c"DLSSG.CameraUpZ", up[2]),
            (c"DLSSG.CameraRightX", right[0]),
            (c"DLSSG.CameraRightY", right[1]),
            (c"DLSSG.CameraRightZ", right[2]),
            (c"DLSSG.CameraFwdX", forward[0]),
            (c"DLSSG.CameraFwdY", forward[1]),
            (c"DLSSG.CameraFwdZ", forward[2]),
            (c"DLSSG.CameraNear", view.near),
            (c"DLSSG.CameraFar", view.far),
            (c"DLSSG.CameraFOV", view.fov),
            (c"DLSSG.CameraAspectRatio", view.aspect),
        ] {
            map.f32(name, value);
        }
        for (name, value) in [
            (c"DLSSG.MultiFrameCount", self.into.len() as u32),
            (c"DLSSG.ColorBuffersHDR", self.bright.into()),
            (c"DLSSG.DepthInverted", said.inverted.into()),
            (c"DLSSG.CameraMotionIncluded", 1),
            (c"DLSSG.NotRenderingGameFrames", 0),
            (c"DLSSG.OrthoProjection", 0),
            (c"DLSSG.MvecDilated", 0),
            (c"DLSSG.MvecJittered", said.vectors_jittered.into()),
            (c"DLSSG.MenuDetectionEnabled", 0),
            // (Not said, the library's log complains of it.)
            (c"DLSSG.BackbufferSubrectBaseX", 0),
            (c"DLSSG.BackbufferSubrectBaseY", 0),
            (c"DLSSG.BackbufferSubrectWidth", self.feature.of.size[0]),
            (c"DLSSG.BackbufferSubrectHeight", self.feature.of.size[1]),
            // (The engine's textures may be larger than what a frame uses.)
            (c"DLSSG.MVecsSubrectBaseX", 0),
            (c"DLSSG.MVecsSubrectBaseY", 0),
            (c"DLSSG.MVecsSubrectWidth", said.vectors_size[0]),
            (c"DLSSG.MVecsSubrectHeight", said.vectors_size[1]),
            (c"DLSSG.DepthSubrectBaseX", 0),
            (c"DLSSG.DepthSubrectBaseY", 0),
            (c"DLSSG.DepthSubrectWidth", said.render[0]),
            (c"DLSSG.DepthSubrectHeight", said.render[1]),
        ] {
            map.u32(name, value);
        }
        for (i, into) in self.into.iter().enumerate() {
            map.resource(c"DLSSG.OutputInterpolated", into.as_raw());
            map.u32(c"DLSSG.MultiFrameIndex", i as u32 + 1);
            map.u32(c"DLSSG.Reset", u32::from(self.reset && i == 0));
            // SAFETY: the caller's; the matrices live until the call returns.
            let went = unsafe { (ngx.evaluate)(list.as_raw(), self.feature.handle as *const c_void, map.0, std::ptr::null()) };
            if !well(went) {
                return Err(format!("the library refuses a picture ({went:#x})"));
            }
        }
        Ok(())
    }
}
