/**
 * Live playback. One AudioContext, made on first play. Notes are scheduled about a second
 * ahead from a slow timer (four times a second), never per sample. Pausing fades out and
 * suspends the context, so a paused player uses no CPU at all.
 */
import { compose, type Song } from "./compose";
import { Performance, type PerformOptions, type Sung } from "./perform";
import { Master } from "./synth";
import type { TrackRecipe } from "./tracks";

export type EngineStatus = "stopped" | "playing" | "paused";

/** How far ahead notes are scheduled, and how often the scheduler runs. */
const HORIZON = 1.3;
const TICK_MS = 250;
/** The mix is band limited well below this, and a lower rate means less work per second. */
const SAMPLE_RATE = 32000;
/** Roughly what the tape delay and the limiter add between a note and the speaker. */
const CHAIN_DELAY = 0.02;

export interface EngineHooks {
  onStatus?: (status: EngineStatus) => void;
  onSung?: (note: Sung) => void;
  /** The track played to its end. */
  onEnded?: () => void;
}

export class LofiEngine {
  private ctx: AudioContext | null = null;
  private master: Master | null = null;
  private out: GainNode | null = null;
  private perf: Performance | null = null;
  private timer = 0;
  private suspendTimer = 0;
  private volume = 0.7;
  private hooks: EngineHooks;
  private sing = true;
  private opts: PerformOptions | null = null;
  /** The song being played, kept so a seek does not have to write it again. */
  private song: Song | null = null;
  status: EngineStatus = "stopped";

  constructor(hooks: EngineHooks = {}) {
    this.hooks = hooks;
  }

  private ensure(): AudioContext {
    if (this.ctx) return this.ctx;
    const w = window as unknown as { AudioContext?: typeof AudioContext; webkitAudioContext?: typeof AudioContext };
    const Ctor = w.AudioContext ?? w.webkitAudioContext;
    if (!Ctor) throw new Error("Web Audio is not supported");
    let ctx: AudioContext;
    try {
      ctx = new Ctor({ sampleRate: SAMPLE_RATE, latencyHint: "playback" });
    } catch {
      ctx = new Ctor({ latencyHint: "playback" });
    }
    this.ctx = ctx;
    this.master = new Master(ctx);
    this.out = ctx.createGain();
    this.out.gain.value = 0;
    this.master.output.connect(this.out).connect(ctx.destination);
    return ctx;
  }

  private setStatus(s: EngineStatus) {
    if (this.status === s) return;
    this.status = s;
    this.hooks.onStatus?.(s);
  }

  /** Volume 0 to 1, on a curve that feels even to the ear. */
  private gainFor(v: number): number {
    return Math.pow(Math.max(0, Math.min(1, v)), 1.8);
  }

  setVolume(v: number) {
    this.volume = Math.max(0, Math.min(1, v));
    if (this.ctx && this.out && this.status === "playing") {
      this.out.gain.setTargetAtTime(this.gainFor(this.volume), this.ctx.currentTime, 0.04);
    }
  }

  /** Turn the mascot's singing on or off; it takes effect within a second. */
  setSing(on: boolean) {
    this.sing = on;
    this.perf?.setSing(on);
  }

  /** Change the ambience of the track that is playing. */
  setAmbience(choice: PerformOptions["ambience"]) {
    if (this.opts) this.opts = { ...this.opts, ambience: choice };
    this.perf?.setAmbience(choice);
  }

  /** Start a track, from the top or from `offset` seconds in. Fades out whatever was playing. */
  async play(recipe: TrackRecipe, opts: PerformOptions, offset = 0): Promise<void> {
    const ctx = this.ensure();
    window.clearTimeout(this.suspendTimer);
    if (ctx.state !== "running") await ctx.resume();
    this.sing = opts.sing;
    this.opts = opts;
    this.song = compose(recipe, { voiceCentre: opts.voice.centre });
    this.begin(offset, 0.35);
    const now = ctx.currentTime;
    const g = this.out!.gain;
    g.cancelScheduledValues(now);
    g.setTargetAtTime(this.gainFor(this.volume), now, 0.05);
    this.setStatus("playing");
    this.tick();
    window.clearInterval(this.timer);
    this.timer = window.setInterval(() => this.tick(), TICK_MS);
  }

