//! The picture for a screen in HDR (`docs/PC_RENDER.md`, "HDR").
//!
//! The engine asks once, as it starts, whether its picture goes out in high dynamic range, and how dark and bright the screen gets. It is told so if
//! the player wants it (`hdr`) and Windows has HDR on for the screen the window is on; Windows' own switch is only read. From then on the window's
//! buffers have ten bits a colour in PQ over BT.2020, for as long as the program runs: what the engine makes for an ordinary screen is brought there by
//! the present's shader. From Darner's `hdr.rs` (GPL-3.0-or-later).
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

use crate::system::window;

static WANTED: AtomicBool = AtomicBool::new(false);
/// What the engine was told: the screen's darkest, its brightest, and that all over, in nits; none: an ordinary screen.
static TOLD: OnceLock<Option<[f32; 3]>> = OnceLock::new();

/// What the player wants. It counts if it comes before the engine asks.
pub(crate) fn set(on: bool) {
    WANTED.store(on, Relaxed);
}

/// The engine asks. The first answer stays.
pub(crate) fn asked() -> Option<[f32; 3]> {
    *TOLD.get_or_init(|| {
        if !WANTED.load(Relaxed) {
            tracing::info!("HDR: off (the setting `hdr`)");
            return None;
        }
        match its_screen().and_then(|screen| range(&screen)) {
            Ok(all) => {
                let [least, most, whole] = all;
                tracing::info!("HDR: on; the screen goes from {least} to {most} nits, {whole} all over");
                Some(all)
            }
            Err(why) => {
                tracing::warn!("HDR: the picture stays an ordinary one: {why}");
                None
            }
        }
    })
}

fn told() -> Option<[f32; 3]> {
    TOLD.get().copied().flatten()
}

/// Whether the window shows it.
pub(crate) fn on() -> bool {
    told().is_some()
}

/// The format of the window's buffers for a picture of `format`.
pub(super) fn buffers(format: DXGI_FORMAT) -> DXGI_FORMAT {
    if told().is_some() { DXGI_FORMAT_R10G10B10A2_UNORM } else { format }
}

/// Tells Windows what is in the window's new buffers. How bright white is there that nobody made for such a screen (nits); 0: they are ordinary ones.
pub(super) fn dress(swap: &IDXGISwapChain3) -> f32 {
    let Some(range) = told() else { return 0.0 };
    // SAFETY: plain calls on the window's buffers; the description lives for the call.
    unsafe {
        if let Err(e) = swap.SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) {
            tracing::warn!("HDR: the window does not take its colours: {e}; they will look wrong until `hdr` is off");
            return 0.0;
        }
        let of = metadata(range);
        let bytes = std::slice::from_raw_parts((&raw const of).cast::<u8>(), size_of_val(&of));
        // (Without it the screen goes by what it is itself.)
        if let Err(e) = swap.cast::<IDXGISwapChain4>().and_then(|swap| swap.SetHDRMetaData(DXGI_HDR_METADATA_TYPE_HDR10, Some(bytes))) {
            tracing::warn!("HDR: Windows is not told how bright the picture gets: {e}");
        }
    }
    let white = white();
    tracing::info!("HDR: the window shows HDR10 (PQ, BT.2020), white of the interface at {white} nits");
    white
}

fn metadata([least, most, whole]: [f32; 3]) -> DXGI_HDR_METADATA_HDR10 {
    // BT.2020's colours, in parts of 50000.
    DXGI_HDR_METADATA_HDR10 {
        RedPrimary: [35400, 14600],
        GreenPrimary: [8500, 39850],
        BluePrimary: [6550, 2300],
        WhitePoint: [15635, 16450],
        // Whole nits, but the darkest in parts of 10000.
        MaxMasteringLuminance: most.round() as u32,
        MinMasteringLuminance: (least * 10_000.0).round() as u32,
        MaxContentLightLevel: most.round() as u16,
        MaxFrameAverageLightLevel: whole.round() as u16,
    }
}

/// How bright the interface's white is since the player changed it in the menu, the bits of it; 0: as it was at the start.
static WHITE: AtomicU32 = AtomicU32::new(0);

