//! Make: small things made from a few words, with no file fed. A QR code, a password, a
//! gradient, and the colour under the cursor. Nothing here uses the network.

use super::naming::write_new;
use super::{Ctx, Fail, Outcome, Report, Res, Row, fail, images, native, paper};
use image::{DynamicImage, Rgb, RgbImage};
use std::path::Path;

fn out_dir<'a>(ctx: &'a Ctx) -> Res<&'a Path> {
    ctx.out_dir.ok_or(Fail::Msg("I could not find a folder to save in.".into()))
}

// ---------- QR code ----------

/// The squares of a QR code for `text`: its width, and true for every dark square.
pub fn qr_squares(text: &str) -> Res<(usize, Vec<bool>)> {
    let code = qrcode::QrCode::new(text.as_bytes()).map_err(|_| Fail::Msg("That is too long for a QR code. Try a shorter link or text.".into()))?;
    Ok((code.width(), code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect()))
}

/// A QR code as a picture, with the quiet edge readers need (four squares).
pub fn qr_png(width: usize, dark: &[bool], size: u32) -> RgbImage {
    let all = width as u32 + 8;
    let scale = (size / all).max(1);
    RgbImage::from_fn(all * scale, all * scale, |x, y| {
        let (cx, cy) = ((x / scale) as i64 - 4, (y / scale) as i64 - 4);
        let on = cx >= 0 && cy >= 0 && (cx as usize) < width && (cy as usize) < width && dark[cy as usize * width + cx as usize];
        if on { Rgb([17, 17, 16]) } else { Rgb([255, 255, 255]) }
    })
}

/// The same code as an SVG: one path, each run of dark squares a bar.
pub fn qr_svg(width: usize, dark: &[bool]) -> String {
    let all = width + 8;
    let mut path = String::new();
    for y in 0..width {
        let mut x = 0;
        while x < width {
            if dark[y * width + x] {
                let start = x;
                while x < width && dark[y * width + x] {
                    x += 1;
                }
                path.push_str(&format!("M{} {}h{}v1h-{}z", start + 4, y + 4, x - start, x - start));
            } else {
                x += 1;
            }
        }
    }
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {all} {all}\" width=\"{0}\" height=\"{0}\" shape-rendering=\"crispEdges\"><rect width=\"{all}\" height=\"{all}\" fill=\"#fff\"/><path d=\"{path}\" fill=\"#111110\"/></svg>\n", all * 8)
}

/// A QR code of the text given, or of the text on the clipboard when none is given. Saved as a
/// PNG and an SVG; the PNG is also put on the clipboard.
pub fn qr(text: &str, ctx: &Ctx) -> Res<Outcome> {
    let dir = out_dir(ctx)?;
    let typed = text.trim();
    let text = if typed.is_empty() { native::paste_text().unwrap_or_default().trim().to_string() } else { typed.to_string() };
    if text.is_empty() {
        return fail("Type a link or some text, or copy some first.");
    }
    let (width, dark) = qr_squares(&text)?;
    ctx.tick(0.4, "Drawing")?;
    let png = qr_png(width, &dark, 1024);
    let bytes = images::encode_png(&DynamicImage::ImageRgb8(png.clone()), None)?;
    std::fs::create_dir_all(dir)?;
    let a = write_new(dir, "qr-code", "png", &bytes)?;
    let stem = a.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "qr-code".into());
    let b = write_new(dir, &stem, "svg", qr_svg(width, &dark).as_bytes())?;
    let copied = native::copy_image(&DynamicImage::ImageRgb8(png).to_rgba8());
    let short: String = text.chars().take(40).collect();
    let note = format!("{}{}", if short.len() < text.len() { format!("{short}…") } else { short }, if copied { ". Copied too" } else { "" });
    Ok(Outcome { outputs: vec![a, b], note: Some(note), ..Default::default() })
}

// ---------- Password ----------

const LOWER: &str = "abcdefghijkmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &str = "23456789";
const SIGNS: &str = "!@#$%&*-_=+?";

