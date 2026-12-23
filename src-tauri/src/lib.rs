//! Hatchling Desktop: a small, transparent, always-on-top window where your Hatchling mascot
//! lives at the edge of the screen, with a tray (menu bar) icon for everything else.

mod access;
mod calendar;
mod clock;
mod config;
mod daily;
#[cfg(windows)]
mod droptarget;
mod feed;
mod feeding;
mod focus;
mod nudges;
mod rounds;
mod hit;
mod hook;
mod ical;
mod workbench;
mod idle;
mod clip;
mod notice;
mod shot;
mod smtc;
mod lofi;
mod planner;
mod reminders;
mod watch;

use config::Config;
use serde::Serialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{
    AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Update, UpdaterExt};

/// The mascot naps after this long without keyboard or mouse input anywhere.
const SLEEP_AFTER_SECS: u64 = 10 * 60;
const HIDE_FOR: Duration = Duration::from_secs(60 * 60);
/// The cursor counts as "near" within this many logical pixels of the mascot.
const NEAR_PX: f64 = 120.0;
const PET: &str = "main";
const SETTINGS: &str = "settings";

/// The identifier this build runs under. The installed app keeps the one in tauri.conf.json.
/// A development build adds `.dev`, so the two never share the one-copy-at-a-time lock (a
/// development build left running would otherwise take every start of the installed app,
/// and its sign-in, for itself), nor settings, nor web view data.
fn build_identifier(configured: &str, development: bool) -> String {
    if development { format!("{configured}.dev") } else { configured.to_string() }
}

/// Moves offered in the tray, with their menu labels.
const TRAY_MOVES: &[(&str, &str)] = &[
    ("wave", "Wave"),
    ("welcome", "Say hello"),
    ("bounce", "Bounce"),
    ("celebrate", "Celebrate"),
    ("success", "Cheer"),
    ("think", "Think"),
    ("look", "Look around"),
    ("wink", "Wink"),
    ("walk", "Take a walk"),
    ("sleep", "Nap"),
    ("idle", "Rest"),
];

struct TrayItems {
    account: MenuItem<Wry>,
    signout: MenuItem<Wry>,
    stay: CheckMenuItem<Wry>,
    sound: CheckMenuItem<Wry>,
    calm: CheckMenuItem<Wry>,
    watch: CheckMenuItem<Wry>,
    autostart: CheckMenuItem<Wry>,
    hide: MenuItem<Wry>,
    update: MenuItem<Wry>,
}

struct AppState {
    cfg: Mutex<Config>,
    path: PathBuf,
    token: Arc<Mutex<String>>,
    hook_port: Mutex<Option<u16>>,
    hidden: AtomicBool,
    hide_gen: AtomicU64,
    save_gen: AtomicU64,
    tray: Mutex<Option<TrayItems>>,
    pending_update: Mutex<Option<Update>>,
    updating: AtomicBool,
    watch: Arc<watch::Shared>,
    /// The part of the settings window to show when it opens ("reminders").
    settings_section: Mutex<Option<String>>,
}

impl AppState {
    fn save(&self) {
        if let Ok(cfg) = self.cfg.lock() {
            let _ = cfg.save(&self.path);
        }
    }
    fn with_tray(&self, f: impl FnOnce(&TrayItems)) {
        if let Ok(t) = self.tray.lock() {
            if let Some(t) = t.as_ref() {
                f(t);
            }
        }
    }
}

fn state(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

/// Save soon, once moves settle (dragging and walking send many move events).
fn save_soon(app: &AppHandle) {
    let ticket = state(app).save_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(800));
        let st = state(&app);
        if st.save_gen.load(Ordering::SeqCst) == ticket {
            st.save();
        }
    });
}

fn pet(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(PET)
}

// ---------- Settings sent to the web views ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    mascot_id: Option<String>,
    sound: bool,
    calm: bool,
    stay: bool,
    wander: String,
    home: Option<(i32, i32)>,
    /// "all" or "one" (see config.rs).
    screens: String,
    /// macOS: no Dock icon (see config.rs).
    hide_dock: bool,
    /// The app runs on macOS: the page shows the Dock switch there only.
    mac: bool,
    circle: Vec<String>,
    circle_smart: bool,
    circle_uses: std::collections::BTreeMap<String, u32>,
    watch: bool,
    hook_enabled: bool,
    hook_port: Option<u16>,
    hook_token: String,
    version: String,
    config_path: String,
    feed: feeding::FeedSettings,
    /// The name on the signed-in account.
    account_name: Option<String>,
    /// The account may hide the "Made with Hatchling" tag. Only the server says so (see access.rs).
    brand: bool,
    /// The tag is hidden: the account may, and the switch is on.
    hide_tag: bool,
    /// Focus coach: the small progress ring beside the mascot shows.
    focus_ring: bool,
    /// The daily summary comes up by itself at `summary_at` ("18:00").
    summary_on: bool,
    summary_at: String,
    /// Pomodoro rounds and break nudges (see rounds.rs and nudges.rs).
    pomodoro: rounds::PomodoroConfig,
    nudges: nudges::NudgesConfig,
    /// Calendar peek: minutes before a meeting (1, 5, 10 or 15).
    calendar_lead: u32,
}

