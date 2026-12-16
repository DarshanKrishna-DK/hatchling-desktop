import { defineConfig } from "vite";
import { resolve } from "node:path";

// Six pages: the transparent mascot window (index.html), the settings window (settings.html),
// the lofi mini player (lofi.html), the workbench (workbench.html), the sign-in window (gate.html)
// and the screenshot window on each screen (shot.html).
// Everything, including the get-hatchling 3D engine chunks and fonts, is bundled locally.
export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true, host: "127.0.0.1" },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: ["es2022", "chrome110", "safari16"],
    outDir: "dist",
    emptyOutDir: true,
    chunkSizeWarningLimit: 900,
    rollupOptions: {
      input: {
        main: resolve(import.meta.dirname, "index.html"),
        settings: resolve(import.meta.dirname, "settings.html"),
        lofi: resolve(import.meta.dirname, "lofi.html"),
        workbench: resolve(import.meta.dirname, "workbench.html"),
        gate: resolve(import.meta.dirname, "gate.html"),
        shot: resolve(import.meta.dirname, "shot.html"),
      },
    },
  },
});
