//! Watch with me: the mascot watches films, series and anime with you.
//!
//! Off by default. When it is on, one background thread asks the system's media controls
//! whether something is playing (see `media.rs`). While a video plays it listens to the system
//! audio (`audio.rs`), classifies it on this computer with YAMNet (`yamnet.rs`, `listen.rs`)
//! and turns that into reactions (`react.rs`). Pauses drive the protest state machine
//! (`session.rs`). The mascot window does the choreography.
//!
//! Privacy: audio stays in memory for about a second and is never recorded, stored or sent.
//! Nothing here touches the network. Listening runs only while something is playing.

pub mod audio;
#[cfg(target_os = "macos")]
mod audio_mac;
pub mod listen;
pub mod media;
pub mod react;
pub mod session;
pub mod yamnet;

use serde::Serialize;
use serde_json::{Value, json};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use session::{Event, Phase, Playback, Session};

/// Switches the app flips, read by the watch thread.
#[derive(Default)]
pub struct Shared {
    pub enabled: AtomicBool,
    /// The mascot is hidden for an hour: pause everything.
    pub hidden: AtomicBool,
    pub status: Mutex<Status>,
}

/// Shown in the settings window.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub enabled: bool,
    /// off, hidden, waiting, watching, paused, asleep
    pub state: &'static str,
    pub title: String,
    pub app: String,
    /// ok, idle, denied, unavailable
    pub audio: &'static str,
    /// Average milliseconds per analysis step, while listening (for the curious).
    pub infer_ms: f32,
}

impl Default for Status {
    fn default() -> Self {
        Self { enabled: false, state: "off", title: String::new(), app: String::new(), audio: "idle", infer_ms: 0.0 }
    }
}

/// What the watch thread sends out.
pub enum Out {
    /// For the mascot window (`pet:watch`).
    Pet(Value),
    /// For the settings window (`watch:status`).
    Status(Status),
}

