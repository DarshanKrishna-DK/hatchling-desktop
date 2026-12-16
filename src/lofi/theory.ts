/** Notes, chords and voice leading for the lofi engine. Pure functions, no audio. */

const NOTE_PC: Record<string, number> = { C: 0, D: 2, E: 4, F: 5, G: 7, A: 9, B: 11 };

/** "Eb", "F#", "A" to a pitch class 0 to 11. */
export function pitchClass(name: string): number {
  const base = NOTE_PC[name[0]?.toUpperCase() ?? "C"] ?? 0;
  let pc = base;
  for (const c of name.slice(1)) pc += c === "#" ? 1 : c === "b" ? -1 : 0;
  return ((pc % 12) + 12) % 12;
}

export const midiToHz = (midi: number) => 440 * Math.pow(2, (midi - 69) / 12);

export type Mode = "major" | "minor" | "dorian" | "mixolydian" | "lydian";

/** Modes with a minor third: their home chord is minor. */
export const isMinorMode = (mode: Mode) => mode === "minor" || mode === "dorian";

/** The five note scales melodies are sung from. Each sits inside its mode, so it never clashes. */
export const PENTATONIC: Record<Mode, number[]> = {
  major: [0, 2, 4, 7, 9],
  minor: [0, 3, 5, 7, 10],
  dorian: [0, 3, 5, 7, 10],
  mixolydian: [0, 2, 4, 7, 9],
  lydian: [0, 2, 4, 7, 9],
};

/** The seven note scale of each mode, for stepwise tunes and walking lines. */
export const DIATONIC: Record<Mode, number[]> = {
  major: [0, 2, 4, 5, 7, 9, 11],
  minor: [0, 2, 3, 5, 7, 8, 10],
  dorian: [0, 2, 3, 5, 7, 9, 10],
  mixolydian: [0, 2, 4, 5, 7, 9, 10],
  lydian: [0, 2, 4, 6, 7, 9, 11],
};

/** The home chord of a mode, as a roman numeral token. */
export const homeChord = (mode: Mode): string => (isMinorMode(mode) ? "i9" : mode === "mixolydian" ? "I9" : "Imaj9");

const QUALITY: Record<string, number[]> = {
  tri: [0, 4, 7],
  mtri: [0, 3, 7],
  sus2: [0, 2, 7],
  sus4: [0, 5, 7],
  madd9: [0, 3, 7, 14],
  m69: [0, 3, 7, 9, 14],
  "7sus": [0, 5, 7, 10],
  "7#9": [0, 4, 7, 10, 15],
  dim: [0, 3, 6],
  maj7: [0, 4, 7, 11],
  maj9: [0, 4, 7, 11, 14],
  "6": [0, 4, 7, 9],
  "69": [0, 4, 7, 9, 14],
  add9: [0, 4, 7, 14],
  "7": [0, 4, 7, 10],
  "9": [0, 4, 7, 10, 14],
  "13": [0, 4, 7, 10, 14, 21],
  "7b9": [0, 4, 7, 10, 13],
  "7#5": [0, 4, 8, 10],
  sus: [0, 5, 7, 10, 14],
  m7: [0, 3, 7, 10],
  m9: [0, 3, 7, 10, 14],
  m11: [0, 3, 7, 10, 14, 17],
  m6: [0, 3, 7, 9],
  m7b5: [0, 3, 6, 10],
  dim7: [0, 3, 6, 9],
};

const ROMAN: Record<string, number> = { i: 0, ii: 2, iii: 4, iv: 5, v: 7, vi: 9, vii: 11 };

export interface Chord {
  /** The token it was written as, for example "ii9". */
  name: string;
  /** Root pitch class, 0 to 11. */
  root: number;
  /** Intervals above the root in semitones (the 9th is 14, the 13th is 21). */
  intervals: number[];
  /** The bass note's pitch class when it is not the root ("Itri/3" puts the third in the bass). */
  bass?: number;
}

/**
 * Read a chord written as a roman numeral against the major scale of the key:
 * "Imaj9", "ii9", "V13", "bVIImaj7", "iv6", "iiø", "vii°". Lower case is minor.
 * A bare numeral is a seventh chord (I is maj7, ii is m7); "tri" is a plain triad ("Itri",
 * "vitri"). "/3", "/5" or "/7" at the end puts that chord note in the bass.
 */
