//! Calendar peek: the mascot waves and shows the next meeting a few minutes before it starts.
//!
//! No Google sign-in (its calendar scope needs an app review). The user pastes the private
//! iCal address of a calendar instead: Google Calendar ("Secret address in iCal format"),
//! Outlook ("Publish calendar", the ICS link) or iCloud (a public calendar link). Several can be
//! added.
//!
//! These addresses are secrets: anybody with one can read the calendar. So they are kept in
//! the system keychain (Windows Credential Manager, macOS Keychain), like the sign-in session,
//! and not in config.json. They are never logged, never put in an event or an error text, and
//! the settings window is only ever sent a masked form of them.
//!
//! Every 10 minutes, and when the computer wakes up, each feed is fetched on this side (10
//! seconds, 2 MB at most, `https` only) and its events for the next 48 hours are kept. If a
//! fetch fails, the last good copy stays. The events are read in ical.rs.
//!
//! A peek goes out once for each event (also across restarts): `lead` minutes before the
//! start, as the mascot's wave and a small card. While a Focus session runs it waits for the
//! break. If the mascot is hidden, or the page does not answer, a system notification goes
//! out too. The meeting link is never sent to the page: "Join" names the event, and this side
//! opens the link it holds, after checking it again.

use crate::access::{Keychain, Vault};
use crate::clock::{self, SystemZone};
use crate::ical::{self, Event};
use crate::{PET, SETTINGS, access, state};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;

/// How early the peek comes, in minutes. The first is the default.
pub const LEADS: [u32; 4] = [1, 5, 10, 15];
pub const DEFAULT_LEAD: u32 = 5;
/// The most calendars. The keychain keeps about 2.5 KB for one item.
pub const MAX_LINKS: usize = 5;
const MAX_URL: usize = 400;
const MAX_VAULT_BYTES: usize = 2400;
const FETCH_EVERY: i64 = 600;
const RETRY_AFTER: i64 = 60;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const FETCH_SECS: u64 = 10;
/// Events are kept from an hour ago to two days ahead (a peek looks one day ahead).
const KEEP_BEHIND: i64 = 3600;
const KEEP_AHEAD: i64 = 48 * 3600;
/// The test lists what comes in the next two weeks.
const TEST_AHEAD: i64 = 14 * 86_400;
/// The page has this long to say it showed the card before the system notification goes out.
const ANSWER_WAIT: Duration = Duration::from_secs(8);

pub fn lead_ok(minutes: u32) -> bool {
    LEADS.contains(&minutes)
}

// ---------- The addresses ----------

/// What the user typed, made into the address to fetch: `https` only (`webcal://` is `https://`
/// under another name).
pub fn normalize_url(raw: &str) -> Result<String, &'static str> {
    let t = raw.trim();
    let lower = t.to_ascii_lowercase();
    let url = if let Some(rest) = lower.strip_prefix("webcal://") {
        format!("https://{}", &t[t.len() - rest.len()..])
    } else if lower.starts_with("https://") {
        t.to_string()
    } else if lower.starts_with("http://") {
        return Err("Only secure links work. The link must start with https:// or webcal://.");
    } else {
        return Err("Paste the private iCal address. It starts with https:// or webcal://.");
    };
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("That link has spaces in it. Copy it again.");
    }
    if url.len() > MAX_URL {
        return Err("That link is too long.");
    }
    let host = host_of(&url);
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') || !host.contains('.') {
        return Err("That does not look like a web address.");
    }
    // Credentials in the link are not how any calendar service does it.
    if url["https://".len()..].split(['/', '?', '#']).next().unwrap_or("").contains('@') {
        return Err("That does not look like a calendar address.");
    }
    Ok(url)
}

fn host_of(url: &str) -> String {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.split(':').next().unwrap_or("").to_ascii_lowercase()
}

/// A short name for one address that does not reveal it (16 bits of a hash).
pub fn link_id(url: &str) -> String {
    let d = Sha256::digest(url.as_bytes());
    d[..4].iter().map(|b| format!("{b:02x}")).collect()
}

