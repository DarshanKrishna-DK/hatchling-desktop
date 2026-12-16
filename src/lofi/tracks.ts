/**
 * The Hatchling music collection. A track is a seed plus a recipe: the composer writes the
 * whole piece from these few lines (see compose.ts), so a track sounds the same every time.
 *
 * Each mood has its own kind of music (its genre): lofi hip hop for Chill, quiet piano for
 * Focus, drones for Deep work, swing for Late night and so on. A genre brings its own band,
 * rhythm and mix; a track adds its key, tempo, chords and a few choices of its own.
 *
 * Chords are roman numerals against the major scale of the key, one bar each ("x,y" shares a
 * bar). Lower case is minor: in A minor, "i9 iv9 bVII13 bIIImaj9" is Am9 Dm9 G13 Cmaj9.
 * "tri" is a plain triad and "/3" puts the third in the bass.
 */
import { GAINS } from "./gains";
import type { Mode } from "./theory";

export const MOODS = ["Focus", "Deep work", "Chill", "Rainy", "Sunny", "Happy", "Late night", "Sleepy", "Energy", "Classical", "Synthwave"] as const;
export type Mood = (typeof MOODS)[number];

export type Genre = "lofi" | "piano" | "ambient" | "rain" | "acoustic" | "funk" | "jazz" | "sleep" | "dance" | "classical" | "synthwave";

export type KeysKind = "rhodes" | "felt" | "nylon" | "grand" | "steel" | "stab";
/** How the keys play the chords. */
export type CompStyle =
  | "held"
  | "push"
  | "stabs"
  | "arp"
  | "flow"
  | "broken"
  | "travis"
  | "funk"
  | "charleston"
  | "roll"
  | "house"
  | "alberti"
  | "waltz"
  | "prelude"
  | "nocturne"
  | "none";
export type PadKind = "warm" | "strings" | "drone" | "saw";
export type LeadKind = "kalimba" | "bell" | "glass" | "sax" | "synth" | "whistle" | "grand" | "felt";
export type BassKind = "sub" | "upright" | "funk" | "synth";
/** How the bass moves. */
export type BassLine = "kick" | "root" | "alt" | "walk" | "funk" | "drive" | "offbeat" | "none";
export type DrumStyle = "boombap" | "halftime" | "soft" | "shuffle" | "brushes" | "folk" | "funk" | "house" | "retro" | "pulse" | "none";
/** A second, lighter instrument with a part of its own. */
export type ArpKind = "pulse" | "seq" | "strum" | "chick" | "pluck" | "none";
export type Ambience = "none" | "rain" | "cafe";
export type MelodyStyle = "none" | "sparse" | "medium" | "busy";

export interface TrackRecipe {
  id: string;
  name: string;
  mood: Mood;
  genre: Genre;
  seed: number;
  key: string;
  mode: Mode;
  /** Beats per minute. */
  tempo: number;
  /** Beats in a bar. */
  meter: 3 | 4;
  /** How late the off beats fall: 0.5 is straight, 0.62 is a heavy lean, 0.66 is swing. */
  swing: number;
  /** Main progression (4 or 8 bars). */
  a: string;
  /** Second progression, for the bridge. */
  b: string;
  keys: KeysKind;
  comp: CompStyle;
  /** Level of the pad under the band, 0 (none) to 1. */
  pad: number;
  padKind: PadKind;
  lead: LeadKind;
  bass: BassKind;
  bassLine: BassLine;
  drums: DrumStyle;
  arp: ArpKind;
  ambience: Ambience;
  /** Vinyl crackle level, 0 to 1. */
  vinyl: number;
  /** Brightness, 0 (very muffled) to 1 (open). */
  tone: number;
  /** How busy the sung line is. "none" leaves only soft held notes. */
  melody: MelodyStyle;
  /** The lead instrument plays the tune even while the mascot sings it. */
  double: boolean;
  /** Reverb: how much (0 to 1) and how long it rings, in seconds. */
  space: number;
  room: number;
  /** Tape wobble, 0 (none) to 1 (as lofi has it). */
  wobble: number;
  /** How far the kick pushes the band down, 0 to 0.6. */
  duck: number;
  /** Echo on the lead, 0 to 1. */
  echo: number;
  /** Loudness trim in decibels (from the tuning renders, see gains.ts). */
  gain: number;
}

