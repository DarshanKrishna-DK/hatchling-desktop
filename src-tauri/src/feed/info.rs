//! File info: a card that says what a file really is (by what is inside it, not by its name),
//! how big it is, when it was made and changed, a few details for pictures, PDFs and text,
//! and its fingerprints.

use super::{Ctx, Kind, Outcome, Report, Res, Row, file_name, human_size, images, pdf, sniff, tables};
use std::io::Read;
use std::path::Path;
use std::time::SystemTime;

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// A moment as the clock on this computer shows it, such as "16 Dec 2026, 14:03".
pub fn local_stamp(t: SystemTime) -> String {
    let utc = time::OffsetDateTime::from(t);
    let local = time::UtcOffset::local_offset_at(utc).map(|o| utc.to_offset(o)).unwrap_or(utc);
    format!("{} {} {}, {:02}:{:02}", local.day(), MONTHS[local.month() as usize - 1], local.year(), local.hour(), local.minute())
}

/// Endings that mean the same kind of file.
const SAME: &[&[&str]] = &[&["jpg", "jpeg", "jpe", "jfif"], &["tif", "tiff"], &["mp4", "m4v"], &["mov", "qt"], &["mpg", "mpeg"], &["heic", "heif"], &["ico", "cur"]];

fn same_ending(a: &str, b: &str) -> bool {
    a == b || SAME.iter().any(|g| g.contains(&a) && g.contains(&b))
}

/// What the file is, in plain words, and the ending its content calls for (when known).
pub fn kind_words(head: &[u8], path: &Path) -> (String, Option<&'static str>) {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let kind = sniff::kind_of_bytes(head, path);
    if kind == Kind::Pdf {
        return ("PDF document".into(), Some("pdf"));
    }
    if let Some(t) = infer::get(head) {
        use infer::MatcherType as M;
        let upper = t.extension().to_uppercase();
        let words = match t.matcher_type() {
            M::Image => format!("{upper} picture"),
            M::Video => format!("{upper} video"),
            M::Audio => format!("{upper} sound"),
            M::Font => format!("{upper} font"),
            M::Archive if t.mime_type() == "application/zip" => match ext.as_str() {
                "docx" => "Word document".into(),
                "xlsx" => "Excel spreadsheet".into(),
                "pptx" => "PowerPoint slides".into(),
                "epub" => "EPUB book".into(),
                "jar" => "Java archive".into(),
                "apk" => "Android app".into(),
                "odt" | "ods" | "odp" => "OpenDocument file".into(),
                _ => "Zip file".into(),
            },
            M::Archive => format!("{upper} archive"),
            M::Doc => format!("{upper} document"),
            M::Book => format!("{upper} book"),
            M::App => "Program".into(),
            _ => format!("{upper} file"),
        };
        // Only vouch for the ending where the content leaves no doubt.
        let sure = matches!(t.matcher_type(), M::Image | M::Video | M::Audio).then_some(t.extension());
        return (format!("{words} ({})", t.mime_type()), sure);
    }
    let words = match kind {
        Kind::Svg => "SVG drawing",
        Kind::Csv => "Table as text (CSV)",
        Kind::Json => "JSON data",
        Kind::Markdown => "Markdown note",
        Kind::Text => "Plain text",
        _ if head.is_empty() => "Empty file",
        _ => "Not a kind I know",
    };
    (words.into(), None)
}

fn row(label: &str, detail: impl Into<String>) -> Row {
    let detail = detail.into();
    Row { copy: Some(detail.clone()), ..Row::new(label, detail) }
}

/// MD5, SHA-1 and SHA-256 of a file, read once.
fn fingerprints(path: &Path, ctx: &Ctx, size: u64) -> Res<[String; 3]> {
    use sha2::Digest;
    let mut file = std::fs::File::open(path)?;
    let (mut md5, mut sha1, mut sha256) = (md5::Md5::new(), sha1::Sha1::new(), sha2::Sha256::new());
    let mut buf = vec![0u8; 1024 * 1024];
    let mut done = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        md5.update(&buf[..n]);
        sha1.update(&buf[..n]);
        sha256.update(&buf[..n]);
        done += n as u64;
        ctx.tick(0.15 + 0.8 * done as f32 / size.max(1) as f32, "Working out the fingerprints")?;
    }
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    Ok([hex(&md5.finalize()), hex(&sha1.finalize()), hex(&sha256.finalize())])
}

