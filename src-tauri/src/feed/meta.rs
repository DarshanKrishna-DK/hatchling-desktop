//! Remove hidden info (location, camera, software, comments) from pictures without touching
//! the picture itself: the image data is copied byte for byte, so nothing is recompressed.
//!
//! JPEG: drops EXIF, XMP, IPTC and comment segments, keeps the colour profile. If the photo
//! was taken turned, a tiny EXIF block with only the turn is written back so it still shows
//! the right way up. Anything after the end of the picture (such as a hidden video clip) is
//! cut off.
//! PNG: drops text, time and EXIF chunks. WebP: drops EXIF and XMP chunks.

/// What was found and removed.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Removed {
    pub location: bool,
    pub camera: bool,
    pub other: bool,
}

impl Removed {
    pub fn any(&self) -> bool {
        self.location || self.camera || self.other
    }
    pub fn describe(&self) -> &'static str {
        match (self.location, self.camera) {
            (true, _) => "Location and camera data removed",
            (false, true) => "Camera data removed",
            _ => "Hidden info removed",
        }
    }
}

/// The cleaned file and what was removed, or `None` when this kind of file is not handled.
pub fn strip(bytes: &[u8]) -> Option<(Vec<u8>, Removed)> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        strip_jpeg(bytes)
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        strip_png(bytes)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        strip_webp(bytes)
    } else {
        None
    }
}

// ---------- EXIF (TIFF) ----------

struct Tiff<'a> {
    data: &'a [u8],
    le: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let b = self.data.get(at..at + 2)?;
        Some(if self.le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    }
    fn u32(&self, at: usize) -> Option<u32> {
        let b = self.data.get(at..at + 4)?;
        Some(if self.le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) })
    }
}

/// (orientation, has GPS) from a TIFF block as found in EXIF.
fn read_exif(tiff: &[u8]) -> (Option<u16>, bool) {
    let le = match tiff.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return (None, false),
    };
    let t = Tiff { data: tiff, le };
    let Some(ifd) = t.u32(4).map(|v| v as usize) else { return (None, false) };
    let Some(count) = t.u16(ifd) else { return (None, false) };
    let (mut orientation, mut gps) = (None, false);
    for i in 0..count as usize {
        let at = ifd + 2 + i * 12;
        match t.u16(at) {
            Some(0x0112) => orientation = t.u16(at + 8).filter(|v| (1..=8).contains(v)),
            Some(0x8825) => gps = true,
            Some(_) => {}
            None => break,
        }
    }
    (orientation, gps)
}

/// An EXIF segment body that says only how the picture is turned.
fn orientation_exif(orientation: u16) -> Vec<u8> {
    let mut v = b"Exif\0\0".to_vec();
    v.extend_from_slice(b"II*\0"); // little endian TIFF
    v.extend_from_slice(&8u32.to_le_bytes()); // first IFD right after the header
    v.extend_from_slice(&1u16.to_le_bytes()); // one entry
    v.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation
    v.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    v.extend_from_slice(&1u32.to_le_bytes()); // one value
    v.extend_from_slice(&orientation.to_le_bytes());
    v.extend_from_slice(&[0, 0]);
    v.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
    v
}

// ---------- JPEG ----------

/// How the photo is turned, from its EXIF (1 means upright). `None` when it does not say.
pub fn jpeg_orientation(bytes: &[u8]) -> Option<u16> {
    let mut found = None;
    walk_jpeg_header(bytes, |marker, body| {
        if marker == 0xE1 && body.starts_with(b"Exif\0\0") {
            found = read_exif(&body[6..]).0;
        }
    });
    found
}

/// Call `f(marker, body)` for each segment before the image data. Returns the offset of the
/// start of scan marker.
fn walk_jpeg_header<'a>(bytes: &'a [u8], mut f: impl FnMut(u8, &'a [u8])) -> Option<usize> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xFF {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        match marker {
            0xFF => at += 1, // padding
            0xDA => return Some(at),
            0xD9 => return None,
            0x01 | 0xD0..=0xD7 => at += 2,
            _ => {
                let len = u16::from_be_bytes([*bytes.get(at + 2)?, *bytes.get(at + 3)?]) as usize;
                if len < 2 {
                    return None;
                }
                f(marker, bytes.get(at + 4..at + 2 + len)?);
                at += 2 + len;
            }
        }
    }
}

/// The offset just past the end of image marker, walking the compressed data from the first
/// start of scan at `sos`.
fn jpeg_end(bytes: &[u8], sos: usize) -> usize {
    let mut at = sos;
    loop {
        // At a marker with a length (SOS, or tables between scans).
        let Some(len) = bytes.get(at + 2..at + 4).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize) else { return bytes.len() };
        let is_scan = bytes[at + 1] == 0xDA;
        at += 2 + len;
        if !is_scan {
            if bytes.get(at) != Some(&0xFF) {
                return bytes.len();
            }
            continue;
        }
        // Compressed data: runs until a marker that is not a restart or a stuffed zero.
        loop {
            match bytes.get(at..at + 2) {
                None => return bytes.len(),
                Some([0xFF, 0xD9]) => return at + 2,
                Some([0xFF, 0x00]) | Some([0xFF, 0xD0..=0xD7]) => at += 2,
                Some([0xFF, 0xFF]) => at += 1,
                Some([0xFF, _]) => break,
                Some(_) => at += 1,
            }
        }
    }
}

