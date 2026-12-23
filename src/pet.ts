/**
 * The mascot window: a transparent, frameless, always-on-top window with one <hatchling-mascot>.
 *
 * Life: idle most of the time, an occasional look or wink, a short walk along the screen edge
 * now and then, a nap after 10 minutes away (woken by the mouse moving near), a celebration
 * on click. Calm mode keeps it to looks and winks. Reduced motion (the OS setting) turns off
 * walking and holds still poses.
 *
 * Watch with me (off by default): while a video plays the mascot sits at the bottom edge,
 * turns towards the screen and watches, reacting to what it hears (the Rust side decides,
 * see src-tauri/src/watch). A pause makes it angry: it walks to the middle and protests until
 * playback resumes, then cheers and goes back. After a long pause it gives up and naps.
 *
 * CPU: the 3D stage runs at full frame rate only while something is moving (a move, a walk,
 * the pointer over the mascot). Otherwise it is stepped by hand at a low frame rate, and it
 * stops completely when hidden or when motion is reduced. A held frame is the last frame the
 * stage drew with renderFrame(), so it keeps whatever post-processing the stage draws with.
 *
 * Feed me: drop files on the mascot and it eats them, offers a ring of things to do with them
 * and hands back the result (see feed.ts). While it is being fed, the life above waits.
 *
 * The box: the mascot lives in a box of 180 by 220. On Windows the window is bigger than the
 * box (the room the ring needs) and is cut down to the box with a window region; elsewhere the
 * window is the box and grows while feeding. Positions in this file are of the box, not of the
 * window: use boxPos() and setBoxPos().
 */
import "get-hatchling/element";
import "@fontsource-variable/inter";
import "./styles/pet.css";
import "./styles/feed.css";
import "./styles/planner.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { availableMonitors, currentMonitor, cursorPosition, getCurrentWindow, PhysicalPosition } from "@tauri-apps/api/window";
import { fits, layoutKey, nearestFit, toAreas, walkTarget, type Area, type ScreenMode } from "./screens";
import { initFeed } from "./feed";
import { createHitMask } from "./hit";
import { GUNDU_JSON } from "./gundu";
import { getSettings, LOOPS, prefersReducedMotion, routeLinksToBrowser, type AccessView, type MascotEl, type Settings } from "./shared";
import { createSfx, type SfxName } from "./sfx/sfx";
import { startLofi, type LofiHandle } from "./lofi/controller";
import { initPlanner } from "./planner/pet-planner";
import gunduPicture from "../src-tauri/icons/128x128@2x.png";
import { buildClipCard, readClip } from "./clip/card";
import { listenShots, startShot } from "./shot/card";
import { startNotice } from "./notice";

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
/** Lofi with your mascot (src/lofi). Set once the page is up. */
let lofi: LofiHandle | null = null;

/** Watch with me: off, watching a video, protesting a pause, or napping after giving up. */
type WatchPhase = "off" | "watching" | "protest" | "asleep";
let watchPhase: WatchPhase = "off";

/**
 * True while the mascot is out for something: files fed, the actions circle, a card, or the
 * music player. It does not walk, nap or wander then, and it does not go home until it is over.
 */
let feeding = false;
/** The music player window is open. */
let playerOpen = false;
/** A focus session runs: the mascot sits calmly with a focused face, and does not walk or wave by itself. */
let focusing = false;

/** Notice what I do: a call app is in front. No sounds and no moves of its own until it is not. */
let quiet = false;
let noticeFace = 0;

// ---------- The box inside the window ----------

const BOX = { width: 180, height: 220 };
/** Where the box sits inside the window, in logical pixels (see the note at the top). */
const off = { x: 0, y: 0 };
const dpr = () => window.devicePixelRatio || 1;

function setOffset(x: number, y: number) {
  off.x = x;
  off.y = y;
  const root = document.documentElement.style;
  root.setProperty("--ox", `${x}px`);
  root.setProperty("--oy", `${y}px`);
}

/** The corner of the mascot's box on screen, in physical pixels. */
async function boxPos() {
  const p = await win.outerPosition();
  return { x: p.x + Math.round(off.x * dpr()), y: p.y + Math.round(off.y * dpr()) };
}

function setBoxPos(x: number, y: number) {
  // The same whole-pixel offset as boxPos, so reading a place and setting it back never creeps.
  return win.setPosition(new PhysicalPosition(Math.round(x) - Math.round(off.x * dpr()), Math.round(y) - Math.round(off.y * dpr())));
}

const boxSize = () => ({ width: Math.round(BOX.width * dpr()), height: Math.round(BOX.height * dpr()) });

// ---------- Where the mascot can be touched ----------
// Only the mascot as it is drawn, and its badge, take the mouse (see hit.ts and hit.rs). The
// shape is read again while the mascot moves: often while the cursor is close, seldom otherwise.

const hit = createHitMask(el, BOX, () => off);
let hitTimer = 0;
let hitDue = 0;
/** The cursor is within reach of the box, so the shape has to keep up with the moves. */
let cursorClose = false;
/** The cursor is on the mascot itself (the app follows it, see `pet:over`). */
let overNow = false;

function hitTick() {
  hitTimer = 0;
  if (hidden) return;
  hit.refresh();
  // Holding still: the shape just read stays right until the next move.
  if (mode === "live" || mode === "low") hitSoon(cursorClose ? 110 : 1500);
}

/** Read the shape again in `ms`, or sooner if that is already planned. */
function hitSoon(ms: number) {
  const due = performance.now() + ms;
  if (hitTimer && hitDue <= due) return;
  window.clearTimeout(hitTimer);
  hitDue = due;
  hitTimer = window.setTimeout(hitTick, ms);
}

/** Is this point of the page on the mascot or its badge? */
const onMascot = (clientX: number, clientY: number) => hit.test(clientX - off.x, clientY - off.y);

const rand = (min: number, max: number) => min + Math.random() * (max - min);
const easeOutCubic = (t: number) => 1 - Math.pow(1 - t, 3);
const wait = (ms: number) => new Promise<void>((r) => window.setTimeout(r, ms));

// ---------- Frame governor ----------

type Mode = "live" | "low" | "still" | "off";
let mode: Mode = "live";
let liveUntil = 0;
let lowTimer = 0;
let settleTimer = 0;

const LOW_FPS_AWAKE = 12;
/**
 * Asleep it does not hold still while someone may be looking: the Z letters and the snore bubble
 * are drawn by the engine one frame at a time, so a held frame freezes them in the air. 8 fps
 * keeps them drifting (they rise about a third of the mascot in 3.6 s) for about 2% of the CPU.
 * Once the user is away (no input for the nap time) it holds still again, and picks up on return.
 */
const LOW_FPS_ASLEEP = 8;
/** No keyboard or mouse input for the nap time (the app's "idle"). */
let userAway = false;
/** Protest stomps read better a little smoother than idle breathing. */
const LOW_FPS_PROTEST = 24;
/** Bobbing along to music. */
const LOW_FPS_MUSIC = 24;
/** Turning the head and body towards the cursor. */
const LOW_FPS_FOLLOW = 20;
let followUntil = 0;
/** After a move, breathe at the low frame rate for this long, then hold still (0 fps). */
const LOW_HOLD_AWAKE = 6000;
const LOW_HOLD_ASLEEP = 4000;
/** While watching, hold the pose after this long, and breathe again every so often. */
const WATCH_HOLD = 3000;
let glanceTimer = 0;
let stillTimer = 0;

