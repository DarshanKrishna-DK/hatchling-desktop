/**
 * Writes a whole piece from a track recipe: chords with voice leading, a bass line locked to
 * the kick, swung drums, a wordless sung line and a second line for a lead instrument.
 * Pure and deterministic: the same recipe (and voice range) always gives the same song.
 * Times are in beats from the start; `dt` is a small human push or drag in seconds.
 */
import { Rand } from "./rng";
import { bassNote, chordPcs, nearest, parseChord, PENTATONIC, pitchClass, scaleNotes, voiceChord, type Chord } from "./theory";
import type { DrumStyle, TrackRecipe } from "./tracks";

export type Vowel = "oo" | "ah" | "mm";
/** What the mascot sings on a note. "doo", "da" and "la" start with a soft consonant. */
export type Syllable = "oo" | "ah" | "mm" | "doo" | "da" | "la";

export interface NoteEv {
  t: number;
  dur: number;
  midi: number;
  vel: number;
  dt: number;
}
export interface PadEv {
  t: number;
  dur: number;
  notes: number[];
  vel: number;
}
export type DrumKind = "kick" | "snare" | "rim" | "hat" | "open" | "shaker";
export interface DrumHit {
  t: number;
  vel: number;
  dt: number;
  kind: DrumKind;
}
export interface SungNote {
  t: number;
  dur: number;
  midi: number;
  vel: number;
  syl: Syllable;
  /** A long note may drift to another vowel on the way. */
  glide: Vowel | null;
  /** Joined to the note before: the pitch slides and the breath carries on. */
  legato: boolean;
  /** A quiet held note behind the lead instrument. */
  backing: boolean;
}

/** I intro, A band alone, V sung verse, B bridge (lead instrument), W sung bridge, S breakdown, O outro. */
export type SectionKind = "I" | "A" | "V" | "B" | "W" | "S" | "O";
export interface Section {
  kind: SectionKind;
  bar: number;
  bars: number;
}

export interface Song {
  recipe: TrackRecipe;
  bpm: number;
  bars: number;
  /** Length in beats (four to the bar). */
  beats: number;
  sections: Section[];
  keys: NoteEv[];
  pad: PadEv[];
  bass: NoteEv[];
  drums: DrumHit[];
  melody: SungNote[];
  lead: NoteEv[];
}

export interface ComposeOptions {
  /** Middle of the singing range as a MIDI note (60 is middle C). Set from the mascot. */
  voiceCentre?: number;
}

const BEATS = 4;

interface Segment {
  t: number;
  len: number;
  chord: Chord;
  voicing: number[];
  bass: number;
  section: Section;
  bar: number; // bar within the song
}

const FORMS: SectionKind[][] = [
  ["I", "V", "B", "S", "V", "O"],
  ["I", "V", "B", "V", "S", "V", "O"],
  ["I", "A", "V", "B", "V", "S", "V", "O"],
  ["I", "A", "V", "B", "V", "S", "W", "V", "O"],
];
const sectionBars = (k: SectionKind) => (k === "I" || k === "O" ? 4 : 8);
const TARGET_SECONDS = 178;

function chooseForm(tempo: number): SectionKind[] {
  const barSeconds = (BEATS * 60) / tempo;
  let best = FORMS[0];
  let bestGap = Infinity;
  for (const f of FORMS) {
    const bars = f.reduce((n, k) => n + sectionBars(k), 0);
    const gap = Math.abs(bars * barSeconds - TARGET_SECONDS);
    if (gap < bestGap) {
      bestGap = gap;
      best = f;
    }
  }
  return best;
}

function readProgression(text: string, tonic: number): Chord[][] {
  return text
    .trim()
    .split(/\s+/)
    .map((bar) => bar.split(",").map((tok) => parseChord(tok, tonic)));
}

/** Push the off sixteenths late. */
function swung(t: number, swing: number): number {
  const sixteenth = Math.round((t - Math.floor(t)) * 4);
  return sixteenth % 2 === 1 ? t + (swing - 0.5) * 0.5 : t;
}

