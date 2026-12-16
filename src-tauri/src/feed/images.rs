//! Picture chores: convert, resize, shrink and strip hidden info.
//!
//! Decoding is the `image` crate, resizing is `fast_image_resize`, JPEG writing is
//! `jpeg-encoder` (progressive, tuned tables), WebP is `image-webp`, and small PNGs come from
//! reducing to 256 colours with dithering.

use super::naming::{self, write_new};
use super::{Ctx, Fail, Outcome, Res, check_size, fail, file_name, meta};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::path::{Path, PathBuf};

const UNREADABLE: &str = "I could not open this picture.";

/// Width and height from the file header only.
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_dimensions().ok().or_else(|| super::wic::dimensions(path))
}

/// The first bytes of a file.
fn head_of(path: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut head = vec![0u8; 4096];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    head.truncate(n);
    head
}

/// "heif" or "avif" for the pictures that need a Windows codec to open, by their content.
fn codec_kind(path: &Path) -> Option<&'static str> {
    use std::io::Read;
    let mut head = [0u8; 64];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).ok()?;
    match infer::get(&head[..n])?.mime_type() {
        "image/heif" | "image/heic" | "image/heif-sequence" | "image/heic-sequence" => Some("heif"),
        "image/avif" => Some("avif"),
        _ => None,
    }
}

/// What kind of picture the file really is.
#[cfg(test)]
pub fn format_of(path: &Path) -> Option<ImageFormat> {
    ImageReader::open(path).ok()?.with_guessed_format().ok()?.format()
}

/// A decoded picture, upright, with its colour profile if it has one.
pub struct Loaded {
    pub image: DynamicImage,
    pub icc: Option<Vec<u8>>,
    pub format: Option<ImageFormat>,
}

pub fn load_full(path: &Path) -> Res<Loaded> {
    check_size(path)?;
    if super::sniff::kind_of_bytes(&head_of(path), path) == super::Kind::Svg {
        // A drawing: draw it, at least 1024 pixels on its long side.
        let data = std::fs::read(path)?;
        let mut img = super::pictures::draw_svg(&data, path.parent(), None)?;
        if img.width().max(img.height()) < 1024 {
            img = super::pictures::draw_svg(&data, path.parent(), Some(1024))?;
        }
        return Ok(Loaded { image: DynamicImage::ImageRgba8(img), icc: None, format: None });
    }
    match load_own(path) {
        Ok(l) => Ok(l),
        Err(Fail::Cancelled) => Err(Fail::Cancelled),
        // HEIC, AVIF and the rest: the codecs Windows has.
        Err(_) => {
            let kind = codec_kind(path);
            let image = super::wic::decode(path, kind).map_err(Fail::Msg)?;
            Ok(Loaded { image: simple(image), icc: None, format: None })
        }
    }
}

fn load_own(path: &Path) -> Res<Loaded> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(1024 * 1024 * 1024);
    reader.limits(limits);
    let format = reader.format();
    let mut decoder = reader.into_decoder().map_err(|_| Fail::Msg(UNREADABLE.into()))?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let icc = decoder.icc_profile().ok().flatten();
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| Fail::Msg(UNREADABLE.into()))?;
    image.apply_orientation(orientation);
    Ok(Loaded { image: simple(image), icc, format })
}

pub fn load(path: &Path) -> Res<DynamicImage> {
    load_full(path).map(|l| l.image)
}

/// Bring any pixel layout down to 8 bits: grey, grey with alpha, RGB or RGBA.
fn simple(img: DynamicImage) -> DynamicImage {
    use image::ColorType::*;
    match img.color() {
        L8 | La8 | Rgb8 | Rgba8 => img,
        L16 => DynamicImage::ImageLuma8(img.to_luma8()),
        La16 => DynamicImage::ImageLumaA8(img.to_luma_alpha8()),
        c if c.has_alpha() => DynamicImage::ImageRgba8(img.to_rgba8()),
        _ => DynamicImage::ImageRgb8(img.to_rgb8()),
    }
}

pub(super) fn has_real_alpha(img: &DynamicImage) -> bool {
    match img {
        DynamicImage::ImageRgba8(p) => p.pixels().any(|p| p.0[3] != 255),
        DynamicImage::ImageLumaA8(p) => p.pixels().any(|p| p.0[1] != 255),
        _ => false,
    }
}

