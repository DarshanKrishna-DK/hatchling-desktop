//! Local dates and times for reminders, focus and the daily summary.
//!
//! A reminder is kept as the wall clock time the user picked (a date and a time of day), not
//! only as an instant. Its next instant is worked out from the time zone each time it is needed,
//! so "every day at 9 AM" stays at 9 AM across a daylight saving change, and after travelling.
//!
//! The zone is a trait so the tests can use a made-up zone with daylight saving.

use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

/// Seconds east of UTC at an instant (seconds since 1970).
pub trait Zone {
    fn offset_at(&self, utc: i64) -> i64;
}

/// The computer's own time zone.
pub struct SystemZone;

impl Zone for SystemZone {
    fn offset_at(&self, utc: i64) -> i64 {
        OffsetDateTime::from_unix_timestamp(utc)
            .ok()
            .and_then(|t| UtcOffset::local_offset_at(t).ok())
            .map(|o| o.whole_seconds() as i64)
            .unwrap_or(0)
    }
}

/// Seconds since 1970 by the clock.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// A date and a minute of the day, as a wall clock shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Local {
    pub date: Date,
    /// 0 to 1439.
    pub minute: u16,
}

impl Local {
    /// The wall clock written as if it were UTC (seconds), to do sums with.
    fn naive(self) -> i64 {
        let t = Time::from_hms((self.minute / 60) as u8, (self.minute % 60) as u8, 0).unwrap_or(Time::MIDNIGHT);
        PrimitiveDateTime::new(self.date, t).assume_utc().unix_timestamp()
    }
}

/// The instant a wall clock time happens. A time that does not exist (the hour skipped when the
/// clocks go forward) is moved on by the length of the jump: 2:30 becomes 3:30. A time that
/// happens twice (the hour repeated when the clocks go back) is the first of the two.
pub fn to_utc(zone: &dyn Zone, local: Local) -> i64 {
    let naive = local.naive();
    // The offsets in force a day either side cover any one change of the clocks.
    let before = zone.offset_at(naive - 86_400);
    let after = zone.offset_at(naive + 86_400);
    let mut found: Option<i64> = None;
    for off in [before, after] {
        let utc = naive - off;
        if zone.offset_at(utc) == off {
            found = Some(found.map_or(utc, |f| f.min(utc)));
        }
    }
    // In the gap: neither offset fits, so read it with the one from before the jump.
    found.unwrap_or(naive - before)
}

/// The wall clock at an instant (seconds are dropped).
pub fn to_local(zone: &dyn Zone, utc: i64) -> Local {
    let naive = utc + zone.offset_at(utc);
    let t = OffsetDateTime::from_unix_timestamp(naive).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    Local { date: t.date(), minute: t.hour() as u16 * 60 + t.minute() as u16 }
}

/// "2026-12-18".
pub fn date_text(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month() as u8, d.day())
}

/// Reads "2026-12-18".
pub fn parse_date(s: &str) -> Option<Date> {
    let mut it = s.trim().splitn(3, '-');
    let y: i32 = it.next()?.parse().ok()?;
    let m: u8 = it.next()?.parse().ok()?;
    let d: u8 = it.next()?.parse().ok()?;
    if !(2000..=2200).contains(&y) {
        return None;
    }
    Date::from_calendar_date(y, Month::try_from(m).ok()?, d).ok()
}

