//! Turns what the classifier hears into the mascot's reactions.
//!
//! Every analysis step (about twice a second) brings a fresh set of cue scores (laughter,
//! crying, tender music, an explosion and so on, each 0 to 1). The mapper smooths them, asks
//! for a cue to last before it counts, and then picks a reaction with some randomness. Global
//! and per reaction cooldowns keep it from fidgeting: it watches with an invested look most of
//! the time and reacts when something clearly happens. Pure apart from a seeded random number
//! generator, so it is easy to test.

use super::yamnet;

/// Cue scores for one analysis step, each 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Cues {
    pub laugh: f32,
    pub cry: f32,
    pub sad_music: f32,
    pub tender: f32,
    pub happy_music: f32,
    pub exciting: f32,
    pub cheer: f32,
    /// Music with a beat: dance, disco, pop, hip hop, electronic.
    pub dance: f32,
    pub music: f32,
    pub scary: f32,
    pub scream: f32,
    /// Explosion, gunshot, boom, bang, crash, thunder, fireworks.
    pub bang: f32,
    /// Grand music: orchestra, choir, soundtrack.
    pub grand: f32,
    pub speech: f32,
    /// Loudness of the step in dBFS (-100 for silence).
    pub level_db: f32,
    /// How much louder this step is than the recent past, in dB (0 when quieter).
    pub jump_db: f32,
    /// Estimated tempo of the music, if there is a clear beat.
    pub bpm: Option<f32>,
}

/// Class groups by AudioSet display name. A group's score is the highest of its classes.
const GROUPS: &[(&str, &[&str])] = &[
    ("laugh", &["Laughter", "Baby laughter", "Giggle", "Snicker", "Belly laugh", "Chuckle, chortle"]),
    ("cry", &["Crying, sobbing", "Baby cry, infant cry", "Whimper", "Wail, moan"]),
    ("sad_music", &["Sad music"]),
    ("tender", &["Tender music", "Lullaby", "Wedding music"]),
    ("happy_music", &["Happy music"]),
    ("exciting", &["Exciting music"]),
    ("cheer", &["Cheering", "Applause", "Clapping"]),
    (
        "dance",
        &[
            "Dance music", "Disco", "Pop music", "Hip hop music", "Electronic music", "House music", "Techno",
            "Drum and bass", "Electronica", "Electronic dance music", "Trance music", "Salsa music",
            "Music of Latin America", "Music of Bollywood", "Funk", "Reggae", "Rock and roll",
        ],
    ),
    ("music", &["Music"]),
    ("scary", &["Scary music", "Angry music"]),
    ("scream", &["Screaming", "Gasp"]),
    (
        "bang",
        &[
            "Explosion", "Gunshot, gunfire", "Machine gun", "Boom", "Bang", "Smash, crash", "Thunder", "Fireworks",
            "Shatter", "Burst, pop",
        ],
    ),
    ("grand", &["Orchestra", "Choir", "Soundtrack music", "Theme music"]),
    ("speech", &["Speech"]),
];

/// Class indices per group, resolved once against the model's class map.
pub struct Groups(Vec<Vec<usize>>);

impl Groups {
    pub fn new() -> Self {
        Self(GROUPS.iter().map(|(_, names)| names.iter().filter_map(|n| yamnet::class_index(n)).collect()).collect())
    }

    /// Fill the class based fields of `Cues` from the model's 521 scores.
    pub fn cues(&self, scores: &[f32]) -> Cues {
        let g = |i: usize| self.0[i].iter().map(|&k| scores[k]).fold(0.0f32, f32::max);
        Cues {
            laugh: g(0),
            cry: g(1),
            sad_music: g(2),
            tender: g(3),
            happy_music: g(4),
            exciting: g(5),
            cheer: g(6),
            dance: g(7),
            music: g(8),
            scary: g(9),
            scream: g(10),
            bang: g(11),
            grand: g(12),
            speech: g(13),
            ..Cues::default()
        }
    }
}