type Sound = Omit<TrackRecipe, "id" | "name" | "mood" | "genre" | "seed" | "key" | "mode" | "tempo" | "a" | "b" | "gain">;

/** What each genre brings. A track may change any of it. */
export const GENRES: Record<Genre, Sound> = {
  // Lofi hip hop: swung drums, electric piano, vinyl, tape.
  lofi: { meter: 4, swing: 0.59, keys: "rhodes", comp: "held", pad: 0.3, padKind: "warm", lead: "kalimba", bass: "sub", bassLine: "kick", drums: "boombap", arp: "none", ambience: "none", vinyl: 0.5, tone: 0.5, melody: "medium", double: false, space: 0.5, room: 1.5, wobble: 1, duck: 0.32, echo: 0.3 },
  // Quiet piano over a steady soft pulse. No drums.
  piano: { meter: 4, swing: 0.5, keys: "grand", comp: "flow", pad: 0.3, padKind: "strings", lead: "grand", bass: "sub", bassLine: "root", drums: "none", arp: "pulse", ambience: "none", vinyl: 0, tone: 0.66, melody: "sparse", double: true, space: 0.7, room: 2.6, wobble: 0.12, duck: 0, echo: 0 },
  // Drones and slow pads with a soft sequence. No tune to follow.
  ambient: { meter: 4, swing: 0.5, keys: "felt", comp: "none", pad: 0.85, padKind: "drone", lead: "glass", bass: "sub", bassLine: "root", drums: "pulse", arp: "seq", ambience: "none", vinyl: 0, tone: 0.52, melody: "none", double: false, space: 0.9, room: 4.2, wobble: 0.25, duck: 0.1, echo: 0.55 },
  // Soft piano in broken chords, rain on the window.
  rain: { meter: 4, swing: 0.5, keys: "felt", comp: "broken", pad: 0.32, padKind: "warm", lead: "felt", bass: "sub", bassLine: "root", drums: "none", arp: "none", ambience: "rain", vinyl: 0.12, tone: 0.46, melody: "sparse", double: true, space: 0.75, room: 2.8, wobble: 0.35, duck: 0, echo: 0.12 },
  // Finger picked guitar, a strum, a shaker and a light kick.
  acoustic: { meter: 4, swing: 0.5, keys: "steel", comp: "travis", pad: 0, padKind: "strings", lead: "whistle", bass: "upright", bassLine: "alt", drums: "folk", arp: "strum", ambience: "none", vinyl: 0, tone: 0.86, melody: "medium", double: false, space: 0.42, room: 1.4, wobble: 0, duck: 0.05, echo: 0.14 },
  // Bouncy pop funk: a busy bass, claps, short chords off the beat.
  funk: { meter: 4, swing: 0.54, keys: "rhodes", comp: "funk", pad: 0.1, padKind: "warm", lead: "bell", bass: "funk", bassLine: "funk", drums: "funk", arp: "chick", ambience: "none", vinyl: 0, tone: 0.92, melody: "medium", double: false, space: 0.34, room: 1.1, wobble: 0, duck: 0.12, echo: 0.2 },
  // A small jazz band: brushes, a walking bass, loose chords, a saxophone.
  jazz: { meter: 4, swing: 0.66, keys: "rhodes", comp: "charleston", pad: 0.12, padKind: "warm", lead: "sax", bass: "upright", bassLine: "walk", drums: "brushes", arp: "none", ambience: "none", vinyl: 0.18, tone: 0.6, melody: "medium", double: false, space: 0.5, room: 1.8, wobble: 0.3, duck: 0, echo: 0.1 },
  // Slow pads and a music box. No drums, very soft.
  sleep: { meter: 4, swing: 0.5, keys: "felt", comp: "roll", pad: 0.8, padKind: "warm", lead: "bell", bass: "sub", bassLine: "root", drums: "none", arp: "none", ambience: "none", vinyl: 0.1, tone: 0.32, melody: "sparse", double: false, space: 0.9, room: 4, wobble: 0.5, duck: 0, echo: 0.35 },
  // Four on the floor: a kick on every beat, claps, an off beat bass, bright chords.
  dance: { meter: 4, swing: 0.5, keys: "stab", comp: "house", pad: 0.5, padKind: "saw", lead: "synth", bass: "synth", bassLine: "offbeat", drums: "house", arp: "pluck", ambience: "none", vinyl: 0, tone: 1, melody: "medium", double: false, space: 0.4, room: 1.6, wobble: 0, duck: 0.5, echo: 0.35 },
  // Solo piano in the manner of the classical era: a tune over a left hand pattern.
  classical: { meter: 4, swing: 0.5, keys: "grand", comp: "alberti", pad: 0, padKind: "strings", lead: "grand", bass: "sub", bassLine: "none", drums: "none", arp: "none", ambience: "none", vinyl: 0, tone: 0.84, melody: "medium", double: true, space: 0.6, room: 2.4, wobble: 0, duck: 0, echo: 0 },
  // Eighties synths: a driving bass, a big snare, running notes, a lead that sings.
  synthwave: { meter: 4, swing: 0.5, keys: "stab", comp: "none", pad: 0.7, padKind: "saw", lead: "synth", bass: "synth", bassLine: "drive", drums: "retro", arp: "pluck", ambience: "none", vinyl: 0, tone: 0.9, melody: "medium", double: false, space: 0.6, room: 2.2, wobble: 0.4, duck: 0.22, echo: 0.45 },
};

