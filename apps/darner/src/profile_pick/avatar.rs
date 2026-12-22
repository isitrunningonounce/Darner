//! Fixed-size BGRA thumbnails live beside each profile's saves. The original stays untouched.
use std::result::Result::Ok;
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::HWND, Graphics::GdiPlus::*, UI::Controls::Dialogs::*};

pub(super) const SIDE: usize = 512;
const LEN: usize = SIDE * SIDE * 4;

fn path(data: &Path, id: &str) -> PathBuf {
    darner_hle::profiles::folder(data, id).join("avatar-512.bgra")
}

pub(super) fn load(data: &Path, id: &str) -> Option<Vec<u8>> {
    let file = path(data, id);
    if fs::metadata(&file).ok()?.len() != LEN as u64 {
        return None;
    }
    fs::read(file).ok().filter(|v| v.len() == LEN)
}

/// Defaults follow permanent profile IDs even after a rename or deletion.
pub(super) fn portrait(data: &Path, id: &str) -> Option<Vec<u8>> {
    load(data, id).or_else(|| {
        let index = match id {
            darner_hle::profiles::MAIN => 0,
            "p2" => 1,
            "p3" => 2,
            "p4" => 3,
            _ => return None,
        };
        defaults()?.get(index * LEN..(index + 1) * LEN).map(<[u8]>::to_vec)
    })
}

/// The four default pictures, one under the other (`defaults.jpg`: as raw pixels they were 4 MB
/// of darner.exe), decoded once. `None` when Windows cannot decode them: the picker then draws
/// the profile without a picture, as for one that has none.
fn defaults() -> Option<&'static [u8]> {
    static PIXELS: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    PIXELS
        .get_or_init(|| {
            // On a thread of its own: the decoder makes its thread's COM multithreaded, and the
            // picker's thread opens the file dialog, which wants it otherwise.
            let decoded = std::thread::spawn(|| darner_hle::achievements::icons::pixels(include_bytes!("defaults.jpg")));
            let (w, h, pixels) = decoded.join().ok()??;
            (w as usize == SIDE && h as usize == 4 * SIDE).then_some(pixels)
        })
        .as_deref()
}

#[test]
fn four_distinct_default_portraits() {
    let dir = std::env::temp_dir().join(format!("darner-defaults-{}", std::process::id()));
    let images = ["main", "p2", "p3", "p4"].map(|id| portrait(&dir, id).unwrap());
    for (i, image) in images.iter().enumerate() {
        assert_eq!(image.len(), LEN);
        assert!(image.chunks_exact(4).all(|p| p[3] == 255), "picture {i} is not opaque");
        assert!(images[..i].iter().all(|other| other != image));
    }
    // Blue first: the second picture's orange sky and fur have far more red than blue.
    let sum = |c: usize| images[1].chunks_exact(4).map(|p| u64::from(p[c])).sum::<u64>();
    assert!(sum(2) > sum(0) * 3 / 2);
    assert!(portrait(&dir, "p5").is_none());
}

pub(super) fn choose(owner: HWND, data: &Path, id: &str) -> Result<bool, ()> {
    let mut buf = vec![0u16; 32768];
    let filter: Vec<_> = "Pictures (PNG, JPEG, BMP)\0*.png;*.jpg;*.jpeg;*.bmp\0\0"
        .encode_utf16()
        .collect();
    // SAFETY: the dialog is synchronous and both buffers outlive the call.
    unsafe {
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = owner;
        dialog.lpstrFile = buf.as_mut_ptr();
        dialog.nMaxFile = buf.len() as u32;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
        if GetOpenFileNameW(&mut dialog) == 0 {
            return if CommDlgExtendedError() == 0 {
                Ok(false)
            } else {
                Err(())
            };
        }
    }
    let end = buf.iter().position(|&c| c == 0).ok_or(())?;
    use std::os::windows::ffi::OsStringExt;
    let src = PathBuf::from(std::ffi::OsString::from_wide(&buf[..end]));
    import(&src, data, id)?;
    Ok(true)
}