/// A number below `n` from the system's own source of chance, with no lean to any value.
fn below(n: u32) -> Res<u32> {
    let limit = u32::MAX - u32::MAX % n;
    loop {
        let mut b = [0u8; 4];
        getrandom::fill(&mut b).map_err(|_| Fail::Msg("I could not make a password on this computer.".into()))?;
        let v = u32::from_le_bytes(b);
        if v < limit {
            return Ok(v % n);
        }
    }
}

/// A password of `length` signs. `kind` is "all" (letters, numbers and signs), "plain" (letters
/// and numbers) or "pin" (numbers). Letters and numbers that look alike (l and 1, O and 0)
/// are left out. Every kind asked for is in it at least once.
pub fn password_of(length: usize, kind: &str) -> Res<String> {
    let sets: Vec<&str> = match kind {
        "pin" => vec!["0123456789"],
        "plain" => vec![LOWER, UPPER, DIGITS],
        _ => vec![LOWER, UPPER, DIGITS, SIGNS],
    };
    let length = length.clamp(sets.len().max(4), 64);
    let all: Vec<char> = sets.concat().chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(length);
    for set in &sets {
        let set: Vec<char> = set.chars().collect();
        out.push(set[below(set.len() as u32)? as usize]);
    }
    while out.len() < length {
        out.push(all[below(all.len() as u32)? as usize]);
    }
    // Shuffle, so the first signs are not always one of each kind in the same order.
    for i in (1..out.len()).rev() {
        out.swap(i, below(i as u32 + 1)? as usize);
    }
    Ok(out.into_iter().collect())
}

/// Make a password and put it on the clipboard. It is not shown, saved or written down
/// anywhere: it goes from here to the clipboard and nowhere else.
pub fn password(length: &str, kind: &str, _ctx: &Ctx) -> Res<Outcome> {
    let length: usize = length.parse().unwrap_or(20);
    let made = password_of(length, kind)?;
    let count = made.chars().count();
    if !native::copy_text(&made) {
        return fail("I could not reach the clipboard.");
    }
    let what = match kind {
        "pin" => "numbers",
        "plain" => "letters and numbers",
        _ => "letters, numbers and signs",
    };
    let rows = vec![Row::new("Copied", format!("{count} signs: {what}")), Row::new("Kept", "Nowhere. Paste it where you need it".to_string())];
    Ok(Outcome { report: Some(Report { title: "A new password".into(), rows, footer: "It is on the clipboard now".into() }), quiet: true, ..Default::default() })
}

// ---------- Gradient ----------

fn hex_of(text: &str) -> Option<[f32; 3]> {
    let t = text.trim();
    paper::hex_rgb(if t.starts_with('#') { t.to_string() } else { format!("#{t}") }.as_str())
}

