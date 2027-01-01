//! A picture in memory that both Windows' text drawing and our own pixels go into.
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::SIZE;
use windows_sys::Win32::Graphics::Gdi::*;

pub type Colour = [u8; 3];

pub struct Font(HFONT);

impl Font {
    pub fn new(face: &str, high: i32, weight: i32, slanted: bool) -> Font {
        let face: Vec<u16> = face.encode_utf16().chain([0]).collect();
        // SAFETY: the name ends with a nul and lives through the call.
        Font(unsafe { CreateFontW(-high, 0, 0, 0, weight, slanted.into(), 0, 0, DEFAULT_CHARSET.into(), OUT_TT_PRECIS.into(), CLIP_DEFAULT_PRECIS.into(), ANTIALIASED_QUALITY.into(), 0, face.as_ptr()) })
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: ours, and in no context any more (`text` puts the old one back).
        unsafe { DeleteObject(self.0) };
    }
}

pub struct Canvas {
    pub dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub w: usize,
    pub h: usize,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Option<Canvas> {
        let header = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..Default::default() };
        let info = BITMAPINFO { bmiHeader: header, bmiColors: [Default::default(); 1] };
        let mut bits = null_mut();
        // SAFETY: `info` describes w x h pixels of 32 bits, which Windows makes room for; they live as long as the bitmap does.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if dc.is_null() || bitmap.is_null() || bits.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            SetBkMode(dc, TRANSPARENT as i32);
            Some(Canvas { dc, bitmap, old, bits: bits.cast(), w, h })
        }
    }

    pub fn px(&mut self) -> &mut [u32] {
        // SAFETY: `new` made w x h pixels here; what Windows still has to draw is drawn first.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.w * self.h)
        }
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, c: Colour) {
        let (cw, ch) = (self.w as i32, self.h as i32);
        let (x0, x1, y0, y1) = (x.clamp(0, cw), (x + w).clamp(0, cw), y.clamp(0, ch), (y + h).clamp(0, ch));
        let to = pack(c);
        let px = self.px();
        for row in y0..y1 {
            px[(row * cw + x0) as usize..(row * cw + x1.max(x0)) as usize].fill(to);
        }
    }

    pub fn frame(&mut self, x: i32, y: i32, w: i32, h: i32, wide: i32, c: Colour) {
        self.fill(x, y, w, wide, c);
        self.fill(x, y + h - wide, w, wide, c);
        self.fill(x, y, wide, h, c);
        self.fill(x + w - wide, y, wide, h, c);
    }

    pub fn wide(&self, font: &Font, text: &str) -> i32 {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut size = SIZE::default();
        // SAFETY: the text's own length; the context is ours.
        unsafe {
            let old = SelectObject(self.dc, font.0);
            GetTextExtentPoint32W(self.dc, text.as_ptr(), text.len() as i32, &mut size);
            SelectObject(self.dc, old);
        }
        size.cx
    }

    /// `at`: 0 begins at `x`, 1 is centred on it, 2 ends there.
    pub fn text(&mut self, font: &Font, x: i32, y: i32, at: i32, c: Colour, text: &str) {
        let x = if at == 0 { x } else { x - self.wide(font, text) * at / 2 };
        let text: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: as above.
        unsafe {
            let old = SelectObject(self.dc, font.0);
            SetTextColor(self.dc, u32::from(c[0]) | u32::from(c[1]) << 8 | u32::from(c[2]) << 16);
            TextOutW(self.dc, x, y, text.as_ptr(), text.len() as i32);
            SelectObject(self.dc, old);
        }
    }

    /// Draws `does` inside this part alone.
    pub fn within(&mut self, x: i32, y: i32, w: i32, h: i32, does: impl FnOnce(&mut Canvas)) {
        // SAFETY: the region is ours and taken off again.
        unsafe {
            let region = CreateRectRgn(x, y, x + w, y + h);
            SelectClipRgn(self.dc, region);
            does(self);
            SelectClipRgn(self.dc, null_mut());
            DeleteObject(region);
        }
    }

    /// The whole of it into `dc`, `w` x `h` big.
    pub fn show(&mut self, dc: HDC, w: i32, h: i32) {
        // SAFETY: both contexts are there.
        unsafe {
            if (w as usize, h as usize) == (self.w, self.h) {
                BitBlt(dc, 0, 0, w, h, self.dc, 0, 0, SRCCOPY);
            } else {
                SetStretchBltMode(dc, HALFTONE);
                SetBrushOrgEx(dc, 0, 0, null_mut());
                StretchBlt(dc, 0, 0, w, h, self.dc, 0, 0, self.w as i32, self.h as i32, SRCCOPY);
            }
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: ours, and nothing else has them.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

pub fn pack(c: Colour) -> u32 {
    u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2])
}

