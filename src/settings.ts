/** The settings window: choose the mascot, Feed me, Watch with me, try moves and see the local hook details. */
import "get-hatchling/element";
import "@fontsource-variable/inter";
import "@fontsource/instrument-serif";
import "@fontsource-variable/jetbrains-mono";
import "./styles/settings.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import gunduUrl from "../src-tauri/icons/128x128@2x.png";
import { findMascotId, GUNDU_JSON } from "./gundu";
import { governPreview } from "./preview-governor";
import { holdHint, keyNames as namesOfKeys, weakKeysMessage } from "./keys";
import { initLofiSettings } from "./lofi/settings-section";
import { initCalendarSettings } from "./planner/calendar-section";
import { initPlannerSettings } from "./planner/settings-section";
import { initHelperSettings } from "./helpers-settings";
import { PINNABLE, pinsFor, CIRCLE_NAMES } from "./circle";
import { getSettings, routeLinksToBrowser, type MascotEl, type SavedMascot, type Settings, type WatchStatus } from "./shared";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const preview = $<MascotEl>("preview");
const win = getCurrentWindow();

// The preview draws at 30 fps while you use the window, 12 fps while it sits in front untouched,
// and not at all while the window is in the background, hidden or minimised (see preview-governor.ts).
const governor = governPreview(preview);
void win.onFocusChanged(({ payload }) => governor.setFocused(payload)).catch(() => {});

const input = $<HTMLInputElement>("mascot-input");
const status = $<HTMLParagraphElement>("pick-status");
const useBtn = $<HTMLButtonElement>("use");
const gunduBtn = $<HTMLButtonElement>("use-gundu");
const currentName = $<HTMLElement>("current-name");

let settings: Settings;
let previewId: string | null = null; // the id being previewed from the input, if any
let tokenShown = false;

const DEFAULT_STATUS = "Paste the id of a mascot you saved on get-hatchling.com, or an embed snippet that has one.";

function setStatus(text: string, kind: "info" | "busy" | "ok" | "error" = "info") {
  status.textContent = text;
  status.dataset.kind = kind;
  input.setAttribute("aria-invalid", kind === "error" ? "true" : "false");
}

function showInPreview(id: string | null) {
  if (id) {
    preview.setAttribute("mascot-id", id);
    preview.removeAttribute("recipe");
  } else {
    preview.setAttribute("recipe", GUNDU_JSON);
    preview.removeAttribute("mascot-id");
  }
}

// ---------- Choosing a mascot ----------

let typingTimer = 0;
input.addEventListener("input", () => {
  window.clearTimeout(typingTimer);
  typingTimer = window.setTimeout(readInput, 450);
});
input.addEventListener("paste", () => window.setTimeout(readInput, 0));

function readInput() {
  const text = input.value.trim();
  useBtn.disabled = true;
  if (!text) {
    previewId = null;
    setStatus(DEFAULT_STATUS);
    showInPreview(settings.mascotId);
    return;
  }
  const id = findMascotId(text);
  if (!id) {
    previewId = null;
    setStatus("That does not look like a mascot id. An id looks like 0f8fad5b-d9cb-469f-a165-70867728950e.", "error");
    return;
  }
  if (id === previewId) return;
  previewId = id;
  setStatus("Loading the mascot…", "busy");
  showInPreview(id);
}

preview.addEventListener("hatchling:ready", () => {
  if (previewId && preview.getAttribute("mascot-id") === previewId) {
    const name = (preview.recipe as { name?: string } | null)?.name ?? "This mascot";
    if (previewId === settings.mascotId) {
      setStatus(`${name} is already on your desktop.`, "ok");
    } else {
      setStatus(`${name} is ready. Click Use this mascot to put it on your desktop.`, "ok");
      useBtn.disabled = false;
    }
  }
});

