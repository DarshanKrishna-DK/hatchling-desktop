/**
 * The sound of Hatchling music, built only from Web Audio nodes (no samples, no per sample
 * script). Keys: electric piano, felt piano, grand piano, nylon and steel strings, a synth
 * stab. Pads, four basses, a drum kit that changes with the genre, eight lead instruments, a
 * second light instrument, and the mix: side chain pumping from the kick, a muffling low pass,
 * a room, tape wobble and saturation, a limiter and a ceiling. Works the same on a live
 * AudioContext and an OfflineAudioContext, so a saved file sounds like what you heard.
 *
 * It is written to be cheap: custom waves do the work of stacked oscillators, the drums share
 * their filters, the room is a few delay lines, and filter sweeps are computed once per block.
 * Notes release their nodes as soon as they end.
 */
import { midiToHz } from "./theory";
import { makeCafe, makeNoise, makeRain, makeVinyl } from "./textures";
import type { Ambience, ArpKind, BassKind, DrumStyle, Genre, KeysKind, LeadKind, PadKind, TrackRecipe } from "./tracks";
import type { DrumKind } from "./compose";

/** Level of the whole mix into the tape and limiter, set from loudness measurements. */
const MIX_LEVEL = 0.34;
/** Level after the limiter (it adds its own make up gain), set from loudness measurements. */
const OUT_LEVEL = 1.0;
/** How far the tape delay drifts at full wobble, in seconds. */
const WOBBLE_DEPTH = 0.0021;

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

/** Harmonics that fall away as 1/n, with a gentle roll off above `soft`. */
const saw = (count: number, soft = count) => Array.from({ length: count }, (_, i) => (1 / (i + 1)) * (i + 1 > soft ? soft / (i + 1) : 1));

/**
 * A room from delay lines: two short all pass stages smear the sound, then six feedback
 * delays of unrelated lengths (three a side) ring down through low passes. `seconds` is how
 * long it rings. Far cheaper than a convolution reverb.
 */
