/**
 * Calendar peek: the words the cards and the settings section show. No DOM and no Tauri here,
 * so the tests can run it in Node (tests/calendar.test.mjs). The rules for the peek itself, and
 * the secret addresses, are on the app side (src-tauri/src/calendar.rs): this page is only ever
 * given a masked address and never a meeting link.
 */

/** A meeting coming up, as the app sends it ("pet:peek"). Times are seconds since 1970. */
export interface Peek {
  key: string;
  title: string;
  startsAt: number;
  endsAt: number;
  /** "2:30 PM". */
  when: string;
  location: string;
  canJoin: boolean;
}

export interface CalendarLink {
  id: string;
  /** "calendar.google.com/........" */
  masked: string;
  status: "ok" | "error" | "waiting";
  error: string | null;
  /** When it was last read well (seconds since 1970). */
  checked: number | null;
}

export interface CalendarState {
  links: CalendarLink[];
  lead: number;
  leads: number[];
}

export interface Upcoming {
  title: string;
  /** "Today 2:30 PM". */
  when: string;
  canJoin: boolean;
}

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/** The top line of the card: "In 5 minutes", "Starting now", or how long ago it started. */
export function peekHeading(p: Peek, nowMs: number): string {
  const left = p.startsAt * 1000 - nowMs;
  if (left > 0) return `In ${plural(Math.ceil(left / 60_000), "minute")}`;
  const ago = Math.floor(-left / 60_000);
  return ago < 1 ? "Starting now" : `Started ${plural(ago, "minute")} ago`;
}

/** A peek that waited (in a queue behind something else) is not worth showing once it is over. */
export function peekOver(p: Peek, nowMs: number): boolean {
  return nowMs >= Math.max(p.endsAt, p.startsAt + 60) * 1000;
}

/** "2:30 PM" and the place, if there is one. */
export function peekMeta(p: Peek): string {
  return p.location ? `${p.when} · ${p.location}` : p.when;
}

export type Parsed = { ok: true } | { ok: false; hint: string };

/** A first look at what was pasted. The app checks it again; this saves a round trip. */
export function checkAddress(text: string): Parsed {
  const t = text.trim();
  const lower = t.toLowerCase();
  if (!t) return { ok: false, hint: "Paste the private iCal address first." };
  if (lower.startsWith("http://")) return { ok: false, hint: "Only secure links work. The link must start with https:// or webcal://." };
  if (!lower.startsWith("https://") && !lower.startsWith("webcal://")) return { ok: false, hint: "Paste the private iCal address. It starts with https:// or webcal://." };
  if (/\s/.test(t)) return { ok: false, hint: "That link has spaces in it. Copy it again." };
  return { ok: true };
}

/** "Checked 3 minutes ago", or what went wrong (the last good copy is still in use). */
export function linkStatus(l: CalendarLink, nowMs: number): string {
  if (l.status === "waiting") return "Checking...";
  const ago = l.checked === null ? null : agoLabel(l.checked, nowMs);
  if (l.status === "error") return ago ? `${l.error ?? "Could not read it."} Using the copy from ${ago}.` : (l.error ?? "Could not read it.");
  return ago ? `Checked ${ago}` : "Checked";
}

export function agoLabel(secs: number, nowMs: number): string {
  const s = Math.max(0, Math.round(nowMs / 1000 - secs));
  if (s < 60) return "just now";
  const m = Math.floor(s / 60);
  if (m < 60) return `${plural(m, "minute")} ago`;
  const h = Math.floor(m / 60);
  return h < 48 ? `${plural(h, "hour")} ago` : `${plural(Math.floor(h / 24), "day")} ago`;
}

/** The answer of the Test button. */
export function testLines(list: Upcoming[]): string[] {
  if (!list.length) return ["The link works. There are no meetings with a time in the next two weeks."];
  return list.map((e) => `${e.when}  ${e.title}${e.canJoin ? "  (has a join link)" : ""}`);
}

export const leadLabel = (minutes: number) => (minutes === 1 ? "1 min" : `${minutes} min`);
