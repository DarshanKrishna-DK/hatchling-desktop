/**
 * The "Music with your mascot" card in the settings window: play and pause, volume, singing,
 * ambience, shuffle, repeat, other players, and the collection with likes. Like the mini player it
 * only shows the state the mascot window sends and sends commands back.
 */
import "../styles/lofi-settings.css";
import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { trackSeconds } from "./form";
import { AMBIENCE_LABELS, CMD_EVENT, MOOD_LABEL, STATE_EVENT, type AmbienceChoice, type LofiCmd, type LofiState, type MoodChoice } from "./protocol";
import type { RepeatMode } from "./queue";
import { clockText } from "./timeline";
import { MOODS, MOOD_SPECS, TRACKS, type TrackRecipe } from "./tracks";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const send = (cmd: LofiCmd) => void emitTo("main", CMD_EVENT, cmd).catch(() => {});

const PLAY_ICON = '<svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3.6 2.2v7.6L10 6z"/></svg>';
const PAUSE_ICON = '<svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.8 2.2h2.4v7.6H2.8zM6.8 2.2h2.4v7.6H6.8z"/></svg>';
const HEART_ICON =
  '<svg viewBox="0 0 20 20" aria-hidden="true"><path d="M10 16.4S3.6 12.7 3.6 8.2a3.4 3.4 0 0 1 6.4-1.6 3.4 3.4 0 0 1 6.4 1.6c0 4.5-6.4 8.2-6.4 8.2z"/></svg>';
const NOTE = "Every track is written fresh from a short recipe, so it sounds the same each time and needs no download.";
const REPEAT_HINT: Record<RepeatMode, string> = {
  off: "The list plays once, then the music stops.",
  all: "When the list ends it starts again.",
  one: "The track that is on plays again each time it ends.",
};

/** A group of pills where one is chosen. Arrow keys move the choice, as with radio buttons. */
function choices<T extends string>(host: HTMLElement, items: readonly (readonly [T, string])[], pick: (value: T) => void) {
  const buttons = items.map(([value, label]) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "lofi-choice";
    b.setAttribute("role", "radio");
    b.setAttribute("aria-checked", "false");
    b.tabIndex = -1;
    b.dataset.value = value;
    b.textContent = label;
    b.addEventListener("click", () => pick(value));
    host.append(b);
    return b;
  });
  host.addEventListener("keydown", (e) => {
    const i = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (i < 0 || !step) return;
    e.preventDefault();
    const next = buttons[(i + step + buttons.length) % buttons.length];
    next.focus();
    pick(next.dataset.value as T);
  });
  return (value: string) => {
    let any = false;
    for (const b of buttons) {
      const on = b.dataset.value === value;
      b.setAttribute("aria-checked", String(on));
      b.tabIndex = on ? 0 : -1;
      any ||= on;
    }
    if (!any && buttons[0]) buttons[0].tabIndex = 0;
  };
}

