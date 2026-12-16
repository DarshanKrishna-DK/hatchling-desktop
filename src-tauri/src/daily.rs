//! Today's counters, for the daily summary: focus minutes and sessions, reminders done, files
//! fed and music played. Only numbers and mood names are kept: never a file name, a window
//! title or a reminder's text. They live in `<app data dir>/today.json` and never leave this
//! computer. The last 30 days are kept, for the week in Settings.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const KEEP_DAYS: usize = 30;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Day {
    /// "2026-12-17", local.
    pub date: String,
    pub focus_secs: u64,
    pub focus_sessions: u32,
    pub reminders_done: u32,
    pub files_fed: u32,
    pub music_secs: u64,
    /// Music played, by mood (seconds).
    pub moods: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    pub days: Vec<Day>,
    /// The last day the summary came up by itself.
    pub summary_shown: Option<String>,
}

/// What the summary card shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub date: String,
    pub focus_minutes: u64,
    pub focus_sessions: u32,
    pub reminders_done: u32,
    pub files_fed: u32,
    pub music_minutes: u64,
    /// The mood played the longest today, if music played for a minute or more.
    pub top_mood: Option<String>,
    /// Focus minutes over the last 7 days, today included.
    pub week_focus_minutes: u64,
}

/// What can be counted.
#[derive(Debug, Clone, PartialEq)]
pub enum Count {
    Focus { secs: u64, session: bool },
    ReminderDone,
    FilesFed(u32),
    Music { secs: u64, mood: String },
}

/// Mood names come from the music player; anything else is not kept.
pub fn is_mood(m: &str) -> bool {
    matches!(m, "Focus" | "Deep work" | "Chill" | "Rainy" | "Sunny" | "Happy" | "Late night" | "Sleepy" | "Energy" | "Classical" | "Synthwave")
}

impl Stats {
    fn day_mut(&mut self, date: &str) -> &mut Day {
        if self.days.last().is_none_or(|d| d.date != date) {
            self.days.retain(|d| d.date != date);
            self.days.push(Day { date: date.to_string(), ..Default::default() });
            self.days.sort_by(|a, b| a.date.cmp(&b.date));
            let extra = self.days.len().saturating_sub(KEEP_DAYS);
            self.days.drain(..extra);
        }
        self.days.iter_mut().find(|d| d.date == date).expect("just added")
    }

    pub fn add(&mut self, date: &str, what: Count) {
        let d = self.day_mut(date);
        match what {
            Count::Focus { secs, session } => {
                d.focus_secs += secs.min(24 * 3600);
                d.focus_sessions += session as u32;
            }
            Count::ReminderDone => d.reminders_done += 1,
            Count::FilesFed(n) => d.files_fed = d.files_fed.saturating_add(n.min(10_000)),
            Count::Music { secs, mood } => {
                let secs = secs.min(600);
                d.music_secs += secs;
                if is_mood(&mood) {
                    *d.moods.entry(mood).or_insert(0) += secs;
                }
            }
        }
    }

    /// The summary for `date`, with the week before it. `week` holds the dates of the 7 days.
    pub fn summary(&self, date: &str, week: &[String]) -> Summary {
        let day = self.days.iter().find(|d| d.date == date).cloned().unwrap_or_default();
        let top_mood = (day.music_secs >= 60)
            .then(|| day.moods.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(m, _)| m.clone()))
            .flatten();
        let week_secs: u64 = self.days.iter().filter(|d| week.contains(&d.date)).map(|d| d.focus_secs).sum();
        Summary {
            date: date.to_string(),
            focus_minutes: day.focus_secs / 60,
            focus_sessions: day.focus_sessions,
            reminders_done: day.reminders_done,
            files_fed: day.files_fed,
            music_minutes: day.music_secs / 60,
            top_mood,
            week_focus_minutes: week_secs / 60,
        }
    }
}

/// Whether the summary comes up by itself now: it is on, the time of day has come (within the
/// hour after it, so a computer started late at night does not bring it up), and it has not
/// come up today yet.
pub fn summary_due(on: bool, at_minute: u16, now_minute: u16, today: &str, shown: Option<&str>) -> bool {
    on && now_minute >= at_minute && now_minute < at_minute.saturating_add(60) && shown != Some(today)
}

pub fn load(path: &Path) -> Stats {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save(path: &Path, stats: &Stats) -> std::io::Result<()> {
    crate::reminders::write_atomic(path, serde_json::to_string(stats).unwrap_or_default().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_add_up_for_the_day() {
        let mut s = Stats::default();
        s.add("2026-12-17", Count::Focus { secs: 25 * 60, session: true });
        s.add("2026-12-17", Count::Focus { secs: 10 * 60 + 30, session: false });
        s.add("2026-12-17", Count::ReminderDone);
        s.add("2026-12-17", Count::FilesFed(3));
        s.add("2026-12-17", Count::Music { secs: 300, mood: "Chill".into() });
        s.add("2026-12-17", Count::Music { secs: 120, mood: "Rainy".into() });
        s.add("2026-12-17", Count::Music { secs: 60, mood: "my secret playlist".into() });
        let sum = s.summary("2026-12-17", &["2026-12-17".into()]);
        assert_eq!(sum.focus_minutes, 35);
        assert_eq!(sum.focus_sessions, 1);
        assert_eq!(sum.reminders_done, 1);
        assert_eq!(sum.files_fed, 3);
        assert_eq!(sum.music_minutes, 8);
        assert_eq!(sum.top_mood.as_deref(), Some("Chill"));
        assert!(!s.days[0].moods.contains_key("my secret playlist"), "only the player's own moods are kept");
    }

    #[test]
    fn a_quiet_day_is_all_zero() {
        let s = Stats::default();
        let sum = s.summary("2026-12-17", &[]);
        assert_eq!(sum, Summary { date: "2026-12-17".into(), ..Default::default() });
        assert!(sum.top_mood.is_none());
    }

    #[test]
    fn a_new_day_starts_from_zero_and_old_days_go() {
        let mut s = Stats::default();
        for d in 1..=40 {
            s.add(&format!("2026-11-{d:02}"), Count::FilesFed(1));
        }
        assert_eq!(s.days.len(), KEEP_DAYS);
        s.add("2026-12-17", Count::ReminderDone);
        assert_eq!(s.summary("2026-12-17", &[]).files_fed, 0);
        assert_eq!(s.days.last().unwrap().date, "2026-12-17");
    }

    #[test]
    fn the_week_adds_seven_days_of_focus() {
        let mut s = Stats::default();
        s.add("2026-12-10", Count::Focus { secs: 3600, session: true });
        s.add("2026-12-16", Count::Focus { secs: 1800, session: true });
        s.add("2026-12-17", Count::Focus { secs: 1500, session: true });
        let week: Vec<String> = (11..=17).map(|d| format!("2026-12-{d}")).collect();
        assert_eq!(s.summary("2026-12-17", &week).week_focus_minutes, 55);
    }

    #[test]
    fn the_summary_comes_up_once_in_the_hour_after_its_time() {
        let six = 18 * 60;
        assert!(!summary_due(true, six, six - 1, "d", None));
        assert!(summary_due(true, six, six, "d", None));
        assert!(summary_due(true, six, six + 59, "d", Some("yesterday")));
        assert!(!summary_due(true, six, six + 60, "d", None), "not when the computer starts late at night");
        assert!(!summary_due(true, six, six + 5, "d", Some("d")), "once a day");
        assert!(!summary_due(false, six, six, "d", None), "off means off");
    }
}