fn hex(c: [f32; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", (c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8)
}

/// A picture that runs from one colour to another at an angle, the way CSS draws it
/// (0 is upwards, 90 is to the right).
pub fn gradient_png(a: [f32; 3], b: [f32; 3], angle: f32, w: u32, h: u32) -> RgbImage {
    let (sin, cos) = angle.to_radians().sin_cos();
    let reach = ((w as f32 * sin).abs() + (h as f32 * cos).abs()).max(1.0);
    RgbImage::from_fn(w, h, |x, y| {
        let (dx, dy) = (x as f32 + 0.5 - w as f32 / 2.0, y as f32 + 0.5 - h as f32 / 2.0);
        let t = ((dx * sin - dy * cos) / reach + 0.5).clamp(0.0, 1.0);
        // A hair of noise would hide banding, but an exact picture is easier to trust.
        Rgb([0, 1, 2].map(|k| ((a[k] + (b[k] - a[k]) * t) * 255.0).round() as u8))
    })
}

/// Pairs that look good together, for when no colours are given.
const PAIRS: [(&str, &str); 8] =
    [("#ff7a59", "#ffd0a8"), ("#7b5cff", "#ff8ad1"), ("#2f6bff", "#7fe3ff"), ("#16a37b", "#c9f27a"), ("#111110", "#4a4741"), ("#ff5a3c", "#ffcc4d"), ("#f0eeea", "#d9d4ca"), ("#ff9ecb", "#ffe7a8")];

/// A gradient as a PNG, with the CSS for it on the clipboard. `colours` is two hex codes
/// (with spaces or commas between), or empty for a pair picked by chance.
pub fn gradient(colours: &str, angle: &str, size: &str, ctx: &Ctx) -> Res<Outcome> {
    let dir = out_dir(ctx)?;
    let bad = || Fail::Msg("Write two colours as hex codes, such as #ff5a3c #ffcc4d.".into());
    let words: Vec<&str> = colours.split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|w| !w.is_empty()).collect();
    let (from, to) = match words[..] {
        [] => PAIRS[below(PAIRS.len() as u32)? as usize],
        [a, b] => (a, b),
        _ => return Err(bad()),
    };
    let (a, b) = (hex_of(from).ok_or_else(bad)?, hex_of(to).ok_or_else(bad)?);
    let angle: f32 = angle.parse().unwrap_or(135.0);
    let (w, h) = match size {
        "square" => (1600, 1600),
        "tall" => (1080, 1920),
        _ => (1920, 1080),
    };
    ctx.tick(0.3, "Drawing")?;
    let img = gradient_png(a, b, angle, w, h);
    let bytes = images::encode_png(&DynamicImage::ImageRgb8(img), None)?;
    std::fs::create_dir_all(dir)?;
    let path = write_new(dir, "gradient", "png", &bytes)?;
    let css = format!("background: linear-gradient({}deg, {}, {});", angle.round() as i32, hex(a), hex(b));
    Ok(Outcome { outputs: vec![path], text: Some(css.clone()), note: Some(format!("{w} x {h}. CSS copied")), ..Default::default() })
}

// ---------- The colour under the cursor ----------

/// Hue (degrees), saturation and lightness (parts in a hundred) of a colour.
pub fn hsl(r: u8, g: u8, b: u8) -> (u32, u32, u32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-6 {
        return (0, 0, (l * 100.0).round() as u32);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 } * 60.0;
    (h.round() as u32 % 360, (s * 100.0).round() as u32, (l * 100.0).round() as u32)
}

pub fn colour_card(r: u8, g: u8, b: u8) -> Outcome {
    let code = format!("#{r:02x}{g:02x}{b:02x}");
    let (h, s, l) = hsl(r, g, b);
    let row = |label: &str, detail: String, swatch: bool| Row { copy: Some(detail.clone()), color: swatch.then(|| code.clone()), ..Row::new(label, detail) };
    let rows = vec![row("HEX", code.clone(), true), row("RGB", format!("rgb({r}, {g}, {b})"), false), row("HSL", format!("hsl({h}, {s}%, {l}%)"), false)];
    Outcome { report: Some(Report { title: "The colour you picked".into(), rows, footer: "HEX is copied. Click a line to copy it".into() }), text: Some(code), ..Default::default() }
}

