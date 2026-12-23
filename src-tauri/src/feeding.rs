//! Feed me, the app side: the commands the mascot window calls, the shape of the mascot window
//! while it eats, the keyboard shortcut, Send to, and files handed over on the command line.
//!
//! The file work itself lives in `feed/`, which knows nothing about windows.
//!
//! The mascot's box and the stage
//! ------------------------------
//! The mascot lives in a box of 180 by 220. The ring of actions and the result card need room
//! around it: the stage, 460 by 580, with the box at (140, 310).
//!
//! Windows: the window is always as big as the stage, and a window region cuts it down to what
//! is showing (only the box, most of the time). Nothing outside the region is drawn, and clicks
//! and drags there go to whatever is behind. Changing a region does not move or resize anything,
//! so the mascot never flickers when the ring opens.
//!
//! Elsewhere there are no window regions, so the window is the box and grows to the stage while
//! the mascot is being fed.
//!
//! The saved position (`Config::position`) is the corner of the box on every platform.

use crate::feed::jobs::{Event, Jobs, Request};
use crate::feed::{self, native};
use crate::{PET, pet, state};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tauri_plugin_opener::OpenerExt;

pub const BOX_W: f64 = 180.0;
pub const BOX_H: f64 = 220.0;
pub const STAGE_W: f64 = 460.0;
pub const STAGE_H: f64 = 580.0;
pub const BOX_X: f64 = 140.0;
pub const BOX_Y: f64 = 310.0;
/// While something is dragged near, the mascot catches drops in a circle around its middle.
/// The middle of the mascot, from the corner of its box (it sits a little higher when the badge shows under it).
const MIDDLE: (f64, f64) = (90.0, 120.0);
const HALO: (f64, f64, f64) = (BOX_X + MIDDLE.0, BOX_Y + MIDDLE.1, 128.0);

/// How much of the stage is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// Only the mascot's box.
    Box,
    /// The box and a circle around the mascot, to catch a file that is dragged near.
    Halo,
    /// The box and the rectangles sent along (a result card, a note).
    Parts,
    /// All of it: the ring is open.
    Full,
}

/// Files on their way to the mascot.
#[derive(Debug, Clone, Serialize)]
pub struct Fed {
    paths: Vec<String>,
    /// "sendto", "shortcut" or "launch".
    source: &'static str,
}

pub struct FeedState {
    jobs: Jobs,
    stage: Mutex<(Stage, Vec<[f64; 4]>)>,
    /// True while a result card is being dragged out, so the mascot does not try to eat it.
    dragging_out: AtomicBool,
    /// The mascot window listens for files.
    ready: AtomicBool,
    /// Files that arrived before it did.
    pending: Mutex<Option<Fed>>,
    /// The shortcut that is registered now.
    shortcut: Mutex<Option<String>>,
    /// Why the shortcut could not be registered, if it could not.
    shortcut_error: Mutex<Option<String>>,
}

impl FeedState {
    pub fn new(app: &AppHandle) -> Self {
        let emit_to = app.clone();
        let jobs = Jobs::new(
            feed::jobs::worker_count(),
            move |event: Event| {
                let _ = emit_to.emit_to(PET, event.name(), &event);
            },
            |text: &str| {
                native::copy_text(text);
            },
        );
        Self {
            jobs,
            stage: Mutex::new((Stage::Box, Vec::new())),
            dragging_out: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            pending: Mutex::new(None),
            shortcut: Mutex::new(None),
            shortcut_error: Mutex::new(None),
        }
    }
}

fn feed_state(app: &AppHandle) -> tauri::State<'_, FeedState> {
    app.state::<FeedState>()
}

// ---------- The box inside the window ----------

fn offset_of(stage: Stage) -> (f64, f64) {
    if cfg!(windows) || stage != Stage::Box { (BOX_X, BOX_Y) } else { (0.0, 0.0) }
}