preview.addEventListener("hatchling:error", (e) => {
  if (!previewId) return;
  const message = (e as CustomEvent<{ message: string }>).detail?.message ?? "";
  useBtn.disabled = true;
  if (/HTTP 404|No mascot/i.test(message)) setStatus("No saved mascot has that id. Check that you copied all of it.", "error");
  else if (/embed/i.test(message)) setStatus("This mascot's owner's plan does not include the embed, so it cannot be shown here.", "error");
  else setStatus("Could not reach get-hatchling.com. Check your connection and try again.", "error");
});

$<HTMLFormElement>("pick").addEventListener("submit", async (e) => {
  e.preventDefault();
  if (!previewId || useBtn.disabled) return;
  useBtn.disabled = true;
  useBtn.setAttribute("aria-busy", "true");
  try {
    await invoke("set_mascot", { id: previewId });
    currentName.textContent = (preview.recipe as { name?: string } | null)?.name ?? "your mascot";
    setStatus("Done. Your mascot is on your desktop.", "ok");
    input.value = "";
    previewId = null;
  } catch (err) {
    setStatus(String(err), "error");
    useBtn.disabled = false;
  } finally {
    useBtn.removeAttribute("aria-busy");
  }
});

gunduBtn.addEventListener("click", async () => {
  input.value = "";
  previewId = null;
  await invoke("set_mascot", { id: null });
  setStatus("Gundu is back on your desktop.", "ok");
});

// ---------- Your saved mascots ----------
// The list comes from your account on get-hatchling.com each time the window opens.

const savedBox = $<HTMLDivElement>("saved");
const savedStatus = $<HTMLParagraphElement>("saved-status");
let saved: SavedMascot[] | null = null;
let savedAt = 0;
let choosing = false;

function savedTile(id: string | null, name: string, thumbnail: string | null) {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "saved-item";
  const on = (settings.mascotId ?? null) === id;
  b.setAttribute("aria-pressed", String(on));
  b.title = on ? `${name} is on your desktop` : `Use ${name}`;
  const pic = document.createElement("span");
  pic.className = "saved-pic";
  // A picture this small is an empty one (saved before the mascot had drawn): show the letter.
  if (thumbnail && (!thumbnail.startsWith("data:") || thumbnail.length > 6000)) {
    const img = document.createElement("img");
    img.alt = "";
    img.decoding = "async";
    img.src = thumbnail;
    pic.append(img);
  } else {
    pic.textContent = name.trim().charAt(0).toUpperCase() || "M";
  }
  const label = document.createElement("span");
  label.className = "saved-name";
  label.textContent = name;
  b.append(pic, label);
  b.addEventListener("click", () => void chooseSaved(id, name));
  return b;
}

function renderSaved() {
  if (!settings) return;
  savedBox.replaceChildren(savedTile(null, "Gundu", gunduUrl), ...(saved ?? []).map((m) => savedTile(m.id, m.name, m.thumbnail)));
}

async function chooseSaved(id: string | null, name: string) {
  if (choosing || (settings.mascotId ?? null) === id) return;
  choosing = true;
  input.value = "";
  previewId = null;
  useBtn.disabled = true;
  try {
    await invoke("set_mascot", { id });
    setStatus(DEFAULT_STATUS);
    savedStatus.dataset.kind = "ok";
    savedStatus.textContent = `${name} is on your desktop.`;
  } catch (err) {
    savedStatus.dataset.kind = "error";
    savedStatus.textContent = String(err);
  } finally {
    choosing = false;
  }
}

async function loadSaved() {
  if (performance.now() - savedAt < 20_000 && saved) return;
  savedAt = performance.now();
  if (!saved) {
    savedStatus.dataset.kind = "busy";
    savedStatus.textContent = "Loading your mascots…";
  }
  try {
    saved = await invoke<SavedMascot[]>("access_mascots");
    savedStatus.dataset.kind = "info";
    savedStatus.textContent = saved.length ? "" : "Mascots you save on get-hatchling.com show up here.";
  } catch (err) {
    savedStatus.dataset.kind = "error";
    savedStatus.textContent = String(err);
  }
  renderSaved();
}

// ---------- Account ----------

const hideTag = $<HTMLButtonElement>("hide-tag");

