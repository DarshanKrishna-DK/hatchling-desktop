import { test } from "node:test";
import assert from "node:assert/strict";
import { CIRCLE_ACTIONS, MOVES, PINNABLE, homeSlots, pinsFor } from "../src/circle.ts";

test("only migrate the old preset and keep all tools reachable", () => {
  assert.deepEqual(pinsFor(["stay", "files", "paste", "lofi", "make", "dance"]),
    ["files", "paste", "lofi", "make", "folder", "focus", "remind"]);
  assert.deepEqual(pinsFor([]), []);
  assert.deepEqual(pinsFor(["paste", "wave", "paste", "folder"]), ["paste", "folder"]);
  assert.deepEqual([...PINNABLE, ...MOVES].sort(), [...CIRCLE_ACTIONS].sort());
  assert.equal(pinsFor(PINNABLE).length, 7);
});

test("all pin counts fit the stage and have unique keyboard positions", () => {
  for (let n = 2; n <= 9; n++) {
    const slots = homeSlots(n);
    assert.equal(slots.length, n);
    assert.deepEqual(slots.map(s => s.pos).sort(), Array.from({length: n}, (_, i) => i));
    slots.forEach(({x, y}, index) => {
      assert.ok(Math.abs(x) + 50 <= 230 && y - 40 >= -300);
      for (const other of slots.slice(index + 1)) {
        assert.ok(Math.hypot(x - other.x, y - other.y) >= 70);
        assert.ok(Math.abs(x - other.x) >= 90 || Math.abs(y - other.y) >= 20);
      }
    });
  }
});
