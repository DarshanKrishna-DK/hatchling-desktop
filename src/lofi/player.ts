/**
 * The mini player window. It holds no music of its own: it shows the state the mascot window
 * sends (`lofi:state`) and sends commands back (`lofi:cmd`). It closes when you click away,
 * press Escape, or right click the mascot again.
 */
import "@fontsource-variable/inter";
import "@fontsource/instrument-serif";
import "../styles/lofi.css";
import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { CMD_EVENT, MOOD_LABEL, STATE_EVENT, type LofiCmd, type LofiState, type MoodChoice } from "./protocol";
import { MOODS } from "./tracks";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const win = getCurrentWindow();
const card = $("player");
const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;

const send = (cmd: LofiCmd) => void emitTo("main", CMD_EVENT, cmd).catch(() => {});
const clock = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;

let state: LofiState | null = null;
let closing = false;
let openedAt = performance.now();

// ---------- Moods ----------

const MOOD_CHOICES: MoodChoice[] = ["all", ...MOODS, "liked"];
const moods = $("moods");
const moodButtons = MOOD_CHOICES.map((m) => {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "mood";
  b.setAttribute("role", "radio");
  b.setAttribute("aria-checked", "false");
  b.tabIndex = -1;
  b.dataset.mood = m;
  b.textContent = m === "all" ? "All" : MOOD_LABEL(m);
  b.addEventListener("click", () => chooseMood(m));
  moods.append(b);
  return b;
});

function chooseMood(m: MoodChoice) {
  send({ type: "mood", mood: m });
  // Picking a mood is asking for that music: start it if nothing plays.
  if (state?.status !== "playing") send({ type: "play" });
}

// Arrow keys move through the moods, as in any group of radio buttons.
moods.addEventListener("keydown", (e) => {
  const i = moodButtons.indexOf(document.activeElement as HTMLButtonElement);
  if (i < 0) return;
  const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
  if (!step) return;
  e.preventDefault();
  const next = moodButtons[(i + step + moodButtons.length) % moodButtons.length];
  next.focus();
  chooseMood(next.dataset.mood as MoodChoice);
});

// ---------- Controls ----------

const play = $<HTMLButtonElement>("play");
const volume = $<HTMLInputElement>("volume");
const like = $<HTMLButtonElement>("like");
const shuffle = $<HTMLButtonElement>("shuffle");
const sing = $<HTMLButtonElement>("sing");
const save = $<HTMLButtonElement>("save");

play.addEventListener("click", () => send({ type: "toggle" }));
$("next").addEventListener("click", () => send({ type: "next" }));
$("prev").addEventListener("click", () => send({ type: "prev" }));
like.addEventListener("click", () => send({ type: "like" }));
shuffle.addEventListener("click", () => send({ type: "shuffle", on: shuffle.getAttribute("aria-pressed") !== "true" }));
sing.addEventListener("click", () => send({ type: "sing", on: sing.getAttribute("aria-pressed") !== "true" }));
save.addEventListener("click", () => send({ type: "save" }));
$("close").addEventListener("click", () => close());

let volumeHeld = false;
const paintVolume = () => volume.style.setProperty("--fill", `${volume.value}%`);
volume.addEventListener("input", () => {
  paintVolume();
  send({ type: "volume", value: Number(volume.value) / 100 });
});
volume.addEventListener("pointerdown", () => (volumeHeld = true));
window.addEventListener("pointerup", () => (volumeHeld = false));

$("other-toggle").addEventListener("click", () => void invoke("media_control", { action: "toggle" }).catch(() => {}));
$("other-next").addEventListener("click", () => void invoke("media_control", { action: "next" }).catch(() => {}));

// ---------- Drawing the state ----------

let lastHeight = 0;

