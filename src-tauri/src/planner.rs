//! Reminders, the focus coach and the daily summary: the app side.
//!
//! One thread keeps time for all three, so they work while the mascot's page is busy (a long
//! file job, a 3D load). When a reminder is due it tells the mascot's page, which brings the
//! mascot out with its card. If the mascot is hidden, or the page does not answer within a few
//! seconds, a system notification goes out too.
//!
//! Nothing here leaves the computer. Reminders are in `reminders.json`, the counters for the
//! summary in `today.json`, both in the app's data folder (see reminders.rs and daily.rs).
//! While nobody on Lifetime is signed in nothing goes off: reminders wait, and go off as missed
//! once the app is open again.

use crate::clock::{self, Local, SystemZone, Zone};
use crate::daily::{self, Count, Stats, Summary};
use crate::focus::{self, End, Timer};
use crate::nudges::{self, Kind};
use crate::reminders::{self, Firing, Reminder, Repeat};
use crate::rounds::{self, Next};
use crate::{PET, SETTINGS, access, state};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Condvar, Mutex};
use std::time::Duration;
use tauri::menu::{MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, Wry};
use tauri_plugin_notification::NotificationExt;

/// The page has this long to say it showed a reminder before the system notification goes out.
const ANSWER_WAIT: Duration = Duration::from_secs(8);

pub struct Planner {
    dir: PathBuf,
    reminders: Mutex<Vec<Reminder>>,
    /// Gone off and not answered with Done or Snooze yet.
    pending: Mutex<Vec<Firing>>,
    /// The ones the page said it showed.
    seen: Mutex<HashSet<String>>,
    timer: Mutex<Timer>,
    /// Pomodoro rounds that are going on, if any.
    plan: Mutex<Option<rounds::Plan>>,
    nudges: Mutex<nudges::Scheduler>,
    stats: Mutex<Stats>,
    /// Wakes the thread early when something changes.
    nudge: (Mutex<bool>, Condvar),
    tray: Mutex<Option<Submenu<Wry>>>,
}

fn planner(app: &AppHandle) -> tauri::State<'_, Planner> {
    app.state::<Planner>()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A Focus session is running (or paused): nothing should come up until the break.
pub fn focusing(app: &AppHandle) -> bool {
    app.try_state::<Planner>().is_some_and(|p| p.timer.lock().is_ok_and(|t| t.phase == focus::Phase::Focus))
}

fn today(zone: &dyn Zone) -> String {
    clock::date_text(clock::to_local(zone, clock::now()).date)
}

/// The 7 dates up to today.
fn week(zone: &dyn Zone) -> Vec<String> {
    let mut d = clock::to_local(zone, clock::now()).date;
    let mut out = Vec::with_capacity(7);
    for _ in 0..7 {
        out.push(clock::date_text(d));
        d = d.previous_day().unwrap_or(d);
    }
    out
}

fn new_id() -> String {
    crate::config::new_token()[..16].to_string()
}

impl Planner {
    pub fn new(dir: PathBuf) -> Self {
        let mut list = reminders::load(&dir.join("reminders.json"));
        reminders::on_load(&SystemZone, &mut list);
        Self {
            stats: Mutex::new(daily::load(&dir.join("today.json"))),
            dir,
            reminders: Mutex::new(list),
            pending: Mutex::new(Vec::new()),
            seen: Mutex::new(HashSet::new()),
            timer: Mutex::new(Timer::default()),
            plan: Mutex::new(None),
            nudges: Mutex::new(nudges::Scheduler::default()),
            nudge: (Mutex::new(false), Condvar::new()),
            tray: Mutex::new(None),
        }
    }

    fn save_reminders(&self, list: &[Reminder]) {
        let _ = reminders::save(&self.dir.join("reminders.json"), list);
    }

    fn save_stats(&self, s: &Stats) {
        let _ = daily::save(&self.dir.join("today.json"), s);
    }