pub fn unpack(p: u32) -> [f32; 3] {
    [(p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32]
}

pub fn blend(a: Colour, b: Colour, t: f32) -> Colour {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t.clamp(0.0, 1.0)) as u8)
}

// (Not in `windows-sys`: they are about COM's streams.)
#[link(name = "shlwapi")]
unsafe extern "system" {
    fn SHCreateMemStream(bytes: *const u8, long: u32) -> *mut core::ffi::c_void;
}
#[link(name = "gdiplus")]
unsafe extern "system" {
    fn GdipLoadImageFromStream(stream: *mut core::ffi::c_void, image: *mut *mut windows_sys::Win32::Graphics::GdiPlus::GpImage) -> i32;
}

/// JPEG pictures one after the other, each with its length before it (`build.rs`).
pub struct Film {
    all: Vec<&'static [u8]>,
    token: usize,
}

impl Film {
    pub fn open(mut packed: &'static [u8]) -> Option<Film> {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let mut all = Vec::new();
        while let Some((long, rest)) = packed.split_first_chunk::<4>() {
            let (one, rest) = rest.split_at_checked(u32::from_le_bytes(*long) as usize)?;
            // (Nothing: the same as the one before.)
            all.push(if one.is_empty() { *all.last()? } else { one });
            packed = rest;
        }
        if all.is_empty() {
            return None;
        }
        let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        let mut token = 0;
        // SAFETY: as its documentation asks.
        (unsafe { GdiplusStartup(&mut token, &input, null_mut()) } == Ok).then_some(Film { all, token })
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    /// The picture `n` into `to`, which is w x h.
    pub fn read(&self, n: usize, to: &mut Canvas) -> bool {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let bytes = self.all[n];
        // SAFETY: the stream keeps a copy of the bytes; everything made here is let go of again.
        unsafe {
            let stream = SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32);
            if stream.is_null() {
                return false;
            }
            let (mut image, mut onto) = (null_mut(), null_mut());
            let mut done = GdipLoadImageFromStream(stream, &mut image) == Ok && GdipCreateFromHDC(to.dc, &mut onto) == Ok;
            if done {
                done = GdipDrawImageRectI(onto, image, 0, 0, to.w as i32, to.h as i32) == Ok;
            }
            if !onto.is_null() {
                GdipDeleteGraphics(onto);
            }
            if !image.is_null() {
                GdipDisposeImage(image);
            }
            // (IUnknown::Release, the third of every interface.)
            let table = *stream.cast::<*const unsafe extern "system" fn(*mut core::ffi::c_void) -> u32>();
            (*table.add(2))(stream);
            done
        }
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        // SAFETY: started by `open`; no picture is left.
        unsafe { windows_sys::Win32::Graphics::GdiPlus::GdiplusShutdown(self.token) };
    }
}

/// What Windows has of a font by this name (for the tests: Consolas and Impact come with it).
pub const MONO: &str = "Consolas";
pub const HEAVY: &str = "Impact";
