// Checks seeking on real audio. Give it a whole track and a render of the same track started
// in the middle (lofi-render.mjs --from S --length L), and it finds where the second one lines
// up inside the first. The answer should be S, to within a millisecond or two.
//
// It lines up the moments where notes start (how fast the loudness rises), not the wave itself:
// a note that was already sounding at S starts again in the second render, the chorus and the
// tape are at another point of their slow swing, and each drum hit takes another slice of
// noise, so the two waves are not the same wave even when every note is in the right place.
// For the cleanest reading render both with --raw --ambience none --patch '{"wobble":0}'.
//
//   node scripts/lofi-seek-check.mjs <whole.wav> <part.wav> <S>
import { readFileSync } from "node:fs";

const [wholeFile, partFile, at] = process.argv.slice(2);
if (!wholeFile || !partFile || at === undefined) {
  console.error("Usage: node scripts/lofi-seek-check.mjs <whole.wav> <part.wav> <seconds>");
  process.exit(1);
}

/** Read a 16 bit WAV as mono floats. */
function readWav(file) {
  const b = readFileSync(file);
  let p = 12;
  let rate = 44100;
  let channels = 2;
  while (p < b.length - 8) {
    const id = b.toString("ascii", p, p + 4);
    const size = b.readUInt32LE(p + 4);
    if (id === "fmt ") {
      channels = b.readUInt16LE(p + 10);
      rate = b.readUInt32LE(p + 12);
    } else if (id === "data") {
      const n = Math.floor(size / 2 / channels);
      const out = new Float32Array(n);
      for (let i = 0; i < n; i++) {
        let s = 0;
        for (let c = 0; c < channels; c++) s += b.readInt16LE(p + 8 + (i * channels + c) * 2);
        out[i] = s / channels / 32768;
      }
      return { rate, data: out };
    }
    p += 8 + size + (size % 2);
  }
  throw new Error(`${file} has no audio data.`);
}

const whole = readWav(wholeFile);
const part = readWav(partFile);
const rate = whole.rate;
const S = Number(at);
const HOP = 8; // samples per step: 0.18 ms at 44.1 kHz

/** How fast the loudness rises, step by step: high where a note starts, zero elsewhere. */
function onsets(x, from, steps) {
  const env = new Float64Array(steps);
  for (let i = 0; i < steps; i++) {
    let e = 0;
    for (let j = 0; j < HOP; j++) e += (x[from + i * HOP + j] ?? 0) ** 2;
    env[i] = e;
  }
  // Smooth over 25 ms (longer than one swing of the lowest bass note, or the bass itself would
  // look like a row of note starts), then keep only the rise against 25 ms earlier.
  const w = Math.round((0.025 * rate) / HOP);
  const back = Math.round((0.025 * rate) / HOP);
  const smooth = new Float64Array(steps);
  let run = 0;
  for (let i = 0; i < steps; i++) {
    run += env[i] - (i >= w ? env[i - w] : 0);
    smooth[i] = Math.sqrt(run / w);
  }
  const out = new Float64Array(steps);
  for (let i = back; i < steps; i++) out[i] = Math.max(0, smooth[i] - smooth[i - back]);
  return out;
}

// Leave out the first second (the fade in, and notes that were already ringing in the whole track).
const skip = Math.round(1.0 * rate);
const seconds = Math.min((part.data.length - skip) / rate - 1, 12);
const steps = Math.floor((seconds * rate) / HOP);
const range = Math.round((0.05 * rate) / HOP); // look 50 ms either way
// Both files start 50 ms before the place they are named for (see render.ts).
const base = Math.round(S * rate) + skip;
const b = onsets(part.data, skip, steps);
const a = onsets(whole.data, base - range * HOP, steps + 2 * range);
let eb = 0;
for (let i = 0; i < steps; i++) eb += b[i] * b[i];
let best = { lag: 0, r: -Infinity };
for (let lag = -range; lag <= range; lag++) {
  let dot = 0;
  let ea = 0;
  for (let i = 0; i < steps; i++) {
    const v = a[i + lag + range];
    dot += v * b[i];
    ea += v * v;
  }
  const r = dot / Math.sqrt((ea || 1) * (eb || 1));
  if (r > best.r) best = { lag, r };
}
const ms = ((best.lag * HOP) / rate) * 1000;
console.log(`note starts line up ${ms.toFixed(2)} ms from where they should, likeness ${best.r.toFixed(2)} (1 is a perfect match)`);
process.exit(Math.abs(ms) <= 2 && best.r > 0.6 ? 0 : 1);
