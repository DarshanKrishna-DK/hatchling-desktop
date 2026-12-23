// Clipboard helper: every smart action on its own (src/clip/transforms.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  choices,
  previewChoices,
  cleanUrl,
  count,
  countLine,
  formatJson,
  isJson,
  isUrl,
  lower,
  minifyJson,
  parseColour,
  sentenceCase,
  titleCase,
  toHex,
  toHslText,
  toRgb,
  trimSpaces,
  upper,
} from "../src/clip/transforms.ts";

test("Clipboard opens on the exact original and keeps the full value beyond the preview limit", () => {
  for (const raw of ["   AbC  \r\n", "https://example.org/?utm_source=test", '{"id": 42}', "#AbC", "x".repeat(4100)]) {
    const [first, ...tools] = previewChoices(raw, 4000).list;
    assert.equal(first.id, "original");
    assert.equal(first.result, raw);
    assert.deepEqual(tools, choices(raw).list);
  }
});

test("JSON is laid out with keys in order and numbers as written", () => {
  const raw = '{"b":1.50,"a":[1,2,{"big":12345678901234567890}],"e":{},"l":[],"s":"x, y: {z}"}';
  assert.equal(
    formatJson(raw),
    '{\n  "b": 1.50,\n  "a": [\n    1,\n    2,\n    {\n      "big": 12345678901234567890\n    }\n  ],\n  "e": {},\n  "l": [],\n  "s": "x, y: {z}"\n}',
  );
  assert.equal(formatJson(raw, 4)?.split("\n")[1], '    "b": 1.50,');
});

test("JSON is minified without touching what is inside strings", () => {
  const raw = '{\n  "name" : "a  b",\n  "q": "say \\"hi\\" ",\n  "list": [ 1 , 2 ]\n}';
  assert.equal(minifyJson(raw), '{"name":"a  b","q":"say \\"hi\\" ","list":[1,2]}');
  assert.deepEqual(JSON.parse(minifyJson(raw)), JSON.parse(raw));
  // A byte order mark and blank space around it are fine.
  assert.equal(minifyJson('﻿  [1, 2]\n'), "[1,2]");
});

test("only real JSON objects and lists count as JSON", () => {
  assert.ok(isJson('{"a":1}'));
  assert.ok(isJson(" [1] "));
  assert.ok(!isJson("{a:1}"));
  assert.ok(!isJson('"just a string"'));
  assert.ok(!isJson("42"));
  assert.ok(!isJson("{ not json }"));
  assert.equal(formatJson("{oops}"), null);
  assert.equal(minifyJson(""), null);
});

test("trackers are taken out of links and the rest is kept as written", () => {
  assert.deepEqual(cleanUrl("https://example.com/a?utm_source=x&id=7&utm_medium=y&fbclid=abc#top"), {
    url: "https://example.com/a?id=7#top",
    removed: ["utm_source", "utm_medium", "fbclid"],
  });
  assert.deepEqual(cleanUrl("https://shop.example/p?gclid=1&msclkid=2"), { url: "https://shop.example/p", removed: ["gclid", "msclkid"] });
  // Encoded values and odd keys stay exactly as they were.
  assert.equal(cleanUrl("https://example.com/s?q=a%20b&UTM_Campaign=z&x=%2F")?.url, "https://example.com/s?q=a%20b&x=%2F");
  // `si` is a tracker on YouTube and Spotify only.
  assert.equal(cleanUrl("https://youtu.be/abc?si=XYZ&t=10")?.url, "https://youtu.be/abc?t=10");
  assert.equal(cleanUrl("https://open.spotify.com/track/1?si=abc")?.url, "https://open.spotify.com/track/1");
  assert.equal(cleanUrl("https://example.com/?si=keep")?.url, "https://example.com/?si=keep");
  // A clean link comes back as it is.
  assert.deepEqual(cleanUrl("https://example.com/a?id=1"), { url: "https://example.com/a?id=1", removed: [] });
  assert.deepEqual(cleanUrl("https://example.com"), { url: "https://example.com", removed: [] });
});

test("only one web link counts as a link", () => {
  assert.ok(isUrl("  https://example.com/x  "));
  assert.ok(isUrl("http://localhost:3000/a?b=c"));
  assert.ok(!isUrl("see https://example.com"));
  assert.ok(!isUrl("ftp://example.com"));
  assert.ok(!isUrl("example.com"));
  assert.equal(cleanUrl("two https://a.com https://b.com"), null);
});

test("UPPER and lower", () => {
  assert.equal(upper("Hello, World é"), "HELLO, WORLD É");
  assert.equal(lower("Hello, WORLD É"), "hello, world é");
});

test("Title Case keeps small words small and names as written", () => {
  assert.equal(titleCase("the lord of the rings"), "The Lord of the Rings");
  assert.equal(titleCase("a tale of two cities"), "A Tale of Two Cities");
  assert.equal(titleCase("what it is made of"), "What It Is Made Of");
  assert.equal(titleCase("my new iPhone and NASA"), "My New iPhone and NASA");
  assert.equal(titleCase("a well-known story: the end"), "A Well-Known Story: The End");
  assert.equal(titleCase("(hello) world"), "(Hello) World");
  // Shouting is not kept.
  assert.equal(titleCase("THE BEST OF TIMES"), "The Best of Times");
  // Spaces and line breaks stay where they were.
  assert.equal(titleCase("one  two\nthree"), "One  Two\nThree");
});

