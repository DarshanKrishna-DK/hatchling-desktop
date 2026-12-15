//! The listening loop's signal side: keeps the last second of 16 kHz audio, and every half
//! second runs YAMNet on it and measures loudness, sudden jumps in loudness and the tempo.

use super::react::{Cues, Groups};
use super::yamnet::{SAMPLE_RATE, WINDOW, Yamnet};

/// New audio between two analysis steps (0.5 s).
pub const HOP: usize = SAMPLE_RATE / 2;
/// Below this level (dBFS) the window counts as silent and the model is not run.
const SILENT_DB: f32 = -62.0;
/// Onset envelope rate (frames per second) and length for tempo estimation.
const ENV_RATE: usize = 100;
const ENV_LEN: usize = 6 * ENV_RATE;

pub struct Listener {
    model: Yamnet,
    groups: Groups,
    buf: Vec<f32>,
    fresh: usize,
    /// Recent 0.25 s levels in dB, for jump detection.
    recent: Vec<f32>,
    /// Onset strength at 100 Hz, for tempo.
    env: Vec<f32>,
    carry: Vec<f32>,
    last_energy: f32,
    /// How long the last inference took, for the status line and CPU checks.
    pub last_infer_ms: f32,
}

pub fn db(rms: f32) -> f32 {
    if rms <= 1e-5 { -100.0 } else { 20.0 * rms.log10() }
}

fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

impl Listener {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            model: Yamnet::load()?,
            groups: Groups::new(),
            buf: Vec::with_capacity(WINDOW + HOP * 2),
            fresh: 0,
            recent: Vec::new(),
            env: Vec::new(),
            carry: Vec::new(),
            last_energy: 0.0,
            last_infer_ms: 0.0,
        })
    }

    /// Forget the audio (after a pause), keep the model.
    pub fn clear(&mut self) {
        self.buf.clear();
        self.fresh = 0;
        self.recent.clear();
        self.env.clear();
        self.carry.clear();
    }

    /// Add 16 kHz samples. Returns the cues for each completed half second step (usually zero
    /// or one; more only if the caller fell behind, and then only the newest is analysed).
    pub fn push(&mut self, samples: &[f32]) -> Option<Cues> {
        // Onset envelope and short levels are cheap, so track them for every sample block.
        self.carry.extend_from_slice(samples);
        let frame = SAMPLE_RATE / ENV_RATE;
        let whole = self.carry.len() / frame * frame;
        for f in self.carry[..whole].chunks(frame) {
            let e = (rms(f) + 1e-4).ln();
            self.env.push((e - self.last_energy).max(0.0));
            self.last_energy = e;
        }
        self.carry.drain(..whole);
        if self.env.len() > ENV_LEN {
            let d = self.env.len() - ENV_LEN;
            self.env.drain(..d);
        }
        self.buf.extend_from_slice(samples);
        self.fresh += samples.len();
        if self.buf.len() > WINDOW {
            let d = self.buf.len() - WINDOW;
            self.buf.drain(..d);
        }
        if self.fresh < HOP || self.buf.len() < WINDOW {
            return None;
        }
        self.fresh = 0;
        Some(self.analyse())
    }

    fn analyse(&mut self) -> Cues {
        let newest = &self.buf[WINDOW - HOP..];
        let level_db = db(rms(newest));
        // Loudness jump: the loudest quarter second of this step against the median of the last few seconds.
        let quarter = HOP / 2;
        let peak_q = newest.chunks(quarter).map(|q| db(rms(q))).fold(-100.0f32, f32::max);
        let jump_db = if self.recent.len() >= 6 {
            let mut sorted = self.recent.clone();
            sorted.sort_by(f32::total_cmp);
            (peak_q - sorted[sorted.len() / 2]).max(0.0)
        } else {
            0.0
        };
        for q in newest.chunks(quarter) {
            self.recent.push(db(rms(q)));
        }
        if self.recent.len() > 16 {
            let d = self.recent.len() - 16;
            self.recent.drain(..d);
        }

        let mut cues = if db(rms(&self.buf)) < SILENT_DB {
            Cues::default()
        } else {
            let t0 = std::time::Instant::now();
            let patch = self.model.log_mel(&self.buf);
            let scores = self.model.infer(&patch);
            self.last_infer_ms = t0.elapsed().as_secs_f32() * 1000.0;
            self.groups.cues(&scores)
        };
        cues.level_db = level_db;
        cues.jump_db = jump_db;
        cues.bpm = if cues.music > 0.4 { tempo(&self.env) } else { None };
        cues
    }
}

