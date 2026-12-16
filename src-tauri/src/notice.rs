//! Notice what I do (off until the user turns it on): the mascot reacts, now and then and
//! quietly, to the kind of app in front. A focused look for code, headphones for music, quiet
//! and small in a call, a curious look in a design tool, a cheer for a game, and settling in
//! for a film.
//!
//! What is read: the program name of the app in front, about once a second while this is on
//! (Windows only for now). For games also the folder the program runs from, because games are
//! told by where they live (a Steam or Epic library), not by their name. Never a window title,
//! never what is in a window or on the screen. The name is sorted into a kind right away, in
//! memory; nothing is saved, logged or sent anywhere.
//!
//! Manners: a reaction only once the app has been in front for a moment (alt tabbing past it
//! does not count), at most one for each switch, none within 20 seconds of the last, and the
//! same kind not again for a few minutes. Nothing while the user is away. The mascot window
//! is never focused, so nothing is taken from the app in front.

use crate::{PET, SETTINGS, access, state};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// The kinds of app the mascot knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Code,
    Music,
    Meeting,
    Design,
    Game,
    Video,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Code, Kind::Music, Kind::Meeting, Kind::Design, Kind::Game, Kind::Video];

    pub fn id(self) -> &'static str {
        match self {
            Kind::Code => "code",
            Kind::Music => "music",
            Kind::Meeting => "meeting",
            Kind::Design => "design",
            Kind::Game => "game",
            Kind::Video => "video",
        }
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.id() == id)
    }
}

/// Saved in config.json under `notice`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NoticeConfig {
    /// Off until the user turns it on.
    pub on: bool,
    /// The kinds the user turned off (ids, see `Kind::id`).
    pub off: Vec<String>,
}

impl Default for NoticeConfig {
    fn default() -> Self {
        Self { on: false, off: Vec::new() }
    }
}

impl NoticeConfig {
    pub fn allows(&self, kind: Kind) -> bool {
        !self.off.iter().any(|k| k == kind.id())
    }
}

// ---------- Which kind of app ----------

/// Code editors, IDEs and terminals.
const CODE: &[&str] = &[
    "code.exe", "code - insiders.exe", "vscodium.exe", "cursor.exe", "windsurf.exe", "zed.exe", "trae.exe", "kiro.exe",
    "positron.exe", "sublime_text.exe", "notepad++.exe", "devenv.exe", "idea64.exe", "idea.exe", "pycharm64.exe",
    "webstorm64.exe", "clion64.exe", "goland64.exe", "rider64.exe", "phpstorm64.exe", "rubymine64.exe", "datagrip64.exe",
    "rustrover64.exe", "dataspell64.exe", "studio64.exe", "fleet.exe", "eclipse.exe", "netbeans64.exe", "gvim.exe",
    "nvim-qt.exe", "neovide.exe", "emacs.exe", "runemacs.exe", "lapce.exe", "helix.exe", "windowsterminal.exe",
    "wt.exe", "openconsole.exe", "conhost.exe", "powershell.exe", "pwsh.exe", "cmd.exe", "alacritty.exe",
    "wezterm-gui.exe", "mintty.exe", "hyper.exe", "tabby.exe", "warp.exe", "kitty.exe", "github desktop.exe",
    "githubdesktop.exe", "gitkraken.exe", "fork.exe", "sourcetree.exe", "postman.exe", "insomnia.exe",
];

/// Music players.
const MUSIC: &[&str] = &[
    "spotify.exe", "applemusic.exe", "itunes.exe", "tidal.exe", "deezer.exe", "amazon music.exe", "amazonmusic.exe",
    "foobar2000.exe", "musicbee.exe", "aimp.exe", "winamp.exe", "cider.exe", "qobuz.exe", "youtube music.exe",
    "youtube music desktop app.exe", "soundcloud.exe", "audacious.exe", "dopamine.exe", "zunemusic.exe",
];

/// Video calls. A call in a browser tab cannot be told from any other tab, so browsers are not here.
/// Nor is Discord: it is the same program in a call or not.
const MEETING: &[&str] = &[
    "zoom.exe", "ms-teams.exe", "msteams.exe", "teams.exe", "ciscocollabhost.exe", "webexmta.exe", "atmgr.exe",
    "webex.exe", "skype.exe", "gotomeeting.exe", "g2mcomm.exe", "ringcentral.exe", "bluejeans.exe", "facetime.exe",
];

