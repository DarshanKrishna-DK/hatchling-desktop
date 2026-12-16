// Seeking: a performance started in the middle of a track plays exactly the notes the whole
// track has from that point on, at exactly the same moments.
import assert from "node:assert/strict";
import { test } from "node:test";
import { compose } from "../src/lofi/compose.ts";
import { Performance } from "../src/lofi/perform.ts";
import { Master } from "../src/lofi/synth.ts";
import { beatAt, clampPosition, clockText, firstFrom, LEAD_IN, originFor, positionOf, TAIL, timelineOf } from "../src/lofi/timeline.ts";
import { trackById } from "../src/lofi/tracks.ts";
import { DEFAULT_VOICE } from "../src/lofi/voice.ts";
import { FakeContext } from "./fake-audio.mjs";

const OPTS = { sing: false, ambience: "none", voice: DEFAULT_VOICE };

function perform(id, startAt, offset, sing = false) {
  const ctx = new FakeContext();
  const master = new Master(ctx);
  const song = compose(trackById(id), { voiceCentre: 65 });
  const perf = new Performance(master, song, { ...OPTS, sing }, startAt, offset);
  perf.scheduleUntil(perf.end + 10);
  return { ctx, perf, song };
}

test("timeline: positions and beats", () => {
  const tl = timelineOf(64, 120); // 64 beats at half a second each
  assert.equal(tl.spb, 0.5);
  assert.equal(tl.seconds, LEAD_IN + 32 + TAIL);
  assert.equal(beatAt(tl, LEAD_IN), 0);
  assert.equal(beatAt(tl, LEAD_IN + 10), 20);
  assert.equal(positionOf(tl, 20), LEAD_IN + 10);
  assert.ok(beatAt(tl, 0) < 0, "the lead in is before beat 0");
  assert.equal(clampPosition(tl, -4), 0);
  assert.equal(clampPosition(tl, 9999), tl.seconds);
  assert.equal(clampPosition(tl, 9999, 0.5), tl.seconds - 0.5);
  assert.equal(clampPosition(tl, NaN), 0);
  assert.equal(originFor(100, 30), 70);
});

test("timeline: the first event from a beat on", () => {
  const events = [0, 1, 1, 2, 4, 8].map((t) => ({ t }));
  assert.equal(firstFrom(events, -1), 0);
  assert.equal(firstFrom(events, 1), 1);
  assert.equal(firstFrom(events, 1.5), 3);
  assert.equal(firstFrom(events, 8), 5);
  assert.equal(firstFrom(events, 9), 6);
  assert.equal(firstFrom([], 3), 0);
});

test("timeline: the clock text", () => {
  assert.equal(clockText(0), "0:00");
  assert.equal(clockText(59.9), "0:59");
  assert.equal(clockText(125), "2:05");
  assert.equal(clockText(-3), "0:00");
});

test("a track from the top: the first beat is heard after the lead in, and it ends on time", () => {
  const { perf, song } = perform("sofa-weather", 5, 0);
  assert.equal(perf.origin, 5);
  assert.equal(perf.t0, 5 + LEAD_IN);
  assert.ok(Math.abs(perf.seconds - (LEAD_IN + (song.beats * 60) / song.bpm + TAIL)) < 1e-9);
  assert.ok(Math.abs(perf.end - (5 + perf.seconds)) < 1e-9);
  assert.equal(perf.positionAt(5), 0);
  assert.ok(Math.abs(perf.positionAt(65) - 60) < 1e-9);
  assert.equal(perf.positionAt(1e9), perf.seconds);
  assert.ok(perf.done);
});

test("a track plays the same way every time: the same sounds at the same moments", () => {
  for (const id of ["sofa-weather", "pocket-change", "night-light", "night-drive"]) {
    for (const sing of [false, true]) {
      const a = perform(id, 3, 0, sing).ctx.starts;
      const b = perform(id, 3, 0, sing).ctx.starts;
      assert.ok(a.length > 200, `${id} has ${a.length} sounds`);
      assert.deepEqual(b, a, `${id}${sing ? " (sung)" : ""} is the same on a second play`);
    }
  }
});

