//! Hatchling music in the system's media controls (Windows). While Hatchling music plays, the
//! media flyout shows the track with Hatchling, and the keyboard's media keys (play and pause,
//! next, previous) steer it. A pause keeps the controls for a little while, so the play key
//! brings the music back. When nothing of Hatchling's plays, the controls are off and the keys
//! belong to the other players again.
//!
//! The music runs in the mascot window, which says what it is doing with `lofi:state`; the
//! keys go back to it as `lofi:cmd`, the same commands the tray sends. Nothing here leaves the
//! computer.

use serde::Deserialize;
use std::time::Duration;

/// A pause keeps the media keys with Hatchling this long, then lets them go.
pub const HOLD_AFTER_PAUSE: Duration = Duration::from_secs(120);

/// What the system's media controls show for Hatchling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    /// Nothing: the media keys belong to other players.
    Off,
    Playing,
    Paused,
}

/// From the player's status and how long it has been paused.
pub fn show_for(status: &str, paused_for: Duration) -> Show {
    match status {
        "playing" => Show::Playing,
        "paused" if paused_for < HOLD_AFTER_PAUSE => Show::Paused,
        _ => Show::Off,
    }
}

/// The parts of `lofi:state` (see src/lofi/protocol.ts) the media controls need.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Heard {
    pub status: String,
    pub track: Option<Track>,
    pub elapsed: f64,
    pub total: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Track {
    pub name: String,
    pub mood: String,
}

/// A media key, as the command the music player takes.
pub fn command_for(button: &str) -> Option<serde_json::Value> {
    let kind = match button {
        "play" => "play",
        "pause" | "stop" => "pause",
        "next" => "next",
        "previous" => "prev",
        _ => return None,
    };
    Some(serde_json::json!({ "type": kind }))
}

#[cfg(windows)]
pub use win::setup;

#[cfg(not(windows))]
pub fn setup(_app: &tauri::AppHandle) {}

