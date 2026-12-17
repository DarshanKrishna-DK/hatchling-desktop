/**
 * Screenshot buddy, the mascot's side: the snap when the picture is taken, then a card with
 * the picture and what to do with it. The picking itself happens in the screen windows
 * (src/shot/overlay.ts) and the saving in the app (src-tauri/src/shot.rs).
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "../styles/helpers.css";
import { icon } from "../feed-icons";
import { IS_MAC } from "../keys";

export interface Shot {
  path: string;
  name: string;
  folder: string;
  width: number;
  height: number;
  size: number;
  thumb: string | null;
  copied: boolean;
}

interface CardUi {
  closeButton(): HTMLButtonElement;
  refit(): void;
  nod(): void;
}

export interface ShotFeed {
  showPanel(build: (ui: CardUi & { close(): void }) => HTMLDivElement, opts?: { files?: string[]; thumb?: string }): Promise<void>;
  snap(): void;
}

function h<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = ""): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

function humanSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`;
}

function button(text: string, iconName: string, cls: string, onClick: (label: HTMLSpanElement) => void) {
  const b = h("button", cls);
  b.type = "button";
  const label = h("span", "", text);
  b.append(icon(iconName, 14), label);
  b.addEventListener("click", () => onClick(label));
  return b;
}

/** Say something on a button for a moment. */
function flash(label: HTMLSpanElement, text: string) {
  const was = label.dataset.was ?? label.textContent ?? "";
  label.dataset.was = was;
  label.textContent = text;
  window.clearTimeout(Number(label.dataset.timer ?? 0));
  label.dataset.timer = String(window.setTimeout(() => (label.textContent = was), 1600));
}

export function buildShotCard(s: Shot, ui: CardUi, sound: (name: "click" | "error", volume: number) => void): HTMLDivElement {
  const card = h("div", "feed-card file shot");
  card.setAttribute("role", "group");
  card.setAttribute("aria-label", "Screenshot");
  card.title = "Drag this into any app";

  const top = h("div", "feed-card-head");
  const title = h("strong", "feed-card-title");
  title.append(icon("check", 15), document.createTextNode(s.copied ? "Saved and copied" : "Saved"));
  top.append(title, ui.closeButton());

  const pic = h("div", "shot-pic");
  if (s.thumb) {
    const img = h("img");
    img.src = s.thumb;
    img.alt = "";
    img.draggable = false;
    img.addEventListener("load", () => ui.refit(), { once: true });
    pic.append(img);
  } else {
    pic.append(icon("camera", 28));
  }

  const name = h("span", "feed-card-name shot-name", s.name.replace(/\.png$/i, ""));
  name.title = s.path;
  const meta = h("span", "feed-card-meta", `${s.width} × ${s.height} · ${humanSize(s.size)} · ${IS_MAC ? "Pictures/Hatchling" : "Pictures\\Hatchling"}`);
  meta.title = s.folder;

  const reveal = button("Open folder", "folder", "shot-btn", () => void invoke("feed_reveal", { path: s.path }).catch(() => {}));
  const open = button("Open", "open", "shot-btn", (label) => {
    void invoke("shot_open", { path: s.path }).catch(() => {
      sound("error", 0.25);
      flash(label, "Not found");
    });
  });
  const again = button("Copy again", "copy", "feed-card-action", (label) => {
    void invoke("shot_copy", { path: s.path })
      .then(() => {
        sound("click", 0.25);
        ui.nod();
        flash(label, "Copied");
      })
      .catch(() => {
        sound("error", 0.25);
        flash(label, "Could not copy");
      });
  });
  const foot = h("div", "feed-card-foot shot-foot");
  const left = h("div", "shot-btns");
  left.append(reveal, open);
  foot.append(left, again);

  card.append(top, pic, name, meta, foot);
  return card;
}

/** A card with one line: the screenshot did not work out. */
function failedCard(message: string, ui: CardUi): HTMLDivElement {
  const card = h("div", "feed-card clip");
  const top = h("div", "feed-card-head");
  const title = h("strong", "feed-card-title shot-sorry");
  title.append(icon("camera", 15), document.createTextNode("No screenshot"));
  top.append(title, ui.closeButton());
  card.append(top, h("p", "clip-empty", message));
  return card;
}

/** Listen for the screenshot steps from the app. */
export function listenShots(feed: ShotFeed, sound: (name: "click" | "error", volume: number) => void) {
  void listen("shot:snap", () => feed.snap());
  void listen<Shot>("shot:done", (e) => {
    const s = e.payload;
    void feed.showPanel((ui) => buildShotCard(s, ui, sound), { files: [s.path], thumb: s.thumb ?? undefined });
  });
  void listen<string>("shot:failed", (e) => {
    sound("error", 0.3);
    void feed.showPanel((ui) => failedCard(e.payload, ui));
  });
}

/** Start a screenshot (from the circle). */
export function startShot(feed: ShotFeed, sound: (name: "click" | "error", volume: number) => void) {
  void invoke("shot_start").catch((e) => {
    sound("error", 0.3);
    void feed.showPanel((ui) => failedCard(String(e), ui));
  });
}
