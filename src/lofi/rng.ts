/**
 * Seeded random numbers. Every track is written from its seed alone, so it sounds the same
 * every time it plays, on every computer and in an offline render.
 */

/** A 32 bit hash of a string (xmur3). */
export function hashSeed(text: string): number {
  let h = 1779033703 ^ text.length;
  for (let i = 0; i < text.length; i++) {
    h = Math.imul(h ^ text.charCodeAt(i), 3432918353);
    h = (h << 13) | (h >>> 19);
  }
  h = Math.imul(h ^ (h >>> 16), 2246822507);
  h = Math.imul(h ^ (h >>> 13), 3266489909);
  return (h ^ (h >>> 16)) >>> 0;
}

export class Rand {
  private s: number;

  constructor(seed: number | string) {
    this.s = (typeof seed === "string" ? hashSeed(seed) : seed) >>> 0;
  }

  /** 0 (inclusive) to 1 (exclusive), mulberry32. */
  next(): number {
    let t = (this.s += 0x6d2b79f5);
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  }

  range(min: number, max: number): number {
    return min + this.next() * (max - min);
  }

  /** A whole number from min to max, both included. */
  int(min: number, max: number): number {
    return Math.floor(this.range(min, max + 1));
  }

  chance(p: number): boolean {
    return this.next() < p;
  }

  pick<T>(list: readonly T[]): T {
    return list[Math.floor(this.next() * list.length)];
  }

  /** Pick by weight: `weights[i]` is how likely `list[i]` is. */
  weighted<T>(list: readonly T[], weights: readonly number[]): T {
    let total = 0;
    for (const w of weights) total += w;
    let r = this.next() * total;
    for (let i = 0; i < list.length; i++) {
      r -= weights[i];
      if (r <= 0) return list[i];
    }
    return list[list.length - 1];
  }

  /** Roughly bell shaped, mean 0, most values within -1 to 1. */
  bell(): number {
    return (this.next() + this.next() + this.next() - 1.5) / 1.5;
  }

  /** A new generator that does not disturb this one. */
  fork(label: string): Rand {
    return new Rand(hashSeed(`${this.s}:${label}`));
  }
}
