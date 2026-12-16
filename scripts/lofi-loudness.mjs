// Measures rendered tracks with ffmpeg (EBU R 128) and writes the loudness trims.
//
//   node scripts/lofi-render.mjs --out <folder>                       (render first)
//   node --import ./tests/ts-hooks.mjs scripts/lofi-loudness.mjs --dir <folder> [--write] [--json file]
//
// For each <track id>.wav in the folder it prints the integrated loudness (LUFS), the loudness
// range, the true peak, and how much of the sound sits above 6 kHz. With --write it puts new
// trims in src/lofi/gains.ts so every track lands on its mood's loudness (see MOOD_SPECS).
// The limiter gives a little less than it is asked for, so render and run it again once or
// twice until the trims stop moving.
import { spawnSync } from "node:child_process";
import { existsSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { MOOD_SPECS, TRACKS } from "../src/lofi/tracks.ts";

const args = process.argv.slice(2);
const flag = (name, fallback = null) => {
  const i = args.indexOf(`--${name}`);
  return i < 0 ? fallback : (args[i + 1] ?? true);
};
const dir = flag("dir");
if (!dir) {
  console.error("Give --dir <folder with the rendered WAV files>.");
  process.exit(1);
}

/** Run ffmpeg and return what it wrote to stderr (where its measurements go). */
function measure(file, filter) {
  const r = spawnSync("ffmpeg", ["-hide_banner", "-nostats", "-i", file, "-af", filter, "-f", "null", "-"], { encoding: "utf8", maxBuffer: 1 << 28 });
  return r.stderr ?? "";
}

export function loudnessOf(file) {
  const text = measure(file, "ebur128=peak=true:framelog=quiet");
  const tail = text.slice(text.lastIndexOf("Summary:"));
  const num = (re) => Number((re.exec(tail) ?? [])[1]);
  const lufs = num(/I:\s+(-?[\d.]+) LUFS/);
  const lra = num(/LRA:\s+(-?[\d.]+) LU/);
  const peak = num(/Peak:\s+(-?[\d.]+) dBFS/);
  // How much sits above 6 kHz, against the whole: a check for harsh highs.
  const rms = (filter) => {
    const out = measure(file, `${filter}astats=measure_perchannel=none:measure_overall=RMS_level`);
    return Number((/RMS level dB:\s+(-?[\d.]+)/.exec(out) ?? [])[1]);
  };
  const all = rms("");
  const high = rms("highpass=f=6000,highpass=f=6000,");
  const low = rms("lowpass=f=120,lowpass=f=120,");
  return { lufs, lra, peak, highs: +(high - all).toFixed(1), lows: +(low - all).toFixed(1) };
}

const rows = [];
const gains = {};
for (const t of TRACKS) {
  gains[t.id] = t.gain;
  const file = join(dir, `${t.id}.wav`);
  if (!existsSync(file)) continue;
  const m = loudnessOf(file);
  const target = MOOD_SPECS[t.mood].loudness;
  const next = Math.max(-14, Math.min(10, Math.round((t.gain + (target - m.lufs)) * 10) / 10));
  rows.push({ id: t.id, mood: t.mood, ...m, target, gain: t.gain, next });
  gains[t.id] = next;
  console.log(`${t.mood.padEnd(11)} ${t.id.padEnd(22)} ${m.lufs.toFixed(1).padStart(6)} LUFS  LRA ${m.lra.toFixed(1).padStart(4)}  peak ${m.peak.toFixed(1).padStart(5)} dBFS  highs ${String(m.highs).padStart(5)} dB  lows ${String(m.lows).padStart(5)} dB  trim ${t.gain.toFixed(1).padStart(5)} -> ${next.toFixed(1).padStart(5)}`);
}
if (flag("json")) writeFileSync(flag("json"), JSON.stringify(rows, null, 1));
if (args.includes("--write")) {
  const body = TRACKS.map((t) => `  ${JSON.stringify(t.id)}: ${gains[t.id]},`).join("\n");
  writeFileSync(
    new URL("../src/lofi/gains.ts", import.meta.url),
    `/**\n * Loudness trims in decibels, one per track, so every track lands on its mood's loudness.\n * Written by \`node scripts/lofi-loudness.mjs\` from offline renders; do not edit by hand.\n */\nexport const GAINS: Record<string, number> = {\n${body}\n};\n`,
  );
  console.log(`Wrote ${rows.length} measured trims to src/lofi/gains.ts.`);
}
