// Renders the app icon and tray icons from the real 3D Gundu, then runs `tauri icon`.
//   node scripts/make-icons.mjs
// Needs Google Chrome (headless, software WebGL). Writes src-tauri/icons/*.
import { createServer } from "vite";
import { spawn, execSync } from "node:child_process";
import { writeFileSync, mkdirSync, existsSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const out = resolve(root, "src-tauri/icons");
const source = resolve(out, "source");
mkdirSync(source, { recursive: true });

let done;
const finished = new Promise((r) => (done = r));
const saved = [];

const server = await createServer({
  root,
  logLevel: "warn",
  server: { port: 1421, strictPort: true, host: "127.0.0.1" },
  plugins: [
    {
      name: "icon-sink",
      configureServer(s) {
        s.middlewares.use((req, res, next) => {
          if (req.method !== "POST") return next();
          const url = new URL(req.url, "http://x");
          if (url.pathname === "/__done") {
            res.end("ok");
            return done();
          }
          if (url.pathname !== "/__save") return next();
          const name = url.searchParams.get("name") ?? "";
          if (!/^[a-z-]+\.png$/.test(name)) return res.writeHead(400).end();
          let body = "";
          req.on("data", (c) => (body += c));
          req.on("end", () => {
            const target = name === "app-icon.png" ? resolve(source, name) : resolve(out, name);
            writeFileSync(target, Buffer.from(body, "base64"));
            saved.push(target);
            res.end("ok");
          });
        });
      },
    },
  ],
});
await server.listen();

const candidates = [
  process.env.CHROME_PATH,
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
].filter(Boolean);
const chrome = candidates.find((p) => existsSync(p));
if (!chrome) throw new Error("Google Chrome not found. Set CHROME_PATH.");
const profile = resolve(root, "node_modules/.icon-chrome-profile");
const browser = spawn(chrome, [
  "--headless=new",
  "--enable-unsafe-swiftshader",
  "--use-angle=swiftshader",
  `--user-data-dir=${profile}`,
  "--window-size=1000,1000",
  "http://127.0.0.1:1421/scripts/icon.html",
]);

const timeout = setTimeout(() => {
  console.error("Timed out waiting for the icon render.");
  browser.kill();
  process.exit(1);
}, 150000);
await finished;
clearTimeout(timeout);
browser.kill();
await server.close();
console.log(saved.join("\n"));
execSync(`npx tauri icon "${resolve(source, "app-icon.png")}"`, { cwd: root, stdio: "inherit" });
