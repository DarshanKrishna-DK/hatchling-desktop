/**
 * The play queue: which track comes next, and what Previous, Shuffle and Repeat do. Plain
 * logic with no audio, so it can be tested on its own. It works like the players people know:
 *
 *  - Repeat off: the list plays once. After the last track the music stops, with the first
 *    track ready for the next Play.
 *  - Repeat all: after the last track the list starts again.
 *  - Repeat one: the track that is on plays again when it ends. Next and Previous still move.
 *  - Shuffle plays the list in a mixed order; every track is heard once before any repeats.
 *  - Previous goes back to the start of the track; in its first three seconds it goes to
 *    the track before.
 */

export type RepeatMode = "off" | "all" | "one";
export const REPEAT_MODES: readonly RepeatMode[] = ["off", "all", "one"];
export const isRepeatMode = (v: unknown): v is RepeatMode => v === "off" || v === "all" || v === "one";
/** The mode the repeat button moves to when pressed. */
export const nextRepeat = (mode: RepeatMode): RepeatMode => (mode === "off" ? "all" : mode === "all" ? "one" : "off");

/** Previous restarts the track once it has played for longer than this many seconds. */
export const RESTART_AFTER = 3;

export interface Step {
  id: string;
  /** False when the list has ended: the track is made ready but does not start. */
  play: boolean;
}

export class Queue {
  /** The tracks of the mood, in their own order. */
  private list: string[] = [];
  /** The order they play in (the same, or mixed when shuffle is on). */
  private order: string[] = [];
  private index = -1;
  shuffle = false;
  repeat: RepeatMode = "all";
  private random: () => number;

  constructor(random: () => number = Math.random) {
    this.random = random;
  }

  /** The track that is on (or ready), if any. */
  get current(): string | null {
    return this.order[this.index] ?? null;
  }

  /** The play order from the current track on, then the tracks before it. */
  get upcoming(): string[] {
    if (this.index < 0) return [...this.order];
    return [...this.order.slice(this.index), ...this.order.slice(0, this.index)];
  }

  get size(): number {
    return this.list.length;
  }

  has(id: string): boolean {
    return this.list.includes(id);
  }

  /**
   * Give the queue a new list (the mood changed, or a liked track was added). The current
   * track stays current when the new list has it; otherwise nothing is current.
   */
  setList(ids: readonly string[]) {
    const current = this.current;
    this.list = [...new Set(ids)];
    this.arrange(current && this.list.includes(current) ? current : null);
  }

  setShuffle(on: boolean) {
    if (on === this.shuffle) return;
    this.shuffle = on;
    this.arrange(this.current);
  }

  /** Lay out the play order. With shuffle on, `first` leads and the rest are mixed. */
  private arrange(first: string | null) {
    if (!this.shuffle) {
      this.order = [...this.list];
      this.index = first ? this.order.indexOf(first) : -1;
      return;
    }
    const rest = this.list.filter((id) => id !== first);
    this.mix(rest);
    this.order = first ? [first, ...rest] : rest;
    this.index = first ? 0 : -1;
  }

  private mix(ids: string[]) {
    for (let i = ids.length - 1; i > 0; i--) {
      const j = Math.floor(this.random() * (i + 1));
      [ids[i], ids[j]] = [ids[j], ids[i]];
    }
  }

  /** Make `id` the current track (the listener picked it). False when the list does not have it. */
  select(id: string): boolean {
    const i = this.order.indexOf(id);
    if (i < 0) return false;
    this.index = i;
    return true;
  }

  /**
   * The track after this one. `manual` is the Next button; without it the track ended by
   * itself, and Repeat decides. Null when the list is empty.
   */
  next(manual: boolean): Step | null {
    if (!this.order.length) return null;
    if (this.index < 0) {
      this.index = 0;
      return { id: this.order[0], play: true };
    }
    if (!manual && this.repeat === "one") return { id: this.order[this.index], play: true };
    if (this.index + 1 < this.order.length) {
      this.index++;
      return { id: this.order[this.index], play: true };
    }
    // The end of the list.
    const last = this.order[this.index];
    if (this.shuffle && this.order.length > 1) {
      // A new round in a new order, never starting with the track that just played.
      this.mix(this.order);
      if (this.order[0] === last) this.order.push(this.order.shift()!);
    }
    this.index = 0;
    return { id: this.order[0], play: manual || this.repeat !== "off" };
  }

  /**
   * The Previous button, `elapsed` seconds into the track. The same track comes back
   * (`restart`) when it has played for a while or there is nothing before it.
   */
  prev(elapsed: number): { id: string; restart: boolean } | null {
    if (!this.order.length) return null;
    if (this.index < 0) {
      this.index = 0;
      return { id: this.order[0], restart: false };
    }
    if (elapsed > RESTART_AFTER) return { id: this.order[this.index], restart: true };
    if (this.index > 0) {
      this.index--;
      return { id: this.order[this.index], restart: false };
    }
    if (this.repeat === "all" && this.order.length > 1) {
      this.index = this.order.length - 1;
      return { id: this.order[this.index], restart: false };
    }
    return { id: this.order[0], restart: true };
  }
}