export function parseChord(token: string, tonic: number): Chord {
  const m = /^([b#]*)([ivIV]+)([^/]*)(?:\/([357]))?$/.exec(token.trim());
  if (!m) throw new Error(`Cannot read the chord "${token}".`);
  const [, acc, numeral, rest, slash] = m;
  const degree = ROMAN[numeral.toLowerCase()];
  if (degree === undefined) throw new Error(`Cannot read the chord "${token}".`);
  let root = tonic + degree;
  for (const c of acc) root += c === "#" ? 1 : -1;
  const minor = numeral === numeral.toLowerCase();
  let quality: string;
  if (minor) {
    if (rest === "" || rest === "7") quality = "m7";
    else if (rest === "ø" || rest === "m7b5") quality = "m7b5";
    else if (rest === "°" || rest === "dim7") quality = "dim7";
    else if (rest === "dim" || rest.startsWith("sus")) quality = rest;
    else quality = `m${rest}`;
  } else {
    quality = rest === "" ? "maj7" : rest;
  }
  const intervals = QUALITY[quality];
  if (!intervals) throw new Error(`Unknown chord quality in "${token}".`);
  const pc = ((root % 12) + 12) % 12;
  const chord: Chord = { name: token, root: pc, intervals };
  if (slash) {
    const at = slash === "3" ? intervals[1] : slash === "5" ? intervals[2] : intervals[3];
    if (at !== undefined) chord.bass = (pc + at) % 12;
  }
  return chord;
}

/** The pitch classes of a chord. */
export const chordPcs = (c: Chord) => c.intervals.map((i) => (c.root + i) % 12);

/**
 * Four notes for the keys, close together around middle C, chosen so each note moves as
 * little as it can from the chord before (voice leading). Chords with five or more notes drop
 * the root (the bass plays it).
 */
export function voiceChord(chord: Chord, prev: number[] | null, centre = 60): number[] {
  const iv = chord.intervals;
  // Most telling notes first: third, seventh, then the colour notes, then the fifth, then the root.
  const order = [iv[1], iv[3], ...iv.slice(4).reverse(), iv[2], iv[0]].filter((x) => x !== undefined);
  const pcs = [...new Set(order.map((i) => (chord.root + i) % 12))].slice(0, 4);
  let best: number[] | null = null;
  let bestCost = Infinity;
  const sorted = [...pcs].sort((a, b) => a - b);
  for (let rot = 0; rot < sorted.length; rot++) {
    for (let base = 36; base <= 60; base += 12) {
      const notes: number[] = [];
      let last = -Infinity;
      for (let k = 0; k < sorted.length; k++) {
        let n = base + sorted[(rot + k) % sorted.length];
        while (n <= last) n += 12;
        notes.push(n);
        last = n;
      }
      const low = notes[0];
      const high = notes[notes.length - 1];
      if (low < centre - 12 || high > centre + 14) continue;
      let cost = 0;
      if (prev) {
        for (let k = 0; k < notes.length; k++) cost += Math.abs(notes[k] - prev[Math.min(k, prev.length - 1)]);
      } else {
        cost += Math.abs((low + high) / 2 - centre) * 2;
      }
      // Keep clear of mud: no seconds at the bottom, and not too wide.
      if (notes[1] - notes[0] < 3 && low < centre - 4) cost += 6;
      if (high - low > 14) cost += (high - low - 14) * 2;
      cost += Math.abs((low + high) / 2 - centre) * 0.35;
      if (cost < bestCost) {
        bestCost = cost;
        best = notes;
      }
    }
  }
  return best ?? sorted.map((pc) => 48 + pc);
}

/** The bass note for a chord: its root, in the octave nearest to the note before. */
export function bassNote(chord: Chord, prev: number | null): number {
  let n = 24 + (chord.bass ?? chord.root); // C1 to B1
  // From A1 (55 Hz) up: lower than that and small speakers lose the note.
  while (n < 33) n += 12;
  if (prev !== null && n + 12 <= 47 && Math.abs(n + 12 - prev) < Math.abs(n - prev)) n += 12;
  return n;
}

/** All notes of `pcs` (relative to `tonic`) from `low` to `high`, ascending. */
export function scaleNotes(tonic: number, pcs: number[], low: number, high: number): number[] {
  const out: number[] = [];
  for (let n = low; n <= high; n++) if (pcs.includes((((n - tonic) % 12) + 12) % 12)) out.push(n);
  return out;
}

/** The note of `candidates` nearest to `target`. */
export function nearest(candidates: number[], target: number): number {
  let best = candidates[0];
  for (const c of candidates) if (Math.abs(c - target) < Math.abs(best - target)) best = c;
  return best;
}