/// Design, drawing and 3D tools.
const DESIGN: &[&str] = &[
    "figma.exe", "figma_agent.exe", "photoshop.exe", "illustrator.exe", "indesign.exe", "afterfx.exe", "adobe premiere pro.exe",
    "xd.exe", "lightroom.exe", "lightroom classic.exe", "dimension.exe", "blender.exe", "krita.exe", "inkscape.exe",
    "affinity designer.exe", "affinity photo.exe", "affinity publisher.exe", "affinity designer 2.exe",
    "affinity photo 2.exe", "affinity publisher 2.exe", "affinity.exe", "designer.exe", "photo.exe", "canva.exe",
    "clipstudiopaint.exe", "paintdotnet.exe", "aseprite.exe", "sketchup.exe", "penpot.exe", "framer.exe", "lunacy.exe",
    "coreldrw.exe", "corelpp.exe", "procreate.exe", "rebelle.exe", "substance 3d painter.exe", "cinema 4d.exe",
];

/// Games by their own name, for the ones that do not live in a game library folder.
const GAMES: &[&str] = &[
    "minecraft.windows.exe", "minecraft.exe", "robloxplayerbeta.exe", "league of legends.exe",
    "valorant-win64-shipping.exe", "valorant.exe", "fortniteclient-win64-shipping.exe", "cs2.exe", "dota2.exe",
    "overwatch.exe", "gta5.exe", "gta5_enhanced.exe", "rocketleague.exe", "eldenring.exe", "r5apex.exe",
    "r5apex_dx12.exe", "destiny2.exe", "wow.exe", "hearthstone.exe", "diablo iv.exe", "cod.exe", "starrail.exe",
    "genshinimpact.exe", "zenlesszonezero.exe",
];

/// Game shops and launchers: picking a game is not playing one, so no cheer for these, even
/// where they live in a game folder.
const LAUNCHERS: &[&str] = &[
    "steam.exe", "steamwebhelper.exe", "epicgameslauncher.exe", "epicwebhelper.exe", "battle.net.exe",
    "galaxyclient.exe", "galaxyclient helper.exe", "riotclientservices.exe", "riotclientux.exe", "leagueclient.exe",
    "leagueclientux.exe", "eadesktop.exe", "ubisoftconnect.exe", "upc.exe", "playnite.desktopapp.exe",
    "playnite.fullscreenapp.exe", "xboxpcapp.exe", "gamebar.exe",
];

/// Folders games are installed in (lower case, with the separators around them).
const GAME_FOLDERS: &[&str] = &[
    "\\steamapps\\common\\", "\\epic games\\", "\\xboxgames\\", "\\riot games\\", "\\gog galaxy\\games\\",
    "\\gog games\\", "\\ubisoft game launcher\\games\\", "\\ea games\\", "\\windowsapps\\microsoft.minecraft",
    "\\battle.net\\", "\\games\\",
];

/// Video players. Browsers are not here: a browser playing a film cannot be told from one that is not.
const VIDEO: &[&str] = &[
    "vlc.exe", "mpv.exe", "mpvnet.exe", "mpc-hc.exe", "mpc-hc64.exe", "mpc-be.exe", "mpc-be64.exe", "potplayer.exe",
    "potplayer64.exe", "potplayermini.exe", "potplayermini64.exe", "microsoft.media.player.exe", "video.ui.exe",
    "wmplayer.exe", "kmplayer.exe", "kmplayer64x.exe", "plex.exe", "plex htpc.exe", "kodi.exe", "stremio.exe", "jellyfin.exe",
    "smplayer.exe", "gom.exe", "iina.exe",
];

/// Parts of the system that come to the front for a moment (the Start menu, search, the lock
/// screen) and the app itself. They are not a switch: whatever was in front still counts.
const PASSING: &[&str] = &[
    "hatchling-desktop.exe", "searchhost.exe", "searchapp.exe", "startmenuexperiencehost.exe", "shellexperiencehost.exe",
    "textinputhost.exe", "lockapp.exe", "applicationframehost.exe", "snippingtool.exe", "screenclippinghost.exe",
    "rundll32.exe", "consent.exe", "logonui.exe", "credentialuibroker.exe",
];

/// The program's file name as the list has it: lower case, no folder.
pub fn exe_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).trim().to_lowercase()
}

