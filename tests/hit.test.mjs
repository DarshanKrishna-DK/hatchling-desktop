// The mascot's shape as the app is told it (src/hit.ts). Run with: npm run test:music
import assert from "node:assert/strict";
import { test } from "node:test";
import { grow, toRuns } from "../src/hit.ts";

/** Runs back to cells, the way src-tauri/src/hit.rs reads them: off, on, off and so on. */
const fromRuns = (runs, length) => {
  const out = new Uint8Array(length);
  let i = 0;
  runs.forEach((n, k) => {
    if (k % 2) out.fill(1, i, i + n);
    i += n;
  });
  return out;
};

test("runs start with the cells that are off, and leave out the ones off at the end", () => {
  assert.deepEqual(toRuns(Uint8Array.from([0, 0, 1, 1, 1, 0, 1, 0, 0])), [2, 3, 1, 1]);
  assert.deepEqual(toRuns(Uint8Array.from([1, 1, 0])), [0, 2]);
  assert.deepEqual(toRuns(new Uint8Array(12)), []);
});

test("runs give the same cells back", () => {
  let seed = 7;
  const random = () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 4294967296);
  for (let round = 0; round < 20; round++) {
    const bits = Uint8Array.from({ length: 300 }, () => (random() < 0.4 ? 1 : 0));
    assert.deepEqual(fromRuns(toRuns(bits), bits.length), bits);
  }
});

test("growing adds a rounded margin and stays inside the grid", () => {
  const cols = 9;
  const rows = 9;
  const bits = new Uint8Array(cols * rows);
  bits[4 * cols + 4] = 1; // one cell in the middle
  const out = grow(bits, cols, rows, 2);
  const at = (x, y) => out[y * cols + x];
  assert.equal(at(4, 4), 1);
  assert.equal(at(6, 4), 1); // 2 cells to the side
  assert.equal(at(4, 2), 1); // 2 cells up
  assert.equal(at(5, 5), 1);
  assert.equal(at(6, 6), 0); // the corner is rounded off
  assert.equal(at(7, 4), 0); // 3 cells away is outside
  // A cell at the edge grows without wrapping to the other side.
  const edge = new Uint8Array(cols * rows);
  edge[4 * cols] = 1;
  const grown = grow(edge, cols, rows, 2);
  assert.equal(grown[4 * cols + 2], 1);
  assert.equal(grown[3 * cols + 8], 0);
  assert.equal(grown[4 * cols + 8], 0);
});

test("no margin leaves the shape as it is", () => {
  const bits = Uint8Array.from([0, 1, 0, 0]);
  assert.equal(grow(bits, 2, 2, 0), bits);
});
