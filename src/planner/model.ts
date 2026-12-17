/**
 * Reminders, focus and the daily summary: the words and numbers the cards show. No DOM and no
 * Tauri here, so the tests can run it in Node (tests/planner.test.mjs).
 *
 * Times are written the same way everywhere in the app: "6 PM", "6:30 PM" (see clock.rs).
 */

// ---------- What the app side sends (src-tauri/src/planner.rs) ----------

export type Repeat = "none" | "daily" | "weekdays" | "weekly";

export interface ReminderView {
  id: string;
  text: string;
  /** Local date of the next time, "2026-12-18". */
  date: string;
  /** Local time of day, "18:00". */
  time: string;
  repeat: Repeat;
  /** When it goes off next (seconds since 1970). */
  next: number;
  /** "Today 6 PM". */
  when: string;
  snoozed: boolean;
  /** Went off and waits for Done or Snooze. */
  waiting: boolean;
}

export interface Firing {
  id: string;
  text: string;
  repeat: Repeat;
  /** When it was meant to go off (seconds since 1970). */
  at: number;
  missed: boolean;
}

export interface FocusTimer {
  phase: "idle" | "focus" | "break";
  totalMs: number;
  endsAt: number;
  pausedLeft: number | null;
  /** Pomodoro rounds: this phase's round (from 1) and how many there are. 0 or missing: no rounds. */
  round?: number;
  rounds?: number;
  /** The long break after the last round. */
  long?: boolean;
}

/** What the mascot moves on to in rounds (sent with the end of a phase). */
export type RoundSwitch = "break" | "longbreak" | "work" | "finished";

export type FocusEnd =
  | { event: "focus"; secs: number; minutes: number; how: "done" | "skipped" | "stopped" }
  | { event: "break"; how: "done" | "skipped" | "stopped" };

/**
 * The same end of a session or a break, heard twice (an event can reach a page more than once):
 * a key for it, or null when nothing ended. Sent once, an end carries the time it was sent.
 */
export function endKey(p: { end?: FocusEnd | null; now: number }): string | null {
  return p.end ? `${p.end.event}:${p.end.how}:${p.now}` : null;
}

export interface Summary {
  date: string;
  focusMinutes: number;
  focusSessions: number;
  remindersDone: number;
  filesFed: number;
  musicMinutes: number;
  topMood: string | null;
  weekFocusMinutes: number;
}

/** How the reminder card asks for a time: in some minutes, or on a day at a time. */
export type When = { minutes: number } | { date: string; time: string };

// ---------- Dates and times ----------

const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
export const MONTH_NAMES = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

const pad = (n: number) => String(n).padStart(2, "0");

/** "2026-12-18" for a local date. */
export const ymd = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;

/** A local date from "2026-12-18" (at midnight). */
export function fromYmd(s: string): Date | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(s);
  if (!m) return null;
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  return ymd(d) === s ? d : null;
}

/** "18:05" from minutes of the day. */
export const hhmm = (minute: number) => `${pad(Math.floor(minute / 60))}:${pad(minute % 60)}`;

/** Minutes of the day from "18:05". */
export function minuteOf(s: string): number | null {
  const m = /^(\d{1,2}):(\d{2})$/.exec(s.trim());
  if (!m) return null;
  const h = Number(m[1]);
  const min = Number(m[2]);
  return h < 24 && min < 60 ? h * 60 + min : null;
}

/** "6 PM", "6:30 PM", "12 AM". */
export function clockLabel(minute: number): string {
  const h = Math.floor(minute / 60);
  const m = minute % 60;
  const half = h < 12 ? "AM" : "PM";
  const h12 = h % 12 === 0 ? 12 : h % 12;
  return m === 0 ? `${h12} ${half}` : `${h12}:${pad(m)} ${half}`;
}

/**
 * Read a time the way people type it: "6", "6pm", "6:30 pm", "18:30", "0630". A bare hour
 * from 1 to 7 is taken as the afternoon or evening ("call at 6" means 6 PM). Null if it is not a time.
 */