fn settings_of(app: &AppHandle) -> Settings {
    let st = state(app);
    let cfg = st.cfg.lock().map(|c| c.clone()).unwrap_or_default();
    Settings {
        mascot_id: cfg.mascot_id,
        sound: cfg.sound,
        calm: cfg.calm,
        stay: cfg.stay,
        wander: if matches!(cfg.wander.as_str(), "never" | "often") { cfg.wander.clone() } else { "sometimes".into() },
        home: cfg.home,
        screens: if cfg.screens == "one" { "one".into() } else { "all".into() },
        hide_dock: cfg.hide_dock,
        mac: cfg!(target_os = "macos"),
        circle: cfg.circle.iter().filter(|id| config::CIRCLE_ACTIONS.contains(&id.as_str())).take(7).cloned().collect(),
        circle_smart: cfg.circle_smart,
        circle_uses: cfg.circle_uses.clone(),
        watch: cfg.watch,
        hook_enabled: cfg.hook_enabled,
        hook_port: *st.hook_port.lock().unwrap(),
        hook_token: st.token.lock().map(|t| t.clone()).unwrap_or_default(),
        version: app.package_info().version.to_string(),
        config_path: st.path.display().to_string(),
        feed: feeding::settings_of(app),
        account_name: access::account_name(app),
        brand: access::brand(app),
        // The switch in config.json does nothing by itself: the signed entitlement must allow it.
        hide_tag: cfg.hide_tag && access::brand(app),
        focus_ring: cfg.focus_ring,
        summary_on: cfg.summary_on,
        summary_at: cfg.summary_at.clone(),
        pomodoro: cfg.pomodoro,
        nudges: cfg.nudges,
        calendar_lead: cfg.calendar_lead,
    }
}

fn broadcast_settings(app: &AppHandle) {
    let s = settings_of(app);
    let _ = app.emit_to(PET, "pet:settings", &s);
    let _ = app.emit_to(SETTINGS, "pet:settings", &s);
}

// ---------- Commands ----------

#[tauri::command]
fn get_settings(app: AppHandle) -> Settings {
    settings_of(&app)
}

/// Choose the mascot. `None` goes back to Gundu.
#[tauri::command]
fn set_mascot(app: AppHandle, id: Option<String>) -> Result<(), String> {
    let id = id.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    if let Some(id) = &id {
        if !config::is_mascot_id(id) {
            return Err("That does not look like a mascot id.".into());
        }
    }
    {
        let st = state(&app);
        st.cfg.lock().unwrap().mascot_id = id.clone();
        st.save();
    }
    let _ = app.emit_to(PET, "pet:mascot", json!({ "mascotId": id }));
    broadcast_settings(&app);
    Ok(())
}

/// The website asked for a mascot ("Use on Desktop", the `desktopMascotId` of `/api/desktop/me`).
/// It is switched to once. The user's own pick in the app wins after that, until the website
/// asks for a different one.
pub(crate) fn site_mascot(app: &AppHandle, field: Option<&serde_json::Value>) {
    let st = state(app);
    let id = {
        let mut cfg = st.cfg.lock().unwrap();
        let Some(id) = access::site_pick(field, cfg.desktop_mascot_applied.as_deref()) else { return };
        cfg.desktop_mascot_applied = Some(id.clone());
        let switch = cfg.mascot_id.as_deref() != Some(id.as_str());
        cfg.mascot_id = Some(id.clone());
        switch.then_some(id)
    };
    st.save();
    if let Some(id) = id {
        let _ = app.emit_to(PET, "pet:mascot", json!({ "mascotId": id }));
        broadcast_settings(app);
    }
}