function renderAccount() {
  $("account-line").textContent = settings.accountName ? `Signed in as ${settings.accountName}.` : "Signed in.";
  // The switch is here only when the server says this account may hide the tag.
  $("hide-tag-row").hidden = !settings.brand;
  hideTag.setAttribute("aria-checked", String(settings.hideTag));
}

hideTag.addEventListener("click", () => {
  const on = hideTag.getAttribute("aria-checked") !== "true";
  hideTag.setAttribute("aria-checked", String(on));
  void invoke("set_hide_tag", { on }).catch(() => renderAccount());
});

$<HTMLButtonElement>("sign-out").addEventListener("click", () => void invoke("access_sign_out"));

// ---------- Moves ----------

for (const id of ["moves", "reactions"]) {
  $(id).addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLButtonElement>("button[data-move]");
    if (b) void invoke("play_move", { name: b.dataset.move });
  });
}

// ---------- Watch with me ----------

const watchToggle = $<HTMLButtonElement>("watch-toggle");
const isMac = /Mac/i.test(navigator.platform) || /Mac OS X/.test(navigator.userAgent);
// On a Mac there is no taskbar: the Dock and the menu bar are what the mascot keeps clear of.
if (isMac) {
  const note = document.getElementById("screens-note");
  if (note) note.textContent = "Your mascot never stops between screens or under the Dock or the menu bar. If a screen is unplugged, it comes back to one you can see.";
}
let watchStatus: WatchStatus | null = null;

function renderWatch() {
  const on = settings?.watch ?? false;
  watchToggle.setAttribute("aria-checked", String(on));
  $("watch-card").dataset.state = on ? "on" : "off";
  const st = watchStatus;
  const pill = $("watch-state");
  const text = $("watch-state-text");
  let label = "Off";
  let tone = "off";
  let hint = on ? "On. It waits for something to play." : "Your mascot sits at the bottom of the screen and watches with you.";
  if (on && st) {
    const where = st.app ? ` in ${st.app}` : "";
    const what = st.title ? `\u201c${st.title}\u201d` : "the video";
    switch (st.state) {
      case "watching":
        label = `Watching${where}`;
        tone = "live";
        hint = `On. Watching ${what}${where} with you.`;
        break;
      case "paused":
        label = `Paused${where}`;
        tone = "alert";
        hint = `On. ${what === "the video" ? "The video" : what} is paused, so it protests until you press play.`;
        break;
      case "asleep":
        label = "Napping";
        tone = "wait";
        hint = "On. The video stayed paused, so it took a nap. Press play to wake it.";
        break;
      case "hidden":
        label = "Hidden for now";
        tone = "wait";
        hint = "On. The mascot is hidden, so it is not watching.";
        break;
      case "waiting":
        label = "Waiting for a video";
        tone = "wait";
        break;
      default:
        label = "Starting";
        tone = "wait";
    }
  }
  $("watch-hint").textContent = hint;
  text.textContent = label;
  pill.dataset.tone = tone;
  pill.title = label;

  const note = $("watch-note");
  const perm = $("watch-perm");
  let message = "";
  if (on && st?.audio === "denied") {
    message = isMac
      ? "To hear what plays, macOS needs the Screen Recording permission for Hatchling Desktop. Until then it still watches and protests, but it cannot react to the scene."
      : "It cannot hear the sound on this computer, so it watches without reacting to the scene.";
  } else if (on && st?.audio === "unavailable") {
    message = "It cannot hear the sound on this computer right now, so it watches without reacting to the scene.";
  }
  note.hidden = !message;
  note.textContent = message;
  perm.hidden = !(on && isMac && st?.audio === "denied");
}

watchToggle.addEventListener("click", async () => {
  const next = !(settings?.watch ?? false);
  watchToggle.setAttribute("aria-busy", "true");
  try {
    const granted = await invoke<boolean>("set_watch", { enabled: next });
    if (next && !granted && watchStatus) watchStatus = { ...watchStatus, audio: "denied" };
  } finally {
    watchToggle.removeAttribute("aria-busy");
  }
});

