//! The workbench: tools that need more room than the fan. Framing a screenshot, a simple
//! photo edit, signing a PDF, and invoices and receipts. All of it is plain drawing code that
//! runs on this computer.

use super::naming::{self, write_new};
use super::paper::{self, BLACK, Face, GREY, PALE, Paper};
use super::{Ctx, Fail, Outcome, Res, fail, images, pdf_more};
use image::{DynamicImage, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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

// ---------- Invoices and receipts ----------

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Line {
    pub what: String,
    pub qty: f64,
    pub price: f64,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Bill {
    /// "invoice" or "receipt".
    pub kind: String,
    pub from_name: String,
    pub from_details: String,
    pub to_name: String,
    pub to_details: String,
    pub number: String,
    pub date: String,
    /// Invoices only.
    pub due: String,
    /// A code such as USD, EUR or INR.
    pub currency: String,
    pub items: Vec<Line>,
    /// A part in a hundred.
    pub tax: f64,
    pub tax_name: String,
    pub discount: f64,
    /// "percent" or "amount".
    pub discount_kind: String,
    pub notes: String,
    /// Receipts only: cash, card and so on.
    pub paid_with: String,
    #[serde(skip)]
    pub logo: Option<DynamicImage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Totals {
    pub subtotal: f64,
    pub discount: f64,
    pub tax: f64,
    pub total: f64,
}

/// The sign and the number of small units (cents) of a currency.
pub fn currency(code: &str) -> (&'static str, u32) {
    match code.to_ascii_uppercase().as_str() {
        "USD" => ("$", 2),
        "EUR" => ("€", 2),
        "GBP" => ("£", 2),
        "INR" => ("₹", 2),
        "JPY" => ("¥", 0),
        "CNY" => ("CN¥", 2),
        "KRW" => ("₩", 0),
        "AUD" => ("A$", 2),
        "CAD" => ("C$", 2),
        "SGD" => ("S$", 2),
        "NZD" => ("NZ$", 2),
        "CHF" => ("CHF ", 2),
        "AED" => ("AED ", 2),
        "SEK" => ("SEK ", 2),
        "BRL" => ("R$", 2),
        "MXN" => ("MX$", 2),
        "ZAR" => ("R ", 2),
        _ => ("", 2),
    }
}

fn round_to(v: f64, places: u32) -> f64 {
    let m = 10f64.powi(places as i32);
    (v * m).round() / m
}

/// An amount as it is written: "$1,250.00", "-€3.50", "¥1,200".
pub fn money(amount: f64, code: &str) -> String {
    let (sign, places) = currency(code);
    let v = round_to(amount.abs(), places);
    let whole = v.trunc() as u64;
    let digits = whole.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let cents = if places == 0 { String::new() } else { format!(".{:0width$}", ((v - v.trunc()) * 10f64.powi(places as i32)).round() as u64, width = places as usize) };
    let lead = if sign.is_empty() && !code.trim().is_empty() { format!("{} ", code.trim().to_ascii_uppercase()) } else { sign.to_string() };
    format!("{}{lead}{grouped}{cents}", if amount < 0.0 && v > 0.0 { "-" } else { "" })
}

fn number(v: f64) -> String {
    let s = format!("{:.3}", v);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn totals(b: &Bill) -> Totals {
    let places = currency(&b.currency).1;
    let clean = |v: f64| if v.is_finite() { v } else { 0.0 };
    let subtotal = round_to(b.items.iter().map(|l| round_to(clean(l.qty) * clean(l.price), places)).sum(), places);
    let discount = round_to(if b.discount_kind == "amount" { clean(b.discount) } else { subtotal * clean(b.discount) / 100.0 }.clamp(0.0, subtotal.max(0.0)), places);
    let tax = round_to((subtotal - discount) * clean(b.tax).max(0.0) / 100.0, places);
    Totals { subtotal, discount, tax, total: round_to(subtotal - discount + tax, places) }
}

/// Lay a bill out on A4 pages.
pub fn bill_pdf(b: &Bill) -> lopdf::Document {
    let receipt = b.kind == "receipt";
    let mut p = Paper::a4();
    let (left, right) = (48.0f32, p.width - 48.0);
    let t = totals(b);
    p.page();

    // The top: the logo, then the title and the numbers on the right.
    if let Some(logo) = &b.logo {
        let (lw, lh) = (logo.width().max(1) as f32, logo.height().max(1) as f32);
        let scale = (150.0 / lw).min(64.0 / lh);
        p.image(logo, left, 44.0, lw * scale, lh * scale);
    }
    p.text_right(right, 70.0, if receipt { "Receipt" } else { "Invoice" }, Face::Bold, 26.0, BLACK);
    let mut y = 92.0;
    for (label, value) in [("No.", &b.number), ("Date", &b.date), (if receipt { "" } else { "Due" }, &b.due)] {
        if label.is_empty() || value.trim().is_empty() {
            continue;
        }
        let w = p.text_right(right, y, value.trim(), Face::Regular, 10.0, BLACK);
        p.text_right(right - w - 6.0, y, label, Face::Regular, 10.0, GREY);
        y += 14.0;
    }

    // Who it is from and who it is for.
    let party = |p: &mut Paper, x: f32, label: &str, name: &str, details: &str| -> f32 {
        let mut y = 168.0;
        p.text(x, y, label, Face::Regular, 9.0, GREY);
        y += 16.0;
        if !name.trim().is_empty() {
            for line in p.wrap(name.trim(), Face::Bold, 11.5, 230.0) {
                p.text(x, y, &line, Face::Bold, 11.5, BLACK);
                y += 15.0;
            }
        }
        for raw in details.lines().filter(|l| !l.trim().is_empty()) {
            for line in p.wrap(raw.trim(), Face::Regular, 10.0, 230.0) {
                p.text(x, y, &line, Face::Regular, 10.0, [0.25, 0.25, 0.28]);
                y += 13.5;
            }
        }
        y
    };
    let a = party(&mut p, left, "From", &b.from_name, &b.from_details);
    let c = party(&mut p, 320.0, if receipt { "Received from" } else { "Bill to" }, &b.to_name, &b.to_details);
    let mut y = a.max(c) + 22.0;

    // The lines.
    let cols = (left + 8.0, 392.0f32, 470.0f32, right - 8.0);
    let head = |p: &mut Paper, y: f32| {
        p.round_rect(left, y, right - left, 22.0, 5.0, PALE);
        p.text(cols.0, y + 14.5, "Item", Face::Bold, 9.5, BLACK);
        p.text_right(cols.1, y + 14.5, "Qty", Face::Bold, 9.5, BLACK);
        p.text_right(cols.2, y + 14.5, "Price", Face::Bold, 9.5, BLACK);
        p.text_right(cols.3, y + 14.5, "Amount", Face::Bold, 9.5, BLACK);
    };
    head(&mut p, y);
    y += 22.0;
    let places = currency(&b.currency).1;
    for item in b.items.iter().filter(|l| !l.what.trim().is_empty() || l.price != 0.0) {
        let lines = p.wrap(if item.what.trim().is_empty() { "Item" } else { item.what.trim() }, Face::Regular, 10.0, 270.0);
        let tall = 12.0 + lines.len().max(1) as f32 * 13.5;
        if y + tall > p.height - 70.0 {
            p.page();
            y = 48.0;
            head(&mut p, y);
            y += 22.0;
        }
        for (i, line) in lines.iter().enumerate() {
            p.text(cols.0, y + 17.0 + i as f32 * 13.5, line, Face::Regular, 10.0, BLACK);
        }
        p.text_right(cols.1, y + 17.0, &number(item.qty), Face::Regular, 10.0, BLACK);
        p.text_right(cols.2, y + 17.0, &money(item.price, &b.currency), Face::Regular, 10.0, BLACK);
        p.text_right(cols.3, y + 17.0, &money(round_to(item.qty * item.price, places), &b.currency), Face::Regular, 10.0, BLACK);
        y += tall;
        p.line(left, y, right, y, 0.6, PALE);
    }

    // The sums, on the right.
    if y + 120.0 > p.height - 48.0 {
        p.page();
        y = 48.0;
    }
    y += 22.0;
    let sum = |p: &mut Paper, y: &mut f32, label: &str, value: String, bold: bool| {
        let (face, size) = if bold { (Face::Bold, 12.5) } else { (Face::Regular, 10.0) };
        p.text(360.0, *y, label, face, size, if bold { BLACK } else { GREY });
        p.text_right(cols.3, *y, &value, face, size, BLACK);
        *y += if bold { 20.0 } else { 16.0 };
    };
    let sums_top = y;
    sum(&mut p, &mut y, "Subtotal", money(t.subtotal, &b.currency), false);
    if t.discount > 0.0 {
        let label = if b.discount_kind == "amount" { "Discount".to_string() } else { format!("Discount ({}%)", number(b.discount)) };
        sum(&mut p, &mut y, &label, money(-t.discount, &b.currency), false);
    }
    if b.tax > 0.0 {
        let name = if b.tax_name.trim().is_empty() { "Tax" } else { b.tax_name.trim() };
        sum(&mut p, &mut y, &format!("{name} ({}%)", number(b.tax)), money(t.tax, &b.currency), false);
    }
    p.line(360.0, y - 6.0, right, y - 6.0, 0.8, [0.8, 0.8, 0.82]);
    y += 8.0;
    sum(&mut p, &mut y, if receipt { "Paid" } else { "Total" }, money(t.total, &b.currency), true);
    if receipt && !b.paid_with.trim().is_empty() {
        sum(&mut p, &mut y, "Paid with", b.paid_with.trim().to_string(), false);
    }

    // Notes, on the left beside the sums.
    if !b.notes.trim().is_empty() {
        let mut ny = sums_top;
        p.text(left, ny, "Notes", Face::Regular, 9.0, GREY);
        ny += 15.0;
        for raw in b.notes.lines() {
            for line in p.wrap(raw.trim(), Face::Regular, 10.0, 280.0) {
                if ny > p.height - 48.0 {
                    break;
                }
                p.text(left, ny, &line, Face::Regular, 10.0, [0.25, 0.25, 0.28]);
                ny += 13.5;
            }
        }
    }
    p.finish()
}

/// A safe file name for a bill: "invoice-0007", "receipt-2026-12-16".
pub fn bill_name(b: &Bill) -> String {
    let kind = if b.kind == "receipt" { "receipt" } else { "invoice" };
    let tail: String = [&b.number, &b.date].iter().map(|s| s.trim()).find(|s| !s.is_empty()).unwrap_or("new").chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).take(40).collect();
    format!("{kind}-{}", tail.trim_matches('-'))
}

pub fn bill_save(b: &Bill, dir: &Path) -> Res<PathBuf> {
    if b.items.iter().all(|l| l.what.trim().is_empty() && l.price == 0.0) {
        return fail("Add one line with what it is for and a price first.");
    }
    let mut doc = bill_pdf(b);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).map_err(|_| Fail::Msg("I could not write the PDF.".into()))?;
    std::fs::create_dir_all(dir)?;
    write_new(dir, &bill_name(b), "pdf", &bytes)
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

    fn bill() -> Bill {
        Bill {
            kind: "invoice".into(),
            from_name: "Paper Kite Studio".into(),
            from_details: "12 Hill Road\nBengaluru 560001".into(),
            to_name: "Northwind Cafe".into(),
            to_details: "accounts@northwind.example".into(),
            number: "0007".into(),
            date: "2026-12-16".into(),
            due: "2026-12-30".into(),
            currency: "INR".into(),
            items: vec![Line { what: "Logo design".into(), qty: 1.0, price: 12000.0 }, Line { what: "Menu cards".into(), qty: 250.0, price: 3.5 }, Line::default()],
            tax: 18.0,
            tax_name: "GST".into(),
            discount: 10.0,
            discount_kind: "percent".into(),
            notes: "Thank you. Please pay within 14 days.".into(),
            ..Default::default()
        }
    }

    #[test]
    fn sums_and_money_are_right() {
        let t = totals(&bill());
        assert_eq!(t, Totals { subtotal: 12875.0, discount: 1287.5, tax: 2085.75, total: 13673.25 });
        assert_eq!(money(13673.25, "INR"), "₹13,673.25");
        assert_eq!(money(1250.0, "USD"), "$1,250.00");
        assert_eq!(money(-3.5, "EUR"), "-€3.50");
        assert_eq!(money(1200.4, "JPY"), "¥1,200");
        assert_eq!(money(0.0, "GBP"), "£0.00");
        assert_eq!(money(1234567.891, "usd"), "$1,234,567.89");
        assert_eq!(money(12.0, "PLN"), "PLN 12.00");
        assert_eq!(money(0.005, "USD"), "$0.01");
        assert_eq!(money(-0.001, "USD"), "$0.00");
        // A discount as an amount never takes more than there is, and bad numbers count as nothing.
        let mut b = bill();
        b.discount_kind = "amount".into();
        b.discount = 99999.0;
        b.tax = f64::NAN;
        assert_eq!(totals(&b), Totals { subtotal: 12875.0, discount: 12875.0, tax: 0.0, total: 0.0 });
        // Each line is rounded as it is shown, so the lines add up to the subtotal.
        let thirds = Bill { currency: "USD".into(), items: vec![Line { what: "a".into(), qty: 3.0, price: 0.335 }; 3], ..Default::default() };
        assert_eq!(totals(&thirds).subtotal, 3.03);
        assert_eq!(number(2.0), "2");
        assert_eq!(number(1.5), "1.5");
    }

    #[test]
    fn a_bill_becomes_a_pdf_with_every_part() {
        let dir = TempDir::new("bench-bill");
        let mut b = bill();
        b.logo = Some(DynamicImage::ImageRgba8(RgbaImage::from_pixel(120, 40, Rgba([255, 90, 60, 255]))));
        let path = bill_save(&b, &dir.0.join("made")).unwrap();
        assert_eq!(path.file_name().unwrap(), "invoice-0007.pdf");
        let (cancel, progress) = (std::sync::atomic::AtomicBool::new(false), |_: f32, _: &str| {});
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        let text = super::super::pdf::read_text(&path, &ctx).unwrap();
        for part in ["Invoice", "0007", "Paper Kite Studio", "Bengaluru 560001", "Bill to", "Northwind Cafe", "Logo design", "250", "₹12,000.00", "₹875.00", "Subtotal", "Discount (10%)", "-₹1,287.50", "GST (18%)", "₹2,085.75", "Total", "₹13,673.25", "Please pay within 14 days", "Due"] {
            assert!(text.contains(part), "missing {part} in {text}");
        }
        assert_eq!(bill_save(&b, &dir.0.join("made")).unwrap().file_name().unwrap(), "invoice-0007-1.pdf");

        // A receipt says who paid, how, and has no due date.
        b.kind = "receipt".into();
        b.paid_with = "Card".into();
        let path = bill_save(&b, &dir.0).unwrap();
        assert_eq!(path.file_name().unwrap(), "receipt-0007.pdf");
        let text = super::super::pdf::read_text(&path, &ctx).unwrap();
        assert!(text.contains("Receipt") && text.contains("Received from") && text.contains("Paid with") && text.contains("Card") && !text.contains("Due"), "{text}");

        // Many lines run on to more pages, and nothing at all is not a bill.
        b.items = (0..80).map(|i| Line { what: format!("Thing {i}"), qty: 1.0, price: 2.0 }).collect();
        assert!(bill_pdf(&b).get_pages().len() >= 2);
        b.items.clear();
        assert_eq!(bill_save(&b, &dir.0).unwrap_err(), Fail::Msg("Add one line with what it is for and a price first.".into()));
        assert_eq!(bill_name(&Bill { number: "A/12 #3".into(), ..Default::default() }), "invoice-A-12--3");
        assert_eq!(bill_name(&Bill::default()), "invoice-new");
    }
}
