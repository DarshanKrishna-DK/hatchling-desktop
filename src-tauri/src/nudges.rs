//! Break nudges: gentle reminders to stretch, drink water and rest the eyes (20-20-20).
//!
//! Only the schedule is here, with the time passed in so the tests can drive it. The planner
//! calls `tick` about once a second and says whether the nudges must wait right now (Focus
//! work time, a full-screen app or a presentation, the computer idle). While they wait the
//! clocks stand still: the time spent waiting does not count towards the next nudge.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Stretch,
    Water,
    Eyes,
}

pub const KINDS: [Kind; 3] = [Kind::Stretch, Kind::Water, Kind::Eyes];

impl Kind {
    fn index(self) -> usize {
        match self {
            Kind::Stretch => 0,
            Kind::Water => 1,
            Kind::Eyes => 2,
        }
    }

    /// What the mascot says.
    pub fn text(self) -> &'static str {
        match self {
            Kind::Stretch => "Time to stand up and stretch for a minute.",
            Kind::Water => "A glass of water would be nice right now.",
            Kind::Eyes => "Look at something 20 feet away for 20 seconds.",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Stretch => "Stretch",
            Kind::Water => "Drink water",
            Kind::Eyes => "Rest your eyes",
        }
    }
}

/// Minutes between nudges: the limits.
pub const EVERY: (u32, u32) = (5, 240);
/// "Later" means this long.
pub const LATER_MS: u64 = 10 * 60_000;
/// A gap between two ticks longer than this (sleep, a frozen app) counts as waiting.
const GAP_MS: u64 = 2 * 60_000;
/// Idle this long (seconds) counts as away from the computer, locked screens included.
pub const AWAY_SECS: u64 = 5 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Setting {
    pub on: bool,
    /// Minutes between nudges.
    pub every: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NudgesConfig {
    pub stretch: Setting,
    pub water: Setting,
    pub eyes: Setting,
}

impl Default for NudgesConfig {
    fn default() -> Self {
        Self {
            stretch: Setting { on: false, every: 60 },
            water: Setting { on: false, every: 90 },
            eyes: Setting { on: false, every: 20 },
        }
    }
}

impl Default for Setting {
    fn default() -> Self {
        Self { on: false, every: 60 }
    }
}

impl NudgesConfig {
    pub fn get(&self, k: Kind) -> Setting {
        match k {
            Kind::Stretch => self.stretch,
            Kind::Water => self.water,
            Kind::Eyes => self.eyes,
        }
    }

    pub fn set(&mut self, k: Kind, on: Option<bool>, every: Option<u32>) {
        let s = match k {
            Kind::Stretch => &mut self.stretch,
            Kind::Water => &mut self.water,
            Kind::Eyes => &mut self.eyes,
        };
        if let Some(on) = on {
            s.on = on;
        }
        if let Some(e) = every {
            s.every = e.clamp(EVERY.0, EVERY.1);
        }
    }

    /// The same settings with every interval inside its limits.
    pub fn clamped(mut self) -> Self {
        for k in KINDS {
            self.set(k, None, Some(self.get(k).every));
        }
        self
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Slot {
    /// When it is due (ms), while the nudge is on.
    due: Option<u64>,
    /// The interval `due` was worked out from (a change reschedules).
    every: u32,
    /// Shown, waiting for Done or Later.
    shown: bool,
}

#[derive(Debug, Default)]
pub struct Scheduler {
    slots: [Slot; 3],
    last: Option<u64>,
}

impl Scheduler {
    /// Time has come to `now`. `wait` says the nudges must hold off. Returns what is due.
    pub fn tick(&mut self, cfg: &NudgesConfig, now: u64, wait: bool) -> Vec<Kind> {
        let gap = self.last.map(|l| now.saturating_sub(l)).unwrap_or(0);
        self.last = Some(now);
        let hold = wait || gap > GAP_MS;
        let mut out = Vec::new();
        for k in KINDS {
            let s = cfg.get(k);
            let slot = &mut self.slots[k.index()];
            if !s.on {
                *slot = Slot::default();
                continue;
            }
            let every = s.every.clamp(EVERY.0, EVERY.1);
            if slot.due.is_none() || slot.every != every {
                *slot = Slot { due: Some(now + every as u64 * 60_000), every, shown: false };
                continue;
            }
            if slot.shown {
                continue;
            }
            let due = slot.due.unwrap_or(now);
            if hold {
                slot.due = Some(due + gap);
            } else if now >= due {
                slot.shown = true;
                out.push(k);
            }
        }
        out
    }

    /// Done: the next one comes a whole interval from now.
    pub fn done(&mut self, cfg: &NudgesConfig, k: Kind, now: u64) {
        let every = cfg.get(k).every.clamp(EVERY.0, EVERY.1);
        self.slots[k.index()] = Slot { due: Some(now + every as u64 * 60_000), every, shown: false };
    }

    /// Later: it comes back in 10 minutes.
    pub fn later(&mut self, cfg: &NudgesConfig, k: Kind, now: u64) {
        let every = cfg.get(k).every.clamp(EVERY.0, EVERY.1);
        self.slots[k.index()] = Slot { due: Some(now + LATER_MS), every, shown: false };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    fn all_on() -> NudgesConfig {
        let mut c = NudgesConfig::default();
        for k in KINDS {
            c.set(k, Some(true), None);
        }
        c
    }

    /// Tick once a minute from `from` to `to` (minutes) and collect what fired, with the minute.
    fn run(s: &mut Scheduler, cfg: &NudgesConfig, from: u64, to: u64, wait: impl Fn(u64) -> bool) -> Vec<(u64, Kind)> {
        let mut out = Vec::new();
        for m in from..=to {
            for k in s.tick(cfg, m * MIN, wait(m)) {
                out.push((m, k));
            }
        }
        out
    }

    #[test]
    fn all_off_by_default() {
        let c = NudgesConfig::default();
        assert!(KINDS.iter().all(|k| !c.get(*k).on));
        assert_eq!((c.stretch.every, c.water.every, c.eyes.every), (60, 90, 20));
        let mut s = Scheduler::default();
        assert!(run(&mut s, &c, 0, 600, |_| false).is_empty());
    }

    #[test]
    fn each_one_comes_at_its_own_interval() {
        let c = all_on();
        let mut s = Scheduler::default();
        let mut got = Vec::new();
        for m in 0..=90u64 {
            for k in s.tick(&c, m * MIN, false) {
                got.push((m, k));
                s.done(&c, k, m * MIN);
            }
        }
        assert_eq!(
            got,
            vec![(20, Kind::Eyes), (40, Kind::Eyes), (60, Kind::Stretch), (60, Kind::Eyes), (80, Kind::Eyes), (90, Kind::Water)]
        );
    }

    #[test]
    fn later_means_ten_minutes_and_a_shown_nudge_does_not_repeat() {
        let mut c = NudgesConfig::default();
        c.set(Kind::Water, Some(true), Some(30));
        let mut s = Scheduler::default();
        let got = run(&mut s, &c, 0, 45, |_| false);
        assert_eq!(got, vec![(30, Kind::Water)], "shown once, not every tick");
        s.later(&c, Kind::Water, 45 * MIN);
        let got = run(&mut s, &c, 46, 70, |_| false);
        assert_eq!(got, vec![(55, Kind::Water)]);
    }

    #[test]
    fn waiting_stops_the_clock() {
        let mut c = NudgesConfig::default();
        c.set(Kind::Stretch, Some(true), Some(60));
        let mut s = Scheduler::default();
        // 30 minutes pass, then 45 minutes of focus work, then free again.
        let got = run(&mut s, &c, 0, 200, |m| (30..75).contains(&m));
        // 30 minutes counted before the wait and 30 after it: due 45 minutes late.
        assert_eq!(got, vec![(105, Kind::Stretch)]);
    }

    #[test]
    fn nothing_comes_up_while_waiting_however_long() {
        let c = all_on();
        let mut s = Scheduler::default();
        assert!(run(&mut s, &c, 0, 500, |_| true).is_empty());
        // Free again: a whole interval has to pass first.
        let got = run(&mut s, &c, 501, 530, |_| false);
        assert_eq!(got, vec![(520, Kind::Eyes)]);
    }

    #[test]
    fn a_long_gap_such_as_sleep_does_not_count() {
        let mut c = NudgesConfig::default();
        c.set(Kind::Eyes, Some(true), Some(20));
        let mut s = Scheduler::default();
        assert!(s.tick(&c, 0, false).is_empty());
        assert!(s.tick(&c, 10 * MIN, false).is_empty(), "one tick after a long gap");
        // The ten minutes of silence were not counted: due at 30, not 20.
        assert_eq!(run(&mut s, &c, 11, 40, |_| false), vec![(30, Kind::Eyes)]);
    }

    #[test]
    fn changing_the_interval_or_switching_off_reschedules() {
        let mut c = NudgesConfig::default();
        c.set(Kind::Eyes, Some(true), Some(20));
        let mut s = Scheduler::default();
        run(&mut s, &c, 0, 10, |_| false);
        c.set(Kind::Eyes, None, Some(30));
        // Rescheduled at minute 11: due at 41.
        let got = run(&mut s, &c, 11, 60, |_| false);
        assert_eq!(got, vec![(41, Kind::Eyes)]);
        c.set(Kind::Eyes, Some(false), None);
        assert!(run(&mut s, &c, 61, 300, |_| false).is_empty());
    }

    #[test]
    fn intervals_are_held_to_their_limits() {
        let mut c = NudgesConfig::default();
        c.set(Kind::Water, None, Some(1));
        assert_eq!(c.water.every, 5);
        c.set(Kind::Water, None, Some(9999));
        assert_eq!(c.water.every, 240);
    }
}
