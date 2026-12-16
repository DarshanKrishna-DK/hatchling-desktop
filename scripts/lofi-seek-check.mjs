// Checks seeking on real audio. Give it a whole track and a render of the same track started
// in the middle (lofi-render.mjs --from S --length L), and it finds where the second one lines
// up inside the first. The answer should be S, to within a millisecond or two.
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
// Leave out the first second (the fade in, and notes that were already ringing in the whole track).
const skip = Math.round(1.0 * rate);
const len = Math.min(part.data.length - skip - rate, Math.round(8 * rate));
const range = Math.round(0.05 * rate); // look 50 ms either way
// The render starts 50 ms into its file (see render.ts); so does the whole track.
const base = Math.round(S * rate) + skip;
let best = { lag: 0, r: -Infinity };
let eb = 0;
for (let i = 0; i < len; i++) eb += part.data[skip + i] ** 2;
for (let lag = -range; lag <= range; lag++) {
  let dot = 0;
  let ea = 0;
  for (let i = 0; i < len; i += 2) {
    const a = whole.data[base + lag + i] ?? 0;
    dot += a * part.data[skip + i];
    ea += a * a;
  }
  const r = dot / Math.sqrt((ea * 2 || 1) * (eb || 1));
  if (r > best.r) best = { lag, r };
}
const ms = (best.lag / rate) * 1000;
console.log(`best match ${ms.toFixed(3)} ms from where it should be, likeness ${best.r.toFixed(3)}`);
process.exit(Math.abs(ms) <= 2 && best.r > 0.5 ? 0 : 1);