/// What the settings window may see of an address: the site and a few dots.
pub fn mask(url: &str) -> String {
    format!("{}/\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}", host_of(url))
}

/// A new address added to the list, checked. Returns the address as kept.
pub fn add_link(links: &mut Vec<String>, raw: &str) -> Result<String, &'static str> {
    let url = normalize_url(raw)?;
    if links.contains(&url) {
        return Err("That calendar is already added.");
    }
    if links.len() >= MAX_LINKS {
        return Err("Five calendars is the most. Remove one first.");
    }
    let mut next = links.clone();
    next.push(url.clone());
    if pack(&next).len() > MAX_VAULT_BYTES {
        return Err("Those links are too long to keep together. Remove one first.");
    }
    *links = next;
    Ok(url)
}

fn pack(links: &[String]) -> Vec<u8> {
    serde_json::to_vec(links).unwrap_or_default()
}

pub fn load_links(vault: &dyn Vault) -> Vec<String> {
    let Some(bytes) = vault.load().ok().flatten() else { return Vec::new() };
    let list: Vec<String> = serde_json::from_slice(&bytes).unwrap_or_default();
    // Whatever is in there is read again by the same rules.
    let mut out: Vec<String> = Vec::new();
    for raw in list {
        if let Ok(u) = normalize_url(&raw) {
            if !out.contains(&u) && out.len() < MAX_LINKS {
                out.push(u);
            }
        }
    }
    out
}

pub fn save_links(vault: &dyn Vault, links: &[String]) -> Result<(), String> {
    if links.is_empty() {
        return vault.clear();
    }
    vault.save(&pack(links))
}

// ---------- Fetching ----------

const E_REACH: &str = "Could not reach the calendar. Check the link and your connection.";
const E_REFUSED: &str = "The calendar did not accept the link. Copy the private address again.";
const E_BIG: &str = "That calendar is too big (over 2 MB).";
const E_FORMAT: &str = "That link is not a calendar feed. Use the private iCal address, not the page.";

/// The text at an address. Errors are plain sentences: they never contain the address.
fn fetch(url: &str) -> Result<String, &'static str> {
    // The same TLS provider the updater installs (ring). Installing it twice does no harm.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    tauri::async_runtime::block_on(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(FETCH_SECS))
            // A few moves from one secure address to another (Outlook does that), no more.
            .redirect(reqwest::redirect::Policy::custom(|a| if a.previous().len() >= 3 || a.url().scheme() != "https" { a.stop() } else { a.follow() }))
            .user_agent(concat!("HatchlingDesktop/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| E_REACH)?;
        let mut res = client.get(url).send().await.map_err(|_| E_REACH)?;
        if !res.status().is_success() {
            return Err(if res.status().is_redirection() || matches!(res.status().as_u16(), 401 | 403 | 404 | 410) { E_REFUSED } else { E_REACH });
        }
        if res.content_length().is_some_and(|n| n > MAX_BYTES as u64) {
            return Err(E_BIG);
        }
        let mut body: Vec<u8> = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(|_| E_REACH)? {
            if body.len() + chunk.len() > MAX_BYTES {
                return Err(E_BIG);
            }
            body.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&body).into_owned();
        if !text.trim_start().starts_with("BEGIN:VCALENDAR") {
            return Err(E_FORMAT);
        }
        Ok(text)
    })
}

// ---------- The peeks ----------

/// Which events peek now. Time is passed in, so the tests set the clock.
#[derive(Debug, Default)]
pub struct Scheduler {
    /// Peeked already: the event's key and when it starts (to forget it later).
    shown: HashMap<String, i64>,
    /// Came up during Focus work: waits for a break.
    deferred: HashSet<String>,
}

impl Scheduler {
    pub fn from_shown(shown: HashMap<String, i64>) -> Self {
        Self { shown, deferred: HashSet::new() }
    }

    pub fn shown(&self) -> &HashMap<String, i64> {
        &self.shown
    }