/// One reaction for the mascot window.
#[derive(Debug, Clone, PartialEq)]
pub struct Reaction {
    /// A mascot state: laugh, cry, love, shy, cheer, clap, dance, shocked, scared, nervous, awe,
    /// yawn, bounce or celebrate.
    pub name: &'static str,
    /// 0.3 to 1: how strongly the cue was there.
    pub intensity: f32,
    /// How long to hold a looping state before going back to watching, in ms. 0 for one-shots.
    pub hold_ms: u32,
    /// Tempo for dancing, when the music has a clear beat.
    pub bpm: Option<f32>,
    /// The same looping reaction again while it is still playing: extend it, do not restart it.
    pub again: bool,
}

/// A tiny xorshift generator, seeded, so tests are repeatable.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    pub fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Gap after any reaction before the next one (seconds). A sudden bang may cut in sooner.
pub const GLOBAL_GAP: f64 = 6.0;
/// Seconds after play or resume before a loudness jump alone can startle it.
const SETTLE: f64 = 6.0;
const BANG_GAP: f64 = 2.5;
/// With nothing to react to for this long, a quiet moment may bring a yawn or a moment of awe.
const QUIET_AFTER: f64 = 150.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Shock,
    Laugh,
    Cry,
    Fear,
    Love,
    Cheer,
    Dance,
    Happy,
    Awe,
    Quiet,
}

const KINDS: [Kind; 10] =
    [Kind::Shock, Kind::Laugh, Kind::Cry, Kind::Fear, Kind::Love, Kind::Cheer, Kind::Dance, Kind::Happy, Kind::Awe, Kind::Quiet];

impl Kind {
    /// Per reaction cooldown in seconds (jittered by up to 25 percent).
    fn cooldown(self) -> f64 {
        match self {
            Kind::Shock => 12.0,
            Kind::Laugh => 12.0,
            Kind::Cry => 35.0,
            Kind::Fear => 20.0,
            Kind::Love => 45.0,
            Kind::Cheer => 20.0,
            Kind::Dance => 40.0,
            Kind::Happy => 30.0,
            Kind::Awe => 60.0,
            Kind::Quiet => 240.0,
        }
    }
}

/// A loop reaction in progress.
#[derive(Debug, Clone)]
struct Active {
    kind: Kind,
    name: &'static str,
    until: f64,
}

#[derive(Debug, Clone)]
pub struct Mapper {
    rng: Rng,
    smooth: Cues,
    /// Steps in a row each cue has been over its threshold.
    streak: [u32; 10],
    last: [f64; 10],
    cooldown: [f64; 10],
    last_any: f64,
    /// When the last step was louder than near silence, and when listening began.
    started: f64,
    active: Option<Active>,
    /// Recent loudness, for crescendo detection: (time, smoothed level).
    levels: Vec<(f64, f32)>,
}

fn idx(k: Kind) -> usize {
    KINDS.iter().position(|x| *x == k).unwrap()
}

