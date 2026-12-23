//! What Darner's stats panel (F3, `dstats.rs`) is drawn with, as in Darner (its
//! `host/font.rs`): a canvas of Windows' own text drawing (GDI, anti-aliased:
//! Segoe UI for headings, Consolas where columns must line up), each text with a drop shadow,
//! its pixels given to the overlay as RGBA (`super::Painter`), which blends them over the
//! picture in the swap chain's format. Also the measures every box is
//! scaled by, the colours they share, and the old 5x7 dot letters ([`glyph`]), which still
//! say which characters a save's name is shown with.

// Darner's settings menu (F1) draws with the rest of these (its port is the next milestone).
#![allow(dead_code)]

use std::ffi::c_void;
use std::sync::OnceLock;

/// A colour (sRGB, 0 to 255 each).
pub(super) type Rgb = (u8, u8, u8);

/// The faces: the rows and numbers that line up.
pub(super) const MONO: &str = "Consolas";
const CJK: &str = "Microsoft YaHei UI";
/// The settings menu's face (Windows' own; GDI falls back to another where it is missing).
pub(super) const UI: &str = "Bahnschrift";

/// The colours of every box.
pub(super) mod theme {
    use super::Rgb;
    /// The box's background, its border, and the line between its parts.
    pub const BG: Rgb = (17, 13, 28);
    pub const BORDER: Rgb = (58, 43, 82);
    pub const DIVIDER: Rgb = (42, 32, 61);
    /// The bar behind the row picked, and behind a graph.
    pub const ROW_HI: Rgb = (35, 26, 56);
    pub const GRAPH_BG: Rgb = (24, 18, 40);
    /// The two accents: the bar on top runs from one to the other.
    pub const PINK: Rgb = (255, 79, 163);
    pub const CYAN: Rgb = (92, 235, 255);
    /// On and live; changed and notes; warnings.
    pub const MINT: Rgb = (92, 255, 184);
    pub const AMBER: Rgb = (255, 184, 92);
    pub const CORAL: Rgb = (255, 110, 140);
    /// Text, a label beside a value, and what matters less (hints, off, the link).
    pub const TEXT: Rgb = (232, 226, 244);
    pub const LABEL: Rgb = (198, 190, 218);
    pub const MUTED: Rgb = (146, 136, 172);
    /// The shadow under every text.
    pub const SHADOW: Rgb = (5, 3, 10);
    /// White, laid over at a part (the settings menu's action bar: its pills' outline, the
    /// focus' fill, a menu's border and dividers).
    pub const WHITE: Rgb = (255, 255, 255);
    /// The ground of a menu opened from the settings menu's action bar.
    pub const MENU_BG: Rgb = (27, 21, 43);
}

/// The scale of every box in percent for a picture `height` lines high: 100 at about 920
/// lines, never under 95 nor over 275. `over` (`DARNER_UI_PCT`, 50 or more) replaces it.
pub(super) fn scale_for(height: u32, over: Option<u32>) -> u32 {
    over.filter(|&pct| pct >= 50).map_or_else(|| (height * 117 / 1080).clamp(95, 275), |pct| pct.min(400))
}

/// [`scale_for`] with `DARNER_UI_PCT` as it was at the start.
pub(super) fn ui_scale(height: u32) -> u32 {
    static OVER: OnceLock<Option<u32>> = OnceLock::new();
    scale_for(height, *OVER.get_or_init(|| std::env::var("DARNER_UI_PCT").ok().and_then(|v| v.trim().parse().ok())))
}

/// `base` pixels (at 100%) at `pct` percent.
pub(super) const fn s(base: u32, pct: u32) -> u32 {
    (base * pct + 50) / 100
}

/// The height of a text of `base` pixels (at 100%) at `pct` percent: never under the
/// smallest that still reads.
pub(super) const fn text_px(base: u32, pct: u32) -> u32 {
    let px = s(base, pct);
    if px < SMALLEST { SMALLEST } else { px }
}

/// The scale a box's measures are taken at for `pct` percent. Under [`LEAST_LAYOUT`] the
/// text is not made smaller with the scale (it would not read), so its room is not either.
pub(super) const fn layout_scale(pct: u32) -> u32 {
    if pct < LEAST_LAYOUT { LEAST_LAYOUT } else { pct }
}

const LEAST_LAYOUT: u32 = 73;

/// How thick a border or a dividing line is at `pct` percent.
pub(super) const fn border(pct: u32) -> u32 {
    if pct < 200 { 1 } else { pct / 100 }
}

/// How far a text's shadow lies from it at `pct` percent.
pub(super) const fn shadow(pct: u32) -> i32 {
    if pct < 220 { 1 } else { (pct / 110) as i32 }
}

#[repr(C)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels_per_meter: i32,
    y_pels_per_meter: i32,
    clr_used: u32,
    clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[repr(C)]