    /// The events to peek at `now`: those that start within `lead_secs` and not yet shown. During
    /// Focus work none are shown; they are kept, and come as soon as the work ends if the
    /// event has not finished by then. All-day events never peek.
    pub fn due(&mut self, events: &[Event], now: i64, lead_secs: i64, focusing: bool) -> Vec<Event> {
        self.shown.retain(|_, start| *start > now - 2 * 86_400);
        let mut out: Vec<Event> = Vec::new();
        let mut once: HashSet<String> = HashSet::new();
        for e in events.iter().filter(|e| !e.all_day) {
            let key = e.key();
            if self.shown.contains_key(&key) || !once.insert(key.clone()) {
                continue;
            }
            let in_lead = e.start - lead_secs <= now && now < e.start;
            let queued = self.deferred.contains(&key) && now < e.end.max(e.start + 60);
            if !in_lead && !queued {
                self.deferred.remove(&key);
                continue;
            }
            if focusing {
                self.deferred.insert(key);
                continue;
            }
            self.deferred.remove(&key);
            self.shown.insert(key, e.start);
            out.push(e.clone());
        }
        out.sort_by_key(|e| e.start);
        out
    }
}

/// A peek, as the mascot's page is told. The meeting link is not in it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Peek {
    pub key: String,
    pub title: String,
    pub starts_at: i64,
    pub ends_at: i64,
    /// "2:30 PM".
    pub when: String,
    pub location: String,
    pub can_join: bool,
}

pub fn peek_of(zone: &dyn clock::Zone, e: &Event) -> Peek {
    Peek {
        key: e.key(),
        title: e.title.clone(),
        starts_at: e.start,
        ends_at: e.end,
        when: clock::clock_label(clock::to_local(zone, e.start).minute),
        location: e.location.clone(),
        can_join: e.link.is_some(),
    }
}

// ---------- State ----------

#[derive(Default)]
struct Cache {
    events: Vec<Event>,
    ok_at: Option<i64>,
    error: Option<&'static str>,
}

pub struct CalState {
    vault: Box<dyn Vault>,
    dir: PathBuf,
    links: Mutex<Vec<String>>,
    cache: Mutex<HashMap<String, Cache>>,
    sched: Mutex<Scheduler>,
    /// Gone out and not answered yet.
    pending: Mutex<Vec<Peek>>,
    /// The ones the page said it showed.
    seen: Mutex<HashSet<String>>,
    fetching: AtomicBool,
    next_fetch: AtomicI64,
}

fn cal(app: &AppHandle) -> tauri::State<'_, CalState> {
    app.state::<CalState>()
}

fn peeks_file(dir: &Path) -> PathBuf {
    dir.join("calendar-peeks.json")
}

fn load_shown(dir: &Path) -> HashMap<String, i64> {
    std::fs::read_to_string(peeks_file(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn setup(app: &AppHandle) {
    let dir = app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("hatchling-desktop"));
    let vault: Box<dyn Vault> = Box::new(Keychain::new("com.get-hatchling.desktop", if cfg!(debug_assertions) { "calendar-dev" } else { "calendar" }));
    let links = load_links(vault.as_ref());
    app.manage(CalState {
        sched: Mutex::new(Scheduler::from_shown(load_shown(&dir))),
        vault,
        dir,
        links: Mutex::new(links),
        cache: Mutex::new(HashMap::new()),
        pending: Mutex::new(Vec::new()),
        seen: Mutex::new(HashSet::new()),
        fetching: AtomicBool::new(false),
        next_fetch: AtomicI64::new(0),
    });
}

fn events_of(text: &str, from: i64, to: i64) -> Vec<Event> {
    ical::events(&ical::parse(text), from, to, &SystemZone)
}

/// Fetch every calendar now, on its own thread. Nothing happens if a round is already running.
pub fn refresh(app: &AppHandle) {
    let st = cal(app);
    if st.fetching.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let st = cal(&app);
        let links = st.links.lock().unwrap().clone();
        let mut failed = false;
        for url in &links {
            let now = clock::now();
            let id = link_id(url);
            let got = fetch(url).map(|text| {
                let mut v = events_of(&text, now - KEEP_BEHIND, now + KEEP_AHEAD);
                v.retain(|e| !e.all_day);
                v.truncate(500);
                v
            });
            let mut cache = st.cache.lock().unwrap();
            match got {
                Ok(events) => {
                    cache.insert(id, Cache { events, ok_at: Some(now), error: None });
                }
                Err(e) => {
                    // The last good copy stays.
                    failed = true;
                    cache.entry(id).or_default().error = Some(e);
                }
            }
        }
        {
            let ids: HashSet<String> = links.iter().map(|u| link_id(u)).collect();
            st.cache.lock().unwrap().retain(|id, _| ids.contains(id));
        }
        st.next_fetch.store(clock::now() + if failed { RETRY_AFTER } else { FETCH_EVERY }, Ordering::SeqCst);
        st.fetching.store(false, Ordering::SeqCst);
        changed(&app);
    });
}

