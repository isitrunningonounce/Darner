//! HDR10 presentation (`DARNER_HDR=1`): queries the host display's HDR luminance
//! via `IDXGIOutput6::GetDesc1` for `XDisplayTryEnableHdrMode` and configures
//! the swap chain color space (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`).
//!
//! Ported from Darner (`host/hdr.rs`, GPL-3.0-or-later).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
    DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_OUTPUT_DESC1, IDXGIFactory1, IDXGIOutput6, IDXGISwapChain3,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
use windows::core::Interface;

static HDR_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Whether HDR10 output was opted in via `DARNER_HDR=1`.
pub fn hdr_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("DARNER_HDR").is_ok_and(|v| asked_on(&v))
            || std::env::var("DARNER_HDR").is_ok_and(|v| asked_on(&v))
    })
}

/// Whether a `DARNER_HDR` value asks for HDR10: `1`, the spaces around it
/// left out (a cmd line's `set DARNER_HDR=1 && ...` leaves `1 `, which kept
/// HDR off with nothing said), as `DARNER_HDR_PAPER_WHITE` is read.
fn asked_on(value: &str) -> bool {
    value.trim() == "1"
}

#[cfg(test)]
mod tests {
    #[test]
    fn paper_white_is_read_and_kept_in_range() {
        assert_eq!(super::parse_paper_white(None), 150.0);
        assert_eq!(super::parse_paper_white(Some(" 250 ")), 250.0);
        assert_eq!(super::parse_paper_white(Some("20")), 80.0);
        assert_eq!(super::parse_paper_white(Some("9000")), 500.0);
        assert_eq!(super::parse_paper_white(Some("x")), 150.0);
    }

    use super::asked_on;

    #[test]
    fn hdr_is_asked_for_by_1_with_spaces_around_it() {
        // `set DARNER_HDR=1 && darner.exe ...` in cmd leaves `1 `.
        for v in ["1", "1 ", " 1", "\t1\r\n"] {
            assert!(asked_on(v), "{v:?} asks for HDR");
        }
        for v in ["", "0", " 0 ", "10", "on"] {
            assert!(!asked_on(v), "{v:?} does not");
        }
    }
}

/// Whether the swap chain is currently presenting in HDR10 (PQ / BT.2020).
pub fn hdr_active() -> bool {
    HDR_ACTIVE.load(Ordering::Relaxed)
}

/// SDR UI paper white brightness in nits on an HDR10 output (`DARNER_HDR_PAPER_WHITE`, 80..=500, default 150).
/// Read again when F1 changes it (`darner_core::live`): Darner composites with it every frame.
pub fn paper_white() -> f32 {
    static NITS: darner_core::live::Live<f32> = darner_core::live::Live::new(|| {
        parse_paper_white(std::env::var("DARNER_HDR_PAPER_WHITE").ok().as_deref())
    });
    NITS.get()
}

fn parse_paper_white(text: Option<&str>) -> f32 {
    text.and_then(|s| s.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(150.0).clamp(80.0, 500.0)
}

/// A desktop rectangle (`left, top, right, bottom`), as `RECT` and
/// `DXGI_OUTPUT_DESC::DesktopCoordinates` give it.
pub(crate) type Rc = [i32; 4];

fn overlap(a: Rc, b: Rc) -> i64 {
    let w = i64::from(a[2].min(b[2])) - i64::from(a[0].max(b[0]));
    let h = i64::from(a[3].min(b[3])) - i64::from(a[1].max(b[1]));
    if w > 0 && h > 0 { w * h } else { 0 }
}

/// Which output holds the window: the one the window overlaps most (the
/// D3D12HDR sample's rule), the first on a tie; a window on none of them
/// takes the output whose centre is nearest. `None` when there are no outputs.
pub(crate) fn pick_output(window: Rc, outputs: &[Rc]) -> Option<usize> {
    let best = outputs
        .iter()
        .enumerate()
        .map(|(i, &o)| (i, overlap(window, o)))
        .fold(None::<(usize, i64)>, |best, (i, a)| match best {
            Some((_, ba)) if ba >= a => best,
            _ => Some((i, a)),
        })?;
    if best.1 > 0 {
        return Some(best.0);
    }
    let centre = |r: Rc| ((i64::from(r[0]) + i64::from(r[2])) / 2, (i64::from(r[1]) + i64::from(r[3])) / 2);
    let (wx, wy) = centre(window);
    outputs
        .iter()
        .enumerate()
        .min_by_key(|&(_, &o)| {
            let (x, y) = centre(o);
            (x - wx).pow(2) + (y - wy).pow(2)
        })
        .map(|(i, _)| i)
}

/// The window's luminance values `[min, max, max_full]` after the GDK
/// defaults stand in for what the OS leaves out, then the overrides.
/// `desc` is `(min, max, max_full)` as DXGI reports them.
pub(crate) fn resolve(desc: (f32, f32, f32), min_o: Option<f32>, max_o: Option<f32>, full_o: Option<f32>) -> [f32; 3] {
    let usable = |v: f32| v.is_finite() && v > 100.0;
    let mut max = if usable(desc.1) { desc.1 } else { DEFAULT_MAX_NITS };
    let mut full = if usable(desc.2) { desc.2 } else { max };
    let mut min = if desc.0.is_finite() && desc.0 > 0.0 { desc.0 } else { DEFAULT_MIN_NITS };
    if let Some(m) = max_o {
        max = m;
        full = full.min(m);
    }
    if let Some(f) = full_o {
        full = f;
    }
    if let Some(m) = min_o {
        min = m;
    }
    [min, max, full.min(max)]
}

/// Used when the output reports no usable luminance: the values this code
/// always fell back to (1000 nits peak, 0.001 black), unchanged.
const DEFAULT_MAX_NITS: f32 = 1000.0;
const DEFAULT_MIN_NITS: f32 = 0.001;

/// A numeric override, clamped to `lo..=hi`; unset or unparsable gives `None`.
fn override_nits(name: &str, lo: f32, hi: f32) -> Option<f32> {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|n| n.is_finite())
        .map(|n| n.clamp(lo, hi))
}

