/**
 * Clipboard helper: the card above the mascot. It shows what was copied (read once, when the
 * helper was opened), offers the actions that fit it, and puts a result on the clipboard only
 * when Copy result is clicked.
 */
import { invoke } from "@tauri-apps/api/core";
import "../styles/helpers.css";
import { icon } from "../feed-icons";
import { choices, type Choice } from "./transforms";

/** What the clipboard held when the helper opened (see src-tauri/src/clip.rs). */
export type Clip = { kind: "text"; text: string } | { kind: "tooLong"; chars: number } | { kind: "files"; count: number } | { kind: "image" } | { kind: "empty" };

export interface CardUi {
  closeButton(): HTMLButtonElement;
  refit(): void;
  nod(): void;
}

/** More than this is not drawn in the card (Copy result still copies all of it). */
const SHOW_MAX = 4000;

function h<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = ""): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

/** Read the clipboard now: the user just asked for the helper. */
export async function readClip(): Promise<Clip> {
  return invoke<Clip>("clip_read").catch(() => ({ kind: "empty" }) as Clip);
}

function head(title: string, ui: CardUi) {
  const row = h("div", "feed-card-head");
  const t = h("strong", "feed-card-title clip-title");
  t.append(icon("clipboard", 15), document.createTextNode(title));
  row.append(t, ui.closeButton());
  return row;
}

/** Nothing the helper can work on: say what is there and what to do. */
function noText(clip: Exclude<Clip, { kind: "text" }>, ui: CardUi): HTMLDivElement {
  const card = h("div", "feed-card clip");
  card.setAttribute("role", "group");
  card.setAttribute("aria-label", "Clipboard");
  const [title, line] =
    clip.kind === "empty"
      ? ["Nothing copied", "Copy some text, then ask me again."]
      : clip.kind === "image"
        ? ["A picture", "There is a picture on your clipboard. I can help with text, links, JSON and colours."]
        : clip.kind === "files"
          ? [clip.count === 1 ? "A file" : `${clip.count} files`, "There are files on your clipboard. Use Paste in the circle to feed them to me."]
          : ["Too long", `That is ${clip.chars.toLocaleString("en-US")} characters. I can help with up to a million.`];
  card.append(head(title, ui), h("p", "clip-empty", line));
  return card;
}

export function buildClipCard(clip: Clip, ui: CardUi, sound: (name: "click" | "error", volume: number) => void): HTMLDivElement {
  if (clip.kind !== "text") return noText(clip, ui);
  const copiedText = clip.text;
  const offer = choices(copiedText);
  const card = h("div", `feed-card clip ${offer.kind}`);
  card.setAttribute("role", "group");
  card.setAttribute("aria-label", `Clipboard: ${offer.title}`);

  const chips = h("div", "clip-chips");
  chips.setAttribute("role", "radiogroup");
  chips.setAttribute("aria-label", "What to do");
  const out = h("div", "clip-out");
  const swatch = h("i", "clip-swatch");
  const value = h("pre", "clip-value");
  value.tabIndex = 0;
  out.append(swatch, value);
  const note = h("span", "feed-card-meta clip-note");
  const copy = h("button", "feed-card-action clip-copy");
  copy.type = "button";
  const copyIcon = h("span", "clip-copy-icon");
  copyIcon.append(icon("copy", 14));
  const copyLabel = h("span", "", "Copy result");
  copy.append(copyIcon, copyLabel);

  let current: Choice = offer.list[0];
  let resetTimer = 0;

  /** The button says Copied, with a tick, for a moment after a copy. */
  function copied(on: boolean) {
    card.classList.toggle("copied", on);
    copyIcon.replaceChildren(icon(on ? "check" : "copy", 14));
    copyLabel.textContent = on ? "Copied" : "Copy result";
  }

  function show(c: Choice) {
    current = c;
    for (const b of chips.querySelectorAll<HTMLButtonElement>("button")) {
      const on = b.dataset.id === c.id;
      b.setAttribute("aria-checked", String(on));
      b.tabIndex = on ? 0 : -1;
    }
    const shown = c.result.length > SHOW_MAX ? `${c.result.slice(0, SHOW_MAX)}…` : c.result;
    value.textContent = shown || " ";
    value.classList.toggle("mono", !!c.mono);
    value.scrollTop = 0;
    swatch.hidden = !c.swatch;
    if (c.swatch) swatch.style.background = c.swatch;
    const same = c.id !== "count" && c.result === copiedText;
    note.textContent = c.note ?? (same ? "Already like this" : "Ready to copy");
    window.clearTimeout(resetTimer);
    copied(false);
    requestAnimationFrame(() => ui.refit());
  }

  for (const c of offer.list) {
    const b = h("button", "clip-chip", c.label);
    b.type = "button";
    b.dataset.id = c.id;
    b.setAttribute("role", "radio");
    b.addEventListener("click", () => {
      if (current.id !== c.id) sound("click", 0.15);
      show(c);
    });
    b.addEventListener("keydown", (e) => {
      if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
      e.preventDefault();
      e.stopPropagation();
      const i = offer.list.indexOf(current);
      const next = offer.list[(i + (e.key === "ArrowRight" ? 1 : offer.list.length - 1)) % offer.list.length];
      show(next);
      chips.querySelector<HTMLButtonElement>(`button[data-id="${next.id}"]`)?.focus();
    });
    chips.append(b);
  }
  // Only one thing to offer (a link): no chips to pick from.
  if (offer.list.length < 2) chips.hidden = true;

  copy.addEventListener("click", () => {
    const text = current.result;
    invoke("feed_copy", { text })
      .then(() => {
        sound("click", 0.25);
        ui.nod();
        copied(true);
        window.clearTimeout(resetTimer);
        resetTimer = window.setTimeout(() => copied(false), 1800);
      })
      .catch(() => {
        sound("error", 0.25);
        copyLabel.textContent = "Could not copy";
        window.clearTimeout(resetTimer);
        resetTimer = window.setTimeout(() => (copyLabel.textContent = "Copy result"), 1800);
      });
  });

  const foot = h("div", "feed-card-foot");
  foot.append(note, copy);
  card.append(head(offer.title, ui), chips, out, foot);
  show(current);
  return card;
}
