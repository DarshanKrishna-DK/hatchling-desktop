/**
 * Reminders, the focus coach and the daily summary, on the mascot's side. The app keeps the
 * time and the list (src-tauri/src/planner.rs); this shows what it says: a reminder going
 * off, the end of a focus session or a break, today so far. One card at a time: what comes
 * while the mascot is busy (eating files, a card up) waits its turn, reminders first.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { CardKind } from "../feed";
import type { SfxName } from "../sfx/sfx";
import { peekOver, type Peek } from "./calendar-model";
import { alertCard, breakDoneCard, focusDoneCard, nudgeCard, peekCard, remindCard, roundCard, summaryCard } from "./cards";
import { BREAK_MINUTES, doneFraction, endKey, leftLabel, roundLabel, type Firing, type FocusEnd, type FocusTimer, type NudgeKind, type ReminderView, type RoundSwitch, type Summary } from "./model";

interface Present {
  kind: CardKind;
  card: HTMLDivElement;
  focus?: () => void;
  keys?: boolean;
  move?: string;
  face?: string;
  sound?: [SfxName, number];
  escape?: boolean;
  onGone?: () => void;
}

export interface PlannerHost {
  present(o: Present): Promise<boolean>;
  close(): void;
  /** The mascot is busy with something (a feed, the circle, a card). */
  busy(): boolean;
  hidden(): boolean;
  sound(name: SfxName, volume: number): void;
  play(state: string): void;
  /** Wake up if napping, without the usual hello. */
  wake(): void;
  /** Focus: sit calmly with a focused face (true), or get on with life (false). */
  setFocusing(on: boolean): void;
  /** The mascot's box, for the small focus ring. */
  box: HTMLElement;
  /** The music that plays now, for today's counts (only how long, and the mood). */
  music(): { playing: boolean; mood: string | null };
}

type Item =
  | { kind: "alert"; firing: Firing }
  | { kind: "peek"; peek: Peek }
  | { kind: "summary"; summary: Summary; asked: boolean }
  | { kind: "focus"; end: Extract<FocusEnd, { event: "focus" }> }
  | { kind: "break" }
  | { kind: "round"; sw: RoundSwitch }
  | { kind: "nudge"; nudge: { kind: NudgeKind; title: string; text: string } };

const IDLE: FocusTimer = { phase: "idle", totalMs: 0, endsAt: 0, pausedLeft: null };