const stage = () => el.stage ?? null;

function lowFps() {
  if (asleep) return LOW_FPS_ASLEEP;
  if (watchPhase === "protest") return LOW_FPS_PROTEST;
  if (lofi?.grooving()) return LOW_FPS_MUSIC;
  if (performance.now() < followUntil) return LOW_FPS_FOLLOW;
  return LOW_FPS_AWAKE;
}

function setMode(next: Mode) {
  const s = stage();
  mode = next;
  window.clearTimeout(lowTimer);
  window.clearTimeout(stillTimer);
  lowTimer = 0;
  // Moving: keep reading the shape. Settled: read the pose it holds, once the frame is drawn.
  if (next !== "off") hitSoon(next === "still" ? 40 : cursorClose ? 110 : 600);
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
      easeBody(dt);
      st.mascot?.update(dt);
      st.renderFrame();
      lowTimer = window.setTimeout(tick, 1000 / lowFps());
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
  // Protest stomps and reaction loops (crying, dancing) keep going: no hold. Plain watching holds
  // its pose after a moment, with a breath now and then (see glance), which halves the drawing.
  if (watchPhase === "protest" || (watchPhase === "watching" && reacting)) return;
  // Bobbing along to music keeps going too, and so does sleep (the Z letters drift up).
  if (lofi?.grooving() || (asleep && !userAway)) return;
  if (watchPhase === "watching") ms = WATCH_HOLD;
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

/** One-shots: about how long they take (ms). The renderer also fires hatchling:done when they end. */
const ONE_SHOT: Record<string, number> = {
  welcome: 2400, wave: 1600, bounce: 1400, celebrate: 3000, success: 2400, error: 1600, wink: 1200,
  laugh: 2200, shocked: 1500, awe: 2400, love: 2400, shy: 2000, cheer: 2200, clap: 2200, yawn: 2600,
};
/** Looping states we end ourselves, after this long. */
const TIMED: Record<string, number> = {
  look: 3800, think: 4200, loading: 4200,
  watch: 5000, cry: 4500, scared: 3500, nervous: 4000, dance: 6000, angry: 3000, protest: 5000, bored: 4000,
};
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
  if (!settings?.sound || quiet) return;
  sfx.play(name, { volume });
}

/** What the mascot goes back to after a move: watching or protesting while a video is on. */
const restState = () => (watchPhase === "watching" ? "watch" : watchPhase === "protest" ? (mayWalk() ? "protest" : "angry") : "idle");

/** Play a move. `quiet` skips the sound (used for the mascot's own idle moves). */
function doMove(name: string, quiet = false) {
  // While only the music player is out, the mascot may still dance along where it stands; it
  // does not walk off or fall asleep beside an open card.
  if (hidden || (feeding && !(feed.held() && name !== "walk" && name !== "sleep"))) return;
  if (name === "walk") return void walk(true);
  if (name === "sleep") return goToSleep(!quiet);
  if (asleep) {
    asleep = false;
    // A one-shot goes back to the loop it interrupted: from sleep, that would be sleep again,
    // with the app thinking the mascot is awake (it then turned towards the cursor in its sleep).
    if (ONE_SHOT[name]) setState("idle");
  }
  if (walking && name !== "idle") walking.cancel();
  window.clearTimeout(reactTimer);
  setState(name);
  if (!quiet) {
    const s = SOUND[name];
    if (s) sound(s[0], s[1]);
    if (name === "celebrate") window.setTimeout(() => sound("sparkle", 0.4), 420);
  }
  const span = ONE_SHOT[name] ?? TIMED[name] ?? 900;
  bump(span + 500);
  if (TIMED[name]) returnTimer = window.setTimeout(() => setState(restState()), TIMED[name]);
  else if (ONE_SHOT[name] && watchPhase !== "off") returnTimer = window.setTimeout(() => setState(restState()), ONE_SHOT[name]);
}

/**
 * Whether the cursor moving near the mascot may wake it. A nap the user asks for (the circle,
 * the tray) starts with the cursor right there: it only counts once the cursor has been away.
 */
let wakeArmed = true;

function goToSleep(asked = false) {
  if (asleep) return;
  lookAhead();
  if (walking) walking.cancel();
  asleep = true;
  wakeArmed = !asked;
  if (asked) void cursorNear().then((near) => (wakeArmed ||= !near));
  setState("sleep");
  bump(1800);
}

/** True when the cursor is within the "near" distance the app uses (120 logical px of the mascot as it is drawn). */
async function cursorNear() {
  const [c, p] = await Promise.all([cursorPosition().catch(() => null), boxPos().catch(() => null)]);
  if (!c || !p) return false;
  const b = hit.bounds() ?? { left: 0, top: 0, right: BOX.width, bottom: BOX.height };
  const f = dpr();
  const dx = Math.max(p.x + b.left * f - c.x, 0, c.x - (p.x + b.right * f));
  const dy = Math.max(p.y + b.top * f - c.y, 0, c.y - (p.y + b.bottom * f));
  return Math.hypot(dx, dy) <= 120 * f;
}

function wake() {
  if (!asleep) return;
  asleep = false;
  // Idle first, so the hello ends awake and not back in the sleep loop it interrupted.
  setState("idle");
  // Say hello first; looking at the cursor comes back after it (eased by the engine).
  resumeFollow(1700);
  doMove("welcome", calm);
  const back = nap?.home;
  nap = null;
  if (back && watchPhase === "off") {
    // It nodded off in the middle of the screen during a pause: walk home after the hello.
    window.setTimeout(async () => {
      if (asleep || watchPhase !== "off" || walking || dragging) return;
      if (feeding) return;
      if (!mayWalk()) await setBoxPos(back.x, back.y).catch(() => {});
      else await walkTo(back.x, { targetY: back.y });
    }, 1700);
  }
}

// ---------- Walking along the screen edge ----------

/** Turn to face `to` radians (0 faces the user), eased. */
function turn(to: number, ms = 380, isCancelled: () => boolean = () => false) {
  return new Promise<void>((resolve) => {
    const root = stage()?.mascot?.root;
    if (!root) return resolve();
    const from = root.rotation.y;
    if (reduced || Math.abs(to - from) < 0.01) {
      root.rotation.y = to;
      return resolve();
    }
    const t0 = performance.now();
    const step = () => {
      const t = Math.min(1, (performance.now() - t0) / ms);
      const r = stage()?.mascot?.root;
      if (r) r.rotation.y = from + (to - from) * easeOutCubic(t);
      if (t < 1 && !isCancelled()) requestAnimationFrame(step);
      else resolve();
    };
    step();
  });
}

/**
 * Walk to `targetX` (physical pixels), gliding to `targetY` on the way if given, and end facing
 * `endFacing` (radians). Resolves false if cancelled.
 */
