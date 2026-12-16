/**
 * Plays a composed song on an audio context by scheduling its notes a little ahead of time.
 * The same class drives live playback (the engine calls `scheduleUntil` from a slow timer) and
 * offline rendering (the renderer calls it between chunks), so both sound identical.
 * A performance can start anywhere in the track (`offset`), which is how seeking works: the
 * song is the same list of notes every time, so starting at 1:30 plays exactly what 1:30 holds.
 */
import type { Song, SungNote } from "./compose";
import { Master, soundOf, TrackBus } from "./synth";
import { beatAt, clampPosition, firstFrom, LEAD_IN, originFor, timelineOf, type Timeline } from "./timeline";
import type { Ambience, LeadKind } from "./tracks";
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

/**
 * How strongly each lead instrument plays the tune when the mascot is not singing it, set from
 * renders so the tune sits just above the chords whatever plays it.
 */
const TUNE: Record<LeadKind, number> = { kalimba: 1.5, bell: 1.45, glass: 1.5, sax: 0.54, synth: 1.25, whistle: 1.5, grand: 1.35, felt: 1.35 };

/** Notes that start this close before a seek point are still played, so a beat is not lost. */
const GRACE = 0.02;
/** No note is pushed or dragged from its beat by more than this many seconds. */
const LOOSE = 0.3;

export class Performance {
  readonly song: Song;
  readonly timeline: Timeline;
  /** Audio context time of position 0 (it is in the past after a seek). */
  readonly origin: number;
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
  private cursor = { keys: 0, pad: 0, bass: 0, drums: 0, melody: 0, lead: 0, arp: 0 };
  /** Notes that would start before this moment are left out (they are before a seek point). */
  private floor = -Infinity;
  private stopped = false;
  private wrapped = false;
  /** Called for each sung note as it is scheduled. */
  onSung: ((s: Sung) => void) | null = null;

  /** `offset` is where in the track to start, in seconds from its beginning. */
  constructor(master: Master, song: Song, opts: PerformOptions, startAt: number, offset = 0) {
    this.song = song;
    this.timeline = timelineOf(song.beats, song.bpm);
    this.spb = this.timeline.spb;
    const from = clampPosition(this.timeline, offset, 0.5);
    this.origin = originFor(startAt, from);
    this.t0 = this.origin + LEAD_IN;
    this.end = this.origin + this.timeline.seconds;
    this.bus = new TrackBus(master, soundOf(song.recipe, opts.ambience));
    this.bus.start(startAt, from > 0 ? 0.4 : 1.2);
    this.master = master;
    this.profile = opts.voice;
    this.sing = opts.sing;
    if (opts.sing) this.voice = new Voice(master.ctx, this.bus.voiceIn, master.noise, opts.voice, startAt);
    if (from > 0) this.enter(startAt, beatAt(this.timeline, from));
  }

  /**
   * Start in the middle: skip every note that began before `beat`, and bring back the ones
   * that hold (the pad, a long bass note) so the track is not hollow until the next chord.
   */
  private enter(startAt: number, beat: number) {
    const { song, cursor, spb, bus } = this;
    // A note may be pushed a little late or early from its beat (`dt`), so the search starts
    // a little before the seek point and each note is then judged by the moment it sounds.
    this.floor = startAt - GRACE;
    const edge = beat - LOOSE / spb;
    cursor.keys = firstFrom(song.keys, edge);
    cursor.pad = firstFrom(song.pad, beat - GRACE / spb);
    cursor.bass = firstFrom(song.bass, edge);
    cursor.drums = firstFrom(song.drums, edge);
    cursor.melody = firstFrom(song.melody, beat - GRACE / spb);
    cursor.lead = firstFrom(song.lead, edge);
    cursor.arp = firstFrom(song.arp, edge);
    for (let i = cursor.pad - 1; i >= 0 && i >= cursor.pad - 6; i--) {
      const p = song.pad[i];
      const left = (p.t + p.dur - beat) * spb;
      if (left > 0.4) for (const midi of p.notes) bus.padNote(startAt, left, midi, p.vel);
    }
    const held = song.bass[cursor.bass - 1];
    if (held) {
      const left = (held.t + held.dur - beat) * spb;
      // Only a held note comes back: a short one would land off the beat.
      if (left > 0.6 && held.dur * spb > 1.5) bus.bass(startAt, left, held.midi, held.vel * 0.85);
    }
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
    return this.timeline.seconds;
  }

