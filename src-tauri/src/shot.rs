//! Screenshot buddy: from the actions circle (Screenshot) or a keyboard shortcut the user sets.
//!
//! 1. The mascot (and the music player, if it is open) steps out of the picture.
//! 2. Every screen is captured as it is, then covered by a window that shows that capture,
//!    dimmed, so what you pick from is exactly what you get (an open menu stays open).
//! 3. Drag over an area of any screen, or click Whole screen. Esc cancels.
//! 4. The picture is saved as a PNG in `Pictures\Hatchling` with the date and time in its name,
//!    copied to the clipboard, and the mascot comes back with a snap and a card.
//!
//! Screens with different scales: each screen gets its own window and its own capture, in
//! physical pixels, and the area is sent back as fractions of that screen, so the scale of the
//! page never touches the pixels that are saved.
//!
//! macOS: steps 2 and 3 are the system's own `screencapture -i` (drag over an area, Space for a
//! window, Esc cancels), which writes a PNG to a folder of our own under the temp folder. The
//! picture is then saved and copied as on Windows. macOS asks once for Screen Recording.
//!
//! Everything stays on this computer.

use crate::{PET, SETTINGS, access, pet, state};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
#[cfg(not(target_os = "macos"))]
use tauri::{PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tauri_plugin_opener::OpenerExt;

pub const DEFAULT_SHORTCUT: &str = "Ctrl+Alt+S";
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "macos"));
const OVERLAY: &str = "shot-";

/// Saved in config.json under `shot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShotConfig {
    /// Off until the user turns it on.
    pub shortcut_on: bool,
    pub shortcut: String,
}

impl Default for ShotConfig {
    fn default() -> Self {
        Self { shortcut_on: false, shortcut: DEFAULT_SHORTCUT.into() }
    }
}

/// One screen as it was captured: where it is (physical pixels) and its pixels (BGRA, top row first).
struct Frame {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    bgra: Vec<u8>,
}

#[derive(Default)]
pub struct ShotState {
    /// A screenshot is under way (from the moment the mascot steps aside until it is back).
    busy: AtomicBool,
    /// Bumps with every screenshot, so a late step of an older one does nothing.
    run: AtomicU64,
    frames: Mutex<Vec<Frame>>,
    /// The mascot was showing and stepped aside (a mascot hidden for an hour stays hidden).
    pet_hidden: AtomicBool,
    /// The music player was open and stepped aside too.
    player_hidden: AtomicBool,
    /// Esc is held as a shortcut while the screen windows are up.
    esc_held: AtomicBool,
    /// Pictures saved in this session: Open and Copy again work on these only.
    made: Mutex<Vec<PathBuf>>,
    shortcut: Mutex<Option<String>>,
    shortcut_error: Mutex<Option<String>>,
}

fn shot(app: &AppHandle) -> tauri::State<'_, ShotState> {
    app.state::<ShotState>()
}

pub fn setup(app: &AppHandle) {
    app.manage(ShotState::default());
    let _ = apply_shortcut(app);
}

// ---------- Pure parts ----------

/// The area picked, as fractions of the screen (x, y, width, height), in whole pixels of a
/// screen `w` by `h`. `None` when it is too small to be a picture (a click, not a drag).
pub fn pixel_rect(frac: [f64; 4], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    if frac.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let clamp = |v: f64| v.clamp(0.0, 1.0);
    let (fx0, fy0) = (clamp(frac[0].min(frac[0] + frac[2])), clamp(frac[1].min(frac[1] + frac[3])));
    let (fx1, fy1) = (clamp(frac[0].max(frac[0] + frac[2])), clamp(frac[1].max(frac[1] + frac[3])));
    let x0 = (fx0 * w as f64).round() as u32;
    let y0 = (fy0 * h as f64).round() as u32;
    let x1 = ((fx1 * w as f64).round() as u32).min(w);
    let y1 = ((fy1 * h as f64).round() as u32).min(h);
    let (cw, ch) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    (cw >= 4 && ch >= 4).then_some((x0, y0, cw, ch))
}

