/**
 * Where the mascot can be touched: the mascot as it is drawn right now, and its badge, with a
 * few pixels around them. Not the whole box it lives in.
 *
 * The 3D stage keeps its last frame, so the frame can be read at any time: it is drawn small
 * into a scratch canvas and every cell that is solid enough counts as the mascot. The grid is
 * sent to the app (see src-tauri/src/hit.rs), which follows the cursor and lets the mouse
 * through the window everywhere else. The page keeps the same grid for its own checks.
 */
import { invoke } from "@tauri-apps/api/core";
import type { MascotEl } from "./shared";

/** One cell of the grid, in CSS pixels. */
const CELL = 3;
/** How far around the drawn mascot still counts, in cells (2 cells and the cell itself: 6 to 9 px). */
const GROW = 2;
/** A cell is the mascot when it is at least this solid (0 to 255). The soft shadow under it is not. */
const SOLID = 96;

export interface HitMask {
  /** Read the frame again and tell the app if the shape changed. */
  refresh(): void;
  /** Is this point (CSS pixels from the corner of the box) on the mascot? True until a frame was read. */
  test(x: number, y: number): boolean;
  /** The rectangle around the mascot in CSS pixels from the corner of the box, or null before a frame was read. */
  bounds(): { left: number; top: number; right: number; bottom: number } | null;
}

/** Cells off, cells on, cells off and so on, row after row (what `set_hit_mask` takes). */
export function toRuns(bits: Uint8Array): number[] {
  const runs: number[] = [];
  let on = 0;
  let n = 0;
  for (let i = 0; i < bits.length; i++) {
    if ((bits[i] ? 1 : 0) === on) n++;
    else {
      runs.push(n);
      on ^= 1;
      n = 1;
    }
  }
  // Cells that are off at the end need not be sent.
  if (on) runs.push(n);
  return runs;
}

/** Every cell within `r` cells of a set cell is set too. */
export function grow(bits: Uint8Array, cols: number, rows: number, r: number): Uint8Array {
  if (r <= 0) return bits;
  const out = new Uint8Array(bits.length);
  const reach = r * r + r; // a rounded corner, not a square
  for (let y = 0; y < rows; y++) {
    for (let x = 0; x < cols; x++) {
      if (!bits[y * cols + x]) continue;
      for (let dy = -r; dy <= r; dy++) {
        const yy = y + dy;
        if (yy < 0 || yy >= rows) continue;
        for (let dx = -r; dx <= r; dx++) {
          const xx = x + dx;
          if (xx < 0 || xx >= cols || dx * dx + dy * dy > reach) continue;
          out[yy * cols + xx] = 1;
        }
      }
    }
  }
  return out;
}

export function createHitMask(el: MascotEl, box: { width: number; height: number }, offset: () => { x: number; y: number }): HitMask {
  const cols = Math.ceil(box.width / CELL);
  const rows = Math.ceil(box.height / CELL);
  const scratch = document.createElement("canvas");
  const ctx = scratch.getContext("2d", { willReadFrequently: true });
  let bits: Uint8Array | null = null;
  let sent = "";
  let rect: ReturnType<HitMask["bounds"]> = null;

  function read(): Uint8Array | null {
    const canvas = el.shadowRoot?.querySelector("canvas");
    if (!ctx || !canvas || !canvas.width || !canvas.height) return null;
    const r = canvas.getBoundingClientRect();
    const w = Math.round(r.width / CELL);
    const h = Math.round(r.height / CELL);
    if (w < 2 || h < 2) return null;
    if (scratch.width !== w || scratch.height !== h) {
      scratch.width = w;
      scratch.height = h;
    }
    let data: Uint8ClampedArray;
    try {
      ctx.clearRect(0, 0, w, h);
      ctx.drawImage(canvas, 0, 0, w, h);
      data = ctx.getImageData(0, 0, w, h).data;
    } catch {
      return null; // the graphics context was lost: keep the last shape
    }
    const off = offset();
    const cx = Math.round((r.left - off.x) / CELL);
    const cy = Math.round((r.top - off.y) / CELL);
    const out = new Uint8Array(cols * rows);
    let any = false;
    for (let j = 0; j < h; j++) {
      const y = cy + j;
      if (y < 0 || y >= rows) continue;
      for (let i = 0; i < w; i++) {
        const x = cx + i;
        if (x < 0 || x >= cols || data[(j * w + i) * 4 + 3] < SOLID) continue;
        out[y * cols + x] = 1;
        any = true;
      }
    }
    if (!any) return null; // nothing drawn yet
    // The badge is a link under the feet: all of it counts.
    const badge = el.shadowRoot?.querySelector<HTMLElement>(".badge");
    const b = badge?.getBoundingClientRect();
    if (b && b.width > 4 && b.height > 4) {
      const x0 = Math.max(0, Math.floor((b.left - off.x) / CELL));
      const x1 = Math.min(cols, Math.ceil((b.right - off.x) / CELL));
      const y0 = Math.max(0, Math.floor((b.top - off.y) / CELL));
      const y1 = Math.min(rows, Math.ceil((b.bottom - off.y) / CELL));
      for (let y = y0; y < y1; y++) out.fill(1, y * cols + x0, y * cols + Math.max(x0, x1));
    }
    return grow(out, cols, rows, GROW);
  }

  function measure(m: Uint8Array) {
    let left = cols, top = rows, right = 0, bottom = 0;
    for (let y = 0; y < rows; y++) {
      for (let x = 0; x < cols; x++) {
        if (!m[y * cols + x]) continue;
        if (x < left) left = x;
        if (x + 1 > right) right = x + 1;
        if (y < top) top = y;
        bottom = y + 1;
      }
    }
    return right ? { left: left * CELL, top: top * CELL, right: right * CELL, bottom: bottom * CELL } : null;
  }

  return {
    refresh() {
      const next = read();
      if (!next) return;
      bits = next;
      const runs = toRuns(next);
      const key = runs.join(",");
      if (key === sent) return;
      sent = key;
      rect = measure(next);
      void invoke("set_hit_mask", { cols, rows, cell: CELL, runs }).catch(() => {
        sent = ""; // not told: tell it the next time
      });
    },
    test(x, y) {
      if (!bits) return true;
      if (x < 0 || y < 0) return false;
      const c = Math.floor(x / CELL);
      const r = Math.floor(y / CELL);
      return c < cols && r < rows && bits[r * cols + c] === 1;
    },
    bounds: () => rect,
  };
}