/// Pixels with any see-through parts laid over white: (bytes, true for grey / false for RGB).
pub fn flat_pixels(img: &DynamicImage) -> (Vec<u8>, bool) {
    let over = |c: u8, a: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8;
    match img {
        DynamicImage::ImageLuma8(p) => (p.as_raw().clone(), true),
        DynamicImage::ImageLumaA8(p) => (p.pixels().map(|p| over(p.0[0], p.0[1])).collect(), true),
        DynamicImage::ImageRgb8(p) => (p.as_raw().clone(), false),
        DynamicImage::ImageRgba8(p) => (p.pixels().flat_map(|p| [over(p.0[0], p.0[3]), over(p.0[1], p.0[3]), over(p.0[2], p.0[3])]).collect(), false),
        other => (other.to_rgb8().into_raw(), false),
    }
}

/// Width, height and channel count from a JPEG's frame header.
pub fn jpeg_info(bytes: &[u8]) -> Option<(u32, u32, u8)> {
    let mut at = 2;
    while at + 4 <= bytes.len() {
        if bytes[at] != 0xFF {
            return None;
        }
        let marker = bytes[at + 1];
        if marker == 0xFF {
            at += 1;
            continue;
        }
        let len = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
        // Baseline, extended and progressive frames. Lossless and arithmetic ones are left out.
        if matches!(marker, 0xC0..=0xC2) {
            let b = bytes.get(at + 4..at + 10)?;
            return Some((u16::from_be_bytes([b[3], b[4]]) as u32, u16::from_be_bytes([b[1], b[2]]) as u32, b[5]));
        }
        if marker == 0xDA {
            return None;
        }
        at += 2 + len;
    }
    None
}

pub fn encode_jpeg(img: &DynamicImage, quality: u8) -> Res<Vec<u8>> {
    encode_jpeg_with(img, quality, None)
}

fn encode_jpeg_with(img: &DynamicImage, quality: u8, icc: Option<&[u8]>) -> Res<Vec<u8>> {
    let (w, h) = (img.width(), img.height());
    if w > 65535 || h > 65535 {
        return fail("This picture is too large to save as JPG.");
    }
    let (pixels, gray) = flat_pixels(img);
    let mut out = Vec::new();
    let mut enc = jpeg_encoder::Encoder::new(&mut out, quality);
    enc.set_progressive(true);
    enc.set_optimized_huffman_tables(true);
    if quality >= 90 {
        enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
    }
    if let Some(icc) = icc {
        let _ = enc.add_icc_profile(icc);
    }
    let color = if gray { jpeg_encoder::ColorType::Luma } else { jpeg_encoder::ColorType::Rgb };
    enc.encode(&pixels, w as u16, h as u16, color).map_err(|_| Fail::Msg("I could not save this picture as JPG.".into()))?;
    Ok(out)
}

pub(super) fn encode_png(img: &DynamicImage, icc: Option<&[u8]>) -> Res<Vec<u8>> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut out = Vec::new();
    let mut enc = PngEncoder::new_with_quality(&mut out, CompressionType::Best, FilterType::Adaptive);
    if let Some(icc) = icc {
        let _ = enc.set_icc_profile(icc.to_vec());
    }
    enc.write_image(img.as_bytes(), img.width(), img.height(), img.color().into()).map_err(|_| Fail::Msg("I could not save this picture as PNG.".into()))?;
    Ok(out)
}

/// WebP. `quality` 100 means without loss.
fn encode_webp(img: &DynamicImage, quality: u8, icc: Option<&[u8]>) -> Res<Vec<u8>> {
    use image_webp::{ColorType, EncoderParams, WebPEncoder};
    let color = match img {
        DynamicImage::ImageLuma8(_) => ColorType::L8,
        DynamicImage::ImageLumaA8(_) => ColorType::La8,
        DynamicImage::ImageRgb8(_) => ColorType::Rgb8,
        _ => ColorType::Rgba8,
    };
    let rgba;
    let bytes: &[u8] = if matches!(color, ColorType::Rgba8) && !matches!(img, DynamicImage::ImageRgba8(_)) {
        rgba = img.to_rgba8();
        rgba.as_raw()
    } else {
        img.as_bytes()
    };
    if img.width() > 16383 || img.height() > 16383 {
        return fail("This picture is too large to save as WebP.");
    }
    let mut out = Vec::new();
    let mut enc = WebPEncoder::new(&mut out);
    let mut params = EncoderParams::default();
    if quality < 100 {
        params.use_lossy = true;
        params.lossy_quality = quality;
    }
    enc.set_params(params);
    if let Some(icc) = icc {
        enc.set_icc_profile(icc.to_vec());
    }
    enc.encode(bytes, img.width(), img.height(), color).map_err(|_| Fail::Msg("I could not save this picture as WebP.".into()))?;
    Ok(out)
}