    fn wake(&self) {
        let (m, c) = &self.nudge;
        *m.lock().unwrap() = true;
        c.notify_one();
    }
}

/// Count something for today's summary.
pub fn count(app: &AppHandle, what: Count) {
    let Some(p) = app.try_state::<Planner>() else { return };
    let date = today(&SystemZone);
    let mut s = p.stats.lock().unwrap();
    s.add(&date, what);
    p.save_stats(&s);
}

// ---------- What the pages are told ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReminderView {
    id: String,
    text: String,
    date: String,
    time: String,
    repeat: Repeat,
    /// When it goes off next (seconds since 1970).
    next: i64,
    /// "Today 6 PM".
    when: String,
    snoozed: bool,
    /// Went off and waits for Done or Snooze.
    waiting: bool,
}

fn view_of(zone: &dyn Zone, r: &Reminder) -> ReminderView {
    let next = reminders::next_fire(r);
    let today = clock::to_local(zone, clock::now()).date;
    ReminderView {
        id: r.id.clone(),
        text: r.text.clone(),
        date: r.date.clone(),
        time: r.time.clone(),
        repeat: r.repeat,
        next,
        when: clock::when_label(clock::to_local(zone, next), today),
        snoozed: r.snooze.is_some(),
        waiting: r.fired,
    }
}

fn list_view(app: &AppHandle) -> Vec<ReminderView> {
    let list = planner(app).reminders.lock().unwrap().clone();
    reminders::sorted(&list).iter().map(|r| view_of(&SystemZone, r)).collect()
}

/// The list changed: save it, tell the pages and the tray.
fn changed(app: &AppHandle) {
    let p = planner(app);
    {
        let list = p.reminders.lock().unwrap();
        p.save_reminders(&list);
    }
    p.wake();
    let v = list_view(app);
    let _ = app.emit_to(SETTINGS, "planner:reminders", &v);
    let _ = app.emit_to(PET, "planner:reminders", &v);
    refresh_tray(app);
}

fn forget_pending(app: &AppHandle, id: &str) {
    let p = planner(app);
    p.pending.lock().unwrap().retain(|f| f.id != id);
    p.seen.lock().unwrap().remove(id);
}

// ---------- Going off ----------

pub(crate) fn notify(app: &AppHandle, title: &str, body: &str) {
    let _ = app.notification().builder().title(title).body(body).show();
}

fn fire(app: &AppHandle, f: Firing) {
    let p = planner(app);
    p.pending.lock().unwrap().retain(|x| x.id != f.id);
    p.pending.lock().unwrap().push(f.clone());
    p.seen.lock().unwrap().remove(&f.id);
    let hidden = state(app).hidden.load(Ordering::SeqCst);
    let title = if f.missed { "Missed reminder" } else { "Reminder" };
    if hidden {
        // Hidden for an hour: the mascot comes out for this, and the system says it too.
        notify(app, title, &f.text);
        crate::show_pet(app);
    }
    let _ = app.emit_to(PET, "pet:remind", &f);
    if !hidden {
        // A backup, for when the page does not get to it (busy, or its window is gone).
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(ANSWER_WAIT);
            let p = planner(&app);
            let waiting = p.pending.lock().unwrap().iter().any(|x| x.id == f.id);
            if waiting && !p.seen.lock().unwrap().contains(&f.id) {
                notify(&app, title, &f.text);
            }
        });
    }
}

/// Only to the mascot's window. A page's `listen` hears an event sent to any window, so a copy
/// for Settings (which never used it) reached the mascot twice, and the Focus done card came
/// back once after "Not now".
fn focus_changed(app: &AppHandle, end: Option<&End>, switch: Option<&str>) {
    let t = planner(app).timer.lock().unwrap().clone();
    // switch: in rounds, what the mascot moves on to ("break", "longbreak", "work" or "finished").
    let payload = json!({ "timer": t, "end": end, "now": now_ms(), "switch": switch });
    let _ = app.emit_to(PET, "pet:focus", &payload);
}

