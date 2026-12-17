// Reminders, focus, today and the mascot switcher: the page's view model (src/planner/model.ts),
// and the rules the mascot's page holds to (read from the source, as pet.ts runs only in the app).
// Run with: npm run test:music
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";
import {
  alertTitle,
  clockLabel,
  defaultTime,
  doneFraction,
  focusDoneText,
  leftLabel,
  mascotChoices,
  minuteOf,
  minutesText,
  parseClock,
  parseMinutes,
  quickChips,
  repeatLabel,
  resolveWhen,
  savedLine,
  summaryView,
  whenLabel,
} from "../src/planner/model.ts";

const at = (y, mo, d, h = 0, mi = 0) => new Date(y, mo - 1, d, h, mi);

test("times are read the way people type them", () => {
  assert.equal(parseClock("6pm"), 18 * 60);
  assert.equal(parseClock("6:30 PM"), 18 * 60 + 30);
  assert.equal(parseClock("6.30 p.m."), 18 * 60 + 30);
  assert.equal(parseClock("18:30"), 18 * 60 + 30);
  assert.equal(parseClock("0630"), 6 * 60 + 30);
  assert.equal(parseClock("12 am"), 0);
  assert.equal(parseClock("12pm"), 12 * 60);
  assert.equal(parseClock("6"), 18 * 60, "a bare 6 is the evening");
  assert.equal(parseClock("9"), 9 * 60, "a bare 9 is the morning");
  assert.equal(parseClock("24:00"), null);
  assert.equal(parseClock("13pm"), null);
  assert.equal(parseClock("7:61"), null);
  assert.equal(parseClock("soon"), null);
  assert.equal(minuteOf("18:05"), 18 * 60 + 5);
  assert.equal(minuteOf("25:00"), null);
});

test("clock labels are short and plain", () => {
  assert.equal(clockLabel(18 * 60), "6 PM");
  assert.equal(clockLabel(18 * 60 + 30), "6:30 PM");
  assert.equal(clockLabel(0), "12 AM");
  assert.equal(clockLabel(12 * 60 + 5), "12:05 PM");
  const now = at(2026, 12, 17, 10);
  assert.equal(whenLabel(at(2026, 12, 17), 18 * 60, now), "Today 6 PM");
  assert.equal(whenLabel(at(2026, 12, 18), 9 * 60, now), "Tomorrow 9 AM");
  assert.equal(whenLabel(at(2026, 12, 19), 9 * 60, now), "Sat 19 Dec, 9 AM");
});

test("the quick picks: this evening goes once 6 PM is close", () => {
  const morning = quickChips(at(2026, 12, 17, 10)).map((c) => c.label);
  assert.deepEqual(morning, ["In 10 minutes", "In 1 hour", "This evening 6 PM", "Tomorrow 9 AM"]);
  const late = quickChips(at(2026, 12, 17, 17, 55)).map((c) => c.label);
  assert.deepEqual(late, ["In 10 minutes", "In 1 hour", "Tomorrow 9 AM"]);
  const tomorrow = quickChips(at(2026, 12, 31, 22)).find((c) => c.id === "morning");
  assert.deepEqual(tomorrow.when, { date: "2027-01-01", time: "09:00" }, "tomorrow crosses the year");
});

test("a pick in minutes shows the day and time it lands on", () => {
  const r = resolveWhen({ minutes: 60 }, at(2026, 12, 17, 23, 30));
  assert.equal(r.date.getDate(), 18);
  assert.equal(r.minute, 30);
  const d = defaultTime(at(2026, 12, 17, 23, 55));
  assert.equal(d.date.getDate(), 18, "past midnight is the next day");
  assert.equal(d.minute, 15);
  assert.equal(defaultTime(at(2026, 12, 17, 10, 1)).minute, 10 * 60 + 15);
});

test("repeat words and the saved line", () => {
  assert.equal(repeatLabel("none", "2026-12-18"), "");
  assert.equal(repeatLabel("daily", "2026-12-18"), "Every day");
  assert.equal(repeatLabel("weekly", "2026-12-18"), "Every Friday");
  const v = { id: "a", text: "Stretch", date: "2026-12-18", time: "09:00", repeat: "weekdays", next: 0, when: "Tomorrow 9 AM", snoozed: false, waiting: false };
  assert.equal(savedLine(v), "Got it. Tomorrow 9 AM, then weekdays.");
  assert.equal(savedLine({ ...v, repeat: "none" }), "Got it. Tomorrow 9 AM.");
});

test("a missed reminder says when it was meant to go off", () => {
  const now = at(2026, 12, 17, 9);
  const f = (d) => ({ id: "a", text: "Call", repeat: "none", at: d.getTime() / 1000, missed: true });
  assert.equal(alertTitle({ ...f(now), missed: false }, now), "Reminder");
  assert.equal(alertTitle(f(at(2026, 12, 17, 7, 30)), now), "Missed at 7:30 AM");
  assert.equal(alertTitle(f(at(2026, 12, 16, 18)), now), "Missed yesterday at 6 PM");
  assert.equal(alertTitle(f(at(2026, 12, 14, 18)), now), "Missed on Mon 14 Dec, 6 PM");
});