/// Cut `rect` out of a BGRA frame `w` pixels wide, as RGBA with full alpha.
pub fn crop_rgba(bgra: &[u8], w: u32, (x, y, cw, ch): (u32, u32, u32, u32)) -> Vec<u8> {
    let mut out = Vec::with_capacity((cw * ch * 4) as usize);
    for row in y..y + ch {
        let start = ((row * w + x) * 4) as usize;
        for px in bgra[start..start + (cw * 4) as usize].chunks_exact(4) {
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    out
}

/// "Screenshot 2026-12-17 at 14.03.22.png" (colons are not allowed in Windows file names).
pub fn file_name(t: time::OffsetDateTime) -> String {
    format!("Screenshot {:04}-{:02}-{:02} at {:02}.{:02}.{:02}.png", t.year(), t.month() as u8, t.day(), t.hour(), t.minute(), t.second())
}

/// `name` in `dir`, or with " 2", " 3" and so on before the ending when it is taken.
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    (2..10_000).map(|n| dir.join(format!("{stem} {n}.{ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

fn now_local() -> time::OffsetDateTime {
    let utc = time::OffsetDateTime::now_utc();
    time::UtcOffset::local_offset_at(utc).map(|o| utc.to_offset(o)).unwrap_or(utc)
}

/// Where screenshots go: Pictures\Hatchling.
fn folder(app: &AppHandle) -> Option<PathBuf> {
    app.path().picture_dir().ok().map(|d| d.join("Hatchling"))
}

// ---------- Capture (Windows) ----------

/// The pixels of the screen area at (x, y), `w` by `h` physical pixels, as BGRA.
#[cfg(windows)]
fn capture(x: i32, y: i32, w: u32, h: u32) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, GdiFlush, GetDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
    };
    if w == 0 || h == 0 || w > 32_768 || h > 32_768 {
        return None;
    }
    // SAFETY: every handle is checked and released below; `bits` points at the DIB's own memory,
    // which is `w * h * 4` bytes (32 bits a pixel, top-down) and lives until DeleteObject.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let out = match CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(dib) if !bits.is_null() => {
                let old = SelectObject(mem, HGDIOBJ(dib.0));
                // CAPTUREBLT: windows drawn in layers (menus, tooltips) are in the picture too.
                let ok = BitBlt(mem, 0, 0, w as i32, h as i32, Some(screen), x, y, SRCCOPY | CAPTUREBLT).is_ok();
                let _ = GdiFlush();
                let pixels = ok.then(|| std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec());
                SelectObject(mem, old);
                let _ = DeleteObject(HGDIOBJ(dib.0));
                pixels
            }
            _ => None,
        };
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn capture(_x: i32, _y: i32, _w: u32, _h: u32) -> Option<Vec<u8>> {
    None
}

// ---------- The steps ----------

/// Put the mascot (and the music player) back, and close the screen windows.
fn end(app: &AppHandle) {
    let st = shot(app);
    st.busy.store(false, Ordering::SeqCst);
    st.frames.lock().unwrap().clear();
    if st.esc_held.swap(false, Ordering::SeqCst) {
        let _ = app.global_shortcut().unregister("Escape");
    }
    for (label, w) in app.webview_windows() {
        if label.starts_with(OVERLAY) {
            let _ = w.destroy();
        }
    }
    if st.pet_hidden.swap(false, Ordering::SeqCst) {
        if let Some(w) = pet(app) {
            let _ = w.show();
        }
    }
    if st.player_hidden.swap(false, Ordering::SeqCst) {
        if let Some(p) = app.get_webview_window("lofi") {
            let _ = p.show();
        }
    }
}

/// Start a screenshot: the mascot steps aside, the screens are captured and covered.
#[tauri::command(async)]
pub fn shot_start(app: AppHandle) -> Result<(), String> {
    begin(&app)
}

fn begin(app: &AppHandle) -> Result<(), String> {
    if !SUPPORTED {
        return Err("Screenshots work on Windows for now.".into());
    }
    if !access::unlocked(app) {
        access::show_gate(app);
        return Err("Sign in to use Hatchling Desktop.".into());
    }
    let st = shot(app);
    if st.busy.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let run = st.run.fetch_add(1, Ordering::SeqCst) + 1;
    // Out of the picture.
    if let Some(w) = pet(app).filter(|w| w.is_visible().unwrap_or(false)) {
        st.pet_hidden.store(true, Ordering::SeqCst);
        let _ = w.hide();
    }
    if let Some(p) = app.get_webview_window("lofi").filter(|p| p.is_visible().unwrap_or(false)) {
        st.player_hidden.store(true, Ordering::SeqCst);
        let _ = p.hide();
    }
    // Give the screen a moment to draw without them.
    std::thread::sleep(Duration::from_millis(220));
    #[cfg(target_os = "macos")]
    {
        let _ = run;
        pick_on_mac(app)
    }
    #[cfg(not(target_os = "macos"))]
    cover_screens(app, run)
}

/// macOS: the system's own area picker, `screencapture -i`. Blocks until the user picks or
/// cancels (the caller is already on a thread of its own).
#[cfg(target_os = "macos")]
fn pick_on_mac(app: &AppHandle) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("hatchling-shot-{}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_err() {
        end(app);
        return Err("I could not take a picture of the screen.".into());
    }
    let file = dir.join("pick.png");
    let _ = std::fs::remove_file(&file);
    // -i: pick an area (Space picks a window, Esc cancels). -x: no camera sound, the mascot
    // makes its own. -t png: the kind of file.
    let ran = Command::new("/usr/sbin/screencapture")
        .args(["-i", "-x", "-t", "png"])
        .arg(&file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let picked = ran.is_ok().then(|| image::open(&file).ok()).flatten().map(|i| i.to_rgba8());
    let _ = std::fs::remove_dir_all(&dir);
    if ran.is_err() {
        end(app);
        return Err("I could not take a picture of the screen.".into());
    }
    match picked {
        Some(img) => {
            end(app);
            let _ = app.emit_to(PET, "shot:snap", ());
            deliver(app, img);
        }
        // Esc, or a click without an area: nothing was written.
        None => cancel(app),
    }
    Ok(())
}

/// Windows: capture every screen and cover each with a window that shows its capture.
#[cfg(not(target_os = "macos"))]
fn cover_screens(app: &AppHandle, run: u64) -> Result<(), String> {
    let st = shot(app);
    let monitors = app.available_monitors().unwrap_or_default();
    let mut frames = Vec::new();
    for m in &monitors {
        let (p, s) = (m.position(), m.size());
        if let Some(bgra) = capture(p.x, p.y, s.width, s.height) {
            frames.push(Frame { x: p.x, y: p.y, w: s.width, h: s.height, bgra });
        }
    }
    if frames.is_empty() {
        end(app);
        return Err("I could not take a picture of the screen.".into());
    }
    let places: Vec<(i32, i32, u32, u32)> = frames.iter().map(|f| (f.x, f.y, f.w, f.h)).collect();
    *st.frames.lock().unwrap() = frames;
    for (i, (x, y, w, h)) in places.into_iter().enumerate() {
        let label = format!("{OVERLAY}{i}");
        let built = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("shot.html".into()))
            .title("Hatchling screenshot")
            .initialization_script(format!("window.__HATCHLING_SHOT__ = {i};"))
            .decorations(false)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .shadow(false)
            .visible(false)
            .focused(true)
            .background_color(tauri::window::Color(20, 20, 24, 255))
            .build();
        let Ok(win) = built else {
            end(app);
            return Err("I could not cover the screen.".into());
        };
        // Physical pixels, position first: a move to a screen with another scale resizes the
        // window, and the size set after it is the one that stays.
        let _ = win.set_position(PhysicalPosition::new(x, y));
        let _ = win.set_size(PhysicalSize::new(w, h));
        let _ = win.set_position(PhysicalPosition::new(x, y));
        // Closed some other way (Alt + F4): that is a cancel.
        let app2 = app.clone();
        win.on_window_event(move |e| {
            if matches!(e, WindowEvent::Destroyed) && shot(&app2).busy.load(Ordering::SeqCst) && shot(&app2).run.load(Ordering::SeqCst) == run {
                cancel(&app2);
            }
        });
        // The page shows its window once the picture is in. This is the fallback.
        let app3 = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2500));
            if let Some(w) = app3.get_webview_window(&format!("{OVERLAY}{i}")) {
                if !w.is_visible().unwrap_or(true) {
                    let _ = w.show();
                }
            }
        });
    }
    // Esc cancels even when Windows keeps the keyboard with the app that was in front (a window
    // may not always take the focus for itself). Only while the screen windows are up.
    let esc = app.global_shortcut().on_shortcut("Escape", |app, _shortcut, event| {
        if event.state == ShortcutState::Pressed {
            let app = app.clone();
            std::thread::spawn(move || cancel(&app));
        }
    });
    if esc.is_ok() {
        st.esc_held.store(true, Ordering::SeqCst);
    }
    // Signed out in the middle (the windows' own buttons stop working then): put everything back.
    let app4 = app.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let st = shot(&app4);
            if !st.busy.load(Ordering::SeqCst) || st.run.load(Ordering::SeqCst) != run {
                return;
            }
            if !access::unlocked(&app4) {
                end(&app4);
                return;
            }
        }
    });
    Ok(())
}

