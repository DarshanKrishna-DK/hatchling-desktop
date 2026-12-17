//! Pomodoro rounds: work, a short break, work, a short break ... then a long break.
//!
//! This is only the schedule. The clock itself is `focus::Timer`; the planner asks this what
//! comes next whenever a phase ends, so the timer stays on the app side as before.

use crate::focus::{End, How};
use serde::{Deserialize, Serialize};

/// The four numbers the user can set, with the limits they are held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PomodoroConfig {
    /// Work rounds before the long break.
    pub rounds: u32,
    /// Minutes of work.
    pub work: u32,
    /// Minutes of short break.
    pub short: u32,
    /// Minutes of long break.
    pub long: u32,
}

pub const ROUNDS: (u32, u32) = (2, 8);
pub const WORK: (u32, u32) = (5, 90);
pub const SHORT: (u32, u32) = (1, 30);
pub const LONG: (u32, u32) = (5, 60);

impl Default for PomodoroConfig {
    fn default() -> Self {
        Self { rounds: 4, work: 25, short: 5, long: 15 }
    }
}

impl PomodoroConfig {
    /// The same numbers, each held inside its limits.
    pub fn clamped(self) -> Self {
        Self {
            rounds: self.rounds.clamp(ROUNDS.0, ROUNDS.1),
            work: self.work.clamp(WORK.0, WORK.1),
            short: self.short.clamp(SHORT.0, SHORT.1),
            long: self.long.clamp(LONG.0, LONG.1),
        }
    }
}

/// What comes next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// A break of this many minutes (`long` after the last round).
    Break { minutes: u32, long: bool },
    /// Work of this many minutes, in round `round`.
    Work { minutes: u32, round: u32 },
    /// All rounds are done.
    Finished,
}

/// A run of rounds that is going on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub cfg: PomodoroConfig,
    /// The round of the work (or the break that follows it), from 1.
    pub round: u32,
}

impl Plan {
    pub fn new(cfg: PomodoroConfig) -> Self {
        Self { cfg: cfg.clamped(), round: 1 }
    }

    /// The first step: work in round 1.
    pub fn first(&self) -> Next {
        Next::Work { minutes: self.cfg.work, round: 1 }
    }

    /// A phase ended: what happens now? `None` means the plan is over and nothing follows
    /// (it was stopped, or finished).
    pub fn after(&mut self, end: &End) -> Option<Next> {
        match end {
            End::Focus { how: How::Stopped, .. } | End::Break { how: How::Stopped } => None,
            End::Focus { .. } => {
                let long = self.round >= self.cfg.rounds;
                Some(Next::Break { minutes: if long { self.cfg.long } else { self.cfg.short }, long })
            }
            End::Break { .. } => {
                if self.round >= self.cfg.rounds {
                    Some(Next::Finished)
                } else {
                    self.round += 1;
                    Some(Next::Work { minutes: self.cfg.work, round: self.round })
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(how: How) -> End {
        End::Focus { secs: 1500, minutes: 25, how }
    }
    fn rest(how: How) -> End {
        End::Break { how }
    }

    #[test]
    fn four_rounds_then_a_long_break() {
        let mut p = Plan::new(PomodoroConfig::default());
        assert_eq!(p.first(), Next::Work { minutes: 25, round: 1 });
        for round in 1..=3 {
            assert_eq!(p.after(&work(How::Done)), Some(Next::Break { minutes: 5, long: false }));
            assert_eq!(p.after(&rest(How::Done)), Some(Next::Work { minutes: 25, round: round + 1 }));
        }
        assert_eq!(p.round, 4);
        assert_eq!(p.after(&work(How::Done)), Some(Next::Break { minutes: 15, long: true }));
        assert_eq!(p.after(&rest(How::Done)), Some(Next::Finished));
    }

    #[test]
    fn skipping_a_break_goes_on_like_a_finished_one() {
        let mut p = Plan::new(PomodoroConfig::default());
        p.after(&work(How::Done));
        assert_eq!(p.after(&rest(How::Skipped)), Some(Next::Work { minutes: 25, round: 2 }));
        // Skipping the work counts as the end of that round too.
        assert_eq!(p.after(&work(How::Skipped)), Some(Next::Break { minutes: 5, long: false }));
    }

    #[test]
    fn stopping_ends_the_rounds() {
        let mut p = Plan::new(PomodoroConfig::default());
        assert_eq!(p.after(&work(How::Stopped)), None);
        assert_eq!(p.after(&rest(How::Stopped)), None);
        assert_eq!(p.round, 1, "a stop does not move on");
    }

    #[test]
    fn the_numbers_stay_inside_their_limits() {
        let c = PomodoroConfig { rounds: 99, work: 0, short: 500, long: 1 }.clamped();
        assert_eq!(c, PomodoroConfig { rounds: 8, work: 5, short: 30, long: 5 });
        let c = PomodoroConfig { rounds: 0, work: 1000, short: 0, long: 1000 }.clamped();
        assert_eq!(c, PomodoroConfig { rounds: 2, work: 90, short: 1, long: 60 });
        assert_eq!(PomodoroConfig::default().clamped(), PomodoroConfig::default());
    }

    #[test]
    fn two_rounds_have_one_short_break() {
        let mut p = Plan::new(PomodoroConfig { rounds: 2, work: 10, short: 2, long: 8 });
        assert_eq!(p.after(&work(How::Done)), Some(Next::Break { minutes: 2, long: false }));
        assert_eq!(p.after(&rest(How::Done)), Some(Next::Work { minutes: 10, round: 2 }));
        assert_eq!(p.after(&work(How::Done)), Some(Next::Break { minutes: 8, long: true }));
        assert_eq!(p.after(&rest(How::Done)), Some(Next::Finished));
    }
}