test("focus: time left, the ring and the end line", () => {
  const t = { phase: "focus", totalMs: 25 * 60_000, endsAt: 1_000 + 25 * 60_000, pausedLeft: null };
  assert.equal(leftLabel(t, 1_000), "25 min left");
  assert.equal(leftLabel(t, t.endsAt - 30_000), "Less than a minute left");
  assert.equal(leftLabel({ ...t, pausedLeft: 18 * 60_000 }, 0), "Paused, 18 min left");
  assert.equal(doneFraction(t, 1_000), 0);
  assert.equal(doneFraction(t, 1_000 + 12.5 * 60_000), 0.5);
  assert.equal(doneFraction(t, t.endsAt + 5_000), 1);
  assert.equal(doneFraction({ phase: "idle", totalMs: 0, endsAt: 0, pausedLeft: null }, 0), 0);
  assert.equal(parseMinutes("40"), 40);
  assert.equal(parseMinutes("40 min"), 40);
  assert.equal(parseMinutes("0"), null);
  assert.equal(parseMinutes("181"), null);
  assert.equal(focusDoneText({ event: "focus", secs: 25 * 60, minutes: 25, how: "done" }).line, "25 minutes of focus. Nice work.");
  assert.equal(focusDoneText({ event: "focus", secs: 30, minutes: 25, how: "skipped" }).title, "Focus ended early");
});

test("today: an empty day reads well, and counts read plainly", () => {
  const zero = { date: "2026-12-17", focusMinutes: 0, focusSessions: 0, remindersDone: 0, filesFed: 0, musicMinutes: 0, topMood: null, weekFocusMinutes: 0 };
  const empty = summaryView(zero);
  assert.equal(empty.empty, true);
  assert.equal(empty.line, "A quiet day so far. That is fine too.");
  assert.ok(empty.rows.every((r) => r.zero));
  assert.ok(!empty.rows.some((r) => r.value === "0"), "no bare zeros on the card");
  const day = summaryView({ ...zero, focusMinutes: 135, focusSessions: 3, remindersDone: 2, filesFed: 5, musicMinutes: 50, topMood: "Rainy", weekFocusMinutes: 400 });
  assert.equal(day.rows[0].value, "2 h 15 min, 3 sessions");
  assert.equal(day.rows[4].value, "Rainy");
  assert.equal(day.line, "A big day of focus. Rest well. 6 h 40 min of focus this week.");
  assert.equal(summaryView({ ...zero, focusMinutes: 25, focusSessions: 1, weekFocusMinutes: 25 }).rows[0].value, "25 min, 1 session");
  assert.equal(minutesText(60), "1 h");
});

test("the switcher lists Gundu first, then each saved mascot once", () => {
  const saved = [
    { id: "b", name: "Bean", thumbnail: "b.png" },
    { id: "c", name: "", thumbnail: null },
    { id: "b", name: "Bean again", thumbnail: null },
  ];
  const list = mascotChoices(saved, "c", "gundu.png");
  assert.deepEqual(
    list.map((c) => [c.id, c.name, c.current]),
    [
      [null, "Gundu", false],
      ["b", "Bean", false],
      ["c", "Mascot", true],
    ],
  );
  assert.equal(mascotChoices([], null, null)[0].current, true);
});

// ---------- Copy: no em dashes, no contractions, in everything the user reads ----------

const files = [
  ...readdirSync(new URL("../src/planner/", import.meta.url)).map((f) => `../src/planner/${f}`),
  "../settings.html",
];

test("planner copy has no em dashes and no contractions", () => {
  const contraction = /\b(?:[A-Za-z]+n't|I'm|I'll|I've|you're|you'll|it's|that's|there's|let's|we're|won't|can't|don't)\b/i;
  for (const f of files) {
    const src = readFileSync(new URL(f, import.meta.url), "utf8");
    // Only the words in quotes (copy), and the HTML as a whole.
    const copy = f.endsWith(".html") ? src.replace(/<[^>]+>/g, " ") : [...src.matchAll(/"([^"\n]*)"|`([^`\n]*)`/g)].map((m) => m[1] ?? m[2]).join("\n");
    assert.ok(!copy.includes("—"), `${f} has an em dash`);
    const bad = copy.split("\n").find((l) => contraction.test(l));
    assert.equal(bad, undefined, `${f} has a contraction: ${bad}`);
  }
});

// ---------- The mascot's page ----------

const pet = readFileSync(new URL("../src/pet.ts", import.meta.url), "utf8");
const planner = readFileSync(new URL("../src/planner/pet-planner.ts", import.meta.url), "utf8");
const feed = readFileSync(new URL("../src/feed.ts", import.meta.url), "utf8");

