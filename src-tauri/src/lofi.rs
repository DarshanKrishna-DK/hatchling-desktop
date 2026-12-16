//! Music with your mascot, the parts that live outside the web view: the tray menu, the mini
//! player window that opens around the mascot, saving a track as an audio file, and other
//! players (their song name, and play, pause and next through the system media controls).
//!
//! The music itself is made in the mascot window (see `src/lofi`). Nothing here talks to the
//! network: the song name of another player is read from the same local source as the media
//! keys, and only shown.

use crate::watch::media::{app_name, is_music_app};
use serde::Serialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use tauri::menu::{IsMenuItem, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry};
use tauri_plugin_dialog::DialogExt;

pub const PLAYER: &str = "lofi";
const PET: &str = "main";
const CMD: &str = "lofi:cmd";
const MOODS: [&str; 11] = ["Focus", "Deep work", "Chill", "Rainy", "Sunny", "Happy", "Late night", "Sleepy", "Energy", "Classical", "Synthwave"];
/// Size of the mini player window in logical pixels (the card inside leaves room for its shadow).
const PLAYER_W: f64 = 372.0;
const PLAYER_H: f64 = 520.0;
/// How far the player overlaps the mascot window, so the two read as one thing.
const OVERLAP: f64 = 30.0;
const POLL: Duration = Duration::from_secs(2);
/// A saved track is a few tens of megabytes; refuse anything far beyond that.
const MAX_WAV: usize = 400 * 1024 * 1024;

pub struct State {
    /// Where the save dialog said to write. Only this path is ever written, and only once.
    save_path: Mutex<Option<PathBuf>>,
    closed_at: Mutex<Option<Instant>>,
    media: Mutex<Option<Sender<Msg>>>,
    /// Height of the player window in logical pixels (the page reports its card's height).
    height: Mutex<f64>,
}

impl Default for State {
    fn default() -> Self {
        Self { save_path: Mutex::new(None), closed_at: Mutex::new(None), media: Mutex::new(None), height: Mutex::new(PLAYER_H) }
    }
}

/// Call once at start up.
pub fn setup(app: &AppHandle) {
    app.manage(State::default());
    let tx = spawn_media(app.clone());
    *app.state::<State>().media.lock().unwrap() = Some(tx);
}

// ---------- Tray ----------

pub fn tray_menu(app: &AppHandle) -> tauri::Result<Submenu<Wry>> {
    let item = |id: String, label: &str| MenuItem::with_id(app, id, label, true, None::<&str>);
    let mut moods = vec![item("lofi:mood:all".into(), "All moods")?];
    for m in MOODS {
        moods.push(item(format!("lofi:mood:{m}"), m)?);
    }
    moods.push(item("lofi:mood:liked".into(), "Liked tracks")?);
    let mood_refs: Vec<&dyn IsMenuItem<Wry>> = moods.iter().map(|m| m as _).collect();
    let mood = Submenu::with_id_and_items(app, "lofi:moods", "Mood", true, &mood_refs)?;
    Submenu::with_id_and_items(
        app,
        "lofi",
        "Music",
        true,
        &[
            &item("lofi:play".into(), "Play")?,
            &item("lofi:pause".into(), "Pause")?,
            &item("lofi:next".into(), "Next track")?,
            &mood,
            &PredefinedMenuItem::separator(app)?,
            &item("lofi:player".into(), "Open the player")?,
        ],
    )
}

/// Handle a tray menu id. Returns false if it is not one of ours.
pub fn on_menu(app: &AppHandle, id: &str) -> bool {
    let Some(rest) = id.strip_prefix("lofi:") else { return false };
    let send = |v: serde_json::Value| {
        let _ = app.emit_to(PET, CMD, v);
    };
    match rest {
        "play" | "pause" | "next" => send(json!({ "type": rest })),
        "player" | "open" => open_player(app, Some(true)),
        other => {
            if let Some(mood) = other.strip_prefix("mood:") {
                // Picking a mood from the tray means "play me some of that".
                send(json!({ "type": "mood", "mood": mood }));
                send(json!({ "type": "play" }));
            }
        }
    }
    true
}

