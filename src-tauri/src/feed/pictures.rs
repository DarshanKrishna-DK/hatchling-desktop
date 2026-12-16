//! More picture chores: crop to a shape, turn and flip, cut out a plain background, sizes for
//! social sites, the main colours of a picture, and drawing an SVG as a PNG.

use super::images::{self, Fmt, each, encode, encode_png, load_full, skipped_note};
use super::naming::{self, write_new};
use super::{Ctx, Fail, Outcome, Res, fail, file_name};
use image::{DynamicImage, RgbaImage};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// AVIF is written by an encoder built into the app, so it is there on every computer.
pub fn can_avif() -> bool {
    true
}

fn quality(fmt: Fmt) -> u8 {
    match fmt {
        Fmt::Png => 100,
        Fmt::Avif => 80,
        _ => 90,
    }
}

// ---------- Crop ----------

/// The biggest box of the shape `a:b` that fits in `w` by `h`, in the middle: (x, y, w, h).
pub fn centre_box(w: u32, h: u32, a: u32, b: u32) -> (u32, u32, u32, u32) {
    let (a, b) = (a.max(1) as u64, b.max(1) as u64);
    let (w64, h64) = (w as u64, h as u64);
    let (cw, ch) = if w64 * b > h64 * a { (((h64 * a + b / 2) / b).clamp(1, w64), h64) } else { (w64, ((w64 * b + a / 2) / a).clamp(1, h64)) };
    (((w64 - cw) / 2) as u32, ((h64 - ch) / 2) as u32, cw as u32, ch as u32)
}

fn parse_shape(shape: &str) -> Res<(u32, u32)> {
    let bad = || Fail::Msg("I do not know that shape.".into());
    let (a, b) = shape.split_once([':', 'x']).ok_or_else(bad)?;
    let (a, b): (u32, u32) = (a.trim().parse().map_err(|_| bad())?, b.trim().parse().map_err(|_| bad())?);
    if a == 0 || b == 0 || a > 100 || b > 100 {
        return Err(bad());
    }
    Ok((a, b))
}

/// Cut each picture to a shape such as 1:1 or 16:9, keeping the middle.
pub fn crop(inputs: &[PathBuf], shape: &str, ctx: &Ctx) -> Res<Outcome> {
    let (a, b) = parse_shape(shape)?;
    let (outputs, skipped) = each(inputs, ctx, |path| {
        let loaded = load_full(path)?;
        let (w, h) = (loaded.image.width(), loaded.image.height());
        let (x, y, cw, ch) = centre_box(w, h, a, b);
        if cw == w && ch == h {
            return fail(format!("{} already has that shape.", file_name(path)));
        }
        ctx.check()?;
        let cut = loaded.image.crop_imm(x, y, cw, ch);
        let fmt = Fmt::keep(&loaded);
        let bytes = encode(&loaded, &cut, fmt, quality(fmt))?;
        write_new(&ctx.dir_for(path), &format!("{}-{a}x{b}", naming::stem(path)), fmt.ext(), &bytes)
    })?;
    let note = if outputs.len() == 1 && skipped == 0 { images::dimensions(&outputs[0]).map(|(w, h)| format!("{w} x {h}")) } else { skipped_note(&format!("{} cropped", outputs.len()), skipped) };
    Ok(Outcome { note, outputs, ..Default::default() })
}

// ---------- Turn and flip ----------

pub fn turned(img: &DynamicImage, turn: &str) -> Res<DynamicImage> {
    Ok(match turn {
        "90" => img.rotate90(),
        "180" => img.rotate180(),
        "270" => img.rotate270(),
        "flip-h" => img.fliph(),
        "flip-v" => img.flipv(),
        _ => return fail("I can turn a picture right, left or upside down, or flip it."),
    })
}

pub fn turn(inputs: &[PathBuf], how: &str, ctx: &Ctx) -> Res<Outcome> {
    let word = match how {
        "flip-h" | "flip-v" => "flipped",
        _ => "turned",
    };
    let (outputs, skipped) = each(inputs, ctx, |path| {
        let loaded = load_full(path)?;
        ctx.check()?;
        let out = turned(&loaded.image, how)?;
        let fmt = Fmt::keep(&loaded);
        let bytes = encode(&loaded, &out, fmt, if fmt == Fmt::Png { 100 } else { 92 })?;
        write_new(&ctx.dir_for(path), &format!("{}-{word}", naming::stem(path)), fmt.ext(), &bytes)
    })?;
    Ok(Outcome { note: skipped_note(&format!("{} {word}", outputs.len()), skipped), outputs, ..Default::default() })
}

// ---------- Cut out a plain background ----------

// ---------- Sizes for social sites ----------

// ---------- The main colours ----------

// ---------- SVG to PNG ----------

