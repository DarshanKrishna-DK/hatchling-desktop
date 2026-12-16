/**
 * The actions circle: what a click on the mascot (or its shortcut) offers. The names live here
 * so the mascot window and Settings say the same thing.
 */

/** Every action of the circle, in the order of the list behind the "..." button. */
export const CIRCLE_ACTIONS = ["stay", "files", "folder", "paste", "lofi", "make", "workbench", "wave", "dance", "celebrate", "nap", "walk", "watch", "wander", "mascot", "settings", "corner", "hide"] as const;
export const CIRCLE_NAMES: Record<string, string> = {
  stay: "Stay here",
  files: "Pick files",
  folder: "Pick folder",
  paste: "Paste",
  lofi: "Play lofi",
  make: "Make",
  workbench: "Workbench",
  wave: "Wave",
  dance: "Dance",
  celebrate: "Celebrate",
  nap: "Nap",
  walk: "Walk",
  watch: "Watch with me",
  wander: "Wander",
  mascot: "Change mascot",
  settings: "Settings",
  corner: "Go to the corner",
  hide: "Hide",
};
