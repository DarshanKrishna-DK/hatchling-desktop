// Calendar peek: the words of the card and of the settings section (src/planner/calendar-model.ts),
// and the rules the pages hold to (read from the source, as the pages run only in the app).
// Run with: npm run test:music
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { agoLabel, checkAddress, leadLabel, linkStatus, peekHeading, peekMeta, peekOver, testLines } from "../src/planner/calendar-model.ts";

const peek = (over = {}) => ({ key: "a|1", title: "Planning", startsAt: 1_000_000, endsAt: 1_001_800, when: "2:30 PM", location: "", canJoin: false, ...over });
const at = (secs) => secs * 1000;

test("the heading counts the minutes to the start, and never says 0 minutes", () => {
  assert.equal(peekHeading(peek(), at(1_000_000 - 300)), "In 5 minutes");
  assert.equal(peekHeading(peek(), at(1_000_000 - 61)), "In 2 minutes");
  assert.equal(peekHeading(peek(), at(1_000_000 - 60)), "In 1 minute");
  assert.equal(peekHeading(peek(), at(1_000_000 - 1)), "In 1 minute");
  assert.equal(peekHeading(peek(), at(1_000_000)), "Starting now");
  assert.equal(peekHeading(peek(), at(1_000_000 + 59)), "Starting now");
  assert.equal(peekHeading(peek(), at(1_000_000 + 600)), "Started 10 minutes ago");
  assert.equal(peekHeading(peek(), at(1_000_000 + 60)), "Started 1 minute ago");
});

test("a peek is over when the meeting is", () => {
  assert.equal(peekOver(peek(), at(1_000_000 + 1799)), false);
  assert.equal(peekOver(peek(), at(1_000_000 + 1800)), true);
  // No end given: a minute after the start.
  assert.equal(peekOver(peek({ endsAt: 1_000_000 }), at(1_000_000 + 59)), false);
  assert.equal(peekOver(peek({ endsAt: 1_000_000 }), at(1_000_000 + 60)), true);
});

test("the second line is the time, and the place when there is one", () => {
  assert.equal(peekMeta(peek()), "2:30 PM");
  assert.equal(peekMeta(peek({ location: "Room 4" })), "2:30 PM · Room 4");
});

test("an address is looked at before it is sent", () => {
  assert.deepEqual(checkAddress("https://calendar.google.com/calendar/ical/x/private-1/basic.ics"), { ok: true });
  assert.deepEqual(checkAddress("  WEBCAL://p01-caldav.icloud.com/published/2/abc "), { ok: true });
  assert.equal(checkAddress("").ok, false);
  assert.match(checkAddress("http://example.com/a.ics").hint, /secure/);
  assert.match(checkAddress("calendar.google.com").hint, /https:\/\/ or webcal:\/\//);
  assert.match(checkAddress("https://example.com/a b").hint, /spaces/);
});

test("the status line says when it was checked, or what went wrong", () => {
  const now = at(10_000);
  const ok = { id: "a", masked: "x/....", status: "ok", error: null, checked: 10_000 - 180 };
  assert.equal(linkStatus(ok, now), "Checked 3 minutes ago");
  assert.equal(linkStatus({ ...ok, status: "waiting", checked: null }, now), "Checking...");
  assert.equal(linkStatus({ ...ok, status: "error", error: "Could not reach the calendar.", checked: 10_000 - 7200 }, now), "Could not reach the calendar. Using the copy from 2 hours ago.");
  assert.equal(linkStatus({ ...ok, status: "error", error: "Could not reach the calendar.", checked: null }, now), "Could not reach the calendar.");
});

test("time since reads plainly", () => {
  const now = at(1_000_000);
  assert.equal(agoLabel(1_000_000 - 5, now), "just now");
  assert.equal(agoLabel(1_000_000 - 60, now), "1 minute ago");
  assert.equal(agoLabel(1_000_000 - 3600, now), "1 hour ago");
  assert.equal(agoLabel(1_000_000 - 3 * 86_400, now), "3 days ago");
});

test("the test answer lists the events, or says the link works", () => {
  assert.equal(testLines([]).length, 1);
  assert.match(testLines([])[0], /works/);
  const lines = testLines([{ title: "Standup", when: "Today 9 AM", canJoin: true }, { title: "Lunch", when: "Tomorrow 1 PM", canJoin: false }]);
  assert.deepEqual(lines, ["Today 9 AM  Standup  (has a join link)", "Tomorrow 1 PM  Lunch"]);
  assert.equal(leadLabel(1), "1 min");
  assert.equal(leadLabel(15), "15 min");
});

// ---- The pages: read from the source ----

const read = (f) => readFileSync(new URL(`../${f}`, import.meta.url), "utf8");

test("the mascot's page never holds a meeting link or an address", () => {
  for (const f of ["src/planner/calendar-model.ts", "src/planner/calendar-section.ts"]) {
    const src = read(f);
    assert.doesNotMatch(src, /console\./, `${f} logs nothing`);
    assert.doesNotMatch(src, /localStorage|sessionStorage/, `${f} keeps nothing in the page`);
  }
  assert.doesNotMatch(read("src/planner/calendar-model.ts"), /link\??:\s*string/, "a peek has no link field");
});

test("Join asks the app to open the event, and the peek waits its turn", () => {
  const planner = read("src/planner/pet-planner.ts");
  assert.match(planner, /invoke\("calendar_join", \{ key: p\.key \}\)/);
  assert.match(planner, /listen<Peek>\("pet:peek"/);
  assert.match(planner, /move: "wave"/, "the mascot waves");
  assert.match(planner, /invoke\("calendar_seen"/, "the app is told the card was shown, so no notification follows");
  assert.match(planner, /peekOver\(/, "a peek that waited too long is dropped");
});

test("the settings section masks, and the added address is cleared from the field", () => {
  const src = read("src/planner/calendar-section.ts");
  assert.match(src, /input\.value = ""/);
  assert.match(src, /calendar_test/);
  assert.match(src, /calendar_set_lead/);
  assert.match(read("settings.html"), /id="calendar-card"/);
  assert.doesNotMatch(read("settings.html"), /calendar-url[^>]*type="text"[^>]*value=/);
});
