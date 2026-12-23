/**
 * Clipboard previews are read on demand. Only a Copy button writes to the clipboard.
 */
import { invoke } from "@tauri-apps/api/core";
import "../styles/helpers.css";
import { icon } from "../feed-icons";
import { previewChoices, type Choice } from "./transforms";

/** What the clipboard held when the helper opened (see src-tauri/src/clip.rs). */
export type Clip = { kind: "text"; text: string } | { kind: "tooLong"; chars: number }
  | { kind: "files"; count: number; names: string[] }
  | { kind: "image"; width: number; height: number; preview: string | null }
  | { kind: "empty" } | { kind: "unavailable" };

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
  return invoke<Clip>("clip_read").catch(() => ({ kind: "unavailable" }) as Clip);
}

function head(title: string, ui: CardUi) {
  const row = h("div", "feed-card-head");
  const t = h("strong", "feed-card-title clip-title");
  t.append(icon("clipboard", 15), document.createTextNode(title));
  row.append(t, ui.closeButton());
  return row;
}

export function buildClipCard(initial: Clip, ui: CardUi, sound: (name: "click" | "error", volume: number) => void): HTMLDivElement {
  const card = h("div", "feed-card clip");
  card.setAttribute("role", "group");
  card.setAttribute("aria-label", "Clipboard");
  const bar = h("div", "clip-chips");
  const panel = h("div", "clip-panel");
  const refresh = h("button", "clip-chip", "Refresh");
  const recent = h("button", "clip-chip", "Recent text");
  refresh.type = recent.type = "button";
  refresh.title = "Read the current clipboard again";
  recent.title = "Read recent text from Windows clipboard history";
  const tools = h("button", "clip-chip", "Text tools");
  tools.type = "button";
  bar.append(refresh);
  if (/Win/i.test(navigator.platform)) bar.append(recent);
  bar.append(tools);
  card.append(head("Clipboard", ui), bar, panel);
  let request = 0;

  function display(clip: Clip, fromHistory = false) {
    panel.replaceChildren();
    panel.scrollTop = 0;
    tools.hidden = clip.kind !== "text";
    tools.setAttribute("aria-expanded", "false");
    tools.onclick = null;
    const note = (text: string) => panel.append(h("p", "clip-empty", text));
    recent.setAttribute("aria-pressed", String(fromHistory));
    refresh.textContent = fromHistory ? "Current item" : "Refresh";
    switch (clip.kind) {
      case "text":
        panel.append(textView(clip.text, ui, sound, tools));
        break;
      case "image": {
        if (clip.preview) {
          const image = h("img", "clip-picture");
          image.alt = "Copied image";
          image.src = clip.preview;
          panel.append(image);
        }
        note(`Image · ${clip.width} × ${clip.height} pixels`);
        break;
      }
      case "files": {
        const names = h("ul", "clip-files");
        for (const name of clip.names) names.append(h("li", "", name));
        if (clip.count > clip.names.length) names.append(h("li", "", `+${clip.count - clip.names.length} more`));
        panel.append(names);
        note("Choose Paste in the circle to work with these files.");
        break;
      }
      case "empty": note("Nothing copied yet. Copy an item, then choose Refresh."); break;
      case "unavailable": note("Could not read the clipboard. Try Refresh."); break;
      case "tooLong": note(`This item has ${clip.chars.toLocaleString()} characters. Preview supports up to a million.`); break;
    }
    requestAnimationFrame(() => ui.refit());
  }

  refresh.onclick = async () => {
    const id = ++request;
    const clip = await readClip();
    if (id === request && card.isConnected) display(clip);
  };
  recent.onclick = async () => {
    const id = ++request;
    tools.hidden = true;
    tools.onclick = null;
    refresh.textContent = "Current item";
    recent.setAttribute("aria-pressed", "true");
    panel.replaceChildren(h("p", "clip-empty", "Reading Windows clipboard history…"));
    try {
      const items = await invoke<string[]>("clip_recent_text");
      if (id !== request || !card.isConnected) return;
      panel.replaceChildren(h("p", "clip-empty", items.length ? "Choose a recent item to preview it." : "No recent text in Windows clipboard history."));
      const list = h("div", "clip-recent");
      for (const text of items) {
        const entry = h("button", "", text.slice(0, 160));
        entry.type = "button";
        entry.onclick = () => display({ kind: "text", text }, true);
        list.append(entry);
      }
      panel.append(list);
    } catch (error) {
      if (id !== request || !card.isConnected) return;
      panel.replaceChildren(h("p", "clip-empty", String(error)));
    }
    ui.refit();
  };
  display(initial);
  return card;
}

function textView(copiedText: string, ui: CardUi, sound: (name: "click" | "error", volume: number) => void, tools: HTMLButtonElement): HTMLDivElement {
  const offer = previewChoices(copiedText, SHOW_MAX);
  const card = h("div", `clip-text ${offer.kind}`);
  card.setAttribute("role", "group");
  card.setAttribute("aria-label", `Clipboard: ${offer.title}`);

  const chips = h("div", "clip-chips");
  chips.hidden = true;
  tools.onclick = () => {
    chips.hidden = !chips.hidden;
    tools.setAttribute("aria-expanded", String(!chips.hidden));
    if (chips.hidden) show(offer.list[0]);
  };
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
    copyLabel.textContent = on ? "Copied" : current.id === "original" ? "Copy original" : "Copy result";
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
        resetTimer = window.setTimeout(() => copied(false), 1800);
      });
  });

  const foot = h("div", "feed-card-foot");
  foot.append(note, copy);
  card.append(out, chips, foot);
  show(current);
  return card;
}
