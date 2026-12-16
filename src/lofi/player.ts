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
import { trackSeconds } from "./form";
import { CMD_EVENT, MOOD_LABEL, STATE_EVENT, tracksFor, type LofiCmd, type LofiState, type MoodChoice } from "./protocol";
import { nextRepeat, type RepeatMode } from "./queue";
import { clockText } from "./timeline";
import { MOODS, MOOD_SPECS, TRACKS, type TrackRecipe } from "./tracks";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const win = getCurrentWindow();
const card = $("player");
const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;

const send = (cmd: LofiCmd) => void emitTo("main", CMD_EVENT, cmd).catch(() => {});
const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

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
const repeat = $<HTMLButtonElement>("repeat");
const sing = $<HTMLButtonElement>("sing");
const save = $<HTMLButtonElement>("save");

const REPEAT_LABEL: Record<RepeatMode, string> = { off: "Repeat: off", all: "Repeat: all tracks", one: "Repeat: this track" };

play.addEventListener("click", () => send({ type: "toggle" }));
$("next").addEventListener("click", () => send({ type: "next" }));
$("prev").addEventListener("click", () => send({ type: "prev" }));
like.addEventListener("click", () => send({ type: "like" }));
shuffle.addEventListener("click", toggleShuffle);
repeat.addEventListener("click", cycleRepeat);
sing.addEventListener("click", () => send({ type: "sing", on: sing.getAttribute("aria-pressed") !== "true" }));
save.addEventListener("click", () => send({ type: "save" }));
$("close").addEventListener("click", () => close());

function toggleShuffle() {
  send({ type: "shuffle", on: !state?.prefs.shuffle });
}
function cycleRepeat() {
  send({ type: "repeat", mode: nextRepeat(state?.prefs.repeat ?? "all") });
}

let volumeHeld = false;
const paintVolume = () => volume.style.setProperty("--fill", `${volume.value}%`);
volume.addEventListener("input", () => {
  paintVolume();
  send({ type: "volume", value: Number(volume.value) / 100 });
});
volume.addEventListener("pointerdown", () => (volumeHeld = true));
window.addEventListener("pointerup", () => (volumeHeld = false));
function nudgeVolume(by: number) {
  if (!state) return;
  const value = clamp(Math.round(state.prefs.volume * 100) + by, 0, 100);
  state.prefs.volume = value / 100;
  volume.value = String(value);
  paintVolume();
  send({ type: "volume", value: value / 100 });
}

$("other-toggle").addEventListener("click", () => void invoke("media_control", { action: "toggle" }).catch(() => {}));
$("other-next").addEventListener("click", () => void invoke("media_control", { action: "next" }).catch(() => {}));

// ---------- The progress bar ----------
// Drag it or click it to move through the track; the arrow keys move five seconds.

const seekBar = $("seek");
const elapsedText = $("elapsed");
const totalText = $("total");
/** While the bar is being dragged: the place under the pointer, in seconds. */
let scrub: number | null = null;
let shown = -1;

/** Seconds into the track right now, carried forward from the last state while the music plays. */
function elapsedNow(): number {
  const s = state;
  if (!s || s.total <= 0) return 0;
  return clamp(s.elapsed + (s.status === "playing" ? (Date.now() - s.at) / 1000 : 0), 0, s.total);
}

function seekTo(position: number) {
  const s = state;
  if (!s || !s.track || s.total <= 0 || s.saving !== null) return;
  const to = clamp(position, 0, s.total);
  // Show it at once; the mascot window confirms with its next state.
  s.elapsed = to;
  s.at = Date.now();
  send({ type: "seek", position: to });
  tick(true);
}

const pointerSeconds = (e: PointerEvent): number => {
  const box = seekBar.getBoundingClientRect();
  return clamp((e.clientX - box.left) / Math.max(1, box.width), 0, 1) * (state?.total ?? 0);
};