test("Sentence case starts each sentence with a capital", () => {
  assert.equal(sentenceCase("HELLO THERE. HOW ARE YOU? i AM FINE!"), "Hello there. How are you? I am fine!");
  assert.equal(sentenceCase("this Is A Test. and i'm here"), "This is a test. And I'm here");
  assert.equal(sentenceCase("my iPhone is from NASA"), "My iPhone is from NASA");
  assert.equal(sentenceCase("first line\n\nsecond paragraph"), "First line\n\nSecond paragraph");
  assert.equal(sentenceCase("  \"quoted start.\" then"), '  "Quoted start." Then');
});

test("Tidy spaces trims lines, joins spaces and keeps one blank line", () => {
  assert.equal(trimSpaces("  hello   world  \n\n\n\n  next\tline   "), "hello world\n\nnext line");
  assert.equal(trimSpaces("\n\n  a \n"), "a");
  // Windows line breaks stay Windows line breaks.
  assert.equal(trimSpaces("a  \r\n\r\n\r\n b"), "a\r\n\r\nb");
  assert.equal(trimSpaces(""), "");
});

test("counts words, characters as people see them, and lines", () => {
  assert.deepEqual(count("Hello, world!"), { words: 2, characters: 13, noSpaces: 12, lines: 1 });
  assert.deepEqual(count("one\ntwo three\n"), { words: 3, characters: 14, noSpaces: 11, lines: 2 });
  // An emoji with a skin tone is one character.
  assert.equal(count("hi 👋🏽").characters, 4);
  assert.deepEqual(count(""), { words: 0, characters: 0, noSpaces: 0, lines: 0 });
  assert.equal(countLine(count("one")), "1 word, 3 characters (3 without spaces), 1 line");
});

test("colours are read in every common way", () => {
  assert.deepEqual(parseColour("#ff5a3c"), { r: 255, g: 90, b: 60, a: 1 });
  assert.deepEqual(parseColour("#F53"), { r: 255, g: 85, b: 51, a: 1 });
  assert.deepEqual(parseColour("#ff5a3c80"), { r: 255, g: 90, b: 60, a: 0.502 });
  assert.deepEqual(parseColour("rgb(255, 90, 60)"), { r: 255, g: 90, b: 60, a: 1 });
  assert.deepEqual(parseColour("rgba(255,90,60,0.5)"), { r: 255, g: 90, b: 60, a: 0.5 });
  assert.deepEqual(parseColour("rgb(255 90 60 / 50%)"), { r: 255, g: 90, b: 60, a: 0.5 });
  assert.deepEqual(parseColour("hsl(9, 100%, 62%)"), { r: 255, g: 90, b: 61, a: 1 });
  assert.deepEqual(parseColour("hsl(120deg 100% 25%)"), { r: 0, g: 128, b: 0, a: 1 });
  assert.equal(parseColour("#ff5a3"), null);
  assert.equal(parseColour("red"), null);
  assert.equal(parseColour("rgb(1, 2)"), null);
  assert.equal(parseColour("hsl(9, 100, 62)"), null);
});

test("colours are written the way Make writes them", () => {
  const c = parseColour("#ff5a3c");
  assert.equal(toHex(c), "#ff5a3c");
  assert.equal(toRgb(c), "rgb(255, 90, 60)");
  assert.equal(toHslText(c), "hsl(9, 100%, 62%)");
  assert.equal(toHslText(parseColour("#808080")), "hsl(0, 0%, 50%)");
  const half = parseColour("rgba(255, 90, 60, 0.5)");
  assert.equal(toHex(half), "#ff5a3c80");
  assert.equal(toRgb(half), "rgba(255, 90, 60, 0.5)");
  assert.equal(toHslText(half), "hsla(9, 100%, 62%, 0.5)");
});

test("the helper offers what fits what was copied", () => {
  assert.equal(choices('{"a":1}').kind, "json");
  assert.deepEqual(choices('{"a":1}').list.map((c) => c.id), ["format", "minify"]);
  const link = choices("https://example.com/?utm_source=x");
  assert.equal(link.kind, "url");
  assert.equal(link.list[0].result, "https://example.com/");
  assert.equal(link.list[0].note, "Removed utm_source");
  assert.equal(choices("https://example.com/").list[0].note, "Nothing to remove. This link is clean.");
  const colour = choices("rgb(255, 90, 60)");
  assert.equal(colour.kind, "colour");
  assert.deepEqual(colour.list.map((c) => c.result), ["#ff5a3c", "rgb(255, 90, 60)", "hsl(9, 100%, 62%)"]);
  const text = choices("  hello   there ");
  assert.equal(text.kind, "text");
  assert.equal(text.list.find((c) => c.id === "trim").result, "hello there");
  assert.equal(text.list.find((c) => c.id === "count").result, "2 words, 16 characters (10 without spaces), 1 line");
});