export function parseClock(text: string): number | null {
  const t = text.trim().toLowerCase().replace(/\./g, "").replace(/\s+/g, " ");
  const m = /^(\d{1,2})(?::?(\d{2}))?\s*(am|pm|a|p)?$/.exec(t);
  if (!m) return null;
  let h = Number(m[1]);
  const min = m[2] ? Number(m[2]) : 0;
  const half = m[3]?.[0];
  if (min > 59) return null;
  if (half) {
    if (h < 1 || h > 12) return null;
    if (half === "a") h = h === 12 ? 0 : h;
    else h = h === 12 ? 12 : h + 12;
  } else {
    if (h > 23) return null;
    if (!m[2] && h >= 1 && h <= 7) h += 12;
  }
  return h * 60 + min;
}

const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate());
const addDays = (d: Date, n: number) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + n);

/** "Today", "Tomorrow", or "Fri 19 Dec". */
export function dayLabel(date: Date, now: Date): string {
  const today = startOfDay(now);
  const d = startOfDay(date);
  if (+d === +today) return "Today";
  if (+d === +addDays(today, 1)) return "Tomorrow";
  return `${DAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]}`;
}

/** "Today 6 PM", "Tomorrow 9 AM", "Fri 19 Dec, 9 AM". */
export function whenLabel(date: Date, minute: number, now: Date): string {
  const day = dayLabel(date, now);
  return day === "Today" || day === "Tomorrow" ? `${day} ${clockLabel(minute)}` : `${day}, ${clockLabel(minute)}`;
}

// ---------- The reminder card ----------

export interface Chip {
  id: "10m" | "1h" | "evening" | "morning";
  label: string;
  when: When;
}

/**
 * The quick picks under "When". "This evening 6 PM" goes once 6 PM is close (within 10 minutes)
 * or gone, as it would be a time that has passed.
 */
export function quickChips(now: Date): Chip[] {
  const chips: Chip[] = [
    { id: "10m", label: "In 10 minutes", when: { minutes: 10 } },
    { id: "1h", label: "In 1 hour", when: { minutes: 60 } },
  ];
  const minuteNow = now.getHours() * 60 + now.getMinutes();
  if (minuteNow < 18 * 60 - 10) chips.push({ id: "evening", label: "This evening 6 PM", when: { date: ymd(now), time: "18:00" } });
  chips.push({ id: "morning", label: "Tomorrow 9 AM", when: { date: ymd(addDays(now, 1)), time: "09:00" } });
  return chips;
}

/** The day and time a pick stands for, to show in the day and time fields. */
export function resolveWhen(when: When, now: Date): { date: Date; minute: number } {
  if ("minutes" in when) {
    const t = new Date(now.getTime() + when.minutes * 60_000);
    return { date: startOfDay(t), minute: t.getHours() * 60 + t.getMinutes() };
  }
  return { date: fromYmd(when.date) ?? startOfDay(now), minute: minuteOf(when.time) ?? 0 };
}

/** The first pick for a new reminder: the next whole quarter of an hour, at least 10 minutes away. */
export function defaultTime(now: Date): { date: Date; minute: number } {
  const t = new Date(now.getTime() + 10 * 60_000);
  let minute = Math.ceil((t.getHours() * 60 + t.getMinutes()) / 15) * 15;
  let date = startOfDay(t);
  if (minute >= 24 * 60) {
    minute -= 24 * 60;
    date = addDays(date, 1);
  }
  return { date, minute };
}

export const REPEATS: { value: Repeat; label: string }[] = [
  { value: "none", label: "Once" },
  { value: "daily", label: "Daily" },
  { value: "weekdays", label: "Weekdays" },
  { value: "weekly", label: "Weekly" },
];

/** "Every day", "Weekdays", "Every Friday", or "" for once. */
export function repeatLabel(r: Repeat, date: string): string {
  if (r === "daily") return "Every day";
  if (r === "weekdays") return "Weekdays";
  if (r === "weekly") {
    const d = fromYmd(date);
    const names = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    return d ? `Every ${names[d.getDay()]}` : "Every week";
  }
  return "";
}

/** What the card says once the reminder is kept. */
export function savedLine(v: ReminderView): string {
  const again = repeatLabel(v.repeat, v.date);
  return again ? `Got it. ${v.when}, then ${again.toLowerCase()}.` : `Got it. ${v.when}.`;
}

export const SNOOZES: { minutes: number; label: string }[] = [
  { minutes: 5, label: "5 min" },
  { minutes: 15, label: "15 min" },
  { minutes: 60, label: "1 hour" },
];

