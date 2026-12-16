//! Clipboard helper: what is on the clipboard, read once when the user opens the helper from
//! the actions circle, and never in the background. The smart actions run in the page
//! (src/clip); a result goes back to the clipboard only when the user clicks Copy result
//! (with `feed_copy`, the same command the result cards use).

use serde::Serialize;

/// Longer text than this is not worked on (it would not fit the card in any useful way).
pub const MAX_CHARS: usize = 1_000_000;

#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Clip {
    Text { text: String },
    TooLong { chars: usize },
    Files { count: usize },
    Image,
    Empty,
}

/// Sort what the clipboard holds. `text` is its text, if any; `files` and `image` say whether
/// it holds files or a picture instead.
pub fn sort(text: Option<String>, files: usize, image: impl FnOnce() -> bool) -> Clip {
    if files > 0 {
        return Clip::Files { count: files };
    }
    match text {
        Some(t) if !t.trim().is_empty() => {
            let chars = t.chars().count();
            if chars > MAX_CHARS { Clip::TooLong { chars } } else { Clip::Text { text: t } }
        }
        _ if image() => Clip::Image,
        _ => Clip::Empty,
    }
}

/// Read the clipboard now. Only called when the user opens the Clipboard helper.
#[tauri::command(async)]
pub fn clip_read() -> Clip {
    let files = crate::feed::native::clipboard_files().len();
    let text = if files > 0 { None } else { crate::feed::native::paste_text() };
    sort(text, files, || arboard::Clipboard::new().and_then(|mut c| c.get_image()).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clipboard_is_sorted_by_what_it_holds() {
        assert_eq!(sort(Some("hello".into()), 0, || false), Clip::Text { text: "hello".into() });
        assert_eq!(sort(Some("   \n".into()), 0, || false), Clip::Empty);
        assert_eq!(sort(None, 2, || true), Clip::Files { count: 2 });
        assert_eq!(sort(None, 0, || true), Clip::Image);
        assert_eq!(sort(None, 0, || false), Clip::Empty);
        assert_eq!(sort(Some("x".repeat(MAX_CHARS + 1)), 0, || false), Clip::TooLong { chars: MAX_CHARS + 1 });
    }

    #[test]
    fn it_is_refused_while_signed_out() {
        assert!(!crate::access::allows(false, "clip_read"));
        assert!(crate::access::allows(true, "clip_read"));
    }
}
