/**
 * Frame governor for the live preview in the settings window.
 *
 * Why: the embed draws with its own requestAnimationFrame loop. Its page-wide frame budget only
 * caps the frame rate once three or more mascots are on screen, so a single preview drew at the
 * display's full refresh rate (60 to 144 fps) with the Studio post-processing, whether or not
 * anyone was looking. It already stops when the page is hidden or the preview is scrolled out of
 * view, but not when the window is merely in the background.
 *
 * What it does: the stage's own loop is stopped and the preview is stepped from here instead,
 * the same way the pet window steps its stage (mascot.update + renderFrame). The embed's stage
 * has no Studio set in the npm build, so that is everything its own loop does for a preview with
 * no orbit and no pointer following, and the picture is the same.
 *
 * - live, 30 fps, in step with the display: the window is focused and visible, and something
 *   happened in the last few seconds (pointer, keys, scrolling, a mascot loading).
 * - calm, 12 fps: focused and visible, but nothing happened for a while. The idle loop (breathing,
 *   blinking) never ends, so the element has no point where the preview stops animating by
 *   itself; this low rate is the floor while the window is in front. 12 fps is what the pet
 *   window breathes at.
 * - held, 0 fps: the window is unfocused, hidden or minimised, the preview is scrolled out of
 *   view, or the system asks for reduced motion (the mascot holds a still pose then). The last
 *   frame stays on screen and nothing is drawn until one of those changes.
 *
 * Focus back or any input goes straight to live and draws a frame at once.
 */
import type { MascotEl, StageLike } from "./shared";

export const LIVE_FPS = 30;
export const CALM_FPS = 12;
/** How long after the last input (or a mascot loading) the preview stays at the live rate. */
export const LIVE_FOR_MS = 8000;

export type PreviewMode = "none" | "live" | "calm" | "held";

export interface PreviewGovernor {
  /** The window gained or lost focus (Tauri focus events; DOM focus and blur are followed too). */
  setFocused(focused: boolean): void;
  /** Something happened: run at the live rate for a while. */
  wake(): void;
  /** What the preview runs at now ("none" until the 3D stage is ready, or in static mode). */
  readonly mode: PreviewMode;
  /** Frames drawn by the governor so far (for measuring). */
  readonly frames: number;
}

export function governPreview(el: MascotEl, opts: { focused?: boolean } = {}): PreviewGovernor {
  let focused = opts.focused ?? document.hasFocus();
  let pageVisible = document.visibilityState === "visible";
  let onScreen = true;
  const motion = matchMedia("(prefers-reduced-motion: reduce)");
  let reduced = motion.matches;
  let lastInput = performance.now();

  let stage: StageLike | null = null;
  const drawn = new WeakSet<StageLike>();
  let mode: PreviewMode = "none";
  let frames = 0;
  let raf = 0;
  let timer = 0;
  let calmTimer = 0;
  let last = 0;

  function want(): PreviewMode {
    if (!stage) return "none";
    if (!focused || !pageVisible || !onScreen || reduced) return "held";
    return performance.now() - lastInput < LIVE_FOR_MS ? "live" : "calm";
  }

  function halt() {
    cancelAnimationFrame(raf);
    window.clearTimeout(timer);
    window.clearTimeout(calmTimer);
    raf = timer = calmTimer = 0;
  }

  /** The element swaps in a new stage when the mascot changes. */
  function current(): StageLike | null {
    const s = el.stage ?? null;
    if (s !== stage) {
      stage = s;
      if (s) take(s);
    }
    return s;
  }

  /**
   * The element calls stage.start() when the preview scrolls back into view. Send that through
   * here, so its uncapped loop never runs behind the governor's back.
   */
  function take(s: StageLike) {
    s.stop();
    s.start = () => apply();
  }

  function step(now: number) {
    const s = current();
    if (!s) return void apply();
    const dt = last ? Math.min(0.1, Math.max(0, now - last) / 1000) : 1 / LIVE_FPS;
    last = now;
    s.mascot?.update(dt);
    s.renderFrame();
    drawn.add(s);
    frames++;
  }

  function enter(next: PreviewMode) {
    halt();
    mode = next;
    last = 0;
    const s = current();
    if (!s || next === "none") return;
    s.stop();
    if (next === "held") {
      // The pose it has now, so nothing jumps. A stage that has not drawn yet gets its first pose.
      if (!drawn.has(s)) s.mascot?.update(1 / LIVE_FPS);
      drawn.add(s);
      s.renderFrame();
      return;
    }
    step(performance.now()); // resume at once, not a frame later
    if (next === "live") {
      const gap = 1000 / LIVE_FPS;
      const loop = (now: number) => {
        raf = requestAnimationFrame(loop);
        if (now - last < gap - 4) return; // in step with the display: every 2nd frame at 60 Hz
        step(now);
      };
      raf = requestAnimationFrame(loop);
    } else {
      const tick = () => {
        step(performance.now());
        if (mode === "calm") timer = window.setTimeout(tick, 1000 / CALM_FPS);
      };
      timer = window.setTimeout(tick, 1000 / CALM_FPS);
    }
  }

  function apply() {
    current();
    const next = want();
    if (next !== mode) enter(next);
    else if (next === "held") stage?.stop();
    if (mode === "live") {
      window.clearTimeout(calmTimer);
      calmTimer = window.setTimeout(apply, Math.max(0, lastInput + LIVE_FOR_MS - performance.now()) + 50);
    }
  }

  function setFocused(f: boolean) {
    if (f && !focused) lastInput = performance.now();
    focused = f;
    apply();
  }

  function wake() {
    lastInput = performance.now();
    if (mode !== "live") apply();
  }

  // ---------- What it listens to ----------

  el.addEventListener("hatchling:ready", () => {
    mode = "none"; // a new stage: start over
    lastInput = performance.now();
    apply();
  });
  el.addEventListener("hatchling:statechange", wake);

  document.addEventListener("visibilitychange", () => {
    pageVisible = document.visibilityState === "visible";
    if (pageVisible) lastInput = performance.now();
    apply();
  });
  window.addEventListener("focus", () => setFocused(true));
  // Blur also fires while focus moves between windows of this app; ask once it has settled.
  window.addEventListener("blur", () => window.setTimeout(() => setFocused(document.hasFocus()), 0));
  motion.addEventListener("change", () => {
    reduced = motion.matches;
    apply();
  });

  if (typeof IntersectionObserver !== "undefined") {
    new IntersectionObserver((entries) => {
      const seen = entries.some((e) => e.isIntersecting);
      if (seen && !onScreen) lastInput = performance.now();
      onScreen = seen;
      apply();
    }).observe(el);
  }

  // Input in the page. Pressing or typing means the window is in front, even if no focus
  // event arrived. Pointer movement only counts while the window is focused.
  const pressed = () => {
    focused = true;
    wake();
  };
  const opt = { passive: true, capture: true } as const;
  window.addEventListener("pointerdown", pressed, opt);
  window.addEventListener("keydown", pressed, opt);
  window.addEventListener("wheel", wake, opt);
  window.addEventListener("scroll", wake, opt);
  window.addEventListener("input", wake, opt);
  window.addEventListener("pointermove", () => focused && wake(), opt);

  apply();

  return {
    setFocused,
    wake,
    get mode() {
      return mode;
    },
    get frames() {
      return frames;
    },
  };
}
