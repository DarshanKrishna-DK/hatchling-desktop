//! A small iCalendar reader for Calendar peek (see calendar.rs).
//!
//! It reads the events (VEVENT) of an `.ics` feed and works out the ones that start inside a
//! window of time. It handles:
//! - start and end as UTC (`Z`), with a TZID (IANA names, and the Windows names Outlook writes)
//!   or floating (the computer's own zone), and all-day dates;
//! - simple repeating rules: DAILY, WEEKLY (with BYDAY), MONTHLY and YEARLY, with INTERVAL,
//!   COUNT and UNTIL. A weekly rule counts its weeks from Monday. Other rules are read as one
//!   event;
//! - EXDATE, a cancelled event, and a changed or cancelled single time (RECURRENCE-ID);
//! - the meeting link (Zoom, Google Meet, Teams) in the place, the link or the description;
//! - a declined invitation, when the calendar's name is the user's own address (Google's feeds
//!   are named that way) so that the attendee can be told.
//!
//! A repeating event keeps the wall clock time of its zone, so a 9 AM meeting stays at 9 AM
//! across a daylight saving change. The wall clock sums live in clock.rs.
//!
//! No network and no file access here: text in, events out. The tests use made-up clocks.

use crate::clock::{self, Local, Zone};
use std::collections::{HashMap, HashSet};
use time::{Date, Duration, Month};

/// The longest title or place kept.
pub const MAX_TEXT: usize = 140;
/// The most events read from one feed.
const MAX_EVENTS: usize = 5000;
/// Safety stop for walking a repeating rule from its start.
const MAX_STEPS: u32 = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub uid: String,
    pub title: String,
    /// When it starts and ends (seconds since 1970).
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    /// The place as text. A bare link is not a place, so it is left out here.
    pub location: String,
    /// A Zoom, Meet or Teams link, if the event has one.
    pub link: Option<String>,
}

impl Event {
    /// Names this one time of this event, also across feeds that both list it.
    pub fn key(&self) -> String {
        format!("{}|{}", self.uid, self.start)
    }
}

// ---------- Reading lines ----------

#[derive(Debug, Clone)]
struct Prop {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

impl Prop {
    fn param(&self, key: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

/// What was read from a feed: its events (as lines) and the calendar's name.
#[derive(Debug, Default)]
pub struct Calendar {
    events: Vec<Vec<Prop>>,
    name: Option<String>,
}

impl Calendar {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

/// Lines folded onto the next one (a line that starts with a space or a tab) are joined.
fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        if let Some(rest) = line.strip_prefix([' ', '\t']) {
            if let Some(last) = out.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        if !line.is_empty() {
            out.push(line.to_string());
        }
    }
    out
}

/// Split at the characters in `seps` that are not inside double quotes.
fn split_quoted(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut quoted, mut from) = (false, 0);
    for (i, c) in s.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if c == sep && !quoted {
            out.push(&s[from..i]);
            from = i + c.len_utf8();
        }
    }
    out.push(&s[from..]);
    out
}

fn parse_line(line: &str) -> Option<Prop> {
    // The first colon outside quotes ends the name and its parameters.
    let mut quoted = false;
    let colon = line.char_indices().find(|&(_, c)| {
        if c == '"' {
            quoted = !quoted;
        }
        c == ':' && !quoted
    })?;
    let (head, value) = (&line[..colon.0], &line[colon.0 + 1..]);
    let mut parts = split_quoted(head, ';').into_iter();
    let name = parts.next()?.trim().to_ascii_uppercase();
    if name.is_empty() {
        return None;
    }
    let params = parts
        .filter_map(|p| {
            let (k, v) = p.split_once('=')?;
            Some((k.trim().to_ascii_uppercase(), v.trim().trim_matches('"').to_string()))
        })
        .collect();
    Some(Prop { name, params, value: value.to_string() })
}

/// TEXT values: `\n` is a line break, and `\,` `\;` `\\` are the plain character.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(o) => out.push(o),
            None => {}
        }
    }
    out
}

/// Read the text of a feed. Anything that is not an event is left out.
pub fn parse(text: &str) -> Calendar {
    let mut cal = Calendar::default();
    let mut cur: Option<Vec<Prop>> = None;
    // Inside something else (an alarm, a time zone): its lines are not the event's.
    let mut nested = 0u32;
    for line in unfold(text) {
        let Some(p) = parse_line(&line) else { continue };
        let word = p.value.trim().to_ascii_uppercase();
        match p.name.as_str() {
            "BEGIN" => {
                if nested == 0 && cur.is_none() && word == "VEVENT" {
                    cur = Some(Vec::new());
                } else if nested == 0 && cur.is_none() && word == "VCALENDAR" {
                } else {
                    nested += 1;
                }
            }
            "END" => {
                if nested > 0 {
                    nested -= 1;
                } else if word == "VEVENT" {
                    if let Some(e) = cur.take() {
                        if cal.events.len() < MAX_EVENTS {
                            cal.events.push(e);
                        }
                    }
                }
            }
            _ if nested == 0 => match cur.as_mut() {
                Some(e) => e.push(p),
                None if p.name == "X-WR-CALNAME" => cal.name = Some(unescape(&p.value).trim().to_string()),
                None => {}
            },
            _ => {}
        }
    }
    cal
}