async function walkTo(targetX: number, opts: { targetY?: number; endFacing?: number; whoosh?: boolean } = {}): Promise<boolean> {
  walking?.cancel();
  lookAhead();
  const [pos, mon] = await Promise.all([boxPos(), currentMonitor()]);
  const f = mon?.scaleFactor ?? 1;
  const travel = targetX - pos.x;
  const travelY = (opts.targetY ?? pos.y) - pos.y;
  if (Math.abs(travel) < 12 * f) {
    if (travelY) await setBoxPos(targetX, pos.y + travelY).catch(() => {});
    await turn(opts.endFacing ?? 0);
    return true;
  }
  let cancelled = false;
  let raf = 0;
  const me = { cancel: () => (cancelled = true) };
  walking = me;
  window.clearTimeout(returnTimer);
  bump(2000);
  // The engine turns the mascot towards the walk itself: start from facing the front.
  await turn(0, 200, () => cancelled);
  const plan = cancelled ? null : el.walkTo(travel / f);
  if (!plan) {
    if (!cancelled) await setBoxPos(targetX, pos.y + travelY).catch(() => {});
    await turn(opts.endFacing ?? 0);
    if (walking === me) walking = null;
    return !cancelled;
  }
  if (opts.whoosh && !calm) sound("whoosh", 0.18);
  bump(plan.duration * 1000 + 380 + 900);

  // The window follows the steps the mascot really takes, so its feet do not slide.
  const dist = Math.abs(travel);
  const side = Math.sign(travel);
  const giveUp = performance.now() + plan.duration * 1000 + 1500;
  let pending = false;
  await new Promise<void>((resolve) => {
    const step = () => {
      if (cancelled) return resolve();
      const walked = Math.min(dist, el.walkDistance * f);
      const x = Math.round(pos.x + side * walked);
      const y = Math.round(pos.y + travelY * (walked / dist));
      if (!pending) {
        pending = true;
        void setBoxPos(x, y).finally(() => (pending = false));
      }
      if (el.state === "walk" && performance.now() < giveUp) raf = requestAnimationFrame(step);
      else resolve();
    };
    raf = requestAnimationFrame(step);
  });
  cancelAnimationFrame(raf);
  const wasCancelled = cancelled;
  if (!wasCancelled) await setBoxPos(targetX, pos.y + travelY).catch(() => {});
  cancelled = false; // let the turn back finish
  if (!asleep && walking === me) setState(restState());
  await turn(opts.endFacing ?? 0);
  if (walking === me) walking = null;
  if (!wasCancelled) bump(500);
  return !wasCancelled;
}

// ---------- Home, Stay here and strolls ----------

/** Stay here: no walking at all. */
let stay = false;
let wander: Settings["wander"] = "sometimes";
/** Walk across all screens, or stay on the one it is on (see screens.ts). */
let screens: ScreenMode = "all";
/**
 * Where the user put the mascot (corner of its box, physical pixels). Every stroll and trip ends here.
 * It changes in two ways only: the user drags the mascot and lets go (`pet:dropped`, see hit.rs),
 * or turns on Stay here. Never because the window moved: the app moves it too (walks, stepping
 * aside, coming when called), and a late message about such a move once passed for a drag.
 */
let homeSpot: { x: number; y: number } | null = null;

function setHome(p: { x: number; y: number }) {
  homeSpot = { x: p.x, y: p.y };
  void invoke("set_home", { x: p.x, y: p.y }).catch(() => {});
}

/** True when the user is not at the computer right now and the cursor is not in the way. */
async function clearOfUser(left: number, right: number, top: number, bottom: number, f: number) {
  const idle = await invoke<number>("user_idle_seconds").catch(() => 0);
  if (idle < 60) return false;
  const c = await cursorPosition().catch(() => null);
  if (!c) return true;
  const room = 180 * f;
  return c.x < left - room || c.x > right + room || c.y < top - room || c.y > bottom + room;
}

const free = () => !walking && !asleep && !hidden && !dragging && !feeding && watchPhase === "off";

/** Walk back to where the user put the mascot, if it is somewhere else. */
async function goHome(asked = false) {
  if ((stay && !asked) || !homeSpot || !free()) return;
  if (calm || reduced) return void setBoxPos(homeSpot.x, homeSpot.y).catch(() => {});
  await walkTo(homeSpot.x, { targetY: homeSpot.y });
}

/**
 * A short stroll: a few steps out along the edge, a pause, and back home. It never ends anywhere
 * else. By itself the mascot only strolls when the user has been away from the keyboard and mouse
 * for a minute and the cursor is not near its path; `asked` (the Walk action) skips that check.
 */
async function walk(asked = false) {
  // Stay here stops the mascot's own strolls; a walk the user asks for still goes out and back.
  if ((stay && !asked) || reduced || !free()) return;
  if (!asked && (calm || focusing || wander === "never")) return;
  const [pos, mon] = await Promise.all([boxPos(), currentMonitor()]);
  const size = boxSize();
  if (!mon) return;
  const f = mon.scaleFactor;
  if (!homeSpot) setHome(pos);
  const home = homeSpot!;
  if (Math.hypot(pos.x - home.x, pos.y - home.y) > 12 * f) return void goHome(asked);
  // Out along the edge, onto the next screen if it is beside this one (and that is allowed).
  const areas = await screenAreas();
  const dist = rand(60, 150) * f;
  const ends = [-1, 1].map((d) => walkTarget(areas, pos, size, BOX, Math.round(pos.x + d * dist), screens));
  let dir = Math.random() < 0.5 ? 0 : 1;
  const far = (i: number) => Math.abs((ends[i]?.x ?? pos.x) - pos.x);
  if (far(dir) < 30 * f) dir = 1 - dir;
  const end = ends[dir];
  if (!end || far(dir) < 30 * f) return;
  const target = end.x;
  if (!asked && !(await clearOfUser(Math.min(pos.x, target), Math.max(pos.x, target) + size.width, Math.min(pos.y, end.y), Math.max(pos.y, end.y) + size.height, f))) return;
  if ((stay && !asked) || !free()) return;
  if (!(await walkTo(target, { targetY: end.y, whoosh: true }))) return; // picked up or fed on the way
  await wait(rand(900, 2200));
  await goHome(asked);
}

// ---------- More than one screen ----------

/** Tauri has no event for screens plugged in, unplugged or moved, so this looks every few seconds. */
const SCREEN_CHECK_MS = 3000;
const MAC = /Mac/i.test(navigator.platform || navigator.userAgent);
let lastLayout = "";

/** The work areas of every screen, in the space the window is placed in (see screens.ts). */
async function screenAreas(): Promise<Area[]> {
  const mons = await availableMonitors().catch(() => []);
  return toAreas(mons, MAC, dpr());
}

/** Move the box to `to` over a moment, eased. Reduced motion: at once. */
async function glideTo(to: { x: number; y: number }, ms = 320) {
  const from = await boxPos();
  if (reduced || Math.hypot(to.x - from.x, to.y - from.y) < 2) return void (await setBoxPos(to.x, to.y).catch(() => {}));
  const t0 = performance.now();
  await new Promise<void>((resolve) => {
    const step = () => {
      const t = Math.min(1, (performance.now() - t0) / ms);
      const k = easeOutCubic(t);
      void setBoxPos(from.x + (to.x - from.x) * k, from.y + (to.y - from.y) * k).catch(() => {});
      if (t < 1 && !dragging) requestAnimationFrame(step);
      else resolve();
    };
    requestAnimationFrame(step);
  });
}

