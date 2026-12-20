//! A title bar that follows the Windows dark/light system theme.
//!
//! `DARNER_DARK_TITLE`: unset or `auto` follows the system theme, `1` is always
//! dark, `0` leaves the window alone. Ported from Darner (`theme.rs`, GPL-3.0-or-later).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Auto,
    Dark,
    Off,
}

impl Mode {
    fn parse(text: Option<&str>) -> Mode {
        match text.map(str::trim) {
            Some("1") => Mode::Dark,
            Some("0") => Mode::Off,
            _ => Mode::Auto,
        }
    }
}

fn wants_dark(mode: Mode, apps_use_light_theme: Option<u32>) -> Option<bool> {
    match mode {
        Mode::Off => None,
        Mode::Dark => Some(true),
        Mode::Auto => Some(apps_use_light_theme == Some(0)),
    }
}

/// Whether a window's own colours (not only its title bar) should be dark: `DARNER_DARK_TITLE=1`
/// is always dark, otherwise dark exactly when the system's app theme is. `0` only leaves the
/// title bar alone ([`wants_dark`]); the colours still follow the system.
pub fn palette_is_dark(setting: Option<&str>, apps_use_light_theme: Option<u32>) -> bool {
    let mode = match Mode::parse(setting) {
        Mode::Off => Mode::Auto,
        mode => mode,
    };
    wants_dark(mode, apps_use_light_theme) == Some(true)
}

#[cfg(windows)]
pub(crate) use imp::{apply, apply_for_setting, reapply};
#[cfg(windows)]
pub use imp::{is_setting_change, set_title_dark, system_is_dark};

#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    use windows_sys::core::w;

    fn apps_use_light_theme() -> Option<u32> {
        let mut value = 0u32;
        let mut size = 4u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                std::ptr::addr_of_mut!(value).cast(),
                &mut size,
            )
        };
        (status == 0).then_some(value)
    }

    /// Whether the window's colours should be dark now ([`palette_is_dark`]), read from
    /// `DARNER_DARK_TITLE` and the user's `AppsUseLightTheme`.
    pub fn system_is_dark() -> bool {
        let setting = std::env::var("DARNER_DARK_TITLE").ok();
        palette_is_dark(setting.as_deref(), apps_use_light_theme())
    }

    pub(crate) fn apply(hwnd: HWND) {
        let setting = std::env::var("DARNER_DARK_TITLE")
            .or_else(|_| std::env::var("DARNER_DARK_TITLE"))
            .ok();
        let Some(dark) = wants_dark(Mode::parse(setting.as_deref()), apps_use_light_theme()) else {
            return;
        };
        // SAFETY: the caller's window.
        unsafe { set_title_dark(hwnd, dark) };
    }

    /// F1 changed DARK TITLE BAR: the game window's title bar follows at once
    /// (Off gives it back the light one Windows draws).
    pub(crate) fn reapply() {
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;
        let setting = std::env::var("DARNER_DARK_TITLE").ok();
        let dark = wants_dark(Mode::parse(setting.as_deref()), apps_use_light_theme()).unwrap_or(false);
        // SAFETY: plain queries; the menu is open in the game's window, which is in front.
        unsafe {
            let hwnd = wm::GetForegroundWindow();
            let mut pid = 0u32;
            wm::GetWindowThreadProcessId(hwnd, &mut pid);
            if !hwnd.is_null() && pid == GetCurrentProcessId() {
                set_title_dark(hwnd, dark);
            }
        }
    }

    /// Sets `hwnd`'s title bar dark or light and has it redrawn.
    ///
    /// # Safety
    /// `hwnd` is a window of this process.
    pub unsafe fn set_title_dark(hwnd: HWND, dark: bool) {
        let value = i32::from(dark);
        let ok = unsafe {
            let set = |attribute: u32| {
                DwmSetWindowAttribute(hwnd, attribute, std::ptr::addr_of!(value).cast(), 4) >= 0
            };
            set(DWMWA_USE_IMMERSIVE_DARK_MODE as u32) || set(19)
        };
        if !ok {
            return;
        }
        unsafe {
            wm::SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                wm::SWP_FRAMECHANGED
                    | wm::SWP_NOMOVE
                    | wm::SWP_NOSIZE
                    | wm::SWP_NOZORDER
                    | wm::SWP_NOACTIVATE,
            );
        }
        tracing::debug!(dark, "title bar theme applied");
    }

    /// Whether a `WM_SETTINGCHANGE` with this `lparam` is the system's colour theme changing.
    ///
    /// # Safety
    /// `lparam` is the `lParam` of a `WM_SETTINGCHANGE`: 0 or a NUL-ended UTF-16 string.
    pub unsafe fn is_setting_change(lparam: LPARAM) -> bool {
        if lparam == 0 {
            return false;
        }
        let ptr = lparam as *const u16;
        let mut len = 0usize;
        unsafe {
            while len < 64 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            slice.iter().copied().eq("ImmersiveColorSet".encode_utf16())
        }
    }

    pub(crate) fn apply_for_setting(hwnd: HWND, lparam: LPARAM) {
        // SAFETY: `lparam` comes from a `WM_SETTINGCHANGE`, as this function's caller says.
        if unsafe { is_setting_change(lparam) } {
            apply(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_follows_the_system_unless_forced() {
        assert!(palette_is_dark(None, Some(0)));
        assert!(!palette_is_dark(None, Some(1)));
        assert!(!palette_is_dark(Some("auto"), None));
        assert!(palette_is_dark(Some("1"), Some(1)));
        // `0` leaves only the title bar alone; the colours still follow the system
        assert_eq!(wants_dark(Mode::parse(Some("0")), Some(0)), None);
        assert!(palette_is_dark(Some("0"), Some(0)));
        assert!(!palette_is_dark(Some("0"), Some(1)));
    }
}