/** What each mood promises. The tests hold every track to it. */
export interface MoodSpec {
  /** One line for the player and the settings window. */
  about: string;
  /** Slowest and fastest tempo, in beats per minute. */
  tempo: readonly [number, number];
  modes: readonly Mode[];
  genres: readonly Genre[];
  /** Does this mood ever have drums. */
  drums: boolean;
  /** The loudness every track of the mood is trimmed to, in LUFS. */
  loudness: number;
}

export const MOOD_SPECS: Record<Mood, MoodSpec> = {
  Focus: { about: "Quiet piano over a steady pulse", tempo: [60, 80], modes: ["major", "minor", "dorian", "lydian"], genres: ["piano"], drums: false, loudness: -16 },
  "Deep work": { about: "Drones and slow pads, no tune to follow", tempo: [56, 72], modes: ["major", "minor", "dorian", "lydian"], genres: ["ambient"], drums: true, loudness: -17 },
  Chill: { about: "Lofi hip hop with swing and vinyl", tempo: [68, 90], modes: ["major", "minor"], genres: ["lofi"], drums: true, loudness: -16 },
  Rainy: { about: "Soft piano and rain on the window", tempo: [56, 76], modes: ["minor", "dorian"], genres: ["rain"], drums: true, loudness: -16 },
  Sunny: { about: "Finger picked guitar in bright keys", tempo: [100, 115], modes: ["major", "mixolydian", "lydian"], genres: ["acoustic"], drums: true, loudness: -16 },
  Happy: { about: "Bouncy pop funk with claps", tempo: [104, 120], modes: ["major", "mixolydian"], genres: ["funk"], drums: true, loudness: -16 },
  "Late night": { about: "A small jazz band with brushes", tempo: [64, 96], modes: ["major", "minor", "dorian"], genres: ["jazz"], drums: true, loudness: -16 },
  Sleepy: { about: "Slow pads and a music box, very soft", tempo: [48, 60], modes: ["major", "minor", "lydian"], genres: ["sleep"], drums: false, loudness: -18 },
  Energy: { about: "Four on the floor to get you moving", tempo: [120, 128], modes: ["major", "minor"], genres: ["dance"], drums: true, loudness: -15 },
  Classical: { about: "Solo piano in the classical manner", tempo: [56, 138], modes: ["major", "minor"], genres: ["classical"], drums: false, loudness: -17 },
  Synthwave: { about: "Eighties synths for a night drive", tempo: [84, 118], modes: ["minor", "dorian"], genres: ["synthwave"], drums: true, loudness: -15 },
};

type R = Pick<TrackRecipe, "name" | "mood" | "genre" | "seed" | "key" | "mode" | "tempo" | "a" | "b"> & Partial<Sound>;

const slug = (name: string) =>
  name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");

const T = (r: R): TrackRecipe => {
  const id = slug(r.name);
  return { ...GENRES[r.genre], ...r, id, gain: GAINS[id] ?? 0 };
};

