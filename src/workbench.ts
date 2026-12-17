/**
 * The workbench window: sign a PDF, frame a screenshot, edit a photo. The drawing is done in
 * Rust (src-tauri/src/feed/bench.rs); this page holds the controls, asks for small previews
 * while you work and for the real thing when you save.
 */
import "@fontsource-variable/inter";
import "@fontsource/instrument-serif";
import "./styles/workbench.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { digitOf, IS_MAC } from "./keys";
import { sfx } from "./sfx/sfx";

type Tool = "sign" | "frame" | "photo";
type Child = Node | string | null | undefined | false;
type Props = Record<string, unknown>;

// Signing draws the PDF's pages, which only Windows does for now (`native::can_render_pdf`).
const TOOLS: { id: Tool; label: string }[] = [
  { id: "sign" as Tool, label: "Sign a PDF" },
  { id: "frame" as Tool, label: "Frame a screenshot" },
  { id: "photo" as Tool, label: "Edit a photo" },
].filter((t) => !(IS_MAC && t.id === "sign"));
const PICTURE = /\.(png|jpe?g|webp|bmp|gif|tiff?|avif)$/i;

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const win = getCurrentWindow();
const stage = $("stage");
const panel = $("panel");
const say = $("say");
const saveBtn = $<HTMLButtonElement>("save");
const result = $("result");

/** Build an element: `h("button", { class: "btn", onclick }, "Save")`. */
function h<K extends keyof HTMLElementTagNameMap>(tag: K, props: Props = {}, ...kids: Child[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v === undefined || v === null || v === false) continue;
    if (k.startsWith("on") && typeof v === "function") el.addEventListener(k.slice(2), v as EventListener);
    else if (k === "class") el.className = String(v);
    else if (k in el && k !== "list") (el as unknown as Props)[k] = v;
    else el.setAttribute(k, String(v));
  }
  for (const kid of kids) if (kid) el.append(kid);
  return el;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const errText = (e: unknown) => (typeof e === "string" ? e : "Something went wrong. Try again.");

// ---------- The line at the bottom ----------

function tell(text: string, kind: "" | "good" | "bad" = "") {
  say.textContent = text;
  say.className = `say ${kind}`.trim();
}

let saved: { path: string; name: string } | null = null;

function done(file: { path: string; name: string }) {
  saved = file;
  result.hidden = false;
  tell(`Saved as ${file.name}`, "good");
  sfx.play("success", { volume: 0.5 });
}

function failed(e: unknown) {
  tell(errText(e), "bad");
  sfx.play("error", { volume: 0.35 });
}

function fresh(text: string) {
  saved = null;
  result.hidden = true;
  tell(text);
}

$("reveal").addEventListener("click", () => saved && void invoke("feed_reveal", { path: saved.path }).catch(failed));
$("open").addEventListener("click", () => saved && void invoke("bench_open_file", { path: saved.path }).catch(failed));

// ---------- Small parts ----------

function group(title: string, ...kids: Child[]) {
  return h("div", { class: "group" }, h("h3", {}, title), ...kids);
}

function slider(label: string, value: number, min: number, max: number, on: (v: number) => void, rest = value) {
  const out = h("output", {}, String(Math.round(value)));
  const input = h("input", {
    type: "range",
    min: String(min),
    max: String(max),
    step: "1",
    value: String(value),
    "aria-label": label,
    title: "Double click to put it back",
    oninput: () => {
      out.textContent = input.value;
      on(Number(input.value));
    },
    ondblclick: () => {
      input.value = String(rest);
      out.textContent = input.value;
      on(rest);
    },
  });
  return h("div", { class: "row" }, h("label", {}, label), input, out);
}

/** A row of choices where one is on. */
function choices<T extends string>(kind: "seg" | "chips", items: [T, string][], value: T, on: (v: T) => void) {
  const box = h("div", { class: kind, role: "group" });
  const paint = (v: T) => box.querySelectorAll("button").forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.v === v)));
  for (const [v, label] of items) {
    const b = h("button", { type: "button", class: kind === "chips" ? "chip" : "", onclick: () => (paint(v), on(v)) }, label);
    b.dataset.v = v;
    box.append(b);
  }
  paint(value);
  return box;
}

