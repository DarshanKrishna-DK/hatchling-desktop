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
import { CIRCLE_ACTIONS } from "./circle";
import type { SfxName } from "./sfx/sfx";
import type { MascotEl, StageLike } from "./shared";

// ---------- What the Rust side sends (src-tauri/src/feed/mod.rs and jobs.rs) ----------

type Kind = "pdf" | "image" | "svg" | "csv" | "json" | "markdown" | "zip" | "folder" | "video" | "audio" | "text" | "other";
interface Item {
  path: string;
  name: string;
  kind: Kind;
  size: number;
}
type OptSpec =
  | { kind: "choice"; id: string; label: string; choices: { value: string; label: string }[]; default: string; list?: boolean }
  | { kind: "text"; id: string; label: string; placeholder: string; hint: string; secret?: boolean; optional?: boolean }
  | { kind: "order"; id: string; label: string; hint: string };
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
}

export interface CircleState {
  /** The pinned actions, in order (six at most). */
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

const WANDER_NAMES = { never: "Never", sometimes: "Now and then", often: "Often" } as const;

type Phase = "idle" | "eating" | "ring" | "working" | "card" | "note";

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
/** A fan left alone this long closes, and the mascot gives the files back. */
const RING_IDLE_MS = 30_000;
/** A result card left alone this long goes away (the file stays where it was saved). */
const CARD_IDLE_MS = 120_000;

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
  "pdf.order": "Sorting pages",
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
  "make.gradient": "Mixing",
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
    // The engine leaves a face it faded out (at the end of a move's cross-fade) at nothing; set
    // straight back without a fade, that face showed no mouth. Put its parts back to full.
    // (Fixed for good in get-hatchling's face.ts; this keeps older engines right.)
    const f = (m as unknown as { face?: FaceParts } | undefined)?.face;
    if (f && !f.trans && f.current) for (const mat of f.current.fade ?? []) mat.opacity = mat.userData?.baseOpacity ?? mat.opacity;
    host.bump(900);
  }

  /** The bits of the engine's face that `face` puts right (not part of its typed API). */
  interface FaceParts {
    trans: unknown;
    current?: { fade?: { opacity: number; userData?: { baseOpacity?: number } }[] };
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
    if (phase === "working" || phase === "eating") return void refuse();
    // A click on the mascot while its circle is open closes it again.
    if (here && phase === "ring" && !paths.length) return void finish();
    if (here && phase !== "idle") return;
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
    await makeRoom(ringNeed());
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
      lofi: c.music ? { label: "Pause", hint: "Pause the music", icon: "pause", on: true, run: act("lofi") } : { label: "Play lofi", hint: "Soft music while you work", icon: "music", run: act("lofi") },
      make: { label: "Make", hint: "A QR code, a password, a colour, a gradient", icon: "make", run: () => void openMake(reopen) },
      workbench: { label: "Workbench", hint: "Sign a PDF, frame a screenshot, edit a photo", icon: "bench", run: () => void openBench("frame") },
      wave: { label: "Wave", hint: "Say hello", icon: "wave", run: act("wave") },
      dance: { label: "Dance", hint: "A little dance", icon: "dance", run: act("dance") },
      celebrate: { label: "Celebrate", hint: "Something went well", icon: "party", run: act("celebrate") },
      nap: { label: "Nap", hint: "Sleep until you come back", icon: "moon", run: act("nap") },
      walk: { label: "Walk", hint: "A few steps out and back again", icon: "walk", run: act("walk") },
      watch: { label: "Watch with me", hint: c.watch ? "On. I react to what you watch" : "Off. Turn it on and I watch along", icon: "watch", on: c.watch, run: act("watch") },
      wander: { label: "Wander", hint: `${WANDER_NAMES[c.wander]}. How often I stroll by myself`, icon: "compass", run: () => openWander(reopen) },
      mascot: { label: "Change mascot", hint: "Pick another mascot in Settings", icon: "mascot", run: ask("settings") },
      settings: { label: "Settings", hint: "Change your mascot and how it works", icon: "settings", run: ask("settings") },
      corner: { label: "Go to the corner", hint: "Back to the corner of the screen", icon: "corner", run: ask("corner") },
      hide: { label: "Hide", hint: "Go away for an hour", icon: "hide", quiet: true, run: ask("hide") },
    };
    for (const id of Object.keys(all)) all[id].run = counted(id, all[id].run);
    return all;
  }

  /** The circle: the pinned actions around the mascot, and "..." for everything else. */
  function openCircle(copied: number, top: string) {
    const c = host.circle();
    const reopen = () => openCircle(copied, top);
    const all = circleItems(copied, reopen);
    let pinned = c.pinned.filter((id) => all[id]).slice(0, 6);
    // Most used first, when asked for. Equal counts keep the order that was chosen.
    if (c.smart) pinned = pinned.map((id, i) => ({ id, i })).sort((a, b) => (c.uses[b.id] ?? 0) - (c.uses[a.id] ?? 0) || a.i - b.i).map((p) => p.id);
    const rest = CIRCLE_ACTIONS.filter((id) => !pinned.includes(id));
    const list: RingItem[] = pinned.map((id) => all[id]);
    if (rest.length) list.push({ label: "More", hint: "Everything else I can do", icon: "more", quiet: true, run: () => openRest(rest.map((id) => all[id]), top, reopen) });
    homeFan = reopen;
    showRing(list, top, giveBack);
  }

  /** The list behind "...": every action that is not pinned, by name. */
  function openRest(rest: RingItem[], top: string, back: () => void) {
    const state = (i: RingItem) => (i.on === undefined ? i.label : `${i.label}: ${i.on ? "on" : "off"}`);
    const list: RingItem[] = rest.map((i) => ({ ...i, label: state(i), row: true, quiet: false, caption: [i.label, i.hint] }));
    list.push({ label: "Back", hint: "Back to the circle", icon: "back", quiet: true, at: -78, run: back });
    const mine = session;
    void makeRoom({ ...ringNeed(), t: -(150 + Math.min(rest.length, 9) * 34) }).then(() => {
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
    list.push({ label: "Back", hint: "Back to the circle", icon: "back", quiet: true, run: back });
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
  let ringOpenedAt = 0;
  /** What Esc does on this page: go back a page, or give the files back. */
  let onBack: () => void = () => {};
  let inputEl: HTMLInputElement | null = null;
  /** Keys for a panel in the fan (the page strip). Returns true when it took the key. */
  let panelKeys: ((e: KeyboardEvent) => boolean) | null = null;
  /** Dev builds: set the order in the page strip. */
  let devOrder: ((value: string) => void) | null = null;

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
    panelKeys = null;
    devOrder = null;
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
  function showRing(list: RingItem[], top: string, back: () => void, first = 0) {
    clearRing(ringEl !== null);
    phase = "ring";
    items = list;
    onBack = back;
    place();
    const ring = h("div", "feed-ring");
    ring.setAttribute("role", "menu");
    ring.setAttribute("aria-label", "What to do with these files");
    // A click on the empty stage around the buttons gives the files back.
    const backdrop = h("div", "feed-backdrop");
    backdrop.addEventListener("pointerdown", (e) => {
      if (e.target === backdrop) giveBack();
    });
    ring.append(backdrop);
    const pill = list.some((i) => i.pill);
    const where = slots(list.length, pill);
    // Choices with long names sit in a short list above the mascot.
    const panel = list.some((i) => i.row) ? h("div", "feed-list") : null;
    if (panel) ring.append(panel);
    list.forEach((item, i) => {
      if (item.row && panel) {
        const b = h("button", `feed-item row${item.primary ? " primary" : ""}`);
        b.type = "button";
        b.setAttribute("role", "menuitem");
        b.tabIndex = -1;
        b.append(h("span", "feed-row-name", item.label));
        if (i < 9) b.append(h("span", "feed-key", String(i + 1)));
        b.addEventListener("pointerenter", () => setFocus(i, true));
        b.addEventListener("click", () => choose(i));
        panel.append(b);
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
      const b = h("button", `feed-item${item.pill ? " pill" : ""}${item.primary ? " primary" : ""}${item.quiet ? " quiet" : ""}${item.on ? " on" : ""}`);
      if (item.on !== undefined) b.setAttribute("aria-pressed", String(item.on));
      b.type = "button";
      b.setAttribute("role", "menuitem");
      b.setAttribute("aria-label", `${item.label}. ${item.hint}`);
      b.tabIndex = -1;
      if (item.pill) b.append(h("span", "feed-pill-text", item.label));
      else b.append(icon(item.icon ?? "file"));
      if (i < 9) b.append(h("span", "feed-key", String(i + 1)));
      b.addEventListener("pointerenter", () => setFocus(i, true));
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
    focus = -1;
    setFocus(Math.min(first, list.length - 1), true);
    ringOpenedAt = performance.now();
    host.sound("bloom", 0.3);
    host.bump(900);
    if (!reduced() && !calm()) squash([[1, 1], [1.08, 0.92, 0.3], [0.97, 1.04, 0.65], [1, 1]], 320);
    // Take the keyboard, so arrows, numbers, Enter and Esc work straight away.
    if (!devNoFocus) void host.win.setFocus().catch(() => {});
    armRingTimer();
  }

  function armRingTimer() {
    window.clearTimeout(ringTimer);
    ringTimer = window.setTimeout(() => {
      if (phase === "ring") giveBack();
    }, RING_IDLE_MS);
  }

  function setFocus(i: number, silent = false) {
    if (!ringEl || i < 0 || i >= items.length) return;
    const buttons = ringEl.querySelectorAll<HTMLButtonElement>(".feed-item");
    if (focus !== i) {
      buttons.forEach((b, k) => b.classList.toggle("focus", k === i));
      focus = i;
      if (!silent) host.sound("click", 0.14);
      // The mascot looks at the button in question.
      const slot = buttons[i]?.parentElement;
      if (items[i].row) {
        lookAt(0, -150);
        buttons[i]?.scrollIntoView({ block: "nearest" });
      } else if (slot) lookAt(Number(slot.dataset.x) * 0.9, Number(slot.dataset.y) * 0.9);
    }
    const top = captionEl?.firstElementChild?.textContent ?? "";
    const [strong, rest] = items[i].caption ?? [items[i].label, items[i].hint];
    setCaption(top, strong, rest);
    armRingTimer();
  }

  /** Move along the fan: -1 to the left, +1 to the right. */
  function moveFocus(dir: -1 | 1) {
    if (!items.length) return;
    // A list is walked from top to bottom.
    if (items.some((i) => i.row)) return void setFocus((Math.max(0, focus) + dir + items.length) % items.length);
    const where = slots(items.length, items.some((i) => i.pill));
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
    if (b && !reduced()) b.animate([{ transform: "scale(1.1)" }, { transform: "scale(0.86)", offset: 0.4 }, { transform: "scale(1.16)" }], { duration: 200, easing: "ease-out" });
    window.setTimeout(() => item.run(), reduced() ? 0 : 130);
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
    if (opt.kind === "order") return void pickOrder(action, opt, back, next);
    // A short text answer (which pages, a password): a field at the top of the fan.
    showRing([{ ...backItem, at: -62 }], action.label, back);
    const field = h("form", "feed-field");
    const input = h("input");
    input.type = opt.secret ? "password" : "text";
    input.placeholder = opt.placeholder;
    input.setAttribute("aria-label", opt.label);
    input.autocomplete = opt.secret ? "new-password" : "off";
    input.spellcheck = false;
    field.append(input);
    if (opt.secret) {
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
    field.addEventListener("submit", (e) => {
      e.preventDefault();
      // A password is used just as it was typed.
      const value = opt.secret ? input.value : input.value.trim();
      if (!value && !opt.optional) return void field.animate([{ transform: "translate(-50%, -50%)" }, { transform: "translate(calc(-50% - 5px), -50%)" }, { transform: "translate(calc(-50% + 5px), -50%)" }, { transform: "translate(-50%, -50%)" }], { duration: 220 });
      host.sound("pop", 0.35);
      // What was typed leaves the page with the field.
      input.value = "";
      next(value);
    });
    input.addEventListener("input", armRingTimer);
    ringEl?.append(field);
    inputEl = input;
    setCaption(action.label, opt.label, `${opt.hint}. Enter to go`);
    window.setTimeout(() => input.focus(), 60);
  }

  /** Put the pages of a PDF in a new order: a strip of small pages to drag or move with the keys. */
  function pickOrder(action: Action, opt: Extract<OptSpec, { kind: "order" }>, back: () => void, next: (value: string) => void) {
    const mine = session;
    const file = paths[0];
    void (async () => {
      await makeRoom({ ...ringNeed(), t: -400 });
      if (mine !== session) return;
      place();
      showRing([{ label: "Back", hint: "Pick something else", icon: "back", quiet: true, at: -84, run: back }], action.label, back);
      const strip = h("div", "feed-strip");
      const grid = h("div", "feed-strip-grid");
      grid.setAttribute("role", "listbox");
      grid.setAttribute("aria-label", opt.label);
      const go = h("button", "feed-strip-go");
      go.type = "button";
      go.append(h("span", "", "Save this order"), icon("go", 15));
      strip.append(grid, go);
      ringEl?.append(strip);
      setCaption(action.label, opt.label, opt.hint);
      const data = await invoke<{ count: number; thumbs: string[] }>("feed_page_thumbs", { path: file }).catch(() => ({ count: 0, thumbs: [] as string[] }));
      if (mine !== session || !strip.isConnected) return;
      if (data.count === 0 || data.count > data.thumbs.length) {
        // Too many pages to show (or no pictures of them): type the order.
        strip.remove();
        return void pick({ ...action, options: [{ kind: "text", id: opt.id, label: opt.label, placeholder: "3, 1, 2", hint: "Every page, in the order you want" }] }, 0, {});
      }
      let order = Array.from({ length: data.count }, (_, i) => i + 1);
      let at = 0;
      const tiles = new Map<number, HTMLButtonElement>();
      for (const n of order) {
        const tile = h("button", "feed-page");
        tile.type = "button";
        tile.setAttribute("role", "option");
        const img = h("img");
        img.src = data.thumbs[n - 1];
        img.alt = "";
        img.draggable = false;
        tile.append(img, h("span", "", String(n)));
        tiles.set(n, tile);
      }
      const paint = (moved?: number) => {
        // Keep each tile, so a moved page slides from where it was.
        const before = new Map(order.map((n) => [n, tiles.get(n)!.getBoundingClientRect()]));
        grid.replaceChildren(...order.map((n) => tiles.get(n)!));
        order.forEach((n, i) => {
          const tile = tiles.get(n)!;
          tile.classList.toggle("focus", i === at);
          tile.setAttribute("aria-selected", String(i === at));
          tile.setAttribute("aria-label", `Page ${n}, now in place ${i + 1}`);
          const was = before.get(n)!;
          const now = tile.getBoundingClientRect();
          if (!reduced() && was.width && (was.left !== now.left || was.top !== now.top)) {
            tile.animate([{ transform: `translate(${was.left - now.left}px, ${was.top - now.top}px)` }, { transform: "none" }], { duration: n === moved ? 0 : 220, easing: EASE });
          }
        });
        tiles.get(order[at])?.scrollIntoView({ block: "nearest" });
        armRingTimer();
      };
      const move = (from: number, to: number) => {
        if (to < 0 || to >= order.length || from === to) return;
        const [n] = order.splice(from, 1);
        order.splice(to, 0, n);
        at = to;
        host.sound("click", 0.14);
        paint(n);
      };
      const submit = () => {
        if (order.every((n, i) => n === i + 1)) {
          return void strip.animate([{ transform: "translate(-50%, 0)" }, { transform: "translate(calc(-50% - 5px), 0)" }, { transform: "translate(calc(-50% + 5px), 0)" }, { transform: "translate(-50%, 0)" }], { duration: 220 });
        }
        host.sound("pop", 0.35);
        next(order.join(","));
      };
      go.addEventListener("click", submit);
      // Drag a page over another to put it there.
      let dragging: number | null = null;
      grid.addEventListener("pointerdown", (e) => {
        const tile = (e.target as HTMLElement).closest<HTMLButtonElement>(".feed-page");
        if (!tile) return;
        const i = order.findIndex((n) => tiles.get(n) === tile);
        at = i;
        dragging = order[i];
        tile.classList.add("held");
        grid.setPointerCapture(e.pointerId);
        paint();
      });
      grid.addEventListener("pointermove", (e) => {
        if (dragging === null) return;
        const over = (document.elementsFromPoint(e.clientX, e.clientY).find((x) => x.classList.contains("feed-page")) as HTMLButtonElement | undefined) ?? null;
        if (!over || over === tiles.get(dragging)) return;
        move(order.indexOf(dragging), order.findIndex((n) => tiles.get(n) === over));
      });
      const drop = () => {
        if (dragging !== null) tiles.get(dragging)?.classList.remove("held");
        dragging = null;
      };
      grid.addEventListener("pointerup", drop);
      grid.addEventListener("pointercancel", drop);
      panelKeys = (e) => {
        const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : e.key === "ArrowDown" ? 6 : e.key === "ArrowUp" ? -6 : 0;
        if (step && e.shiftKey) move(at, Math.max(0, Math.min(order.length - 1, at + step)));
        else if (step) {
          at = Math.max(0, Math.min(order.length - 1, at + step));
          paint();
        } else if (e.key === "Enter") submit();
        else return false;
        return true;
      };
      devOrder = (value) => {
        order = value.split(",").map(Number);
        paint();
      };
      paint();
      setCaption(action.label, opt.label, "Drag a page, or Shift and the arrow keys. Enter to save");
    })();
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
    if (!old) return;
    if (fast || reduced()) return void old.remove();
    old.animate([{ opacity: 1, transform: "translate(-50%, 0) scale(1)" }, { opacity: 0, transform: "translate(-50%, 8px) scale(0.94)" }], { duration: 180, easing: "ease-in", fill: "forwards" });
    window.setTimeout(() => old.remove(), 190);
  }

  function armCardTimer() {
    window.clearTimeout(cardTimer);
    cardTimer = window.setTimeout(() => {
      if (phase === "card" && !draggingOut) void finish();
    }, CARD_IDLE_MS);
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
            armCardTimer();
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
    if (!dropped || phase !== "card") return armCardTimer();
    // It landed somewhere: the card has done its job.
    host.sound("pop", 0.3);
    host.play("wave");
    host.bump(1800);
    window.setTimeout(() => void finish(), 500);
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
    armCardTimer();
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

  /** Put everything away and let the mascot get on with its life. */
  async function finish() {
    const mine = ++session;
    phase = "idle";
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
      if (panelKeys?.(e)) return void e.preventDefault();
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
      if (e.key === "Escape") {
        e.preventDefault();
        void finish();
      } else if (e.key === "Enter" && phase === "card" && cardFiles.length) {
        e.preventDefault();
        void invoke("feed_reveal", { path: cardFiles[0] }).catch(() => {});
      }
    }
  });

  // The user went to another window while the fan was open: give the files back.
  void host.win
    .onFocusChanged(({ payload: focused }) => {
      if (!focused && phase === "ring" && !devNoFocus && performance.now() - ringOpenedAt > 700) giveBack();
    })
    .catch(() => {});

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
    } else if (cmd === "order" && devOrder) {
      devOrder(arg);
    } else if (cmd === "submit" && panelKeys) {
      panelKeys(new KeyboardEvent("keydown", { key: "Enter" }));
    } else if (cmd === "close") {
      void finish();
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

  return { listen: start, abandon };
}