/**
 * A screen was unplugged or the layout changed, and the mascot (or its home) is now off every
 * screen, in a gap or under a taskbar: it walks back if it can, else it glides back.
 */
async function keepOnScreen() {
  if (dragging || walking || hidden) return;
  const areas = await screenAreas();
  if (!areas.length) return;
  const key = layoutKey(areas);
  const changed = key !== lastLayout;
  lastLayout = key;
  if (homeSpot && changed && !fits(areas, homeSpot, BOX)) {
    const h = nearestFit(areas, homeSpot, BOX);
    if (h) setHome({ x: h.x, y: h.y });
  }
  if (feeding || dragging || walking) return;
  const pos = await boxPos();
  if (fits(areas, pos, BOX)) return;
  const spot = nearestFit(areas, pos, BOX);
  if (!spot || dragging || walking) return;
  // Still partly on a screen and awake: walk there. Gone from view: glide in.
  const seen = areas.some((a) => pos.x + boxSize().width > a.x && pos.x < a.x + a.width && pos.y + boxSize().height > a.y && pos.y < a.y + a.height);
  if (seen && mayWalk() && free() && Math.abs(spot.y - pos.y) < 4 && Math.abs(spot.x - pos.x) > 12) await walkTo(spot.x, { targetY: spot.y });
  else await glideTo(spot);
}

// ---------- Watch with me ----------

/** Where the mascot was before the video started, and its watching seat at the bottom edge. */
let home: { x: number; y: number } | null = null;
let seat: { x: number; y: number } | null = null;
/** Fell asleep in the middle during a long pause and the video went away: where to go after. */
let nap: { home: { x: number; y: number } | null; seat: { x: number; y: number } | null } | null = null;
let reactTimer = 0;
let reacting: string | null = null;
/** Bumps on every watch event, so the steps of an older one stop. */
let watchGen = 0;

/** Calm mode and reduced motion: no walking to the middle, express with the face only. */
const mayWalk = () => !calm && !reduced && !stay;

/** Reactions that are mostly body movement; calm mode and reduced motion skip them. */
const BODY_ONLY = new Set(["dance", "clap", "cheer", "celebrate", "bounce"]);

async function screenGeometry() {
  const [pos, mon] = await Promise.all([boxPos(), currentMonitor()]);
  const size = boxSize();
  if (!mon) return null;
  const wa = mon.workArea;
  return {
    pos,
    bottomY: wa.position.y + wa.size.height - size.height,
    centerX: Math.round(wa.position.x + (wa.size.width - size.width) / 2),
    screenMid: wa.position.x + wa.size.width / 2,
    width: size.width,
  };
}

/** A three-quarter turn towards the middle of the screen, where the video is. */
async function faceScreen() {
  const g = await screenGeometry();
  if (!g) return;
  const dx = g.screenMid - (g.pos.x + g.width / 2);
  await turn(Math.abs(dx) < g.width ? 0 : Math.sign(dx) * 0.55, 520);
}

function watchLoop() {
  window.clearTimeout(reactTimer);
  reacting = null;
  setState("watch");
  lookAhead(); // eyes stay on the screen, not on the pointer
  bump(900);
  glance();
}

/** Now and then while watching, a few seconds of breathing and blinking between held poses. */
function glance() {
  window.clearTimeout(glanceTimer);
  glanceTimer = window.setTimeout(() => {
    if (watchPhase !== "watching") return;
    if (!reacting && mode === "still") breathe(WATCH_HOLD);
    glance();
  }, rand(7000, 12000));
}

async function startWatching() {
  const gen = ++watchGen;
  walking?.cancel();
  window.clearTimeout(reactTimer);
  const wasAsleep = asleep;
  asleep = false;
  watchPhase = "watching";
  const after = nap;
  nap = null;
  if (wasAsleep) {
    // Woken by the video: a hello before getting back to it.
    setState("welcome");
    bump(2200);
    await wait(1600);
    if (gen !== watchGen) return;
  }
  const g = await screenGeometry();
  if (!g || gen !== watchGen) return;
  if (!home) home = after?.home ?? homeSpot ?? { x: g.pos.x, y: g.pos.y };
  // Stay here: it watches from where it stands.
  seat = stay ? { x: g.pos.x, y: g.pos.y } : (after?.seat ?? { x: g.pos.x, y: g.bottomY });
  // Settle in the seat at the bottom edge (it usually sits there already).
  if (Math.abs(g.pos.y - seat.y) > 2 || Math.abs(g.pos.x - seat.x) > 8) {
    if (!mayWalk()) await setBoxPos(seat.x, seat.y).catch(() => {});
    else await walkTo(seat.x, { targetY: seat.y });
  }
  if (gen !== watchGen) return;
  watchLoop();
  await faceScreen();
}

type Reaction = { name: string; intensity: number; holdMs: number; bpm: number | null; again: boolean };

function react(r: Reaction) {
  if (watchPhase !== "watching" || hidden || walking || dragging) return;
  if ((calm || reduced) && BODY_ONLY.has(r.name)) return;
  if (r.again) {
    // Still going: hold the loop a little longer.
    if (reacting !== r.name) return;
    window.clearTimeout(reactTimer);
    reactTimer = window.setTimeout(watchLoop, r.holdMs);
    bump(Math.min(r.holdMs, 4000));
    return;
  }
  window.clearTimeout(reactTimer);
  window.clearTimeout(returnTimer);
  reacting = r.name;
  if (r.name === "dance" && r.bpm) el.tempo = Math.round(Math.min(180, Math.max(60, r.bpm)));
  el.play(r.name);
  const span = LOOPS.has(r.name) ? Math.max(1500, r.holdMs) : (ONE_SHOT[r.name] ?? 2000);
  bump(span + 300);
  reactTimer = window.setTimeout(watchLoop, span);
}

async function onPause() {
  const gen = ++watchGen;
  window.clearTimeout(reactTimer);
  reacting = null;
  asleep = false;
  watchPhase = "protest";
  setState("angry");
  bump(1600);
  if (!mayWalk()) return; // face only: stays put and stays cross
  await wait(1300);
  const g = await screenGeometry();
  if (!g || gen !== watchGen) return;
  await walkTo(g.centerX, { targetY: g.bottomY });
  if (gen !== watchGen) return;
  setState("protest");
  bump(1200);
}

async function backToSeat(gen: number) {
  if (!seat) return;
  const g = await screenGeometry();
  if (!g || gen !== watchGen) return;
  if (Math.abs(g.pos.x - seat.x) <= 8 && Math.abs(g.pos.y - seat.y) <= 8) return;
  if (mayWalk()) await walkTo(seat.x, { targetY: seat.y });
  else await setBoxPos(seat.x, seat.y).catch(() => {});
}