fn focus_ended(app: &AppHandle, end: End) {
    if let End::Focus { secs, .. } = &end {
        if *secs > 0 {
            count(app, Count::Focus { secs: *secs, session: end.session() });
        }
    }
    let next = advance_rounds(app, &end);
    let hidden = state(app).hidden.load(Ordering::SeqCst);
    if hidden {
        let rounds_of = |r: u32| format!("Round {r} of {}", planner(app).timer.lock().unwrap().rounds.max(r));
        match next {
            Some(Next::Break { minutes, long }) => {
                let r = planner(app).timer.lock().unwrap().round;
                let title = if long { "Long break" } else { "Break time" };
                notify(app, title, &format!("{} done. Rest for {minutes} minutes.", rounds_of(r)));
            }
            Some(Next::Work { round, .. }) => notify(app, "Back to focus", &format!("{} starts now.", rounds_of(round))),
            Some(Next::Finished) => notify(app, "Rounds done", "All your rounds are done. Well done."),
            None if matches!(end, End::Focus { how: focus::How::Done, .. }) => notify(app, "Focus done", "Nice work. Time for a short break."),
            None => {}
        }
    }
    let switch = match next {
        Some(Next::Break { long: true, .. }) => Some("longbreak"),
        Some(Next::Break { .. }) => Some("break"),
        Some(Next::Work { .. }) => Some("work"),
        Some(Next::Finished) => Some("finished"),
        None => None,
    };
    focus_changed(app, Some(&end), switch);
}

/// In rounds, a phase that ended starts the next one. Returns what came next, or None when
/// no rounds run (or they were stopped).
fn advance_rounds(app: &AppHandle, end: &End) -> Option<Next> {
    let p = planner(app);
    // Always the timer first, then the plan (focus_do takes them in that order too).
    let mut t = p.timer.lock().unwrap();
    let mut plan = p.plan.lock().unwrap();
    let next = plan.as_mut()?.after(end);
    let now = now_ms();
    match next {
        None | Some(Next::Finished) => *plan = None,
        Some(Next::Break { minutes, long }) => {
            t.start_break(minutes, now);
            (t.round, t.rounds, t.long) = (plan.as_ref().map_or(0, |x| x.round), plan.as_ref().map_or(0, |x| x.cfg.rounds), long);
        }
        Some(Next::Work { minutes, round }) => {
            t.start(minutes, now);
            (t.round, t.rounds, t.long) = (round, plan.as_ref().map_or(0, |x| x.cfg.rounds), false);
        }
    }
    next
}

/// The thread that keeps time.
pub fn spawn(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut last_minute = -1i64;
        let mut last_date = String::new();
        loop {
            {
                let p = planner(&app);
                let (m, c) = &p.nudge;
                let mut woke = m.lock().unwrap();
                if !*woke {
                    woke = c.wait_timeout(woke, Duration::from_millis(1000)).unwrap().0;
                }
                *woke = false;
            }
            if !access::unlocked(&app) {
                continue;
            }
            let p = planner(&app);
            let zone = SystemZone;
            let now = clock::now();
            let fired = {
                let mut list = p.reminders.lock().unwrap();
                let f = reminders::tick(&zone, &mut list, now);
                if !f.is_empty() {
                    p.save_reminders(&list);
                }
                f
            };
            if !fired.is_empty() {
                for f in fired {
                    fire(&app, f);
                }
                refresh_tray(&app);
                let _ = app.emit_to(SETTINGS, "planner:reminders", list_view(&app));
            }
            let end = p.timer.lock().unwrap().tick(now_ms());
            if let Some(end) = end {
                focus_ended(&app, end);
            }
            nudge_tick(&app);
            // Once a minute: the summary. At midnight the tray's "Today" and "Tomorrow" move on.
            if now / 60 != last_minute {
                last_minute = now / 60;
                summary_tick(&app, &zone, now);
                let date = today(&zone);
                if date != last_date {
                    if !last_date.is_empty() {
                        refresh_tray(&app);
                    }
                    last_date = date;
                }
            }
        }
    });
}

