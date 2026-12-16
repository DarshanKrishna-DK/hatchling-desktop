// Measures what the music costs while it plays. The real engine (the same one the app runs)
// plays a track on a live, muted audio context in a headless Chrome, and the processor time
// of the page's process is read before and after.
//
//   npx vite --config scripts/lofi-lab.config.ts          (in another terminal)
//   node scripts/lofi-cpu.mjs [--tracks id,id | all] [--seconds 40] [--from 70] [--json file]
//
// The number is a share of one processor core. `--from` is where in the track to listen
// (the middle is the busiest part); the first seconds after starting are left out.
import { writeFileSync } from "node:fs";
import { openLab } from "./lab-chrome.mjs";

const args = process.argv.slice(2);
const flag = (name, fallback = null) => {
  const i = args.indexOf(`--${name}`);
  return i < 0 ? fallback : (args[i + 1] ?? true);
};
const seconds = Number(flag("seconds", 40));
const from = Number(flag("from", 70));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const lab = await openLab(flag("url", "http://127.0.0.1:1431"));
let code = 0;
try {
  const tracks = await lab.evaluate("window.lab.tracks");
  const want = flag("tracks", "all");
  const ids = want === "all" ? tracks.map((t) => t.id) : String(want).split(",");
  /** Processor seconds used so far by the page's process (its audio thread included). */
  const used = async () => {
    const { processInfo } = await lab.send("SystemInfo.getProcessInfo");
    return processInfo.filter((p) => p.type === "renderer").reduce((sum, p) => sum + p.cpuTime, 0);
  };
  // What the page costs while silent, to take away from the readings.
  await sleep(1500);
  const idle0 = await used();
  await sleep(5000);
  const idle = (await used() - idle0) / 5;
  console.log(`Silent page: ${(idle * 100).toFixed(1)}% of a core`);
  const rows = [];
  for (const id of ids) {
    const info = await lab.evaluate(`window.lab.play(${JSON.stringify(id)}, ${from})`);
    await sleep(3000); // the start up of a track is not what a listener pays for most of the time
    const c0 = await used();
    const t0 = performance.now();
    await sleep(seconds * 1000);
    const cpu = (await used() - c0) / ((performance.now() - t0) / 1000);
    const state = await lab.evaluate("window.lab.playing()");
    await lab.evaluate("window.lab.stop()");
    const t = tracks.find((x) => x.id === id);
    rows.push({ id, mood: t.mood, cpu: +(cpu * 100).toFixed(1), sampleRate: info.sampleRate, status: state.status, position: +state.elapsed.toFixed(1) });
    console.log(`${t.mood.padEnd(11)} ${id.padEnd(22)} ${(cpu * 100).toFixed(1).padStart(5)}% of a core  (${info.sampleRate} Hz, ${state.status} at ${state.elapsed.toFixed(0)} s)`);
    await sleep(1200);
  }
  if (flag("json")) writeFileSync(flag("json"), JSON.stringify({ idle: +(idle * 100).toFixed(1), seconds, from, rows }, null, 1));
} catch (err) {
  console.error(String(err?.stack ?? err));
  code = 1;
} finally {
  await lab.close();
}
process.exit(code);