/// Read one dot of the screen: the one under the cursor. The user starts it, points at a
/// colour and holds still; the colour they rest on is the one. No clicks are watched and
/// nothing but that one dot is read.
pub fn pick_colour(ctx: &Ctx) -> Res<Outcome> {
    const WAIT: f32 = 20.0;
    let start = std::time::Instant::now();
    let mut last = native::cursor_dot().ok_or(Fail::Msg("Picking a colour from the screen is not available on this computer yet.".into()))?;
    let mut still = std::time::Instant::now();
    let mut moved = false;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(60));
        let Some(now) = native::cursor_dot() else { continue };
        let ((x, y), [r, g, b]) = now;
        if (x, y) != last.0 {
            moved = true;
            still = std::time::Instant::now();
        }
        last = now;
        let t = start.elapsed().as_secs_f32();
        ctx.tick((t / WAIT).min(0.99), &format!("#{r:02x}{g:02x}{b:02x}"))?;
        // Rested on a spot after moving there: that is it. Never moved: the user went away.
        let rest = still.elapsed().as_secs_f32();
        if moved && (rest >= 1.3 || t >= WAIT) {
            return Ok(colour_card(r, g, b));
        }
        if !moved && t >= WAIT {
            return fail("I did not see the pointer move. Ask again, then point at a colour and hold still.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use serde_json::json;

    fn ctx_in<'a>(dir: &'a Path, cancel: &'a std::sync::atomic::AtomicBool, progress: &'a (dyn Fn(f32, &str) + Sync)) -> Ctx<'a> {
        Ctx { cancel, progress, out_dir: Some(dir) }
    }

    #[test]
    fn a_qr_code_reads_back() {
        let (width, dark) = qr_squares("https://get-hatchling.com").unwrap();
        assert_eq!(dark.len(), width * width);
        // The three finder squares: dark corners with a light ring inside.
        for (x, y) in [(0, 0), (width - 7, 0), (0, width - 7)] {
            assert!(dark[y * width + x] && !dark[(y + 1) * width + x + 1] && dark[(y + 3) * width + x + 3]);
        }
        let png = qr_png(width, &dark, 1024);
        let scale = 1024 / (width as u32 + 8);
        assert_eq!(png.width(), (width as u32 + 8) * scale);
        assert_eq!(png.get_pixel(0, 0).0, [255, 255, 255], "a quiet edge");
        assert_eq!(png.get_pixel(4 * scale + 1, 4 * scale + 1).0, [17, 17, 16]);
        // Every square of the picture is the square of the code.
        for y in 0..width {
            for x in 0..width {
                let p = png.get_pixel((x as u32 + 4) * scale + scale / 2, (y as u32 + 4) * scale + scale / 2).0;
                assert_eq!(p == [17, 17, 16], dark[y * width + x]);
            }
        }
        // The SVG covers exactly the dark squares.
        let svg = qr_svg(width, &dark);
        let bars: usize = svg.split('M').skip(1).map(|b| b.split('h').nth(1).unwrap().split('v').next().unwrap().parse::<usize>().unwrap()).sum();
        assert_eq!(bars, dark.iter().filter(|d| **d).count());
        assert!(svg.starts_with("<svg") && svg.contains(&format!("viewBox=\"0 0 {0} {0}\"", width + 8)));
        assert!(qr_squares(&"x".repeat(5000)).is_err());

        let dir = TempDir::new("make-qr");
        let (cancel, progress) = (std::sync::atomic::AtomicBool::new(false), |_: f32, _: &str| {});
        // (The clipboard is not touched in tests: see `native::copy_image`.)
        let out = qr("hello there", &ctx_in(&dir.0, &cancel, &progress)).unwrap();
        let names: Vec<_> = out.outputs.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names, ["qr-code.png", "qr-code.svg"]);
        let again = qr("hello there", &ctx_in(&dir.0, &cancel, &progress)).unwrap();
        assert_eq!(again.outputs[1].file_name().unwrap(), "qr-code-1.svg");
    }

    #[test]
    fn passwords_have_every_kind_and_differ() {
        let a = password_of(20, "all").unwrap();
        assert_eq!(a.chars().count(), 20);
        for set in [LOWER, UPPER, DIGITS, SIGNS] {
            assert!(a.chars().any(|c| set.contains(c)), "{set}");
        }
        assert!(!a.contains(['l', 'I', 'O', '0', '1']));
        assert_ne!(a, password_of(20, "all").unwrap());
        let plain = password_of(12, "plain").unwrap();
        assert!(plain.chars().all(|c| c.is_ascii_alphanumeric()) && plain.len() == 12);
        let pin = password_of(6, "pin").unwrap();
        assert!(pin.chars().all(|c| c.is_ascii_digit()) && pin.len() == 6);
        assert_eq!(password_of(1, "all").unwrap().len(), 4);
        assert_eq!(password_of(500, "all").unwrap().len(), 64);
        // Every sign turns up: none is left out by the way a number is picked.
        let many: String = (0..40).map(|_| password_of(64, "pin").unwrap()).collect();
        assert!(('0'..='9').all(|d| many.contains(d)));
    }

    #[test]
    fn a_gradient_runs_the_way_css_does() {
        let (red, blue) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        // 90 degrees: left to right.
        let g = gradient_png(red, blue, 90.0, 200, 100);
        assert!(g.get_pixel(0, 50).0[0] > 250 && g.get_pixel(199, 50).0[2] > 250);
        assert_eq!(g.get_pixel(100, 10).0, g.get_pixel(100, 90).0);
        // 0 degrees: bottom to top. 180: top to bottom.
        assert!(gradient_png(red, blue, 0.0, 100, 200).get_pixel(50, 199).0[0] > 250);
        assert!(gradient_png(red, blue, 180.0, 100, 200).get_pixel(50, 0).0[0] > 250);
        // 135 degrees: from the top left corner to the bottom right one.
        let d = gradient_png(red, blue, 135.0, 200, 200);
        assert!(d.get_pixel(0, 0).0[0] > 250 && d.get_pixel(199, 199).0[2] > 250);

        let dir = TempDir::new("make-gradient");
        let (cancel, progress) = (std::sync::atomic::AtomicBool::new(false), |_: f32, _: &str| {});
        let ctx = ctx_in(&dir.0, &cancel, &progress);
        let out = gradient("#ff5a3c, ffcc4d", "135", "wide", &ctx).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "gradient.png");
        assert_eq!(images::dimensions(&out.outputs[0]).unwrap(), (1920, 1080));
        assert_eq!(out.text.as_deref(), Some("background: linear-gradient(135deg, #ff5a3c, #ffcc4d);"));
        assert!(gradient("red #fff", "0", "wide", &ctx).is_err());
        assert!(gradient("#fff", "0", "wide", &ctx).is_err());
        // No colours given: a pair is picked, and the CSS says which.
        let any = gradient("", "90", "tall", &ctx).unwrap();
        assert_eq!(images::dimensions(&any.outputs[0]).unwrap(), (1080, 1920));
        assert!(any.text.unwrap().starts_with("background: linear-gradient(90deg, #"));
    }

    #[test]
    fn a_colour_is_told_three_ways() {
        assert_eq!(hsl(255, 0, 0), (0, 100, 50));
        assert_eq!(hsl(0, 128, 0), (120, 100, 25));
        assert_eq!(hsl(255, 255, 255), (0, 0, 100));
        assert_eq!(hsl(128, 128, 128), (0, 0, 50));
        assert_eq!(hsl(255, 90, 60), (9, 100, 62));
        let card = colour_card(255, 90, 60);
        let rows = card.report.unwrap().rows;
        assert_eq!(rows.iter().map(|r| r.detail.as_str()).collect::<Vec<_>>(), ["#ff5a3c", "rgb(255, 90, 60)", "hsl(9, 100%, 62%)"]);
        assert_eq!(rows[0].color.as_deref(), Some("#ff5a3c"));
        assert!(rows.iter().all(|r| r.copy.is_some()));
        assert_eq!(card.text.as_deref(), Some("#ff5a3c"));
    }

    #[test]
    fn made_things_run_without_a_file() {
        let dir = TempDir::new("make-run");
        let (cancel, progress) = (std::sync::atomic::AtomicBool::new(false), |_: f32, _: &str| {});
        let ctx = ctx_in(&dir.0, &cancel, &progress);
        let out = crate::feed::run("make.gradient", &[], &json!({ "colours": "#111110 #f0eeea", "angle": "90", "size": "square" }), &ctx).unwrap();
        assert_eq!(images::dimensions(&out.outputs[0]).unwrap(), (1600, 1600));
        // Anything else still needs a file, and so does Make without a folder to save in.
        assert!(run_now("img.convert", &[], json!({})).is_err());
        assert!(run_now("make.gradient", &[], json!({})).is_err());
    }
}
