/**
 * Feed me: drop files on the mascot and it eats them.
 *
 * The story, start to end:
 *   notice   something is dragged across the screen: the mascot watches it come (Windows).
 *   mouth    the drag is over the mascot: it opens wide.
 *   eat      the files fly into its mouth: chomp, chew, gulp.
 *   ring     a fan of round buttons opens around it, one for each thing it can do with them.
 *            Arrow keys move, 1 to 8 pick, Enter runs, Esc goes back. Quick questions
 *            (which format, how small) are answered in the fan itself.
 *   work     the fan closes and it cooks, with a progress ring around it. Esc stops.
 *   card     it spits out a card: drag the card into any app, or show the file in its folder.
 *   cough    when something goes wrong it coughs the file back up and says why.
 *
 * The file work runs in Rust (src-tauri/src/feed). This file is only the show.
 *
 * Motion: the body moves with CSS transforms on the mascot element (squash and stretch, hops),
 * so it stays smooth whatever the 3D stage is doing; the face and eyes come from the mascot
 * itself. Reduced motion (the OS setting) keeps the faces and fades and drops the rest.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { currentMonitor, cursorPosition, type Window as TauriWindow } from "@tauri-apps/api/window";
import { icon } from "./feed-icons";
import { MOVES, PINNABLE, pinsFor, homeSlots } from "./circle";
import { closeSheet } from "./planner/pickers";
import { FOCUS_CHOICES, leftLabel, mascotChoices, parseMinutes, type FocusTimer, type SavedMascot } from "./planner/model";
import type { SfxName } from "./sfx/sfx";
import type { MascotEl, StageLike } from "./shared";
import { drawnIn } from "./thumb";

// ---------- What the Rust side sends (src-tauri/src/feed/mod.rs and jobs.rs) ----------

type Kind =
  | "pdf" | "image" | "svg" | "csv" | "json" | "markdown" | "zip" | "folder" | "video" | "audio" | "text"
  | "word" | "slides" | "sheet" | "html" | "yaml" | "xml" | "archive" | "other";
interface Item {
  path: string;
  name: string;
  kind: Kind;
  size: number;
}
type OptSpec =
  | { kind: "choice"; id: string; label: string; choices: { value: string; label: string }[]; default: string; list?: boolean }
  | { kind: "text"; id: string; label: string; placeholder: string; hint: string; secret?: boolean; optional?: boolean }
interface Action {
  id: string;
  label: string;
  hint: string;
  icon: string;
  options?: OptSpec[];
  primary: boolean;
}
interface Inspection {
  items: Item[];
  actions: Action[];
  summary: string;
}
interface Output {
  path: string;
  name: string;
  size: number;
  isDir: boolean;
  thumb?: string;
}
interface Report {
  title: string;
  rows: { label: string; detail: string; path?: string; fraction?: number; color?: string; copy?: string }[];
  footer: string;
}
interface Done {
  jobId: number;
  action: string;
  outputs: Output[];
  savedBytes?: number;
  savedPercent?: number;
  note?: string;
  text?: string;
  report?: Report;
  tookMs: number;
}
interface Failed {
  jobId: number;
  message: string;
  cancelled: boolean;
}
interface Progress {
  jobId: number;
  fraction: number;
  note: string;
}
type Source = "drop" | "sendto" | "shortcut" | "launch" | "picked";

export interface FeedHost {
  el: MascotEl;
  win: TauriWindow;
  stage(): StageLike | null;
  /** Keep the 3D stage at full frame rate for this long. */
  bump(ms: number): void;
  sound(name: SfxName, volume: number): void;
  play(state: string): void;
  flags(): { calm: boolean; reduced: boolean; hidden: boolean };
  /** The corner of the mascot's box on screen, in physical pixels. */
  boxPos(): Promise<{ x: number; y: number }>;
  setBoxPos(x: number, y: number): Promise<void>;
  /** Where the box sits inside the window, in logical pixels. */
  setOffset(x: number, y: number): void;
  /** What the actions circle shows: the pinned actions and the state of the switches. */
  circle(): CircleState;
  /** One of the mascot's own actions from the circle: wave, dance, nap, stay, lofi and so on. */
  act(id: string): void;
  /** A feed starts: the mascot's own life waits. */
  begin(): void;
  /** The feed is over. */
  end(): void;
  /** The music player window is open (it sits beside the mascot, see lofi.rs). */
  playerOpen(): boolean;
  closePlayer(): void;
  /** Focus coach: the timer as it stands, a step ("start", "pause", "resume", "skip", "stop"), and the ring. */
  focus(): FocusTimer;
  focusDo(what: string, minutes?: number): void;
  focusRing(): boolean;
  /** Open one of the cards pet.ts keeps: Remind me, or Today. */
  open(what: "remind" | "summary"): void;
  /** The mascot on the desktop now (null for Gundu), and a picture of Gundu for the switcher. */
  mascot(): { id: string | null; gundu: string };
  /** Dev builds: a word for pet.ts (see `dev`). */
  dev(word: string): void;
}

/** What kind of card is up, for what may take its place (see `busy`). */
export type CardKind = "result" | "form" | "alert" | "summary" | "focus";

export interface CircleState {
  /** The pinned actions, in order (seven at most). */
  pinned: string[];
  /** Put the most used pinned actions first. */
  smart: boolean;
  uses: Record<string, number>;
  stay: boolean;
  wander: "never" | "sometimes" | "often";
  watch: boolean;
  /** Lofi music is playing. */
  music: boolean;
}

/** A Mac: no colour pick and no PDF signing there yet (see `native::can_pick_colour`). */
const MAC = /Mac/i.test(navigator.platform || navigator.userAgent);
const WANDER_NAMES = { never: "Never", sometimes: "Now and then", often: "Often" } as const;

/** `held`: nothing of the circle is up, but the music player is open, so the mascot stays out. */
type Phase = "idle" | "eating" | "ring" | "working" | "card" | "note" | "held";

/** One round button (or pill) in the fan. */
interface RingItem {
  label: string;
  hint: string;
  icon?: string;
  pill?: boolean;
  /** A line in a short list above the mascot, for choices with long names. */
  row?: boolean;
  primary?: boolean;
  quiet?: boolean;
  /** A switch that is on. */
  on?: boolean;
  /** A row with a picture: the image, or null for a letter (`letter`). */
  thumb?: string | null;
  letter?: string;
  /** What the line under the mascot says for this one, if not its label and hint. */
  caption?: [string, string];
  /** A fixed place in the fan, in degrees from straight up (negative is left). */
  at?: number;
  run(): void;
}

// ---------- Sizes (logical pixels) ----------

/** How far the round buttons sit from the middle of the mascot: close for a few, further for many. */
const radiusFor = (n: number) => (n <= 6 ? 126 : n === 7 ? 148 : 166);
/** The fan opens upwards and never comes lower than this far round each side. */
const MAX_HALF_SPAN = 100;
/** The mouth, measured from the middle of the mascot's picture. */
const MOUTH = { x: 0, y: -4 };
/**
 * Nothing the mascot opens closes by itself: not after a while, and not when another app takes
 * the focus. The circle and the cards close when the mascot is clicked again (everything goes,
 * and the mascot goes home), with a card's own close button (that card only), or with Esc.
 */

const wait = (ms: number) => new Promise<void>((r) => window.setTimeout(r, ms));
const nextFrame = () => new Promise<void>((r) => requestAnimationFrame(() => r()));
const SPRING = "cubic-bezier(0.34, 1.56, 0.64, 1)";
const EASE = "cubic-bezier(0.22, 1, 0.36, 1)";

function h<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = ""): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

function humanSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} bytes`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`;
}

/** A long file name with its middle cut out, so the end (and the kind of file) still shows. */
function shortName(name: string, max = 21): string {
  if (name.length <= max) return name;
  const tail = Math.min(10, Math.floor(max / 3));
  return `${name.slice(0, max - tail - 1)}…${name.slice(-tail)}`;
}

/** The short tag on a flying file: PDF, JPG and so on. */
function tagOf(path: string): string {
  const name = path.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  if (dot <= 0 || dot === name.length - 1) return "";
  return name.slice(dot + 1, dot + 5).toUpperCase();
}

/** What the mascot says it is doing, for each action. */
const DOING: Record<string, string> = {
  "pdf.merge": "Merging",
  "pdf.merge_shrink": "Merging",
  "pdf.shrink": "Shrinking",
  "pdf.split": "Splitting",
  "pdf.pick": "Picking pages",
  "pdf.rotate": "Rotating",
  "pdf.images": "Drawing pages",
  "pdf.text": "Reading",
  "img.shrink": "Shrinking",
  "img.convert": "Converting",
  "img.resize": "Resizing",
  "img.strip": "Cleaning",
  "img.pdf": "Making a PDF",
  "img.text": "Reading",
  "folder.zip": "Zipping",
  "any.zip": "Zipping",
  "zip.unzip": "Unzipping",
  "folder.space": "Measuring",
  "folder.dupes": "Comparing",
  "any.checksum": "Working it out",
  "any.info": "Looking closely",
  "pdf.protect": "Locking",
  "pdf.unlock": "Unlocking",
  "pdf.watermark": "Marking",
  "pdf.numbers": "Numbering",
  "pdf.delete": "Taking pages out",
  "pdf.pictures": "Finding pictures",
  "pdf.txt": "Reading",
  "img.crop": "Cropping",
  "img.turn": "Turning",
  "img.cutout": "Cutting out",
  "img.social": "Fitting",
  "img.palette": "Finding colours",
  "svg.png": "Drawing",
  "csv.xlsx": "Filling cells",
  "csv.json": "Converting",
  "csv.clean": "Cleaning",
  "csv.stats": "Counting",
  "json.format": "Tidying",
  "json.check": "Checking",
  "json.csv": "Converting",
  "md.pdf": "Laying out",
  "md.html": "Writing",
  "vid.shrink": "Shrinking",
  "vid.mp4": "Converting",
  "vid.trim": "Trimming",
  "vid.gif": "Making a GIF",
  "vid.audio": "Taking the sound",
  "vid.grid": "Picking frames",
  "vid.info": "Looking closely",
  "aud.convert": "Converting",
  "aud.trim": "Trimming",
  "aud.info": "Listening",
  "make.qr": "Drawing",
  "make.password": "Rolling dice",
  "make.colour": "Point at a colour and hold still",
  "any.copy_path": "Copying",
};