  /** Put a new performance of the current song in place, starting `offset` seconds in. */
  private begin(offset: number, fade: number) {
    const { ctx, song, opts } = this;
    if (!ctx || !song || !opts) return;
    const now = ctx.currentTime;
    const had = !!this.perf;
    this.perf?.stop(now, fade);
    const perf = new Performance(this.master!, song, { ...opts, sing: this.sing }, now + (had ? Math.min(0.3, fade) : 0.08), offset);
    perf.onSung = (s) => this.hooks.onSung?.(s);
    this.perf = perf;
  }

  /**
   * Jump to `position` seconds into the track. The song is a fixed list of notes, so the
   * engine starts a new performance of it from that point and fades the old one out. Works
   * while playing and while paused. Returns false when no track is loaded.
   */
  seek(position: number): boolean {
    const { ctx } = this;
    if (!ctx || !this.song || !this.opts || this.status === "stopped") return false;
    this.begin(position, 0.12);
    if (this.status === "playing") this.tick();
    return true;
  }

  private tick() {
    const { ctx, perf } = this;
    if (!ctx || !perf || this.status !== "playing") return;
    perf.scheduleUntil(ctx.currentTime + HORIZON);
    if (ctx.currentTime >= perf.end - 0.4) {
      this.perf = null;
      this.song = null;
      this.hooks.onEnded?.();
    }
  }

  pause() {
    const { ctx, out } = this;
    if (!ctx || !out || this.status !== "playing") return;
    window.clearInterval(this.timer);
    out.gain.cancelScheduledValues(ctx.currentTime);
    out.gain.setTargetAtTime(0, ctx.currentTime, 0.03);
    this.setStatus("paused");
    window.clearTimeout(this.suspendTimer);
    this.suspendTimer = window.setTimeout(() => {
      if (this.status !== "playing") void ctx.suspend();
    }, 220);
  }

  async resume(): Promise<boolean> {
    const { ctx, out } = this;
    if (!ctx || !out || this.status !== "paused" || !this.perf) return false;
    window.clearTimeout(this.suspendTimer);
    await ctx.resume();
    out.gain.cancelScheduledValues(ctx.currentTime);
    out.gain.setTargetAtTime(this.gainFor(this.volume), ctx.currentTime, 0.06);
    this.setStatus("playing");
    this.tick();
    window.clearInterval(this.timer);
    this.timer = window.setInterval(() => this.tick(), TICK_MS);
    return true;
  }

  /** Stop and go quiet. The next play starts a track from the top. */
  stop() {
    const { ctx, out } = this;
    window.clearInterval(this.timer);
    if (!ctx || !out) return;
    this.perf?.stop(ctx.currentTime, 0.3);
    this.perf = null;
    this.song = null;
    out.gain.cancelScheduledValues(ctx.currentTime);
    out.gain.setTargetAtTime(0, ctx.currentTime, 0.08);
    this.setStatus("stopped");
    window.clearTimeout(this.suspendTimer);
    this.suspendTimer = window.setTimeout(() => {
      if (this.status !== "playing") void ctx.suspend();
    }, 900);
  }

  /** The sample rate the engine runs at, or 0 before the first play. */
  rate(): number {
    return this.ctx?.sampleRate ?? 0;
  }

  /** The audio time that is coming out of the speaker right now. */
  heardTime(): number {
    const ctx = this.ctx;
    if (!ctx) return 0;
    const latency = (ctx.outputLatency || 0) + (ctx.baseLatency || 0);
    return ctx.currentTime - Math.min(0.25, latency) - CHAIN_DELAY;
  }

  /** Where the music is: the beat being heard (a fraction), and the tempo. Null when nothing plays. */
  clock(): { beat: number; bpm: number } | null {
    if (this.status !== "playing" || !this.perf) return null;
    return { beat: this.perf.beatAt(this.heardTime()), bpm: this.perf.song.bpm };
  }

  /** Seconds into the track, and its length. */
  position(): { elapsed: number; total: number } {
    const { ctx, perf } = this;
    if (!ctx || !perf) return { elapsed: 0, total: 0 };
    return { elapsed: perf.positionAt(ctx.currentTime), total: perf.seconds };
  }

  get singing(): boolean {
    return this.sing;
  }
}