/// Break nudges: ask the scheduler what is due, unless something must not be interrupted.
fn nudge_tick(app: &AppHandle) {
    let cfg = state(app).cfg.lock().unwrap().nudges;
    if ![cfg.stretch, cfg.water, cfg.eyes].iter().any(|s| s.on) {
        return;
    }
    let p = planner(app);
    let working = p.timer.lock().unwrap().phase == focus::Phase::Focus;
    let wait = working
        || state(app).hidden.load(Ordering::SeqCst)
        || crate::idle::idle_seconds().is_some_and(|s| s >= nudges::AWAY_SECS)
        || crate::idle::presenting();
    let due = p.nudges.lock().unwrap().tick(&cfg, now_ms(), wait);
    for k in due {
        let _ = app.emit_to(PET, "pet:nudge", json!({ "kind": k, "title": k.title(), "text": k.text() }));
    }
}

fn summary_tick(app: &AppHandle, zone: &dyn Zone, now: i64) {
    let st = state(app);
    let (on, at) = {
        let cfg = st.cfg.lock().unwrap();
        (cfg.summary_on, clock::parse_time(&cfg.summary_at).unwrap_or(18 * 60))
    };
    let local = clock::to_local(zone, now);
    let date = clock::date_text(local.date);
    let p = planner(app);
    let shown = p.stats.lock().unwrap().summary_shown.clone();
    let due = daily::summary_due(on, at, local.minute, &date, shown.as_deref());
    // Not while hidden: it comes up at the next minute it shows, within the hour.
    if !due || state(app).hidden.load(Ordering::SeqCst) {
        return;
    }
    {
        let mut s = p.stats.lock().unwrap();
        s.summary_shown = Some(date);
        p.save_stats(&s);
    }
    let _ = app.emit_to(PET, "pet:summary", summary(app));
}

fn summary(app: &AppHandle) -> Summary {
    let zone = SystemZone;
    planner(app).stats.lock().unwrap().summary(&today(&zone), &week(&zone))
}

// ---------- The tray ----------

/// "Reminders" in the tray: what is next, and the way to the list.
pub fn tray_menu(app: &AppHandle) -> tauri::Result<Submenu<Wry>> {
    let menu = Submenu::with_id(app, "remind", "Reminders", true)?;
    *planner(app).tray.lock().unwrap() = Some(menu.clone());
    fill_tray(app, &menu)?;
    Ok(menu)
}

fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

fn fill_tray(app: &AppHandle, menu: &Submenu<Wry>) -> tauri::Result<()> {
    while menu.remove_at(0)?.is_some() {}
    let list = list_view(app);
    if list.is_empty() {
        menu.append(&MenuItem::with_id(app, "remind:none", "No reminders yet", false, None::<&str>)?)?;
    }
    for (i, r) in list.iter().take(4).enumerate() {
        let label = if r.waiting { format!("Now: {}", short(&r.text, 40)) } else { format!("{}: {}", r.when, short(&r.text, 40)) };
        // Opens the list, where it can be changed.
        menu.append(&MenuItem::with_id(app, format!("remind:see:{i}"), label, true, None::<&str>)?)?;
    }
    if list.len() > 4 {
        menu.append(&MenuItem::with_id(app, "remind:more", format!("And {} more", list.len() - 4), false, None::<&str>)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "remind:new", "Remind me…", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "remind:all", "See all reminders…", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "remind:today", "Today so far…", true, None::<&str>)?)?;
    Ok(())
}

pub fn refresh_tray(app: &AppHandle) {
    let menu = planner(app).tray.lock().unwrap().clone();
    if let Some(menu) = menu {
        let _ = fill_tray(app, &menu);
    }
}