/** The small line above a reminder that went off: "Reminder", or when it was missed. */
export function alertTitle(f: Firing, now: Date): string {
  if (!f.missed) return "Reminder";
  const at = new Date(f.at * 1000);
  const clock = clockLabel(at.getHours() * 60 + at.getMinutes());
  const d = startOfDay(at);
  const today = startOfDay(now);
  if (+d === +today) return `Missed at ${clock}`;
  if (+d === +addDays(today, -1)) return `Missed yesterday at ${clock}`;
  return `Missed on ${DAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]}, ${clock}`;
}

// ---------- Focus ----------

export const FOCUS_CHOICES = [25, 50];
export const BREAK_MINUTES = 5;

export function timeLeftMs(t: FocusTimer, nowMs: number): number {
  return t.pausedLeft ?? Math.max(0, t.endsAt - nowMs);
}

/** "18 min left", "Less than a minute left", "Paused, 18 min left". */
export function leftLabel(t: FocusTimer, nowMs: number): string {
  const ms = timeLeftMs(t, nowMs);
  const min = Math.ceil(ms / 60_000);
  const left = ms < 60_000 ? "Less than a minute left" : `${min} min left`;
  return t.pausedLeft !== null ? `Paused, ${left.charAt(0).toLowerCase()}${left.slice(1)}` : left;
}

// ---------- Pomodoro rounds ----------

export interface Pomodoro {
  rounds: number;
  work: number;
  short: number;
  long: number;
}

/** The limits of the four numbers (the same as src-tauri/src/rounds.rs). */
export const POMODORO_LIMITS = {
  rounds: { min: 2, max: 8, step: 1 },
  work: { min: 5, max: 90, step: 5 },
  short: { min: 1, max: 30, step: 1 },
  long: { min: 5, max: 60, step: 5 },
} as const;

export const POMODORO_DEFAULT: Pomodoro = { rounds: 4, work: 25, short: 5, long: 15 };

/** One step up or down inside the limits. */
export function stepValue(v: number, dir: 1 | -1, lim: { min: number; max: number; step: number }): number {
  // Land on the grid of steps first, so 25 with a step of 10 goes to 30 or 20, not 35.
  const next = dir > 0 ? (Math.floor(v / lim.step) + 1) * lim.step : (Math.ceil(v / lim.step) - 1) * lim.step;
  return Math.min(lim.max, Math.max(lim.min, next));
}

/** Hold a number the user typed or an old file holds inside the limits. */
export function holdValue(v: unknown, lim: { min: number; max: number }, fallback: number): number {
  const n = typeof v === "number" && Number.isFinite(v) ? Math.round(v) : fallback;
  return Math.min(lim.max, Math.max(lim.min, n));
}

/** "2 of 4" while rounds run, else null. */
export function roundLabel(t: FocusTimer): string | null {
  return t.phase !== "idle" && (t.rounds ?? 0) > 0 ? `${t.round ?? 1} of ${t.rounds}` : null;
}

/** The card at a switch in rounds: title, line and what the break is called. */
export function switchText(sw: RoundSwitch, t: FocusTimer): { title: string; line: string } {
  const n = Math.max(1, Math.round(t.totalMs / 60_000));
  const minutes = n === 1 ? "1 minute" : `${n} minutes`;
  if (sw === "finished") return { title: "Rounds done", line: "All your rounds are done. Well done." };
  if (sw === "work") return { title: `Round ${t.round ?? 1} of ${t.rounds ?? 1}`, line: `Back to focus for ${minutes}.` };
  const long = sw === "longbreak";
  return { title: long ? "Long break" : "Short break", line: `Round ${t.round ?? 1} of ${t.rounds ?? 1} is done. Rest for ${minutes}.` };
}

// ---------- Break nudges ----------

export type NudgeKind = "stretch" | "water" | "eyes";
export interface NudgeSetting {
  on: boolean;
  every: number;
}
export type Nudges = Record<NudgeKind, NudgeSetting>;
export const NUDGE_KINDS: NudgeKind[] = ["stretch", "water", "eyes"];
export const NUDGE_LIMITS = { min: 5, max: 240, step: 5 } as const;
export const NUDGE_NAMES: Record<NudgeKind, { title: string; hint: string }> = {
  stretch: { title: "Stretch", hint: "A reminder to stand up and stretch." },
  water: { title: "Drink water", hint: "A reminder to have a glass of water." },
  eyes: { title: "Rest your eyes", hint: "The 20-20-20 rule: look 20 feet away for 20 seconds." },
};