seekBar.addEventListener("pointerdown", (e) => {
  if (e.button !== 0 || !state?.track || state.total <= 0 || state.saving !== null) return;
  e.preventDefault();
  seekBar.setPointerCapture(e.pointerId);
  seekBar.focus({ preventScroll: true });
  scrub = pointerSeconds(e);
  seekBar.dataset.held = "true";
  tick(true);
});
seekBar.addEventListener("pointermove", (e) => {
  if (scrub === null) return;
  scrub = pointerSeconds(e);
  tick(true);
});
function endScrub(e: PointerEvent, commit: boolean) {
  if (scrub === null) return;
  const to = commit ? pointerSeconds(e) : null;
  scrub = null;
  delete seekBar.dataset.held;
  if (seekBar.hasPointerCapture(e.pointerId)) seekBar.releasePointerCapture(e.pointerId);
  if (to !== null) seekTo(to);
  else tick(true);
}
seekBar.addEventListener("pointerup", (e) => endScrub(e, true));
seekBar.addEventListener("pointercancel", (e) => endScrub(e, false));

seekBar.addEventListener("keydown", (e) => {
  const total = state?.total ?? 0;
  if (total <= 0 || e.ctrlKey || e.metaKey || e.altKey) return;
  const now = elapsedNow();
  const to =
    e.key === "ArrowRight" || e.key === "ArrowUp"
      ? now + 5
      : e.key === "ArrowLeft" || e.key === "ArrowDown"
        ? now - 5
        : e.key === "PageUp"
          ? now + 15
          : e.key === "PageDown"
            ? now - 15
            : e.key === "Home"
              ? 0
              : e.key === "End"
                ? total - 1
                : null;
  if (to === null) return;
  e.preventDefault();
  e.stopPropagation();
  seekTo(to);
});

/** The times and the bar. `jump` moves the bar at once (a seek, a new track); otherwise it glides. */
function tick(jump = false) {
  const s = state;
  if (!s) return;
  let fraction = 0;
  let left = "0:00";
  let right = "0:00";
  let now = 0;
  if (s.saving !== null) {
    fraction = s.saving;
    left = "Saving";
    right = `${Math.round(s.saving * 100)}%`;
  } else if (s.total > 0) {
    now = scrub ?? elapsedNow();
    fraction = now / s.total;
    left = clockText(now);
    right = clockText(s.total);
  }
  fraction = clamp(fraction, 0, 1);
  // A step much larger than half a second of music is a jump: do not glide through it.
  const far = shown < 0 || Math.abs(fraction - shown) * Math.max(1, s.total) > 1.6;
  seekBar.dataset.jump = String(jump || far || scrub !== null);
  seekBar.style.setProperty("--p", fraction.toFixed(4));
  shown = fraction;
  elapsedText.textContent = left;
  totalText.textContent = right;
  seekBar.setAttribute("aria-valuemax", String(Math.round(s.total)));
  seekBar.setAttribute("aria-valuenow", String(Math.round(now)));
  seekBar.setAttribute("aria-valuetext", s.saving !== null ? `Saving, ${right}` : `${left} of ${right}`);
}
window.setInterval(() => tick(), 500);

// ---------- The track list ----------
// The tracks of the mood, in their order. Click one to play it; the heart keeps it in Liked.

const rows = $<HTMLOListElement>("rows");
const seconds = new Map<string, number>();
const lengthOf = (t: TrackRecipe): number => {
  let v = seconds.get(t.id);
  if (v === undefined) seconds.set(t.id, (v = trackSeconds(t)));
  return v;
};
let listKey = "";
let listed: readonly TrackRecipe[] = [];
let shownTrack = "";

const HEART = '<svg viewBox="0 0 20 20" aria-hidden="true"><path d="M10 16.4S3.6 12.7 3.6 8.2a3.4 3.4 0 0 1 6.4-1.6 3.4 3.4 0 0 1 6.4 1.6c0 4.5-6.4 8.2-6.4 8.2z" /></svg>';

