/**
 * Where a track is in time. A performance runs from position 0 to `seconds`: a short lead in,
 * the song's beats at its tempo, then a tail for the last notes to ring out. All plain
 * arithmetic, shared by live playback, seeking, offline rendering and the players' clocks.
 */

/** Silence before the first beat: the needle finds the groove. */
export const LEAD_IN = 0.7;
/** Ring out after the last beat. */
export const TAIL = 3;

export interface Timeline {
  /** Seconds in a beat. */
  spb: number;
  /** Length of the song in beats. */
  beats: number;
  /** Length of the whole performance in seconds, lead in and tail included. */
  seconds: number;
}

export function timelineOf(beats: number, bpm: number): Timeline {
  const spb = 60 / bpm;
  return { spb, beats, seconds: LEAD_IN + beats * spb + TAIL };
}

/** Keep a position inside the track. `margin` keeps a seek from landing on the very end. */
export function clampPosition(tl: Timeline, position: number, margin = 0): number {
  if (!Number.isFinite(position)) return 0;
  return Math.max(0, Math.min(tl.seconds - margin, position));
}

/** The beat (may be a fraction, negative in the lead in) at a position in seconds. */
export const beatAt = (tl: Timeline, position: number): number => (position - LEAD_IN) / tl.spb;

/** The position in seconds of a beat. */
export const positionOf = (tl: Timeline, beat: number): number => LEAD_IN + beat * tl.spb;

/**
 * The audio clock time of position 0, for a performance that starts sounding at `startAt`
 * from `offset` seconds into the track. Everything else follows from it.
 */
export const originFor = (startAt: number, offset: number): number => startAt - offset;

/** The first event of a list sorted by `t` (beats) that starts at or after `beat`. */
export function firstFrom<T extends { t: number }>(events: readonly T[], beat: number): number {
  let lo = 0;
  let hi = events.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (events[mid].t < beat) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** "2:05" from seconds. */
export const clockText = (seconds: number): string => {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
};
