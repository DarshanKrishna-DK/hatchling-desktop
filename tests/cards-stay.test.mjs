// The circle, its cards and the music player stay open until the user closes them: with a
// click on the mascot (everything closes and the mascot goes home), a card's own close button,
// or Esc. Nothing closes because another app took the focus, or because time went by. And
// "Play music" in the circle opens the player at once, with the mascot still out beside it.
//
// The pages run only inside the app, so this reads their source and holds it to those rules.
// Run with: npm run test:music
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
const feed = read("src/feed.ts");
const player = read("src/lofi/player.ts");
const pet = read("src/pet.ts");

/** The body of the block that opens at the first "{" after the text `from`. */
function blockAfter(src, from) {
  const start = src.indexOf(from);
  assert.notEqual(start, -1, `source no longer has: ${from}`);
  const open = src.indexOf("{", start + from.length);
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}" && --depth === 0) return src.slice(open + 1, i);
  }
  throw new Error("block not closed");
}

/** Code without its comments, so a comment that explains a rule does not count as breaking it. */
const code = (src) => src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:"'`])\/\/.*$/gm, "$1");

test("nothing closes when another app takes the focus", () => {
  assert.ok(!/onFocusChanged/.test(code(feed)), "feed.ts must not close the circle or a card on focus loss");
  assert.ok(!/onFocusChanged/.test(code(player)), "the music player must not close on focus loss");
  assert.ok(!/addEventListener\("blur"/.test(code(feed) + code(player)), "no closing on blur");
});

test("nothing closes because time went by", () => {
  assert.ok(!/RING_IDLE_MS|CARD_IDLE_MS|armRingTimer|armCardTimer/.test(code(feed)), "no idle timers on the circle or the cards");
});

test("an empty spot beside the circle does not close it", () => {
  assert.ok(!/feed-backdrop/.test(code(feed)), "the click-away backdrop is gone");
});

test("a click on the mascot closes everything that is open", () => {
  const call = blockAfter(feed, "async function call(");
  assert.match(call, /if \(here && \(phase !== "idle" \|\| host\.playerOpen\(\)\)\) return void closeAll\(\)/);
  const all = blockAfter(feed, "function closeAll(");
  assert.match(all, /host\.closePlayer\(\)/, "the player closes too");
  assert.match(all, /finish\(true\)/, "and the mascot goes home, even with the player open a moment longer");
  // The page hears the press while something is open (the window takes the mouse on the mascot).
  const down = blockAfter(pet, 'el.addEventListener("pointerdown"');
  assert.match(down, /if \(feeding\) \{\s*downWhileOut = /);
  const up = blockAfter(pet, 'window.addEventListener("pointerup"');
  assert.match(up, /feed\.closeAll\(\)/);
});

test("Play music in the circle opens the player at once, and the mascot stays out", () => {
  const items = blockAfter(feed, "function circleItems(");
  assert.match(items, /lofi: c\.music[\s\S]*?run: openMusic[\s\S]*?run: openMusic/, "both music items open the player through openMusic");
  const music = blockAfter(feed, "function openMusic(");
  assert.ok(!/finish\(/.test(music.split("window.setTimeout")[0]), "it must not send the mascot home before the player shows");
  assert.match(music, /phase = "held"/);
  assert.match(music, /host\.act\("lofi"\)/);
});

test("closing a card while the player is open keeps the mascot out beside it", () => {
  const finish = blockAfter(feed, "async function finish(");
  assert.match(finish, /const stay = !all && host\.playerOpen\(\)/);
  const stayBranch = blockAfter(finish, "if (stay)");
  assert.ok(!/goHome/.test(stayBranch), "no hop home while the player is still open");
  // When the player closes and nothing else is up, the mascot goes home.
  const onPlayer = blockAfter(feed, "function onPlayer(");
  assert.match(onPlayer, /if \(phase === "held"\) void finish\(\)/);
});

test("the player says how it closes", () => {
  assert.match(player, /if \(e\.key === "Escape"\) return close\(\)/);
  assert.match(player, /\$\("close"\)\.addEventListener\("click", \(\) => close\(\)\)/);
});