async function onResume() {
  const gen = ++watchGen;
  watchPhase = "watching";
  asleep = false;
  window.clearTimeout(reactTimer);
  window.clearTimeout(returnTimer);
  const glad = mayWalk() ? "cheer" : "love";
  el.play(glad);
  bump(2400);
  await wait(ONE_SHOT[glad] ?? 1800);
  if (gen !== watchGen) return;
  await backToSeat(gen);
  if (gen !== watchGen) return;
  watchLoop();
  await faceScreen();
}

async function onGiveUp() {
  const gen = ++watchGen;
  watchPhase = "asleep";
  window.clearTimeout(reactTimer);
  setState("bored");
  bump(1500);
  await wait(4500);
  if (gen !== watchGen) return;
  setState("yawn");
  bump(2800);
  await wait(ONE_SHOT.yawn);
  if (gen !== watchGen) return;
  goToSleep();
}

async function onWake() {
  const gen = ++watchGen;
  asleep = false;
  watchPhase = "watching";
  setState("welcome");
  bump(2600);
  await wait(1600);
  if (gen !== watchGen) return;
  await backToSeat(gen);
  if (gen !== watchGen) return;
  watchLoop();
  await faceScreen();
}

async function stopWatching() {
  const gen = ++watchGen;
  const napping = watchPhase === "asleep" && asleep;
  watchPhase = "off";
  reacting = null;
  window.clearTimeout(reactTimer);
  const back = home;
  if (napping) {
    // Let it nap where it fell asleep; it goes back when it wakes, or to its seat if a video
    // starts again.
    nap = { home, seat };
    home = null;
    seat = null;
    return;
  }
  home = null;
  seat = null;
  await turn(0);
  if (back && gen === watchGen) {
    const g = await screenGeometry();
    if (g && (Math.abs(g.pos.x - back.x) > 8 || Math.abs(g.pos.y - back.y) > 8)) {
      if (mayWalk()) await walkTo(back.x, { targetY: back.y });
      else await setBoxPos(back.x, back.y).catch(() => {});
    }
  }
  if (gen === watchGen) {
    setState("idle");
    bump(600);
  }
}

type WatchMsg =
  | { event: "start" | "pause" | "resume" | "giveUp" | "wake" | "stop"; title?: string; app?: string }
  | ({ event: "react" } & Reaction);

/** Watch events that arrived while the mascot was being fed; they play once it is done. */
let heldWatch: WatchMsg[] = [];

function onWatch(m: WatchMsg) {
  if (hidden && m.event !== "stop") return;
  if (feeding) {
    // Reactions to a scene are not worth keeping for later; the rest are.
    if (m.event !== "react") heldWatch.push(m);
    return;
  }
  switch (m.event) {
    case "start":
      return void startWatching();
    case "react":
      return react(m);
    case "pause":
      return void onPause();
    case "resume":
      return void onResume();
    case "giveUp":
      return void onGiveUp();
    case "wake":
      return void onWake();
    case "stop":
      return void stopWatching();
  }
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
  if (asleep || hidden || walking || reduced || dragging || feeding || focusing || quiet || watchPhase !== "off") return;
  // Somewhere else than where the user put it (a stroll was cut short): go back first.
  if (homeSpot && !stay) {
    void boxPos().then((p) => {
      if (homeSpot && Math.hypot(p.x - homeSpot.x, p.y - homeSpot.y) > 12 * dpr()) void goHome();
    });
  }
  const r = Math.random();
  if (calm) return doMove(r < 0.6 ? "look" : "wink", true);
  // A stroll is rare, and rarer still unless the user asked for "often".
  const stroll = stay || wander === "never" ? 0 : wander === "often" ? 0.26 : 0.08;
  if (r < stroll) void walk();
  else if (r < stroll + (1 - stroll) * 0.5) doMove("look", true);
  else if (r < stroll + (1 - stroll) * 0.85) doMove("wink", true);
  else doMove("wave", true);
}

// ---------- Looking at the cursor, wherever it is on the screen ----------

/** Past this far to the side (logical pixels) the body turns too, not just the head and eyes. */
const BODY_TURN_FROM = 320;
/** How far the body turns towards the cursor, at most (radians). */
const BODY_TURN_MAX = 0.5;
/** The cursor rested this long: face the user again. */
const LOOK_REST_MS = 3500;
let bodyTo = 0;
let lookRestTimer = 0;
/** Where the head points now (yaw, pitch, body), to tell a real change from a small one. */
let aim = [0, 0, 0];
/** The corner of the box on screen (physical pixels), kept so every cursor message need not ask. */
let boxAt: { x: number; y: number } | null = null;

/** No looking at the cursor until then (after waking, it says hello first). */
let followFrom = 0;
let followTimer = 0;
/** The last cursor position the app sent, kept while not following, to pick up from on resume. */
let lastCursor: { x: number; y: number } | null = null;

const mayFollow = () =>
  !asleep && !hidden && !feeding && !focusing && !walking && !dragging && !reduced && watchPhase === "off" &&
  el.state !== "sleep" && performance.now() >= followFrom;

/** Look at the cursor again in `ms`, from where it is then. */
function resumeFollow(ms: number) {
  followFrom = performance.now() + ms;
  window.clearTimeout(followTimer);
  followTimer = window.setTimeout(() => {
    if (lastCursor) onCursor(lastCursor);
  }, ms + 20);
}

/** Ease the body towards where it should face. Runs with each low-rate frame. */
function easeBody(dt: number) {
  const root = stage()?.mascot?.root;
  if (!root || walking || feeding || watchPhase !== "off") return;
  const d = bodyTo - root.rotation.y;
  if (Math.abs(d) < 0.002) return;
  root.rotation.y += d * (1 - Math.exp(-dt * 5));
}

/** Let go of the cursor and face the user. */
function lookAhead() {
  window.clearTimeout(lookRestTimer);
  bodyTo = 0;
  aim = [0, 0, 0];
  stage()?.setLookTarget?.(null);
}