/// Open a Hatchling page in the default browser. Only get-hatchling.com links are allowed.
#[tauri::command]
fn open_link(app: AppHandle, url: String) -> Result<(), String> {
    let ok = url == "https://get-hatchling.com" || url.starts_with("https://get-hatchling.com/");
    if !ok {
        return Err("Only get-hatchling.com links can be opened.".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// Hide or show the "Made with Hatchling" tag. Only for an account the server allows it for.
#[tauri::command]
fn set_hide_tag(app: AppHandle, on: bool) -> Result<(), String> {
    if !access::brand(&app) {
        return Err("This account cannot hide the tag.".into());
    }
    let st = state(&app);
    st.cfg.lock().unwrap().hide_tag = on;
    st.save();
    broadcast_settings(&app);
    Ok(())
}

/// The account changed (signed in or out, another plan): the tray and the pages follow.
pub(crate) fn account_changed(app: &AppHandle) {
    let name = access::account_name(app);
    let signed_in = access::signed_in(app);
    state(app).with_tray(|t| {
        let text = match &name {
            Some(n) => format!("Signed in as {n}"),
            None if signed_in => "Signed in".to_string(),
            None => "Sign in to Hatchling…".to_string(),
        };
        let _ = t.account.set_text(text);
        let _ = t.account.set_enabled(!signed_in);
        let _ = t.signout.set_enabled(signed_in);
    });
    if access::unlocked(app) {
        broadcast_settings(app);
    }
}

/// Replace the local hook token. Tools that used the old token stop working.
#[tauri::command]
fn new_hook_token(app: AppHandle) -> String {
    let token = config::new_token();
    let st = state(&app);
    *st.token.lock().unwrap() = token.clone();
    st.cfg.lock().unwrap().hook_token = token.clone();
    st.save();
    broadcast_settings(&app);
    token
}

/// Play a move on the mascot (tray, hook or the settings window).
#[tauri::command]
fn play_move(app: AppHandle, name: String) -> Result<(), String> {
    if !hook::MOVES.contains(&name.as_str()) {
        return Err("Unknown move.".into());
    }
    send_move(&app, &name);
    Ok(())
}

/// Turn Watch with me on or off (settings window and tray).
#[tauri::command]
fn set_watch(app: AppHandle, enabled: bool) -> bool {
    apply_watch(&app, enabled);
    // On macOS, listening needs the Screen Recording permission; ask when it is turned on.
    !enabled || watch::request_permission()
}

#[tauri::command]
fn get_watch_status(app: AppHandle) -> watch::Status {
    state(&app).watch.status.lock().map(|s| s.clone()).unwrap_or_default()
}

/// macOS: open System Settings at Screen Recording, where Watch with me's audio permission lives.
#[tauri::command]
fn open_privacy_settings(app: AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        return app
            .opener()
            .open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture", None::<&str>)
            .map_err(|e| e.to_string());
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Ok(())
    }
}

fn apply_watch(app: &AppHandle, enabled: bool) {
    let st = state(app);
    st.cfg.lock().unwrap().watch = enabled;
    st.save();
    st.watch.enabled.store(enabled, Ordering::SeqCst);
    st.with_tray(|t| {
        let _ = t.watch.set_checked(enabled);
    });
    broadcast_settings(app);
}

/// Stay here: on, the mascot never walks. Kept across restarts.
pub(crate) fn apply_stay(app: &AppHandle, on: bool) {
    let st = state(app);
    st.cfg.lock().unwrap().stay = on;
    st.save();
    st.with_tray(|t| {
        let _ = t.stay.set_checked(on);
    });
    broadcast_settings(app);
}

#[tauri::command]
fn set_stay(app: AppHandle, on: bool) {
    apply_stay(&app, on);
}

/// The actions circle: which actions are pinned, in order, and whether the most used go first.
#[tauri::command]
fn set_circle(app: AppHandle, pinned: Option<Vec<String>>, smart: Option<bool>) {
    let st = state(&app);
    {
        let mut cfg = st.cfg.lock().unwrap();
        if let Some(mut pinned) = pinned {
            pinned.retain(|id| config::CIRCLE_ACTIONS.contains(&id.as_str()));
            pinned.dedup();
            pinned.truncate(7);
            cfg.circle = pinned;
        }
        if let Some(smart) = smart {
            cfg.circle_smart = smart;
        }
    }
    st.save();
    broadcast_settings(&app);
}

/// An action of the circle was used. Counted on this computer only, to put the most used first.
#[tauri::command]
fn count_action(app: AppHandle, id: String) {
    if !config::CIRCLE_ACTIONS.contains(&id.as_str()) {
        return;
    }
    let st = state(&app);
    {
        let mut cfg = st.cfg.lock().unwrap();
        let n = cfg.circle_uses.entry(id).or_insert(0);
        *n = n.saturating_add(1);
    }
    save_soon(&app);
}

/// How much the mascot strolls: "never", "sometimes" or "often".
#[tauri::command]
fn set_wander(app: AppHandle, level: String) -> Result<(), String> {
    if !matches!(level.as_str(), "never" | "sometimes" | "often") {
        return Err("Pick never, sometimes or often.".into());
    }
    let st = state(&app);
    st.cfg.lock().unwrap().wander = level;
    st.save();
    broadcast_settings(&app);
    Ok(())
}

/// More than one screen: walks go across all of them ("all") or stay on this one ("one").
#[tauri::command]
fn set_screens(app: AppHandle, mode: String) -> Result<(), String> {
    if !matches!(mode.as_str(), "all" | "one") {
        return Err("Pick all or one.".into());
    }
    let st = state(&app);
    st.cfg.lock().unwrap().screens = mode;
    st.save();
    broadcast_settings(&app);
    Ok(())
}

/// macOS: hide the Dock icon (and the Cmd-Tab entry), or show it. Takes effect at once.
/// Elsewhere it is only saved.
#[tauri::command]
fn set_hide_dock(app: AppHandle, on: bool) {
    let st = state(&app);
    st.cfg.lock().unwrap().hide_dock = on;
    st.save();
    apply_dock(&app, on);
    broadcast_settings(&app);
}

/// macOS: Accessory (menu bar only) or Regular (Dock icon and Cmd-Tab). Nothing elsewhere.
fn apply_dock(app: &AppHandle, hide: bool) {
    #[cfg(target_os = "macos")]
    {
        let policy = if hide { tauri::ActivationPolicy::Accessory } else { tauri::ActivationPolicy::Regular };
        let _ = app.set_activation_policy(policy);
        // Back in the Dock: keep the mascot where it was (the switch may hide windows for a moment).
        if !hide && !state(app).hidden.load(Ordering::SeqCst) && access::unlocked(app) {
            if let Some(win) = pet(app) {
                let _ = win.show();
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, hide);
    }
}

/// The user put the mascot here (the corner of its box, physical pixels).
#[tauri::command]
fn set_home(app: AppHandle, x: i32, y: i32) {
    let st = state(&app);
    st.cfg.lock().unwrap().home = Some((x, y));
    st.save();
}

/// Seconds since the keyboard or mouse was last used.
#[tauri::command]
fn user_idle_seconds() -> u64 {
    idle::idle_seconds().unwrap_or(0)
}

fn send_move(app: &AppHandle, name: &str) {
    if state(app).hidden.load(Ordering::SeqCst) || !access::unlocked(app) {
        return;
    }
    let _ = app.emit_to(PET, "pet:move", name);
}

// ---------- Window placement ----------

// Positions here are the corner of the mascot's box, which is not always the corner of the
// window (see feeding.rs).

/// Bottom right of the primary screen's work area, so the mascot sits on the taskbar or Dock edge.
fn corner_position(win: &WebviewWindow) -> Option<(i32, i32)> {
    let mon = win.primary_monitor().ok().flatten().or_else(|| win.current_monitor().ok().flatten())?;
    let wa = mon.work_area();
    let (w, h) = feeding::box_size(win);
    let margin = (16.0 * mon.scale_factor()) as i32;
    Some((wa.position.x + wa.size.width as i32 - w - margin, wa.position.y + wa.size.height as i32 - h))
}

/// A saved position is used only if the mascot's centre is still on some screen.
fn position_on_screen(win: &WebviewWindow, (x, y): (i32, i32)) -> bool {
    let (w, h) = feeding::box_size(win);
    let (cx, cy) = (x + w / 2, y + h / 2);
    win.available_monitors().unwrap_or_default().iter().any(|m| {
        let wa = m.work_area();
        cx >= wa.position.x
            && cy >= wa.position.y
            && cx < wa.position.x + wa.size.width as i32
            && cy < wa.position.y + wa.size.height as i32
    })
}

pub(crate) fn place_pet(app: &AppHandle, force_corner: bool) {
    let Some(win) = pet(app) else { return };
    // Where the user put it, if they did; else where it last stood.
    let st = state(app);
    let saved = st.cfg.lock().map(|cfg| cfg.home.or(cfg.position)).unwrap_or(None);
    let pos = match saved {
        Some(p) if !force_corner && position_on_screen(&win, p) => Some(p),
        _ => corner_position(&win),
    };
    if let Some(pos) = pos {
        feeding::set_box_position(app, &win, pos);
        if force_corner {
            // Sent to the corner by the user: that is home now.
            state(app).cfg.lock().unwrap().home = Some(pos);
            state(app).save();
            broadcast_settings(app);
        }
    }
}

// ---------- Hide for an hour ----------

fn hide_for_an_hour(app: &AppHandle) {
    let st = state(app);
    let ticket = st.hide_gen.fetch_add(1, Ordering::SeqCst) + 1;
    st.hidden.store(true, Ordering::SeqCst);
    st.watch.hidden.store(true, Ordering::SeqCst);
    let _ = app.emit_to(PET, "pet:visibility", false);
    // The player belongs with the mascot: it goes too.
    lofi::open_player(app, Some(false));
    if let Some(win) = pet(app) {
        let _ = win.hide();
    }
    st.with_tray(|t| {
        let _ = t.hide.set_text("Show now");
    });
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(HIDE_FOR);
        if state(&app).hide_gen.load(Ordering::SeqCst) == ticket {
            show_pet(&app);
        }
    });
}

fn show_pet(app: &AppHandle) {
    // Not signed in on Lifetime: the sign-in window comes instead of the mascot.
    if !access::unlocked(app) {
        access::show_gate(app);
        return;
    }
    let st = state(app);
    st.hide_gen.fetch_add(1, Ordering::SeqCst);
    st.hidden.store(false, Ordering::SeqCst);
    st.watch.hidden.store(false, Ordering::SeqCst);
    if let Some(win) = pet(app) {
        let _ = win.show();
    }
    let _ = app.emit_to(PET, "pet:visibility", true);
    st.with_tray(|t| {
        let _ = t.hide.set_text("Hide for an hour");
    });
}

// ---------- Settings window ----------

pub(crate) fn open_settings(app: &AppHandle) {
    open_settings_at(app, None);
}

/// Open the settings window, at one of its parts ("reminders") if asked.
pub(crate) fn open_settings_at(app: &AppHandle, section: Option<&str>) {
    *state(app).settings_section.lock().unwrap() = section.map(str::to_string);
    if let Some(w) = app.get_webview_window(SETTINGS) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        if let Some(s) = section {
            let _ = app.emit_to(SETTINGS, "settings:section", s);
        }
        return;
    }
    let built = WebviewWindowBuilder::new(app, SETTINGS, WebviewUrl::App("settings.html".into()))
        .title("Hatchling Desktop")
        .inner_size(460.0, 720.0)
        .min_inner_size(400.0, 520.0)
        .resizable(true)
        .maximizable(false)
        .center()
        .visible(false)
        .background_color(tauri::window::Color(240, 238, 234, 255))
        .build();
    if let Ok(w) = built {
        // The page shows the window once it has drawn, so it never flashes white. This is the fallback.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            if !w.is_visible().unwrap_or(true) {
                let _ = w.show();
                let _ = w.set_focus();
            }
        });
    }
}