function buildList(s: LofiState) {
  const mixed = s.mood === "all" || s.mood === "liked";
  const none = s.mood === "liked" && !TRACKS.some((t) => s.prefs.likes.includes(t.id));
  const key = `${s.mood}|${s.mood === "liked" ? s.prefs.likes.join(",") : ""}`;
  if (key === listKey) return;
  listKey = key;
  listed = tracksFor(s.mood, s.prefs.likes);
  const minutes = Math.round(listed.reduce((sum, t) => sum + lengthOf(t), 0) / 60);
  $("queue-name").textContent = MOOD_LABEL(s.mood);
  $("queue-count").textContent = none ? "" : `${listed.length} ${listed.length === 1 ? "track" : "tracks"} · ${minutes} min`;
  $("queue-about").textContent = none
    ? "No liked tracks yet. Tap a heart to keep a track here."
    : s.mood === "all"
      ? "Every mood, one after the other"
      : s.mood === "liked"
        ? "The tracks you gave a heart"
        : MOOD_SPECS[s.mood].about;
  rows.replaceChildren(
    ...listed.map((t, i) => {
      const li = document.createElement("li");
      li.className = "row";
      li.dataset.id = t.id;
      const main = document.createElement("button");
      main.type = "button";
      main.className = "row-main";
      main.tabIndex = i === 0 ? 0 : -1;
      const mark = document.createElement("span");
      mark.className = "row-mark";
      mark.innerHTML = `<span class="row-num">${i + 1}</span><span class="eq" aria-hidden="true"><i></i><i></i><i></i></span>`;
      const name = document.createElement("span");
      name.className = "row-name";
      name.textContent = t.name;
      const time = document.createElement("span");
      time.className = "row-time";
      time.textContent = clockText(lengthOf(t));
      main.append(mark, name);
      if (mixed) {
        const tag = document.createElement("span");
        tag.className = "row-mood";
        tag.textContent = t.mood;
        main.append(tag);
      }
      main.append(time);
      main.addEventListener("click", () => send({ type: "play", id: t.id }));
      const heart = document.createElement("button");
      heart.type = "button";
      heart.className = "row-like";
      heart.tabIndex = -1;
      heart.innerHTML = HEART;
      heart.addEventListener("click", () => send({ type: "like", id: t.id }));
      li.append(main, heart);
      return li;
    }),
  );
  shownTrack = "";
}

function paintList(s: LofiState) {
  buildList(s);
  const id = s.track?.id ?? "";
  for (const li of rows.children as HTMLCollectionOf<HTMLLIElement>) {
    const t = li.dataset.id!;
    const on = t === id;
    const liked = s.prefs.likes.includes(t);
    const name = li.querySelector(".row-name")!.textContent;
    if (on) li.setAttribute("aria-current", "true");
    else li.removeAttribute("aria-current");
    const main = li.firstElementChild as HTMLButtonElement;
    main.setAttribute("aria-label", `${on ? (s.status === "playing" ? "Playing: " : "Ready: ") : "Play "}${name}`);
    const heart = li.lastElementChild as HTMLButtonElement;
    heart.setAttribute("aria-pressed", String(liked));
    heart.setAttribute("aria-label", liked ? `Remove the like from ${name}` : `Like ${name}`);
  }
  if (id !== shownTrack) {
    shownTrack = id;
    // Keep the track that is on in view, without moving the list under a pointer that is in it.
    const li = id ? rows.querySelector<HTMLLIElement>(`[data-id="${id}"]`) : null;
    if (li && !rows.matches(":hover")) {
      const top = li.offsetTop - rows.offsetTop;
      const want = clamp(top - (rows.clientHeight - li.offsetHeight) / 2, 0, rows.scrollHeight - rows.clientHeight);
      rows.scrollTo({ top: want, behavior: reduced || !card.classList.contains("open") ? "auto" : "smooth" });
    }
  }
}

// Up and Down walk the list, Left and Right move between a track and its heart.
rows.addEventListener("keydown", (e) => {
  const el = document.activeElement as HTMLElement | null;
  const li = el?.closest<HTMLLIElement>(".row");
  if (!li || e.ctrlKey || e.metaKey || e.altKey) return;
  const main = li.firstElementChild as HTMLButtonElement;
  const heart = li.lastElementChild as HTMLButtonElement;
  let to: HTMLElement | null = null;
  if (e.key === "ArrowDown") to = (li.nextElementSibling?.firstElementChild as HTMLElement | null) ?? null;
  else if (e.key === "ArrowUp") to = (li.previousElementSibling?.firstElementChild as HTMLElement | null) ?? null;
  else if (e.key === "Home") to = rows.firstElementChild?.firstElementChild as HTMLElement | null;
  else if (e.key === "End") to = rows.lastElementChild?.firstElementChild as HTMLElement | null;
  else if (e.key === "ArrowRight" && el === main) to = heart;
  else if (e.key === "ArrowLeft" && el === heart) to = main;
  else return;
  e.preventDefault();
  e.stopPropagation();
  to?.focus();
});
// One stop for Tab in the whole list: the row that last had the focus.
rows.addEventListener("focusin", (e) => {
  const li = (e.target as HTMLElement).closest(".row");
  if (!li) return;
  for (const b of rows.querySelectorAll<HTMLButtonElement>(".row-main")) b.tabIndex = b.parentElement === li ? 0 : -1;
});

