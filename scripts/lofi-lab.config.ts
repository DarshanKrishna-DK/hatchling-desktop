// The dev server for the music tuning bench (scripts/lofi-lab.html, driven by lofi-render.mjs).
// It keeps its cache out of node_modules, so it never disturbs a running `tauri dev`.
//   npx vite --config scripts/lofi-lab.config.ts
import { defineConfig } from "vite";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

export default defineConfig({
  root: resolve(import.meta.dirname, ".."),
  clearScreen: false,
  cacheDir: join(tmpdir(), "hatchling-lofi-lab-vite"),
  server: { port: 1431, strictPort: true, host: "127.0.0.1" },
  optimizeDeps: { noDiscovery: true },
});