/** Make a picture as big as fits in the stage, keeping its shape. */
function fit(pic: HTMLElement, w: number, h: number) {
  const room = stage.getBoundingClientRect();
  const s = Math.min((room.width - 36) / w, (room.height - 36) / h);
  pic.style.width = `${Math.max(40, Math.floor(w * s))}px`;
  pic.style.height = `${Math.max(40, Math.floor(h * s))}px`;
}

function dropZone(title: string, text: string, tool: Tool) {
  return h(
    "div",
    { class: "drop swap", id: "drop" },
    h("h2", {}, title),
    h("p", {}, text),
    h("button", { type: "button", class: "btn", onclick: () => void invoke<string | null>("bench_pick", { tool }).then((p) => p && show(tool, p)) }, tool === "sign" ? "Choose a PDF" : "Choose a picture"),
  );
}

// ---------- The tool on screen ----------

interface View {
  save(): Promise<{ path: string; name: string }>;
  refit?(): void;
  ready(): boolean;
}

let tool: Tool = "frame";
let view: View | null = null;
/** Bumped whenever another tool or file is shown, so late answers are dropped. */
let turn = 0;
/** The file each tool last worked on, so going to another tool and back keeps it. */
const lastPath: Partial<Record<Tool, string>> = {};

function paintTabs() {
  const tabs = $("tools");
  tabs.replaceChildren(
    ...TOOLS.map((t) =>
      h("button", { type: "button", class: "tool", role: "tab", "aria-selected": String(t.id === tool), tabIndex: t.id === tool ? 0 : -1, onclick: () => t.id !== tool && show(t.id, lastPath[t.id] ?? null) }, t.label),
    ),
  );
}

$("tools").addEventListener("keydown", (e) => {
  if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
  const i = TOOLS.findIndex((t) => t.id === tool);
  const next = TOOLS[(i + (e.key === "ArrowRight" ? 1 : TOOLS.length - 1)) % TOOLS.length].id;
  show(next, lastPath[next] ?? null);
  window.setTimeout(() => $("tools").querySelector<HTMLElement>('[aria-selected="true"]')?.focus(), 0);
});

function show(next: Tool, path: string | null) {
  tool = next;
  turn++;
  view = null;
  if (path) lastPath[next] = path;
  paintTabs();
  stage.className = "stage";
  stage.replaceChildren();
  panel.replaceChildren();
  panel.classList.remove("swap");
  void panel.offsetWidth;
  panel.classList.add("swap");
  saveBtn.disabled = true;
  if (next === "frame") void frameTool(path);
  else if (next === "photo") void photoTool(path);
  else void signTool(path);
}

async function save() {
  if (!view || saveBtn.disabled) return;
  if (!view.ready()) return;
  saveBtn.disabled = true;
  tell("Working on it");
  try {
    done(await (view.save()));
  } catch (e) {
    failed(e);
  } finally {
    saveBtn.disabled = false;
  }
}
saveBtn.addEventListener("click", () => void save());

// ---------- Frame a screenshot ----------

const GRADIENTS: [string, string][] = [
  ["#ff7a59", "#ffd0a8"],
  ["#7b5cff", "#ff8ad1"],
  ["#2f6bff", "#7fe3ff"],
  ["#16a37b", "#c9f27a"],
  ["#111110", "#4a4741"],
  ["#ff5a3c", "#ffcc4d"],
  ["#f0eeea", "#d9d4ca"],
  ["#ff9ecb", "#ffe7a8"],
];

interface Loaded {
  name: string;
  width: number;
  height: number;
  preview: string;
}

/** Ask Rust for a preview a little after the last change; only the newest answer is shown. */
function previewer(pic: HTMLElement, img: HTMLImageElement, make: () => Promise<string>, after?: () => void) {
  let timer = 0;
  let seq = 0;
  return () => {
    window.clearTimeout(timer);
    timer = window.setTimeout(async () => {
      const mine = ++seq;
      const at = turn;
      pic.classList.add("busy");
      try {
        const url = await (make());
        if (mine !== seq || at !== turn) return;
        img.src = url;
        await img.decode().catch(() => {});
        after?.();
      } catch (e) {
        if (mine === seq && at === turn) failed(e);
      } finally {
        if (mine === seq) pic.classList.remove("busy");
      }
    }, 70);
  };
}

