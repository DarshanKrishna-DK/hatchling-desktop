/**
 * The cards of reminders, focus and the daily summary. The mascot window shows them above the
 * mascot (feed.ts places them), the settings window uses the reminder form for editing.
 * Styles: src/styles/planner.css.
 */
import { invoke } from "@tauri-apps/api/core";
import {
  alertTitle,
  BREAK_MINUTES,
  defaultTime,
  focusDoneText,
  hhmm,
  switchText,
  quickChips,
  REPEATS,
  resolveWhen,
  savedLine,
  SNOOZES,
  summaryView,
  ymd,
  type Chip,
  type FocusEnd,
  type FocusTimer,
  type Firing,
  type NudgeKind,
  type RoundSwitch,
  type ReminderView,
  type Repeat,
  type Summary,
  type When,
} from "./model";
import { peekHeading, peekMeta, type Peek } from "./calendar-model";
import { closeSheet, dayField, segmented, timeField } from "./pickers";

export function h<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = ""): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

function closeIcon() {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("width", "14");
  svg.setAttribute("height", "14");
  svg.setAttribute("aria-hidden", "true");
  const p = document.createElementNS(ns, "path");
  p.setAttribute("d", "M4 4l8 8M12 4l-8 8");
  p.setAttribute("stroke", "currentColor");
  p.setAttribute("stroke-width", "1.8");
  p.setAttribute("stroke-linecap", "round");
  svg.append(p);
  return svg;
}

/** A small round mark for the top of a card: a bell, a check, a sun or a cup. */
function mark(kind: "bell" | "check" | "sun" | "cup" | "clock") {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "15");
  svg.setAttribute("height", "15");
  svg.setAttribute("aria-hidden", "true");
  const paths: Record<string, string> = {
    bell: "M6 16V11a6 6 0 0 1 12 0v5l1.5 2h-15L6 16zM10 20.5a2 2 0 0 0 4 0",
    check: "M5 12.5l4.5 4.5L19 7.5",
    sun: "M12 4v2M12 18v2M4 12h2M18 12h2M6.3 6.3l1.4 1.4M16.3 16.3l1.4 1.4M6.3 17.7l1.4-1.4M16.3 7.7l1.4-1.4M12 8.5a3.5 3.5 0 1 1 0 7 3.5 3.5 0 0 1 0-7z",
    cup: "M5 9h11v5a5 5 0 0 1-5 5h-1a5 5 0 0 1-5-5V9zM16 10.5h1.5a2.5 2.5 0 0 1 0 5H16M8.5 3.5v3M12 3.5v3",
    clock: "M12 4a8 8 0 1 1 0 16 8 8 0 0 1 0-16zM12 8v4.5l3 2",
  };
  const p = document.createElementNS(ns, "path");
  p.setAttribute("d", paths[kind]);
  p.setAttribute("fill", "none");
  p.setAttribute("stroke", "currentColor");
  p.setAttribute("stroke-width", "1.8");
  p.setAttribute("stroke-linecap", "round");
  p.setAttribute("stroke-linejoin", "round");
  svg.append(p);
  return svg;
}

export function button(text: string, kind: "primary" | "plain" | "quiet", onClick: () => void) {
  const b = h("button", `pl-btn ${kind}`, text);
  b.type = "button";
  b.addEventListener("click", onClick);
  return b;
}

/** The frame of a card: a small title with a mark, and a close button when it may be closed. */
function shell(kind: string, title: string, icon: Parameters<typeof mark>[0] | null, onClose: (() => void) | null) {
  const card = h("div", `feed-card pl-card ${kind}`);
  card.setAttribute("role", "group");
  card.setAttribute("aria-label", title);
  const head = h("div", "pl-head");
  const t = h("strong", "pl-title");
  if (icon) {
    const m = h("span", "pl-mark");
    m.append(mark(icon));
    t.append(m);
  }
  t.append(document.createTextNode(title));
  head.append(t);
  if (onClose) {
    const x = h("button", "pl-close");
    x.type = "button";
    x.title = "Close";
    x.setAttribute("aria-label", "Close");
    x.append(closeIcon());
    x.addEventListener("click", onClose);
    head.append(x);
  }
  card.append(head);
  return card;
}

// ---------- The reminder form ----------

export interface RemindForm {
  el: HTMLFormElement;
  focus(): void;
}

/**
 * What to remember and when: quick picks, a day, a time and how often. Saves with the app and
 * calls `onSaved`. With `edit`, it changes that reminder instead of adding one.
 */