/// The capture of screen `index`, as a JPEG for the window that covers it.
#[tauri::command(async)]
pub fn shot_frame(app: AppHandle, index: usize) -> Result<tauri::ipc::Response, String> {
    let st = shot(&app);
    let frames = st.frames.lock().unwrap();
    let f = frames.get(index).ok_or("That screen is gone.")?;
    let mut out = Vec::with_capacity((f.w * f.h / 3) as usize);
    let mut enc = jpeg_encoder::Encoder::new(&mut out, 90);
    // Full colour detail, so text on the screen stays crisp behind the dimming.
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
    enc.encode(&f.bgra, f.w as u16, f.h as u16, jpeg_encoder::ColorType::Bgra).map_err(|_| "I could not show the screen.")?;
    Ok(tauri::ipc::Response::new(out))
}

/// The user picked an area of screen `index` (fractions x, y, width, height), or the whole of
/// it (`None`). Saves, copies, and hands the mascot its card.
#[tauri::command(async)]
pub fn shot_take(app: AppHandle, index: usize, area: Option<[f64; 4]>) -> Result<(), String> {
    let st = shot(&app);
    if !st.busy.load(Ordering::SeqCst) {
        return Ok(());
    }
    let picked = {
        let frames = st.frames.lock().unwrap();
        let f = frames.get(index).ok_or("That screen is gone.")?;
        let rect = match area {
            Some(a) => pixel_rect(a, f.w, f.h).ok_or("That area is too small.")?,
            None => (0, 0, f.w, f.h),
        };
        (crop_rgba(&f.bgra, f.w, rect), rect.2, rect.3)
    };
    end(&app);
    // The mascot is back: it lifts its camera while the picture is saved.
    let _ = app.emit_to(PET, "shot:snap", ());
    let (rgba, w, h) = picked;
    let Some(img) = image::RgbaImage::from_raw(w, h, rgba) else {
        let _ = app.emit_to(PET, "shot:failed", "I could not make the picture.");
        return Ok(());
    };
    deliver(&app, img);
    Ok(())
}