// ---------- Mini player window ----------

/// Open (`Some(true)`), close (`Some(false)`) or toggle (`None`) the mini player.
#[tauri::command]
pub async fn lofi_player(app: AppHandle, open: Option<bool>) {
    open_player(&app, open);
}

pub fn open_player(app: &AppHandle, open: Option<bool>) {
    let st = app.state::<State>();
    let existing = app.get_webview_window(PLAYER);
    let want = open.unwrap_or_else(|| {
        // A right click on the mascot while the player is open takes focus away first, which
        // closes it: that click means "close", so it must not open it again.
        let just_closed = st.closed_at.lock().unwrap().map(|t| t.elapsed() < Duration::from_millis(500)).unwrap_or(false);
        existing.is_none() && !just_closed
    });
    if !want {
        if let Some(w) = existing {
            *st.closed_at.lock().unwrap() = Some(Instant::now());
            let _ = w.close();
        }
        return;
    }
    if let Some(w) = existing {
        place_player(app, &w);
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let built = WebviewWindowBuilder::new(app, PLAYER, WebviewUrl::App("lofi.html".into()))
        .title("Hatchling music")
        .inner_size(PLAYER_W, PLAYER_H)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(true)
        .build();
    if let Ok(w) = built {
        place_player(app, &w);
        // The page shows the window once it has drawn. This is the fallback.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            if !w.is_visible().unwrap_or(true) {
                let _ = w.show();
                let _ = w.set_focus();
            }
        });
    }
}

/// Where the player sits: centred over the mascot, or under it when there is no room above,
/// and never off the screen.
/// `height` is the player window's height in logical pixels.
fn placement(app: &AppHandle, height: f64) -> Option<(PhysicalPosition<i32>, &'static str)> {
    let pet = app.get_webview_window(PET)?;
    // The mascot's box, which on Windows is smaller than its window (see feeding.rs).
    let (bx, by) = crate::feeding::box_position(app, &pet)?;
    let (bw, bh) = crate::feeding::box_size(&pet);
    let (pos, size) = (PhysicalPosition::new(bx, by), tauri::PhysicalSize::new(bw.max(0) as u32, bh.max(0) as u32));
    let mon = pet.current_monitor().ok().flatten().or_else(|| pet.primary_monitor().ok().flatten())?;
    let wa = mon.work_area();
    let scale = mon.scale_factor();
    let (w, h) = ((PLAYER_W * scale).round() as i32, (height * scale).round() as i32);
    let overlap = (OVERLAP * scale) as i32;
    let min_x = wa.position.x;
    let max_x = (wa.position.x + wa.size.width as i32 - w).max(min_x);
    let x = (pos.x + size.width as i32 / 2 - w / 2).clamp(min_x, max_x);
    let above = pos.y - h + overlap;
    let below = pos.y + size.height as i32 - overlap;
    let bottom = wa.position.y + wa.size.height as i32;
    if above >= wa.position.y {
        Some((PhysicalPosition::new(x, above), "above"))
    } else if below + h <= bottom {
        Some((PhysicalPosition::new(x, below), "below"))
    } else {
        // No room on either side (a tall player, a mascot in the middle of a small screen):
        // stay on the screen, at its top, and cover a little more of the mascot.
        Some((PhysicalPosition::new(x, wa.position.y), "above"))
    }
}

fn place_player(app: &AppHandle, player: &WebviewWindow) -> &'static str {
    let height = *app.state::<State>().height.lock().unwrap();
    let Some((pos, side)) = placement(app, height) else { return "above" };
    let _ = player.set_position(pos);
    let _ = player.emit_to(PLAYER, "lofi:place", side);
    side
}

