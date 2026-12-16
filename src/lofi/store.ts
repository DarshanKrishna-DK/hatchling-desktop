/**
 * Music choices saved on this computer (the mascot window's local storage): volume, singing,
 * ambience, mood, shuffle, liked tracks and the last track played.
 */
import { DEFAULT_PREFS, isMoodChoice, type AmbienceChoice, type LofiPrefs } from "./protocol";
import { trackById } from "./tracks";

const KEY = "hatchling:lofi:v1";
const AMBIENCE: readonly AmbienceChoice[] = ["track", "rain", "cafe", "vinyl", "none"];

export function loadPrefs(): LofiPrefs {
  const prefs: LofiPrefs = { ...DEFAULT_PREFS, likes: [] };
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? "null") as Partial<LofiPrefs> | null;
    if (!raw || typeof raw !== "object") return prefs;
    if (typeof raw.volume === "number" && Number.isFinite(raw.volume)) prefs.volume = Math.max(0, Math.min(1, raw.volume));
    if (typeof raw.sing === "boolean") prefs.sing = raw.sing;
    if (AMBIENCE.includes(raw.ambience as AmbienceChoice)) prefs.ambience = raw.ambience as AmbienceChoice;
    if (isMoodChoice(raw.mood)) prefs.mood = raw.mood;
    if (typeof raw.follow === "boolean") prefs.follow = raw.follow;
    if (typeof raw.shuffle === "boolean") prefs.shuffle = raw.shuffle;
    if (typeof raw.others === "boolean") prefs.others = raw.others;
    if (Array.isArray(raw.likes)) prefs.likes = [...new Set(raw.likes.filter((id): id is string => typeof id === "string" && !!trackById(id)))];
    if (typeof raw.last === "string" && trackById(raw.last)) prefs.last = raw.last;
  } catch {
    /* unreadable: start from the defaults */
  }
  return prefs;
}

export function savePrefs(prefs: LofiPrefs) {
  try {
    localStorage.setItem(KEY, JSON.stringify(prefs));
  } catch {
    /* storage full or unavailable: the choices last until the app closes */
  }
}