function render() {
  const s = state;
  if (!s) return;
  const playing = s.status === "playing";
  card.dataset.status = s.status;
  play.dataset.playing = String(playing);
  play.setAttribute("aria-label", playing ? "Pause" : "Play");

  const t = s.track;
  $("title").textContent = t ? t.name : "Press play";
  $("eyebrow").textContent = t ? `${t.mood} · ${t.key} · ${t.tempo} bpm` : "Lofi with your mascot";
  const liked = !!t && s.prefs.likes.includes(t.id);
  like.setAttribute("aria-pressed", String(liked));
  like.setAttribute("aria-label", liked ? "Remove the like from this track" : "Like this track");
  like.disabled = !t;

  if (!volumeHeld) {
    volume.value = String(Math.round(s.prefs.volume * 100));
    paintVolume();
  }
  let focusable = false;
  for (const b of moodButtons) {
    const on = b.dataset.mood === s.prefs.mood;
    b.setAttribute("aria-checked", String(on));
    b.tabIndex = on ? 0 : -1;
    focusable ||= on;
  }
  if (!focusable) moodButtons[0].tabIndex = 0;
  shuffle.setAttribute("aria-pressed", String(s.prefs.shuffle));
  sing.setAttribute("aria-pressed", String(s.prefs.sing));

  const savingNow = s.saving !== null;
  card.dataset.saving = String(savingNow);
  save.disabled = savingNow;
  $("save-text").textContent = savingNow ? `Saving ${Math.round((s.saving ?? 0) * 100)}%` : "Save as audio file";
  $("notice").textContent = s.notice ?? "";

  const o = s.other;
  const other = $("other");
  other.hidden = !o;
  if (o) {
    $("other-app").textContent = o.playing ? `Playing in ${o.app}` : `Paused in ${o.app}`;
    $("other-title").textContent = o.artist ? `${o.title} · ${o.artist}` : o.title;
    $("other-toggle").dataset.playing = String(o.playing);
    $("other-toggle").setAttribute("aria-label", o.playing ? `Pause ${o.app}` : `Play ${o.app}`);
    $("other-next").setAttribute("aria-label", `Next song in ${o.app}`);
  }
  tick();
  fit();
}

/** The time and the bar, carried forward from the last state while the music plays. */
function tick() {
  const s = state;
  if (!s) return;
  let fraction = 0;
  let text = "0:00";
  if (s.saving !== null) {
    fraction = s.saving;
    text = "Saving";
  } else if (s.total > 0) {
    const elapsed = Math.min(s.total, s.elapsed + (s.status === "playing" ? (Date.now() - s.at) / 1000 : 0));
    fraction = elapsed / s.total;
    text = `${clock(elapsed)} / ${clock(s.total)}`;
  }
  $("fill").style.transform = `scaleX(${Math.max(0, Math.min(1, fraction)).toFixed(4)})`;
  $("time").textContent = text;
}
window.setInterval(tick, 500);

/** Keep the window just big enough for the card, so it never covers more of the screen than it shows. */
function fit() {
  const height = card.offsetHeight + 28; // the body leaves 28 px around the card for its shadow
  if (Math.abs(height - lastHeight) < 2) return;
  lastHeight = height;
  void invoke<string>("lofi_place", { height })
    .then(place)
    .catch(() => {});
}

function place(side: string) {
  const p = side === "below" ? "below" : "above";
  document.body.dataset.place = p;
  card.dataset.place = p;
}

// ---------- Opening and closing ----------

function open() {
  openedAt = performance.now();
  requestAnimationFrame(() => {
    void win
      .show()
      .then(() => win.setFocus())
      .catch(() => {});
    // The bloom starts on the frame after the window shows.
    requestAnimationFrame(() => {
      card.classList.add("open");
      // Focus the card, not a button: Space plays and pauses, and Tab walks through the controls.
      card.focus({ preventScroll: true });
    });
  });
}

function close() {
  if (closing) return;
  closing = true;
  card.classList.add("closing");
  window.setTimeout(() => void invoke("lofi_player", { open: false }).catch(() => {}), reduced ? 0 : 170);
}

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") return close();
  // Space plays and pauses unless a control has the focus (then it presses that control).
  const el = e.target as HTMLElement | null;
  if (e.key === " " && (!el || el === document.body || el === card)) {
    e.preventDefault();
    send({ type: "toggle" });
  }
});
window.addEventListener("contextmenu", (e) => e.preventDefault());

// Click away and it tucks itself back in, unless it is in the middle of saving a file.
let blurTimer = 0;
function onFocus(focused: boolean) {
  window.clearTimeout(blurTimer);
  if (focused) return;
  blurTimer = window.setTimeout(() => {
    if (state && state.saving !== null) return;
    if (performance.now() - openedAt < 700) return;
    close();
  }, 260);
}
void win.onFocusChanged(({ payload }) => onFocus(payload)).catch(() => {});

async function main() {
  await listen<LofiState>(STATE_EVENT, (e) => {
    state = e.payload;
    render();
  });
  await listen<string>("lofi:place", (e) => place(e.payload));
  place(await invoke<string>("lofi_place", { height: null }).catch(() => "above"));
  send({ type: "hello" });
  open();
}

void main();