/// The player page says how tall its card is; the window is made to fit and put in place.
/// Returns which side of the mascot it is on ("above" or "below"), for its bloom.
#[tauri::command]
pub fn lofi_place(app: AppHandle, height: Option<f64>) -> &'static str {
    let Some(w) = app.get_webview_window(PLAYER) else { return "above" };
    if let Some(h) = height.filter(|h| h.is_finite()) {
        let h = h.clamp(120.0, 680.0);
        *app.state::<State>().height.lock().unwrap() = h;
        let _ = w.set_size(LogicalSize::new(PLAYER_W, h));
    }
    place_player(&app, &w)
}

/// The mascot moved (dragged, or out for a walk): the player goes with it.
pub fn pet_moved(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(PLAYER) {
        place_player(app, &w);
    }
}

// ---------- Save as audio file ----------

fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = cleaned.trim_matches('.').trim();
    let mut out: String = cleaned.chars().take(80).collect();
    if out.is_empty() {
        out = "Hatchling music".into();
    }
    if !out.to_lowercase().ends_with(".wav") {
        out.push_str(".wav");
    }
    out
}

/// Ask where to save the track. Returns the chosen path, or nothing if the dialog was closed.
#[tauri::command]
pub async fn lofi_pick_save_path(app: AppHandle, name: String) -> Option<String> {
    let mut dialog = app.dialog().file().set_title("Save as audio file").set_file_name(safe_file_name(&name)).add_filter("WAV audio", &["wav"]);
    if let Ok(dir) = app.path().audio_dir() {
        dialog = dialog.set_directory(dir);
    }
    let picked = dialog.blocking_save_file()?;
    let mut path = picked.into_path().ok()?;
    let is_wav = path.extension().map(|e| e.eq_ignore_ascii_case("wav")).unwrap_or(false);
    if !is_wav {
        let mut name = path.file_name()?.to_os_string();
        name.push(".wav");
        path.set_file_name(name);
    }
    *app.state::<State>().save_path.lock().unwrap() = Some(path.clone());
    Some(path.display().to_string())
}

/// Write the rendered track (the raw request body, a WAV file) to the path the dialog chose.
#[tauri::command]
pub fn lofi_write_wav(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected audio data.".into());
    };
    if bytes.len() < 44 || bytes.len() > MAX_WAV || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("That is not an audio file this app made.".into());
    }
    let path = app.state::<State>().save_path.lock().unwrap().take().ok_or("Choose where to save the file first.")?;
    std::fs::write(&path, bytes).map_err(|e| e.to_string())
}

// ---------- Other players ----------

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlaying {
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub app: String,
    /// Looks like music rather than a film, a talk or a call.
    pub music: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
}

enum Msg {
    Watch(bool),
    Act(Action),
}

/// Words in a title that say "this is music" when the player itself does not.
const MUSIC_WORDS: &[&str] = &[
    "lofi", "lo-fi", "lo fi", "music", "playlist", " mix", "radio", "beats", "official audio", "official video",
    "lyrics", "lyric video", "feat.", "ft.", "remix", "album", "soundtrack", " ost", "instrumental", "song",
];

/// Music apps always count. In a browser or a general player, a track that carries an album
/// name, or whose title says so, counts too.
pub fn looks_like_music(app_id: &str, title: &str, album: &str) -> bool {
    if is_music_app(app_id) || !album.trim().is_empty() {
        return true;
    }
    let t = format!(" {} ", title.to_lowercase());
    MUSIC_WORDS.iter().any(|w| t.contains(w))
}

/// Our own web views can show up as a session; never follow ourselves.
fn is_own(app_id: &str) -> bool {
    let id = app_id.to_lowercase();
    id.contains("hatchling") || id.contains("get-hatchling")
}