/// The part of the settings window to show, asked once by the page when it starts.
#[tauri::command]
fn settings_section(app: AppHandle) -> Option<String> {
    state(&app).settings_section.lock().unwrap().take()
}

// ---------- Tray ----------

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let cfg = state(app).cfg.lock().unwrap().clone();
    let autostart_on = app.autolaunch().is_enabled().unwrap_or(false);

    let moves: Vec<MenuItem<Wry>> = TRAY_MOVES
        .iter()
        .map(|(id, label)| MenuItem::with_id(app, format!("move:{id}"), *label, true, None::<&str>))
        .collect::<tauri::Result<_>>()?;
    let move_refs: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = moves.iter().map(|m| m as _).collect();
    let pick = Submenu::with_id_and_items(app, "moves", "Pick a move", true, &move_refs)?;

    let name = access::account_name(app);
    let signed_in = access::signed_in(app);
    let account_text = match &name {
        Some(n) => format!("Signed in as {n}"),
        None if signed_in => "Signed in".to_string(),
        None => "Sign in to Hatchling…".to_string(),
    };
    let account = MenuItem::with_id(app, "account", account_text, !signed_in, None::<&str>)?;
    let signout = MenuItem::with_id(app, "signout", "Sign out", signed_in, None::<&str>)?;
    let change = MenuItem::with_id(app, "change", "Change mascot…", true, None::<&str>)?;
    let sound = CheckMenuItem::with_id(app, "sound", "Sound", true, cfg.sound, None::<&str>)?;
    let calm = CheckMenuItem::with_id(app, "calm", "Calm mode", true, cfg.calm, None::<&str>)?;
    let stay = CheckMenuItem::with_id(app, "stay", "Stay here", true, cfg.stay, None::<&str>)?;
    let watch = CheckMenuItem::with_id(app, "watch", "Watch with me", true, cfg.watch, None::<&str>)?;
    let autostart = CheckMenuItem::with_id(app, "autostart", "Start at login", true, autostart_on, None::<&str>)?;
    let hide = MenuItem::with_id(app, "hide", "Hide for an hour", true, None::<&str>)?;
    let corner = MenuItem::with_id(app, "corner", "Move to the corner", true, None::<&str>)?;
    let update = MenuItem::with_id(app, "update", "Check for updates", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Hatchling", true, None::<&str>)?;
    let lofi_menu = lofi::tray_menu(app)?;
    // The player itself (moods, next track, volume, Sing along), one click from the tray.
    let lofi_player = MenuItem::with_id(app, "lofi:open", "Music player…", true, None::<&str>)?;
    let reminders_menu = planner::tray_menu(app)?;

    let menu = Menu::with_items(
        app,
        &[
            &account,
            &signout,
            &PredefinedMenuItem::separator(app)?,
            &change,
            &pick,
            &lofi_player,
            &lofi_menu,
            &reminders_menu,
            &PredefinedMenuItem::separator(app)?,
            &stay,
            &watch,
            &sound,
            &calm,
            &autostart,
            &PredefinedMenuItem::separator(app)?,
            &hide,
            &corner,
            &update,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    // macOS: with the Dock icon hidden, this menu is the only way in, so it also has what the Dock
    // and the app menu would: Settings. (Hide for an hour, Change mascot and Quit are above.)
    #[cfg(target_os = "macos")]
    {
        let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
        // After the account lines and their separator, before Change mascot.
        menu.insert(&settings, 3)?;
    }

    let mut builder = TrayIconBuilder::with_id("hatchling")
        .tooltip("Hatchling Desktop")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| on_menu(app, event.id.as_ref()));
    #[cfg(target_os = "macos")]
    {
        let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template.png"))?;
        builder = builder.icon(icon).icon_as_template(true);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
        builder = builder.icon(icon);
    }
    builder.build(app)?;

    *state(app).tray.lock().unwrap() = Some(TrayItems { account, signout, stay, sound, calm, watch, autostart, hide, update });
    Ok(())
}

fn on_menu(app: &AppHandle, id: &str) {
    let st = state(app);
    match id {
        "account" => access::show_gate(app),
        "signout" => access::sign_out(app),
        // Closed: everything in the menu but these leads to the sign-in window.
        _ if !access::unlocked(app) && !matches!(id, "quit" | "update" | "autostart") => {
            // A check item flipped itself when it was clicked: put it back.
            let cfg = st.cfg.lock().unwrap().clone();
            st.with_tray(|t| {
                let _ = t.stay.set_checked(cfg.stay);
                let _ = t.sound.set_checked(cfg.sound);
                let _ = t.calm.set_checked(cfg.calm);
                let _ = t.watch.set_checked(cfg.watch);
            });
            access::show_gate(app);
        }
        "change" | "settings" => open_settings(app),
        "watch" => {
            let mut on = false;
            st.with_tray(|t| on = t.watch.is_checked().unwrap_or(false));
            apply_watch(app, on);
            if on && !watch::request_permission() {
                // macOS: without Screen Recording it still watches and protests, but cannot hear.
                open_settings(app);
            }
        }
        "stay" => {
            let mut on = false;
            st.with_tray(|t| on = t.stay.is_checked().unwrap_or(false));
            apply_stay(app, on);
        }
        "sound" | "calm" => {
            // Check items flip themselves when clicked; read the new value.
            let mut on = false;
            st.with_tray(|t| {
                let item = if id == "sound" { &t.sound } else { &t.calm };
                on = item.is_checked().unwrap_or(false);
            });
            {
                let mut cfg = st.cfg.lock().unwrap();
                if id == "sound" {
                    cfg.sound = on
                } else {
                    cfg.calm = on
                }
            }
            st.save();
            broadcast_settings(app);
        }
        "autostart" => {
            let mut want = false;
            st.with_tray(|t| want = t.autostart.is_checked().unwrap_or(false));
            let al = app.autolaunch();
            let _ = if want { al.enable() } else { al.disable() };
            let actual = al.is_enabled().unwrap_or(false);
            st.with_tray(|t| {
                let _ = t.autostart.set_checked(actual);
            });
        }
        "hide" => {
            if st.hidden.load(Ordering::SeqCst) {
                show_pet(app)
            } else {
                hide_for_an_hour(app)
            }
        }
        "corner" => {
            show_pet(app);
            place_pet(app, true);
        }
        "update" => on_update_clicked(app),
        "quit" => {
            st.save();
            app.exit(0);
        }
        other => {
            if lofi::on_menu(app, other) || planner::on_menu(app, other) {
                return;
            }
            if let Some(m) = other.strip_prefix("move:") {
                if st.hidden.load(Ordering::SeqCst) {
                    show_pet(app);
                }
                send_move(app, m);
            }
        }
    }
}

// ---------- Updates (signed with the Tauri updater key, separate from OS code signing) ----------

// Keep the Settings button synchronized with the signed updater used by the tray.
#[tauri::command]
fn update_status(app: AppHandle) -> serde_json::Value {
    let st = state(&app);
    let available = st.pending_update.lock().unwrap().as_ref().map(|u| u.version.clone());
    json!({ "version": available, "busy": st.updating.load(Ordering::SeqCst) })
}

#[tauri::command]
fn request_update(app: AppHandle, window: WebviewWindow, version: Option<String>) -> Result<(), String> {
    if window.label() != SETTINGS {
        return Err("Open Settings to check for updates.".into());
    }
    start_update(&app, Some(version));
    Ok(())
}

fn set_update_text(app: &AppHandle, text: &str, enabled: bool) {
    let _ = app.emit_to(SETTINGS, "desktop:update", json!({
        "message": text,
        "enabled": enabled,
        "version": state(app).pending_update.lock().unwrap().as_ref().map(|u| u.version.clone()),
    }));
    state(app).with_tray(|t| {
        let _ = t.update.set_text(text);
        let _ = t.update.set_enabled(enabled);
    });
}

fn check_for_update(app: &AppHandle, by_user: bool) {
    if by_user {
        set_update_text(app, "Checking for updates…", false);
    }
    let result = tauri::async_runtime::block_on(async {
        match app.updater() {
            Ok(u) => u.check().await.map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        }
    });
    match result {
        Ok(Some(update)) => {
            let version = update.version.clone();
            let first_notice = {
                let st = state(app);
                let mut pending = st.pending_update.lock().unwrap();
                let changed = pending.as_ref().map(|previous| previous.version.as_str()) != Some(version.as_str());
                *pending = Some(update);
                changed
            };
            set_update_text(app, "Install the update and restart", true);
            if by_user || first_notice {
                planner::notify(app, "Hatchling Desktop", &format!("Version {version} is ready. Choose Install the update and restart in the tray menu."));
            }
        }
        // The answer also goes in the menu, but the menu has closed by then: say it where it is seen.
        Ok(None) if by_user => {
            flash_update_text(app, "You have the latest version");
            planner::notify(app, "Hatchling Desktop", "You have the latest version.");
        }
        Err(_) if by_user => {
            flash_update_text(app, "Could not check for updates");
            planner::notify(app, "Hatchling Desktop", "Could not check for updates. Check your connection and try again.");
        }
        _ => {}
    }
}

fn flash_update_text(app: &AppHandle, text: &str) {
    set_update_text(app, text, false);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        if state(&app).pending_update.lock().unwrap().is_none() {
            set_update_text(&app, "Check for updates", true);
        }
    });
}