/// A PNG with at most `colors` colours, dithered so gradients stay smooth.
fn encode_png_palette(img: &DynamicImage, colors: usize) -> Res<Vec<u8>> {
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    // Sample fewer pixels of big pictures when learning the palette; 1 looks at all of them.
    let sample = (w * h / 400_000).clamp(1, 12) as i32;
    let nq = color_quant::NeuQuant::new(sample, colors.clamp(2, 256), rgba.as_raw());
    let palette = nq.color_map_rgba();

    // Floyd-Steinberg dithering, alternating direction each row.
    let mut indices = vec![0u8; w * h];
    let mut err_now = vec![[0f32; 4]; w + 2];
    let mut err_next = vec![[0f32; 4]; w + 2];
    for y in 0..h {
        let rtl = y % 2 == 1;
        for step in 0..w {
            let x = if rtl { w - 1 - step } else { step };
            let p = rgba.get_pixel(x as u32, y as u32).0;
            let e = err_now[x + 1];
            let want = [0, 1, 2, 3].map(|c| (p[c] as f32 + e[c]).clamp(0.0, 255.0));
            let idx = nq.index_of(&want.map(|v| v.round() as u8));
            indices[y * w + x] = idx as u8;
            let got = &palette[idx * 4..idx * 4 + 4];
            let diff = [0, 1, 2, 3].map(|c| want[c] - got[c] as f32);
            let (ahead, behind) = if rtl { (x, x + 2) } else { (x + 2, x) };
            for c in 0..4 {
                err_now[ahead][c] += diff[c] * 7.0 / 16.0;
                err_next[behind][c] += diff[c] * 3.0 / 16.0;
                err_next[x + 1][c] += diff[c] * 5.0 / 16.0;
                err_next[ahead][c] += diff[c] * 1.0 / 16.0;
            }
        }
        std::mem::swap(&mut err_now, &mut err_next);
        err_next.iter_mut().for_each(|e| *e = [0.0; 4]);
    }

    let rgb: Vec<u8> = palette.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
    let alpha: Vec<u8> = palette.chunks_exact(4).map(|c| c[3]).collect();
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Indexed);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::High);
        enc.set_palette(rgb);
        if alpha.iter().any(|a| *a != 255) {
            enc.set_trns(alpha);
        }
        let mut writer = enc.write_header().map_err(|_| Fail::Msg("I could not save this picture as PNG.".into()))?;
        writer.write_image_data(&indices).map_err(|_| Fail::Msg("I could not save this picture as PNG.".into()))?;
    }
    Ok(out)
}

/// Scale to exactly `w` by `h` with a sharp, clean filter.
pub fn resize_to(img: &DynamicImage, w: u32, h: u32) -> Option<DynamicImage> {
    use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
    let mut dst = DynamicImage::new(w.max(1), h.max(1), img.color());
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    Resizer::new().resize(img, &mut dst, &options).ok()?;
    Some(dst)
}