const KICKS: Record<Exclude<DrumStyle, "none">, string[]> = {
  boombap: ["x.....x...x.....", "x......x..x.....", "x..x......x.....", "x.....x..xx.....", "x.........x..x.."],
  halftime: ["x.........x.....", "x......x........", "x.....x...x....."],
  soft: ["x.......x.......", "x.........x....."],
  shuffle: ["x.....x.x.....x.", "x..x..x...x..x.."],
};

/** Singable rhythms over two bars: [start beat, length in beats]. */
const RHYTHMS: Record<"sparse" | "medium", [number, number][][]> = {
  sparse: [
    [[0, 1.5], [2, 1], [3, 2.5]],
    [[1, 0.5], [1.5, 0.5], [2, 2], [4.5, 0.5], [5, 2.5]],
    [[0, 3], [4, 1], [5, 2.5]],
    [[0.5, 0.5], [1, 0.5], [1.5, 1.5], [3.5, 0.5], [4, 3]],
    [[0, 2], [2.5, 0.5], [3, 1], [4, 3]],
  ],
  medium: [
    [[0, 0.75], [0.75, 0.75], [1.5, 1.5], [3.5, 0.5], [4, 0.75], [4.75, 0.75], [5.5, 2]],
    [[0, 1], [1, 0.5], [1.5, 0.5], [2, 1.5], [4, 1], [5, 0.5], [5.5, 2]],
    [[1.5, 0.5], [2, 0.5], [2.5, 0.5], [3, 2], [5.5, 0.5], [6, 1.5]],
    [[0, 0.5], [0.5, 0.5], [1, 1], [2.5, 0.5], [3, 1], [4, 2.5]],
    [[0.5, 0.5], [1, 1], [2, 0.5], [2.5, 1.5], [4.5, 0.5], [5, 0.5], [5.5, 2]],
  ],
};