fn spawn_media(app: AppHandle) -> Sender<Msg> {
    let (tx, rx) = mpsc::channel::<Msg>();
    let _ = std::thread::Builder::new().name("lofi-media".into()).spawn(move || {
        #[cfg(windows)]
        // SAFETY: WinRT and COM for this thread; it lives as long as the app.
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };

        // Made on first use: on macOS it starts a small helper process.
        let mut players: Option<sys::Players> = None;
        let mut watching = false;
        let mut last: Option<NowPlaying> = None;
        loop {
            let msg = if watching {
                rx.recv_timeout(POLL)
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match msg {
                Ok(Msg::Watch(on)) => {
                    watching = on;
                    if !on {
                        players = None;
                        if last.take().is_some() {
                            let _ = app.emit_to(PET, "media:now", None::<NowPlaying>);
                        }
                        continue;
                    }
                }
                Ok(Msg::Act(action)) => {
                    players.get_or_insert_with(sys::Players::new).act(action);
                    // Give the player a moment, then report what it did.
                    std::thread::sleep(Duration::from_millis(300));
                    if !watching {
                        continue;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let now = players.get_or_insert_with(sys::Players::new).read();
            if now != last {
                let _ = app.emit_to(PET, "media:now", &now);
                last = now;
            }
        }
    });
    tx
}

fn send_media(app: &AppHandle, msg: Msg) {
    if let Some(tx) = app.state::<State>().media.lock().unwrap().as_ref() {
        let _ = tx.send(msg);
    }
}

/// Follow other players (or stop). Off means the system media controls are not read at all.
#[tauri::command]
pub fn media_watch(app: AppHandle, on: bool) {
    send_media(&app, Msg::Watch(on));
}

/// Play, pause or skip in whichever player the system says is current.
#[tauri::command]
pub fn media_control(app: AppHandle, action: String) -> Result<(), String> {
    let action = match action.as_str() {
        "play" => Action::Play,
        "pause" => Action::Pause,
        "toggle" => Action::Toggle,
        "next" => Action::Next,
        "previous" => Action::Previous,
        _ => return Err("Unknown action.".into()),
    };
    send_media(&app, Msg::Act(action));
    Ok(())
}

#[cfg(windows)]
mod sys {
    use super::{Action, NowPlaying, app_name, is_music_app, is_own, looks_like_music};
    use std::time::{Duration, Instant};
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };

    pub struct Players {
        manager: Option<Manager>,
        retry_at: Instant,
    }

    impl Players {
        /// Call from a thread that has COM (WinRT) initialised.
        pub fn new() -> Self {
            Self { manager: None, retry_at: Instant::now() }
        }

        fn manager(&mut self) -> Option<Manager> {
            if self.manager.is_none() && Instant::now() >= self.retry_at {
                self.manager = Manager::RequestAsync().and_then(|op| op.join()).ok();
                if self.manager.is_none() {
                    self.retry_at = Instant::now() + Duration::from_secs(10);
                }
            }
            self.manager.clone()
        }

        /// The session to show and control: one that is playing (music players first), else
        /// the one the system calls current.
        fn pick(&mut self) -> Option<(Session, String, bool)> {
            let manager = self.manager()?;
            let Ok(list) = manager.GetSessions() else {
                self.manager = None;
                return None;
            };
            let current = manager.GetCurrentSession().ok().and_then(|s| s.SourceAppUserModelId().ok()).map(|h| h.to_string());
            let mut best: Option<(u8, Session, String, bool)> = None;
            for s in &list {
                let id = s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
                if is_own(&id) {
                    continue;
                }
                let status = s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).unwrap_or(Status::Closed);
                if status == Status::Closed || status == Status::Stopped {
                    continue;
                }
                let playing = status == Status::Playing;
                let score = u8::from(playing) * 4 + u8::from(is_music_app(&id)) * 2 + u8::from(current.as_deref() == Some(id.as_str()));
                if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                    best = Some((score, s, id, playing));
                }
            }
            best.map(|(_, s, id, playing)| (s, id, playing))
        }

        pub fn read(&mut self) -> Option<NowPlaying> {
            let (session, id, playing) = self.pick()?;
            let props = session.TryGetMediaPropertiesAsync().and_then(|op| op.join()).ok()?;
            let title = props.Title().map(|h| h.to_string()).unwrap_or_default();
            let artist = props.Artist().map(|h| h.to_string()).unwrap_or_default();
            let album = props.AlbumTitle().map(|h| h.to_string()).unwrap_or_default();
            if title.trim().is_empty() {
                return None;
            }
            let music = looks_like_music(&id, &title, &album);
            Some(NowPlaying { playing, title, artist, app: app_name(&id), music })
        }

        pub fn act(&mut self, action: Action) -> bool {
            let Some((s, _, _)) = self.pick() else { return false };
            let op = match action {
                Action::Play => s.TryPlayAsync(),
                Action::Pause => s.TryPauseAsync(),
                Action::Toggle => s.TryTogglePlayPauseAsync(),
                Action::Next => s.TrySkipNextAsync(),
                Action::Previous => s.TrySkipPreviousAsync(),
            };
            op.and_then(|o| o.join()).unwrap_or(false)
        }
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::{Action, NowPlaying, app_name, is_own, looks_like_music};
    use media_remote::{Controller, NowPlayingPerl};

    pub struct Players {
        now: Option<NowPlayingPerl>,
    }

    impl Players {
        pub fn new() -> Self {
            // The adapter unpacks to a temporary folder and starts /usr/bin/perl. If any of that
            // fails, carry on without other players.
            Self { now: std::panic::catch_unwind(NowPlayingPerl::new).ok() }
        }

        pub fn read(&mut self) -> Option<NowPlaying> {
            let now = self.now.as_ref()?;
            let guard = now.get_info();
            let info = guard.as_ref()?;
            let id = info.bundle_id.clone().unwrap_or_default();
            let title = info.title.clone().unwrap_or_default();
            if is_own(&id) || title.trim().is_empty() {
                return None;
            }
            let album = info.album.clone().unwrap_or_default();
            let app = info.bundle_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| app_name(&id));
            Some(NowPlaying {
                playing: info.is_playing.unwrap_or(false),
                music: looks_like_music(&id, &title, &album),
                title,
                artist: info.artist.clone().unwrap_or_default(),
                app,
            })
        }

        pub fn act(&mut self, action: Action) -> bool {
            let Some(now) = self.now.as_ref() else { return false };
            match action {
                Action::Play => now.play(),
                Action::Pause => now.pause(),
                Action::Toggle => now.toggle(),
                Action::Next => now.next(),
                Action::Previous => now.previous(),
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod sys {
    use super::{Action, NowPlaying};

    pub struct Players;

    impl Players {
        pub fn new() -> Self {
            Players
        }
        pub fn read(&mut self) -> Option<NowPlaying> {
            None
        }
        pub fn act(&mut self, _action: Action) -> bool {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_is_told_from_video() {
        assert!(looks_like_music("Spotify.exe", "Anything", ""));
        assert!(looks_like_music("Chrome", "Blue in Green", "Kind of Blue"));
        assert!(looks_like_music("Chrome", "lofi hip hop radio - beats to relax/study to", ""));
        assert!(looks_like_music("MSEdge", "Artist - Title (Official Video)", ""));
        assert!(!looks_like_music("Chrome", "How to prune an apple tree", ""));
        assert!(!looks_like_music("4DF9E0F8.Netflix_mcm4njqhnhss8!Netflix.App", "Episode 4", ""));
    }

    #[test]
    fn our_own_sessions_are_ignored() {
        assert!(is_own("com.get-hatchling.desktop"));
        assert!(is_own("Hatchling Desktop"));
        assert!(!is_own("Spotify.exe"));
    }

    #[test]
    fn file_names_are_made_safe() {
        assert_eq!(safe_file_name("Desk lamp (Hatchling).wav"), "Desk lamp (Hatchling).wav");
        assert_eq!(safe_file_name("Two a.m. toast"), "Two a.m. toast.wav");
        assert_eq!(safe_file_name("a/b\\c:d*e?"), "a b c d e.wav");
        assert_eq!(safe_file_name("..."), "Hatchling music.wav");
    }
}