async function openPicture(path: string | null, which: Tool, title: string, text: string): Promise<Loaded | null> {
  const at = turn;
  if (!path) {
    stage.append(dropZone(title, text, which));
    panel.append(h("p", { class: "title" }, TOOLS.find((t) => t.id === which)!.label), h("p", { class: "sub" }, "Open a picture to start. Nothing leaves this computer."));
    fresh("Drop a picture on this window, or choose one.");
    return null;
  }
  try {
    const loaded = await invoke<Loaded>("bench_load", { path });
    return at === turn ? loaded : null;
  } catch (e) {
    if (at !== turn) return null;
    delete lastPath[which];
    stage.append(dropZone(title, text, which));
    failed(e);
    return null;
  }
}

async function frameTool(path: string | null) {
  const loaded = await openPicture(path, "frame", "Frame a screenshot", "A background, room around it, round corners and a soft shadow.");
  if (!loaded || !path) return;
  const o = { background: "gradient", color: GRADIENTS[0][0], color2: GRADIENTS[0][1], angle: 135, padding: 8, radius: 3, shadow: 50 };
  const img = h("img", { class: "view", alt: "The framed picture", src: loaded.preview });
  const pic = h("div", { class: "pic bare swap" }, img);
  stage.append(pic);
  const refit = () => img.naturalWidth && fit(pic, img.naturalWidth, img.naturalHeight);
  const refresh = previewer(pic, img, () => invoke<string>("bench_preview", { tool: "frame", path, options: o }), refit);
  img.addEventListener("load", refit);

  const one = h("input", { type: "color", value: o.color, "aria-label": "First colour", oninput: () => ((o.color = one.value), paintSwatches(), refresh()) });
  const two = h("input", { type: "color", value: o.color2, "aria-label": "Second colour", oninput: () => ((o.color2 = two.value), paintSwatches(), refresh()) });
  const swatches = h("div", { class: "swatches" });
  const paintSwatches = () => swatches.querySelectorAll("button").forEach((b, i) => b.setAttribute("aria-pressed", String(GRADIENTS[i][0] === o.color && (o.background === "solid" || GRADIENTS[i][1] === o.color2))));
  GRADIENTS.forEach(([a, b], i) =>
    swatches.append(
      h("button", {
        type: "button",
        class: "swatch",
        "aria-label": `Colours ${i + 1}`,
        style: `background: linear-gradient(135deg, ${a}, ${b})`,
        onclick: () => {
          o.color = one.value = a;
          o.color2 = two.value = b;
          paintSwatches();
          refresh();
        },
      }),
    ),
  );
  const angle = slider("Angle", o.angle, 0, 360, (v) => ((o.angle = v), refresh()), 135);
  const looks = () => {
    two.hidden = o.background !== "gradient";
    angle.hidden = o.background !== "gradient";
    one.hidden = swatches.hidden = o.background === "none";
  };
  panel.append(
    h("p", { class: "title" }, "Frame"),
    h("p", { class: "sub" }, `${loaded.name}, ${loaded.width} x ${loaded.height}`),
    group(
      "Background",
      choices(
        "seg",
        [
          ["gradient", "Gradient"],
          ["solid", "Colour"],
          ["none", "None"],
        ],
        o.background,
        (v) => ((o.background = v), looks(), paintSwatches(), refresh()),
      ),
      h("div", { style: "height: 10px" }),
      swatches,
      h("div", { class: "colors" }, one, two),
      h("div", { style: "height: 10px" }),
      angle,
    ),
    group(
      "Shape",
      slider("Room", o.padding, 0, 30, (v) => ((o.padding = v), refresh()), 8),
      slider("Corners", o.radius, 0, 20, (v) => ((o.radius = v), refresh()), 3),
      slider("Shadow", o.shadow, 0, 100, (v) => ((o.shadow = v), refresh()), 50),
    ),
    h("button", { type: "button", class: "btn wide", onclick: () => void invoke<string | null>("bench_pick", { tool: "frame" }).then((p) => p && show("frame", p)) }, "Choose another picture"),
  );
  looks();
  paintSwatches();
  refresh();
  fresh("Pick a background and a shape, then save. The picture is saved as a new PNG.");
  saveBtn.disabled = false;
  view = { ready: () => true, refit, save: () => invoke("bench_save", { tool: "frame", path, options: o }) };
}

// ---------- Edit a photo ----------