fn on_update_clicked(app: &AppHandle) {
    start_update(app, None);
}

// Tray uses the current action. Settings sends the exact version the user saw.
// A check can never become an install when a background result arrives mid-click.
fn start_update(app: &AppHandle, requested: Option<Option<String>>) {
    if state(app).updating.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let st = state(&app);
        let mut slot = st.pending_update.lock().unwrap();
        if let Some(expected) = requested {
            if slot.as_ref().map(|u| u.version.as_str()) != expected.as_deref() {
                let available = slot.is_some();
                drop(slot);
                state(&app).updating.store(false, Ordering::SeqCst);
                set_update_text(&app, if available { "Install the update and restart" } else { "Check for updates" }, true);
                return;
            }
        }
        let pending = slot.take();
        drop(slot);
        match pending {
            None => check_for_update(&app, true),
            Some(update) => {
                set_update_text(&app, "Downloading the update…", false);
                let ok = tauri::async_runtime::block_on(update.download_and_install(|_, _| {}, || {})).is_ok();
                if ok {
                    state(&app).save();
                    app.restart();
                }
                *state(&app).pending_update.lock().unwrap() = Some(update);
                set_update_text(&app, "Update failed. Click to try again", true);
            }
        }
        state(&app).updating.store(false, Ordering::SeqCst);
    });
}

