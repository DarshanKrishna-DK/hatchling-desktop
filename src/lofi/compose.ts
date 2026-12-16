/**
 * Writes a whole piece from a track recipe: a form of sections, chords with voice leading, a
 * bass line, drums, the keys, a second light instrument, a wordless sung line and a line for a
 * lead instrument. Each genre has its own way with every part (lofi follows the kick, jazz
 * walks, a waltz goes oom pah pah), so the moods do not sound alike.
 * Pure and deterministic: the same recipe (and voice range) always gives the same song.
 * Times are in beats from the start; `dt` is a small human push or drag in seconds.
 */
import { Rand } from "./rng";
import { bassNote, chordPcs, DIATONIC, homeChord, isMinorMode, nearest, parseChord, PENTATONIC, pitchClass, scaleNotes, voiceChord, type Chord } from "./theory";
import { buildForm, type Section } from "./form";
import type { DrumStyle, Genre, LeadKind, TrackRecipe } from "./tracks";

export type { Section, SectionKind } from "./form";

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
export type DrumKind = "kick" | "snare" | "rim" | "hat" | "open" | "shaker" | "clap" | "ride" | "brush" | "tamb" | "tomh" | "tomm" | "toml" | "crash" | "riser";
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
export interface Song {
  recipe: TrackRecipe;
  bpm: number;
  /** Beats in a bar. */
  meter: number;
  bars: number;
  /** Length in beats. */
  beats: number;
  sections: Section[];
  keys: NoteEv[];
  pad: PadEv[];
  bass: NoteEv[];
  drums: DrumHit[];
  melody: SungNote[];
  lead: NoteEv[];
  /** The second, lighter instrument (a pulse, a strum, running notes). */
  arp: NoteEv[];
}

export interface ComposeOptions {
  /** Middle of the singing range as a MIDI note (60 is middle C). Set from the mascot. */
  voiceCentre?: number;
}

interface Segment {
  t: number;
  len: number;
  chord: Chord;
  voicing: number[];
  bass: number;
  section: Section;
  bar: number; // bar within the song
}

function readProgression(text: string, tonic: number): Chord[][] {
  return text
    .trim()
    .split(/\s+/)
    .map((bar) => bar.split(",").map((tok) => parseChord(tok, tonic)));
}

/**
 * Lean the off beats late. `unit` is the note that swings: 0.25 leans the off sixteenths (hip
 * hop, funk), 0.5 leans the off eighths (jazz, a light shuffle). Notes between keep their place
 * in the stretched beat.
 */
export function swingTime(t: number, swing: number, unit: number): number {
  if (Math.abs(swing - 0.5) < 1e-6) return t;
  const pair = unit * 2;
  const base = Math.floor(t / pair + 1e-9);
  const f = t / pair - base;
  const g = f < 0.5 ? f * (swing / 0.5) : swing + (f - 0.5) * ((1 - swing) / 0.5);
  return (base + g) * pair;
}

const SWING_UNIT: Record<Genre, number> = { lofi: 0.25, piano: 0.25, ambient: 0.25, rain: 0.25, acoustic: 0.5, funk: 0.25, jazz: 0.5, sleep: 0.25, dance: 0.25, classical: 0.25, synthwave: 0.25 };

// ---------- Drum patterns ----------

type LofiStyle = "boombap" | "halftime" | "soft" | "shuffle";
const KICKS: Record<LofiStyle, string[]> = {
  boombap: ["x.....x...x.....", "x......x..x.....", "x..x......x.....", "x.....x..xx.....", "x.........x..x.."],
  halftime: ["x.........x.....", "x......x........", "x.....x...x....."],
  soft: ["x.......x.......", "x.........x....."],
  shuffle: ["x.....x.x.....x.", "x..x..x...x..x.."],
};
const isLofiStyle = (s: DrumStyle): s is LofiStyle => s === "boombap" || s === "halftime" || s === "soft" || s === "shuffle";

/** One bar on a grid of sixteenths. X is an accent, x a normal hit, o soft, g a ghost. */
type Pattern = Partial<Record<DrumKind, string>>;
interface Kit {
  light: Pattern[];
  full: Pattern[];
  fill: Pattern;
}
type KitStyle = "brushes" | "folk" | "funk" | "house" | "retro" | "pulse";
const KITS: Record<KitStyle, Kit> = {
  house: {
    light: [{ kick: "X...X...X...X...", hat: "..x...x...x...x." }],
    full: [
      { kick: "X...X...X...X...", clap: "....X.......X...", open: "..x...x...x...x.", hat: ".g.g.g.g.g.g.g.g" },
      { kick: "X...X...X...X..x", clap: "....X.......X...", open: "..x...x...x...x.", hat: ".g.g.g.g.g.g.g.g", snare: "...............g" },
    ],
    fill: { kick: "X...X...X...X...", clap: "....X.......X...", open: "..x...x...x.....", hat: ".g.g.g.g.g......", snare: "..........o.oxxX" },
  },
  funk: {
    light: [{ kick: "X.......X.x.....", clap: "....x.......x...", hat: "x.x.x.x.x.x.x.x." }],
    full: [
      { kick: "X.....x.X..x....", snare: "....X.......X...", clap: "....x.......x...", hat: "xgxgxgxgxgxgxgxg" },
      { kick: "X..x....X.x.....", snare: "....X..g.g..X...", clap: "....x.......x...", hat: "xgxgxgxgxgxgxg.g", open: "..............x." },
    ],
    fill: { kick: "X.....x.X.......", snare: "....X.....g.XgXX", clap: "....x...........", hat: "xgxgxgxgxg......" },
  },
  retro: {
    light: [{ kick: "X.........x.....", snare: "........x.......", hat: "x.x.x.x.x.x.x.x." }],
    full: [
      { kick: "X.......X.x.....", snare: "....X.......X...", hat: "x.x.x.x.x.x.x.x." },
      { kick: "X.....x.X.x.....", snare: "....X.......X...", hat: "x.x.x.xgx.x.x.xg" },
    ],
    fill: { kick: "X.......X.......", snare: "....X...........", hat: "x.x.x.x.x.......", tomh: "..........xx....", tomm: "............xx..", toml: "..............xX" },
  },
  folk: {
    light: [{ kick: "x.......o.......", shaker: "x.o.x.o.x.o.x.o." }],
    full: [
      { kick: "X.......x.x.....", rim: "....x.......x...", shaker: "xgogxgogxgogxgog" },
      { kick: "X.......x..x....", rim: "....x.......x.g.", shaker: "xgogxgogxgogxgog", tamb: "....o.......o..." },
    ],
    fill: { kick: "X.......x.......", rim: "....x.......x.xx", shaker: "xgogxgogxgog...." },
  },
  brushes: {
    light: [{ brush: "o...x...o...x...", ride: "o...o.g.o...o.g." }],
    full: [
      { brush: "o...x...o...x...", ride: "x...x.o.x...x.o.", hat: "....o.......o...", kick: "g.......g......." },
      { brush: "o...x...o...x...", ride: "x...x.o.x.o.x.o.", hat: "....o.......o...", kick: "g.........g....." },
    ],
    fill: { brush: "o...x...o...x...", ride: "x...x.o.x...x...", hat: "....o.......o...", snare: "..........g.o.x." },
  },
  pulse: {
    light: [{ kick: "o...............", hat: "........g......." }],
    full: [{ kick: "o.......g.......", hat: "....g.......g...", shaker: "..g...g...g...g." }],
    fill: { kick: "o.......g.......", hat: "....g.......g...", shaker: "..g...g...g...g." },
  },
};
const HIT_VEL: Record<string, number> = { X: 1, x: 0.72, o: 0.45, g: 0.22 };