/// A tray item of this file was clicked. False if it was not one of ours.
pub fn on_menu(app: &AppHandle, id: &str) -> bool {
    let Some(rest) = id.strip_prefix("remind:") else { return false };
    match rest {
        "new" => open_on_mascot(app, "remind"),
        "today" => open_on_mascot(app, "summary"),
        _ => crate::open_settings_at(app, Some("reminders")),
    }
    true
}

/// Bring the mascot out and open one of its cards.
pub fn open_on_mascot(app: &AppHandle, what: &str) {
    crate::show_pet(app);
    let _ = app.emit_to(PET, "pet:open", what);
}

// ---------- Commands ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct When {
    /// In this many minutes from now.
    minutes: Option<i64>,
    /// Or on this local date, at this local time.
    date: Option<String>,
    time: Option<String>,
}

fn build(zone: &dyn Zone, id: String, text: &str, when: &When, repeat: &str, now: i64) -> Result<Reminder, String> {
    let repeat = Repeat::parse(repeat).ok_or("Pick how often it repeats.")?;
    if reminders::clean_text(text).is_empty() {
        return Err("Say what to remember.".into());
    }
    if let Some(m) = when.minutes {
        if !(1..=60 * 24 * 365).contains(&m) {
            return Err("Pick a time within the next year.".into());
        }
        if repeat == Repeat::None {
            return Ok(reminders::in_minutes(zone, id, text, m, now));
        }
        let l = clock::to_local(zone, now + m * 60);
        return Ok(reminders::at_time(zone, id, text, l, repeat, now));
    }
    let date = when.date.as_deref().and_then(clock::parse_date).ok_or("Pick a day.")?;
    let minute = when.time.as_deref().and_then(clock::parse_time).ok_or("Pick a time.")?;
    let r = reminders::at_time(zone, id, text, Local { date, minute }, repeat, now);
    if r.due <= now {
        return Err("That time has passed. Pick a later one.".into());
    }
    if r.due > now + 60 * 60 * 24 * 366 * 5 {
        return Err("Pick a time within the next five years.".into());
    }
    Ok(r)
}

#[tauri::command]
pub fn reminders_list(app: AppHandle) -> Vec<ReminderView> {
    list_view(&app)
}

#[tauri::command]
pub fn reminder_add(app: AppHandle, text: String, when: When, repeat: String) -> Result<ReminderView, String> {
    let p = planner(&app);
    let r = build(&SystemZone, new_id(), &text, &when, &repeat, clock::now())?;
    {
        let mut list = p.reminders.lock().unwrap();
        if list.len() >= reminders::MAX_COUNT {
            return Err("That is a lot of reminders. Delete a few first.".into());
        }
        list.push(r.clone());
    }
    changed(&app);
    Ok(view_of(&SystemZone, &r))
}

#[tauri::command]
pub fn reminder_update(app: AppHandle, id: String, text: String, when: When, repeat: String) -> Result<ReminderView, String> {
    let p = planner(&app);
    let mut r = build(&SystemZone, id.clone(), &text, &when, &repeat, clock::now())?;
    {
        let mut list = p.reminders.lock().unwrap();
        let Some(old) = list.iter_mut().find(|x| x.id == id) else { return Err("That reminder is gone.".into()) };
        r.created = old.created;
        *old = r.clone();
    }
    forget_pending(&app, &id);
    changed(&app);
    Ok(view_of(&SystemZone, &r))
}

#[tauri::command]
pub fn reminder_delete(app: AppHandle, id: String) {
    planner(&app).reminders.lock().unwrap().retain(|r| r.id != id);
    forget_pending(&app, &id);
    changed(&app);
}

#[tauri::command]
pub fn reminder_snooze(app: AppHandle, id: String, minutes: i64) -> Result<(), String> {
    if !(1..=24 * 60).contains(&minutes) {
        return Err("Pick a snooze of up to a day.".into());
    }
    let ok = reminders::snooze(&mut planner(&app).reminders.lock().unwrap(), &id, minutes, clock::now());
    forget_pending(&app, &id);
    changed(&app);
    if ok { Ok(()) } else { Err("That reminder is gone.".into()) }
}