/** The cursor moved to `c` (physical pixels, anywhere on the screen). */
function onCursor(c: { x: number; y: number }) {
  lastCursor = c;
  if (!boxAt) return void boxPos().then((p) => (boxAt = p));
  const size = boxSize();
  // Close to the box: the shape that takes the mouse has to follow the mascot's moves.
  const reach = 90 * dpr();
  const close = c.x > boxAt.x - reach && c.x < boxAt.x + size.width + reach && c.y > boxAt.y - reach && c.y < boxAt.y + size.height + reach;
  if (close && !cursorClose) hitSoon(0);
  cursorClose = close;
  if (!mayFollow()) return;
  const s = stage();
  if (!s?.setLookTarget || !s.camera || !s.mascot) return;
  // From the mascot's face to the cursor, in logical pixels.
  let dx = (c.x - (boxAt.x + size.width / 2)) / dpr();
  let dy = (c.y - (boxAt.y + size.height * 0.4)) / dpr();
  // On the mascot itself, as the app sees it (the drawn shape, not a box around the face).
  const over = overNow;
  // Calm mode: a glance with the eyes, no turning.
  if (calm) {
    const far = Math.hypot(dx, dy) || 1;
    const k = Math.min(1, 60 / far);
    dx *= k;
    dy *= k;
  }
  // Where the head would point. Far away it is as far round as it goes already, so the cursor
  // moving about over there changes nothing and nothing is drawn.
  const side = Math.abs(dx) - BODY_TURN_FROM;
  const body = over || calm || side <= 0 ? 0 : Math.sign(dx) * BODY_TURN_MAX * Math.min(1, side / 600);
  const yaw = over ? 0 : Math.max(-0.75, Math.min(0.75, Math.atan(dx / 260)));
  const pitch = over ? 0 : Math.max(-0.5, Math.min(0.5, Math.atan2(-dy / 260, Math.hypot(dx / 260, 1))));
  const change = Math.abs(yaw - aim[0]) + Math.abs(pitch - aim[1]) + Math.abs(body - aim[2]);
  window.clearTimeout(lookRestTimer);
  if (!over) {
    lookRestTimer = window.setTimeout(() => {
      if (!mayFollow()) return;
      lookAhead();
      followUntil = performance.now() + 1400;
      breathe(1400);
    }, LOOK_REST_MS);
  }
  if (change < 0.03) return;
  aim = [yaw, pitch, body];
  bodyTo = body;
  if (over) {
    // The pointer is on the mascot: it looks at you.
    s.setLookTarget(null);
  } else {
    // A point beside the camera: the head and eyes turn towards it as far as they go.
    const cam = s.camera.position;
    const k = Math.abs(cam.z || 4) / 260;
    const at = cam.clone().set(cam.x + dx * k, cam.y - dy * k, cam.z);
    s.setLookTarget(at);
    // The stage hands its look target to the mascot only on its own full rate frames. Here the
    // frames are stepped by hand at a low rate, so give it to the mascot directly, or the head
    // keeps looking where it looked the last time the stage ran at full speed.
    (s.mascot as unknown as { lookAt?: (p: unknown) => void }).lookAt?.(at);
  }
  // Draw at a low, steady rate while it turns, then hold still again.
  followUntil = performance.now() + 1400;
  breathe(1400);
}

// ---------- Pointer: drag to move, click for the actions circle, hover for a wave ----------

let down: { x: number; y: number } | null = null;
let dragging = false;

/** The mascot was pressed while its circle or a card was open: on release, everything closes. */
let downWhileOut = false;

el.addEventListener("pointerdown", (ev) => {
  const e = ev as PointerEvent;
  if (e.button !== 0) return;
  if (feeding) {
    downWhileOut = !!onMascot(e.clientX, e.clientY);
    return;
  }
  if (e.composedPath().some((n) => n instanceof HTMLAnchorElement)) return; // the badge is a link
  // Beside the mascot, inside its box: not a click on it. (On Windows such a click never gets
  // here, it goes to the app behind; this is for the moment between two looks, and for macOS.)
  if (!onMascot(e.clientX, e.clientY)) return;
  down = { x: e.screenX, y: e.screenY };
  dragging = false;
});

// The grab hand shows on the mascot only.
el.addEventListener("pointermove", (ev) => {
  const e = ev as PointerEvent;
  if (down || dragging || feeding) return;
  const cursor = onMascot(e.clientX, e.clientY) ? "" : "default";
  if (el.style.cursor !== cursor) el.style.cursor = cursor;
});

window.addEventListener("pointermove", (e) => {
  if (!down) return;
  if (Math.hypot(e.screenX - down.x, e.screenY - down.y) > 4) {
    down = null;
    dragging = true;
    walking?.cancel();
    lookAhead();
    // The app follows the drag and says when the mascot is let go (`pet:dropped`).
    void invoke("drag_started").catch(() => {});
    void win.startDragging().catch(() => (dragging = false));
  }
});

/** The user let go of the mascot here (corner of its box, physical pixels). */
function onDropped(p: { x: number; y: number }) {
  if (!dragging) return;
  dragging = false;
  boxAt = null;
  if (feeding) return;
  void settleDrop(p).then((fit) => {
    p = fit;
    // Dropped somewhere new while watching: that is the new seat. Else it is home from now on.
    if (watchPhase === "watching" && seat) seat = { x: p.x, y: p.y };
    else if (watchPhase === "off") setHome(p);
  });
}

/**
 * Dropped in a gap between screens, off an edge or over the taskbar: glide to the nearest place
 * where it stands wholly on one screen. Resolves to where it ends.
 */
async function settleDrop(dropped: { x: number; y: number }) {
  const areas = await screenAreas();
  if (!areas.length || fits(areas, dropped, BOX)) return dropped;
  const spot = nearestFit(areas, dropped, BOX);
  if (!spot) return dropped;
  const p = { x: spot.x, y: spot.y };
  await glideTo(p);
  return p;
}

window.addEventListener("pointerup", () => {
  if (downWhileOut) {
    downWhileOut = false;
    feed.closeAll();
    return;
  }
  // A press and release without moving is a click: it opens the actions circle.
  if (down && !dragging && !feeding) {
    if (asleep) {
      asleep = false;
      setState("idle");
      resumeFollow(600);
    }
    walking?.cancel();
    void invoke("feed_circle").catch(() => {});
  }
  down = null;
});

/** When the pointer last left the mascot, and whether this visit has had its wave. */
let leftAt = -Infinity;
let greeted = false;

/**
 * The pointer came onto the mascot (`over`) or went away. The app says so (`pet:over`): it
 * follows the cursor anywhere on the screen and knows the mascot's drawn shape. Pointer events
 * cannot tell: off the mascot the window lets the mouse through, and the page hears nothing.
 */
function onHover(over: boolean) {
  if (!over) {
    if (greeted) leftAt = performance.now();
    greeted = false;
    return;
  }
  // One wave for each visit, and not again until the pointer has been away for a moment.
  if (greeted || performance.now() - leftAt < 1500) return;
  if (down || dragging || feeding || focusing || hidden || reduced || walking || quiet || watchPhase !== "off") return;
  greeted = true;
  doMove("wave", calm);
}

// Right click: the mini player.
window.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  if (e.target === el && !onMascot(e.clientX, e.clientY)) return;
  lofi?.togglePlayer();
});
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

/** The mascot a switch is on its way to (see `swapTo`), so the settings that follow do not cut to it. */
let swappingTo: string | null | undefined = undefined;

/**
 * Switch to another mascot with a short hatch: the old one shrinks away into a little pop, the
 * new one grows out of it. Never a hard cut. With reduced motion, a quick fade.
 */
