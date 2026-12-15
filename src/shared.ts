import { invoke } from "@tauri-apps/api/core";
import type { HatchlingMascotElement } from "get-hatchling/element";

/** Settings the Rust side keeps in config.json (see src-tauri/src/config.rs). */
export interface Settings {
  mascotId: string | null;
  sound: boolean;
  calm: boolean;
  /** Watch with me (off by default). */
  watch: boolean;
  hookEnabled: boolean;
  hookPort: number | null;
  hookToken: string;
  version: string;
  configPath: string;
}

export const getSettings = () => invoke<Settings>("get_settings");

/** Watch with me status, from the Rust side (src-tauri/src/watch/mod.rs). */
export interface WatchStatus {
  enabled: boolean;
  state: "off" | "hidden" | "waiting" | "watching" | "paused" | "asleep";
  title: string;
  app: string;
  audio: "ok" | "idle" | "denied" | "unavailable";
  inferMs: number;
}

/**
 * The newer expression states (get-hatchling 0.5) and the closest older state to play when the
 * loaded renderer does not know them yet.
 */
export const FALLBACK: Record<string, string> = {
  watch: "look",
  laugh: "celebrate",
  cry: "error",
  shocked: "bounce",
  scared: "error",
  nervous: "think",
  awe: "wink",
  love: "wink",
  shy: "wink",
  cheer: "success",
  clap: "celebrate",
  dance: "bounce",
  angry: "error",
  protest: "bounce",
  yawn: "sleep",
  bored: "think",
};

/** States that loop until something else plays. The rest are one-shots that end on their own. */
export const LOOPS = new Set(["idle", "watch", "cry", "scared", "nervous", "dance", "angry", "protest", "bored", "sleep", "look", "think", "loading", "walk"]);

/** The embed's live 3D stage. Not in the public types, but stable on the element. */
export interface StageLike {
  start(): void;
  stop(): void;
  renderFrame(): void;
  /** Camera distance multiplier (1 = framed shot). Optional in older engines. */
  setZoom?(factor: number): void;
  mascot: {
    update(dt: number): void;
    readonly state: string;
    root: { rotation: { y: number } };
  } | null;
}

/** tempo: dance speed in beats per minute (get-hatchling 0.5 and later; ignored before). */
export type MascotEl = HatchlingMascotElement & { readonly stage?: StageLike | null; tempo?: number };

export const prefersReducedMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Open links inside the mascot (the "Made with Hatchling" badge) in the default browser. */
export function routeLinksToBrowser(root: Document) {
  root.addEventListener(
    "click",
    (e) => {
      const a = e.composedPath().find((n): n is HTMLAnchorElement => n instanceof HTMLAnchorElement);
      if (!a || !a.href) return;
      e.preventDefault();
      void invoke("open_link", { url: a.href }).catch(() => {});
    },
    true,
  );
}