/// Tempo from an onset envelope at 100 Hz by autocorrelation, 70 to 180 BPM, folded into
/// 80 to 160. None when there is no clear beat.
pub fn tempo(env: &[f32]) -> Option<f32> {
    if env.len() < 3 * ENV_RATE {
        return None;
    }
    let mean = env.iter().sum::<f32>() / env.len() as f32;
    let x: Vec<f32> = env.iter().map(|v| v - mean).collect();
    let ac0: f32 = x.iter().map(|v| v * v).sum();
    if ac0 <= 1e-6 {
        return None;
    }
    let lag_min = 60 * ENV_RATE / 180;
    let lag_max = 60 * ENV_RATE / 70;
    let corr = |lag: usize| x.iter().zip(&x[lag..]).map(|(a, b)| a * b).sum::<f32>() / ac0;
    let (best, score) = (lag_min..=lag_max).map(|l| (l, corr(l))).max_by(|a, b| a.1.total_cmp(&b.1))?;
    if score < 0.25 {
        return None;
    }
    let mut bpm = 60.0 * ENV_RATE as f32 / best as f32;
    while bpm < 80.0 {
        bpm *= 2.0;
    }
    while bpm > 160.0 {
        bpm /= 2.0;
    }
    Some((bpm * 10.0).round() / 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clicks at `bpm` over noise, as an onset envelope source.
    fn clicks(bpm: f32, secs: f32) -> Vec<f32> {
        let n = (SAMPLE_RATE as f32 * secs) as usize;
        let period = (60.0 / bpm * SAMPLE_RATE as f32) as usize;
        let mut seed = 1u32;
        (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = ((seed >> 9) as f32 / (1u32 << 23) as f32 - 0.5) * 0.01;
                let k = i % period;
                noise + if k < 400 { 0.6 * (1.0 - k as f32 / 400.0) } else { 0.0 }
            })
            .collect()
    }

    #[test]
    fn finds_the_tempo_of_a_click_track() {
        for bpm in [96.0f32, 120.0, 128.0, 150.0] {
            let audio = clicks(bpm, 6.0);
            let mut env = Vec::new();
            let mut last = 0.0f32;
            for f in audio.chunks(SAMPLE_RATE / ENV_RATE) {
                let e = (rms(f) + 1e-4).ln();
                env.push((e - last).max(0.0));
                last = e;
            }
            let got = tempo(&env).expect("a tempo");
            assert!((got - bpm).abs() / bpm < 0.04, "wanted {bpm}, got {got}");
        }
    }

    #[test]
    fn steady_noise_has_no_tempo() {
        let mut seed = 7u32;
        let env: Vec<f32> = (0..600)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 9) as f32 / (1u32 << 23) as f32 * 0.05
            })
            .collect();
        assert_eq!(tempo(&env), None);
    }

    #[test]
    fn analyses_every_half_second_and_skips_silence() {
        let mut l = Listener::new().unwrap();
        let mut steps = 0;
        for _ in 0..8 {
            if let Some(c) = l.push(&vec![0.0; 4000]) {
                steps += 1;
                assert_eq!(c.level_db, -100.0);
                assert_eq!(c.laugh, 0.0);
            }
        }
        // 2 s of audio: the first step needs a full window (0.975 s), then one per 0.5 s.
        assert!((2..=3).contains(&steps), "{steps}");
    }

    #[test]
    fn a_bang_after_quiet_is_a_jump() {
        let mut l = Listener::new().unwrap();
        let quiet: Vec<f32> = (0..SAMPLE_RATE * 3).map(|i| 0.01 * ((i as f32) * 0.05).sin()).collect();
        for c in quiet.chunks(HOP) {
            l.push(c);
        }
        let bang: Vec<f32> = (0..HOP).map(|i| 0.8 * ((i as f32) * 0.3).sin()).collect();
        let c = l.push(&bang).expect("a step");
        assert!(c.jump_db > 20.0, "jump {}", c.jump_db);
    }
}

/// Developer check on real recordings, not run by default:
///   WATCH_CLIPS=dir cargo test --release clips -- --ignored --nocapture
/// Each `*.f32` file in the folder is raw little-endian float mono at 44.1 kHz (for example
/// `ffmpeg -i clip.wav -f f32le -ac 1 -ar 44100 clip.f32`). Prints the cues per step.
#[cfg(test)]
mod clips {
    use super::*;
    use crate::watch::audio::Resampler;

    #[test]
    #[ignore]
    fn clips() {
        let Some(dir) = std::env::var_os("WATCH_CLIPS") else { return };
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        for path in files.into_iter().filter(|p| p.extension().is_some_and(|e| e == "f32")) {
            let bytes = std::fs::read(&path).unwrap();
            let raw: Vec<f32> = bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            let mut r = Resampler::new(44_100);
            let mut l = Listener::new().unwrap();
            let mut lines = Vec::new();
            for chunk in raw.chunks(4410) {
                let mut out = Vec::new();
                r.push(chunk, &mut out);
                if let Some(c) = l.push(&out) {
                    let named = [
                        ("laugh", c.laugh), ("cry", c.cry), ("sad", c.sad_music), ("tender", c.tender),
                        ("happy", c.happy_music), ("exciting", c.exciting), ("cheer", c.cheer), ("dance", c.dance),
                        ("music", c.music), ("scary", c.scary), ("scream", c.scream), ("bang", c.bang),
                        ("grand", c.grand), ("speech", c.speech),
                    ];
                    let mut v: Vec<_> = named.iter().filter(|x| x.1 >= 0.15).map(|x| format!("{} {:.2}", x.0, x.1)).collect();
                    v.sort();
                    lines.push(format!("lvl {:>4.0} jump {:>3.0} {:>6.1}ms  {}", c.level_db, c.jump_db, l.last_infer_ms, v.join(", ")));
                }
            }
            println!("== {}", path.file_name().unwrap().to_string_lossy());
            for x in lines {
                println!("   {x}");
            }
        }
    }
}