const ICON = {
  left: '<svg viewBox="0 0 20 20"><path d="M4.5 9.5a6 6 0 1 1 1.8 4.3M4.5 4.5v5h5"/></svg>',
  right: '<svg viewBox="0 0 20 20"><path d="M15.5 9.5a6 6 0 1 0-1.8 4.3M15.5 4.5v5h-5"/></svg>',
  flipH: '<svg viewBox="0 0 20 20"><path d="M10 3v14M7 6l-4 4 4 4zM13 6l4 4-4 4z"/></svg>',
  flipV: '<svg viewBox="0 0 20 20"><path d="M3 10h14M6 7l4-4 4 4zM6 13l4 4 4-4z"/></svg>',
};

async function photoTool(path: string | null) {
  const loaded = await openPicture(path, "photo", "Edit a photo", "Crop, turn, and change the light and the colour.");
  if (!loaded || !path) return;
  const o = { turn: 0, flipH: false, flipV: false, crop: [0, 0, 1, 1] as [number, number, number, number], brightness: 0, contrast: 0, saturation: 0, filter: "none" };
  /** Width over height the crop is held to, or 0 for any shape. */
  let ratio = 0;
  const img = h("img", { class: "view", alt: "The photo", src: loaded.preview });
  const box = h("div", { class: "crop", tabIndex: 0, role: "group", "aria-label": "Crop box. Arrow keys move it, Shift and arrow keys change its size." });
  for (const c of ["nw", "ne", "sw", "se"]) box.append(h("span", { class: `grip ${c}`, "data-c": c }));
  const pic = h("div", { class: "pic swap" }, img, box);
  stage.append(pic);
  /** Width over height of the photo after turning. */
  const shape = () => (o.turn % 2 ? loaded.height / loaded.width : loaded.width / loaded.height);
  const refit = () => fit(pic, shape() * 1000, 1000);
  const place = () => {
    const [x, y, w, hh] = o.crop;
    Object.assign(box.style, { left: `${x * 100}%`, top: `${y * 100}%`, width: `${w * 100}%`, height: `${hh * 100}%` });
  };
  // The preview shows the whole photo; the crop box lies on top and is applied when saving.
  const refresh = previewer(pic, img, () => invoke<string>("bench_preview", { tool: "photo", path, options: { ...o, crop: [0, 0, 1, 1] } }), refit);
  /** The biggest box of the wanted shape, in the middle. */
  const applyRatio = () => {
    if (!ratio) o.crop = [0, 0, 1, 1];
    else {
      const r = ratio / shape();
      const [w, hh] = r >= 1 ? [1, 1 / r] : [r, 1];
      o.crop = [(1 - w) / 2, (1 - hh) / 2, w, hh];
    }
    place();
  };

  let drag: { c: string; x: number; y: number; start: [number, number, number, number] } | null = null;
  box.addEventListener("pointerdown", (e) => {
    drag = { c: (e.target as HTMLElement).dataset.c ?? "move", x: e.clientX, y: e.clientY, start: [...o.crop] };
    box.setPointerCapture(e.pointerId);
    e.preventDefault();
  });
  box.addEventListener("pointermove", (e) => {
    if (!drag) return;
    const r = pic.getBoundingClientRect();
    const [dx, dy] = [(e.clientX - drag.x) / r.width, (e.clientY - drag.y) / r.height];
    let [x, y, w, hh] = drag.start;
    if (drag.c === "move") {
      x = clamp(x + dx, 0, 1 - w);
      y = clamp(y + dy, 0, 1 - hh);
    } else {
      const [left, top] = [drag.c.includes("w"), drag.c.includes("n")];
      let x2 = x + w;
      let y2 = y + hh;
      if (left) x = clamp(x + dx, 0, x2 - 0.05);
      else x2 = clamp(x2 + dx, x + 0.05, 1);
      if (top) y = clamp(y + dy, 0, y2 - 0.05);
      else y2 = clamp(y2 + dy, y + 0.05, 1);
      w = x2 - x;
      hh = y2 - y;
      if (ratio) {
        // Keep the shape: the height follows the width, pinned to the corner that stays.
        const k = ratio / shape();
        let nh = w / k;
        if (nh > (top ? y2 : 1 - y)) {
          nh = top ? y2 : 1 - y;
          const nw = nh * k;
          if (left) x = x2 - nw;
          w = nw;
        }
        if (top) y = y2 - nh;
        hh = nh;
      }
    }
    o.crop = [x, y, w, hh];
    place();
  });
  const drop = () => (drag = null);
  box.addEventListener("pointerup", drop);
  box.addEventListener("pointercancel", drop);
  box.addEventListener("keydown", (e) => {
    const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (!step) return;
    e.preventDefault();
    let [x, y, w, hh] = o.crop;
    if (e.shiftKey && !ratio) {
      w = clamp(w + step[0] * 0.02, 0.05, 1 - x);
      hh = clamp(hh + step[1] * 0.02, 0.05, 1 - y);
    } else if (!e.shiftKey) {
      x = clamp(x + step[0] * 0.01, 0, 1 - w);
      y = clamp(y + step[1] * 0.01, 0, 1 - hh);
    }
    o.crop = [x, y, w, hh];
    place();
  });

  const turnBy = (n: number) => {
    o.turn = (o.turn + n + 4) % 4;
    applyRatio();
    refit();
    refresh();
  };
  const iconBtn = (svg: string, label: string, on: () => void) => {
    const b = h("button", { type: "button", class: "btn", "aria-label": label, title: label, onclick: on });
    b.innerHTML = svg;
    return b;
  };
  const sliders = h("div");
  const paintSliders = () =>
    sliders.replaceChildren(
      slider("Brightness", o.brightness, -100, 100, (v) => ((o.brightness = v), refresh()), 0),
      slider("Contrast", o.contrast, -100, 100, (v) => ((o.contrast = v), refresh()), 0),
      slider("Colour", o.saturation, -100, 100, (v) => ((o.saturation = v), refresh()), 0),
    );
  const filters = h("div");
  const paintFilters = () =>
    filters.replaceChildren(
      choices(
        "chips",
        [
          ["none", "None"],
          ["mono", "Mono"],
          ["sepia", "Sepia"],
          ["warm", "Warm"],
          ["cool", "Cool"],
          ["fade", "Fade"],
          ["vivid", "Vivid"],
        ],
        o.filter,
        (v) => ((o.filter = v), refresh()),
      ),
    );
  const shapes = h("div");
  const paintShapes = () =>
    shapes.replaceChildren(
      choices(
        "chips",
        [
          ["0", "All of it"],
          ["1", "1:1"],
          ["0.8", "4:5"],
          ["1.7778", "16:9"],
          ["0.5625", "9:16"],
          ["1.5", "3:2"],
        ],
        String(ratio),
        (v) => ((ratio = Number(v)), applyRatio()),
      ),
    );
  paintSliders();
  paintFilters();
  paintShapes();
  panel.append(
    h("p", { class: "title" }, "Photo"),
    h("p", { class: "sub" }, `${loaded.name}, ${loaded.width} x ${loaded.height}`),
    group("Crop", shapes),
    group(
      "Turn",
      h("div", { class: "icons" }, iconBtn(ICON.left, "Turn left", () => turnBy(-1)), iconBtn(ICON.right, "Turn right", () => turnBy(1)), iconBtn(ICON.flipH, "Flip sideways", () => ((o.flipH = !o.flipH), refresh())), iconBtn(ICON.flipV, "Flip upside down", () => ((o.flipV = !o.flipV), refresh()))),
    ),
    group("Light and colour", sliders),
    group("Filter", filters),
    h(
      "button",
      {
        type: "button",
        class: "btn wide",
        onclick: () => {
          Object.assign(o, { turn: 0, flipH: false, flipV: false, brightness: 0, contrast: 0, saturation: 0, filter: "none" });
          ratio = 0;
          applyRatio();
          paintSliders();
          paintFilters();
          paintShapes();
          refit();
          refresh();
        },
      },
      "Start again",
    ),
  );
  refit();
  place();
  fresh("Drag the box to crop. The photo you opened is never changed.");
  saveBtn.disabled = false;
  view = { ready: () => true, refit, save: () => invoke("bench_save", { tool: "photo", path, options: o }) };
}