export function initFeed(host: FeedHost) {
  const el = host.el;
  const layer = document.getElementById("feed") as HTMLDivElement;
  const under = document.getElementById("feed-under") as HTMLDivElement;

  let phase: Phase = "idle";
  /** Bumps with every feed, so the steps of an older one stop. */
  let session = 0;
  let active = false;
  let paths: string[] = [];
  let info: Inspection | null = null;
  /** Where the mascot stood before it hopped to make room. */
  let home: { x: number; y: number } | null = null;
  let draggingOut = false;

  const reduced = () => host.flags().reduced;
  const calm = () => host.flags().calm;

  // ---------- Where things are ----------

  /** The part of the element that holds the 3D picture (inside its shadow root). */
  const picture = () => (el.shadowRoot?.querySelector(".wrap") as HTMLElement | null) ?? el;

  /** The middle of the mascot in the window, in CSS pixels. */
  function middle() {
    const r = picture().getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  }

  /** Tell the layers where the middle is; everything in them is placed from there. */
  function place() {
    const m = middle();
    for (const l of [layer, under]) {
      l.style.setProperty("--cx", `${m.x}px`);
      l.style.setProperty("--cy", `${m.y}px`);
    }
    return m;
  }

  type Mode = "box" | "halo" | "parts" | "full";
  let stageMode: Mode = "box";

  /** Show more or less of the stage (see feeding.rs). `parts` are rectangles in the window. */
  async function setStage(mode: Mode, parts: number[][] = []) {
    stageMode = mode;
    try {
      const [ox, oy] = await invoke<[number, number]>("feed_stage", { mode, parts });
      host.setOffset(ox, oy);
    } catch {
      /* the window is going away */
    }
    place();
  }

  /** A rectangle around an element, with room for its shadow. */
  function rectOf(e: Element, pad = 18): number[] {
    const r = e.getBoundingClientRect();
    return [Math.floor(r.left - pad), Math.floor(r.top - pad), Math.ceil(r.width + pad * 2), Math.ceil(r.height + pad * 2)];
  }

  // ---------- The body: squash, stretch, hops ----------

  // The picture is moved with the separate scale, translate and rotate properties, so a squash,
  // a hop and a lean can run at the same time without one undoing another. The badge under the
  // mascot is outside the picture and stays still.
  let bodyLoop: Animation | null = null;

  /** A squash that holds its last frame (a mouth held open): the next squash takes over from it. */
  let held: Animation | null = null;

  function squash(frames: [number, number, number?][], ms: number, opts: KeyframeAnimationOptions = {}) {
    held?.cancel();
    held = null;
    if (reduced()) return null;
    const p = picture();
    p.style.transformOrigin = "50% 78%";
    const a = p.animate(
      frames.map(([sx, sy, offset]) => ({ scale: `${sx} ${sy}`, ...(offset === undefined ? {} : { offset }) })),
      { duration: ms, easing: "ease-out", ...opts },
    );
    if (opts.fill === "forwards") held = a;
    return a;
  }

  /** Let go of a held squash, easing back to rest. */
  function relax() {
    if (!held) return;
    squash([[0.97, 1.04], [1, 1]], 160);
  }

  /** Lift the mascot: `ys` are heights in pixels (up is positive), with where in time each falls. */
  function lift(ys: [number, number?][], ms: number, opts: KeyframeAnimationOptions = {}) {
    if (reduced()) return null;
    return picture().animate(
      ys.map(([y, offset]) => ({ translate: `0 ${-y}px`, ...(offset === undefined ? {} : { offset }) })),
      { duration: ms, easing: "ease-out", ...opts },
    );
  }

  /** Rock from side to side: `degs` are angles, with where in time each falls. */
  function rock(degs: [number, number?][], ms: number, opts: KeyframeAnimationOptions = {}) {
    if (reduced()) return null;
    const p = picture();
    p.style.transformOrigin = "50% 78%";
    return p.animate(
      degs.map(([d, offset]) => ({ rotate: `${d}deg`, ...(offset === undefined ? {} : { offset }) })),
      { duration: ms, easing: "ease-out", ...opts },
    );
  }

  function stopBodyLoop() {
    bodyLoop?.cancel();
    bodyLoop = null;
  }

  let lean: Animation | null = null;
  let leanNow = 0;
  /** Lean towards a point (dx from the middle): ready to catch. null stands straight again. */
  function reach(dx: number | null) {
    const to = dx === null ? 0 : Math.max(-8, Math.min(8, dx / 12));
    if (reduced() || Math.abs(to - leanNow) < 0.5) return;
    const from = leanNow;
    leanNow = to;
    lean?.cancel();
    lean = rock([[from], [to]], 220, { fill: "forwards", easing: EASE });
  }

  // ---------- The face and the eyes ----------

  function face(name: string) {
    const m = host.stage()?.mascot;
    m?.setExpression?.(name);
    host.bump(900);
  }

  /** Look at a point given from the middle of the mascot, in pixels; null looks ahead again. */
  function lookAt(dx: number | null, dy = 0) {
    const s = host.stage();
    if (!s?.setLookTarget) return;
    if (dx === null || !s.camera || !s.mascot) return s.setLookTarget(null);
    // A point beside the camera: far enough that the eyes turn without crossing.
    const cam = s.camera.position;
    const k = Math.abs(cam.z || 4) / 260;
    const t = cam.clone().set(cam.x + dx * k, cam.y - dy * k, cam.z);
    s.setLookTarget(t);
    // Straight to the mascot too: the stage passes it on only on its full rate frames.
    (s.mascot as unknown as { lookAt?: (p: unknown) => void }).lookAt?.(t);
    host.bump(600);
  }

  // ---------- Small things in the layers ----------

  /** A flying file: a sheet of paper with the kind written on it. */
  function chip(tag: string, extra = 0) {
    const c = h("div", "feed-chip");
    c.append(h("span", "feed-chip-fold"));
    if (tag) c.append(h("span", "feed-chip-tag", tag));
    if (extra > 0) c.append(h("span", "feed-chip-more", `+${extra}`));
    layer.append(c);
    return c;
  }

  let halo: HTMLDivElement | null = null;
  function showHalo(level: 0 | 1 | 2) {
    if (level === 0) {
      const old = halo;
      halo = null;
      if (old) {
        old.dataset.level = "0";
        window.setTimeout(() => old.remove(), 260);
      }
      return;
    }
    if (!halo) {
      halo = h("div", "feed-halo");
      halo.append(h("span", "feed-halo-ring"));
      under.append(halo);
      void halo.offsetWidth; // start the entrance from its first frame
    }
    halo.dataset.level = String(level);
  }

  let noteEl: HTMLDivElement | null = null;
  let noteTimer = 0;
  function hideNote() {
    window.clearTimeout(noteTimer);
    const old = noteEl;
    noteEl = null;
    if (old) {
      old.classList.add("out");
      window.setTimeout(() => old.remove(), 220);
    }
  }

  /** A short line in a speech bubble above the mascot. */
  function say(text: string, tone: "plain" | "sorry" = "plain") {
    hideNote();
    const n = h("div", `feed-note ${tone}`);
    n.setAttribute("role", "status");
    n.append(h("p", "", text));
    layer.append(n);
    noteEl = n;
    return n;
  }

  // ---------- Notice and mouth: a drag is coming ----------

  let noticing = false;
  let overMascot = false;

  /** Something is being dragged on screen (Windows): `at` is the cursor from the middle. */
  function onScreenDrag(at: { x: number; y: number } | null) {
    if (draggingOut || host.flags().hidden) return;
    const quiet = phase !== "idle"; // busy with a feed: no show, but a drop on the mascot still counts
    const near = at !== null && Math.hypot(at.x, at.y) < 520;
    if (quiet) return;
    if (!near) {
      if (noticing) endNotice();
      return;
    }
    if (!noticing) {
      noticing = true;
      host.begin();
      host.play("idle");
      face("awe");
      void setStage("halo");
      showHalo(1);
      if (!calm()) squash([[1, 1], [0.96, 1.06, 0.4], [1.02, 0.98, 0.75], [1, 1]], 420);
    }
    if (!overMascot && at) lookAt(at.x, at.y);
    host.bump(400);
  }

  function endNotice() {
    if (!noticing && !overMascot) return;
    noticing = false;
    overMascot = false;
    reach(null);
    showHalo(0);
    if (phase !== "idle") return;
    relax();
    lookAt(null);
    face("neutral");
    void setStage("box");
    host.end();
  }

  /** The drag is over the mascot itself. */
  function onDragOver(at: { x: number; y: number }) {
    if (draggingOut || phase === "working" || phase === "eating") return;
    if (!overMascot) {
      overMascot = true;
      if (phase === "idle") {
        if (!noticing) {
          noticing = true;
          host.begin();
          host.play("idle");
          if (stageMode === "box") void setStage("halo");
        }
        face("yawning");
        showHalo(2);
        host.sound("boop", 0.3);
        squash([[1, 1], [1.05, 0.94, 0.35], [0.95, 1.07, 0.7], [0.97, 1.04]], 360, { fill: "forwards" });
      }
    }
    if (phase === "idle") {
      reach(at.x);
      lookAt(at.x, at.y);
    }
  }

  function onDragLeave() {
    if (!overMascot) return;
    overMascot = false;
    reach(null);
    if (phase !== "idle") return;
    relax();
    // Still being dragged somewhere on screen: keep watching it. Otherwise it is over.
    if (screenDrag) {
      face("awe");
      showHalo(1);
    } else {
      window.setTimeout(() => {
        if (!overMascot && phase === "idle") endNotice();
      }, 350);
    }
  }

  let screenDrag = false;

  // ---------- Eat ----------

  /**
   * Feed the mascot. `from` is where the files were dropped, from the middle of the mascot;
   * without it they fall in from above.
   */
  async function feed(files: string[], source: Source, from?: { x: number; y: number }) {
    if (!files.length || host.flags().hidden) return;
    if (phase === "working" || phase === "eating") return void refuse();
    const mine = ++session;
    // Whatever was showing (a fan, a card, a note) makes way.
    clearRing(true);
    closeCard(true);
    hideNote();
    window.clearTimeout(ringTimer);
    if (!active) {
      if (!noticing) host.begin();
      active = true;
    }
    noticing = false;
    overMascot = false;
    paths = files;
    info = null;
    phase = "eating";
    host.play("idle");
    await setStage("full");
    if (mine !== session) return;

    // Called over by the shortcut: hop to the cursor, so the fan opens where the user is looking.
    if (source === "shortcut") await hopToCursor();
    if (mine !== session) return;

    const inspecting = invoke<Inspection>("feed_inspect", { paths: files });
    await eat(files, from, mine);
    if (mine !== session) return;
    try {
      info = await inspecting;
    } catch {
      info = null;
    }
    if (mine !== session) return;
    if (!info || !info.actions.length) return void cough("I do not know what to do with that.", mine);
    await makeRoom(ringNeed());
    if (mine !== session) return;
    openMain(0);
  }

  async function eat(files: string[], from: { x: number; y: number } | undefined, mine: number) {
    const m = place();
    reach(null);
    showHalo(0);
    face("yawning");
    const start = from ?? { x: 0, y: -170 };
    lookAt(start.x, start.y);
    host.bump(2500);
    const shown = Math.min(files.length, 3);
    if (reduced()) {
      const c = chip(tagOf(files[0]), files.length - 1);
      c.style.left = `${m.x + MOUTH.x}px`;
      c.style.top = `${m.y - 70}px`;
      await c.animate([{ opacity: 0 }, { opacity: 1, offset: 0.3 }, { opacity: 0 }], { duration: 500 }).finished.catch(() => {});
      c.remove();
      host.sound("chomp", 0.5);
      face("happy");
      await wait(350);
      lookAt(null);
      return;
    }
    // Wide open while the first file is on its way.
    squash([[0.97, 1.04], [0.94, 1.08]], 180, { fill: "forwards" });
    for (let i = 0; i < shown; i++) {
      if (mine !== session) return;
      const c = chip(tagOf(files[i]), i === shown - 1 ? files.length - shown : 0);
      // Fan the starts out a little so several files do not fly as one.
      const sx = start.x + (i - (shown - 1) / 2) * 26;
      const sy = start.y - Math.abs(i - (shown - 1) / 2) * 10;
      c.style.left = `${m.x}px`;
      c.style.top = `${m.y}px`;
      const flight = c.animate(
        [
          { transform: `translate(${sx}px, ${sy}px) rotate(${(i - 1) * 9}deg) scale(1)`, opacity: 0 },
          { opacity: 1, offset: 0.18 },
          { transform: `translate(${(sx + MOUTH.x) / 2}px, ${Math.min(sy, MOUTH.y) - 26}px) rotate(${(i - 1) * -6}deg) scale(0.8)`, offset: 0.6, easing: "ease-in" },
          { transform: `translate(${MOUTH.x}px, ${MOUTH.y}px) rotate(0deg) scale(0.16)`, opacity: 1 },
        ],
        { duration: 330, easing: "ease-out", fill: "forwards" },
      );
      await flight.finished.catch(() => {});
      c.remove();
      // Chomp: the mouth shuts on it.
      face(i === shown - 1 ? "happy" : "yawning");
      host.sound(i === 0 ? "chomp" : "chew", i === 0 ? 0.55 : 0.4);
      squash([[0.94, 1.08], [1.17, 0.8, 0.3], [0.93, 1.09, 0.62], [1.03, 0.97, 0.82], [1, 1]], 340);
      await wait(i === shown - 1 ? 300 : 150);
    }
    if (mine !== session) return;
    lookAt(null);
    // Chew, chew, gulp.
    if (!calm()) {
      for (let i = 0; i < 2; i++) {
        host.sound("chew", 0.32);
        squash([[1, 1], [1.07, 0.93, 0.45], [1, 1]], 170);
        await wait(175);
      }
    }
    host.sound("gulp", 0.45);
    squash([[1, 1], [0.94, 1.09, 0.35], [1.04, 0.96, 0.7], [1, 1]], 300);
    await wait(260);
    face("neutral");
  }

  // ---------- Called with nothing to eat ----------

  /**
   * The shortcut was pressed with no files selected (or the app was started again): come over,
   * wave, and offer the everyday things. `copied` is how many files are on the clipboard.
   */
  async function call(copied: number, here = false) {
    if (host.flags().hidden) return;
    // A click on the mascot while anything of it is open puts everything away.
    if (here && (phase !== "idle" || host.playerOpen())) return void closeAll();
    if (phase === "working" || phase === "eating") return void refuse();
    const mine = ++session;
    clearRing(true);
    closeCard(true);
    hideNote();
    window.clearTimeout(ringTimer);
    if (!active) {
      if (!noticing) host.begin();
      active = true;
    }
    noticing = false;
    overMascot = false;
    paths = [];
    info = null;
    phase = "eating"; // busy while it comes over
    await setStage("full");
    if (mine !== session) return;
    // Called with the shortcut it comes over to the cursor; clicked, it stays where it stands.
    if (!here) await hopToCursor();
    if (mine !== session) return;
    const monitor = await currentMonitor().catch(() => null);
    if (mine !== session) return;
    const height = monitor ? monitor.workArea.size.height / monitor.scaleFactor : 580;
    compactHome = height < 468;
    listHeight = Math.min(300, Math.max(96, height - 292));
    await makeRoom({ ...ringNeed(), t: compactHome ? -228 : -300 });
    if (mine !== session) return;
    place();
    face("happy");
    if (here) {
      host.sound("boop", 0.25);
      host.bump(900);
    } else {
      host.play("wave");
      host.sound("boop", 0.3);
      host.bump(1600);
      await wait(reduced() ? 0 : 520);
      if (mine !== session) return;
    }
    openCircle(copied, here ? "What shall we do?" : "You called?");
  }

  // ---------- The actions circle ----------

  /** Where Back from the first question of an action goes, when it is not the fan of a feed. */
  let homeFan: (() => void) | null = null;
  let made: Action[] | null = null;

  /** Every action the circle knows, as it stands right now. */
  function circleItems(copied: number, reopen: () => void): Record<string, RingItem> {
    const c = host.circle();
    const counted = (id: string, run: () => void) => () => {
      // Counted on this computer only, for "Put my most used actions first".
      void invoke("count_action", { id }).catch(() => {});
      run();
    };
    // Feeding takes over from the fan by itself; everything else sends the mascot home first.
    const ask = (what: string, keep = false) => () => {
      if (!keep) void finish();
      void invoke("feed_call_action", { action: what }).catch(() => {});
    };
    // The mascot's own moves wait until the fan is put away.
    const act = (id: string) => () => void finish().then(() => host.act(id));
    const nothingCopied = () => {
      host.sound("error", 0.25);
      setCaption("Paste", "Nothing to paste", "Copy a file first, then ask me again");
    };
    const all: Record<string, RingItem> = {
      stay: { label: "Stay here", hint: c.stay ? "On. I stay where you put me" : "Off. I may take a short stroll and come back", icon: "pin", on: c.stay, run: act("stay") },
      files: { label: "Pick files", hint: "Pick files to feed me", icon: "file", run: ask("files") },
      folder: { label: "Pick folder", hint: "Pick a folder to feed me", icon: "folder", run: ask("folder") },
      paste: { label: "Paste", hint: copied === 0 ? "Copy a file first, then I can eat it" : copied === 1 ? "Feed me the file you copied" : `Feed me the ${copied} files you copied`, icon: "copy", run: copied > 0 ? ask("clipboard", true) : nothingCopied },
      // Both open the player, where the moods, the next track, the volume and Sing along are.
      lofi: c.music
        ? { label: "Music player", hint: "Playing. Moods, tracks and volume", icon: "music", run: openMusic }
        : { label: "Play music", hint: "Music for your mood, made on this computer", icon: "music", run: openMusic },
      make: { label: "Make", hint: MAC ? "A QR code or a password" : "A QR code, a password or a colour", icon: "make", run: () => void openMake(reopen) },
      remind: { label: "Remind me", hint: "I remind you at the time you pick", icon: "bell", run: () => host.open("remind") },
      focus: focusItem(reopen),
      summary: { label: "Today", hint: "What we did today", icon: "sun", run: () => host.open("summary") },
      workbench: { label: "Workbench", hint: MAC ? "Frame a screenshot, edit a photo" : "Sign a PDF, frame a screenshot, edit a photo", icon: "bench", run: () => void openBench("frame") },
      clipboard: { label: "Clipboard", hint: "Tidy the text you copied", icon: "clipboard", run: () => host.act("clipboard") },
      screenshot: { label: "Screenshot", hint: "Pick an area of the screen", icon: "camera", run: act("screenshot") },
      wave: { label: "Wave", hint: "Say hello", icon: "wave", run: act("wave") },
      dance: { label: "Dance", hint: "A little dance", icon: "dance", run: act("dance") },
      nap: { label: "Nap", hint: "Sleep until you come back", icon: "moon", run: act("nap") },
      walk: { label: "Walk", hint: "A few steps out and back again", icon: "walk", run: act("walk") },
      watch: { label: "Watch with me", hint: c.watch ? "On. I react to what you watch" : "Off. Turn it on and I watch along", icon: "watch", on: c.watch, run: act("watch") },
      wander: { label: "Wander", hint: `${WANDER_NAMES[c.wander]}. How often I stroll by myself`, icon: "compass", run: () => openWander(reopen) },
      mascot: { label: "Switch mascot", hint: "Pick one of your mascots", icon: "swap", run: () => void openSwitcher(reopen) },
      settings: { label: "Settings", hint: "Change your mascot and how it works", icon: "settings", run: ask("settings") },
      hide: { label: "Hide", hint: "Go away for an hour", icon: "hide", quiet: true, run: ask("hide") },
    };
    for (const id of Object.keys(all)) all[id].run = counted(id, all[id].run);
    return all;
  }

  /**
   * The circle's music: the circle goes, the mascot stays where it is, and the player opens
   * beside it (and the music starts if it is off). The mascot stays out until the player closes.
   */
  function openMusic() {
    session++;
    clearRing();
    phase = "held";
    face("happy");
    void setStage("box");
    host.act("lofi");
    // Should the player not come up after all, do not keep the mascot out for nothing.
    const mine = session;
    window.setTimeout(() => {
      if (mine === session && phase === "held" && !host.playerOpen()) void finish();
    }, 4000);
  }

  /** The music player opened or closed. */
  function onPlayer(open: boolean) {
    if (open) {
      // Opened some other way (right click, the tray): the mascot stays out with it.
      if (phase !== "idle") return;
      session++;
      if (!active) {
        host.begin();
        active = true;
      }
      phase = "held";
      return;
    }
    // Closed: if nothing else is up, the mascot goes home.
    if (phase === "held") void finish();
  }

  /** The mascot was clicked while things were open: close them all and go home. */
  function closeAll() {
    if (host.playerOpen()) host.closePlayer();
    if (phase === "working") return cancel();
    if ((phase === "ring" || phase === "eating") && paths.length) return giveBack();
    void finish(true);
  }

  let compactHome = false;
  let listHeight = 300;

  /** The circle: the pinned actions around the mascot, and "..." for everything else. */
  function openCircle(copied: number, top: string) {
    const c = host.circle();
    const reopen = () => openCircle(copied, top);
    const all = circleItems(copied, reopen);
    let pinned = pinsFor(c.pinned);
    // Most used first, when asked for. Equal counts keep the order that was chosen.
    if (c.smart) pinned = pinned.map((id, i) => ({ id, i })).sort((a, b) => (c.uses[b.id] ?? 0) - (c.uses[a.id] ?? 0) || a.i - b.i).map((p) => p.id);
    if (compactHome) pinned = pinned.slice(0, 3);
    const rest = PINNABLE.filter(id => !pinned.includes(id));
    const list: RingItem[] = pinned.map((id) => all[id]);
    const actions = () => {
      const moves = circleItems(copied, actions);
      const choices = MOVES.map(id => moves[id]);
      choices.push({ label: "Back", hint: "Back to the circle", icon: "back", quiet: true, run: reopen });
      showRing(choices, "Actions", reopen);
    };
    list.push({ label: "Actions", hint: "Wave, dance, nap, walk or set wandering", icon: "wave", run: actions });
    const more = () => {
      const other = circleItems(copied, more);
      const rows = rest.map(id => other[id]);
      rows.push({ label: "Desktop updates", hint: "Check for updates in Settings", run: () => {
        void finish();
        void invoke("feed_call_action", { action: "updates" }).catch(() => {});
      } });
      openRest(rows, "More", reopen);
    };
    list.push({ label: "More", hint: "More tools, settings and updates", icon: "more", quiet: true, run: more });
    homeFan = reopen;
    showRing(list, top, giveBack, 0, true);
  }

  /** The list behind "...": every action that is not pinned, by name. */
  function openRest(rest: RingItem[], top: string, back: () => void) {
    const state = (i: RingItem) => (i.on === undefined ? i.label : `${i.label}: ${i.on ? "on" : "off"}`);
    const list: RingItem[] = rest.map((i) => ({ ...i, label: state(i), row: true, quiet: false, caption: [i.label, i.hint] }));
    list.push({ label: "Back", hint: "Back to the circle", icon: "back", quiet: true, at: -78, run: back });
    const mine = session;
    void makeRoom({ ...ringNeed(), t: -(126 + Math.min(listHeight, rest.length * 34 + 12)) }).then(() => {
      if (mine !== session) return;
      place();
      showRing(list, top, back);
    });
  }

  /** How often the mascot strolls by itself. */
  function openWander(back: () => void) {
    const now = host.circle().wander;
    const list: RingItem[] = (["never", "sometimes", "often"] as const).map((level) => ({
      label: WANDER_NAMES[level],
      hint: "Wander",
      pill: true,
      primary: level === now,
      caption: ["Wander", level === "never" ? "I stay where you put me" : level === "sometimes" ? "A short stroll now and then, and back" : "A short stroll more often, and back"],
      run: () => {
        void invoke("set_wander", { level }).catch(() => {});
        void finish();
      },
    }));
    list.push({ label: "Back", hint: "Back to Actions", icon: "back", quiet: true, run: back });
    showRing(list, "Wander", back, ["never", "sometimes", "often"].indexOf(now));
  }

  /** Make: small things made from a few words, with no file fed. */
  async function openMake(back: () => void) {
    const mine = session;
    made ??= await invoke<Action[]>("feed_make_actions").catch(() => null);
    if (mine !== session || !made) return;
    const reopen = () => void openMake(back);
    const list: RingItem[] = made.map((a) => ({
      label: a.label,
      hint: a.hint,
      icon: a.icon,
      run: () => {
        homeFan = reopen;
        pick(a, 0, {});
      },
    }));
    list.push({ label: "Back", hint: "Back to the circle", icon: "back", quiet: true, run: back });
    showRing(list, "Make", back);
  }

  // ---------- Focus ----------

  /** The circle's Focus: a switch that is on while a session or a break runs. */
  function focusItem(reopen: () => void): RingItem {
    const t = host.focus();
    if (t.phase === "idle") return { label: "Focus", hint: "A quiet session with a timer", icon: "focus", run: () => openFocus(reopen) };
    const what = t.phase === "focus" ? "Focusing" : "On a break";
    return { label: "Focus", hint: `${what}. ${leftLabel(t, Date.now())}`, icon: "focus", on: true, run: () => openFocus(reopen) };
  }

  /** How long to focus, or what to do with the session that runs. */
  function openFocus(back: () => void) {
    const t = host.focus();
    const backItem: RingItem = { label: "Back", hint: "Back to the circle", icon: "back", quiet: true, run: back };
    const step = (what: string) => () => {
      host.focusDo(what);
      void finish();
    };
    if (t.phase === "idle") {
      const reopen = () => openFocus(back);
      const list: RingItem[] = FOCUS_CHOICES.map((m) => ({
        label: `${m} min`,
        hint: "Focus",
        pill: true,
        primary: m === FOCUS_CHOICES[0],
        caption: ["Focus", `${m} minutes, then a short break`] as [string, string],
        run: () => {
          host.focusDo("start", m);
          void finish();
        },
      }));
      list.push({
        label: "Rounds",
        hint: "Focus",
        pill: true,
        caption: ["Focus", "Rounds of focus with short breaks and a long one. Set the numbers in Settings"],
        run: () => {
          host.focusDo("rounds");
          void finish();
        },
      });
      list.push({
        label: "Custom",
        hint: "Focus",
        pill: true,
        caption: ["Focus", "Pick your own length"],
        run: () =>
          showField({
            top: "Focus",
            label: "Minutes",
            hint: "From 1 to 180",
            placeholder: "Minutes, like 40",
            back: reopen,
            submit(value) {
              const m = parseMinutes(value);
              if (m === null) return false;
              host.focusDo("start", m);
              void finish();
              return true;
            },
          }),
      });
      list.push(backItem);
      return showRing(list, "Focus", back, 0);
    }
    const paused = t.pausedLeft !== null;
    const inBreak = t.phase === "break";
    const inRounds = (t.rounds ?? 0) > 0;
    const ring = host.focusRing();
    const list: RingItem[] = [
      paused
        ? { label: "Resume", hint: inBreak ? "Carry on with the break" : "Carry on focusing", icon: "play", primary: true, run: step("resume") }
        : { label: "Pause", hint: "Stop the clock for now", icon: "pause", run: step("pause") },
      { label: inRounds && inBreak ? "Skip break" : "Skip", hint: inBreak ? (inRounds ? "End the break now and start the next round" : "End the break now") : "End this session now and take the break", icon: "skip", run: step("skip") },
      { label: inRounds ? "End rounds" : "Stop", hint: inRounds ? "End the rounds. The time so far still counts" : inBreak ? "End the break" : "End the session. The time so far still counts", icon: "stop", run: step("stop") },
      {
        label: ring ? "Hide ring" : "Show ring",
        hint: ring ? "Hide the small timer beside me" : "Show the small timer beside me",
        icon: "ring",
        run: () => {
          void invoke("set_planner", { focusRing: !ring }).catch(() => {});
          void finish();
        },
      },
      backItem,
    ];
    showRing(list, `${inBreak ? "Break" : "Focus"} · ${leftLabel(t, Date.now())}`, back, 0);
  }

  // ---------- Switch mascot ----------

  /** The account's mascots, Gundu first, as a list with pictures. */
  async function openSwitcher(back: () => void) {
    const mine = session;
    const saved = await invoke<SavedMascot[]>("access_saved").catch(() => [] as SavedMascot[]);
    if (mine !== session) return;
    let shown = "";
    const draw = (list: SavedMascot[], note: string) => {
      const key = JSON.stringify(list.map((m) => [m.id, m.name, Boolean(m.thumbnail)]));
      if (key === shown) return;
      shown = key;
      const { id: current, gundu } = host.mascot();
      const choices = mascotChoices(list, current, gundu);
      const items: RingItem[] = choices.map((c) => ({
        label: c.name,
        hint: c.current ? "On your desktop now" : `Switch to ${c.name}`,
        row: true,
        thumb: c.thumbnail,
        letter: c.name.trim().charAt(0).toUpperCase() || "M",
        primary: c.current,
        caption: ["Switch mascot", c.current ? `${c.name} is on your desktop` : note || `Switch to ${c.name}`] as [string, string],
        run: () => {
          if (!c.current) void invoke("set_mascot", { id: c.id }).catch(() => {});
          void finish();
        },
      }));
      items.push({ label: "Back", hint: "Back to the circle", icon: "back", quiet: true, at: -78, run: back });
      const at = Math.max(0, choices.findIndex((c) => c.current));
      void makeRoom({ ...ringNeed(), t: -(150 + Math.min(choices.length, 8) * 42) }).then(() => {
        if (mine !== session) return;
        place();
        showRing(items, "Switch mascot", back, at);
      });
    };
    draw(saved, saved.length ? "" : "Mascots you save on get-hatchling.com show up here");
    // Fresh names and pictures from the site. The list is drawn again only if they changed.
    const fresh = await invoke<SavedMascot[]>("access_mascots").catch(() => null);
    if (fresh && mine === session && phase === "ring" && ringEl?.dataset.page === "switch") draw(fresh, fresh.length ? "" : "Mascots you save on get-hatchling.com show up here");
  }

  // ---------- A short typed answer in the fan ----------

  /** A field at the top of the fan. `submit` returns false when the answer will not do. */
  function showField(o: { top: string; label: string; hint: string; placeholder: string; back: () => void; secret?: boolean; optional?: boolean; submit(value: string): boolean | void }) {
    const backItem: RingItem = { label: "Back", hint: "Pick something else", icon: "back", quiet: true, at: -62, run: o.back };
    showRing([backItem], o.top, o.back);
    const field = h("form", "feed-field");
    const input = h("input");
    input.type = o.secret ? "password" : "text";
    input.placeholder = o.placeholder;
    input.setAttribute("aria-label", o.label);
    input.autocomplete = o.secret ? "new-password" : "off";
    input.spellcheck = false;
    field.append(input);
    if (o.secret) {
      // Show or hide what was typed.
      const eye = h("button", "feed-eye");
      eye.type = "button";
      eye.setAttribute("aria-label", "Show what I typed");
      eye.append(icon("eye", 16));
      eye.addEventListener("click", () => {
        const show = input.type === "password";
        input.type = show ? "text" : "password";
        eye.replaceChildren(icon(show ? "eyeoff" : "eye", 16));
        eye.setAttribute("aria-label", show ? "Hide what I typed" : "Show what I typed");
        input.focus();
      });
      field.append(eye);
    }
    const go = h("button", "feed-go");
    go.type = "submit";
    go.setAttribute("aria-label", "Go");
    go.append(icon("go", 18));
    field.append(go);
    const nope = () =>
      void field.animate([{ transform: "translate(-50%, -50%)" }, { transform: "translate(calc(-50% - 5px), -50%)" }, { transform: "translate(calc(-50% + 5px), -50%)" }, { transform: "translate(-50%, -50%)" }], { duration: 220 });
    field.addEventListener("submit", (e) => {
      e.preventDefault();
      // A password is used just as it was typed.
      const value = o.secret ? input.value : input.value.trim();
      if (!value && !o.optional) return nope();
      if (o.submit(value) === false) {
        host.sound("error", 0.2);
        setCaption(o.top, o.label, `${o.hint}. Enter to go`);
        return nope();
      }
      host.sound("pop", 0.35);
      // What was typed leaves the page with the field.
      input.value = "";
    });
    input.addEventListener("input", () => {
      if (stageMode === "parts" && phase === "ring") void setStage("parts", ringParts());
    });
    ringEl?.append(field);
    inputEl = input;
    setCaption(o.top, o.label, `${o.hint}. Enter to go`);
    window.setTimeout(() => input.focus(), 60);
  }

  /** It is still busy with the last thing. */
  function refuse() {
    host.sound("error", 0.25);
    rock([[0], [-6, 0.25], [6, 0.6], [0]], 380);
  }

  // ---------- Making room ----------

  /** Room the fan and the line under the mascot need, from the middle of the mascot. */
  function ringNeed() {
    const m = middle();
    const box = el.parentElement!.getBoundingClientRect();
    return { l: -222, t: -206, r: 222, b: box.bottom - m.y + 42 };
  }

  /** Hop so that `need` (from the middle of the mascot) fits on the screen. */
  async function makeRoom(need: { l: number; t: number; r: number; b: number }) {
    if (returning) await returning;
    const mon = await currentMonitor().catch(() => null);
    if (!mon) return;
    const f = mon.scaleFactor;
    const wa = mon.workArea;
    const box = await host.boxPos();
    const m = middle();
    const boxEl = el.parentElement!.getBoundingClientRect();
    // The middle of the mascot on screen, in physical pixels.
    const cx = box.x + (m.x - boxEl.left) * f;
    const cy = box.y + (m.y - boxEl.top) * f;
    let dx = 0;
    let dy = 0;
    if (cx + need.l * f < wa.position.x) dx = wa.position.x - (cx + need.l * f);
    else if (cx + need.r * f > wa.position.x + wa.size.width) dx = wa.position.x + wa.size.width - (cx + need.r * f);
    if (cy + need.t * f < wa.position.y) dy = wa.position.y - (cy + need.t * f);
    else if (cy + need.b * f > wa.position.y + wa.size.height) dy = wa.position.y + wa.size.height - (cy + need.b * f);
    if (Math.abs(dx) + Math.abs(dy) < 2) return;
    if (!home) home = box;
    await hopTo(Math.round(box.x + dx), Math.round(box.y + dy));
  }

  /** Move the mascot's box to (x, y) on screen with a hop. */
  async function hopTo(x: number, y: number, ms = 380) {
    const from = await host.boxPos();
    if (reduced()) return void (await host.setBoxPos(x, y).catch(() => {}));
    const far = Math.hypot(x - from.x, y - from.y);
    const span = Math.min(700, ms + far * 0.25);
    host.sound("whoosh", 0.14);
    host.bump(span + 300);
    lift([[0], [24, 0.45], [0]], span, { easing: "ease-in-out" });
    squash([[1, 1], [0.94, 1.08, 0.3], [0.96, 1.06, 0.7], [1.12, 0.86, 0.9], [1, 1]], span + 140);
    let pending = false;
    await new Promise<void>((resolve) => {
      const t0 = performance.now();
      const step = () => {
        const t = Math.min(1, (performance.now() - t0) / span);
        const e = t < 0.5 ? 2 * t * t : 1 - Math.pow(-2 * t + 2, 2) / 2;
        if (!pending) {
          pending = true;
          void host.setBoxPos(Math.round(from.x + (x - from.x) * e), Math.round(from.y + (y - from.y) * e)).finally(() => (pending = false));
        }
        if (t < 1) requestAnimationFrame(step);
        else resolve();
      };
      requestAnimationFrame(step);
    });
    await host.setBoxPos(x, y).catch(() => {});
  }

  /** The shortcut was pressed somewhere else on the screen: go there. */
  async function hopToCursor() {
    try {
      if (returning) await returning;
      const [cur, mon, box] = await Promise.all([cursorPosition(), currentMonitor(), host.boxPos()]);
      const f = mon?.scaleFactor ?? 1;
      const m = middle();
      const boxEl = el.parentElement!.getBoundingClientRect();
      const cx = box.x + (m.x - boxEl.left) * f;
      const cy = box.y + (m.y - boxEl.top) * f;
      // Already close: stay.
      if (Math.hypot(cur.x - cx, cur.y - cy) < 320 * f) return;
      if (!home) home = box;
      await hopTo(Math.round(box.x + (cur.x - cx)), Math.round(box.y + (cur.y - cy)), 460);
    } catch {
      /* stay where it is */
    }
  }

  /** The hop home that is under way. A new visit waits for it, or it would take a spot in mid air for home. */
  let returning: Promise<void> | null = null;

  async function goHome() {
    const back = home;
    home = null;
    if (!back) return;
    const trip = (async () => {
      const now = await host.boxPos();
      if (Math.abs(now.x - back.x) + Math.abs(now.y - back.y) < 3) return;
      await hopTo(back.x, back.y);
    })();
    returning = trip;
    try {
      await trip;
    } finally {
      if (returning === trip) returning = null;
    }
  }

  // ---------- The fan ----------

  let ringEl: HTMLDivElement | null = null;
  let captionEl: HTMLDivElement | null = null;
  let items: RingItem[] = [];
  let focus = 0;
  let ringTimer = 0;
  /** What Esc does on this page: go back a page, or give the files back. */
  let onBack: () => void = () => {};
  let inputEl: HTMLInputElement | null = null;

  /**
   * Slots in the fan for `n` things. Actions are numbered from the middle outwards, so the best
   * one sits right above the mascot's head; choices (pills) read from left to right.
   */
  function slots(n: number, pill: boolean) {
    const radius = radiusFor(n);
    const step = Math.min(pill ? 50 : 40, n > 1 ? (MAX_HALF_SPAN * 2) / (n - 1) : 0);
    // Left to right along the fan.
    const angles = Array.from({ length: n }, (_, i) => -90 + (i - (n - 1) / 2) * step);
    // The order they are numbered in: from the middle outwards.
    const order: number[] = [];
    const mid = Math.floor((n - 1) / 2);
    for (let k = 0; order.length < n && !pill; k++) {
      const right = mid + k;
      const left = mid - k;
      if (k === 0) order.push(mid);
      else {
        if (right < n) order.push(right);
        if (left >= 0) order.push(left);
      }
    }
    if (pill) for (let i = 0; i < n; i++) order.push(i);
    return order.map((pos) => {
      const a = (angles[pos] * Math.PI) / 180;
      // Labels on the sides tuck in towards the mascot, clear of the button below them.
      return { pos, x: Math.cos(a) * radius, y: Math.sin(a) * radius, tuck: -Math.cos(a) * (n >= 7 ? 26 : 10) };
    });
  }

  function clearRing(fast = false) {
    window.clearTimeout(ringTimer);
    inputEl = null;
    const old = ringEl;
    const cap = captionEl;
    ringEl = null;
    captionEl = null;
    items = [];
    if (cap) {
      cap.classList.add("out");
      window.setTimeout(() => cap.remove(), 200);
    }
    if (!old) return;
    if (fast || reduced()) {
      old.remove();
      return;
    }
    // The buttons fly back into the mascot.
    const all = Array.from(old.querySelectorAll<HTMLElement>(".feed-slot"));
    all.forEach((s, i) => {
      s.animate([{ transform: `translate(${s.dataset.x}px, ${s.dataset.y}px) scale(1)`, opacity: 1 }, { transform: "translate(0, 10px) scale(0.2)", opacity: 0 }], {
        duration: 190,
        delay: i * 12,
        easing: "ease-in",
        fill: "forwards",
      });
    });
    old.style.pointerEvents = "none";
    window.setTimeout(() => old.remove(), 220 + all.length * 12);
  }

  function setCaption(top: string, strong: string, rest: string) {
    if (!captionEl) {
      captionEl = h("div", "feed-caption");
      captionEl.append(h("span", "feed-caption-top"), h("span", "feed-caption-main"));
      layer.append(captionEl);
    }
    const [a, b] = captionEl.children as unknown as HTMLElement[];
    a.textContent = top;
    b.textContent = "";
    b.append(h("strong", "", strong));
    if (rest) b.append(document.createTextNode(` · ${rest}`));
  }

  /** Open a page of the fan. `top` is the small line of the caption (what was fed, or the step). */
  function showRing(list: RingItem[], top: string, back: () => void, first = 0, homeMenu = false) {
    clearRing(ringEl !== null);
    phase = "ring";
    items = list;
    onBack = back;
    // A list that comes in place of another (More, Back, Wander, a question) blooms somewhere
    // else: the list above the mascot, not the buttons around it. Until it has bloomed, the
    // whole stage shows and takes the mouse again, as when the circle first opens and as cards
    // do. Kept on the rectangles of the list before, the window cut away what lay outside them
    // and let a press there through to the app behind: More, then Wave at once, missed.
    if (stageMode !== "full") void setStage("full");
    place();
    const ring = h("div", "feed-ring");
    if (top === "Switch mascot") ring.dataset.page = "switch";
    ring.setAttribute("role", "menu");
    ring.setAttribute("aria-label", homeMenu ? "Companion menu" : top || "File actions");
    if (homeMenu) ring.dataset.page = "home";
    if (top === "More") ring.dataset.page = "more";
    const pill = list.some((i) => i.pill);
    const where = homeMenu ? homeSlots(list.length) : slots(list.length, pill);
    // Choices with long names sit in a short list above the mascot.
    const panel = list.some((i) => i.row) ? h("div", "feed-list") : null;
    const scroller = h("div", "feed-scroll");
    if (panel) {
      panel.style.maxHeight = `${listHeight}px`;
      panel.append(scroller);
      ring.append(panel);
    }
    list.forEach((item, i) => {
      if (item.row && panel) {
        const b = h("button", `feed-item row${item.primary ? " primary" : ""}${item.thumb !== undefined ? " has-pic" : ""}`);
        b.type = "button";
        b.setAttribute("role", "menuitem");
        b.tabIndex = -1;
        if (item.thumb !== undefined) {
          // The letter is the tile until a picture with something in it has loaded: a saved
          // still can be missing, broken or empty (taken before the mascot was drawn).
          const pic = h("span", "feed-row-pic", item.letter ?? "");
          if (item.thumb) {
            const img = h("img");
            img.alt = "";
            img.decoding = "async";
            img.draggable = false;
            img.addEventListener("error", () => img.remove(), { once: true });
            img.addEventListener(
              "load",
              () => {
                if (drawnIn(img)) pic.classList.add("pic-on");
                else img.remove();
              },
              { once: true },
            );
            img.src = item.thumb;
            pic.append(img);
          }
          b.append(pic);
        }
        b.append(h("span", "feed-row-name", item.label));
        b.setAttribute("aria-label", `${item.label}. ${item.hint}`);
        if (i < 9) b.setAttribute("aria-keyshortcuts", String(i + 1));
        b.addEventListener("pointerenter", () => setFocus(i, true));
        b.addEventListener("click", () => choose(i));
        scroller.append(b);
        return;
      }
      const s = where[i];
      if (item.at !== undefined) {
        const a = ((item.at - 90) * Math.PI) / 180;
        s.x = Math.cos(a) * radiusFor(list.length);
        s.y = Math.sin(a) * radiusFor(list.length);
      }
      const slot = h("div", "feed-slot");
      slot.dataset.x = s.x.toFixed(1);
      slot.dataset.y = s.y.toFixed(1);
      slot.dataset.i = String(i);
      const b = h("button", `feed-item${item.pill ? " pill" : ""}${item.primary ? " primary" : ""}${item.quiet ? " quiet" : ""}${item.on ? " on" : ""}`);
      if (item.on !== undefined) b.setAttribute("aria-pressed", String(item.on));
      b.type = "button";
      b.setAttribute("role", "menuitem");
      b.setAttribute("aria-label", `${item.label}. ${item.hint}`);
      b.tabIndex = -1;
      if (item.pill) b.append(h("span", "feed-pill-text", item.label));
      else b.append(icon(item.icon ?? "file"));
      if (i < 9) {
        b.setAttribute("aria-keyshortcuts", String(i + 1));
      }
      if (homeMenu) {
        // Buttons pass under the stationary pointer as they expand from the companion.
        b.addEventListener("pointermove", () => {
          if (ringEl === ring && !b.classList.contains("focus")) setFocus(i, true);
        });
        b.addEventListener("pointerleave", () => {
          if (ringEl !== ring || focus !== i || !b.classList.contains("focus")) return;
          b.classList.remove("focus");
          lookAt(null);
          setCaption(top, "", "");
        });
      } else {
        b.addEventListener("pointerenter", () => setFocus(i, true));
      }
      b.addEventListener("click", () => choose(i));
      slot.append(b);
      if (!item.pill) {
        const label = h("span", "feed-label");
        label.style.transform = `translateX(${s.tuck.toFixed(1)}px)`;
        label.append(h("span", "", item.label));
        slot.append(label);
      }
      ring.append(slot);
      if (reduced()) {
        slot.style.transform = `translate(${s.x}px, ${s.y}px)`;
        slot.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 160, delay: i * 20, fill: "backwards" });
      } else {
        // Bloom: out of the mascot, past the mark, and back onto it.
        slot.animate(
          [
            { transform: "translate(0, 10px) scale(0.2)", opacity: 0 },
            { opacity: 1, offset: 0.35 },
            { transform: `translate(${s.x}px, ${s.y}px) scale(1)`, opacity: 1 },
          ],
          { duration: 460, delay: 30 + i * 34, easing: SPRING, fill: "both" },
        );
      }
    });
    layer.append(ring);
    ringEl = ring;
    setCaption(top, "", "");
    if (homeMenu) {
      // Keep the keyboard entry point without showing a selection before interaction.
      focus = first;
      ring.querySelectorAll<HTMLButtonElement>(".feed-item")[first].tabIndex = 0;
      lookAt(null);
    } else {
      focus = -1;
      setFocus(Math.min(first, list.length - 1), true);
    }
    host.sound("bloom", 0.3);
    host.bump(900);
    if (!reduced() && !calm()) squash([[1, 1], [1.08, 0.92, 0.3], [0.97, 1.04, 0.65], [1, 1]], 320);
    // Take the keyboard, so arrows, numbers, Enter and Esc work straight away.
    if (!devNoFocus) void host.win.setFocus().catch(() => {});
    // Once it has bloomed, only the buttons, the list and the line under the mascot take the
    // mouse: a click anywhere else goes to the app behind, and the circle stays open.
    window.clearTimeout(ringTimer);
    ringTimer = window.setTimeout(() => ringEl === ring && phase === "ring" && void setStage("parts", ringParts()), reduced() ? 200 : 520 + list.length * 34);
  }

  /**
   * The button that will stand at (x, y) once the fan has bloomed, or -1. While the buttons fly
   * out they are not yet where they are drawn to end up, so a quick click on that spot (More the
   * moment the circle shows) found no button and was lost. It now counts for the button that is
   * on its way there.
   */
  function landingAt(x: number, y: number): number {
    if (!ringEl) return -1;
    const cx = parseFloat(layer.style.getPropertyValue("--cx"));
    const cy = parseFloat(layer.style.getPropertyValue("--cy"));
    if (!Number.isFinite(cx) || !Number.isFinite(cy)) return -1;
    for (const slot of ringEl.querySelectorAll<HTMLElement>(".feed-slot")) {
      const i = Number(slot.dataset.i);
      const reach = items[i]?.primary ? 34 : 31;
      if (Math.hypot(x - (cx + Number(slot.dataset.x)), y - (cy + Number(slot.dataset.y))) <= reach) return i;
    }
    return -1;
  }

  document.addEventListener("click", (e) => {
    if (phase !== "ring" || !ringEl || e.button !== 0) return;
    const t = e.target as Element | null;
    if (t?.closest?.(".feed-item, .feed-field, .feed-list") || (t && el.contains(t))) return;
    const i = landingAt(e.clientX, e.clientY);
    if (i >= 0) choose(i);
  });

  /** The rectangles the fan takes on the stage: each button with its label, the list, the field and the caption. */
  function ringParts(): number[][] {
    if (!ringEl) return [];
    // The native window clips to these rectangles on Windows. Leave room around every
    // button for its enlarged focus state, number badge and outline, even before it is focused.
    const rects = [...ringEl.querySelectorAll(".feed-item:not(.row)")].map((e) => rectOf(e));
    rects.push(...[...ringEl.querySelectorAll(".feed-label span, .feed-list, .feed-field")].map((e) => rectOf(e, 6)));
    const m = middle();
    const box = el.parentElement!.getBoundingClientRect();
    // The caption changes with the button in focus: keep the widest it can be.
    rects.push([Math.floor(m.x - 214), Math.floor(box.top + 200), 428, 64]);
    return rects;
  }

  function setFocus(i: number, silent = false) {
    if (!ringEl || i < 0 || i >= items.length) return;
    const buttons = ringEl.querySelectorAll<HTMLButtonElement>(".feed-item");
    if (focus !== i || !buttons[i]?.classList.contains("focus")) {
      buttons.forEach((b, k) => {
        b.classList.toggle("focus", k === i);
        b.tabIndex = k === i ? 0 : -1;
      });
      if (!silent) buttons[i]?.focus({ preventScroll: true });
      focus = i;
      if (!silent) host.sound("click", 0.14);
      // The mascot looks at the button in question.
      const slot = buttons[i]?.parentElement;
      if (items[i].row) {
        lookAt(0, -150);
        if (!silent) buttons[i]?.scrollIntoView({ block: "nearest" });
      } else if (slot) lookAt(Number(slot.dataset.x) * 0.9, Number(slot.dataset.y) * 0.9);
    }
    const top = captionEl?.firstElementChild?.textContent ?? "";
    const [strong, rest] = items[i].caption ?? [items[i].label, items[i].hint];
    setCaption(top, strong, rest);
  }

  /** Move along the fan: -1 to the left, +1 to the right. */
  function moveFocus(dir: -1 | 1) {
    if (!items.length) return;
    // A list is walked from top to bottom.
    if (items.some((i) => i.row)) return void setFocus((Math.max(0, focus) + dir + items.length) % items.length);
    const where = ringEl?.dataset.page === "home" ? homeSlots(items.length) : slots(items.length, items.some((i) => i.pill));
    const here = where[Math.max(0, focus)].pos;
    const next = (here + dir + items.length) % items.length;
    setFocus(where.findIndex((s) => s.pos === next));
  }

  function choose(i: number) {
    const item = items[i];
    if (!item || phase !== "ring") return;
    setFocus(i, true);
    host.sound("pop", 0.35);
    const b = ringEl?.querySelectorAll<HTMLElement>(".feed-item")[i];
    if (b && !item.row && !reduced()) b.animate([{ transform: "scale(1.1)" }, { transform: "scale(0.86)", offset: 0.4 }, { transform: "scale(1.16)" }], { duration: 200, easing: "ease-out" });
    const current = ringEl;
    window.setTimeout(() => {
      if (current === ringEl && phase === "ring") item.run();
    }, reduced() ? 0 : 130);
  }

  /** The page of the fan that is open, so Back from a question returns to it. */
  let mainPage = 0;

  /** Actions in pages: all of them when they fit, or the best 7 first and More for the rest. */
  function pagesOf(all: Action[]): Action[][] {
    if (all.length <= 8) return [all];
    const pages = [all.slice(0, 7)];
    let rest = all.slice(7);
    // A page in the middle holds 6, with More and Back beside them.
    while (rest.length > 7) {
      pages.push(rest.slice(0, 6));
      rest = rest.slice(6);
    }
    pages.push(rest);
    return pages;
  }

  /** A page of actions: one round button for each, More for the next page, Back for the one before. */
  function openMain(page = 0) {
    if (!info) return;
    const pages = pagesOf(info.actions);
    const p = Math.max(0, Math.min(page, pages.length - 1));
    mainPage = p;
    const asItem = (a: Action): RingItem => ({ label: a.label, hint: a.hint, icon: a.icon, primary: a.primary, run: () => (a.id.startsWith("wb.") ? void openBench(a.id.slice(3)) : pick(a, 0, {})) });
    const list: RingItem[] = pages[p].map(asItem);
    if (p < pages.length - 1) list.push({ label: "More", hint: "See the other things I can do", icon: "more", quiet: true, run: () => openMain(p + 1) });
    if (p > 0) list.push({ label: "Back", hint: "Back to the ones before", icon: "back", quiet: true, run: () => openMain(p - 1) });
    homeFan = null;
    showRing(list, info.summary, p > 0 ? () => openMain(p - 1) : giveBack);
  }

  /** Some things need more room than a fan: they open in the workbench window, with this file. */
  async function openBench(tool: string) {
    const mine = session;
    try {
      await invoke("workbench_open", { tool, path: paths[0] ?? null });
    } catch (e) {
      clearRing();
      return void cough(typeof e === "string" ? e : "I could not open the workbench.", mine);
    }
    host.sound("pop", 0.3);
    void finish();
  }

  /** An action was picked: ask its quick questions one at a time, then run it. */
  function pick(action: Action, step: number, answers: Record<string, string>) {
    const opt = action.options?.[step];
    if (!opt) return void run(action, answers);
    const back = () => (step === 0 ? (homeFan ? homeFan() : openMain(mainPage)) : pick(action, step - 1, answers));
    const next = (value: string) => pick(action, step + 1, { ...answers, [opt.id]: value });
    const backItem: RingItem = { label: "Back", hint: "Pick something else", icon: "back", quiet: true, run: back };
    if (opt.kind === "choice" && opt.list) {
      // Long names: a short list above the mascot.
      const list: RingItem[] = opt.choices.map((c) => ({ label: c.label, hint: opt.label, row: true, primary: c.value === opt.default, caption: [opt.label, c.label], run: () => next(c.value) }));
      list.push({ ...backItem, at: -78 });
      const mine = session;
      void makeRoom({ ...ringNeed(), t: -(150 + opt.choices.length * 34) }).then(() => {
        if (mine !== session) return;
        place();
        showRing(list, action.label, back, Math.max(0, opt.choices.findIndex((c) => c.value === opt.default)));
      });
      return;
    }
    if (opt.kind === "choice") {
      const list: RingItem[] = opt.choices.map((c) => ({ label: c.label, hint: opt.label, pill: true, primary: c.value === opt.default, caption: [opt.label, c.label], run: () => next(c.value) }));
      list.push(backItem);
      showRing(list, action.label, back, Math.max(0, opt.choices.findIndex((c) => c.value === opt.default)));
      return;
    }
    // A short text answer (which pages, a password): a field at the top of the fan.
    showField({ top: action.label, label: opt.label, hint: opt.hint, placeholder: opt.placeholder, back, secret: opt.secret, optional: opt.optional, submit: (value) => next(value) });
  }

  // ---------- Work ----------

  let jobId = 0;
  let progressEl: HTMLDivElement | null = null;
  let workTicker = 0;
  let settle: ((r: { done?: Done; failed?: Failed }) => void) | null = null;
  /** Results that arrived before their job id did. */
  const early = new Map<number, { done?: Done; failed?: Failed }>();

  function showProgress(label: string) {
    place();
    const p = h("div", "feed-progress");
    p.innerHTML =
      '<svg viewBox="0 0 200 200" aria-hidden="true"><circle class="track" cx="100" cy="100" r="88"/><circle class="bar" cx="100" cy="100" r="88" pathLength="100" stroke-dasharray="100" stroke-dashoffset="100"/></svg>';
    p.dataset.state = "waiting";
    under.append(p);
    progressEl = p;
    const cap = h("div", "feed-caption working");
    cap.setAttribute("role", "status");
    const text = h("span", "feed-caption-main");
    text.append(h("strong", "", label), h("span", "feed-percent"));
    const stop = h("button", "feed-stop");
    stop.type = "button";
    stop.title = "Stop";
    stop.setAttribute("aria-label", "Stop");
    stop.append(icon("close", 12));
    stop.addEventListener("click", cancel);
    cap.append(text, stop);
    layer.append(cap);
    captionEl = cap;
    // Steam: it is cooking.
    if (!reduced()) {
      const steam = h("div", "feed-steam");
      steam.append(h("i"), h("i"), h("i"));
      layer.append(steam);
      p.addEventListener("feed:gone", () => steam.remove(), { once: true });
    }
  }

  function setProgress(fraction: number, note: string) {
    if (!progressEl || !captionEl) return;
    const bar = progressEl.querySelector<SVGCircleElement>(".bar");
    if (fraction > 0) {
      progressEl.dataset.state = "running";
      if (bar) bar.style.strokeDashoffset = String(100 - Math.round(fraction * 1000) / 10);
      const pct = captionEl.querySelector(".feed-percent");
      if (pct) pct.textContent = ` ${Math.round(fraction * 100)}%`;
    }
    if (note) captionEl.title = note;
  }

  function hideProgress() {
    window.clearInterval(workTicker);
    stopBodyLoop();
    const p = progressEl;
    progressEl = null;
    if (p) {
      p.dispatchEvent(new Event("feed:gone"));
      p.classList.add("out");
      window.setTimeout(() => p.remove(), 240);
    }
    const cap = captionEl;
    captionEl = null;
    cap?.remove();
  }

  async function run(action: Action, options: Record<string, string>) {
    const mine = session;
    clearRing();
    lookAt(null);
    phase = "working";
    showProgress(DOING[action.id] ?? "Working");
    host.play("loading");
    face("focused");
    if (!calm()) bodyLoop = squash([[1, 1], [1.035, 0.965, 0.3], [0.975, 1.03, 0.7], [1, 1]], 820, { iterations: Infinity, easing: "ease-in-out" });
    workTicker = window.setInterval(() => host.bump(700), 500);
    host.bump(1200);
    // The stage shrinks to the mascot, its progress ring and the line under it.
    window.setTimeout(() => {
      if (mine === session && phase === "working" && progressEl && captionEl) void setStage("parts", [rectOf(progressEl, 6), rectOf(captionEl, 10)]);
    }, 260);

    const started = performance.now();
    const result = new Promise<{ done?: Done; failed?: Failed }>((resolve) => (settle = resolve));
    try {
      jobId = await invoke<number>("feed_run", { actionId: action.id, paths, options });
    } catch (e) {
      settle = null;
      hideProgress();
      return void cough(typeof e === "string" ? e : "I could not start that.", mine);
    }
    const waiting = early.get(jobId);
    early.clear();
    const r = waiting ?? (await result);
    settle = null;
    jobId = 0;
    // Even a quick job cooks for a moment, so the show reads.
    const left = (reduced() ? 250 : 700) - (performance.now() - started);
    if (left > 0) await wait(left);
    if (mine !== session) return;
    if (r.done) setProgress(1, "");
    await wait(r.done ? 160 : 0);
    hideProgress();
    if (r.done) return void spit(r.done, mine);
    if (r.failed?.cancelled) return void giveBack();
    cough(r.failed?.message ?? "Something went wrong.", mine);
  }

  function cancel() {
    if (phase !== "working") return;
    if (jobId) void invoke("feed_cancel", { jobId });
    if (captionEl) captionEl.classList.add("stopping");
  }

  function onJobEnd(id: number, r: { done?: Done; failed?: Failed }) {
    if (id === jobId && settle) settle(r);
    else early.set(id, r);
  }

  // ---------- The result card ----------

  let cardEl: HTMLDivElement | null = null;
  let cardTimer = 0;
  let cardFiles: string[] = [];
  let cardThumb: string | undefined;

  function closeCard(fast = false) {
    window.clearTimeout(cardTimer);
    const old = cardEl;
    cardEl = null;
    cardFiles = [];
    cardKind = "result";
    cardEscape = true;
    cardWatch?.disconnect();
    cardWatch = null;
    closeSheet();
    const gone = cardGone;
    cardGone = null;
    gone?.();
    if (!old) return;
    if (fast || reduced()) return void old.remove();
    old.animate([{ opacity: 1, transform: "translate(-50%, 0) scale(1)" }, { opacity: 0, transform: "translate(-50%, 8px) scale(0.94)" }], { duration: 180, easing: "ease-in", fill: "forwards" });
    window.setTimeout(() => old.remove(), 190);
  }


  function closeButton() {
    const x = h("button", "feed-card-close");
    x.type = "button";
    x.title = "Close";
    x.setAttribute("aria-label", "Close");
    x.append(icon("close", 14));
    x.addEventListener("click", () => void finish());
    return x;
  }

  function flash(button: HTMLButtonElement, text: string) {
    const label = button.querySelector("span");
    if (!label) return;
    const was = label.textContent;
    label.textContent = text;
    window.setTimeout(() => (label.textContent = was), 1400);
  }

  function action(text: string, iconName: string, onClick: (b: HTMLButtonElement) => void) {
    const b = h("button", "feed-card-action");
    b.type = "button";
    b.append(icon(iconName, 14), h("span", "", text));
    b.addEventListener("click", () => onClick(b));
    return b;
  }

  function buildCard(d: Done): HTMLDivElement {
    const card = h("div", "feed-card");
    card.setAttribute("role", "group");
    card.setAttribute("aria-label", "Result");
    const first = d.outputs[0];
    if (d.report) {
      // A list to read: What takes space, Find duplicates.
      card.classList.add("report");
      const head = h("div", "feed-card-head");
      head.append(h("strong", "", d.report.title), closeButton());
      const list = h("ul", "feed-rows");
      for (const row of d.report.rows) {
        const li = h("li");
        const b = h("button", "feed-row");
        b.type = "button";
        b.disabled = !row.path && !row.copy;
        if (row.path) b.title = "Show in folder";
        else if (row.copy) b.title = "Copy";
        const line = h("span", "feed-row-line");
        if (row.color) {
          const dot = h("i", "feed-row-swatch");
          dot.style.background = row.color;
          line.append(dot);
        }
        const detail = h("span", "feed-row-detail", row.detail);
        // A long answer goes on its own lines under the name.
        if (row.detail.length > 26 && !row.path) line.classList.add("stacked");
        line.append(h("span", "feed-row-label", row.label), detail);
        b.append(line);
        if (row.copy && !row.path) {
          b.classList.add("copies");
          b.addEventListener("click", () => {
            void invoke("feed_copy", { text: row.copy }).then(() => {
              host.sound("click", 0.2);
              detail.textContent = "Copied";
              window.setTimeout(() => (detail.textContent = row.detail), 1100);
            });
          });
        }
        if (row.fraction !== undefined) {
          const bar = h("span", "feed-row-bar");
          const fill = h("i");
          fill.style.width = `${Math.max(2, Math.round(row.fraction * 100))}%`;
          bar.append(fill);
          b.append(bar);
        }
        if (row.path) b.addEventListener("click", () => void invoke("feed_reveal", { path: row.path }).catch(() => {}));
        li.append(b);
        list.append(li);
      }
      const foot = h("div", "feed-card-foot");
      foot.append(h("span", "feed-card-meta", d.report.footer));
      if (d.text) foot.append(action("Copy list", "copy", (b) => void invoke("feed_copy", { text: d.text }).then(() => flash(b, "Copied"))));
      card.append(head, list, foot);
    } else if (!first) {
      // Words for the clipboard: Copy text, Checksum, Copy path.
      card.classList.add("words");
      const head = h("div", "feed-card-head");
      const title = h("strong", "feed-card-title");
      title.append(icon("check", 15), document.createTextNode(d.note ?? "Copied"));
      head.append(title, closeButton());
      const body = h("p", "feed-card-text", d.text ?? "");
      const foot = h("div", "feed-card-foot");
      foot.append(h("span", "feed-card-meta", "On your clipboard"));
      card.append(head, body, foot);
    } else {
      // A file (or several): drag it out, or show it where it was saved.
      cardFiles = d.outputs.map((o) => o.path);
      cardThumb = first.thumb;
      const many = d.outputs.length > 1;
      card.classList.add("file");
      card.title = "Drag this into any app";
      const pic = h("div", `feed-card-pic${many ? " stack" : ""}`);
      if (first.thumb) {
        const img = h("img");
        img.src = first.thumb;
        img.alt = "";
        img.draggable = false;
        pic.append(img);
      } else {
        pic.append(icon(first.isDir ? "folder" : first.name.toLowerCase().endsWith(".zip") ? "zip" : "file", 26));
      }
      const text = h("div", "feed-card-body");
      const name = h("strong", "feed-card-name", many ? `${d.outputs.length} files` : shortName(first.name));
      name.title = many ? d.outputs.map((o) => o.name).join("\n") : first.name;
      text.append(name);
      const total = d.outputs.reduce((n, o) => n + o.size, 0);
      const bits: string[] = [];
      if (total > 0) bits.push(humanSize(total));
      if (d.savedPercent) bits.push(`${d.savedPercent}% smaller`);
      if (bits.length) text.append(h("span", `feed-card-meta${d.savedPercent ? " saved" : ""}`, bits.join(" · ")));
      if (d.note) text.append(h("span", "feed-card-meta", d.note));
      const folder = folderOf(first.path);
      if (folder) {
        const where = h("span", "feed-card-meta", `Saved to ${folder.name}`);
        where.title = folder.path;
        text.append(where);
      }
      const row = h("div", "feed-card-top");
      row.append(pic, text, closeButton());
      const foot = h("div", "feed-card-foot");
      const grip = h("span", "feed-card-grip");
      grip.append(icon("grip", 12), document.createTextNode("Drag me out"));
      foot.append(grip, action("Show in folder", "folder", () => void invoke("feed_reveal", { path: first.path }).catch(() => {})));
      card.append(row, foot);
      armDragOut(card);
    }
    return card;
  }

  /** The folder a result was saved in: its name and its full path. */
  function folderOf(path: string): { name: string; path: string } | null {
    const cut = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
    if (cut <= 0) return null;
    const dir = path.slice(0, cut);
    const name = dir.slice(Math.max(dir.lastIndexOf("\\"), dir.lastIndexOf("/")) + 1) || dir;
    return { name, path: dir };
  }

  /** Dragging a file card starts a real drag that any app can take. */
  function armDragOut(card: HTMLElement) {
    let down: { x: number; y: number } | null = null;
    card.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || (e.target as HTMLElement).closest("button")) return;
      down = { x: e.clientX, y: e.clientY };
    });
    card.addEventListener("pointermove", (e) => {
      if (!down || draggingOut || Math.hypot(e.clientX - down.x, e.clientY - down.y) < 5) return;
      down = null;
      draggingOut = true;
      card.classList.add("dragging");
      face("excited");
      invoke("feed_drag_out", { paths: cardFiles, preview: cardThumb ?? null }).catch(() => {
        draggingOut = false;
        card.classList.remove("dragging");
      });
    });
    const up = () => (down = null);
    card.addEventListener("pointerup", up);
    card.addEventListener("pointercancel", up);
  }

  function onDragOutEnd(dropped: boolean) {
    draggingOut = false;
    cardEl?.classList.remove("dragging");
    face("neutral");
    if (!dropped || phase !== "card") return;
    // It landed somewhere: the card has done its job.
    host.sound("pop", 0.3);
    host.play("wave");
    host.bump(1800);
    window.setTimeout(() => void finish(), 500);
  }

  // ---------- Cards of other parts of the app (reminders, focus, today) ----------

  /** What the card up now is, and what happens when it goes. */
  let cardKind: CardKind = "result";
  let cardGone: (() => void) | null = null;
  let cardEscape = true;
  let cardWatch: ResizeObserver | null = null;

  /**
   * Show a card above the mascot, the way the result of a feed comes up, but rising softly
   * instead of being spat out. Resolves false when the mascot is busy (eating, working) or hidden.
   * `onGone` runs once when the card goes, however it goes.
   */
  async function present(o: {
    kind: CardKind;
    card: HTMLDivElement;
    focus?: () => void;
    /** Take the keyboard (the user asked for this card). Off for cards that come by themselves. */
    keys?: boolean;
    move?: string;
    face?: string;
    sound?: [SfxName, number];
    escape?: boolean;
    onGone?: () => void;
  }): Promise<boolean> {
    if (host.flags().hidden || phase === "eating" || phase === "working") return false;
    const mine = ++session;
    clearRing(true);
    closeCard(true);
    hideNote();
    if (!active) {
      if (!noticing) host.begin();
      active = true;
    }
    noticing = false;
    paths = [];
    info = null;
    phase = "card";
    await setStage("full");
    if (mine !== session) return false;
    const card = o.card;
    card.style.visibility = "hidden";
    layer.append(card);
    cardEl = card;
    cardKind = o.kind;
    cardEscape = o.escape !== false;
    cardGone = o.onGone ?? null;
    place();
    const r = card.getBoundingClientRect();
    await makeRoom({ l: -r.width / 2 - 12, t: -(88 + r.height + 14), r: r.width / 2 + 12, b: 100 });
    if (mine !== session || cardEl !== card) return false;
    place();
    card.style.visibility = "";
    if (o.move) host.play(o.move);
    if (o.sound) host.sound(o.sound[0], o.sound[1]);
    if (o.face) face(o.face);
    if (reduced()) {
      card.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 200, easing: "ease-out" });
    } else {
      card.animate(
        [
          { transform: "translate(-50%, 14px) scale(0.9)", opacity: 0 },
          { transform: "translate(-50%, -3px) scale(1.01)", opacity: 1, offset: 0.7 },
          { transform: "translate(-50%, 0) scale(1)", opacity: 1 },
        ],
        { duration: 380, easing: EASE },
      );
      squash([[1, 1], [1.05, 0.95, 0.35], [0.98, 1.03, 0.7], [1, 1]], 380);
    }
    host.bump(2200);
    if (o.keys) {
      await host.win.setFocus().catch(() => {});
      o.focus?.();
    }
    await wait(reduced() ? 120 : 400);
    if (mine !== session || cardEl !== card) return true;
    // Only the mascot and the card stay; the rest of the stage lets the desktop through.
    // The card can grow (a line of help, a picker): follow it.
    void setStage("parts", [rectOf(card)]);
    let last = "";
    cardWatch = new ResizeObserver(() => {
      if (cardEl !== card) return;
      const rect = rectOf(card);
      const key = rect.join(",");
      if (key === last) return;
      last = key;
      void setStage("parts", [rect]);
    });
    cardWatch.observe(card);
    return true;
  }

  /** The work is done: spit the card out. */
  async function spit(d: Done, mine: number) {
    phase = "card";
    await setStage("full");
    if (mine !== session) return;
    const card = buildCard(d);
    card.style.visibility = "hidden";
    layer.append(card);
    cardEl = card;
    const m = place();
    // The card rests above the head; tall lists may need the mascot to make room first.
    const r = card.getBoundingClientRect();
    await makeRoom({ l: -r.width / 2 - 12, t: -(88 + r.height + 14), r: r.width / 2 + 12, b: 100 });
    if (mine !== session || cardEl !== card) return;
    card.style.visibility = "";
    host.play("idle");
    if (reduced()) {
      card.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 200 });
      host.sound("success", 0.4);
    } else {
      // Wind up, then out it comes.
      face("yawning");
      squash([[1, 1], [1.14, 0.84, 0.3], [0.9, 1.14, 0.55], [1.04, 0.96, 0.8], [1, 1]], 420);
      host.sound("spit", 0.5);
      const rest = card.getBoundingClientRect();
      const dy = m.y + MOUTH.y - (rest.top + rest.height / 2);
      card.animate(
        [
          { transform: `translate(-50%, ${dy}px) scale(0.08) rotate(-10deg)`, opacity: 0 },
          { opacity: 1, offset: 0.2 },
          { transform: "translate(-50%, -16px) scale(1.04) rotate(2deg)", offset: 0.68, easing: "ease-in-out" },
          { transform: "translate(-50%, 0) scale(1) rotate(0deg)", opacity: 1 },
        ],
        { duration: 520, delay: 120, easing: EASE, fill: "backwards" },
      );
      window.setTimeout(() => host.sound("success", 0.4), 420);
      await wait(520);
      if (mine !== session) return;
      host.play(calm() ? "success" : "cheer");
    }
    face("happy");
    lookAt(0, -120);
    host.bump(2600);
    await wait(reduced() ? 200 : 700);
    if (mine !== session || cardEl !== card) return;
    lookAt(null);
    face("neutral");
    // Only the mascot and the card stay; the rest of the stage lets the desktop through.
    void setStage("parts", [rectOf(card)]);
  }

  // ---------- Cough: giving files back ----------

  /** Cough the files back up. With `message`, say why in a bubble. */
  async function coughUp(message: string | null, mine: number) {
    phase = "note";
    clearRing();
    hideProgress();
    await setStage("full");
    if (mine !== session) return;
    const m = place();
    host.play("idle");
    host.bump(2400);
    const hard = message !== null;
    face(hard ? "nervous" : "surprised");
    if (hard) host.sound("cough", 0.5);
    else host.sound("spit", 0.4);
    if (!reduced()) {
      if (hard) {
        // Two coughs: a jolt each.
        lift([[0], [7, 0.2], [0, 0.45], [5, 0.65], [0]], 420);
        squash([[1, 1], [1.1, 0.88, 0.18], [0.96, 1.05, 0.42], [1.08, 0.9, 0.62], [1, 1]], 440);
        await wait(240);
      } else {
        squash([[1, 1], [1.08, 0.9, 0.35], [0.96, 1.05, 0.7], [1, 1]], 300);
      }
      if (mine !== session) return;
      // The file comes back out and tumbles away (when there was one).
      const c = chip(tagOf(paths[0] ?? ""), Math.max(0, paths.length - 1));
      if (!paths.length) c.remove();
      c.style.left = `${m.x}px`;
      c.style.top = `${m.y}px`;
      const side = Math.random() < 0.5 ? -1 : 1;
      void c
        .animate(
          [
            { transform: `translate(${MOUTH.x}px, ${MOUTH.y}px) scale(0.16) rotate(0deg)`, opacity: 1 },
            { transform: `translate(${side * 46}px, -64px) scale(1) rotate(${side * 14}deg)`, opacity: 1, offset: 0.45, easing: "ease-in" },
            { transform: `translate(${side * 84}px, 30px) scale(0.96) rotate(${side * 34}deg)`, opacity: 1, offset: 0.8 },
            { transform: `translate(${side * 92}px, 44px) scale(0.9) rotate(${side * 38}deg)`, opacity: 0 },
          ],
          { duration: 760, easing: "ease-out", fill: "forwards" },
        )
        .finished.catch(() => {})
        .then(() => c.remove());
    }
    if (!hard) {
      await wait(reduced() ? 150 : 520);
      if (mine !== session) return;
      return void finish();
    }
    host.sound("error", 0.3);
    const note = say(message, "sorry");
    host.play("error");
    await wait(reduced() ? 100 : 620);
    if (mine !== session) return;
    face("sad");
    void setStage("parts", [rectOf(note)]);
    const close = () => {
      if (mine === session && phase === "note") void finish();
    };
    note.addEventListener("click", close);
    noteTimer = window.setTimeout(close, 7000);
  }

  function cough(message: string, mine: number) {
    void coughUp(message, mine);
  }

  /** Nothing was chosen (Esc, a click away, or it was left alone): hand the files back. */
  function giveBack() {
    if (phase !== "ring" && phase !== "working") return;
    // Called over with nothing to eat: there is nothing to hand back.
    if (!paths.length) return void finish();
    void coughUp(null, session);
  }

  // ---------- The end ----------

  /**
   * Put everything away and let the mascot get on with its life. While the music player is
   * open (and `all` is not asked for), the mascot stays where it is, out with the player.
   */
  async function finish(all = false) {
    const mine = ++session;
    const stay = !all && host.playerOpen();
    phase = stay ? "held" : "idle";
    clearRing();
    hideProgress();
    closeCard();
    hideNote();
    showHalo(0);
    reach(null);
    lookAt(null);
    face("neutral");
    paths = [];
    info = null;
    if (stay) {
      // The player is still open beside the mascot: stay out with it, where it is.
      await wait(reduced() ? 0 : 220);
      if (mine !== session) return;
      await setStage("box");
      return;
    }
    if (home) {
      // Hop back to where it stood, with the whole stage showing so the hop is not cut off.
      await wait(200);
      if (mine !== session) return;
      await goHome();
      if (mine !== session) return;
    } else {
      await wait(reduced() ? 0 : 220);
      if (mine !== session) return;
    }
    await setStage("box");
    if (mine !== session) return;
    if (active) {
      active = false;
      host.end();
    }
  }

  /** The mascot was hidden: drop everything at once. */
  function abandon() {
    if (jobId) void invoke("feed_cancel", { jobId });
    if (!active && !noticing) return;
    session++;
    phase = "idle";
    noticing = false;
    overMascot = false;
    clearRing(true);
    hideProgress();
    closeCard(true);
    hideNote();
    showHalo(0);
    // Hidden in the middle of a visit: be back where it stood when it shows again.
    const back = home;
    home = null;
    if (back) void host.setBoxPos(back.x, back.y).catch(() => {});
    void setStage("box");
    active = false;
    host.end();
  }

  // ---------- A card made elsewhere ----------

  /** What a card from another file (Clipboard helper, Screenshot) can ask of the mascot. */
  interface PanelUi {
    /** The round close button for its top corner. */
    closeButton(): HTMLButtonElement;
    /** The content changed size: fit the window to it again. */
    refit(): void;
    close(): void;
    /** A short happy nod, for a click that worked. */
    nod(): void;
  }

  /**
   * Show a card built by `build` above the mascot, the way a result card shows, until it is
   * closed. `files` are what Enter shows in their folder and what dragging the card hands over.
   */
  async function showPanel(build: (ui: PanelUi) => HTMLDivElement, opts: { files?: string[]; thumb?: string } = {}) {
    if (host.flags().hidden) return;
    const mine = ++session;
    clearRing(true);
    closeCard(true);
    hideNote();
    hideProgress();
    window.clearTimeout(ringTimer);
    if (!active) {
      if (!noticing) host.begin();
      active = true;
    }
    noticing = false;
    paths = [];
    info = null;
    phase = "card";
    await setStage("full");
    if (mine !== session) return;
    let card: HTMLDivElement | null = null;
    const ui: PanelUi = {
      closeButton,
      refit: () => {
        if (card && mine === session && cardEl === card && stageMode === "parts") void setStage("parts", [rectOf(card)]);
      },
      close: () => {
        if (mine === session) void finish();
      },
      nod: () => {
        if (mine !== session) return;
        face("happy");
        squash([[1, 1], [1.04, 0.96, 0.4], [1, 1]], 260);
      },
    };
    card = build(ui);
    card.style.visibility = "hidden";
    layer.append(card);
    cardEl = card;
    cardFiles = opts.files ?? [];
    cardThumb = opts.thumb;
    if (cardFiles.length) armDragOut(card);
    place();
    const r = card.getBoundingClientRect();
    await makeRoom({ l: -r.width / 2 - 12, t: -(88 + r.height + 14), r: r.width / 2 + 12, b: 100 });
    if (mine !== session || cardEl !== card) return;
    place();
    card.style.visibility = "";
    if (reduced()) card.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 200 });
    else
      card.animate(
        [
          { opacity: 0, transform: "translate(-50%, 10px) scale(0.92)" },
          { opacity: 1, transform: "translate(-50%, 0) scale(1)" },
        ],
        { duration: 260, easing: EASE, fill: "backwards" },
      );
    face("happy");
    host.bump(2200);
    await wait(reduced() ? 200 : 300);
    if (mine !== session || cardEl !== card) return;
    face("neutral");
    void setStage("parts", [rectOf(card)]);
  }

  /** A camera snap: a flash in front of the mascot, a blink and a click. */
  function snap() {
    if (host.flags().hidden) return;
    host.sound("click", 0.35);
    face("wink");
    window.setTimeout(() => face("happy"), 380);
    if (reduced()) return;
    place();
    const flash = h("div", "feed-snap");
    layer.append(flash);
    flash.animate(
      [
        { opacity: 0, transform: "translate(-50%, -50%) scale(0.4)" },
        { opacity: 0.95, transform: "translate(-50%, -50%) scale(1)", offset: 0.25 },
        { opacity: 0, transform: "translate(-50%, -50%) scale(1.5)" },
      ],
      { duration: 420, easing: "ease-out" },
    ).onfinish = () => flash.remove();
    squash([[1, 1], [1.08, 0.9, 0.3], [0.97, 1.04, 0.65], [1, 1]], 360);
  }

  // ---------- Keys ----------

  window.addEventListener("keydown", (e) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    if (phase === "ring") {
      const typing = inputEl !== null && document.activeElement === inputEl;
      if (e.key === "Escape") {
        e.preventDefault();
        return onBack();
      }
      if (typing) return; // Enter submits the field
      const n = Number(e.key);
      if (e.key === "ArrowRight" || e.key === "ArrowDown" || (e.key === "Tab" && !e.shiftKey)) moveFocus(1);
      else if (e.key === "ArrowLeft" || e.key === "ArrowUp" || (e.key === "Tab" && e.shiftKey)) moveFocus(-1);
      else if (e.key === "Enter" || e.key === " ") choose(focus);
      else if (e.key === "Backspace") onBack();
      else if (n >= 1 && n <= items.length && e.key.length === 1) choose(n - 1);
      else return;
      e.preventDefault();
    } else if (phase === "working") {
      if (e.key === "Escape") {
        e.preventDefault();
        cancel();
      }
    } else if (phase === "card" || phase === "note") {
      if (e.key === "Escape" && phase === "card" && !cardEscape) return;
      if (e.key === "Escape") {
        e.preventDefault();
        void finish();
      } else if (e.key === "Enter" && phase === "card" && cardFiles.length) {
        e.preventDefault();
        void invoke("feed_reveal", { path: cardFiles[0] }).catch(() => {});
      }
    }
  });


  // ---------- Listening ----------

  /** Dev builds only: leave the keyboard with whatever app has it (for screenshots on a shared computer). */
  let devNoFocus = false;

  /** Dev builds: `hatchling-desktop --feed-dev=<word>` drives the states by hand (see feeding.rs). */
  function dev(word: string) {
    const [cmd, ...rest] = word.split(":");
    const arg = rest.join(":");
    if (cmd === "nofocus") {
      devNoFocus = true;
    } else if (cmd === "notice") {
      screenDrag = true;
      onScreenDrag({ x: Number(arg.split(",")[0] ?? -200), y: Number(arg.split(",")[1] ?? -120) });
    } else if (cmd === "over") {
      onDragOver({ x: Number(arg.split(",")[0] ?? -40), y: Number(arg.split(",")[1] ?? -30) });
    } else if (cmd === "leave") {
      screenDrag = false;
      onDragLeave();
      onScreenDrag(null);
    } else if (cmd === "key") {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: arg }));
    } else if (cmd === "type" && inputEl) {
      inputEl.value = arg;
    } else if (cmd === "submit" && inputEl) {
      inputEl.form?.requestSubmit();
    } else if (cmd === "close") {
      void finish();
    } else {
      host.dev(word);
    }
  }

  async function start() {
    place();
    const webview = getCurrentWebview();
    // Files dragged onto the mascot. On Windows they come as feed:os-drop (our own drop target,
    // see droptarget.rs); elsewhere through the web view's own drag and drop.
    type OsDrop = { type: "enter" | "over" | "drop" | "leave"; paths?: string[]; position?: { x: number; y: number } };
    await listen<OsDrop>("feed:os-drop", (e) => onDrop(e.payload as Parameters<typeof onDrop>[0]));
    await webview.onDragDropEvent((event) => onDrop(event.payload));
    function onDrop(p: Parameters<Parameters<typeof webview.onDragDropEvent>[0]>[0]["payload"]) {
      if (draggingOut) return;
      if (p.type === "leave") return onDragLeave();
      const m = middle();
      const f = window.devicePixelRatio || 1;
      const at = { x: p.position.x / f - m.x, y: p.position.y / f - m.y };
      if (p.type === "enter" || p.type === "over") return onDragOver(at);
      if (p.type === "drop") {
        screenDrag = false;
        void feed(p.paths, "drop", at);
      }
    }
    await listen<{ x: number; y: number } | null>("feed:drag", (e) => {
      screenDrag = e.payload !== null;
      onScreenDrag(e.payload);
      if (!screenDrag && !overMascot) endNotice();
    });
    await listen<{ paths: string[]; source: Source }>("feed:files", (e) => void feed(e.payload.paths, e.payload.source));
    await listen<{ clipboard: number; here?: boolean }>("feed:call", (e) => void call(e.payload.clipboard, e.payload.here === true));
    await listen<string>("feed:nothing", (e) => {
      if (phase !== "idle" || host.flags().hidden) return;
      // The shortcut found nothing to eat: say so, briefly.
      const mine = ++session;
      if (!active) {
        host.begin();
        active = true;
      }
      phase = "note";
      void (async () => {
        await setStage("full");
        if (mine !== session) return;
        place();
        const note = say(e.payload);
        face("thinking");
        host.sound("boop", 0.3);
        await nextFrame();
        void setStage("parts", [rectOf(note)]);
        note.addEventListener("click", () => mine === session && void finish());
        noteTimer = window.setTimeout(() => mine === session && void finish(), 4200);
      })();
    });
    await listen<Progress>("feed://progress", (e) => {
      if (e.payload.jobId === jobId) setProgress(e.payload.fraction, e.payload.note);
    });
    await listen<Done>("feed://done", (e) => onJobEnd(e.payload.jobId, { done: e.payload }));
    await listen<Failed>("feed://failed", (e) => onJobEnd(e.payload.jobId, { failed: e.payload }));
    await listen<{ dropped: boolean }>("feed:drag-out", (e) => onDragOutEnd(e.payload.dropped));
    await listen<string>("feed:dev", (e) => dev(e.payload));
    // Files handed over before this window was ready (Send to started the app).
    const waiting = await invoke<{ paths: string[]; source: Source } | null>("feed_ready");
    if (waiting) window.setTimeout(() => void feed(waiting.paths, waiting.source), 1200);
  }

  return {
    listen: start,
    abandon,
    onPlayer,
    closeAll,
    /** Only the music player is up: the mascot may bob along to it where it stands. */
    held: () => phase === "held",
    present,
    /** Put the card (or the circle) away. */
    close: () => void finish(),
    /** Something is up: a card, the circle, a feed. */
    busy: () => phase !== "idle" && phase !== "held",
    /** The card up now, if one is. */
    cardKind: () => (phase === "card" && cardEl ? cardKind : null),
    showPanel,
    snap,
  };
}
