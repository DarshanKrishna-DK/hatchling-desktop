// Opens the music bench (scripts/lofi-lab.html) in a headless Chrome with a throwaway profile
// (never your own browser profile) and lets a script call into the page. Used by
// lofi-render.mjs and lofi-cpu.mjs. Needs Node 22 or later (built in WebSocket) and Chrome or
// Edge, and the bench server:  npx vite --config scripts/lofi-lab.config.ts
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const CHROME = [
  process.env.CHROME_PATH,
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
].find((p) => p && existsSync(p));

/**
 * Returns { evaluate, send, postUrl, nextPost, close }.
 *  - evaluate(expression): run it in the page, wait for a promise, return its value
 *  - send(method, params): a raw DevTools call on the browser
 *  - postUrl, nextPost(): the page posts bytes to postUrl; nextPost() resolves with the next body
 */
export async function openLab(base = "http://127.0.0.1:1431") {
  if (!CHROME) throw new Error("Chrome was not found. Set CHROME_PATH.");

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
  const call = (method, params = {}, sessionId) =>
    new Promise((resolve, reject) => {
      const id = ++seq;
      waiting.set(id, { resolve, reject });
      ws.send(JSON.stringify({ id, method, params, sessionId }));
    });

  async function close() {
    try {
      await call("Browser.close");
    } catch {
      /* already gone */
    }
    const gone = new Promise((r) => chrome.once("exit", r));
    chrome.kill();
    server.close();
    // Chrome holds its profile for a moment after it is told to go: wait for it, then try a few times.
    await Promise.race([gone, new Promise((r) => setTimeout(r, 3000))]);
    try {
      rmSync(profile, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
    } catch {
      /* left in the temp folder */
    }
  }

  try {
    const { targetId } = await call("Target.createTarget", { url: `${base}/scripts/lofi-lab.html` });
    const { sessionId } = await call("Target.attachToTarget", { targetId, flatten: true });
    await call("Runtime.enable", {}, sessionId);
    const evaluate = async (expression) => {
      const r = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }, sessionId);
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
      return r.result.value;
    };
    let ready = false;
    for (let i = 0; i < 100 && !ready; i++) {
      ready = await evaluate("window.labReady === true").catch(() => false);
      if (!ready) await new Promise((r) => setTimeout(r, 200));
    }
    if (!ready) throw new Error(`The bench page did not load. Is the bench server running at ${base}?`);
    return { evaluate, send: (method, params) => call(method, params), postUrl, nextPost: () => new Promise((r) => (pending = r)), close };
  } catch (err) {
    await close();
    throw err;
  }
}