/// Every event kept, once each, earliest first.
fn all_events(st: &CalState) -> Vec<Event> {
    let cache = st.cache.lock().unwrap();
    let mut v: Vec<Event> = cache.values().flat_map(|c| c.events.iter().cloned()).collect();
    v.sort_by_key(|e| e.start);
    v
}

/// The thread that keeps time for this: fetches, and peeks.
pub fn spawn(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut last_wall = clock::now();
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let now = clock::now();
            // The wall clock ran far ahead of the 5 seconds slept: the computer was asleep.
            let woke = now - last_wall > 60;
            last_wall = now;
            if !access::unlocked(&app) {
                continue;
            }
            let st = cal(&app);
            if st.links.lock().unwrap().is_empty() {
                continue;
            }
            if woke || now >= st.next_fetch.load(Ordering::SeqCst) {
                // Not again before the round is over.
                st.next_fetch.store(now + RETRY_AFTER, Ordering::SeqCst);
                refresh(&app);
            }
            peek_tick(&app, now);
        }
    });
}

fn peek_tick(app: &AppHandle, now: i64) {
    let st = cal(app);
    let lead = i64::from(state(app).cfg.lock().unwrap().calendar_lead) * 60;
    let events = all_events(&st);
    let focusing = crate::planner::focusing(app);
    let (due, shown) = {
        let mut s = st.sched.lock().unwrap();
        let due = s.due(&events, now, lead, focusing);
        let shown = if due.is_empty() { None } else { Some(s.shown().clone()) };
        (due, shown)
    };
    if let Some(shown) = shown {
        let _ = crate::reminders::write_atomic(&peeks_file(&st.dir), serde_json::to_string(&shown).unwrap_or_default().as_bytes());
    }
    for e in due {
        send(app, &e);
    }
}

fn send(app: &AppHandle, e: &Event) {
    let st = cal(app);
    let peek = peek_of(&SystemZone, e);
    {
        let mut p = st.pending.lock().unwrap();
        p.retain(|x| x.key != peek.key && x.ends_at.max(x.starts_at + 60) > clock::now());
        p.push(peek.clone());
    }
    st.seen.lock().unwrap().remove(&peek.key);
    let body = if peek.location.is_empty() { peek.when.clone() } else { format!("{} \u{b7} {}", peek.when, peek.location) };
    let hidden = state(app).hidden.load(Ordering::SeqCst);
    if hidden {
        crate::planner::notify(app, &peek.title, &body);
        crate::show_pet(app);
    }
    let _ = app.emit_to(PET, "pet:peek", &peek);
    if !hidden {
        // A backup, for when the page does not get to it (busy, or its window is gone).
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(ANSWER_WAIT);
            let st = cal(&app);
            if !st.seen.lock().unwrap().contains(&peek.key) {
                crate::planner::notify(&app, &peek.title, &body);
            }
        });
    }
}