export const TRACKS: readonly TrackRecipe[] = [
  // ---------- Focus: quiet piano over a steady pulse, nothing that pulls your eyes away ----------
  T({ name: "Desk lamp", mood: "Focus", genre: "piano", seed: 1101, key: "D", mode: "minor", tempo: 72, a: "iadd9 bVImaj7 bIIIadd9 bVIIadd9", b: "ivadd9 iadd9 bVImaj7 bVIIsus4" }),
  T({ name: "Margin notes", mood: "Focus", genre: "piano", seed: 1102, key: "F", mode: "major", tempo: 76, a: "Iadd9 Vsus4 viadd9 IVmaj7", b: "IVmaj7 Iadd9/3 ii7 Vsus4", comp: "held" }),
  T({ name: "Second draft", mood: "Focus", genre: "piano", seed: 1103, key: "A", mode: "minor", tempo: 66, a: "iadd9 bIIImaj7 bVIIadd9 ivadd9", b: "bVImaj7 bVIIadd9 iadd9 iadd9", keys: "felt", lead: "felt" }),
  T({ name: "Quiet tabs", mood: "Focus", genre: "piano", seed: 1104, key: "C", mode: "major", tempo: 80, a: "Iadd9 iii7 IVmaj7 Vsus4", b: "vi7 IVmaj7 Iadd9 Vsus4" }),
  T({ name: "Clean slate", mood: "Focus", genre: "piano", seed: 1105, key: "G", mode: "lydian", tempo: 70, a: "Imaj7 IIadd9 Imaj7 IIadd9", b: "vi7 IIadd9 Imaj7 Imaj7", comp: "held" }),
  T({ name: "One thing at a time", mood: "Focus", genre: "piano", seed: 1106, key: "E", mode: "dorian", tempo: 64, a: "iadd9 IVadd9 iadd9 IVadd9", b: "bVIImaj7 IVadd9 iadd9 iadd9", keys: "felt", lead: "felt" }),

  // ---------- Deep work: long, even, almost no surprises ----------
  T({ name: "Long division", mood: "Deep work", genre: "ambient", seed: 8101, key: "D", mode: "major", tempo: 66, a: "Iadd9 Iadd9 IVmaj7 IVmaj7", b: "vi9 vi9 IVmaj7 Vsus4" }),
  T({ name: "Blueprint", mood: "Deep work", genre: "ambient", seed: 8102, key: "A", mode: "minor", tempo: 64, a: "iadd9 iadd9 bVImaj7 bVImaj7", b: "ivadd9 ivadd9 bVIIadd9 bIIImaj7", lead: "bell" }),
  T({ name: "Index cards", mood: "Deep work", genre: "ambient", seed: 8103, key: "F", mode: "lydian", tempo: 68, a: "Imaj9 Imaj9 IIadd9 IIadd9", b: "vi9 vi9 Imaj9 Imaj9", drums: "none" }),
  T({ name: "Slow river", mood: "Deep work", genre: "ambient", seed: 8104, key: "E", mode: "minor", tempo: 62, a: "i9 i9 bVImaj9 bVImaj9", b: "bIIImaj7 bIIImaj7 bVIIadd9 bVIIadd9", ambience: "rain", drums: "none" }),
  T({ name: "Flow state", mood: "Deep work", genre: "ambient", seed: 8105, key: "C", mode: "major", tempo: 70, a: "Imaj9 Imaj9 vi9 vi9", b: "IVmaj9 IVmaj9 ii9 Vsus4" }),
  T({ name: "Deep end", mood: "Deep work", genre: "ambient", seed: 8106, key: "G", mode: "dorian", tempo: 60, a: "i9 i9 IVadd9 IVadd9", b: "bVIImaj7 bVIImaj7 i9 i9", lead: "bell", drums: "none" }),

  // ---------- Chill: lofi hip hop, loose and warm ----------
  T({ name: "Sofa weather", mood: "Chill", genre: "lofi", seed: 2101, key: "Eb", mode: "major", tempo: 72, swing: 0.6, a: "IVmaj9 iv6 iii7 vi9", b: "ii9 V13 Imaj9 VI7b9", comp: "push", vinyl: 0.6 }),
  T({ name: "Slow elevator", mood: "Chill", genre: "lofi", seed: 2102, key: "G", mode: "major", tempo: 70, swing: 0.61, a: "Imaj9 iii7 IVmaj9 iv6", b: "vi9 ii9 V13 Imaj9", keys: "nylon", pad: 0.35, lead: "bell", drums: "halftime", vinyl: 0.55, tone: 0.52 }),
  T({ name: "Cat on the amp", mood: "Chill", genre: "lofi", seed: 2103, key: "B", mode: "minor", tempo: 78, swing: 0.6, a: "i9 iv9 bVII13 bIIImaj9", b: "bVImaj9 v7 iv9 V7b9", comp: "stabs", pad: 0.2, lead: "glass", vinyl: 0.65, tone: 0.46 }),
  T({ name: "Borrowed sweater", mood: "Chill", genre: "lofi", seed: 2104, key: "A", mode: "major", tempo: 82, a: "ii9 V13 Imaj9 vi7", b: "IVmaj9 iii7 ii9 V13", keys: "felt", comp: "push", pad: 0.25, drums: "shuffle", ambience: "cafe", vinyl: 0.45, tone: 0.54 }),
  T({ name: "Tea going cold", mood: "Chill", genre: "lofi", seed: 2105, key: "D", mode: "major", tempo: 74, swing: 0.6, a: "Imaj9 VI7b9 ii9 V13", b: "IVmaj9 iv6 iii7 vi9", keys: "felt", lead: "bell", drums: "halftime", vinyl: 0.55, tone: 0.5 }),
  T({ name: "Sunday laundry", mood: "Chill", genre: "lofi", seed: 2106, key: "F", mode: "minor", tempo: 80, swing: 0.6, a: "i9 bVII13 bVImaj9 V7b9", b: "iv9 bVII13 bIIImaj9 bVImaj9", comp: "push", vinyl: 0.6, tone: 0.48 }),

  // ---------- Rainy: minor and modal keys, soft piano, rain on the window ----------
  T({ name: "Paper lanterns", mood: "Rainy", genre: "rain", seed: 3101, key: "E", mode: "minor", tempo: 66, a: "iadd9 bVImaj7 iv9 V7", b: "bVImaj7 bVIIadd9 bIIImaj7 iv9" }),
  T({ name: "Window seat", mood: "Rainy", genre: "rain", seed: 3102, key: "G", mode: "dorian", tempo: 62, a: "i9 IVadd9 bVIImaj7 i9", b: "bIIImaj7 bVIIadd9 IVadd9 i9", lead: "bell" }),
  T({ name: "Umbrella for two", mood: "Rainy", genre: "rain", seed: 3103, key: "C", mode: "minor", tempo: 70, a: "i9 iv9 bVII9 bIIImaj9", b: "bVImaj9 V7b9 i9 bVIIadd9", drums: "soft", keys: "rhodes", comp: "held", lead: "glass", double: false }),
  T({ name: "Grey afternoon", mood: "Rainy", genre: "rain", seed: 3104, key: "F#", mode: "minor", tempo: 60, a: "i11 bIIImaj9 iv9 bVImaj7", b: "iv9 v7 bVImaj9 bVIIadd9", pad: 0.45 }),
  T({ name: "Puddle jumper", mood: "Rainy", genre: "rain", seed: 3105, key: "A", mode: "dorian", tempo: 74, a: "i9 IVadd9 bVIImaj7 IVadd9", b: "bIIImaj7 IVadd9 i9 i9", drums: "soft" }),
  T({ name: "Wet pavement", mood: "Rainy", genre: "rain", seed: 3106, key: "D", mode: "minor", tempo: 64, a: "iadd9 v7 bVImaj7 bVIIadd9", b: "ivadd9 iadd9 bVImaj7 V7", lead: "glass", double: false }),

  // ---------- Sunny: bright keys, a picked guitar, a little bounce ----------
  T({ name: "Lemon soda", mood: "Sunny", genre: "acoustic", seed: 4101, key: "D", mode: "major", tempo: 108, a: "Iadd9 IVadd9 vi7 Vsus4", b: "IVadd9 Vtri Itri/3 IVadd9" }),
  T({ name: "Bicycle bell", mood: "Sunny", genre: "acoustic", seed: 4102, key: "A", mode: "major", tempo: 112, a: "Itri IVadd9 Itri Vsus4", b: "vi7 IVadd9 Itri Vtri", lead: "bell" }),
  T({ name: "Balcony plants", mood: "Sunny", genre: "acoustic", seed: 4103, key: "G", mode: "major", tempo: 102, swing: 0.54, a: "Iadd9 vi7 IVadd9 Vsus4", b: "ii7 IVadd9 Iadd9 Vtri", keys: "nylon", lead: "kalimba" }),
  T({ name: "Market morning", mood: "Sunny", genre: "acoustic", seed: 4104, key: "E", mode: "mixolydian", tempo: 106, a: "Itri bVIItri IVadd9 Itri", b: "IVadd9 Itri bVIIadd9 IVadd9", ambience: "cafe" }),
  T({ name: "Open window", mood: "Sunny", genre: "acoustic", seed: 4105, key: "C", mode: "major", tempo: 100, swing: 0.54, a: "Iadd9 Itri/3 IVadd9 Vsus4", b: "vi7 Vtri IVadd9 Iadd9", keys: "nylon", lead: "kalimba" }),
  T({ name: "Picnic blanket", mood: "Sunny", genre: "acoustic", seed: 4106, key: "F", mode: "major", tempo: 114, a: "Itri Vtri/3 vi7 IVadd9", b: "IVadd9 Itri/3 ii7 Vsus4", lead: "bell" }),

  // ---------- Happy: bright, bouncy, a skip in the step ----------
  T({ name: "Pocket change", mood: "Happy", genre: "funk", seed: 7101, key: "G", mode: "major", tempo: 112, a: "Imaj9 vi9 ii9 V13", b: "IVmaj9 V9 iii7 vi9" }),
  T({ name: "Good news", mood: "Happy", genre: "funk", seed: 7102, key: "C", mode: "major", tempo: 116, a: "IVmaj9 V9 iii7 vi9", b: "ii9 V13 Imaj9 Imaj9", lead: "whistle" }),
  T({ name: "Jelly shoes", mood: "Happy", genre: "funk", seed: 7103, key: "E", mode: "mixolydian", tempo: 108, a: "I9 IV9 I9 bVIImaj7", b: "IV9 I9 ii9 V13", lead: "synth" }),
  T({ name: "Sunday pancakes", mood: "Happy", genre: "funk", seed: 7104, key: "Bb", mode: "major", tempo: 110, a: "ii9 V13 Imaj9 vi7", b: "IVmaj9 iii7 ii9 V13", lead: "whistle" }),
  T({ name: "High five", mood: "Happy", genre: "funk", seed: 7105, key: "D", mode: "major", tempo: 120, a: "Iadd9 Vtri vi7 IVadd9", b: "ii9 IVmaj9 Iadd9 V9" }),
  T({ name: "Confetti drawer", mood: "Happy", genre: "funk", seed: 7106, key: "A", mode: "major", tempo: 104, a: "Imaj9 iii7 IVmaj9 V13", b: "vi9 V9 IVmaj9 V13", lead: "synth" }),

  // ---------- Late night: a small jazz band after closing time ----------
  T({ name: "Neon puddles", mood: "Late night", genre: "jazz", seed: 6101, key: "F", mode: "minor", tempo: 72, a: "i9 iv9 iiø,V7b9 i9", b: "iv9 bVII13 bIIImaj9 iiø,V7b9" }),
  T({ name: "Empty tram", mood: "Late night", genre: "jazz", seed: 6102, key: "C#", mode: "minor", tempo: 68, a: "i11 bVImaj9 iiø V7#5", b: "iv9 bVII13 bIIImaj9 V7b9", ambience: "rain", lead: "bell" }),
  T({ name: "Two a.m. toast", mood: "Late night", genre: "jazz", seed: 6103, key: "G", mode: "minor", tempo: 84, a: "iv9 bVII13 bIIImaj9 bVImaj9 iiø V7b9 i9 i9", b: "iiø V7b9 i9 i9 iv9 bVII13 bIIImaj9 V7b9", keys: "grand" }),
  T({ name: "Streetlight hum", mood: "Late night", genre: "jazz", seed: 6104, key: "Bb", mode: "major", tempo: 76, a: "Imaj9 vi9 ii9 V13", b: "iii7 VI7b9 ii9 V13", ambience: "cafe" }),
  T({ name: "Last call", mood: "Late night", genre: "jazz", seed: 6105, key: "Eb", mode: "major", tempo: 92, a: "ii9 V13 Imaj9 VI7b9", b: "IVmaj9 iv6 iii7 VI7b9 ii9 V13 Imaj9 Imaj9", keys: "grand" }),
  T({ name: "Blue hour", mood: "Late night", genre: "jazz", seed: 6106, key: "D", mode: "dorian", tempo: 66, a: "i9 IV13 i9 IV13", b: "bIIImaj9 IV13 i9 V7#9", vinyl: 0.3 }),

  // ---------- Sleepy: slow, soft, no drums ----------
  T({ name: "Night light", mood: "Sleepy", genre: "sleep", seed: 5101, key: "Db", mode: "major", tempo: 54, a: "Imaj9 IVmaj9 Imaj9 iv6", b: "vi9 IVmaj9 ii9 Vsus4" }),
  T({ name: "Warm socks", mood: "Sleepy", genre: "sleep", seed: 5102, key: "Ab", mode: "major", tempo: 56, a: "IVmaj9 iii7 ii9 Imaj9", b: "ii9 iv6 Imaj9 Imaj9", lead: "glass" }),
  T({ name: "Counting sheep", mood: "Sleepy", genre: "sleep", seed: 5103, key: "E", mode: "major", tempo: 52, meter: 3, a: "Imaj7 vi7 IVmaj7 Vsus4", b: "IVmaj7 Imaj7 ii7 Vsus4" }),
  T({ name: "Last page", mood: "Sleepy", genre: "sleep", seed: 5104, key: "B", mode: "minor", tempo: 58, a: "i9 bVImaj9 bIIImaj9 iv9", b: "bVImaj9 bVIIadd9 i9 i9", lead: "glass" }),
  T({ name: "Moon on the ceiling", mood: "Sleepy", genre: "sleep", seed: 5105, key: "F", mode: "lydian", tempo: 50, a: "Imaj9 IIadd9 Imaj9 IIadd9", b: "vi9 IIadd9 Imaj9 Imaj9" }),
  T({ name: "Slow blink", mood: "Sleepy", genre: "sleep", seed: 5106, key: "G", mode: "major", tempo: 60, meter: 3, a: "Iadd9 IVadd9 Iadd9 Vsus4", b: "vi7 IVmaj7 Iadd9 Iadd9", ambience: "rain" }),

  // ---------- Energy: four on the floor ----------
  T({ name: "Second wind", mood: "Energy", genre: "dance", seed: 9101, key: "A", mode: "minor", tempo: 124, a: "iadd9 bVImaj7 bIIIadd9 bVIIadd9", b: "bVImaj7 bVIIadd9 iadd9 iadd9" }),
  T({ name: "Stairs two at a time", mood: "Energy", genre: "dance", seed: 9102, key: "F", mode: "minor", tempo: 126, a: "iadd9 bIIIadd9 bVIIadd9 ivadd9", b: "bVImaj7 bVIIadd9 v7 iadd9" }),
  T({ name: "Green light", mood: "Energy", genre: "dance", seed: 9103, key: "C", mode: "major", tempo: 122, a: "viadd9 IVmaj7 Iadd9 Vsus4", b: "IVmaj7 Vsus4 viadd9 Iadd9/3" }),
  T({ name: "Full sprint", mood: "Energy", genre: "dance", seed: 9104, key: "D", mode: "minor", tempo: 128, a: "iadd9 bVIIadd9 bVImaj7 bVIIadd9", b: "ivadd9 bVImaj7 bIIIadd9 bVIIadd9" }),
  T({ name: "Fresh legs", mood: "Energy", genre: "dance", seed: 9105, key: "G", mode: "major", tempo: 120, a: "Iadd9 Vsus4 viadd9 IVmaj7", b: "ii7 IVmaj7 Iadd9 Vsus4" }),
  T({ name: "Finish line", mood: "Energy", genre: "dance", seed: 9106, key: "E", mode: "minor", tempo: 126, a: "iadd9 bVImaj7 bVIIadd9 iadd9", b: "bVImaj7 bVIIadd9 bIIIadd9 bVIIadd9" }),

  // ---------- Classical: solo piano, a tune over a left hand pattern ----------
  T({ name: "Little waltz in A", mood: "Classical", genre: "classical", seed: 10101, key: "A", mode: "major", tempo: 132, meter: 3, comp: "waltz", a: "Itri vitri iitri V7 Itri IVtri V7 Itri", b: "vitri iitri V7 Itri IVtri Itri/5 V7 Itri" }),
  T({ name: "Morning study", mood: "Classical", genre: "classical", seed: 10102, key: "C", mode: "major", tempo: 96, comp: "alberti", a: "Itri IVtri/5 V7/3 Itri vitri iitri/3 V7 Itri", b: "vitri iitri V7 Itri IVtri iitri V7sus V7" }),
  T({ name: "Garden minuet", mood: "Classical", genre: "classical", seed: 10103, key: "G", mode: "major", tempo: 108, meter: 3, comp: "waltz", a: "Itri IVtri Vtri Itri vitri iitri V7 Itri", b: "Vtri Vtri Itri Itri IVtri iitri V7 Itri" }),
  T({ name: "Nocturne for a lamp", mood: "Classical", genre: "classical", seed: 10104, key: "E", mode: "minor", tempo: 60, comp: "nocturne", a: "itri ivtri V7 itri bVItri ivtri V7 itri", b: "bIIItri bVIItri bVItri V7 itri ivtri V7 itri", space: 0.75, room: 3 }),
  T({ name: "Clockwork prelude", mood: "Classical", genre: "classical", seed: 10105, key: "D", mode: "major", tempo: 84, comp: "prelude", melody: "sparse", a: "Itri ii7 V7 Itri vi7 ii7 V7 Itri", b: "IVmaj7 ii7 V7 Imaj7 vi7 II7 V7sus V7" }),
  T({ name: "Letter home", mood: "Classical", genre: "classical", seed: 10106, key: "F", mode: "major", tempo: 72, comp: "alberti", pad: 0.22, a: "Itri Vtri/3 vitri IVtri Itri/5 IVtri V7 Itri", b: "iitri V7 Itri vitri iitri V7 Itri Itri" }),

  // ---------- Synthwave: eighties synths for a night drive ----------
  T({ name: "Night drive", mood: "Synthwave", genre: "synthwave", seed: 11101, key: "A", mode: "minor", tempo: 100, a: "iadd9 bVImaj7 bIIIadd9 bVIIadd9", b: "bVImaj7 bVIIadd9 iadd9 iadd9" }),
  T({ name: "Chrome sunset", mood: "Synthwave", genre: "synthwave", seed: 11102, key: "F#", mode: "minor", tempo: 92, a: "bVImaj7 bVIIadd9 iadd9 iadd9", b: "ivadd9 bVIIadd9 bIIIadd9 bVImaj7" }),
  T({ name: "Arcade floor", mood: "Synthwave", genre: "synthwave", seed: 11103, key: "D", mode: "minor", tempo: 116, a: "iadd9 bVIIadd9 bVImaj7 V7", b: "bVImaj7 bIIIadd9 ivadd9 V7" }),
  T({ name: "Tape deck", mood: "Synthwave", genre: "synthwave", seed: 11104, key: "C", mode: "minor", tempo: 88, a: "iadd9 ivadd9 bVImaj7 bVIIadd9", b: "bIIIadd9 bVIIadd9 bVImaj7 bVIIadd9", wobble: 0.7 }),
  T({ name: "Palm lines", mood: "Synthwave", genre: "synthwave", seed: 11105, key: "E", mode: "dorian", tempo: 104, a: "iadd9 IVadd9 bVIImaj7 IVadd9", b: "bIIImaj7 IVadd9 iadd9 iadd9" }),
  T({ name: "Midnight grid", mood: "Synthwave", genre: "synthwave", seed: 11106, key: "G", mode: "minor", tempo: 110, a: "iadd9 bIIIadd9 bVIIadd9 bVImaj7", b: "ivadd9 iadd9 bVImaj7 bVIIadd9" }),
];

export const trackById = (id: string): TrackRecipe | undefined => TRACKS.find((t) => t.id === id);
export const tracksInMood = (mood: Mood): TrackRecipe[] => TRACKS.filter((t) => t.mood === mood);
export const isMood = (value: unknown): value is Mood => typeof value === "string" && (MOODS as readonly string[]).includes(value);
