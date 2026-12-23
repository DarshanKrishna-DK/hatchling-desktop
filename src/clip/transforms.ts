/**
 * Clipboard helper: the smart actions, as plain functions of the copied text. Nothing here
 * touches the clipboard, the page or the network, so every one is tested on its own
 * (tests/clip.test.mjs).
 */

// ---------- JSON ----------

/** The text without a byte order mark or the blank space around it. */
function bare(text: string): string {
  return text.replace(/^﻿/, "").trim();
}

/** Whether `text` is a JSON object or list (the kinds worth tidying). */
export function isJson(text: string): boolean {
  const t = bare(text);
  if (!(t.startsWith("{") && t.endsWith("}")) && !(t.startsWith("[") && t.endsWith("]"))) return false;
  try {
    JSON.parse(t);
    return true;
  } catch {
    return false;
  }
}

/**
 * Lay JSON out again, keeping every key in its order and every number exactly as written
 * (JSON.parse and stringify would round big numbers and rewrite 1.50 as 1.5).
 * `indent` 0 gives it on one line with no spaces. Not JSON: null.
 */
function relayJson(text: string, indent: number): string | null {
  const t = bare(text);
  try {
    JSON.parse(t);
  } catch {
    return null;
  }
  const pad = (depth: number) => (indent ? "\n" + " ".repeat(indent * depth) : "");
  let out = "";
  let depth = 0;
  let i = 0;
  while (i < t.length) {
    const c = t[i];
    if (c === '"') {
      // A string, copied as it is, escapes and all.
      let j = i + 1;
      while (j < t.length && t[j] !== '"') j += t[j] === "\\" ? 2 : 1;
      out += t.slice(i, j + 1);
      i = j + 1;
      continue;
    }
    if (c === " " || c === "\t" || c === "\n" || c === "\r") {
      i++;
      continue;
    }
    if (c === "{" || c === "[") {
      // An empty object or list stays on one line.
      let j = i + 1;
      while (j < t.length && " \t\n\r".includes(t[j])) j++;
      if (t[j] === (c === "{" ? "}" : "]")) {
        out += c + t[j];
        i = j + 1;
        continue;
      }
      depth++;
      out += c + pad(depth);
    } else if (c === "}" || c === "]") {
      depth--;
      out += pad(depth) + c;
    } else if (c === ",") {
      out += "," + pad(depth);
    } else if (c === ":") {
      out += indent ? ": " : ":";
    } else {
      out += c;
    }
    i++;
  }
  return out;
}

export function formatJson(text: string, indent = 2): string | null {
  return relayJson(text, indent);
}

export function minifyJson(text: string): string | null {
  return relayJson(text, 0);
}

// ---------- Links ----------

/** Query parameters that only say where a click came from. */
const TRACKING = new Set([
  "fbclid",
  "gclid",
  "gclsrc",
  "dclid",
  "gbraid",
  "wbraid",
  "msclkid",
  "mc_cid",
  "mc_eid",
  "igshid",
  "igsh",
  "yclid",
  "_hsenc",
  "_hsmi",
  "mkt_tok",
  "twclid",
  "ttclid",
  "li_fat_id",
  "srsltid",
  "_ga",
  "_gl",
  "oly_anon_id",
  "oly_enc_id",
  "vero_id",
  "vero_conv",
  "rb_clickid",
  "s_cid",
  "ef_id",
  "wickedid",
  "epik",
  "sc_cid",
  "sccid",
]);

/** Sites where `si` is a share tracker, not part of the link. */
const SI_HOSTS = ["youtube.com", "youtu.be", "spotify.com"];

function isTracking(key: string, host: string): boolean {
  const k = key.toLowerCase();
  if (k.startsWith("utm_") || TRACKING.has(k)) return true;
  if (k === "si" && SI_HOSTS.some((h) => host === h || host.endsWith(`.${h}`))) return true;
  return false;
}

function decodeKey(raw: string): string {
  const key = raw.split("=")[0].replace(/\+/g, " ");
  try {
    return decodeURIComponent(key);
  } catch {
    return key;
  }
}

/** Whether `text` is one web link and nothing else. */
export function isUrl(text: string): boolean {
  const t = text.trim();
  if (!/^https?:\/\/\S+$/i.test(t)) return false;
  try {
    new URL(t);
    return true;
  } catch {
    return false;
  }
}

/**
 * The link without its trackers (utm_ and the click ids of the big ad networks). Everything
 * else is kept exactly as written, in its order. `removed` names what was taken out.
 */
