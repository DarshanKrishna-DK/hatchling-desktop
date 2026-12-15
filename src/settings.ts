/** The settings window: choose the mascot, try moves and see the local hook details. */
import "get-hatchling/element";
import "@fontsource-variable/inter";
import "@fontsource/instrument-serif";
import "@fontsource-variable/jetbrains-mono";
import "./styles/settings.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { findMascotId, GUNDU_JSON } from "./gundu";
import { getSettings, routeLinksToBrowser, type MascotEl, type Settings } from "./shared";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const preview = $<MascotEl>("preview");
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

// ---------- Moves ----------

$("moves").addEventListener("click", (e) => {
  const b = (e.target as HTMLElement).closest<HTMLButtonElement>("button[data-move]");
  if (b) void invoke("play_move", { name: b.dataset.move });
});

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

// ---------- Start ----------

function apply(s: Settings) {
  const mascotChanged = !settings || s.mascotId !== settings.mascotId;
  settings = s;
  $("version").textContent = `Version ${s.version}`;
  if (mascotChanged && !previewId) showInPreview(s.mascotId);
  renderHook();
}

preview.addEventListener("hatchling:ready", () => {
  if (!previewId) currentName.textContent = (preview.recipe as { name?: string } | null)?.name ?? "your mascot";
});

async function main() {
  apply(await getSettings());
  setStatus(DEFAULT_STATUS);
  await listen<Settings>("pet:settings", (e) => apply(e.payload));
  // Show the window once it has drawn, so it never flashes an empty frame.
  requestAnimationFrame(() => {
    const w = getCurrentWindow();
    void w.show().then(() => w.setFocus());
  });
}

void main();
