//! The display and what the system shell does for a title: HDR mode, screen
//! timeout deferrals, launching URIs, screenshots.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{c_char, c_void};

use super::xgameruntime::{
    Guid, HRESULT, Interface, Methods, NOT_SUPPORTED, Object, add_ref, missing, put, text,
};

/// HDR mode; asked for with this interface id since 2020.
pub const HDR_PROVIDER: Guid = Guid::new(
    0x03f0_fe74,
    0xfdd9,
    0x4e5c,
    [0xb6, 0x30, 0xf9, 0x33, 0x9c, 0x47, 0xac, 0xc5],
);
pub const HDR_IID: Guid = Guid::new(
    0x35f0_7670,
    0x706e,
    0x4bfb,
    [0x94, 0x76, 0x09, 0x07, 0x98, 0xc5, 0xeb, 0xf3],
);
/// Launching URIs and screen timeout deferrals; the interface id is the
/// provider's.
pub const SHELL: Guid = Guid::new(
    0x1b33_9674,
    0x328d,
    0x4283,
    [0xa2, 0x00, 0x31, 0x71, 0xf1, 0x8d, 0x36, 0x39],
);
/// Screenshots and clips.
pub const CAPTURE_PROVIDER: Guid = Guid::new(
    0xa4f1_aee2,
    0x4bf1,
    0x4485,
    [0xb0, 0x08, 0xa7, 0xc2, 0x6d, 0x52, 0xac, 0x27],
);
/// As the title (2026) asks for it; it calls 0x28 (take a
/// screenshot) with the public API's arguments.
pub const CAPTURE_IID_2026: Guid = Guid::new(
    0x22e6_72d7,
    0xb4e3,
    0x406c,
    [0xbd, 0x50, 0x8f, 0x0d, 0x25, 0x23, 0x6f, 0x9e],
);

pub static HDR_OBJECT: Object = Object::new("hdr", &HDR_VTABLE);
pub static SHELL_OBJECT: Object = Object::new("shell", &SHELL_VTABLE);
pub static CAPTURE_OBJECT: Object = Object::new("capture", &CAPTURE_VTABLE);

pub const INTERFACES: &[Interface] = &[
    (HDR_PROVIDER, HDR_IID, &HDR_OBJECT),
    (SHELL, SHELL, &SHELL_OBJECT),
    (CAPTURE_PROVIDER, CAPTURE_IID_2026, &CAPTURE_OBJECT),
];

type This = *const Object;

/// 1: enabled (HDR10 when `DARNER_HDR=1` and the display is in HDR), 2: disabled (SDR).
extern "system" fn try_enable_hdr(_: This, preference: u32, info: *mut c_void) -> u32 {
    if let Some([min, max, max_full]) = darner_gpu::hdr::display_info() {
        if !info.is_null() {
            // XDisplayHdrModeInfo: { f32 minToneMapLuminance, maxToneMapLuminance, maxFullFrameToneMapLuminance }
            // SAFETY: title-provided out struct of 3 f32s.
            unsafe {
                let out = info.cast::<[f32; 3]>();
                out.write([min, max, max_full]);
            }
        }
        tracing::info!(preference, min, max, max_full, "HDR mode: enabled (HDR10)");
        return 1;
    }
    if !info.is_null() {
        // SAFETY: title-provided out struct of 3 f32s.
        unsafe { info.cast::<[f32; 3]>().write(SDR_RANGE) };
    }
    tracing::debug!(preference, "HDR mode: disabled (SDR presentation)");
    2
}

/// An SDR display's range as `[min, max, max_full_frame]` nits, chosen rather
/// than measured: 0 to 100 nits (zeros would leave a title's tone mapping
/// dividing by zero). Written to the title's `XDisplayHdrModeInfo` when HDR
/// is declined, as the old engine did.
const SDR_RANGE: [f32; 3] = [0.0, 100.0, 100.0];

/// Nothing launches URIs for the title: no store, browser or console app
/// exists here, and the console's are online services.
extern "system" fn launch_uri(_: This, _user: *const c_void, uri: *const c_char) -> HRESULT {
    tracing::debug!(uri = text(uri).unwrap_or_default(), "URI: not launched");
    NOT_SUPPORTED
}