// ---------- Bass and keys patterns ----------

/** Funk bass on sixteenths: R root, 8 the octave, 5 the fifth, 7 the seventh, a a step into the next chord. */
const FUNK_BASS = ["R..R..8.R..R.5.a", "R.....R8..R.5.7.", "R.8.R..R..8.R.5.", "R..R.8..R.R..8.a", "R.8.R.8.R.8.R.8."];
const FUNK_COMP = ["..x.....x..x....", "....x..x......x.", "x.....x....x....", "..x..x....x..x.."];
const CHICK = ["x.xx.xx.x.xx.xx.", "xx.x.xx.xx.x.x..", "x.x.xx.x.x.xx.x."];
const CHARLESTON = ["x.....x.........", "......x.....x...", "x.........x.....", "....x.........x.", "......x........."];
const HOUSE_COMP = ["x..x..x...x..x..", "x..x..x..x..x.x.", "..x..x..x..x..x."];
/** Finger picking over eight eighths: T the thumb on the root, F the thumb on the fifth, 1 to 3 the fingers. */
const TRAVIS = ["T213F213", "T132F132", "T321F312"];

/** Singable rhythms over two bars: [start beat, length in beats]. */
type Rhythm = [number, number][];
const RHYTHMS: Record<"sparse" | "medium" | "busy", Rhythm[]> = {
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
  busy: [
    [[0, 0.5], [0.5, 0.5], [1, 0.5], [1.5, 1], [2.5, 0.5], [3, 1], [4, 0.5], [4.5, 0.5], [5, 1], [6, 1.5]],
    [[0.5, 0.5], [1, 0.5], [1.5, 0.5], [2, 1], [3, 0.5], [3.5, 1], [4.5, 0.5], [5, 0.5], [5.5, 0.5], [6, 1.5]],
    [[0, 1], [1, 0.5], [1.5, 0.5], [2, 0.5], [2.5, 1.5], [4, 0.5], [4.5, 0.5], [5, 0.5], [5.5, 2]],
    [[0, 0.5], [0.5, 0.5], [1, 1], [2, 0.5], [2.5, 0.5], [3, 1], [4.5, 0.5], [5, 0.5], [5.5, 0.5], [6, 1.5]],
  ],
};
/** The same for three beats in a bar. */
const RHYTHMS_3: Record<"sparse" | "medium" | "busy", Rhythm[]> = {
  sparse: [
    [[0, 2], [2, 1], [3, 2.5]],
    [[0, 1], [1, 1], [2, 1], [3, 2.5]],
    [[0, 3], [3, 1], [4, 1.5]],
    [[1, 1], [2, 1], [3, 2.5]],
  ],
  medium: [
    [[0, 1], [1, 0.5], [1.5, 0.5], [2, 1], [3, 2], [5, 0.75]],
    [[0, 1.5], [1.5, 0.5], [2, 1], [3, 1], [4, 0.5], [4.5, 0.5], [5, 0.75]],
    [[0, 0.5], [0.5, 0.5], [1, 1], [2, 1], [3, 2.5]],
    [[0, 2], [2, 0.5], [2.5, 0.5], [3, 1], [4, 1.75]],
  ],
  busy: [
    [[0, 0.5], [0.5, 0.5], [1, 1], [2, 0.5], [2.5, 0.5], [3, 1], [4, 0.5], [4.5, 0.5], [5, 0.75]],
    [[0, 1], [1, 0.5], [1.5, 0.5], [2, 1], [3, 0.5], [3.5, 0.5], [4, 1.75]],
    [[0, 0.5], [0.5, 0.5], [1, 0.5], [1.5, 0.5], [2, 1], [3, 2.5]],
  ],
};

/** Where each lead instrument sounds best, as MIDI notes. */
const LEAD_RANGE: Record<LeadKind, [number, number]> = {
  kalimba: [69, 88],
  bell: [69, 88],
  glass: [69, 88],
  sax: [58, 77],
  synth: [65, 84],
  whistle: [72, 91],
  grand: [67, 86],
  felt: [67, 86],
};

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));
/** Four notes from a voicing, low to high: a triad gets its lowest notes again an octave up. */
const four = (v: number[]): number[] => (v.length >= 4 ? v.slice(0, 4) : [...v, v[0] + 12, v[1] + 12].slice(0, 4));
/** The note with pitch class `pc` nearest to `near`, kept from `lo` to `hi`. */
function pcNear(pc: number, near: number, lo: number, hi: number): number {
  let n = near - ((((near - pc) % 12) + 12) % 12);
  if (near - n > 6) n += 12;
  while (n < lo) n += 12;
  while (n > hi) n -= 12;
  return n;
}