$("open-privacy").addEventListener("click", () => void invoke("open_privacy_settings").catch(() => {}));

// ---------- Feed me ----------

const feedBeside = $<HTMLButtonElement>("feed-out-beside");
const feedFolder = $<HTMLButtonElement>("feed-out-folder");
const feedDownloads = $<HTMLButtonElement>("feed-out-downloads");
const feedKeysToggle = $<HTMLButtonElement>("feed-keys-toggle");
const feedKeysChange = $<HTMLButtonElement>("feed-keys-change");
const feedSendTo = $<HTMLButtonElement>("feed-sendto-toggle");
const feedLaunch = $<HTMLButtonElement>("feed-launch-toggle");
const feedKeysStatus = $<HTMLParagraphElement>("feed-keys-status");
const DEFAULT_SHORTCUT = "Ctrl+Alt+H";
/** True while the next key press becomes the shortcut. */
let recording = false;
let feedMessage: { text: string; kind: "info" | "ok" | "error" } | null = null;

/** "Ctrl+Alt+H" as the keys the user sees: Control, Option and Command on a Mac. */
const keyNames = (shortcut: string) => namesOfKeys(shortcut, settings?.feed.platform === "macos");

function renderFeed() {
  const f = settings.feed;
  feedBeside.setAttribute("aria-checked", String(f.save === "beside"));
  feedDownloads.setAttribute("aria-checked", String(f.save === "downloads"));
  feedFolder.setAttribute("aria-checked", String(f.save === "folder"));
  const shown = f.save === "folder" ? f.outDir : f.save === "downloads" ? f.downloads : null;
  $("feed-folder-row").hidden = !shown;
  $<HTMLButtonElement>("feed-pick").hidden = f.save !== "folder";
  $("feed-folder").textContent = shown ?? "";
  $("feed-folder").title = shown ?? "";

  feedKeysToggle.setAttribute("aria-checked", String(f.shortcutOn));
  const where = f.platform === "macos" ? "Finder" : "Explorer";
  const names = keyNames(f.shortcut);
  $("feed-keys-hint").textContent = f.shortcutOn
    ? `Press ${names.join(" + ")} anywhere. With files selected in ${where}, your mascot eats them. With nothing selected, it comes over and asks what you need.`
    : `Press it anywhere. With files selected in ${where}, your mascot eats them. With nothing selected, it comes over.`;
  $("feed-keys-field").hidden = !f.shortcutOn;
  const keys = $("feed-keys");
  keys.textContent = "";
  if (recording) {
    const wait = document.createElement("span");
    wait.className = "keys-wait";
    wait.textContent = "Press the new shortcut";
    keys.append(wait);
  } else {
    for (const name of names) {
      const k = document.createElement("kbd");
      k.textContent = name;
      keys.append(k);
    }
  }
  feedKeysChange.textContent = recording ? "Cancel" : "Change";
  feedKeysChange.setAttribute("aria-pressed", String(recording));
  $<HTMLButtonElement>("feed-keys-reset").hidden = recording || f.shortcut === DEFAULT_SHORTCUT;
  const message = feedMessage ?? (f.shortcutError ? { text: f.shortcutError, kind: "error" as const } : null);
  feedKeysStatus.textContent = recording ? holdHint(f.platform === "macos") : (message?.text ?? "");
  feedKeysStatus.dataset.kind = recording ? "info" : (message?.kind ?? "info");

  $("feed-launch-row").hidden = !(f.launchKeySupported && f.shortcutOn);
  feedLaunch.setAttribute("aria-checked", String(f.launchKey));
  $("feed-sendto-row").hidden = !f.sendToSupported;
  feedSendTo.setAttribute("aria-checked", String(f.sendTo));
  $("feed-mac-note").hidden = !(f.platform === "macos" && f.shortcutOn);
}

async function setFeed(patch: Record<string, unknown>, busy?: HTMLButtonElement): Promise<boolean> {
  busy?.setAttribute("aria-busy", "true");
  try {
    await invoke("set_feed", { patch });
    return true;
  } catch (err) {
    feedMessage = { text: String(err), kind: "error" };
    renderFeed();
    return false;
  } finally {
    busy?.removeAttribute("aria-busy");
  }
}

