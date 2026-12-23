//! Settings saved between runs, in `<app config dir>/config.json`.
//!
//! Windows: `%APPDATA%\com.get-hatchling.desktop\config.json`
//! macOS:   `~/Library/Application Support/com.get-hatchling.desktop/config.json`
//! A development build uses `com.get-hatchling.desktop.dev` instead (see `build_identifier`).
//!
//! The local hook token lives here too, so tools on the same machine can read it.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Preferred port for the local hook. If it is taken, a free port is picked and saved.
pub const DEFAULT_HOOK_PORT: u16 = 47815;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// Saved mascot id from get-hatchling.com. `None` shows Gundu, the house mascot.
    pub mascot_id: Option<String>,
    pub sound: bool,
    /// Calm mode: fewer moves and no walks.
    pub calm: bool,
    /// Watch with me: react to films and series while they play. Off until the user turns it on.
    pub watch: bool,
    /// Notice what I do: react to the kind of app in front. Off until the user turns it on.
    pub notice: crate::notice::NoticeConfig,
    /// Screenshot buddy: its keyboard shortcut (off until the user sets one).
    pub shot: crate::shot::ShotConfig,
    /// Last window position in physical pixels.
    pub position: Option<(i32, i32)>,
    /// Hide the "Made with Hatchling" tag. Does nothing unless the signed-in account may
    /// (the server says so in the signed entitlement, see access.rs).
    pub hide_tag: bool,
    /// Stay here: the mascot never walks.
    pub stay: bool,
    /// How much it strolls when it may: "never", "sometimes" or "often".
    pub wander: String,
    /// Where the user put the mascot (physical pixels). Strolls and trips end here.
    pub home: Option<(i32, i32)>,
    /// More than one screen: "all" (walks go from one screen to the next) or "one" (walks stay
    /// on the screen the mascot is on). Drags go anywhere either way.
    pub screens: String,
    /// macOS: no Dock icon and no Cmd-Tab entry; the menu bar icon is the way in. Ignored elsewhere.
    pub hide_dock: bool,
    /// The actions circle: the actions pinned around the mascot, in order (seven at most).
    pub circle: Vec<String>,
    /// Put the most used pinned actions first.
    pub circle_smart: bool,
    /// How often each action was used. Counted here only; it never leaves this computer.
    pub circle_uses: std::collections::BTreeMap<String, u32>,
    pub hook_enabled: bool,
    pub hook_port: u16,
    pub hook_token: String,
    /// Feed me: the folder results go to. `None` saves each result next to the file it came from.
    pub feed_out_dir: Option<String>,
    /// Feed me: where results are saved: "beside" (next to the file), "downloads" or "folder"
    /// (`feed_out_dir`). Empty in older settings: then a set folder means "folder".
    pub feed_save: String,
    /// Feed me: the keyboard shortcut that feeds the files selected in the file manager.
    pub feed_shortcut_on: bool,
    pub feed_shortcut: String,
    /// Feed me: the same shortcut also starts the app when it is not running (Windows).
    pub feed_launch_key: bool,
    /// Focus coach: the small progress ring beside the mascot shows.
    pub focus_ring: bool,
    /// Hidden (no switch in Settings): "off" turns off the mouse hook that lets the window take
    /// the mouse as soon as the cursor comes onto the mascot or a card. Anything else leaves it
    /// on. See hit.rs.
    pub press_hook: String,
    /// The daily summary comes up by itself at `summary_at` (local time, "18:00").
    pub summary_on: bool,
    pub summary_at: String,
    /// Pomodoro rounds in Focus: how many, and how long work and the breaks are.
    pub pomodoro: crate::rounds::PomodoroConfig,
    /// Break nudges (stretch, water, eyes), each with its own switch and interval. All off.
    pub nudges: crate::nudges::NudgesConfig,
    /// The last mascot the website asked for ("Use on Desktop"). Switched to once; after that
    /// the user's own pick in the app wins until the website asks for another.
    pub desktop_mascot_applied: Option<String>,
    /// Calendar peek: how many minutes before a meeting the mascot waves (1, 5, 10 or 15). The
    /// calendar addresses are not here: they are secrets and live in the system keychain.
    pub calendar_lead: u32,
}

/// Control (Ctrl) + Alt (Option) + H, the same keys on Windows and macOS.
pub const DEFAULT_FEED_SHORTCUT: &str = "Ctrl+Alt+H";

/// The actions pinned around the mascot until the user picks their own.
pub const DEFAULT_CIRCLE: [&str; 7] = ["files", "paste", "lofi", "make", "folder", "focus", "remind"];
/// Every action the circle knows, pinned or in the list behind the "..." button.
pub const CIRCLE_ACTIONS: [&str; 21] = ["stay", "files", "folder", "paste", "lofi", "make", "remind", "focus", "summary", "clipboard", "screenshot", "workbench", "wave", "dance", "nap", "walk", "watch", "wander", "mascot", "settings", "hide"];

