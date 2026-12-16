//! More picture chores: crop to a shape, turn and flip, cut out a plain background, sizes for
//! social sites, the main colours of a picture, and drawing an SVG as a PNG.

use super::images::{self, Fmt, each, encode, encode_png, load_full, skipped_note};
use super::naming::{self, write_new};
use super::{Ctx, Fail, Outcome, Report, Res, Row, fail, file_name};
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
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

/// Remove a plain background: find the colour around the edge, flood inwards from the edge
/// over everything close to that colour, and soften the border that is left. `tolerance` is
/// how far a colour may be from the background and still count as background (0 to 441).
/// `None` when there is no plain background around the edge.
pub fn cut_out(src: &RgbaImage, tolerance: f32) -> Option<RgbaImage> {
    let (w, h) = (src.width() as usize, src.height() as usize);
    if w < 3 || h < 3 {
        return None;
    }
    let px = |x: usize, y: usize| src.get_pixel(x as u32, y as u32).0;
    let edge: Vec<[u8; 4]> = (0..w).flat_map(|x| [px(x, 0), px(x, h - 1)]).chain((1..h - 1).flat_map(|y| [px(0, y), px(w - 1, y)])).collect();
    // Already see-through around the edge: nothing to remove.
    if edge.iter().filter(|p| p[3] < 128).count() * 2 > edge.len() {
        return None;
    }
    // The most common colour on the edge, in coarse steps, then the average of those pixels.
    let mut buckets = std::collections::HashMap::<(u8, u8, u8), (u32, [u64; 3])>::new();
    for p in edge.iter().filter(|p| p[3] >= 128) {
        let e = buckets.entry((p[0] >> 4, p[1] >> 4, p[2] >> 4)).or_insert((0, [0; 3]));
        e.0 += 1;
        for c in 0..3 {
            e.1[c] += p[c] as u64;
        }
    }
    let (count, sum) = buckets.values().max_by_key(|v| v.0).copied()?;
    // A busy edge has no single colour to call the background.
    if (count as usize) * 4 < edge.len() {
        return None;
    }
    let bg = [sum[0] as f32 / count as f32, sum[1] as f32 / count as f32, sum[2] as f32 / count as f32];
    let far = |p: [u8; 4]| -> f32 {
        if p[3] < 8 {
            return 0.0;
        }
        ((p[0] as f32 - bg[0]).powi(2) + (p[1] as f32 - bg[1]).powi(2) + (p[2] as f32 - bg[2]).powi(2)).sqrt()
    };

    // Flood from the edge.
    let mut gone = vec![false; w * h];
    let mut stack: Vec<usize> = Vec::new();
    let push = |x: usize, y: usize, gone: &mut Vec<bool>, stack: &mut Vec<usize>| {
        let i = y * w + x;
        if !gone[i] && far(px(x, y)) <= tolerance {
            gone[i] = true;
            stack.push(i);
        }
    };
    for x in 0..w {
        push(x, 0, &mut gone, &mut stack);
        push(x, h - 1, &mut gone, &mut stack);
    }
    for y in 0..h {
        push(0, y, &mut gone, &mut stack);
        push(w - 1, y, &mut gone, &mut stack);
    }
    while let Some(i) = stack.pop() {
        let (x, y) = (i % w, i / w);
        if x > 0 {
            push(x - 1, y, &mut gone, &mut stack);
        }
        if x + 1 < w {
            push(x + 1, y, &mut gone, &mut stack);
        }
        if y > 0 {
            push(x, y - 1, &mut gone, &mut stack);
        }
        if y + 1 < h {
            push(x, y + 1, &mut gone, &mut stack);
        }
    }
    let removed = gone.iter().filter(|g| **g).count();
    if removed * 200 < w * h || removed == w * h {
        return None;
    }

    // What is left keeps its colour. Along the border a pixel is a blend of the thing and the
    // background. The thing's own colour is taken from the pixel nearby that is furthest from
    // the background; how much of that colour is in the border pixel is how solid it is, and
    // the background's share is taken out of its colour, so no rim of the old background stays.
    let mut alpha = vec![0f32; w * h];
    let mut out = src.clone();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if gone[i] {
                continue;
            }
            let p = px(x, y);
            let near_gone = (y.saturating_sub(1)..=(y + 1).min(h - 1)).any(|yy| (x.saturating_sub(1)..=(x + 1).min(w - 1)).any(|xx| gone[yy * w + xx]));
            let mut a = p[3] as f32 / 255.0;
            if near_gone {
                let mut solid = p;
                for yy in y.saturating_sub(2)..=(y + 2).min(h - 1) {
                    for xx in x.saturating_sub(2)..=(x + 2).min(w - 1) {
                        let q = px(xx, yy);
                        if !gone[yy * w + xx] && q[3] >= 128 && far(q) > far(solid) {
                            solid = q;
                        }
                    }
                }
                let axis = [0, 1, 2].map(|c| solid[c] as f32 - bg[c]);
                let length = axis.iter().map(|v| v * v).sum::<f32>();
                let share = if length < 1.0 { 1.0 } else { ((0..3).map(|c| (p[c] as f32 - bg[c]) * axis[c]).sum::<f32>() / length).clamp(0.0, 1.0) };
                if share < 0.06 {
                    a = 0.0;
                } else if share < 0.98 {
                    let fix = |c: usize| ((p[c] as f32 - (1.0 - share) * bg[c]) / share).round().clamp(0.0, 255.0) as u8;
                    out.put_pixel(x as u32, y as u32, Rgba([fix(0), fix(1), fix(2), p[3]]));
                    a *= share;
                }
            }
            alpha[i] = a;
        }
    }
    // Feather: border pixels take the average see-through value around them, never more than their own.
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut a = alpha[i];
            if a > 0.0 {
                let (mut sum, mut n) = (0.0, 0.0);
                let mut touches = false;
                for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        sum += alpha[yy * w + xx];
                        n += 1.0;
                        touches |= gone[yy * w + xx];
                    }
                }
                if touches {
                    a = a.min(sum / n + 0.3);
                }
            }
            out.get_pixel_mut(x as u32, y as u32).0[3] = (a * 255.0).round() as u8;
        }
    }
    Some(out)
}