fn stage_now(app: &AppHandle) -> Stage {
    app.try_state::<FeedState>().and_then(|s| s.stage.lock().ok().map(|g| g.0)).unwrap_or(Stage::Box)
}

/// How much of the stage shows now, and the rectangles of `Stage::Parts` (logical pixels in the window).
pub fn stage_and_parts(app: &AppHandle) -> (Stage, Vec<[f64; 4]>) {
    app.try_state::<FeedState>().and_then(|s| s.stage.lock().ok().map(|g| g.clone())).unwrap_or((Stage::Box, Vec::new()))
}

/// A file is being dragged somewhere on screen, and it is not one of our own result cards.
pub fn file_drag_in_progress(app: &AppHandle) -> bool {
    native::drag_in_progress() && !app.try_state::<FeedState>().is_some_and(|s| s.dragging_out.load(Ordering::SeqCst))
}

/// Where the box sits inside the window, in physical pixels.
pub fn box_offset(app: &AppHandle, win: &WebviewWindow) -> (i32, i32) {
    let f = win.scale_factor().unwrap_or(1.0);
    let (x, y) = offset_of(stage_now(app));
    ((x * f).round() as i32, (y * f).round() as i32)
}

/// The size of the box in physical pixels.
pub fn box_size(win: &WebviewWindow) -> (i32, i32) {
    let f = win.scale_factor().unwrap_or(1.0);
    ((BOX_W * f).round() as i32, (BOX_H * f).round() as i32)
}

/// The corner of the box on screen, for a window whose corner is at `p`.
pub fn window_to_box(app: &AppHandle, win: &WebviewWindow, p: PhysicalPosition<i32>) -> (i32, i32) {
    let (ox, oy) = box_offset(app, win);
    (p.x + ox, p.y + oy)
}

pub fn box_position(app: &AppHandle, win: &WebviewWindow) -> Option<(i32, i32)> {
    win.outer_position().ok().map(|p| window_to_box(app, win, p))
}

/// Move the window so that the corner of the box is at `(x, y)`.
pub fn set_box_position(app: &AppHandle, win: &WebviewWindow, (x, y): (i32, i32)) {
    let (ox, oy) = box_offset(app, win);
    let _ = win.set_position(PhysicalPosition::new(x - ox, y - oy));
}

/// Give the mascot window its size and shape at startup, before it is shown.
pub fn init_window(app: &AppHandle) {
    let Some(win) = pet(app) else { return };
    #[cfg(windows)]
    {
        let _ = win.set_size(tauri::LogicalSize::new(STAGE_W, STAGE_H));
        shape_window(app, &win);
    }
    #[cfg(not(windows))]
    let _ = win;
}

/// Windows: cut the window down to what the stage shows now. Also called when the window moves
/// to a screen with another scale.
#[cfg(windows)]
pub fn shape_window(app: &AppHandle, win: &WebviewWindow) {
    let f = win.scale_factor().unwrap_or(1.0);
    let px = |v: f64| (v * f).round() as i32;
    let (stage, parts) = feed_state(app).stage.lock().map(|g| g.clone()).unwrap_or((Stage::Box, Vec::new()));
    let the_box = (px(BOX_X), px(BOX_Y), px(BOX_W), px(BOX_H));
    let shape = match stage {
        Stage::Full => native::Shape::Full,
        Stage::Box => native::Shape::Parts { rects: vec![the_box], circle: None },
        Stage::Halo => native::Shape::Parts { rects: vec![the_box], circle: Some((px(HALO.0), px(HALO.1), px(HALO.2))) },
        Stage::Parts => {
            let mut rects = vec![the_box];
            // One pixel more on each side, so rounding never shaves an edge.
            rects.extend(parts.iter().map(|r| (px(r[0]) - 1, px(r[1]) - 1, px(r[2]) + 2, px(r[3]) + 2)));
            native::Shape::Parts { rects, circle: None }
        }
    };
    if let Ok(hwnd) = win.hwnd() {
        native::set_window_shape(hwnd.0 as isize, &shape);
    }
}