feedBeside.addEventListener("click", () => void setFeed({ save: "beside" }));
feedDownloads.addEventListener("click", () => void setFeed({ save: "downloads" }));
feedFolder.addEventListener("click", () => {
  // With no folder yet, picking one is the switch: nothing changes if the dialog is closed.
  if (settings.feed.outDir === null) void invoke("feed_pick_folder");
  else void setFeed({ save: "folder" });
});
$("feed-pick").addEventListener("click", () => void invoke("feed_pick_folder"));

feedKeysToggle.addEventListener("click", () => {
  feedMessage = null;
  recording = false;
  void setFeed({ shortcutOn: !settings.feed.shortcutOn }, feedKeysToggle);
});
feedKeysChange.addEventListener("click", () => {
  recording = !recording;
  feedMessage = null;
  renderFeed();
  // Not while a row is being dragged: the list would be drawn again under the pointer.
  if (!document.querySelector(".circle-item.dragging")) renderCircle();
});
$("feed-keys-reset").addEventListener("click", async () => {
  feedMessage = null;
  if (await setFeed({ shortcut: DEFAULT_SHORTCUT })) feedMessage = { text: "Back to the usual shortcut.", kind: "ok" };
  renderFeed();
});
feedSendTo.addEventListener("click", () => void setFeed({ sendTo: !settings.feed.sendTo }, feedSendTo));
feedLaunch.addEventListener("click", () => void setFeed({ launchKey: !settings.feed.launchKey }, feedLaunch));

window.addEventListener(
  "keydown",
  (e) => {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") {
      recording = false;
      return renderFeed();
    }
    if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) return; // still holding modifiers down
    const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean) as string[];
    // A letter, a digit or a function key, by where it sits on the keyboard.
    const key = /^Key[A-Z]$/.test(e.code) ? e.code.slice(3) : /^Digit\d$/.test(e.code) ? e.code.slice(5) : /^F\d{1,2}$/.test(e.code) ? e.code : null;
    const strong = mods.some((m) => m !== "Shift");
    if (!key || (!strong && !/^F\d/.test(key))) {
      feedMessage = { text: weakKeysMessage(settings?.feed.platform === "macos"), kind: "error" };
      recording = false;
      return renderFeed();
    }
    recording = false;
    feedMessage = null;
    const shortcut = [...mods, key].join("+");
    void setFeed({ shortcut, shortcutOn: true }).then((ok) => {
      if (ok) feedMessage = { text: "Saved.", kind: "ok" };
      renderFeed();
    });
  },
  true,
);

// ---------- Local hook ----------

function renderHook() {
  const port = settings.hookPort;
  $("hook-state-text").textContent = port ? `On, port ${port}` : "Off";
  $("hook-state").dataset.on = String(Boolean(port));
  $("token").textContent = tokenShown ? settings.hookToken : "•".repeat(16);
  $("show-token").textContent = tokenShown ? "Hide" : "Show";
  $("show-token").setAttribute("aria-pressed", String(tokenShown));
  const token = tokenShown ? settings.hookToken : "<token>";
  $("example").textContent = port
    ? `curl -X POST http://127.0.0.1:${port}/move/celebrate -H "x-token: ${token}"`
    : "The hook is off.";
  $("config-path").textContent = `The port and token are saved in ${settings.configPath}`;
}

async function copy(text: string, button: HTMLButtonElement) {
  const label = button.textContent;
  try {
    await navigator.clipboard.writeText(text);
    button.textContent = "Copied";
  } catch {
    button.textContent = "Could not copy";
  }
  button.dataset.flash = "true";
  window.setTimeout(() => {
    button.textContent = label;
    delete button.dataset.flash;
  }, 1600);
}