fn get<'a>(props: &'a [Prop], name: &str) -> Option<&'a Prop> {
    props.iter().find(|p| p.name == name)
}

fn text_of(props: &[Prop], name: &str) -> String {
    get(props, name).map(|p| unescape(&p.value)).unwrap_or_default()
}

// ---------- Times and zones ----------

/// A zone from the time zone database that comes with the app (it does not depend on the
/// computer having one: Windows has none).
struct Tz(jiff::tz::TimeZone);

impl Zone for Tz {
    fn offset_at(&self, utc: i64) -> i64 {
        jiff::Timestamp::from_second(utc).map(|t| self.0.to_offset(t).seconds() as i64).unwrap_or(0)
    }
}

enum Z<'a> {
    Utc,
    Named(Tz),
    /// No zone given: the computer's own.
    Floating(&'a dyn Zone),
}

impl Zone for Z<'_> {
    fn offset_at(&self, utc: i64) -> i64 {
        match self {
            Z::Utc => 0,
            Z::Named(t) => t.offset_at(utc),
            Z::Floating(f) => f.offset_at(utc),
        }
    }
}

/// The names Outlook writes (Windows zone names) and the zone they mean.
const WINDOWS_ZONES: [(&str, &str); 52] = [
    ("UTC", "UTC"),
    ("GMT Standard Time", "Europe/London"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Romance Standard Time", "Europe/Paris"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("E. Europe Standard Time", "Europe/Chisinau"),
    ("FLE Standard Time", "Europe/Kyiv"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("Eastern Standard Time", "America/New_York"),
    ("Central Standard Time", "America/Chicago"),
    ("Mountain Standard Time", "America/Denver"),
    ("US Mountain Standard Time", "America/Phoenix"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("Atlantic Standard Time", "America/Halifax"),
    ("Canada Central Standard Time", "America/Regina"),
    ("Newfoundland Standard Time", "America/St_Johns"),
    ("Mexico Standard Time", "America/Mexico_City"),
    ("SA Pacific Standard Time", "America/Bogota"),
    ("E. South America Standard Time", "America/Sao_Paulo"),
    ("Argentina Standard Time", "America/Buenos_Aires"),
    ("India Standard Time", "Asia/Kolkata"),
    ("Sri Lanka Standard Time", "Asia/Colombo"),
    ("Nepal Standard Time", "Asia/Kathmandu"),
    ("Pakistan Standard Time", "Asia/Karachi"),
    ("Bangladesh Standard Time", "Asia/Dhaka"),
    ("China Standard Time", "Asia/Shanghai"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("Taipei Standard Time", "Asia/Taipei"),
    ("SE Asia Standard Time", "Asia/Bangkok"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("Arab Standard Time", "Asia/Riyadh"),
    ("Israel Standard Time", "Asia/Jerusalem"),
    ("Egypt Standard Time", "Africa/Cairo"),
    ("South Africa Standard Time", "Africa/Johannesburg"),
    ("W. Central Africa Standard Time", "Africa/Lagos"),
    ("E. Africa Standard Time", "Africa/Nairobi"),
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("E. Australia Standard Time", "Australia/Brisbane"),
    ("Cen. Australia Standard Time", "Australia/Adelaide"),
    ("W. Australia Standard Time", "Australia/Perth"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
    ("Tasmania Standard Time", "Australia/Hobart"),
    ("Pacific Standard Time (Mexico)", "America/Tijuana"),
    ("Central America Standard Time", "America/Guatemala"),
];

fn named_zone(tzid: &str) -> Option<Tz> {
    let id = tzid.trim().trim_matches('"');
    let id = WINDOWS_ZONES.iter().find(|(w, _)| w.eq_ignore_ascii_case(id)).map_or(id, |(_, i)| *i);
    if let Ok(z) = jiff::tz::TimeZone::get(id) {
        return Some(Tz(z));
    }
    // Some programs put a path in front: "/mozilla.org/20050126_1/Europe/London".
    let parts: Vec<&str> = id.split('/').filter(|p| !p.is_empty()).collect();
    for n in [2, 1] {
        if parts.len() > n {
            let tail = parts[parts.len() - n..].join("/");
            if let Ok(z) = jiff::tz::TimeZone::get(&tail) {
                return Some(Tz(z));
            }
        }
    }
    None
}

/// "20261217T143000Z", "20261217T143000" or "20261217".
struct Stamp {
    date: Date,
    minute: u16,
    all_day: bool,
    utc: bool,
}

fn read_stamp(value: &str) -> Option<Stamp> {
    let v = value.trim();
    if v.len() < 8 || !v.is_char_boundary(8) {
        return None;
    }
    let num = |a: usize, b: usize| v.get(a..b)?.parse::<u32>().ok();
    let date = Date::from_calendar_date(num(0, 4)? as i32, Month::try_from(num(4, 6)? as u8).ok()?, num(6, 8)? as u8).ok()?;
    if v.len() == 8 {
        return Some(Stamp { date, minute: 0, all_day: true, utc: false });
    }
    if v.as_bytes().get(8) != Some(&b'T') || v.len() < 13 {
        return None;
    }
    let (h, m) = (num(9, 11)?, num(11, 13)?);
    if h > 23 || m > 59 {
        return None;
    }
    Some(Stamp { date, minute: (h * 60 + m) as u16, all_day: false, utc: v.ends_with('Z') })
}

fn zone_of<'a>(stamp: &Stamp, p: &Prop, floating: &'a dyn Zone) -> Z<'a> {
    if stamp.utc {
        return Z::Utc;
    }
    match p.param("TZID").and_then(named_zone) {
        Some(t) => Z::Named(t),
        None => Z::Floating(floating),
    }
}

fn instant(stamp: &Stamp, zone: &dyn Zone) -> i64 {
    clock::to_utc(zone, Local { date: stamp.date, minute: stamp.minute })
}

/// "PT1H30M", "P1D", "P2W".
fn read_duration(v: &str) -> Option<i64> {
    let v = v.trim();
    let (neg, v) = match v.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, v.strip_prefix('+').unwrap_or(v)),
    };
    let mut rest = v.strip_prefix('P')?;
    let (mut total, mut num, mut time_part) = (0i64, String::new(), false);
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            'T' => time_part = true,
            '0'..='9' => num.push(c),
            'W' | 'D' | 'H' | 'M' | 'S' => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                total += n * match (c, time_part) {
                    ('W', _) => 604_800,
                    ('D', _) => 86_400,
                    ('H', true) => 3600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
            }
            _ => return None,
        }
    }
    Some(if neg { -total } else { total })
}