#[cfg(not(windows))]
pub fn shape_window(_app: &AppHandle, _win: &WebviewWindow) {}

fn apply_stage(app: &AppHandle, stage: Stage, parts: Vec<[f64; 4]>) -> (f64, f64) {
    let Some(win) = pet(app) else { return offset_of(stage) };
    let fs = feed_state(app);
    #[cfg(windows)]
    {
        *fs.stage.lock().unwrap() = (stage, parts);
        shape_window(app, &win);
    }
    #[cfg(not(windows))]
    {
        // Keep the box where it is on screen while the window grows or shrinks around it.
        let before = box_position(app, &win);
        let old = std::mem::replace(&mut *fs.stage.lock().unwrap(), (stage, parts)).0;
        if offset_of(old) != offset_of(stage) {
            let (w, h) = if stage == Stage::Box { (BOX_W, BOX_H) } else { (STAGE_W, STAGE_H) };
            let _ = win.set_size(tauri::LogicalSize::new(w, h));
            if let Some(b) = before {
                set_box_position(app, &win, b);
            }
        }
    }
    offset_of(stage)
}

// ---------- Commands ----------

/// Look at what was dropped and say what can be done with it.
#[tauri::command(async)]
pub fn feed_inspect(app: AppHandle, paths: Vec<String>) -> feed::Inspection {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    // For today's summary: how many, never which.
    crate::planner::count(&app, crate::daily::Count::FilesFed(paths.len() as u32));
    feed::inspect(&paths)
}

/// Where results are saved, as chosen in Settings: "beside", "downloads" or "folder".
pub fn save_choice(cfg: &crate::config::Config) -> &'static str {
    match cfg.feed_save.as_str() {
        "downloads" => "downloads",
        "folder" if cfg.feed_out_dir.is_some() => "folder",
        "" if cfg.feed_out_dir.is_some() => "folder",
        _ => "beside",
    }
}

/// The folder results go to, or `None` for next to the file they came from.
pub fn results_dir(app: &AppHandle) -> Option<PathBuf> {
    let cfg = state(app).cfg.lock().ok()?.clone();
    match save_choice(&cfg) {
        "downloads" => app.path().download_dir().ok().filter(|d| d.is_dir()),
        "folder" => cfg.feed_out_dir.map(PathBuf::from).filter(|d| d.is_dir()),
        _ => None,
    }
}

/// Start an action. Progress and the result arrive as `feed://progress`, `feed://done` and
/// `feed://failed`.
#[tauri::command]
pub fn feed_run(app: AppHandle, action_id: String, paths: Vec<String>, options: Option<Value>) -> Result<u64, String> {
    let mut out_dir = results_dir(&app);
    if out_dir.is_none() && action_id.starts_with("make.") {
        // Made from nothing, so there is no file to save it next to: Documents, Hatchling.
        out_dir = app.path().document_dir().ok().map(|d| d.join("Hatchling"));
    }
    feed_state(&app).jobs.submit(Request {
        action: action_id,
        paths: paths.into_iter().map(PathBuf::from).collect(),
        options: options.unwrap_or_else(|| json!({})),
        out_dir,
    })
}

#[tauri::command]
pub fn feed_cancel(app: AppHandle, job_id: u64) -> bool {
    feed_state(&app).jobs.cancel(job_id)
}

/// The things on the Make page of the actions circle.
#[tauri::command]
pub fn feed_make_actions() -> Vec<feed::Action> {
    feed::make_actions()
}

/// Show a result in Explorer or Finder.
#[tauri::command]
pub fn feed_reveal(app: AppHandle, path: String) -> Result<(), String> {
    let path = PathBuf::from(path);
    if !path.exists() {
        return Err("I cannot find that file any more.".into());
    }
    app.opener().reveal_item_in_dir(&path).map_err(|_| "I could not open the folder.".to_string())
}

