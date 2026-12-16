// What Next, Previous, Shuffle and Repeat do. Run with: npm run test:music
import assert from "node:assert/strict";
import { test } from "node:test";
import { nextRepeat, Queue, RESTART_AFTER } from "../src/lofi/queue.ts";

const IDS = ["a", "b", "c", "d"];
const queueOf = (repeat, shuffle = false, random = Math.random) => {
  const q = new Queue(random);
  q.repeat = repeat;
  q.setShuffle(shuffle);
  q.setList(IDS);
  return q;
};
/** A random source that repeats from a seed, so a shuffle test gives the same order every run. */
const seeded = (seed) => () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 4294967296);

test("the first Play starts the list from its first track", () => {
  const q = queueOf("all");
  assert.equal(q.current, null);
  assert.deepEqual(q.next(true), { id: "a", play: true });
  assert.equal(q.current, "a");
});

test("repeat off: the list plays once, then stops with its first track ready", () => {
  const q = queueOf("off");
  const heard = [];
  let step = q.next(true);
  while (step.play && heard.length < 20) {
    heard.push(step.id);
    step = q.next(false); // each track plays to its end
  }
  assert.deepEqual(heard, IDS);
  assert.deepEqual(step, { id: "a", play: false });
  assert.equal(q.current, "a");
});

test("repeat off: the Next button still wraps round and plays", () => {
  const q = queueOf("off");
  q.select("d");
  assert.deepEqual(q.next(true), { id: "a", play: true });
});

test("repeat all: after the last track the list starts again", () => {
  const q = queueOf("all");
  const heard = [];
  let step = q.next(true);
  for (let i = 0; i < 10; i++) {
    assert.equal(step.play, true);
    heard.push(step.id);
    step = q.next(false);
  }
  assert.deepEqual(heard, ["a", "b", "c", "d", "a", "b", "c", "d", "a", "b"]);
});

test("repeat one: the track plays again each time it ends", () => {
  const q = queueOf("one");
  q.select("b");
  for (let i = 0; i < 5; i++) assert.deepEqual(q.next(false), { id: "b", play: true });
  assert.equal(q.current, "b");
});

test("repeat one: the Next and Previous buttons still move to another track", () => {
  const q = queueOf("one");
  q.select("b");
  assert.deepEqual(q.next(true), { id: "c", play: true });
  assert.deepEqual(q.prev(0), { id: "b", restart: false });
  // and the new track is the one that repeats
  assert.deepEqual(q.next(false), { id: "b", play: true });
});

test("the repeat button goes off, all, one, off", () => {
  assert.equal(nextRepeat("off"), "all");
  assert.equal(nextRepeat("all"), "one");
  assert.equal(nextRepeat("one"), "off");
});

test("Previous restarts the track once it has played for more than three seconds", () => {
  const q = queueOf("all");
  q.select("c");
  assert.deepEqual(q.prev(RESTART_AFTER + 0.1), { id: "c", restart: true });
  assert.equal(q.current, "c");
  assert.deepEqual(q.prev(RESTART_AFTER), { id: "b", restart: false });
  assert.deepEqual(q.prev(1), { id: "a", restart: false });
});

test("Previous on the first track: back to the last with repeat all, otherwise restart", () => {
  const all = queueOf("all");
  all.select("a");
  assert.deepEqual(all.prev(0.5), { id: "d", restart: false });
  const off = queueOf("off");
  off.select("a");
  assert.deepEqual(off.prev(0.5), { id: "a", restart: true });
});

test("shuffle: every track is heard once before any is heard again, and no track twice in a row", () => {
  for (let seed = 1; seed <= 25; seed++) {
    const q = queueOf("all", true, seeded(seed));
    const heard = [];
    let step = q.next(true);
    for (let i = 0; i < IDS.length * 6; i++) {
      heard.push(step.id);
      step = q.next(false);
    }
    for (let round = 0; round < 6; round++) {
      const part = heard.slice(round * IDS.length, (round + 1) * IDS.length);
      assert.deepEqual([...part].sort(), IDS, `round ${round} of seed ${seed} has every track once`);
    }
    for (let i = 1; i < heard.length; i++) assert.notEqual(heard[i], heard[i - 1], `seed ${seed}: the same track twice in a row`);
  }
});

test("turning shuffle on keeps the track that is on, and plays the rest once each", () => {
  const q = queueOf("off", false, seeded(7));
  q.select("c");
  q.setShuffle(true);
  assert.equal(q.current, "c");
  const rest = [];
  let step = q.next(false);
  while (step.play) {
    rest.push(step.id);
    step = q.next(false);
  }
  assert.deepEqual([...rest].sort(), ["a", "b", "d"]);
});

test("turning shuffle off goes back to the list's own order from the track that is on", () => {
  const q = queueOf("all", true, seeded(3));
  q.select("b");
  q.setShuffle(false);
  assert.equal(q.current, "b");
  assert.deepEqual(q.next(true), { id: "c", play: true });
});

test("a new list keeps the current track when it has it, and forgets it when it does not", () => {
  const q = queueOf("all");
  q.select("c");
  q.setList(["x", "c", "y"]);
  assert.equal(q.current, "c");
  assert.deepEqual(q.next(true), { id: "y", play: true });
  q.setList(["m", "n"]);
  assert.equal(q.current, null);
  assert.deepEqual(q.next(true), { id: "m", play: true });
});

test("picking a track that is not in the list is refused", () => {
  const q = queueOf("all");
  assert.equal(q.select("zzz"), false);
  assert.equal(q.select("d"), true);
  assert.equal(q.current, "d");
});

test("an empty list gives nothing to play", () => {
  const q = new Queue();
  assert.equal(q.next(true), null);
  assert.equal(q.prev(0), null);
});

test("a list of one track: repeat all plays it again, repeat off stops", () => {
  const all = new Queue();
  all.setList(["solo"]);
  all.next(true);
  assert.deepEqual(all.next(false), { id: "solo", play: true });
  const off = new Queue();
  off.repeat = "off";
  off.setList(["solo"]);
  off.next(true);
  assert.deepEqual(off.next(false), { id: "solo", play: false });
});
