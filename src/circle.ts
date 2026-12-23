/**
 * The actions circle: what a click on the mascot (or its shortcut) offers. The names live here
 * so the mascot window and Settings say the same thing.
 */

/** Every action of the circle, in the order of the list behind the "..." button. */
export const CIRCLE_ACTIONS = ["stay", "files", "folder", "paste", "lofi", "make", "remind", "focus", "summary", "clipboard", "screenshot", "workbench", "wave", "dance", "nap", "walk", "watch", "wander", "mascot", "settings", "hide"] as const;
export const CIRCLE_NAMES: Record<string, string> = {
  stay: "Stay here",
  files: "Pick files",
  folder: "Pick folder",
  paste: "Paste",
  lofi: "Play music",
  make: "Make",
  remind: "Remind me",
  focus: "Focus",
  summary: "Today",
  clipboard: "Clipboard",
  screenshot: "Screenshot",
  workbench: "Workbench",
  wave: "Wave",
  dance: "Dance",
  nap: "Nap",
  walk: "Walk",
  watch: "Watch with me",
  wander: "Wander",
  mascot: "Switch mascot",
  settings: "Settings",
  hide: "Hide",
};

export const MOVES = ["wave", "dance", "nap", "walk", "wander"];
export const PINNABLE = CIRCLE_ACTIONS.filter(id => !MOVES.includes(id));

/** Recognize the previous factory preset without filling intentionally empty slots. */
export function pinsFor(ids: string[]) {
  const pins = ids.join(",") === "stay,files,paste,lofi,make,dance"
    ? ["files", "paste", "lofi", "make", "folder", "focus", "remind"] : ids;
  return [...new Set(pins)].filter(id => PINNABLE.some(p => p === id)).slice(0, 7);
}

/** Two staggered arcs in the 460px stage. Index order starts at the crown.
 * Reserve the outside pair for Actions and More. The upper arc clears both
 * the raised buttons and their labels on the lower arc. */
export function homeSlots(count: number) {
  const inner = [[0, -145], [86, -114], [-86, -114], [147, -24], [-147, -24]];
  const outer = [[55, -250], [-55, -250], [169, -191], [-169, -191]];
  // With all seven pins, put the three extra tools across the upper arc.
  const points = count === 9 ? [
    [-48, -130], [48, -130], [-141, -34], [141, -34],
    [-94, -236], [0, -260], [94, -236], [-178, -165], [178, -165],
  ] : count <= 5 ? [
    ...[[0, -130], [127, -26], [-127, -26]].slice(0, count - 2),
    [105, -181], [-105, -181],
  ] : [
    ...inner.slice(0, Math.min(5, count - 2)),
    ...outer.slice(0, Math.max(0, count - 7)),
    ...outer.slice(2),
  ];
  const order = points.map(([x, y], i) => ({ x, y, i }))
    .sort((a, b) => Number(a.y < -160) - Number(b.y < -160) || a.x - b.x);
  return points.map(([x, y], i) => ({ x, y, pos: order.findIndex(p => p.i === i), tuck: 0 }));
}