/// Put text on the clipboard (Copy again on a result card).
#[tauri::command]
pub fn feed_copy(text: String) -> Result<(), String> {
    if native::copy_text(&text) { Ok(()) } else { Err("I could not reach the clipboard.".into()) }
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// The picture under the cursor while a result is dragged out: the card's own picture, or the app icon.
fn drag_image(preview: Option<&str>) -> drag::Image {
    let from_card = preview.and_then(|p| p.strip_prefix("data:image/")).and_then(|p| p.split_once(";base64,")).and_then(|(_, b)| decode_base64(b));
    drag::Image::Raw(from_card.unwrap_or_else(|| include_bytes!("../icons/128x128.png").to_vec()))
}

/// Start dragging result files out of the mascot window into another app. The files are copied
/// where they land; the ones the mascot made stay where they are. Ends with `feed:drag-out`.
#[tauri::command]
pub fn feed_drag_out(app: AppHandle, window: WebviewWindow, paths: Vec<String>, preview: Option<String>) -> Result<(), String> {
    let files: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).filter(|p| p.is_absolute() && p.exists()).collect();
    if files.is_empty() {
        return Err("I cannot find that file any more.".into());
    }
    let fs = feed_state(&app);
    if fs.dragging_out.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let done = app.clone();
    let result = drag::start_drag(
        &window,
        drag::DragItem::Files(files),
        drag_image(preview.as_deref()),
        move |result, _cursor| {
            done.state::<FeedState>().dragging_out.store(false, Ordering::SeqCst);
            let _ = done.emit_to(PET, "feed:drag-out", json!({ "dropped": matches!(result, drag::DragResult::Dropped) }));
        },
        drag::Options::default(),
    );
    if result.is_err() {
        fs.dragging_out.store(false, Ordering::SeqCst);
        return Err("I could not start the drag.".into());
    }
    Ok(())
}

/// Show more or less of the stage. Returns where the box sits inside the window now.
#[tauri::command]
pub fn feed_stage(app: AppHandle, mode: Stage, parts: Option<Vec<[f64; 4]>>) -> (f64, f64) {
    let was = stage_and_parts(&app).0;
    let at = apply_stage(&app, mode, parts.unwrap_or_default());
    // The music player moves aside while the circle or a card is up, and comes back after.
    if (was == Stage::Box) != (mode == Stage::Box) {
        crate::lofi::stage_changed(&app);
    }
    at
}

/// The mascot window is listening. Returns files that arrived before it was.
#[tauri::command]
pub fn feed_ready(app: AppHandle) -> Option<Fed> {
    let fs = feed_state(&app);
    fs.ready.store(true, Ordering::SeqCst);
    #[cfg(windows)]
    crate::droptarget::attach(&app);
    fs.pending.lock().unwrap().take()
}

/// What the settings window can change.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedPatch {
    /// `Some(None)` goes back to saving next to the file.
    #[serde(default, deserialize_with = "some")]
    out_dir: Option<Option<String>>,
    shortcut_on: Option<bool>,
    shortcut: Option<String>,
    launch_key: Option<bool>,
    send_to: Option<bool>,
    /// "beside" or "downloads". "folder" is chosen by picking a folder.
    save: Option<String>,
}

