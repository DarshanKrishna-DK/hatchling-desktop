/**
 * Two cards in the settings window, after Watch with me: "Notice what I do" (off until turned
 * on, with each kind of app on its own switch) and "Screenshots" (the shortcut, off until set).
 * Built here so the settings page itself only calls initHelperSettings().
 */
import "./styles/helpers-settings.css";
import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { CMD_EVENT, STATE_EVENT, type LofiCmd, type LofiState } from "./lofi/protocol";
import { holdHint, IS_MAC, keyNames, weakKeysMessage } from "./keys";

interface NoticeView {
  on: boolean;
  kinds: string[];
  supported: boolean;
}

interface ShotView {
  shortcutOn: boolean;
  shortcut: string;
  shortcutError: string | null;
  folder: string | null;
  supported: boolean;
}

const KINDS: [string, string, string][] = [
  ["code", "Code editors and terminals", "A focused look while you work."],
  ["music", "Music apps", "Headphones on and a little sway."],
  ["meeting", "Calls", "Zoom, Teams, Webex and Skype: no sounds, no moves of its own, a little smaller."],
  ["design", "Design tools", "A curious look."],
  ["game", "Games", "One cheer when a game starts."],
  ["video", "Video players", "It watches along for a moment. Films in a browser count only with Watch with me."],
];

const SHOT_DEFAULT = "Ctrl+Alt+S";

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = ""): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

/** A switch row as the settings page draws them. */
function switchRow(id: string, label: string, hint: string, small = false) {
  const row = el("div", `switch-row${small ? " sub" : ""}`);
  const copy = el("div", "switch-copy");
  const l = el("span", "switch-label", label);
  l.id = `${id}-label`;
  const h = el("span", "switch-hint", hint);
  h.id = `${id}-hint`;
  copy.append(l, h);
  const sw = el("button", "switch");
  sw.type = "button";
  sw.id = `${id}-toggle`;
  sw.setAttribute("role", "switch");
  sw.setAttribute("aria-checked", "false");
  sw.setAttribute("aria-labelledby", l.id);
  sw.setAttribute("aria-describedby", h.id);
  const knob = el("span", "knob");
  knob.setAttribute("aria-hidden", "true");
  sw.append(knob);
  row.append(copy, sw);
  return { row, sw, hint: h };
}

function card(id: string, title: string) {
  const c = el("section", "card helper");
  c.id = id;
  c.setAttribute("aria-labelledby", `${id}-title`);
  const head = el("div", "card-head");
  const h2 = el("h2", "", title);
  h2.id = `${id}-title`;
  const pill = el("p", "pill state");
  pill.dataset.tone = "off";
  const dot = el("span", "dot");
  dot.setAttribute("aria-hidden", "true");
  const text = el("span", "", "Off");
  pill.append(dot, text);
  head.append(h2, pill);
  c.append(head);
  return { c, setState: (on: boolean, words = on ? "On" : "Off") => ((pill.dataset.tone = on ? "live" : "off"), (text.textContent = words)) };
}

function privacy(text: string) {
  const p = el("p", "privacy");
  const mark = el("span", "privacy-mark");
  mark.setAttribute("aria-hidden", "true");
  p.append(mark, document.createTextNode(text));
  return p;
}

// ---------- Notice what I do ----------

function noticeCard(): HTMLElement {
  const { c, setState } = card("notice-card", "Notice what I do");
  const main = switchRow("notice", "React to what you are doing", "Your mascot looks focused while you code, sways to music, cheers for games and keeps quiet in calls.");
  const body = el("p", "body", "Reactions are small and rare: at most one when you switch apps, and none for 20 seconds after the last.");
  const kinds = el("div", "notice-kinds");
  kinds.setAttribute("role", "group");
  kinds.setAttribute("aria-label", "Kinds of apps");
  const rows = KINDS.map(([id, label, hint]) => {
    const r = switchRow(`notice-${id}`, label, hint, true);
    r.sw.addEventListener("click", () => void set({ kind: id, kindOn: r.sw.getAttribute("aria-checked") !== "true" }, r.sw));
    kinds.append(r.row);
    return [id, r.sw] as const;
  });
  const follow = switchRow("notice-follow", "Pick the music mood from what you do", "Focus while you code, Chill while you design, Energy while you play. From the next track on.", true);
  kinds.append(follow.row);
  const unsupported = el("p", "note", "Notice what I do works on Windows for now.");
  unsupported.hidden = true;
  const status = el("p", "status one");
  status.setAttribute("role", "status");
  c.append(
    main.row,
    body,
    kinds,
    privacy("Only the name of the program in front is checked, on this computer. Window titles and what is on your screen are never read, and nothing is saved or sent."),
    unsupported,
    status,
  );

  let view: NoticeView | null = null;
  let follows = false;

  function render() {
    if (!view) return;
    setState(view.on);
    main.sw.setAttribute("aria-checked", String(view.on));
    main.sw.disabled = !view.supported;
    unsupported.hidden = view.supported;
    kinds.hidden = !view.on || !view.supported;
    for (const [id, sw] of rows) sw.setAttribute("aria-checked", String(view.kinds.includes(id)));
    follow.sw.setAttribute("aria-checked", String(follows));
  }

  async function set(args: { on?: boolean; kind?: string; kindOn?: boolean }, busy: HTMLButtonElement) {
    busy.setAttribute("aria-busy", "true");
    try {
      view = await invoke<NoticeView>("notice_set", { on: args.on ?? null, kind: args.kind ?? null, kindOn: args.kindOn ?? null });
      status.textContent = "";
    } catch (e) {
      status.textContent = String(e);
      status.dataset.kind = "error";
    } finally {
      busy.removeAttribute("aria-busy");
    }
    render();
  }

  main.sw.addEventListener("click", () => void set({ on: !view?.on }, main.sw));
  follow.sw.addEventListener("click", () => {
    follows = !follows;
    render();
    void emitTo("main", CMD_EVENT, { type: "follow", on: follows } satisfies LofiCmd).catch(() => {});
  });

  void listen<NoticeView>("notice:settings", (e) => {
    view = e.payload;
    render();
  });
  void listen<LofiState>(STATE_EVENT, (e) => {
    follows = !!e.payload?.prefs?.follow;
    render();
  });
  void invoke<NoticeView>("notice_get")
    .then((v) => {
      view = v;
      render();
    })
    .catch(() => {});
  return c;
}