struct GdiSize {
    cx: i32,
    cy: i32,
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn CreateDIBSection(hdc: *mut c_void, info: *const BitmapInfo, usage: u32, bits: *mut *mut c_void, section: *mut c_void, offset: u32) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, object: *mut c_void) -> *mut c_void;
    fn DeleteObject(object: *mut c_void) -> i32;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strikeout: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face: *const u16,
    ) -> *mut c_void;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn TextOutW(hdc: *mut c_void, x: i32, y: i32, text: *const u16, count: i32) -> i32;
    fn GetTextExtentPoint32W(hdc: *mut c_void, text: *const u16, count: i32, size: *mut GdiSize) -> i32;
    fn GetTextExtentExPointW(hdc: *mut c_void, text: *const u16, count: i32, room: i32, fit: *mut i32, widths: *mut i32, size: *mut GdiSize) -> i32;
    fn GetTextFaceW(hdc: *mut c_void, count: i32, face: *mut u16) -> i32;
    fn GdiFlush() -> i32;
}

const TRANSPARENT: i32 = 1;
const ANTIALIASED_QUALITY: u32 = 4;
const FW_NORMAL: i32 = 400;
const FW_BOLD: i32 = 700;
/// The smallest text drawn, in pixels.
const SMALLEST: u32 = 8;

/// The host's name for the first of `families` it has. Wine has no Consolas,
/// Bahnschrift or Microsoft YaHei UI and draws another face in their place,
/// a proportional one for Consolas, so a face Wine has comes next in the list.
fn installed(families: &[&str]) -> (Vec<u16>, bool) {
    let wide = |name: &str| name.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // SAFETY: a device context and fonts of our own, each deleted after its
    // test; every name is a terminated string that outlives its call.
    let found = unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return (wide(families[0]), false);
        }
        let found = families.iter().copied().find(|family| {
            let asked = wide(family);
            let font = CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, 1, 0, 0, 0, 0, asked.as_ptr());
            if font.is_null() {
                return false;
            }
            let old = SelectObject(dc, font);
            if old.is_null() {
                DeleteObject(font);
                return false;
            }
            let mut got = [0u16; 64];
            let len = GetTextFaceW(dc, got.len() as i32, got.as_mut_ptr());
            SelectObject(dc, old);
            DeleteObject(font);
            let len = usize::try_from(len).unwrap_or(0).min(got.len());
            let got = String::from_utf16_lossy(&got[..len]);
            got.trim_end_matches('\0').eq_ignore_ascii_case(family)
        });
        DeleteDC(dc);
        found
    };
    let stand_in = found.is_some_and(|family| family != families[0]);
    (wide(found.unwrap_or(families[0])), stand_in)
}

/// The face drawn for `name` on this host ([`installed`]), looked up once,
/// and whether it stands in for the one asked for.
fn host_face(name: &'static str) -> &'static (Vec<u16>, bool) {
    static MONO_FACE: OnceLock<(Vec<u16>, bool)> = OnceLock::new();
    static UI_FACE: OnceLock<(Vec<u16>, bool)> = OnceLock::new();
    static CJK_FACE: OnceLock<(Vec<u16>, bool)> = OnceLock::new();
    match name {
        CJK => CJK_FACE.get_or_init(|| installed(&[CJK, "Microsoft YaHei"])),
        UI => UI_FACE.get_or_init(|| installed(&[UI, "Tahoma"])),
        _ => MONO_FACE.get_or_init(|| installed(&[MONO, "Courier New", "Lucida Console"])),
    }
}

/// Consolas' advance, 1126 of its 2048 units an em: a monospaced face standing
/// in for it is drawn this wide, so the columns the boxes were sized for stay.
fn consolas_advance(px: u32) -> i32 {
    ((px * 1126 + 1024) / 2048) as i32
}

/// The width to ask GDI for so that the stand-in for Consolas advances as far
/// as Consolas does. GDI takes the asked width as an average and Wine makes
/// bold one pixel wider, so the width is measured once and corrected.
fn stand_in_width(name: &[u16], px: u32, bold: bool) -> i32 {
    static WIDTHS: std::sync::Mutex<Vec<(u32, bool, i32)>> = std::sync::Mutex::new(Vec::new());
    let mut widths = WIDTHS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(&(_, _, width)) = widths.iter().find(|w| (w.0, w.1) == (px, bold)) {
        return width;
    }
    let want = consolas_advance(px);
    let weight = if bold { FW_BOLD } else { FW_NORMAL };
    // SAFETY: a device context and a font of our own, deleted before returning;
    // `name` is a terminated string that outlives the call.
    let got = unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let font = CreateFontW(-(px as i32), want, 0, 0, weight, 0, 0, 0, 0, 0, 0, ANTIALIASED_QUALITY, 0, name.as_ptr());
        let mut size = GdiSize { cx: want, cy: 0 };
        if !dc.is_null() && !font.is_null() {
            let old = SelectObject(dc, font);
            let zero = [u16::from(b'0'), 0];
            GetTextExtentPoint32W(dc, zero.as_ptr(), 1, &mut size);
            SelectObject(dc, old);
        }
        if !font.is_null() {
            DeleteObject(font);
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
        size.cx
    };
    let width = (2 * want - got).max(1);
    widths.push((px, bold, width));
    width
}

fn colorref((r, g, b): Rgb) -> u32 {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

/// A text as it is drawn: its face, its height in pixels, and whether it is bold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Face {
    pub(super) name: &'static str,
    pub(super) px: u32,
    pub(super) bold: bool,
}

impl Face {
    pub(super) const fn mono(px: u32, bold: bool) -> Face {
        Face { name: MONO, px, bold }
    }

    pub(super) const fn ui(px: u32, bold: bool) -> Face {
        Face { name: UI, px, bold }
    }

    fn for_text(self, text: &str) -> Face {
        if !text.is_ascii() && text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)) {
            Face { name: CJK, ..self }
        } else {
            self
        }
    }
}

