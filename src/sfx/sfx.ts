// Copied from the Hatchling web app (src/lib/audio/sfx.ts) so the desktop mascot sounds the same.
/**
 * Hatchling sound effects: procedural Web Audio synthesis, no audio files.
 *
 * Sound stays silent until `unlock()` runs inside a user gesture (the module
 * also unlocks itself on the first pointerdown/keydown in the browser).
 * Muting persists in localStorage under `hatchling:muted`.
 *
 *   import { sfx } from "@/lib/audio/sfx";
 *   button.onclick = async () => { await sfx.unlock(); sfx.play("chime"); };
 */
import { RECIPES, SFX_NAMES, type SfxName, type Voice } from "./recipes";

export { SFX_NAMES, type SfxName };

export const MUTED_KEY = "hatchling:muted";

export interface PlayOptions {
  /** Gain multiplier, default 1. */
  volume?: number;
  /** Frequency multiplier, default 1 (2 = an octave up). */
  pitch?: number;
}

export interface Sfx {
  /** Create/resume the AudioContext. Call from a user gesture. */
  unlock(): Promise<void>;
  readonly unlocked: boolean;
  readonly muted: boolean;
  setMuted(muted: boolean): void;
  play(name: SfxName, opts?: PlayOptions): void;
  /** Subscribe to mute changes (for toggles). Returns unsubscribe. */
  subscribe(cb: (muted: boolean) => void): () => void;
}

type StorageLike = Pick<Storage, "getItem" | "setItem">;

export interface SfxDeps {
  createContext?: () => AudioContext;
  storage?: StorageLike | null;
  /** Random source (tests inject a seeded one). */
  random?: () => number;
  /** Install first-gesture unlock listeners on this target (browser default: window). */
  gestureTarget?: Pick<EventTarget, "addEventListener" | "removeEventListener"> | null;
  /** Called when a recipe fails to schedule (play() itself never throws). */
  onError?: (err: unknown, name: SfxName) => void;
}

const MASTER_LEVEL = 0.8;

function defaultStorage(): StorageLike | null {
  try {
    return typeof window !== "undefined" ? window.localStorage : null;
  } catch {
    return null;
  }
}

function defaultContext(): AudioContext {
  const w = window as unknown as { AudioContext?: typeof AudioContext; webkitAudioContext?: typeof AudioContext };
  const Ctor = w.AudioContext ?? w.webkitAudioContext;
  if (!Ctor) throw new Error("Web Audio is not supported");
  return new Ctor({ latencyHint: "interactive" });
}

/** A short synthetic room impulse: decaying stereo noise. */
function makeImpulse(ctx: BaseAudioContext, seconds: number, rand: () => number): AudioBuffer {
  const len = Math.max(1, Math.floor(ctx.sampleRate * seconds));
  const buf = ctx.createBuffer(2, len, ctx.sampleRate);
  for (let ch = 0; ch < 2; ch++) {
    const d = buf.getChannelData(ch);
    for (let i = 0; i < len; i++) {
      const k = i / len;
      d[i] = (rand() * 2 - 1) * Math.pow(1 - k, 3) * (k < 0.01 ? k / 0.01 : 1);
    }
  }
  return buf;
}

function makeNoise(ctx: BaseAudioContext, seconds: number, rand: () => number): AudioBuffer {
  const len = Math.max(1, Math.floor(ctx.sampleRate * seconds));
  const buf = ctx.createBuffer(1, len, ctx.sampleRate);
  const d = buf.getChannelData(0);
  for (let i = 0; i < len; i++) d[i] = rand() * 2 - 1;
  return buf;
}

