/**
 * Music with your mascot, as it runs in the mascot window: the engine, the queue, the saved
 * choices, the mascot's part in it (headphones, groove, singing mouth) and the link to the mini
 * player, the settings window and the tray. Also follows music from other players through the
 * system media controls: their song shows in the mini player and the mascot grooves along.
 */
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { LofiEngine } from "./engine";
import { trackSeconds } from "./form";
import { MascotMusic, type MascotHost } from "./mascot";
import {
  CMD_EVENT,
  MEDIA_EVENT,
  STATE_EVENT,
  isMoodChoice,
  isRepeatMode,
  tracksFor,
  type LofiCmd,
  type LofiPrefs,
  type LofiState,
  type MoodChoice,
  type NowPlaying,
  type TrackInfo,
} from "./protocol";
import { Queue } from "./queue";
import { encodeWav, renderTrack } from "./render";
import { loadPrefs, savePrefs } from "./store";
import { isMood, trackById, type Mood, type TrackRecipe } from "./tracks";
import { voiceFor, type MascotLike } from "./voice";

export interface LofiHost extends MascotHost {
  asleep(): boolean;
  /** Watch with me has the mascot (it is watching a film, protesting or napping through one). */
  watching(): boolean;
  /** Play one of the mascot's moves quietly. */
  move(name: string): void;
}

export interface LofiHandle {
  /** The mascot is moving to music: the window should keep drawing at a steady low frame rate. */
  grooving(): boolean;
  /** Open or close the mini player. */
  togglePlayer(): void;
  /** Open the mini player; with `play`, start the music too if it is not playing. */
  openPlayer(play?: boolean): void;
  command(cmd: LofiCmd): void;
  /**
   * For Notice what I do: the mood that suits what you are doing now. It is used from the next
   * track on, and only while "Follow what I am doing" is on. Returns false for an unknown mood.
   */
  setActivityMood(mood: string): boolean;
  state(): LofiState;
  /** Notice what I do: a music app came to the front. Headphones on and a sway for `ms`. */
  listenAlong(ms: number): void;
}

export const trackInfo = (t: TrackRecipe): TrackInfo => ({
  id: t.id,
  name: t.name,
  mood: t.mood,
  key: `${t.key} ${t.mode}`,
  tempo: t.tempo,
  seconds: trackSeconds(t),
});

/** Seeks closer together than this (a held arrow key) are gathered into one. */
const SEEK_GAP_MS = 140;

let handle: LofiHandle | null = null;

/** The same as `LofiHandle.setActivityMood`, for code that does not hold the handle. */
export function setActivityMood(mood: string): boolean {
  return handle?.setActivityMood(mood) ?? false;
}

