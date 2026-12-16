// Copied from the Hatchling web app (src/lib/audio/recipes.ts) so the desktop mascot sounds the same.
// The eating sounds at the end (chomp, chew, gulp, spit, cough, bloom) are for Feed me on the desktop.
/**
 * Procedural sound recipes, synthesised with Web Audio (no audio files).
 *
 * Each recipe schedules a short-lived node graph on `out` starting at `t0`.
 * Character: small, soft and toy-like. Nothing harsh: transients are
 * band-limited, envelopes have a few ms of attack, and tonal sounds sit on a
 * pentatonic scale so overlapping chimes and sparkles stay consonant.
 */

export const SFX_NAMES = [
  "tap",
  "wobble",
  "crack",
  "crackBig",
  "shellPop",
  "sparkle",
  "chime",
  "pop",
  "whoosh",
  "boop",
  "click",
  "success",
  "error",
  "chomp",
  "chew",
  "gulp",
  "spit",
  "cough",
  "bloom",
] as const;
export type SfxName = (typeof SFX_NAMES)[number];

export interface Voice {
  ctx: BaseAudioContext;
  /** Dry destination (goes to the master bus). */
  out: AudioNode;
  /** Reverb send (a short synthetic room). */
  wet: AudioNode;
  t0: number;
  /** Frequency multiplier (opts.pitch × a little random variation). */
  pitch: number;
  /** Gain multiplier. */
  volume: number;
  /** Shared white-noise buffer. */
  noise: AudioBuffer;
  rand: () => number;
}

/** Smallest level for exponential ramps (Web Audio throws on 0). */
const FLOOR = 0.0001;

/** Note frequency for a MIDI note number. */
export const midi = (n: number) => 440 * Math.pow(2, (n - 69) / 12);

/** An attack/decay envelope on a fresh GainNode. */
function env(v: Voice, t: number, peak: number, attack: number, decay: number, dest: AudioNode = v.out): GainNode {
  const g = v.ctx.createGain();
  const level = Math.max(FLOOR * 2, peak * v.volume);
  g.gain.setValueAtTime(FLOOR, t);
  g.gain.linearRampToValueAtTime(level, t + attack);
  g.gain.exponentialRampToValueAtTime(FLOOR, t + attack + decay);
  g.connect(dest);
  return g;
}

function osc(v: Voice, type: OscillatorType, freq: number, t: number, dur: number, dest: AudioNode): OscillatorNode {
  const o = v.ctx.createOscillator();
  o.type = type;
  o.frequency.setValueAtTime(freq * v.pitch, t);
  o.connect(dest);
  o.start(t);
  o.stop(t + dur + 0.05);
  return o;
}

function noise(v: Voice, t: number, dur: number, dest: AudioNode): AudioBufferSourceNode {
  const s = v.ctx.createBufferSource();
  s.buffer = v.noise;
  // Start at a random point so repeated bursts aren't identical.
  const offset = v.rand() * Math.max(0, v.noise.duration - dur - 0.05);
  s.connect(dest);
  s.start(t, offset);
  s.stop(t + dur + 0.02);
  return s;
}

function filter(v: Voice, type: BiquadFilterType, freq: number, q: number, dest: AudioNode): BiquadFilterNode {
  const f = v.ctx.createBiquadFilter();
  f.type = type;
  f.frequency.setValueAtTime(Math.min(freq * v.pitch, 18000), v.t0);
  f.Q.setValueAtTime(q, v.t0);
  f.connect(dest);
  return f;
}

/** A tiny shell-like tick: band-passed noise burst. */
function tick(v: Voice, t: number, freq: number, peak: number, decay: number, dest: AudioNode = v.out) {
  const g = env(v, t, peak, 0.001, decay, dest);
  const bp = filter(v, "bandpass", freq, 2.2, g);
  noise(v, t, decay + 0.01, bp);
}