async function swapTo(id: string | null) {
  if (id === currentId || id === swappingTo) return;
  swappingTo = id;
  const soft = reduced || calm;
  await el
    .animate(
      soft ? [{ opacity: 1 }, { opacity: 0 }] : [{ transform: "scale(1)", opacity: 1 }, { transform: "scale(1.06, 0.94)", opacity: 1, offset: 0.35 }, { transform: "scale(0.55)", opacity: 0 }],
      { duration: soft ? 180 : 320, easing: "cubic-bezier(0.55, 0, 1, 0.45)", fill: "forwards" },
    )
    .finished.catch(() => {});
  if (swappingTo !== id) return; // another switch came after this one
  sound("shellPop", 0.35);
  const ready = new Promise<void>((resolve) => {
    const done = () => resolve();
    el.addEventListener("hatchling:ready", done, { once: true });
    el.addEventListener("hatchling:error", done, { once: true });
    window.setTimeout(done, 5000);
  });
  showMascot(id);
  await ready;
  if (swappingTo !== id) return;
  swappingTo = undefined;
  el.getAnimations().forEach((a) => a.cancel());
  const reveal = el.animate(
    soft ? [{ opacity: 0 }, { opacity: 1 }] : [{ transform: "scale(0.55)", opacity: 0 }, { transform: "scale(1.08)", opacity: 1, offset: 0.6 }, { transform: "scale(0.98)", offset: 0.82 }, { transform: "scale(1)", opacity: 1 }],
    { duration: soft ? 220 : 520, easing: "cubic-bezier(0.22, 1, 0.36, 1)" },
  );
  // The engine may measure the stage while the outgoing animation is scaled down.
  // Restore its full layout resolution after the reveal, including its render targets.
  void reveal.finished.then(() => {
    if (currentId === id && swappingTo === undefined) syncPixelRatio();
  }).catch(() => {});
  if (!soft) sound("sparkle", 0.3);
  bump(1600);
  for (const ms of [300, 900]) window.setTimeout(() => hit.refresh(), ms);
}

/** Pull the camera back a little so jumps and spins stay inside the small window. */
const ZOOM = 1.3;

// ---------- The badge ----------
// The engine (get-hatchling 0.6.1 and later) places the badge a few px under the feet it
// measured at rest, so the window does nothing more here.

// ---------- Sharp on every display ----------
// The engine reads devicePixelRatio once, when it makes the stage, and never again. If the
// window was made before Windows applied the display scale (at sign-in, on another monitor,
// after a scale change or a dock), the mascot was drawn at that old ratio for the whole
// session and stretched to fit: blurry. Follow the ratio instead, capped at 2 (at 125 % that is
// 225 by 225 drawn pixels for the 180 px stage: one drawn pixel per screen pixel).
const wantRatio = () => Math.min(2, Math.max(1, window.devicePixelRatio || 1));

function syncPixelRatio() {
  const s = stage();
  const r = s?.renderer;
  if (!s || !r || !s.resize) return;
  const want = wantRatio();
  const canvas = el.shadowRoot?.querySelector("canvas");
  const wrap = el.shadowRoot?.querySelector<HTMLElement>(".wrap");
  const width = wrap?.clientWidth ?? 0;
  const height = wrap?.clientHeight ?? 0;
  if (!canvas || !width || !height) return;
  const ratioChanged = Math.abs(r.getPixelRatio() - want) >= 0.001;
  const sizeChanged = Math.abs(canvas.width - width * want) > 1 ||
    Math.abs(canvas.height - height * want) > 1;
  if (!ratioChanged && !sizeChanged) return;
  if (ratioChanged) r.setPixelRatio(want);
  // Layout dimensions exclude CSS transforms from hatching and switching.
  s.resize(width, height);
  s.renderFrame();
  hitSoon(40);
}

function watchPixelRatio() {
  // A resolution query matches only the current ratio, so it fires once when the ratio changes.
  const q = matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
  q.addEventListener(
    "change",
    () => {
      syncPixelRatio();
      watchPixelRatio();
    },
    { once: true },
  );
}
watchPixelRatio();
window.addEventListener("resize", () => syncPixelRatio());