fn strip_jpeg(bytes: &[u8]) -> Option<(Vec<u8>, Removed)> {
    let mut removed = Removed::default();
    let mut kept: Vec<(u8, &[u8])> = Vec::new();
    let mut orientation = None;
    let sos = walk_jpeg_header(bytes, |marker, body| {
        let drop = match marker {
            0xE1 => {
                if body.starts_with(b"Exif\0\0") {
                    let (o, gps) = read_exif(&body[6..]);
                    orientation = o.or(orientation);
                    // The bare turn this module writes itself is not hidden info.
                    removed.camera |= o.map(|o| body != orientation_exif(o).as_slice()).unwrap_or(true);
                    removed.location |= gps;
                } else {
                    removed.other = true; // XMP
                }
                true
            }
            0xE2 => !body.starts_with(b"ICC_PROFILE\0"), // keep colour profiles
            0xE0 | 0xEE => false,                         // JFIF header, Adobe colour transform
            0xE3..=0xED | 0xEF | 0xFE => true,            // maker blocks, IPTC, comments
            _ => false,
        };
        if drop {
            if !matches!(marker, 0xE1) {
                removed.other = true;
            }
        } else {
            kept.push((marker, body));
        }
    })?;
    let end = jpeg_end(bytes, sos);
    if end < bytes.len() {
        removed.other = true;
    }

    let mut out = Vec::with_capacity(end);
    out.extend_from_slice(&[0xFF, 0xD8]);
    let mut wrote_exif = false;
    let put = |out: &mut Vec<u8>, marker: u8, body: &[u8]| {
        out.extend_from_slice(&[0xFF, marker]);
        out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(body);
    };
    for (marker, body) in kept {
        // The turn goes right after the JFIF header, or first.
        if !wrote_exif && marker != 0xE0 {
            if let Some(o) = orientation.filter(|o| *o != 1) {
                put(&mut out, 0xE1, &orientation_exif(o));
            }
            wrote_exif = true;
        }
        put(&mut out, marker, body);
    }
    out.extend_from_slice(&bytes[sos..end]);
    Some((out, removed))
}

// ---------- PNG ----------

fn strip_png(bytes: &[u8]) -> Option<(Vec<u8>, Removed)> {
    let mut removed = Removed::default();
    let mut out = bytes[..8].to_vec();
    let mut at = 8;
    while at + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[at..at + 4].try_into().ok()?) as usize;
        let kind = &bytes[at + 4..at + 8];
        let end = at.checked_add(12)?.checked_add(len)?;
        if end > bytes.len() {
            return None;
        }
        match kind {
            b"tEXt" | b"zTXt" | b"iTXt" | b"tIME" => removed.other = true,
            b"eXIf" => {
                removed.camera = true;
                removed.location |= read_exif(&bytes[at + 8..at + 8 + len]).1;
            }
            _ => out.extend_from_slice(&bytes[at..end]),
        }
        at = end;
        if kind == b"IEND" {
            break;
        }
    }
    if at < bytes.len() {
        removed.other = true; // junk after the end of the picture
    }
    Some((out, removed))
}

// ---------- WebP ----------