impl Default for Config {
    fn default() -> Self {
        Self {
            mascot_id: None,
            sound: true,
            calm: false,
            watch: false,
            notice: Default::default(),
            shot: Default::default(),
            position: None,
            hide_tag: false,
            stay: false,
            wander: "sometimes".into(),
            home: None,
            screens: "all".into(),
            hide_dock: true,
            circle: DEFAULT_CIRCLE.iter().map(|s| s.to_string()).collect(),
            circle_smart: false,
            circle_uses: Default::default(),
            hook_enabled: true,
            hook_port: DEFAULT_HOOK_PORT,
            hook_token: String::new(),
            feed_out_dir: None,
            feed_save: String::new(),
            feed_shortcut_on: true,
            feed_shortcut: DEFAULT_FEED_SHORTCUT.into(),
            feed_launch_key: true,
            focus_ring: true,
            press_hook: String::new(),
            summary_on: true,
            summary_at: "18:00".into(),
            pomodoro: Default::default(),
            nudges: Default::default(),
            desktop_mascot_applied: None,
            calendar_lead: crate::calendar::DEFAULT_LEAD,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Self {
        let mut cfg: Config = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if cfg.hook_token.len() < 32 {
            cfg.hook_token = new_token();
        }
        if let Some(id) = &cfg.mascot_id {
            if !is_mascot_id(id) {
                cfg.mascot_id = None;
            }
        }
        cfg.pomodoro = cfg.pomodoro.clamped();
        cfg.nudges = cfg.nudges.clamped();
        if crate::clock::parse_time(&cfg.summary_at).is_none() {
            cfg.summary_at = "18:00".into();
        }
        if !crate::calendar::lead_ok(cfg.calendar_lead) {
            cfg.calendar_lead = crate::calendar::DEFAULT_LEAD;
        }
        cfg
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp: PathBuf = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        fs::rename(&tmp, path)
    }
}

/// 32 random bytes as 64 hex characters.
pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    if getrandom::fill(&mut bytes).is_err() {
        // Extremely unlikely. Fall back to the clock so the app still starts; the hook stays usable.
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (t >> ((i % 16) * 8)) as u8 ^ (i as u8).wrapping_mul(97);
        }
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A saved mascot id is a UUID (36 characters of hex and dashes), the same check the embed makes.
pub fn is_mascot_id(s: &str) -> bool {
    s.len() == 36 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_settings_walk_across_screens_and_hide_the_dock() {
        // A config.json from before these settings existed.
        let cfg: Config = serde_json::from_str(r#"{"sound":true,"stay":false,"wander":"often"}"#).unwrap();
        assert_eq!(cfg.screens, "all");
        assert!(cfg.hide_dock, "macOS keeps the menu bar mode it always had");
        let cfg: Config = serde_json::from_str(r#"{"screens":"one","hideDock":false}"#).unwrap();
        assert_eq!(cfg.screens, "one");
        assert!(!cfg.hide_dock);
    }

    #[test]
    fn token_is_64_hex() {
        let t = new_token();
        assert_eq!(t.len(), 64);
        assert!(t.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(t, new_token());
    }

    #[test]
    fn mascot_id_check() {
        assert!(is_mascot_id("0f8fad5b-d9cb-469f-a165-70867728950e"));
        assert!(!is_mascot_id("gundu"));
        assert!(!is_mascot_id("0f8fad5b-d9cb-469f-a165-70867728950e/../x"));
    }

    #[test]
    fn bad_file_gives_defaults_with_token() {
        let dir = std::env::temp_dir().join(format!("hatchling-desktop-test-{}", new_token()));
        let path = dir.join("config.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "not json").unwrap();
        let cfg = Config::load(&path);
        assert!(cfg.sound);
        assert!(!cfg.watch, "Watch with me is off by default");
        assert!(!cfg.notice.on, "Notice what I do is off by default");
        assert!(!cfg.shot.shortcut_on, "the screenshot shortcut is off by default");
        assert!(cfg.feed_out_dir.is_none(), "results go next to the file by default");
        assert_eq!(cfg.feed_shortcut, DEFAULT_FEED_SHORTCUT);
        assert_eq!(cfg.hook_token.len(), 64);
        assert_eq!(cfg.pomodoro, crate::rounds::PomodoroConfig::default(), "4 rounds of 25 minutes by default");
        assert!(!cfg.nudges.stretch.on && !cfg.nudges.water.on && !cfg.nudges.eyes.on, "nudges are off by default");
        assert!(cfg.summary_on && cfg.summary_at == "18:00", "the summary comes at 6 PM by default");
        assert!(cfg.focus_ring);
        cfg.save(&path).unwrap();
        let again = Config::load(&path);
        assert_eq!(again.hook_token, cfg.hook_token);
        let _ = fs::remove_dir_all(&dir);
    }
}