/// Short overlay strings fit on the stack; longer strings use one allocation.
fn with_text_utf16<R>(text: &str, use_text: impl FnOnce(&[u16]) -> R) -> R {
    let mut short = [0u16; 128];
    if text.len() >= short.len() {
        let mut long = Vec::with_capacity(text.len() + 1);
        long.extend(text.encode_utf16().chain(Some(0)));
        return use_text(&long);
    }
    let mut count = 0;
    for unit in text.encode_utf16() {
        short[count] = unit;
        count += 1;
    }
    use_text(&short[..=count])
}

/// `a` running into `b` by `t` (0 to 1).
pub(super) fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t.clamp(0.0, 1.0)).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// `colour` laid over the pixel `px` (blue, green, red, unused) by `alpha`.
fn over(px: &mut [u8], colour: Rgb, alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let m = |old: u8, new: u8| (f32::from(old) + (f32::from(new) - f32::from(old)) * a).round() as u8;
    px[0] = m(px[0], colour.2);
    px[1] = m(px[1], colour.1);
    px[2] = m(px[2], colour.0);
    px[3] = 0xFF;
}

/// A picture in memory that GDI draws into: 32 bits a pixel (blue, green, red, unused), the
/// top row first.
pub(super) struct Canvas {
    hdc: *mut c_void,
    bitmap: *mut c_void,
    old_bitmap: *mut c_void,
    bits: *mut u8,
    /// The fonts made for this picture, each once ([`Canvas::with_face`]).
    fonts: Vec<(Face, *mut c_void)>,
    pub(super) width: u32,
    pub(super) height: u32,
}

