/**
 * Renders a track to audio without playing it (OfflineAudioContext), for "Save as audio file".
 * It uses the same composer, instruments and mix as live playback.
 */
import { compose, type Song } from "./compose";
import { Performance, type PerformOptions } from "./perform";
import { Master } from "./synth";
import { timelineOf } from "./timeline";
import type { TrackRecipe } from "./tracks";

export interface Rendered {
  channels: [Float32Array, Float32Array];
  sampleRate: number;
  seconds: number;
}

const RATE = 44100;
/** Notes are scheduled this many seconds at a time while rendering. */
const CHUNK = 2;

export function renderTrack(recipe: TrackRecipe, opts: PerformOptions, onProgress?: (fraction: number) => void): Promise<Rendered> {
  return renderSong(compose(recipe, { voiceCentre: opts.voice.centre }), opts, onProgress);
}

/**
 * `from` renders from that many seconds into the track (as a seek does), and `length` stops
 * after that many seconds; both are for the tests and the tuning bench.
 */
export async function renderSong(
  song: Song,
  opts: PerformOptions,
  onProgress?: (fraction: number) => void,
  chunk = CHUNK,
  raw = false,
  from = 0,
  length = Infinity,
): Promise<Rendered> {
  const seconds = Math.min(length, timelineOf(song.beats, song.bpm).seconds - from) + 0.1;
  const ctx = new OfflineAudioContext(2, Math.ceil(seconds * RATE), RATE);
  const master = new Master(ctx, raw);
  master.output.connect(ctx.destination);
  const perf = new Performance(master, song, opts, 0.05, from);
  if (typeof ctx.suspend === "function") {
    // Schedule as it goes, exactly as live playback does, and report progress.
    perf.scheduleUntil(chunk + 0.5);
    for (let t = chunk; t < seconds; t += chunk) {
      void ctx
        .suspend(t)
        .then(() => {
          perf.scheduleUntil(t + chunk + 0.5);
          onProgress?.(Math.min(1, t / seconds));
          void ctx.resume();
        })
        .catch(() => {});
    }
  } else {
    perf.scheduleUntil(seconds + 1);
  }
  const buf = await ctx.startRendering();
  onProgress?.(1);
  return { channels: [buf.getChannelData(0), buf.getChannelData(1)], sampleRate: RATE, seconds: buf.duration };
}

/** A 16 bit PCM WAV file, with a little dither so quiet fades stay smooth. */
export function encodeWav(audio: Rendered): Uint8Array<ArrayBuffer> {
  const [l, r] = audio.channels;
  const frames = l.length;
  const bytes = new Uint8Array(new ArrayBuffer(44 + frames * 4));
  const view = new DataView(bytes.buffer);
  const text = (at: number, s: string) => {
    for (let i = 0; i < s.length; i++) view.setUint8(at + i, s.charCodeAt(i));
  };
  text(0, "RIFF");
  view.setUint32(4, 36 + frames * 4, true);
  text(8, "WAVE");
  text(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true); // PCM
  view.setUint16(22, 2, true); // stereo
  view.setUint32(24, audio.sampleRate, true);
  view.setUint32(28, audio.sampleRate * 4, true);
  view.setUint16(32, 4, true);
  view.setUint16(34, 16, true);
  text(36, "data");
  view.setUint32(40, frames * 4, true);
  // A fixed sequence for the dither, so the file does not change from one save to the next
  // by more than the browser's own audio engine does (a step or two of the 16 bits, far below hearing).
  let s = 0x9e3779b9;
  const rnd = () => {
    s ^= s << 13;
    s ^= s >>> 17;
    s ^= s << 5;
    return (s >>> 0) / 4294967296;
  };
  let at = 44;
  for (let i = 0; i < frames; i++) {
    for (const ch of [l, r]) {
      const dither = (rnd() - rnd()) / 32768;
      const v = Math.max(-1, Math.min(1, ch[i] + dither));
      view.setInt16(at, Math.round(v * 32767), true);
      at += 2;
    }
  }
  return bytes;
}
