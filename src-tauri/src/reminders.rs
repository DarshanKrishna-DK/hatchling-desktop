//! Reminders: what to remember and when, kept on this computer only.
//!
//! The list lives in `<app data dir>/reminders.json`, written whole to a temporary file and
//! then moved over the old one, so a crash never leaves half a file behind.
//!
//! Every reminder keeps the wall clock time the user picked (`date` and `time`) and the instant
//! it is next due (`due`). A repeating one works its next instant out from the wall clock each
//! time (see clock.rs), so it stays at the same time of day across daylight saving changes.
//! A one-off "in 10 minutes" keeps its exact instant.
//!
//! This file only holds the rules. The scheduler thread that fires them is in planner.rs.

use crate::clock::{self, Local, Zone};
use serde::{Deserialize, Serialize};
use std::path::Path;
use time::{Date, Weekday};

/// The longest text a reminder may have.
pub const MAX_TEXT: usize = 140;
/// The most reminders kept at once.
pub const MAX_COUNT: usize = 200;
/// A reminder that fires this late (the app was closed or the computer asleep) is marked missed.
pub const LATE_SECS: i64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    None,
    Daily,
    Weekdays,
    Weekly,
}

impl Repeat {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "none" => Some(Self::None),
            "daily" => Some(Self::Daily),
            "weekdays" => Some(Self::Weekdays),
            "weekly" => Some(Self::Weekly),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    pub id: String,
    pub text: String,
    /// The local date of the next time it is due, "2026-12-18".
    pub date: String,
    /// The local time of day, "18:00".
    pub time: String,
    #[serde(default)]
    pub repeat: Repeat,
    /// When it is next due (seconds since 1970).
    pub due: i64,
    /// Snoozed until then (a repeating reminder keeps its next `due` meanwhile).
    #[serde(default)]
    pub snooze: Option<i64>,
    /// A one-off that has fired and waits for Done or Snooze.
    #[serde(default)]
    pub fired: bool,
    #[serde(default)]
    pub created: i64,
}

/// A reminder going off.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Firing {
    pub id: String,
    pub text: String,
    pub repeat: Repeat,
    /// When it was meant to go off (seconds since 1970).
    pub at: i64,
    /// It went off late: the app was closed or the computer was asleep at the time.
    pub missed: bool,
}

/// The first date on or after `from` that the rule allows. Weekdays skip Saturday and Sunday.
pub fn first_date(repeat: Repeat, from: Date) -> Date {
    let mut d = from;
    if repeat == Repeat::Weekdays {
        while matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday) {
            d = d.next_day().unwrap_or(d);
        }
    }
    d
}

/// The next date after `d` for a repeating rule.
pub fn next_date(repeat: Repeat, d: Date) -> Option<Date> {
    match repeat {
        Repeat::None => None,
        Repeat::Daily => d.next_day(),
        Repeat::Weekdays => d.next_day().map(|n| first_date(Repeat::Weekdays, n)),
        Repeat::Weekly => d.checked_add(time::Duration::days(7)),
    }
}

fn local_of(r: &Reminder) -> Option<Local> {
    Some(Local { date: clock::parse_date(&r.date)?, minute: clock::parse_time(&r.time)? })
}

/// When the reminder goes off next: its due time, or the snooze if that comes first.
pub fn next_fire(r: &Reminder) -> i64 {
    r.snooze.map_or(r.due, |s| s.min(r.due))
}

/// A new reminder at a wall clock time. A repeating one moves on to the first time that is
/// still to come and that its rule allows.
pub fn at_time(zone: &dyn Zone, id: String, text: &str, local: Local, repeat: Repeat, now: i64) -> Reminder {
    let mut l = Local { date: first_date(repeat, local.date), minute: local.minute };
    let mut due = clock::to_utc(zone, l);
    if repeat != Repeat::None {
        let mut guard = 0;
        while due <= now && guard < 4000 {
            let Some(d) = next_date(repeat, l.date) else { break };
            l.date = d;
            due = clock::to_utc(zone, l);
            guard += 1;
        }
    }
    Reminder { id, text: clean_text(text), date: clock::date_text(l.date), time: clock::time_text(l.minute), repeat, due, snooze: None, fired: false, created: now }
}

/// A one-off reminder `minutes` from now, at that exact instant.
pub fn in_minutes(zone: &dyn Zone, id: String, text: &str, minutes: i64, now: i64) -> Reminder {
    let due = now + minutes * 60;
    let l = clock::to_local(zone, due);
    Reminder { id, text: clean_text(text), date: clock::date_text(l.date), time: clock::time_text(l.minute), repeat: Repeat::None, due, snooze: None, fired: false, created: now }
}

