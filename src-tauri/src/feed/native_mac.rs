//! macOS side of `native.rs`. The Finder selection is written but not yet run on a Mac; reading
//! text (Vision) and drawing PDF pages (PDFKit) are still to do and fail with a plain message.

use super::super::{Res, fail};
use std::path::{Path, PathBuf};

pub fn ocr(_img: &image::DynamicImage) -> Res<String> {
    fail("Reading text in pictures is not available on this computer.")
}

pub fn render_pdf(_path: &Path, _dpi: f32, _limit: Option<u32>, _each: &mut dyn FnMut(u32, u32, image::DynamicImage) -> Res<()>) -> Res<u32> {
    fail("Drawing PDF pages is not available on this computer.")
}

/// The files selected in Finder, when Finder is the app in front. Asked through AppleScript,
/// so the first time macOS asks the user whether Hatchling Desktop may control Finder
/// (System Settings, Privacy and Security, Automation). Not yet run on a Mac.
pub fn finder_selection() -> Result<Vec<PathBuf>, String> {
    const SCRIPT: &str = r#"tell application "Finder"
    if not frontmost then return ""
    set out to ""
    repeat with f in (get selection as alias list)
        set out to out & POSIX path of f & linefeed
    end repeat
    return out
end tell"#;
    let run = std::process::Command::new("/usr/bin/osascript").arg("-e").arg(SCRIPT).output();
    let Ok(out) = run else { return Ok(Vec::new()) };
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        // -1743: the user said no to controlling Finder.
        if why.contains("-1743") || why.contains("Not authorized") || why.contains("Not authorised") {
            return Err("Allow Hatchling Desktop to control Finder in System Settings, under Privacy and Security, Automation.".into());
        }
        return Ok(Vec::new());
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect())
}