/// How bright the interface's white is from the next present on. (The game's world stays as it is: the engine makes it for the screen.)
pub(crate) fn set_white(value: &str) {
    if let Some(white) = as_white(value) {
        WHITE.store(white.to_bits(), Relaxed);
    }
}

fn as_white(value: &str) -> Option<f32> {
    nits(Some(value), 80.0, 500.0)
}

/// `DARNER_HDR_PAPER_WHITE`: how bright the interface's white is, 80 to 500 nits.
pub(super) fn white() -> f32 {
    static AT_FIRST: OnceLock<f32> = OnceLock::new();
    match WHITE.load(Relaxed) {
        0 => *AT_FIRST.get_or_init(|| std::env::var("DARNER_HDR_PAPER_WHITE").ok().as_deref().and_then(as_white).unwrap_or(150.0)),
        bits => f32::from_bits(bits),
    }
}

fn nits(text: Option<&str>, least: f32, most: f32) -> Option<f32> {
    text?.trim().parse::<f32>().ok().filter(|n| n.is_finite()).map(|n| n.clamp(least, most))
}

/// What the engine is told of a screen, if that is in HDR.
fn range(screen: &DXGI_OUTPUT_DESC1) -> Result<[f32; 3], String> {
    if screen.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
        return Err(format!("HDR is not on in Windows for the screen the window is on (its colours are of kind {})", screen.ColorSpace.0));
    }
    let said = |name: &str, least, most| nits(std::env::var(name).ok().as_deref(), least, most);
    let wish = [said("DARNER_HDR_MIN_NITS", 0.0001, 10.0), said("DARNER_HDR_MAX_NITS", 200.0, 10_000.0)];
    Ok(usable([screen.MinLuminance, screen.MaxLuminance, screen.MaxFullFrameLuminance], wish))
}

/// Some screens leave these out, or say what cannot be: 0.001 and 1000 nits stand for that. `wish`: the darkest and the brightest, as the player has them.
fn usable([least, most, whole]: [f32; 3], wish: [Option<f32>; 2]) -> [f32; 3] {
    let bright = |v: f32| (v.is_finite() && v > 100.0).then_some(v.min(10_000.0));
    let its = bright(most).unwrap_or(1000.0);
    let most = wish[1].unwrap_or(its);
    let least = wish[0].unwrap_or(if least.is_finite() && least > 0.0 { least.min(1.0) } else { 0.001 });
    [least, most, bright(whole).unwrap_or(its).min(most)]
}

type Place = [i32; 4];

fn place(r: RECT) -> Place {
    [r.left, r.top, r.right, r.bottom]
}

/// The screen with most of the window; before there is one, the screen where it will be.
fn its_screen() -> Result<DXGI_OUTPUT_DESC1, String> {
    let first = crate::system::screens::first().map(|s| s.all);
    let mut at = first.unwrap_or(windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 1, bottom: 1 });
    if let Some(window) = window::handle() {
        let mut its = at;
        // SAFETY: a plain question; Windows takes any number for a window.
        if unsafe { GetWindowRect(HWND(window as *mut _).0, &mut its) } != 0 {
            at = its;
        }
    }
    let mut all = Vec::new();
    // SAFETY: plain questions about what is plugged in.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| format!("Windows does not name its screens: {e}"))?;
        for card in (0..).map_while(|i| factory.EnumAdapters1(i).ok()) {
            for screen in (0..).map_while(|i| card.EnumOutputs(i).ok()) {
                all.extend(screen.cast::<IDXGIOutput6>().and_then(|screen| screen.GetDesc1()).ok());
            }
        }
    }
    let places: Vec<_> = all.iter().map(|screen| place(screen.DesktopCoordinates)).collect();
    pick([at.left, at.top, at.right, at.bottom], &places).map(|i| all[i]).ok_or_else(|| "Windows names no screen".into())
}