/// A deferral keeps the host display on, as on the console, through a
/// power request; the handle is that request.
extern "system" fn acquire_deferral(_: This, out: *mut *mut c_void) -> HRESULT {
    use windows_sys::Win32::System::Power::{
        PowerCreateRequest, PowerRequestDisplayRequired, PowerSetRequest,
    };
    use windows_sys::Win32::System::Threading::{
        POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT,
    };
    if out.is_null() {
        return super::xasync::E_INVALIDARG;
    }
    let mut reason: Vec<u16> = "Title display deferral\0".encode_utf16().collect();
    let mut context = REASON_CONTEXT {
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        ..Default::default()
    };
    context.Reason.SimpleReasonString = reason.as_mut_ptr();
    // SAFETY: a valid context; the string is copied by the call.
    let request = unsafe { PowerCreateRequest(&context) };
    if request as isize == -1 {
        return last_error();
    }
    // SAFETY: the request we just created.
    if unsafe { PowerSetRequest(request, PowerRequestDisplayRequired) } == 0 {
        let hr = last_error();
        // SAFETY: as above; not handed out.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(request) };
        return hr;
    }
    put(out, request)
}

extern "system" fn close_deferral(_: This, handle: *mut c_void) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Power::{PowerClearRequest, PowerRequestDisplayRequired};
    if !handle.is_null() {
        // SAFETY: a request from `acquire_deferral`.
        unsafe {
            PowerClearRequest(handle, PowerRequestDisplayRequired);
            CloseHandle(handle);
        }
    }
}

fn last_error() -> HRESULT {
    // SAFETY: no preconditions.
    let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
    (0x8007_0000 | (code & 0xffff)) as i32
}

/// `XAppCaptureTakeScreenshotResult`: the shot's local id and its formats (`SDR = 1`).
#[repr(C)]
struct ShotResult {
    local_id: [c_char; 250],
    formats: u16,
}

/// The folder screenshots go to (`DARNER_SCREENSHOT_DIR`, F1 > Display and info >
/// Screenshots, read at each shot): `screenshots` in the Darner folder by default,
/// `pictures` the user's Pictures\Darner, `captures` Videos\Captures (where Game Bar
/// keeps its own), or any other value as a folder.
fn shot_folder() -> Option<std::path::PathBuf> {
    folder_for(
        std::env::var("DARNER_SCREENSHOT_DIR").ok().as_deref(),
        std::env::var_os("USERPROFILE").map(std::path::PathBuf::from),
        darner_core::folders::home(),
    )
}

fn folder_for(
    set: Option<&str>,
    profile: Option<std::path::PathBuf>,
    home: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    match set.map(str::trim).unwrap_or_default() {
        "" | "darner" => home.map(|h| h.join("screenshots")),
        "pictures" => profile.map(|p| p.join("Pictures").join("Darner")),
        "captures" => profile.map(|p| p.join("Videos").join("Captures")),
        path => Some(std::path::PathBuf::from(path)),
    }
}

/// A file name for a shot of `title` (the title's own name, else `Darner`) taken at local time
/// `stamp` (`2026-12-17 16-35-12`): `<title>_2026-12-17_16-35-12.png`, with `_<n>` after it for
/// a second shot in the same second.
fn shot_name(title: &str, stamp: &str, n: u32) -> String {
    let stamp = stamp.replace(' ', "_");
    if n == 0 { format!("{title}_{stamp}.png") } else { format!("{title}_{stamp}_{n}.png") }
}

