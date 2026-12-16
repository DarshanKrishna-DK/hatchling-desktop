//! The workbench: one window for the tools that need more room than the fan (sign a PDF, frame
//! a screenshot, edit a photo). The drawing is done in
//! `feed::bench`; this file holds the window and the commands its page calls. Everything stays
//! on this computer: signatures and business details are kept in the app's own folder.

use crate::feed::bench::{self, FrameOpts, PhotoOpts, SignOpts};
use crate::feed::{Ctx, Fail, images, native};
use image::{DynamicImage, RgbaImage};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const BENCH: &str = "workbench";
const TOOLS: [&str; 3] = ["sign", "frame", "photo"];
/// The longest side of the picture the previews are made from.
const PREVIEW: u32 = 1100;
const MAX_SIGNATURES: usize = 12;

/// What the window should show when its page has loaded.
static PENDING: Mutex<Option<(String, Option<String>)>> = Mutex::new(None);
/// The small copy of the picture being worked on, so every move of a slider does not read the
/// file again.
static SOURCE: Mutex<Option<(PathBuf, RgbaImage)>> = Mutex::new(None);

fn say(f: Fail) -> String {
    match f {
        Fail::Msg(m) => m,
        Fail::Cancelled => "Stopped.".into(),
    }
}

fn quiet<T>(work: impl FnOnce(&Ctx) -> T, out_dir: Option<&Path>) -> T {
    let cancel = AtomicBool::new(false);
    let progress = |_: f32, _: &str| {};
    work(&Ctx { cancel: &cancel, progress: &progress, out_dir })
}

fn out_dir(app: &AppHandle) -> Option<PathBuf> {
    crate::feeding::results_dir(app)
}

fn home(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok()
}

// ---------- The window ----------

/// Open the workbench on a tool, with a file if the tool works on one. Async: building a window
/// from a command that runs on the main thread waits for that same thread, and hangs.
#[tauri::command]
pub async fn workbench_open(app: AppHandle, tool: String, path: Option<String>) -> Result<(), String> {
    if !TOOLS.contains(&tool.as_str()) {
        return Err("I do not know that tool.".into());
    }
    let path = path.filter(|p| Path::new(p).is_file());
    if let Some(w) = app.get_webview_window(BENCH) {
        let _ = app.emit_to(BENCH, "bench:open", serde_json::json!({ "tool": tool, "path": path }));
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    *PENDING.lock().unwrap() = Some((tool, path));
    let w = WebviewWindowBuilder::new(&app, BENCH, WebviewUrl::App("workbench.html".into()))
        .title("Hatchling workbench")
        .inner_size(1020.0, 700.0)
        .min_inner_size(820.0, 560.0)
        .resizable(true)
        .center()
        .visible(false)
        .background_color(tauri::window::Color(240, 238, 234, 255))
        .build()
        .map_err(|_| "I could not open the workbench.".to_string())?;
    // The page shows the window once it has drawn. This is the fallback.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1800));
        if !w.is_visible().unwrap_or(true) {
            let _ = w.show();
            let _ = w.set_focus();
        }
    });
    Ok(())
}

#[derive(Serialize)]
pub struct Start {
    tool: String,
    path: Option<String>,
    sound: bool,
}

/// What the page should show first.
#[tauri::command]
pub fn bench_start(app: AppHandle) -> Start {
    let (tool, path) = PENDING.lock().unwrap().take().unwrap_or(("frame".into(), None));
    let sound = crate::state(&app).cfg.lock().map(|c| c.sound).unwrap_or(true);
    Start { tool, path, sound }
}

