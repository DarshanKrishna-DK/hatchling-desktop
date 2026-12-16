/**
 * The Hatchling lofi collection. A track is a seed plus a recipe: the engine writes the whole
 * piece from these few lines (see compose.ts), so a track sounds the same every time.
 *
 * Chords are roman numerals against the major scale of the key, one bar each ("x,y" shares a
 * bar). Lower case is minor: in A minor, "i9 iv9 bVII13 bIIImaj9" is Am9 Dm9 G13 Cmaj9.
 * `gain` is a loudness trim in decibels, measured from offline renders so every track lands
 * near -16 LUFS.
 */
import type { Mode } from "./theory";

export const MOODS = ["Focus", "Chill", "Rainy", "Sunny", "Sleepy", "Late night", "Happy", "Deep work"] as const;
export type Mood = (typeof MOODS)[number];

export type KeysKind = "rhodes" | "felt" | "nylon";
export type CompStyle = "held" | "push" | "stabs" | "arp";
export type LeadKind = "kalimba" | "bell" | "glass";
export type DrumStyle = "boombap" | "halftime" | "soft" | "shuffle" | "none";
export type Ambience = "none" | "rain" | "cafe";

export interface TrackRecipe {
  id: string;
  name: string;
  mood: Mood;
  seed: number;
  key: string;
  mode: Mode;
  /** Beats per minute. */
  tempo: number;
  /** How late the off sixteenths fall: 0.5 is straight, 0.62 is a heavy lean. */
  swing: number;
  /** Main progression (4 or 8 bars). */
  a: string;
  /** Second progression, for the bridge. */
  b: string;
  keys: KeysKind;
  comp: CompStyle;
  /** Level of the soft pad under the keys, 0 (none) to 1. */
  pad: number;
  lead: LeadKind;
  drums: DrumStyle;
  ambience: Ambience;
  /** Vinyl crackle level, 0 to 1. */
  vinyl: number;
  /** Brightness, 0 (very muffled) to 1 (open). */
  tone: number;
  /** How busy the sung line is. */
  melody: "sparse" | "medium";
  /** Loudness trim in decibels (from the tuning renders). */
  gain: number;
}

type R = Omit<TrackRecipe, "id">;

const T = (r: R): TrackRecipe => ({
  ...r,
  id: r.name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, ""),
});

