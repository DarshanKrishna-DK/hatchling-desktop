/**
 * The form of a song: which sections it has, in which order, and so how long it is. Each kind
 * of music has its own plan; a song takes as many sections of it as bring it nearest to the
 * length the plan aims for. Plain arithmetic, so a window can know every track's length
 * without writing the tracks.
 */
import { LEAD_IN, TAIL } from "./timeline";
import type { Genre, TrackRecipe } from "./tracks";

export type SectionKind = "I" | "A" | "V" | "B" | "W" | "S" | "O";
export interface Section {
  kind: SectionKind;
  bar: number;
  bars: number;
  /** How full the band plays: 1 is light, 3 is everything. */
  level: number;
}

interface FormSpec {
  intro: number;
  outro: number;
  /** Sections after the intro, in order, as kind and level. A song takes as many as fit its length. */
  cycle: string;
  /** Seconds the song aims for. */
  target: number;
}

const FORMS: Record<Genre, FormSpec> = {
  lofi: { intro: 4, outro: 4, cycle: "A1 V2 B2 V3 S1 V2 W2 V3 B2 V3", target: 178 },
  piano: { intro: 4, outro: 4, cycle: "A1 V2 B2 V2 S1 V3 W2 V3 A2", target: 185 },
  ambient: { intro: 8, outro: 8, cycle: "A1 A2 B3 A2 S1 A2 B3 A3 A2", target: 200 },
  rain: { intro: 4, outro: 4, cycle: "A1 V2 B2 V2 S1 V3 W2 V3 A2", target: 185 },
  acoustic: { intro: 4, outro: 4, cycle: "A2 V2 B3 V3 S1 W3 V3 B3 V3 A2 V3", target: 172 },
  funk: { intro: 4, outro: 4, cycle: "A2 V3 B3 V3 S1 W3 V3 B3 V3 A2 V3", target: 172 },
  jazz: { intro: 4, outro: 4, cycle: "V2 B3 V2 S1 W2 V3 B3 V3", target: 185 },
  sleep: { intro: 4, outro: 4, cycle: "A1 V1 A2 S1 V2 A2 V1", target: 200 },
  dance: { intro: 8, outro: 8, cycle: "A2 V3 B3 V3 S1 V3 B3 W3 V3 S1 V3 B3 V3", target: 176 },
  classical: { intro: 4, outro: 4, cycle: "V2 B2 V3 W2 V2 B3 V3 A2 V3 B2 V3 W2 V3 A2 V3", target: 168 },
  synthwave: { intro: 8, outro: 4, cycle: "A2 V3 B3 V3 S1 W3 V3 B3 V3 A2 V3", target: 180 },
};
const SECTION_BARS = 8;
/** No song is shorter or longer than this, in seconds of music. */
const SHORTEST = 126;
const LONGEST = 232;

/** The sections of a song: an intro, as many eight bar sections as fit its length, an outro. */
export function buildForm(genre: Genre, tempo: number, meter: number): Section[] {
  const spec = FORMS[genre];
  const cycle = spec.cycle.split(" ").map((s) => ({ kind: s[0] as SectionKind, level: Number(s[1]) }));
  const barSeconds = (meter * 60) / tempo;
  let best = 3;
  let bestGap = Infinity;
  for (let k = 3; k <= 40; k++) {
    const last = cycle[(k - 1) % cycle.length].kind;
    if (last !== "V" && last !== "A") continue; // a song ends at home
    const seconds = (spec.intro + k * SECTION_BARS + spec.outro) * barSeconds;
    if (seconds > LONGEST && bestGap < Infinity) break;
    const gap = Math.abs(seconds - spec.target) + (seconds < SHORTEST ? 60 : 0);
    if (gap < bestGap) {
      bestGap = gap;
      best = k;
    }
  }
  const sections: Section[] = [];
  let bar = 0;
  const add = (kind: SectionKind, bars: number, level: number) => {
    sections.push({ kind, bar, bars, level });
    bar += bars;
  };
  add("I", spec.intro, 1);
  for (let i = 0; i < best; i++) add(cycle[i % cycle.length].kind, SECTION_BARS, cycle[i % cycle.length].level);
  add("O", spec.outro, 1);
  return sections;
}


/** A track's length in seconds: the lead in, the song, and the ring out. */
export function trackSeconds(recipe: TrackRecipe): number {
  const bars = buildForm(recipe.genre, recipe.tempo, recipe.meter).reduce((n, s) => n + s.bars, 0);
  return LEAD_IN + (bars * recipe.meter * 60) / recipe.tempo + TAIL;
}