test("during focus the mascot does not walk, wave, follow or nap by itself", () => {
  for (const [name, pattern] of [
    ["life ticks", /function lifeTick\(\) \{\s*scheduleLife\(\);\s*if \([^)]*focusing/],
    ["strolls", /if \(!asked && \(calm \|\| focusing/],
    ["hover waves", /if \(down \|\| dragging \|\| feeding \|\| focusing/],
    ["following the cursor", /const mayFollow = \(\) =>\s*![^;]*!focusing/],
    ["naps", /if \(idle && !asleep && !focusing\) return goToSleep\(\)/],
  ]) {
    assert.match(pet, pattern, `${name} must wait while focusing`);
  }
});

test("a reminder wakes the mascot and goes first in the queue", () => {
  assert.match(planner, /host\.wake\(\);\s*const ok = await put\(/);
  assert.match(planner, /Reminders go before the rest/);
  assert.match(planner, /sound: \["chime", 0\.5\]/);
});

test("planner cards close only when asked: no timers on the cards", () => {
  assert.ok(!/idleMs/.test(feed), "present() takes no idle timer");
  assert.ok(!/idleMs/.test(planner));
  // The one timer in the planner closes the saved form, and only if it is still the card up.
  const timers = [...planner.matchAll(/setTimeout\(([^;]*)/g)].map((m) => m[1]);
  for (const t of timers) if (/close/.test(t)) assert.match(t, /current === c\.card/);
});

test("switching mascots is animated, never a cut", () => {
  assert.match(pet, /listen<\{ mascotId: string \| null \}>\("pet:mascot", \(e\) => \{\s*asleep = false;\s*void swapTo\(/);
  assert.match(pet, /else if \(s\.mascotId !== currentId && s\.mascotId !== swappingTo\) void swapTo\(s\.mascotId\)/);
  const swap = pet.slice(pet.indexOf("async function swapTo("), pet.indexOf("const ZOOM"));
  assert.match(swap, /easing: "cubic-bezier/);
});

test("a saved still with nothing drawn in it falls back to the letter tile", async () => {
  const { hasContent } = await import("../src/thumb.ts");
  const px = (list) => Uint8ClampedArray.from(list.flat());
  // Clear all over: an empty still.
  assert.equal(hasContent(px(Array.from({ length: 144 }, () => [0, 0, 0, 0]))), false);
  // One colour all over: a background with no mascot on it.
  assert.equal(hasContent(px(Array.from({ length: 144 }, () => [250, 240, 235, 255]))), false);
  // A mascot on a clear background, in one colour or shaded.
  assert.equal(hasContent(px(Array.from({ length: 144 }, (_, i) => (i % 12 > 3 && i % 12 < 8 ? [220, 90, 60, 255] : [0, 0, 0, 0])))), true);
  assert.equal(hasContent(px(Array.from({ length: 144 }, (_, i) => (i % 12 > 3 && i % 12 < 8 ? (i % 2 ? [220, 90, 60, 255] : [40, 40, 40, 255]) : [0, 0, 0, 0])))), true);
  // The row always carries the letter, and hides it only once a picture with something in it loaded.
  const feed = readFileSync(new URL("../src/feed.ts", import.meta.url), "utf8");
  assert.match(feed, /h\("span", "feed-row-pic", item\.letter \?\? ""\)/);
  assert.match(feed, /if \(drawnIn\(img\)\) pic\.classList\.add\("pic-on"\);\s*else img\.remove\(\);/);
});

test("during focus the music keeps the focused face and does not sing over it", () => {
  const pet = readFileSync(new URL("../src/pet.ts", import.meta.url), "utf8");
  assert.match(pet, /restFace: \(\) => \(focusing \? "focused" : "neutral"\)/);
  const m = readFileSync(new URL("../src/lofi/mascot.ts", import.meta.url), "utf8");
  assert.match(m, /const rest = this\.host\.restFace\?\.\(\) \?\? "neutral";/);
  assert.match(m, /this\.notes\.length && rest === "neutral"\)/);
});

test("the end of a focus session or a break is handled once, however often it is heard", async () => {
  const { endKey } = await import("../src/planner/model.ts");
  const end = { event: "focus", secs: 60, minutes: 1, how: "done" };
  const a = { timer: {}, end, now: 1_700_000_000_000 };
  // The same message heard twice has the same key; a later end has another.
  assert.equal(endKey(a), endKey({ ...a }));
  assert.notEqual(endKey(a), endKey({ ...a, now: a.now + 1 }));
  assert.notEqual(endKey(a), endKey({ ...a, end: { event: "break", how: "done" } }));
  assert.equal(endKey({ timer: {}, end: null, now: 1 }), null);
  assert.equal(endKey({ timer: {}, now: 1 }), null);
  // The page skips a repeat before it queues a card or starts a break.
  const page = readFileSync(new URL("../src/planner/pet-planner.ts", import.meta.url), "utf8");
  assert.match(page, /const end = k !== null && k === lastEnd \? null : p\.end;/);
  // The app sends focus changes to the mascot's window only: a page's listen hears an event
  // sent to any window, so a second copy for Settings reached the mascot as well.
  const rs = readFileSync(new URL("../src-tauri/src/planner.rs", import.meta.url), "utf8");
  assert.equal((rs.match(/"pet:focus"/g) ?? []).length, 1);
  assert.match(rs, /emit_to\(PET, "pet:focus"/);
});