el.addEventListener("hatchling:ready", () => {
  syncPixelRatio();
  stage()?.setZoom?.(ZOOM);
  const id = el.getAttribute("mascot-id");
  if (id && el.recipe) {
    try {
      localStorage.setItem(cacheKey(id), JSON.stringify(el.recipe));
    } catch {
      /* storage full or unavailable: fine */
    }
  }
  if (watchPhase === "watching") watchLoop();
  if (focusing && !feeding) stage()?.mascot?.setExpression?.("focused");
  bump(2500);
  // The new mascot fades in and its badge settles under its feet: read its shape as it does.
  for (const ms of [300, 900, 1800]) window.setTimeout(() => hit.refresh(), ms);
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

el.addEventListener("hatchling:done", (e) => {
  bump(400);
  // A one-shot reaction ended: back to watching straight away.
  const state = (e as CustomEvent<{ state: string }>).detail?.state;
  if (watchPhase === "watching" && reacting && state === reacting && !LOOPS.has(state)) watchLoop();
});

// ---------- Messages from the app ----------

function applySettings(s: Settings, first = false) {
  const calmChanged = s.calm !== calm;
  const stayOn = s.stay && !stay;
  settings = s;
  calm = s.calm;
  stay = s.stay;
  wander = s.wander;
  screens = s.screens === "one" ? "one" : "all";
  if (s.home) homeSpot = { x: s.home[0], y: s.home[1] };
  if (stayOn) {
    // Stay here means here: where it stands now is home. Not while its circle or a file is
    // open, though: then it has stepped aside to make room, and it goes back home afterwards.
    walking?.cancel();
    if (!first && !feeding) void boxPos().then(setHome);
  }
  sfx.setMuted(!s.sound);
  // The "Made with Hatchling" tag, for the one account that may hide it (the app decides).
  if (document.documentElement.hasAttribute("data-hide-tag") !== s.hideTag) {
    document.documentElement.toggleAttribute("data-hide-tag", s.hideTag);
    hitSoon(60);
  }
  if (first) showMascot(s.mascotId);
  else if (s.mascotId !== currentId && s.mascotId !== swappingTo) void swapTo(s.mascotId);
  planner.setRing(s.focusRing);
  if (calmChanged && calm) walking?.cancel();
  if (first || calmChanged) scheduleLife();
}

matchMedia("(prefers-reduced-motion: reduce)").addEventListener("change", () => {
  reduced = prefersReducedMotion();
  if (reduced) walking?.cancel();
  bump(300);
});

// ---------- Feed me ----------

const feed = initFeed({
  el,
  win,
  stage,
  bump,
  sound,
  play: (name) => setState(name),
  flags: () => ({ calm, reduced, hidden }),
  boxPos,
  setBoxPos,
  setOffset,
  circle: () => ({
    pinned: settings?.circle ?? [],
    smart: settings?.circleSmart ?? false,
    uses: settings?.circleUses ?? {},
    stay,
    wander,
    watch: settings?.watch ?? false,
    music: lofi?.state().status === "playing",
  }),
  act(id) {
    if (id === "stay") void invoke("set_stay", { on: !stay }).catch(() => {});
    else if (id === "watch") void invoke("set_watch", { enabled: !settings?.watch }).catch(() => {});
    // The circle's Lofi opens the player (moods, next, volume), and starts the music if it is off.
    else if (id === "lofi") lofi?.openPlayer(true);
    // Clipboard helper: the clipboard is read now, because it was asked for.
    else if (id === "clipboard") void readClip().then((clip) => feed.showPanel((ui) => buildClipCard(clip, ui, sound)));
    else if (id === "screenshot") startShot(feed, sound);
    else if (id === "nap") goToSleep(true);
    else if (id === "walk") void walk(true);
    else doMove(id);
  },
  playerOpen: () => playerOpen,
  closePlayer: () => void invoke("lofi_player", { open: false }).catch(() => {}),
  focus: () => planner.focus(),
  focusDo: (what, minutes) => planner.focusDo(what, minutes),
  focusRing: () => planner.focusRing(),
  open: (what) => planner.open(what),
  mascot: () => ({ id: currentId, gundu: gunduPicture }),
  dev(word) {
    if (word === "remind" || word === "summary") planner.open(word);
    else if (word.startsWith("focus:")) planner.focusDo("start", Number(word.slice(6)) || 25);
    else if (word === "focus-stop") planner.focusDo("stop");
  },
  begin() {
    feeding = true;
    lookAhead();
    walking?.cancel();
    asleep = false;
    reacting = null;
    window.clearTimeout(reactTimer);
    window.clearTimeout(returnTimer);
  },
  end() {
    feeding = false;
    planner.free();
    setState(restState());
    bump(1200);
    scheduleLife();
    // A visit always ends at home. If something cut the hop back short, finish the trip now.
    void boxPos().then((p) => {
      if (homeSpot && !feeding && !walking && Math.hypot(p.x - homeSpot.x, p.y - homeSpot.y) > 12 * dpr()) void goHome(true);
    });
    // Catch up with the video: only the last word matters, apart from a start before it.
    const held = heldWatch;
    heldWatch = [];
    for (const m of held) onWatch(m);
  },
});

// ---------- Reminders, focus and today (src/planner) ----------

const planner = initPlanner({
  present: (o) => feed.present(o),
  close: () => feed.close(),
  busy: () => feed.busy(),
  hidden: () => hidden,
  sound,
  play: (name) => setState(name),
  wake() {
    if (!asleep) return;
    asleep = false;
    setState("idle");
    resumeFollow(900);
  },
  setFocusing(on) {
    focusing = on;
    if (on) {
      walking?.cancel();
      lookAhead();
    }
    // The face waits while a card is up: the card sets its own, and the end of it sets this again.
    if (!feeding) stage()?.mascot?.setExpression?.(on ? "focused" : "neutral");
    bump(600);
  },
  box: document.querySelector(".stage") as HTMLElement,
  music() {
    const st = lofi?.state();
    return { playing: st?.status === "playing", mood: st?.track?.mood ?? null };
  },
});

/**
 * Wait until the app says the gate is open: somebody on Lifetime is signed in. Until then this
 * page stays empty, and the app refuses every command it could send anyway (see access.rs).
 */
async function whenOpen() {
  let open!: () => void;
  const opened = new Promise<void>((resolve) => (open = resolve));
  const heard = (v: AccessView) => v.status === "open" && open();
  await listen<AccessView>("access:state", (e) => heard(e.payload));
  heard(await invoke<AccessView>("access_state"));
  await opened;
}

async function main() {
  await whenOpen();
  // Where the box sits inside the window (fixed on Windows; it changes with the stage elsewhere).
  const [ox, oy] = await invoke<[number, number]>("feed_stage", { mode: "box" });
  setOffset(ox, oy);
  applySettings(await getSettings(), true);
  lofi = startLofi({
    el,
    zoom: ZOOM,
    // Bobbing along in place is fine while only the music player is out with the mascot.
    free: () => !asleep && !hidden && !walking && !dragging && (!feeding || feed.held()) && watchPhase === "off",
    calm: () => calm,
    reduced: () => reduced,
    restFace: () => (focusing ? "focused" : "neutral"),
    asleep: () => asleep,
    watching: () => watchPhase !== "off",
    nudge: (ms) => bump(ms),
    move: (name) => doMove(name, true),
  });
  listenShots(feed, sound);
  startNotice({
    free: () => !asleep && !hidden && !walking && !dragging && !feeding && watchPhase === "off",
    calm: () => calm,
    reduced: () => reduced,
    move: (name) => doMove(name, true),
    face(name, ms) {
      const m = stage()?.mascot;
      m?.setExpression?.(name);
      bump(900);
      window.clearTimeout(noticeFace);
      noticeFace = window.setTimeout(() => {
        if (!feeding) stage()?.mascot?.setExpression?.("neutral");
        bump(600);
      }, ms);
    },
    setQuiet(on) {
      quiet = on;
      document.documentElement.toggleAttribute("data-quiet", on);
      if (on) walking?.cancel();
      // The shape that takes the mouse changes with the size.
      bump(900);
      hitSoon(760);
    },
    listenAlong: (ms) => lofi?.listenAlong(ms),
    activity: (mood) => void lofi?.setActivityMood(mood),
  });
  await listen<Settings>("pet:settings", (e) => applySettings(e.payload));
  await listen<{ mascotId: string | null }>("pet:mascot", (e) => {
    asleep = false;
    void swapTo(e.payload.mascotId);
  });
  await listen<string>("pet:move", (e) => doMove(e.payload));
  await listen<boolean>("lofi:player", (e) => {
    playerOpen = e.payload;
    feed.onPlayer(playerOpen);
  });
  playerOpen = await invoke<boolean>("lofi_player_open").catch(() => false);
  if (playerOpen) feed.onPlayer(true);
  await listen<{ x: number; y: number }>("pet:cursor", (e) => onCursor(e.payload));
  await listen<boolean>("pet:over", (e) => {
    overNow = e.payload;
    onHover(overNow);
    // Looking at the cursor changes when it comes onto the mascot: work it out again.
    if (lastCursor) onCursor(lastCursor);
  });
  await listen<WatchMsg>("pet:watch", (e) => onWatch(e.payload));
  await listen<boolean>("pet:visibility", (e) => {
    hidden = !e.payload;
    if (hidden) {
      dragging = false;
      walking?.cancel();
      feed.abandon();
      setMode("off");
    } else {
      bump(1500);
      void planner.shown();
    }
  });
  await listen<{ idle: boolean; near: boolean; moved: boolean }>("pet:presence", (e) => {
    const { idle, near, moved } = e.payload;
    if (idle !== userAway) {
      userAway = idle;
      // Asleep and nobody there: hold the frame. Back again: the Z letters drift on.
      if (asleep) breathe(userAway ? LOW_HOLD_ASLEEP : 0);
    }
    // Watching a film means no keyboard or mouse for a long time; that is not being away.
    // While watching along, only playback puts it to sleep or wakes it.
    if (watchPhase !== "off" || feeding) return;
    // A nap the user asked for ends only once the cursor has been away and comes back.
    if (asleep && !near) wakeArmed = true;
    if (asleep && near && moved && wakeArmed) return wake();
    if (idle && !asleep && !focusing) return goToSleep();
    if (near && !asleep) breathe(LOW_HOLD_AWAKE);
  });
  // The user dragged the mascot somewhere and let go: that spot is home from now on.
  await listen<{ x: number; y: number }>("pet:dropped", (e) => onDropped(e.payload));
  await win.onMoved(() => {
    boxAt = null;
  });
  // Screens come and go: bring the mascot back if it is left off them.
  window.setInterval(() => void keepOnScreen(), SCREEN_CHECK_MS);
  void keepOnScreen();
  // The very first start: where it stands is home.
  if (!homeSpot) void boxPos().then(setHome);
  await feed.listen();
  await planner.start();
}

void main();