fn spawn_update_checks(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(90));
        loop {
            let st = state(&app);
            if !st.updating.swap(true, Ordering::SeqCst) {
                if st.pending_update.lock().unwrap().is_none() {
                    check_for_update(&app, false);
                }
                st.updating.store(false, Ordering::SeqCst);
                let _ = app.emit_to(SETTINGS, "desktop:checked", ());
            }
            std::thread::sleep(Duration::from_secs(6 * 60 * 60));
        }
    });
}

// ---------- Presence: system idle time and the cursor near the mascot ----------

/// Tell the mascot where the cursor is, about 15 times a second and only when it moved, so it
/// can look towards it wherever it is on the screen. Nothing is sent while the mascot is hidden.
fn spawn_cursor(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut last: Option<(i32, i32)> = None;
        loop {
            std::thread::sleep(Duration::from_millis(66));
            if state(&app).hidden.load(Ordering::SeqCst) || !access::unlocked(&app) {
                continue;
            }
            let Ok(c) = app.cursor_position() else { continue };
            let now = (c.x.round() as i32, c.y.round() as i32);
            if last.is_some_and(|l| (now.0 - l.0).abs() + (now.1 - l.1).abs() < 3) {
                continue;
            }
            last = Some(now);
            let _ = app.emit_to(PET, "pet:cursor", json!({ "x": now.0, "y": now.1 }));
        }
    });
}

fn spawn_presence(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut last_near = false;
        let mut last_idle = false;
        let mut last_cursor = (f64::NAN, f64::NAN);
        let mut last_sent = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(400));
            if state(&app).hidden.load(Ordering::SeqCst) || !access::unlocked(&app) {
                continue;
            }
            let Some(win) = pet(&app) else { continue };
            let idle = idle::idle_seconds().map(|s| s >= SLEEP_AFTER_SECS).unwrap_or(false);
            let (mut near, mut moved) = (false, false);
            // "Near" is measured from the mascot as it is drawn, not from its whole box.
            if let (Ok(c), Some((left, top, right, bottom)), Ok(f)) = (app.cursor_position(), hit::mascot_rect(&app, &win), win.scale_factor()) {
                let dx = (left - c.x).max(0.0).max(c.x - right);
                let dy = (top - c.y).max(0.0).max(c.y - bottom);
                near = (dx * dx + dy * dy).sqrt() <= NEAR_PX * f;
                moved = !last_cursor.0.is_nan()
                    && ((c.x - last_cursor.0).abs() + (c.y - last_cursor.1).abs()) > 2.0;
                last_cursor = (c.x, c.y);
            }
            let send = near != last_near
                || idle != last_idle
                || (near && moved && last_sent.elapsed() > Duration::from_millis(1200));
            if send {
                let _ = app.emit_to(PET, "pet:presence", json!({ "idle": idle, "near": near, "moved": moved }));
                last_sent = Instant::now();
                last_near = near;
                last_idle = idle;
            }
        }
    });
}

// ---------- Local hook ----------

