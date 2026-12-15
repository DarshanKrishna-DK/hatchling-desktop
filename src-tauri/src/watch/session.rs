//! The pause and protest state machine. Pure and clock driven, so it is easy to test.
//!
//! Playing for a few seconds starts a watch session. A pause that lasts longer than a short
//! grace (seeking and ad breaks flicker through "paused") makes the mascot protest. Playback
//! coming back ends the protest. After `GIVE_UP` of protest it gives up and naps; playback
//! coming back wakes it. When the media goes away the session ends.

/// What the media player reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
    Playing,
    Paused,
    /// Nothing to follow: no player, or it stopped or closed.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Off,
    /// Playing, but not long enough yet to count as watching.
    Starting,
    Watching,
    /// Paused, within the grace period.
    PauseGrace,
    Protest,
    GivenUp,
}

/// What the mascot should do, sent to the mascot window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Settle in at the bottom edge and watch.
    Start,
    /// Get angry, go to the middle and protest.
    Pause,
    /// Cheer and go back to the watching spot.
    Resume,
    /// Sigh, get bored, yawn and fall asleep.
    GiveUp,
    /// Wake up, go back and watch again.
    Wake,
    /// The media went away: go back home and carry on as usual.
    Stop,
}

impl Event {
    pub fn name(self) -> &'static str {
        match self {
            Event::Start => "start",
            Event::Pause => "pause",
            Event::Resume => "resume",
            Event::GiveUp => "giveUp",
            Event::Wake => "wake",
            Event::Stop => "stop",
        }
    }
}

/// Playing this long (seconds) starts a session. Skips hover previews and a stray autoplay.
pub const START_AFTER: f64 = 2.5;
/// A pause shorter than this is ignored.
pub const PAUSE_GRACE: f64 = 1.2;
/// Protest this long, then give up and nap.
pub const GIVE_UP: f64 = 90.0;
/// The player has to be gone this long before the session ends (players drop out briefly
/// between videos).
pub const GONE_AFTER: f64 = 4.0;

#[derive(Debug, Clone)]
pub struct Session {
    phase: Phase,
    /// When the current phase began.
    since: f64,
    /// When the player was last seen (playing or paused).
    seen: f64,
}

impl Default for Session {
    fn default() -> Self {
        Self { phase: Phase::Off, since: 0.0, seen: 0.0 }
    }
}

impl Session {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// True while the media is playing and the mascot is watching it (the time to listen).
    pub fn listening(&self) -> bool {
        self.phase == Phase::Watching
    }

    fn go(&mut self, phase: Phase, now: f64) {
        self.phase = phase;
        self.since = now;
    }

    /// End everything at once (Watch with me turned off). Returns Stop if a session was running.
    pub fn reset(&mut self, now: f64) -> Option<Event> {
        let was = self.phase;
        self.go(Phase::Off, now);
        matches!(was, Phase::Watching | Phase::PauseGrace | Phase::Protest | Phase::GivenUp).then_some(Event::Stop)
    }