/// Scale so the longer side is `long`. `None` if the picture is already that small.
fn fit_long(img: &DynamicImage, long: u32) -> Option<DynamicImage> {
    let (w, h) = (img.width(), img.height());
    if w.max(h) <= long {
        return None;
    }
    let s = long as f64 / w.max(h) as f64;
    resize_to(img, ((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Fmt {
    Png,
    Jpg,
    Webp,
    Avif,
    Gif,
    Bmp,
    Tiff,
    /// A favicon: the picture at 16 to 256 pixels in one file.
    Ico,
}

impl Fmt {
    pub(super) fn ext(self) -> &'static str {
        match self {
            Fmt::Png => "png",
            Fmt::Jpg => "jpg",
            Fmt::Webp => "webp",
            Fmt::Avif => "avif",
            Fmt::Gif => "gif",
            Fmt::Bmp => "bmp",
            Fmt::Tiff => "tiff",
            Fmt::Ico => "ico",
        }
    }
    fn parse(s: &str) -> Res<Self> {
        match s {
            "png" => Ok(Fmt::Png),
            "jpg" | "jpeg" => Ok(Fmt::Jpg),
            "webp" => Ok(Fmt::Webp),
            "avif" => Ok(Fmt::Avif),
            "gif" => Ok(Fmt::Gif),
            "bmp" => Ok(Fmt::Bmp),
            "tif" | "tiff" => Ok(Fmt::Tiff),
            "ico" => Ok(Fmt::Ico),
            _ => fail("I can save pictures as PNG, JPG, WebP, AVIF, GIF, BMP, TIFF or ICO."),
        }
    }
    /// The format to keep a picture in when the action does not change it.
    pub(super) fn keep(loaded: &Loaded) -> Self {
        match loaded.format {
            Some(ImageFormat::Jpeg) => Fmt::Jpg,
            Some(ImageFormat::WebP) => Fmt::Webp,
            Some(ImageFormat::Png) => Fmt::Png,
            _ if has_real_alpha(&loaded.image) => Fmt::Png,
            _ => Fmt::Jpg,
        }
    }
}

pub(super) fn encode(loaded: &Loaded, image: &DynamicImage, fmt: Fmt, quality: u8) -> Res<Vec<u8>> {
    let icc = loaded.icc.as_deref();
    match fmt {
        Fmt::Jpg => encode_jpeg_with(image, quality, icc),
        Fmt::Png => encode_png(image, icc),
        Fmt::Webp => encode_webp(image, quality, icc),
        Fmt::Avif => encode_avif(image, quality),
        Fmt::Gif => encode_gif(image),
        Fmt::Bmp => encode_plain(image, ImageFormat::Bmp),
        Fmt::Tiff => encode_plain(image, ImageFormat::Tiff),
        Fmt::Ico => encode_ico(image),
    }
}

/// BMP and TIFF, as they are (no quality setting).
fn encode_plain(img: &DynamicImage, format: ImageFormat) -> Res<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    let img = if has_real_alpha(img) { DynamicImage::ImageRgba8(img.to_rgba8()) } else { DynamicImage::ImageRgb8(img.to_rgb8()) };
    img.write_to(&mut out, format).map_err(|_| Fail::Msg("I could not save this picture.".into()))?;
    Ok(out.into_inner())
}

/// A still GIF: 256 colours, picked for this picture.
fn encode_gif(img: &DynamicImage) -> Res<Vec<u8>> {
    if img.width() > 65535 || img.height() > 65535 {
        return fail("This picture is too large to save as GIF.");
    }
    super::media::encode_gif(&[img.to_rgba8()], 0)
}

/// Favicon sizes, each square, the picture fitted in the middle.
const ICO_SIZES: [u32; 6] = [16, 32, 48, 64, 128, 256];

fn encode_ico(img: &DynamicImage) -> Res<Vec<u8>> {
    use image::codecs::ico::{IcoEncoder, IcoFrame};
    let bad = || Fail::Msg("I could not make a favicon of this picture.".into());
    let mut frames = Vec::new();
    for size in ICO_SIZES {
        let s = size as f64 / img.width().max(img.height()) as f64;
        let (w, h) = (((img.width() as f64 * s).round() as u32).clamp(1, size), ((img.height() as f64 * s).round() as u32).clamp(1, size));
        let fitted = resize_to(img, w, h).unwrap_or_else(|| img.clone()).to_rgba8();
        let mut square = image::RgbaImage::new(size, size);
        let (x, y) = ((size - fitted.width().min(size)) / 2, (size - fitted.height().min(size)) / 2);
        image::imageops::overlay(&mut square, &fitted, x as i64, y as i64);
        let frame = IcoFrame::as_png(square.as_raw(), size, size, image::ExtendedColorType::Rgba8).map_err(|_| bad())?;
        frames.push(frame);
    }
    let mut out = Vec::new();
    IcoEncoder::new(&mut out).encode_images(&frames).map_err(|_| bad())?;
    Ok(out)
}

/// AVIF, written by the `ravif` encoder (all Rust, no system library). Slower than the others.
fn encode_avif(img: &DynamicImage, quality: u8) -> Res<Vec<u8>> {
    use image::ImageEncoder;
    use image::codecs::avif::AvifEncoder;
    let bad = || Fail::Msg("I could not save this picture as AVIF.".into());
    if img.width() > 16384 || img.height() > 16384 {
        return fail("This picture is too large to save as AVIF.");
    }
    let mut out = Vec::new();
    // Speed 1 is the slowest and smallest, 10 the fastest. 7 keeps a photo to a few seconds.
    let enc = AvifEncoder::new_with_speed_quality(&mut out, 7, quality.clamp(1, 100));
    if has_real_alpha(img) {
        let rgba = img.to_rgba8();
        enc.write_image(rgba.as_raw(), rgba.width(), rgba.height(), image::ExtendedColorType::Rgba8).map_err(|_| bad())?;
    } else {
        let rgb = img.to_rgb8();
        enc.write_image(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8).map_err(|_| bad())?;
    }
    Ok(out)
}

/// Run `one` on each input. A file that fails stops a single job; in a batch it is skipped
/// and counted, unless every file fails.
pub(super) fn each(inputs: &[PathBuf], ctx: &Ctx, mut one: impl FnMut(&Path) -> Res<PathBuf>) -> Res<(Vec<PathBuf>, usize)> {
    let mut outputs = Vec::new();
    let mut last_error = None;
    for (i, path) in inputs.iter().enumerate() {
        let note = if inputs.len() == 1 { String::new() } else { format!("Picture {} of {}", i + 1, inputs.len()) };
        ctx.tick(i as f32 / inputs.len() as f32, &note)?;
        match one(path) {
            Ok(p) => outputs.push(p),
            Err(Fail::Cancelled) => return Err(Fail::Cancelled),
            Err(e) => last_error = Some(e),
        }
    }
    match (outputs.is_empty(), last_error) {
        (true, Some(e)) => Err(e),
        (true, None) => fail("There is nothing to work on."),
        (false, _) => {
            let skipped = inputs.len() - outputs.len();
            Ok((outputs, skipped))
        }
    }
}

fn total(paths: &[PathBuf]) -> u64 {
    paths.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum()
}

pub(super) fn skipped_note(done: &str, skipped: usize) -> Option<String> {
    match skipped {
        0 => None,
        1 => Some(format!("{done}. 1 was skipped")),
        n => Some(format!("{done}. {n} were skipped")),
    }
}

pub fn convert(inputs: &[PathBuf], format: &str, ctx: &Ctx) -> Res<Outcome> {
    let fmt = Fmt::parse(format)?;
    let (outputs, skipped) = each(inputs, ctx, |path| {
        let loaded = load_full(path)?;
        ctx.check()?;
        let quality = match fmt {
            Fmt::Jpg => 90,
            Fmt::Avif => 80,
            _ => 100,
        };
        let bytes = encode(&loaded, &loaded.image, fmt, quality)?;
        write_new(&ctx.dir_for(path), &naming::stem(path), fmt.ext(), &bytes)
    })?;
    Ok(Outcome { note: skipped_note(&format!("{} converted", outputs.len()), skipped), outputs, ..Default::default() })
}

pub fn resize(inputs: &[PathBuf], size: &str, ctx: &Ctx) -> Res<Outcome> {
    let (outputs, skipped) = each(inputs, ctx, |path| {
        let loaded = load_full(path)?;
        let (w, h) = (loaded.image.width(), loaded.image.height());
        let long = match size {
            "half" => w.max(h) / 2,
            "quarter" => w.max(h) / 4,
            n => n.parse::<u32>().map_err(|_| Fail::Msg("I do not know that size.".into()))?,
        }
        .max(1);
        ctx.check()?;
        let Some(small) = fit_long(&loaded.image, long) else {
            return fail(format!("{} is already that small.", file_name(path)));
        };
        let fmt = Fmt::keep(&loaded);
        let bytes = encode(&loaded, &small, fmt, if fmt == Fmt::Png { 100 } else { 88 })?;
        write_new(&ctx.dir_for(path), &format!("{}-{}", naming::stem(path), small.width().max(small.height())), fmt.ext(), &bytes)
    })?;
    let note = if outputs.len() == 1 && skipped == 0 {
        dimensions(&outputs[0]).map(|(w, h)| format!("{w} x {h}"))
    } else {
        skipped_note(&format!("{} resized", outputs.len()), skipped)
    };
    Ok(Outcome { note, outputs, ..Default::default() })
}

pub fn shrink(inputs: &[PathBuf], level: &str, ctx: &Ctx) -> Res<Outcome> {
    let (jpeg_q, colors) = match level {
        "light" => (86, 0),
        "small" => (58, 96),
        _ => (74, 256),
    };
    let mut before = 0u64;
    let (outputs, skipped) = each(inputs, ctx, |path| {
        let size = std::fs::metadata(path)?.len();
        let loaded = load_full(path)?;
        ctx.check()?;
        let (bytes, ext) = match Fmt::keep(&loaded) {
            Fmt::Png if colors == 0 => (encode_png(&loaded.image, loaded.icc.as_deref())?, "png"),
            Fmt::Png => (encode_png_palette(&loaded.image, colors)?, "png"),
            Fmt::Webp => (encode_webp(&loaded.image, jpeg_q, loaded.icc.as_deref())?, "webp"),
            _ => (encode_jpeg_with(&loaded.image, jpeg_q, loaded.icc.as_deref())?, "jpg"),
        };
        if bytes.len() as f64 > size as f64 * 0.97 {
            return fail(format!("{} is already as small as I can make it.", file_name(path)));
        }
        before += size;
        write_new(&ctx.dir_for(path), &format!("{}-small", naming::stem(path)), ext, &bytes)
    })?;
    let after = total(&outputs);
    Ok(Outcome { saved: Some((before, after)), note: skipped_note(&format!("{} shrunk", outputs.len()), skipped), outputs, ..Default::default() })
}

pub fn strip(inputs: &[PathBuf], ctx: &Ctx) -> Res<Outcome> {
    let mut found = meta::Removed::default();
    let (outputs, skipped) = each(inputs, ctx, |path| {
        check_size(path)?;
        let bytes = std::fs::read(path)?;
        let Some((clean, removed)) = meta::strip(&bytes) else {
            return fail("I can strip info from JPG, PNG and WebP pictures.");
        };
        if !removed.any() {
            return fail(format!("{} has no hidden info to remove.", file_name(path)));
        }
        found.location |= removed.location;
        found.camera |= removed.camera;
        found.other |= removed.other;
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "jpg".into());
        write_new(&ctx.dir_for(path), &format!("{}-clean", naming::stem(path)), &ext, &clean)
    })?;
    let note = skipped_note(found.describe(), skipped).unwrap_or_else(|| found.describe().to_string());
    Ok(Outcome { outputs, note: Some(note), ..Default::default() })
}

// ---------- Thumbnails for the result card ----------

pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// A small picture of `img` as a data URL, at most `max` pixels on its longer side.
pub fn thumb_of(img: &DynamicImage, max: u32) -> Option<String> {
    let small = fit_long(img, max).unwrap_or_else(|| img.clone());
    if has_real_alpha(&small) {
        let mut out = Vec::new();
        small.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png).ok()?;
        Some(format!("data:image/png;base64,{}", base64(&out)))
    } else {
        Some(format!("data:image/jpeg;base64,{}", base64(&encode_jpeg(&small, 82).ok()?)))
    }
}