#[tauri::command]
pub fn reminder_done(app: AppHandle, id: String) {
    let ok = reminders::done(&mut planner(&app).reminders.lock().unwrap(), &id);
    forget_pending(&app, &id);
    if ok {
        count(&app, Count::ReminderDone);
    }
    changed(&app);
}

/// The page shows the card for this reminder: no system notification is needed.
#[tauri::command]
pub fn reminder_seen(app: AppHandle, id: String) {
    planner(&app).seen.lock().unwrap().insert(id);
}

/// Reminders that went off and wait for an answer (the page asks when it starts).
#[tauri::command]
pub fn reminders_pending(app: AppHandle) -> Vec<Firing> {
    planner(&app).pending.lock().unwrap().clone()
}

#[tauri::command]
pub fn focus_state(app: AppHandle) -> serde_json::Value {
    json!({ "timer": planner(&app).timer.lock().unwrap().clone(), "now": now_ms() })
}

/// Focus: "start" (with minutes), "break" (with minutes), "pause", "resume", "skip" or "stop".
#[tauri::command]
pub fn focus_do(app: AppHandle, what: String, minutes: Option<u32>) -> Result<(), String> {
    let now = now_ms();
    let end = {
        let p = planner(&app);
        let mut t = p.timer.lock().unwrap();
        match what.as_str() {
            "start" => {
                let m = minutes.ok_or("Pick how long.")?;
                if !(focus::MIN_MINUTES..=focus::MAX_MINUTES).contains(&m) {
                    return Err("Pick 1 to 180 minutes.".into());
                }
                // A session that was running ends here; its time so far counts.
                *p.plan.lock().unwrap() = None;
                let before = t.stop(now);
                t.start(m, now);
                before
            }
            "rounds" => {
                // Rounds with the numbers from Settings: work, break, ... then a long break.
                let cfg = state(&app).cfg.lock().unwrap().pomodoro;
                let plan = rounds::Plan::new(cfg);
                *p.plan.lock().unwrap() = None;
                let before = t.stop(now);
                if let Next::Work { minutes, round } = plan.first() {
                    t.start(minutes, now);
                    (t.round, t.rounds) = (round, plan.cfg.rounds);
                }
                *p.plan.lock().unwrap() = Some(plan);
                before
            }
            "break" => {
                *p.plan.lock().unwrap() = None;
                let before = t.stop(now);
                t.start_break(minutes.unwrap_or(focus::BREAK_MINUTES).clamp(1, 30), now);
                before
            }
            "pause" => {
                t.pause(now);
                None
            }
            "resume" => {
                t.resume(now);
                None
            }
            "skip" => t.skip(now),
            "stop" => {
                *p.plan.lock().unwrap() = None;
                t.stop(now)
            }
            _ => return Err("Unknown focus step.".into()),
        }
    };
    match end {
        Some(e) => focus_ended(&app, e),
        None => focus_changed(&app, None, None),
    }
    planner(&app).wake();
    Ok(())
}

#[tauri::command]
pub fn summary_today(app: AppHandle) -> Summary {
    summary(&app)
}

/// Music played for `secs` seconds in `mood` (the mascot's page says so once a minute).
#[tauri::command]
pub fn daily_music(app: AppHandle, secs: u64, mood: String) {
    count(&app, Count::Music { secs, mood });
}

/// Done or Later for a nudge that was shown.
#[tauri::command]
pub fn nudge_answer(app: AppHandle, kind: Kind, what: String) -> Result<(), String> {
    let cfg = state(&app).cfg.lock().unwrap().nudges;
    let p = planner(&app);
    let mut s = p.nudges.lock().unwrap();
    match what.as_str() {
        "done" => s.done(&cfg, kind, now_ms()),
        "later" => s.later(&cfg, kind, now_ms()),
        _ => return Err("Unknown answer.".into()),
    }
    Ok(())
}