export function compose(recipe: TrackRecipe, opts: ComposeOptions = {}): Song {
  const root = new Rand(recipe.seed);
  const genre = recipe.genre;
  const M = recipe.meter;
  const STEPS = M * 4;
  const tonic = pitchClass(recipe.key);
  const progA = readProgression(recipe.a, tonic);
  const progB = readProgression(recipe.b, tonic);
  const minor = isMinorMode(recipe.mode);
  const plain = genre === "piano" || genre === "rain" || genre === "acoustic" || genre === "dance" || genre === "synthwave";
  const homeToken = genre === "classical" ? (minor ? "itri" : "Itri") : plain ? (minor ? "iadd9" : "Iadd9") : homeChord(recipe.mode);
  const home = parseChord(homeToken, tonic);
  const sw = (t: number) => swingTime(t, recipe.swing, SWING_UNIT[genre]);

  // ---------- Form and chords ----------
  const sections = buildForm(genre, recipe.tempo, M);
  const bars = sections.reduce((n, s) => n + s.bars, 0);
  const total = bars * M;
  const quiet = (s: Section) => s.kind === "I" || s.kind === "O" || s.kind === "S";
  const nextOf = (s: Section): Section | undefined => sections[sections.indexOf(s) + 1];

  const segments: Segment[] = [];
  let prevVoicing: number[] | null = null;
  let prevBass: number | null = null;
  const voiceCentre = genre === "acoustic" ? 57 : genre === "dance" ? 64 : genre === "classical" ? 55 : 60;
  for (const section of sections) {
    const prog = section.kind === "B" || section.kind === "W" ? progB : progA;
    for (let k = 0; k < section.bars; k++) {
      const ending = section.kind === "O" && k >= section.bars - 2;
      const chords = ending ? [home] : prog[k % prog.length];
      const len = M / chords.length;
      chords.forEach((chord, i) => {
        const voicing = voiceChord(chord, prevVoicing, voiceCentre);
        const bass = bassNote(chord, prevBass);
        prevVoicing = voicing;
        prevBass = bass;
        segments.push({ t: (section.bar + k) * M + i * len, len, chord, voicing, bass, section, bar: section.bar + k });
      });
    }
  }
  const segmentAt = (t: number): Segment => {
    let lo = 0;
    let hi = segments.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (segments[mid].t <= t + 1e-6) lo = mid;
      else hi = mid - 1;
    }
    return segments[lo];
  };
  const byBar = new Map<number, Segment[]>();
  for (const s of segments) {
    const list = byBar.get(s.bar);
    if (list) list.push(s);
    else byBar.set(s.bar, [s]);
  }
  const barSegments = (bar: number) => byBar.get(bar) ?? [];

  // ---------- Drums ----------
  const drums: DrumHit[] = [];
  const dr = root.fork("drums");
  const style = recipe.drums;
  const jitterOf = (kind: DrumKind) => (kind === "kick" ? 0.002 : kind === "snare" || kind === "rim" || kind === "clap" ? 0.004 : 0.006);
  if (isLofiStyle(style) && M === 4) {
    const main = dr.pick(KICKS[style]);
    let alt = dr.pick(KICKS[style]);
    if (alt === main) alt = KICKS[style][(KICKS[style].indexOf(main) + 1) % KICKS[style].length];
    for (const section of sections) {
      for (let k = 0; k < section.bars; k++) {
        const t0 = (section.bar + k) * M;
        const last = k === section.bars - 1;
        // Which parts of the kit play in this bar.
        let layer: "full" | "light" | "hats" | "pickup" | "none" = "full";
        if (section.kind === "I") layer = last ? "pickup" : "none";
        else if (section.kind === "S") layer = k < 4 ? "hats" : "light";
        else if (section.kind === "O") layer = k < 2 ? "light" : "none";
        if (layer === "none") continue;
        const hit = (step: number, kind: DrumKind, vel: number, late = 0) => {
          drums.push({
            t: sw(t0 + step / 4),
            kind,
            vel: clamp(vel * (1 + dr.bell() * 0.09), 0.05, 1),
            dt: late + dr.bell() * jitterOf(kind),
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
  } else if (style !== "none" && !isLofiStyle(style) && M === 4) {
    const kit = KITS[style];
    const late: Partial<Record<DrumKind, number>> = style === "brushes" ? { snare: 0.008, brush: 0.004 } : { snare: 0.004, clap: 0.006 };
    const put = (t0: number, pattern: Pattern, scale = 1, only?: (kind: DrumKind) => boolean) => {
      for (const kind of Object.keys(pattern) as DrumKind[]) {
        if (only && !only(kind)) continue;
        const row = pattern[kind]!;
        for (let s = 0; s < 16; s++) {
          const v = HIT_VEL[row[s]];
          if (!v) continue;
          drums.push({ t: sw(t0 + s / 4), kind, vel: clamp(v * scale * (1 + dr.bell() * 0.07), 0.04, 1), dt: (late[kind] ?? 0) + dr.bell() * jitterOf(kind) });
        }
      }
    };
    const top = (kind: DrumKind) => kind !== "kick" && kind !== "snare" && kind !== "clap";
    for (const section of sections) {
      const big = section.level >= 3 && (style === "house" || style === "retro" || style === "funk");
      for (let k = 0; k < section.bars; k++) {
        const t0 = (section.bar + k) * M;
        const last = k === section.bars - 1;
        const half = section.bars / 2;
        if (section.kind === "I") {
          // The top of the kit first, then the whole light pattern, then a fill into the song.
          if (last) put(t0, kit.fill, 0.85);
          else if (k >= half) put(t0, kit.light[0], 0.9);
          else if (style !== "pulse") put(t0, kit.light[0], 0.7, top);
          continue;
        }
        if (section.kind === "O") {
          if (k < section.bars - 2) put(t0, kit.light[0], 0.85);
          else if (k === section.bars - 2 && (style === "house" || style === "retro" || style === "funk")) drums.push({ t: t0, kind: "crash", vel: 0.5, dt: 0 });
          continue;
        }
        if (section.kind === "S") {
          // The breakdown: the kick steps out, then the kit builds back.
          if (k < half) put(t0, kit.light[0], 0.75, top);
          else if (style === "house" || style === "retro") {
            put(t0, kit.light[0], 0.8, top);
            // A snare roll that doubles its speed, and a rising rush of noise.
            const every = k < section.bars - 2 ? 4 : k < section.bars - 1 ? 2 : 1;
            const span = section.bars - half;
            for (let s = 0; s < 16; s += every) drums.push({ t: t0 + s / 4, kind: "snare", vel: clamp(0.2 + (0.55 * (k - half + s / 16)) / span, 0.1, 0.85), dt: dr.bell() * 0.003 });
            if (k === section.bars - 2) drums.push({ t: t0, kind: "riser", vel: 0.7, dt: 0 });
          } else if (last) put(t0, kit.fill, 0.9);
          else put(t0, kit.light[0], 0.9);
          continue;
        }
        if (k === 0 && big) drums.push({ t: t0, kind: "crash", vel: 0.55, dt: 0 });
        if (last && section.level >= 2 && nextOf(section)?.kind !== "O") put(t0, kit.fill);
        else if (section.level <= 1) put(t0, kit.light[k % kit.light.length]);
        else put(t0, kit.full[k % 4 === 3 ? kit.full.length - 1 : 0]);
        // A brush player answers the band now and then.
        if (style === "brushes" && section.level >= 2 && !last && dr.chance(0.35)) {
          drums.push({ t: sw(t0 + dr.pick([6, 14, 10]) / 4), kind: "snare", vel: 0.2 + dr.next() * 0.12, dt: 0.006 });
        }
      }
    }
  }
  drums.sort((x, y) => x.t - y.t);

  // ---------- Bass ----------
  const bass: NoteEv[] = [];
  const br = root.fork("bass");
  const line = recipe.bassLine;
  const lowOf = (seg: Segment) => seg.chord.bass ?? seg.chord.root;
  if (line === "kick") {
    // Lofi: the bass follows the kick and plays the root.
    const kickTimes = drums.filter((d) => d.kind === "kick").map((d) => d.t);
    for (const section of sections) {
      if (section.kind === "I") continue;
      for (let k = 0; k < section.bars; k++) {
        const t0 = (section.bar + k) * M;
        const inBar = kickTimes.filter((t) => t >= t0 - 1e-6 && t < t0 + M - 1e-6);
        const starts = inBar.length ? inBar : [t0];
        // A chord that changes mid bar always gets its root, kick or not.
        for (const s of barSegments(section.bar + k)) if (!starts.some((t) => Math.abs(t - s.t) < 0.26)) starts.push(s.t);
        starts.sort((x, y) => x - y);
        starts.forEach((t, i) => {
          const seg = segmentAt(t);
          const next = i + 1 < starts.length ? starts[i + 1] : t0 + M;
          const held = inBar.length === 0;
          let midi = seg.bass;
          // Later notes in the bar sometimes take the fifth or the octave.
          if (i > 0 && br.chance(0.22)) midi += br.chance(0.6) ? 7 : 12;
          if (midi > 50) midi -= 12;
          bass.push({ t, dur: held ? M - 0.3 : Math.min(next - t - 0.06, 1.9), midi, vel: i === 0 ? 0.92 : 0.78, dt: br.bell() * 0.003 });
        });
      }
    }
  } else if (line === "root") {
    // One long root under each chord. The same root twice in a row is held, not struck again.
    let prevSeg: Segment | null = null;
    for (const seg of segments) {
      if (seg.section.kind === "I" && genre !== "ambient" && seg.bar < seg.section.bars - 2) continue;
      const prev = bass[bass.length - 1];
      if (prev && prevSeg && prev.midi === seg.bass && Math.abs(prevSeg.t + prevSeg.len - seg.t) < 1e-6 && prev.dur + seg.len <= 2 * M) {
        prev.dur += seg.len;
      } else {
        bass.push({ t: seg.t, dur: seg.len - 0.15, midi: seg.bass, vel: quiet(seg.section) ? 0.62 : 0.78, dt: br.bell() * 0.004 });
      }
      prevSeg = seg;
    }
  } else if (line === "alt") {
    // Root on one, fifth on three, and now and then a step up into the next chord.
    for (const section of sections) {
      for (let k = 0; k < section.bars; k++) {
        const bar = section.bar + k;
        const t0 = bar * M;
        if (section.kind === "I" && k < section.bars / 2) continue;
        for (const seg of barSegments(bar)) {
          const lowRoot = pcNear(lowOf(seg), 38, 31, 45);
          const simple = quiet(section) || section.level <= 1;
          bass.push({ t: seg.t, dur: simple ? seg.len - 0.3 : Math.min(seg.len, 2) - 0.25, midi: lowRoot, vel: 0.9, dt: br.bell() * 0.004 });
          if (simple || seg.len < M) continue;
          const fifth = lowRoot + 7 <= 47 ? lowRoot + 7 : lowRoot - 5;
          bass.push({ t: sw(t0 + 2), dur: 1.5, midi: fifth, vel: 0.76, dt: br.bell() * 0.004 });
          const next = segmentAt(t0 + M);
          if (next !== seg && t0 + M < total && br.chance(0.4)) {
            const target = pcNear(lowOf(next), lowRoot, 31, 45);
            const step = target > lowRoot ? target - 2 : target + 2;
            bass[bass.length - 1].dur = 1.3;
            bass.push({ t: sw(t0 + 3.5), dur: 0.45, midi: step, vel: 0.7, dt: br.bell() * 0.004 });
          }
        }
      }
    }
  } else if (line === "walk") {
    // Jazz: a note on every beat, chord notes on the way and a half step into each new chord.
    let prev = pcNear(segments[0].chord.root, 36, 29, 46);
    let dir = 1;
    for (const section of sections) {
      for (let k = 0; k < section.bars; k++) {
        const t0 = (section.bar + k) * M;
        if (section.kind === "I" && k < section.bars - 2) continue;
        const two = quiet(section) || section.level <= 1; // a two feel: only beats one and three
        for (let b = 0; b < M; b++) {
          if (two && b % 2 === 1) continue;
          const t = t0 + b;
          const seg = segmentAt(t);
          const step = two ? 2 : 1;
          const nextSeg = t + step < total ? segmentAt(t + step) : seg;
          const first = Math.abs(t - seg.t) < 1e-6;
          let midi: number;
          if (first) {
            midi = pcNear(lowOf(seg), prev, 29, 46);
          } else if (nextSeg !== seg && !two) {
            const target = pcNear(lowOf(nextSeg), prev, 29, 46);
            const side = prev <= target ? -1 : 1;
            midi = target + side * (br.chance(0.7) ? 1 : 2);
            if (midi === prev) midi = target - side;
          } else {
            const pcs = chordPcs({ ...seg.chord, intervals: seg.chord.intervals.slice(0, 4) });
            const tones: number[] = [];
            for (let n = 29; n <= 48; n++) if (pcs.includes(n % 12)) tones.push(n);
            if (prev >= 44) dir = -1;
            else if (prev <= 31) dir = 1;
            else if (br.chance(0.25)) dir = -dir;
            const ahead = tones.filter((n) => (dir > 0 ? n > prev : n < prev));
            const others = tones.filter((n) => n !== prev);
            midi = ahead.length ? (dir > 0 ? ahead[0] : ahead[ahead.length - 1]) : others.length ? nearest(others, prev) : prev;
          }
          midi = clamp(midi, 28, 48);
          bass.push({ t: sw(t), dur: two ? 1.7 : 0.92, midi, vel: b === 0 ? 0.9 : b % 2 === 1 ? 0.84 : 0.78, dt: 0.004 + br.bell() * 0.005 });
          prev = midi;
        }
      }
    }
  } else if (line === "funk" || line === "drive" || line === "offbeat") {
    const tables: Record<string, { full: string[]; light: string }> = {
      funk: { full: FUNK_BASS, light: "R.......R..R...." },
      drive: { full: ["R.R.R.R.R.R.R.R.", "R.R.8.R.R.R.8.R.", "R.R.R.R.R.R.8.8."], light: "R...R...R...R..." },
      offbeat: { full: ["..R...R...R...R.", "..R...R...R.8.R.", "..R.R.R...R.R.R."], light: "R..............." },
    };
    const table = tables[line];
    const main = br.pick(table.full);
    let alt = br.pick(table.full);
    if (alt === main) alt = table.full[(table.full.indexOf(main) + 1) % table.full.length];
    for (const section of sections) {
      for (let k = 0; k < section.bars; k++) {
        const t0 = (section.bar + k) * M;
        if (section.kind === "I" && k < section.bars / 2) continue;
        if (section.kind === "O" && k >= section.bars - 2) {
          if (k === section.bars - 2) bass.push({ t: t0, dur: 2 * M - 1, midi: pcNear(home.root, 36, 28, 43), vel: 0.85, dt: 0 });
          continue;
        }
        const light = quiet(section) || section.level <= 1;
        const pattern = light ? table.light : k % 4 === 3 ? alt : main;
        for (let s = 0; s < STEPS && s < pattern.length; s++) {
          const c = pattern[s];
          if (c === ".") continue;
          const t = t0 + s / 4;
          const seg = segmentAt(t);
          const low = pcNear(lowOf(seg), 36, 28, 43);
          let until = s + 1;
          while (until < STEPS && pattern[until] === ".") until++;
          const gap = (until - s) / 4;
          let midi = low;
          let dur = Math.min(gap * 0.85, line === "funk" ? 0.55 : light ? M - 0.4 : line === "drive" ? 0.36 : 0.4);
          let vel = s % 4 === 0 ? 0.92 : 0.8;
          if (c === "8") {
            midi = low + 12;
            dur = Math.min(dur, 0.22);
            vel = 0.86;
          } else if (c === "5") midi = low + 7;
          else if (c === "7") midi = low + (seg.chord.intervals[3] ?? (seg.chord.intervals[1] === 3 ? 10 : 9));
          else if (c === "a") {
            const next = segmentAt(t0 + M < total ? t0 + M : t);
            midi = pcNear(lowOf(next), 36, 28, 43) - 1;
            dur = 0.2;
            vel = 0.74;
          }
          bass.push({ t: sw(t), dur, midi, vel, dt: br.bell() * 0.003 });
        }
      }
    }
  }
  bass.sort((x, y) => x.t - y.t);

  // ---------- Keys, pad and the second instrument ----------
  const keys: NoteEv[] = [];
  const pad: PadEv[] = [];
  const arp: NoteEv[] = [];
  const kr = root.fork("keys");
  const ar = root.fork("arp");
  interface KeyHit {
    t: number;
    notes: number[];
    vel: number;
    main: boolean;
    dur?: number;
    /** Seconds between the notes of a rolled chord. */
    roll?: number;
  }
  const hits: KeyHit[] = [];
  const one = (t: number, midi: number, vel: number, dur: number, dt = 0) => keys.push({ t: sw(t), dur, midi, vel: vel * (1 + kr.bell() * 0.05), dt: dt + kr.bell() * 0.004 });
  /** Louder towards the middle of an eight bar phrase, softer at its ends. */
  const phrase = (seg: Segment) => 0.86 + 0.18 * Math.sin((Math.PI * ((seg.bar - seg.section.bar) % 8)) / 8);
  const travis = kr.pick(TRAVIS);
  const funkMain = kr.pick(FUNK_COMP);
  const funkAlt = FUNK_COMP[(FUNK_COMP.indexOf(funkMain) + 1 + kr.int(0, 1)) % FUNK_COMP.length];
  const houseMain = kr.pick(HOUSE_COMP);
  const houseAlt = HOUSE_COMP[(HOUSE_COMP.indexOf(houseMain) + 1) % HOUSE_COMP.length];
  const chickMain = ar.pick(CHICK);
  let lowPrev: number[] | null = null;

  segments.forEach((seg, i) => {
    const kind = seg.section.kind;
    const hush = quiet(seg.section);
    const level = seg.section.level;
    const barInSection = seg.bar - seg.section.bar;
    const closing = kind === "O" && barInSection >= seg.section.bars - 2;
    const v4 = four(seg.voicing);
    const upper = seg.voicing.slice(1);
    const v = (hush ? 0.62 : 0.74 + 0.03 * level) * (genre === "classical" || genre === "piano" ? phrase(seg) : 1);
    let comp = recipe.comp;
    if (hush && (comp === "push" || comp === "stabs")) comp = "held";

    if (comp === "arp") {
      const order = seg.len >= 4 ? [0, 1, 2, 3, 2, 1, 2, 3] : [0, 1, 2, 3];
      order.forEach((n, j) => {
        hits.push({ t: seg.t + j * 0.5, notes: [v4[n]], vel: v * (j === 0 ? 0.95 : 0.62 + kr.next() * 0.14), main: false, dur: j === 0 ? 2.2 : 1.4 });
      });
    } else if (comp === "stabs") {
      hits.push({ t: seg.t, notes: seg.voicing, vel: v, main: false, dur: 0.95 });
      hits.push({ t: seg.t + 1.5, notes: upper, vel: v * 0.68, main: false, dur: 0.45 });
      if (seg.len >= 4) {
        hits.push({ t: seg.t + 2.5, notes: seg.voicing, vel: v * 0.8, main: false, dur: 1.0 });
        if (kr.chance(0.4)) hits.push({ t: seg.t + 3.5, notes: upper, vel: v * 0.55, main: false, dur: 0.4 });
      }
    } else if (comp === "held" || comp === "push") {
      // One chord per change, let it ring. "push" comes in half a beat early.
      const early = comp === "push" && i > 0 && kr.chance(0.7) ? 0.5 : 0;
      hits.push({ t: seg.t - early, notes: seg.voicing, vel: v, main: true });
      if (seg.len >= 4 && kr.chance(comp === "push" ? 0.5 : 0.35)) hits.push({ t: seg.t + 2.5, notes: upper, vel: v * 0.56, main: false, dur: 1.3 });
    } else if (comp === "flow") {
      // Quiet piano: the chord unfolds in even eighths, the same shape every bar.
      const slow = hush || closing;
      const shape = slow ? [0, 1, 2, 3] : M === 3 ? [0, 1, 2, 3, 2, 1] : [0, 1, 2, 3, 2, 1, 2, 3];
      const gap = slow ? 1 : 0.5;
      shape.forEach((n, j) => {
        const t = seg.t + j * gap;
        if (t >= seg.t + seg.len - 1e-6) return;
        one(t, v4[n], v * (j === 0 ? 0.9 : j % 2 === 0 ? 0.62 : 0.52), j === 0 ? 2.6 : 1.3);
      });
    } else if (comp === "broken") {
      // Rainy piano: the chord rolls upward and rings, and its top answers late in the bar.
      v4.forEach((n, j) => {
        if (j * 0.5 < seg.len) one(seg.t + j * 0.5, n, v * (j === 0 ? 0.88 : 0.7 - j * 0.03), seg.len - j * 0.5 + 0.6, kr.bell() * 0.012);
      });
      if (!hush && seg.len >= M && kr.chance(0.6)) {
        one(seg.t + M - 1.5, v4[2], v * 0.5, 1.6, kr.bell() * 0.012);
        one(seg.t + M - 1, v4[3], v * 0.56, 1.4, kr.bell() * 0.012);
      }
    } else if (comp === "travis") {
      // Finger picked guitar: the thumb keeps time on the low strings, the fingers fill in between.
      const thumb = pcNear(lowOf(seg), 45, 40, 52);
      const fifth = thumb + (seg.chord.intervals[2] ?? 7);
      const count = Math.round(seg.len * 2);
      for (let j = 0; j < count; j++) {
        const c = travis[j % travis.length];
        const isThumb = c === "T" || c === "F";
        if ((hush || closing) && j % 2 === 1) continue;
        const midi = c === "T" ? thumb : c === "F" ? fifth : v4[Number(c)];
        one(seg.t + j * 0.5, midi, v * (isThumb ? 0.9 : 0.62 + kr.next() * 0.1), isThumb ? 1.7 : 1.1, isThumb ? 0 : 0.004);
      }
    } else if (comp === "funk") {
      // Short chords off the beat.
      const pattern = barInSection % 4 === 3 ? funkAlt : funkMain;
      const from = Math.round((seg.t - seg.bar * M) * 4);
      const notes = upper.length >= 3 ? upper : seg.voicing;
      let any = false;
      for (let s = from; s < from + seg.len * 4; s++) {
        if (pattern[s] !== "x") continue;
        if ((hush || level <= 1) && any) break;
        hits.push({ t: seg.bar * M + s / 4, notes, vel: v * (any ? 0.84 : 1), main: false, dur: hush ? 1.2 : 0.3, roll: 0.004 });
        any = true;
      }
      if (!any) hits.push({ t: seg.t, notes, vel: v * 0.8, main: false, dur: 0.4, roll: 0.004 });
    } else if (comp === "charleston") {
      // Jazz comping: two short, loose chords a bar, and now and then none at all.
      const notes = upper.length >= 3 ? upper : seg.voicing;
      if (closing) {
        if (barInSection === seg.section.bars - 2) hits.push({ t: seg.t, notes: seg.voicing, vel: v, main: false, dur: 2 * M });
      } else if (seg.len < M) {
        hits.push({ t: seg.t, notes, vel: v * 0.86, main: false, dur: 0.9 });
      } else if (!kr.chance(hush || level <= 1 ? 0.3 : 0.12)) {
        const pattern = kr.pick(CHARLESTON);
        const steps: number[] = [];
        for (let s = 0; s < 16; s++) if (pattern[s] === "x") steps.push(s);
        steps.forEach((s, j) => {
          const until = j + 1 < steps.length ? steps[j + 1] : 16;
          hits.push({ t: seg.t + s / 4, notes, vel: v * (j === 0 ? 0.92 : 0.8), main: false, dur: Math.min(1.4, ((until - s) / 4) * 0.8) });
        });
      }
    } else if (comp === "roll") {
      // A slow roll up the chord, very soft.
      v4.forEach((n, j) => {
        if (j * 0.5 < seg.len) one(seg.t + j * 0.5, n, v * (0.62 - j * 0.03), seg.len - j * 0.5 + 1.2, kr.bell() * 0.02);
      });
    } else if (comp === "house") {
      // Bright chords in a three, three, two push across the bar.
      if (hush || level <= 1) {
        hits.push({ t: seg.t, notes: seg.voicing, vel: v * 0.8, main: false, dur: seg.len - 0.4, roll: 0.006 });
      } else {
        const pattern = barInSection % 4 === 3 ? houseAlt : houseMain;
        const from = Math.round((seg.t - seg.bar * M) * 4);
        for (let s = from; s < from + seg.len * 4; s++) if (pattern[s] === "x") hits.push({ t: seg.bar * M + s / 4, notes: seg.voicing, vel: v * (s % 4 === 0 ? 1 : 0.86), main: false, dur: 0.24, roll: 0.002 });
      }
    } else if (comp === "alberti" || comp === "waltz" || comp === "prelude" || comp === "nocturne") {
      // The left hand of a classical piece, voiced below the tune.
      const low: number[] = voiceChord(seg.chord, lowPrev, 52);
      lowPrev = low;
      const l3 = low.slice(0, 3);
      const deep = pcNear(lowOf(seg), 41, 36, 47);
      if (closing) {
        // The last chord: bass and chord together, left to ring.
        if (barInSection === seg.section.bars - 2) {
          one(seg.t, deep, v * 0.9, 2 * M, 0);
          low.forEach((n, j) => one(seg.t, n, v * 0.7, 2 * M, 0.02 + j * 0.018));
        }
      } else if (comp === "alberti") {
        // Low, high, middle, high.
        const gap = recipe.tempo <= 76 ? 0.25 : 0.5;
        const count = Math.round(seg.len / gap);
        const shape = [0, 2, 1, 2];
        for (let j = 0; j < count; j++) one(seg.t + j * gap, l3[shape[j % 4]], v * (j % 4 === 0 ? 0.78 : 0.52), gap * 1.15);
      } else if (comp === "waltz") {
        // Oom pah pah.
        one(seg.t, deep, v * 0.86, 1.1);
        const chord = l3.map((n) => (n < 50 ? n + 12 : n));
        for (let b = 1; b < seg.len; b++) hits.push({ t: seg.t + b, notes: chord, vel: v * (b === 1 ? 0.56 : 0.5), main: false, dur: 0.5, roll: 0.003 });
      } else if (comp === "prelude") {
        // A broken chord that climbs, twice a bar, as in a keyboard prelude.
        const up = [...low, low[0] + 12, low[1] + 12].slice(0, 5);
        const shape = M === 3 ? [0, 1, 2, 3, 4, 2] : [0, 1, 2, 3, 4, 2, 3, 4];
        const count = Math.round(seg.len * 4);
        for (let j = 0; j < count; j++) {
          const head = j % shape.length;
          const n = shape[head];
          one(seg.t + j * 0.25, n === 0 ? deep + 12 : up[n], v * (head === 0 ? 0.82 : head === 1 ? 0.62 : 0.54), head === 0 ? 1.9 : head === 1 ? 1.6 : 0.32);
        }
      } else {
        // Nocturne: a wide, slow arpeggio from a deep bass note.
        const third = seg.chord.intervals[1] ?? 4;
        const fifth = seg.chord.intervals[2] ?? 7;
        const wide = [deep, deep + fifth, deep + 12 + third, deep + 12 + fifth];
        const shape = M === 3 ? [0, 1, 2, 3, 2, 1] : [0, 1, 2, 3, 2, 1, 2, 1];
        const count = Math.round(seg.len * 2);
        for (let j = 0; j < count; j++) one(seg.t + j * 0.5, wide[shape[j % shape.length]], v * (j === 0 ? 0.84 : 0.5), j === 0 ? seg.len - 0.2 : 1.1, kr.bell() * 0.008);
      }
    }

    // ----- The pad holds the chord under everything -----
    if (recipe.pad > 0) {
      const notes = recipe.padKind === "saw" ? seg.voicing : upper;
      const prev = pad[pad.length - 1];
      const padVel = kind === "S" || kind === "O" ? 1 : kind === "I" ? 0.72 : 0.8;
      const same = !!prev && prev.notes.length === notes.length && prev.notes.every((n, j) => n === notes[j]) && Math.abs(prev.t + prev.dur - seg.t) < 1e-6 && prev.vel === padVel;
      // The same chord again is one long swell, not two.
      if (same && prev.dur < 4 * M) prev.dur += seg.len;
      else pad.push({ t: seg.t, dur: seg.len, notes, vel: padVel });
    }

    // ----- The second instrument -----
    const second = recipe.arp;
    if (second === "pulse" && !closing) {
      // A steady soft pulse on one note of the chord.
      if (!(kind === "I" && barInSection < 2)) {
        const pcs = [seg.chord.root, (seg.chord.root + (seg.chord.intervals[2] ?? 7)) % 12];
        const midi = nearest(pcs.map((pc) => pcNear(pc, 67, 62, 73)), 67);
        const fadeIn = kind === "I" ? clamp((barInSection - 1) / 2, 0.3, 1) : 1;
        const accents = [0.5, 0.28, 0.38, 0.28];
        for (let j = 0; j < seg.len * 2; j++) arp.push({ t: seg.t + j * 0.5, dur: 0.4, midi, vel: accents[j % 4] * (hush ? 0.7 : 1) * fadeIn, dt: ar.bell() * 0.003 });
      }
    } else if (second === "seq" && (level >= 2 || kind === "S") && !closing) {
      // A soft sequence that swells and falls away over the section.
      const order = [0, 2, 1, 3, 2, 0, 3, 1];
      const swell = 0.5 + 0.5 * Math.sin((Math.PI * (barInSection + 0.5)) / seg.section.bars);
      const gap = level >= 3 ? 0.5 : 1;
      const from = Math.round((seg.t - seg.section.bar * M) / gap);
      for (let j = 0; j < seg.len / gap; j++) {
        arp.push({ t: seg.t + j * gap, dur: gap * 0.9, midi: v4[order[(from + j) % 8]] + 12, vel: (kind === "S" ? 0.26 : 0.4) * swell * (0.85 + ar.next() * 0.3), dt: ar.bell() * 0.004 });
      }
    } else if (second === "strum" && level >= 2 && !hush && seg.len >= M) {
      // A second guitar strums on two and four, with a light up stroke before the bar turns.
      const strum = (t: number, vel: number, up: boolean) => {
        const notes = up ? [...v4].reverse().slice(0, 3) : v4;
        notes.forEach((n, j) => arp.push({ t: sw(t), dur: up ? 0.3 : 0.55, midi: n, vel: vel * (1 - j * 0.04), dt: j * (up ? 0.009 : 0.014) + ar.bell() * 0.002 }));
      };
      strum(seg.t + 1, 0.56, false);
      strum(seg.t + 3, 0.6, false);
      if (level >= 3 || ar.chance(0.4)) strum(seg.t + 3.5, 0.36, true);
      if (level >= 3 && ar.chance(0.5)) strum(seg.t + 1.5, 0.32, true);
    } else if (second === "chick" && level >= 2 && !hush) {
      // A muted guitar ticking sixteenths on one note.
      const midi = pcNear(seg.chord.root, 66, 60, 71);
      const from = Math.round((seg.t - seg.bar * M) * 4);
      for (let s = from; s < from + seg.len * 4; s++) {
        if (chickMain[s] !== "x") continue;
        arp.push({ t: sw(seg.bar * M + s / 4), dur: 0.11, midi: s % 8 === 4 ? midi + 7 : midi, vel: s % 4 === 0 ? 0.5 : 0.36 + ar.next() * 0.08, dt: ar.bell() * 0.003 });
      }
    } else if (second === "pluck" && !closing && !(kind === "I" && barInSection < 4)) {
      // Running notes up and down the chord.
      const up = [...v4, v4[0] + 12, v4[1] + 12];
      const fast = level >= 3 || (genre === "synthwave" && level >= 2);
      const gap = fast ? 0.25 : 0.5;
      const shape = fast ? [0, 1, 2, 3, 4, 3, 2, 1] : [0, 2, 1, 3];
      const from = Math.round((seg.t - seg.bar * M) / gap);
      for (let j = 0; j < seg.len / gap; j++) {
        arp.push({ t: seg.t + j * gap, dur: gap * 0.8, midi: up[shape[(from + j) % shape.length]] + 12, vel: ((from + j) % 4 === 0 ? 0.6 : 0.42) * (hush ? 0.6 : 1), dt: ar.bell() * 0.002 });
      }
    }
  });

  // Ambient: one deep drone under each section, root and fifth.
  if (recipe.padKind === "drone") {
    const low = pcNear(tonic, 38, 33, 44);
    for (const section of sections) {
      for (let k = 0; k < section.bars; k += 4) {
        const len = Math.min(4, section.bars - k) * M;
        pad.push({ t: (section.bar + k) * M, dur: len, notes: [low, low + 7], vel: section.kind === "S" ? 1 : 0.85 });
      }
    }
    pad.sort((x, y) => x.t - y.t);
  }

  hits.sort((x, y) => x.t - y.t);
  const mains = hits.filter((h) => h.main);
  const laidBack = genre === "lofi" || genre === "jazz"; // these keys sit a touch behind the beat
  for (const h of hits) {
    let dur = h.dur;
    if (dur === undefined) {
      const next = mains[mains.indexOf(h) + 1];
      dur = Math.min(M + 0.3, (next ? next.t : total + 2) - h.t - 0.08);
    }
    const strum = h.roll ?? 0.011 + kr.next() * 0.014;
    const lag = laidBack ? 0.008 + kr.next() * 0.01 : 0.002;
    h.notes.forEach((midi, n) => {
      keys.push({ t: sw(h.t), dur, midi, vel: h.vel * (1 - n * 0.03 + kr.bell() * 0.05), dt: lag + n * strum + kr.bell() * 0.003 });
    });
  }
  keys.sort((x, y) => x.t - y.t);
  arp.sort((x, y) => x.t - y.t);

  // ---------- Melody: the sung line and the lead instrument ----------
  const scalePcs = genre === "classical" ? [...DIATONIC[recipe.mode]] : [...PENTATONIC[recipe.mode]];
  const centre = opts.voiceCentre ?? 65;
  const voiceScale = scaleNotes(tonic, scalePcs, centre - 8, centre + 9);
  const [leadLo, leadHi] = LEAD_RANGE[recipe.lead];
  const leadScale = scaleNotes(tonic, scalePcs, leadLo, leadHi);
  const fullLeadScale = scaleNotes(tonic, DIATONIC[recipe.mode], leadLo, leadHi);
  const rhythms = M === 3 ? RHYTHMS_3 : RHYTHMS;
  const density: "sparse" | "medium" | "busy" = recipe.melody === "none" ? "sparse" : recipe.melody;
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
        idx = clamp(idx, 0, size - 1);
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
  const eightBars = (r: Rand, section: Section, scale: number[], dense: "sparse" | "medium" | "busy", phrases: number[] = [0, 1, 2, 3]): Line[][] => {
    const table = rhythms[dense];
    const rx = r.pick(table);
    let ry = r.pick(table);
    if (ry === rx) ry = table[(table.indexOf(rx) + 1) % table.length];
    const mid = Math.floor(scale.length / 2);
    const base = contour(r, rx.length, mid + r.int(-1, 1), scale.length);
    const out: Line[][] = [];
    for (const p of phrases) {
      const t0 = (section.bar + p * 2) * M;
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
      const notes: Line[] = rhythm.map(([on, len], i) => {
        const t = t0 + on;
        let midi = scale[idx[Math.min(i, idx.length - 1)]];
        const lastNote = i === rhythm.length - 1;
        if (len >= 1.5 || lastNote) midi = landOn(t, midi, scale, p === 3 && lastNote);
        const arch = 1 - Math.abs(i / Math.max(1, rhythm.length - 1) - 0.45) * 0.35;
        return { t, dur: len, midi, vel: (0.62 + 0.22 * arch) * (1 + r.bell() * 0.05) };
      });
      // The last phrase rests on a long note.
      if (p === 3) {
        const lastLine = notes[notes.length - 1];
        lastLine.dur = Math.max(lastLine.dur, Math.min(3.5, t0 + 2 * M - 0.5 - lastLine.t));
      }
      out.push(notes);
    }
    return out;
  };

  /** A jazz solo: lines of swung eighths that aim for chord notes on the beat and breathe between phrases. */
  const solo = (r: Rand, section: Section, scale: number[]): Line[][] => {
    const out: Line[][] = [];
    let idx = Math.floor(scale.length / 2) + r.int(-2, 2);
    for (let p = 0; p < 4; p++) {
      const t0 = (section.bar + p * 2) * M;
      const start = r.pick([0, 0.5, 1, 1.5]);
      const count = r.int(6, 11);
      let dir = r.chance(0.5) ? 1 : -1;
      const notes: Line[] = [];
      for (let i = 0; i < count; i++) {
        const t = t0 + start + i * 0.5;
        if (t > t0 + 2 * M - 2) break;
        const onBeat = Math.abs(t - Math.round(t)) < 1e-6;
        let midi = scale[idx];
        if (onBeat) midi = landOn(t, midi, scale);
        notes.push({ t, dur: 0.5, midi, vel: (onBeat ? 0.78 : 0.62) * (1 + r.bell() * 0.06) });
        if (idx >= scale.length - 2) dir = -1;
        else if (idx <= 1) dir = 1;
        else if (r.chance(0.2)) dir = -dir;
        idx = clamp(idx + dir * r.weighted([1, 2, 3], [5, 1.6, 0.6]), 0, scale.length - 1);
      }
      const end = notes[notes.length - 1];
      if (end) {
        end.dur = r.range(1.4, 2.4);
        end.midi = landOn(end.t, end.midi, scale, p === 3);
        end.vel *= 1.08;
      }
      out.push(notes);
    }
    return out;
  };

  const sing = (r: Rand, phrases: Line[][], hummed: boolean) => {
    for (const notes of phrases) {
      const top = Math.max(...notes.map((n) => n.midi));
      let short = r.chance(0.5) ? 0 : 1;
      notes.forEach((n, i) => {
        const prev = notes[i - 1];
        const legato = !!prev && Math.abs(prev.t + prev.dur - n.t) < 0.05;
        const lastNote = i === notes.length - 1;
        let syl: Syllable;
        if (hummed) syl = n.dur >= 2 && r.chance(0.5) ? "oo" : "mm";
        else if (n.dur >= 1.5) syl = n.midi === top && r.chance(0.6) ? "ah" : lastNote && r.chance(0.35) ? "mm" : r.chance(0.3) ? "ah" : "oo";
        else if (n.dur >= 1) syl = r.chance(0.5) ? "la" : "oo";
        else syl = short++ % 2 === 0 ? "doo" : "da";
        let glide: Vowel | null = null;
        if (n.dur >= 2 && syl !== "mm" && r.chance(0.55)) glide = syl === "ah" ? "oo" : lastNote && r.chance(0.5) ? "mm" : "ah";
        melody.push({ t: sw(n.t), dur: n.dur * (legato ? 1 : 0.94), midi: n.midi, vel: n.vel * (hummed ? 0.8 : 1), syl, glide, legato, backing: false });
      });
    }
  };

  // A blown or bowed lead holds its long notes; a struck one lets them ring on their own.
  const longest = recipe.lead === "sax" || recipe.lead === "synth" || recipe.lead === "whistle" ? 3 : 1.5;
  const play = (r: Rand, phrases: Line[][], level: number) => {
    for (const notes of phrases) {
      for (const n of notes) lead.push({ t: sw(n.t), dur: Math.min(n.dur, longest), midi: n.midi, vel: n.vel * level, dt: 0.004 + r.bell() * 0.006 });
    }
  };

  /** Soft held notes from the mascot behind the band, one every two bars. */
  const hum = (r: Rand, section: Section) => {
    for (let p = 0; p < section.bars / 2; p++) {
      const t = (section.bar + p * 2) * M + 0.5;
      const midi = landOn(t, voiceScale[Math.floor(voiceScale.length / 2) - 1 + (p % 2)], voiceScale);
      melody.push({ t, dur: 2 * M - 1.5, midi, vel: 0.5, syl: p % 2 === 0 ? "oo" : "ah", glide: r.chance(0.5) ? (p % 2 === 0 ? "ah" : "oo") : null, legato: false, backing: true });
    }
  };

  /** Ambient: a single bright note now and then, never a tune. */
  const sparkle = (r: Rand, section: Section) => {
    for (let p = 0; p < section.bars / 2; p++) {
      if (!r.chance(section.level >= 3 ? 0.75 : 0.5)) continue;
      const t = (section.bar + p * 2) * M + r.int(0, 2 * M - 2) + (r.chance(0.5) ? 0.5 : 0);
      lead.push({ t, dur: 1.5, midi: landOn(t, r.pick(leadScale), leadScale, true), vel: 0.3 + r.next() * 0.14, dt: r.bell() * 0.01 });
    }
  };

  const mr = root.fork("melody");
  const verse = mr.fork("verse"); // every verse sings the same tune, so it becomes familiar
  const verseSeed = verse.next();
  const tuneless = recipe.melody === "none";
  sections.forEach((section, si) => {
    const r = mr.fork(`${section.kind}${si}`);
    if (tuneless) {
      if (section.kind !== "I" && section.kind !== "O") hum(r, section);
      if (section.kind !== "I") sparkle(r, section);
    } else if (section.kind === "V") {
      sing(r, eightBars(new Rand(Math.floor(verseSeed * 4294967296)), section, voiceScale, density), false);
    } else if (section.kind === "W") {
      sing(r, eightBars(r, section, voiceScale, density), false);
    } else if (section.kind === "S") {
      sing(r, eightBars(r, section, voiceScale, "sparse"), true);
    } else if (section.kind === "A") {
      // The band carries the tune; the lead answers in the second and last phrases (a solo
      // piano plays all four). The mascot hums softly behind it, so with singing on it is
      // heard from the first bars.
      play(r, eightBars(r, section, leadScale, recipe.double ? density : "sparse", recipe.double ? [0, 1, 2, 3] : [1, 3]), recipe.double ? 0.8 : 0.7);
      hum(r, section);
    } else if (section.kind === "B") {
      if (genre === "jazz") play(r, solo(r, section, fullLeadScale), 0.86);
      else play(r, eightBars(r, section, leadScale, density === "sparse" ? "medium" : density), 0.85);
      hum(r, section);
    } else if (section.kind === "O") {
      const t = (section.bar + section.bars - 2) * M;
      const midi = landOn(t, voiceScale[Math.floor(voiceScale.length / 2)], voiceScale, true);
      melody.push({ t, dur: Math.min(7, 2 * M - 1), midi, vel: 0.6, syl: "oo", glide: "mm", legato: false, backing: false });
    }
  });
  melody.sort((x, y) => x.t - y.t);
  lead.sort((x, y) => x.t - y.t);

  return { recipe, bpm: recipe.tempo, meter: M, bars, beats: total, sections, keys, pad, bass, drums, melody, lead, arp };
}