/// A thumbnail of a picture file, or `None` if it is not a picture we can open quickly.
pub fn thumb(path: &Path, max: u32) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > 60 * 1024 * 1024 {
        return None;
    }
    thumb_of(&load(path).ok()?, max)
}

#[cfg(test)]
mod tests {
    use super::super::pdf::tests::noisy;
    use super::super::testing::*;
    use super::*;
    use serde_json::json;

    fn photo(path: &Path, w: u32, h: u32, quality: u8) {
        std::fs::write(path, encode_jpeg(&DynamicImage::ImageRgb8(noisy(w, h)), quality).unwrap()).unwrap();
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn convert_to_each_format() {
        let dir = TempDir::new("img-convert");
        let src = dir.path("pic.png");
        image::RgbaImage::from_fn(64, 48, |x, y| image::Rgba([(x * 4) as u8, (y * 5) as u8, 60, if x < 32 { 255 } else { 0 }])).save(&src).unwrap();
        let before = std::fs::read(&src).unwrap();
        for (format, kind) in [("jpg", ImageFormat::Jpeg), ("webp", ImageFormat::WebP), ("png", ImageFormat::Png)] {
            let out = run_now("img.convert", &[src.clone()], json!({ "format": format })).unwrap();
            let p = &out.outputs[0];
            assert_eq!(format_of(p), Some(kind), "{format}");
            assert_eq!(dimensions(p), Some((64, 48)));
            let expected = if format == "png" { "pic-1.png".to_string() } else { format!("pic.{format}") };
            assert_eq!(p.file_name().unwrap().to_string_lossy(), expected);
        }
        // JPG has no see-through pixels: they are laid over white.
        let jpg = load(&dir.path("pic.jpg")).unwrap().to_rgb8();
        assert!(jpg.get_pixel(60, 10).0.iter().all(|c| *c > 240));
        // WebP and PNG keep them.
        assert_eq!(load(&dir.path("pic.webp")).unwrap().to_rgba8().get_pixel(60, 10).0[3], 0);
        assert_eq!(std::fs::read(&src).unwrap(), before, "the input is untouched");
        for (format, kind) in [("gif", ImageFormat::Gif), ("bmp", ImageFormat::Bmp), ("tiff", ImageFormat::Tiff)] {
            let out = run_now("img.convert", &[src.clone()], json!({ "format": format })).unwrap();
            assert_eq!(format_of(&out.outputs[0]), Some(kind), "{format}");
            assert_eq!(dimensions(&out.outputs[0]), Some((64, 48)), "{format}");
        }
        assert!(run_now("img.convert", &[src], json!({ "format": "psd" })).is_err());
    }

    #[test]
    fn a_favicon_holds_every_size_and_keeps_the_shape() {
        let dir = TempDir::new("img-ico");
        let src = dir.path("logo.png");
        image::RgbaImage::from_pixel(300, 150, image::Rgba([200, 30, 30, 255])).save(&src).unwrap();
        let out = run_now("img.convert", &[src], json!({ "format": "ico" })).unwrap();
        let bytes = std::fs::read(&out.outputs[0]).unwrap();
        assert_eq!(&bytes[..4], &[0, 0, 1, 0]);
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]) as usize, ICO_SIZES.len());
        // The image crate opens the largest one: 256 square, the wide logo in the middle.
        let ico = load(&out.outputs[0]).unwrap().to_rgba8();
        assert_eq!(ico.dimensions(), (256, 256));
        assert_eq!(ico.get_pixel(128, 128).0, [200, 30, 30, 255]);
        assert_eq!(ico.get_pixel(128, 10).0[3], 0);
    }

    #[test]
    fn an_svg_drawing_converts_like_a_picture() {
        let dir = TempDir::new("img-svg");
        let src = dir.path("mark.svg");
        std::fs::write(&src, r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#0a8"/></svg>"##).unwrap();
        let out = run_now("img.convert", &[src], json!({ "format": "jpg" })).unwrap();
        assert_eq!(format_of(&out.outputs[0]), Some(ImageFormat::Jpeg));
        assert_eq!(dimensions(&out.outputs[0]), Some((1024, 512)));
    }

    #[test]
    fn resize_keeps_shape_and_format() {
        let dir = TempDir::new("img-resize");
        let src = dir.path("wide.jpg");
        photo(&src, 3000, 1500, 90);
        let out = run_now("img.resize", &[src.clone()], json!({ "size": "1080" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "wide-1080.jpg");
        assert_eq!(dimensions(&out.outputs[0]), Some((1080, 540)));
        assert_eq!(out.note.as_deref(), Some("1080 x 540"));
        let half = run_now("img.resize", &[src.clone()], json!({ "size": "half" })).unwrap();
        assert_eq!(dimensions(&half.outputs[0]), Some((1500, 750)));
        // Never made bigger.
        let small = dir.path("small.png");
        image::RgbImage::new(200, 100).save(&small).unwrap();
        assert_eq!(run_now("img.resize", &[small.clone()], json!({ "size": "1080" })).unwrap_err(), Fail::Msg("small.png is already that small.".into()));
        // In a batch the small one is skipped and the rest are done.
        let both = run_now("img.resize", &[small, src], json!({ "size": "1080" })).unwrap();
        assert_eq!(both.outputs.len(), 1);
        assert_eq!(both.note.as_deref(), Some("1 resized. 1 was skipped"));
    }

    #[test]
    fn shrink_makes_jpegs_and_pngs_smaller() {
        let dir = TempDir::new("img-shrink");
        let jpg = dir.path("photo.jpg");
        photo(&jpg, 1200, 800, 97);
        let out = run_now("img.shrink", &[jpg.clone()], json!({ "level": "balanced" })).unwrap();
        let (before, after) = out.saved.unwrap();
        assert_eq!(before, std::fs::metadata(&jpg).unwrap().len());
        assert!(after * 2 < before, "{before} to {after}");
        assert_eq!(dimensions(&out.outputs[0]), Some((1200, 800)), "same size on screen");
        assert_eq!(out.outputs[0].file_name().unwrap(), "photo-small.jpg");

        let png = dir.path("shot.png");
        DynamicImage::ImageRgb8(noisy(600, 400)).save(&png).unwrap();
        let out = run_now("img.shrink", &[png.clone()], json!({ "level": "balanced" })).unwrap();
        let (before, after) = out.saved.unwrap();
        assert!(after * 2 < before, "{before} to {after}");
        assert_eq!(format_of(&out.outputs[0]), Some(ImageFormat::Png));
        // Still looks like the original: the average error per channel stays small.
        let (a, b) = (load(&png).unwrap().to_rgb8(), load(&out.outputs[0]).unwrap().to_rgb8());
        let err: u64 = a.as_raw().iter().zip(b.as_raw()).map(|(x, y)| x.abs_diff(*y) as u64).sum();
        assert!(err / (a.as_raw().len() as u64) < 12, "average error {}", err / a.as_raw().len() as u64);
    }

    #[test]
    fn shrink_refuses_when_nothing_is_gained() {
        let dir = TempDir::new("img-shrink-none");
        let jpg = dir.path("tiny.jpg");
        photo(&jpg, 400, 300, 30);
        assert_eq!(run_now("img.shrink", &[jpg], json!({ "level": "light" })).unwrap_err(), Fail::Msg("tiny.jpg is already as small as I can make it.".into()));
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn strip_writes_a_clean_copy() {
        let dir = TempDir::new("img-strip");
        let jpg = dir.path("holiday.JPG");
        let plain = encode_jpeg(&DynamicImage::ImageRgb8(noisy(80, 60)), 85).unwrap();
        std::fs::write(&jpg, meta::tests::with_segments(&plain, &[(0xE1, meta::tests::exif_body(1, true))])).unwrap();
        let out = run_now("img.strip", &[jpg.clone()], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "holiday-clean.jpg");
        assert_eq!(out.note.as_deref(), Some("Location and camera data removed"));
        assert_eq!(std::fs::read(&out.outputs[0]).unwrap(), plain);
        // A clean picture has nothing to remove.
        assert_eq!(run_now("img.strip", &[out.outputs[0].clone()], json!({})).unwrap_err(), Fail::Msg("holiday-clean.jpg has no hidden info to remove.".into()));
    }

    #[test]
    fn turned_photos_load_upright() {
        let dir = TempDir::new("img-turn");
        let jpg = dir.path("turned.jpg");
        let plain = encode_jpeg(&DynamicImage::ImageRgb8(noisy(80, 40)), 85).unwrap();
        std::fs::write(&jpg, meta::tests::with_segments(&plain, &[(0xE1, meta::tests::exif_body(6, false))])).unwrap();
        assert_eq!(jpeg_info(&plain), Some((80, 40, 3)));
        let img = load(&jpg).unwrap();
        assert_eq!((img.width(), img.height()), (40, 80), "orientation 6 is a quarter turn");
        let out = run_now("img.convert", &[jpg], json!({ "format": "png" })).unwrap();
        assert_eq!(dimensions(&out.outputs[0]), Some((40, 80)));
    }

    #[test]
    fn thumbnails_are_small_data_urls() {
        let dir = TempDir::new("img-thumb");
        let jpg = dir.path("big.jpg");
        photo(&jpg, 900, 600, 85);
        let url = thumb(&jpg, 96).unwrap();
        assert!(url.starts_with("data:image/jpeg;base64,"));
        assert!(url.len() < 12_000);
        assert!(thumb(&dir.path("nope.jpg"), 96).is_none());
    }

    #[test]
    fn broken_picture_fails_plainly() {
        let dir = TempDir::new("img-bad");
        let bad = dir.path("bad.png");
        std::fs::write(&bad, b"\x89PNG\r\n\x1a\nnot a real png").unwrap();
        assert_eq!(run_now("img.convert", &[bad], json!({ "format": "jpg" })).unwrap_err(), Fail::Msg(UNREADABLE.into()));
    }
}
