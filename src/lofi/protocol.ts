/**
 * What the windows say to each other about music. The mascot window owns the engine and the
 * saved choices; the mini player, the settings window and the tray send commands
 * (`lofi:cmd`, to the mascot window) and listen for the state (`lofi:state`, to everyone).
 */
import { isRepeatMode, type RepeatMode } from "./queue";
import { MOODS, TRACKS, tracksInMood, type Mood, type TrackRecipe } from "./tracks";

export { isRepeatMode, type RepeatMode };

/** Which tracks play: one mood, everything, or only the ones you liked. */
export type MoodChoice = Mood | "all" | "liked";
export type AmbienceChoice = "track" | "rain" | "cafe" | "vinyl" | "none";

export const AMBIENCE_LABELS: Record<AmbienceChoice, string> = {
  track: "As the track has it",
  rain: "Rain",
  cafe: "Cafe",
  vinyl: "Vinyl crackle only",
  none: "None",
};

export interface LofiPrefs {
  /** 0 to 1. */
  volume: number;
  /** The mascot sings the tune. */
  sing: boolean;
  ambience: AmbienceChoice;
  mood: MoodChoice;
  /** Let Notice what I do pick the mood. */
  follow: boolean;
  shuffle: boolean;
  /** What happens when a track or the list ends: stop, start the list again, or play the track again. */
  repeat: RepeatMode;
  /** Ids of liked tracks. */
  likes: string[];
  /** The last track played. */
  last: string | null;
  /** How far into it you were, in seconds, so the next Play carries on from there. */
  position: number;
  /** Dance to music from other players and show their song in the mini player. */
  others: boolean;
}

export const DEFAULT_PREFS: LofiPrefs = {
  volume: 0.6,
  sing: true,
  ambience: "track",
  mood: "all",
  follow: false,
  shuffle: false,
  repeat: "all",
  likes: [],
  last: null,
  position: 0,
  others: true,
};

export interface TrackInfo {
  id: string;
  name: string;
  mood: Mood;
  key: string;
  tempo: number;
  /** Its length in seconds. */
  seconds: number;
}

/** What another player (Spotify, a browser tab) is playing, from the system media controls. */
export interface NowPlaying {
  playing: boolean;
  title: string;
  artist: string;
  app: string;
  /** Looks like music (a music app, or a song with an album), not a film or a call. */
  music: boolean;
}

export interface LofiState {
  status: "stopped" | "playing" | "paused";
  /** The track that is on, or the one that is ready for Play. */
  track: TrackInfo | null;
  /** The mood the queue is drawn from now (the chosen one, or the one Notice what I do picked). */
  mood: MoodChoice;
  /** Seconds into the track when this state was sent, and the track's length. */
  elapsed: number;
  total: number;
  /** When this state was sent (milliseconds since 1970), to carry `elapsed` forward. */
  at: number;
  prefs: LofiPrefs;
  /** A save in progress: 0 to 1. */
  saving: number | null;
  /** A short message for the player (a file was saved, or could not be). */
  notice: string | null;
  other: NowPlaying | null;
}

export type LofiCmd =
  | { type: "hello" }
  | { type: "play"; id?: string }
  | { type: "pause" }
  | { type: "toggle" }
  | { type: "next" }
  | { type: "prev" }
  /** Jump to `position` seconds into the track. */
  | { type: "seek"; position: number }
  | { type: "repeat"; mode: RepeatMode }
  | { type: "stop" }
  | { type: "mood"; mood: MoodChoice }
  | { type: "volume"; value: number }
  | { type: "sing"; on: boolean }
  | { type: "ambience"; value: AmbienceChoice }
  | { type: "shuffle"; on: boolean }
  | { type: "follow"; on: boolean }
  | { type: "others"; on: boolean }
  | { type: "like"; id?: string; on?: boolean }
  /** From Notice what I do: the mood that suits what you are doing. Used only while `follow` is on. */
  | { type: "activity"; mood: Mood }
  | { type: "save" };

export const CMD_EVENT = "lofi:cmd";
export const STATE_EVENT = "lofi:state";
export const MEDIA_EVENT = "media:now";

export const isMoodChoice = (v: unknown): v is MoodChoice =>
  v === "all" || v === "liked" || (typeof v === "string" && (MOODS as readonly string[]).includes(v));

export const MOOD_LABEL = (m: MoodChoice): string => (m === "all" ? "All moods" : m === "liked" ? "Liked" : m);

/** The tracks a mood choice plays, in their own order. Liked falls back to everything while nothing is liked. */
export function tracksFor(mood: MoodChoice, likes: readonly string[]): readonly TrackRecipe[] {
  if (mood === "liked") {
    const liked = TRACKS.filter((t) => likes.includes(t.id));
    return liked.length ? liked : TRACKS;
  }
  return mood === "all" ? TRACKS : tracksInMood(mood);
}

/**
 * The mood that suits an activity, for Notice what I do. Unknown activities keep the mood as it is.
 */
export function moodForActivity(activity: string): Mood | null {
  switch (activity.toLowerCase()) {
    case "coding":
      return "Focus";
    case "writing":
      return "Rainy";
    case "designing":
      return "Chill";
    case "reading":
      return "Classical";
    case "browsing":
      return "Sunny";
    case "long focus":
    case "deep work":
      return "Deep work";
    case "evening":
    case "late":
      return "Late night";
    case "winding down":
      return "Sleepy";
    case "break":
      return "Happy";
    case "gaming":
    case "workout":
      return "Energy";
    default:
      return null;
  }
}