// ---------- What the settings window is told ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkView {
    id: String,
    masked: String,
    /// "ok", "error" or "waiting" (not fetched yet).
    status: &'static str,
    error: Option<&'static str>,
    /// When it was last read well (seconds since 1970).
    checked: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarView {
    links: Vec<LinkView>,
    lead: u32,
    leads: [u32; 4],
}

fn view(app: &AppHandle) -> CalendarView {
    let st = cal(app);
    let cache = st.cache.lock().unwrap();
    let links = st
        .links
        .lock()
        .unwrap()
        .iter()
        .map(|u| {
            let id = link_id(u);
            let c = cache.get(&id);
            LinkView {
                masked: mask(u),
                status: match c {
                    None => "waiting",
                    Some(c) if c.error.is_some() => "error",
                    Some(_) => "ok",
                },
                error: c.and_then(|c| c.error),
                checked: c.and_then(|c| c.ok_at),
                id,
            }
        })
        .collect();
    CalendarView { links, lead: state(app).cfg.lock().unwrap().calendar_lead, leads: LEADS }
}

fn changed(app: &AppHandle) {
    let _ = app.emit_to(SETTINGS, "calendar:state", view(app));
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Upcoming {
    title: String,
    /// "Today 2:30 PM".
    when: String,
    can_join: bool,
}

// ---------- Commands ----------

#[tauri::command]
pub fn calendar_state(app: AppHandle) -> CalendarView {
    view(&app)
}

#[tauri::command]
pub fn calendar_add(app: AppHandle, url: String) -> Result<CalendarView, String> {
    let st = cal(&app);
    {
        let mut links = st.links.lock().unwrap();
        let mut next = links.clone();
        add_link(&mut next, &url).map_err(str::to_string)?;
        save_links(st.vault.as_ref(), &next).map_err(|_| "Could not save it in the system keychain.".to_string())?;
        *links = next;
    }
    st.next_fetch.store(0, Ordering::SeqCst);
    refresh(&app);
    changed(&app);
    Ok(view(&app))
}

#[tauri::command]
pub fn calendar_remove(app: AppHandle, id: String) -> Result<CalendarView, String> {
    let st = cal(&app);
    {
        let mut links = st.links.lock().unwrap();
        let mut next = links.clone();
        next.retain(|u| link_id(u) != id);
        save_links(st.vault.as_ref(), &next).map_err(|_| "Could not change the system keychain.".to_string())?;
        *links = next;
    }
    st.cache.lock().unwrap().remove(&id);
    changed(&app);
    Ok(view(&app))
}

/// Try an address (a new one typed in, or one already added by its id) and list the next three
/// events, without saving anything.
#[tauri::command]
pub async fn calendar_test(app: AppHandle, url: Option<String>, id: Option<String>) -> Result<Vec<Upcoming>, String> {
    let address = match (url.as_deref().map(str::trim).filter(|u| !u.is_empty()), id) {
        (Some(u), _) => normalize_url(u).map_err(str::to_string)?,
        (None, Some(id)) => cal(&app).links.lock().unwrap().iter().find(|u| link_id(u) == id).cloned().ok_or("That calendar is not in the list.")?,
        (None, None) => return Err("Paste the private iCal address first.".into()),
    };
    tauri::async_runtime::spawn_blocking(move || {
        let text = fetch(&address).map_err(str::to_string)?;
        let now = clock::now();
        let today = clock::to_local(&SystemZone, now).date;
        let list = events_of(&text, now, now + TEST_AHEAD);
        Ok(list
            .iter()
            .filter(|e| !e.all_day)
            .take(3)
            .map(|e| Upcoming { title: e.title.clone(), when: clock::when_label(clock::to_local(&SystemZone, e.start), today), can_join: e.link.is_some() })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn calendar_set_lead(app: AppHandle, minutes: u32) -> Result<(), String> {
    if !lead_ok(minutes) {
        return Err("Pick 1, 5, 10 or 15 minutes.".into());
    }
    let st = state(&app);
    st.cfg.lock().unwrap().calendar_lead = minutes;
    st.save();
    crate::broadcast_settings(&app);
    changed(&app);
    Ok(())
}

/// The page shows the card for this peek: no system notification is needed.
#[tauri::command]
pub fn calendar_seen(app: AppHandle, key: String) {
    cal(&app).seen.lock().unwrap().insert(key);
}

/// Peeks that went out and are still worth showing (the page asks when it starts).
#[tauri::command]
pub fn calendar_pending(app: AppHandle) -> Vec<Peek> {
    let now = clock::now();
    let st = cal(&app);
    let mut p = st.pending.lock().unwrap();
    p.retain(|x| x.ends_at.max(x.starts_at + 60) > now);
    p.clone()
}

/// "Join": open the meeting link of this event in the default browser. The page names the
/// event; the link is the one this side holds, and it is checked again here.
#[tauri::command]
pub fn calendar_join(app: AppHandle, key: String) -> Result<(), String> {
    let link = all_events(&cal(&app)).into_iter().find(|e| e.key() == key).and_then(|e| e.link).filter(|l| ical::is_meeting_url(l));
    let Some(link) = link else { return Err("That meeting has no link.".into()) };
    app.opener().open_url(link, None::<&str>).map_err(|_| "Could not open the link.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::tests::{europe, utc};

    fn ev(uid: &str, start: i64, mins: i64) -> Event {
        Event { uid: uid.into(), title: format!("Meeting {uid}"), start, end: start + mins * 60, all_day: false, location: String::new(), link: None }
    }

    const NOON: i64 = 1_797_000_000; // any fixed instant will do: only differences matter

    #[test]
    fn the_peek_comes_once_inside_the_lead_time() {
        let mut s = Scheduler::default();
        let start = NOON + 3600;
        let list = [ev("a", start, 30)];
        let lead = 5 * 60;
        assert!(s.due(&list, start - lead - 1, lead, false).is_empty(), "too early");
        let at = s.due(&list, start - lead, lead, false);
        assert_eq!(at.len(), 1, "exactly at the lead time");
        assert!(s.due(&list, start - lead + 5, lead, false).is_empty(), "once");
        assert!(s.due(&list, start - 1, lead, false).is_empty());
        // A peek that was not needed (it was not in the lead window) does not start late.
        let mut late = Scheduler::default();
        assert!(late.due(&list, start, lead, false).is_empty(), "the meeting has started");
        assert!(late.due(&list, start + 600, lead, false).is_empty());
    }

    #[test]
    fn the_lead_time_can_be_one_ten_or_fifteen_minutes() {
        let start = NOON + 3600;
        let list = [ev("a", start, 30)];
        for mins in [1i64, 5, 10, 15] {
            let mut s = Scheduler::default();
            assert!(s.due(&list, start - mins * 60 - 1, mins * 60, false).is_empty(), "{mins}");
            assert_eq!(s.due(&list, start - mins * 60, mins * 60, false).len(), 1, "{mins}");
        }
        assert!(lead_ok(1) && lead_ok(5) && lead_ok(10) && lead_ok(15));
        assert!(!lead_ok(0) && !lead_ok(7) && !lead_ok(60));
    }

    #[test]
    fn the_same_event_in_two_calendars_peeks_once() {
        let mut s = Scheduler::default();
        let start = NOON + 600;
        let list = [ev("a", start, 30), ev("a", start, 30), ev("b", start, 30)];
        let due = s.due(&list, NOON, 300 * 2, false);
        assert_eq!(due.iter().map(|e| e.uid.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn two_times_of_a_repeating_event_peek_one_each() {
        let mut s = Scheduler::default();
        let day1 = NOON + 600;
        let day2 = day1 + 86_400;
        let list = [ev("r", day1, 30), ev("r", day2, 30)];
        assert_eq!(s.due(&list, NOON, 600, false).len(), 1);
        assert_eq!(s.due(&list, day2 - 300, 600, false).len(), 1);
        assert!(s.due(&list, day2 - 200, 600, false).is_empty());
    }

    #[test]
    fn nothing_peeks_during_focus_work_and_it_comes_at_the_break() {
        let mut s = Scheduler::default();
        let start = NOON + 3600;
        let list = [ev("a", start, 30)];
        let lead = 300;
        // In the lead time, but working: kept.
        assert!(s.due(&list, start - 200, lead, true).is_empty());
        assert!(s.due(&list, start - 100, lead, true).is_empty());
        // The meeting began while working, and the break comes ten minutes in: it still comes.
        let at = s.due(&list, start + 600, lead, false);
        assert_eq!(at.len(), 1);
        assert!(s.due(&list, start + 700, lead, false).is_empty(), "and only once");
    }

    #[test]
    fn a_queued_peek_is_dropped_when_the_meeting_is_over() {
        let mut s = Scheduler::default();
        let start = NOON + 3600;
        let list = [ev("a", start, 30)];
        assert!(s.due(&list, start - 100, 300, true).is_empty());
        assert!(s.due(&list, start + 31 * 60, 300, false).is_empty(), "it ended at +30");
        assert!(s.shown().is_empty());
    }

    #[test]
    fn all_day_events_never_peek() {
        let mut s = Scheduler::default();
        let mut e = ev("a", NOON + 60, 1440);
        e.all_day = true;
        assert!(s.due(&[e], NOON, 300, false).is_empty());
    }

    #[test]
    fn what_was_shown_is_forgotten_after_two_days_and_survives_a_restart() {
        let mut s = Scheduler::default();
        let list = [ev("a", NOON + 60, 30)];
        assert_eq!(s.due(&list, NOON, 300, false).len(), 1);
        // The app starts again with what was saved: no second peek.
        let mut again = Scheduler::from_shown(s.shown().clone());
        assert!(again.due(&list, NOON + 10, 300, false).is_empty());
        assert!(!again.shown().is_empty());
        again.due(&[], NOON + 3 * 86_400, 300, false);
        assert!(again.shown().is_empty());
    }

    #[test]
    fn the_peek_is_told_the_time_and_not_the_link() {
        let mut e = ev("a", utc(2026, 12, 17, 13, 30), 30);
        e.link = Some("https://zoom.us/j/5?pwd=secret".into());
        e.location = "Room 4".into();
        let p = peek_of(&europe(), &e);
        assert_eq!(p.when, "2:30 PM", "UTC+1 in December");
        assert!(p.can_join);
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("zoom") && !json.contains("secret"), "{json}");
        assert!(json.contains("\"canJoin\":true"));
    }

    #[test]
    fn webcal_becomes_https_and_other_links_are_refused() {
        assert_eq!(normalize_url("webcal://p01-caldav.icloud.com/published/2/abc").unwrap(), "https://p01-caldav.icloud.com/published/2/abc");
        assert_eq!(normalize_url("  WEBCAL://Example.com/Cal.ics ").unwrap(), "https://Example.com/Cal.ics");
        assert!(normalize_url("https://calendar.google.com/calendar/ical/x%40gmail.com/private-abc/basic.ics").is_ok());
        assert!(normalize_url("http://example.com/a.ics").unwrap_err().contains("secure"));
        assert!(normalize_url("ftp://example.com/a.ics").is_err());
        assert!(normalize_url("example.com/a.ics").is_err());
        assert!(normalize_url("https://").is_err());
        assert!(normalize_url("https://localhost/a.ics").is_err(), "a real host name has a dot");
        assert!(normalize_url("https://user:pw@example.com/a.ics").is_err());
        assert!(normalize_url("https://exa mple.com/a.ics").is_err());
        assert!(normalize_url(&format!("https://example.com/{}", "a".repeat(500))).is_err());
    }

    #[test]
    fn a_masked_address_hides_the_secret() {
        let url = "https://calendar.google.com/calendar/ical/me%40gmail.com/private-9f8e7d6c5b4a/basic.ics";
        let m = mask(url);
        assert!(m.starts_with("calendar.google.com/"));
        for secret in ["private", "9f8e7d6c", "gmail", "basic"] {
            assert!(!m.contains(secret), "{m}");
        }
        let id = link_id(url);
        assert_eq!(id.len(), 8);
        assert_eq!(id, link_id(url), "the same address has the same id");
        assert_ne!(id, link_id("https://calendar.google.com/other"));
    }

    #[test]
    fn the_view_has_no_address_in_it() {
        let url = "https://calendar.google.com/calendar/ical/me%40gmail.com/private-9f8e7d6c5b4a/basic.ics";
        let v = LinkView { id: link_id(url), masked: mask(url), status: "ok", error: None, checked: Some(5) };
        let json = serde_json::to_string(&v).unwrap();
        assert!(!json.contains("private-") && !json.contains("9f8e7d6c"), "{json}");
    }

    #[test]
    fn the_list_is_limited_and_has_no_doubles() {
        let mut links = Vec::new();
        assert!(add_link(&mut links, "https://a.example.com/1.ics").is_ok());
        assert_eq!(add_link(&mut links, "webcal://a.example.com/1.ics").unwrap_err(), "That calendar is already added.");
        for n in 2..=5 {
            add_link(&mut links, &format!("https://a.example.com/{n}.ics")).unwrap();
        }
        assert!(add_link(&mut links, "https://a.example.com/6.ics").unwrap_err().contains("Five"));
        assert_eq!(links.len(), 5);
        // Five long ones do not fit in one keychain item.
        let mut long = Vec::new();
        let mut refused = false;
        for n in 0..5 {
            let url = format!("https://a.example.com/{n}/{}", "x".repeat(380));
            if add_link(&mut long, &url).is_err() {
                refused = true;
            }
        }
        assert!(refused && pack(&long).len() <= MAX_VAULT_BYTES);
    }

    struct Memory(Mutex<Option<Vec<u8>>>);

    impl Vault for Memory {
        fn load(&self) -> Result<Option<Vec<u8>>, String> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save(&self, value: &[u8]) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(value.to_vec());
            Ok(())
        }
        fn clear(&self) -> Result<(), String> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    #[test]
    fn the_addresses_go_to_the_keychain_and_come_back() {
        let vault = Memory(Mutex::new(None));
        assert!(load_links(&vault).is_empty());
        let links = vec!["https://a.example.com/1.ics".to_string(), "https://b.example.com/2.ics".to_string()];
        save_links(&vault, &links).unwrap();
        assert_eq!(load_links(&vault), links);
        // Bad entries in the keychain are dropped on the way back.
        vault.save(br#"["http://x.example.com/a","https://ok.example.com/a","nonsense"]"#).unwrap();
        assert_eq!(load_links(&vault), ["https://ok.example.com/a"]);
        vault.save(b"not json").unwrap();
        assert!(load_links(&vault).is_empty());
        // An empty list removes the item.
        save_links(&vault, &[]).unwrap();
        assert!(vault.load().unwrap().is_none());
    }

    #[test]
    fn a_feed_with_a_meeting_peeks_with_its_link_held_back() {
        // From text to peek, with the clock set: 9:00 Europe time on 17 December is 08:00 UTC.
        let text = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:x1\r\nSUMMARY:Planning\r\nDTSTART:20261217T080000Z\r\nDTEND:20261217T083000Z\r\nLOCATION:https://meet.google.com/abc-defg-hij\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let now = utc(2026, 12, 17, 7, 55);
        let list = ical::events(&ical::parse(text), now - 3600, now + 48 * 3600, &europe());
        let mut s = Scheduler::default();
        let due = s.due(&list, now, 5 * 60, false);
        assert_eq!(due.len(), 1);
        let p = peek_of(&europe(), &due[0]);
        assert_eq!((p.title.as_str(), p.when.as_str(), p.can_join), ("Planning", "9 AM", true));
        assert_eq!(due[0].link.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
    }
}