$("show-token").addEventListener("click", () => {
  tokenShown = !tokenShown;
  renderHook();
});
$<HTMLButtonElement>("copy-token").addEventListener("click", (e) => copy(settings.hookToken, e.currentTarget as HTMLButtonElement));
$<HTMLButtonElement>("copy-example").addEventListener("click", (e) =>
  copy(`curl -X POST http://127.0.0.1:${settings.hookPort}/move/celebrate -H "x-token: ${settings.hookToken}"`, e.currentTarget as HTMLButtonElement),
);
$<HTMLButtonElement>("new-token").addEventListener("click", async (e) => {
  const b = e.currentTarget as HTMLButtonElement;
  b.disabled = true;
  await invoke("new_hook_token");
  b.textContent = "New token made";
  window.setTimeout(() => {
    b.textContent = "Make a new token";
    b.disabled = false;
  }, 1600);
});

// ---------- Links ----------

document.querySelectorAll<HTMLButtonElement>("[data-href]").forEach((b) =>
  b.addEventListener("click", () => void invoke("open_link", { url: b.dataset.href }).catch(() => {})),
);
routeLinksToBrowser(document);

// ---------- Actions circle, and where the mascot stays ----------

const circlePinned = $<HTMLOListElement>("circle-pinned");
const circleMore = $("circle-more");
const circleStatus = $("circle-status");
const circleSmart = $<HTMLButtonElement>("circle-smart");
const stayToggle = $<HTMLButtonElement>("stay-toggle");
const dockToggle = $<HTMLButtonElement>("dock-toggle");
const CIRCLE_MAX = 7;
/** The row to put the keyboard back on after the list is drawn again. */
let circleFocus = -1;

function saveCircle(pinned: string[]) {
  if (!settings) return;
  settings = { ...settings, circle: pinned };
  renderCircle();
  void invoke("set_circle", { pinned }).catch(() => {});
}

function moveCircle(from: number, to: number) {
  if (!settings) return;
  const list = [...settings.circle];
  if (to < 0 || to >= list.length || from === to) return;
  const [id] = list.splice(from, 1);
  list.splice(to, 0, id);
  circleFocus = to;
  saveCircle(list);
}

function renderCircle() {
  if (!settings) return;
  const pinned = settings.circle.filter((id) => CIRCLE_NAMES[id]);
  circlePinned.replaceChildren(
    ...pinned.map((id, i) => {
      const li = document.createElement("li");
      li.className = "circle-item";
      li.tabIndex = 0;
      li.dataset.i = String(i);
      li.setAttribute("aria-label", `${CIRCLE_NAMES[id]}, ${i + 1} of ${pinned.length}`);
      const grip = document.createElement("span");
      grip.className = "circle-grip";
      grip.setAttribute("aria-hidden", "true");
      const name = document.createElement("span");
      name.className = "circle-name";
      name.textContent = CIRCLE_NAMES[id];
      const off = document.createElement("button");
      off.type = "button";
      off.className = "circle-off";
      off.setAttribute("aria-label", `Take ${CIRCLE_NAMES[id]} off the circle`);
      off.textContent = "×";
      off.addEventListener("click", () => saveCircle(pinned.filter((p) => p !== id)));
      li.append(grip, name, off);
      li.addEventListener("keydown", (e) => {
        if (e.target !== li) return;
        if (e.key === "ArrowUp" || e.key === "ArrowDown") {
          e.preventDefault();
          moveCircle(i, i + (e.key === "ArrowUp" ? -1 : 1));
        } else if (e.key === "Delete" || e.key === "Backspace") {
          e.preventDefault();
          circleFocus = Math.min(i, pinned.length - 2);
          saveCircle(pinned.filter((p) => p !== id));
        }
      });
      li.addEventListener("pointerdown", (e) => {
        if (e.target === off || e.button !== 0) return;
        dragCircle(li, i, e);
      });
      return li;
    }),
  );
  if (!pinned.length) {
    const empty = document.createElement("li");
    empty.className = "circle-empty";
    empty.textContent = "Actions and More stay within reach.";
    circlePinned.append(empty);
  }
  if (circleFocus >= 0) (circlePinned.children[circleFocus] as HTMLElement | undefined)?.focus();
  circleFocus = -1;
  const full = pinned.length >= CIRCLE_MAX;
  circleMore.replaceChildren(
    ...PINNABLE.filter((id) => !pinned.includes(id)).map((id) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "chip";
      b.textContent = CIRCLE_NAMES[id];
      b.disabled = full;
      b.addEventListener("click", () => saveCircle([...pinned, id]));
      return b;
    }),
  );
  circleStatus.textContent = full ? "The circle is full. Take one off to add another." : "";
  circleSmart.setAttribute("aria-checked", String(settings.circleSmart));
  stayToggle.setAttribute("aria-checked", String(settings.stay));
  document.querySelectorAll<HTMLButtonElement>("[data-wander]").forEach((b) => b.setAttribute("aria-checked", String(b.dataset.wander === settings!.wander)));
  document.querySelectorAll<HTMLButtonElement>("[data-screens]").forEach((b) => b.setAttribute("aria-checked", String(b.dataset.screens === settings!.screens)));
  $("dock-row").hidden = !settings.mac;
  dockToggle.setAttribute("aria-checked", String(settings.hideDock));
}