pub fn cutout(inputs: &[PathBuf], edge: &str, ctx: &Ctx) -> Res<Outcome> {
    let tolerance = match edge {
        "tight" => 22.0,
        "loose" => 76.0,
        _ => 42.0,
    };
    let (outputs, skipped) = each(inputs, ctx, |path| {
        let loaded = load_full(path)?;
        ctx.check()?;
        let Some(cut) = cut_out(&loaded.image.to_rgba8(), tolerance) else {
            return fail(format!("{} has no plain background around its edge.", file_name(path)));
        };
        ctx.check()?;
        let bytes = encode_png(&DynamicImage::ImageRgba8(cut), loaded.icc.as_deref())?;
        write_new(&ctx.dir_for(path), &format!("{}-cutout", naming::stem(path)), "png", &bytes)
    })?;
    Ok(Outcome { note: skipped_note(&format!("{} cut out", outputs.len()), skipped).or(Some("Background removed".into())), outputs, ..Default::default() })
}

// ---------- Sizes for social sites ----------

/// Width, height and whether the result is round, for each place a picture can go.
pub fn social_size(fit: &str) -> Option<(u32, u32, bool)> {
    Some(match fit {
        "instagram-post" => (1080, 1350, false),
        "instagram-story" => (1080, 1920, false),
        "x-post" => (1600, 900, false),
        "x-header" => (1500, 500, false),
        "linkedin-post" => (1200, 627, false),
        "linkedin-banner" => (1584, 396, false),
        "youtube-thumbnail" => (1280, 720, false),
        "profile" => (800, 800, true),
        _ => return None,
    })
}

/// Scale and cut `img` so that it fills `w` by `h` exactly, keeping the middle.
pub fn cover(img: &DynamicImage, w: u32, h: u32) -> Option<DynamicImage> {
    let (x, y, cw, ch) = centre_box(img.width(), img.height(), w, h);
    let cut = img.crop_imm(x, y, cw, ch);
    if cut.dimensions() == (w, h) { Some(cut) } else { images::resize_to(&cut, w, h) }
}