// ---------- Repeating rules ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

struct Rule {
    freq: Freq,
    interval: i64,
    /// Weekly: the days of the week, counted from Monday (0 to 6).
    days: Vec<i64>,
    count: Option<u32>,
    until: Option<i64>,
}

fn weekday_number(code: &str) -> Option<i64> {
    // "MO", or with a number in front ("1MO", "-1FR"), which a weekly rule does not use.
    let letters: String = code.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|d| d.eq_ignore_ascii_case(&letters)).map(|i| i as i64)
}

fn read_rule(value: &str, start: &Stamp, zone: &dyn Zone) -> Option<Rule> {
    let mut freq = None;
    let (mut interval, mut count, mut until) = (1i64, None, None);
    let mut days: Vec<i64> = Vec::new();
    for part in value.split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = match v.trim().to_ascii_uppercase().as_str() {
                    "DAILY" => Some(Freq::Daily),
                    "WEEKLY" => Some(Freq::Weekly),
                    "MONTHLY" => Some(Freq::Monthly),
                    "YEARLY" => Some(Freq::Yearly),
                    _ => None,
                }
            }
            "INTERVAL" => interval = v.trim().parse::<i64>().ok().filter(|n| (1..=1000).contains(n))?,
            "COUNT" => count = Some(v.trim().parse::<u32>().ok()?),
            "UNTIL" => {
                let s = read_stamp(v)?;
                until = Some(if s.utc {
                    instant(&s, &Z::Utc)
                } else {
                    // A date or a wall clock time: to the end of that minute, in the event's zone.
                    instant(&s, zone) + if s.all_day { 86_399 } else { 59 }
                });
            }
            "BYDAY" => days = v.split(',').filter_map(weekday_number).collect(),
            _ => {}
        }
    }
    if days.is_empty() {
        days.push(start.date.weekday().number_days_from_monday() as i64);
    }
    days.sort_unstable();
    days.dedup();
    Some(Rule { freq: freq?, interval, days, count, until })
}

/// The dates of the `k`th round of a rule (a day, a week, a month or a year), in order.
/// A date that does not exist (30 February) is left out.
fn round(rule: &Rule, start: Date, k: u32) -> Option<Vec<Date>> {
    let step = k as i64 * rule.interval;
    match rule.freq {
        Freq::Daily => Some(vec![start.checked_add(Duration::days(step))?]),
        Freq::Weekly => {
            let monday = start.checked_sub(Duration::days(start.weekday().number_days_from_monday() as i64))?;
            let mut out = Vec::new();
            for d in &rule.days {
                let date = monday.checked_add(Duration::days(step * 7 + d))?;
                if date >= start {
                    out.push(date);
                }
            }
            Some(out)
        }
        Freq::Monthly | Freq::Yearly => {
            let months = if rule.freq == Freq::Yearly { step * 12 } else { step };
            let total = start.month() as i64 - 1 + months;
            let year = i32::try_from(start.year() as i64 + total.div_euclid(12)).ok()?;
            let month = Month::try_from((total.rem_euclid(12) + 1) as u8).ok()?;
            Some(Date::from_calendar_date(year, month, start.day()).into_iter().collect())
        }
    }
}

