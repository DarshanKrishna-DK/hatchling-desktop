/**
 * The sound of Hatchling lofi, built only from Web Audio nodes (no samples, no per sample
 * script): electric piano, felt piano and nylon strings, a warm pad, sub bass, a soft drum kit,
 * three small lead instruments, and the mix: side chain pumping from the kick, a muffling
 * low pass, tape wobble and saturation, a limiter and a ceiling. Works the same on a live
 * AudioContext and an OfflineAudioContext, so a saved file sounds like what you heard.
 *
 * It is written to be cheap: one oscillator per note where a custom wave can do the work of
 * three, shared filters for the drums, a reverb made of a few delay lines, and filter sweeps
 * computed once per block. Notes release their nodes as soon as they end.
 */
import { midiToHz } from "./theory";
import { makeCafe, makeNoise, makeRain, makeVinyl } from "./textures";
import type { Ambience, DrumStyle, KeysKind, LeadKind, TrackRecipe } from "./tracks";
import type { DrumKind } from "./compose";

/** Level of the whole mix into the tape and limiter, set from loudness measurements. */
const MIX_LEVEL = 0.34;
/** Level after the limiter (it adds its own make up gain), set from loudness measurements. */
const OUT_LEVEL = 1.0;

function curve(fn: (x: number) => number, points = 2049): Float32Array<ArrayBuffer> {
  const c = new Float32Array(new ArrayBuffer(points * 4));
  for (let i = 0; i < points; i++) c[i] = fn((i / (points - 1)) * 2 - 1);
  return c;
}

/** A wave from its harmonics (fundamental first). */
function wave(ctx: BaseAudioContext, harmonics: number[]): PeriodicWave {
  const imag = new Float32Array(harmonics.length + 1);
  harmonics.forEach((h, i) => (imag[i + 1] = h));
  return ctx.createPeriodicWave(new Float32Array(harmonics.length + 1), imag, { disableNormalization: true });
}

/**
 * A small dark room from delay lines: two short all pass stages smear the sound, then six
 * feedback delays of unrelated lengths (three a side) ring down through low passes.
 * Far cheaper than a convolution reverb.
 */
function makeReverb(ctx: BaseAudioContext): { input: GainNode; output: GainNode } {
  const input = ctx.createGain();
  const output = ctx.createGain();
  let node: AudioNode = input;
  for (const [time, g] of [
    [0.0051, 0.6],
    [0.0127, 0.55],
  ]) {
    // Schroeder all pass: v = x + g * delayed(v); y = delayed(v) - g * v, which is the same as
    // y = (1 - g * g) * delayed(v) - g * x. Written the second way the loop is reached through the
    // delay only, so a browser works through it in the same order on every run and a track
    // renders the same each time.
    const sum = ctx.createGain();
    const delay = ctx.createDelay(0.05);
    delay.delayTime.value = time;
    const back = ctx.createGain();
    back.gain.value = g;
    const through = ctx.createGain();
    through.gain.value = -g;
    const wet = ctx.createGain();
    wet.gain.value = 1 - g * g;
    const out = ctx.createGain();
    node.connect(sum);
    sum.connect(delay).connect(back).connect(sum);
    node.connect(through).connect(out);
    delay.connect(wet).connect(out);
    node = out;
  }
  const merge = ctx.createChannelMerger(2);
  const seconds = 1.5;
  [0.0437, 0.0571, 0.0683, 0.0497, 0.0617, 0.0739].forEach((time, i) => {
    const delay = ctx.createDelay(0.1);
    delay.delayTime.value = time;
    const damp = ctx.createBiquadFilter();
    damp.type = "lowpass";
    damp.frequency.value = 2600 - i * 140;
    damp.Q.value = 0.5;
    const back = ctx.createGain();
    back.gain.value = Math.pow(10, (-3 * time) / seconds);
    node.connect(delay);
    delay.connect(damp).connect(back).connect(delay);
    const tap = ctx.createGain();
    tap.gain.value = 0.3;
    damp.connect(tap).connect(merge, 0, i < 3 ? 0 : 1);
  });
  merge.connect(output);
  return { input, output };
}