/// The game window, set when the swap chain is configured (`HWND` as an
/// integer); 0 until then.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// The values last read, for the log line on a change.
static LAST: Mutex<Option<Option<[f32; 3]>>> = Mutex::new(None);

fn window_rect() -> Rc {
    let hwnd = HWND(WINDOW.load(Ordering::Relaxed) as *mut core::ffi::c_void);
    let mut r = RECT::default();
    // SAFETY: a plain query; a stale or null handle makes it fail, and the
    // primary display's origin stands in then.
    if !hwnd.0.is_null() && unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
        [r.left, r.top, r.right, r.bottom]
    } else {
        [0, 0, 1, 1]
    }
}

/// The output desc of the display that holds the window, over every
/// adapter's outputs.
fn output_desc() -> Option<DXGI_OUTPUT_DESC1> {
    let window = window_rect();
    // SAFETY: DXGI enumeration; every interface is owned and released here.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut descs = Vec::new();
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            let mut o = 0;
            while let Ok(output) = adapter.EnumOutputs(o) {
                if let Some(d) = output.cast::<IDXGIOutput6>().ok().and_then(|o6| o6.GetDesc1().ok()) {
                    descs.push(d);
                }
                o += 1;
            }
            i += 1;
        }
        let rects: Vec<Rc> = descs
            .iter()
            .map(|d| {
                let r = d.DesktopCoordinates;
                [r.left, r.top, r.right, r.bottom]
            })
            .collect();
        pick_output(window, &rects).map(|i| descs[i])
    }
}

/// Reads the display values now and logs one line when they differ from the
/// last read.
fn read_display() -> Option<[f32; 3]> {
    let info = read_display_quiet();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *last != Some(info) {
        let first = last.is_none();
        *last = Some(info);
        match info {
            Some([min, max, full]) => tracing::info!(
                min_nits = min,
                max_nits = max,
                max_full_nits = full,
                first,
                "HDR display values (output holding the window)"
            ),
            None => tracing::warn!(first, "HDR display: not in HDR mode or not readable; SDR values"),
        }
    }
    info
}

fn read_display_quiet() -> Option<[f32; 3]> {
    let Some(d) = output_desc() else {
        tracing::warn!("HDR: could not query DXGI output; falling back to SDR");
        return None;
    };
    if d.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
        tracing::debug!(color_space = d.ColorSpace.0, "HDR: output is not in HDR mode");
        return None;
    }
    Some(resolve(
        (d.MinLuminance, d.MaxLuminance, d.MaxFullFrameLuminance),
        override_nits("DARNER_HDR_MIN_NITS", 0.0001, 10.0),
        override_nits("DARNER_HDR_MAX_NITS", 200.0, 10_000.0),
        override_nits("DARNER_HDR_FULL_FRAME_NITS", 100.0, 10_000.0),
    ))
}

/// Host display HDR luminance `[min, max, max_full]` in nits when
/// `DARNER_HDR=1` and the display holding the game window is in HDR mode.
/// Read afresh on every call (the title asks once or a few times, not per
/// frame), so a title that asks again after a display change gets the new
/// values; `watch` keeps our own copy and the log current in between.
pub fn display_info() -> Option<[f32; 3]> {
    if !hdr_enabled() {
        return None;
    }
    read_display()
}

