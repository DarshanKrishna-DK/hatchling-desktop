//! The focus coach's timer: a focus session, then an optional break. Times are milliseconds
//! since 1970, so the mascot's progress ring can be drawn smoothly from them.
//!
//! The timer lives on the app side, not in the page, so it keeps time while the page is busy.

use serde::Serialize;

pub const MIN_MINUTES: u32 = 1;
pub const MAX_MINUTES: u32 = 180;
pub const BREAK_MINUTES: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    #[default]
    Idle,
    Focus,
    Break,
}

/// What the page is told.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Timer {
    pub phase: Phase,
    /// The whole length of this phase.
    pub total_ms: u64,
    /// When it ends, while it runs.
    pub ends_at: u64,
    /// Time left while paused.
    pub paused_left: Option<u64>,
    /// Pomodoro rounds: the round this phase belongs to (from 1) and how many there are; 0 when
    /// no rounds run. long marks the long break.
    pub round: u32,
    pub rounds: u32,
    pub long: bool,
}

/// A phase that came to an end, and how.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "event")]
pub enum End {
    /// A focus session ended: by itself (`done`), skipped or stopped. `secs` were focused.
    Focus { secs: u64, minutes: u32, how: How },
    /// A break ended.
    Break { how: How },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    Done,
    Skipped,
    Stopped,
}

impl End {
    /// Counts as a session: it ran to the end, or was skipped after a minute or more.
    pub fn session(&self) -> bool {
        matches!(self, End::Focus { how: How::Done, .. }) || matches!(self, End::Focus { how: How::Skipped, secs, .. } if *secs >= 60)
    }
}

impl Timer {
    pub fn left(&self, now: u64) -> u64 {
        match self.paused_left {
            Some(l) => l,
            None => self.ends_at.saturating_sub(now),
        }
    }

    fn begin(&mut self, phase: Phase, minutes: u32, now: u64) {
        let total = minutes.clamp(MIN_MINUTES, MAX_MINUTES) as u64 * 60_000;
        *self = Timer { phase, total_ms: total, ends_at: now + total, paused_left: None, round: 0, rounds: 0, long: false };
    }

    /// Start a focus session. Whatever ran before ends without counting.
    pub fn start(&mut self, minutes: u32, now: u64) {
        self.begin(Phase::Focus, minutes, now);
    }

    pub fn start_break(&mut self, minutes: u32, now: u64) {
        self.begin(Phase::Break, minutes, now);
    }

    pub fn pause(&mut self, now: u64) -> bool {
        if self.phase == Phase::Idle || self.paused_left.is_some() {
            return false;
        }
        self.paused_left = Some(self.ends_at.saturating_sub(now));
        true
    }

    pub fn resume(&mut self, now: u64) -> bool {
        let Some(left) = self.paused_left.take() else { return false };
        self.ends_at = now + left;
        true
    }

    fn end(&mut self, now: u64, how: How) -> Option<End> {
        let left = self.left(now);
        let out = match self.phase {
            Phase::Idle => None,
            Phase::Focus => {
                let secs = self.total_ms.saturating_sub(left) / 1000;
                Some(End::Focus { secs, minutes: (self.total_ms / 60_000) as u32, how })
            }
            Phase::Break => Some(End::Break { how }),
        };
        *self = Timer::default();
        out
    }

    /// The phase ran out.
    pub fn tick(&mut self, now: u64) -> Option<End> {
        if self.phase == Phase::Idle || self.paused_left.is_some() || now < self.ends_at {
            return None;
        }
        self.end(now, How::Done)
    }

    /// Skip: a focus session ends now (the time so far counts), a break ends now.
    pub fn skip(&mut self, now: u64) -> Option<End> {
        self.end(now, How::Skipped)
    }

    /// Stop: everything ends. Focus time so far still counts, but not as a session.
    pub fn stop(&mut self, now: u64) -> Option<End> {
        self.end(now, How::Stopped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    #[test]
    fn a_session_runs_to_the_end() {
        let mut t = Timer::default();
        t.start(25, 1_000);
        assert_eq!(t.phase, Phase::Focus);
        assert!(t.tick(1_000 + 25 * MIN - 1).is_none());
        let end = t.tick(1_000 + 25 * MIN).unwrap();
        assert_eq!(end, End::Focus { secs: 25 * 60, minutes: 25, how: How::Done });
        assert!(end.session());
        assert_eq!(t.phase, Phase::Idle);
    }

    #[test]
    fn a_pause_stops_the_clock() {
        let mut t = Timer::default();
        t.start(25, 0);
        assert!(t.pause(10 * MIN));
        assert!(!t.pause(11 * MIN), "pausing twice does nothing");
        // An hour away does not end it.
        assert!(t.tick(70 * MIN).is_none());
        assert_eq!(t.left(70 * MIN), 15 * MIN);
        assert!(t.resume(70 * MIN));
        assert!(t.tick(84 * MIN).is_none());
        assert!(matches!(t.tick(85 * MIN), Some(End::Focus { how: How::Done, secs: 1500, .. })));
    }

    #[test]
    fn skip_and_stop() {
        let mut t = Timer::default();
        t.start(50, 0);
        let skipped = t.skip(20 * MIN).unwrap();
        assert_eq!(skipped, End::Focus { secs: 20 * 60, minutes: 50, how: How::Skipped });
        assert!(skipped.session());
        t.start(50, 0);
        let stopped = t.stop(30 * 1000).unwrap();
        assert!(!stopped.session(), "stopped is not a session");
        assert_eq!(t.phase, Phase::Idle);
        // A skip in the first minute is not a session either.
        t.start(25, 0);
        assert!(!t.skip(20_000).unwrap().session());
        assert!(t.stop(0).is_none(), "nothing to stop");
    }

    #[test]
    fn a_break_ends_by_itself_or_by_skip() {
        let mut t = Timer::default();
        t.start_break(BREAK_MINUTES, 0);
        assert_eq!(t.phase, Phase::Break);
        assert_eq!(t.tick(5 * MIN), Some(End::Break { how: How::Done }));
        t.start_break(5, 0);
        assert_eq!(t.skip(MIN), Some(End::Break { how: How::Skipped }));
    }

    #[test]
    fn the_length_stays_sensible() {
        let mut t = Timer::default();
        t.start(0, 0);
        assert_eq!(t.total_ms, MIN);
        t.start(10_000, 0);
        assert_eq!(t.total_ms, 180 * MIN);
    }
}