/** The shared end of the chain: tape, saturation, limiter, ceiling. One per audio context. */
export class Master {
  readonly ctx: BaseAudioContext;
  /** Tracks connect here. */
  readonly input: GainNode;
  /** Connect this to the destination (through a volume control). */
  readonly output: AudioNode;
  readonly noise: AudioBuffer;
  readonly reverb: GainNode;
  readonly waves: { felt: PeriodicWave; nylon: PeriodicWave; bass: PeriodicWave; pad: PeriodicWave };
  private textures = new Map<string, AudioBuffer>();
  private lfo: OscillatorNode;

  /** `raw` leaves out the limiter and ceiling (for measuring the mix while tuning). */
  constructor(ctx: BaseAudioContext, raw = false) {
    this.ctx = ctx;
    this.noise = makeNoise(ctx, 7);
    this.waves = {
      // A soft piano: mostly fundamental, a few harmonics that fall away quickly.
      felt: wave(ctx, [1, 0.34, 0.12, 0.06, 0.035, 0.015, 0.01]),
      // A plucked string: brighter, every harmonic present.
      nylon: wave(ctx, [1, 0.5, 0.33, 0.22, 0.16, 0.11, 0.08, 0.06, 0.045, 0.035, 0.025, 0.02]),
      // Sub bass with just enough second and third harmonic to be heard on small speakers.
      bass: wave(ctx, [1, 0.22, 0.09, 0.03]),
      // A mellow saw.
      pad: wave(ctx, [1, 0.5, 0.3, 0.2, 0.13, 0.09, 0.06, 0.04]),
    };
    this.input = ctx.createGain();
    this.input.gain.value = MIX_LEVEL;

    const room = makeReverb(ctx);
    this.reverb = room.input;
    room.output.gain.value = 0.5;
    room.output.connect(this.input);

    // Tape: a short delay whose length drifts, which bends the pitch a few cents. One slow
    // oscillator carries the drift, the wow (4 times faster) and the flutter (48 times faster).
    const tape = ctx.createDelay(0.1);
    tape.delayTime.value = 0.014;
    const shape = new Float32Array(49);
    shape[1] = 1; // 0.13 Hz drift
    shape[4] = 0.4; // 0.52 Hz wow
    shape[48] = 0.005; // 6.2 Hz flutter
    this.lfo = ctx.createOscillator();
    this.lfo.setPeriodicWave(ctx.createPeriodicWave(new Float32Array(49), shape, { disableNormalization: true }));
    this.lfo.frequency.value = 0.13;
    const depth = ctx.createGain();
    depth.gain.value = 0.0021;
    this.lfo.connect(depth).connect(tape.delayTime);
    this.lfo.start();

    // Gentle saturation, as tape rounds off the peaks.
    const drive = ctx.createWaveShaper();
    drive.curve = curve((x) => Math.tanh(1.5 * x) / Math.tanh(1.5));

    const rumble = ctx.createBiquadFilter();
    rumble.type = "highpass";
    rumble.frequency.value = 30;
    rumble.Q.value = 0.7;

    // Limiter, then a ceiling just under full scale so nothing can clip.
    const limiter = ctx.createDynamicsCompressor();
    limiter.threshold.value = -9;
    limiter.knee.value = 6;
    limiter.ratio.value = 14;
    limiter.attack.value = 0.003;
    limiter.release.value = 0.14;
    const level = ctx.createGain();
    level.gain.value = OUT_LEVEL;
    const ceiling = ctx.createWaveShaper();
    const top = 0.89;
    const knee = 0.72;
    ceiling.curve = curve((x) => {
      const a = Math.abs(x);
      if (a <= knee) return x;
      const over = (a - knee) / (1 - knee);
      return Math.sign(x) * (knee + ((top - knee) * Math.tanh(over * 1.6)) / Math.tanh(1.6));
    }, 4097);
    ceiling.oversample = "2x";

    this.input.connect(tape).connect(drive).connect(rumble);
    if (raw) {
      this.output = rumble;
      return;
    }
    rumble.connect(limiter).connect(level).connect(ceiling);
    this.output = ceiling;
  }