/** Drag a row to a new place in the list. The other rows slide out of its way. */
function dragCircle(li: HTMLElement, from: number, start: PointerEvent) {
  const rows = [...circlePinned.querySelectorAll<HTMLElement>(".circle-item")];
  const step = rows.length > 1 ? rows[1].getBoundingClientRect().top - rows[0].getBoundingClientRect().top : li.offsetHeight;
  let to = from;
  let moved = false;
  const move = (e: PointerEvent) => {
    const dy = e.clientY - start.clientY;
    if (!moved && Math.abs(dy) < 4) return;
    if (!moved) {
      moved = true;
      li.setPointerCapture(start.pointerId);
      li.classList.add("dragging");
    }
    to = Math.max(0, Math.min(rows.length - 1, from + Math.round(dy / step)));
    li.style.transform = `translateY(${Math.max(-from * step, Math.min((rows.length - 1 - from) * step, dy))}px)`;
    rows.forEach((r, i) => {
      if (r === li) return;
      const shift = i > from && i <= to ? -step : i < from && i >= to ? step : 0;
      r.style.transform = shift ? `translateY(${shift}px)` : "";
    });
  };
  const end = () => {
    li.removeEventListener("pointermove", move);
    li.removeEventListener("pointerup", end);
    li.removeEventListener("pointercancel", end);
    if (!moved) return;
    circleFocus = to;
    if (to !== from) return moveCircle(from, to);
    renderCircle();
  };
  li.addEventListener("pointermove", move);
  li.addEventListener("pointerup", end);
  li.addEventListener("pointercancel", end);
}

circleSmart.addEventListener("click", () => {
  if (!settings) return;
  const smart = !settings.circleSmart;
  settings = { ...settings, circleSmart: smart };
  renderCircle();
  void invoke("set_circle", { smart }).catch(() => {});
});
stayToggle.addEventListener("click", () => {
  if (!settings) return;
  const on = !settings.stay;
  settings = { ...settings, stay: on };
  renderCircle();
  void invoke("set_stay", { on }).catch(() => {});
});
document.querySelectorAll<HTMLButtonElement>("[data-wander]").forEach((b) =>
  b.addEventListener("click", () => {
    if (!settings) return;
    const level = b.dataset.wander as Settings["wander"];
    settings = { ...settings, wander: level };
    renderCircle();
    void invoke("set_wander", { level }).catch(() => {});
  }),
);

document.querySelectorAll<HTMLButtonElement>("[data-screens]").forEach((b) =>
  b.addEventListener("click", () => {
    if (!settings) return;
    const mode = b.dataset.screens === "one" ? "one" : "all";
    settings = { ...settings, screens: mode };
    renderCircle();
    void invoke("set_screens", { mode }).catch(() => {});
  }),
);
dockToggle.addEventListener("click", () => {
  if (!settings) return;
  const on = !settings.hideDock;
  settings = { ...settings, hideDock: on };
  renderCircle();
  void invoke("set_hide_dock", { on }).catch(() => {});
});