/// The numbers for rounds, each held inside its limits.
#[tauri::command]
pub fn set_pomodoro(app: AppHandle, rounds: Option<u32>, work: Option<u32>, short: Option<u32>, long: Option<u32>) -> Result<(), String> {
    let st = state(&app);
    {
        let mut cfg = st.cfg.lock().unwrap();
        let mut p = cfg.pomodoro;
        p.rounds = rounds.unwrap_or(p.rounds);
        p.work = work.unwrap_or(p.work);
        p.short = short.unwrap_or(p.short);
        p.long = long.unwrap_or(p.long);
        cfg.pomodoro = p.clamped();
    }
    st.save();
    crate::broadcast_settings(&app);
    Ok(())
}

/// A nudge's switch and interval.
#[tauri::command]
pub fn set_nudge(app: AppHandle, kind: Kind, on: Option<bool>, every: Option<u32>) -> Result<(), String> {
    let st = state(&app);
    st.cfg.lock().unwrap().nudges.set(kind, on, every);
    st.save();
    crate::broadcast_settings(&app);
    Ok(())
}

#[tauri::command]
pub fn set_planner(app: AppHandle, focus_ring: Option<bool>, summary_on: Option<bool>, summary_at: Option<String>) -> Result<(), String> {
    if let Some(at) = &summary_at {
        if clock::parse_time(at).is_none() {
            return Err("Pick a time.".into());
        }
    }
    let st = state(&app);
    {
        let mut cfg = st.cfg.lock().unwrap();
        if let Some(v) = focus_ring {
            cfg.focus_ring = v;
        }
        if let Some(v) = summary_on {
            cfg.summary_on = v;
        }
        if let Some(at) = summary_at {
            let m = clock::parse_time(&at).unwrap_or(18 * 60);
            cfg.summary_at = clock::time_text(m);
        }
    }
    st.save();
    crate::broadcast_settings(&app);
    Ok(())
}

pub fn setup(app: &AppHandle) {
    let dir = app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("hatchling-desktop"));
    app.manage(Planner::new(dir));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::tests::{europe, local, utc};

    fn at(date: &str, time: &str) -> When {
        When { minutes: None, date: Some(date.into()), time: Some(time.into()) }
    }

    #[test]
    fn the_card_is_checked_before_anything_is_kept() {
        let z = europe();
        let now = utc(2026, 12, 17, 9, 0);
        assert!(build(&z, "a".into(), "   ", &at("2026-12-17", "18:00"), "none", now).is_err(), "something to remember");
        assert!(build(&z, "a".into(), "Tea", &at("2026-12-17", "18:00"), "hourly", now).is_err());
        assert!(build(&z, "a".into(), "Tea", &at("2026-12-17", "25:00"), "none", now).is_err());
        assert_eq!(build(&z, "a".into(), "Tea", &at("2026-12-17", "8:00"), "none", now).unwrap_err(), "That time has passed. Pick a later one.");
        assert!(build(&z, "a".into(), "Tea", &When { minutes: Some(0), date: None, time: None }, "none", now).is_err());
        let ok = build(&z, "a".into(), "Tea", &at("2026-12-17", "18:00"), "none", now).unwrap();
        assert_eq!(ok.due, utc(2026, 12, 17, 17, 0));
        // A repeating one at a time already gone today starts tomorrow, with no error.
        let daily = build(&z, "a".into(), "Tea", &at("2026-12-17", "8:00"), "daily", now).unwrap();
        assert_eq!(clock::to_local(&z, daily.due), local(2026, 12, 18, 8, 0));
        let soon = build(&z, "a".into(), "Tea", &When { minutes: Some(60), date: None, time: None }, "none", now).unwrap();
        assert_eq!(soon.due, now + 3600);
    }
}