// ---------- Drawing the state ----------

let lastHeight = 0;
let lastTrack = "";

function render() {
  const s = state;
  if (!s) return;
  const playing = s.status === "playing";
  card.dataset.status = s.status;
  play.dataset.playing = String(playing);
  play.setAttribute("aria-label", playing ? "Pause" : "Play");

  const t = s.track;
  $("title").textContent = t ? t.name : "Press play";
  $("eyebrow").textContent = t ? `${t.mood} · ${t.key} · ${t.tempo} bpm` : "Music with your mascot";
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
    const on = b.dataset.mood === s.mood;
    b.setAttribute("aria-checked", String(on));
    b.tabIndex = on ? 0 : -1;
    focusable ||= on;
  }
  if (!focusable) moodButtons[0].tabIndex = 0;
  shuffle.setAttribute("aria-pressed", String(s.prefs.shuffle));
  shuffle.setAttribute("aria-label", s.prefs.shuffle ? "Shuffle: on" : "Shuffle: off");
  repeat.dataset.mode = s.prefs.repeat;
  repeat.setAttribute("aria-label", REPEAT_LABEL[s.prefs.repeat]);
  sing.setAttribute("aria-pressed", String(s.prefs.sing));
  seekBar.setAttribute("aria-disabled", String(!t || s.total <= 0 || s.saving !== null));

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
  paintList(s);
  const id = t?.id ?? "";
  tick(id !== lastTrack);
  lastTrack = id;
  fit();
}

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
  refocused = false;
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

// Keys, while the player has the focus. A control that has its own use for a key keeps it:
// the arrows in the moods, the track list, the volume and the progress bar stay theirs.
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") return close();
  if (e.altKey || e.metaKey) return;
  const el = e.target as HTMLElement | null;
  const onCard = !el || el === document.body || el === card;
  const inButton = !!el?.closest("button");
  const ownsArrows = !!el?.closest('.moods, .rows, input[type="range"], [role="slider"]');
  const done = () => e.preventDefault();
  if (e.ctrlKey) {
    // As in the players people know: Ctrl with the arrows skips tracks and sets the volume.
    if (e.key === "ArrowRight") return done(), send({ type: "next" });
    if (e.key === "ArrowLeft") return done(), send({ type: "prev" });
    if (e.key === "ArrowUp") return done(), nudgeVolume(5);
    if (e.key === "ArrowDown") return done(), nudgeVolume(-5);
    return;
  }
  // Space plays and pauses unless a control has the focus (then it presses that control).
  if (e.key === " " && (onCard || el === seekBar)) return done(), send({ type: "toggle" });
  if (!ownsArrows) {
    if (e.key === "ArrowRight") return done(), seekTo(elapsedNow() + 5);
    if (e.key === "ArrowLeft") return done(), seekTo(elapsedNow() - 5);
    if (e.key === "ArrowUp") return done(), nudgeVolume(5);
    if (e.key === "ArrowDown") return done(), nudgeVolume(-5);
  }
  if (e.repeat || (inButton && e.key === "Enter")) return;
  const k = e.key.toLowerCase();
  if (k === "s") return done(), toggleShuffle();
  if (k === "r") return done(), cycleRepeat();
  if (k === "l") return done(), send({ type: "like" });
  if (k === "n") return done(), send({ type: "next" });
  if (k === "p") return done(), send({ type: "prev" });
});
window.addEventListener("contextmenu", (e) => e.preventDefault());

// Click away and it tucks itself back in, unless it is in the middle of saving a file.
let blurTimer = 0;
// Opened from the actions circle, the circle closing (or a busy machine finishing the mascot's
// click) can take the focus back from the player a moment after it shows. That is not the user
// clicking away, so in the first moments the player takes the focus back once instead of closing.
const SETTLE_MS = 1500;
let refocused = false;
function onFocus(focused: boolean) {
  window.clearTimeout(blurTimer);
  if (focused) return;
  blurTimer = window.setTimeout(() => {
    if (state && state.saving !== null) return;
    if (performance.now() - openedAt < SETTLE_MS) {
      if (!refocused) {
        refocused = true;
        void win.setFocus().catch(() => {});
      }
      return;
    }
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