impl Mapper {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: Rng::new(seed),
            smooth: Cues { level_db: -100.0, ..Cues::default() },
            streak: [0; 10],
            last: [f64::NEG_INFINITY; 10],
            cooldown: [0.0; 10],
            last_any: f64::NEG_INFINITY,
            started: f64::NAN,
            active: None,
            levels: Vec::new(),
        }
    }

    /// Forget the scene (after a pause or a new video), keeping cooldowns.
    pub fn reset(&mut self) {
        self.smooth = Cues { level_db: -100.0, ..Cues::default() };
        self.streak = [0; 10];
        self.active = None;
        self.levels.clear();
        self.started = f64::NAN;
    }

    fn ready(&self, k: Kind, now: f64) -> bool {
        let gap = if k == Kind::Shock { BANG_GAP } else { GLOBAL_GAP };
        now - self.last[idx(k)] >= self.cooldown[idx(k)] && now - self.last_any >= gap
    }

    fn fire(&mut self, k: Kind, name: &'static str, strength: f32, hold: f64, now: f64) -> Reaction {
        let i = idx(k);
        self.last[i] = now;
        self.cooldown[i] = k.cooldown() * (0.85 + 0.4 * self.rng.next() as f64);
        self.last_any = now;
        self.streak = [0; 10];
        let intensity = strength.clamp(0.3, 1.0);
        let hold_ms = if hold > 0.0 {
            self.active = Some(Active { kind: k, name, until: now + hold });
            (hold * 1000.0) as u32
        } else {
            self.active = None;
            0
        };
        let bpm = if k == Kind::Dance { self.smooth.bpm } else { None };
        Reaction { name, intensity, hold_ms, bpm, again: false }
    }

    /// Feed one analysis step at time `now` (seconds). Returns a reaction now and then.
    pub fn step(&mut self, c: &Cues, now: f64) -> Option<Reaction> {
        if self.started.is_nan() {
            self.started = now;
        }
        // Smooth: fast cues (laughs, bangs) follow quickly, moods (music) build up slowly.
        let s = &mut self.smooth;
        let mix = |old: f32, new: f32, a: f32| old + a * (new - old);
        s.laugh = mix(s.laugh, c.laugh, 0.6);
        s.cry = mix(s.cry, c.cry, 0.5);
        s.sad_music = mix(s.sad_music, c.sad_music, 0.35);
        s.tender = mix(s.tender, c.tender, 0.35);
        s.happy_music = mix(s.happy_music, c.happy_music, 0.35);
        s.exciting = mix(s.exciting, c.exciting, 0.35);
        s.cheer = mix(s.cheer, c.cheer, 0.55);
        s.dance = mix(s.dance, c.dance, 0.3);
        s.music = mix(s.music, c.music, 0.3);
        s.scary = mix(s.scary, c.scary, 0.35);
        s.scream = mix(s.scream, c.scream, 0.6);
        s.grand = mix(s.grand, c.grand, 0.3);
        s.speech = mix(s.speech, c.speech, 0.4);
        s.level_db = if s.level_db <= -99.0 { c.level_db } else { mix(s.level_db, c.level_db, 0.3) };
        if c.bpm.is_some() {
            s.bpm = c.bpm;
        }
        let s = *s;
        self.levels.push((now, s.level_db));
        self.levels.retain(|(t, _)| now - *t <= 8.0);

        // Which cues are present this step, with their strength (0 to 1 above the threshold).
        let over = |v: f32, th: f32| if v >= th { ((v - th) / (1.0 - th)).min(1.0) * 0.7 + 0.3 } else { 0.0 };
        // A big sudden jump in loudness counts too, unless it is someone starting to talk, laugh,
        // cry or clap (those have their own reactions).
        let voiced = c.speech + c.laugh + c.cry + c.cheer;
        // Not in the first seconds after play or resume: the sound coming back is no surprise.
        let settled = now - self.started >= SETTLE;
        let sudden = settled && c.jump_db >= 20.0 && c.level_db > -25.0 && voiced < 0.3;
        // Applause and laughter can score a little as bangs: a bang must be the loudest idea.
        let bang_cue = if c.bang >= c.cheer.max(c.laugh) { over(c.bang, 0.35) } else { 0.0 };
        let bang = bang_cue.max(if sudden { 0.6 } else { 0.0 });
        // A steady beat under strong music, without talking over it, is music to dance to, even
        // when the model does not name it dance music.
        let beat = c.bpm.is_some() && s.music >= 0.6 && s.speech < 0.3;
        let crescendo = self
            .levels
            .first()
            .map(|(_, l)| s.level_db - l >= 8.0 && s.level_db > -30.0)
            .unwrap_or(false);
        let quiet_long = now - self.last_any.max(self.started) >= QUIET_AFTER && s.level_db < -40.0;
        let present: [f32; 10] = [
            bang,
            over(s.laugh, 0.3),
            over(s.cry, 0.25).max(over(s.sad_music, 0.35)),
            over(s.scream, 0.3).max(over(s.scary, 0.3)),
            over(s.tender, 0.3),
            over(s.cheer, 0.3).max(over(s.exciting, 0.45)),
            if s.music >= 0.45 { over(s.dance, 0.3) } else { 0.0 }.max(if beat { over(s.music, 0.6) * 0.8 } else { 0.0 }),
            over(s.happy_music, 0.35),
            if crescendo { over(s.grand, 0.3).max(over(s.exciting, 0.3)) } else { 0.0 },
            if quiet_long { 0.4 } else { 0.0 },
        ];
        // Steps in a row a cue must last before it counts (a step is about half a second).
        const NEED: [u32; 10] = [1, 2, 3, 2, 4, 2, 6, 4, 1, 1];
        for (i, p) in present.iter().enumerate() {
            self.streak[i] = if *p > 0.0 { self.streak[i] + 1 } else { 0 };
        }

        // A loop reaction in progress: extend it while its cue holds, unless a bang cuts in.
        if let Some(a) = self.active.clone() {
            if now < a.until {
                if bang > 0.0 && a.kind != Kind::Shock && self.ready(Kind::Shock, now) {
                    // fall through to the bang below
                } else {
                    let i = idx(a.kind);
                    if present[i] > 0.0 && a.until - now < 1.5 {
                        let extra = 3.0;
                        self.active.as_mut().unwrap().until = a.until + extra;
                        return Some(Reaction {
                            name: a.name,
                            intensity: present[i],
                            hold_ms: ((a.until + extra - now) * 1000.0) as u32,
                            bpm: if a.kind == Kind::Dance { s.bpm } else { None },
                            again: true,
                        });
                    }
                    return None;
                }
            } else {
                self.active = None;
            }
        }

        // The strongest cue that lasted long enough and is off cooldown.
        let mut best: Option<(Kind, f32)> = None;
        for (i, k) in KINDS.iter().enumerate() {
            let p = present[i];
            if p > 0.0 && self.streak[i] >= NEED[i] && self.ready(*k, now) {
                // Bangs and laughs win ties; a mood never beats a moment.
                let weight = match k {
                    Kind::Shock => p + 0.5,
                    Kind::Laugh | Kind::Fear => p + 0.2,
                    _ => p,
                };
                if best.is_none_or(|(_, w)| weight > w) {
                    best = Some((*k, weight));
                }
            }
        }
        let (kind, _) = best?;
        let p = present[idx(kind)];
        // Not every cue gets a reaction: stronger cues more often. A miss waits a little.
        let chance = if kind == Kind::Shock { 0.9 } else { 0.45 + 0.5 * p };
        if self.rng.next() > chance {
            self.last[idx(kind)] = now;
            self.cooldown[idx(kind)] = 3.0;
            self.streak[idx(kind)] = 0;
            return None;
        }
        let r = self.rng.next();
        let reaction = match kind {
            Kind::Shock => {
                if s.scary > 0.25 && r < 0.5 {
                    self.fire(kind, "scared", p, 2.5, now)
                } else {
                    self.fire(kind, "shocked", p, 0.0, now)
                }
            }
            Kind::Laugh => {
                if p > 0.75 && r < 0.2 {
                    self.fire(kind, "clap", p, 0.0, now)
                } else {
                    self.fire(kind, "laugh", p, 0.0, now)
                }
            }
            Kind::Cry => self.fire(kind, "cry", p, 4.0 + 4.0 * p as f64, now),
            Kind::Fear => {
                if s.scream > 0.3 || p > 0.7 {
                    self.fire(kind, "scared", p, 3.0 + 2.0 * p as f64, now)
                } else {
                    self.fire(kind, "nervous", p, 5.0, now)
                }
            }
            Kind::Love => {
                if r < 0.65 {
                    self.fire(kind, "love", p, 0.0, now)
                } else {
                    self.fire(kind, "shy", p, 0.0, now)
                }
            }
            Kind::Cheer => {
                if s.cheer > 0.6 && s.exciting > 0.4 && r < 0.3 {
                    self.fire(kind, "celebrate", p, 0.0, now)
                } else if s.cheer >= s.exciting && r < 0.6 {
                    self.fire(kind, "clap", p, 0.0, now)
                } else {
                    self.fire(kind, "cheer", p, 0.0, now)
                }
            }
            Kind::Dance => self.fire(kind, "dance", p, 6.0 + 4.0 * p as f64, now),
            Kind::Happy => {
                if r < 0.5 {
                    self.fire(kind, "bounce", p, 0.0, now)
                } else {
                    self.fire(kind, "cheer", p * 0.7, 0.0, now)
                }
            }
            Kind::Awe => self.fire(kind, "awe", p, 0.0, now),
            Kind::Quiet => {
                if r < 0.5 {
                    self.fire(kind, "yawn", 0.4, 0.0, now)
                } else {
                    self.fire(kind, "awe", 0.4, 0.0, now)
                }
            }
        };
        Some(reaction)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> Cues {
        Cues { level_db: -30.0, speech: 0.6, ..Cues::default() }
    }

    #[test]
    fn sound_coming_back_after_resume_is_no_shock() {
        let mut m = Mapper::new(9);
        feed(&mut m, quiet(), 0.0, 20.0);
        m.reset();
        let r = feed(&mut m, Cues { level_db: -12.0, jump_db: 30.0, ..Cues::default() }, 20.0, 24.0);
        assert!(r.is_empty(), "{:?}", names(&r));
    }

    #[test]
    fn laughter_starting_after_silence_is_no_shock() {
        let mut m = Mapper::new(5);
        feed(&mut m, Cues { level_db: -61.0, ..Cues::default() }, 0.0, 6.0);
        let r = feed(&mut m, Cues { level_db: -19.0, jump_db: 42.0, laugh: 0.3, speech: 0.33, ..Cues::default() }, 6.0, 7.0);
        assert!(!r.iter().any(|x| x.name == "shocked"), "{:?}", names(&r));
    }

    #[test]
    fn applause_that_scores_a_little_as_a_bang_is_no_shock() {
        let mut m = Mapper::new(6);
        let r = feed(&mut m, Cues { level_db: -10.0, cheer: 0.6, bang: 0.4, ..Cues::default() }, 0.0, 20.0);
        assert!(!r.iter().any(|x| x.name == "shocked"), "{:?}", names(&r));
    }

    #[test]
    fn a_steady_beat_under_music_makes_it_dance_at_that_tempo() {
        let mut got = None;
        for seed in 0..6 {
            let mut m = Mapper::new(seed);
            let r = feed(&mut m, Cues { level_db: -20.0, music: 0.97, bpm: Some(125.0), ..Cues::default() }, 0.0, 30.0);
            if let Some(d) = r.iter().find(|x| x.name == "dance") {
                got = Some(d.bpm);
                break;
            }
        }
        assert_eq!(got, Some(Some(125.0)));
    }

    #[test]
    fn talking_after_a_quiet_moment_is_no_shock() {
        let mut m = Mapper::new(4);
        feed(&mut m, Cues { level_db: -60.0, ..Cues::default() }, 0.0, 6.0);
        let r = feed(&mut m, Cues { level_db: -12.0, jump_db: 30.0, speech: 0.9, ..Cues::default() }, 6.0, 7.0);
        assert!(r.is_empty(), "{:?}", names(&r));
    }

    /// Feed `cues` every 0.5 s from `from` to `to` and collect the reactions.
    fn feed(m: &mut Mapper, cues: Cues, from: f64, to: f64) -> Vec<Reaction> {
        let mut out = Vec::new();
        let mut t = from;
        while t < to {
            out.extend(m.step(&cues, t));
            t += 0.5;
        }
        out
    }

    fn names(r: &[Reaction]) -> Vec<&'static str> {
        r.iter().map(|r| r.name).collect()
    }

    #[test]
    fn talking_alone_brings_no_reaction() {
        let mut m = Mapper::new(7);
        assert!(feed(&mut m, quiet(), 0.0, 120.0).is_empty());
    }

    #[test]
    fn sustained_laughter_makes_it_laugh_with_cooldown() {
        for seed in 1..20 {
            let mut m = Mapper::new(seed);
            let laughs = Cues { laugh: 0.8, ..quiet() };
            let r = feed(&mut m, laughs, 0.0, 12.0);
            assert!(!r.is_empty(), "seed {seed}: no reaction to long laughter");
            assert!(r.iter().all(|x| x.name == "laugh" || x.name == "clap"), "{:?}", names(&r));
            // Never more often than the global gap.
            assert!(r.len() <= 2, "seed {seed}: too many reactions {:?}", names(&r));
        }
    }

    #[test]
    fn a_single_laugh_blip_is_ignored() {
        let mut m = Mapper::new(3);
        assert!(feed(&mut m, quiet(), 0.0, 5.0).is_empty());
        assert!(feed(&mut m, Cues { laugh: 0.9, ..quiet() }, 5.0, 5.5).is_empty());
        assert!(feed(&mut m, quiet(), 5.5, 20.0).is_empty());
    }

    #[test]
    fn explosions_shock_quickly() {
        let mut hits = 0;
        for seed in 1..30 {
            let mut m = Mapper::new(seed);
            feed(&mut m, quiet(), 0.0, 5.0);
            let r = feed(&mut m, Cues { bang: 0.7, level_db: -12.0, jump_db: 20.0, speech: 0.1, ..quiet() }, 5.0, 5.5);
            if r.first().is_some_and(|x| x.name == "shocked") {
                hits += 1;
            }
        }
        assert!(hits >= 22, "only {hits} of 29 shocked");
    }

    #[test]
    fn a_sudden_loud_onset_alone_shocks() {
        let mut m = Mapper::new(11);
        feed(&mut m, quiet(), 0.0, 5.0);
        let mut got = false;
        for i in 0..4 {
            let t = 5.0 + i as f64 * 10.0;
            let r = feed(&mut m, Cues { level_db: -10.0, jump_db: 22.0, speech: 0.1, ..quiet() }, t, t + 0.5);
            got |= r.iter().any(|x| x.name == "shocked");
            feed(&mut m, quiet(), t + 0.5, t + 10.0);
        }
        assert!(got);
    }

    #[test]
    fn sad_scene_cries_as_a_held_loop_and_extends() {
        let mut m = Mapper::new(5);
        let sad = Cues { cry: 0.7, sad_music: 0.6, music: 0.6, ..quiet() };
        let r = feed(&mut m, sad, 0.0, 30.0);
        let first = r.iter().find(|x| !x.again).expect("a cry");
        assert_eq!(first.name, "cry");
        assert!(first.hold_ms >= 4000);
        assert!(r.iter().any(|x| x.again && x.name == "cry"), "the cry is extended while the scene lasts");
        assert!(r.iter().filter(|x| !x.again).count() <= 1, "{:?}", names(&r));
    }

    #[test]
    fn dance_music_dances_with_tempo() {
        let mut m = Mapper::new(9);
        let beat = Cues { music: 0.9, dance: 0.8, happy_music: 0.2, bpm: Some(124.0), ..quiet() };
        let r = feed(&mut m, beat, 0.0, 20.0);
        let d = r.iter().find(|x| x.name == "dance").expect("dance");
        assert_eq!(d.bpm, Some(124.0));
        // Short bursts of music are not enough.
        let mut m = Mapper::new(9);
        assert!(feed(&mut m, beat, 0.0, 2.0).is_empty());
    }

    #[test]
    fn scary_music_makes_it_nervous_or_scared() {
        let mut m = Mapper::new(2);
        let r = feed(&mut m, Cues { scary: 0.6, music: 0.7, ..quiet() }, 0.0, 15.0);
        assert!(r.iter().any(|x| x.name == "nervous" || x.name == "scared"), "{:?}", names(&r));
        let mut m = Mapper::new(2);
        let r = feed(&mut m, Cues { scream: 0.8, ..quiet() }, 0.0, 6.0);
        assert_eq!(r.first().map(|x| x.name), Some("scared"));
    }

    #[test]
    fn tender_music_brings_love_or_shy() {
        let mut seen = std::collections::HashSet::new();
        for seed in 1..40 {
            let mut m = Mapper::new(seed);
            for r in feed(&mut m, Cues { tender: 0.7, music: 0.7, ..quiet() }, 0.0, 15.0) {
                seen.insert(r.name);
            }
        }
        assert!(seen.contains("love") && seen.contains("shy"), "{seen:?}");
        assert!(seen.iter().all(|n| *n == "love" || *n == "shy"), "{seen:?}");
    }

    #[test]
    fn applause_claps_or_cheers() {
        let mut seen = std::collections::HashSet::new();
        for seed in 1..40 {
            let mut m = Mapper::new(seed);
            for r in feed(&mut m, Cues { cheer: 0.8, ..quiet() }, 0.0, 8.0) {
                seen.insert(r.name);
            }
        }
        assert!(seen.contains("clap") && seen.contains("cheer"), "{seen:?}");
    }

    #[test]
    fn cooldowns_spread_reactions_out() {
        // A comedy: laughter that never stops for five minutes.
        let mut m = Mapper::new(13);
        let r = feed(&mut m, Cues { laugh: 0.9, ..quiet() }, 0.0, 300.0);
        let times: Vec<_> = {
            let mut m = Mapper::new(13);
            let mut t = 0.0;
            let mut v = Vec::new();
            while t < 300.0 {
                if m.step(&Cues { laugh: 0.9, ..quiet() }, t).is_some() {
                    v.push(t);
                }
                t += 0.5;
            }
            v
        };
        assert_eq!(r.len(), times.len());
        assert!(r.len() >= 8 && r.len() <= 30, "{} laughs in five minutes", r.len());
        for w in times.windows(2) {
            assert!(w[1] - w[0] >= GLOBAL_GAP, "{times:?}");
        }
    }

    #[test]
    fn a_long_quiet_stretch_may_yawn_or_awe() {
        let mut seen = std::collections::HashSet::new();
        for seed in 1..20 {
            let mut m = Mapper::new(seed);
            for r in feed(&mut m, Cues { level_db: -50.0, ..Cues::default() }, 0.0, 400.0) {
                seen.insert(r.name);
            }
        }
        assert!(seen.iter().all(|n| *n == "yawn" || *n == "awe") && !seen.is_empty(), "{seen:?}");
    }

    #[test]
    fn groups_resolve_against_the_class_map() {
        let g = Groups::new();
        for (i, (name, classes)) in GROUPS.iter().enumerate() {
            assert!(!g.0[i].is_empty(), "group {name} matched no class");
            let missing: Vec<_> = classes.iter().filter(|c| yamnet::class_index(c).is_none()).collect();
            assert!(missing.is_empty(), "group {name}: unknown classes {missing:?}");
        }
        let mut scores = vec![0.0; yamnet::NUM_CLASSES];
        scores[yamnet::class_index("Belly laugh").unwrap()] = 0.7;
        assert_eq!(g.cues(&scores).laugh, 0.7);
    }
}
