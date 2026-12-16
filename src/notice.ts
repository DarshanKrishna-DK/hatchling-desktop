/**
 * Notice what I do (off until turned on in Settings): the mascot reacts, now and then, to the
 * kind of app in front. The app works out the kind from the program's name only and says it
 * here as `pet:notice` (see src-tauri/src/notice.rs, which also keeps the reactions rare).
 *
 * - Code editors and terminals: a focused look.
 * - Music apps: headphones on and a sway.
 * - Video players: it watches along for a moment.
 * - Design tools: a curious look.
 * - Games: one cheer.
 * - Calls (Zoom, Teams and the like): quiet. No sounds, no moves of its own, and a little
 *   smaller, until the call app is no longer in front.
 */
import { listen } from "@tauri-apps/api/event";
import { moodForActivity } from "./lofi/protocol";

export type NoticeKind = "code" | "music" | "meeting" | "design" | "game" | "video";

export interface NoticeHost {
  /** The mascot can react: awake, showing, not walking, not busy with files or a film. */
  free(): boolean;
  calm(): boolean;
  reduced(): boolean;
  /** Play a move quietly (no sound). */
  move(name: string): void;
  /** Hold a face for `ms`, then let it go. */
  face(name: string, ms: number): void;
  /** Quiet for a call: no sounds, no moves of its own, a little smaller. */
  setQuiet(on: boolean): void;
  /** Music: sway along with headphones on for `ms`. */
  listenAlong(ms: number): void;
  /** Tell the music player what you are doing, for "Follow what I am doing". */
  activity(mood: string): void;
}

/** What each kind means for the music's mood (see moodForActivity). */
const ACTIVITY: Partial<Record<NoticeKind, string>> = { code: "coding", design: "designing", game: "gaming" };

export function startNotice(host: NoticeHost) {
  let quiet = false;
  const setQuiet = (on: boolean) => {
    if (on === quiet) return;
    quiet = on;
    host.setQuiet(on);
  };

  function react(kind: NoticeKind) {
    if (!host.free()) return;
    switch (kind) {
      case "code":
        return host.face("focused", 5000);
      case "design":
        host.face("surprised", 900);
        window.setTimeout(() => host.free() && host.face("thinking", 3600), 900);
        return;
      case "music":
        return host.listenAlong(9000);
      case "video":
        return host.move("watch");
      case "game":
        // Cheering jumps about: calm and reduced motion get an excited face instead.
        if (host.calm() || host.reduced()) return host.face("excited", 2600);
        return host.move("cheer");
    }
  }

  void listen<{ kind: NoticeKind | null; react: boolean }>("pet:notice", (e) => {
    const kind = e.payload?.kind ?? null;
    setQuiet(kind === "meeting");
    const activity = kind ? ACTIVITY[kind] : undefined;
    const mood = activity ? moodForActivity(activity) : null;
    if (mood) host.activity(mood);
    if (kind && e.payload.react && kind !== "meeting") react(kind);
  });
}