export function startLofi(host: LofiHost): LofiHandle {
  const prefs: LofiPrefs = loadPrefs();
  const mascot = new MascotMusic(host);
  /** The track that is on, or the one that is ready for the next Play. */
  let current: TrackRecipe | null = null;
  /** Where the next Play starts from while nothing is on, in seconds. */
  let resumeAt = 0;
  let activity: Mood | null = null;
  let saving: number | null = null;
  let notice: string | null = null;
  let noticeTimer = 0;
  let other: NowPlaying | null = null;
  let otherKey = "";
  let danceTimer = 0;
  let seekTimer = 0;
  let seekAt = 0;
  let seekTo: number | null = null;

  const engine = new LofiEngine({
    onStatus: () => sync(),
    onSung: (n) => mascot.sung(n),
    onEnded: () => void ended(),
  });
  engine.setVolume(prefs.volume);

  // ---------- Queue ----------

  const queue = new Queue();
  queue.shuffle = prefs.shuffle;
  queue.repeat = prefs.repeat;
  /** The mood the queue's list was drawn from. */
  let listMood: MoodChoice = prefs.mood;

  const mood = (): MoodChoice => (prefs.follow && activity ? activity : prefs.mood);

  /** Draw the queue's list again from the mood and the likes. The current track stays if it is still in it. */
  function refill() {
    listMood = mood();
    queue.setList(tracksFor(listMood, prefs.likes).map((t) => t.id));
  }

  /** Make a track ready without playing it. */
  function cue(track: TrackRecipe | null, position = 0) {
    current = track;
    resumeAt = track ? Math.max(0, Math.min(trackSeconds(track) - 5, position)) : 0;
    prefs.last = track ? track.id : null;
    prefs.position = resumeAt;
    savePrefs(prefs);
  }

  refill();
  {
    // Carry on where you were: the last track is ready, at the place you left it.
    const last = prefs.last ? trackById(prefs.last) : undefined;
    if (last && queue.select(last.id)) cue(last, prefs.position);
  }

  const performOptions = () => ({
    sing: prefs.sing && !host.asleep(),
    ambience: prefs.ambience,
    voice: voiceFor(host.el.recipe as unknown as MascotLike | null),
  });

  async function start(track: TrackRecipe, position = 0) {
    current = track;
    resumeAt = 0;
    prefs.last = track.id;
    prefs.position = position;
    savePrefs(prefs);
    mascot.clearNotes();
    try {
      await engine.play(track, performOptions(), position);
    } catch {
      say("Sound is not available on this computer.");
    }
    sync();
  }

  /** The list follows the mood from the next track on, so it is drawn again before each move. */
  function follow() {
    if (mood() !== listMood) refill();
  }

  async function next(manual: boolean) {
    follow();
    const step = queue.next(manual);
    const track = step ? trackById(step.id) : undefined;
    if (!step || !track) return;
    if (step.play) return start(track);
    // The list has played through and Repeat is off: stop, with its first track ready.
    engine.stop();
    cue(track);
    sync();
  }

  /** A track played to its end. */
  async function ended() {
    if (queue.repeat === "one" && current) return start(current);
    return next(false);
  }

  async function prev() {
    follow();
    const playing = engine.status !== "stopped";
    const step = queue.prev(playing ? engine.position().elapsed : resumeAt);
    const track = step ? trackById(step.id) : undefined;
    if (!step || !track) return;
    if (step.restart && playing && current?.id === track.id) {
      seek(0);
      if (engine.status === "paused") void engine.resume().then(() => sync());
      return;
    }
    return start(track);
  }

  async function play(id?: string) {
    const chosen = id ? trackById(id) : undefined;
    if (chosen) {
      follow();
      if (!queue.select(chosen.id)) {
        // A track from another mood: the listener asked for it, so that mood is the list now.
        prefs.mood = chosen.mood;
        activity = null;
        refill();
        queue.select(chosen.id);
      }
      return start(chosen);
    }
    if (engine.status === "paused" && (await engine.resume())) return sync();
    if (engine.status === "playing") return;
    follow();
    if (current && queue.select(current.id)) return start(current, resumeAt);
    return next(true);
  }

  /** Jump to `position` seconds into the track. While nothing is on, the next Play starts there. */
  function seek(position: number) {
    if (!current || !Number.isFinite(position)) return;
    const total = trackSeconds(current);
    const to = Math.max(0, Math.min(total, position));
    if (engine.status === "stopped") {
      resumeAt = Math.min(to, total - 5);
      prefs.position = resumeAt;
      savePrefs(prefs);
      return sync();
    }
    // A held arrow key sends many seeks: the first goes at once, the rest are gathered.
    seekTo = to;
    const wait = SEEK_GAP_MS - (performance.now() - seekAt);
    if (wait > 0) {
      if (!seekTimer) seekTimer = window.setTimeout(applySeek, wait);
      return;
    }
    applySeek();
  }

  function applySeek() {
    window.clearTimeout(seekTimer);
    seekTimer = 0;
    if (seekTo === null) return;
    const to = seekTo;
    seekTo = null;
    seekAt = performance.now();
    if (engine.seek(to)) {
      mascot.clearNotes();
      prefs.position = to;
      savePrefs(prefs);
    }
    sync();
  }

  // ---------- State ----------

  function snapshot(): LofiState {
    const pos = engine.position();
    const live = engine.status !== "stopped" && pos.total > 0;
    return {
      status: engine.status,
      track: current ? trackInfo(current) : null,
      mood: listMood,
      // A seek that is still on its way counts already, so the bar does not jump back.
      elapsed: live ? (seekTo ?? pos.elapsed) : resumeAt,
      total: live ? pos.total : current ? trackSeconds(current) : 0,
      at: Date.now(),
      prefs: { ...prefs, likes: [...prefs.likes] },
      saving,
      notice,
      other,
    };
  }

  let syncQueued = false;
  function sync() {
    updateMascot();
    if (syncQueued) return;
    syncQueued = true;
    queueMicrotask(() => {
      syncQueued = false;
      void emit(STATE_EVENT, snapshot()).catch(() => {});
    });
  }

  function say(text: string) {
    notice = text;
    window.clearTimeout(noticeTimer);
    noticeTimer = window.setTimeout(() => {
      notice = null;
      sync();
    }, 6000);
    sync();
  }

  // ---------- The mascot ----------

  const otherMusic = () => !!other && other.playing && other.music && prefs.others && !host.watching();

  /** Until then the mascot sways along to a music app in front (Notice what I do). */
  let alongUntil = 0;
  let alongTimer = 0;
  function listenAlong(ms: number) {
    alongUntil = performance.now() + ms;
    window.clearTimeout(alongTimer);
    alongTimer = window.setTimeout(updateMascot, ms + 20);
    updateMascot();
  }

  function updateMascot() {
    if (engine.status === "playing") {
      window.clearTimeout(danceTimer);
      danceTimer = 0;
      mascot.setMusic(true, () => {
        const c = engine.clock();
        return c ? { ...c, time: engine.heardTime() } : null;
      });
    } else if (otherMusic()) {
      mascot.setMusic(true);
      if (!danceTimer) danceSoon(900);
    } else if (performance.now() < alongUntil) {
      window.clearTimeout(danceTimer);
      danceTimer = 0;
      mascot.setMusic(true);
    } else {
      window.clearTimeout(danceTimer);
      danceTimer = 0;
      mascot.setMusic(false);
    }
  }

  /** Music from another player: a short dance now and then, between stretches of bobbing along. */
  function danceSoon(ms: number) {
    window.clearTimeout(danceTimer);
    danceTimer = window.setTimeout(() => {
      danceTimer = 0;
      if (!otherMusic() || engine.status === "playing") return;
      if (host.free() && !host.calm() && !host.reduced()) host.move("dance");
      danceSoon(45000 + Math.random() * 40000);
    }, ms);
  }

  // The mascot stops singing while it naps; the tune goes to an instrument until it wakes.
  // The same slow timer remembers how far into the track you are.
  let ticks = 0;
  window.setInterval(() => {
    if (engine.status !== "playing") return;
    const want = prefs.sing && !host.asleep();
    if (engine.singing !== want) engine.setSing(want);
    if (++ticks % 4 === 0) rememberPlace();
  }, 1500);

  function rememberPlace() {
    if (engine.status === "stopped") return;
    prefs.position = engine.position().elapsed;
    savePrefs(prefs);
  }

  // ---------- Save as audio file ----------

  async function save() {
    const track = current ?? tracksFor(listMood, prefs.likes)[0];
    if (saving !== null || !track) return;
    // Busy from the moment the dialog opens, so the mini player stays put behind it.
    saving = 0;
    sync();
    let path: string | null = null;
    try {
      path = await invoke<string | null>("lofi_pick_save_path", { name: `${track.name} (Hatchling).wav` });
    } catch {
      path = null;
      notice = "The file could not be saved.";
    }
    if (!path) {
      saving = null;
      return notice ? say(notice) : sync();
    }
    try {
      const audio = await renderTrack(track, { ...performOptions(), sing: prefs.sing }, (f) => {
        const step = Math.floor(f * 50) / 50;
        if (step !== saving) {
          saving = step;
          sync();
        }
      });
      const wav = encodeWav(audio);
      await invoke("lofi_write_wav", wav);
      say(`Saved ${track.name} as an audio file.`);
    } catch {
      say("The file could not be saved.");
    } finally {
      saving = null;
      sync();
    }
  }

  // ---------- Commands ----------

  function command(cmd: LofiCmd) {
    switch (cmd.type) {
      case "hello":
        return sync();
      case "play":
        return void play(cmd.id);
      case "pause":
        engine.pause();
        rememberPlace();
        return sync();
      case "toggle":
        if (engine.status === "playing") {
          engine.pause();
          rememberPlace();
        } else void play();
        return sync();
      case "next":
        return void next(true);
      case "prev":
        return void prev();
      case "seek":
        return seek(Number(cmd.position));
      case "repeat":
        if (!isRepeatMode(cmd.mode)) return;
        prefs.repeat = cmd.mode;
        queue.repeat = cmd.mode;
        savePrefs(prefs);
        return sync();
      case "stop":
        // Stop keeps the track ready, at its start.
        engine.stop();
        cue(current);
        return sync();
      case "mood":
        if (!isMoodChoice(cmd.mood)) return;
        prefs.mood = cmd.mood;
        // Choosing a mood by hand is a clear wish: it wins over the mood picked from what you are doing.
        activity = null;
        savePrefs(prefs);
        refill();
        if (!current || !queue.has(current.id)) {
          // The track that is on does not belong to the new mood: move on, or make its first track ready.
          if (engine.status === "playing") return void next(true);
          engine.stop();
          const first = queue.next(true);
          cue(first ? (trackById(first.id) ?? null) : null);
        }
        return sync();
      case "volume":
        prefs.volume = Math.max(0, Math.min(1, Number(cmd.value) || 0));
        engine.setVolume(prefs.volume);
        savePrefs(prefs);
        return sync();
      case "sing":
        prefs.sing = !!cmd.on;
        engine.setSing(prefs.sing && !host.asleep());
        if (!prefs.sing) mascot.clearNotes();
        savePrefs(prefs);
        return sync();
      case "ambience":
        if (!["track", "rain", "cafe", "vinyl", "none"].includes(cmd.value)) return;
        prefs.ambience = cmd.value;
        engine.setAmbience(prefs.ambience);
        savePrefs(prefs);
        return sync();
      case "shuffle":
        prefs.shuffle = !!cmd.on;
        queue.setShuffle(prefs.shuffle);
        savePrefs(prefs);
        return sync();
      case "follow":
        prefs.follow = !!cmd.on;
        if (!prefs.follow) activity = null;
        savePrefs(prefs);
        return sync();
      case "others":
        prefs.others = !!cmd.on;
        savePrefs(prefs);
        void invoke("media_watch", { on: prefs.others }).catch(() => {});
        if (!prefs.others) other = null;
        return sync();
      case "like": {
        const id = cmd.id ?? current?.id;
        if (!id || !trackById(id)) return;
        const liked = prefs.likes.includes(id);
        const on = cmd.on ?? !liked;
        if (on && !liked) prefs.likes.push(id);
        if (!on && liked) prefs.likes = prefs.likes.filter((x) => x !== id);
        savePrefs(prefs);
        // The liked list is the queue while Liked is the mood.
        if (listMood === "liked") refill();
        return sync();
      }
      case "activity":
        return void setMood(cmd.mood);
      case "save":
        return void save();
    }
  }

  function setMood(name: string): boolean {
    if (!isMood(name)) return false;
    activity = name;
    if (prefs.follow) {
      // Nothing is on: the new mood can be the list now. While a track plays it waits for the next one.
      if (engine.status !== "playing" && mood() !== listMood) {
        refill();
        if (!current || !queue.has(current.id)) {
          engine.stop();
          const first = queue.next(true);
          cue(first ? (trackById(first.id) ?? null) : null);
        }
      }
      sync();
    }
    return true;
  }

  void listen<LofiCmd>(CMD_EVENT, (e) => {
    if (e.payload && typeof e.payload === "object" && typeof e.payload.type === "string") command(e.payload);
  });

  void listen<NowPlaying | null>(MEDIA_EVENT, (e) => {
    const next = prefs.others ? e.payload : null;
    const key = next ? `${next.playing}|${next.music}|${next.title}|${next.artist}|${next.app}` : "";
    if (key === otherKey) return;
    const newSong = !!next && next.playing && next.music && (!other || other.title !== next.title || !other.playing);
    other = next;
    otherKey = key;
    // A new song elsewhere: a little dance to greet it.
    if (newSong && engine.status !== "playing" && danceTimer) danceSoon(600);
    sync();
  });
  void invoke("media_watch", { on: prefs.others }).catch(() => {});

  handle = {
    grooving: () => mascot.grooving,
    togglePlayer: () => void invoke("lofi_player", { open: null }).catch(() => {}),
    openPlayer(andPlay = false) {
      if (andPlay && engine.status !== "playing") void play();
      void invoke("lofi_player", { open: true }).catch(() => {});
    },
    command,
    setActivityMood: setMood,
    state: snapshot,
    listenAlong,
  };
  return handle;
}
