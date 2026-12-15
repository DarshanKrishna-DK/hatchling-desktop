/**
 * The mascot window: a transparent, frameless, always-on-top window with one <hatchling-mascot>.
 *
 * Life: idle most of the time, an occasional look or wink, a short walk along the screen edge
 * now and then, a nap after 10 minutes away (woken by the mouse moving near), a celebration
 * on click. Calm mode keeps it to looks and winks. Reduced motion (the OS setting) turns off
 * walking and holds still poses.
 *
 * CPU: the 3D stage runs at full frame rate only while something is moving (a move, a walk,
 * the pointer over the mascot). Otherwise it is stepped by hand at a low frame rate, and it
 * stops completely when hidden or when motion is reduced.
 */
import "get-hatchling/element";
import "./styles/pet.css";
import { listen } from "@tauri-apps/api/event";
import { currentMonitor, getCurrentWindow, PhysicalPosition } from "@tauri-apps/api/window";
import { GUNDU_JSON } from "./gundu";
import { getSettings, prefersReducedMotion, routeLinksToBrowser, type MascotEl, type Settings } from "./shared";
import { createSfx, type SfxName } from "./sfx/sfx";

const el = document.getElementById("mascot") as MascotEl;
const win = getCurrentWindow();
const sfx = createSfx({ storage: null });

// ---------- State ----------

let settings: Settings | null = null;
let calm = false;
let reduced = prefersReducedMotion();
let hidden = false;
let asleep = false;
let walking: { cancel: () => void } | null = null;
let currentId: string | null = null;

const rand = (min: number, max: number) => min + Math.random() * (max - min);
const easeInOutSine = (t: number) => -(Math.cos(Math.PI * t) - 1) / 2;
const easeOutCubic = (t: number) => 1 - Math.pow(1 - t, 3);

// ---------- Frame governor ----------

type Mode = "live" | "low" | "still" | "off";
let mode: Mode = "live";
let liveUntil = 0;
let lowTimer = 0;
let settleTimer = 0;

const LOW_FPS_AWAKE = 12;
const LOW_FPS_ASLEEP = 5;
/** After a move, breathe at the low frame rate for this long, then hold still (0 fps). */
const LOW_HOLD_AWAKE = 6000;
const LOW_HOLD_ASLEEP = 4000;
let stillTimer = 0;

const stage = () => el.stage ?? null;

function setMode(next: Mode) {
  const s = stage();
  mode = next;
  window.clearTimeout(lowTimer);
  window.clearTimeout(stillTimer);
  lowTimer = 0;
  if (!s) return;
  if (next === "live") {
    s.start();
    return;
  }
  s.stop();
  if (next === "still") {
    s.mascot?.update(1 / 30);
    s.renderFrame();
  } else if (next === "low") {
    let last = performance.now();
    const tick = () => {
      const st = stage();
      if (mode !== "low" || !st) return;
      const now = performance.now();
      const dt = Math.min(0.25, (now - last) / 1000);
      last = now;
      st.stop(); // the element restarts the loop on some visibility changes; keep it stepped by hand
      st.mascot?.update(dt);
      st.renderFrame();
      lowTimer = window.setTimeout(tick, 1000 / (asleep ? LOW_FPS_ASLEEP : LOW_FPS_AWAKE));
    };
    tick();
  }
}

/** Run at full frame rate for at least `ms`, then settle back down. */
function bump(ms: number) {
  if (hidden) return;
  liveUntil = Math.max(liveUntil, performance.now() + ms);
  if (mode !== "live") setMode("live");
  window.clearTimeout(settleTimer);
  settleTimer = window.setTimeout(settle, Math.max(16, liveUntil - performance.now()));
}

/** Breathe gently (low frame rate) for `ms`, then hold still. Never slows down a live stage. */
function breathe(ms: number) {
  if (hidden || mode === "live") return;
  if (reduced) return setMode("still");
  if (mode !== "low") setMode("low");
  window.clearTimeout(stillTimer);
  stillTimer = window.setTimeout(() => {
    if (mode === "low") setMode("still");
  }, ms);
}

function settle() {
  if (hidden) return setMode("off");
  const left = liveUntil - performance.now();
  if (left > 16 || walking) {
    settleTimer = window.setTimeout(settle, Math.max(250, left));
    return;
  }
  if (reduced) return setMode("still");
  setMode("low");
  breathe(asleep ? LOW_HOLD_ASLEEP : LOW_HOLD_AWAKE);
}

// ---------- Moves ----------