    /// Feed the latest playback state. Call often (every few hundred ms).
    pub fn step(&mut self, playback: Playback, now: f64) -> Option<Event> {
        if playback != Playback::None {
            self.seen = now;
        }
        let gone = playback == Playback::None && now - self.seen >= GONE_AFTER;
        let elapsed = now - self.since;
        match (self.phase, playback) {
            (Phase::Off, Playback::Playing) => {
                self.go(Phase::Starting, now);
                None
            }
            (Phase::Off, _) => None,

            (Phase::Starting, Playback::Playing) if elapsed >= START_AFTER => {
                self.go(Phase::Watching, now);
                Some(Event::Start)
            }
            (Phase::Starting, Playback::Playing) => None,
            (Phase::Starting, _) => {
                self.go(Phase::Off, now);
                None
            }

            (Phase::Watching, Playback::Paused) => {
                self.go(Phase::PauseGrace, now);
                None
            }
            (Phase::Watching, Playback::None) if gone => {
                self.go(Phase::Off, now);
                Some(Event::Stop)
            }
            (Phase::Watching, _) => None,

            (Phase::PauseGrace, Playback::Playing) => {
                self.go(Phase::Watching, now);
                None
            }
            (Phase::PauseGrace, Playback::Paused) if elapsed >= PAUSE_GRACE => {
                self.go(Phase::Protest, now);
                Some(Event::Pause)
            }
            (Phase::PauseGrace, Playback::None) if gone => {
                self.go(Phase::Off, now);
                Some(Event::Stop)
            }
            (Phase::PauseGrace, _) => None,

            (Phase::Protest, Playback::Playing) => {
                self.go(Phase::Watching, now);
                Some(Event::Resume)
            }
            (Phase::Protest, Playback::None) if gone => {
                self.go(Phase::Off, now);
                Some(Event::Stop)
            }
            (Phase::Protest, _) if elapsed >= GIVE_UP => {
                self.go(Phase::GivenUp, now);
                Some(Event::GiveUp)
            }
            (Phase::Protest, _) => None,

            (Phase::GivenUp, Playback::Playing) => {
                self.go(Phase::Watching, now);
                Some(Event::Wake)
            }
            (Phase::GivenUp, Playback::None) if gone => {
                self.go(Phase::Off, now);
                Some(Event::Stop)
            }
            (Phase::GivenUp, _) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Playback::*;

    /// Run `playback` from `from` to `to` seconds in 0.25 s steps and collect the events.
    fn run(s: &mut Session, playback: Playback, from: f64, to: f64) -> Vec<Event> {
        let mut out = Vec::new();
        let mut t = from;
        while t < to {
            out.extend(s.step(playback, t));
            t += 0.25;
        }
        out
    }

    fn watching() -> Session {
        let mut s = Session::default();
        assert_eq!(run(&mut s, Playing, 0.0, 10.0), vec![Event::Start]);
        assert_eq!(s.phase(), Phase::Watching);
        s
    }

    #[test]
    fn a_short_preview_does_not_start() {
        let mut s = Session::default();
        assert!(run(&mut s, Playing, 0.0, 2.0).is_empty());
        assert!(run(&mut s, None, 2.0, 3.0).is_empty());
        assert_eq!(s.phase(), Phase::Off);
    }

    #[test]
    fn paused_media_we_never_saw_play_is_ignored() {
        let mut s = Session::default();
        assert!(run(&mut s, Paused, 0.0, 200.0).is_empty());
    }

    #[test]
    fn pause_protest_resume() {
        let mut s = watching();
        assert!(s.listening());
        // A seek flickers through paused for half a second: nothing happens.
        assert!(run(&mut s, Paused, 10.0, 10.5).is_empty());
        assert!(run(&mut s, Playing, 10.5, 12.0).is_empty());
        // A real pause.
        assert_eq!(run(&mut s, Paused, 12.0, 20.0), vec![Event::Pause]);
        assert_eq!(s.phase(), Phase::Protest);
        assert!(!s.listening());
        assert_eq!(run(&mut s, Playing, 20.0, 21.0), vec![Event::Resume]);
        assert!(s.listening());
    }

    #[test]
    fn long_pause_gives_up_then_wakes() {
        let mut s = watching();
        let events = run(&mut s, Paused, 10.0, 10.0 + PAUSE_GRACE + GIVE_UP + 5.0);
        assert_eq!(events, vec![Event::Pause, Event::GiveUp]);
        assert_eq!(s.phase(), Phase::GivenUp);
        // Stays asleep while paused.
        assert!(run(&mut s, Paused, 120.0, 400.0).is_empty());
        assert_eq!(run(&mut s, Playing, 400.0, 401.0), vec![Event::Wake]);
        assert_eq!(s.phase(), Phase::Watching);
    }

    #[test]
    fn closing_the_player_stops() {
        let mut s = watching();
        // Players drop out briefly between videos: no stop.
        assert!(run(&mut s, None, 10.0, 12.0).is_empty());
        assert!(run(&mut s, Playing, 12.0, 13.0).is_empty());
        assert_eq!(run(&mut s, None, 13.0, 20.0), vec![Event::Stop]);
        assert_eq!(s.phase(), Phase::Off);
    }

    #[test]
    fn closing_the_player_while_protesting_stops() {
        let mut s = watching();
        assert_eq!(run(&mut s, Paused, 10.0, 15.0), vec![Event::Pause]);
        assert_eq!(run(&mut s, None, 15.0, 25.0), vec![Event::Stop]);
    }

    #[test]
    fn reset_reports_stop_only_when_running() {
        let mut s = Session::default();
        assert_eq!(s.reset(0.0), Option::None);
        let mut s = watching();
        assert_eq!(s.reset(11.0), Some(Event::Stop));
        assert_eq!(s.phase(), Phase::Off);
    }
}