export function remindForm(host: HTMLElement, opts: { edit?: ReminderView; onSaved(v: ReminderView): void; onCancel(): void; onInput?(): void }): RemindForm {
  const now = new Date();
  const form = h("form", "pl-form");
  form.noValidate = true;
  const text = h("input", "pl-text");
  text.type = "text";
  text.maxLength = 140;
  text.placeholder = "What should I remind you about?";
  text.setAttribute("aria-label", "What to remember");
  text.autocomplete = "off";
  text.spellcheck = true;
  text.value = opts.edit?.text ?? "";

  const start = opts.edit ? { date: new Date(`${opts.edit.date}T00:00`), minute: Number(opts.edit.time.slice(0, 2)) * 60 + Number(opts.edit.time.slice(3)) } : defaultTime(now);
  /** A quick pick in minutes ("In 10 minutes") stays exact until the day or time is changed by hand. */
  let picked: Chip | null = null;
  let repeat: Repeat = opts.edit?.repeat ?? "none";

  const chips = h("div", "pl-chips");
  chips.setAttribute("role", "group");
  chips.setAttribute("aria-label", "Quick picks");
  const chipButtons = new Map<string, HTMLButtonElement>();
  for (const c of quickChips(now)) {
    const b = h("button", "pl-chip", c.label);
    b.type = "button";
    b.setAttribute("aria-pressed", "false");
    b.addEventListener("click", () => {
      picked = c;
      const at = resolveWhen(c.when, new Date());
      day.set(at.date);
      time.set(at.minute);
      markChips();
      status("");
      opts.onInput?.();
    });
    chipButtons.set(c.id, b);
    chips.append(b);
  }
  const markChips = () => chipButtons.forEach((b, id) => b.setAttribute("aria-pressed", String(picked?.id === id)));

  const byHand = () => {
    picked = null;
    markChips();
    status("");
    opts.onInput?.();
  };
  const day = dayField(host, start.date, byHand);
  const time = timeField(
    host,
    start.minute,
    () => (ymd(day.value()) === ymd(new Date()) && repeat === "none" ? new Date().getHours() * 60 + new Date().getMinutes() + 1 : null),
    byHand,
  );
  const when = h("div", "pl-when");
  when.append(day.el, time.el);

  const rep = segmented<Repeat>("Repeat", REPEATS, repeat, (v) => {
    repeat = v;
    opts.onInput?.();
  });

  const line = h("p", "pl-status");
  line.setAttribute("role", "status");
  const status = (t: string, kind: "error" | "ok" | "" = "error") => {
    line.textContent = t;
    line.dataset.kind = kind;
  };

  const cancel = button("Cancel", "quiet", () => opts.onCancel());
  const save = h("button", "pl-btn primary", opts.edit ? "Save" : "Remind me");
  save.type = "submit";
  const actions = h("div", "pl-actions");
  actions.append(cancel, save);

  const label = (t: string) => h("span", "pl-label", t);
  form.append(text, label("When"), chips, when, label("Repeat"), rep.el, line, actions);

  text.addEventListener("input", () => {
    status("");
    opts.onInput?.();
  });

  let busy = false;
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (busy) return;
    if (!text.value.trim()) {
      status("Say what to remember.");
      text.focus();
      shake(text);
      return;
    }
    if (!time.commit()) {
      status("That is not a time. Try 6:30 PM.");
      return;
    }
    const w: When = picked && "minutes" in picked.when ? { minutes: picked.when.minutes } : { date: ymd(day.value()), time: hhmm(time.value()) };
    busy = true;
    save.setAttribute("aria-busy", "true");
    try {
      const v = opts.edit
        ? await invoke<ReminderView>("reminder_update", { id: opts.edit.id, text: text.value, when: w, repeat })
        : await invoke<ReminderView>("reminder_add", { text: text.value, when: w, repeat });
      closeSheet();
      status(savedLine(v), "ok");
      opts.onSaved(v);
    } catch (err) {
      status(String(err));
    } finally {
      busy = false;
      save.removeAttribute("aria-busy");
    }
  });
  return { el: form, focus: () => text.focus() };
}

function shake(el: HTMLElement) {
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  el.animate([{ transform: "translateX(0)" }, { transform: "translateX(-4px)" }, { transform: "translateX(4px)" }, { transform: "translateX(0)" }], { duration: 220, easing: "ease-in-out" });
}

// ---------- Cards for the mascot ----------

/** "Remind me": the form in a card. */
export function remindCard(opts: { onSaved(v: ReminderView): void; onClose(): void; onInput(): void }) {
  const card = shell("pl-remind", "Remind me", "bell", opts.onClose);
  const form = remindForm(card, { onSaved: opts.onSaved, onCancel: opts.onClose, onInput: opts.onInput });
  card.append(form.el);
  return { card, focus: form.focus };
}

