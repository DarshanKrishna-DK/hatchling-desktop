/**
 * The mascot's singing voice: a small formant synthesiser. A bright source (two slightly
 * detuned sawtooth oscillators, plus a little breath) goes through three resonances that sit
 * where a mouth would put them for "oo", "ah" and a closed mouth "mm". Sliding the resonances
 * makes the vowels glide and gives "doo", "da" and "la" their soft consonants; a slow, late
 * vibrato and a scoop into each note make it sound sung, not played.
 *
 * One voice, one note at a time, and no script per sample: every change is a scheduled ramp.
 */
import { midiToHz } from "./theory";
import type { SungNote, Syllable, Vowel } from "./compose";

/** How this mascot sings. Made from its recipe (see voiceFor). */
export interface VoiceProfile {
  /** Middle of the range, as a MIDI note. */
  centre: number;
  /** Size of the mouth: above 1 is a smaller, younger sounding voice. */
  formant: number;
  /** Vibrato depth in cents. */
  vibrato: number;
  /** Vibrato speed in Hz. */
  vibratoRate: number;
  /** Breathiness, 0 to 1. */
  breath: number;
}

export const DEFAULT_VOICE: VoiceProfile = { centre: 65, formant: 1.16, vibrato: 16, vibratoRate: 5.3, breath: 0.5 };
/** How loud the voice sings at full strength (was 0.6, which sat about 9 dB under the band). */
const VOICE_LEVEL = 1.1;

interface Shape {
  f: [number, number, number];
  /** Linear levels of the three resonances. */
  a: [number, number, number];
  q: [number, number, number];
  level: number;
}

const SHAPES: Record<Vowel | "d" | "l", Shape> = {
  oo: { f: [340, 760, 2500], a: [1, 0.2, 0.02], q: [3.6, 5, 6], level: 1 },
  ah: { f: [780, 1180, 2750], a: [1, 0.5, 0.05], q: [4.2, 6, 8], level: 0.8 },
  mm: { f: [260, 1050, 2300], a: [1, 0.035, 0.008], q: [3, 4, 5], level: 0.72 },
  d: { f: [260, 1750, 2700], a: [0.5, 0.2, 0.04], q: [3, 5, 6], level: 0.5 },
  l: { f: [360, 1350, 2800], a: [0.8, 0.22, 0.03], q: [3.4, 5, 6], level: 0.7 },
};

const START: Record<Syllable, { onset: "d" | "l" | null; vowel: Vowel; attack: number }> = {
  oo: { onset: null, vowel: "oo", attack: 0.06 },
  ah: { onset: null, vowel: "ah", attack: 0.05 },
  mm: { onset: null, vowel: "mm", attack: 0.08 },
  doo: { onset: "d", vowel: "oo", attack: 0.018 },
  da: { onset: "d", vowel: "ah", attack: 0.018 },
  la: { onset: "l", vowel: "ah", attack: 0.045 },
};

/** The vowel the mouth makes on a syllable (for the mascot's face). */
export const vowelOf = (syl: Syllable): Vowel => START[syl].vowel;

export class Voice {
  private profile: VoiceProfile;
  private oscs: OscillatorNode[] = [];
  private lfo: OscillatorNode;
  private breathSrc: AudioBufferSourceNode;
  private vib: GainNode;
  private amp: GainNode;
  private breath: GainNode;
  private bands: BiquadFilterNode[] = [];
  private gains: GainNode[] = [];
  private level: GainNode;

  constructor(ctx: BaseAudioContext, out: AudioNode, noise: AudioBuffer, profile: VoiceProfile, startAt: number) {
    this.profile = profile;
    this.amp = ctx.createGain();
    this.amp.gain.value = 0;
    this.vib = ctx.createGain();
    this.vib.gain.value = 0;
    this.lfo = ctx.createOscillator();
    this.lfo.frequency.value = profile.vibratoRate;
    this.lfo.connect(this.vib);
    this.lfo.start(startAt);
    for (const [detune, gain] of [
      [-5, 0.62],
      [6, 0.38],
    ]) {
      const o = ctx.createOscillator();
      o.type = "sawtooth";
      o.frequency.value = 262;
      o.detune.value = detune;
      this.vib.connect(o.detune);
      const g = ctx.createGain();
      g.gain.value = gain;
      o.connect(g).connect(this.amp);
      o.start(startAt);
      this.oscs.push(o);
    }
    // Breath: noise through the same mouth.
    this.breathSrc = ctx.createBufferSource();
    this.breathSrc.buffer = noise;
    this.breathSrc.loop = true;
    const air = ctx.createBiquadFilter();
    air.type = "bandpass";
    air.frequency.value = 2600;
    air.Q.value = 0.5;
    this.breath = ctx.createGain();
    this.breath.gain.value = 0;
    this.breathSrc.connect(air).connect(this.breath);
    this.breathSrc.start(startAt);

    const mouth = ctx.createGain();
    this.amp.connect(mouth);
    this.breath.connect(mouth);
    const sum = ctx.createGain();
    for (let i = 0; i < 3; i++) {
      const band = ctx.createBiquadFilter();
      band.type = "bandpass";
      band.frequency.value = SHAPES.oo.f[i] * profile.formant;
      band.Q.value = SHAPES.oo.q[i];
      const g = ctx.createGain();
      g.gain.value = SHAPES.oo.a[i];
      mouth.connect(band).connect(g).connect(sum);
      this.bands.push(band);
      this.gains.push(g);
    }
    // Take the edge off, as a hand over the mouth would.
    const soft = ctx.createBiquadFilter();
    soft.type = "lowpass";
    soft.frequency.value = 3600;
    soft.Q.value = 0.5;
    this.level = ctx.createGain();
    this.level.gain.value = 1;
    sum.connect(soft).connect(this.level).connect(out);
  }