function makeReverb(ctx: BaseAudioContext, seconds: number): { input: GainNode; output: GainNode } {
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
  // A longer room is also a larger one: its echoes are further apart and it keeps more of its top.
  const size = seconds > 2 ? 1.35 : 1;
  const top = seconds > 2 ? 3400 : 2600;
  [0.0437, 0.0571, 0.0683, 0.0497, 0.0617, 0.0739].forEach((base, i) => {
    const time = base * size;
    const delay = ctx.createDelay(0.12);
    delay.delayTime.value = time;
    const damp = ctx.createBiquadFilter();
    damp.type = "lowpass";
    damp.frequency.value = top - i * 140;
    // For a low pass, Q is in decibels: -3 has no peak at all. Anything above that lifts the
    // loop past unity near the cutoff and a long room rings louder and louder.
    damp.Q.value = -3;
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

interface Waves {
  felt: PeriodicWave;
  nylon: PeriodicWave;
  bass: PeriodicWave;
  pad: PeriodicWave;
  grandLow: PeriodicWave;
  grandHigh: PeriodicWave;
  grandBright: PeriodicWave;
  steel: PeriodicWave;
  strings: PeriodicWave;
  saw: PeriodicWave;
  upright: PeriodicWave;
  reed: PeriodicWave;
}

/** The shared end of the chain: tape, saturation, limiter, ceiling. One per audio context. */
export class Master {
  readonly ctx: BaseAudioContext;
  /** Tracks connect here. */
  readonly input: GainNode;
  /** Connect this to the destination (through a volume control). */
  readonly output: AudioNode;
  readonly noise: AudioBuffer;
  readonly waves: Waves;
  private textures = new Map<string, AudioBuffer>();
  private lfo: OscillatorNode;
  private depth: GainNode;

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
      // A grand piano: a full low string, a purer high one, and the hammer's brightness as its own layer.
      grandLow: wave(ctx, [1, 0.52, 0.3, 0.18, 0.11, 0.07, 0.045, 0.03, 0.02, 0.012]),
      grandHigh: wave(ctx, [1, 0.36, 0.13, 0.055, 0.022, 0.01]),
      grandBright: wave(ctx, [0, 0.5, 0.46, 0.36, 0.28, 0.2, 0.15, 0.1, 0.075, 0.05, 0.035, 0.02]),
      // A steel string: strong upper harmonics that the note's own filter closes down.
      steel: wave(ctx, [1, 0.72, 0.52, 0.42, 0.31, 0.26, 0.19, 0.15, 0.11, 0.09, 0.065, 0.05, 0.036, 0.028, 0.02, 0.014]),
      // A string section: a saw with its top smoothed.
      strings: wave(ctx, saw(14, 7)),
      // A plain saw for the synths.
      saw: wave(ctx, saw(20, 12)),
      // A plucked double bass.
      upright: wave(ctx, [1, 0.56, 0.32, 0.2, 0.12, 0.07, 0.04, 0.02]),
      // A reed: every harmonic, the odd ones a little stronger.
      reed: wave(ctx, [1, 0.62, 0.55, 0.3, 0.33, 0.17, 0.2, 0.09, 0.11, 0.055, 0.06, 0.03, 0.03]),
    };
    this.input = ctx.createGain();
    this.input.gain.value = MIX_LEVEL;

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
    this.depth = ctx.createGain();
    this.depth.gain.value = WOBBLE_DEPTH;
    this.lfo.connect(this.depth).connect(tape.delayTime);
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

  /** How much the tape wobbles, 0 (a clean recording) to 1 (lofi). Glides there from `when`. */
  setWobble(amount: number, when: number) {
    this.depth.gain.setTargetAtTime(WOBBLE_DEPTH * Math.max(0, Math.min(1, amount)), when, 0.3);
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
  genre: Genre;
  keys: KeysKind;
  lead: LeadKind;
  bass: BassKind;
  drums: DrumStyle;
  arp: ArpKind;
  padKind: PadKind;
  ambience: Ambience;
  vinyl: number;
  pad: number;
  tone: number;
  gain: number;
  space: number;
  room: number;
  wobble: number;
  duck: number;
  echo: number;
  /** Seconds in a beat. */
  beat: number;
}

const LOFI_DUCK: Partial<Record<DrumStyle, number>> = { boombap: 0.34, shuffle: 0.28, halftime: 0.3, soft: 0.16 };

export const soundOf = (r: TrackRecipe, ambience?: Ambience | "track" | "vinyl"): TrackSound => ({
  genre: r.genre,
  keys: r.keys,
  lead: r.lead,
  bass: r.bass,
  drums: r.drums,
  arp: r.arp,
  padKind: r.padKind,
  ambience: ambience === undefined || ambience === "track" ? r.ambience : ambience === "vinyl" ? "none" : ambience,
  // "Vinyl crackle only" gives every track some crackle, even the ones recorded clean.
  vinyl: ambience === "none" ? 0 : ambience === "vinyl" ? Math.max(0.4, r.vinyl) : r.vinyl,
  pad: r.pad,
  tone: r.tone,
  gain: r.gain,
  space: r.space,
  room: r.room,
  wobble: r.wobble,
  duck: r.genre === "lofi" ? (LOFI_DUCK[r.drums] ?? 0) : r.drums === "none" ? 0 : r.duck,
  echo: r.echo,
  beat: 60 / r.tempo,
});

interface KickShape {
  from: number;
  mid: number;
  to: number;
  decay: number;
  level: number;
  click: number;
}
const KICK: Partial<Record<DrumStyle, KickShape>> = {
  house: { from: 172, mid: 58, to: 46, decay: 0.12, level: 0.74, click: 0.24 },
  funk: { from: 164, mid: 62, to: 50, decay: 0.07, level: 0.62, click: 0.26 },
  retro: { from: 142, mid: 52, to: 41, decay: 0.15, level: 0.7, click: 0.14 },
  folk: { from: 124, mid: 62, to: 52, decay: 0.06, level: 0.46, click: 0.1 },
  brushes: { from: 112, mid: 58, to: 50, decay: 0.05, level: 0.36, click: 0.05 },
  pulse: { from: 100, mid: 50, to: 43, decay: 0.14, level: 0.44, click: 0 },
};
const LOFI_KICK: KickShape = { from: 150, mid: 54, to: 43, decay: 0.085, level: 0.6, click: 0.16 };

/**
 * How loud each part is in each kind of music, in decibels against the lofi mix the engine was
 * first tuned for. Set from renders of each part alone: the tune leads, the drums and the bass
 * carry it, the chords sit under, and the light second instrument can just be heard.
 */
interface Mix {
  keys?: number;
  bass?: number;
  drums?: number;
  voice?: number;
  lead?: number;
  arp?: number;
}
const MIX: Record<Genre, Mix> = {
  lofi: {},
  piano: { bass: -4, arp: 4, voice: -1 },
  ambient: { bass: -3, arp: 5, lead: 2 },
  rain: { bass: -2 },
  acoustic: { voice: -2, drums: 2 },
  funk: { keys: 2.5, arp: 10, voice: -1 },
  jazz: { drums: 9, voice: -3, bass: -1.5, keys: 1 },
  sleep: { voice: -2.5, bass: -2 },
  dance: { keys: 3, arp: 5, bass: -2.5 },
  classical: {},
  synthwave: { arp: 5, voice: -1, bass: -2.5 },
};
const fromDb = (db = 0) => Math.pow(10, db / 20);

const KEYS_TONE: Record<KeysKind, number> = { felt: 2300, nylon: 3600, rhodes: 3200, grand: 5600, steel: 6400, stab: 5200 };
const PAD_TONE: Record<PadKind, number> = { warm: 820, strings: 1700, drone: 620, saw: 2500 };
const BASS_TONE: Record<BassKind, number> = { sub: 460, upright: 1100, funk: 1900, synth: 1500 };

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
  private arpIn: GainNode;
  private bassIn: GainNode;
  private drumIn: GainNode;
  private hatIn: GainNode;
  private snareIn: GainNode;
  private shakerIn: GainNode;
  private clapIn: GainNode;
  private rideIn: GainNode;
  private brushIn: GainNode;
  private loops: AudioScheduledSourceNode[] = [];
  private beds: { src: AudioBufferSourceNode; gain: GainNode }[] = [];
  private seq = 0;

  constructor(master: Master, sound: TrackSound) {
    const ctx = master.ctx;
    this.ctx = ctx;
    this.master = master;
    this.sound = sound;
    const filter = (type: BiquadFilterType, hz: number, q = 0.5) => {
      const f = ctx.createBiquadFilter();
      f.type = type;
      f.frequency.value = hz;
      f.Q.value = q;
      return f;
    };
    const lowpass = (hz: number, q = 0.5) => filter("lowpass", hz, q);
    const gain = (value: number) => {
      const g = ctx.createGain();
      g.gain.value = value;
      return g;
    };
    const panned = (value: number) => {
      const p = ctx.createStereoPanner();
      p.pan.value = value;
      return p;
    };
    const lofi = sound.genre === "lofi";
    const mix = MIX[sound.genre];

    this.fade = ctx.createGain();
    const trim = gain(Math.pow(10, sound.gain / 20));
    trim.connect(this.fade).connect(master.input);

    // The room. Each instrument sends some of itself here; `space` says how much of it is heard.
    const room = makeReverb(ctx, sound.room);
    room.output.gain.value = sound.space;
    room.output.connect(trim);
    const send = ctx.createGain();
    send.connect(room.input);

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
    this.drumIn = gain(fromDb(mix.drums));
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
    chorusIn.connect(chorus).connect(gain(0.6)).connect(panned(0.5)).connect(this.music);
    chorusIn.connect(panned(-0.42)).connect(this.music);

    // Keys. A grand piano and a guitar are heard as they are, a little to one side; the others
    // go through the chorus.
    this.keysIn = gain(fromDb(mix.keys));
    const keysTone = lowpass(KEYS_TONE[sound.keys]);
    this.keysIn.connect(keysTone);
    if (sound.keys === "grand" || sound.keys === "steel" || (sound.keys === "nylon" && !lofi)) {
      let node: AudioNode = keysTone;
      if (sound.keys !== "grand") {
        // The body of the guitar: two soft resonances.
        const body = filter("peaking", 110, 1.2);
        body.gain.value = 3;
        const box = filter("peaking", 220, 1.4);
        box.gain.value = 2;
        keysTone.connect(body).connect(box);
        node = box;
      }
      node.connect(panned(sound.keys === "grand" ? -0.08 : -0.2)).connect(this.music);
    } else keysTone.connect(chorusIn);
    keysTone.connect(gain(sound.keys === "grand" ? 0.3 : 0.2)).connect(send);

    // Pad. A drone breathes: its low pass opens and closes very slowly.
    this.padIn = gain(sound.pad);
    const padTone = lowpass(PAD_TONE[sound.padKind], 0.4);
    this.padIn.connect(padTone).connect(chorusIn);
    padTone.connect(gain(0.3)).connect(send);
    if (sound.padKind === "drone") {
      const sweep = ctx.createOscillator();
      sweep.frequency.value = 0.045;
      sweep.connect(gain(260)).connect(padTone.frequency);
      sweep.start();
      this.loops.push(sweep);
    }

    // Lead, with an echo three quarters of a beat long.
    this.leadIn = gain(fromDb(mix.lead));
    this.leadIn.connect(this.music);
    const echo = ctx.createDelay(1);
    echo.delayTime.value = lofi ? 0.33 : Math.max(0.18, Math.min(0.6, sound.beat * 0.75));
    const echoTone = lowpass(1800);
    const feedback = gain(0.3);
    const echoIn = gain(sound.echo > 0 ? 1 : 0);
    this.leadIn.connect(echoIn).connect(echo).connect(echoTone).connect(feedback).connect(echo);
    echoTone.connect(gain(sound.echo)).connect(this.music);
    this.leadIn.connect(gain(sound.lead === "grand" || sound.lead === "felt" ? 0.3 : 0.4)).connect(send);

    // The second instrument, a little to the right, sharing the echo.
    this.arpIn = gain(fromDb(mix.arp));
    const arpTone = lowpass(sound.arp === "pulse" || sound.arp === "seq" ? 2200 : 6000);
    this.arpIn.connect(arpTone).connect(panned(0.28)).connect(this.music);
    arpTone.connect(gain(0.25)).connect(send);
    if (sound.arp === "pluck" || sound.arp === "seq") arpTone.connect(gain(0.45)).connect(echoIn);

    // The mascot's voice arrives here (see voice.ts).
    // (Its own gain is the singing switch, so the level for this kind of music is a second one.)
    this.voiceIn = ctx.createGain();
    const voiceLevel = gain(fromDb(mix.voice));
    this.voiceIn.connect(voiceLevel).connect(this.music);
    voiceLevel.connect(gain(0.45)).connect(send);

    // Bass: a little drive, then only the lows.
    this.bassIn = gain(fromDb(mix.bass));
    const bassDrive = ctx.createWaveShaper();
    bassDrive.curve = curve((x) => Math.tanh(1.6 * x) / Math.tanh(1.6));
    this.bassIn.connect(bassDrive).connect(lowpass(BASS_TONE[sound.bass], 0.6)).connect(gain(0.6)).connect(this.music);

    // Shared drum filters (one set for the whole track, not one per hit).
    const crisp = sound.drums === "house" || sound.drums === "funk" || sound.drums === "retro";
    this.hatIn = ctx.createGain();
    this.hatIn.connect(filter("highpass", crisp ? 6800 : 5600, 0.9)).connect(this.drumIn);
    this.snareIn = ctx.createGain();
    const snBp = filter("bandpass", crisp ? 2500 : 2100, 0.65);
    this.snareIn.connect(snBp).connect(this.drumIn);
    snBp.connect(gain(sound.drums === "retro" ? 0.5 : 0.16)).connect(send);
    this.shakerIn = ctx.createGain();
    this.shakerIn.connect(filter("bandpass", 6000, 1.3)).connect(this.drumIn);
    this.clapIn = ctx.createGain();
    const clapBp = filter("bandpass", 1350, 1.1);
    this.clapIn.connect(clapBp).connect(this.drumIn);
    clapBp.connect(gain(0.22)).connect(send);
    this.rideIn = ctx.createGain();
    this.rideIn.connect(filter("highpass", 4800, 0.7)).connect(panned(0.3)).connect(this.drumIn);
    this.brushIn = ctx.createGain();
    const brushBp = filter("bandpass", 2900, 0.55);
    this.brushIn.connect(brushBp).connect(panned(-0.2)).connect(this.drumIn);
    brushBp.connect(gain(0.2)).connect(send);

    // Ambience: vinyl crackle, and rain or a cafe on top. It breathes a little with the kick.
    this.amb = ctx.createGain();
    this.amb.connect(muffle2);
  }

  /** Start the beds and fade the track in. */
  start(when: number, fadeIn = 1.2) {
    this.fade.gain.setValueAtTime(0, when);
    this.fade.gain.linearRampToValueAtTime(1, when + 0.04);
    this.master.setWobble(this.sound.wobble, when);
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
    const depth = this.sound.duck * Math.min(1, vel + 0.1);
    if (depth <= 0.01) return;
    // A dance track pumps for longer, so the pad and the bass breathe with the kick.
    const back = this.sound.genre === "dance" ? Math.min(0.14, this.sound.beat * 0.24) : 0.085;
    this.music.gain.setTargetAtTime(1 - depth, when, 0.007);
    this.music.gain.setTargetAtTime(1, when + 0.04, back);
    this.amb.gain.setTargetAtTime(1 - depth * 0.6, when, 0.007);
    this.amb.gain.setTargetAtTime(1, when + 0.04, back);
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

  /** A note's output: a gain into `bus` that leaves the graph when its longest source ends. */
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

  /** A low pass whose cutoff starts at `from` and settles at `to`. `q` is its peak in decibels. */
  private sweep(from: number, to: number, when: number, tau: number, q = 1): BiquadFilterNode {
    const f = this.ctx.createBiquadFilter();
    f.type = "lowpass";
    f.Q.value = q;
    f.frequency.automationRate = "k-rate";
    f.frequency.setValueAtTime(Math.min(11000, from), when);
    f.frequency.setTargetAtTime(Math.min(11000, to), when, tau);
    return f;
  }

  /** A slow wobble of pitch that arrives a little after the note starts. */
  private vibrato(target: AudioParam, when: number, end: number, rate: number, cents: number, delay = 0.22) {
    const lfo = this.osc("sine", rate, when, end);
    const depth = this.ctx.createGain();
    depth.gain.setValueAtTime(0, when);
    depth.gain.setTargetAtTime(cents, when + delay, 0.16);
    lfo.connect(depth).connect(target);
  }

  // ----- Keys -----

  private rhodes(bus: AudioNode, when: number, dur: number, midi: number, vel: number) {
    // Two operator FM: the modulator's depth falls away quickly, which gives the bell like bite.
    const hz = midiToHz(midi);
    const g = this.out(bus);
    const soft = 1 - Math.max(0, midi - 60) * 0.012; // higher notes a touch quieter
    const end = this.shape(g.gain, when, dur, 0.17 * vel * soft, 0.005, 0.85, 0.28, 0.3);
    const car = this.osc("sine", hz, when, end, g);
    const mod = this.osc("sine", hz, when, end);
    const depth = this.ctx.createGain();
    const index = (0.5 + 1.5 * vel) * hz;
    depth.gain.setValueAtTime(index, when);
    depth.gain.setTargetAtTime(index * 0.16, when, 0.22);
    mod.connect(depth).connect(car.frequency);
    car.connect(g);
  }

  private felt(bus: AudioNode, when: number, dur: number, midi: number, vel: number) {
    const g = this.out(bus);
    const soft = 1 - Math.max(0, midi - 60) * 0.012;
    const tau = 0.5 + Math.max(0, 72 - midi) * 0.02;
    const end = this.shape(g.gain, when, dur, 0.3 * vel * soft, 0.012, tau, 0.1, 0.35);
    this.osc(this.master.waves.felt, midiToHz(midi), when, end, g).connect(g);
  }

  /**
   * A grand piano: two strings a hair apart that beat against each other, a bright layer from
   * the hammer that is stronger the harder the key is struck and dies quickly, and a soft
   * thump. Low notes ring for seconds, high ones for a moment.
   */
  private grand(bus: AudioNode, when: number, dur: number, midi: number, vel: number) {
    const { ctx } = this;
    const hz = midiToHz(midi);
    const g = this.out(bus);
    const soft = 1 - Math.max(0, midi - 64) * 0.011;
    const tau = Math.max(0.32, Math.min(3.2, 2.4 * Math.pow(2, (48 - midi) / 15)));
    const peak = 0.21 * Math.pow(vel, 1.25) * soft;
    const end = this.shape(g.gain, when, dur, peak, 0.004, tau, 0.02, 0.24);
    const body = midi < 62 ? this.master.waves.grandLow : this.master.waves.grandHigh;
    const a = this.osc(body, hz, when, end, g);
    a.detune.value = -1.4;
    a.connect(g);
    const second = ctx.createGain();
    second.gain.value = 0.62;
    const b = this.osc(body, hz, when, end);
    b.detune.value = 1.9;
    b.connect(second).connect(g);
    // The hammer's brightness.
    const bright = ctx.createGain();
    bright.gain.setValueAtTime(0.9 * vel, when);
    bright.gain.setTargetAtTime(0.05, when, 0.07 + tau * 0.07);
    this.osc(this.master.waves.grandBright, hz, when, Math.min(end, when + 1.6)).connect(bright).connect(g);
    if (midi < 76) {
      const thump = this.out(bus);
      const f = ctx.createBiquadFilter();
      f.type = "lowpass";
      f.frequency.value = 700;
      thump.gain.setValueAtTime(0.09 * vel, when);
      thump.gain.setTargetAtTime(0, when, 0.008);
      this.burst(when, 0.04, thump).connect(f).connect(thump);
    }
  }

  /** A plucked string. `bright` is how hard the top rings: nylon is round, steel sparkles. */
  private pluck(bus: AudioNode, when: number, dur: number, midi: number, vel: number, steel: boolean) {
    const hz = midiToHz(midi);
    const g = this.out(bus);
    const soft = 1 - Math.max(0, midi - 60) * 0.012;
    if (!steel) {
      // Nylon string: a bright pluck that closes down fast.
      const end = this.shape(g.gain, when, dur, 0.2 * vel * soft, 0.003, 0.42, 0.04, 0.18);
      const f = this.sweep(hz * (5 + 6 * vel), hz * 1.8, when, 0.07, 1.2);
      this.osc(this.master.waves.nylon, hz, when, end, g).connect(f).connect(g);
      return;
    }
    const tau = Math.max(0.3, Math.min(1.7, 1.3 * Math.pow(2, (52 - midi) / 18)));
    const end = this.shape(g.gain, when, dur, 0.15 * vel * soft, 0.002, tau, 0.02, 0.14);
    const f = this.sweep(hz * (7 + 9 * vel), hz * 2.6, when, 0.11, 0.9);
    this.osc(this.master.waves.steel, hz, when, end, g).connect(f).connect(g);
    // The pick on the string.
    const pick = this.out(bus);
    const hp = this.ctx.createBiquadFilter();
    hp.type = "highpass";
    hp.frequency.value = 2400;
    pick.gain.setValueAtTime(0.05 * vel, when);
    pick.gain.setTargetAtTime(0, when, 0.004);
    this.burst(when, 0.02, pick).connect(hp).connect(pick);
  }

  /** A short synth chord: two detuned saws through a filter that snaps shut. */
  private stab(bus: AudioNode, when: number, dur: number, midi: number, vel: number) {
    const hz = midiToHz(midi);
    const g = this.out(bus);
    const end = this.shape(g.gain, when, dur, 0.085 * vel, 0.004, 0.2, 0.3, 0.09);
    const f = this.sweep(hz * 5 + 2600 * vel, hz * 1.6 + 300, when, 0.09, 5);
    f.connect(g);
    for (const cents of [-7, 8]) {
      const o = this.osc(this.master.waves.saw, hz, when, end, cents < 0 ? g : undefined);
      o.detune.value = cents;
      o.connect(f);
    }
  }

  key(when: number, dur: number, midi: number, vel: number) {
    const kind = this.sound.keys;
    if (kind === "rhodes") this.rhodes(this.keysIn, when, dur, midi, vel);
    else if (kind === "felt") this.felt(this.keysIn, when, dur, midi, vel);
    else if (kind === "grand") this.grand(this.keysIn, when, dur, midi, vel);
    else if (kind === "stab") this.stab(this.keysIn, when, dur, midi, vel);
    else this.pluck(this.keysIn, when, dur, midi, vel, kind === "steel");
  }

  /** The second instrument. */
  arp(when: number, dur: number, midi: number, vel: number) {
    const { ctx } = this;
    const kind = this.sound.arp;
    const hz = midiToHz(midi);
    if (kind === "strum") return this.pluck(this.arpIn, when, dur, midi, vel, true);
    const g = this.out(this.arpIn);
    if (kind === "pulse") {
      // A soft, round tick.
      const end = this.shape(g.gain, when, dur, 0.2 * vel, 0.008, 0.16, 0.02, 0.12);
      this.osc("triangle", hz, when, end, g).connect(g);
    } else if (kind === "seq") {
      // A glassy note with a slow bloom.
      const end = this.shape(g.gain, when, dur, 0.17 * vel, 0.012, 0.3, 0.04, 0.3);
      const car = this.osc("sine", hz, when, end, g);
      const mod = this.osc("sine", hz * 2, when, end);
      const depth = ctx.createGain();
      depth.gain.setValueAtTime(hz * 0.6, when);
      depth.gain.setTargetAtTime(hz * 0.05, when, 0.12);
      mod.connect(depth).connect(car.frequency);
      car.connect(g);
    } else if (kind === "chick") {
      // A muted guitar string: more click than note.
      const end = this.shape(g.gain, when, dur, 0.26 * vel, 0.002, 0.035, 0.02, 0.03);
      const f = ctx.createBiquadFilter();
      f.type = "bandpass";
      f.frequency.value = 1500;
      f.Q.value = 1.4;
      this.osc(this.master.waves.nylon, hz, when, end, g).connect(f).connect(g);
    } else {
      // A bright synth pluck.
      const end = this.shape(g.gain, when, dur, 0.13 * vel, 0.003, 0.13, 0.08, 0.09);
      const f = this.sweep(hz * 7, hz * 1.7, when, 0.06, 7);
      this.osc(this.master.waves.saw, hz, when, end, g).connect(f).connect(g);
    }
  }

  padNote(when: number, dur: number, midi: number, vel: number) {
    const kind = this.sound.padKind;
    const g = this.out(this.padIn);
    const hz = midiToHz(midi);
    if (kind === "saw") {
      const end = this.shape(g.gain, when, dur, 0.075 * vel, Math.min(0.3, dur * 0.3), 1, 1, 0.7);
      this.osc(this.master.waves.saw, hz, when, end, g).connect(g);
    } else if (kind === "strings") {
      const end = this.shape(g.gain, when, dur, 0.1 * vel, Math.min(1.2, dur * 0.35), 1, 1, 1.6);
      const o = this.osc(this.master.waves.strings, hz, when, end, g);
      this.vibrato(o.detune, when, end, 5.1, 7, 0.5);
      o.connect(g);
    } else if (kind === "drone") {
      const end = this.shape(g.gain, when, dur, 0.13 * vel, Math.min(3, dur * 0.4), 1, 1, 2.6);
      this.osc(this.master.waves.pad, hz, when, end, g).connect(g);
    } else {
      const end = this.shape(g.gain, when, dur, 0.13 * vel, Math.min(0.9, dur * 0.4), 1, 1, 1.5);
      this.osc(this.master.waves.pad, hz, when, end, g).connect(g);
    }
  }

  leadNote(when: number, dur: number, midi: number, vel: number) {
    const { ctx } = this;
    const kind = this.sound.lead;
    if (kind === "grand") return this.grand(this.leadIn, when, dur, midi, vel);
    if (kind === "felt") return this.felt(this.leadIn, when, dur, midi, vel * 0.9);
    const hz = midiToHz(midi);
    const g = this.out(this.leadIn);
    const soft = 1 - Math.max(0, midi - 76) * 0.02;
    if (kind === "kalimba") {
      const end = this.shape(g.gain, when, dur, 0.3 * vel * soft, 0.003, 0.3, 0.02, 0.25);
      this.osc("sine", hz, when, end, g).connect(g);
      const over = this.osc("sine", hz * 3, when, when + 0.3);
      const og = ctx.createGain();
      og.gain.setValueAtTime(0.2, when);
      og.gain.setTargetAtTime(0, when, 0.05);
      over.connect(og).connect(g);
    } else if (kind === "bell") {
      const end = this.shape(g.gain, when, dur, 0.22 * vel * soft, 0.003, 0.6, 0.02, 0.5);
      this.osc("sine", hz, when, end, g).connect(g);
      const p2 = this.osc("sine", hz * 2.01, when, when + 1.2);
      const g2 = ctx.createGain();
      g2.gain.setValueAtTime(0.4, when);
      g2.gain.setTargetAtTime(0, when, 0.28);
      p2.connect(g2).connect(g);
    } else if (kind === "glass") {
      // Glass: soft FM with a slower bloom.
      const end = this.shape(g.gain, when, dur, 0.24 * vel * soft, 0.012, 0.5, 0.05, 0.4);
      const car = this.osc("sine", hz, when, end, g);
      const mod = this.osc("sine", hz * 2, when, end);
      const depth = ctx.createGain();
      depth.gain.setValueAtTime(hz * 0.9, when);
      depth.gain.setTargetAtTime(hz * 0.08, when, 0.16);
      mod.connect(depth).connect(car.frequency);
      car.connect(g);
    } else if (kind === "sax") {
      // A soft saxophone: a reed wave whose filter opens as the note is blown, a scoop up
      // into the pitch, breath at the start and a late vibrato.
      const end = this.shape(g.gain, when, dur, 0.2 * vel, 0.045, 0.3, 0.82, 0.12);
      const f = ctx.createBiquadFilter();
      f.type = "lowpass";
      f.Q.value = 2.5;
      f.frequency.automationRate = "k-rate";
      const open = Math.min(5200, hz * (2.4 + 3.2 * vel));
      f.frequency.setValueAtTime(hz * 1.2, when);
      f.frequency.setTargetAtTime(open, when, 0.04);
      f.frequency.setTargetAtTime(open * 0.7, when + 0.2, 0.3);
      const horn = ctx.createBiquadFilter();
      horn.type = "peaking";
      horn.frequency.value = 1150;
      horn.Q.value = 1.1;
      horn.gain.value = 5;
      const o = this.osc(this.master.waves.reed, hz, when, end, g);
      o.detune.setValueAtTime(-38, when);
      o.detune.setTargetAtTime(0, when, 0.035);
      if (dur > 0.45) this.vibrato(o.detune, when, end, 5.2, 14, 0.28);
      o.connect(f).connect(horn).connect(g);
      const air = ctx.createGain();
      const airTone = ctx.createBiquadFilter();
      airTone.type = "bandpass";
      airTone.frequency.value = 2600;
      airTone.Q.value = 0.7;
      air.gain.setValueAtTime(0.05 * vel, when);
      air.gain.setTargetAtTime(0.012 * vel, when + 0.03, 0.08);
      const noise = this.burst(when, Math.min(1.5, end - when), air);
      noise.connect(airTone).connect(air).connect(g);
    } else if (kind === "synth") {
      // A singing synth lead: two saws a little apart, a late vibrato.
      const end = this.shape(g.gain, when, dur, 0.105 * vel * soft, 0.018, 0.4, 0.78, 0.14);
      const f = this.sweep(hz * 6, hz * 3 + 500, when, 0.25, 3);
      f.connect(g);
      for (const cents of [-6, 7]) {
        const o = this.osc(this.master.waves.saw, hz, when, end, cents < 0 ? g : undefined);
        o.detune.value = cents;
        if (dur > 0.4) this.vibrato(o.detune, when, end, 5.6, 11, 0.24);
        o.connect(f);
      }
    } else {
      // A whistle: nearly a pure tone, with breath and a scoop.
      const end = this.shape(g.gain, when, dur, 0.17 * vel * soft, 0.04, 0.3, 0.85, 0.1);
      const o = this.osc("sine", hz, when, end, g);
      o.detune.setValueAtTime(-45, when);
      o.detune.setTargetAtTime(0, when, 0.03);
      if (dur > 0.4) this.vibrato(o.detune, when, end, 5.4, 12, 0.2);
      o.connect(g);
      const air = ctx.createGain();
      const airTone = ctx.createBiquadFilter();
      airTone.type = "bandpass";
      airTone.frequency.value = Math.min(9000, hz * 2);
      airTone.Q.value = 5;
      air.gain.setValueAtTime(0.06 * vel, when);
      air.gain.setTargetAtTime(0.02 * vel, when + 0.04, 0.1);
      const noise = this.burst(when, Math.min(1.5, end - when), air);
      noise.connect(airTone).connect(air).connect(g);
    }
  }

  bass(when: number, dur: number, midi: number, vel: number) {
    const kind = this.sound.bass;
    const hz = midiToHz(midi);
    const g = this.out(this.bassIn);
    if (kind === "upright") {
      // A plucked double bass: a round note that falls away, a touch sharp at the pluck.
      const end = this.shape(g.gain, when, dur, 0.27 * vel, 0.006, 0.6, 0.12, 0.09);
      const o = this.osc(this.master.waves.upright, hz, when, end, g);
      o.detune.setValueAtTime(22, when);
      o.detune.setTargetAtTime(0, when, 0.03);
      o.connect(g);
    } else if (kind === "funk") {
      // A bass that pops: the filter jumps open and snaps back.
      const end = this.shape(g.gain, when, dur, 0.2 * vel, 0.004, 0.22, 0.5, 0.04);
      const f = this.sweep(220 + 1700 * vel, 260, when, 0.07, 9);
      this.osc(this.master.waves.saw, hz, when, end, g).connect(f).connect(g);
    } else if (kind === "synth") {
      // A synth bass with a sine under it for weight.
      const end = this.shape(g.gain, when, dur, 0.15 * vel, 0.005, 0.3, 0.7, 0.05);
      const f = this.sweep(300 + 1000 * vel, 380, when, 0.12, 5);
      this.osc(this.master.waves.saw, hz, when, end, g).connect(f).connect(g);
      const sub = this.ctx.createGain();
      sub.gain.value = 0.9;
      this.osc("sine", hz, when, end).connect(sub).connect(g);
    } else {
      const end = this.shape(g.gain, when, dur, 0.18 * vel, 0.012, 0.5, 0.75, 0.09);
      this.osc(this.master.waves.bass, hz, when, end, g).connect(g);
    }
  }

  /** A short piece of noise, through `g`, which leaves the graph when it ends. */
  private burst(when: number, length: number, g: AudioNode): AudioBufferSourceNode {
    const src = this.ctx.createBufferSource();
    src.buffer = this.master.noise;
    // A different slice of the noise each time, chosen in a fixed order.
    this.seq = (this.seq + 0.2718) % 1.4;
    if (length > 0.55) {
      // Longer than the slice that is left: loop the two seconds of noise.
      src.loop = true;
      src.start(when, this.seq);
      src.stop(when + length);
    } else src.start(when, this.seq, length);
    src.onended = () => g.disconnect();
    return src;
  }

  /** A drum that is mostly a falling pitch (a kick, a tom). */
  private thud(when: number, from: number, mid: number, to: number, decay: number, level: number, type: OscillatorType = "sine") {
    const g = this.out(this.drumIn);
    const o = this.ctx.createOscillator();
    o.type = type;
    o.frequency.setValueAtTime(from, when);
    o.frequency.exponentialRampToValueAtTime(mid, when + 0.075);
    o.frequency.exponentialRampToValueAtTime(to, when + 0.35);
    g.gain.setValueAtTime(0, when);
    g.gain.linearRampToValueAtTime(level, when + 0.003);
    g.gain.setTargetAtTime(0, when + 0.02, decay);
    o.connect(g);
    o.start(when);
    o.stop(when + 0.2 + decay * 5);
    o.onended = () => g.disconnect();
  }

  /** `length` is only for the riser: how long it climbs, in seconds. */
  drum(kind: DrumKind, when: number, vel: number, length = 0) {
    const { ctx } = this;
    const style = this.sound.drums;
    if (kind === "kick") {
      const k = KICK[style] ?? LOFI_KICK;
      this.thud(when, k.from, k.mid, k.to, k.decay, k.level * vel);
      if (k.click > 0) {
        // The beater: a short, dull click.
        const cg = this.out(this.drumIn);
        const f = ctx.createBiquadFilter();
        f.type = "lowpass";
        f.frequency.value = style === "house" || style === "funk" ? 3200 : 1800;
        cg.gain.setValueAtTime(k.click * vel, when);
        cg.gain.setTargetAtTime(0, when, 0.006);
        this.burst(when, 0.03, cg).connect(f).connect(cg);
      }
      this.duck(when, vel);
    } else if (kind === "snare") {
      const g = this.out(this.snareIn);
      if (style === "retro") {
        // The big eighties snare: the noise holds, then is cut off.
        g.gain.setValueAtTime(0.62 * vel, when);
        g.gain.setTargetAtTime(0.4 * vel, when + 0.005, 0.05);
        g.gain.setTargetAtTime(0, when + 0.15, 0.014);
        this.burst(when, 0.3, g).connect(g);
      } else {
        g.gain.setValueAtTime((style === "funk" || style === "house" ? 0.66 : 0.6) * vel, when);
        g.gain.setTargetAtTime(0, when + 0.005, style === "funk" || style === "house" ? 0.04 : style === "brushes" ? 0.035 : 0.05);
        this.burst(when, 0.3, g).connect(g);
      }
      const bg = this.out(this.drumIn);
      const body = ctx.createOscillator();
      body.type = "triangle";
      body.frequency.setValueAtTime(style === "retro" ? 190 : 205, when);
      body.frequency.exponentialRampToValueAtTime(style === "retro" ? 150 : 165, when + 0.06);
      bg.gain.setValueAtTime((style === "brushes" ? 0.08 : 0.2) * vel, when);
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
    } else if (kind === "shaker") {
      const g = this.out(this.shakerIn);
      g.gain.setValueAtTime(0, when);
      g.gain.linearRampToValueAtTime(0.3 * vel, when + 0.014);
      g.gain.setTargetAtTime(0, when + 0.014, 0.024);
      this.burst(when, 0.2, g).connect(g);
    } else if (kind === "clap") {
      // Several hands, a few milliseconds apart, then the room.
      const g = this.out(this.clapIn);
      const p = g.gain;
      p.setValueAtTime(0, when);
      for (const [at, level] of [
        [0, 0.7],
        [0.011, 0.6],
        [0.023, 0.8],
      ]) {
        p.setValueAtTime(level * vel, when + at);
        p.setTargetAtTime(0.1 * vel, when + at + 0.001, 0.004);
      }
      p.setTargetAtTime(0, when + 0.03, 0.055);
      this.burst(when, 0.4, g).connect(g);
    } else if (kind === "ride") {
      // A ride cymbal: a wash of high noise with two ringing tones in it.
      const g = this.out(this.rideIn);
      g.gain.setValueAtTime(0.11 * vel, when);
      g.gain.setTargetAtTime(0.03 * vel, when + 0.004, 0.05);
      g.gain.setTargetAtTime(0, when + 0.08, 0.16);
      this.burst(when, 0.5, g).connect(g);
      for (const hz of [5200, 7460]) {
        const ping = ctx.createGain();
        ping.gain.setValueAtTime(0.014 * vel, when);
        ping.gain.setTargetAtTime(0, when, 0.2);
        const o = this.osc("sine", hz, when, when + 0.9, ping);
        o.connect(ping).connect(this.rideIn);
      }
    } else if (kind === "brush") {
      // A wire brush swept across the snare head.
      const g = this.out(this.brushIn);
      const attack = vel > 0.6 ? 0.012 : 0.05;
      g.gain.setValueAtTime(0, when);
      g.gain.linearRampToValueAtTime(0.2 * vel, when + attack);
      g.gain.setTargetAtTime(0, when + attack, vel > 0.6 ? 0.07 : 0.11);
      this.burst(when, 0.5, g).connect(g);
    } else if (kind === "tamb") {
      const g = this.out(this.hatIn);
      g.gain.setValueAtTime(0.22 * vel, when);
      g.gain.setTargetAtTime(0.08 * vel, when + 0.002, 0.012);
      g.gain.setTargetAtTime(0, when + 0.03, 0.05);
      this.burst(when, 0.3, g).connect(g);
    } else if (kind === "tomh" || kind === "tomm" || kind === "toml") {
      const [from, to] = kind === "tomh" ? [230, 150] : kind === "tomm" ? [172, 112] : [128, 82];
      this.thud(when, from, (from + to) / 2, to, 0.13, 0.5 * vel);
      const ng = this.out(this.snareIn);
      ng.gain.setValueAtTime(0.12 * vel, when);
      ng.gain.setTargetAtTime(0, when, 0.02);
      this.burst(when, 0.08, ng).connect(ng);
    } else if (kind === "crash") {
      const g = this.out(this.hatIn);
      g.gain.setValueAtTime(0.3 * vel, when);
      g.gain.setTargetAtTime(0, when + 0.01, 0.42);
      this.burst(when, 2.4, g).connect(g);
    } else {
      // A riser: noise through a filter that climbs, louder as it goes.
      const span = Math.max(0.5, length);
      const g = this.out(this.drumIn);
      const f = ctx.createBiquadFilter();
      f.type = "bandpass";
      f.Q.value = 1.6;
      f.frequency.automationRate = "k-rate";
      f.frequency.setValueAtTime(350, when);
      f.frequency.exponentialRampToValueAtTime(7000, when + span);
      g.gain.setValueAtTime(0, when);
      g.gain.linearRampToValueAtTime(0.2 * vel, when + span);
      g.gain.setTargetAtTime(0, when + span, 0.03);
      this.burst(when, span + 0.2, g).connect(f).connect(g);
    }
  }
}