#[cfg(windows)]
mod win {
    use super::{Heard, Show, command_for, show_for};
    use crate::PET;
    use serde_json::json;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::{Duration, Instant};
    use tauri::{AppHandle, Emitter, Listener};
    use windows::Foundation::{TimeSpan, TypedEventHandler};
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs, SystemMediaTransportControls,
        SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs, SystemMediaTransportControlsTimelineProperties,
    };
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    use windows::core::HSTRING;

    enum Msg {
        Heard(Heard),
    }

    const ICON: &[u8] = include_bytes!("../icons/128x128@2x.png");

    fn span(seconds: f64) -> TimeSpan {
        TimeSpan { Duration: (seconds.max(0.0) * 10_000_000.0) as i64 }
    }

    /// The controls of the mascot window. Made the first time Hatchling music plays.
    fn controls(app: &AppHandle) -> Option<SystemMediaTransportControls> {
        let win = crate::pet(app)?;
        let hwnd = HWND(win.hwnd().ok()?.0);
        let interop = windows::core::factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>().ok()?;
        // SAFETY: the window belongs to this process and lives as long as the app.
        let smtc: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd) }.ok()?;
        let _ = smtc.SetIsPlayEnabled(true);
        let _ = smtc.SetIsPauseEnabled(true);
        let _ = smtc.SetIsNextEnabled(true);
        let _ = smtc.SetIsPreviousEnabled(true);
        let _ = smtc.SetIsStopEnabled(false);
        let keys = app.clone();
        let _ = smtc.ButtonPressed(&TypedEventHandler::<SystemMediaTransportControls, SystemMediaTransportControlsButtonPressedEventArgs>::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                let button = match args.Button()? {
                    SystemMediaTransportControlsButton::Play => "play",
                    SystemMediaTransportControlsButton::Pause => "pause",
                    SystemMediaTransportControlsButton::Stop => "stop",
                    SystemMediaTransportControlsButton::Next => "next",
                    SystemMediaTransportControlsButton::Previous => "previous",
                    _ => "",
                };
                if let Some(cmd) = command_for(button) {
                    let _ = keys.emit_to(PET, "lofi:cmd", cmd);
                }
            }
            Ok(())
        }));
        let seeks = app.clone();
        let _ = smtc.PlaybackPositionChangeRequested(&TypedEventHandler::<SystemMediaTransportControls, PlaybackPositionChangeRequestedEventArgs>::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                let at = args.RequestedPlaybackPosition()?.Duration as f64 / 10_000_000.0;
                let _ = seeks.emit_to(PET, "lofi:cmd", json!({ "type": "seek", "position": at }));
            }
            Ok(())
        }));
        Some(smtc)
    }

    /// The Hatchling picture for the flyout.
    fn thumbnail() -> Option<RandomAccessStreamReference> {
        let stream = InMemoryRandomAccessStream::new().ok()?;
        let writer = DataWriter::CreateDataWriter(&stream).ok()?;
        writer.WriteBytes(ICON).ok()?;
        writer.StoreAsync().ok()?.join().ok()?;
        writer.FlushAsync().ok()?.join().ok()?;
        writer.DetachStream().ok()?;
        stream.Seek(0).ok()?;
        RandomAccessStreamReference::CreateFromStream(&stream).ok()
    }

    fn show_track(smtc: &SystemMediaTransportControls, title: &str, mood: &str) -> windows::core::Result<()> {
        let d = smtc.DisplayUpdater()?;
        d.SetType(MediaPlaybackType::Music)?;
        d.SetAppMediaId(&HSTRING::from("Hatchling"))?;
        let m = d.MusicProperties()?;
        m.SetTitle(&HSTRING::from(title))?;
        m.SetArtist(&HSTRING::from("Hatchling"))?;
        m.SetAlbumTitle(&HSTRING::from(if mood.is_empty() { "Music with your mascot".to_string() } else { format!("{mood} · Music with your mascot") }))?;
        if let Some(t) = thumbnail() {
            d.SetThumbnail(&t)?;
        }
        d.Update()
    }

    fn show_time(smtc: &SystemMediaTransportControls, elapsed: f64, total: f64) -> windows::core::Result<()> {
        if total <= 0.0 {
            return Ok(());
        }
        let t = SystemMediaTransportControlsTimelineProperties::new()?;
        t.SetStartTime(span(0.0))?;
        t.SetMinSeekTime(span(0.0))?;
        t.SetEndTime(span(total))?;
        t.SetMaxSeekTime(span(total))?;
        t.SetPosition(span(elapsed.min(total)))?;
        smtc.UpdateTimelineProperties(&t)
    }

    pub fn setup(app: &AppHandle) {
        let (tx, rx) = mpsc::channel::<Msg>();
        app.listen_any("lofi:state", move |e| {
            if let Ok(h) = serde_json::from_str::<Heard>(e.payload()) {
                let _ = tx.send(Msg::Heard(h));
            }
        });
        let app = app.clone();
        let _ = std::thread::Builder::new().name("media-keys".into()).spawn(move || {
            // SAFETY: WinRT for this thread, which lives as long as the app.
            let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
            let mut smtc: Option<SystemMediaTransportControls> = None;
            let mut heard = Heard::default();
            let mut paused_at: Option<Instant> = None;
            let mut shown = Show::Off;
            let mut titled = String::new();
            let mut timed = Instant::now() - Duration::from_secs(60);
            loop {
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(Msg::Heard(h)) => {
                        if h.status == "paused" && heard.status != "paused" {
                            paused_at = Some(Instant::now());
                        } else if h.status != "paused" {
                            paused_at = None;
                        }
                        heard = h;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                let paused_for = paused_at.map(|t| t.elapsed()).unwrap_or_default();
                let want = show_for(&heard.status, paused_for);
                if want == Show::Off && smtc.is_none() {
                    continue;
                }
                if smtc.is_none() {
                    smtc = controls(&app);
                }
                let Some(c) = smtc.as_ref() else { continue };
                if want != shown {
                    let _ = match want {
                        Show::Off => c.SetPlaybackStatus(MediaPlaybackStatus::Closed).and_then(|_| c.SetIsEnabled(false)),
                        Show::Playing => c.SetIsEnabled(true).and_then(|_| c.SetPlaybackStatus(MediaPlaybackStatus::Playing)),
                        Show::Paused => c.SetIsEnabled(true).and_then(|_| c.SetPlaybackStatus(MediaPlaybackStatus::Paused)),
                    };
                    if want == Show::Off {
                        titled.clear();
                    }
                    shown = want;
                }
                if want == Show::Off {
                    continue;
                }
                if let Some(t) = &heard.track {
                    if titled != t.name {
                        if show_track(c, &t.name, &t.mood).is_ok() {
                            titled = t.name.clone();
                        }
                        timed = Instant::now() - Duration::from_secs(60);
                    }
                }
                // The place in the track: on every change of state, and now and then while it plays.
                if timed.elapsed() > Duration::from_secs(4) || want == Show::Paused {
                    let _ = show_time(c, heard.elapsed, heard.total);
                    timed = Instant::now();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_are_hatchlings_only_while_its_music_plays() {
        assert_eq!(show_for("playing", Duration::ZERO), Show::Playing);
        assert_eq!(show_for("paused", Duration::from_secs(5)), Show::Paused);
        // Paused for a while: the keys go back to the other players.
        assert_eq!(show_for("paused", HOLD_AFTER_PAUSE), Show::Off);
        assert_eq!(show_for("stopped", Duration::ZERO), Show::Off);
        assert_eq!(show_for("", Duration::ZERO), Show::Off);
    }

    #[test]
    fn media_keys_become_player_commands() {
        assert_eq!(command_for("play").unwrap()["type"], "play");
        assert_eq!(command_for("pause").unwrap()["type"], "pause");
        assert_eq!(command_for("stop").unwrap()["type"], "pause");
        assert_eq!(command_for("next").unwrap()["type"], "next");
        assert_eq!(command_for("previous").unwrap()["type"], "prev");
        assert!(command_for("record").is_none());
    }

    #[test]
    fn the_players_state_is_read_from_its_message() {
        let raw = r#"{"status":"playing","track":{"id":"focus-1","name":"Paper Lanterns","mood":"Focus","key":"C major","tempo":72,"seconds":180},"mood":"all","elapsed":12.5,"total":180,"at":1,"prefs":{},"saving":null,"notice":null,"other":null}"#;
        let h: Heard = serde_json::from_str(raw).unwrap();
        assert_eq!(h.status, "playing");
        assert_eq!(h.track.as_ref().unwrap().name, "Paper Lanterns");
        assert_eq!((h.elapsed, h.total), (12.5, 180.0));
        let none: Heard = serde_json::from_str(r#"{"status":"stopped","track":null}"#).unwrap();
        assert!(none.track.is_none());
    }
}
