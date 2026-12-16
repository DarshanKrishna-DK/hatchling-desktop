//! Is something playing, and what? Read from the system's media controls, the same source as
//! the media keys and the volume flyout.
//!
//! Windows: the System Media Transport Controls session manager
//! (GlobalSystemMediaTransportControlsSessionManager). Browsers report pages that play media
//! (YouTube, Netflix, Crunchyroll and Prime Video in Chrome, Edge or Firefox), and so do apps
//! such as VLC, Media Player, Films & TV and the Netflix app.
//!
//! macOS: Now Playing through MediaRemote. Since macOS 15.4 MediaRemote only answers Apple
//! signed processes, so this goes through the open source mediaremote-adapter (BSD 3-Clause),
//! which runs inside the system's `/usr/bin/perl` (bundled by the `media-remote` crate, MIT).

use super::session::Playback;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Media {
    pub playback: Option<Playback>,
    pub title: String,
    pub app: String,
}

/// Players that are for music only: watching along with them makes no sense. Hatchling's own
/// music shows in the media controls too (see smtc.rs).
const MUSIC_APPS: &[&str] = &[
    "hatchling", "spotify", "applemusic", "itunes", "zunemusic", "foobar", "musicbee", "winamp", "aimp", "tidal", "deezer",
    "amazonmusic", "com.apple.music", "com.spotify.client", "youtube music", "soundcloud",
];

pub fn is_music_app(id: &str) -> bool {
    let id = id.to_lowercase();
    MUSIC_APPS.iter().any(|m| id.contains(m))
}

/// A friendly name for an app id (Windows AppUserModelId or macOS bundle id).
pub fn app_name(id: &str) -> String {
    let lower = id.to_lowercase();
    const KNOWN: &[(&str, &str)] = &[
        ("chrome", "Chrome"),
        ("msedge", "Edge"),
        ("edge", "Edge"),
        ("firefox", "Firefox"),
        ("308046b0af4a39cb", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("vivaldi", "Vivaldi"),
        ("thebrowser", "Arc"),
        ("safari", "Safari"),
        ("vlc", "VLC"),
        ("videolan", "VLC"),
        ("netflix", "Netflix"),
        ("crunchyroll", "Crunchyroll"),
        ("primevideo", "Prime Video"),
        ("amazonvideo", "Prime Video"),
        ("disney", "Disney+"),
        ("zunevideo", "Films & TV"),
        ("microsoft.media.player", "Media Player"),
        ("mediaplayer", "Media Player"),
        ("com.apple.tv", "TV"),
        ("iina", "IINA"),
        ("quicktime", "QuickTime Player"),
        ("mpv", "mpv"),
        ("plex", "Plex"),
        ("potplayer", "PotPlayer"),
    ];
    for (needle, name) in KNOWN {
        if lower.contains(needle) {
            return (*name).to_string();
        }
    }
    // Something.Like.This!App or C:\path\app.exe or com.vendor.app: keep the most telling part.
    let tail = id.rsplit(['\\', '/']).next().unwrap_or(id);
    let tail = tail.split('!').next().unwrap_or(tail);
    let tail = tail.trim_end_matches(".exe").trim_end_matches(".EXE");
    let part = tail.rsplit('.').find(|p| !p.is_empty() && p.len() > 2).unwrap_or(tail);
    let part = part.split('_').next().unwrap_or(part);
    let mut c = part.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => "a player".to_string(),
    }
}

/// Choose which player to follow. `followed` is the app we were already watching.
/// Each candidate is (app id, playback). Music players are skipped.
pub fn choose<'a>(sessions: &'a [(String, Playback)], current: Option<&str>, followed: Option<&str>) -> Option<&'a (String, Playback)> {
    let video: Vec<&(String, Playback)> = sessions.iter().filter(|(id, _)| !is_music_app(id)).collect();
    let playing = |id: Option<&str>| video.iter().copied().find(|(s, p)| Some(s.as_str()) == id && *p == Playback::Playing);
    playing(followed)
        .or_else(|| playing(current))
        .or_else(|| video.iter().copied().find(|(_, p)| *p == Playback::Playing))
        .or_else(|| video.iter().copied().find(|(s, _)| Some(s.as_str()) == followed))
        .or_else(|| video.iter().copied().find(|(s, _)| Some(s.as_str()) == current))
}

#[cfg(windows)]
pub use win::Reader;

