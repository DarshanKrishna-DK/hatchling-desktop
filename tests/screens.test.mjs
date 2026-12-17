// Screens: walking and standing across monitors (src/screens.ts), with mixed scales and odd layouts.
// Run with: npm run test:music
import assert from "node:assert/strict";
import { test } from "node:test";
import { areaOfBox, fits, layoutKey, nearestFit, toAreas, walkTarget } from "../src/screens.ts";

const BOX = { width: 180, height: 220 };

/** A Tauri-like monitor: work area in physical pixels. */
const mon = (x, y, width, height, scaleFactor = 1) => ({ scaleFactor, workArea: { position: { x, y }, size: { width, height } } });

// Windows, physical pixels: a 1920 x 1080 screen at 100% (taskbar 40 px), and on its right a
// 2560 x 1440 screen at 125% (taskbar 60 px).
const winMixed = toAreas([mon(0, 0, 1920, 1040, 1), mon(1920, 0, 2560, 1380, 1.25)], false, 1);

test("Windows: areas keep physical pixels and each screen's own scale", () => {
  assert.deepEqual(winMixed[1], { x: 1920, y: 0, width: 2560, height: 1380, scale: 1.25, walk: true });
});

test("a box on the floor walks onto the next screen and lands on its floor", () => {
  // On the floor of the left screen, near its right edge.
  const pos = { x: 1700, y: 1040 - 220 };
  const t = walkTarget(winMixed, pos, { width: 180, height: 220 }, BOX, 2100, "all");
  // On the 125% screen the box is 225 x 275, and its floor is at 1380.
  assert.deepEqual(t, { x: 2100, y: 1380 - 275 });
});

test("Stay on this screen: the same walk stops at the edge", () => {
  const pos = { x: 1700, y: 820 };
  const t = walkTarget(winMixed, pos, { width: 180, height: 220 }, BOX, 2100, "one");
  assert.deepEqual(t, { x: 1920 - 180, y: 820 });
});

test("walking left from a 125% screen to a 100% screen uses the smaller box there", () => {
  const pos = { x: 2000, y: 1380 - 275 };
  const t = walkTarget(winMixed, pos, { width: 225, height: 275 }, BOX, 1500, "all");
  assert.deepEqual(t, { x: 1500, y: 1040 - 220 });
});

test("a gap between screens stops the walk at the edge", () => {
  const gap = toAreas([mon(0, 0, 1920, 1040), mon(2000, 0, 1920, 1040)], false, 1);
  const t = walkTarget(gap, { x: 1700, y: 820 }, { width: 180, height: 220 }, BOX, 2100, "all");
  assert.deepEqual(t, { x: 1740, y: 820 });
});

test("a screen above is not walked onto sideways", () => {
  // Second screen sits on top of the first.
  const stacked = toAreas([mon(0, 0, 1920, 1040), mon(0, -1080, 1920, 1040)], false, 1);
  const t = walkTarget(stacked, { x: 1700, y: 820 }, { width: 180, height: 220 }, BOX, 2100, "all");
  assert.deepEqual(t, { x: 1740, y: 820 });
});

test("a screen with a vertical offset: the floor walk follows the floor down", () => {
  // Right screen starts 300 px lower; they still share an edge from 300 to 1040.
  const offset = toAreas([mon(0, 0, 1920, 1040), mon(1920, 300, 1920, 1040)], false, 1);
  const t = walkTarget(offset, { x: 1700, y: 820 }, { width: 180, height: 220 }, BOX, 2000, "all");
  assert.deepEqual(t, { x: 2000, y: 1340 - 220 });
});

test("a box off the floor keeps its height, and only goes on if it fits there", () => {
  const offset = toAreas([mon(0, 0, 1920, 1040), mon(1920, 300, 1920, 1040)], false, 1);
  // At y 100 the box would stick out above the right screen (which starts at 300).
  const t = walkTarget(offset, { x: 1700, y: 100 }, { width: 180, height: 220 }, BOX, 2000, "all");
  assert.deepEqual(t, { x: 1740, y: 100 });
  // At y 400 it fits there.
  const u = walkTarget(offset, { x: 1700, y: 400 }, { width: 180, height: 220 }, BOX, 2000, "all");
  assert.deepEqual(u, { x: 2000, y: 400 });
});

test("a screen on the left with negative coordinates", () => {
  const left = toAreas([mon(0, 0, 1920, 1040), mon(-1280, 0, 1280, 984)], false, 1);
  const t = walkTarget(left, { x: 50, y: 820 }, { width: 180, height: 220 }, BOX, -300, "all");
  assert.deepEqual(t, { x: -300, y: 984 - 220 });
});