const ONE_SHOT: Record<string, number> = {
  welcome: 2400, wave: 1600, bounce: 1400, celebrate: 3000, success: 2400, error: 1600, wink: 1200,
};
/** Looping states we end ourselves, after this long. */
const TIMED: Record<string, number> = { look: 3800, think: 4200, loading: 4200 };
const SOUND: Partial<Record<string, [SfxName, number]>> = {
  welcome: ["chime", 0.4], wave: ["boop", 0.4], bounce: ["pop", 0.4], celebrate: ["success", 0.5],
  success: ["success", 0.5], error: ["error", 0.35], wink: ["click", 0.3], think: ["tap", 0.3],
};
let returnTimer = 0;

function setState(name: string) {
  window.clearTimeout(returnTimer);
  el.play(name);
}

function sound(name: SfxName, volume: number) {
  if (!settings?.sound) return;
  sfx.play(name, { volume });
}

/** Play a move. `quiet` skips the sound (used for the mascot's own idle moves). */
function doMove(name: string, quiet = false) {
  if (hidden) return;
  if (name === "walk") return void walk();
  if (name === "sleep") return goToSleep();
  if (asleep) asleep = false;
  if (walking && name !== "idle") walking.cancel();
  setState(name);
  if (!quiet) {
    const s = SOUND[name];
    if (s) sound(s[0], s[1]);
    if (name === "celebrate") window.setTimeout(() => sound("sparkle", 0.4), 420);
  }
  const span = ONE_SHOT[name] ?? TIMED[name] ?? 900;
  bump(span + 500);
  if (TIMED[name]) returnTimer = window.setTimeout(() => setState("idle"), TIMED[name]);
}

function goToSleep() {
  if (asleep) return;
  if (walking) walking.cancel();
  asleep = true;
  setState("sleep");
  bump(1800);
}

function wake() {
  if (!asleep) return;
  asleep = false;
  doMove("welcome", calm);
}

// ---------- Walking along the screen edge ----------

async function walk() {
  if (walking || asleep || hidden || reduced) return;
  const [pos, size, mon] = await Promise.all([win.outerPosition(), win.outerSize(), currentMonitor()]);
  if (!mon) return;
  const f = mon.scaleFactor;
  const minX = mon.workArea.position.x;
  const maxX = mon.workArea.position.x + mon.workArea.size.width - size.width;
  let dir = Math.random() < 0.5 ? -1 : 1;
  const dist = rand(90, 240) * f;
  if (pos.x + dir * dist < minX || pos.x + dir * dist > maxX) dir = -dir;
  const target = Math.round(Math.min(maxX, Math.max(minX, pos.x + dir * dist)));
  const travel = target - pos.x;
  if (Math.abs(travel) < 30 * f) return;

  const speed = 75 * f; // physical pixels per second
  const duration = Math.max(1200, (Math.abs(travel) / speed) * 1000);
  const turnMs = 380;
  const facing = Math.sign(travel) * 0.85; // radians: three-quarter view toward the walk

  let cancelled = false;
  let raf = 0;
  walking = { cancel: () => (cancelled = true) };
  setState("walk");
  if (!calm) sound("whoosh", 0.18);
  bump(duration + turnMs * 2 + 600);

  const turn = (from: number, to: number) =>
    new Promise<void>((resolve) => {
      const t0 = performance.now();
      const step = () => {
        const t = Math.min(1, (performance.now() - t0) / turnMs);
        const root = stage()?.mascot?.root;
        if (root) root.rotation.y = from + (to - from) * easeOutCubic(t);
        if (t < 1 && !cancelled) raf = requestAnimationFrame(step);
        else resolve();
      };
      step();
    });

  await turn(0, facing);
  let pending = false;
  await new Promise<void>((resolve) => {
    const t0 = performance.now();
    const step = () => {
      if (cancelled) return resolve();
      const t = Math.min(1, (performance.now() - t0) / duration);
      const x = Math.round(pos.x + travel * easeInOutSine(t));
      if (!pending) {
        pending = true;
        void win.setPosition(new PhysicalPosition(x, pos.y)).finally(() => (pending = false));
      }
      if (t < 1) raf = requestAnimationFrame(step);
      else resolve();
    };
    raf = requestAnimationFrame(step);
  });
  cancelAnimationFrame(raf);
  const wasCancelled = cancelled;
  if (!wasCancelled) await win.setPosition(new PhysicalPosition(target, pos.y)).catch(() => {});
  cancelled = false; // let the turn back finish
  if (!asleep) setState("idle");
  await turn(stage()?.mascot?.root.rotation.y ?? facing, 0);
  walking = null;
  if (!wasCancelled) bump(500);
}

// ---------- The mascot's own life ----------

let lifeTimer = 0;

function scheduleLife() {
  window.clearTimeout(lifeTimer);
  const [min, max] = calm ? [70, 150] : [25, 70];
  lifeTimer = window.setTimeout(lifeTick, rand(min, max) * 1000);
}

