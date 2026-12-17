// Shortcuts as people read them, on Windows and on a Mac.
import assert from "node:assert/strict";
import { test } from "node:test";
import { digitOf, holdHint, keyNames, weakKeysMessage } from "../src/keys.ts";

test("shortcuts read as Ctrl, Alt and Win on Windows", () => {
  assert.deepEqual(keyNames("Ctrl+Alt+H", false), ["Ctrl", "Alt", "H"]);
  assert.deepEqual(keyNames("Super+Shift+s", false), ["Win", "Shift", "S"]);
});

test("shortcuts read as Control, Option and Command on a Mac", () => {
  assert.deepEqual(keyNames("Ctrl+Alt+H", true), ["Control", "Option", "H"]);
  assert.deepEqual(keyNames("Super+Shift+F5", true), ["Command", "Shift", "F5"]);
});

test("the recording hints name the keys of each computer", () => {
  assert.match(holdHint(false), /Ctrl, Alt/);
  assert.match(holdHint(true), /Command, Option or Control/);
  assert.doesNotMatch(holdHint(true), /Ctrl|Alt/);
  assert.doesNotMatch(weakKeysMessage(true), /Ctrl|Alt/);
});

test("a digit is read by its place, so Option with 1 on a Mac is still 1", () => {
  // Option and 1 on a Mac: key is "¡", code is still Digit1.
  assert.equal(digitOf({ code: "Digit1", key: "¡" }), 1);
  assert.equal(digitOf({ code: "Digit3", key: "£" }), 3);
  assert.equal(digitOf({ code: "Numpad2", key: "2" }), 2);
  assert.equal(digitOf({ code: "KeyA", key: "a" }), 0);
  assert.equal(digitOf({ code: "Digit0", key: "0" }), 0);
});