for (const id of ["sofa-weather", "desk-lamp", "second-wind", "little-waltz-in-a", "neon-puddles", "night-drive", "long-division"]) {
  test(`${id}: seeking plays the same notes at the same moments as the whole track`, () => {
    for (const offset of [0.3, 12.5, 61.234, 97, 140.75]) {
      const startAt = 1000;
      // The whole track, placed so that `offset` falls on the same clock time.
      const whole = perform(id, startAt - offset, 0);
      const part = perform(id, startAt, offset);
      assert.ok(Math.abs(part.perf.origin - whole.perf.origin) < 1e-9);
      assert.ok(Math.abs(part.perf.positionAt(startAt) - offset) < 1e-9, "the position right after a seek is the place asked for");
      assert.ok(Math.abs(part.perf.end - whole.perf.end) < 1e-9, "both end at the same moment");
      // Notes held across the seek point come back at `startAt` itself; everything else must match.
      const after = startAt + 1e-6;
      const want = whole.ctx.noteTimes(after);
      const got = part.ctx.noteTimes(after);
      assert.ok(want.length > 5, "there is music after the seek point");
      assert.equal(got.length, want.length, `${id} from ${offset} s: ${got.length} notes, the whole track has ${want.length} from there`);
      for (let i = 0; i < want.length; i++) assert.ok(Math.abs(got[i] - want[i]) < 1e-7, `${id} from ${offset} s: note ${i} is ${((got[i] - want[i]) * 1000).toFixed(3)} ms off`);
      // Nothing is scheduled in the past.
      assert.ok(part.ctx.noteTimes().every((t) => t >= startAt - 0.021), "no note starts before the seek");
    }
  });
}

test("a seek brings back the notes that hold across it: the pad is there at once", () => {
  const { ctx, song } = perform("long-division", 1000, 80);
  const tl = timelineOf(song.beats, song.bpm);
  const beat = beatAt(tl, 80);
  const held = song.pad.filter((p) => p.t < beat && p.t + p.dur > beat + 1).reduce((n, p) => n + p.notes.length, 0);
  assert.ok(held > 0, "a pad chord holds across the seek point");
  const atStart = ctx.starts.filter((s) => s.kind === "osc" && s.when === 1000).length;
  assert.ok(atStart >= held, `${atStart} notes come back at the seek point, ${held} pad notes hold across it`);
});

test("seeking past the end lands just before it, so the track can end and the next one start", () => {
  const { perf } = perform("sofa-weather", 1000, 99999);
  assert.ok(Math.abs(perf.positionAt(1000) - (perf.seconds - 0.5)) < 1e-9);
  assert.ok(perf.end - 1000 <= 0.5 + 1e-9);
});

test("with singing on, every sung note after a seek is one the whole track sings", () => {
  const sungOf = (startAt, offset) => {
    const ctx = new FakeContext();
    const song = compose(trackById("sofa-weather"), { voiceCentre: 65 });
    const perf = new Performance(new Master(ctx), song, { ...OPTS, sing: true }, startAt, offset);
    const sung = [];
    perf.onSung = (s) => sung.push(s);
    perf.scheduleUntil(perf.end + 10);
    return sung;
  };
  const whole = sungOf(1000 - 75, 0).filter((s) => s.when >= 1000 - 0.02);
  const part = sungOf(1000, 75);
  assert.ok(part.length > 20);
  assert.equal(part.length, whole.length);
  for (let i = 0; i < part.length; i++) {
    assert.ok(Math.abs(part[i].when - whole[i].when) < 1e-7);
    assert.ok(Math.abs(part[i].end - whole[i].end) < 1e-7);
    assert.equal(part[i].vowel, whole[i].vowel);
  }
});