// ---------- Events ----------

/// One event (or one changed time of it) with its first time worked out.
struct Series<'a> {
    props: &'a [Prop],
    uid: String,
    stamp: Stamp,
    zone: Z<'a>,
    start: i64,
    /// How long it lasts, in seconds.
    length: i64,
}

fn series<'a>(props: &'a [Prop], floating: &'a dyn Zone) -> Option<Series<'a>> {
    let ds = get(props, "DTSTART")?;
    let stamp = read_stamp(&ds.value)?;
    let zone = zone_of(&stamp, ds, floating);
    let start = instant(&stamp, &zone);
    let end = if let Some(de) = get(props, "DTEND") {
        read_stamp(&de.value).map(|s| instant(&s, &zone_of(&s, de, floating)))
    } else {
        get(props, "DURATION").and_then(|d| read_duration(&d.value)).map(|n| start + n)
    }
    .unwrap_or(if stamp.all_day { start + 86_400 } else { start });
    Some(Series { props, uid: text_of(props, "UID"), stamp, zone, start, length: (end - start).max(0) })
}

/// The start of every time the event happens that is `from` or later and `to` or earlier.
fn occurrences(s: &Series, from: i64, to: i64) -> Vec<i64> {
    let rule = get(s.props, "RRULE").and_then(|p| read_rule(&p.value, &s.stamp, &s.zone));
    let Some(rule) = rule else {
        return if s.start >= from && s.start <= to { vec![s.start] } else { Vec::new() };
    };
    let (mut out, mut n) = (Vec::new(), 0u32);
    'rounds: for k in 0..MAX_STEPS {
        let Some(dates) = round(&rule, s.stamp.date, k) else { break };
        for date in dates {
            let at = clock::to_utc(&s.zone, Local { date, minute: s.stamp.minute });
            if at > to || rule.until.is_some_and(|u| at > u) {
                break 'rounds;
            }
            n += 1;
            if rule.count.is_some_and(|c| n > c) {
                break 'rounds;
            }
            if at >= from {
                out.push(at);
            }
        }
    }
    out
}

/// The times EXDATE leaves out: as instants, and as plain dates (which leave out that day).
fn excluded(s: &Series, floating: &dyn Zone) -> (HashSet<i64>, HashSet<Date>) {
    let (mut at, mut days) = (HashSet::new(), HashSet::new());
    for p in s.props.iter().filter(|p| p.name == "EXDATE") {
        for v in p.value.split(',') {
            let Some(st) = read_stamp(v) else { continue };
            if st.all_day {
                days.insert(st.date);
            } else {
                at.insert(instant(&st, &zone_of(&st, p, floating)));
            }
        }
    }
    (at, days)
}

fn cancelled(props: &[Prop]) -> bool {
    text_of(props, "STATUS").eq_ignore_ascii_case("CANCELLED")
}

/// The user said no to this one. Known only when the calendar is named after the user's
/// address (Google's private feeds are), so the attendee line can be matched.
fn declined(props: &[Prop], user: Option<&str>) -> bool {
    let Some(user) = user else { return false };
    props.iter().filter(|p| p.name == "ATTENDEE").any(|p| {
        let who = p.value.trim().to_ascii_lowercase();
        who.strip_prefix("mailto:").unwrap_or(&who) == user && p.param("PARTSTAT").is_some_and(|s| s.eq_ignore_ascii_case("DECLINED"))
    })
}

fn clip(s: &str) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    one.chars().take(MAX_TEXT).collect()
}

fn event_of(props: &[Prop], start: i64, length: i64, all_day: bool) -> Event {
    let location = text_of(props, "LOCATION");
    let texts = [
        location.clone(),
        text_of(props, "URL"),
        text_of(props, "X-GOOGLE-CONFERENCE"),
        text_of(props, "X-MICROSOFT-SKYPETEAMSMEETINGURL"),
        text_of(props, "DESCRIPTION"),
    ];
    let link = texts.iter().find_map(|t| meeting_link(t));
    let location = clip(&location);
    let title = clip(&text_of(props, "SUMMARY"));
    Event {
        uid: text_of(props, "UID"),
        title: if title.is_empty() { "Meeting".to_string() } else { title },
        start,
        end: start + length,
        all_day,
        // A link alone is not a place: the Join button is for that.
        location: if location.contains("://") && !location.contains(' ') { String::new() } else { location },
        link,
    }
}