fn start_hook(app: &AppHandle) {
    let st = state(app);
    let (enabled, preferred) = {
        let cfg = st.cfg.lock().unwrap();
        (cfg.hook_enabled, cfg.hook_port)
    };
    if !enabled {
        return;
    }
    let Some((server, port)) = hook::bind(preferred) else { return };
    *st.hook_port.lock().unwrap() = Some(port);
    if port != preferred {
        st.cfg.lock().unwrap().hook_port = port;
        st.save();
    }
    let token = st.token.clone();
    let app = app.clone();
    std::thread::spawn(move || {
        let version = app.package_info().version.to_string();
        let app2 = app.clone();
        hook::serve(
            server,
            port,
            token,
            move || {
                let hidden = state(&app2).hidden.load(Ordering::SeqCst);
                json!({ "ok": true, "app": "Hatchling Desktop", "version": version, "hidden": hidden, "moves": hook::MOVES })
                    .to_string()
            },
            move |m| send_move(&app, &m),
        );
    });
}

// ---------- App ----------

/// Every command a page calls passes here first. While the gate is closed only signing in
/// works (see `access::allows`), whatever a page asks for. Commands of plugins (windows,
/// events) do not pass here: the capability file limits those, and `access::spawn` hides the
/// mascot's window again if something shows it while the gate is closed.
fn gated<F>(inner: F) -> impl Fn(tauri::ipc::Invoke<Wry>) -> bool + Send + Sync + 'static
where
    F: Fn(tauri::ipc::Invoke<Wry>) -> bool + Send + Sync + 'static,
{
    move |invoke| {
        let allowed = {
            let webview = invoke.message.webview_ref();
            access::allows(access::unlocked(webview.app_handle()), invoke.message.command())
        };
        if !allowed {
            invoke.resolver.reject("Sign in to use Hatchling Desktop.");
            return true;
        }
        inner(invoke)
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut context = tauri::generate_context!();
    let identifier = build_identifier(&context.config().identifier, cfg!(debug_assertions));
    context.config_mut().identifier = identifier;
    tauri::Builder::default()
        // Must be first: a second launch shows the running mascot instead of starting another.
        // `--settings` (on the first or a second launch) opens the settings window.
        // Files named on the command line (Send to on Windows) are fed to the mascot.
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            show_pet(app);
            if !access::unlocked(app) {
                return; // the sign-in window is up; nothing else works until the gate opens
            }
            if args.iter().any(|a| a == "--settings") {
                open_settings(app);
            }
            let files = feeding::files_from_args(&args, Some(&cwd));
            if !files.is_empty() {
                feeding::feed_files(app, files, "sendto");
            } else if !args.iter().skip(1).any(|a| a.starts_with("--")) {
                // Started again with nothing to open: the Start menu, or the shortcut key that
                // Windows keeps on the Start menu entry. The mascot comes when it is called.
                feeding::call(app, true);
            }
            feeding::dev_command(app, &args);
        }))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(gated(tauri::generate_handler![
            access::access_state,
            access::access_sign_in,
            access::access_cancel,
            access::access_sign_out,
            access::access_switch,
            access::access_recheck,
            access::access_mascots,
            access::access_saved,
            hit::set_hit_mask,
            hit::drag_started,
            set_hide_tag,
            get_settings,
            update_status,
            request_update,
            set_mascot,
            open_link,
            new_hook_token,
            play_move,
            set_watch,
            set_stay,
            set_circle,
            count_action,
            feeding::feed_circle,
            clip::clip_read,
            clip::clip_recent_text,
            shot::shot_start,
            shot::shot_frame,
            shot::shot_take,
            shot::shot_cancel,
            shot::shot_open,
            shot::shot_copy,
            shot::shot_get,
            shot::shot_set,
            notice::notice_get,
            notice::notice_set,
            workbench::workbench_open,
            workbench::bench_start,
            workbench::bench_pick,
            workbench::bench_load,
            workbench::bench_preview,
            workbench::bench_save,
            workbench::bench_page,
            workbench::bench_signatures,
            workbench::bench_signature_keep,
            workbench::bench_signature_forget,
            workbench::bench_open_file,
            set_wander,
            set_screens,
            set_hide_dock,
            set_home,
            user_idle_seconds,
            get_watch_status,
            open_privacy_settings,
            feeding::feed_inspect,
            feeding::feed_make_actions,
            feeding::feed_run,
            feeding::feed_cancel,
            feeding::feed_reveal,
            feeding::feed_copy,
            feeding::feed_drag_out,
            feeding::feed_stage,
            feeding::feed_ready,
            feeding::set_feed,
            feeding::feed_pick_folder,
            feeding::feed_call_action,
            lofi::lofi_player,
            lofi::lofi_place,
            lofi::lofi_pick_save_path,
            lofi::lofi_write_wav,
            lofi::media_watch,
            lofi::media_control,
            lofi::lofi_player_open,
            settings_section,
            planner::reminders_list,
            planner::reminder_add,
            planner::reminder_update,
            planner::reminder_delete,
            planner::reminder_snooze,
            planner::reminder_done,
            planner::reminder_seen,
            planner::reminders_pending,
            planner::focus_state,
            planner::focus_do,
            planner::summary_today,
            planner::daily_music,
            planner::set_pomodoro,
            planner::set_nudge,
            planner::nudge_answer,
            planner::set_planner,
            calendar::calendar_state,
            calendar::calendar_add,
            calendar::calendar_remove,
            calendar::calendar_test,
            calendar::calendar_set_lead,
            calendar::calendar_seen,
            calendar::calendar_pending,
            calendar::calendar_join
        ]))
        .setup(|app| {
            let path = app.path().app_config_dir()?.join("config.json");
            let cfg = Config::load(&path);
            // Menu bar mode: no Dock icon unless the user turned it back on in Settings.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(if cfg.hide_dock {
                tauri::ActivationPolicy::Accessory
            } else {
                tauri::ActivationPolicy::Regular
            });
            let _ = cfg.save(&path);
            let token = Arc::new(Mutex::new(cfg.hook_token.clone()));
            let watch_shared = Arc::new(watch::Shared::default());
            watch_shared.enabled.store(cfg.watch, Ordering::SeqCst);
            app.manage(AppState {
                cfg: Mutex::new(cfg),
                path,
                token,
                hook_port: Mutex::new(None),
                hidden: AtomicBool::new(false),
                hide_gen: AtomicU64::new(0),
                save_gen: AtomicU64::new(0),
                tray: Mutex::new(None),
                pending_update: Mutex::new(None),
                updating: AtomicBool::new(false),
                watch: watch_shared.clone(),
                settings_section: Mutex::new(None),
            });

            let handle = app.handle().clone();
            // Who is signed in, from the keychain, before any window shows.
            access::init(&handle);
            app.manage(feeding::FeedState::new(&handle));
            feeding::init_window(&handle);
            place_pet(&handle, false);
            if access::unlocked(&handle) {
                if let Some(win) = pet(&handle) {
                    let _ = win.show();
                }
            } else {
                access::show_gate(&handle);
            }
            lofi::setup(&handle);
            planner::setup(&handle);
            calendar::setup(&handle);
            shot::setup(&handle);
            smtc::setup(&handle);
            notice::spawn(&handle);
            build_tray(&handle)?;
            hit::spawn(&handle);
            access::spawn(&handle);
            planner::spawn(&handle);
            calendar::spawn(&handle);
            start_hook(&handle);
            spawn_presence(&handle);
            spawn_cursor(&handle);
            spawn_update_checks(&handle);
            // A shortcut that is taken is shown in the settings window; the app still starts.
            let _ = feeding::apply_shortcut(&handle);
            feeding::spawn_drag_watch(&handle);
            let args: Vec<String> = std::env::args().collect();
            feeding::feed_files(&handle, feeding::files_from_args(&args, None), "launch");
            let watch_app = handle.clone();
            watch::spawn(watch_shared, move |out| match out {
                watch::Out::Pet(v) => {
                    let _ = watch_app.emit_to(PET, "pet:watch", v);
                }
                watch::Out::Status(s) => {
                    let _ = watch_app.emit_to(SETTINGS, "watch:status", s);
                }
            });
            if std::env::args().any(|a| a == "--settings") && access::unlocked(&handle) {
                open_settings(&handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != PET {
                return;
            }
            let app = window.app_handle();
            match event {
                WindowEvent::Moved(p) => {
                    if let (Some(st), Some(win)) = (app.try_state::<AppState>(), pet(app)) {
                        if let Ok(mut cfg) = st.cfg.lock() {
                            cfg.position = Some(feeding::window_to_box(app, &win, *p));
                        }
                        save_soon(app);
                    }
                    hit::window_moved(app);
                    lofi::pet_moved(app);
                }
                // Another screen, another scale: cut the window to shape again.
                WindowEvent::ScaleFactorChanged { .. } => {
                    if let Some(win) = pet(app) {
                        feeding::shape_window(app, &win);
                    }
                }
                // Alt+F4 on the mascot hides it for an hour, so the tray never sits there with no mascot.
                // On a Mac the mascot is the key window after every click, so a Cmd+W meant for
                // another app (a browser tab, say) would hide it with no word: there it does nothing,
                // and "Hide for an hour" stays in the menu bar menu.
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    if !cfg!(target_os = "macos") {
                        hide_for_an_hour(app);
                    }
                }
                _ => {}
            }
        })
        .build(context)
        .expect("error while running Hatchling Desktop")
        .run(|app, event| match event {
            tauri::RunEvent::Exit => feeding::on_exit(app),
            // macOS: a click on the Dock icon, or the app opened again from Applications,
            // Spotlight or Launchpad while it runs (macOS does not start a second copy, so the
            // single instance plugin never hears of it). A hidden mascot comes back. Settings
            // open too when the Dock icon is shown, or when the mascot was already out (so
            // opening the app always shows something). Signed out: the sign-in window.
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => {
                let was_hidden = state(app).hidden.load(Ordering::SeqCst) || !pet(app).is_some_and(|w| w.is_visible().unwrap_or(false));
                show_pet(app);
                if access::unlocked(app) && reopen_opens_settings(state(app).cfg.lock().map(|c| c.hide_dock).unwrap_or(true), was_hidden) {
                    open_settings(app);
                }
            }
            _ => {}
        });
}

