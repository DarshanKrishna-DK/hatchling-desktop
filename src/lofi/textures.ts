/**
 * Noise beds made once per audio context, then looped: vinyl crackle, rain on a window and a
 * distant cafe. Each is written into a buffer from a seed (plain arithmetic, done once), so
 * nothing is downloaded and nothing runs per sample while the music plays.
 */
import { Rand } from "./rng";

/** Fade the tail of a loop into its head so the seam cannot be heard. */
function seal(data: Float32Array, overlap: number): Float32Array {
  const len = data.length - overlap;
  const out = new Float32Array(len);
  out.set(data.subarray(0, len));
  for (let i = 0; i < overlap; i++) {
    const k = i / overlap;
    // Equal power: the tail (which leads into the head) fades out as the head fades in.
    out[i] = data[i] * Math.sin((k * Math.PI) / 2) + data[len + i] * Math.cos((k * Math.PI) / 2);
  }
  return out;
}

function toBuffer(ctx: BaseAudioContext, channels: Float32Array[], rate: number): AudioBuffer {
  const buf = ctx.createBuffer(channels.length, channels[0].length, rate);
  channels.forEach((c, i) => buf.getChannelData(i).set(c));
  return buf;
}

/** Two seconds of white noise, for drums and breath. */
export function makeNoise(ctx: BaseAudioContext, seed: number): AudioBuffer {
  const r = new Rand(seed);
  const len = Math.floor(ctx.sampleRate * 2);
  const d = new Float32Array(len);
  for (let i = 0; i < len; i++) d[i] = r.next() * 2 - 1;
  return toBuffer(ctx, [d], ctx.sampleRate);
}

/** A dark, short room: decaying noise that loses its top as it fades. */
export function makeRoom(ctx: BaseAudioContext, seed: number, seconds = 1.7): AudioBuffer {
  const r = new Rand(seed);
  const rate = ctx.sampleRate;
  const len = Math.floor(rate * seconds);
  const pre = Math.floor(rate * 0.012);
  const channels: Float32Array[] = [];
  for (let ch = 0; ch < 2; ch++) {
    const d = new Float32Array(len);
    let lp = 0;
    for (let i = pre; i < len; i++) {
      const k = (i - pre) / (len - pre);
      const decay = Math.pow(10, -3 * k); // 60 dB over the length
      const a = 0.55 - 0.45 * k; // the filter closes as the tail fades
      lp += a * (r.next() * 2 - 1 - lp);
      d[i] = lp * decay * (k < 0.004 ? k / 0.004 : 1);
    }
    channels.push(d);
  }
  return toBuffer(ctx, channels, rate);
}

/** Vinyl surface: fine crackle, the odd pop, and a breath of hiss. */
export function makeVinyl(ctx: BaseAudioContext, seed: number): AudioBuffer {
  const r = new Rand(seed);
  const rate = 32000;
  const seconds = 9;
  const overlap = Math.floor(rate * 0.5);
  const len = rate * seconds + overlap;
  const channels: Float32Array[] = [];
  for (let ch = 0; ch < 2; ch++) {
    const d = new Float32Array(len);
    let lp = 0;
    for (let i = 0; i < len; i++) {
      lp += 0.35 * (r.next() * 2 - 1 - lp);
      d[i] = lp * 0.035;
    }
    // Crackle: many tiny ticks, a few larger ones.
    const ticks = Math.floor(seconds * 26);
    for (let n = 0; n < ticks; n++) {
      const at = Math.floor(r.next() * (len - 400));
      const amp = 0.05 + Math.pow(r.next(), 5) * 0.55;
      const span = Math.floor(rate * (0.0003 + r.next() * 0.0012));
      for (let k = 0; k < span * 4; k++) d[at + k] += amp * (r.next() * 2 - 1) * Math.exp(-k / span);
    }
    // Pops: short, round thumps.
    const pops = Math.floor(seconds * 0.6);
    for (let n = 0; n < pops; n++) {
      const at = Math.floor(r.next() * (len - 2000));
      const amp = 0.25 + r.next() * 0.3;
      const hz = 260 + r.next() * 700;
      const span = rate * 0.0025;
      for (let k = 0; k < span * 5; k++) d[at + k] += amp * Math.sin((2 * Math.PI * hz * k) / rate) * Math.exp(-k / span);
    }
    channels.push(seal(d, overlap));
  }
  return toBuffer(ctx, channels, rate);
}