/// Save the picture in Pictures/Hatchling, copy it and hand the mascot its card.
fn deliver(app: &AppHandle, img: image::RgbaImage) {
    let st = shot(app);
    let (w, h) = img.dimensions();
    let Some(dir) = folder(app).filter(|d| std::fs::create_dir_all(d).is_ok()) else {
        let _ = app.emit_to(PET, "shot:failed", "I could not find your Pictures folder.");
        return;
    };
    let path = free_path(&dir, &file_name(now_local()));
    if save_png(&img, &path).is_err() {
        let _ = app.emit_to(PET, "shot:failed", "I could not save the picture.");
        return;
    }
    let copied = crate::feed::native::copy_image(&img);
    let thumb = crate::feed::images::thumb_of(&image::DynamicImage::ImageRgba8(img), 360);
    st.made.lock().unwrap().push(path.clone());
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let _ = app.emit_to(
        PET,
        "shot:done",
        json!({
            "path": path.display().to_string(),
            "name": path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            "folder": dir.display().to_string(),
            "width": w,
            "height": h,
            "size": size,
            "thumb": thumb,
            "copied": copied,
        }),
    );
}

fn save_png(img: &image::RgbaImage, path: &Path) -> Result<(), String> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let tmp = path.with_extension("png.part");
    let file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let enc = PngEncoder::new_with_quality(std::io::BufWriter::new(file), CompressionType::Fast, FilterType::Adaptive);
    let written = enc.write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8).map_err(|e| e.to_string());
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return written;
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