/// Whether this program coming to the front counts as a switch at all.
pub fn passing(exe: &str) -> bool {
    PASSING.contains(&exe)
}

/// The kind of app, from its program name (`exe`, lower case) and its full path (for games).
pub fn kind_of(exe: &str, path: &str) -> Option<Kind> {
    let path = path.to_lowercase().replace('/', "\\");
    if CODE.contains(&exe) || exe.starts_with("jetbrains") {
        return Some(Kind::Code);
    }
    if MUSIC.contains(&exe) {
        return Some(Kind::Music);
    }
    if MEETING.contains(&exe) {
        return Some(Kind::Meeting);
    }
    if DESIGN.contains(&exe) || exe.starts_with("gimp-") || exe == "gimp.exe" {
        return Some(Kind::Design);
    }
    if VIDEO.contains(&exe) {
        return Some(Kind::Video);
    }
    if LAUNCHERS.contains(&exe) {
        return None;
    }
    if GAMES.contains(&exe) || GAME_FOLDERS.iter().any(|f| path.contains(f)) {
        return Some(Kind::Game);
    }
    None
}

// ---------- When to react ----------

/// An app this long in front is a switch; shorter is passing by (alt tab, the taskbar).
pub const SETTLE: Duration = Duration::from_millis(1500);
/// No reaction within this long of the last one.
pub const GAP: Duration = Duration::from_secs(20);
/// The same kind of reaction not again within this long.
pub const SAME_KIND_GAP: Duration = Duration::from_secs(3 * 60);

/// What changed: the app in front settled on something new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// Its kind, when it has one the user did not turn off.
    pub kind: Option<Kind>,
    /// Show a reaction now (the rules above allow one). Being quiet in a call is not a reaction.
    pub react: bool,
}

/// Follows the app in front and decides when the mascot reacts. Keeps only the name of the
/// app in front now, in memory, to tell a switch from the same app.
#[derive(Debug, Default)]
pub struct Noticer {
    /// The app the last step was about.
    acted: Option<String>,
    /// The app in front, and since when.
    seen: Option<(String, Instant)>,
    last: Option<Instant>,
    last_of: HashMap<Kind, Instant>,
}

impl Noticer {
    /// The app in front now: its program name and kind, or `None` when nothing counts (no
    /// window, or a passing part of the system). `allowed` says which kinds the user wants.
    /// `away`: the user has not touched the keyboard or mouse for a while.
    pub fn step(&mut self, front: Option<(&str, Option<Kind>)>, allowed: impl Fn(Kind) -> bool, away: bool, now: Instant) -> Option<Step> {
        let (exe, kind) = front?;
        match &self.seen {
            Some((s, _)) if s == exe => {}
            _ => {
                self.seen = Some((exe.to_string(), now));
                return None;
            }
        }
        let since = self.seen.as_ref().map(|s| s.1).unwrap_or(now);
        if now.duration_since(since) < SETTLE || self.acted.as_deref() == Some(exe) {
            return None;
        }
        self.acted = Some(exe.to_string());
        let kind = kind.filter(|k| allowed(*k));
        let react = match kind {
            Some(k) if k != Kind::Meeting && !away => {
                let quiet_enough = self.last.is_none_or(|t| now.duration_since(t) >= GAP);
                let fresh = self.last_of.get(&k).is_none_or(|t| now.duration_since(*t) >= SAME_KIND_GAP);
                quiet_enough && fresh
            }
            _ => false,
        };
        if react {
            if let Some(k) = kind {
                self.last = Some(now);
                self.last_of.insert(k, now);
            }
        }
        Some(Step { kind, react })
    }
}

// ---------- The app in front (Windows) ----------

