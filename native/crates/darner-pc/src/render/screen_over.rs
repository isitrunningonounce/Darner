//! Pictures on a window that Windows' desktop lays there: for a window whose own buffers somebody else holds, so that it can have no others.
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::DirectComposition::{IDCompositionDesktopDevice, IDCompositionTarget, IDCompositionVisual2};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{GUID, HRESULT, IUnknown, Interface, s, w};

use crate::d3d::err;

/// They lie there for as long as this lives.
pub(super) struct Over {
    device: IDCompositionDesktopDevice,
    target: IDCompositionTarget,
    _picture: IDCompositionVisual2,
}

// SAFETY: DirectComposition's objects may be used by any thread; here only whoever holds the screen's lock does.
unsafe impl Send for Over {}

/// (The library is asked for when it is needed: a system without it starts the game too.)
fn device() -> Result<IDCompositionDesktopDevice, String> {
    type Create = unsafe extern "system" fn(rendering: *mut std::ffi::c_void, of: *const GUID, to: *mut *mut std::ffi::c_void) -> HRESULT;
    // SAFETY: Windows' own library, which stays; its function as documented, without a device to draw with, as nothing is drawn by it.
    unsafe {
        let library = LoadLibraryExW(w!("dcomp.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(err("dcomp.dll"))?;
        let create: Create = std::mem::transmute(GetProcAddress(library, s!("DCompositionCreateDevice2")).ok_or("dcomp.dll without its function")?);
        let mut made = std::ptr::null_mut();
        create(std::ptr::null_mut(), &IDCompositionDesktopDevice::IID, &mut made).ok().map_err(err("the desktop's composition"))?;
        Ok(IDCompositionDesktopDevice::from_raw(made))
    }
}

impl Over {
    pub(super) fn new(window: usize, buffers: &IDXGISwapChain1) -> Result<Over, String> {
        let device = device()?;
        // SAFETY: a window of this process and objects that live.
        let made = unsafe {
            let target = device.CreateTargetForHwnd(HWND(window as *mut _), true).map_err(err("a place on the window"))?;
            let picture = device.CreateVisual().map_err(err("a picture on the window"))?;
            picture.SetContent(&buffers.cast::<IUnknown>().map_err(err("a picture on the window"))?).map_err(err("a picture on the window"))?;
            target.SetRoot(&picture).map_err(err("a picture on the window"))?;
            device.Commit().map_err(err("a picture on the window"))?;
            (target, picture)
        };
        Ok(Over { device, target: made.0, _picture: made.1 })
    }
}

impl Drop for Over {
    fn drop(&mut self) {
        // SAFETY: plain calls: the window shows its own buffers again, which it may have by then.
        let gone = unsafe { self.target.SetRoot(None).and_then(|()| self.device.Commit()) };
        if let Err(e) = gone {
            tracing::warn!("PC renderer: what lay on the window: {e}");
        }
    }
}