fn some<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[tauri::command]
pub fn set_feed(app: AppHandle, patch: FeedPatch) -> Result<(), String> {
    let st = state(&app);
    let mut result = Ok(());
    if let Some(dir) = patch.out_dir {
        if let Some(d) = &dir {
            if !Path::new(d).is_dir() {
                return Err("I cannot find that folder.".into());
            }
        }
        st.cfg.lock().unwrap().feed_out_dir = dir;
    }
    if let Some(save) = patch.save.filter(|s| s == "beside" || s == "downloads" || s == "folder") {
        let mut cfg = st.cfg.lock().unwrap();
        if save == "folder" && cfg.feed_out_dir.is_none() {
            return Err("Pick a folder first.".into());
        }
        cfg.feed_save = save;
    }
    if patch.shortcut_on.is_some() || patch.shortcut.is_some() || patch.launch_key.is_some() {
        let before = {
            let mut cfg = st.cfg.lock().unwrap();
            let before = (cfg.feed_shortcut_on, cfg.feed_shortcut.clone());
            if let Some(on) = patch.launch_key {
                cfg.feed_launch_key = on;
            }
            if let Some(on) = patch.shortcut_on {
                cfg.feed_shortcut_on = on;
            }
            if let Some(keys) = patch.shortcut {
                cfg.feed_shortcut = keys;
            }
            before
        };
        if let Err(e) = apply_shortcut(&app) {
            // Keep what worked.
            {
                let mut cfg = st.cfg.lock().unwrap();
                (cfg.feed_shortcut_on, cfg.feed_shortcut) = before;
            }
            let _ = apply_shortcut(&app);
            result = Err(e);
        }
    }
    if let Some(on) = patch.send_to {
        if let Err(e) = native::set_send_to(on) {
            result = Err(e);
        }
    }
    st.save();
    crate::broadcast_settings(&app);
    result
}

/// Ask for the folder results go to. Returns false if the user closed the dialog.
#[tauri::command(async)]
pub fn feed_pick_folder(app: AppHandle) -> bool {
    use tauri_plugin_dialog::DialogExt;
    let mut dialog = app.dialog().file().set_title("Where should results go?");
    if let Some(dir) = state(&app).cfg.lock().unwrap().feed_out_dir.clone().filter(|d| Path::new(d).is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    if let Some(w) = app.get_webview_window(crate::SETTINGS) {
        dialog = dialog.set_parent(&w);
    }
    let Some(dir) = dialog.blocking_pick_folder().and_then(|f| f.into_path().ok()) else { return false };
    let st = state(&app);
    {
        let mut cfg = st.cfg.lock().unwrap();
        cfg.feed_out_dir = Some(dir.display().to_string());
        cfg.feed_save = "folder".into();
    }
    st.save();
    crate::broadcast_settings(&app);
    true
}

// ---------- Settings sent to the web views ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedSettings {
    out_dir: Option<String>,
    /// "beside", "downloads" or "folder".
    save: &'static str,
    /// The Downloads folder, to show in Settings.
    downloads: Option<String>,
    shortcut_on: bool,
    shortcut: String,
    /// Set when the shortcut is on but could not be registered.
    shortcut_error: Option<String>,
    /// The same key also starts the app when it is not running (Windows).
    launch_key: bool,
    launch_key_supported: bool,
    send_to: bool,
    send_to_supported: bool,
    platform: &'static str,
}

pub fn settings_of(app: &AppHandle) -> FeedSettings {
    let cfg = state(app).cfg.lock().map(|c| c.clone()).unwrap_or_default();
    FeedSettings {
        save: save_choice(&cfg),
        downloads: app.path().download_dir().ok().map(|d| d.display().to_string()),
        out_dir: cfg.feed_out_dir.clone().filter(|d| Path::new(d).is_dir()),
        shortcut_on: cfg.feed_shortcut_on,
        shortcut: cfg.feed_shortcut,
        shortcut_error: app.try_state::<FeedState>().and_then(|s| s.shortcut_error.lock().ok().and_then(|e| e.clone())),
        launch_key: cfg.feed_launch_key,
        launch_key_supported: native::launch_key_supported(),
        send_to: native::send_to_installed(),
        send_to_supported: native::send_to_supported(),
        platform: if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "macos") {
            "macos"
        } else {
            "other"
        },
    }
}

// ---------- The keyboard shortcut ----------