fn cancel(app: &AppHandle) {
    if !shot(app).busy.load(Ordering::SeqCst) {
        return;
    }
    end(app);
    let _ = app.emit_to(PET, "shot:cancelled", ());
}

/// Esc or Cancel on a screen window.
#[tauri::command]
pub fn shot_cancel(app: AppHandle) {
    cancel(&app);
}

fn made_here(app: &AppHandle, path: &str) -> Option<PathBuf> {
    let p = PathBuf::from(path);
    shot(app).made.lock().unwrap().contains(&p).then_some(p).filter(|p| p.exists())
}

/// Open a screenshot made in this session in the app that opens pictures.
#[tauri::command]
pub fn shot_open(app: AppHandle, path: String) -> Result<(), String> {
    let p = made_here(&app, &path).ok_or("I cannot find that picture any more.")?;
    app.opener().open_path(p.display().to_string(), None::<&str>).map_err(|_| "I could not open the picture.".to_string())
}

/// Put a screenshot made in this session on the clipboard again.
#[tauri::command(async)]
pub fn shot_copy(app: AppHandle, path: String) -> Result<(), String> {
    let p = made_here(&app, &path).ok_or("I cannot find that picture any more.")?;
    let img = image::open(&p).map_err(|_| "I could not read the picture.")?.to_rgba8();
    if crate::feed::native::copy_image(&img) { Ok(()) } else { Err("I could not reach the clipboard.".into()) }
}

// ---------- The shortcut ----------

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShotView {
    shortcut_on: bool,
    shortcut: String,
    shortcut_error: Option<String>,
    folder: Option<String>,
    supported: bool,
}

fn view(app: &AppHandle) -> ShotView {
    let cfg = state(app).cfg.lock().map(|c| c.shot.clone()).unwrap_or_default();
    ShotView {
        shortcut_on: cfg.shortcut_on,
        shortcut: cfg.shortcut,
        shortcut_error: shot(app).shortcut_error.lock().unwrap().clone(),
        folder: folder(app).map(|d| d.display().to_string()),
        supported: SUPPORTED,
    }
}

/// Register the screenshot shortcut from the settings, or none when it is off.
pub fn apply_shortcut(app: &AppHandle) -> Result<(), String> {
    let cfg = state(app).cfg.lock().unwrap().shot.clone();
    let st = shot(app);
    let mut current = st.shortcut.lock().unwrap();
    if let Some(old) = current.take() {
        let _ = app.global_shortcut().unregister(old.as_str());
    }
    *st.shortcut_error.lock().unwrap() = None;
    if !cfg.shortcut_on || !SUPPORTED {
        return Ok(());
    }
    let registered = app.global_shortcut().on_shortcut(cfg.shortcut.as_str(), |app, _shortcut, event| {
        if event.state == ShortcutState::Pressed {
            let app = app.clone();
            std::thread::spawn(move || {
                let _ = begin(&app);
            });
        }
    });
    match registered {
        Ok(()) => {
            *current = Some(cfg.shortcut);
            Ok(())
        }
        Err(_) => {
            let message = "That shortcut is not free. Another app may use it.".to_string();
            *st.shortcut_error.lock().unwrap() = Some(message.clone());
            Err(message)
        }
    }
}

