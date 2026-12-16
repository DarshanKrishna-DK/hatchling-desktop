/**
 * Screenshot buddy: the window over one screen. It shows that screen as it was captured,
 * dimmed, and the user drags out the area to keep (or picks Whole screen). The area goes back
 * to the app as fractions of the screen, so the scale of the page never changes the pixels
 * (see src-tauri/src/shot.rs).
 */
import "@fontsource-variable/inter";
import "../styles/shot.css";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

const index = (window as unknown as { __HATCHLING_SHOT__?: number }).__HATCHLING_SHOT__ ?? 0;
const win = getCurrentWindow();
const screen = document.getElementById("screen") as HTMLImageElement;
const area = document.getElementById("area") as HTMLDivElement;
const size = document.getElementById("size") as HTMLSpanElement;
const bar = document.getElementById("bar") as HTMLDivElement;

/** Smaller than this (CSS pixels) is a click, not an area. */
const MIN = 4;

let start: { x: number; y: number } | null = null;
let rect = { x: 0, y: 0, w: 0, h: 0 };
let done = false;

async function load() {
  try {
    const bytes = await invoke<ArrayBuffer>("shot_frame", { index });
    const url = URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
    screen.src = url;
    area.style.backgroundImage = `url("${url}")`;
    await screen.decode();
  } catch {
    // Without its picture the window has nothing to show: give up on the whole screenshot.
    return void invoke("shot_cancel").catch(() => {});
  }
  document.documentElement.classList.add("ready");
  await win.show().catch(() => {});
  await win.setFocus().catch(() => {});
}

function take(full: boolean) {
  if (done) return;
  done = true;
  document.documentElement.classList.add("taking");
  const W = window.innerWidth;
  const H = window.innerHeight;
  const frac = full ? null : [rect.x / W, rect.y / H, rect.w / W, rect.h / H];
  void invoke("shot_take", { index, area: frac }).catch(() => {
    done = false;
    document.documentElement.classList.remove("taking");
  });
}

function cancel() {
  if (done) return;
  done = true;
  void invoke("shot_cancel").catch(() => {});
}

function draw() {
  area.hidden = rect.w < 1 || rect.h < 1;
  area.style.backgroundPosition = `${-rect.x}px ${-rect.y}px`;
  area.style.transform = `translate(${rect.x}px, ${rect.y}px)`;
  area.style.width = `${rect.w}px`;
  area.style.height = `${rect.h}px`;
  // The size in real pixels of the screen.
  const f = window.devicePixelRatio || 1;
  size.textContent = `${Math.round(rect.w * f)} × ${Math.round(rect.h * f)}`;
  // Room for the size above the area; inside it when the area touches the top.
  size.classList.toggle("inside", rect.y < 30);
}

window.addEventListener("pointerdown", (e) => {
  if (e.button !== 0 || done || (e.target as HTMLElement).closest(".shot-bar")) return;
  start = { x: e.clientX, y: e.clientY };
  rect = { x: e.clientX, y: e.clientY, w: 0, h: 0 };
  (e.target as Element).setPointerCapture?.(e.pointerId);
  bar.classList.add("away");
  draw();
});

window.addEventListener("pointermove", (e) => {
  if (!start) return;
  const x = Math.min(Math.max(e.clientX, 0), window.innerWidth);
  const y = Math.min(Math.max(e.clientY, 0), window.innerHeight);
  rect = { x: Math.min(start.x, x), y: Math.min(start.y, y), w: Math.abs(x - start.x), h: Math.abs(y - start.y) };
  draw();
});

window.addEventListener("pointerup", () => {
  if (!start) return;
  start = null;
  if (rect.w >= MIN && rect.h >= MIN) return take(false);
  // Only a click: start again.
  rect = { x: 0, y: 0, w: 0, h: 0 };
  bar.classList.remove("away");
  draw();
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.preventDefault();
    if (start) {
      // Esc in the middle of a drag drops the area; a second Esc leaves.
      start = null;
      rect = { x: 0, y: 0, w: 0, h: 0 };
      bar.classList.remove("away");
      return draw();
    }
    cancel();
  } else if (e.key === "Enter" && !start) {
    e.preventDefault();
    take(true);
  }
});

(document.getElementById("whole") as HTMLButtonElement).addEventListener("click", () => take(true));
(document.getElementById("cancel") as HTMLButtonElement).addEventListener("click", cancel);
window.addEventListener("contextmenu", (e) => e.preventDefault());

void load();