/// A screenshot now (the title's photo studio, or the screenshot key / pad action): the next frame
/// the host presents is saved as a PNG in [`shot_folder`] (an HDR frame tone mapped to SDR, as
/// `darner_gpu`'s screenshot does); the file's name, or `None` when there is no folder for it.
pub fn take_now() -> Option<String> {
    let Some(folder) = shot_folder() else {
        tracing::warn!("screenshot: not taken, no Darner folder");
        return None;
    };
    if let Err(e) = std::fs::create_dir_all(&folder) {
        tracing::warn!(folder = %folder.display(), error = %e, "screenshot: not taken, its folder could not be made");
        return None;
    }
    let stamp = crate::save_share::stamp();
    let title = crate::modules::icon::title_display_name().unwrap_or_else(|| "Darner".to_owned());
    let (name, path) = (0..1000)
        .map(|n| shot_name(&title, &stamp, n))
        .map(|name| {
            let path = folder.join(&name);
            (name, path)
        })
        .find(|(_, path)| !path.exists() && !darner_gpu::screenshot_pending(path))?;
    tracing::info!(path = %path.display(), "screenshot: the next frame is saved");
    darner_gpu::request_screenshot(path);
    Some(name)
}

/// The title's screenshot (its photo studio's save): the next frame the host presents is saved as
/// a PNG in [`shot_folder`] (`darner_gpu::request_screenshot`), and the call succeeds with the
/// file's name as the shot's local id. The title asks nothing more of the shot through this
/// interface (no stream of its bytes).
/// shortcut: the frame after the call, as `darner_gpu`'s screenshot notes, and an SDR PNG only.
extern "system" fn take_screenshot(_: This, _user: *const c_void, result: *mut c_void) -> HRESULT {
    let Some(name) = take_now() else {
        return NOT_SUPPORTED;
    };
    if !result.is_null() {
        let mut out = ShotResult { local_id: [0; 250], formats: 1 };
        for (to, from) in out.local_id.iter_mut().zip(name.bytes().take(249)) {
            *to = from as c_char;
        }
        // SAFETY: the title's result, an `XAppCaptureTakeScreenshotResult` by the API's contract.
        unsafe { result.cast::<ShotResult>().write_unaligned(out) };
    }
    0
}

static HDR_VTABLE: Methods<5> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),
    try_enable_hdr as *const (), // 0x20
]);

static SHELL_VTABLE: Methods<6> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    launch_uri as *const (),       // 0x18
    acquire_deferral as *const (), // 0x20
    close_deferral as *const (),   // 0x28
]);

static CAPTURE_VTABLE: Methods<6> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),    // 0x18 diagnostic screenshot
    missing::<4> as *const (),    // 0x20 diagnostic clip
    take_screenshot as *const (), // 0x28
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shot_result_matches_the_api_layout() {
        // `char localId[250]` then a `uint16_t` format flag at 250.
        assert_eq!(std::mem::size_of::<ShotResult>(), 252);
        assert_eq!(std::mem::offset_of!(ShotResult, formats), 250);
        assert_eq!(shot_name("Darner", "2026-12-17 16-35-12", 0), "Darner_2026-12-17_16-35-12.png");
        assert_eq!(shot_name("Darner", "2026-12-17 16-35-12", 2), "Darner_2026-12-17_16-35-12_2.png");
        let (p, h) = (Some("C:\\Users\\x".into()), Some(std::path::PathBuf::from("D:\\darner")));
        assert_eq!(folder_for(None, p.clone(), h.clone()), Some("D:\\darner\\screenshots".into()));
        assert_eq!(folder_for(Some("pictures"), p.clone(), h.clone()), Some("C:\\Users\\x\\Pictures\\Darner".into()));
        assert_eq!(folder_for(Some("captures"), p.clone(), h.clone()), Some("C:\\Users\\x\\Videos\\Captures".into()));
        assert_eq!(folder_for(Some(" E:\\shots "), p, h), Some("E:\\shots".into()));
    }
}

#[cfg(test)]
mod sdr_tests {
    use super::*;

    #[test]
    fn declined_hdr_writes_the_sdr_range() {
        if darner_gpu::hdr::display_info().is_some() {
            return; // DARNER_HDR=1 on an HDR display: the other branch.
        }
        let mut out = [-1.0f32; 3];
        let r = try_enable_hdr(std::ptr::null(), 1, out.as_mut_ptr().cast());
        assert_eq!(r, 2);
        assert_eq!(out, [0.0, 100.0, 100.0]);
        assert_eq!(try_enable_hdr(std::ptr::null(), 1, std::ptr::null_mut()), 2);
    }
}