// ---------- Screenshots ----------

function shotCard(): HTMLElement {
  const { c, setState } = card("shot-card", "Screenshots");
  const body = el(
    "p",
    "body",
    IS_MAC
      ? "Pick Screenshot in the circle, then drag over the part you want, or press Space and click a window. Each one is saved in Pictures/Hatchling and copied, ready to paste."
      : "Pick Screenshot in the circle, then drag over the part you want, or choose Whole screen. Each one is saved in Pictures\\Hatchling and copied, ready to paste.",
  );
  const sw = switchRow("shot-keys", "Take a screenshot with a shortcut", "Press it anywhere to start a screenshot.");
  const field = el("div", "field keys-field");
  const label = el("span", "label", "Shortcut");
  const keysRow = el("div", "keys-row");
  const keys = el("span", "keys");
  keys.setAttribute("aria-live", "polite");
  const change = el("button", "btn small", "Change");
  change.type = "button";
  change.setAttribute("aria-pressed", "false");
  const reset = el("button", "btn small quiet", "Reset");
  reset.type = "button";
  keysRow.append(keys, change, reset);
  const status = el("p", "status one");
  status.setAttribute("role", "status");
  field.append(label, keysRow, status);
  const unsupported = el("p", "note", "Screenshots work on Windows and macOS for now.");
  unsupported.hidden = true;
  c.append(body, sw.row, field, privacy("Screenshots stay on this computer."), unsupported);

  let view: ShotView | null = null;
  let recording = false;
  let message: { text: string; kind: "info" | "ok" | "error" } | null = null;

  const names = (s: string) => keyNames(s);

  function render() {
    if (!view) return;
    setState(view.shortcutOn, view.shortcutOn ? names(view.shortcut).join(" + ") : "Off");
    sw.sw.setAttribute("aria-checked", String(view.shortcutOn));
    sw.sw.disabled = !view.supported;
    unsupported.hidden = view.supported;
    sw.hint.textContent = view.shortcutOn ? `Press ${names(view.shortcut).join(" + ")} anywhere to start a screenshot.` : "Press it anywhere to start a screenshot.";
    field.hidden = !view.shortcutOn;
    keys.textContent = "";
    if (recording) {
      keys.append(el("span", "keys-wait", "Press the new shortcut"));
    } else {
      for (const n of names(view.shortcut)) keys.append(el("kbd", "", n));
    }
    change.textContent = recording ? "Cancel" : "Change";
    change.setAttribute("aria-pressed", String(recording));
    reset.hidden = recording || view.shortcut === SHOT_DEFAULT;
    const m = message ?? (view.shortcutError ? { text: view.shortcutError, kind: "error" as const } : null);
    status.textContent = recording ? holdHint() : (m?.text ?? "");
    status.dataset.kind = recording ? "info" : (m?.kind ?? "info");
  }

  async function set(patch: { shortcutOn?: boolean; shortcut?: string }, busy?: HTMLButtonElement): Promise<boolean> {
    busy?.setAttribute("aria-busy", "true");
    try {
      view = await invoke<ShotView>("shot_set", { patch });
      return true;
    } catch (e) {
      message = { text: String(e), kind: "error" };
      view = await invoke<ShotView>("shot_get").catch(() => view);
      return false;
    } finally {
      busy?.removeAttribute("aria-busy");
      render();
    }
  }

  sw.sw.addEventListener("click", () => {
    message = null;
    recording = false;
    void set({ shortcutOn: !view?.shortcutOn }, sw.sw);
  });
  change.addEventListener("click", () => {
    recording = !recording;
    message = null;
    render();
  });
  reset.addEventListener("click", async () => {
    message = null;
    if (await set({ shortcut: SHOT_DEFAULT })) message = { text: "Back to the usual shortcut.", kind: "ok" };
    render();
  });
  window.addEventListener(
    "keydown",
    (e) => {
      if (!recording) return;
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        recording = false;
        return render();
      }
      if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) return;
      const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean) as string[];
      const key = /^Key[A-Z]$/.test(e.code) ? e.code.slice(3) : /^Digit\d$/.test(e.code) ? e.code.slice(5) : /^F\d{1,2}$/.test(e.code) ? e.code : null;
      const strong = mods.some((m) => m !== "Shift");
      recording = false;
      if (!key || (!strong && !/^F\d/.test(key))) {
        message = { text: weakKeysMessage(), kind: "error" };
        return render();
      }
      message = null;
      void set({ shortcut: [...mods, key].join("+"), shortcutOn: true }).then((ok) => {
        if (ok) message = { text: "Saved.", kind: "ok" };
        render();
      });
    },
    true,
  );

  void listen<ShotView>("shot:settings", (e) => {
    view = e.payload;
    render();
  });
  void invoke<ShotView>("shot_get")
    .then((v) => {
      view = v;
      render();
    })
    .catch(() => {});
  return c;
}

export function initHelperSettings() {
  const after = document.getElementById("watch-card");
  if (!after) return;
  after.after(noticeCard(), shotCard());
  void emitTo("main", CMD_EVENT, { type: "hello" } satisfies LofiCmd).catch(() => {});
}