// ---------- Sign a PDF ----------

const SCRIPTS: [string, string][] = [
  ['"Segoe Script", "Snell Roundhand", cursive', "Flowing"],
  ['"Lucida Handwriting", "Bradley Hand", cursive', "Round"],
  ['"Brush Script MT", "Apple Chancery", cursive', "Brush"],
];
const INKS: [string, string][] = [
  ["#14141a", "Black"],
  ["#1b3fae", "Blue"],
];

async function signTool(path: string | null) {
  const at = turn;
  if (!path) {
    stage.append(dropZone("Sign a PDF", "Draw or type your signature, then put it where it belongs.", "sign"));
    panel.append(h("p", { class: "title" }, "Sign a PDF"), h("p", { class: "sub" }, "Open a PDF to start. Your signature stays on this computer."));
    fresh("Drop a PDF on this window, or choose one.");
    return;
  }
  interface Page {
    url: string;
    width: number;
    height: number;
    count: number;
  }
  let page = 1;
  let info: Page;
  try {
    info = await invoke<Page>("bench_page", { path, page });
  } catch (e) {
    if (at !== turn) return;
    delete lastPath.sign;
    stage.append(dropZone("Sign a PDF", "Draw or type your signature, then put it where it belongs.", "sign"));
    return failed(e);
  }
  if (at !== turn) return;

  /** The signature as a PNG address, and its place on the page (parts of the page). */
  let ink: string | null = null;
  const spot = { x: 0.56, y: 0.8, w: 0.3, h: 0.08 };
  const img = h("img", { class: "view", alt: "The page", src: info.url });
  const mark = h("div", { class: "ink", hidden: true, tabIndex: 0, role: "group", "aria-label": "Your signature. Arrow keys move it, Shift and arrow keys change its size." }, h("img", { alt: "" }), h("span", { class: "grip se", "data-c": "se" }));
  const pic = h("div", { class: "pic swap" }, img, mark);
  const prev = h("button", { type: "button", "aria-label": "Page before", onclick: () => void go(page - 1) }, "‹");
  const next = h("button", { type: "button", "aria-label": "Next page", onclick: () => void go(page + 1) }, "›");
  const where = h("span", {});
  stage.append(pic, h("div", { class: "pages" }, prev, where, next));
  const refit = () => fit(pic, info.width, info.height);
  const place = () => Object.assign(mark.style, { left: `${spot.x * 100}%`, top: `${spot.y * 100}%`, width: `${spot.w * 100}%`, height: `${spot.h * 100}%` });
  const paintPages = () => {
    where.textContent = `Page ${page} of ${info.count}`;
    prev.disabled = page <= 1;
    next.disabled = page >= info.count;
  };
  async function go(n: number) {
    if (n < 1 || n > info.count) return;
    try {
      const got = await invoke<Page>("bench_page", { path, page: n });
      if (at !== turn) return;
      info = got;
      page = n;
      img.src = got.url;
      refit();
      paintPages();
    } catch (e) {
      failed(e);
    }
  }
  /** Use a signature: show it on the page at its own shape. */
  const use = (url: string) => {
    const probe = new Image();
    probe.onload = () => {
      ink = url;
      (mark.firstElementChild as HTMLImageElement).src = url;
      const pageShape = info.width / info.height;
      spot.h = clamp((spot.w * pageShape * probe.naturalHeight) / probe.naturalWidth, 0.01, 0.5);
      spot.x = clamp(spot.x, 0, 1 - spot.w);
      spot.y = clamp(spot.y, 0, 1 - spot.h);
      mark.hidden = false;
      place();
      saveBtn.disabled = false;
      fresh("Drag the signature to its place. Pull the corner to change its size.");
    };
    probe.src = url;
  };

  let drag: { size: boolean; x: number; y: number; start: typeof spot } | null = null;
  mark.addEventListener("pointerdown", (e) => {
    drag = { size: (e.target as HTMLElement).dataset.c === "se", x: e.clientX, y: e.clientY, start: { ...spot } };
    mark.setPointerCapture(e.pointerId);
    e.preventDefault();
  });
  const resize = (w: number) => {
    const shape = spot.h / spot.w;
    spot.w = clamp(w, 0.04, Math.min(1 - spot.x, (1 - spot.y) / shape));
    spot.h = spot.w * shape;
  };
  mark.addEventListener("pointermove", (e) => {
    if (!drag) return;
    const r = pic.getBoundingClientRect();
    const [dx, dy] = [(e.clientX - drag.x) / r.width, (e.clientY - drag.y) / r.height];
    if (drag.size) resize(drag.start.w + dx);
    else {
      spot.x = clamp(drag.start.x + dx, 0, 1 - spot.w);
      spot.y = clamp(drag.start.y + dy, 0, 1 - spot.h);
    }
    place();
  });
  const drop = () => (drag = null);
  mark.addEventListener("pointerup", drop);
  mark.addEventListener("pointercancel", drop);
  mark.addEventListener("keydown", (e) => {
    const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (!step) return;
    e.preventDefault();
    if (e.shiftKey) resize(spot.w + (step[0] - step[1]) * 0.01);
    else {
      spot.x = clamp(spot.x + step[0] * 0.005, 0, 1 - spot.w);
      spot.y = clamp(spot.y + step[1] * 0.005, 0, 1 - spot.h);
    }
    place();
  });

  // Draw.
  let color = INKS[0][0];
  const pad = h("canvas", { class: "pad", width: 880, height: 300, "aria-label": "Draw your signature here" });
  const ctx = pad.getContext("2d")!;
  let last: { x: number; y: number; t: number; w: number } | null = null;
  let drawn = false;
  const at2 = (e: PointerEvent) => {
    const r = pad.getBoundingClientRect();
    return { x: ((e.clientX - r.left) / r.width) * pad.width, y: ((e.clientY - r.top) / r.height) * pad.height };
  };
  pad.addEventListener("pointerdown", (e) => {
    pad.setPointerCapture(e.pointerId);
    last = { ...at2(e), t: e.timeStamp, w: 5 };
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.arc(last.x, last.y, 2.4, 0, Math.PI * 2);
    ctx.fill();
    drawn = true;
  });
  pad.addEventListener("pointermove", (e) => {
    if (!last) return;
    const p = at2(e);
    const speed = Math.hypot(p.x - last.x, p.y - last.y) / Math.max(1, e.timeStamp - last.t);
    // A quick stroke is thinner, like a pen. The width changes slowly so the line stays smooth.
    const w = last.w + (clamp(6.5 - speed * 1.6, 2.2, 6.5) - last.w) * 0.25;
    ctx.strokeStyle = color;
    ctx.lineCap = ctx.lineJoin = "round";
    ctx.lineWidth = w;
    ctx.beginPath();
    ctx.moveTo(last.x, last.y);
    ctx.lineTo(p.x, p.y);
    ctx.stroke();
    last = { ...p, t: e.timeStamp, w };
  });
  const lift = () => {
    if (last && drawn) use(pad.toDataURL("image/png"));
    last = null;
  };
  pad.addEventListener("pointerup", lift);
  pad.addEventListener("pointercancel", lift);
  const clear = () => {
    ctx.clearRect(0, 0, pad.width, pad.height);
    drawn = false;
  };

  // Type.
  let script = SCRIPTS[0][0];
  const typed = h("input", { type: "text", placeholder: "Your name", maxLength: 60, "aria-label": "Your name", oninput: () => write() });
  function write() {
    const text = typed.value.trim();
    if (!text) return;
    const c = document.createElement("canvas");
    const size = 120;
    const g = c.getContext("2d")!;
    g.font = `${size}px ${script}`;
    c.width = Math.ceil(g.measureText(text).width + size);
    c.height = Math.ceil(size * 1.9);
    g.font = `${size}px ${script}`;
    g.fillStyle = color;
    g.textBaseline = "middle";
    g.fillText(text, size / 2, c.height / 2);
    use(c.toDataURL("image/png"));
  }

  // Kept signatures.
  const kept = h("div", { class: "sigs" });
  async function paintKept() {
    const sigs = await invoke<{ id: string; url: string }[]>("bench_signatures").catch(() => []);
    kept.replaceChildren(
      ...sigs.map((s) =>
        h(
          "div",
          { class: "sig", role: "button", tabIndex: 0, "aria-label": "Use this signature", onclick: () => use(s.url), onkeydown: (e: KeyboardEvent) => (e.key === "Enter" || e.key === " ") && use(s.url) },
          h("img", { src: s.url, alt: "" }),
          h(
            "button",
            {
              type: "button",
              class: "forget",
              "aria-label": "Forget this signature",
              onclick: (e: Event) => {
                e.stopPropagation();
                void invoke("bench_signature_forget", { id: s.id }).then(paintKept);
              },
            },
            "×",
          ),
        ),
      ),
    );
    if (!sigs.length) kept.append(h("p", { class: "sub", style: "grid-column: 1 / -1; margin: 0" }, "None yet. Draw or type one and keep it."));
  }

  const body = h("div");
  const mode = (m: string) => {
    if (m === "draw") body.replaceChildren(pad, h("div", { style: "height: 8px" }), h("button", { type: "button", class: "btn small", onclick: clear }, "Clear"));
    else if (m === "type") body.replaceChildren(h("label", { class: "field" }, h("span", {}, "Your name"), typed), h("div", { style: "height: 8px" }), choices("chips", SCRIPTS, script, (v) => ((script = v), write())));
    else {
      body.replaceChildren(kept);
      void paintKept();
    }
  };
  panel.append(
    h("p", { class: "title" }, "Sign"),
    h("p", { class: "sub" }, path.split(/[\\/]/).pop() ?? ""),
    group(
      "Signature",
      choices(
        "seg",
        [
          ["draw", "Draw"],
          ["type", "Type"],
          ["kept", "Kept"],
        ],
        "draw",
        mode,
      ),
      h("div", { style: "height: 10px" }),
      body,
    ),
    group("Ink", choices("chips", INKS, color, (v) => ((color = v), typed.value.trim() && write()))),
    h(
      "button",
      {
        type: "button",
        class: "btn wide",
        onclick: () => {
          if (!ink) return tell("Draw or type your signature first.", "bad");
          void invoke("bench_signature_keep", { png: ink })
            .then(() => tell("Kept on this computer for next time.", "good"))
            .catch(failed);
        },
      },
      "Keep this signature",
    ),
  );
  mode("draw");
  refit();
  paintPages();
  fresh("Draw your signature in the box, or type it.");
  view = {
    refit,
    ready: () => {
      if (!ink) tell("Draw or type your signature first.", "bad");
      return !!ink;
    },
    save: () => invoke("bench_save", { tool: "sign", path, options: { page, ...spot }, signature: ink }),
  };
}

