/**
 * Lofi with your mascot, as it runs in the mascot window: the engine, the queue, the saved
 * choices, the mascot's part in it (headphones, groove, singing mouth) and the link to the mini
 * player, the settings window and the tray. Also follows music from other players through the
 * system media controls: their song shows in the mini player and the mascot grooves along.
 */
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { LofiEngine } from "./engine";
import { MascotMusic, type MascotHost } from "./mascot";
import {
  CMD_EVENT,
  MEDIA_EVENT,
  STATE_EVENT,
  isMoodChoice,
  type LofiCmd,
  type LofiPrefs,
  type LofiState,
  type MoodChoice,
  type NowPlaying,
  type TrackInfo,
} from "./protocol";
import { encodeWav, renderTrack } from "./render";
import { loadPrefs, savePrefs } from "./store";
import { TRACKS, isMood, trackById, tracksInMood, type Mood, type TrackRecipe } from "./tracks";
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
}

const info = (t: TrackRecipe): TrackInfo => ({ id: t.id, name: t.name, mood: t.mood, key: `${t.key} ${t.mode}`, tempo: t.tempo });

let handle: LofiHandle | null = null;

/** The same as `LofiHandle.setActivityMood`, for code that does not hold the handle. */
export function setActivityMood(mood: string): boolean {
  return handle?.setActivityMood(mood) ?? false;
}

export function startLofi(host: LofiHost): LofiHandle {
  const prefs: LofiPrefs = loadPrefs();
  const mascot = new MascotMusic(host);
  let current: TrackRecipe | null = null;
  let activity: Mood | null = null;
  let saving: number | null = null;
  let notice: string | null = null;
  let noticeTimer = 0;
  let other: NowPlaying | null = null;
  let otherKey = "";
  let danceTimer = 0;
  /** Tracks played, newest last (for Previous). */
  const history: string[] = [];
  /** The shuffle bag: ids still to play in this round. */
  let bag: string[] = [];
  let bagFor = "";

  const engine = new LofiEngine({
    onStatus: () => sync(),
    onSung: (n) => mascot.sung(n),
    onEnded: () => void advance(1),
  });
  engine.setVolume(prefs.volume);

  // ---------- Queue ----------

  const mood = (): MoodChoice => (prefs.follow && activity ? activity : prefs.mood);

  function pool(): readonly TrackRecipe[] {
    const m = mood();
    if (m === "liked") {
      const liked = TRACKS.filter((t) => prefs.likes.includes(t.id));
      return liked.length ? liked : TRACKS;
    }
    return m === "all" ? TRACKS : tracksInMood(m);
  }

  function pickNext(): TrackRecipe {
    const list = pool();
    if (!prefs.shuffle) {
      const i = current ? list.findIndex((t) => t.id === current!.id) : -1;
      return list[(i + 1) % list.length];
    }
    const key = `${mood()}:${list.length}`;
    if (bagFor !== key || bag.length === 0) {
      bagFor = key;
      bag = list.map((t) => t.id);
      for (let i = bag.length - 1; i > 0; i--) {
        const j = Math.floor(Math.random() * (i + 1));
        [bag[i], bag[j]] = [bag[j], bag[i]];
      }
      // Never the same track twice in a row across two rounds.
      if (bag.length > 1 && bag[bag.length - 1] === current?.id) bag.unshift(bag.pop()!);
    }
    return trackById(bag.pop()!) ?? list[0];
  }

  const performOptions = () => ({
    sing: prefs.sing && !host.asleep(),
    ambience: prefs.ambience,
    voice: voiceFor(host.el.recipe as unknown as MascotLike | null),
  });

  async function start(track: TrackRecipe, remember = true) {
    if (current && remember && current.id !== track.id) {
      history.push(current.id);
      if (history.length > 40) history.shift();
    }
    current = track;
    prefs.last = track.id;
    savePrefs(prefs);
    mascot.clearNotes();
    try {
      await engine.play(track, performOptions());
    } catch {
      say("Sound is not available on this computer.");
    }
    sync();
  }

  async function advance(dir: 1 | -1) {
    if (dir === -1) {
      const id = history.pop();
      const back = id ? trackById(id) : undefined;
      if (back) return start(back, false);
      if (current) return start(current, false);
    }
    return start(pickNext());
  }

  async function play(id?: string) {
    const chosen = id ? trackById(id) : undefined;
    if (chosen) return start(chosen);
    if (engine.status === "paused" && (await engine.resume())) return sync();
    if (engine.status === "playing") return;
    const last = prefs.last ? trackById(prefs.last) : undefined;
    const list = pool();
    return start(last && list.some((t) => t.id === last.id) ? last : pickNext());
  }

  // ---------- State ----------

  function snapshot(): LofiState {
    const pos = engine.position();
    return {
      status: engine.status,
      track: current ? info(current) : null,
      elapsed: pos.elapsed,
      total: pos.total,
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
  window.setInterval(() => {
    if (engine.status !== "playing") return;
    const want = prefs.sing && !host.asleep();
    if (engine.singing !== want) engine.setSing(want);
  }, 1500);

  // ---------- Save as audio file ----------

  async function save() {
    const track = current ?? (prefs.last ? trackById(prefs.last) : undefined) ?? pool()[0];
    if (saving !== null || !track) return;
    // Busy from the moment the dialog opens, so the mini player stays put behind it.
    saving = 0;
    sync();
    let path: string | null = null;
    try {
      path = await invoke<string | null>("lofi_pick_save_path", { name: `${track.name} (Hatchling lofi).wav` });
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
        return sync();
      case "toggle":
        if (engine.status === "playing") engine.pause();
        else void play();
        return sync();
      case "next":
        return void advance(1);
      case "prev":
        return void advance(-1);
      case "stop":
        engine.stop();
        return sync();
      case "mood":
        if (!isMoodChoice(cmd.mood)) return;
        prefs.mood = cmd.mood;
        // Choosing a mood by hand is a clear wish: it wins over the mood picked from what you are doing.
        activity = null;
        bag = [];
        savePrefs(prefs);
        if (current && !pool().some((t) => t.id === current!.id)) {
          // The track that is on does not belong to the new mood: move on (or start fresh on the next play).
          if (engine.status === "playing") return void advance(1);
          engine.stop();
          current = null;
          prefs.last = null;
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
        bag = [];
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
    if (prefs.follow) sync();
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
  };
  return handle;
}