  texture(kind: "vinyl" | "rain" | "cafe"): AudioBuffer {
    let b = this.textures.get(kind);
    if (!b) {
      b = kind === "vinyl" ? makeVinyl(this.ctx, 21) : kind === "rain" ? makeRain(this.ctx, 22) : makeCafe(this.ctx, 23);
      this.textures.set(kind, b);
    }
    return b;
  }

  dispose() {
    try {
      this.lfo.stop();
    } catch {
      /* already stopped */
    }
    this.output.disconnect();
  }
}

export interface TrackSound {
  keys: KeysKind;
  lead: LeadKind;
  drums: DrumStyle;
  ambience: Ambience;
  vinyl: number;
  pad: number;
  tone: number;
  gain: number;
}

export const soundOf = (r: TrackRecipe, ambience?: Ambience | "track" | "vinyl"): TrackSound => ({
  keys: r.keys,
  lead: r.lead,
  drums: r.drums,
  ambience: ambience === undefined || ambience === "track" ? r.ambience : ambience === "vinyl" ? "none" : ambience,
  vinyl: ambience === "none" ? 0 : r.vinyl,
  pad: r.pad,
  tone: r.tone,
  gain: r.gain,
});

const DUCK: Record<DrumStyle, number> = { boombap: 0.34, shuffle: 0.28, halftime: 0.3, soft: 0.16, none: 0 };

/** One track's instruments and buses. Feeds the shared Master; fades in and out as a whole. */
export class TrackBus {
  readonly ctx: BaseAudioContext;
  readonly voiceIn: GainNode;
  private master: Master;
  private sound: TrackSound;
  private fade: GainNode;
  private music: GainNode;
  private amb: GainNode;
  private keysIn: GainNode;
  private padIn: GainNode;
  private leadIn: GainNode;
  private bassIn: GainNode;
  private drumIn: GainNode;
  private hatIn: GainNode;
  private snareIn: GainNode;
  private shakerIn: GainNode;
  private loops: AudioScheduledSourceNode[] = [];
  private beds: { src: AudioBufferSourceNode; gain: GainNode }[] = [];
  private seq = 0;