export function initPlanner(host: PlannerHost) {
  let timer: FocusTimer = IDLE;
  /** The app's clock minus this page's, so the ring follows the app's time. */
  let skew = 0;
  let ringOn = true;
  const queue: Item[] = [];
  /** The card of ours that is up, if any. */
  let current: HTMLDivElement | null = null;
  /** Reminders put away without an answer (the mascot was clicked): not shown again on their own. */
  const dismissed = new Set<string>();
  const key = (f: Firing) => `${f.id}:${f.at}`;
  /** Meetings put away without Join: not shown again on their own. */
  const peeked = new Set<string>();

  // ---------- One card at a time ----------

  function enqueue(item: Item) {
    if (item.kind === "alert") {
      if (dismissed.has(key(item.firing)) || queue.some((q) => q.kind === "alert" && q.firing.id === item.firing.id)) return;
      // Reminders go before the rest.
      const at = queue.findIndex((q) => q.kind !== "alert");
      queue.splice(at === -1 ? queue.length : at, 0, item);
    } else if (item.kind === "peek") {
      if (peeked.has(item.peek.key) || queue.some((q) => q.kind === "peek" && q.peek.key === item.peek.key)) return;
      // After reminders, before the rest.
      const at = queue.findIndex((q) => q.kind !== "alert" && q.kind !== "peek");
      queue.splice(at === -1 ? queue.length : at, 0, item);
    } else {
      // One of each other kind is enough (a nudge: one of each sort).
      const same = queue.findIndex((q) => q.kind === item.kind && (q.kind !== "nudge" || item.kind !== "nudge" || q.nudge.kind === item.nudge.kind));
      if (same !== -1) queue.splice(same, 1);
      queue.push(item);
    }
    drain();
  }

  /** Show one of our cards. It counts as ours until it goes, however it goes. */
  async function put(o: Present): Promise<boolean> {
    const card = o.card;
    current = card;
    const ok = await host.present({
      ...o,
      onGone: () => {
        o.onGone?.();
        if (current === card) current = null;
      },
    });
    if (!ok && current === card) current = null;
    return ok;
  }

  async function drain() {
    if (current || host.hidden() || host.busy() || !queue.length) return;
    const item = queue.shift()!;
    // A meeting that waited behind something else and is over by now is not worth a card.
    if (item.kind === "peek" && peekOver(item.peek, Date.now())) return void drain();
    const shown = await show(item).catch(() => false);
    if (!shown) {
      // Busy after all: try again when the mascot is free (see `free`).
      if (item.kind === "alert" || item.kind === "peek" || item.kind === "focus" || item.kind === "break" || item.kind === "round" || item.kind === "nudge") queue.unshift(item);
    }
  }

  /** The mascot put its card away: show what waits. */
  function free() {
    if (timer.phase === "focus") host.setFocusing(true);
    window.setTimeout(() => void drain(), 450);
  }

  async function show(item: Item): Promise<boolean> {
    if (item.kind === "alert") return showAlert(item.firing);
    if (item.kind === "peek") return showPeek(item.peek);
    if (item.kind === "summary") {
      const c = summaryCard(item.summary, () => host.close());
      return put({ kind: "summary", card: c.card, keys: item.asked, face: "happy", sound: item.asked ? undefined : ["chime", 0.25] });
    }
    if (item.kind === "round") return showRound(item.sw);
    if (item.kind === "nudge") return showNudge(item.nudge);
    if (item.kind === "focus") {
      const c = focusDoneCard(item.end, {
        rest: () => {
          void invoke("focus_do", { what: "break", minutes: BREAK_MINUTES }).catch(() => {});
          host.close();
        },
        skip: () => host.close(),
      });
      const done = item.end.how === "done";
      return put({ kind: "focus", card: c.card, focus: c.focus, move: done ? "celebrate" : undefined, face: "happy", sound: done ? ["success", 0.4] : undefined });
    }
    const c = breakDoneCard({
      again: () => {
        void invoke("focus_do", { what: "start", minutes: lastMinutes }).catch(() => {});
        host.close();
      },
      done: () => host.close(),
    });
    // Gently: no jump, a soft chime.
    return put({ kind: "focus", card: c.card, focus: c.focus, face: "happy", sound: ["chime", 0.2] });
  }

  /** The card of a switch in rounds, while it still matters (a break card goes when the break does). */
  let roundEl: HTMLDivElement | null = null;
  async function showRound(sw: RoundSwitch): Promise<boolean> {
    const stale = sw === "finished" ? timer.phase !== "idle" : sw === "work" ? timer.phase !== "focus" : timer.phase !== "break";
    if (stale) return true;
    const act = (what: string) => {
      void invoke("focus_do", { what, minutes: null }).catch(() => {});
      host.close();
    };
    const c = roundCard(sw, timer, { skipBreak: () => act("skip"), endRounds: () => act("stop"), close: () => host.close() });
    roundEl = c.card;
    // A stretch or a yawn for the breaks, a cheer at the very end. Gently: a soft chime.
    const move = sw === "finished" ? "celebrate" : "yawn";
    return put({ kind: "focus", card: c.card, focus: c.focus, move, face: "happy", sound: sw === "finished" ? ["success", 0.4] : ["chime", 0.2], onGone: () => { if (roundEl === c.card) roundEl = null; } });
  }

  /** A break nudge: a small bubble with Done and Later. Put away without an answer means Later. */
  async function showNudge(n: { kind: NudgeKind; title: string; text: string }): Promise<boolean> {
    let answered = false;
    const answer = (what: "done" | "later") => {
      answered = true;
      void invoke("nudge_answer", { kind: n.kind, what }).catch(() => {});
      if (what === "done") host.sound("pop", 0.25);
      host.close();
    };
    // Focus work started while it waited: it comes back later.
    if (timer.phase === "focus") {
      answer("later");
      return true;
    }
    const c = nudgeCard(n.kind, n.title, n.text, { done: () => answer("done"), later: () => answer("later") });
    host.wake();
    return put({
      kind: "focus",
      card: c.card,
      focus: c.focus,
      face: "happy",
      sound: ["chime", 0.2],
      onGone: () => {
        if (!answered) void invoke("nudge_answer", { kind: n.kind, what: "later" }).catch(() => {});
      },
    });
  }

  async function showAlert(f: Firing): Promise<boolean> {
    let answered = false;
    const answer = (cmd: string, args: Record<string, unknown>) => {
      answered = true;
      void invoke(cmd, args).catch(() => {});
      host.close();
    };
    const c = alertCard(f, {
      snooze: (minutes) => answer("reminder_snooze", { id: f.id, minutes }),
      done: () => {
        host.play("success");
        answer("reminder_done", { id: f.id });
      },
    });
    host.wake();
    const ok = await put({
      kind: "alert",
      card: c.card,
      focus: c.focus,
      move: "bounce",
      face: "happy",
      sound: ["chime", 0.5],
      onGone: () => {
        // Put away without an answer: it stays waiting in the list, and does not come back by itself.
        if (!answered) dismissed.add(key(f));
      },
    });
    if (ok) void invoke("reminder_seen", { id: f.id }).catch(() => {});
    return ok;
  }

  /** The mascot waves and shows the next meeting. */
  async function showPeek(p: Peek): Promise<boolean> {
    const c = peekCard(p, {
      // The app holds the link: it is named by the event, and opened in the default browser.
      join: () => {
        peeked.add(p.key);
        void invoke("calendar_join", { key: p.key }).catch(() => {});
        host.close();
      },
      close: () => host.close(),
    });
    host.wake();
    const ok = await put({
      kind: "alert",
      card: c.card,
      focus: c.focus,
      move: "wave",
      face: "happy",
      sound: ["chime", 0.4],
      onGone: () => peeked.add(p.key),
    });
    if (ok) void invoke("calendar_seen", { key: p.key }).catch(() => {});
    return ok;
  }

  // ---------- Cards the user asks for ----------

  async function open(what: "remind" | "summary") {
    if (what === "summary") {
      const s = await invoke<Summary>("summary_today").catch(() => null);
      if (!s) return;
      // Asked for: it replaces whatever is up (the circle).
      const c = summaryCard(s, () => host.close());
      await put({ kind: "summary", card: c.card, keys: true, face: "happy" });
      return;
    }
    const c = remindCard({
      onSaved: (v: ReminderView) => {
        void v;
        host.play("success");
        host.sound("pop", 0.3);
        // The form says "Got it" with the time; then it goes, unless something else came up.
        window.setTimeout(() => current === c.card && host.close(), 1400);
      },
      onClose: () => host.close(),
      onInput: () => {},
    });
    await put({ kind: "form", card: c.card, focus: c.focus, keys: true, face: "happy" });
  }

  // ---------- Focus ----------

  let lastMinutes = 25;
  let lastEnd: string | null = null;

  function onFocus(p: { timer: FocusTimer; end?: FocusEnd | null; now: number; switch?: RoundSwitch | null }) {
    const was = timer.phase;
    timer = p.timer ?? IDLE;
    skew = p.now - Date.now();
    const inRounds = (timer.rounds ?? 0) > 0;
    if (timer.phase === "focus" && !inRounds) lastMinutes = Math.max(1, Math.round(timer.totalMs / 60_000));
    host.setFocusing(timer.phase === "focus");
    if (timer.phase === "focus" && was !== "focus" && !host.busy()) host.sound("bloom", 0.15);
    // An end is handled once, however often it is heard.
    const k = endKey(p);
    const end = k !== null && k === lastEnd ? null : p.end;
    if (k !== null) lastEnd = k;
    if (end?.event === "focus") {
      if (end.how === "done" && !p.switch) enqueue({ kind: "focus", end });
      // Skip means "end it now and take the break".
      else if (end.how === "skipped" && timer.phase === "idle") void invoke("focus_do", { what: "break", minutes: BREAK_MINUTES }).catch(() => {});
    } else if (end?.event === "break" && end.how === "done" && !p.switch) {
      enqueue({ kind: "break" });
    }
    if (end && p.switch) switchTo(p.switch);
    drawRing();
  }

  /** Rounds move on: the card of the one before goes, the mascot reacts to the new one. */
  function switchTo(sw: RoundSwitch) {
    if (roundEl && current === roundEl) host.close();
    if (sw === "work") {
      // Back to work: the focused face (setFocusing) and a soft sound, no card.
      if (!host.busy()) host.sound("bloom", 0.2);
      return;
    }
    enqueue({ kind: "round", sw });
  }

  // The small ring beside the mascot: how much of the session or the break is done.
  const ring = document.createElement("div");
  ring.className = "focus-ring";
  ring.setAttribute("aria-hidden", "true");
  ring.innerHTML =
    '<svg viewBox="0 0 32 32" width="30" height="30"><circle class="track" cx="16" cy="16" r="12.5"/><circle class="done" cx="16" cy="16" r="12.5" pathLength="100" transform="rotate(-90 16 16)"/></svg>';
  ring.hidden = true;
  host.box.append(ring);
  const doneArc = ring.querySelector<SVGCircleElement>(".done")!;
  // "2 of 4" under the ring while rounds run.
  const roundText = document.createElement("span");
  roundText.className = "focus-round";
  ring.append(roundText);
  let ringTimer = 0;

  function drawRing() {
    window.clearTimeout(ringTimer);
    const on = ringOn && timer.phase !== "idle" && !host.hidden();
    if (ring.hidden === on) {
      ring.hidden = !on;
      if (on) ring.animate([{ opacity: 0, transform: "scale(0.6)" }, { opacity: 1, transform: "scale(1)" }], { duration: 320, easing: "cubic-bezier(0.22, 1, 0.36, 1)" });
    }
    if (!on) return;
    const now = Date.now() + skew;
    ring.dataset.phase = timer.phase;
    ring.dataset.paused = String(timer.pausedLeft !== null);
    const round = roundLabel(timer);
    roundText.textContent = round ?? "";
    roundText.hidden = !round;
    ring.title = round ? `${timer.long ? "Long break" : timer.phase === "break" ? "Break" : "Round"}, ${round}. ${leftLabel(timer, now)}` : leftLabel(timer, now);
    doneArc.style.strokeDashoffset = String(100 - doneFraction(timer, now) * 100);
    if (timer.pausedLeft === null) ringTimer = window.setTimeout(drawRing, 1000);
  }

  // ---------- Today's music, counted here: how long, and in which mood ----------

  window.setInterval(() => {
    const m = host.music();
    if (m.playing) void invoke("daily_music", { secs: 30, mood: m.mood ?? "" }).catch(() => {});
  }, 30_000);

  async function start() {
    await listen<Firing>("pet:remind", (e) => enqueue({ kind: "alert", firing: e.payload }));
    await listen<Peek>("pet:peek", (e) => enqueue({ kind: "peek", peek: e.payload }));
    await listen<{ timer: FocusTimer; end?: FocusEnd | null; now: number; switch?: RoundSwitch | null }>("pet:focus", (e) => onFocus(e.payload));
    await listen<{ kind: NudgeKind; title: string; text: string }>("pet:nudge", (e) => enqueue({ kind: "nudge", nudge: e.payload }));
    await listen<Summary>("pet:summary", (e) => enqueue({ kind: "summary", summary: e.payload, asked: false }));
    await listen<string>("pet:open", (e) => {
      if (e.payload === "remind" || e.payload === "summary") void open(e.payload);
    });
    const f = await invoke<{ timer: FocusTimer; now: number }>("focus_state").catch(() => null);
    if (f) onFocus(f);
    await shown();
  }

  /** The mascot shows again (or for the first time): anything that went off meanwhile comes up. */
  async function shown() {
    drawRing();
    const pending = await invoke<Firing[]>("reminders_pending").catch(() => [] as Firing[]);
    for (const p of pending) enqueue({ kind: "alert", firing: p });
    const peeks = await invoke<Peek[]>("calendar_pending").catch(() => [] as Peek[]);
    for (const p of peeks) enqueue({ kind: "peek", peek: p });
    void drain();
  }

  return {
    start,
    free,
    shown,
    open: (what: "remind" | "summary") => void open(what),
    focus: () => timer,
    focusDo: (what: string, minutes?: number) => void invoke("focus_do", { what, minutes: minutes ?? null }).catch(() => {}),
    focusRing: () => ringOn,
    setRing(on: boolean) {
      ringOn = on;
      drawRing();
    },
    focusing: () => timer.phase === "focus",
  };
}