/// Register the shortcut from the settings (or none, when it is off).
pub fn apply_shortcut(app: &AppHandle) -> Result<(), String> {
    let st = state(app);
    let (on, keys, launch) = {
        let cfg = st.cfg.lock().unwrap();
        (cfg.feed_shortcut_on, cfg.feed_shortcut.clone(), cfg.feed_launch_key)
    };
    let fs = feed_state(app);
    let mut current = fs.shortcut.lock().unwrap();
    if let Some(old) = current.take() {
        let _ = app.global_shortcut().unregister(old.as_str());
    }
    *fs.shortcut_error.lock().unwrap() = None;
    // Windows can start the app with the same key: the key is kept on the Start menu shortcut
    // and Explorer listens for it. Only one of the two can hold a key, so while the app runs it
    // takes the key over: Explorer lets go the moment the shortcut loses its key. (Checked on
    // Windows 11: Explorer takes and frees the key at once when the shortcut file changes, and
    // does not take a key that is in use.)
    let by_system = native::launch_key_supported();
    if by_system {
        let _ = native::set_launch_key(None);
        if let Some(win) = pet(app) {
            native::forget_window_key(&win);
        }
    }
    if !on {
        return Ok(());
    }
    let registered = app.global_shortcut().on_shortcut(keys.as_str(), |app, _shortcut, event| {
        if event.state == ShortcutState::Pressed {
            call(app, false);
        }
    });
    match registered {
        Ok(()) => {
            // Put the key back on the shortcut for the next sign-in. Explorer cannot take it
            // while this app holds it, and gets it when the app quits (see `on_exit`).
            if by_system && launch {
                let _ = native::set_launch_key(Some(&keys));
            }
            *current = Some(keys);
            Ok(())
        }
        Err(_) => {
            let message = "That shortcut is not free. Another app may use it.".to_string();
            *fs.shortcut_error.lock().unwrap() = Some(message.clone());
            Err(message)
        }
    }
}

/// The app is quitting: let go of the key and hand it to Explorer, so it can start the app.
pub fn on_exit(app: &AppHandle) {
    let st = state(app);
    let (on, keys, launch) = {
        let cfg = st.cfg.lock().unwrap();
        (cfg.feed_shortcut_on, cfg.feed_shortcut.clone(), cfg.feed_launch_key)
    };
    if let Some(old) = feed_state(app).shortcut.lock().unwrap().take() {
        let _ = app.global_shortcut().unregister(old.as_str());
    }
    if native::launch_key_supported() {
        // Explorer only looks again when the key on the shortcut changes: take it off, put it on.
        let _ = native::set_launch_key(None);
        if on && launch {
            let _ = native::set_launch_key(Some(&keys));
        }
    }
}

/// The shortcut was pressed, or the app was started again while it runs. With files selected
/// in Explorer or Finder, the mascot eats them. With nothing selected it comes over and asks.
pub fn call(app: &AppHandle, launched: bool) {
    if !crate::access::unlocked(app) {
        return crate::access::show_gate(app);
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let picked = native::selected_files();
        let mut files = picked.clone().unwrap_or_default();
        // Started again by a double click in Explorer: the app itself is what is selected.
        files.retain(|p| p.exists() && !(launched && is_this_app(p)));
        if !files.is_empty() {
            return feed_files(&app, files, "shortcut");
        }
        crate::show_pet(&app);
        if let Err(message) = picked {
            // macOS would not say what is selected in Finder: say why, then carry on.
            let _ = app.emit_to(PET, "feed:nothing", message);
            return;
        }
        let copied = native::clipboard_files().iter().filter(|p| p.exists()).count();
        let _ = app.emit_to(PET, "feed:call", json!({ "clipboard": copied }));
    });
}

/// The mascot was clicked: open the actions circle where it stands.
#[tauri::command(async)]
pub fn feed_circle(app: AppHandle) {
    let copied = native::clipboard_files().iter().filter(|p| p.exists()).count();
    let _ = app.emit_to(PET, "feed:call", json!({ "clipboard": copied, "here": true }));
}