/// The full path of the program whose window is in front, or `None`.
#[cfg(windows)]
pub fn front_program() -> Option<String> {
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetForegroundWindow, GetWindowThreadProcessId};
    use windows::core::{BOOL, PWSTR};

    fn path_of(pid: u32) -> Option<String> {
        // SAFETY: the handle is checked and closed; the buffer outlives the call and `len` is its size.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
            let _ = CloseHandle(h);
            ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    // SAFETY: plain window calls; `pid` lives across the call.
    let (hwnd, pid) = unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32));
        (hwnd, pid)
    };
    if pid == 0 {
        return None;
    }
    let path = path_of(pid)?;
    if exe_name(&path) != "applicationframehost.exe" {
        return Some(path);
    }
    // Store apps draw inside a frame window of another program: the app is the child window
    // that belongs to some other process. Only process ids are compared, nothing is read.
    struct Find {
        frame: u32,
        found: u32,
    }
    unsafe extern "system" fn each(child: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `Find` passed below, alive for the whole enumeration.
        let find = unsafe { &mut *(data.0 as *mut Find) };
        let mut pid = 0u32;
        // SAFETY: a plain query on a window handle the system gave us.
        unsafe { GetWindowThreadProcessId(child, Some(&mut pid as *mut u32)) };
        if pid != 0 && pid != find.frame {
            find.found = pid;
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut find = Find { frame: pid, found: 0 };
    // SAFETY: `find` outlives the enumeration, which is synchronous.
    unsafe {
        let _ = EnumChildWindows(Some(hwnd), Some(each), LPARAM(&mut find as *mut Find as isize));
    }
    if find.found == 0 {
        return Some(path);
    }
    path_of(find.found)
}

#[cfg(not(windows))]
pub fn front_program() -> Option<String> {
    None
}

pub const SUPPORTED: bool = cfg!(windows);

// ---------- The app side ----------

/// What the settings window shows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeView {
    on: bool,
    /// The kinds that are on.
    kinds: Vec<&'static str>,
    supported: bool,
}

fn view(app: &AppHandle) -> NoticeView {
    let cfg = state(app).cfg.lock().map(|c| c.notice.clone()).unwrap_or_default();
    NoticeView { on: cfg.on, kinds: Kind::ALL.into_iter().filter(|k| cfg.allows(*k)).map(Kind::id).collect(), supported: SUPPORTED }
}

#[tauri::command]
pub fn notice_get(app: AppHandle) -> NoticeView {
    view(&app)
}

/// Turn the whole thing on or off, or one kind.
#[tauri::command]
pub fn notice_set(app: AppHandle, on: Option<bool>, kind: Option<String>, kind_on: Option<bool>) -> Result<NoticeView, String> {
    let st = state(&app);
    let kind_off = kind_on == Some(false);
    let now_on = {
        let mut cfg = st.cfg.lock().unwrap();
        if let Some(on) = on {
            cfg.notice.on = on;
        }
        if let (Some(kind), Some(kind_on)) = (kind, kind_on) {
            let kind = Kind::from_id(&kind).ok_or("Unknown kind of app.")?;
            cfg.notice.off.retain(|k| k != kind.id() && Kind::from_id(k).is_some());
            if !kind_on {
                cfg.notice.off.push(kind.id().to_string());
            }
        }
        cfg.notice.on
    };
    st.save();
    if !now_on || kind_off {
        // Off: the mascot is itself again at once (no longer quiet for a call).
        let _ = app.emit_to(PET, "pet:notice", json!({ "kind": null, "react": false }));
    }
    let v = view(&app);
    let _ = app.emit_to(SETTINGS, "notice:settings", &v);
    Ok(v)
}