#[cfg(windows)]
mod win {
    use super::{Media, Playback, app_name, choose};
    use std::time::{Duration, Instant};
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };

    pub struct Reader {
        manager: Option<Manager>,
        retry_at: Instant,
        followed: Option<String>,
        title: (String, String, Instant),
    }

    impl Reader {
        /// Call from a thread that has COM (WinRT) initialised.
        pub fn new() -> Self {
            Self { manager: None, retry_at: Instant::now(), followed: None, title: (String::new(), String::new(), Instant::now()) }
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

        pub fn read(&mut self) -> Media {
            let Some(manager) = self.manager() else { return Media::default() };
            let Ok(list) = manager.GetSessions() else {
                self.manager = None;
                return Media::default();
            };
            let mut found: Vec<(String, Playback, Session)> = Vec::new();
            for s in &list {
                let id = s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
                let status = s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).unwrap_or(Status::Closed);
                let playback = match status {
                    Status::Playing => Playback::Playing,
                    Status::Paused | Status::Changing => Playback::Paused,
                    _ => Playback::None,
                };
                found.push((id, playback, s));
            }
            let current = manager.GetCurrentSession().ok().and_then(|s| s.SourceAppUserModelId().ok()).map(|h| h.to_string());
            let pairs: Vec<(String, Playback)> = found.iter().map(|(i, p, _)| (i.clone(), *p)).collect();
            let Some((id, playback)) = choose(&pairs, current.as_deref(), self.followed.as_deref()).cloned() else {
                self.followed = None;
                return Media::default();
            };
            self.followed = Some(id.clone());
            // The title changes rarely; ask for it at most every few seconds.
            if self.title.0 != id || self.title.2.elapsed() > Duration::from_secs(4) {
                let session = found.iter().find(|(i, _, _)| *i == id).map(|(_, _, s)| s.clone());
                let title = session
                    .and_then(|s| s.TryGetMediaPropertiesAsync().and_then(|op| op.join()).ok())
                    .and_then(|p| p.Title().ok())
                    .map(|h| h.to_string())
                    .unwrap_or_default();
                self.title = (id.clone(), title, Instant::now());
            }
            Media { playback: Some(playback), title: self.title.1.clone(), app: app_name(&id) }
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::Reader;

#[cfg(target_os = "macos")]
mod mac {
    use super::{Media, Playback, app_name, is_music_app};
    use media_remote::NowPlayingPerl;

    pub struct Reader {
        now: Option<NowPlayingPerl>,
    }

    impl Reader {
        pub fn new() -> Self {
            // The adapter unpacks to a temporary folder and starts /usr/bin/perl. If any of that
            // fails, carry on without playback state.
            let now = std::panic::catch_unwind(NowPlayingPerl::new).ok();
            Self { now }
        }

        pub fn read(&mut self) -> Media {
            let Some(now) = &self.now else { return Media::default() };
            let guard = now.get_info();
            let Some(info) = guard.as_ref() else { return Media::default() };
            let id = info.bundle_id.clone().unwrap_or_default();
            if is_music_app(&id) {
                return Media::default();
            }
            let playback = match info.is_playing {
                Some(true) => Playback::Playing,
                Some(false) => Playback::Paused,
                None => Playback::None,
            };
            let app = info.bundle_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| app_name(&id));
            Media { playback: Some(playback), title: info.title.clone().unwrap_or_default(), app }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub struct Reader;

#[cfg(not(any(windows, target_os = "macos")))]
impl Reader {
    pub fn new() -> Self {
        Reader
    }
    pub fn read(&mut self) -> Media {
        Media::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_app_names() {
        assert_eq!(app_name("Chrome"), "Chrome");
        assert_eq!(app_name("MSEdge"), "Edge");
        assert_eq!(app_name("308046B0AF4A39CB"), "Firefox");
        assert_eq!(app_name("4DF9E0F8.Netflix_mcm4njqhnhss8!Netflix.App"), "Netflix");
        assert_eq!(app_name("Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo"), "Films & TV");
        assert_eq!(app_name("C:\\Program Files\\VideoLAN\\VLC\\vlc.exe"), "VLC");
        assert_eq!(app_name("com.apple.Safari"), "Safari");
        assert_eq!(app_name("com.example.Cinema"), "Cinema");
        assert_eq!(app_name("someplayer.exe"), "Someplayer");
    }

    #[test]
    fn music_players_are_skipped() {
        assert!(is_music_app("Spotify.exe"));
        assert!(is_music_app("com.spotify.client"));
        assert!(is_music_app("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App"));
        assert!(!is_music_app("Chrome"));
        assert!(is_music_app("hatchling-desktop.exe"), "our own music is not a film");
    }

    #[test]
    fn follows_the_playing_video() {
        use Playback::{Paused, Playing};
        let s = vec![
            ("Spotify.exe".to_string(), Playing),
            ("Chrome".to_string(), Paused),
            ("MSEdge".to_string(), Playing),
        ];
        // Something else plays: follow it, never Spotify.
        assert_eq!(choose(&s, Some("Spotify.exe"), None).unwrap().0, "MSEdge");
        // The followed player paused while another one plays elsewhere: go with the playing one.
        assert_eq!(choose(&s, None, Some("Chrome")).unwrap().0, "MSEdge");
        // Only paused videos: stay with the one we followed.
        let s = vec![("Chrome".to_string(), Paused), ("VLC".to_string(), Paused)];
        assert_eq!(choose(&s, Some("VLC"), Some("Chrome")).unwrap().0, "Chrome");
        assert_eq!(choose(&[("Spotify.exe".to_string(), Playing)], None, None), None);
    }
}