export function initLofiSettings() {
  const card = $("lofi-card");
  if (!card) return;
  let state: LofiState | null = null;

  const play = $<HTMLButtonElement>("lofi-play");
  const volume = $<HTMLInputElement>("lofi-volume");
  const sing = $<HTMLButtonElement>("lofi-sing");
  const shuffle = $<HTMLButtonElement>("lofi-shuffle");
  const others = $<HTMLButtonElement>("lofi-others");
  const list = $<HTMLUListElement>("lofi-tracks");
  const note = $("lofi-note");

  play.addEventListener("click", () => send({ type: "toggle" }));
  $("lofi-next").addEventListener("click", () => send({ type: "next" }));
  $("lofi-open").addEventListener("click", () => void invoke("lofi_player", { open: true }).catch(() => {}));
  $("lofi-save").addEventListener("click", () => send({ type: "save" }));

  let held = false;
  const paint = () => volume.style.setProperty("--fill", `${volume.value}%`);
  volume.addEventListener("input", () => {
    paint();
    send({ type: "volume", value: Number(volume.value) / 100 });
  });
  volume.addEventListener("pointerdown", () => (held = true));
  window.addEventListener("pointerup", () => (held = false));

  const flip = (b: HTMLButtonElement, cmd: (on: boolean) => LofiCmd) =>
    b.addEventListener("click", () => {
      const on = b.getAttribute("aria-checked") !== "true";
      b.setAttribute("aria-checked", String(on)); // at once; the state that comes back confirms it
      send(cmd(on));
    });
  flip(sing, (on) => ({ type: "sing", on }));
  flip(shuffle, (on) => ({ type: "shuffle", on }));
  flip(others, (on) => ({ type: "others", on }));

  const setAmbience = choices<AmbienceChoice>(
    $("lofi-ambience"),
    (Object.keys(AMBIENCE_LABELS) as AmbienceChoice[]).map((k) => [k, AMBIENCE_LABELS[k]] as const),
    (value) => send({ type: "ambience", value }),
  );
  const setRepeat = choices<RepeatMode>(
    $("lofi-repeat"),
    [
      ["off", "Off"],
      ["all", "All tracks"],
      ["one", "This track"],
    ],
    (mode) => send({ type: "repeat", mode }),
  );
  const moodItems: (readonly [MoodChoice, string])[] = [["all", "All"], ...MOODS.map((m) => [m, m] as const), ["liked", "Liked"]];
  const setMood = choices<MoodChoice>($("lofi-moods"), moodItems, (mood) => send({ type: "mood", mood }));

  // ---------- The collection ----------

  const rows = new Map<string, { li: HTMLLIElement; play: HTMLButtonElement; mark: HTMLElement; like: HTMLButtonElement }>();
  const empty = document.createElement("li");
  empty.className = "lofi-empty";
  empty.textContent = "No liked tracks yet. Press the heart beside a track to keep it here.";
  for (const t of TRACKS) {
    const li = document.createElement("li");
    li.className = "lofi-track";
    const p = document.createElement("button");
    p.type = "button";
    p.className = "lofi-track-play";
    const mark = document.createElement("span");
    mark.className = "lofi-track-mark";
    mark.innerHTML = PLAY_ICON;
    const name = document.createElement("span");
    name.className = "lofi-track-name";
    name.textContent = t.name;
    const meta = document.createElement("span");
    meta.className = "lofi-track-meta";
    meta.textContent = `${t.mood} · ${t.tempo} bpm · ${clockText(trackSeconds(t))}`;
    p.append(mark, name, meta);
    p.addEventListener("click", () => {
      const current = state?.track?.id === t.id;
      if (current && state?.status === "playing") send({ type: "pause" });
      else if (current && state?.status === "paused") send({ type: "play" });
      else send({ type: "play", id: t.id });
    });
    const like = document.createElement("button");
    like.type = "button";
    like.className = "lofi-track-like";
    like.innerHTML = HEART_ICON;
    like.addEventListener("click", () => send({ type: "like", id: t.id }));
    li.append(p, like);
    rows.set(t.id, { li, play: p, mark, like });
  }

  function visible(t: TrackRecipe, mood: MoodChoice, likes: string[]) {
    return mood === "all" || (mood === "liked" ? likes.includes(t.id) : t.mood === mood);
  }

  let listed = "";
  function render() {
    const s = state;
    if (!s) return;
    const playing = s.status === "playing";
    card.dataset.status = s.status;
    const pill = $("lofi-state");
    pill.dataset.tone = playing ? "live" : s.status === "paused" ? "wait" : "off";
    $("lofi-state-text").textContent = playing && s.track ? `Playing ${s.track.name}` : s.status === "paused" ? "Paused" : "Off";
    play.textContent = playing ? "Pause" : "Play";

    if (!held) {
      volume.value = String(Math.round(s.prefs.volume * 100));
      paint();
    }
    sing.setAttribute("aria-checked", String(s.prefs.sing));
    shuffle.setAttribute("aria-checked", String(s.prefs.shuffle));
    others.setAttribute("aria-checked", String(s.prefs.others));
    setAmbience(s.prefs.ambience);
    setRepeat(s.prefs.repeat);
    $("lofi-repeat-hint").textContent = REPEAT_HINT[s.prefs.repeat];
    const mood = s.prefs.mood;
    setMood(mood);
    $("lofi-mood-about").textContent = mood === "all" ? "Every mood, one after the other." : mood === "liked" ? "Only the tracks you gave a heart." : `${MOOD_SPECS[mood].about}.`;

    const tracks = TRACKS.filter((t) => visible(t, mood, s.prefs.likes));
    const key = tracks.map((t) => t.id).join(",");
    if (key !== listed) {
      listed = key;
      list.replaceChildren(...(tracks.length ? tracks.map((t) => rows.get(t.id)!.li) : [empty]));
    }
    $("lofi-count").textContent = mood === "liked" ? `${tracks.length} liked` : `${tracks.length} of ${TRACKS.length} tracks`;
    for (const t of TRACKS) {
      const row = rows.get(t.id)!;
      const current = s.track?.id === t.id;
      const on = current && playing;
      row.li.dataset.current = String(current);
      row.mark.innerHTML = on ? PAUSE_ICON : PLAY_ICON;
      row.play.setAttribute("aria-label", `${on ? "Pause" : "Play"} ${t.name}, ${MOOD_LABEL(t.mood)}, ${t.tempo} beats per minute`);
      const liked = s.prefs.likes.includes(t.id);
      row.like.setAttribute("aria-pressed", String(liked));
      row.like.setAttribute("aria-label", liked ? `Remove the like from ${t.name}` : `Like ${t.name}`);
    }

    const save = $<HTMLButtonElement>("lofi-save");
    const saving = s.saving !== null;
    save.disabled = saving;
    save.setAttribute("aria-busy", String(saving));
    save.textContent = saving ? `Saving ${Math.round((s.saving ?? 0) * 100)}%` : s.track ? `Save ${s.track.name} as an audio file` : "Save this track as an audio file";
    note.textContent = s.notice ?? NOTE;
    note.dataset.kind = s.notice?.startsWith("Saved") ? "ok" : "";
  }

  void listen<LofiState>(STATE_EVENT, (e) => {
    state = e.payload;
    render();
  }).then(() => send({ type: "hello" }));
}