/** "every 20 min", "every hour", "every 90 min". */
export function everyLabel(minutes: number): string {
  if (minutes === 60) return "every hour";
  if (minutes > 60 && minutes % 60 === 0) return `every ${minutes / 60} hours`;
  return `every ${minutes} min`;
}

/** How much of the phase is done, 0 to 1. */
export function doneFraction(t: FocusTimer, nowMs: number): number {
  if (t.phase === "idle" || t.totalMs <= 0) return 0;
  return Math.min(1, Math.max(0, 1 - timeLeftMs(t, nowMs) / t.totalMs));
}

/** Minutes for a custom session, from what was typed. */
export function parseMinutes(text: string): number | null {
  const m = /^\s*(\d{1,3})\s*(m|min|mins|minutes)?\s*$/i.exec(text);
  if (!m) return null;
  const n = Number(m[1]);
  return n >= 1 && n <= 180 ? n : null;
}

/** The card after a focus session: title and line. */
export function focusDoneText(end: Extract<FocusEnd, { event: "focus" }>): { title: string; line: string } {
  const min = Math.floor(end.secs / 60);
  const span = min < 1 ? "Less than a minute" : min === 1 ? "1 minute" : `${min} minutes`;
  if (end.how === "done") return { title: "Focus done", line: `${span} of focus. Nice work.` };
  return { title: "Focus ended early", line: `${span} of focus counted.` };
}

// ---------- The daily summary ----------

export interface SummaryRow {
  label: string;
  value: string;
  /** Nothing to count yet: shown quieter. */
  zero: boolean;
}

/** "45 min", "2 h", "1 h 20 min". */
export const minutesText = (n: number) => {
  if (n < 60) return `${n} min`;
  const h = Math.floor(n / 60);
  const m = n % 60;
  return m ? `${h} h ${m} min` : `${h} h`;
};

/** The rows of the summary card, a line under them, and whether the day was empty. */
export function summaryView(s: Summary): { title: string; rows: SummaryRow[]; line: string; empty: boolean } {
  const rows: SummaryRow[] = [
    {
      label: "Focus",
      value: s.focusMinutes > 0 ? `${minutesText(s.focusMinutes)}${s.focusSessions ? `, ${s.focusSessions} ${s.focusSessions === 1 ? "session" : "sessions"}` : ""}` : "None yet",
      zero: s.focusMinutes === 0,
    },
    { label: "Reminders done", value: s.remindersDone > 0 ? String(s.remindersDone) : "None yet", zero: s.remindersDone === 0 },
    { label: "Files fed", value: s.filesFed > 0 ? String(s.filesFed) : "None yet", zero: s.filesFed === 0 },
    { label: "Music", value: s.musicMinutes > 0 ? minutesText(s.musicMinutes) : "None yet", zero: s.musicMinutes === 0 },
    { label: "Top mood", value: s.topMood ?? "No music yet", zero: !s.topMood },
  ];
  const empty = rows.every((r) => r.zero);
  let line: string;
  if (empty) line = "A quiet day so far. That is fine too.";
  else if (s.focusMinutes >= 120) line = "A big day of focus. Rest well.";
  else if (s.focusMinutes > 0) line = "Good work today.";
  else line = "Nice to spend the day with you.";
  if (!empty && s.weekFocusMinutes > s.focusMinutes) line += ` ${minutesText(s.weekFocusMinutes)} of focus this week.`;
  return { title: "Today", rows, line, empty };
}

// ---------- The mascot switcher ----------

export interface SavedMascot {
  id: string;
  name: string;
  thumbnail: string | null;
}

export interface MascotChoice {
  id: string | null;
  name: string;
  thumbnail: string | null;
  current: boolean;
}

/** Gundu first, then the account's saved mascots as the site lists them, each once. */
export function mascotChoices(saved: SavedMascot[], current: string | null, gunduPicture: string | null): MascotChoice[] {
  const seen = new Set<string>();
  const out: MascotChoice[] = [{ id: null, name: "Gundu", thumbnail: gunduPicture, current: current === null }];
  for (const m of saved) {
    if (seen.has(m.id)) continue;
    seen.add(m.id);
    out.push({ id: m.id, name: m.name || "Mascot", thumbnail: m.thumbnail, current: m.id === current });
  }
  return out;
}