  /** Seconds into the track at an audio context time. */
  positionAt(time: number): number {
    return Math.max(0, Math.min(this.timeline.seconds, time - this.origin));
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
    const { song, bus, spb, cursor, floor } = this;
    const beat = this.beatAt(time);
    const recipe = song.recipe;

    for (; cursor.drums < song.drums.length && song.drums[cursor.drums].t < beat; cursor.drums++) {
      const d = song.drums[cursor.drums];
      const when = this.at(d.t, d.dt);
      if (when >= floor) bus.drum(d.kind, when, d.vel, d.kind === "riser" ? 2 * song.meter * spb : 0);
    }
    for (; cursor.bass < song.bass.length && song.bass[cursor.bass].t < beat; cursor.bass++) {
      const n = song.bass[cursor.bass];
      const when = this.at(n.t, n.dt);
      if (when >= floor) bus.bass(when, n.dur * spb, n.midi, n.vel);
    }
    for (; cursor.keys < song.keys.length && song.keys[cursor.keys].t < beat; cursor.keys++) {
      const n = song.keys[cursor.keys];
      const when = this.at(n.t, n.dt);
      if (when >= floor) bus.key(when, n.dur * spb, n.midi, n.vel);
    }
    for (; cursor.arp < song.arp.length && song.arp[cursor.arp].t < beat; cursor.arp++) {
      const n = song.arp[cursor.arp];
      const when = this.at(n.t, n.dt);
      if (when >= floor) bus.arp(when, n.dur * spb, n.midi, n.vel);
    }
    for (; cursor.pad < song.pad.length && song.pad[cursor.pad].t < beat; cursor.pad++) {
      const p = song.pad[cursor.pad];
      for (const midi of p.notes) bus.padNote(this.at(p.t), p.dur * spb, midi, p.vel);
    }
    for (; cursor.lead < song.lead.length && song.lead[cursor.lead].t < beat; cursor.lead++) {
      const n = song.lead[cursor.lead];
      const when = this.at(n.t, n.dt);
      if (when >= floor) bus.leadNote(when, n.dur * spb, n.midi, n.vel);
    }
    // A saxophone plays the tune where the voice would sing it; the other leads play it an octave up.
    const lift = recipe.lead === "sax" ? 0 : 12;
    const hold = recipe.lead === "sax" || recipe.lead === "synth" || recipe.lead === "whistle" ? 3 : 1.5;
    for (; cursor.melody < song.melody.length && song.melody[cursor.melody].t < beat; cursor.melody++) {
      const i = cursor.melody;
      const n = song.melody[i];
      const when = this.at(n.t);
      const singing = this.sing && !!this.voice;
      // Not singing: the lead instrument carries the tune, and skips the held notes. Some
      // genres (solo piano) play the tune either way, and the mascot sings along with it.
      if (!n.backing && (!singing || recipe.double)) bus.leadNote(when, Math.min(n.dur, hold) * spb, n.midi + lift, n.vel * (singing ? 0.7 : TUNE[recipe.lead]));
      if (!singing) continue;
      const next: SungNote | undefined = song.melody[i + 1];
      const tied = !!next && next.legato;
      let dur = n.dur * spb;
      if (next) {
        const gap = this.at(next.t) - when;
        // A tied note runs right up to the next; any other leaves room for its release.
        dur = tied ? gap : Math.min(dur, gap - 0.04);
      }
      if (dur < 0.05) continue;
      this.voice!.sing(recipe.double ? { ...n, vel: n.vel * 0.8 } : n, when, dur, tied);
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
      cursor.arp >= song.arp.length &&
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