/// The app's own program or a shortcut to it.
fn is_this_app(p: &Path) -> bool {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let stem = p.file_stem().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    std::env::current_exe().is_ok_and(|exe| exe == p) || (matches!(ext.as_str(), "lnk" | "exe" | "app") && stem.contains("hatchling"))
}

/// What the mascot offers when it is called with nothing to eat. Async, because Settings may
/// open a window, and building one from the main thread's own command hangs.
#[tauri::command]
pub async fn feed_call_action(app: AppHandle, action: String) {
    use tauri_plugin_dialog::DialogExt;
    match action.as_str() {
        "files" => {
            let handle = app.clone();
            app.dialog().file().set_title("Feed your mascot").pick_files(move |picked| {
                let files: Vec<PathBuf> = picked.unwrap_or_default().into_iter().filter_map(|f| f.into_path().ok()).collect();
                feed_files(&handle, files, "picked");
            });
        }
        "folder" => {
            let handle = app.clone();
            app.dialog().file().set_title("Feed your mascot a folder").pick_folder(move |picked| {
                feed_files(&handle, picked.and_then(|f| f.into_path().ok()).into_iter().collect(), "picked");
            });
        }
        "clipboard" => {
            let mut files = native::clipboard_files();
            files.retain(|p| p.exists());
            feed_files(&app, files, "picked");
        }
        "settings" => crate::open_settings(&app),
        "updates" => crate::open_settings_at(&app, Some("updates")),
        "corner" => crate::place_pet(&app, true),
        "hide" => crate::hide_for_an_hour(&app),
        _ => {}
    }
}

// ---------- Files from outside ----------

/// Hand files to the mascot (Send to, the shortcut, the command line).
pub fn feed_files(app: &AppHandle, files: Vec<PathBuf>, source: &'static str) {
    if files.is_empty() {
        return;
    }
    if !crate::access::unlocked(app) {
        return crate::access::show_gate(app);
    }
    crate::show_pet(app);
    let fed = Fed { paths: files.iter().map(|p| p.display().to_string()).collect(), source };
    let fs = feed_state(app);
    if fs.ready.load(Ordering::SeqCst) {
        let _ = app.emit_to(PET, "feed:files", &fed);
    } else {
        *fs.pending.lock().unwrap() = Some(fed);
    }
}

/// The files named on a command line: every argument after the program that is not a flag
/// and names something that exists. Relative names are read from `cwd`.
pub fn files_from_args(args: &[String], cwd: Option<&str>) -> Vec<PathBuf> {
    args.iter()
        .skip(1)
        .filter(|a| !a.starts_with("--") && !a.is_empty())
        .map(|a| {
            let p = PathBuf::from(a);
            match cwd {
                Some(dir) if p.is_relative() => Path::new(dir).join(p),
                _ => p,
            }
        })
        .filter(|p| p.exists())
        .collect()
}

/// Development builds only: `--feed-dev=<word>` drives the mascot's feed states by hand, for
/// screenshots (see src/feed.ts).
pub fn dev_command(app: &AppHandle, args: &[String]) {
    if !cfg!(debug_assertions) || !crate::access::unlocked(app) {
        return;
    }
    for a in args {
        match a.strip_prefix("--feed-dev=") {
            // As if the shortcut was pressed.
            Some("call") => call(app, false),
            // As if the mascot was clicked.
            Some("circle") => feed_circle(app.clone()),
            // Open the workbench: bench:frame or bench:sign=C:\\some\\file.pdf
            Some(word) if word.starts_with("bench:") => {
                let (tool, path) = word[6..].split_once('=').map(|(t, p)| (t, Some(p.to_string()))).unwrap_or((&word[6..], None));
                let _ = crate::workbench::workbench_open(app.clone(), tool.to_string(), path);
            }
            // Stay here on or off, and back to the corner.
            Some("stay:on") => crate::apply_stay(app, true),
            Some("stay:off") => crate::apply_stay(app, false),
            Some("corner") => crate::place_pet(app, true),
            Some("settings") => crate::open_settings(app),
            // Play one of the mascot's moves, such as move:walk.
            Some(word) if word.starts_with("move:") => {
                let _ = app.emit_to(PET, "pet:move", &word[5..]);
            }
            Some(word) => {
                let _ = app.emit_to(PET, "feed:dev", word);
            }
            None => {}
        }
    }
}

