//! Pictures the `image` crate cannot open (HEIC and HEIF photos from phones, AVIF, JPEG XR and
//! the like) are opened with Windows Imaging Component, using the codecs Windows already has.
//! Nothing is installed or downloaded: when a codec is missing, the message says which free
//! extension from the Microsoft Store adds it.
//!
//! macOS: the built-in `sips` tool (which reads HEIC, AVIF and the rest with the codecs macOS
//! has) turns the picture into a PNG in a folder of its own under the temp folder, which is
//! then read with the `image` crate and removed. No shell is involved.

use image::DynamicImage;
#[cfg(windows)]
use image::RgbaImage;
use std::path::Path;

/// Width and height, from the codec, without decoding the picture.
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    #[cfg(windows)]
    {
        win::open(path).ok().and_then(|f| win::size(&f))
    }
    #[cfg(target_os = "macos")]
    {
        mac::size(path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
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
    #[cfg(target_os = "macos")]
    {
        mac::decode(path).ok_or_else(|| missing_codec(kind))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = path;
        Err(missing_codec(kind))
    }
}

/// What to say when the system has no codec for a picture.
pub fn missing_codec(kind: Option<&str>) -> String {
    if cfg!(target_os = "macos") {
        return match kind {
            Some("heif") => "This is a HEIC photo, and I could not open it. Try opening it in Preview and exporting it as a JPEG or PNG.".into(),
            Some("avif") => "This is an AVIF picture, and I could not open it. Try opening it in Preview and exporting it as a PNG.".into(),
            _ => "I could not open this picture.".into(),
        };
    }
    match kind {
        Some("heif") => "This is a HEIC photo. To open it, Windows needs the free HEIF Image Extensions from the Microsoft Store.".into(),
        Some("avif") => "This is an AVIF picture. To open it, Windows needs the free AV1 Video Extension from the Microsoft Store.".into(),
        _ => "I could not open this picture.".into(),
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use image::DynamicImage;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU32, Ordering};

    const SIPS: &str = "/usr/bin/sips";

    /// Width and height as `sips` reads them, without converting the picture.
    pub fn size(path: &Path) -> Option<(u32, u32)> {
        let out = Command::new(SIPS).args(["-g", "pixelWidth", "-g", "pixelHeight"]).arg(path).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let read = |key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key)?.trim().parse::<u32>().ok());
        let (w, h) = (read("pixelWidth:")?, read("pixelHeight:")?);
        (w > 0 && h > 0).then_some((w, h))
    }

    /// A folder of our own under the temp folder, removed when dropped.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Convert to PNG with `sips` and read that.
    pub fn decode(path: &Path) -> Option<DynamicImage> {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("hatchling-sips-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).ok()?;
        let scratch = Scratch(dir);
        let out = scratch.0.join("picture.png");
        let done = Command::new(SIPS)
            .args(["-s", "format", "png"])
            .arg(path)
            .arg("--out")
            .arg(&out)
            .current_dir(&scratch.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()?;
        if !done.success() {
            return None;
        }
        let mut reader = image::ImageReader::open(&out).ok()?;
        reader.set_format(image::ImageFormat::Png);
        reader.decode().ok()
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