/** Rain: a soft wash with a patter of drops on glass. */
export function makeRain(ctx: BaseAudioContext, seed: number): AudioBuffer {
  const r = new Rand(seed);
  const rate = 24000;
  const seconds = 14;
  const overlap = rate;
  const len = rate * seconds + overlap;
  const channels: Float32Array[] = [];
  for (let ch = 0; ch < 2; ch++) {
    const d = new Float32Array(len);
    // The wash: noise with the lows and the very top taken off, swelling slowly.
    let lp = 0;
    let hp = 0;
    const p1 = r.next() * 6.28;
    const p2 = r.next() * 6.28;
    for (let i = 0; i < len; i++) {
      const w = r.next() * 2 - 1;
      lp += 0.42 * (w - lp);
      hp += 0.03 * (lp - hp);
      const t = i / rate;
      const swell = 0.8 + 0.12 * Math.sin(t * 0.61 + p1) + 0.08 * Math.sin(t * 1.37 + p2);
      d[i] = (lp - hp) * 0.2 * swell;
    }
    // Patter: thousands of tiny ticks.
    const ticks = Math.floor(seconds * 140);
    for (let n = 0; n < ticks; n++) {
      const at = Math.floor(r.next() * (len - 600));
      const amp = 0.02 + Math.pow(r.next(), 3) * 0.16;
      const hz = 2200 + r.next() * 5200;
      const span = rate * (0.0006 + r.next() * 0.0016);
      for (let k = 0; k < span * 5; k++) d[at + k] += amp * Math.sin((2 * Math.PI * hz * k) / rate) * Math.exp(-k / span);
    }
    // Heavier drops on the sill.
    const drops = Math.floor(seconds * 5);
    for (let n = 0; n < drops; n++) {
      const at = Math.floor(r.next() * (len - 2000));
      const amp = 0.05 + r.next() * 0.09;
      const hz = 500 + r.next() * 900;
      const span = rate * (0.004 + r.next() * 0.006);
      for (let k = 0; k < span * 5; k++) {
        const f = hz * (1 + 0.5 * Math.exp(-k / (span * 0.5)));
        d[at + k] += amp * Math.sin((2 * Math.PI * f * k) / rate) * Math.exp(-k / span);
      }
    }
    channels.push(seal(d, overlap));
  }
  return toBuffer(ctx, channels, rate);
}

/** A cafe heard from a corner table: a murmur of voices, cups now and then. */
export function makeCafe(ctx: BaseAudioContext, seed: number): AudioBuffer {
  const r = new Rand(seed);
  const rate = 22050;
  const seconds = 16;
  const overlap = Math.floor(rate * 1.5);
  const len = rate * seconds + overlap;
  const left = new Float32Array(len);
  const right = new Float32Array(len);
  // Room tone.
  let brown = 0;
  for (let i = 0; i < len; i++) {
    brown += 0.02 * (r.next() * 2 - 1 - brown);
    left[i] = brown * 0.25;
    right[i] = brown * 0.25;
  }
  // Talkers: noise shaped by two moving resonances, in syllables, with pauses.
  const talkers = 9;
  for (let v = 0; v < talkers; v++) {
    const pan = r.next();
    const gl = Math.cos((pan * Math.PI) / 2);
    const gr = Math.sin((pan * Math.PI) / 2);
    const level = 0.5 + r.next() * 0.5;
    const pitch = 0.8 + r.next() * 0.5;
    let i = Math.floor(r.next() * rate);
    // Two resonators (state variable filters).
    let l1 = 0, b1 = 0, l2 = 0, b2 = 0;
    while (i < len) {
      if (r.chance(0.16)) {
        i += Math.floor(rate * (0.4 + r.next() * 1.6)); // a pause between phrases
        continue;
      }
      const span = Math.floor(rate * (0.11 + r.next() * 0.2));
      const f1 = (350 + r.next() * 450) * pitch;
      const f2 = (1000 + r.next() * 1100) * pitch;
      const c1 = 2 * Math.sin((Math.PI * f1) / rate);
      const c2 = 2 * Math.sin((Math.PI * f2) / rate);
      const amp = level * (0.5 + r.next() * 0.5);
      const end = Math.min(len, i + span);
      for (let k = i; k < end; k++) {
        const ph = (k - i) / span;
        const env = Math.sin(Math.PI * ph) ** 1.5 * amp;
        const w = r.next() * 2 - 1;
        const h1 = w - l1 - 0.12 * b1;
        b1 += c1 * h1;
        l1 += c1 * b1;
        const h2 = w - l2 - 0.1 * b2;
        b2 += c2 * h2;
        l2 += c2 * b2;
        const s = (b1 * 0.05 + b2 * 0.018) * env;
        left[k] += s * gl;
        right[k] += s * gr;
      }
      i = end + Math.floor(rate * r.next() * 0.05);
    }
  }
  // Distance: roll the top off the murmur.
  for (const d of [left, right]) {
    let lp = 0;
    for (let i = 0; i < len; i++) {
      lp += 0.3 * (d[i] - lp);
      d[i] = lp;
    }
  }
  // Cups and spoons.
  const clinks = Math.floor(seconds * 0.3);
  for (let n = 0; n < clinks; n++) {
    const at = Math.floor(r.next() * (len - rate));
    const amp = 0.012 + r.next() * 0.02;
    const hz = 2300 + r.next() * 2400;
    const span = rate * (0.03 + r.next() * 0.06);
    const pan = r.next();
    const taps = r.chance(0.4) ? 2 : 1;
    for (let tap = 0; tap < taps; tap++) {
      const start = at + Math.floor(tap * rate * (0.09 + r.next() * 0.06));
      for (let k = 0; k < span * 5 && start + k < len; k++) {
        const s = amp * (Math.sin((2 * Math.PI * hz * k) / rate) + 0.5 * Math.sin((2 * Math.PI * hz * 1.47 * k) / rate)) * Math.exp(-k / span);
        left[start + k] += s * (1 - pan);
        right[start + k] += s * pan;
      }
    }
  }
  return toBuffer(ctx, [seal(left, overlap), seal(right, overlap)], rate);
}