#[tauri::command]
pub fn shot_get(app: AppHandle) -> ShotView {
    view(&app)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShotPatch {
    shortcut_on: Option<bool>,
    shortcut: Option<String>,
}

#[tauri::command]
pub fn shot_set(app: AppHandle, patch: ShotPatch) -> Result<ShotView, String> {
    let st = state(&app);
    let before = {
        let mut cfg = st.cfg.lock().unwrap();
        let before = cfg.shot.clone();
        if let Some(on) = patch.shortcut_on {
            cfg.shot.shortcut_on = on;
        }
        if let Some(keys) = patch.shortcut.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) {
            cfg.shot.shortcut = keys;
        }
        before
    };
    // The same keys as the shortcut that calls the mascot would never reach this one.
    let clash = {
        let cfg = st.cfg.lock().unwrap();
        cfg.shot.shortcut_on && cfg.feed_shortcut_on && cfg.shot.shortcut.eq_ignore_ascii_case(&cfg.feed_shortcut)
    };
    let result = if clash { Err("Your mascot already comes with that shortcut. Pick another one.".to_string()) } else { apply_shortcut(&app) };
    if let Err(e) = result {
        st.cfg.lock().unwrap().shot = before;
        let _ = apply_shortcut(&app);
        *shot(&app).shortcut_error.lock().unwrap() = None;
        st.save();
        let _ = app.emit_to(SETTINGS, "shot:settings", view(&app));
        return Err(e);
    }
    st.save();
    let v = view(&app);
    let _ = app.emit_to(SETTINGS, "shot:settings", &v);
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_area_becomes_whole_pixels_on_the_screen() {
        assert_eq!(pixel_rect([0.0, 0.0, 1.0, 1.0], 2560, 1440), Some((0, 0, 2560, 1440)));
        assert_eq!(pixel_rect([0.25, 0.5, 0.5, 0.25], 1920, 1080), Some((480, 540, 960, 270)));
        // Dragged up and to the left.
        assert_eq!(pixel_rect([0.75, 0.75, -0.5, -0.5], 1000, 1000), Some((250, 250, 500, 500)));
        // Past the edge of the screen: cut at the edge.
        assert_eq!(pixel_rect([0.9, 0.9, 0.5, 0.5], 1000, 1000), Some((900, 900, 100, 100)));
        // A click, not a drag; nonsense.
        assert_eq!(pixel_rect([0.5, 0.5, 0.001, 0.001], 1000, 1000), None);
        assert_eq!(pixel_rect([f64::NAN, 0.0, 1.0, 1.0], 1000, 1000), None);
    }

    #[test]
    fn the_same_fractions_fit_any_scale() {
        // A screen at 150%: 2880 by 1620 physical pixels, 1920 by 1080 on the page. The page
        // sends fractions, so the cut is in physical pixels whatever the scale.
        let frac = [300.0 / 1920.0, 200.0 / 1080.0, 600.0 / 1920.0, 300.0 / 1080.0];
        assert_eq!(pixel_rect(frac, 2880, 1620), Some((450, 300, 900, 450)));
        assert_eq!(pixel_rect(frac, 1920, 1080), Some((300, 200, 600, 300)));
    }

    #[test]
    fn a_cut_turns_screen_pixels_into_a_picture() {
        // 3 by 2 pixels, BGRA: blue, green, red / white, black, grey.
        let bgra = [255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0, 255, 255, 255, 0, 0, 0, 0, 0, 128, 128, 128, 0];
        assert_eq!(crop_rgba(&bgra, 3, (1, 0, 2, 2)), vec![0, 255, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255, 128, 128, 128, 255]);
    }

    #[test]
    fn names_carry_the_time_and_never_overwrite() {
        let t = time::Date::from_calendar_date(2026, time::Month::December, 17).unwrap().with_hms(14, 3, 22).unwrap().assume_utc();
        assert_eq!(file_name(t), "Screenshot 2026-12-17 at 14.03.22.png");
        let dir = std::env::temp_dir().join(format!("hatchling-shot-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = file_name(t);
        assert_eq!(free_path(&dir, &name), dir.join(&name));
        std::fs::write(dir.join(&name), b"x").unwrap();
        assert_eq!(free_path(&dir, &name), dir.join("Screenshot 2026-12-17 at 14.03.22 2.png"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_shortcut_is_off_by_default() {
        let c = ShotConfig::default();
        assert!(!c.shortcut_on);
        assert_eq!(c.shortcut, DEFAULT_SHORTCUT);
    }

    #[test]
    fn every_new_command_is_refused_while_signed_out() {
        for cmd in ["shot_start", "shot_frame", "shot_take", "shot_cancel", "shot_open", "shot_copy", "shot_get", "shot_set"] {
            assert!(!access::allows(false, cmd), "{cmd}");
            assert!(access::allows(true, cmd), "{cmd}");
        }
    }
}
