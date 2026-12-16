// Renders Hatchling music tracks to WAV files for tuning, in a headless Chrome with a throwaway
// profile (never your own browser profile). The engine is plain Web Audio, so this is the same
// code path as "Save as audio file" in the app.
//
//   npx vite --config scripts/lofi-lab.config.ts          (in another terminal)
//   node scripts/lofi-render.mjs --out <folder> [--tracks id,id | all] [--mood Chill]
//        [--solo melody,keys] [--stems] [--bars 16] [--from 60 --length 20] [--no-sing] [--raw]
//        [--ambience rain] [--suffix name] [--twice] [--describe]
//
//   --stems   also renders every part alone, one file each
//   --from    starts that many seconds into the track, as a seek does
//   --twice   renders each track a second time and fails unless both are the same to within a few
//             steps of the 16 bits (the browser's audio engine is not exact to the last bit)
//
// Needs Node 22 or later (built in WebSocket) and Chrome or Edge.
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { openLab } from "./lab-chrome.mjs";

const args = process.argv.slice(2);
const flag = (name, fallback = null) => {
  const i = args.indexOf(`--${name}`);
  return i < 0 ? fallback : (args[i + 1] ?? true);
};
const has = (name) => args.includes(`--${name}`);
const out = flag("out");
if (!out) {
  console.error("Give --out <folder>.");
  process.exit(1);
}
mkdirSync(out, { recursive: true });
const suffix = flag("suffix", "");

let code = 0;
let lab = null;
try {
  lab = await openLab(flag("url", "http://127.0.0.1:1431"));
  const tracks = await lab.evaluate("window.lab.tracks");
  const want = flag("tracks", "all");
  const mood = flag("mood");
  const ids = mood ? tracks.filter((t) => t.mood.toLowerCase() === String(mood).toLowerCase()).map((t) => t.id) : want === "all" ? tracks.map((t) => t.id) : String(want).split(",");
  const options = { post: lab.postUrl };
  if (has("no-sing")) options.sing = false;
  if (has("raw")) options.raw = true;
  if (flag("ambience")) options.ambience = flag("ambience");
  if (flag("solo")) options.solo = String(flag("solo")).split(",");
  if (flag("bars")) options.bars = Number(flag("bars"));
  if (flag("gain") !== null) options.gain = Number(flag("gain"));
  if (flag("voice")) options.voice = JSON.parse(flag("voice"));
  if (flag("patch")) options.patch = JSON.parse(flag("patch"));
  if (flag("chunk")) options.chunk = Number(flag("chunk"));
  if (flag("from")) options.from = Number(flag("from"));
  if (flag("length")) options.length = Number(flag("length"));
  const render = async (id, extra = {}) => {
    const got = lab.nextPost();
    const info = await lab.evaluate(`window.lab.render(${JSON.stringify(id)}, ${JSON.stringify({ ...options, ...extra })})`);
    return { info, wav: await got };
  };
  for (const id of ids) {
    if (has("describe")) {
      console.log(id, JSON.stringify(await lab.evaluate(`window.lab.describe(${JSON.stringify(id)})`), null, 1));
      continue;
    }
    const jobs = has("stems") ? ["keys", "pad", "bass", "drums", "melody", "lead", "arp"].map((part) => ({ solo: [part], tag: part })) : [{ tag: suffix }];
    for (const job of jobs) {
      const { info, wav } = await render(id, job.solo ? { solo: job.solo } : {});
      const file = join(out, `${id}${job.tag ? "-" + job.tag : ""}.wav`);
      writeFileSync(file, wav);
      let same = "";
      if (has("twice")) {
        const again = await render(id, job.solo ? { solo: job.solo } : {});
        // The notes and their timing are the same on every run. The browser drops the last,
        // inaudible tail of a finished filter at a moment that depends on its threads, so two
        // files can differ by a step or two of the 16 bits. More than that is a real difference.
        const a = new Int16Array(wav.buffer, wav.byteOffset + 44, (wav.length - 44) >> 1);
        const b = new Int16Array(again.wav.buffer, again.wav.byteOffset + 44, (again.wav.length - 44) >> 1);
        let worst = a.length === b.length ? 0 : Infinity;
        let sum = 0;
        for (let i = 0; i < Math.min(a.length, b.length); i++) {
          const d = Math.abs(a[i] - b[i]);
          if (d > worst) worst = d;
          sum += d * d;
        }
        const rms = sum > 0 ? (20 * Math.log10(Math.sqrt(sum / a.length) / 32768)).toFixed(0) + " dBFS" : "nothing";
        same = worst === 0 ? ", the second render is the same sample for sample" : `, the second render is ${worst} steps of 16 bit off at most (${rms} over the track)`;
        if (worst > 6) {
          same += ", WHICH IS TOO MUCH";
          code = 1;
        }
      }
      console.log(`${id}${job.solo ? " " + job.tag : ""}: ${info.seconds.toFixed(1)} s, rendered in ${info.renderMs} ms, hash ${info.hash}${same} -> ${file}`);
    }
  }
} catch (err) {
  console.error(String(err?.stack ?? err));
  code = 1;
} finally {
  await lab?.close();
}
process.exit(code);