/// Every event that starts from `from` to `to` (seconds since 1970), earliest first. All-day
/// events are in the list, marked `all_day`. `floating` is the computer's zone, for times
/// with no zone given.
pub fn events(cal: &Calendar, from: i64, to: i64, floating: &dyn Zone) -> Vec<Event> {
    let user = cal.name.as_deref().map(|n| n.to_ascii_lowercase()).filter(|n| n.contains('@') && !n.contains(' '));
    // A changed or cancelled single time of a repeating event, by event and original time.
    let mut changes: HashMap<(String, i64), &[Prop]> = HashMap::new();
    let mut masters: Vec<&[Prop]> = Vec::new();
    for props in &cal.events {
        match get(props, "RECURRENCE-ID") {
            Some(r) => {
                if let Some(st) = read_stamp(&r.value) {
                    changes.insert((text_of(props, "UID"), instant(&st, &zone_of(&st, r, floating))), props);
                }
            }
            None => masters.push(props),
        }
    }
    let mut out: Vec<Event> = Vec::new();
    let mut add = |props: &[Prop], s: &Series, at: i64| {
        if at >= from && at <= to && !cancelled(props) && !declined(props, user.as_deref()) {
            out.push(event_of(props, at, s.length, s.stamp.all_day));
        }
    };
    for props in masters {
        let Some(s) = series(props, floating) else { continue };
        let (skip_at, skip_days) = excluded(&s, floating);
        for at in occurrences(&s, from.saturating_sub(s.length), to) {
            let day = clock::to_local(&s.zone, at).date;
            if skip_at.contains(&at) || skip_days.contains(&day) {
                continue;
            }
            match changes.remove(&(s.uid.clone(), at)) {
                Some(changed) => {
                    if let Some(c) = series(changed, floating) {
                        add(changed, &c, c.start);
                    }
                }
                None => add(props, &s, at),
            }
        }
    }
    // A changed time whose repeating event is not in this feed (invited to one time only).
    for (_, props) in changes {
        if let Some(c) = series(props, floating) {
            add(props, &c, c.start);
        }
    }
    out.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.uid.cmp(&b.uid)));
    out
}

// ---------- Meeting links ----------

/// The first Zoom, Google Meet or Teams link in the text. Only `https`, and only these hosts:
/// the link is opened in the browser, so it must be what it looks like.
pub fn meeting_link(text: &str) -> Option<String> {
    // Lower-casing ASCII keeps every byte position the same.
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("https://") {
        let at = from + i;
        let rest = &text[at..];
        let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}' | '\\')).unwrap_or(rest.len());
        let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if is_meeting_url(url) {
            return Some(url.to_string());
        }
        from = at + 8;
    }
    None
}

