//! The achievements page's pictures, one a achievement: built into the program
//! (`build.rs`, from a folder outside the repository) or read from
//! `%LOCALAPPDATA%\darner\Achievements\icons\<id>.png`, decoded by Windows' own
//! imaging component into `SIZE` square straight-alpha BGRA. Credited in NOTICE.md.

use std::path::Path;

include!(concat!(env!("OUT_DIR"), "/achievement_icons.rs"));

/// Pixels a side, as decoded.
pub const SIZE: u32 = 128;

/// The pictures, by index (id - 1): built in first, then the folder.
pub fn load() -> Vec<Option<Vec<u8>>> {
    let folder = super::file().map(|f| f.with_file_name("icons"));
    let mut found = 0;
    let icons: Vec<Option<Vec<u8>>> = (0..super::COUNT)
        .map(|i| {
            let picture = EMBEDDED[i].and_then(|bytes| decode(Source::Bytes(bytes)).ok()).or_else(|| {
                let path = folder.as_ref()?.join(format!("{}.png", i + 1));
                path.is_file().then(|| decode(Source::File(&path)).ok()).flatten()
            });
            found += usize::from(picture.is_some());
            picture
        })
        .collect();
    tracing::info!(found, built_in = EMBEDDED.iter().flatten().count(), "achievements: pictures read");
    icons
}

enum Source<'a> {
    Bytes(&'a [u8]),
    File(&'a Path),
}

#[cfg(windows)]
fn decode(source: Source<'_>) -> windows::core::Result<Vec<u8>> {
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource,
        IWICImagingFactory, IWICPalette, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::core::{Interface, PCWSTR};
    // SAFETY: COM calls on this thread; the bytes and the path outlive the decoder,
    // which is dropped before they are.
    unsafe {
        // Already initialised another way is fine too.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = match source {
            Source::Bytes(bytes) => {
                let stream = factory.CreateStream()?;
                stream.InitializeFromMemory(bytes)?;
                factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?
            }
            Source::File(path) => {
                use std::os::windows::ffi::OsStrExt;
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
                factory.CreateDecoderFromFilename(PCWSTR(wide.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?
            }
        };
        let frame = decoder.GetFrame(0)?;
        // Scaled premultiplied, so edges do not pick up the colour behind clear pixels.
        let to_pre = factory.CreateFormatConverter()?;
        to_pre.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None::<&IWICPalette>, 0.0, WICBitmapPaletteTypeCustom)?;
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&to_pre, SIZE, SIZE, WICBitmapInterpolationModeFant)?;
        let to_straight = factory.CreateFormatConverter()?;
        to_straight.Initialize(&scaler, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None::<&IWICPalette>, 0.0, WICBitmapPaletteTypeCustom)?;
        let source: IWICBitmapSource = to_straight.cast()?;
        let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
        source.CopyPixels(std::ptr::null(), SIZE * 4, &mut pixels)?;
        Ok(pixels)
    }
}

#[cfg(not(windows))]
fn decode(_: Source<'_>) -> Result<Vec<u8>, ()> {
    Err(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_manifest_has_a_slot_for_every_achievement() {
        assert_eq!(super::EMBEDDED.len(), super::super::COUNT);
    }

    #[cfg(windows)]
    #[test]
    fn a_built_in_picture_decodes_to_the_page_size() {
        if let Some(bytes) = super::EMBEDDED.iter().flatten().next() {
            let px = super::decode(super::Source::Bytes(bytes)).expect("decodes");
            assert_eq!(px.len(), (super::SIZE * super::SIZE * 4) as usize);
        }
    }
}
