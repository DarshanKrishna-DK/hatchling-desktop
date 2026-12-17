/**
 * Screens: where the mascot may stand and walk when there is more than one monitor.
 *
 * Pure functions only (no Tauri calls), so tests can run them in Node (tests/screens.test.mjs).
 *
 * Every position here is the corner of the mascot's box in one shared space, the space the
 * window's own position is read in:
 * - Windows: physical pixels of the virtual desktop. Monitors with different scales (100% and
 *   125%) sit side by side in it without gaps or overlaps.
 * - macOS: Tauri gives each monitor in its own scale (points times that monitor's scale) but the
 *   window in the window's scale, so with mixed scales they do not line up. `toAreas` brings the
 *   monitors into the window's scale first.
 *
 * The box is `BOX` logical pixels; on an area it is that times the area's `scale`.
 */

/** A work area: a monitor without its taskbar, Dock or menu bar. */
export interface Area {
  x: number;
  y: number;
  width: number;
  height: number;
  /** Physical pixels of the box per logical pixel on this area. */
  scale: number;
  /**
   * The mascot may walk onto this area. False on macOS for a monitor whose scale differs from
   * the window's: the window's position changes meaning as it crosses, so it would jump. It may
   * still be dragged or put there.
   */
  walk: boolean;
}

export interface Point {
  x: number;
  y: number;
}

export interface Size {
  width: number;
  height: number;
}

/** "all": walks go from one screen to the next. "one": walks stay on the screen the mascot is on. */
export type ScreenMode = "all" | "one";

/** The shape of a Tauri monitor that this file needs (see @tauri-apps/api/window). */
export interface MonitorLike {
  scaleFactor: number;
  workArea: { position: { x: number; y: number }; size: { width: number; height: number } };
}

/** Screens closer than this many pixels count as touching (rounding at odd scales). */
const TOUCH = 3;
/** A box this close to the bottom of its area stands on the floor (the taskbar or Dock edge). */
const FLOOR = 4;

/**
 * The work areas of `monitors` in the window's space. `mac`: macOS (see the note at the top).
 * `windowScale`: the scale of the screen the window is on now.
 */
export function toAreas(monitors: MonitorLike[], mac: boolean, windowScale: number): Area[] {
  return monitors
    .filter((m) => m.workArea.size.width > 0 && m.workArea.size.height > 0)
    .map((m) => {
      const s = m.scaleFactor || 1;
      const wa = m.workArea;
      if (!mac) {
        return { x: wa.position.x, y: wa.position.y, width: wa.size.width, height: wa.size.height, scale: s, walk: true };
      }
      // Points first (the space macOS really uses), then the window's scale.
      const k = (windowScale || 1) / s;
      return {
        x: Math.round(wa.position.x * k),
        y: Math.round(wa.position.y * k),
        width: Math.round(wa.size.width * k),
        height: Math.round(wa.size.height * k),
        // The window keeps its own scale until it lands on the other screen.
        scale: windowScale || 1,
        walk: Math.abs(s - (windowScale || 1)) < 0.01,
      };
    });
}

/** A short text that changes when the screens change (plugged in, unplugged, moved, rescaled). */
export function layoutKey(areas: Area[]): string {
  return areas.map((a) => `${a.x},${a.y},${a.width},${a.height},${a.scale}`).join(";");
}

/** The size of the box, in pixels, on `area`. */
export function boxOn(area: Area, box: Size): Size {
  return { width: Math.round(box.width * area.scale), height: Math.round(box.height * area.scale) };
}

/** The area that holds the point, or -1. */
export function areaAt(areas: Area[], p: Point): number {
  return areas.findIndex((a) => p.x >= a.x && p.y >= a.y && p.x < a.x + a.width && p.y < a.y + a.height);
}

/** The area the box is on: the one under its centre, or else the one nearest to it. -1 if there are none. */
export function areaOfBox(areas: Area[], pos: Point, size: Size): number {
  const c = { x: pos.x + size.width / 2, y: pos.y + size.height / 2 };
  const i = areaAt(areas, c);
  if (i >= 0) return i;
  let best = -1;
  let bestD = Infinity;
  areas.forEach((a, j) => {
    const dx = Math.max(a.x - c.x, 0, c.x - (a.x + a.width));
    const dy = Math.max(a.y - c.y, 0, c.y - (a.y + a.height));
    const d = dx * dx + dy * dy;
    if (d < bestD) {
      bestD = d;
      best = j;
    }
  });
  return best;
}

/** The box at `pos` lies inside `area`, give or take `slack` pixels. */
function inside(area: Area, pos: Point, size: Size, slack: number): boolean {
  return (
    pos.x >= area.x - slack &&
    pos.y >= area.y - slack &&
    pos.x + size.width <= area.x + area.width + slack &&
    pos.y + size.height <= area.y + area.height + slack
  );
}