/// Polls for a display change every half second on its own thread: the DXGI
/// factory no longer being current (mode, monitor or HDR switch) or the
/// window now on another monitor re-reads the values (one log line when they
/// change). The title already holds the values it was given at
/// `XDisplayTryEnableHdrMode`; nothing in the base can push new ones to it
/// mid-game, and the swap chain's colour space is left as configured (it
/// would need the present thread), so the re-read feeds the log and
/// `display_info` for a title that asks again.
fn watch(hwnd: HWND) {
    WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().name("hdr-watch".into()).spawn(|| {
        let mut factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok();
        let monitor_of = || {
            let hwnd = HWND(WINDOW.load(Ordering::Relaxed) as *mut core::ffi::c_void);
            // SAFETY: a plain query on a window handle.
            unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }.0 as isize
        };
        let mut monitor = monitor_of();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            // SAFETY: a plain query on an owned factory.
            let stale = factory.as_ref().is_none_or(|f| !unsafe { f.IsCurrent() }.as_bool());
            let now = monitor_of();
            if stale || now != monitor {
                monitor = now;
                factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok();
                read_display();
            }
        }
    });
}

#[cfg(test)]
mod select_tests {
    use super::{pick_output, resolve};

    const A: [i32; 4] = [0, 0, 1920, 1080];
    const B: [i32; 4] = [1920, 0, 3840, 1080];

    #[test]
    fn greatest_overlap_wins() {
        assert_eq!(pick_output([100, 100, 1000, 900], &[A, B]), Some(0));
        assert_eq!(pick_output([1500, 100, 2900, 900], &[A, B]), Some(1)); // 420 px on A, 980 on B
        assert_eq!(pick_output([1500, 100, 2300, 900], &[A, B]), Some(0)); // 420 on A, 380 on B
    }

    #[test]
    fn tie_takes_the_first_and_a_window_on_none_the_nearest() {
        assert_eq!(pick_output([1420, 0, 2420, 1080], &[A, B]), Some(0));
        assert_eq!(pick_output([4000, 0, 4100, 100], &[A, B]), Some(1));
        assert_eq!(pick_output([-500, 0, -400, 100], &[A, B]), Some(0));
        assert_eq!(pick_output(A, &[]), None);
    }

    #[test]
    fn origin_stand_in_picks_the_primary() {
        assert_eq!(pick_output([0, 0, 1, 1], &[B, A]), Some(1));
    }

    #[test]
    fn defaults_fill_what_the_os_leaves_out() {
        assert_eq!(resolve((0.0, 0.0, 0.0), None, None, None), [0.001, 1000.0, 1000.0]);
        assert_eq!(resolve((0.01, 800.0, 400.0), None, None, None), [0.01, 800.0, 400.0]);
        assert_eq!(resolve((0.01, 800.0, 0.0), None, None, None), [0.01, 800.0, 800.0]);
        assert_eq!(resolve((f32::NAN, f32::NAN, 50.0), None, None, None)[1], 1000.0);
    }

    #[test]
    fn overrides_win() {
        assert_eq!(resolve((0.01, 800.0, 400.0), Some(0.05), Some(600.0), None), [0.05, 600.0, 400.0]);
        assert_eq!(resolve((0.01, 800.0, 700.0), None, Some(600.0), None), [0.01, 600.0, 600.0]);
        assert_eq!(resolve((0.01, 800.0, 400.0), None, None, Some(500.0)), [0.01, 800.0, 500.0]);
        assert_eq!(resolve((0.01, 800.0, 400.0), None, None, Some(900.0)), [0.01, 800.0, 800.0]);
    }
}

/// Configures the swap chain color space for HDR10 when `DARNER_HDR=1` is active
/// and the back buffer is 10-bit (`DXGI_FORMAT_R10G10B10A2_UNORM`).
pub(crate) fn apply_swap_chain(swap_chain: &IDXGISwapChain3, format: DXGI_FORMAT) {
    // SAFETY: a plain query on the swap chain.
    if hdr_enabled()
        && let Ok(desc) = unsafe { swap_chain.GetDesc() }
    {
        watch(desc.OutputWindow);
    }
    let want_hdr = display_info().is_some() && format == DXGI_FORMAT_R10G10B10A2_UNORM;
    let cs = if want_hdr {
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
    } else {
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
    };
    let ok = unsafe { swap_chain.SetColorSpace1(cs) }.is_ok();
    HDR_ACTIVE.store(want_hdr && ok, Ordering::Relaxed);
    if want_hdr {
        if ok {
            tracing::info!("swap chain: HDR10 (DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) active");
        } else {
            tracing::warn!("swap chain: SetColorSpace1(HDR10) failed; presenting SDR");
        }
    }
}
