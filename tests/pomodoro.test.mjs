// Pomodoro rounds and break nudges: the page's view model (src/planner/model.ts).
// Run with: npm run test:music
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  everyLabel,
  holdValue,
  NUDGE_LIMITS,
  POMODORO_DEFAULT,
  POMODORO_LIMITS,
  roundLabel,
  stepValue,
  switchText,
} from "../src/planner/model.ts";

const timer = (o) => ({ phase: "focus", totalMs: 25 * 60_000, endsAt: 0, pausedLeft: null, ...o });

test("the ring says which round it is", () => {
  assert.equal(roundLabel(timer({ round: 2, rounds: 4 })), "2 of 4");
  assert.equal(roundLabel(timer({ phase: "break", round: 4, rounds: 4, long: true })), "4 of 4");
  assert.equal(roundLabel(timer({})), null, "a plain session has no round");
  assert.equal(roundLabel(timer({ phase: "idle", round: 1, rounds: 4 })), null);
});

test("the defaults are four rounds of 25 minutes", () => {
  assert.deepEqual(POMODORO_DEFAULT, { rounds: 4, work: 25, short: 5, long: 15 });
  for (const k of Object.keys(POMODORO_DEFAULT)) {
    assert.equal(holdValue(POMODORO_DEFAULT[k], POMODORO_LIMITS[k], 0), POMODORO_DEFAULT[k]);
  }
});

test("steps stay inside the limits and on the grid", () => {
  const w = POMODORO_LIMITS.work;
  assert.equal(stepValue(25, 1, w), 30);
  assert.equal(stepValue(25, -1, w), 20);
  assert.equal(stepValue(90, 1, w), 90);
  assert.equal(stepValue(5, -1, w), 5);
  assert.equal(stepValue(4, 1, POMODORO_LIMITS.rounds), 5);
  assert.equal(stepValue(8, 1, POMODORO_LIMITS.rounds), 8);
  assert.equal(stepValue(2, -1, POMODORO_LIMITS.rounds), 2);
  assert.equal(stepValue(60, 1, NUDGE_LIMITS), 65);
  assert.equal(stepValue(240, 1, NUDGE_LIMITS), 240);
});

test("odd saved numbers are held inside the limits", () => {
  assert.equal(holdValue(500, POMODORO_LIMITS.work, 25), 90);
  assert.equal(holdValue(-3, POMODORO_LIMITS.short, 5), 1);
  assert.equal(holdValue(undefined, POMODORO_LIMITS.long, 15), 15);
  assert.equal(holdValue("x", POMODORO_LIMITS.rounds, 4), 4);
  assert.equal(holdValue(NaN, POMODORO_LIMITS.rounds, 4), 4);
});

test("the switch cards say plainly what happens", () => {
  const t = timer({ phase: "break", totalMs: 5 * 60_000, round: 2, rounds: 4 });
  assert.deepEqual(switchText("break", t), { title: "Short break", line: "Round 2 of 4 is done. Rest for 5 minutes." });
  assert.equal(switchText("longbreak", { ...t, totalMs: 15 * 60_000, round: 4 }).title, "Long break");
  assert.equal(switchText("work", timer({ round: 3, rounds: 4 })).title, "Round 3 of 4");
  assert.equal(switchText("finished", t).title, "Rounds done");
  // A one minute break is "1 minute", not "1 minutes".
  assert.equal(switchText("break", { ...t, totalMs: 60_000 }).line, "Round 2 of 4 is done. Rest for 1 minute.");
  assert.equal(switchText("work", timer({ totalMs: 5 * 60_000, round: 2, rounds: 2 })).line, "Back to focus for 5 minutes.");
  for (const sw of ["break", "longbreak", "work", "finished"]) {
    const x = switchText(sw, t);
    assert.ok(!/[—–]|n't|'s|'re|'ll/.test(x.title + x.line), "no dashes or contractions");
  }
});

test("how often reads naturally", () => {
  assert.equal(everyLabel(20), "every 20 min");
  assert.equal(everyLabel(60), "every hour");
  assert.equal(everyLabel(90), "every 90 min");
  assert.equal(everyLabel(120), "every 2 hours");
});