export function cleanUrl(text: string): { url: string; removed: string[] } | null {
  const t = text.trim();
  if (!isUrl(t)) return null;
  const host = new URL(t).hostname.toLowerCase();
  const hashAt = t.indexOf("#");
  const beforeHash = hashAt === -1 ? t : t.slice(0, hashAt);
  const hash = hashAt === -1 ? "" : t.slice(hashAt);
  const q = beforeHash.indexOf("?");
  if (q === -1) return { url: t, removed: [] };
  const base = beforeHash.slice(0, q);
  const removed: string[] = [];
  const kept = beforeHash
    .slice(q + 1)
    .split("&")
    .filter((part) => {
      if (!part) return false;
      const key = decodeKey(part);
      if (!isTracking(key, host)) return true;
      if (!removed.includes(key)) removed.push(key);
      return false;
    });
  if (!removed.length) return { url: t, removed };
  return { url: base + (kept.length ? `?${kept.join("&")}` : "") + hash, removed };
}

// ---------- Words ----------

/** Words that stay small in a title, unless they come first or last. */
const SMALL = new Set(["a", "an", "the", "and", "but", "or", "nor", "for", "so", "yet", "as", "at", "by", "in", "of", "off", "on", "per", "to", "up", "via", "vs", "vs.", "with", "from", "into", "onto", "over"]);

const LETTER = /\p{L}/u;

/** Mostly capitals: the text is shouting, so no word in it is kept as written. */
function shouting(text: string): boolean {
  let up = 0;
  let low = 0;
  for (const ch of text) {
    if (ch !== ch.toLowerCase()) up++;
    else if (ch !== ch.toUpperCase()) low++;
  }
  return up > low;
}

/** A word with a capital after its first letter (NASA, iPhone, McDonald) is kept as written. */
function keepsCase(word: string): boolean {
  const letters = [...word].filter((ch) => LETTER.test(ch));
  return letters.slice(1).some((ch) => ch !== ch.toLowerCase());
}

/** The first letter of `word` as a capital (after any opening marks, like a bracket). */
function capital(word: string): string {
  return word.replace(LETTER, (ch) => ch.toUpperCase());
}

export function upper(text: string): string {
  return text.toUpperCase();
}

export function lower(text: string): string {
  return text.toLowerCase();
}

/** Title Case: every word starts with a capital, except small words in the middle. */
export function titleCase(text: string): string {
  const loud = shouting(text);
  const parts = text.split(/(\s+)/);
  const words = parts.map((p, i) => (i % 2 === 0 && p ? i : -1)).filter((i) => i >= 0);
  const first = words[0];
  const last = words[words.length - 1];
  let afterBreak = true;
  for (const i of words) {
    const word = parts[i];
    const core = word.toLowerCase().replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}.]+$/gu, "");
    let next: string;
    if (!loud && keepsCase(word)) next = word;
    else if (i !== first && i !== last && !afterBreak && SMALL.has(core)) next = word.toLowerCase();
    // Each part of a joined word: Well-Known, Long-Term.
    else next = word.toLowerCase().split("-").map(capital).join("-");
    parts[i] = next;
    // A new part of the title starts after a colon or a full stop.
    afterBreak = /[:.!?]["')\]]*$/.test(word);
  }
  return parts.join("");
}