/** A bell partial pair (FM): carrier + modulator with decaying index. */
function bell(v: Voice, t: number, freq: number, peak: number, decay: number, ratio = 2, index = 1.2, wetAmount = 0.5) {
  const out = env(v, t, peak, 0.004, decay);
  const send = v.ctx.createGain();
  send.gain.setValueAtTime(wetAmount, t);
  out.connect(send);
  send.connect(v.wet);
  const car = osc(v, "sine", freq, t, decay + 0.05, out);
  const modGain = v.ctx.createGain();
  const depth = freq * v.pitch * index;
  modGain.gain.setValueAtTime(depth, t);
  modGain.gain.exponentialRampToValueAtTime(Math.max(FLOOR, depth * 0.05), t + decay * 0.6);
  modGain.connect(car.frequency);
  osc(v, "sine", freq * ratio, t, decay + 0.05, modGain);
}

const PENTA = [0, 2, 4, 7, 9]; // major pentatonic degrees

export const RECIPES: Record<SfxName, (v: Voice) => void> = {
  /** A soft knuckle-tap on an eggshell: short woody body + a tiny filtered tick. */
  tap(v) {
    const t = v.t0;
    const body = env(v, t, 0.5, 0.002, 0.09);
    const lp = filter(v, "lowpass", 1600, 0.7, body);
    const o = osc(v, "sine", 820, t, 0.12, lp);
    o.frequency.exponentialRampToValueAtTime(520 * v.pitch, t + 0.05);
    tick(v, t, 3200, 0.18, 0.025);
  },

  /** A rocking "wub": a warm triangle that bends up and back down. */
  wobble(v) {
    const t = v.t0;
    const g = env(v, t, 0.28, 0.02, 0.22);
    const lp = filter(v, "lowpass", 900, 1, g);
    const o = osc(v, "triangle", 196, t, 0.26, lp);
    o.frequency.linearRampToValueAtTime(262 * v.pitch, t + 0.09);
    o.frequency.linearRampToValueAtTime(185 * v.pitch, t + 0.24);
  },

  /** A crisp eggshell crack: a quick cluster of bright ticks over ~120 ms. */
  crack(v) {
    const n = 6 + Math.floor(v.rand() * 3);
    let t = v.t0;
    for (let i = 0; i < n; i++) {
      tick(v, t, 2600 + v.rand() * 3200, 0.42 * (1 - i / (n + 2)), 0.012 + v.rand() * 0.018);
      t += 0.008 + v.rand() * 0.022;
    }
    // A faint low knock underneath gives it some body.
    const g = env(v, v.t0, 0.16, 0.002, 0.06);
    osc(v, "sine", 240, v.t0, 0.08, g);
  },

  /** The big crack: denser crackle, a crunchy band sweep and a soft thump. */
  crackBig(v) {
    const n = 12 + Math.floor(v.rand() * 5);
    let t = v.t0;
    for (let i = 0; i < n; i++) {
      tick(v, t, 1800 + v.rand() * 4200, 0.5 * (1 - i / (n + 4)), 0.01 + v.rand() * 0.025);
      t += 0.006 + v.rand() * 0.02;
    }
    const crunch = env(v, v.t0, 0.22, 0.005, 0.22);
    const bp = filter(v, "bandpass", 1400, 1.4, crunch);
    bp.frequency.exponentialRampToValueAtTime(700 * v.pitch, v.t0 + 0.22);
    noise(v, v.t0, 0.26, bp);
    const thump = env(v, v.t0, 0.4, 0.003, 0.14);
    const o = osc(v, "sine", 150, v.t0, 0.16, thump);
    o.frequency.exponentialRampToValueAtTime(70 * v.pitch, v.t0 + 0.14);
  },

  /** The top shell flies off: an upward "thwop" with an airy puff. */
  shellPop(v) {
    const t = v.t0;
    const g = env(v, t, 0.5, 0.003, 0.14);
    const lp = filter(v, "lowpass", 3000, 0.8, g);
    const o = osc(v, "sine", 260, t, 0.16, lp);
    o.frequency.exponentialRampToValueAtTime(900 * v.pitch, t + 0.07);
    const puff = env(v, t, 0.18, 0.004, 0.12);
    const bp = filter(v, "bandpass", 1800, 0.9, puff);
    noise(v, t, 0.14, bp);
    tick(v, t, 4200, 0.2, 0.02);
  },

  /** Glittery twinkles: staggered high pentatonic pings with a shimmer tail. */
  sparkle(v) {
    const n = 7 + Math.floor(v.rand() * 3);
    let t = v.t0;
    for (let i = 0; i < n; i++) {
      const deg = PENTA[Math.floor(v.rand() * PENTA.length)];
      const oct = 96 + 12 * Math.floor(v.rand() * 2); // C7 or C8 region
      const f = midi(oct - 12 + deg);
      bell(v, t, f, 0.09 * (1 - i / (n * 1.6)), 0.16 + v.rand() * 0.12, 3.01, 0.35, 0.9);
      t += 0.028 + v.rand() * 0.04;
    }
  },

  /** A rising three-note FM chime (C6 E6 G6 + C7 sparkle on top). */
  chime(v) {
    const notes = [84, 88, 91, 96];
    notes.forEach((n, i) => {
      bell(v, v.t0 + i * 0.085, midi(n), i === 3 ? 0.14 : 0.2, 0.9 - i * 0.1, 2.0, 1.0, 0.7);
    });
  },

  /** A satisfying bubble pop: a quick upward sine sweep with a soft click. */
  pop(v) {
    const t = v.t0;
    const g = env(v, t, 0.55, 0.002, 0.11);
    const o = osc(v, "sine", 340, t, 0.13, g);
    o.frequency.exponentialRampToValueAtTime(1250 * v.pitch, t + 0.045);
    o.frequency.exponentialRampToValueAtTime(900 * v.pitch, t + 0.11);
    const send = v.ctx.createGain();
    send.gain.setValueAtTime(0.25, t);
    g.connect(send);
    send.connect(v.wet);
    tick(v, t, 2400, 0.12, 0.012);
  },

  /** Air movement: band-passed noise sweeping up then down. */
  whoosh(v) {
    const t = v.t0;
    const dur = 0.5;
    const g = v.ctx.createGain();
    g.gain.setValueAtTime(FLOOR, t);
    g.gain.linearRampToValueAtTime(0.35 * v.volume, t + dur * 0.55);
    g.gain.exponentialRampToValueAtTime(FLOOR, t + dur);
    g.connect(v.out);
    const bp = filter(v, "bandpass", 380, 1.6, g);
    bp.frequency.exponentialRampToValueAtTime(1900 * v.pitch, t + dur * 0.55);
    bp.frequency.exponentialRampToValueAtTime(700 * v.pitch, t + dur);
    noise(v, t, dur, bp);
  },

  /** A friendly UI boop. */
  boop(v) {
    const t = v.t0;
    const g = env(v, t, 0.32, 0.006, 0.14);
    const o = osc(v, "sine", 620, t, 0.16, g);
    o.frequency.exponentialRampToValueAtTime(470 * v.pitch, t + 0.12);
    const h = env(v, t, 0.06, 0.004, 0.08);
    osc(v, "triangle", 1240, t, 0.1, h);
  },

  /** A tiny, tidy UI click. */
  click(v) {
    const t = v.t0;
    tick(v, t, 3600, 0.22, 0.012);
    const g = env(v, t, 0.12, 0.001, 0.025);
    osc(v, "sine", 1800, t, 0.04, g);
  },

  /** Happy little arpeggio up: C5 E5 G5 C6. */
  success(v) {
    [72, 76, 79, 84].forEach((n, i) => {
      const t = v.t0 + i * 0.075;
      const g = env(v, t, 0.2, 0.006, 0.28 + i * 0.05);
      const lp = filter(v, "lowpass", 4200, 0.7, g);
      osc(v, "triangle", midi(n), t, 0.4, lp);
      const send = v.ctx.createGain();
      send.gain.setValueAtTime(0.3, t);
      g.connect(send);
      send.connect(v.wet);
    });
  },

  /** A gentle "uh-oh": two soft descending notes with a slight droop. */
  error(v) {
    [[64, 0], [60, 0.14]].forEach(([n, dt]) => {
      const t = v.t0 + dt;
      const g = env(v, t, 0.22, 0.008, 0.22);
      const lp = filter(v, "lowpass", 1400, 0.8, g);
      const o = osc(v, "triangle", midi(n), t, 0.26, lp);
      o.frequency.linearRampToValueAtTime(midi(n) * 0.97 * v.pitch, t + 0.22);
    });
  },

  /** A big soft bite: a low thump that drops in pitch, with a papery crunch on top. */
  chomp(v) {
    const t = v.t0;
    const body = env(v, t, 0.6, 0.003, 0.13);
    const lp = filter(v, "lowpass", 900, 0.8, body);
    const o = osc(v, "sine", 300, t, 0.16, lp);
    o.frequency.exponentialRampToValueAtTime(95 * v.pitch, t + 0.11);
    const crunch = env(v, t + 0.004, 0.26, 0.002, 0.07);
    const bp = filter(v, "bandpass", 1500, 0.9, crunch);
    noise(v, t, 0.09, bp);
    tick(v, t + 0.03, 2600, 0.1, 0.02);
  },

  /** One small chew: a muffled, rounder bite. */
  chew(v) {
    const t = v.t0;
    const body = env(v, t, 0.3, 0.004, 0.08);
    const lp = filter(v, "lowpass", 700, 0.7, body);
    const o = osc(v, "sine", 230, t, 0.1, lp);
    o.frequency.exponentialRampToValueAtTime(130 * v.pitch, t + 0.07);
    const crunch = env(v, t, 0.1, 0.002, 0.04);
    const bp = filter(v, "bandpass", 1100, 1.1, crunch);
    noise(v, t, 0.05, bp);
  },

  /** A swallow: a round note that dips and bobs back up. */
  gulp(v) {
    const t = v.t0;
    const g = env(v, t, 0.42, 0.012, 0.2);
    const lp = filter(v, "lowpass", 1300, 0.9, g);
    const o = osc(v, "sine", 380, t, 0.24, lp);
    o.frequency.exponentialRampToValueAtTime(150 * v.pitch, t + 0.09);
    o.frequency.exponentialRampToValueAtTime(520 * v.pitch, t + 0.19);
  },

  /** Handing something back: a quick puff of air and a bright pop. */
  spit(v) {
    const t = v.t0;
    const air = env(v, t, 0.22, 0.004, 0.09);
    const bp = filter(v, "bandpass", 900, 1.2, air);
    bp.frequency.exponentialRampToValueAtTime(2600 * v.pitch, t + 0.07);
    noise(v, t, 0.1, bp);
    const g = env(v, t + 0.035, 0.5, 0.002, 0.12);
    const o = osc(v, "sine", 420, t + 0.035, 0.14, g);
    o.frequency.exponentialRampToValueAtTime(1400 * v.pitch, t + 0.08);
    o.frequency.exponentialRampToValueAtTime(980 * v.pitch, t + 0.15);
    const send = v.ctx.createGain();
    send.gain.setValueAtTime(0.3, t);
    g.connect(send);
    send.connect(v.wet);
  },

  /** Two small coughs: short breathy bursts with a little voice under them. */
  cough(v) {
    [0, 0.17].forEach((dt, i) => {
      const t = v.t0 + dt;
      const air = env(v, t, i ? 0.24 : 0.32, 0.003, 0.07);
      const bp = filter(v, "bandpass", i ? 1250 : 1050, 1.4, air);
      noise(v, t, 0.08, bp);
      const voice = env(v, t, 0.2, 0.004, 0.07);
      const lp = filter(v, "lowpass", 800, 0.8, voice);
      const o = osc(v, "triangle", i ? 250 : 290, t, 0.09, lp);
      o.frequency.exponentialRampToValueAtTime(170 * v.pitch, t + 0.07);
    });
  },

  /** The ring opening: a quick run of soft bells going up. */
  bloom(v) {
    [72, 76, 79, 81, 84].forEach((n, i) => {
      bell(v, v.t0 + i * 0.038, midi(n), 0.11, 0.42, 2.0, 0.8, 0.6);
    });
  },
};
