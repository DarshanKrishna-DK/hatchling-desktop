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