export function compose(recipe: TrackRecipe, opts: ComposeOptions = {}): Song {
  const root = new Rand(recipe.seed);
  const tonic = pitchClass(recipe.key);
  const progA = readProgression(recipe.a, tonic);
  const progB = readProgression(recipe.b, tonic);
  const home = parseChord(recipe.mode === "major" ? "Imaj9" : "i9", tonic);
  const swing = recipe.swing;

  // ---------- Form and chords ----------
  const form = chooseForm(recipe.tempo);
  const sections: Section[] = [];
  let bar = 0;
  for (const kind of form) {
    sections.push({ kind, bar, bars: sectionBars(kind) });
    bar += sectionBars(kind);
  }
  const bars = bar;

  const segments: Segment[] = [];
  let prevVoicing: number[] | null = null;
  let prevBass: number | null = null;
  for (const section of sections) {
    const prog = section.kind === "B" || section.kind === "W" ? progB : progA;
    for (let k = 0; k < section.bars; k++) {
      const ending = section.kind === "O" && k >= 2;
      const chords = ending ? [home] : prog[k % prog.length];
      const len = BEATS / chords.length;
      chords.forEach((chord, i) => {
        const voicing = voiceChord(chord, prevVoicing);
        const bass = bassNote(chord, prevBass);
        prevVoicing = voicing;
        prevBass = bass;
        segments.push({ t: (section.bar + k) * BEATS + i * len, len, chord, voicing, bass, section, bar: section.bar + k });
      });
    }
  }
  const segmentAt = (t: number): Segment => {
    let found = segments[0];
    for (const s of segments) {
      if (s.t <= t + 1e-6) found = s;
      else break;
    }
    return found;
  };

  // ---------- Drums ----------
  const drums: DrumHit[] = [];
  const dr = root.fork("drums");
  const style = recipe.drums;
  if (style !== "none") {
    const main = dr.pick(KICKS[style]);
    let alt = dr.pick(KICKS[style]);
    if (alt === main) alt = KICKS[style][(KICKS[style].indexOf(main) + 1) % KICKS[style].length];
    for (const section of sections) {
      for (let k = 0; k < section.bars; k++) {
        const t0 = (section.bar + k) * BEATS;
        const last = k === section.bars - 1;
        // Which parts of the kit play in this bar.
        let layer: "full" | "light" | "hats" | "pickup" | "none" = "full";
        if (section.kind === "I") layer = last ? "pickup" : "none";
        else if (section.kind === "S") layer = k < 4 ? "hats" : "light";
        else if (section.kind === "O") layer = k < 2 ? "light" : "none";
        if (layer === "none") continue;
        const hit = (step: number, kind: DrumKind, vel: number, late = 0) => {
          const jitter = kind === "kick" ? 0.002 : kind === "snare" || kind === "rim" ? 0.004 : 0.006;
          drums.push({
            t: swung(t0 + step / 4, swing),
            kind,
            vel: Math.max(0.05, Math.min(1, vel * (1 + dr.bell() * 0.09))),
            dt: late + dr.bell() * jitter,
          });
        };
        if (layer === "pickup") {
          // Two soft taps and a breath before the band comes in.
          hit(10, style === "soft" ? "rim" : "snare", 0.28, 0.006);
          hit(13, "hat", 0.3);
          hit(14, style === "soft" ? "rim" : "snare", 0.42, 0.008);
          continue;
        }
        const fill = last && layer === "full" ? dr.weighted(["none", "ghosts", "air"] as const, [0.3, 0.4, 0.3]) : "none";
        const pattern = k % 4 === 3 ? alt : main;
        const cut = fill === "air" ? 12 : 16; // "air": the last beat is left empty
        if (layer !== "hats") {
          for (let s = 0; s < cut; s++) {
            if (pattern[s] !== "x") continue;
            if (layer === "light" && s !== 0 && s !== 8 && s !== 10) continue;
            hit(s, "kick", s === 0 ? 0.95 : 0.78);
          }
        }
        // Backbeat.
        const back = style === "soft" || layer === "hats" ? "rim" : "snare";
        const backVel = back === "rim" ? 0.42 : 0.8;
        const backSteps = style === "halftime" ? [8] : [4, 12];
        for (const s of backSteps) if (s < cut && layer !== "hats") hit(s, back, backVel, 0.011);
        if (layer === "hats") hit(12, "rim", 0.3, 0.01);
        if (style === "boombap" && layer === "full" && dr.chance(0.3)) hit(dr.pick([7, 15]), "snare", 0.2, 0.008);
        if (style === "shuffle" && layer === "full" && dr.chance(0.5)) hit(10, "rim", 0.3, 0.006);
        // Hats or shaker.
        for (let s = 0; s < cut; s++) {
          const on8 = s % 2 === 0;
          const on4 = s % 4 === 0;
          if (style === "soft") {
            hit(s, "shaker", on4 ? 0.42 : on8 ? 0.3 : 0.18);
          } else if (style === "shuffle") {
            hit(s, "hat", on4 ? 0.5 : on8 ? 0.4 : 0.2);
          } else if (on8) {
            const open = s === 14 && layer === "full" && fill === "none" && dr.chance(0.22);
            hit(s, open ? "open" : "hat", on4 ? 0.52 : 0.36);
          } else if (dr.chance(style === "halftime" ? 0.2 : 0.12)) {
            hit(s, "hat", 0.2);
          }
        }
        if (fill === "ghosts") {
          hit(13, "snare", 0.24, 0.006);
          hit(14, "snare", 0.34, 0.006);
          hit(15, "snare", 0.46, 0.006);
        }
      }
    }
  }
  drums.sort((x, y) => x.t - y.t);

  // ---------- Bass: follows the kick, plays the root ----------
  const bass: NoteEv[] = [];
  const br = root.fork("bass");
  const kickTimes = drums.filter((d) => d.kind === "kick").map((d) => d.t);
  for (const section of sections) {
    if (section.kind === "I") continue;
    for (let k = 0; k < section.bars; k++) {
      const t0 = (section.bar + k) * BEATS;
      const inBar = kickTimes.filter((t) => t >= t0 - 1e-6 && t < t0 + BEATS - 1e-6);
      const starts = inBar.length ? inBar : [t0];
      // A chord that changes mid bar always gets its root, kick or not.
      for (const s of segments) if (s.bar === section.bar + k && !starts.some((t) => Math.abs(t - s.t) < 0.26)) starts.push(s.t);
      starts.sort((x, y) => x - y);
      starts.forEach((t, i) => {
        const seg = segmentAt(t);
        const next = i + 1 < starts.length ? starts[i + 1] : t0 + BEATS;
        const held = inBar.length === 0;
        let midi = seg.bass;
        // Later notes in the bar sometimes take the fifth or the octave.
        if (i > 0 && br.chance(0.22)) midi += br.chance(0.6) ? 7 : 12;
        if (midi > 50) midi -= 12;
        bass.push({ t, dur: held ? BEATS - 0.3 : Math.min(next - t - 0.06, 1.9), midi, vel: i === 0 ? 0.92 : 0.78, dt: br.bell() * 0.003 });
      });
    }
  }

  // ---------- Keys ----------
  const keys: NoteEv[] = [];
  const pad: PadEv[] = [];
  const kr = root.fork("keys");
  interface KeyHit {
    t: number;
    notes: number[];
    vel: number;
    main: boolean;
    dur?: number;
  }
  const hits: KeyHit[] = [];
  segments.forEach((seg, i) => {
    const kind = seg.section.kind;
    const quiet = kind === "I" || kind === "O" || kind === "S";
    const comp = quiet && recipe.comp !== "arp" ? "held" : recipe.comp;
    const v = quiet ? 0.62 : 0.78;
    const upper = seg.voicing.slice(1);
    if (comp === "arp") {
      const order = seg.len >= 4 ? [0, 1, 2, 3, 2, 1, 2, 3] : [0, 1, 2, 3];
      order.forEach((n, j) => {
        hits.push({ t: seg.t + j * 0.5, notes: [seg.voicing[n]], vel: v * (j === 0 ? 0.95 : 0.62 + kr.next() * 0.14), main: false, dur: j === 0 ? 2.2 : 1.4 });
      });
    } else if (comp === "stabs") {
      hits.push({ t: seg.t, notes: seg.voicing, vel: v, main: false, dur: 0.95 });
      hits.push({ t: seg.t + 1.5, notes: upper, vel: v * 0.68, main: false, dur: 0.45 });
      if (seg.len >= 4) {
        hits.push({ t: seg.t + 2.5, notes: seg.voicing, vel: v * 0.8, main: false, dur: 1.0 });
        if (kr.chance(0.4)) hits.push({ t: seg.t + 3.5, notes: upper, vel: v * 0.55, main: false, dur: 0.4 });
      }
    } else {
      // "held" and "push": one chord per change, let it ring. "push" comes in half a beat early.
      const early = comp === "push" && i > 0 && kr.chance(0.7) ? 0.5 : 0;
      hits.push({ t: seg.t - early, notes: seg.voicing, vel: v, main: true });
      if (seg.len >= 4 && kr.chance(comp === "push" ? 0.5 : 0.35)) hits.push({ t: seg.t + 2.5, notes: upper, vel: v * 0.56, main: false, dur: 1.3 });
    }
    // The pad holds the upper notes under everything.
    if (recipe.pad > 0) pad.push({ t: seg.t, dur: seg.len, notes: upper, vel: kind === "S" || kind === "O" ? 1 : 0.8 });
  });
  hits.sort((x, y) => x.t - y.t);
  const mains = hits.filter((h) => h.main);
  for (const h of hits) {
    let dur = h.dur;
    if (dur === undefined) {
      const next = mains[mains.indexOf(h) + 1];
      dur = Math.min(4.3, (next ? next.t : bars * BEATS + 2) - h.t - 0.08);
    }
    const strum = 0.011 + kr.next() * 0.014;
    const lag = 0.008 + kr.next() * 0.01; // the keys sit a touch behind the beat
    h.notes.forEach((midi, n) => {
      keys.push({ t: swung(h.t, swing), dur, midi, vel: h.vel * (1 - n * 0.03 + kr.bell() * 0.05), dt: lag + n * strum + kr.bell() * 0.003 });
    });
  }
  keys.sort((x, y) => x.t - y.t);

  // ---------- Melody: the sung line and the lead instrument ----------
  const scalePcs = [...PENTATONIC[recipe.mode]];
  const centre = opts.voiceCentre ?? 65;
  const voiceScale = scaleNotes(tonic, scalePcs, centre - 8, centre + 9);
  const leadScale = scaleNotes(tonic, scalePcs, 69, 88);
  const melody: SungNote[] = [];
  const lead: NoteEv[] = [];

  /** Chord notes near `midi` worth landing on: the third, fifth, seventh and ninth. */
  const landOn = (t: number, midi: number, scale: number[], withRoot = false): number => {
    const chord = segmentAt(t).chord;
    const pcs = chordPcs(withRoot ? chord : { ...chord, intervals: chord.intervals.slice(1) });
    const lo = scale[0];
    const hi = scale[scale.length - 1];
    const options: number[] = [];
    for (let n = lo; n <= hi; n++) if (pcs.includes(n % 12)) options.push(n);
    if (!options.length) return midi;
    const best = nearest(options, midi);
    return Math.abs(best - midi) <= 3 ? best : midi;
  };

  /** A short walk along the scale that rises, then settles. Returns scale positions. */
  const contour = (r: Rand, count: number, start: number, size: number): number[] => {
    const out: number[] = [];
    let idx = start;
    for (let i = 0; i < count; i++) {
      if (i > 0) {
        const rising = i < count * 0.5;
        const step = r.weighted([-2, -1, 0, 1, 2], rising ? [0.5, 2, 1.2, 3.4, 1.4] : [1.2, 3.6, 1.2, 1.8, 0.4]);
        idx += step;
        if (idx < 0) idx = -idx;
        if (idx > size - 1) idx = 2 * (size - 1) - idx;
        idx = Math.max(0, Math.min(size - 1, idx));
      }
      out.push(idx);
    }
    return out;
  };

  interface Line {
    t: number;
    dur: number;
    midi: number;
    vel: number;
  }

  /** Eight bars as four two bar phrases: a, a with a new ending, something else, a that comes home. */
  const eightBars = (r: Rand, section: Section, scale: number[], density: "sparse" | "medium", phrases: number[] = [0, 1, 2, 3]): Line[][] => {
    const rx = r.pick(RHYTHMS[density]);
    let ry = r.pick(RHYTHMS[density]);
    if (ry === rx) ry = RHYTHMS[density][(RHYTHMS[density].indexOf(rx) + 1) % RHYTHMS[density].length];
    const mid = Math.floor(scale.length / 2);
    const base = contour(r, rx.length, mid + r.int(-1, 1), scale.length);
    const out: Line[][] = [];
    for (const p of phrases) {
      const t0 = (section.bar + p * 2) * BEATS;
      const rhythm = p === 2 ? ry : rx;
      let idx: number[];
      if (p === 0) idx = base;
      else if (p === 1) {
        idx = [...base];
        const tail = contour(r, 2, base[Math.max(0, base.length - 3)], scale.length);
        idx[idx.length - 1] = tail[1];
        if (idx.length > 2 && r.chance(0.5)) idx[idx.length - 2] = tail[0];
      } else if (p === 2) idx = contour(r, rhythm.length, Math.min(scale.length - 1, base[0] + 2), scale.length);
      else idx = [...base];
      const line: Line[] = rhythm.map(([on, len], i) => {
        const t = t0 + on;
        let midi = scale[idx[Math.min(i, idx.length - 1)]];
        const lastNote = i === rhythm.length - 1;
        if (len >= 1.5 || lastNote) midi = landOn(t, midi, scale, p === 3 && lastNote);
        const arch = 1 - Math.abs(i / Math.max(1, rhythm.length - 1) - 0.45) * 0.35;
        return { t, dur: len, midi, vel: (0.62 + 0.22 * arch) * (1 + r.bell() * 0.05) };
      });
      // The last phrase rests on a long note.
      if (p === 3) {
        const lastLine = line[line.length - 1];
        lastLine.dur = Math.max(lastLine.dur, Math.min(3.5, t0 + 2 * BEATS - 0.5 - lastLine.t));
      }
      out.push(line);
    }
    return out;
  };

  const sing = (r: Rand, phrases: Line[][], hum: boolean) => {
    for (const line of phrases) {
      const top = Math.max(...line.map((n) => n.midi));
      let short = r.chance(0.5) ? 0 : 1;
      line.forEach((n, i) => {
        const prev = line[i - 1];
        const legato = !!prev && Math.abs(prev.t + prev.dur - n.t) < 0.05;
        const lastNote = i === line.length - 1;
        let syl: Syllable;
        if (hum) syl = n.dur >= 2 && r.chance(0.5) ? "oo" : "mm";
        else if (n.dur >= 1.5) syl = n.midi === top && r.chance(0.6) ? "ah" : lastNote && r.chance(0.35) ? "mm" : r.chance(0.3) ? "ah" : "oo";
        else if (n.dur >= 1) syl = r.chance(0.5) ? "la" : "oo";
        else syl = short++ % 2 === 0 ? "doo" : "da";
        let glide: Vowel | null = null;
        if (n.dur >= 2 && syl !== "mm" && r.chance(0.55)) glide = syl === "ah" ? "oo" : lastNote && r.chance(0.5) ? "mm" : "ah";
        melody.push({ t: swung(n.t, swing), dur: n.dur * (legato ? 1 : 0.94), midi: n.midi, vel: n.vel * (hum ? 0.8 : 1), syl, glide, legato, backing: false });
      });
    }
  };

  const play = (r: Rand, phrases: Line[][], level: number) => {
    for (const line of phrases) {
      for (const n of line) lead.push({ t: swung(n.t, swing), dur: Math.min(n.dur, 1.5), midi: n.midi, vel: n.vel * level, dt: 0.004 + r.bell() * 0.006 });
    }
  };

  /** Soft held notes from the mascot behind the band, one every two bars. */
  const hum = (r: Rand, section: Section) => {
    for (let p = 0; p < 4; p++) {
      const t = (section.bar + p * 2) * BEATS + 0.5;
      const midi = landOn(t, voiceScale[Math.floor(voiceScale.length / 2) - 1 + (p % 2)], voiceScale);
      melody.push({ t, dur: 6.5, midi, vel: 0.5, syl: p % 2 === 0 ? "oo" : "ah", glide: r.chance(0.5) ? (p % 2 === 0 ? "ah" : "oo") : null, legato: false, backing: true });
    }
  };

  const mr = root.fork("melody");
  const verse = mr.fork("verse"); // every verse sings the same tune, so it becomes familiar
  const verseSeed = verse.next();
  sections.forEach((section, si) => {
    const r = mr.fork(`${section.kind}${si}`);
    if (section.kind === "V") {
      sing(r, eightBars(new Rand(Math.floor(verseSeed * 4294967296)), section, voiceScale, recipe.melody), false);
    } else if (section.kind === "W") {
      sing(r, eightBars(r, section, voiceScale, recipe.melody), false);
    } else if (section.kind === "S") {
      sing(r, eightBars(r, section, voiceScale, "sparse"), true);
    } else if (section.kind === "A") {
      // The band carries the tune; the lead answers in the second and last phrases. The mascot
      // hums softly behind it, so with singing on it is heard from the first bars.
      play(r, eightBars(r, section, leadScale, "sparse", [1, 3]), 0.7);
      hum(r, section);
    } else if (section.kind === "B") {
      play(r, eightBars(r, section, leadScale, "medium"), 0.85);
      hum(r, section);
    } else if (section.kind === "O") {
      const t = section.bar * BEATS + 2 * BEATS;
      const midi = landOn(t, voiceScale[Math.floor(voiceScale.length / 2)], voiceScale, true);
      melody.push({ t, dur: 7, midi, vel: 0.6, syl: "oo", glide: "mm", legato: false, backing: false });
    }
  });
  melody.sort((x, y) => x.t - y.t);
  lead.sort((x, y) => x.t - y.t);

  return { recipe, bpm: recipe.tempo, bars, beats: bars * BEATS, sections, keys, pad, bass, drums, melody, lead };
}

/** How long a song plays, in seconds, with the ring out at the end. */
export const songSeconds = (song: Song) => (song.beats * 60) / song.bpm + 3;
