// Renders Hatchling lofi tracks to WAV files for tuning, in a headless Chrome with a throwaway
// profile (never your own browser profile). The engine is plain Web Audio, so this is the same
// code path as "Save as audio file" in the app.
//
//   npx vite --config scripts/lofi-lab.config.ts          (in another terminal)
//   node scripts/lofi-render.mjs --out <folder> [--tracks id,id | all] [--solo melody,keys]
//        [--mood Chill] [--bars 16] [--from 60 --length 20] [--no-sing] [--raw] [--ambience rain]
//        [--suffix name] [--stems] [--describe]
//
// Needs Node 22 or later (built in WebSocket) and Chrome or Edge.
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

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
const base = flag("url", "http://127.0.0.1:1431");
const suffix = flag("suffix", "");

const CHROME = [
  process.env.CHROME_PATH,
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
].find((p) => p && existsSync(p));
if (!CHROME) {
  console.error("Chrome was not found. Set CHROME_PATH.");
  process.exit(1);
}

// The page posts each finished WAV here.
let pending = null;
const server = createServer((req, res) => {
  res.setHeader("Access-Control-Allow-Origin", "*");
  if (req.method !== "POST") return res.end();
  const chunks = [];
  req.on("data", (c) => chunks.push(c));
  req.on("end", () => {
    pending?.(Buffer.concat(chunks));
    res.end("ok");
  });
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const postUrl = `http://127.0.0.1:${server.address().port}/`;

const profile = mkdtempSync(join(tmpdir(), "hatchling-lofi-lab-"));
const chrome = spawn(CHROME, [
  "--headless=new",
  "--remote-debugging-port=0",
  `--user-data-dir=${profile}`,
  "--no-first-run",
  "--no-default-browser-check",
  "--autoplay-policy=no-user-gesture-required",
  "--disable-background-timer-throttling",
  "--mute-audio",
  "about:blank",
]);
const wsUrl = await new Promise((resolve, reject) => {
  let text = "";
  chrome.stderr.on("data", (d) => {
    text += d;
    const m = /DevTools listening on (ws:\/\/\S+)/.exec(text);
    if (m) resolve(m[1]);
  });
  chrome.on("exit", () => reject(new Error("Chrome exited early.\n" + text)));
  setTimeout(() => reject(new Error("Chrome did not start.")), 20000);
});

const ws = new WebSocket(wsUrl);
await new Promise((r) => ws.addEventListener("open", r, { once: true }));
let seq = 0;
const waiting = new Map();
ws.addEventListener("message", (e) => {
  const m = JSON.parse(e.data);
  if (m.id && waiting.has(m.id)) {
    const { resolve, reject } = waiting.get(m.id);
    waiting.delete(m.id);
    m.error ? reject(new Error(m.error.message)) : resolve(m.result);
  }
});
const send = (method, params = {}, sessionId) =>
  new Promise((resolve, reject) => {
    const id = ++seq;
    waiting.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params, sessionId }));
  });

async function evaluate(sessionId, expression) {
  const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }, sessionId);
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
  return r.result.value;
}

let code = 0;
try {
  const { targetId } = await send("Target.createTarget", { url: `${base}/scripts/lofi-lab.html` });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  await send("Runtime.enable", {}, sessionId);
  for (let i = 0; i < 100; i++) {
    if (await evaluate(sessionId, "window.labReady === true").catch(() => false)) break;
    await new Promise((r) => setTimeout(r, 200));
  }
  const tracks = await evaluate(sessionId, "window.lab.tracks");
  const want = flag("tracks", "all");
  const mood = flag("mood");
  const ids = mood ? tracks.filter((t) => t.mood.toLowerCase() === String(mood).toLowerCase()).map((t) => t.id) : want === "all" ? tracks.map((t) => t.id) : String(want).split(",");
  const options = { post: postUrl };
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
  for (const id of ids) {
    if (has("describe")) {
      console.log(id, JSON.stringify(await evaluate(sessionId, `window.lab.describe(${JSON.stringify(id)})`), null, 1));
      continue;
    }
    // --stems renders every part alone as well, one file each, to see what each adds to the mix.
    const jobs = has("stems") ? ["keys", "pad", "bass", "drums", "melody", "lead", "arp"].map((part) => ({ solo: [part], tag: part })) : [{ tag: suffix }];
    for (const job of jobs) {
      const got = new Promise((r) => (pending = r));
      const info = await evaluate(sessionId, `window.lab.render(${JSON.stringify(id)}, ${JSON.stringify({ ...options, ...(job.solo ? { solo: job.solo } : {}) })})`);
      const wav = await got;
      const file = join(out, `${id}${job.tag ? "-" + job.tag : ""}.wav`);
      writeFileSync(file, wav);
      console.log(`${id}${job.solo ? " " + job.tag : ""}: ${info.seconds.toFixed(1)} s, rendered in ${info.renderMs} ms, hash ${info.hash} -> ${file}`);
    }
  }
} catch (err) {
  console.error(String(err?.stack ?? err));
  code = 1;
} finally {
  try {
    await send("Browser.close");
  } catch {
    /* already gone */
  }
  chrome.kill();
  server.close();
  await new Promise((r) => setTimeout(r, 500));
  try {
    rmSync(profile, { recursive: true, force: true });
  } catch {
    /* Chrome may still hold a file for a moment */
  }
}
process.exit(code);