  constructor(master: Master, sound: TrackSound) {
    const ctx = master.ctx;
    this.ctx = ctx;
    this.master = master;
    this.sound = sound;
    const lowpass = (hz: number, q = 0.5) => {
      const f = ctx.createBiquadFilter();
      f.type = "lowpass";
      f.frequency.value = hz;
      f.Q.value = q;
      return f;
    };
    const gain = (value: number) => {
      const g = ctx.createGain();
      g.gain.value = value;
      return g;
    };

    this.fade = ctx.createGain();
    const trim = gain(Math.pow(10, sound.gain / 20));
    trim.connect(this.fade).connect(master.input);
    const send = ctx.createGain();
    send.connect(master.reverb);

    // The muffled feel: the music goes through two gentle low passes, the drums through one
    // set a little higher so the hats still tick. `tone` opens them up.
    const cutoff = 1500 * Math.pow(5.2, sound.tone); // 1.5 kHz (very soft) to 7.8 kHz (open)
    const muffle = lowpass(cutoff, 0.6);
    const muffle2 = lowpass(cutoff * 1.6);
    muffle.connect(muffle2).connect(trim);
    const drumMuffle = lowpass(Math.min(12000, cutoff * 2.4), 0.6);
    drumMuffle.connect(trim);

    // Everything tuned ducks when the kick lands; the drums do not.
    this.music = ctx.createGain();
    this.music.connect(muffle);
    this.drumIn = gain(1);
    this.drumIn.connect(drumMuffle);

    // A slow chorus shared by the keys and the pad: it does the work of a second, detuned oscillator per note.
    const chorusIn = ctx.createGain();
    const chorus = ctx.createDelay(0.05);
    chorus.delayTime.value = 0.017;
    const chorusLfo = ctx.createOscillator();
    chorusLfo.frequency.value = 0.63;
    const chorusDepth = gain(0.0026);
    chorusLfo.connect(chorusDepth).connect(chorus.delayTime);
    chorusLfo.start();
    this.loops.push(chorusLfo);
    const wet = gain(0.6);
    const pan = ctx.createStereoPanner();
    pan.pan.value = 0.5;
    chorusIn.connect(chorus).connect(wet).connect(pan).connect(this.music);
    const dry = ctx.createStereoPanner();
    dry.pan.value = -0.42;
    chorusIn.connect(dry).connect(this.music);

    // Keys.
    this.keysIn = ctx.createGain();
    const keysTone = lowpass(sound.keys === "felt" ? 2300 : sound.keys === "nylon" ? 3600 : 3200);
    this.keysIn.connect(keysTone).connect(chorusIn);
    keysTone.connect(gain(0.2)).connect(send);

    // Pad.
    this.padIn = gain(sound.pad);
    const padTone = lowpass(820, 0.4);
    this.padIn.connect(padTone).connect(chorusIn);
    padTone.connect(gain(0.3)).connect(send);

    // Lead, with a soft echo.
    this.leadIn = ctx.createGain();
    this.leadIn.connect(this.music);
    const echo = ctx.createDelay(1);
    echo.delayTime.value = 0.33;
    const echoTone = lowpass(1800);
    const feedback = gain(0.3);
    this.leadIn.connect(echo).connect(echoTone).connect(feedback).connect(echo);
    echoTone.connect(gain(0.3)).connect(this.music);
    this.leadIn.connect(gain(0.4)).connect(send);

    // The mascot's voice arrives here (see voice.ts).
    this.voiceIn = ctx.createGain();
    this.voiceIn.connect(this.music);
    this.voiceIn.connect(gain(0.45)).connect(send);

    // Bass: a little drive, then only the lows.
    this.bassIn = ctx.createGain();
    const bassDrive = ctx.createWaveShaper();
    bassDrive.curve = curve((x) => Math.tanh(1.6 * x) / Math.tanh(1.6));
    this.bassIn.connect(bassDrive).connect(lowpass(460, 0.6)).connect(gain(0.6)).connect(this.music);

    // Shared drum filters (one set for the whole track, not one per hit).
    this.hatIn = ctx.createGain();
    const hatHp = ctx.createBiquadFilter();
    hatHp.type = "highpass";
    hatHp.frequency.value = 5600;
    hatHp.Q.value = 0.9;
    this.hatIn.connect(hatHp).connect(this.drumIn);
    this.snareIn = ctx.createGain();
    const snBp = ctx.createBiquadFilter();
    snBp.type = "bandpass";
    snBp.frequency.value = 2100;
    snBp.Q.value = 0.65;
    this.snareIn.connect(snBp).connect(this.drumIn);
    snBp.connect(gain(0.16)).connect(send);
    this.shakerIn = ctx.createGain();
    const shBp = ctx.createBiquadFilter();
    shBp.type = "bandpass";
    shBp.frequency.value = 6000;
    shBp.Q.value = 1.3;
    this.shakerIn.connect(shBp).connect(this.drumIn);

    // Ambience: vinyl crackle, and rain or a cafe on top. It breathes a little with the kick.
    this.amb = ctx.createGain();
    this.amb.connect(muffle2);
  }

  /** Start the beds and fade the track in. */
  start(when: number, fadeIn = 1.2) {
    this.fade.gain.setValueAtTime(0, when);
    this.fade.gain.linearRampToValueAtTime(1, when + 0.04);
    this.layBeds(when, fadeIn);
  }