/// Follow the app in front while Notice what I do is on, the app is open and the mascot shows.
pub fn spawn(app: &AppHandle) {
    if !SUPPORTED {
        return;
    }
    let app = app.clone();
    let _ = std::thread::Builder::new().name("notice".into()).spawn(move || {
        let mut noticer = Noticer::default();
        let mut active = false;
        loop {
            std::thread::sleep(Duration::from_millis(if active { 600 } else { 2000 }));
            let st = state(&app);
            let cfg = st.cfg.lock().map(|c| c.notice.clone()).unwrap_or_default();
            let now_active = cfg.on && access::unlocked(&app) && !st.hidden.load(Ordering::SeqCst);
            if !now_active {
                if active {
                    // Forget everything, and let the mascot be itself again.
                    noticer = Noticer::default();
                    let _ = app.emit_to(PET, "pet:notice", json!({ "kind": null, "react": false }));
                }
                active = false;
                continue;
            }
            active = true;
            // The path is only looked at here, to sort the app; it goes out of scope at once.
            let front = front_program().map(|path| {
                let exe = exe_name(&path);
                let kind = kind_of(&exe, &path);
                (exe, kind)
            });
            let front = front.filter(|(exe, _)| !passing(exe));
            let away = crate::idle::idle_seconds().is_some_and(|s| s >= 60);
            if let Some(step) = noticer.step(front.as_ref().map(|(e, k)| (e.as_str(), *k)), |k| cfg.allows(k), away, Instant::now()) {
                let _ = app.emit_to(PET, "pet:notice", json!({ "kind": step.kind.map(Kind::id), "react": step.react }));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_are_sorted_by_their_program_name() {
        let k = |path: &str| kind_of(&exe_name(path), path);
        assert_eq!(k(r"C:\Users\a\AppData\Local\Programs\Microsoft VS Code\Code.exe"), Some(Kind::Code));
        assert_eq!(k(r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.21\WindowsTerminal.exe"), Some(Kind::Code));
        assert_eq!(k(r"C:\Program Files\JetBrains\IntelliJ IDEA\bin\idea64.exe"), Some(Kind::Code));
        assert_eq!(k(r"C:\Users\a\AppData\Roaming\Spotify\Spotify.exe"), Some(Kind::Music));
        assert_eq!(k(r"C:\Users\a\AppData\Roaming\Zoom\bin\Zoom.exe"), Some(Kind::Meeting));
        assert_eq!(k(r"C:\Program Files\WindowsApps\MSTeams_24\ms-teams.exe"), Some(Kind::Meeting));
        assert_eq!(k(r"C:\Users\a\AppData\Local\Figma\app-124.0\Figma.exe"), Some(Kind::Design));
        assert_eq!(k(r"C:\Program Files\Adobe\Adobe Photoshop 2025\Photoshop.exe"), Some(Kind::Design));
        assert_eq!(k(r"C:\Program Files\GIMP 2\bin\gimp-2.10.exe"), Some(Kind::Design));
        assert_eq!(k(r"C:\Program Files\VideoLAN\VLC\vlc.exe"), Some(Kind::Video));
        // Games are told by where they live.
        assert_eq!(k(r"D:\SteamLibrary\steamapps\common\Hades II\Hades2.exe"), Some(Kind::Game));
        // A launcher is not a game, even in a game folder.
        assert_eq!(k(r"C:\Program Files (x86)\Steam\steam.exe"), None);
        assert_eq!(k(r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"), None);
        assert_eq!(k(r"C:\Riot Games\League of Legends\LeagueClient.exe"), None);
        assert_eq!(k(r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\Win64\SomeGame.exe"), Some(Kind::Game));
        assert_eq!(k(r"C:\XboxGames\Forza Horizon 5\Content\ForzaHorizon5.exe"), Some(Kind::Game));
        // Browsers, chat and the rest have no kind.
        for other in [r"C:\Program Files\Google\Chrome\Application\chrome.exe", r"C:\Users\a\AppData\Local\Discord\app-1.0\Discord.exe", r"C:\Windows\explorer.exe", r"C:\Program Files\Microsoft Office\root\Office16\WINWORD.EXE"] {
            assert_eq!(k(other), None, "{other}");
        }
    }

    #[test]
    fn the_start_menu_and_the_app_itself_are_not_a_switch() {
        assert!(passing("searchhost.exe") && passing("hatchling-desktop.exe") && passing("startmenuexperiencehost.exe"));
        assert!(!passing("explorer.exe") && !passing("code.exe"));
        assert_eq!(exe_name(r"C:\A\B\Hatchling-Desktop.EXE"), "hatchling-desktop.exe");
    }

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    #[test]
    fn a_reaction_waits_until_the_app_settles_and_comes_once() {
        let mut n = Noticer::default();
        let t0 = Instant::now();
        let all = |_k: Kind| true;
        let code = Some(("code.exe", Some(Kind::Code)));
        assert_eq!(n.step(code, all, false, t0), None, "just came to the front");
        assert_eq!(n.step(code, all, false, at(t0, 800)), None, "still settling");
        assert_eq!(n.step(code, all, false, at(t0, 1600)), Some(Step { kind: Some(Kind::Code), react: true }));
        assert_eq!(n.step(code, all, false, at(t0, 2400)), None, "the same app: no second step");
        assert_eq!(n.step(code, all, false, at(t0, 90_000)), None);
    }

    #[test]
    fn alt_tabbing_past_an_app_does_not_count() {
        let mut n = Noticer::default();
        let t0 = Instant::now();
        let all = |_k: Kind| true;
        assert_eq!(n.step(Some(("spotify.exe", Some(Kind::Music))), all, false, t0), None);
        assert_eq!(n.step(Some(("figma.exe", Some(Kind::Design))), all, false, at(t0, 600)), None);
        assert_eq!(n.step(Some(("code.exe", Some(Kind::Code))), all, false, at(t0, 1200)), None);
        let s = n.step(Some(("code.exe", Some(Kind::Code))), all, false, at(t0, 2800)).unwrap();
        assert_eq!(s.kind, Some(Kind::Code));
    }

    #[test]
    fn no_reaction_within_20_seconds_and_not_the_same_kind_for_minutes() {
        let mut n = Noticer::default();
        let t0 = Instant::now();
        let all = |_k: Kind| true;
        let settle = |n: &mut Noticer, exe: &'static str, kind: Kind, ms: u64| {
            n.step(Some((exe, Some(kind))), all, false, at(t0, ms));
            n.step(Some((exe, Some(kind))), all, false, at(t0, ms + 1600)).unwrap()
        };
        assert!(settle(&mut n, "code.exe", Kind::Code, 0).react);
        // 10 s later: too soon for anything.
        let s = settle(&mut n, "figma.exe", Kind::Design, 10_000);
        assert_eq!(s, Step { kind: Some(Kind::Design), react: false });
        // 30 s later: another kind may react.
        assert!(settle(&mut n, "spotify.exe", Kind::Music, 30_000).react);
        // A minute later, code again: the same kind waits a few minutes.
        assert!(!settle(&mut n, "code.exe", Kind::Code, 60_000).react);
        assert!(settle(&mut n, "figma.exe", Kind::Design, 90_000).react);
        assert!(settle(&mut n, "code.exe", Kind::Code, 200_000).react);
    }

    #[test]
    fn calls_make_it_quiet_without_counting_as_a_reaction() {
        let mut n = Noticer::default();
        let t0 = Instant::now();
        let all = |_k: Kind| true;
        n.step(Some(("zoom.exe", Some(Kind::Meeting))), all, false, t0);
        assert_eq!(n.step(Some(("zoom.exe", Some(Kind::Meeting))), all, false, at(t0, 1600)), Some(Step { kind: Some(Kind::Meeting), react: false }));
        // Leaving the call is a step too, so the mascot can be itself again; it may react at once.
        n.step(Some(("code.exe", Some(Kind::Code))), all, false, at(t0, 5000));
        assert_eq!(n.step(Some(("code.exe", Some(Kind::Code))), all, false, at(t0, 6600)), Some(Step { kind: Some(Kind::Code), react: true }));
        n.step(Some(("explorer.exe", None)), all, false, at(t0, 9000));
        assert_eq!(n.step(Some(("explorer.exe", None)), all, false, at(t0, 10_600)), Some(Step { kind: None, react: false }));
    }

    #[test]
    fn kinds_turned_off_and_being_away_mean_no_reaction() {
        let mut n = Noticer::default();
        let t0 = Instant::now();
        let no_music = |k: Kind| k != Kind::Music;
        n.step(Some(("spotify.exe", Some(Kind::Music))), no_music, false, t0);
        assert_eq!(n.step(Some(("spotify.exe", Some(Kind::Music))), no_music, false, at(t0, 1600)), Some(Step { kind: None, react: false }));
        let mut n = Noticer::default();
        n.step(Some(("code.exe", Some(Kind::Code))), |_| true, true, t0);
        assert_eq!(n.step(Some(("code.exe", Some(Kind::Code))), |_| true, true, at(t0, 1600)), Some(Step { kind: Some(Kind::Code), react: false }));
        // Nothing in front (or a passing part of the system): nothing changes.
        assert_eq!(n.step(None, |_| true, false, at(t0, 5000)), None);
    }

    #[test]
    fn settings_keep_only_known_kinds() {
        let mut c = NoticeConfig::default();
        assert!(!c.on, "off until the user turns it on");
        assert!(Kind::ALL.iter().all(|k| c.allows(*k)));
        c.off = vec!["music".into()];
        assert!(!c.allows(Kind::Music) && c.allows(Kind::Code));
        let read: NoticeConfig = serde_json::from_str(r#"{"on":true}"#).unwrap();
        assert!(read.on && read.off.is_empty());
    }

    #[test]
    fn every_new_command_is_refused_while_signed_out() {
        for cmd in ["notice_get", "notice_set"] {
            assert!(!crate::access::allows(false, cmd), "{cmd}");
            assert!(crate::access::allows(true, cmd), "{cmd}");
        }
    }
}