export function createSfx(deps: SfxDeps = {}): Sfx {
  const storage = deps.storage === undefined ? defaultStorage() : deps.storage;
  const createContext = deps.createContext ?? defaultContext;
  const rand = deps.random ?? Math.random;

  let muted = storage?.getItem(MUTED_KEY) === "1";
  const listeners = new Set<(m: boolean) => void>();

  let ctx: AudioContext | null = null;
  let master: GainNode | null = null;
  let wet: GainNode | null = null;
  let noiseBuf: AudioBuffer | null = null;
  let unlocking: Promise<void> | null = null;

  function build(c: AudioContext) {
    const comp = c.createDynamicsCompressor();
    comp.threshold.setValueAtTime(-14, c.currentTime);
    comp.knee.setValueAtTime(12, c.currentTime);
    comp.ratio.setValueAtTime(4, c.currentTime);
    comp.attack.setValueAtTime(0.003, c.currentTime);
    comp.release.setValueAtTime(0.15, c.currentTime);
    comp.connect(c.destination);

    master = c.createGain();
    master.gain.setValueAtTime(muted ? 0 : MASTER_LEVEL, c.currentTime);
    master.connect(comp);

    const verb = c.createConvolver();
    verb.buffer = makeImpulse(c, 1.1, rand);
    const verbOut = c.createGain();
    verbOut.gain.setValueAtTime(0.35, c.currentTime);
    verb.connect(verbOut);
    verbOut.connect(master);
    wet = c.createGain();
    wet.gain.setValueAtTime(1, c.currentTime);
    wet.connect(verb);

    noiseBuf = makeNoise(c, 1.5, rand);
  }

  async function unlock(): Promise<void> {
    if (ctx && ctx.state === "running") return;
    if (unlocking) return unlocking;
    unlocking = (async () => {
      try {
        if (!ctx) {
          ctx = createContext();
          build(ctx);
        }
        if (ctx.state !== "running") await ctx.resume();
        // A silent one-sample blip fully unlocks iOS Safari.
        const s = ctx.createBufferSource();
        s.buffer = ctx.createBuffer(1, 1, ctx.sampleRate);
        s.connect(ctx.destination);
        s.start();
        removeGestureListeners();
      } catch {
        // No Web Audio or blocked: stay silent, never throw into UI code.
      } finally {
        unlocking = null;
      }
    })();
    return unlocking;
  }

  // Unlock on the first user gesture, so play() works without explicit wiring.
  const gestureTarget =
    deps.gestureTarget === undefined ? (typeof window !== "undefined" ? window : null) : deps.gestureTarget;
  const onGesture = () => void unlock();
  const GESTURES = ["pointerdown", "keydown", "touchend"] as const;
  function removeGestureListeners() {
    if (!gestureTarget) return;
    for (const g of GESTURES) gestureTarget.removeEventListener(g, onGesture, true);
  }
  if (gestureTarget) {
    for (const g of GESTURES) gestureTarget.addEventListener(g, onGesture, true);
  }

  function setMuted(m: boolean) {
    if (m === muted) return;
    muted = m;
    try {
      storage?.setItem(MUTED_KEY, m ? "1" : "0");
    } catch {
      /* private mode etc. */
    }
    if (ctx && master) {
      const t = ctx.currentTime;
      master.gain.cancelScheduledValues(t);
      master.gain.setValueAtTime(master.gain.value, t);
      master.gain.linearRampToValueAtTime(m ? 0 : MASTER_LEVEL, t + 0.06);
    }
    for (const cb of listeners) cb(m);
  }

  function play(name: SfxName, opts: PlayOptions = {}) {
    if (muted || !ctx || !master || !wet || !noiseBuf || ctx.state !== "running") return;
    const recipe = RECIPES[name];
    if (!recipe) return;
    const volume = clamp(opts.volume ?? 1, 0, 2);
    const pitch = clamp(opts.pitch ?? 1, 0.25, 4) * (1 + (rand() - 0.5) * 0.06);
    if (volume <= 0) return;
    const voice: Voice = {
      ctx,
      out: master,
      wet,
      t0: ctx.currentTime + 0.005,
      pitch,
      volume,
      noise: noiseBuf,
      rand,
    };
    try {
      recipe(voice);
    } catch (err) {
      // A scheduling error must never break the UI.
      deps.onError?.(err, name);
    }
  }

  return {
    unlock,
    get unlocked() {
      return !!ctx && ctx.state === "running";
    },
    get muted() {
      return muted;
    },
    setMuted,
    play,
    subscribe(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
  };
}

function clamp(x: number, a: number, b: number) {
  return Number.isFinite(x) ? Math.min(b, Math.max(a, x)) : a;
}

/** The app-wide sound player. Safe to import on the server (does nothing there). */
export const sfx: Sfx = createSfx();