test("three screens in a row: a long walk crosses the middle one", () => {
  const row = toAreas([mon(0, 0, 1000, 800), mon(1000, 0, 1000, 800), mon(2000, 0, 1000, 800)], false, 1);
  const t = walkTarget(row, { x: 100, y: 580 }, { width: 180, height: 220 }, BOX, 2500, "all");
  assert.deepEqual(t, { x: 2500, y: 580 });
});

test("fits: never in a gap, off the edge or under the taskbar", () => {
  assert.ok(fits(winMixed, { x: 100, y: 820 }, BOX));
  // Under the taskbar of the 100% screen (work area ends at 1040).
  assert.ok(!fits(winMixed, { x: 100, y: 900 }, BOX));
  // Straddling the two screens: not wholly on one.
  assert.ok(!fits(winMixed, { x: 1850, y: 700 }, BOX));
  // On the 125% screen the box is bigger: 1380 - 220 is fine at 100% but not at 125%.
  assert.ok(!fits(winMixed, { x: 2200, y: 1380 - 220 }, BOX));
  assert.ok(fits(winMixed, { x: 2200, y: 1380 - 275 }, BOX));
});

test("nearestFit pulls the box out from under the taskbar and out of a gap", () => {
  assert.deepEqual(nearestFit(winMixed, { x: 100, y: 900 }, BOX), { x: 100, y: 820, area: 0 });
  const gap = toAreas([mon(0, 0, 1920, 1040), mon(2000, 0, 1920, 1040)], false, 1);
  // In the gap, nearer the left screen.
  assert.deepEqual(nearestFit(gap, { x: 1850, y: 500 }, BOX), { x: 1740, y: 500, area: 0 });
  // Nearer the right one.
  assert.deepEqual(nearestFit(gap, { x: 1990, y: 500 }, BOX), { x: 2000, y: 500, area: 1 });
});

test("an unplugged screen: the box that was on it comes back to the nearest one", () => {
  const before = toAreas([mon(0, 0, 1920, 1040), mon(1920, 0, 2560, 1380, 1.25)], false, 1);
  const after = toAreas([mon(0, 0, 1920, 1040)], false, 1);
  const pos = { x: 3000, y: 1105 };
  assert.ok(fits(before, pos, BOX));
  assert.ok(!fits(after, pos, BOX));
  assert.deepEqual(nearestFit(after, pos, BOX), { x: 1740, y: 820, area: 0 });
  assert.notEqual(layoutKey(before), layoutKey(after));
});

test("no screens: nothing to fit or walk to", () => {
  assert.equal(nearestFit([], { x: 0, y: 0 }, BOX), null);
  assert.equal(walkTarget([], { x: 0, y: 0 }, BOX, BOX, 100, "all"), null);
  assert.equal(areaOfBox([], { x: 0, y: 0 }, BOX), -1);
});

test("macOS with mixed scales: monitors come into the window's scale", () => {
  // A Retina laptop (1440 x 875 points at 2x, below the menu bar and above the Dock) and on its
  // right a 1920 x 1055 point screen at 1x. Tauri gives each in its own scale.
  const mac = [mon(0, 50, 2880, 1750, 2), mon(1440, 25, 1920, 1055, 1)];
  const onRetina = toAreas(mac, true, 2);
  assert.deepEqual(onRetina[1], { x: 2880, y: 50, width: 3840, height: 2110, scale: 2, walk: false });
  assert.equal(onRetina[0].walk, true);
  // The two now touch: the external screen starts where the Retina one ends.
  assert.equal(onRetina[0].x + onRetina[0].width, onRetina[1].x);
  // A walk does not go onto the screen of the other scale (the window would jump on the way)...
  const t = walkTarget(onRetina, { x: 2400, y: 1800 - 440 }, { width: 360, height: 440 }, BOX, 3000, "all");
  assert.deepEqual(t, { x: 2880 - 360, y: 1800 - 440 });
  // ...but a box left there by an unplugged layout is still put back somewhere it fits.
  assert.ok(fits(onRetina, { x: 3000, y: 100 }, BOX));
  // From the window on the 1x screen, it is the other way round.
  const onExternal = toAreas(mac, true, 1);
  assert.deepEqual(onExternal[0], { x: 0, y: 25, width: 1440, height: 875, scale: 1, walk: false });
  assert.equal(onExternal[1].walk, true);
});

test("macOS with the same scale on both screens: walks cross", () => {
  const mac = toAreas([mon(0, 50, 2880, 1750, 2), mon(2880, 50, 3840, 2110, 2)], true, 2);
  const t = walkTarget(mac, { x: 2400, y: 1800 - 440 }, { width: 360, height: 440 }, BOX, 3000, "all");
  assert.deepEqual(t, { x: 3000, y: 2160 - 440 });
});