  private layBeds(when: number, fadeIn: number) {
    const { ctx, sound } = this;
    const bed = (kind: "vinyl" | "rain" | "cafe", level: number, highpass: number) => {
      const src = ctx.createBufferSource();
      src.buffer = this.master.texture(kind);
      src.loop = true;
      const g = ctx.createGain();
      g.gain.setValueAtTime(0, when);
      g.gain.linearRampToValueAtTime(level, when + fadeIn);
      if (highpass) {
        const hp = ctx.createBiquadFilter();
        hp.type = "highpass";
        hp.frequency.value = highpass;
        src.connect(hp).connect(g);
      } else src.connect(g);
      g.connect(this.amb);
      src.start(when);
      src.onended = () => g.disconnect();
      this.beds.push({ src, gain: g });
    };
    if (sound.vinyl > 0) bed("vinyl", 1.2 * sound.vinyl, 700);
    if (sound.ambience === "rain") bed("rain", 0.55, 350);
    else if (sound.ambience === "cafe") bed("cafe", 1.6, 160);
  }

  /** Change the ambience while the track plays: the old beds fade out as the new ones fade in. */
  setBeds(sound: TrackSound, when: number) {
    for (const b of this.beds) {
      b.gain.gain.cancelScheduledValues(when);
      b.gain.gain.setTargetAtTime(0, when, 0.25);
      try {
        b.src.stop(when + 1.4);
      } catch {
        /* already stopped */
      }
    }
    this.beds = [];
    this.sound = { ...this.sound, ambience: sound.ambience, vinyl: sound.vinyl };
    this.layBeds(when, 1);
  }

  /** Fade out and let go of everything. */
  stop(when: number, fadeOut = 0.4) {
    this.fade.gain.setTargetAtTime(0, when, fadeOut / 4);
    const end = when + fadeOut * 1.5 + 0.1;
    for (const l of [...this.loops, ...this.beds.map((b) => b.src)]) {
      try {
        l.stop(end);
      } catch {
        /* already stopped */
      }
    }
    const last = this.loops[0];
    this.loops = [];
    this.beds = [];
    // Once the loops have stopped the track is silent: take it out of the graph.
    if (last) last.onended = () => this.fade.disconnect();
  }

  /** The kick pushes the music down for a moment (side chain pumping). */
  duck(when: number, vel: number) {
    const depth = DUCK[this.sound.drums] * Math.min(1, vel + 0.1);
    if (depth <= 0) return;
    this.music.gain.setTargetAtTime(1 - depth, when, 0.007);
    this.music.gain.setTargetAtTime(1, when + 0.04, 0.085);
    this.amb.gain.setTargetAtTime(1 - depth * 0.6, when, 0.007);
    this.amb.gain.setTargetAtTime(1, when + 0.04, 0.085);
  }

  // ---------- Notes ----------

  /** Rise to `peak`, settle towards `sustain` and fall away after `dur`. Returns when it is silent. */
  private shape(g: AudioParam, when: number, dur: number, peak: number, attack: number, tau: number, sustain: number, release: number): number {
    g.setValueAtTime(0, when);
    g.linearRampToValueAtTime(peak, when + attack);
    g.setTargetAtTime(peak * sustain, when + attack, tau);
    const held = Math.max(attack + 0.005, dur);
    const level = peak * (sustain + (1 - sustain) * Math.exp(-(held - attack) / tau));
    g.setValueAtTime(level, when + held);
    g.setTargetAtTime(0, when + held, release / 4);
    return when + held + release * 1.6;
  }

  /** A note's output: a gain into `bus` that leaves the graph when `last` (its longest source) ends. */
  private out(bus: AudioNode): GainNode {
    const g = this.ctx.createGain();
    g.connect(bus);
    return g;
  }

  private osc(type: "sine" | "triangle" | PeriodicWave, hz: number, when: number, end: number, release?: AudioNode): OscillatorNode {
    const o = this.ctx.createOscillator();
    if (typeof type === "string") o.type = type as OscillatorType;
    else o.setPeriodicWave(type);
    o.frequency.value = hz;
    o.start(when);
    o.stop(end);
    if (release) o.onended = () => release.disconnect();
    return o;
  }