/** A reminder going off: its text, Snooze and Done. */
export function alertCard(f: Firing, act: { snooze(minutes: number): void; done(): void }) {
  const card = shell(`pl-alert${f.missed ? " missed" : ""}`, alertTitle(f, new Date()), f.missed ? "clock" : "bell", null);
  card.setAttribute("role", "alertdialog");
  card.append(h("p", "pl-big", f.text));
  const row = h("div", "pl-snooze");
  row.append(h("span", "pl-label", "Snooze"));
  const group = h("div", "pl-snooze-group");
  for (const s of SNOOZES) {
    const b = button(s.label, "plain", () => act.snooze(s.minutes));
    b.setAttribute("aria-label", `Snooze for ${s.label}`);
    group.append(b);
  }
  row.append(group);
  const done = button("Done", "primary", act.done);
  const foot = h("div", "pl-actions");
  foot.append(done);
  card.append(row, foot);
  return { card, focus: () => done.focus() };
}

/** A meeting about to start: its title, the time and place, and Join when it has a link. */
export function peekCard(p: Peek, act: { join(): void; close(): void }) {
  const card = shell("pl-peek", peekHeading(p, Date.now()), "clock", act.close);
  card.append(h("p", "pl-big", p.title), h("p", "pl-sub", peekMeta(p)));
  const foot = h("div", "pl-actions");
  let focus: () => void = () => {};
  if (p.canJoin) {
    const join = button("Join", "primary", act.join);
    foot.append(button("Not now", "quiet", act.close), join);
    focus = () => join.focus();
  } else {
    const ok = button("Got it", "primary", act.close);
    foot.append(ok);
    focus = () => ok.focus();
  }
  card.append(foot);
  return { card, focus };
}

/** Today so far. */
export function summaryCard(s: Summary, onClose: () => void) {
  const v = summaryView(s);
  const card = shell(`pl-summary${v.empty ? " empty" : ""}`, v.title, "sun", onClose);
  const list = h("dl", "pl-rows");
  for (const r of v.rows) {
    const row = h("div", `pl-row${r.zero ? " zero" : ""}`);
    row.append(h("dt", "", r.label), h("dd", "", r.value));
    list.append(row);
  }
  card.append(list, h("p", "pl-foot", v.line));
  return { card };
}

/** A focus session ended: well done, and a break if wanted. */
export function focusDoneCard(end: Extract<FocusEnd, { event: "focus" }>, act: { rest(): void; skip(): void }) {
  const t = focusDoneText(end);
  const card = shell("pl-focus", t.title, "check", act.skip);
  card.append(h("p", "pl-big", t.line), h("p", "pl-sub", `Take a ${BREAK_MINUTES} minute break?`));
  const rest = button("Start the break", "primary", act.rest);
  const foot = h("div", "pl-actions");
  foot.append(button("Not now", "quiet", act.skip), rest);
  card.append(foot);
  return { card, focus: () => rest.focus() };
}

/** The break is over. */
export function breakDoneCard(act: { again(): void; done(): void }) {
  const card = shell("pl-focus", "Break is over", "cup", act.done);
  card.append(h("p", "pl-big", "Ready when you are."));
  const again = button("Focus again", "primary", act.again);
  const foot = h("div", "pl-actions");
  foot.append(button("Done for now", "quiet", act.done), again);
  card.append(foot);
  return { card, focus: () => again.focus() };
}

/** A switch in rounds: a break starts (skip it, or end the rounds), the next round starts, or all are done. */
export function roundCard(sw: RoundSwitch, timer: FocusTimer, act: { skipBreak(): void; endRounds(): void; close(): void }) {
  const t = switchText(sw, timer);
  const card = shell("pl-focus pl-round", t.title, sw === "work" ? "clock" : sw === "finished" ? "check" : "cup", act.close);
  card.append(h("p", "pl-big", t.line));
  const foot = h("div", "pl-actions");
  let first: HTMLButtonElement = button("Got it", "primary", act.close);
  if (sw === "break" || sw === "longbreak") {
    first = button("Skip break", "plain", act.skipBreak);
    foot.append(button("End rounds", "quiet", act.endRounds), first);
  } else if (sw === "work") {
    foot.append(button("End rounds", "quiet", act.endRounds), first);
  } else {
    foot.append(first);
  }
  card.append(foot);
  return { card, focus: () => first.focus() };
}

/** A small speech bubble from the mascot: stretch, drink water or rest your eyes. */
export function nudgeCard(kind: NudgeKind, title: string, text: string, act: { done(): void; later(): void }) {
  const card = shell(`pl-focus pl-nudge pl-nudge-${kind}`, title, kind === "water" ? "cup" : kind === "eyes" ? "clock" : "sun", null);
  card.append(h("p", "pl-big", text));
  const done = button("Done", "primary", act.done);
  const foot = h("div", "pl-actions");
  foot.append(button("Later", "quiet", act.later), done);
  card.append(foot);
  return { card, focus: () => done.focus() };
}