export const TRACKS: readonly TrackRecipe[] = [
  // ---------- Focus: steady, clear, nothing that pulls your eyes away ----------
  T({ name: "Desk lamp", mood: "Focus", seed: 1101, key: "D", mode: "minor", tempo: 76, swing: 0.56, a: "i9 iv9 bVII13 bIIImaj9", b: "bVImaj9 bVII13 i9 v7", keys: "rhodes", comp: "held", pad: 0.3, lead: "kalimba", drums: "boombap", ambience: "none", vinyl: 0.45, tone: 0.5, melody: "sparse", gain: -0.3 }),
  T({ name: "Margin notes", mood: "Focus", seed: 1102, key: "F", mode: "major", tempo: 80, swing: 0.57, a: "IVmaj9 iii7 ii9 Imaj9", b: "ii9 V13 iii7 vi9", keys: "felt", comp: "push", pad: 0.2, lead: "glass", drums: "boombap", ambience: "none", vinyl: 0.4, tone: 0.55, melody: "sparse", gain: -1.7 }),
  T({ name: "Second draft", mood: "Focus", seed: 1103, key: "A", mode: "minor", tempo: 74, swing: 0.58, a: "i9 bVImaj9 bIIImaj9 bVII9", b: "iv9 bVII13 bIIImaj9 bVImaj9", keys: "rhodes", comp: "stabs", pad: 0.25, lead: "kalimba", drums: "boombap", ambience: "none", vinyl: 0.5, tone: 0.48, melody: "sparse", gain: -0.7 }),
  T({ name: "Quiet tabs", mood: "Focus", seed: 1104, key: "C", mode: "major", tempo: 78, swing: 0.55, a: "Imaj9 vi9 ii9 V13", b: "IVmaj9 iv6 iii7 VI7b9", keys: "nylon", comp: "arp", pad: 0.3, lead: "glass", drums: "halftime", ambience: "none", vinyl: 0.35, tone: 0.56, melody: "sparse", gain: -0.4 }),

  // ---------- Chill: loose, warm, head nodding ----------
  T({ name: "Sofa weather", mood: "Chill", seed: 2101, key: "Eb", mode: "major", tempo: 72, swing: 0.6, a: "IVmaj9 iv6 iii7 vi9", b: "ii9 V13 Imaj9 VI7b9", keys: "rhodes", comp: "push", pad: 0.3, lead: "kalimba", drums: "boombap", ambience: "none", vinyl: 0.6, tone: 0.5, melody: "medium", gain: -0.6 }),
  T({ name: "Slow elevator", mood: "Chill", seed: 2102, key: "G", mode: "major", tempo: 70, swing: 0.61, a: "Imaj9 iii7 IVmaj9 iv6", b: "vi9 ii9 V13 Imaj9", keys: "nylon", comp: "held", pad: 0.35, lead: "bell", drums: "halftime", ambience: "none", vinyl: 0.55, tone: 0.52, melody: "medium", gain: 0 }),
  T({ name: "Cat on the amp", mood: "Chill", seed: 2103, key: "B", mode: "minor", tempo: 78, swing: 0.6, a: "i9 iv9 bVII13 bIIImaj9", b: "bVImaj9 v7 iv9 V7b9", keys: "rhodes", comp: "stabs", pad: 0.2, lead: "glass", drums: "boombap", ambience: "none", vinyl: 0.65, tone: 0.46, melody: "medium", gain: -0.8 }),
  T({ name: "Borrowed sweater", mood: "Chill", seed: 2104, key: "A", mode: "major", tempo: 82, swing: 0.59, a: "ii9 V13 Imaj9 vi7", b: "IVmaj9 iii7 ii9 V13", keys: "felt", comp: "push", pad: 0.25, lead: "kalimba", drums: "shuffle", ambience: "cafe", vinyl: 0.45, tone: 0.54, melody: "medium", gain: -2.4 }),

  // ---------- Rainy: minor keys, felt piano, rain on the window ----------
  T({ name: "Paper lanterns", mood: "Rainy", seed: 3101, key: "E", mode: "minor", tempo: 68, swing: 0.58, a: "i9 bVImaj9 iv9 V7b9", b: "bVImaj9 bVII13 bIIImaj9 iv9", keys: "felt", comp: "held", pad: 0.45, lead: "glass", drums: "halftime", ambience: "rain", vinyl: 0.4, tone: 0.42, melody: "sparse", gain: -1.8 }),
  T({ name: "Window seat", mood: "Rainy", seed: 3102, key: "G", mode: "minor", tempo: 66, swing: 0.57, a: "iv9 bVII13 bIIImaj9 bVImaj9 iiø V7b9 i9 i9", b: "bVImaj9 bVII13 i9 i9", keys: "felt", comp: "arp", pad: 0.4, lead: "bell", drums: "soft", ambience: "rain", vinyl: 0.35, tone: 0.4, melody: "sparse", gain: -1.6 }),
  T({ name: "Umbrella for two", mood: "Rainy", seed: 3103, key: "C", mode: "minor", tempo: 72, swing: 0.59, a: "i9 iv9 bVII13 bIIImaj9", b: "bVImaj9 V7b9 i9 bVII9", keys: "rhodes", comp: "held", pad: 0.4, lead: "kalimba", drums: "halftime", ambience: "rain", vinyl: 0.45, tone: 0.44, melody: "medium", gain: -0.6 }),
  T({ name: "Grey afternoon", mood: "Rainy", seed: 3104, key: "F#", mode: "minor", tempo: 64, swing: 0.56, a: "i11 bIIImaj9 iv9 bVImaj7", b: "iv9 v7 bVImaj9 bVII9", keys: "felt", comp: "push", pad: 0.5, lead: "glass", drums: "soft", ambience: "rain", vinyl: 0.3, tone: 0.38, melody: "sparse", gain: -1.9 }),

  // ---------- Sunny: major keys, nylon strings, a little bounce ----------
  T({ name: "Lemon soda", mood: "Sunny", seed: 4101, key: "D", mode: "major", tempo: 88, swing: 0.57, a: "Imaj9 vi9 ii9 V13", b: "IVmaj9 V7 iii7 vi9", keys: "nylon", comp: "stabs", pad: 0.15, lead: "kalimba", drums: "shuffle", ambience: "none", vinyl: 0.35, tone: 0.68, melody: "medium", gain: -1.5 }),
  T({ name: "Bicycle bell", mood: "Sunny", seed: 4102, key: "A", mode: "major", tempo: 90, swing: 0.56, a: "IVmaj9 iii7 ii9 Imaj9", b: "vi9 V9 IVmaj9 V13", keys: "nylon", comp: "arp", pad: 0.2, lead: "bell", drums: "shuffle", ambience: "none", vinyl: 0.3, tone: 0.7, melody: "medium", gain: -0.9 }),
  T({ name: "Balcony plants", mood: "Sunny", seed: 4103, key: "F", mode: "major", tempo: 84, swing: 0.58, a: "Imaj9 iii7 IVmaj9 V13", b: "ii9 V13 Imaj9 bVIImaj7", keys: "rhodes", comp: "push", pad: 0.2, lead: "kalimba", drums: "boombap", ambience: "none", vinyl: 0.4, tone: 0.66, melody: "medium", gain: -0.5 }),
  T({ name: "Market morning", mood: "Sunny", seed: 4104, key: "Bb", mode: "major", tempo: 86, swing: 0.58, a: "ii9 V13 Imaj9 vi7", b: "IVmaj9 iv6 Imaj9 VI7b9", keys: "nylon", comp: "push", pad: 0.2, lead: "glass", drums: "shuffle", ambience: "cafe", vinyl: 0.3, tone: 0.66, melody: "medium", gain: -1.3 }),

  // ---------- Sleepy: slow, soft, barely any drums ----------
  T({ name: "Night light", mood: "Sleepy", seed: 5101, key: "Db", mode: "major", tempo: 60, swing: 0.54, a: "Imaj9 IVmaj9 Imaj9 iv6", b: "vi9 IVmaj9 ii9 V9", keys: "felt", comp: "held", pad: 0.6, lead: "bell", drums: "none", ambience: "none", vinyl: 0.3, tone: 0.3, melody: "sparse", gain: -1.7 }),
  T({ name: "Warm socks", mood: "Sleepy", seed: 5102, key: "Ab", mode: "major", tempo: 62, swing: 0.55, a: "IVmaj9 iii7 ii9 Imaj9", b: "ii9 iv6 Imaj9 Imaj9", keys: "rhodes", comp: "held", pad: 0.55, lead: "glass", drums: "soft", ambience: "none", vinyl: 0.35, tone: 0.32, melody: "sparse", gain: -0.9 }),
  T({ name: "Counting sheep", mood: "Sleepy", seed: 5103, key: "E", mode: "major", tempo: 58, swing: 0.54, a: "Imaj9 vi9 IVmaj9 iv6", b: "ii9 V9 Imaj9 Imaj9", keys: "felt", comp: "arp", pad: 0.6, lead: "bell", drums: "none", ambience: "rain", vinyl: 0.25, tone: 0.28, melody: "sparse", gain: -1.8 }),
  T({ name: "Last page", mood: "Sleepy", seed: 5104, key: "B", mode: "minor", tempo: 60, swing: 0.55, a: "i9 bVImaj9 bIIImaj9 iv9", b: "bVImaj9 bVII9 i9 i9", keys: "felt", comp: "held", pad: 0.55, lead: "glass", drums: "soft", ambience: "none", vinyl: 0.35, tone: 0.3, melody: "sparse", gain: -1.8 }),

  // ---------- Late night: deep, dark, minor ninths ----------
  T({ name: "Neon puddles", mood: "Late night", seed: 6101, key: "F", mode: "minor", tempo: 70, swing: 0.6, a: "i9 iv9 bVII13 bIIImaj9", b: "bVImaj9 V7b9 i9 i9", keys: "rhodes", comp: "held", pad: 0.4, lead: "glass", drums: "halftime", ambience: "none", vinyl: 0.6, tone: 0.4, melody: "sparse", gain: -0.8 }),
  T({ name: "Empty tram", mood: "Late night", seed: 6102, key: "C#", mode: "minor", tempo: 68, swing: 0.61, a: "i11 bVImaj9 iv9 bVII9", b: "iv9 bVII13 bIIImaj9 V7b9", keys: "rhodes", comp: "push", pad: 0.35, lead: "bell", drums: "boombap", ambience: "rain", vinyl: 0.55, tone: 0.42, melody: "sparse", gain: -0.8 }),
  T({ name: "Two a.m. toast", mood: "Late night", seed: 6103, key: "G", mode: "minor", tempo: 74, swing: 0.6, a: "i9 v7 bVImaj9 V7b9", b: "iv9 bVII13 bIIImaj9 bVImaj9", keys: "felt", comp: "stabs", pad: 0.3, lead: "kalimba", drums: "boombap", ambience: "none", vinyl: 0.65, tone: 0.44, melody: "medium", gain: -2.2 }),
  T({ name: "Streetlight hum", mood: "Late night", seed: 6104, key: "Bb", mode: "minor", tempo: 66, swing: 0.6, a: "i9 bIIImaj9 bVImaj9 V7b9", b: "iv9 i9 bVImaj9 bVII13", keys: "rhodes", comp: "held", pad: 0.45, lead: "glass", drums: "halftime", ambience: "cafe", vinyl: 0.5, tone: 0.38, melody: "sparse", gain: -1.1 }),

  // ---------- Happy: bright, bouncy, a skip in the step ----------
  T({ name: "Pocket change", mood: "Happy", seed: 7101, key: "G", mode: "major", tempo: 92, swing: 0.58, a: "Imaj9 vi9 ii9 V13", b: "IVmaj9 V9 iii7 vi9", keys: "rhodes", comp: "stabs", pad: 0.15, lead: "bell", drums: "boombap", ambience: "none", vinyl: 0.35, tone: 0.72, melody: "medium", gain: -0.8 }),
  T({ name: "Good news", mood: "Happy", seed: 7102, key: "C", mode: "major", tempo: 94, swing: 0.57, a: "IVmaj9 V9 iii7 vi9", b: "ii9 V13 Imaj9 Imaj9", keys: "nylon", comp: "stabs", pad: 0.15, lead: "kalimba", drums: "shuffle", ambience: "none", vinyl: 0.3, tone: 0.74, melody: "medium", gain: -1.6 }),
  T({ name: "Jelly shoes", mood: "Happy", seed: 7103, key: "E", mode: "major", tempo: 88, swing: 0.59, a: "Imaj9 bVIImaj7 IVmaj9 iv6", b: "vi9 ii9 V13 Imaj9", keys: "rhodes", comp: "push", pad: 0.2, lead: "glass", drums: "boombap", ambience: "none", vinyl: 0.35, tone: 0.7, melody: "medium", gain: -0.7 }),
  T({ name: "Sunday pancakes", mood: "Happy", seed: 7104, key: "Bb", mode: "major", tempo: 90, swing: 0.58, a: "ii9 V13 Imaj9 vi7", b: "IVmaj9 iii7 ii9 V13", keys: "felt", comp: "stabs", pad: 0.15, lead: "bell", drums: "shuffle", ambience: "cafe", vinyl: 0.3, tone: 0.7, melody: "medium", gain: -2.8 }),

  // ---------- Deep work: long, even, almost no surprises ----------
  T({ name: "Long division", mood: "Deep work", seed: 8101, key: "D", mode: "major", tempo: 66, swing: 0.55, a: "Imaj9 Imaj9 IVmaj9 IVmaj9", b: "vi9 vi9 IVmaj9 V9", keys: "rhodes", comp: "held", pad: 0.6, lead: "glass", drums: "soft", ambience: "none", vinyl: 0.3, tone: 0.4, melody: "sparse", gain: -1.2 }),
  T({ name: "Blueprint", mood: "Deep work", seed: 8102, key: "A", mode: "minor", tempo: 64, swing: 0.55, a: "i9 i9 bVImaj9 bVImaj9", b: "iv9 iv9 bVII13 bIIImaj9", keys: "felt", comp: "held", pad: 0.6, lead: "bell", drums: "soft", ambience: "none", vinyl: 0.3, tone: 0.38, melody: "sparse", gain: -1.9 }),
  T({ name: "Index cards", mood: "Deep work", seed: 8103, key: "F", mode: "major", tempo: 68, swing: 0.56, a: "IVmaj9 IVmaj9 Imaj9 Imaj9", b: "ii9 V9 Imaj9 vi9", keys: "nylon", comp: "arp", pad: 0.55, lead: "kalimba", drums: "halftime", ambience: "none", vinyl: 0.25, tone: 0.42, melody: "sparse", gain: -0.7 }),
  T({ name: "Slow river", mood: "Deep work", seed: 8104, key: "E", mode: "minor", tempo: 62, swing: 0.55, a: "i9 bVImaj9 i9 bVII9", b: "bVImaj9 bVImaj9 iv9 v7", keys: "rhodes", comp: "held", pad: 0.65, lead: "glass", drums: "soft", ambience: "rain", vinyl: 0.25, tone: 0.36, melody: "sparse", gain: -1.3 }),
];

export const trackById = (id: string): TrackRecipe | undefined => TRACKS.find((t) => t.id === id);
export const tracksInMood = (mood: Mood): TrackRecipe[] => TRACKS.filter((t) => t.mood === mood);
export const isMood = (value: unknown): value is Mood => typeof value === "string" && (MOODS as readonly string[]).includes(value);