/** Sentence case: a capital at the start of each sentence (and for "I"), the rest small. */
export function sentenceCase(text: string): string {
  const loud = shouting(text);
  const parts = text.split(/(\s+)/);
  let start = true;
  for (let i = 0; i < parts.length; i += 2) {
    const word = parts[i];
    if (!word) continue;
    let next = !loud && keepsCase(word) ? word : word.toLowerCase();
    if (/^i(['’](m|d|ll|ve))?[^\p{L}]*$/iu.test(next)) next = capital(next);
    if (start && LETTER.test(next)) next = capital(next);
    parts[i] = next;
    if (LETTER.test(word) || /\p{N}/u.test(word)) start = false;
    if (/[.!?]["')\]]*$/.test(word)) start = true;
    // A blank line starts a new paragraph.
    if (i + 1 < parts.length && /\n\s*\n/.test(parts[i + 1])) start = true;
  }
  return parts.join("");
}

/** Tidy spaces: none at the ends of lines, one between words, at most one blank line in a row. */
export function trimSpaces(text: string): string {
  const crlf = text.includes("\r\n");
  const lines = text
    .replace(/\r\n?/g, "\n")
    .split("\n")
    .map((line) => line.replace(/[ \t   -   　]+/g, " ").trim());
  const out: string[] = [];
  for (const line of lines) {
    if (!line && (!out.length || !out[out.length - 1])) continue;
    out.push(line);
  }
  while (out.length && !out[out.length - 1]) out.pop();
  return out.join(crlf ? "\r\n" : "\n");
}

export interface Counts {
  words: number;
  characters: number;
  noSpaces: number;
  lines: number;
}

/** Words, characters (as a person counts them, so an emoji is one) and lines. */
export function count(text: string): Counts {
  const Seg = (Intl as unknown as { Segmenter?: new (l?: string, o?: { granularity: string }) => { segment(t: string): Iterable<{ segment: string; isWordLike?: boolean }> } }).Segmenter;
  let words = 0;
  let characters = 0;
  let noSpaces = 0;
  if (Seg) {
    for (const s of new Seg(undefined, { granularity: "word" }).segment(text)) if (s.isWordLike) words++;
    for (const g of new Seg(undefined, { granularity: "grapheme" }).segment(text)) {
      characters++;
      if (!/^\s+$/u.test(g.segment)) noSpaces++;
    }
  } else {
    words = (text.match(/[\p{L}\p{N}]+(?:['’-][\p{L}\p{N}]+)*/gu) ?? []).length;
    characters = [...text].length;
    noSpaces = [...text.replace(/\s+/gu, "")].length;
  }
  const lines = text.length ? text.replace(/\r\n?/g, "\n").replace(/\n$/, "").split("\n").length : 0;
  return { words, characters, noSpaces, lines };
}

/** "1 word", "2 words". */
export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;
}

export function countLine(c: Counts): string {
  return `${plural(c.words, "word")}, ${plural(c.characters, "character")} (${c.noSpaces.toLocaleString("en-US")} without spaces), ${plural(c.lines, "line")}`;
}

// ---------- Colours ----------

export interface Rgba {
  r: number;
  g: number;
  b: number;
  /** 0 to 1. */
  a: number;
}

const NUM = String.raw`[+-]?(?:\d+\.?\d*|\.\d+)`;

function channel(raw: string, max: number): number | null {
  const pct = raw.endsWith("%");
  const v = Number(pct ? raw.slice(0, -1) : raw);
  if (!Number.isFinite(v)) return null;
  return Math.min(max, Math.max(0, pct ? (v / 100) * max : v));
}

function alphaOf(raw: string | undefined): number | null {
  if (raw === undefined) return 1;
  return channel(raw, 1);
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  const hue = ((h % 360) + 360) % 360;
  const c = (1 - Math.abs(2 * l - 1)) * s;
  const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
  const m = l - c / 2;
  const [r, g, b] = hue < 60 ? [c, x, 0] : hue < 120 ? [x, c, 0] : hue < 180 ? [0, c, x] : hue < 240 ? [0, x, c] : hue < 300 ? [x, 0, c] : [c, 0, x];
  return [Math.round((r + m) * 255), Math.round((g + m) * 255), Math.round((b + m) * 255)];
}

/** A colour written as #hex, rgb() or hsl() (old comma or new space style). Anything else: null. */
export function parseColour(text: string): Rgba | null {
  const t = text.trim().toLowerCase();
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})$/.exec(t);
  if (hex) {
    let d = hex[1];
    if (d.length <= 4) d = [...d].map((c) => c + c).join("");
    const n = (k: number) => parseInt(d.slice(k, k + 2), 16);
    return { r: n(0), g: n(2), b: n(4), a: d.length === 8 ? Math.round((n(6) / 255) * 1000) / 1000 : 1 };
  }
  const fn = new RegExp(String.raw`^(rgba?|hsla?)\(\s*(${NUM}(?:deg|%)?)\s*(?:,\s*|\s+)(${NUM}%?)\s*(?:,\s*|\s+)(${NUM}%?)\s*(?:(?:,|\/)\s*(${NUM}%?)\s*)?\)$`).exec(t);
  if (!fn) return null;
  const [, kind, p1, p2, p3, p4] = fn;
  const a = alphaOf(p4);
  if (a === null) return null;
  if (kind.startsWith("rgb")) {
    const [r, g, b] = [p1, p2, p3].map((p) => channel(p, 255));
    if (r === null || g === null || b === null || p1.endsWith("deg")) return null;
    return { r: Math.round(r), g: Math.round(g), b: Math.round(b), a };
  }
  if (p1.endsWith("%") || !p2.endsWith("%") || !p3.endsWith("%")) return null;
  const h = Number(p1.replace(/deg$/, ""));
  const s = channel(p2, 1);
  const l = channel(p3, 1);
  if (!Number.isFinite(h) || s === null || l === null) return null;
  const [r, g, b] = hslToRgb(h, s, l);
  return { r, g, b, a };
}

/** Hue, saturation and lightness, rounded the way Make's colour card rounds them. */
export function toHsl({ r, g, b }: Rgba): [number, number, number] {
  const [R, G, B] = [r / 255, g / 255, b / 255];
  const max = Math.max(R, G, B);
  const min = Math.min(R, G, B);
  const l = (max + min) / 2;
  const d = max - min;
  if (d < 1e-6) return [0, 0, Math.round(l * 100)];
  const s = d / (1 - Math.abs(2 * l - 1));
  const h = (max === R ? (((G - B) / d) % 6 + 6) % 6 : max === G ? (B - R) / d + 2 : (R - G) / d + 4) * 60;
  return [Math.round(h) % 360, Math.round(s * 100), Math.round(l * 100)];
}

const hex2 = (n: number) => n.toString(16).padStart(2, "0");
const alphaText = (a: number) => String(Math.round(a * 100) / 100);

export function toHex(c: Rgba): string {
  return `#${hex2(c.r)}${hex2(c.g)}${hex2(c.b)}${c.a < 1 ? hex2(Math.round(c.a * 255)) : ""}`;
}

export function toRgb(c: Rgba): string {
  return c.a < 1 ? `rgba(${c.r}, ${c.g}, ${c.b}, ${alphaText(c.a)})` : `rgb(${c.r}, ${c.g}, ${c.b})`;
}

export function toHslText(c: Rgba): string {
  const [h, s, l] = toHsl(c);
  return c.a < 1 ? `hsla(${h}, ${s}%, ${l}%, ${alphaText(c.a)})` : `hsl(${h}, ${s}%, ${l}%)`;
}

// ---------- What to offer ----------

export interface Choice {
  id: string;
  /** The chip's name. */
  label: string;
  /** What Copy result puts on the clipboard. */
  result: string;
  /** A short line under the result (what changed). */
  note?: string;
  /** Shown as a colour swatch. */
  swatch?: string;
  /** Monospace (code, links, colours) rather than plain text. */
  mono?: boolean;
}

/** A preview always starts with the exact text, even for links and formatted data. */
export function previewChoices(text: string, limit: number) {
  const offer = choices(text);
  const original: Choice = {
    id: "original", label: "Original", result: text,
    note: text.length > limit ? "Preview only. Copies full text." : "Unchanged",
  };
  return { ...offer, list: [original, ...offer.list] };
}

/** What the copied text looks like, and what can be done with it, most useful first. */
export function choices(text: string): { kind: "json" | "url" | "colour" | "text"; title: string; list: Choice[] } {
  if (isJson(text)) {
    const pretty = formatJson(text) ?? text;
    const small = minifyJson(text) ?? text;
    return {
      kind: "json",
      title: "JSON",
      list: [
        { id: "format", label: "Format", result: pretty, note: plural(pretty.split("\n").length, "line"), mono: true },
        { id: "minify", label: "Minify", result: small, note: `${plural(small.length, "character")}, from ${bare(text).length.toLocaleString("en-US")}`, mono: true },
      ],
    };
  }
  const link = cleanUrl(text);
  if (link) {
    const note = link.removed.length ? `Removed ${link.removed.join(", ")}` : "Nothing to remove. This link is clean.";
    return { kind: "url", title: "Link", list: [{ id: "clean", label: "Clean link", result: link.url, note, mono: true }] };
  }
  const colour = parseColour(text);
  if (colour) {
    const swatch = toHex(colour);
    return {
      kind: "colour",
      title: "Colour",
      list: [
        { id: "hex", label: "HEX", result: toHex(colour), swatch, mono: true },
        { id: "rgb", label: "RGB", result: toRgb(colour), swatch, mono: true },
        { id: "hsl", label: "HSL", result: toHslText(colour), swatch, mono: true },
      ],
    };
  }
  const c = count(text);
  return {
    kind: "text",
    title: "Text",
    list: [
      { id: "trim", label: "Tidy spaces", result: trimSpaces(text) },
      { id: "sentence", label: "Sentence case", result: sentenceCase(text) },
      { id: "title", label: "Title Case", result: titleCase(text) },
      { id: "upper", label: "UPPER", result: upper(text) },
      { id: "lower", label: "lower", result: lower(text) },
      { id: "count", label: "Count", result: countLine(c), note: "Words and characters" },
    ],
  };
}
