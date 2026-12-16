/**
 * The sign-in window. It shows what the app decided (see src-tauri/src/access.rs) and passes
 * clicks on. It decides nothing itself: the app opens only when the Rust side says so.
 */
import "@fontsource-variable/inter";
import "@fontsource/instrument-serif";
import "./styles/settings.css";
import "./styles/gate.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import markUrl from "./assets/hatchling-mark.svg";
import type { AccessView } from "./shared";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const win = getCurrentWindow();
const gate = $("gate");
const copy = $("copy");
const title = $<HTMLHeadingElement>("title");
const body = $<HTMLParagraphElement>("body");
const who = $<HTMLParagraphElement>("who");
const primary = $<HTMLButtonElement>("primary");
const secondary = $<HTMLButtonElement>("secondary");
const tertiary = $<HTMLButtonElement>("tertiary");
const status = $<HTMLParagraphElement>("status");
$<HTMLImageElement>("mark").src = markUrl;

const PRICING = "https://get-hatchling.com/pricing";

interface Screen {
  title: string;
  body: string;
  primary?: { label: string; run: () => Promise<unknown> };
  secondary?: { label: string; run: () => Promise<unknown> };
  /** A plain text link under the buttons. */
  tertiary?: { label: string; run: () => Promise<unknown> };
  /** A quiet line under the buttons, with moving dots. */
  waiting?: string;
  /** A quiet line under the buttons, without dots. */
  note?: string;
}

const signIn = () => invoke("access_sign_in");
const signOut = () => invoke("access_sign_out");

function screenFor(v: AccessView): Screen {
  switch (v.status) {
    case "waiting":
      return {
        title: "Sign in to Hatchling",
        body: "A page opened in your browser. Sign in there with Google or email, then allow Hatchling Desktop.",
        primary: { label: "Open the page again", run: signIn },
        secondary: { label: "Cancel", run: () => invoke("access_cancel") },
        waiting: "Waiting for you in the browser",
      };
    case "checking":
      return { title: "Checking your licence…", body: "You are signed in. Hatchling is looking up your plan.", waiting: "One moment" };
    case "free":
      return {
        title: "Hatchling Desktop comes with Hatchling Lifetime.",
        body: "",
        primary: { label: "Get Lifetime", run: () => invoke("open_link", { url: PRICING }) },
        secondary: { label: "Use another account", run: () => invoke("access_switch") },
        tertiary: { label: "Sign out", run: signOut },
      };
    case "offline":
      return {
        title: "Could not reach Hatchling",
        body: "Hatchling Desktop checks your licence now and then. Connect to the internet and try again.",
        primary: { label: "Try again", run: () => invoke("access_recheck") },
        secondary: { label: "Sign out", run: signOut },
      };
    default:
      return {
        title: "Sign in to Hatchling",
        body: "Hatchling Desktop comes with Hatchling Lifetime. Sign in with your Hatchling account to bring your mascot to your desktop.",
        primary: { label: "Continue in your browser", run: signIn },
        note: "Google or email",
      };
  }
}

let shown = "";
let swapTimer = 0;

function setButton(b: HTMLButtonElement, action: Screen["primary"]) {
  b.hidden = !action;
  b.removeAttribute("aria-busy");
  b.disabled = false;
  if (!action) return;
  b.textContent = action.label;
  b.onclick = () => {
    b.disabled = true;
    status.textContent = "";
    void action
      .run()
      .catch((e) => {
        status.dataset.kind = "error";
        status.textContent = String(e);
      })
      .finally(() => window.setTimeout(() => (b.disabled = false), 600));
  };
}

function paint(v: AccessView) {
  const s = screenFor(v);
  title.textContent = s.title;
  body.textContent = s.body;
  who.hidden = !(v.status === "free" && v.name);
  who.textContent = v.name ? `Signed in as ${v.name}` : "";
  setButton(primary, s.primary);
  setButton(secondary, s.secondary);
  setButton(tertiary, s.tertiary);
  status.dataset.kind = v.message ? "error" : "info";
  status.textContent = v.message ?? s.waiting ?? s.note ?? "";
  if (!v.message && s.waiting) {
    const dots = document.createElement("span");
    dots.className = "gate-dots";
    dots.setAttribute("aria-hidden", "true");
    dots.append(document.createElement("i"), document.createElement("i"), document.createElement("i"));
    status.append(dots);
  }
}

function render(v: AccessView) {
  // Open: the app closes this window itself.
  if (v.status === "open") return;
  const key = `${v.status}|${v.name ?? ""}|${v.message ?? ""}`;
  if (key === shown) return;
  const first = shown === "";
  shown = key;
  window.clearTimeout(swapTimer);
  if (first) {
    paint(v);
    gate.dataset.status = v.status;
    return;
  }
  // The words slide out, change, and slide back in.
  copy.dataset.swap = "true";
  swapTimer = window.setTimeout(() => {
    paint(v);
    gate.dataset.status = v.status;
    copy.dataset.swap = "false";
  }, 200);
}

async function main() {
  await listen<AccessView>("access:state", (e) => render(e.payload));
  render(await invoke<AccessView>("access_state"));
  // Back from the browser (perhaps with Lifetime now): ask again.
  void win.onFocusChanged(({ payload }) => {
    if (payload && /^(free|offline)\|/.test(shown)) void invoke("access_recheck").catch(() => {});
  });
  requestAnimationFrame(() => {
    void win
      .show()
      .then(() => win.setFocus())
      .catch(() => {});
  });
}

void main();