/// Make everything outside the biggest circle see-through, with a smooth rim.
pub fn round(img: &DynamicImage) -> RgbaImage {
    let mut out = img.to_rgba8();
    let (w, h) = (out.width() as f32, out.height() as f32);
    let r = w.min(h) / 2.0;
    for (x, y, p) in out.enumerate_pixels_mut() {
        let d = ((x as f32 + 0.5 - w / 2.0).powi(2) + (y as f32 + 0.5 - h / 2.0).powi(2)).sqrt();
        let keep = (r - d + 0.5).clamp(0.0, 1.0);
        p.0[3] = (p.0[3] as f32 * keep).round() as u8;
    }
    out
}

pub fn social(inputs: &[PathBuf], fit: &str, ctx: &Ctx) -> Res<Outcome> {
    let Some((w, h, is_round)) = social_size(fit) else { return fail("I do not know that size.") };
    let (outputs, skipped) = each(inputs, ctx, |path| {
        let loaded = load_full(path)?;
        ctx.check()?;
        let fitted = cover(&loaded.image, w, h).ok_or(Fail::Msg("I could not resize this picture.".into()))?;
        let stem = format!("{}-{fit}", naming::stem(path));
        if is_round {
            let bytes = encode_png(&DynamicImage::ImageRgba8(round(&fitted)), loaded.icc.as_deref())?;
            return write_new(&ctx.dir_for(path), &stem, "png", &bytes);
        }
        // Photos stay photos; pictures with see-through parts stay PNG.
        let fmt = match Fmt::keep(&loaded) {
            Fmt::Png if images::has_real_alpha(&fitted) => Fmt::Png,
            Fmt::Png | Fmt::Jpg | Fmt::Avif => Fmt::Jpg,
            Fmt::Webp => Fmt::Webp,
        };
        let bytes = encode(&loaded, &fitted, fmt, 90)?;
        write_new(&ctx.dir_for(path), &stem, fmt.ext(), &bytes)
    })?;
    Ok(Outcome { note: skipped_note(&format!("{} made", outputs.len()), skipped).or(Some(format!("{w} x {h}{}", if is_round { ", round" } else { "" }))), outputs, ..Default::default() })
}

// ---------- The main colours ----------

pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Up to `k` colours that sum the picture up, the most common first, each with its share.
pub fn main_colours(img: &DynamicImage, k: usize) -> Vec<([u8; 3], f32)> {
    // A small copy is plenty to find colours in.
    let small = images::resize_to(img, img.width().min(96).max(1), ((img.height() as f64 * (img.width().min(96) as f64 / img.width().max(1) as f64)).round() as u32).clamp(1, 512)).unwrap_or_else(|| img.clone());
    let pixels: Vec<[f32; 3]> = small.to_rgba8().pixels().filter(|p| p.0[3] >= 128).map(|p| [p.0[0] as f32, p.0[1] as f32, p.0[2] as f32]).collect();
    if pixels.is_empty() || k == 0 {
        return Vec::new();
    }
    // Start from pixels spread evenly from dark to light, then let each centre drift to the
    // middle of the pixels nearest to it.
    let mut by_light: Vec<&[f32; 3]> = pixels.iter().collect();
    by_light.sort_by(|a, b| (a[0] * 0.3 + a[1] * 0.59 + a[2] * 0.11).total_cmp(&(b[0] * 0.3 + b[1] * 0.59 + b[2] * 0.11)));
    let mut centres: Vec<[f32; 3]> = (0..k).map(|i| *by_light[(by_light.len() - 1) * (2 * i + 1) / (2 * k)]).collect();
    let dist = |a: &[f32; 3], b: &[f32; 3]| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
    let mut counts = vec![0usize; k];
    for _ in 0..14 {
        let mut sums = vec![[0f64; 3]; k];
        counts = vec![0; k];
        for p in &pixels {
            let best = (0..k).min_by(|a, b| dist(p, &centres[*a]).total_cmp(&dist(p, &centres[*b]))).unwrap();
            counts[best] += 1;
            for c in 0..3 {
                sums[best][c] += p[c] as f64;
            }
        }
        for i in 0..k {
            if counts[i] > 0 {
                centres[i] = [0, 1, 2].map(|c| (sums[i][c] / counts[i] as f64) as f32);
            }
        }
    }
    // Colours that came out nearly the same count as one.
    let mut found: Vec<([f32; 3], usize)> = Vec::new();
    for (c, n) in centres.into_iter().zip(counts).filter(|(_, n)| *n > 0) {
        match found.iter_mut().find(|(f, _)| dist(f, &c) < 20.0 * 20.0) {
            Some((f, m)) => {
                let total = (*m + n) as f32;
                *f = [0, 1, 2].map(|i| (f[i] * *m as f32 + c[i] * n as f32) / total);
                *m += n;
            }
            None => found.push((c, n)),
        }
    }
    found.sort_by(|a, b| b.1.cmp(&a.1));
    found.into_iter().map(|(c, n)| (c.map(|v| v.round().clamp(0.0, 255.0) as u8), n as f32 / pixels.len() as f32)).collect()
}

