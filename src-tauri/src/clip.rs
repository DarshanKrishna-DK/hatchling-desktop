//! Read the clipboard only on request. History comes from Windows, never from a local log.

use serde::Serialize;

/// Longer text than this is not worked on (it would not fit the card in any useful way).
pub const MAX_CHARS: usize = 1_000_000;

#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Clip {
    Text { text: String },
    TooLong { chars: usize },
    Files { count: usize, names: Vec<String> },
    Image { width: usize, height: usize, preview: Option<String> },
    Empty,
}

fn sort(text: Option<String>, files: &[std::path::PathBuf], image: impl FnOnce() -> Option<arboard::ImageData<'static>>) -> Clip {
    if !files.is_empty() {
        let names = files.iter().take(12).filter_map(|p| p.file_name())
            .map(|name| name.to_string_lossy().into_owned()).collect();
        return Clip::Files { count: files.len(), names };
    }
    match text {
        Some(t) if !t.trim().is_empty() => {
            let chars = t.chars().count();
            if chars > MAX_CHARS { Clip::TooLong { chars } } else { Clip::Text { text: t } }
        }
        _ => {
            let Some(pic) = image() else { return Clip::Empty };
            let (width, height) = (pic.width, pic.height);
            let preview = image::RgbaImage::from_raw(width as u32, height as u32, pic.bytes.into_owned())
                .and_then(|img| crate::feed::images::thumb_of(&image::DynamicImage::ImageRgba8(img), 480));
            Clip::Image { width, height, preview }
        }
    }
}

/// Read the clipboard now. Only called when the user opens the Clipboard helper.
#[tauri::command(async)]
pub fn clip_read() -> Clip {
    let files = crate::feed::native::clipboard_files();
    let text = if files.is_empty() { crate::feed::native::paste_text() } else { None };
    sort(text, &files, || arboard::Clipboard::new().and_then(|mut c| c.get_image()).ok())
}

/// The user must explicitly request recent text. Never enable history or change OS settings.
#[tauri::command(async)]
pub fn clip_recent_text(window: tauri::WebviewWindow) -> Result<Vec<String>, String> {
    if window.label() != "main" {
        return Err("Open Clipboard from your companion.".into());
    }
    #[cfg(not(windows))]
    return Err("Recent text is available on Windows.".into());
    #[cfg(windows)]
    {
        use windows::ApplicationModel::DataTransfer::{Clipboard, ClipboardHistoryItemsResultStatus};
        let unavailable = |_| "Windows clipboard history is unavailable.".to_owned();
        if !Clipboard::IsHistoryEnabled().map_err(unavailable)? {
            return Err("Clipboard history is off. Press Windows + V to manage it.".into());
        }
        let history = Clipboard::GetHistoryItemsAsync().and_then(|op| op.join()).map_err(unavailable)?;
        if history.Status().map_err(unavailable)? != ClipboardHistoryItemsResultStatus::Success {
            return Err("Windows did not allow access to clipboard history.".into());
        }
        let items = history.Items().map_err(unavailable)?;
        let mut recent = Vec::new();
        for i in 0..items.Size().map_err(unavailable)?.min(25) {
            let Ok(value) = items.GetAt(i).and_then(|item| item.Content())
                .and_then(|data| data.GetTextAsync()).and_then(|op| op.join()) else { continue };
            let text = value.to_string();
            if !text.trim().is_empty() && text.len() <= 100_000 && !recent.contains(&text) {
                recent.push(text);
                if recent.len() == 10 { break; }
            }
        }
        Ok(recent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clipboard_is_sorted_by_what_it_holds() {
        assert_eq!(sort(Some("hello".into()), &[], || panic!()), Clip::Text { text: "hello".into() });
        assert_eq!(sort(Some("   \n".into()), &[], || None), Clip::Empty);
        assert_eq!(sort(None, &["private/a.txt".into(), "b.jpg".into()], || panic!()),
            Clip::Files { count: 2, names: vec!["a.txt".into(), "b.jpg".into()] });
        let pixel = arboard::ImageData { width: 1, height: 1, bytes: vec![255, 0, 0, 255].into() };
        assert!(matches!(sort(None, &[], || Some(pixel)), Clip::Image { preview: Some(_), .. }));
        assert_eq!(sort(Some("x".repeat(MAX_CHARS + 1)), &[], || None), Clip::TooLong { chars: MAX_CHARS + 1 });
    }

    #[test]
    fn it_is_refused_while_signed_out() {
        assert!(!crate::access::allows(false, "clip_read"));
        assert!(!crate::access::allows(false, "clip_recent_text"));
        assert!(crate::access::allows(true, "clip_read"));
    }
}
