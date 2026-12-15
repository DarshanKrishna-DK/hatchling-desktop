// Renders Gundu with the real 3D engine and sends the app icon and tray icons to make-icons.mjs.
import "get-hatchling/element";
import { GUNDU_JSON } from "../src/gundu";

type Stage = { stop(): void; renderFrame(): void; mascot: { update(dt: number): void } | null };

const SIZE = 900;
const el = document.createElement("hatchling-mascot") as HTMLElement & { stage?: Stage; mode?: string };
el.setAttribute("recipe", GUNDU_JSON);
el.setAttribute("size", String(SIZE));
el.setAttribute("orbit", "false");
el.setAttribute("state", "idle");
document.body.append(el);

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function save(name: string, canvas: HTMLCanvasElement) {
  const data = canvas.toDataURL("image/png").split(",")[1];
  await fetch(`/__save?name=${encodeURIComponent(name)}`, { method: "POST", body: data });
}

function bbox(ctx: CanvasRenderingContext2D, w: number, h: number, minAlpha: number) {
  const d = ctx.getImageData(0, 0, w, h).data;
  let x0 = w, y0 = h, x1 = 0, y1 = 0;
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++)
      if (d[(y * w + x) * 4 + 3] > minAlpha) {
        if (x < x0) x0 = x;
        if (y < y0) y0 = y;
        if (x > x1) x1 = x;
        if (y > y1) y1 = y;
      }
  return { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1 };
}

function roundRect(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.arcTo(x + w, y, x + w, y + h, r);
  ctx.arcTo(x + w, y + h, x, y + h, r);
  ctx.arcTo(x, y + h, x, y, r);
  ctx.arcTo(x, y, x + w, y, r);
  ctx.closePath();
}

el.addEventListener("hatchling:ready", async () => {
  await wait(1500);
  const stage = el.stage!;
  stage.stop();
  stage.mascot?.update(0);
  stage.renderFrame();
  const gl = el.shadowRoot!.querySelector("canvas")!;
  const src = document.createElement("canvas");
  src.width = gl.width;
  src.height = gl.height;
  const sctx = src.getContext("2d", { willReadFrequently: true })!;
  sctx.drawImage(gl, 0, 0);

  // Body only (the soft contact shadow has low alpha) and body plus shadow.
  const body = bbox(sctx, src.width, src.height, 140);
  const all = bbox(sctx, src.width, src.height, 6);

  // App icon: Gundu on a Hatchling paper tile.
  const icon = document.createElement("canvas");
  icon.width = icon.height = 1024;
  const ictx = icon.getContext("2d")!;
  const pad = 100;
  ictx.fillStyle = "#F0EEEA";
  roundRect(ictx, pad * 0.2, pad * 0.2, 1024 - pad * 0.4, 1024 - pad * 0.4, 220);
  ictx.fill();
  const scale = Math.min((1024 - pad * 2) / all.w, (1024 - pad * 2) / all.h);
  const dw = all.w * scale, dh = all.h * scale;
  ictx.drawImage(src, all.x, all.y, all.w, all.h, (1024 - dw) / 2, (1024 - dh) / 2 + 10, dw, dh);
  await save("app-icon.png", icon);

  // Windows tray: Gundu in colour, tight, on transparent.
  const tray = document.createElement("canvas");
  tray.width = tray.height = 64;
  const tctx = tray.getContext("2d")!;
  const ts = Math.min(62 / body.w, 62 / body.h);
  tctx.imageSmoothingQuality = "high";
  tctx.drawImage(src, body.x, body.y, body.w, body.h, (64 - body.w * ts) / 2, (64 - body.h * ts) / 2, body.w * ts, body.h * ts);
  await save("tray.png", tray);

  // macOS menu bar: black silhouette on transparent (a template image, 22 pt at 2x).
  const tpl = document.createElement("canvas");
  tpl.width = tpl.height = 44;
  const pctx = tpl.getContext("2d", { willReadFrequently: true })!;
  const ps = Math.min(40 / body.w, 40 / body.h);
  pctx.drawImage(src, body.x, body.y, body.w, body.h, (44 - body.w * ps) / 2, (44 - body.h * ps) / 2, body.w * ps, body.h * ps);
  const img = pctx.getImageData(0, 0, 44, 44);
  for (let i = 0; i < img.data.length; i += 4) {
    const a = img.data[i + 3];
    img.data[i] = img.data[i + 1] = img.data[i + 2] = 0;
    img.data[i + 3] = a > 90 ? 255 : Math.round((a / 90) * 255);
  }
  pctx.putImageData(img, 0, 0);
  await save("tray-template.png", tpl);

  await fetch("/__done", { method: "POST" });
});