impl Canvas {
    pub(super) fn new(width: u32, height: u32) -> Option<Canvas> {
        if width == 0 || height == 0 {
            return None;
        }
        // SAFETY: a device context and a bitmap of our own, freed in `drop`; the bitmap's
        // memory is `width * height * 4` bytes for as long as the bitmap lives.
        unsafe {
            let hdc = CreateCompatibleDC(std::ptr::null_mut());
            if hdc.is_null() {
                return None;
            }
            let info = BitmapInfo {
                header: BitmapInfoHeader {
                    size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    width: width as i32,
                    // Negative: the top row first.
                    height: -(height as i32),
                    planes: 1,
                    bit_count: 32,
                    compression: 0,
                    size_image: 0,
                    x_pels_per_meter: 0,
                    y_pels_per_meter: 0,
                    clr_used: 0,
                    clr_important: 0,
                },
                colors: [0],
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(hdc, &info, 0, &mut bits, std::ptr::null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(hdc);
                return None;
            }
            let old_bitmap = SelectObject(hdc, bitmap);
            SetBkMode(hdc, TRANSPARENT);
            Some(Canvas { hdc, bitmap, old_bitmap, bits: bits.cast::<u8>(), fonts: Vec::new(), width, height })
        }
    }

    fn pixels(&self) -> &[u8] {
        // SAFETY: the bitmap's memory (`new`); GDI has finished what it was asked to draw.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.bits, self.width as usize * self.height as usize * 4)
        }
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        // SAFETY: as `pixels`, and ours alone.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.width as usize * self.height as usize * 4)
        }
    }

    pub(super) fn clear(&mut self, (r, g, b): Rgb) {
        let px = [b, g, r, 0xFF];
        for chunk in self.pixels_mut().chunks_exact_mut(4) {
            chunk.copy_from_slice(&px);
        }
    }

    /// Fills the pixels from `(x0, y0)` to before `(x1, y1)`, as far as they lie in the picture.
    pub(super) fn fill_rect(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, (r, g, b): Rgb) {
        let (x0, x1) = (x0.min(self.width), x1.min(self.width));
        let (y0, y1) = (y0.min(self.height), y1.min(self.height));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let w = self.width as usize;
        let px = [b, g, r, 0xFF];
        let buf = self.pixels_mut();
        for y in y0..y1 {
            let row = y as usize * w * 4;
            for chunk in buf[row + x0 as usize * 4..row + x1 as usize * 4].chunks_exact_mut(4) {
                chunk.copy_from_slice(&px);
            }
        }
    }

    /// A border `thickness` wide round the picture's first `height` rows.
    pub(super) fn stroke_border(&mut self, thickness: u32, height: u32, col: Rgb) {
        let t = thickness.max(1);
        let (w, h) = (self.width, height.min(self.height));
        self.fill_rect(0, 0, w, t, col);
        self.fill_rect(0, h.saturating_sub(t), w, h, col);
        self.fill_rect(0, 0, t, h, col);
        self.fill_rect(w.saturating_sub(t), 0, w, h, col);
    }

    /// A bar `bar_h` high along the top of the first `width` columns, `left`'s colour
    /// running into `right`'s.
    pub(super) fn top_gradient_bar(&mut self, width: u32, bar_h: u32, left: Rgb, right: Rgb) {
        let w = width.min(self.width);
        let span = w.saturating_sub(1).max(1) as f32;
        let mix = |a: u8, b: u8, t: f32| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
        for x in 0..w {
            let t = x as f32 / span;
            self.fill_rect(x, 0, x + 1, bar_h, (mix(left.0, right.0, t), mix(left.1, right.1, t), mix(left.2, right.2, t)));
        }
    }

    /// The pixels from `x0` to `x1` and `y0` to `y1` (fractions of a pixel count, as far as
    /// they are covered), in a colour that runs from `left` to `right` across them and over
    /// what is there by `alpha_left` to `alpha_right`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shade(&mut self, (x0, y0, x1, y1): (f32, f32, f32, f32), left: Rgb, right: Rgb, alpha_left: f32, alpha_right: f32) {
        let (w, h) = (self.width as i32, self.height as i32);
        let span = (x1 - x0).max(1.0);
        let from = (x0.floor() as i32).max(0);
        // Each column's colour, and its alpha before the row's cover: the same in every row. (They
        // were worked out for each pixel: the box's ground alone is millions of them at 4K.)
        let columns: Vec<(Rgb, f32)> = (from..(x1.ceil() as i32).min(w))
            .map(|px| {
                let cover_x = ((px + 1) as f32).min(x1) - (px as f32).max(x0);
                let t = ((px as f32 + 0.5 - x0) / span).clamp(0.0, 1.0);
                (mix(left, right, t), (alpha_left + (alpha_right - alpha_left) * t) * cover_x.clamp(0.0, 1.0))
            })
            .collect();
        if columns.is_empty() {
            return;
        }
        // Where every pixel of a whole row is solid, the row's bytes, copied.
        let solid: Option<Vec<u8>> = columns
            .iter()
            .all(|&(_, alpha)| alpha >= 1.0)
            .then(|| columns.iter().flat_map(|&((r, g, b), _)| [b, g, r, 0xFF]).collect());
        let buf = self.pixels_mut();
        for py in (y0.floor() as i32).max(0)..(y1.ceil() as i32).min(h) {
            let cover_y = (((py + 1) as f32).min(y1) - (py as f32).max(y0)).clamp(0.0, 1.0);
            let at = (py * w + from) as usize * 4;
            let row = &mut buf[at..at + columns.len() * 4];
            match &solid {
                Some(solid) if cover_y >= 1.0 => row.copy_from_slice(solid),
                _ => {
                    for (px, &(colour, alpha)) in row.chunks_exact_mut(4).zip(&columns) {
                        over(px, colour, alpha * cover_y);
                    }
                }
            }
        }
    }

    /// A rectangle with rounded corners of `radius` and smoothed edges, filled with a colour
    /// that runs from `left` to `right` across it (or only its outline, `line` wide), over
    /// what is there by `alpha`. In pixels.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn round_rect(&mut self, (x0, y0, x1, y1): (f32, f32, f32, f32), radius: f32, left: Rgb, right: Rgb, alpha: f32, line: Option<f32>) {
        let (w, h) = (self.width as i32, self.height as i32);
        let r = radius.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0).max(0.0);
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (hx, hy) = ((x1 - x0) / 2.0 - r, (y1 - y0) / 2.0 - r);
        let span = (x1 - x0).max(1.0);
        let buf = self.pixels_mut();
        for py in ((y0.floor() as i32) - 1).max(0)..((y1.ceil() as i32) + 1).min(h) {
            for px in ((x0.floor() as i32) - 1).max(0)..((x1.ceil() as i32) + 1).min(w) {
                let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
                // How far outside the rounded rectangle the pixel's middle lies (negative: inside).
                let qx = (fx - cx).abs() - hx;
                let qy = (fy - cy).abs() - hy;
                let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
                let inside = (0.5 - outside).clamp(0.0, 1.0);
                let cover = match line {
                    None => inside,
                    Some(l) => inside * (0.5 + outside + l).clamp(0.0, 1.0),
                };
                if cover > 0.0 {
                    let t = ((fx - x0) / span).clamp(0.0, 1.0);
                    let at = (py * w + px) as usize * 4;
                    over(&mut buf[at..at + 4], mix(left, right, t), cover * alpha);
                }
            }
        }
    }

    /// How wide and how high `text` is in `face`, in pixels.
    pub(super) fn text_size(&mut self, text: &str, face: Face) -> (i32, i32) {
        let utf16: Vec<u16> = if text.is_empty() { "Hg".encode_utf16().collect() } else { text.encode_utf16().collect() };
        // Measured in the face it is drawn in (Chinese text: a Chinese face).
        let size = self.with_face(face.for_text(text), |hdc| {
            let mut size = GdiSize { cx: 0, cy: 0 };
            // SAFETY: `utf16` holds the characters counted; room for the answer.
            unsafe { GetTextExtentPoint32W(hdc, utf16.as_ptr(), utf16.len() as i32, &mut size) };
            (size.cx, size.cy)
        });
        if text.is_empty() { (0, size.1) } else { size }
    }

    /// Draws `text` with its middle at height `mid`, its left edge (or, with `from_right`, its
    /// right edge) at `x`, without a shadow. How wide it is.
    pub(super) fn text_mid(&mut self, x: i32, mid: i32, text: &str, face: Face, color: Rgb, from_right: bool) -> i32 {
        let (w, h) = self.text_size(text, face);
        let left = if from_right { x - w } else { x };
        self.text_from(left, mid - h / 2, text, face, color, 0, false);
        w
    }

    /// Runs `drawn` with `face` picked into the picture's device context.
    fn with_face<R>(&mut self, face: Face, drawn: impl FnOnce(*mut c_void) -> R) -> R {
        let font = self.font(face);
        // SAFETY: the picture's device context and a font of ours that lives as long as it does,
        // picked for the call; without a font the context's own draws.
        unsafe {
            let old = if font.is_null() { std::ptr::null_mut() } else { SelectObject(self.hdc, font) };
            let out = drawn(self.hdc);
            if !font.is_null() {
                SelectObject(self.hdc, old);
            }
            out
        }
    }

    /// `face`'s font, made at its first use in this picture: a menu has a hundred texts and more in
    /// a dozen faces, and a font was made and deleted for each. Null if Windows makes none.
    fn font(&mut self, face: Face) -> *mut c_void {
        if let Some(&(_, font)) = self.fonts.iter().find(|(f, _)| *f == face) {
            return font;
        }
        let (name, stand_in) = host_face(face.name);
        let charset = if face.name == CJK { 134 } else { 0 }; // GB2312_CHARSET
        let px = face.px.max(SMALLEST);
        let width = if *stand_in && face.name == MONO { stand_in_width(name, px, face.bold) } else { 0 };
        // SAFETY: `name` is a terminated string that outlives the call; the font is ours, deleted
        // with the picture.
        let font = unsafe {
            CreateFontW(
                -(px as i32),
                width,
                0,
                0,
                if face.bold { FW_BOLD } else { FW_NORMAL },
                0,
                0,
                0,
                charset,
                0,
                0,
                ANTIALIASED_QUALITY,
                0,
                name.as_ptr(),
            )
        };
        if !font.is_null() {
            self.fonts.push((face, font));
        }
        font
    }

    /// How wide `text` is in `face`, in pixels.
    pub(super) fn text_width(&mut self, text: &str, face: Face) -> i32 {
        if text.is_empty() {
            return 0;
        }
        with_text_utf16(text, |utf16| self.with_face(face.for_text(text), |hdc| {
            let mut size = GdiSize { cx: 0, cy: 0 };
            // SAFETY: the count excludes the terminating NUL; size has room for the answer.
            unsafe { GetTextExtentPoint32W(hdc, utf16.as_ptr(), (utf16.len() - 1) as i32, &mut size) };
            size.cx
        }))
    }

    /// As much of `text` from its start as is at most `room` pixels wide in `face`.
    pub(super) fn fitted<'a>(&mut self, text: &'a str, face: Face, room: i32) -> &'a str {
        if text.is_empty() || room <= 0 {
            return "";
        }
        let selected = face.for_text(text);
        let fit = with_text_utf16(text, |utf16| self.with_face(selected, |hdc| {
            let mut fit = 0;
            let mut size = GdiSize { cx: 0, cy: 0 };
            // SAFETY: the string is NUL-terminated and both outputs have room. Partial widths are not needed.
            unsafe {
                GetTextExtentExPointW(hdc, utf16.as_ptr(), (utf16.len() - 1) as i32, room, &mut fit, std::ptr::null_mut(), &mut size);
            }
            fit as usize
        }));
        let mut left = fit;
        let end = text.char_indices().find_map(|(at, c)| {
            let units = c.len_utf16();
            if units > left {
                return Some(at);
            }
            left -= units;
            None
        }).unwrap_or(text.len());
        let prefix = &text[..end];
        // Clipping can remove the last CJK character and change the face used to draw.
        if selected != face.for_text(prefix) {
            return self.fitted(prefix, face, room);
        }
        prefix
    }

    /// Draws `text` with its upper left corner at `(x, y)`, over a shadow `shadow` pixels
    /// down and to the right (0: none).
    pub(super) fn text(&mut self, x: i32, y: i32, text: &str, face: Face, color: Rgb, shadow: i32) {
        self.text_from(x, y, text, face, color, shadow, false);
    }

    /// [`Canvas::text`], its upper right corner at `(right, y)`.
    pub(super) fn text_right(&mut self, right: i32, y: i32, text: &str, face: Face, color: Rgb, shadow: i32) {
        self.text_from(right, y, text, face, color, shadow, true);
    }

    #[allow(clippy::too_many_arguments)]
    fn text_from(&mut self, x: i32, y: i32, text: &str, face: Face, color: Rgb, shadow: i32, from_right: bool) {
        if text.is_empty() {
            return;
        }
        with_text_utf16(text, |utf16| self.with_face(face.for_text(text), |hdc| {
            let count = (utf16.len() - 1) as i32;
            // SAFETY: the count excludes the terminating NUL; GDI clips to the picture.
            unsafe {
                let x = if from_right {
                    let mut size = GdiSize { cx: 0, cy: 0 };
                    GetTextExtentPoint32W(hdc, utf16.as_ptr(), count, &mut size);
                    x - size.cx
                } else {
                    x
                };
                if shadow > 0 {
                    SetTextColor(hdc, colorref(theme::SHADOW));
                    TextOutW(hdc, x + shadow, y + shadow, utf16.as_ptr(), count);
                }
                SetTextColor(hdc, colorref(color));
                TextOutW(hdc, x, y, utf16.as_ptr(), count);
            }
        }));
    }

    /// The colour of the pixel at `(x, y)`.
    #[cfg(test)]
    pub(super) fn pixel(&self, x: u32, y: u32) -> Rgb {
        let at = (y as usize * self.width as usize + x as usize) * 4;
        let px = &self.pixels()[at..at + 4];
        (px[2], px[1], px[0])
    }

    /// The picture as RGBA pixels for the overlay (`super::Painter`): every pixel solid but
    /// those of the box's ground (`ground`), which are `ground_alpha` solid.
    /// A square straight-alpha BGRA picture `side` pixels a side, scaled into
    /// `(x0, y0)`..`(x0 + size, y0 + size)` with corners rounded by `radius`; greyed and
    /// dimmed when `dim`.
    pub(super) fn image(&mut self, bgra: &[u8], side: u32, (x0, y0, size): (f32, f32, f32), radius: f32, dim: bool) {
        if side == 0 || bgra.len() < (side * side * 4) as usize || size < 1.0 {
            return;
        }
        let (w, h) = (self.width as i32, self.height as i32);
        let (left, top) = (x0.floor().max(0.0) as i32, y0.floor().max(0.0) as i32);
        let (right, bottom) = (((x0 + size).ceil() as i32).min(w), ((y0 + size).ceil() as i32).min(h));
        let width = self.width as usize;
        let px = self.pixels_mut();
        let scale = side as f32 / size;
        for y in top..bottom {
            for x in left..right {
                let (cx, cy) = (x as f32 + 0.5 - x0, y as f32 + 0.5 - y0);
                if cx < 0.0 || cy < 0.0 || cx >= size || cy >= size {
                    continue;
                }
                // Rounded corners: coverage by the distance to the corner's circle.
                let dx = (radius - cx).max(cx - (size - radius)).max(0.0);
                let dy = (radius - cy).max(cy - (size - radius)).max(0.0);
                // Square corners (radius 0) cover every pixel fully; the formula alone gave 0.5.
                let edge = if radius <= 0.0 { 1.0 } else { (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) };
                // Bilinear sample.
                let (u, v) = ((cx * scale - 0.5).max(0.0), (cy * scale - 0.5).max(0.0));
                let (u0, v0) = ((u as u32).min(side - 1), (v as u32).min(side - 1));
                let (u1, v1) = ((u0 + 1).min(side - 1), (v0 + 1).min(side - 1));
                let (fu, fv) = (u - u0 as f32, v - v0 as f32);
                let at = |uu: u32, vv: u32, c: usize| f32::from(bgra[((vv * side + uu) * 4) as usize + c]);
                let mut c = [0f32; 4];
                for (k, ck) in c.iter_mut().enumerate() {
                    let top = at(u0, v0, k) * (1.0 - fu) + at(u1, v0, k) * fu;
                    let low = at(u0, v1, k) * (1.0 - fu) + at(u1, v1, k) * fu;
                    *ck = top * (1.0 - fv) + low * fv;
                }
                let (mut b, mut g, mut r) = (c[0], c[1], c[2]);
                if dim {
                    let grey = 0.299 * r + 0.587 * g + 0.114 * b;
                    (r, g, b) = (grey * 0.55, grey * 0.55, grey * 0.55);
                }
                let alpha = c[3] / 255.0 * edge;
                if alpha <= 0.0 {
                    continue;
                }
                let i = (y as usize * width + x as usize) * 4;
                for (k, value) in [b, g, r].into_iter().enumerate() {
                    px[i + k] = (f32::from(px[i + k]) * (1.0 - alpha) + value * alpha).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    /// Fills the whole canvas from `bgr` (3 bytes a pixel, the canvas's size).
    pub(super) fn fill_bgr(&mut self, bgr: &[u8]) {
        let n = (self.width * self.height) as usize;
        if bgr.len() != n * 3 {
            return;
        }
        let px = self.pixels_mut();
        for (d, s) in px.chunks_exact_mut(4).zip(bgr.chunks_exact(3)) {
            d[..3].copy_from_slice(s);
        }
    }

    pub(super) fn rgba(&self, ground: Rgb, ground_alpha: u8) -> Vec<[u8; 4]> {
        self.pixels()
            .chunks_exact(4)
            .map(|s| {
                let rgb = (s[2], s[1], s[0]);
                [rgb.0, rgb.1, rgb.2, if rgb == ground { ground_alpha } else { 0xFF }]
            })
            .collect()
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: the objects `new` made, given back in the order they were taken, and the fonts,
        // none of them picked into the context between calls.
        unsafe {
            SelectObject(self.hdc, self.old_bitmap);
            DeleteObject(self.bitmap);
            DeleteDC(self.hdc);
            for &(_, font) in &self.fonts {
                DeleteObject(font);
            }
        }
    }
}

/// Seven rows of five dots, the leftmost the highest bit.
#[rustfmt::skip]
#[allow(unreachable_patterns, clippy::match_overlapping_arm)]
pub(super) const fn glyph(c: u8) -> [u8; 7] {
    match c {
        b'0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        b'1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        b'3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        b'4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        b'5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        b'6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        b'7' => [0b11111, 0b00001, 0b00010, 0b00010, 0b00100, 0b00100, 0b00100],
        b'8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        b'9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        b'A' => [0b00100, 0b01010, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001],
        b'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        b'C' => [0b01111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b01111],
        b'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        b'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        b'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        b'G' => [0b01111, 0b10000, 0b10000, 0b10011, 0b10001, 0b10001, 0b01111],
        b'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        b'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        b'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        b'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        b'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        b'N' => [0b10001, 0b11001, 0b11001, 0b10101, 0b10011, 0b10011, 0b10001],
        b'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        b'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        b'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        b'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        b'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        b'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        b'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        b'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        b'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        b'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        b'.' => [0, 0, 0, 0, 0, 0b01100, 0b01100],
        b'/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        b'%' => [0b11000, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b00011],
        b'-' => [0, 0, 0, 0b11111, 0, 0, 0],
        // For the settings menu (menu.rs).
        b'>' => [0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000],
        b'<' => [0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010],
        b'*' => [0, 0b00100, 0b10101, 0b01110, 0b10101, 0b00100, 0],
        b':' => [0, 0b01100, 0b01100, 0, 0b01100, 0b01100, 0],
        b'_' => [0, 0, 0, 0, 0, 0, 0b11111],
        b'=' => [0, 0, 0b11111, 0, 0b11111, 0, 0],
        b'(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        b')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        b'+' => [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0],
        b',' => [0, 0, 0, 0, 0b01100, 0b00100, 0b01000],
        b'!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0b00100],
        b'?' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0, 0b00100],
        b' ' => [0; 7],
        _ => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11111],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scale follows the picture's height between its limits, and the override replaces
    /// it from 50 up.
    #[test]
    fn the_scale_follows_the_height_between_its_limits() {
        assert_eq!(scale_for(720, None), 95);
        assert_eq!(scale_for(1080, None), 117);
        assert_eq!(scale_for(1440, None), 156);
        assert_eq!(scale_for(2160, None), 234);
        assert_eq!(scale_for(4320, None), 275);
        assert_eq!(scale_for(1080, Some(50)), 50);
        assert_eq!(scale_for(1080, Some(49)), 117);
        assert_eq!(scale_for(1080, Some(200)), 200);
        assert_eq!((s(13, 100), s(13, 95), s(13, 275), s(21, 50)), (13, 12, 36, 11));
    }

    /// The picture's RGBA: the ground as see-through as asked, the rest solid.
    #[test]
    fn the_picture_is_solid_but_its_ground() {
        let mut c = Canvas::new(3, 2).expect("a canvas");
        c.clear(theme::BG);
        c.fill_rect(0, 0, 1, 1, theme::PINK);
        let px = c.rgba(theme::BG, 77);
        assert_eq!(px.len(), 6);
        assert_eq!(px[0], [theme::PINK.0, theme::PINK.1, theme::PINK.2, 255]);
        assert_eq!(px[1], [theme::BG.0, theme::BG.1, theme::BG.2, 77]);
    }

    /// A solid picture with square corners covers its pixels fully (it was drawn half see-through).
    #[test]
    fn a_square_picture_is_drawn_solid() {
        let mut c = Canvas::new(8, 8).expect("a canvas");
        c.clear((0, 0, 0));
        let white = [0xFFu8; 4 * 4 * 4];
        c.image(&white, 4, (0.0, 0.0, 8.0), 0.0, false);
        assert_eq!(c.pixel(4, 4), (255, 255, 255));
        assert_eq!(c.pixel(0, 0), (255, 255, 255));
        c.clear((0, 0, 0));
        c.image(&white, 4, (0.0, 0.0, 8.0), 3.0, false);
        assert_eq!(c.pixel(4, 4), (255, 255, 255));
        assert_ne!(c.pixel(0, 0), (255, 255, 255), "a rounded corner stays clear");
    }

    /// Text is drawn where it is put, in its colour, and measured as wide as it is drawn:
    /// right-aligned text ends at its edge, and Consolas gives every character the same width.
    /// The pictures of [`Canvas::shade`] are those of the plain formula, pixel by pixel.
    #[test]
    fn shading_by_columns_gives_the_same_pixels() {
        let (left, right) = ((13, 10, 24), (201, 77, 5));
        for (area, al, ar) in [
            ((0.0, 0.0, 64.0, 40.0), 1.0, 1.0),
            ((3.3, 2.6, 41.7, 30.2), 1.0, 1.0),
            ((-5.0, -3.5, 90.0, 12.5), 0.9, 0.1),
            ((10.0, 5.0, 11.2, 9.5), 1.0, 1.0),
            ((70.0, 5.0, 80.0, 9.5), 1.0, 1.0),
        ] {
            let mut c = Canvas::new(64, 40).expect("a picture");
            c.clear((40, 90, 160));
            c.shade(area, left, right, al, ar);
            let (x0, y0, x1, y1): (f32, f32, f32, f32) = area;
            for y in 0..40u32 {
                for x in 0..64u32 {
                    let mut px = [160, 90, 40, 0xFF];
                    let (fx, fy) = (x as f32, y as f32);
                    if fx >= x0.floor() && fx < x1.ceil() && fy >= y0.floor() && fy < y1.ceil() {
                        let cover = ((fx + 1.0).min(x1) - fx.max(x0)).clamp(0.0, 1.0);
                        let t = ((fx + 0.5 - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0);
                        let alpha = (al + (ar - al) * t) * cover * ((fy + 1.0).min(y1) - fy.max(y0)).clamp(0.0, 1.0);
                        over(&mut px, mix(left, right, t), alpha);
                    }
                    assert_eq!(c.pixel(x, y), (px[2], px[1], px[0]), "{area:?} at {x}, {y}");
                }
            }
        }
    }

    #[test]
    fn text_is_drawn_and_measured() {
        let mut c = Canvas::new(200, 40).expect("a canvas");
        c.clear(theme::BG);
        let face = Face::mono(16, false);
        let w = c.text_width("HELLO 123", face);
        assert!(w > 40 && w < 120, "{w}");
        assert_eq!(c.text_width("MMMMM", face), c.text_width("iiiii", face));
        assert_eq!(c.text_width("MMMMM", Face::mono(16, true)), c.text_width("MMMMM", face));
        assert_eq!(c.text_width("", face), 0);
        assert_eq!(c.fitted("HELLO 123", face, w), "HELLO 123");
        assert_eq!(c.fitted("HELLO 123", face, w - 1), "HELLO 12");
        assert_eq!(c.fitted("HELLO 123", face, 0), "");
        assert_eq!((text_px(13, 100), text_px(13, 50), layout_scale(50), layout_scale(95)), (13, 8, 73, 95));
        c.text(10, 10, "HELLO 123", face, theme::TEXT, 0);
        let lit = |c: &Canvas, x0: u32, x1: u32| (x0..x1).any(|x| (0..40).any(|y| c.pixel(x, y) != theme::BG));
        assert!(lit(&c, 10, 10 + w as u32));
        assert!(!lit(&c, 0, 10) && !lit(&c, 11 + w as u32, 200));
        assert!((0..200).any(|x| (0..40).any(|y| c.pixel(x, y) == theme::TEXT)), "no pixel of the full colour");
        c.clear(theme::BG);
        c.text_right(190, 10, "HELLO 123", face, theme::CYAN, 0);
        assert!(lit(&c, 190 - w as u32, 190));
        assert!(!lit(&c, 0, 189 - w as u32) && !lit(&c, 191, 200));
        // The see-through picture: the ground clear, the text solid.
        let see = c.rgba(theme::BG, 0);
        let alphas: Vec<u8> = see.iter().map(|p| p[3]).collect();
        assert!(alphas.contains(&0) && alphas.contains(&0xFF));
        assert_eq!(see[0], [theme::BG.0, theme::BG.1, theme::BG.2, 0]);
    }

    /// Every character the dot letters have is one a save's name may be shown with.
    #[test]
    fn the_dot_letters_are_kept() {
        let unknown = glyph(b'#');
        for c in (b'0'..=b'9').chain(b'A'..=b'Z').chain(*b"./%-><*:_=()+,!? ") {
            assert_ne!(glyph(c), unknown, "{}", c as char);
        }
    }
}
