/**
 * Plays a composed song on an audio context by scheduling its notes a little ahead of time.
 * The same class drives live playback (the engine calls `scheduleUntil` from a slow timer) and
 * offline rendering (the renderer calls it between chunks), so both sound identical.
 */
import type { Song, SungNote } from "./compose";
import { Master, soundOf, TrackBus } from "./synth";
import type { Ambience } from "./tracks";
import { Voice, vowelOf, type VoiceProfile } from "./voice";
import type { Vowel } from "./compose";

export interface PerformOptions {
  /** The mascot sings the tune. When off, the lead instrument plays it. */
  sing: boolean;
  /** "track" uses the track's own ambience. */
  ambience: Ambience | "track" | "vinyl";
  voice: VoiceProfile;
}

/** A sung note as it will be heard, for the mascot's mouth. Times are audio context seconds. */
export interface Sung {
  when: number;
  end: number;
  vowel: Vowel;
  /** The vowel the mouth drifts to on a long note, and when. */
  glide: Vowel | null;
  glideAt: number;
  backing: boolean;
}

/** Silence before the first beat: the needle finds the groove. */
const LEAD_IN = 0.7;
/** Ring out after the last beat. */
const TAIL = 3;

export class Performance {
  readonly song: Song;
  /** Audio context time of beat 0. */
  readonly t0: number;
  /** Audio context time when the track is over. */
  readonly end: number;
  readonly spb: number;
  private bus: TrackBus;
  private voice: Voice | null = null;
  private master: Master;
  private profile: VoiceProfile;
  private sing: boolean;
  private cursor = { keys: 0, pad: 0, bass: 0, drums: 0, melody: 0, lead: 0 };
  private stopped = false;
  private wrapped = false;
  /** Called for each sung note as it is scheduled. */
  onSung: ((s: Sung) => void) | null = null;

  constructor(master: Master, song: Song, opts: PerformOptions, startAt: number) {
    this.song = song;
    this.spb = 60 / song.bpm;
    this.t0 = startAt + LEAD_IN;
    this.end = this.t0 + song.beats * this.spb + TAIL;
    this.bus = new TrackBus(master, soundOf(song.recipe, opts.ambience));
    this.bus.start(startAt);
    this.master = master;
    this.profile = opts.voice;
    this.sing = opts.sing;
    if (opts.sing) this.voice = new Voice(master.ctx, this.bus.voiceIn, master.noise, opts.voice, startAt);
  }

  /** Turn the singing on or off while the track plays. Notes already scheduled are not changed. */
  setSing(on: boolean) {
    if (on === this.sing || this.stopped) return;
    this.sing = on;
    const ctx = this.master.ctx;
    if (on && !this.voice) this.voice = new Voice(ctx, this.bus.voiceIn, this.master.noise, this.profile, ctx.currentTime);
    this.bus.voiceIn.gain.setTargetAtTime(on ? 1 : 0, ctx.currentTime, 0.05);
  }

  /** Change the ambience while the track plays. */
  setAmbience(choice: PerformOptions["ambience"]) {
    if (this.stopped || this.wrapped) return;
    this.bus.setBeds(soundOf(this.song.recipe, choice), this.master.ctx.currentTime);
  }

  /** Seconds of music in this performance, lead in and tail included. */
  get seconds(): number {
    return LEAD_IN + this.song.beats * this.spb + TAIL;
  }

  /** The beat (may be a fraction, may be negative in the lead in) at an audio context time. */
  beatAt(time: number): number {
    return (time - this.t0) / this.spb;
  }

  private at(beat: number, dt = 0): number {
    return this.t0 + beat * this.spb + dt;
  }

  /** Schedule every note that starts before `time` (audio context seconds). */
  scheduleUntil(time: number) {
    if (this.stopped) return;
    const { song, bus, spb, cursor } = this;
    const beat = this.beatAt(time);

    for (; cursor.drums < song.drums.length && song.drums[cursor.drums].t < beat; cursor.drums++) {
      const d = song.drums[cursor.drums];
      bus.drum(d.kind, this.at(d.t, d.dt), d.vel);
    }
    for (; cursor.bass < song.bass.length && song.bass[cursor.bass].t < beat; cursor.bass++) {
      const n = song.bass[cursor.bass];
      bus.bass(this.at(n.t, n.dt), n.dur * spb, n.midi, n.vel);
    }
    for (; cursor.keys < song.keys.length && song.keys[cursor.keys].t < beat; cursor.keys++) {
      const n = song.keys[cursor.keys];
      bus.key(this.at(n.t, n.dt), n.dur * spb, n.midi, n.vel);
    }
    for (; cursor.pad < song.pad.length && song.pad[cursor.pad].t < beat; cursor.pad++) {
      const p = song.pad[cursor.pad];
      for (const midi of p.notes) bus.padNote(this.at(p.t), p.dur * spb, midi, p.vel);
    }
    for (; cursor.lead < song.lead.length && song.lead[cursor.lead].t < beat; cursor.lead++) {
      const n = song.lead[cursor.lead];
      bus.leadNote(this.at(n.t, n.dt), n.dur * spb, n.midi, n.vel);
    }
    for (; cursor.melody < song.melody.length && song.melody[cursor.melody].t < beat; cursor.melody++) {
      const i = cursor.melody;
      const n = song.melody[i];
      const when = this.at(n.t);
      if (!this.sing || !this.voice) {
        // Not singing: the lead instrument carries the tune an octave up, and skips the held notes.
        if (!n.backing) bus.leadNote(when, Math.min(n.dur, 1.5) * spb, n.midi + 12, n.vel * 0.8);
        continue;
      }
      const next: SungNote | undefined = song.melody[i + 1];
      const tied = !!next && next.legato;
      let dur = n.dur * spb;
      if (next) {
        const gap = this.at(next.t) - when;
        // A tied note runs right up to the next; any other leaves room for its release.
        dur = tied ? gap : Math.min(dur, gap - 0.04);
      }
      if (dur < 0.05) continue;
      this.voice.sing(n, when, dur, tied);
      this.onSung?.({
        when,
        end: when + dur,
        vowel: vowelOf(n.syl),
        glide: n.glide,
        glideAt: when + dur * 0.6,
        backing: n.backing,
      });
    }
    if (this.done) this.wrap();
  }

  /** Once the last note is scheduled, fade the beds and the tails out towards the end. */
  private wrap() {
    if (this.wrapped) return;
    this.wrapped = true;
    this.bus.stop(this.end - 2.4, 2);
    this.voice?.stop(this.end + 0.6);
  }

  /** True once every note has been scheduled. */
  get done(): boolean {
    const { song, cursor } = this;
    return (
      cursor.drums >= song.drums.length &&
      cursor.bass >= song.bass.length &&
      cursor.keys >= song.keys.length &&
      cursor.pad >= song.pad.length &&
      cursor.lead >= song.lead.length &&
      cursor.melody >= song.melody.length
    );
  }

  /** Fade the track out from `when` and release its nodes. */
  stop(when: number, fade = 0.4) {
    if (this.stopped) return;
    this.stopped = true;
    this.bus.stop(when, fade);
    this.voice?.stop(when + fade * 1.5 + 0.1);
  }
}