  key(when: number, dur: number, midi: number, vel: number) {
    const { ctx } = this;
    const hz = midiToHz(midi);
    const g = this.out(this.keysIn);
    const soft = 1 - Math.max(0, midi - 60) * 0.012; // higher notes a touch quieter
    if (this.sound.keys === "rhodes") {
      // Two operator FM: the modulator's depth falls away quickly, which gives the bell like bite.
      const end = this.shape(g.gain, when, dur, 0.17 * vel * soft, 0.005, 0.85, 0.28, 0.3);
      const car = this.osc("sine", hz, when, end, g);
      const mod = this.osc("sine", hz, when, end);
      const depth = ctx.createGain();
      const index = (0.5 + 1.5 * vel) * hz;
      depth.gain.setValueAtTime(index, when);
      depth.gain.setTargetAtTime(index * 0.16, when, 0.22);
      mod.connect(depth).connect(car.frequency);
      car.connect(g);
    } else if (this.sound.keys === "felt") {
      const tau = 0.5 + Math.max(0, 72 - midi) * 0.02;
      const end = this.shape(g.gain, when, dur, 0.3 * vel * soft, 0.012, tau, 0.1, 0.35);
      this.osc(this.master.waves.felt, hz, when, end, g).connect(g);
    } else {
      // Nylon string: a bright pluck that closes down fast.
      const end = this.shape(g.gain, when, dur, 0.2 * vel * soft, 0.003, 0.42, 0.04, 0.18);
      const f = ctx.createBiquadFilter();
      f.type = "lowpass";
      f.Q.value = 1.2;
      f.frequency.automationRate = "k-rate";
      f.frequency.setValueAtTime(Math.min(7000, hz * (5 + 6 * vel)), when);
      f.frequency.setTargetAtTime(hz * 1.8, when, 0.07);
      this.osc(this.master.waves.nylon, hz, when, end, g).connect(f).connect(g);
    }
  }

  padNote(when: number, dur: number, midi: number, vel: number) {
    const g = this.out(this.padIn);
    const end = this.shape(g.gain, when, dur, 0.13 * vel, Math.min(0.9, dur * 0.4), 1, 1, 1.5);
    this.osc(this.master.waves.pad, midiToHz(midi), when, end, g).connect(g);
  }

  leadNote(when: number, dur: number, midi: number, vel: number) {
    const { ctx } = this;
    const hz = midiToHz(midi);
    const g = this.out(this.leadIn);
    const soft = 1 - Math.max(0, midi - 76) * 0.02;
    if (this.sound.lead === "kalimba") {
      const end = this.shape(g.gain, when, dur, 0.3 * vel * soft, 0.003, 0.3, 0.02, 0.25);
      this.osc("sine", hz, when, end, g).connect(g);
      const over = this.osc("sine", hz * 3, when, when + 0.3);
      const og = ctx.createGain();
      og.gain.setValueAtTime(0.2, when);
      og.gain.setTargetAtTime(0, when, 0.05);
      over.connect(og).connect(g);
    } else if (this.sound.lead === "bell") {
      const end = this.shape(g.gain, when, dur, 0.22 * vel * soft, 0.003, 0.6, 0.02, 0.5);
      this.osc("sine", hz, when, end, g).connect(g);
      const p2 = this.osc("sine", hz * 2.01, when, when + 1.2);
      const g2 = ctx.createGain();
      g2.gain.setValueAtTime(0.4, when);
      g2.gain.setTargetAtTime(0, when, 0.28);
      p2.connect(g2).connect(g);
    } else {
      // Glass: soft FM with a slower bloom.
      const end = this.shape(g.gain, when, dur, 0.24 * vel * soft, 0.012, 0.5, 0.05, 0.4);
      const car = this.osc("sine", hz, when, end, g);
      const mod = this.osc("sine", hz * 2, when, end);
      const depth = ctx.createGain();
      depth.gain.setValueAtTime(hz * 0.9, when);
      depth.gain.setTargetAtTime(hz * 0.08, when, 0.16);
      mod.connect(depth).connect(car.frequency);
      car.connect(g);
    }
  }

