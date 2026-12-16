//! What kind of file is this? Decided by the first bytes of the file, not by its name.

use super::office::{Family, OfficeKind};
use super::Kind;
use std::io::Read;
use std::path::Path;

/// Read the head of the file and say what it is.
#[cfg(test)]
pub fn kind_of(path: &Path) -> Kind {
    kind_and_office(path).0
}

/// What the file is, and for office files which one (Word, PowerPoint, Excel and the rest).
pub fn kind_and_office(path: &Path) -> (Kind, Option<OfficeKind>) {
    let mut head = [0u8; 8192];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let kind = kind_of_bytes(&head[..n], path);
    // Office files are zips or old compound files inside, and RTF is text: look closer.
    if matches!(kind, Kind::Zip | Kind::Other | Kind::Text) {
        if let Some(k) = super::office::sniff_office(path) {
            let kind = match k.family() {
                Family::Words => Kind::Word,
                Family::Slides => Kind::Slides,
                Family::Tables => Kind::Sheet,
            };
            return (kind, Some(k));
        }
    }
    (kind, None)
}

pub fn kind_of_bytes(head: &[u8], path: &Path) -> Kind {
    // PDFs may have a little junk before the header.
    if head.windows(5).take(1024).any(|w| w == b"%PDF-") {
        return Kind::Pdf;
    }
    if let Some(t) = infer::get(head) {
        use infer::MatcherType as M;
        match t.matcher_type() {
            M::Image => return Kind::Image,
            M::Video => return Kind::Video,
            M::Audio => return Kind::Audio,
            // XML and HTML are text: look closer below.
            M::Text => {}
            M::Archive if t.mime_type() == "application/zip" => {
                // Office files and the like are zips inside; only offer Unzip for real zips.
                return if has_ext(path, &["zip"]) || path.extension().is_none() { Kind::Zip } else { Kind::Other };
            }
            _ => return Kind::Other,
        }
    }
    if head.is_empty() || !looks_like_text(head) {
        return Kind::Other;
    }
    text_kind(head, path)
}

/// Which kind of text this is. The name helps here, because a table and a note look alike inside.
fn text_kind(head: &[u8], path: &Path) -> Kind {
    let start = String::from_utf8_lossy(&head[..head.len().min(2048)]);
    let start = start.trim_start_matches('\u{feff}').trim_start();
    if has_ext(path, &["svg"]) || (start.starts_with("<svg") || (start.starts_with("<?xml") && start.contains("<svg"))) {
        return if String::from_utf8_lossy(head).contains("<svg") { Kind::Svg } else { Kind::Text };
    }
    if has_ext(path, &["csv", "tsv"]) {
        return Kind::Csv;
    }
    if has_ext(path, &["json", "geojson", "jsonc", "webmanifest"]) || (path.extension().is_none() && (start.starts_with('{') || start.starts_with('['))) {
        return Kind::Json;
    }
    if has_ext(path, &["md", "markdown", "mdown", "mkd"]) {
        return Kind::Markdown;
    }
    Kind::Text
}

fn has_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension().and_then(|e| e.to_str()).map(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x))).unwrap_or(false)
}

fn looks_like_text(head: &[u8]) -> bool {
    if head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        // A multi-byte character may be cut off at the end of the buffer.
        Err(e) => e.valid_up_to() + 4 >= head.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_by_content() {
        let p = Path::new("x.bin");
        assert_eq!(kind_of_bytes(b"%PDF-1.7\n...", p), Kind::Pdf);
        assert_eq!(kind_of_bytes(b"\xEF\xBB\xBF junk %PDF-1.4", p), Kind::Pdf);
        assert_eq!(kind_of_bytes(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", p), Kind::Image);
        assert_eq!(kind_of_bytes(b"\xFF\xD8\xFF\xE0\0\x10JFIF", p), Kind::Image);
        assert_eq!(kind_of_bytes(b"RIFF\x24\0\0\0WEBPVP8 ", p), Kind::Image);
        assert_eq!(kind_of_bytes(b"hello, world\n", p), Kind::Text);
        assert_eq!(kind_of_bytes("naïve café".as_bytes(), p), Kind::Text);
        assert_eq!(kind_of_bytes(b"\0\x01\x02\x03", p), Kind::Other);
        assert_eq!(kind_of_bytes(b"", p), Kind::Other);
    }

    #[test]
    fn kinds_of_text() {
        let svg = br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>"#;
        assert_eq!(kind_of_bytes(svg, Path::new("logo.svg")), Kind::Svg);
        assert_eq!(kind_of_bytes(svg, Path::new("logo.txt")), Kind::Svg);
        assert_eq!(kind_of_bytes(b"not a drawing", Path::new("logo.svg")), Kind::Text);
        assert_eq!(kind_of_bytes(b"a,b\n1,2\n", Path::new("t.csv")), Kind::Csv);
        assert_eq!(kind_of_bytes(b"a\tb\n1\t2\n", Path::new("T.TSV")), Kind::Csv);
        assert_eq!(kind_of_bytes(b"a,b\n1,2\n", Path::new("t.txt")), Kind::Text);
        assert_eq!(kind_of_bytes(b"{\"a\": 1}", Path::new("x.json")), Kind::Json);
        assert_eq!(kind_of_bytes(b"  [1, 2]", Path::new("data")), Kind::Json);
        assert_eq!(kind_of_bytes(b"# Title\n\nHello", Path::new("README.md")), Kind::Markdown);
        assert_eq!(kind_of_bytes(b"# Title\n\nHello", Path::new("notes.txt")), Kind::Text);
    }

    #[test]
    fn zips_and_office_files() {
        let zip = b"PK\x03\x04\x14\0\0\0\x08\0";
        assert_eq!(kind_of_bytes(zip, Path::new("photos.zip")), Kind::Zip);
        assert_eq!(kind_of_bytes(zip, Path::new("PHOTOS.ZIP")), Kind::Zip);
        assert_eq!(kind_of_bytes(zip, Path::new("book.epub")), Kind::Other);
        assert_eq!(kind_of_bytes(zip, Path::new("app.jar")), Kind::Other);
    }
}