/// Ask for a file for a tool. `None` when the dialog was closed.
#[tauri::command(async)]
pub fn bench_pick(app: AppHandle, tool: String) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    let mut dialog = app.dialog().file();
    dialog = if tool == "sign" { dialog.set_title("Pick a PDF to sign").add_filter("PDF", &["pdf"]) } else { dialog.set_title("Pick a picture").add_filter("Pictures", &["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "avif"]) };
    if let Some(w) = app.get_webview_window(BENCH) {
        dialog = dialog.set_parent(&w);
    }
    dialog.blocking_pick_file().and_then(|f| f.into_path().ok()).map(|p| p.display().to_string())
}

// ---------- Pictures as text for the page ----------

fn png_url(img: &RgbaImage) -> Result<String, String> {
    let mut bytes = Vec::new();
    let enc = image::codecs::png::PngEncoder::new_with_quality(&mut bytes, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Sub);
    image::ImageEncoder::write_image(enc, img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8).map_err(|_| "I could not draw the preview.".to_string())?;
    Ok(format!("data:image/png;base64,{}", images::base64(&bytes)))
}

/// The bytes behind a `data:...;base64,` address.
pub fn data_url_bytes(url: &str) -> Option<Vec<u8>> {
    let text = url.split_once("base64,")?.1;
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn picture_of(url: &str, max_bytes: usize) -> Option<DynamicImage> {
    let bytes = data_url_bytes(url).filter(|b| !b.is_empty() && b.len() <= max_bytes)?;
    image::load_from_memory(&bytes).ok()
}

fn small(img: &DynamicImage, max: u32) -> RgbaImage {
    if img.width().max(img.height()) > max { img.resize(max, max, image::imageops::FilterType::Triangle).to_rgba8() } else { img.to_rgba8() }
}

// ---------- Frame and photo ----------

#[derive(Serialize)]
pub struct Loaded {
    name: String,
    width: u32,
    height: u32,
    /// The picture as it is, small, to draw the first preview from.
    preview: String,
}

/// Read a picture for the frame or photo tool and keep a small copy for previews.
#[tauri::command(async)]
pub fn bench_load(path: String) -> Result<Loaded, String> {
    let path = PathBuf::from(path);
    let img = images::load(&path).map_err(say)?;
    let copy = small(&img, PREVIEW);
    let preview = png_url(&copy)?;
    *SOURCE.lock().unwrap() = Some((path.clone(), copy));
    Ok(Loaded { name: crate::feed::file_name(&path), width: img.width(), height: img.height(), preview })
}

fn source(path: &Path) -> Result<RgbaImage, String> {
    if let Some((p, img)) = SOURCE.lock().unwrap().as_ref() {
        if p == path {
            return Ok(img.clone());
        }
    }
    let img = small(&images::load(path).map_err(say)?, PREVIEW);
    *SOURCE.lock().unwrap() = Some((path.to_path_buf(), img.clone()));
    Ok(img)
}

/// The picture with the changes so far, small and quick, for the page to show.
#[tauri::command(async)]
pub fn bench_preview(tool: String, path: String, options: Value) -> Result<String, String> {
    let img = source(Path::new(&path))?;
    let out = match tool.as_str() {
        "frame" => bench::frame(&img, &serde_json::from_value::<FrameOpts>(options).unwrap_or_default()),
        "photo" => bench::edit(&img, &serde_json::from_value::<PhotoOpts>(options).unwrap_or_default()),
        _ => return Err("I do not know that tool.".into()),
    };
    png_url(&out)
}

#[derive(Serialize)]
pub struct Saved {
    path: String,
    name: String,
}

fn saved(path: PathBuf) -> Saved {
    Saved { name: crate::feed::file_name(&path), path: path.display().to_string() }
}

/// Do the work at full size and save the result. The file that was opened is never changed.
#[tauri::command(async)]
pub fn bench_save(app: AppHandle, tool: String, path: String, options: Value, signature: Option<String>) -> Result<Saved, String> {
    let input = PathBuf::from(path);
    if !input.is_file() {
        return Err("I cannot find that file any more.".into());
    }
    let dir = out_dir(&app);
    let out = quiet(
        |ctx| match tool.as_str() {
            "frame" => bench::frame_save(&input, &serde_json::from_value::<FrameOpts>(options).unwrap_or_default(), ctx),
            "photo" => bench::photo_save(&input, &serde_json::from_value::<PhotoOpts>(options).unwrap_or_default(), ctx),
            "sign" => {
                let ink = signature.as_deref().and_then(|s| picture_of(s, 6 * 1024 * 1024)).ok_or(Fail::Msg("Draw or type your signature first.".into()))?;
                bench::sign(&input, &ink.to_rgba8(), &serde_json::from_value::<SignOpts>(options).unwrap_or_default(), ctx)
            }
            _ => Err(Fail::Msg("I do not know that tool.".into())),
        },
        dir.as_deref(),
    )
    .map_err(say)?;
    out.outputs.into_iter().next().map(saved).ok_or("Nothing was saved.".to_string())
}

// ---------- Signing ----------

#[derive(Serialize)]
pub struct PagePic {
    url: String,
    width: u32,
    height: u32,
    count: u32,
}

/// One page of a PDF as a picture, to place a signature on.
#[tauri::command(async)]
pub fn bench_page(path: String, page: u32) -> Result<PagePic, String> {
    let path = PathBuf::from(path);
    if crate::feed::pdf_more::needs_password(&path) {
        return Err("This PDF is locked. Unlock it first, then sign it.".into());
    }
    let want = page.max(1);
    let mut got: Option<(u32, RgbaImage)> = None;
    let read = native::render_pdf(&path, 110.0, &mut |index, count, img| {
        if index + 1 == want || (index + 1 == count && got.is_none()) {
            got = Some((count, img.to_rgba8()));
            // That is the page; no need to draw the rest.
            return Err(Fail::Cancelled);
        }
        Ok(())
    });
    match (got, read) {
        (Some((count, img)), _) => Ok(PagePic { url: png_url(&img)?, width: img.width(), height: img.height(), count }),
        (None, Err(e)) => Err(say(e)),
        (None, Ok(_)) => Err("That page is not in this PDF.".into()),
    }
}

#[derive(Serialize)]
pub struct Sig {
    id: String,
    url: String,
}

fn sig_dir(app: &AppHandle) -> Option<PathBuf> {
    Some(home(app)?.join("signatures"))
}

/// The signatures kept on this computer, newest first.
#[tauri::command]
pub fn bench_signatures(app: AppHandle) -> Vec<Sig> {
    let Some(dir) = sig_dir(&app) else { return Vec::new() };
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
    files.sort();
    files.reverse();
    files.into_iter().take(MAX_SIGNATURES).filter_map(|p| Some(Sig { id: p.file_stem()?.to_str()?.to_string(), url: format!("data:image/png;base64,{}", images::base64(&std::fs::read(&p).ok()?)) })).collect()
}

/// Keep a signature for next time. It is cut down to its ink first.
#[tauri::command]
pub fn bench_signature_keep(app: AppHandle, png: String) -> Result<String, String> {
    let ink = picture_of(&png, 6 * 1024 * 1024).and_then(|i| bench::trim_ink(&i.to_rgba8())).ok_or("Draw or type your signature first.".to_string())?;
    let dir = sig_dir(&app).ok_or("I could not keep the signature.".to_string())?;
    std::fs::create_dir_all(&dir).map_err(|_| "I could not keep the signature.".to_string())?;
    let id = format!("{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));
    ink.save(dir.join(format!("{id}.png"))).map_err(|_| "I could not keep the signature.".to_string())?;
    Ok(id)
}

#[tauri::command]
pub fn bench_signature_forget(app: AppHandle, id: String) {
    if id.chars().all(|c| c.is_ascii_digit()) && !id.is_empty() {
        if let Some(dir) = sig_dir(&app) {
            let _ = std::fs::remove_file(dir.join(format!("{id}.png")));
        }
    }
}

// ---------- After saving ----------

/// Open a saved result with the program that goes with it.
#[tauri::command]
pub fn bench_open_file(app: AppHandle, path: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !Path::new(&path).is_file() {
        return Err("I cannot find that file any more.".into());
    }
    app.opener().open_path(path, None::<&str>).map_err(|_| "I could not open it.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_addresses_are_read() {
        assert_eq!(data_url_bytes("data:text/plain;base64,SGF0Y2hsaW5n").unwrap(), b"Hatchling");
        assert_eq!(data_url_bytes("data:;base64,SGk=").unwrap(), b"Hi");
        assert_eq!(data_url_bytes("data:;base64,SGk").unwrap(), b"Hi");
        assert!(data_url_bytes("data:;base64,S!k").is_none());
        assert!(data_url_bytes("just text").is_none());
        // A picture goes there and back.
        let img = RgbaImage::from_pixel(3, 2, image::Rgba([10, 200, 30, 255]));
        let back = picture_of(&png_url(&img).unwrap(), 1 << 20).unwrap().to_rgba8();
        assert_eq!(back, img);
        assert!(picture_of(&png_url(&img).unwrap(), 10).is_none(), "too big is refused");
    }
}