  /** Move the mouth to a shape. `over` seconds of glide; 0 jumps. */
  private mouth(shape: Shape, hz: number, when: number, over: number) {
    const k = this.profile.formant;
    for (let i = 0; i < 3; i++) {
      // The first resonance follows the note up, as singers do, so high notes keep their body.
      const f = i === 0 ? Math.max(shape.f[0] * k, hz * 1.03) : shape.f[i] * k;
      const fp = this.bands[i].frequency;
      const gp = this.gains[i].gain;
      if (over <= 0) {
        fp.setValueAtTime(f, when);
        gp.setValueAtTime(shape.a[i], when);
      } else {
        fp.setTargetAtTime(f, when, over / 3);
        gp.setTargetAtTime(shape.a[i], when, over / 3);
      }
    }
  }

  /** Sing one note. `when` and `dur` are in seconds. */
  sing(note: SungNote, when: number, dur: number, tied: boolean) {
    const p = this.profile;
    const hz = midiToHz(note.midi);
    const start = START[note.syl];
    const target = SHAPES[start.vowel];
    // Loud enough to be heard clearly over the band (about as loud as the keys), still soft.
    const peak = VOICE_LEVEL * note.vel * target.level * (note.backing ? 0.7 : 1);

    // Pitch: slide from the note before, or scoop up into a fresh one.
    for (const o of this.oscs) {
      if (note.legato) o.frequency.setTargetAtTime(hz, when, 0.028);
      else {
        o.frequency.setValueAtTime(hz * 0.972, when);
        o.frequency.setTargetAtTime(hz, when, 0.03);
      }
    }

    // Mouth: a consonant is a quick move from a closed shape to the vowel.
    if (start.onset) {
      this.mouth(SHAPES[start.onset], hz, when, note.legato ? 0.02 : 0);
      this.mouth(target, hz, when + 0.03, 0.07);
    } else {
      this.mouth(target, hz, when, note.legato ? 0.09 : 0);
    }
    if (note.glide) {
      const to = SHAPES[note.glide];
      this.mouth(to, hz, when + dur * 0.45, dur * 0.4);
      this.amp.gain.setTargetAtTime(peak * (to.level / target.level) * 0.9, when + dur * 0.5, dur * 0.2);
    }

    // Loudness.
    const g = this.amp.gain;
    if (note.legato) {
      if (start.onset) {
        g.setTargetAtTime(peak * 0.35, when, 0.008);
        g.setTargetAtTime(peak, when + 0.03, 0.02);
      } else g.setTargetAtTime(peak, when, 0.04);
    } else {
      // Close off whatever is left of the note before, quickly but without a click.
      g.setTargetAtTime(0, when - 0.016, 0.004);
      g.setValueAtTime(0, when);
      g.linearRampToValueAtTime(peak, when + start.attack);
      g.setTargetAtTime(peak * 0.86, when + start.attack, 0.25);
    }
    if (!tied) g.setTargetAtTime(0, when + dur, note.backing ? 0.16 : 0.07);

    // Breath: most at the start of a note.
    const b = this.breath.gain;
    const air = 0.05 * p.breath * (note.backing ? 1.4 : 1);
    b.setTargetAtTime(air * 2.2, when, 0.01);
    b.setTargetAtTime(air, when + 0.05, 0.1);
    if (!tied) b.setTargetAtTime(0, when + dur, 0.05);

    // Vibrato arrives late, and only on notes long enough to carry it.
    const v = this.vib.gain;
    if (!note.legato) v.setValueAtTime(0, when);
    else v.setTargetAtTime(0, when, 0.03);
    if (dur > 0.5) v.setTargetAtTime(p.vibrato * (note.backing ? 0.6 : 1), when + 0.26, 0.18);
  }

  stop(when: number) {
    for (const n of [...this.oscs, this.lfo, this.breathSrc]) {
      try {
        n.stop(when);
      } catch {
        /* already stopped */
      }
    }
  }
}

/** The parts of a mascot recipe that shape its voice. */
export interface MascotLike {
  id?: string;
  body?: { height?: number; width?: number; shape?: string };
  personality?: { energy?: number; bounciness?: number };
}

/**
 * A voice that suits the mascot: small mascots sing higher with a smaller mouth, big ones lower
 * and rounder; lively ones use more vibrato, calm ones more breath.
 */
export function voiceFor(recipe: MascotLike | null | undefined): VoiceProfile {
  if (!recipe) return DEFAULT_VOICE;
  const h = recipe.body?.height ?? 1;
  const w = recipe.body?.width ?? 1;
  const size = Math.max(0.5, Math.min(1.8, h * w)); // about 0.6 (tiny) to 1.6 (big)
  const small = Math.max(0, Math.min(1, (1.5 - size) / 0.9)); // 1 is tiny, 0 is big
  const energy = Math.max(0, Math.min(1, recipe.personality?.energy ?? 0.5));
  // Three registers, so the tune always stays in the track's key.
  const centre = small > 0.66 ? 69 : small > 0.3 ? 65 : 60;
  return {
    centre,
    formant: 1.02 + 0.24 * small,
    vibrato: 10 + 12 * energy,
    vibratoRate: 4.9 + 0.9 * energy,
    breath: 0.7 - 0.4 * energy,
  };
}