  bass(when: number, dur: number, midi: number, vel: number) {
    const g = this.out(this.bassIn);
    const end = this.shape(g.gain, when, dur, 0.18 * vel, 0.012, 0.5, 0.75, 0.09);
    this.osc(this.master.waves.bass, midiToHz(midi), when, end, g).connect(g);
  }

  /** A short piece of noise, through `g`, which leaves the graph when it ends. */
  private burst(when: number, length: number, g: AudioNode): AudioBufferSourceNode {
    const src = this.ctx.createBufferSource();
    src.buffer = this.master.noise;
    // A different slice of the noise each time, chosen in a fixed order.
    this.seq = (this.seq + 0.2718) % 1.4;
    src.start(when, this.seq, length);
    src.onended = () => g.disconnect();
    return src;
  }

  drum(kind: DrumKind, when: number, vel: number) {
    const { ctx } = this;
    if (kind === "kick") {
      const g = this.out(this.drumIn);
      const o = ctx.createOscillator();
      o.frequency.setValueAtTime(150, when);
      o.frequency.exponentialRampToValueAtTime(54, when + 0.075);
      o.frequency.exponentialRampToValueAtTime(43, when + 0.35);
      g.gain.setValueAtTime(0, when);
      g.gain.linearRampToValueAtTime(0.6 * vel, when + 0.003);
      g.gain.setTargetAtTime(0, when + 0.02, 0.085);
      o.connect(g);
      o.start(when);
      o.stop(when + 0.55);
      o.onended = () => g.disconnect();
      // The beater: a short, dull click.
      const cg = this.out(this.drumIn);
      const f = ctx.createBiquadFilter();
      f.type = "lowpass";
      f.frequency.value = 1800;
      cg.gain.setValueAtTime(0.16 * vel, when);
      cg.gain.setTargetAtTime(0, when, 0.006);
      this.burst(when, 0.03, cg).connect(f).connect(cg);
      this.duck(when, vel);
    } else if (kind === "snare") {
      const g = this.out(this.snareIn);
      g.gain.setValueAtTime(0.6 * vel, when);
      g.gain.setTargetAtTime(0, when + 0.005, 0.05);
      this.burst(when, 0.3, g).connect(g);
      const bg = this.out(this.drumIn);
      const body = ctx.createOscillator();
      body.type = "triangle";
      body.frequency.setValueAtTime(205, when);
      body.frequency.exponentialRampToValueAtTime(165, when + 0.06);
      bg.gain.setValueAtTime(0.2 * vel, when);
      bg.gain.setTargetAtTime(0, when, 0.035);
      body.connect(bg);
      body.start(when);
      body.stop(when + 0.22);
      body.onended = () => bg.disconnect();
    } else if (kind === "rim") {
      const g = this.out(this.drumIn);
      const o = ctx.createOscillator();
      o.type = "triangle";
      o.frequency.value = 840;
      g.gain.setValueAtTime(0.3 * vel, when);
      g.gain.setTargetAtTime(0, when, 0.012);
      o.connect(g);
      o.start(when);
      o.stop(when + 0.09);
      o.onended = () => g.disconnect();
      const ng = this.out(this.snareIn);
      ng.gain.setValueAtTime(0.3 * vel, when);
      ng.gain.setTargetAtTime(0, when, 0.01);
      this.burst(when, 0.05, ng).connect(ng);
    } else if (kind === "hat" || kind === "open") {
      const open = kind === "open";
      const g = this.out(this.hatIn);
      g.gain.setValueAtTime(0.3 * vel, when);
      g.gain.setTargetAtTime(0, when + 0.002, open ? 0.09 : 0.018);
      this.burst(when, open ? 0.5 : 0.12, g).connect(g);
    } else {
      const g = this.out(this.shakerIn);
      g.gain.setValueAtTime(0, when);
      g.gain.linearRampToValueAtTime(0.3 * vel, when + 0.014);
      g.gain.setTargetAtTime(0, when + 0.014, 0.024);
      this.burst(when, 0.2, g).connect(g);
    }
  }
}