/// One line, no control characters, and not too long.
pub fn clean_text(text: &str) -> String {
    let one: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let squeezed = one.split_whitespace().collect::<Vec<_>>().join(" ");
    squeezed.chars().take(MAX_TEXT).collect()
}

/// A repeating reminder after it went off: on to its next time that is still to come.
fn advance(zone: &dyn Zone, r: &mut Reminder, now: i64) {
    let Some(mut l) = local_of(r) else { return };
    let mut guard = 0;
    loop {
        let Some(d) = next_date(r.repeat, l.date) else { return };
        l.date = d;
        let due = clock::to_utc(zone, l);
        guard += 1;
        if due > now || guard > 4000 {
            r.date = clock::date_text(l.date);
            r.due = due;
            return;
        }
    }
}

/// The list was just read from disk: work the next times out again from the wall clock (the
/// time zone or its rules may have changed while the app was closed). A one-off that went off
/// before and was never answered goes off again, as missed.
pub fn on_load(zone: &dyn Zone, list: &mut [Reminder]) {
    for r in list.iter_mut() {
        if r.repeat != Repeat::None {
            if let Some(l) = local_of(r) {
                r.due = clock::to_utc(zone, l);
            }
        }
        r.fired = false;
    }
}

/// Everything that goes off at `now`, and the list moved on past it. Each reminder goes off at
/// most once, however many of its times were missed.
pub fn tick(zone: &dyn Zone, list: &mut [Reminder], now: i64) -> Vec<Firing> {
    let mut out = Vec::new();
    for r in list.iter_mut() {
        if r.fired {
            continue;
        }
        let at = next_fire(r);
        if at > now {
            continue;
        }
        out.push(Firing { id: r.id.clone(), text: r.text.clone(), repeat: r.repeat, at, missed: now - at > LATE_SECS });
        r.snooze = None;
        if r.repeat == Repeat::None {
            r.fired = true;
        } else if r.due <= now {
            advance(zone, r, now);
        }
    }
    out
}

/// Snooze: go off again `minutes` from now.
pub fn snooze(list: &mut [Reminder], id: &str, minutes: i64, now: i64) -> bool {
    let Some(r) = list.iter_mut().find(|r| r.id == id) else { return false };
    let until = now + minutes * 60;
    if r.repeat == Repeat::None {
        r.due = until;
        r.fired = false;
        r.snooze = None;
    } else {
        r.snooze = Some(until);
    }
    true
}

/// Done: a one-off goes away, a repeating one waits for its next time.
pub fn done(list: &mut Vec<Reminder>, id: &str) -> bool {
    let Some(i) = list.iter().position(|r| r.id == id) else { return false };
    if list[i].repeat == Repeat::None {
        list.remove(i);
    } else {
        list[i].snooze = None;
    }
    true
}

/// The list in the order they go off: the ones waiting for an answer first, then the next one.
pub fn sorted(list: &[Reminder]) -> Vec<Reminder> {
    let mut v = list.to_vec();
    v.sort_by_key(|r| (!r.fired, next_fire(r)));
    v
}

// ---------- On disk ----------

#[derive(Serialize, Deserialize, Default)]
struct File {
    #[serde(default)]
    v: u32,
    #[serde(default)]
    reminders: Vec<Reminder>,
}

/// Write a file whole: to a temporary file next to it, flushed to the disk, then moved over the
/// old one. Readers see the old file or the new one, never a part.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

pub fn load(path: &Path) -> Vec<Reminder> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let file: File = serde_json::from_str(&text).unwrap_or_default();
    file.reminders
        .into_iter()
        .filter(|r| !r.id.is_empty() && !r.text.is_empty() && local_of(r).is_some())
        .take(MAX_COUNT)
        .collect()
}