/// macOS, the app opened again while it runs: open Settings as well as bringing the mascot?
/// With the Dock icon shown, yes (a Dock click is a click on the app). In menu bar mode only
/// when the mascot was already out, so that opening the app always shows something.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn reopen_opens_settings(hide_dock: bool, mascot_was_hidden: bool) -> bool {
    !hide_dock || !mascot_was_hidden
}

#[cfg(test)]
mod tests {
    use super::build_identifier;

    #[test]
    fn opening_the_app_again_on_a_mac_always_shows_something() {
        use super::reopen_opens_settings;
        // Dock icon shown: Settings, as for any app clicked in the Dock.
        assert!(reopen_opens_settings(false, true));
        assert!(reopen_opens_settings(false, false));
        // Menu bar mode: a hidden mascot coming back is enough...
        assert!(!reopen_opens_settings(true, true));
        // ...and with the mascot already out, Settings open.
        assert!(reopen_opens_settings(true, false));
    }

    #[test]
    fn a_development_build_never_shares_the_installed_apps_identifier() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let configured = conf["identifier"].as_str().unwrap();
        assert_eq!(configured, "com.get-hatchling.desktop");
        // The installed app keeps it: its settings, its lock and its updates stay where they are.
        assert_eq!(build_identifier(configured, false), configured);
        // A development build gets its own, so starting the installed app never reaches it.
        let dev = build_identifier(configured, true);
        assert_ne!(dev, configured);
        assert_eq!(dev, "com.get-hatchling.desktop.dev");
        // The lock is named after the identifier (tauri-plugin-single-instance: "<id>-sim").
        assert_ne!(format!("{dev}-sim"), format!("{configured}-sim"));
    }
}
