import { invoke } from "@tauri-apps/api/core";
import type { HatchlingMascotElement } from "get-hatchling/element";

/** Settings the Rust side keeps in config.json (see src-tauri/src/config.rs). */
export interface Settings {
  mascotId: string | null;
  sound: boolean;
  calm: boolean;
  /** Stay here: no walking at all. */
  stay: boolean;
  /** How much the mascot strolls when it may. */
  wander: "never" | "sometimes" | "often";
  /** Walks go across all screens ("all") or stay on the one the mascot is on ("one"). */
  screens: "all" | "one";
  /** macOS: no Dock icon, the menu bar icon only. */
  hideDock: boolean;
  /** Running on macOS (some settings show there only). */
  mac: boolean;
  /** Where the user put the mascot (corner of its box, physical pixels). */
  home: [number, number] | null;
  /** The actions pinned around the mascot, in order. */
  circle: string[];
  /** Put the most used pinned actions first. */
  circleSmart: boolean;
  circleUses: Record<string, number>;
  /** Watch with me (off by default). */
  watch: boolean;
  hookEnabled: boolean;
  hookPort: number | null;
  hookToken: string;
  version: string;
  configPath: string;
  feed: FeedSettings;
  /** The name on the signed-in account. */
  accountName: string | null;
  /** The account may hide the "Made with Hatchling" tag (the server says so). */
  brand: boolean;
  /** The tag is hidden. */
  hideTag: boolean;
  /** Focus coach: the small timer ring beside the mascot shows. */
  focusRing: boolean;
  /** The daily summary comes up by itself at `summaryAt` ("18:00"). */
  summaryOn: boolean;
  summaryAt: string;
  /** Pomodoro rounds and break nudges (see src-tauri/src/rounds.rs and nudges.rs). */
  pomodoro: { rounds: number; work: number; short: number; long: number };
  nudges: Record<"stretch" | "water" | "eyes", { on: boolean; every: number }>;
  /** Calendar peek: minutes before a meeting (1, 5, 10 or 15). */
  calendarLead: number;
}

/** What the app says about who is signed in (see src-tauri/src/access.rs). */
export interface AccessView {
  status: "signedOut" | "waiting" | "checking" | "free" | "open" | "offline";
  name: string | null;
  message: string | null;
}

/** A mascot saved on the signed-in account. */
export interface SavedMascot {
  id: string;
  name: string;
  thumbnail: string | null;
}

/** Feed me settings (see src-tauri/src/feeding.rs). */
export interface FeedSettings {
  /** The folder picked for results (used when `save` is "folder"). */
  outDir: string | null;
  /** Where results are saved: next to the file, in Downloads, or in the picked folder. */
  save: "beside" | "downloads" | "folder";
  /** The Downloads folder. */
  downloads: string | null;
  shortcutOn: boolean;
  /** Such as "Ctrl+Alt+H". */
  shortcut: string;
  /** Set when the shortcut is on but could not be registered. */
  shortcutError: string | null;
  /** Windows: the same key also starts the app when it is not running. */
  launchKey: boolean;
  /** False where the system cannot start the app with a key (and in development builds). */
  launchKeySupported: boolean;
  /** Windows: "Send to > Hatchling" is installed. */
  sendTo: boolean;
  sendToSupported: boolean;
  platform: "windows" | "macos" | "other";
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

/** States that loop until something else plays. The rest are one-shots that end on their own. */
export const LOOPS = new Set(["idle", "watch", "cry", "scared", "nervous", "dance", "angry", "protest", "bored", "sleep", "look", "think", "loading", "walk"]);

/** A three.js vector, as far as this app uses one. */
export interface Vec3Like {
  x: number;
  y: number;
  z: number;
  clone(): Vec3Like;
  set(x: number, y: number, z: number): Vec3Like;
}

/** The embed's live 3D stage. Not in the public types, but stable on the element. */
export interface StageLike {
  start(): void;
  stop(): void;
  renderFrame(): void;
  /** Redraw at a new size in CSS pixels (renderer, post-processing and camera). */
  resize?(width: number, height: number): void;
  /** The three.js renderer. Its pixel ratio is fixed when the stage is made. */
  renderer?: { getPixelRatio(): number; setPixelRatio(ratio: number): void };
  /** Camera distance multiplier (1 = framed shot). Optional in older engines. */
  setZoom?(factor: number): void;
  /** Make the eyes and head follow a point in the 3D scene; null lets go. */
  setLookTarget?(target: Vec3Like | null): void;
  camera?: { position: Vec3Like; fov?: number };
  mascot: {
    update(dt: number): void;
    readonly state: string;
    /** The face the mascot wears while it idles, looks around or loads. */
    setExpression?(name: string): void;
    root: { rotation: { y: number }; position: Vec3Like };
  } | null;
}

export type MascotEl = HatchlingMascotElement & { readonly stage?: StageLike | null };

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
