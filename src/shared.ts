import { invoke } from "@tauri-apps/api/core";
import type { HatchlingMascotElement } from "get-hatchling/element";

/** Settings the Rust side keeps in config.json (see src-tauri/src/config.rs). */
export interface Settings {
  mascotId: string | null;
  sound: boolean;
  calm: boolean;
  hookEnabled: boolean;
  hookPort: number | null;
  hookToken: string;
  version: string;
  configPath: string;
}

export const getSettings = () => invoke<Settings>("get_settings");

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
