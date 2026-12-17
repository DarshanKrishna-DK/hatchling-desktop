// Home is where the user put the mascot. It may change in these ways only: the user drags the
// mascot and lets go, turns on Stay here, or the app starts for the very first time. It must
// never change because the window moved: the app moves the window too (walks, stepping aside,
// coming when called), and a late message about such a move once passed for a drag and moved
// home, to beside the Settings window one time and by 13 px another.
//
// pet.ts runs only inside the app, so this reads its source and holds it to that rule.
// Run with: npm run test:music
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const src = readFileSync(new URL("../src/pet.ts", import.meta.url), "utf8");

/** The body of the block that opens at the first "{" after the text `from`. */
function blockAfter(from) {
  const start = src.indexOf(from);
  assert.notEqual(start, -1, `pet.ts no longer has: ${from}`);
  const open = src.indexOf("{", start + from.length);
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}" && --depth === 0) return src.slice(open + 1, i);
  }
  throw new Error("block not closed");
}

test("a move of the window never sets home", () => {
  const moved = blockAfter("win.onMoved(");
  assert.ok(!/setHome|set_home|homeSpot|setTimeout/.test(moved), "win.onMoved must not touch home, now or on a timer");
});

test("the app's own moves leave no window in which a move counts as a drag", () => {
  assert.ok(!src.includes("selfMoveUntil"), "the timed guard is gone: home does not listen to moves at all");
});

test("home is set in five places, and nowhere else", () => {
  const uses = [...src.matchAll(/\bsetHome\b/g)].length;
  // The function itself, a walk that finds no home yet, the drop, Stay here, the first start, and
  // a screen that went away with home on it (keepOnScreen: home comes to the nearest screen).
  assert.equal(uses, 6, "a new setHome call needs a look: is it the user's own doing?");
  assert.match(blockAfter("function onDropped(p: { x: number; y: number })"), /setHome\(p\)/);
  assert.match(blockAfter("if (stayOn)"), /setHome/);
});

test("a drop counts only after a drag the user started", () => {
  const dropped = blockAfter("function onDropped(p: { x: number; y: number })");
  assert.match(dropped, /if \(!dragging\) return;/);
  // The app says when the mascot was let go; the page does not guess it from the window.
  assert.match(src, /listen<\{ x: number; y: number \}>\("pet:dropped"/);
  assert.match(src, /invoke\("drag_started"\)/);
});