pub fn palette(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let img = images::load(input)?;
    ctx.tick(0.4, "Looking at the colours")?;
    let colours = main_colours(&img, 6);
    if colours.is_empty() {
        return fail("This picture is see-through all over.");
    }
    let rows = colours
        .iter()
        .map(|(c, share)| {
            let code = hex(*c);
            Row { color: Some(code.clone()), copy: Some(code.clone()), fraction: Some(*share), ..Row::new(code, format!("{} {} {} · {:.0}%", c[0], c[1], c[2], share * 100.0)) }
        })
        .collect();
    let codes = colours.iter().map(|(c, _)| hex(*c)).collect::<Vec<_>>().join("\n");
    let n = colours.len();
    Ok(Outcome {
        text: Some(codes),
        note: Some(format!("{n} colour codes copied")),
        report: Some(Report { title: format!("Colours in {}", file_name(input)), rows, footer: "Click a colour to copy its code".into() }),
        ..Default::default()
    })
}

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

    /// A red disc on a white ground, with a soft rim like a real picture has.
    fn disc(size: u32, ground: [u8; 3]) -> RgbaImage {
        RgbaImage::from_fn(size, size, |x, y| {
            let d = ((x as f32 + 0.5 - size as f32 / 2.0).powi(2) + (y as f32 + 0.5 - size as f32 / 2.0).powi(2)).sqrt();
            let k = (size as f32 * 0.3 - d + 0.5).clamp(0.0, 1.0);
            let mix = |a: u8, b: u8| (a as f32 * k + b as f32 * (1.0 - k)).round() as u8;
            Rgba([mix(210, ground[0]), mix(30, ground[1]), mix(40, ground[2]), 255])
        })
    }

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
    fn a_plain_background_is_cut_out() {
        let dir = TempDir::new("cutout");
        let png = dir.path("logo.png");
        disc(120, [250, 250, 250]).save(&png).unwrap();
        let out = run_now("img.cutout", &[png], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "logo-cutout.png");
        let cut = image::open(&out.outputs[0]).unwrap().to_rgba8();
        // The corners and the ground are gone, the middle is all there and still red.
        assert_eq!(cut.get_pixel(0, 0).0[3], 0);
        assert_eq!(cut.get_pixel(60, 8).0[3], 0);
        assert_eq!(cut.get_pixel(60, 60).0, [210, 30, 40, 255]);
        // Along the rim the dots are partly see-through, and none of them kept the white:
        // their colour is the disc's, not a pale pink.
        let rim: Vec<[u8; 4]> = cut.pixels().map(|p| p.0).filter(|p| p[3] > 20 && p[3] < 235).collect();
        assert!(rim.len() > 40, "{} soft pixels", rim.len());
        for p in &rim {
            assert!(p[0] > 150 && p[1] < 110, "{p:?}");
        }
        // A hole in the middle that is not reached from the edge stays.
        let mut ring = disc(120, [250, 250, 250]);
        for y in 55..65 {
            for x in 55..65 {
                ring.put_pixel(x, y, Rgba([250, 250, 250, 255]));
            }
        }
        let cut = cut_out(&ring, 42.0).unwrap();
        assert_eq!(cut.get_pixel(60, 60).0[3], 255);
    }

    #[test]
    fn busy_or_empty_edges_are_refused() {
        // Noise all over: no plain background.
        let mut seed = 7u32;
        let noise = RgbaImage::from_fn(64, 64, |_, _| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            Rgba([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8, 255])
        });
        assert!(cut_out(&noise, 42.0).is_none());
        // One flat colour: everything would go.
        assert!(cut_out(&RgbaImage::from_pixel(32, 32, Rgba([9, 9, 9, 255])), 42.0).is_none());
        // Already cut out.
        let done = cut_out(&disc(64, [0, 200, 0]), 42.0).unwrap();
        assert!(cut_out(&done, 42.0).is_none());
        let dir = TempDir::new("cutout-no");
        let p = dir.path("flat.png");
        RgbImage::from_pixel(32, 32, Rgb([9, 9, 9])).save(&p).unwrap();
        assert_eq!(run_now("img.cutout", &[p], json!({})).unwrap_err(), Fail::Msg("flat.png has no plain background around its edge.".into()));
    }

    #[test]
    fn social_sizes_fill_exactly() {
        let dir = TempDir::new("social");
        let photo = dir.path("me.jpg");
        RgbImage::from_fn(900, 600, |x, y| Rgb([(x / 4) as u8, (y / 3) as u8, 120])).save(&photo).unwrap();
        for (fit, w, h) in [
            ("instagram-post", 1080, 1350),
            ("instagram-story", 1080, 1920),
            ("x-post", 1600, 900),
            ("x-header", 1500, 500),
            ("linkedin-post", 1200, 627),
            ("linkedin-banner", 1584, 396),
            ("youtube-thumbnail", 1280, 720),
        ] {
            let out = run_now("img.social", &[photo.clone()], json!({ "fit": fit })).unwrap();
            assert_eq!(out.outputs[0].file_name().unwrap().to_string_lossy(), format!("me-{fit}.jpg"));
            assert_eq!(images::dimensions(&out.outputs[0]).unwrap(), (w, h), "{fit}");
        }
        let out = run_now("img.social", &[photo.clone()], json!({ "fit": "profile" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "me-profile.png");
        assert_eq!(out.note.as_deref(), Some("800 x 800, round"));
        let round = image::open(&out.outputs[0]).unwrap().to_rgba8();
        assert_eq!(round.dimensions(), (800, 800));
        assert_eq!(round.get_pixel(0, 0).0[3], 0);
        assert_eq!(round.get_pixel(400, 400).0[3], 255);
        assert_eq!(round.get_pixel(400, 1).0[3], 255);
        assert!(run_now("img.social", &[photo], json!({ "fit": "myspace" })).is_err());
    }

    #[test]
    fn the_main_colours_are_found() {
        let dir = TempDir::new("palette");
        let png = dir.path("flag.png");
        // Three bands: half red, a third white, a sixth blue.
        RgbImage::from_fn(120, 60, |x, _| if x < 60 { Rgb([200, 16, 46]) } else if x < 100 { Rgb([255, 255, 255]) } else { Rgb([0, 40, 104]) }).save(&png).unwrap();
        let out = run_now("img.palette", &[png], json!({})).unwrap();
        let report = out.report.unwrap();
        assert_eq!(report.title, "Colours in flag.png");
        let codes: Vec<&str> = report.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(&codes[..3], ["#C8102E", "#FFFFFF", "#002868"], "{codes:?}");
        assert_eq!(report.rows[0].color.as_deref(), Some("#C8102E"));
        assert_eq!(report.rows[0].copy.as_deref(), Some("#C8102E"));
        assert!((report.rows[0].fraction.unwrap() - 0.5).abs() < 0.04);
        assert!(out.text.unwrap().starts_with("#C8102E\n#FFFFFF\n#002868"));
        assert_eq!(hex([0, 171, 255]), "#00ABFF");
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
