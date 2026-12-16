//! The workbench: tools that need more room than the fan. Framing a screenshot, a simple
//! photo edit and signing a PDF. All of it is plain drawing code that runs on this computer.

use super::naming::{self, write_new};
use super::paper;
use super::{Ctx, Fail, Outcome, Res, fail, images, pdf_more};
use image::{DynamicImage, Rgba, RgbaImage};
use serde::Deserialize;
use std::path::Path;

// ---------- Framing a screenshot ----------

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct FrameOpts {
    /// "gradient", "solid" or "none" (see-through).
    pub background: String,
    pub color: String,
    pub color2: String,
    /// Degrees the gradient runs at.
    pub angle: f32,
    /// Room around the picture, as a part in a hundred of its long side (0 to 30).
    pub padding: f32,
    /// How round the corners are, as a part in a hundred of the short side (0 to 20).
    pub radius: f32,
    /// How strong the shadow is, 0 to 100.
    pub shadow: f32,
}

impl Default for FrameOpts {
    fn default() -> Self {
        FrameOpts { background: "gradient".into(), color: "#ff7a59".into(), color2: "#ffd0a8".into(), angle: 135.0, padding: 8.0, radius: 3.0, shadow: 50.0 }
    }
}

/// How far a point is from the edge of a box with round corners (below zero inside).
fn round_box(px: f32, py: f32, cx: f32, cy: f32, half_w: f32, half_h: f32, r: f32) -> f32 {
    let (qx, qy) = ((px - cx).abs() - (half_w - r), (py - cy).abs() - (half_h - r));
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

fn rgb_of(hex: &str, or: [f32; 3]) -> [f32; 3] {
    paper::hex_rgb(hex).unwrap_or(or)
}

/// Put a picture on a background with room around it, round corners and a soft shadow.
pub fn frame(img: &RgbaImage, o: &FrameOpts) -> RgbaImage {
    let (w, h) = img.dimensions();
    let long = w.max(h) as f32;
    let pad = (long * o.padding.clamp(0.0, 30.0) / 100.0).round() as u32;
    let r = (w.min(h) as f32 * o.radius.clamp(0.0, 20.0) / 100.0).min(w.min(h) as f32 / 2.0);
    let (cw, ch) = (w + 2 * pad, h + 2 * pad);
    let (a, b) = (rgb_of(&o.color, [1.0, 0.48, 0.35]), rgb_of(&o.color2, [1.0, 0.82, 0.66]));
    let (sin, cos) = o.angle.to_radians().sin_cos();
    // Half the length of the picture along the way the gradient runs.
    let reach = ((cw as f32 * cos).abs() + (ch as f32 * sin).abs()).max(1.0) / 2.0;
    let strength = o.shadow.clamp(0.0, 100.0) / 100.0;
    // No room around the picture: there is nowhere for a shadow to fall.
    let shadow = if pad == 0 { 0.0 } else { 0.5 * strength };
    let blur = (long * 0.035 * (0.5 + strength)).max(1.0);
    let drop = long * 0.014 * strength;
    let (cx, cy) = (cw as f32 / 2.0, ch as f32 / 2.0);
    let (half_w, half_h) = (w as f32 / 2.0, h as f32 / 2.0);
    RgbaImage::from_fn(cw, ch, |x, y| {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        // The background.
        let (mut c, mut alpha) = match o.background.as_str() {
            "none" => ([0.0; 3], 0.0),
            "solid" => (a, 1.0),
            _ => {
                let t = ((((fx - cx) * cos + (fy - cy) * sin) / reach) * 0.5 + 0.5).clamp(0.0, 1.0);
                ([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t], 1.0)
            }
        };
        // The shadow: soft and a little below the picture.
        if shadow > 0.0 {
            let d = round_box(fx, fy, cx, cy + drop, half_w, half_h, r);
            let t = (0.5 - d / (2.0 * blur)).clamp(0.0, 1.0);
            let s = shadow * t * t * (3.0 - 2.0 * t);
            c = [c[0] * (1.0 - s) * alpha / (alpha + s * (1.0 - alpha)).max(1e-6), c[1] * (1.0 - s) * alpha / (alpha + s * (1.0 - alpha)).max(1e-6), c[2] * (1.0 - s) * alpha / (alpha + s * (1.0 - alpha)).max(1e-6)];
            alpha = alpha + s * (1.0 - alpha);
        }
        // The picture, with its corners cut round.
        let cover = (0.5 - round_box(fx, fy, cx, cy, half_w, half_h, r)).clamp(0.0, 1.0);
        if cover > 0.0 && x >= pad && y >= pad && x < pad + w && y < pad + h {
            let p = img.get_pixel(x - pad, y - pad).0;
            let pa = p[3] as f32 / 255.0 * cover;
            let out = pa + alpha * (1.0 - pa);
            if out > 0.0 {
                for k in 0..3 {
                    c[k] = (p[k] as f32 / 255.0 * pa + c[k] * alpha * (1.0 - pa)) / out;
                }
            }
            alpha = out;
        }
        Rgba([(c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8, (alpha * 255.0).round() as u8])
    })
}

pub fn frame_save(input: &Path, o: &FrameOpts, ctx: &Ctx) -> Res<Outcome> {
    let img = images::load(input)?.to_rgba8();
    ctx.tick(0.3, "Framing")?;
    let out = frame(&img, o);
    ctx.tick(0.8, "Saving")?;
    let bytes = images::encode_png(&DynamicImage::ImageRgba8(out), None)?;
    let path = write_new(&ctx.dir_for(input), &format!("{}-framed", naming::stem(input)), "png", &bytes)?;
    Ok(Outcome { outputs: vec![path], ..Default::default() })
}

// ---------- A simple photo edit ----------

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct PhotoOpts {
    /// Quarter turns to the right, 0 to 3.
    pub turn: i32,
    pub flip_h: bool,
    pub flip_v: bool,
    /// The part to keep after turning: left, top, width and height, each from 0 to 1.
    pub crop: [f32; 4],
    /// Each from -100 to 100.
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    /// "none", "mono", "sepia", "warm", "cool", "fade" or "vivid".
    pub filter: String,
}

impl Default for PhotoOpts {
    fn default() -> Self {
        PhotoOpts { turn: 0, flip_h: false, flip_v: false, crop: [0.0, 0.0, 1.0, 1.0], brightness: 0.0, contrast: 0.0, saturation: 0.0, filter: "none".into() }
    }
}

/// Turn, flip and crop, then change the light and colour.
pub fn edit(img: &RgbaImage, o: &PhotoOpts) -> RgbaImage {
    use image::imageops;
    let mut out = match o.turn.rem_euclid(4) {
        1 => imageops::rotate90(img),
        2 => imageops::rotate180(img),
        3 => imageops::rotate270(img),
        _ => img.clone(),
    };
    if o.flip_h {
        imageops::flip_horizontal_in_place(&mut out);
    }
    if o.flip_v {
        imageops::flip_vertical_in_place(&mut out);
    }
    let (w, h) = out.dimensions();
    let [cx, cy, cw, ch] = o.crop.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
    let (x0, y0) = (((cx * w as f32).round() as u32).min(w - 1), ((cy * h as f32).round() as u32).min(h - 1));
    let (nw, nh) = (((cw * w as f32).round() as u32).clamp(1, w - x0), ((ch * h as f32).round() as u32).clamp(1, h - y0));
    if (x0, y0, nw, nh) != (0, 0, w, h) {
        out = imageops::crop_imm(&out, x0, y0, nw, nh).to_image();
    }
    let unit = |v: f32| v.clamp(-100.0, 100.0) / 100.0;
    let (b, c, s) = (unit(o.brightness), unit(o.contrast), unit(o.saturation));
    if b == 0.0 && c == 0.0 && s == 0.0 && (o.filter == "none" || o.filter.is_empty()) {
        return out;
    }
    let gain = if c >= 0.0 { 1.0 + c * 1.2 } else { 1.0 + c * 0.8 };
    for p in out.pixels_mut() {
        let mut v = [p.0[0] as f32 / 255.0, p.0[1] as f32 / 255.0, p.0[2] as f32 / 255.0];
        let luma = |v: &[f32; 3]| 0.299 * v[0] + 0.587 * v[1] + 0.114 * v[2];
        for k in &mut v {
            *k = (*k + b * 0.35 - 0.5) * gain + 0.5;
        }
        let l = luma(&v);
        for k in &mut v {
            *k = l + (*k - l) * (1.0 + s);
        }
        match o.filter.as_str() {
            "mono" => v = [luma(&v); 3],
            "sepia" => v = [0.393 * v[0] + 0.769 * v[1] + 0.189 * v[2], 0.349 * v[0] + 0.686 * v[1] + 0.168 * v[2], 0.272 * v[0] + 0.534 * v[1] + 0.131 * v[2]],
            "warm" => v = [v[0] * 1.08 + 0.02, v[1] * 1.01, v[2] * 0.9],
            "cool" => v = [v[0] * 0.92, v[1] * 1.0, v[2] * 1.08 + 0.02],
            "fade" => {
                let l = luma(&v);
                v = v.map(|k| (l + (k - l) * 0.8) * 0.84 + 0.1);
            }
            "vivid" => {
                let l = luma(&v);
                v = v.map(|k| ((l + (k - l) * 1.35) - 0.5) * 1.1 + 0.5);
            }
            _ => {}
        }
        for k in 0..3 {
            p.0[k] = (v[k].clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    out
}

pub fn photo_save(input: &Path, o: &PhotoOpts, ctx: &Ctx) -> Res<Outcome> {
    let loaded = images::load_full(input)?;
    ctx.tick(0.3, "Editing")?;
    let out = DynamicImage::ImageRgba8(edit(&loaded.image.to_rgba8(), o));
    ctx.tick(0.8, "Saving")?;
    let fmt = images::Fmt::keep(&loaded);
    let bytes = images::encode(&loaded, &out, fmt, 92)?;
    let path = write_new(&ctx.dir_for(input), &format!("{}-edit", naming::stem(input)), fmt.ext(), &bytes)?;
    Ok(Outcome { outputs: vec![path], ..Default::default() })
}

// ---------- Signing a PDF ----------

/// Cut a signature down to its ink, with a hair of room. `None` when nothing is drawn.
pub fn trim_ink(img: &RgbaImage) -> Option<RgbaImage> {
    let (w, h) = img.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] > 12 {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    if x1 < x0 || y1 < y0 {
        return None;
    }
    let m = 4;
    let (x0, y0) = (x0.saturating_sub(m), y0.saturating_sub(m));
    let (x1, y1) = ((x1 + m).min(w - 1), (y1 + m).min(h - 1));
    Some(image::imageops::crop_imm(img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image())
}

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct SignOpts {
    /// The page, counting from 1.
    pub page: u32,
    /// The place on the page as a reader shows it: left, top, width and height, from 0 to 1.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Default for SignOpts {
    fn default() -> Self {
        SignOpts { page: 1, x: 0.55, y: 0.8, w: 0.3, h: 0.08 }
    }
}

pub fn sign(input: &Path, signature: &RgbaImage, o: &SignOpts, ctx: &Ctx) -> Res<Outcome> {
    let ink = trim_ink(signature).ok_or(Fail::Msg("Draw or type your signature first.".into()))?;
    if !(o.w > 0.0 && o.h > 0.0) {
        return fail("Put the signature on the page first.");
    }
    let stamp = pdf_more::Stamp { page: o.page.max(1), x: o.x, y: o.y, w: o.w, h: o.h, image: DynamicImage::ImageRgba8(ink) };
    pdf_more::stamp(input, &[stamp], "signed", ctx)
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    fn shot() -> RgbaImage {
        RgbaImage::from_fn(200, 100, |x, y| Rgba([(x * 255 / 200) as u8, (y * 255 / 100) as u8, 90, 255]))
    }

    #[test]
    fn a_frame_adds_room_round_corners_and_a_shadow() {
        let img = shot();
        let o = FrameOpts { background: "solid".into(), color: "#102030".into(), padding: 10.0, radius: 10.0, shadow: 60.0, ..Default::default() };
        let out = frame(&img, &o);
        assert_eq!(out.dimensions(), (240, 140));
        // The far corner is the background, the middle is the picture as it was.
        assert_eq!(out.get_pixel(0, 0).0, [0x10, 0x20, 0x30, 255]);
        assert_eq!(out.get_pixel(120, 70).0, img.get_pixel(100, 50).0);
        // The corner of the picture is cut round: the background shows there.
        assert_ne!(out.get_pixel(20, 20).0, img.get_pixel(0, 0).0);
        // Under the picture it is darker than the plain background: the shadow.
        let under = out.get_pixel(120, 124).0;
        assert!(under[0] < 0x10 && under[2] < 0x30, "{under:?}");

        // A gradient runs from one colour to the other.
        let g = frame(&img, &FrameOpts { color: "#ff0000".into(), color2: "#0000ff".into(), angle: 0.0, shadow: 0.0, ..Default::default() });
        let (l, r) = (g.get_pixel(0, 2).0, g.get_pixel(g.width() - 1, 2).0);
        assert!(l[0] > 240 && l[2] < 15 && r[2] > 240 && r[0] < 15, "{l:?} {r:?}");
        // See-through: nothing at the corner, and the shadow is see-through too.
        let n = frame(&img, &FrameOpts { background: "none".into(), ..Default::default() });
        assert_eq!(n.get_pixel(0, 0).0[3], 0);
        let s = n.get_pixel(n.width() / 2, n.height() - 13).0;
        assert!(s[3] > 0 && s[3] < 255 && s[0] == 0, "{s:?}");
        // No room and square corners: the picture as it was.
        assert_eq!(frame(&img, &FrameOpts { padding: 0.0, radius: 0.0, ..Default::default() }), img);
    }

    #[test]
    fn a_photo_is_turned_cropped_and_tuned() {
        let img = shot();
        assert_eq!(edit(&img, &PhotoOpts::default()), img);
        let turned = edit(&img, &PhotoOpts { turn: 1, ..Default::default() });
        assert_eq!(turned.dimensions(), (100, 200));
        assert_eq!(turned.get_pixel(99, 0).0, img.get_pixel(0, 0).0);
        let flipped = edit(&img, &PhotoOpts { flip_h: true, ..Default::default() });
        assert_eq!(flipped.get_pixel(0, 0).0, img.get_pixel(199, 0).0);
        // The crop is taken after the turn.
        let cut = edit(&img, &PhotoOpts { turn: 1, crop: [0.5, 0.25, 0.5, 0.5], ..Default::default() });
        assert_eq!(cut.dimensions(), (50, 100));
        assert_eq!(cut.get_pixel(0, 0).0, turned.get_pixel(50, 50).0);
        // A crop of nothing keeps one dot, and never reaches outside.
        assert_eq!(edit(&img, &PhotoOpts { crop: [0.99, 0.99, 0.5, 0.0], ..Default::default() }).dimensions(), (2, 1));

        let mono = edit(&img, &PhotoOpts { filter: "mono".into(), ..Default::default() });
        assert!(mono.pixels().all(|p| p.0[0] == p.0[1] && p.0[1] == p.0[2]));
        assert!(edit(&img, &PhotoOpts { saturation: -100.0, ..Default::default() }).pixels().all(|p| p.0[0].abs_diff(p.0[1]) <= 1 && p.0[1].abs_diff(p.0[2]) <= 1));
        let sum = |i: &RgbaImage| i.pixels().map(|p| p.0[0] as u64 + p.0[1] as u64 + p.0[2] as u64).sum::<u64>();
        assert!(sum(&edit(&img, &PhotoOpts { brightness: 40.0, ..Default::default() })) > sum(&img));
        assert!(sum(&edit(&img, &PhotoOpts { brightness: -40.0, ..Default::default() })) < sum(&img));
        // More contrast pushes dark and light apart.
        let hard = edit(&img, &PhotoOpts { contrast: 60.0, ..Default::default() });
        assert!(hard.get_pixel(5, 5).0[0] <= img.get_pixel(5, 5).0[0] && hard.get_pixel(195, 5).0[0] >= img.get_pixel(195, 5).0[0]);
        let warm = edit(&img, &PhotoOpts { filter: "warm".into(), ..Default::default() });
        assert!(warm.get_pixel(100, 50).0[0] > img.get_pixel(100, 50).0[0] && warm.get_pixel(100, 50).0[2] < img.get_pixel(100, 50).0[2]);
        // What is see-through stays see-through.
        let mut glass = img.clone();
        glass.put_pixel(3, 3, Rgba([10, 20, 30, 0]));
        assert_eq!(edit(&glass, &PhotoOpts { filter: "vivid".into(), ..Default::default() }).get_pixel(3, 3).0[3], 0);
    }

    #[test]
    fn edits_and_frames_are_saved_beside_the_picture() {
        let dir = TempDir::new("bench-pictures");
        let png = dir.path("shot.png");
        DynamicImage::ImageRgba8(shot()).save(&png).unwrap();
        let jpg = dir.path("photo.jpg");
        DynamicImage::ImageRgba8(shot()).to_rgb8().save(&jpg).unwrap();
        let (cancel, progress) = (std::sync::atomic::AtomicBool::new(false), |_: f32, _: &str| {});
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        let out = frame_save(&png, &FrameOpts::default(), &ctx).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "shot-framed.png");
        assert_eq!(images::dimensions(&out.outputs[0]).unwrap(), (232, 132));
        let out = photo_save(&jpg, &PhotoOpts { turn: 1, ..Default::default() }, &ctx).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "photo-edit.jpg");
        assert_eq!(images::dimensions(&out.outputs[0]).unwrap(), (100, 200));
        // A second save never writes over the first.
        let again = photo_save(&jpg, &PhotoOpts::default(), &ctx).unwrap();
        assert_eq!(again.outputs[0].file_name().unwrap(), "photo-edit-1.jpg");
        assert_eq!(images::dimensions(&jpg).unwrap(), (200, 100));
    }

    #[test]
    fn a_signature_is_cut_to_its_ink_and_put_on_the_page() {
        let mut sig = RgbaImage::new(300, 120);
        for x in 100..180 {
            sig.put_pixel(x, 60, Rgba([10, 10, 60, 255]));
        }
        let ink = trim_ink(&sig).unwrap();
        assert_eq!(ink.dimensions(), (80 + 8, 1 + 8));
        assert!(trim_ink(&RgbaImage::new(50, 50)).is_none());

        let dir = TempDir::new("bench-sign");
        let pdf = dir.path("letter.pdf");
        super::super::pdf::tests::make_pdf(&pdf, "Letter", 2);
        let (cancel, progress) = (std::sync::atomic::AtomicBool::new(false), |_: f32, _: &str| {});
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        let out = sign(&pdf, &sig, &SignOpts { page: 2, ..Default::default() }, &ctx).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "letter-signed.pdf");
        let doc = lopdf::Document::load(&out.outputs[0]).unwrap();
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 2);
        // The picture is on page 2 and only there.
        let has = |n: u32| String::from_utf8_lossy(&doc.get_page_content(pages[&n])).contains(" Do");
        assert!(has(2) && !has(1));
        assert_eq!(sign(&pdf, &RgbaImage::new(40, 40), &SignOpts::default(), &ctx).unwrap_err(), Fail::Msg("Draw or type your signature first.".into()));
        assert!(sign(&pdf, &sig, &SignOpts { page: 9, ..Default::default() }, &ctx).is_err());
    }
}
