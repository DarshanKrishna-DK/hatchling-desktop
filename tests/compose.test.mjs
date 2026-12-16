// The composer: the same recipe always gives the same song, and the song is well formed.
import assert from "node:assert/strict";
import { test } from "node:test";
import { compose } from "../src/lofi/compose.ts";
import { MOODS, TRACKS, tracksInMood } from "../src/lofi/tracks.ts";

const PARTS = ["keys", "pad", "bass", "drums", "melody", "lead", "arp"];
const songs = new Map(TRACKS.map((t) => [t.id, compose(t, { voiceCentre: 65 })]));
const strip = (song) => JSON.stringify({ ...song, recipe: song.recipe.id });

test("the same recipe gives the same song, note for note", () => {
  for (const t of TRACKS) assert.equal(strip(compose(t, { voiceCentre: 65 })), strip(songs.get(t.id)), t.name);
});

test("no two tracks are the same song", () => {
  const seen = new Map();
  for (const t of TRACKS) {
    const s = songs.get(t.id);
    const print = JSON.stringify([s.keys.slice(0, 40), s.melody.slice(0, 40), s.bass.slice(0, 40), s.arp.slice(0, 40), s.pad.slice(0, 8)]);
    assert.ok(!seen.has(print), `${t.name} starts exactly like ${seen.get(print)}`);
    seen.set(print, t.name);
  }
});

test("every part is in time order, inside the song, with sane notes", () => {
  for (const t of TRACKS) {
    const s = songs.get(t.id);
    for (const part of PARTS) {
      let last = -Infinity;
      for (const e of s[part]) {
        assert.ok(Number.isFinite(e.t) && e.t >= 0 && e.t < s.beats + 1e-6, `${t.name} ${part}: a note at beat ${e.t} of ${s.beats}`);
        assert.ok(e.t >= last - 1e-9, `${t.name} ${part}: out of order at beat ${e.t}`);
        last = e.t;
        assert.ok(Number.isFinite(e.vel) && e.vel > 0 && e.vel <= 1.3, `${t.name} ${part}: velocity ${e.vel}`);
        if ("dur" in e) assert.ok(Number.isFinite(e.dur) && e.dur > 0, `${t.name} ${part}: length ${e.dur}`);
        const notes = "notes" in e ? e.notes : "midi" in e ? [e.midi] : [];
        for (const m of notes) assert.ok(Number.isInteger(m) && m >= 24 && m <= 96, `${t.name} ${part}: note ${m}`);
      }
    }
  }
});

test("the sections fill the song: an intro, eight bar sections, an outro", () => {
  for (const t of TRACKS) {
    const s = songs.get(t.id);
    assert.equal(s.sections[0].kind, "I", `${t.name} starts with an intro`);
    assert.equal(s.sections.at(-1).kind, "O", `${t.name} ends with an outro`);
    let bar = 0;
    for (const sec of s.sections) {
      assert.equal(sec.bar, bar, `${t.name}: sections follow each other`);
      bar += sec.bars;
    }
    assert.equal(bar * s.meter, s.beats, `${t.name}: the sections add up to the song`);
    const kinds = new Set(s.sections.map((x) => x.kind));
    assert.ok(kinds.size >= 4, `${t.name} has at least four kinds of section (${[...kinds].join(" ")})`);
    // Something changes at least every sixteen bars.
    for (let i = 2; i < s.sections.length; i++) {
      const [a, b, c] = [s.sections[i - 2], s.sections[i - 1], s.sections[i]];
      assert.ok(!(a.kind === b.kind && b.kind === c.kind && a.level === b.level && b.level === c.level), `${t.name}: three sections in a row are the same`);
    }
  }
});

test("the voice has a tune it can sing: within an octave and a half around its centre", () => {
  for (const t of TRACKS) {
    const s = songs.get(t.id);
    assert.ok(s.melody.length > 0, `${t.name} has a tune`);
    for (const n of s.melody) assert.ok(n.midi >= 65 - 10 && n.midi <= 65 + 10, `${t.name}: sung note ${n.midi}`);
  }
});

test("drums only where the track has a kit", () => {
  for (const t of TRACKS) {
    const s = songs.get(t.id);
    if (t.drums === "none") assert.equal(s.drums.length, 0, `${t.name} has no drums`);
    else assert.ok(s.drums.length > 50, `${t.name} has drums`);
  }
});

test("each mood is written its own way", () => {
  const per = (mood, f) => tracksInMood(mood).map((t) => f(songs.get(t.id), t));
  const perMinute = (s, part) => s[part].length / ((s.beats * 60) / s.bpm / 60);
  // Deep work has no tune to follow: a few long notes, far fewer than a mood with a melody.
  for (const n of per("Deep work", (s) => perMinute(s, "melody"))) assert.ok(n < 10, `Deep work: ${n.toFixed(1)} sung notes a minute`);
  for (const n of per("Happy", (s) => perMinute(s, "melody"))) assert.ok(n > 30, `Happy: ${n.toFixed(1)} sung notes a minute`);
  // Energy is four on the floor: a kick on every beat of a full section.
  for (const [s, t] of per("Energy", (s, t) => [s, t])) {
    const full = s.sections.find((x) => x.kind === "V" && x.level === 3);
    assert.ok(full, `${t.name} has a full section`);
    const from = full.bar * s.meter;
    for (let beat = from; beat < from + 16; beat++) assert.ok(s.drums.some((d) => d.kind === "kick" && Math.abs(d.t - beat) < 1e-6), `${t.name}: no kick on beat ${beat}`);
  }
  // Happy has claps, Late night has brushes and a ride, Synthwave has the snare on two and four.
  for (const s of per("Happy", (s) => s)) assert.ok(s.drums.some((d) => d.kind === "clap"));
  for (const s of per("Late night", (s) => s)) assert.ok(s.drums.some((d) => d.kind === "brush") && s.drums.some((d) => d.kind === "ride"));
  // A waltz is in three.
  assert.equal(songs.get("little-waltz-in-a").meter, 3);
  // Sleepy and Focus are sparse: far fewer notes a minute than Energy.
  const density = (mood) => per(mood, (s) => PARTS.reduce((n, p) => n + s[p].length, 0) / ((s.beats * 60) / s.bpm / 60)).reduce((a, b) => a + b, 0) / 6;
  assert.ok(density("Sleepy") < density("Chill"), "Sleepy is sparser than Chill");
  assert.ok(density("Chill") < density("Energy"), "Chill is sparser than Energy");
  assert.equal(MOODS.length, 11);
});