/// The fonts on this computer, for drawings that have words in them. They are read the
/// first time a drawing needs one, and kept.
fn system_fonts() -> &'static resvg::usvg::FontdbResolver {
    static FONTS: OnceLock<resvg::usvg::FontdbResolver> = OnceLock::new();
    FONTS.get_or_init(resvg::usvg::FontdbResolver::system)
}

/// Draw an SVG. `long` is the longer side in pixels; `None` keeps the drawing's own size.
pub fn draw_svg(data: &[u8], folder: Option<&Path>, long: Option<u32>) -> Res<RgbaImage> {
    use resvg::{tiny_skia, usvg};
    let options = usvg::Options { resources_dir: folder.map(Path::to_path_buf), ..Default::default() };
    // A drawing may show pictures that sit beside it, in its folder or below. It may not
    // reach for files anywhere else on this computer.
    let beside = usvg::ImageHrefResolver::default_string_resolver();
    let resolve_string: usvg::ImageHrefStringResolverFn = Box::new(move |href, opts, resolvers| {
        let path = Path::new(href);
        let stays_inside = path.is_relative() && path.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir));
        if !stays_inside || href.contains(':') {
            return None;
        }
        beside(href, opts, resolvers)
    });
    let resolvers = usvg::Resolvers { image_href: usvg::ImageHrefResolver { resolve_data: usvg::ImageHrefResolver::default_data_resolver(), resolve_string }, font: system_fonts() };
    let tree = usvg::Tree::from_data(data, &options, &resolvers).map_err(|_| Fail::Msg("I could not read this SVG.".into()))?;
    let size = tree.size();
    let scale = match long {
        Some(long) => long as f32 / size.width().max(size.height()),
        None => 1.0,
    };
    let (w, h) = ((size.width() * scale).round().max(1.0), (size.height() * scale).round().max(1.0));
    if w > 8192.0 || h > 8192.0 {
        return fail("That would be too large a picture. Pick a smaller size.");
    }
    let mut pixmap = tiny_skia::Pixmap::new(w as u32, h as u32).ok_or(Fail::Msg("I could not draw this SVG.".into()))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // The drawing comes with colour already multiplied by how solid it is: undo that.
    let mut out = RgbaImage::new(w as u32, h as u32);
    for (p, q) in out.pixels_mut().zip(pixmap.pixels()) {
        let c = q.demultiply();
        p.0 = [c.red(), c.green(), c.blue(), c.alpha()];
    }
    Ok(out)
}