// ---------- Start ----------

const planner = initPlannerSettings();
const calendar = initCalendarSettings();

function apply(s: Settings) {
  const mascotChanged = !settings || s.mascotId !== settings.mascotId;
  settings = { ...s, circle: pinsFor(s.circle) };
  const appVersion = $("app-version");
  appVersion.textContent = `Version ${s.version}`;
  appVersion.hidden = !s.version;
  if (mascotChanged && !previewId) showInPreview(s.mascotId);
  renderSaved();
  renderAccount();
  renderHook();
  renderWatch();
  renderFeed();
  planner.apply(s);
  // The actions circle and Where it stays. Not while a row is being dragged.
  if (!document.querySelector(".circle-item.dragging")) renderCircle();
}

preview.addEventListener("hatchling:ready", () => {
  if (!previewId) currentName.textContent = (preview.recipe as { name?: string } | null)?.name ?? "your mascot";
});

async function initUpdates() {
  const button = $<HTMLButtonElement>("update-action");
  const status = $("update-status");
  let version: string | null = null;
  function draw(next: string | null, enabled: boolean, message?: string) {
    version = next;
    button.disabled = !enabled;
    button.classList.toggle("primary", !!version);
    button.textContent = version ? "Install and restart" : "Check for updates";
    status.textContent = version ? `Version ${version} is available.` :
      message && message !== "Check for updates" ? message : "Desktop updates";
    if (message?.startsWith("Update failed")) status.textContent = message;
  }
  const failed = () => draw(version, true, "Update failed. Try again.");
  async function refresh() {
    const s = await invoke<{ version: string | null; busy: boolean }>("update_status");
    draw(s.version, !s.busy, s.busy ? "Checking for updates…" : undefined);
  }
  await listen<{ version: string | null; enabled: boolean; message: string }>("desktop:update", ({ payload }) => {
    draw(payload.version, payload.enabled, payload.message);
  });
  await listen("desktop:checked", () => void refresh().catch(failed));
  button.addEventListener("click", () => {
    button.disabled = true;
    void invoke("request_update", { version }).catch(failed);
  });
  await refresh().catch(failed);
}

async function main() {
  apply(await getSettings());
  void initUpdates();
  setStatus(DEFAULT_STATUS);
  await listen<Settings>("pet:settings", (e) => apply(e.payload));
  watchStatus = await invoke<WatchStatus>("get_watch_status");
  renderWatch();
  await listen<WatchStatus>("watch:status", (e) => {
    watchStatus = e.payload;
    renderWatch();
  });
  initLofiSettings();
  await planner.start();
  await calendar.start();
  initHelperSettings();
  void loadSaved();
  // Opened to a section (the tray's Reminders): scroll it into view, then and when asked again.
  const goTo = (section: string | null) => {
    const card = section ? document.getElementById(`${section}-card`) : null;
    if (!card) return;
    // Keep the installed version above the update button in view.
    const target = section === "updates" ? $("app-version") : card;
    target.scrollIntoView({ behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth", block: "start" });
    card.animate([{ boxShadow: "0 0 0 0 rgb(255 90 60 / 0.45)" }, { boxShadow: "0 0 0 6px rgb(255 90 60 / 0)" }], { duration: 900, easing: "cubic-bezier(0.22, 1, 0.36, 1)" });
  };
  void invoke<string | null>("settings_section").then((s) => requestAnimationFrame(() => goTo(s))).catch(() => {});
  await listen<string>("settings:section", (e) => goTo(e.payload));
  // Back in front, perhaps after saving a new mascot on the site: read the list again.
  void win.onFocusChanged(({ payload }) => {
    if (payload) void loadSaved();
  });
  // Show the window once it has drawn, so it never flashes an empty frame.
  requestAnimationFrame(() => {
    void win
      .show()
      .then(() => win.setFocus())
      .then(() => win.isFocused())
      .then((f) => governor.setFocused(f))
      .catch(() => {});
  });
}

void main();