// ---------- The window ----------

interface Start {
  tool: Tool;
  path: string | null;
  sound: boolean;
}

/** Open a file dropped on the window with the tool that fits it. */
function take(path: string) {
  const canSign = TOOLS.some((t) => t.id === "sign");
  if (/\.pdf$/i.test(path) && canSign) show("sign", path);
  else if (/\.pdf$/i.test(path)) tell("Signing a PDF works on Windows for now. I can frame a picture or edit a photo.", "bad");
  else if (PICTURE.test(path)) show(tool === "photo" ? "photo" : "frame", path);
  else tell(canSign ? "I can open a PDF to sign, or a picture to frame or edit." : "I can open a picture to frame or edit.", "bad");
}

window.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
    e.preventDefault();
    void save();
  } else if (e.altKey && !e.ctrlKey && !e.metaKey && digitOf(e) >= 1 && digitOf(e) <= TOOLS.length) {
    // By the key's place, not its letter: Option with a digit types a sign on a Mac.
    e.preventDefault();
    const t = TOOLS[digitOf(e) - 1].id;
    show(t, lastPath[t] ?? null);
  } else if (e.key === "Escape" && !(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement)) {
    void win.close();
  }
});
window.addEventListener("resize", () => view?.refit?.());
window.addEventListener("contextmenu", (e) => e.preventDefault());

async function main() {
  const s = await invoke<Start>("bench_start");
  sfx.setMuted(!s.sound);
  window.addEventListener("pointerdown", () => void sfx.unlock(), { once: true });
  show(TOOLS.some((t) => t.id === s.tool) ? s.tool : "frame", s.path);
  await listen<{ tool: Tool; path: string | null }>("bench:open", (e) => show(e.payload.tool, e.payload.path ?? lastPath[e.payload.tool] ?? null));
  await getCurrentWebview().onDragDropEvent((e) => {
    const zone = document.getElementById("drop");
    if (e.payload.type === "over" || e.payload.type === "enter") zone?.classList.add("over");
    else zone?.classList.remove("over");
    if (e.payload.type === "drop" && e.payload.paths[0]) take(e.payload.paths[0]);
  });
  // Show the window once the first picture of it is drawn, so it never flashes white.
  requestAnimationFrame(() => requestAnimationFrame(() => void win.show().then(() => win.setFocus())));
}

void main();