fn strip_webp(bytes: &[u8]) -> Option<(Vec<u8>, Removed)> {
    let mut removed = Removed::default();
    let mut body: Vec<u8> = b"WEBP".to_vec();
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let kind = &bytes[at..at + 4];
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
        let end = (at + 8).checked_add(len + (len & 1))?.min(bytes.len());
        match kind {
            b"EXIF" => {
                removed.camera = true;
                let data = bytes.get(at + 8..at + 8 + len)?;
                let tiff = data.strip_prefix(b"Exif\0\0").unwrap_or(data);
                removed.location |= read_exif(tiff).1;
            }
            b"XMP " => removed.other = true,
            b"VP8X" => {
                let start = body.len();
                body.extend_from_slice(&bytes[at..end]);
                // Clear the "has EXIF" and "has XMP" flags.
                if let Some(flags) = body.get_mut(start + 8) {
                    *flags &= !0x0C;
                }
            }
            _ => body.extend_from_slice(&bytes[at..end]),
        }
        at = end;
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Some((out, removed))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// An EXIF segment body with an orientation and, if asked, a GPS block.
    pub fn exif_body(orientation: u16, gps: bool) -> Vec<u8> {
        let mut v = b"Exif\0\0MM\0*\0\0\0\x08".to_vec();
        let entries: u16 = if gps { 3 } else { 2 };
        v.extend_from_slice(&entries.to_be_bytes());
        // Make (ASCII, 4 bytes inline)
        v.extend_from_slice(&[0x01, 0x0F, 0, 2, 0, 0, 0, 4, b'C', b'a', b'm', 0]);
        // Orientation (SHORT)
        v.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1]);
        v.extend_from_slice(&orientation.to_be_bytes());
        v.extend_from_slice(&[0, 0]);
        if gps {
            v.extend_from_slice(&[0x88, 0x25, 0, 4, 0, 0, 0, 1, 0, 0, 0, 0x40]);
        }
        v.extend_from_slice(&[0, 0, 0, 0]);
        v
    }

    /// Put extra segments right after the start of a JPEG.
    pub fn with_segments(jpeg: &[u8], segments: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut out = jpeg[..2].to_vec();
        for (marker, body) in segments {
            out.extend_from_slice(&[0xFF, *marker]);
            out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
            out.extend_from_slice(body);
        }
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    fn jpeg() -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(40, 24, |x, y| image::Rgb([(x * 6) as u8, (y * 10) as u8, 90])));
        super::super::images::encode_jpeg(&img, 85).unwrap()
    }

    #[test]
    fn jpeg_loses_exif_keeps_pixels_and_turn() {
        let plain = jpeg();
        let mut icc = b"ICC_PROFILE\0\x01\x01".to_vec();
        icc.extend_from_slice(&[7u8; 20]);
        let mut tagged = with_segments(&plain, &[(0xE1, exif_body(6, true)), (0xE1, b"http://ns.adobe.com/xap/1.0/\0<x/>".to_vec()), (0xE2, icc.clone()), (0xFE, b"made by hand".to_vec())]);
        tagged.extend_from_slice(b"hidden clip after the picture");
        assert_eq!(jpeg_orientation(&tagged), Some(6));

        let (clean, removed) = strip(&tagged).unwrap();
        assert_eq!(removed, Removed { location: true, camera: true, other: true });
        assert_eq!(removed.describe(), "Location and camera data removed");
        let has = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).any(|w| w == needle);
        assert!(!has(&clean, b"Cam") && !has(&clean, b"adobe") && !has(&clean, b"made by hand") && !has(&clean, b"hidden clip"));
        assert!(has(&clean, &icc), "the colour profile stays");
        assert_eq!(jpeg_orientation(&clean), Some(6), "the turn is kept so the photo still shows upright");
        // The picture itself is the same, byte for byte.
        let a = image::load_from_memory(&plain).unwrap().to_rgb8();
        let b = image::load_from_memory(&clean).unwrap().to_rgb8();
        assert_eq!(a.as_raw(), b.as_raw());
        assert_eq!(clean.last_chunk::<2>(), Some(&[0xFF, 0xD9]));

        // Cleaning again finds nothing: the turn it wrote itself does not count.
        let (again, removed) = strip(&clean).unwrap();
        assert_eq!(again, clean);
        assert!(!removed.any());
    }

    #[test]
    fn clean_jpeg_reports_nothing() {
        let plain = jpeg();
        let (clean, removed) = strip(&plain).unwrap();
        assert!(!removed.any());
        assert_eq!(clean, plain);
        assert_eq!(jpeg_orientation(&plain), None);
    }

    #[test]
    fn png_loses_text_chunks() {
        let mut png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png, 4, 4);
            enc.set_color(png::ColorType::Rgb);
            enc.add_text_chunk("Author".into(), "Somebody Secret".into()).unwrap();
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[120u8; 48]).unwrap();
        }
        assert!(png.windows(15).any(|w| w == b"Somebody Secret"));
        let (clean, removed) = strip(&png).unwrap();
        assert!(removed.other && !removed.location);
        assert!(!clean.windows(15).any(|w| w == b"Somebody Secret"));
        let img = image::load_from_memory(&clean).unwrap().to_rgb8();
        assert_eq!(img.as_raw(), &[120u8; 48]);
        assert!(!strip(&clean).unwrap().1.any());
    }

    #[test]
    fn webp_loses_exif_and_xmp() {
        let chunk = |kind: &[u8; 4], data: &[u8]| {
            let mut v = kind.to_vec();
            v.extend_from_slice(&(data.len() as u32).to_le_bytes());
            v.extend_from_slice(data);
            if data.len() % 2 == 1 {
                v.push(0);
            }
            v
        };
        let mut body = b"WEBP".to_vec();
        body.extend(chunk(b"VP8X", &[0x0C, 0, 0, 0, 3, 0, 0, 3, 0, 0]));
        body.extend(chunk(b"VP8L", &[1, 2, 3, 4, 5]));
        body.extend(chunk(b"EXIF", &exif_body(1, true)[6..]));
        body.extend(chunk(b"XMP ", b"<secret/>"));
        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&(body.len() as u32).to_le_bytes());
        webp.extend(body);

        let (clean, removed) = strip(&webp).unwrap();
        assert_eq!(removed, Removed { location: true, camera: true, other: true });
        assert!(!clean.windows(6).any(|w| w == b"secret"));
        assert_eq!(u32::from_le_bytes(clean[4..8].try_into().unwrap()) as usize, clean.len() - 8);
        assert_eq!(clean[20] & 0x0C, 0, "the flags no longer promise EXIF or XMP");
        assert!(clean.windows(4).any(|w| w == b"VP8L"));
    }

    #[test]
    fn other_files_are_not_handled() {
        assert!(strip(b"GIF89a....").is_none());
        assert!(strip(b"").is_none());
    }
}