pub fn card(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let md = std::fs::metadata(input)?;
    let mut head = vec![0u8; 8192];
    let n = std::fs::File::open(input)?.read(&mut head)?;
    head.truncate(n);
    let kind = sniff::kind_of_bytes(&head, input);
    let (words, true_ext) = kind_words(&head, input);
    let ext = input.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();

    let mut rows = vec![row("Kind", words)];
    if let Some(real) = true_ext.filter(|real| !ext.is_empty() && !same_ending(real, &ext)) {
        rows.push(row("Name", format!("Ends in .{ext}, but the inside is {}", real.to_uppercase())));
    }
    let size = md.len();
    rows.push(row("Size", if size < 1024 { human_size(size) } else { format!("{} ({} bytes)", human_size(size), tables::thousands(size as f64)) }));
    if let Ok(t) = md.created() {
        rows.push(row("Made", local_stamp(t)));
    }
    if let Ok(t) = md.modified() {
        rows.push(row("Changed", local_stamp(t)));
    }
    ctx.tick(0.05, "")?;

    match kind {
        Kind::Image => {
            if let Some((w, h)) = images::dimensions(input) {
                let mp = w as f64 * h as f64 / 1_000_000.0;
                rows.push(row("Picture size", if mp >= 0.1 { format!("{w} x {h} ({mp:.1} megapixels)") } else { format!("{w} x {h}") }));
            }
            if let Some(color) = image::ImageReader::open(input).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.into_decoder().ok()).map(|d| image::ImageDecoder::color_type(&d)) {
                // Many pictures keep room for see-through dots and use none (screenshots, most
                // PNGs saved by apps): say so only when some dot really is see-through. Very large
                // pictures are not read through for this.
                let small = images::dimensions(input).is_some_and(|(w, h)| (w as u64) * (h as u64) <= 40_000_000);
                let see_through = color.has_alpha() && (!small || images::load(input).map_or(true, |img| images::has_real_alpha(&img)));
                let what = match (color.has_color(), see_through) {
                    (true, true) => "Colour, with see-through parts",
                    (true, false) => "Colour",
                    (false, true) => "Grey, with see-through parts",
                    (false, false) => "Grey",
                };
                rows.push(row("Colours", format!("{what}, {} bits a dot", color.bits_per_pixel())));
            }
        }
        Kind::Pdf => {
            if super::pdf_more::needs_password(input) {
                rows.push(row("Lock", "Needs a password to open"));
            } else if let Some(pages) = pdf::page_count(input) {
                rows.push(row("Pages", pages.to_string()));
            }
            if let Some(v) = head.windows(5).position(|w| w == b"%PDF-").and_then(|at| head.get(at + 5..at + 8)).and_then(|v| std::str::from_utf8(v).ok()) {
                rows.push(row("PDF version", v.trim()));
            }
        }
        Kind::Text | Kind::Csv | Kind::Json | Kind::Markdown | Kind::Svg if size <= 64 * 1024 * 1024 => {
            let text = tables::decode(&std::fs::read(input)?);
            rows.push(row("Lines", tables::thousands(text.lines().count() as f64)));
            rows.push(row("Words", tables::thousands(text.split_whitespace().count() as f64)));
            rows.push(row("Letters", tables::thousands(text.chars().filter(|c| !c.is_whitespace()).count() as f64)));
        }
        _ => {}
    }

    let [md5, sha1, sha256] = fingerprints(input, ctx, size)?;
    rows.push(row("SHA-256", sha256));
    rows.push(row("SHA-1", sha1));
    rows.push(row("MD5", md5));

    let text = rows.iter().map(|r| format!("{}: {}", r.label, r.detail)).collect::<Vec<_>>().join("\n");
    Ok(Outcome { report: Some(Report { title: file_name(input), rows, footer: "Click a line to copy it".into() }), text: Some(text), quiet: true, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use serde_json::json;

    fn detail<'a>(report: &'a Report, label: &str) -> &'a str {
        report.rows.iter().find(|r| r.label == label).map(|r| r.detail.as_str()).unwrap_or_else(|| panic!("no {label} row"))
    }

    #[test]
    fn a_picture_with_the_wrong_name_is_seen_through() {
        let dir = TempDir::new("info");
        let file = dir.path("notes.txt");
        image::RgbaImage::from_pixel(640, 480, image::Rgba([1, 2, 3, 200])).save_with_format(&file, image::ImageFormat::Png).unwrap();
        let out = run_now("any.info", &[file.clone()], json!({})).unwrap();
        assert!(out.quiet, "the card does not take over the clipboard");
        let report = out.report.unwrap();
        assert_eq!(report.title, "notes.txt");
        assert_eq!(detail(&report, "Kind"), "PNG picture (image/png)");
        assert_eq!(detail(&report, "Name"), "Ends in .txt, but the inside is PNG");
        assert_eq!(detail(&report, "Picture size"), "640 x 480 (0.3 megapixels)");
        assert_eq!(detail(&report, "Colours"), "Colour, with see-through parts, 32 bits a dot");
        // Room for see-through dots, but every dot solid: not called see-through.
        let solid = dir.path("solid.png");
        image::RgbaImage::from_pixel(64, 48, image::Rgba([1, 2, 3, 255])).save_with_format(&solid, image::ImageFormat::Png).unwrap();
        let solid_out = run_now("any.info", &[solid], json!({})).unwrap();
        assert_eq!(detail(&solid_out.report.unwrap(), "Colours"), "Colour, 32 bits a dot");
        assert!(detail(&report, "Size").ends_with("bytes)") || detail(&report, "Size").ends_with("bytes"));
        // The dates read like "16 Dec 2026, 14:03".
        let changed = detail(&report, "Changed");
        assert!(changed.contains(", ") && changed.contains(':') && MONTHS.iter().any(|m| changed.contains(m)), "{changed}");
        // The fingerprints are the real ones.
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        assert_eq!(detail(&report, "SHA-256"), crate::feed::hash::sha256(&file, |_| Ok(())).unwrap());
        assert_eq!(detail(&report, "SHA-256").len(), 64);
        assert_eq!(detail(&report, "SHA-1").len(), 40);
        assert_eq!(detail(&report, "MD5").len(), 32);
        assert!(report.rows.iter().all(|r| r.copy.as_deref() == Some(r.detail.as_str())));
        let _ = ctx;
    }

    #[test]
    fn known_fingerprints() {
        let dir = TempDir::new("info-hash");
        let file = dir.path("abc.txt");
        std::fs::write(&file, "abc").unwrap();
        let report = run_now("any.info", &[file], json!({})).unwrap().report.unwrap();
        assert_eq!(detail(&report, "MD5"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(detail(&report, "SHA-1"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(detail(&report, "SHA-256"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(detail(&report, "Kind"), "Plain text");
        assert_eq!(detail(&report, "Size"), "3 bytes");
        assert_eq!((detail(&report, "Lines"), detail(&report, "Words"), detail(&report, "Letters")), ("1", "1", "3"));
        assert!(!report.rows.iter().any(|r| r.label == "Name"));
    }

    #[test]
    fn kinds_in_plain_words() {
        let words = |head: &[u8], name: &str| kind_words(head, Path::new(name)).0;
        assert_eq!(words(b"%PDF-1.7\n", "a.pdf"), "PDF document");
        assert_eq!(words(b"\xFF\xD8\xFF\xE0\0\x10JFIF", "a.jpeg"), "JPG picture (image/jpeg)");
        assert_eq!(words(b"PK\x03\x04\x14\0\0\0\x08\0", "a.docx"), "Word document (application/zip)");
        assert_eq!(words(b"PK\x03\x04\x14\0\0\0\x08\0", "a.zip"), "Zip file (application/zip)");
        assert_eq!(words(b"a,b\n1,2\n", "t.csv"), "Table as text (CSV)");
        assert_eq!(words(b"{}", "t.json"), "JSON data");
        assert_eq!(words(b"# hi", "t.md"), "Markdown note");
        assert_eq!(words(b"", "empty.bin"), "Empty file");
        assert_eq!(words(b"\0\x01\x02", "x.bin"), "Not a kind I know");
        assert!(same_ending("jpg", "jpeg") && same_ending("tif", "tiff") && !same_ending("png", "jpg"));
    }

    #[test]
    fn a_pdf_says_its_pages() {
        let dir = TempDir::new("info-pdf");
        let file = dir.path("book.pdf");
        super::super::pdf::tests::make_pdf(&file, "B", 4);
        let report = run_now("any.info", &[file], json!({})).unwrap().report.unwrap();
        assert_eq!(detail(&report, "Kind"), "PDF document");
        assert_eq!(detail(&report, "Pages"), "4");
        assert!(detail(&report, "PDF version").starts_with("1."), "{}", detail(&report, "PDF version"));
    }

    #[test]
    fn dates_read_well() {
        let s = local_stamp(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400 * 365));
        // One year after 1970, whatever the time zone: late 1970 or early 1971.
        assert!(s.contains("1970") || s.contains("1971"), "{s}");
    }
}