function lifeTick() {
  scheduleLife();
  if (asleep || hidden || walking || reduced || dragging) return;
  const r = Math.random();
  if (calm) return doMove(r < 0.6 ? "look" : "wink", true);
  if (r < 0.38) doMove("look", true);
  else if (r < 0.62) doMove("wink", true);
  else if (r < 0.72) doMove("wave", true);
  else void walk();
}

// ---------- Pointer: drag to move, click to celebrate ----------

let down: { x: number; y: number } | null = null;
let dragging = false;

el.addEventListener("pointerdown", (ev) => {
  const e = ev as PointerEvent;
  if (e.button !== 0) return;
  if (e.composedPath().some((n) => n instanceof HTMLAnchorElement)) return; // the badge is a link
  down = { x: e.screenX, y: e.screenY };
  dragging = false;
});

window.addEventListener("pointermove", (e) => {
  bump(1500); // eyes follow the pointer while it is over the mascot
  if (!down) return;
  if (Math.hypot(e.screenX - down.x, e.screenY - down.y) > 4) {
    down = null;
    dragging = true;
    walking?.cancel();
    void win.startDragging().finally(() => {
      dragging = false;
    });
  }
});

window.addEventListener("pointerup", () => {
  if (down && !dragging) {
    if (asleep) wake();
    else doMove("celebrate");
  }
  down = null;
});

window.addEventListener("contextmenu", (e) => e.preventDefault());
routeLinksToBrowser(document);

// ---------- Which mascot ----------

const RETRY_MS = 10 * 60 * 1000;
let retryTimer = 0;
const cacheKey = (id: string) => `hatchling:recipe:${id}`;

function showMascot(id: string | null) {
  currentId = id;
  window.clearTimeout(retryTimer);
  if (id) {
    // Saved mascots load from the same public endpoint the web embed uses; the plan's rules come with it.
    el.setAttribute("mascot-id", id);
    el.removeAttribute("recipe");
  } else {
    el.setAttribute("recipe", GUNDU_JSON);
    el.removeAttribute("mascot-id");
  }
}

/** Pull the camera back a little so jumps and spins stay inside the small window. */
const ZOOM = 1.3;

el.addEventListener("hatchling:ready", () => {
  stage()?.setZoom?.(ZOOM);
  const id = el.getAttribute("mascot-id");
  if (id && el.recipe) {
    try {
      localStorage.setItem(cacheKey(id), JSON.stringify(el.recipe));
    } catch {
      /* storage full or unavailable: fine */
    }
  }
  bump(2500);
});

el.addEventListener("hatchling:error", () => {
  const id = currentId;
  if (!id || !el.hasAttribute("mascot-id")) return;
  // Offline or the server said no. Use the last copy we saw (as an inline recipe, so it always
  // carries the Hatchling mark and badge) or Gundu, and try the saved mascot again later.
  const cached = localStorage.getItem(cacheKey(id));
  el.setAttribute("recipe", cached ?? GUNDU_JSON);
  el.removeAttribute("mascot-id");
  retryTimer = window.setTimeout(() => {
    if (currentId === id) showMascot(id);
  }, RETRY_MS);
});

el.addEventListener("hatchling:done", () => bump(400));

// ---------- Messages from the app ----------

function applySettings(s: Settings, first = false) {
  const calmChanged = s.calm !== calm;
  settings = s;
  calm = s.calm;
  sfx.setMuted(!s.sound);
  if (first || s.mascotId !== currentId) showMascot(s.mascotId);
  if (calmChanged && calm) walking?.cancel();
  if (first || calmChanged) scheduleLife();
}

matchMedia("(prefers-reduced-motion: reduce)").addEventListener("change", () => {
  reduced = prefersReducedMotion();
  if (reduced) walking?.cancel();
  bump(300);
});

async function main() {
  applySettings(await getSettings(), true);
  await listen<Settings>("pet:settings", (e) => applySettings(e.payload));
  await listen<{ mascotId: string | null }>("pet:mascot", (e) => {
    asleep = false;
    showMascot(e.payload.mascotId);
  });
  await listen<string>("pet:move", (e) => doMove(e.payload));
  await listen<boolean>("pet:visibility", (e) => {
    hidden = !e.payload;
    if (hidden) {
      walking?.cancel();
      setMode("off");
    } else {
      bump(1500);
    }
  });
  await listen<{ idle: boolean; near: boolean; moved: boolean }>("pet:presence", (e) => {
    const { idle, near, moved } = e.payload;
    if (asleep && near && moved) return wake();
    if (idle && !asleep) return goToSleep();
    if (near && !asleep) breathe(LOW_HOLD_AWAKE);
  });
}

void main();