/** Clamp the box into one area. A box bigger than the area keeps the area's top left corner. */
function clampInto(area: Area, pos: Point, size: Size): Point {
  const maxX = area.x + Math.max(0, area.width - size.width);
  const maxY = area.y + Math.max(0, area.height - size.height);
  return { x: Math.round(Math.min(maxX, Math.max(area.x, pos.x))), y: Math.round(Math.min(maxY, Math.max(area.y, pos.y))) };
}

/**
 * The box at `pos` (logical size `box`) stands wholly on one work area: not in a gap between
 * screens, not off the edge, not under a taskbar or the Dock. `slack` forgives a pixel or two.
 */
export function fits(areas: Area[], pos: Point, box: Size, slack = 2): boolean {
  return areas.some((a) => inside(a, pos, boxOn(a, box), slack * a.scale));
}

/**
 * The nearest place to `pos` where the box stands wholly on one work area. `pos` itself when it
 * already does. Null when there are no screens at all.
 */
export function nearestFit(areas: Area[], pos: Point, box: Size): (Point & { area: number }) | null {
  let best: (Point & { area: number }) | null = null;
  let bestD = Infinity;
  areas.forEach((a, i) => {
    const p = clampInto(a, pos, boxOn(a, box));
    const d = (p.x - pos.x) ** 2 + (p.y - pos.y) ** 2;
    if (d < bestD) {
      bestD = d;
      best = { ...p, area: i };
    }
  });
  return best;
}

/** How much two ranges overlap (0 when they do not). */
const overlap = (a0: number, a1: number, b0: number, b1: number) => Math.max(0, Math.min(a1, b1) - Math.max(a0, b0));

/**
 * The screen next to `from` on the side `dir` (-1 left, 1 right) that the mascot can walk onto.
 * `floor`: it walks along the bottom edge, so the next screen only needs to sit beside this one;
 * else the box must fit the next screen at the height `y` it is at.
 */
function neighbour(areas: Area[], from: number, dir: number, seen: Set<number>, floor: boolean, y: number, box: Size): number {
  const a = areas[from];
  const edge = dir > 0 ? a.x + a.width : a.x;
  let best = -1;
  let bestOverlap = 0;
  areas.forEach((n, i) => {
    if (seen.has(i) || !n.walk) return;
    const nEdge = dir > 0 ? n.x : n.x + n.width;
    if (Math.abs(nEdge - edge) > TOUCH) return;
    const s = boxOn(n, box);
    let ov: number;
    if (floor) {
      ov = overlap(a.y, a.y + a.height, n.y, n.y + n.height);
      // The floor of the next screen must be in reach: it must be tall enough to stand on.
      if (n.height < s.height) return;
    } else {
      if (y < n.y || y + s.height > n.y + n.height) return;
      ov = overlap(a.y, a.y + a.height, n.y, n.y + n.height);
    }
    if (ov > bestOverlap) {
      bestOverlap = ov;
      best = i;
    }
  });
  return best;
}

/**
 * Where a walk towards `wantX` ends. The box starts at `pos` (it is `size` pixels now) and walks
 * sideways. With "all" it may go on to the screens beside this one; a gap, or a screen that is
 * not level with this one, stops it at the edge. With "one" it stays on its own screen.
 *
 * On the floor (the bottom edge of its work area, where it usually stands) it keeps to the
 * floor of whichever screen it ends on, so it never ends up hanging in the air or under a
 * taskbar that sits higher on the next screen. Elsewhere it keeps its height.
 *
 * Returns null when there are no screens.
 */
export function walkTarget(areas: Area[], pos: Point, size: Size, box: Size, wantX: number, mode: ScreenMode): Point | null {
  let cur = areaOfBox(areas, pos, size);
  if (cur < 0) return null;
  const start = areas[cur];
  const floor = Math.abs(pos.y + size.height - (start.y + start.height)) <= FLOOR * start.scale;
  const dir = Math.sign(wantX - pos.x);
  const seen = new Set([cur]);
  if (mode === "all" && dir !== 0) {
    for (;;) {
      const a = areas[cur];
      const s = boxOn(a, box);
      const within = dir > 0 ? wantX + s.width <= a.x + a.width : wantX >= a.x;
      if (within) break;
      const next = neighbour(areas, cur, dir, seen, floor, pos.y, box);
      if (next < 0) break;
      seen.add(next);
      cur = next;
    }
  }
  const a = areas[cur];
  const s = boxOn(a, box);
  const y = floor ? a.y + a.height - s.height : pos.y;
  return clampInto(a, { x: wantX, y }, s);
}