pub fn svg_to_png(inputs: &[PathBuf], size: &str, ctx: &Ctx) -> Res<Outcome> {
    let long = match size {
        "original" => None,
        n => Some(n.parse::<u32>().ok().filter(|n| (16..=8192).contains(n)).ok_or(Fail::Msg("I do not know that size.".into()))?),
    };
    let (outputs, skipped) = each(inputs, ctx, |path| {
        super::check_size(path)?;
        let data = std::fs::read(path)?;
        ctx.check()?;
        let img = draw_svg(&data, path.parent(), long)?;
        ctx.check()?;
        let bytes = encode_png(&DynamicImage::ImageRgba8(img), None)?;
        write_new(&ctx.dir_for(path), &naming::stem(path), "png", &bytes)
    })?;
    let note = if outputs.len() == 1 && skipped == 0 { images::dimensions(&outputs[0]).map(|(w, h)| format!("{w} x {h}")) } else { skipped_note(&format!("{} drawn", outputs.len()), skipped) };
    Ok(Outcome { note, outputs, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use image::{Rgb, RgbImage};
    use serde_json::json;

    #[test]
    fn boxes_keep_the_middle() {
        assert_eq!(centre_box(400, 200, 1, 1), (100, 0, 200, 200));
        assert_eq!(centre_box(200, 400, 1, 1), (0, 100, 200, 200));
        assert_eq!(centre_box(1000, 1000, 16, 9), (0, 218, 1000, 563));
        assert_eq!(centre_box(1000, 1000, 4, 5), (100, 0, 800, 1000));
        assert_eq!(centre_box(1920, 1080, 16, 9), (0, 0, 1920, 1080));
        assert_eq!(centre_box(3, 1000, 9, 16), (0, 497, 3, 5));
    }

    #[test]
    fn crop_cuts_to_each_shape() {
        let dir = TempDir::new("crop");
        let photo = dir.path("photo.jpg");
        RgbImage::from_fn(400, 300, |x, _| Rgb([(x / 2) as u8, 90, 160])).save(&photo).unwrap();
        for (shape, want, name) in [("1:1", (300, 300), "photo-1x1.jpg"), ("4:5", (240, 300), "photo-4x5.jpg"), ("16:9", (400, 225), "photo-16x9.jpg"), ("9:16", (169, 300), "photo-9x16.jpg")] {
            let out = run_now("img.crop", &[photo.clone()], json!({ "shape": shape })).unwrap();
            assert_eq!(out.outputs[0].file_name().unwrap(), name);
            assert_eq!(images::dimensions(&out.outputs[0]).unwrap(), want);
            assert_eq!(out.note.unwrap(), format!("{} x {}", want.0, want.1));
        }
        // The middle is kept: the left edge of the square starts 50 in, where red is about 25.
        let square = image::open(dir.path("photo-1x1.jpg")).unwrap().to_rgb8();
        assert!((square.get_pixel(0, 150).0[0] as i32 - 25).abs() <= 4);
        let square_in = dir.path("photo-1x1.jpg");
        assert!(run_now("img.crop", &[square_in], json!({ "shape": "1:1" })).is_err(), "already square");
        assert!(run_now("img.crop", &[photo], json!({ "shape": "round" })).is_err());
    }

    #[test]
    fn turn_and_flip() {
        let dir = TempDir::new("turn");
        let png = dir.path("arrow.png");
        // Red in the top left corner, blue everywhere else.
        RgbImage::from_fn(6, 4, |x, y| if x == 0 && y == 0 { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) }).save(&png).unwrap();
        let red_at = |path: &Path| {
            let img = image::open(path).unwrap().to_rgb8();
            let (x, y, _) = img.enumerate_pixels().find(|(_, _, p)| p.0 == [255, 0, 0]).unwrap();
            (img.width(), img.height(), x, y)
        };
        let run = |turn: &str| run_now("img.turn", &[png.clone()], json!({ "turn": turn })).unwrap().outputs[0].clone();
        assert_eq!(red_at(&run("90")), (4, 6, 3, 0));
        assert_eq!(red_at(&run("270")), (4, 6, 0, 5));
        assert_eq!(red_at(&run("180")), (6, 4, 5, 3));
        let mirrored = run("flip-h");
        assert_eq!(mirrored.file_name().unwrap(), "arrow-flipped.png");
        assert_eq!(red_at(&mirrored), (6, 4, 5, 0));
        assert_eq!(red_at(&run("flip-v")), (6, 4, 0, 3));
        assert!(run_now("img.turn", &[png], json!({ "turn": "45" })).is_err());
    }

    #[test]
    fn an_svg_is_drawn_at_the_size_asked() {
        let dir = TempDir::new("svg");
        let svg = dir.path("mark.svg");
        std::fs::write(&svg, r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20" viewBox="0 0 40 20"><rect width="20" height="20" fill="#ff0000"/><circle cx="30" cy="10" r="6" fill="#0000ff" fill-opacity="0.5"/></svg>"##).unwrap();
        assert_eq!(crate::feed::inspect(&[svg.clone()]).actions[0].id, "svg.png");
        let out = run_now("svg.png", &[svg.clone()], json!({ "size": "original" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "mark.png");
        let img = image::open(&out.outputs[0]).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (40, 20));
        assert_eq!(img.get_pixel(5, 5).0, [255, 0, 0, 255]);
        // Nothing drawn there: see-through. The half solid circle keeps its true blue.
        assert_eq!(img.get_pixel(22, 1).0[3], 0);
        let dot = img.get_pixel(30, 10).0;
        assert!(dot[2] >= 250 && dot[0] <= 5 && (120..=135).contains(&dot[3]), "{dot:?}");
        let out = run_now("svg.png", &[svg.clone()], json!({ "size": "512" })).unwrap();
        assert_eq!(images::dimensions(&out.outputs[0]).unwrap(), (512, 256));
        assert_eq!(out.note.as_deref(), Some("512 x 256"));
        let broken = dir.path("broken.svg");
        std::fs::write(&broken, "<svg xmlns='http://www.w3.org/2000/svg'><rect").unwrap();
        assert_eq!(run_now("svg.png", &[broken], json!({})).unwrap_err(), Fail::Msg("I could not read this SVG.".into()));
    }

    #[test]
    fn words_in_an_svg_are_drawn_with_this_computers_fonts() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="60"><text x="10" y="40" font-family="Arial, Helvetica, sans-serif" font-size="32" fill="#000">Hatch</text></svg>"##;
        let img = draw_svg(svg, None, None).unwrap();
        let inked = img.pixels().filter(|p| p.0[3] > 128).count();
        // No font at all would leave the picture empty.
        if cfg!(any(windows, target_os = "macos")) {
            assert!(inked > 300, "{inked} dark pixels");
        }
    }

    #[test]
    fn avif_is_written() {
        let dir = TempDir::new("avif");
        let png = dir.path("shot.png");
        RgbImage::from_fn(96, 64, |x, y| Rgb([(x * 2) as u8, (y * 3) as u8, 90])).save(&png).unwrap();
        let out = run_now("img.convert", &[png], json!({ "format": "avif" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "shot.avif");
        let bytes = std::fs::read(&out.outputs[0]).unwrap();
        // The file says what it is in its first bytes.
        assert_eq!(&bytes[4..12], b"ftypavif");
        assert_eq!(crate::feed::sniff::kind_of(&out.outputs[0]), crate::feed::Kind::Image);
        assert!(can_avif());
    }
}