/// "09:05".
pub fn time_text(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

/// Reads "9:05" or "09:05" (24 hours).
pub fn parse_time(s: &str) -> Option<u16> {
    let (h, m) = s.trim().split_once(':')?;
    let h: u16 = h.parse().ok()?;
    let m: u16 = m.parse().ok()?;
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// "6 PM" or "6:30 PM", the way the app writes times everywhere.
pub fn clock_label(minute: u16) -> String {
    let (h, m) = (minute / 60, minute % 60);
    let half = if h < 12 { "AM" } else { "PM" };
    let h12 = match h % 12 {
        0 => 12,
        x => x,
    };
    if m == 0 { format!("{h12} {half}") } else { format!("{h12}:{m:02} {half}") }
}

const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "Today 6 PM", "Tomorrow 9 AM" or "Fri 19 Dec, 9 AM", from `today`.
pub fn when_label(at: Local, today: Date) -> String {
    let clock = clock_label(at.minute);
    if at.date == today {
        format!("Today {clock}")
    } else if Some(at.date) == today.next_day() {
        format!("Tomorrow {clock}")
    } else {
        let wd = DAYS[at.date.weekday().number_days_from_monday() as usize];
        let mon = MONTHS[at.date.month() as usize - 1];
        format!("{wd} {} {mon}, {clock}", at.date.day())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A zone like central Europe: UTC+1, and UTC+2 between two instants (summer time).
    pub struct Summer {
        pub start: i64,
        pub end: i64,
    }

    impl Zone for Summer {
        fn offset_at(&self, utc: i64) -> i64 {
            if utc >= self.start && utc < self.end { 7200 } else { 3600 }
        }
    }

    /// 2026: the clocks go forward on 29 March at 01:00 UTC and back on 25 October at 01:00 UTC.
    pub fn europe() -> Summer {
        Summer { start: utc(2026, 3, 29, 1, 0), end: utc(2026, 10, 25, 1, 0) }
    }

    pub fn utc(y: i32, m: u8, d: u8, h: u8, min: u8) -> i64 {
        PrimitiveDateTime::new(Date::from_calendar_date(y, Month::try_from(m).unwrap(), d).unwrap(), Time::from_hms(h, min, 0).unwrap())
            .assume_utc()
            .unix_timestamp()
    }

    pub fn local(y: i32, m: u8, d: u8, h: u16, min: u16) -> Local {
        Local { date: Date::from_calendar_date(y, Month::try_from(m).unwrap(), d).unwrap(), minute: h * 60 + min }
    }

    #[test]
    fn an_ordinary_time_goes_both_ways() {
        let z = europe();
        let at = local(2026, 1, 10, 9, 0);
        assert_eq!(to_utc(&z, at), utc(2026, 1, 10, 8, 0));
        assert_eq!(to_local(&z, to_utc(&z, at)), at);
        let summer = local(2026, 7, 1, 9, 0);
        assert_eq!(to_utc(&z, summer), utc(2026, 7, 1, 7, 0));
        assert_eq!(to_local(&z, to_utc(&z, summer)), summer);
    }

    #[test]
    fn a_skipped_time_moves_on_by_the_jump() {
        let z = europe();
        // 02:30 on 29 March does not exist: the clocks go from 02:00 to 03:00.
        let gap = local(2026, 3, 29, 2, 30);
        let at = to_utc(&z, gap);
        assert_eq!(to_local(&z, at), local(2026, 3, 29, 3, 30));
    }

    #[test]
    fn a_repeated_time_is_the_first_one() {
        let z = europe();
        // 02:30 on 25 October happens twice: first in summer time (00:30 UTC).
        let twice = local(2026, 10, 25, 2, 30);
        assert_eq!(to_utc(&z, twice), utc(2026, 10, 25, 0, 30));
    }

    #[test]
    fn dates_and_times_read_and_write() {
        let d = parse_date("2026-12-18").unwrap();
        assert_eq!(date_text(d), "2026-12-18");
        assert!(parse_date("2026-02-30").is_none());
        assert!(parse_date("tomorrow").is_none());
        assert_eq!(parse_time("9:05"), Some(545));
        assert_eq!(time_text(545), "09:05");
        assert!(parse_time("24:00").is_none());
        assert!(parse_time("12:60").is_none());
    }

    #[test]
    fn times_read_like_a_clock() {
        assert_eq!(clock_label(0), "12 AM");
        assert_eq!(clock_label(9 * 60), "9 AM");
        assert_eq!(clock_label(12 * 60), "12 PM");
        assert_eq!(clock_label(18 * 60 + 30), "6:30 PM");
        let today = parse_date("2026-12-17").unwrap();
        assert_eq!(when_label(local(2026, 12, 17, 18, 0), today), "Today 6 PM");
        assert_eq!(when_label(local(2026, 12, 18, 9, 0), today), "Tomorrow 9 AM");
        assert_eq!(when_label(local(2026, 12, 19, 9, 15), today), "Sat 19 Dec, 9:15 AM");
    }
}