fn import(src: &Path, data: &Path, id: &str) -> Result<(), ()> {
    if fs::metadata(src).map_err(|_| ())?.len() > 32 * 1024 * 1024 {
        return Err(());
    }
    let dest = path(data, id);
    let thumb = decode(src)?;
    fs::create_dir_all(dest.parent().ok_or(())?).map_err(|_| ())?;
    let tmp = dest.with_extension("bgra.new");
    fs::write(&tmp, thumb)
        .and_then(|_| fs::rename(&tmp, &dest))
        .map_err(|_| ())
}

fn decode(src: &Path) -> Result<Vec<u8>, ()> {
    let file: Vec<_> = src.as_os_str().encode_wide().chain([0]).collect();
    let mut buf = vec![0u8; LEN];
    let mut token = 0;
    let mut source = null_mut();
    let mut target = null_mut();
    let mut graphics = null_mut();
    let input = GdiplusStartupInput {
        GdiplusVersion: 1,
        SuppressExternalCodecs: 1,
        ..Default::default()
    };
    // SAFETY: all native objects are created and released on this thread, in reverse
    // order, including error paths. The backing pixels remain allocated throughout.
    unsafe {
        if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
            return Err(());
        }
        let result = (|| {
            if GdipCreateBitmapFromFile(file.as_ptr(), &mut source) != 0 {
                return Err(());
            }
            let image = source.cast();
            let (mut w, mut h) = (0, 0);
            if GdipGetImageWidth(image, &mut w) != 0
                || GdipGetImageHeight(image, &mut h) != 0
                || w.min(h) == 0
                || u64::from(w) * u64::from(h) > 64_000_000
            {
                return Err(());
            }
            let size = SIDE as i32;
            const ARGB32: i32 = 0x26200A;
            if GdipCreateBitmapFromScan0(
                size,
                size,
                size * 4,
                ARGB32,
                buf.as_mut_ptr(),
                &mut target,
            ) != 0
                || GdipGetImageGraphicsContext(target.cast(), &mut graphics) != 0
            {
                return Err(());
            }
            GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
            let side = w.min(h);
            if GdipDrawImageRectRectI(
                graphics,
                image,
                0,
                0,
                size,
                size,
                ((w - side) / 2) as i32,
                ((h - side) / 2) as i32,
                side as i32,
                side as i32,
                UnitPixel,
                null(),
                0,
                null_mut(),
            ) != 0
            {
                return Err(());
            }
            Ok(())
        })();
        if !graphics.is_null() {
            GdipDeleteGraphics(graphics);
        }
        if !target.is_null() {
            GdipDisposeImage(target.cast());
        }
        if !source.is_null() {
            GdipDisposeImage(source.cast());
        }
        GdiplusShutdown(token);
        result?;
    }
    Ok(buf)
}

#[test]
fn imports_center_square_and_preserves_it_after_invalid_input() {
    let dir = std::env::temp_dir().join(format!("darner-avatar-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("wide.bmp");
    let mut bmp = vec![0u8; 54 + 120 * 40 * 3];
    bmp[..2].copy_from_slice(b"BM");
    for (i, n) in [
        (2, bmp.len() as u32),
        (10, 54),
        (14, 40),
        (18, 120),
        (22, 40),
        (26, 0x180001),
    ] {
        bmp[i..i + 4].copy_from_slice(&n.to_le_bytes());
    }
    for (i, p) in bmp[54..].chunks_exact_mut(3).enumerate() {
        p[if (40..80).contains(&(i % 120)) { 1 } else { 2 }] = 255;
    }
    fs::write(&file, &bmp).unwrap();
    import(&file, &dir, "p2").unwrap();
    let thumb = load(&dir, "p2").unwrap();
    assert_eq!(portrait(&dir, "p2").unwrap(), thumb);
    for x in [60, 256, 450] {
        let offset = (256 * SIDE + x) * 4;
        assert!(thumb[offset + 1] > 240 && thumb[offset + 3] > 240);
    }
    assert!(load(&dir, "p3").is_none());
    fs::write(&file, b"bad image").unwrap();
    assert!(import(&file, &dir, "p2").is_err());
    assert_eq!(load(&dir, "p2").unwrap(), thumb);
    for p in [file, path(&dir, "p2")] {
        fs::remove_file(p).unwrap();
    }
    for p in [dir.join("profiles/p2"), dir.join("profiles"), dir] {
        let _ = fs::remove_dir(p);
    }
}