/// Is this link, on its own, a link to a meeting on one of the known services?
pub fn is_meeting_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    if url.len() > 1000 || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    // "https://zoom.us@evil.example/" has its real host after the @.
    if authority.contains('@') || path.len() < 2 {
        return false;
    }
    let host = authority.split(':').next().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return false;
    }
    let under = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    under("zoom.us") || under("zoomgov.com") || host == "meet.google.com" || host == "teams.microsoft.com" || host == "teams.live.com"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::tests::{europe, utc};

    fn wrap(body: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{body}\r\nEND:VCALENDAR\r\n")
    }

    fn one(lines: &[&str]) -> String {
        wrap(&format!("BEGIN:VEVENT\r\nUID:u1\r\nSUMMARY:Stand up\r\n{}\r\nEND:VEVENT", lines.join("\r\n")))
    }

    fn day(from: i64) -> (i64, i64) {
        (from, from + 24 * 3600)
    }

    fn starts(text: &str, from: i64, to: i64) -> Vec<i64> {
        events(&parse(text), from, to, &europe()).iter().map(|e| e.start).collect()
    }

    #[test]
    fn a_utc_time_is_exact() {
        let t = one(&["DTSTART:20261217T143000Z", "DTEND:20261217T150000Z", "LOCATION:Room 4"]);
        let e = events(&parse(&t), utc(2026, 12, 17, 0, 0), utc(2026, 12, 18, 0, 0), &europe());
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].start, utc(2026, 12, 17, 14, 30));
        assert_eq!(e[0].end, utc(2026, 12, 17, 15, 0));
        assert_eq!((e[0].title.as_str(), e[0].location.as_str()), ("Stand up", "Room 4"));
        assert!(!e[0].all_day);
    }

    #[test]
    fn a_zone_name_is_read_with_its_daylight_saving() {
        let winter = one(&["DTSTART;TZID=America/New_York:20261217T090000"]);
        assert_eq!(starts(&winter, 0, i64::MAX / 2), [utc(2026, 12, 17, 14, 0)]);
        let summer = one(&["DTSTART;TZID=America/New_York:20260701T090000"]);
        assert_eq!(starts(&summer, 0, i64::MAX / 2), [utc(2026, 7, 1, 13, 0)]);
        // Outlook writes Windows names; a path in front of the name is dropped.
        let windows = one(&["DTSTART;TZID=\"Eastern Standard Time\":20261217T090000"]);
        assert_eq!(starts(&windows, 0, i64::MAX / 2), [utc(2026, 12, 17, 14, 0)]);
        let path = one(&["DTSTART;TZID=/mozilla.org/20050126_1/Europe/London:20261217T090000"]);
        assert_eq!(starts(&path, 0, i64::MAX / 2), [utc(2026, 12, 17, 9, 0)]);
        let kolkata = one(&["DTSTART;TZID=Asia/Kolkata:20261217T093000"]);
        assert_eq!(starts(&kolkata, 0, i64::MAX / 2), [utc(2026, 12, 17, 4, 0)]);
    }

    #[test]
    fn a_time_with_no_zone_is_the_computers() {
        // The test zone is UTC+1 in December.
        let t = one(&["DTSTART:20261217T180000"]);
        assert_eq!(starts(&t, 0, i64::MAX / 2), [utc(2026, 12, 17, 17, 0)]);
        // An unknown name is the same.
        let odd = one(&["DTSTART;TZID=Nowhere/Land:20261217T180000"]);
        assert_eq!(starts(&odd, 0, i64::MAX / 2), [utc(2026, 12, 17, 17, 0)]);
    }

    #[test]
    fn all_day_events_are_marked() {
        let t = one(&["DTSTART;VALUE=DATE:20261218", "DTEND;VALUE=DATE:20261219"]);
        let e = events(&parse(&t), 0, i64::MAX / 2, &europe());
        assert_eq!(e.len(), 1);
        assert!(e[0].all_day);
        assert_eq!(e[0].end - e[0].start, 86_400);
    }

    #[test]
    fn the_length_comes_from_the_end_or_the_duration() {
        let t = one(&["DTSTART:20261217T100000Z", "DURATION:PT1H30M"]);
        let e = events(&parse(&t), 0, i64::MAX / 2, &europe());
        assert_eq!(e[0].end - e[0].start, 5400);
        assert_eq!(read_duration("P1DT2H"), Some(93_600));
        assert_eq!(read_duration("-PT15M"), Some(-900));
        assert_eq!(read_duration("nonsense"), None);
    }

    #[test]
    fn long_lines_are_unfolded_and_text_is_unescaped() {
        let t = wrap("BEGIN:VEVENT\r\nUID:u1\r\nSUMMARY:Plan\\, then\r\n  build\r\nDTSTART:20261217T100000Z\r\nEND:VEVENT");
        let e = events(&parse(&t), 0, i64::MAX / 2, &europe());
        assert_eq!(e[0].title, "Plan, then build");
    }

    #[test]
    fn an_alarm_inside_an_event_is_not_the_event() {
        let t = one(&["DTSTART:20261217T100000Z", "BEGIN:VALARM", "TRIGGER:-PT10M", "SUMMARY:Ding", "END:VALARM"]);
        assert_eq!(events(&parse(&t), 0, i64::MAX / 2, &europe())[0].title, "Stand up");
    }

    #[test]
    fn daily_with_a_count_and_an_until() {
        let t = one(&["DTSTART:20261217T100000Z", "RRULE:FREQ=DAILY;COUNT=3"]);
        let all = starts(&t, 0, i64::MAX / 2);
        assert_eq!(all, [utc(2026, 12, 17, 10, 0), utc(2026, 12, 18, 10, 0), utc(2026, 12, 19, 10, 0)]);
        let until = one(&["DTSTART:20261217T100000Z", "RRULE:FREQ=DAILY;UNTIL=20261219T100000Z"]);
        assert_eq!(starts(&until, 0, i64::MAX / 2).len(), 3, "the until time itself counts");
        let every_other = one(&["DTSTART:20261217T100000Z", "RRULE:FREQ=DAILY;INTERVAL=2;COUNT=3"]);
        assert_eq!(starts(&every_other, 0, i64::MAX / 2), [utc(2026, 12, 17, 10, 0), utc(2026, 12, 19, 10, 0), utc(2026, 12, 21, 10, 0)]);
        let date_until = one(&["DTSTART:20261217T100000Z", "RRULE:FREQ=DAILY;UNTIL=20261218"]);
        assert_eq!(starts(&date_until, 0, i64::MAX / 2).len(), 2, "a date means the whole of that day");
    }

    #[test]
    fn only_the_window_is_listed_however_old_the_series_is() {
        let t = one(&["DTSTART:20200106T090000Z", "RRULE:FREQ=DAILY"]);
        let (a, b) = day(utc(2026, 12, 17, 0, 0));
        assert_eq!(starts(&t, a, b), [utc(2026, 12, 17, 9, 0)]);
        // The count runs from the first time, not from the window.
        let counted = one(&["DTSTART:20261201T090000Z", "RRULE:FREQ=DAILY;COUNT=10"]);
        assert!(starts(&counted, a, b).is_empty(), "the tenth time was 10 December");
    }

    #[test]
    fn weekly_on_chosen_days() {
        // Thursday 17 December 2026: Monday, Wednesday and Friday, every second week.
        let t = one(&["DTSTART:20261216T090000Z", "RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE,FR;COUNT=5"]);
        assert_eq!(
            starts(&t, 0, i64::MAX / 2),
            [utc(2026, 12, 16, 9, 0), utc(2026, 12, 18, 9, 0), utc(2026, 12, 28, 9, 0), utc(2026, 12, 30, 9, 0), utc(2027, 1, 1, 9, 0)]
        );
        // No BYDAY: the day of the first time.
        let plain = one(&["DTSTART:20261217T090000Z", "RRULE:FREQ=WEEKLY;COUNT=2"]);
        assert_eq!(starts(&plain, 0, i64::MAX / 2), [utc(2026, 12, 17, 9, 0), utc(2026, 12, 24, 9, 0)]);
    }

    #[test]
    fn a_daily_meeting_stays_at_nine_across_daylight_saving() {
        // US clocks went forward on Sunday 8 March 2026.
        let t = one(&["DTSTART;TZID=America/New_York:20260306T090000", "RRULE:FREQ=DAILY;COUNT=5"]);
        assert_eq!(
            starts(&t, 0, i64::MAX / 2),
            [utc(2026, 3, 6, 14, 0), utc(2026, 3, 7, 14, 0), utc(2026, 3, 8, 13, 0), utc(2026, 3, 9, 13, 0), utc(2026, 3, 10, 13, 0)]
        );
    }

    #[test]
    fn monthly_and_yearly_keep_their_day() {
        let m = one(&["DTSTART:20261231T090000Z", "RRULE:FREQ=MONTHLY;COUNT=4"]);
        // There is no 31 February or 31 April: those months are left out, and do not count.
        assert_eq!(
            starts(&m, 0, i64::MAX / 2),
            [utc(2026, 12, 31, 9, 0), utc(2027, 1, 31, 9, 0), utc(2027, 3, 31, 9, 0), utc(2027, 5, 31, 9, 0)]
        );
        let y = one(&["DTSTART:20261217T090000Z", "RRULE:FREQ=YEARLY;COUNT=2"]);
        assert_eq!(starts(&y, 0, i64::MAX / 2), [utc(2026, 12, 17, 9, 0), utc(2027, 12, 17, 9, 0)]);
    }

    #[test]
    fn a_rule_that_is_not_known_is_one_event() {
        let t = one(&["DTSTART:20261217T090000Z", "RRULE:FREQ=HOURLY;COUNT=5"]);
        assert_eq!(starts(&t, 0, i64::MAX / 2), [utc(2026, 12, 17, 9, 0)]);
    }

    #[test]
    fn exdate_leaves_a_time_out() {
        let t = one(&["DTSTART:20261217T100000Z", "RRULE:FREQ=DAILY;COUNT=4", "EXDATE:20261218T100000Z", "EXDATE;VALUE=DATE:20261220"]);
        assert_eq!(starts(&t, 0, i64::MAX / 2), [utc(2026, 12, 17, 10, 0), utc(2026, 12, 19, 10, 0)]);
        // With a zone, and several in one line.
        let z = one(&[
            "DTSTART;TZID=America/New_York:20261217T090000",
            "RRULE:FREQ=DAILY;COUNT=3",
            "EXDATE;TZID=America/New_York:20261217T090000,20261219T090000",
        ]);
        assert_eq!(starts(&z, 0, i64::MAX / 2), [utc(2026, 12, 18, 14, 0)]);
    }

    #[test]
    fn one_time_of_a_series_can_move_or_be_cancelled() {
        let t = wrap(
            "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Sync\r\nDTSTART:20261217T100000Z\r\nRRULE:FREQ=DAILY;COUNT=3\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Sync (moved)\r\nRECURRENCE-ID:20261218T100000Z\r\nDTSTART:20261218T150000Z\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:s\r\nSTATUS:CANCELLED\r\nRECURRENCE-ID:20261219T100000Z\r\nDTSTART:20261219T100000Z\r\nEND:VEVENT",
        );
        let e = events(&parse(&t), 0, i64::MAX / 2, &europe());
        let got: Vec<(i64, &str)> = e.iter().map(|e| (e.start, e.title.as_str())).collect();
        assert_eq!(got, [(utc(2026, 12, 17, 10, 0), "Sync"), (utc(2026, 12, 18, 15, 0), "Sync (moved)")]);
    }

    #[test]
    fn a_cancelled_event_is_left_out() {
        let t = one(&["DTSTART:20261217T100000Z", "STATUS:CANCELLED"]);
        assert!(starts(&t, 0, i64::MAX / 2).is_empty());
    }

    #[test]
    fn a_declined_invitation_is_left_out_when_the_user_is_known() {
        let body = "BEGIN:VEVENT\r\nUID:d\r\nSUMMARY:Review\r\nDTSTART:20261217T100000Z\r\nATTENDEE;PARTSTAT=DECLINED;CN=Me:mailto:Me@Example.com\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:you@example.com\r\nEND:VEVENT";
        let named = format!("BEGIN:VCALENDAR\r\nX-WR-CALNAME:me@example.com\r\n{body}\r\nEND:VCALENDAR");
        assert!(starts(&named, 0, i64::MAX / 2).is_empty());
        // The calendar is named after somebody else, or has a plain name: the check is skipped.
        let other = format!("BEGIN:VCALENDAR\r\nX-WR-CALNAME:you@example.com\r\n{body}\r\nEND:VCALENDAR");
        assert_eq!(starts(&other, 0, i64::MAX / 2).len(), 1);
        let plain = format!("BEGIN:VCALENDAR\r\nX-WR-CALNAME:Work\r\n{body}\r\nEND:VCALENDAR");
        assert_eq!(starts(&plain, 0, i64::MAX / 2).len(), 1);
    }

    #[test]
    fn the_meeting_link_is_found_in_the_place_the_link_or_the_description() {
        assert_eq!(meeting_link("Zoom: https://us02web.zoom.us/j/123456?pwd=abc."), Some("https://us02web.zoom.us/j/123456?pwd=abc".into()));
        assert_eq!(meeting_link("https://meet.google.com/abc-defg-hij"), Some("https://meet.google.com/abc-defg-hij".into()));
        let teams = "Join <https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?context=1>, ok";
        assert_eq!(meeting_link(teams), Some("https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?context=1".into()));
        let html = "<a href=\"https://zoom.us/j/99\">Join</a>";
        assert_eq!(meeting_link(html), Some("https://zoom.us/j/99".into()));
        // A page of a different site first, then the meeting.
        assert_eq!(meeting_link("Agenda https://docs.example.com/a then https://zoom.us/j/5"), Some("https://zoom.us/j/5".into()));

        let t = one(&["DTSTART:20261217T100000Z", "LOCATION:https://meet.google.com/abc-defg-hij"]);
        let e = &events(&parse(&t), 0, i64::MAX / 2, &europe())[0];
        assert_eq!(e.link.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        assert_eq!(e.location, "", "a bare link is not a place");
        let d = one(&["DTSTART:20261217T100000Z", "LOCATION:Room 4", "DESCRIPTION:Dial in\\nhttps://zoom.us/j/777\\nThanks"]);
        let e = &events(&parse(&d), 0, i64::MAX / 2, &europe())[0];
        assert_eq!(e.link.as_deref(), Some("https://zoom.us/j/777"));
        assert_eq!(e.location, "Room 4");
        let g = one(&["DTSTART:20261217T100000Z", "X-GOOGLE-CONFERENCE:https://meet.google.com/xyz-abcd-efg"]);
        assert!(events(&parse(&g), 0, i64::MAX / 2, &europe())[0].link.is_some());
    }

    #[test]
    fn a_link_that_only_looks_like_a_meeting_is_refused() {
        for bad in [
            "https://zoom.us.evil.example/j/1",
            "https://evilzoom.us/j/1",
            "https://zoom.us@evil.example/j/1",
            "http://zoom.us/j/1",
            "https://zoom.us",
            "https://zoom.us/",
            "https://meet.google.com.evil.example/abc",
            "https://example.com/zoom.us/j/1",
            "https://zoom.us:8443@evil.example/j/1",
            "https://zoom.us/j/1\u{7}",
        ] {
            assert!(!is_meeting_url(bad), "{bad}");
        }
        assert!(is_meeting_url("https://company.zoom.us/j/1"));
        assert!(is_meeting_url("https://teams.live.com/meet/9"));
        assert_eq!(meeting_link("see http://zoom.us/j/1 and https://zoom.us.evil.example/j/1"), None);
    }

    #[test]
    fn a_broken_feed_gives_nothing() {
        assert!(parse("not a calendar").is_empty());
        assert!(parse("").is_empty());
        let t = one(&["DTSTART:garbage"]);
        assert!(starts(&t, 0, i64::MAX / 2).is_empty());
        let no_start = wrap("BEGIN:VEVENT\r\nUID:x\r\nSUMMARY:No time\r\nEND:VEVENT");
        assert!(starts(&no_start, 0, i64::MAX / 2).is_empty());
    }
}