pub fn save(path: &Path, list: &[Reminder]) -> std::io::Result<()> {
    let file = File { v: 1, reminders: list.to_vec() };
    write_atomic(path, serde_json::to_string_pretty(&file).unwrap_or_default().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::tests::{europe, local, utc};

    fn one(r: Reminder) -> Vec<Reminder> {
        vec![r]
    }

    #[test]
    fn a_one_off_goes_off_once_and_waits_for_an_answer() {
        let z = europe();
        let now = utc(2026, 12, 17, 9, 0);
        let mut list = one(at_time(&z, "a".into(), "Call mum", local(2026, 12, 17, 18, 0), Repeat::None, now));
        assert_eq!(list[0].due, utc(2026, 12, 17, 17, 0));
        assert!(tick(&z, &mut list, utc(2026, 12, 17, 16, 59)).is_empty());
        let fired = tick(&z, &mut list, utc(2026, 12, 17, 17, 0));
        assert_eq!(fired.len(), 1);
        assert!(!fired[0].missed);
        // It does not go off again while the card waits.
        assert!(tick(&z, &mut list, utc(2026, 12, 17, 17, 5)).is_empty());
        assert!(done(&mut list, "a"));
        assert!(list.is_empty());
    }

    #[test]
    fn daily_moves_to_tomorrow_at_the_same_time() {
        let z = europe();
        let now = utc(2026, 12, 17, 9, 0);
        let mut list = one(at_time(&z, "d".into(), "Water", local(2026, 12, 17, 18, 0), Repeat::Daily, now));
        let fired = tick(&z, &mut list, utc(2026, 12, 17, 17, 0));
        assert_eq!(fired.len(), 1);
        assert_eq!(list[0].date, "2026-12-18");
        assert_eq!(list[0].due, utc(2026, 12, 18, 17, 0));
        assert!(done(&mut list, "d"));
        assert_eq!(list.len(), 1, "a repeating reminder stays after Done");
    }

    #[test]
    fn a_repeating_time_already_gone_today_starts_tomorrow() {
        let z = europe();
        let now = utc(2026, 12, 17, 12, 0); // 13:00 local
        let r = at_time(&z, "d".into(), "Stretch", local(2026, 12, 17, 9, 0), Repeat::Daily, now);
        assert_eq!(r.date, "2026-12-18");
    }

    #[test]
    fn weekdays_skip_the_weekend() {
        let z = europe();
        // Friday 18 December 2026.
        let now = utc(2026, 12, 18, 7, 0);
        let mut list = one(at_time(&z, "w".into(), "Stand up", local(2026, 12, 18, 9, 30), Repeat::Weekdays, now));
        assert_eq!(list[0].date, "2026-12-18");
        tick(&z, &mut list, utc(2026, 12, 18, 8, 30));
        assert_eq!(list[0].date, "2026-12-21", "Friday goes on to Monday");
        // Made on a Saturday, it starts on Monday.
        let sat = at_time(&z, "s".into(), "Plan", local(2026, 12, 19, 9, 0), Repeat::Weekdays, utc(2026, 12, 19, 7, 0));
        assert_eq!(sat.date, "2026-12-21");
    }

    #[test]
    fn weekly_keeps_its_day() {
        let z = europe();
        let now = utc(2026, 12, 17, 7, 0);
        let mut list = one(at_time(&z, "k".into(), "Bins", local(2026, 12, 17, 19, 0), Repeat::Weekly, now));
        tick(&z, &mut list, utc(2026, 12, 17, 18, 0));
        assert_eq!(list[0].date, "2026-12-24");
    }

    #[test]
    fn daily_stays_at_nine_across_daylight_saving() {
        let z = europe();
        // Saturday 28 March, 9:00 local is 08:00 UTC. On Sunday the clocks go forward.
        let now = utc(2026, 3, 28, 6, 0);
        let mut list = one(at_time(&z, "n".into(), "Pills", local(2026, 3, 28, 9, 0), Repeat::Daily, now));
        assert_eq!(list[0].due, utc(2026, 3, 28, 8, 0));
        tick(&z, &mut list, utc(2026, 3, 28, 8, 0));
        // Sunday 9:00 local is now 07:00 UTC: one hour earlier by the world clock, same by the wall clock.
        assert_eq!(list[0].due, utc(2026, 3, 29, 7, 0));
        assert_eq!(clock::to_local(&z, list[0].due), local(2026, 3, 29, 9, 0));
        // And back in October.
        let mut autumn = one(at_time(&z, "o".into(), "Pills", local(2026, 10, 24, 9, 0), Repeat::Daily, utc(2026, 10, 24, 5, 0)));
        let at = autumn[0].due;
        tick(&z, &mut autumn, at);
        assert_eq!(clock::to_local(&z, autumn[0].due), local(2026, 10, 25, 9, 0));
        assert_eq!(autumn[0].due, utc(2026, 10, 25, 8, 0));
    }

    #[test]
    fn a_time_in_the_skipped_hour_still_goes_off() {
        let z = europe();
        let now = utc(2026, 3, 28, 6, 0);
        let mut list = one(at_time(&z, "g".into(), "Early", local(2026, 3, 28, 2, 30), Repeat::Daily, now));
        // 28 March 02:30 has gone by `now`, so the first is 29 March, when 02:30 does not exist.
        assert_eq!(list[0].date, "2026-03-29");
        assert_eq!(clock::to_local(&z, list[0].due), local(2026, 3, 29, 3, 30));
        let at = list[0].due;
        let fired = tick(&z, &mut list, at);
        assert_eq!(fired.len(), 1);
        // The day after, it is back at 02:30.
        assert_eq!(clock::to_local(&z, list[0].due), local(2026, 3, 30, 2, 30));
    }

    #[test]
    fn missed_while_closed_goes_off_once_at_the_next_start_marked_missed() {
        let z = europe();
        let made = utc(2026, 12, 14, 7, 0);
        let mut list = vec![
            at_time(&z, "once".into(), "Pay rent", local(2026, 12, 15, 10, 0), Repeat::None, made),
            at_time(&z, "day".into(), "Walk", local(2026, 12, 14, 18, 0), Repeat::Daily, made),
            at_time(&z, "later".into(), "Party", local(2026, 12, 20, 20, 0), Repeat::None, made),
        ];
        // Written to disk, the app closed for days, then started again.
        let dir = std::env::temp_dir().join(format!("hatchling-reminders-{}", crate::config::new_token()));
        let path = dir.join("reminders.json");
        save(&path, &list).unwrap();
        list = load(&path);
        on_load(&z, &mut list);
        let start = utc(2026, 12, 17, 8, 0);
        let fired = tick(&z, &mut list, start);
        let ids: Vec<&str> = fired.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["once", "day"], "each missed one once; the future one waits");
        assert!(fired.iter().all(|f| f.missed));
        let day = list.iter().find(|r| r.id == "day").unwrap();
        assert_eq!(day.date, "2026-12-17", "the daily one is back on track, later today");
        assert!(tick(&z, &mut list, start + 60).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_one_off_shown_but_not_answered_comes_back_after_a_restart() {
        let z = europe();
        let mut list = one(at_time(&z, "a".into(), "Call", local(2026, 12, 17, 18, 0), Repeat::None, utc(2026, 12, 17, 9, 0)));
        let at = list[0].due;
        assert_eq!(tick(&z, &mut list, at).len(), 1);
        on_load(&z, &mut list);
        let again = tick(&z, &mut list, utc(2026, 12, 17, 19, 0));
        assert_eq!(again.len(), 1);
        assert!(again[0].missed);
    }

    #[test]
    fn snooze_a_one_off_and_a_repeating_one() {
        let z = europe();
        let at = utc(2026, 12, 17, 17, 0);
        let mut list = vec![
            at_time(&z, "a".into(), "Tea", local(2026, 12, 17, 18, 0), Repeat::None, at - 3600),
            at_time(&z, "b".into(), "Walk", local(2026, 12, 17, 18, 0), Repeat::Daily, at - 3600),
        ];
        assert_eq!(tick(&z, &mut list, at).len(), 2);
        assert!(snooze(&mut list, "a", 15, at));
        assert!(snooze(&mut list, "b", 5, at));
        assert!(!snooze(&mut list, "nope", 5, at));
        // Nothing for four minutes; the daily one at five, the one-off at fifteen.
        assert!(tick(&z, &mut list, at + 4 * 60).is_empty());
        let five = tick(&z, &mut list, at + 5 * 60);
        assert_eq!(five.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["b"]);
        assert!(!five[0].missed);
        let b = list.iter().find(|r| r.id == "b").unwrap();
        assert_eq!(b.date, "2026-12-18", "a snooze does not change the next day");
        let fifteen = tick(&z, &mut list, at + 15 * 60);
        assert_eq!(fifteen.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["a"]);
        // A snooze of an hour.
        assert!(snooze(&mut list, "a", 60, at + 15 * 60));
        assert!(tick(&z, &mut list, at + 74 * 60).is_empty());
        assert_eq!(tick(&z, &mut list, at + 75 * 60).len(), 1);
    }

    #[test]
    fn in_ten_minutes_is_exact() {
        let z = europe();
        let now = utc(2026, 12, 17, 9, 0) + 37;
        let r = in_minutes(&z, "t".into(), "Oven", 10, now);
        assert_eq!(r.due, now + 600);
        assert_eq!(r.time, "10:10");
    }

    #[test]
    fn text_is_one_short_line() {
        assert_eq!(clean_text("  Call\n mum \t now "), "Call mum now");
        assert_eq!(clean_text(&"x".repeat(500)).chars().count(), MAX_TEXT);
    }

    #[test]
    fn the_file_is_written_whole_and_read_back() {
        let z = europe();
        let dir = std::env::temp_dir().join(format!("hatchling-reminders-{}", crate::config::new_token()));
        let path = dir.join("reminders.json");
        let list = vec![at_time(&z, "a".into(), "Tea", local(2026, 12, 17, 18, 0), Repeat::Weekly, utc(2026, 12, 17, 9, 0))];
        save(&path, &list).unwrap();
        assert!(!path.with_extension("tmp").exists(), "no temporary file is left behind");
        assert_eq!(load(&path), list);
        // A broken file is an empty list, not a crash.
        std::fs::write(&path, "{ not json").unwrap();
        assert!(load(&path).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