// ---------- Noticing a drag anywhere on screen (Windows) ----------

/// While something is dragged anywhere on screen, tell the mascot where the cursor is, so it
/// can watch the file come and open its mouth before the file arrives.
pub fn spawn_drag_watch(app: &AppHandle) {
    if !cfg!(windows) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let mut active = false;
        loop {
            std::thread::sleep(Duration::from_millis(if active { 50 } else { 250 }));
            let hidden = state(&app).hidden.load(Ordering::SeqCst);
            let ours = feed_state(&app).dragging_out.load(Ordering::SeqCst);
            let now = !hidden && !ours && native::drag_in_progress();
            if !now {
                if active {
                    active = false;
                    let _ = app.emit_to(PET, "feed:drag", Value::Null);
                }
                continue;
            }
            active = true;
            let Some(win) = pet(&app) else { continue };
            if let (Ok(c), Some(b), Ok(f)) = (app.cursor_position(), box_position(&app, &win), win.scale_factor()) {
                // The cursor from the middle of the mascot, in logical pixels.
                let x = (c.x - b.0 as f64) / f - MIDDLE.0;
                let y = (c.y - b.1 as f64) / f - MIDDLE.1;
                let _ = app.emit_to(PET, "feed:drag", json!({ "x": x, "y": y }));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_files() {
        let dir = std::env::temp_dir().join(format!("hatchling-args-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a b.pdf");
        std::fs::write(&a, "x").unwrap();
        std::fs::write(dir.join("rel.txt"), "x").unwrap();
        let args: Vec<String> = ["C:/app/hatchling-desktop.exe", "--settings", a.to_str().unwrap(), "rel.txt", "missing.txt", ""].iter().map(|s| s.to_string()).collect();
        let files = files_from_args(&args, dir.to_str());
        assert_eq!(files, [a.clone(), dir.join("rel.txt")]);
        // The program itself is never fed, even though it exists.
        let me = std::env::current_exe().unwrap().display().to_string();
        assert!(files_from_args(&[me], None).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn base64_round_trip() {
        let bytes: Vec<u8> = (0..=255u8).collect();
        assert_eq!(decode_base64(&feed::images::base64(&bytes)).unwrap(), bytes);
        assert_eq!(decode_base64("aGk=").unwrap(), b"hi");
        assert!(decode_base64("a*b").is_none());
        // A picture from a card is used; anything else falls back to the app icon.
        let drag::Image::Raw(icon) = drag_image(Some("nonsense")) else { panic!() };
        assert_eq!(&icon[1..4], b"PNG");
        let drag::Image::Raw(card) = drag_image(Some("data:image/jpeg;base64,aGk=")) else { panic!() };
        assert_eq!(card, b"hi");
    }

    #[test]
    fn the_box_fits_in_the_stage() {
        assert!(BOX_X + BOX_W <= STAGE_W && BOX_Y + BOX_H <= STAGE_H);
        assert!(HALO.0 - HALO.2 >= 0.0 && HALO.0 + HALO.2 <= STAGE_W && HALO.1 - HALO.2 >= 0.0);
        if cfg!(windows) {
            assert_eq!(offset_of(Stage::Box), offset_of(Stage::Full));
        } else {
            assert_eq!(offset_of(Stage::Box), (0.0, 0.0));
        }
    }
}
