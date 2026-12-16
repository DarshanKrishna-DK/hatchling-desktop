//! What kind of file is this? Decided by the first bytes of the file, not by its name.

use super::Kind;
use std::io::Read;
use std::path::Path;

/// Read the head of the file and say what it is.
pub fn kind_of(path: &Path) -> Kind {
    let mut head = [0u8; 8192];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    kind_of_bytes(&head[..n], path)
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
            M::Archive if t.mime_type() == "application/zip" => {
                // Office files and the like are zips inside; only offer Unzip for real zips.
                return if has_ext(path, &["zip"]) || path.extension().is_none() { Kind::Zip } else { Kind::Other };
            }
            _ => return Kind::Other,
        }
    }
    if !head.is_empty() && looks_like_text(head) { Kind::Text } else { Kind::Other }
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
    fn zips_and_office_files() {
        let zip = b"PK\x03\x04\x14\0\0\0\x08\0";
        assert_eq!(kind_of_bytes(zip, Path::new("photos.zip")), Kind::Zip);
        assert_eq!(kind_of_bytes(zip, Path::new("PHOTOS.ZIP")), Kind::Zip);
        assert_eq!(kind_of_bytes(zip, Path::new("book.epub")), Kind::Other);
        assert_eq!(kind_of_bytes(zip, Path::new("app.jar")), Kind::Other);
    }
}