/// Which screen has most of the window, the first of equals; of a window on none, the one whose middle is nearest.
fn pick(window: Place, screens: &[Place]) -> Option<usize> {
    let shared = |s: &Place| {
        let [w, h] = [0, 1].map(|i| i64::from(window[i + 2].min(s[i + 2])) - i64::from(window[i].max(s[i])));
        w.max(0) * h.max(0)
    };
    // (Twice the middle.)
    let middle = |r: &Place| [0, 1].map(|i| i64::from(r[i]) + i64::from(r[i + 2]));
    let far = |s: &Place| {
        let ([x, y], [a, b]) = (middle(&window), middle(s));
        (x - a).pow(2) + (y - b).pow(2)
    };
    (0..screens.len()).min_by_key(|&i| match shared(&screens[i]) {
        0 => (0, far(&screens[i])),
        n => (-n, 0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_on_the_screen_that_has_most_of_it() {
        const A: Place = [0, 0, 1920, 1080];
        const B: Place = [1920, 0, 3840, 1080];
        let on = |window| pick(window, &[A, B]);
        assert_eq!([[100, 100, 1000, 900], [1500, 100, 2900, 900], [1500, 100, 2300, 900]].map(on), [Some(0), Some(1), Some(0)]);
        // As much on either; on none.
        assert_eq!([[1420, 0, 2420, 1080], [4000, 0, 4100, 100], [-500, 0, -400, 100]].map(on), [Some(0), Some(1), Some(0)]);
        // Before there is a window: the first screen, wherever it stands in the list.
        assert_eq!((pick([0, 0, 1, 1], &[B, A]), pick(A, &[])), (Some(1), None));
    }

    #[test]
    fn the_interfaces_white_keeps_within_its_bounds() {
        assert_eq!(["80", " 300 ", "20", "9000", "bright", ""].map(as_white), [Some(80.0), Some(300.0), Some(80.0), Some(500.0), None, None]);
    }

    #[test]
    fn a_screen_that_says_nothing_usable_gets_usual_values() {
        assert_eq!(usable([0.0; 3], [None; 2]), [0.001, 1000.0, 1000.0]);
        assert_eq!(usable([0.01, 800.0, 400.0], [None; 2]), [0.01, 800.0, 400.0]);
        assert_eq!(usable([0.01, 800.0, 0.0], [None; 2]), [0.01, 800.0, 800.0]);
        assert_eq!(usable([f32::NAN, f32::INFINITY, 50.0], [None; 2]), [0.001, 1000.0, 1000.0]);
        assert_eq!(usable([0.01, 800.0, 700.0], [None, Some(600.0)]), [0.01, 600.0, 600.0]);
        assert_eq!(usable([0.01, 800.0, 700.0], [Some(0.0005), None]), [0.0005, 800.0, 700.0]);
    }

    #[test]
    fn only_a_screen_in_hdr_counts() {
        let mut screen = DXGI_OUTPUT_DESC1 { MaxLuminance: 800.0, MaxFullFrameLuminance: 400.0, MinLuminance: 0.01, ..Default::default() };
        assert!(range(&screen).unwrap_err().contains("not on in Windows"));
        screen.ColorSpace = DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
        assert!(range(&screen).is_ok());
    }

    #[test]
    fn windows_is_told_in_its_own_units() {
        let of = metadata([0.005, 1000.0, 400.0]);
        assert_eq!((of.MaxMasteringLuminance, of.MinMasteringLuminance, of.MaxContentLightLevel, of.MaxFrameAverageLightLevel), (1000, 50, 1000, 400));
        assert_eq!((of.RedPrimary, of.WhitePoint), ([35400, 14600], [15635, 16450]));
    }

    #[test]
    fn a_number_of_nits_is_kept_in_its_range() {
        let of = |text| nits(text, 80.0, 500.0);
        assert_eq!([None, Some("x"), Some(" 250 "), Some("20"), Some("9000")].map(of), [None, None, Some(250.0), Some(80.0), Some(500.0)]);
    }

    /// (Nothing in the tests turns it on.)
    #[test]
    fn without_the_setting_everything_is_as_it_was() {
        assert_eq!(asked(), None);
        assert_eq!(buffers(DXGI_FORMAT_R8G8B8A8_UNORM), DXGI_FORMAT_R8G8B8A8_UNORM);
    }
}