/// Ask for the permission audio capture needs (macOS Screen Recording). Call when the user
/// turns Watch with me on. Returns false if it is not granted (yet).
pub fn request_permission() -> bool {
    #[cfg(target_os = "macos")]
    {
        audio_mac::request_permission()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// Optional diagnostics for testing: set HATCHLING_WATCH_LOG to a file path and each analysis
/// step's cue scores and every event are appended there. Off unless that variable is set.
struct Log(Option<std::fs::File>);

impl Log {
    fn open() -> Self {
        Self(
            std::env::var_os("HATCHLING_WATCH_LOG")
                .and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok()),
        )
    }
    fn line(&mut self, t: f64, text: impl AsRef<str>) {
        if let Some(f) = &mut self.0 {
            let _ = writeln!(f, "{t:8.2} {}", text.as_ref());
        }
    }
}

pub fn spawn(shared: Arc<Shared>, emit: impl Fn(Out) + Send + 'static) {
    let _ = std::thread::Builder::new().name("watch".into()).spawn(move || run(shared, emit));
}

fn run(shared: Arc<Shared>, emit: impl Fn(Out)) {
    #[cfg(windows)]
    // SAFETY: WinRT and COM for this thread; it lives as long as the app.
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };

    let t0 = Instant::now();
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7);
    let mut log = Log::open();
    let mut reader: Option<media::Reader> = None;
    let mut session = Session::default();
    let mut mapper = react::Mapper::new(seed);
    let mut listener: Option<listen::Listener> = None;
    let mut capture: Option<audio::Capture> = None;
    let mut audio_state: &'static str = "idle";
    let mut not_listening_since = 0.0f64;
    let mut infer_avg = 0.0f32;
    let mut last_status = Status::default();
    let mut media_info = media::Media::default();
    let mut last_poll = f64::NEG_INFINITY;

    let send = |emit: &dyn Fn(Out), log: &mut Log, now: f64, v: Value| {
        log.line(now, v.to_string());
        emit(Out::Pet(v));
    };

    loop {
        let now = t0.elapsed().as_secs_f64();
        let enabled = shared.enabled.load(Ordering::SeqCst);
        let hidden = shared.hidden.load(Ordering::SeqCst);

        if !enabled || hidden {
            if let Some(ev) = session.reset(now) {
                send(&emit, &mut log, now, json!({ "event": ev.name() }));
            }
            capture = None;
            listener = None; // frees the model (about 15 MB)
            if !enabled {
                reader = None; // on macOS this stops the helper process
            }
            mapper.reset();
            audio_state = "idle";
            media_info = media::Media::default();
            publish(&shared, &emit, &mut last_status, Status { enabled, state: if enabled { "hidden" } else { "off" }, ..Status::default() });
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }

        // Ask the media controls twice a second.
        if now - last_poll >= 0.5 {
            last_poll = now;
            media_info = reader.get_or_insert_with(media::Reader::new).read();
            let playback = media_info.playback.unwrap_or(Playback::None);
            if let Some(ev) = session.step(playback, now) {
                send(&emit, &mut log, now, json!({ "event": ev.name(), "title": media_info.title, "app": media_info.app }));
                if matches!(ev, Event::Pause | Event::Stop | Event::GiveUp) {
                    mapper.reset();
                    if let Some(l) = &mut listener {
                        l.clear();
                    }
                }
            }
        }

        if session.listening() {
            not_listening_since = now;
            if capture.is_none() && audio_state != "denied" && audio_state != "unavailable" {
                match audio::Capture::start() {
                    Ok(c) => {
                        capture = Some(c);
                        audio_state = "ok";
                    }
                    Err(e) => {
                        log.line(now, format!("audio: {e}"));
                        audio_state = if e.contains("permission") { "denied" } else { "unavailable" };
                    }
                }
            }
            if listener.is_none() && capture.is_some() {
                match listen::Listener::new() {
                    Ok(l) => listener = Some(l),
                    Err(e) => {
                        log.line(now, format!("model: {e}"));
                        capture = None;
                        audio_state = "unavailable";
                    }
                }
            }
            if let (Some(c), Some(l)) = (&capture, &mut listener) {
                if let Some(why) = c.sink.failed.lock().ok().and_then(|f| f.clone()) {
                    log.line(now, format!("audio failed: {why}"));
                    audio_state = if why.contains("permission") { "denied" } else { "unavailable" };
                    capture = None;
                } else {
                    let samples = c.sink.take();
                    if let Some(cues) = l.push(&samples) {
                        if l.last_infer_ms > 0.0 {
                            infer_avg = if infer_avg == 0.0 { l.last_infer_ms } else { infer_avg * 0.9 + l.last_infer_ms * 0.1 };
                        }
                        if log.0.is_some() {
                            log.line(
                                now,
                                format!(
                                    "cues lvl {:.0} jump {:.0} laugh {:.2} cry {:.2} sad {:.2} tender {:.2} happy {:.2} exciting {:.2} cheer {:.2} dance {:.2} music {:.2} scary {:.2} scream {:.2} bang {:.2} grand {:.2} speech {:.2} bpm {:?} infer {:.1}ms",
                                    cues.level_db, cues.jump_db, cues.laugh, cues.cry, cues.sad_music, cues.tender,
                                    cues.happy_music, cues.exciting, cues.cheer, cues.dance, cues.music, cues.scary,
                                    cues.scream, cues.bang, cues.grand, cues.speech, cues.bpm, l.last_infer_ms
                                ),
                            );
                        }
                        if let Some(r) = mapper.step(&cues, now) {
                            send(
                                &emit,
                                &mut log,
                                now,
                                json!({
                                    "event": "react",
                                    "name": r.name,
                                    "intensity": (r.intensity * 100.0).round() / 100.0,
                                    "holdMs": r.hold_ms,
                                    "bpm": r.bpm,
                                    "again": r.again,
                                }),
                            );
                        }
                    }
                }
            }
        } else if now - not_listening_since > 6.0 {
            // Paused or stopped for a while: let go of the audio device and the model's buffers.
            capture = None;
            if session.phase() == Phase::Off {
                listener = None;
            }
            if audio_state == "ok" {
                audio_state = "idle";
            }
        }

        let state = match session.phase() {
            Phase::Off | Phase::Starting => "waiting",
            Phase::Watching => "watching",
            Phase::PauseGrace | Phase::Protest => "paused",
            Phase::GivenUp => "asleep",
        };
        let show_media = state != "waiting";
        publish(
            &shared,
            &emit,
            &mut last_status,
            Status {
                enabled: true,
                state,
                title: if show_media { media_info.title.clone() } else { String::new() },
                app: if show_media { media_info.app.clone() } else { String::new() },
                audio: audio_state,
                infer_ms: (infer_avg * 10.0).round() / 10.0,
            },
        );
        std::thread::sleep(Duration::from_millis(if session.listening() { 120 } else { 250 }));
    }
}

fn publish(shared: &Shared, emit: &dyn Fn(Out), last: &mut Status, next: Status) {
    // The timing figure changes constantly; only a real change is worth a message.
    let changed = Status { infer_ms: 0.0, ..next.clone() } != Status { infer_ms: 0.0, ..last.clone() };
    if let Ok(mut s) = shared.status.lock() {
        *s = next.clone();
    }
    if changed {
        *last = next.clone();
        emit(Out::Status(next));
    }
}
