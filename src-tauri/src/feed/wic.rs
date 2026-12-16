//! Pictures the `image` crate cannot open (HEIC and HEIF photos from phones, AVIF, JPEG XR and
//! the like) are opened with Windows Imaging Component, using the codecs Windows already has.
//! Nothing is installed or downloaded: when a codec is missing, the message says which free
//! extension from the Microsoft Store adds it.

use image::{DynamicImage, RgbaImage};
use std::path::Path;

/// Width and height, from the codec, without decoding the picture.
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    #[cfg(windows)]
    {
        win::open(path).ok().and_then(|f| win::size(&f))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// Decode the first frame to RGBA. `Err` holds a message for the person.
pub fn decode(path: &Path, kind: Option<&str>) -> Result<DynamicImage, String> {
    #[cfg(windows)]
    {
        let missing = || missing_codec(kind);
        let frame = win::open(path).map_err(|_| missing())?;
        let (w, h, px) = win::rgba(&frame).ok_or_else(missing)?;
        RgbaImage::from_raw(w, h, px).map(DynamicImage::ImageRgba8).ok_or_else(missing)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(missing_codec(kind))
    }
}

/// What to say when Windows has no codec for a picture.
pub fn missing_codec(kind: Option<&str>) -> String {
    match kind {
        Some("heif") => "This is a HEIC photo. To open it, Windows needs the free HEIF Image Extensions from the Microsoft Store.".into(),
        Some("avif") => "This is an AVIF picture. To open it, Windows needs the free AV1 Video Extension from the Microsoft Store.".into(),
        _ => "I could not open this picture.".into(),
    }
}

#[cfg(windows)]
mod win {
    use std::path::Path;
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICBitmapFrameDecode, IWICBitmapSource, IWICImagingFactory, WICConvertBitmapSource,
        WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::core::HSTRING;

    pub fn open(path: &Path) -> windows::core::Result<IWICBitmapFrameDecode> {
        // SAFETY: COM calls on this thread; every interface is released when dropped.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let decoder = factory.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            decoder.GetFrame(0)
        }
    }

    pub fn size(frame: &IWICBitmapFrameDecode) -> Option<(u32, u32)> {
        let (mut w, mut h) = (0u32, 0u32);
        // SAFETY: plain query on a live frame.
        unsafe { frame.GetSize(&mut w, &mut h).ok()? };
        (w > 0 && h > 0).then_some((w, h))
    }

    pub fn rgba(frame: &IWICBitmapFrameDecode) -> Option<(u32, u32, Vec<u8>)> {
        let (w, h) = size(frame)?;
        if (w as u64) * (h as u64) > 400_000_000 {
            return None;
        }
        // SAFETY: the buffer is exactly stride * height bytes, as CopyPixels needs.
        unsafe {
            let src: IWICBitmapSource = WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, frame).ok()?;
            let stride = w * 4;
            let mut px = vec![0u8; (stride * h) as usize];
            src.CopyPixels(std::ptr::null(), stride, &mut px).ok()?;
            Some((w, h, px))
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_opens_a_bmp_and_says_plainly_when_it_cannot() {
        let dir = crate::feed::testing::TempDir::new("wic");
        let p = dir.path("dot.bmp");
        image::RgbImage::from_pixel(5, 3, image::Rgb([10, 200, 30])).save(&p).unwrap();
        assert_eq!(dimensions(&p), Some((5, 3)));
        let img = decode(&p, None).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(2, 1).0, [10, 200, 30, 255]);
        let junk = dir.path("junk.heic");
        std::fs::write(&junk, b"not a picture at all").unwrap();
        assert!(decode(&junk, Some("heif")).unwrap_err().contains("HEIF Image Extensions"));
    }
}
