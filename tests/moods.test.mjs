// Every mood keeps its promise: the tempo, the keys, the kind of music, the length.
import assert from "node:assert/strict";
import { test } from "node:test";
import { compose } from "../src/lofi/compose.ts";
import { trackSeconds } from "../src/lofi/form.ts";
import { isMoodChoice, moodForActivity, tracksFor } from "../src/lofi/protocol.ts";
import { GAINS } from "../src/lofi/gains.ts";
import { LEAD_IN, TAIL } from "../src/lofi/timeline.ts";
import { MOODS, MOOD_SPECS, TRACKS, isMood, trackById, tracksInMood } from "../src/lofi/tracks.ts";

/** The tracks of Desktop 0.3.0. Their ids must not change, so likes saved then still count. */
const FIRST_TRACKS =
  "desk-lamp margin-notes second-draft quiet-tabs sofa-weather slow-elevator cat-on-the-amp borrowed-sweater paper-lanterns window-seat umbrella-for-two grey-afternoon lemon-soda bicycle-bell balcony-plants market-morning night-light warm-socks counting-sheep last-page neon-puddles empty-tram two-a-m-toast streetlight-hum pocket-change good-news jelly-shoes sunday-pancakes long-division blueprint index-cards slow-river".split(
    " ",
  );

test("there are eleven moods with six tracks each", () => {
  assert.equal(MOODS.length, 11);
  for (const mood of MOODS) assert.equal(tracksInMood(mood).length, 6, `${mood} has six tracks`);
  assert.equal(TRACKS.length, 66);
});

test("track ids and names are unique, and every track of the first release is still here", () => {
  assert.equal(new Set(TRACKS.map((t) => t.id)).size, TRACKS.length);
  assert.equal(new Set(TRACKS.map((t) => t.name)).size, TRACKS.length);
  for (const id of FIRST_TRACKS) assert.ok(trackById(id), `${id} is still in the collection`);
});

for (const mood of MOODS) {
  const spec = MOOD_SPECS[mood];
  test(`${mood}: tempo, key and kind of music are what the mood promises`, () => {
    for (const t of tracksInMood(mood)) {
      assert.ok(t.tempo >= spec.tempo[0] && t.tempo <= spec.tempo[1], `${t.name}: ${t.tempo} bpm is outside ${spec.tempo[0]} to ${spec.tempo[1]}`);
      assert.ok(spec.modes.includes(t.mode), `${t.name}: ${t.mode} is not a mode of ${mood}`);
      assert.ok(spec.genres.includes(t.genre), `${t.name}: ${t.genre} is not a genre of ${mood}`);
      if (!spec.drums) assert.equal(t.drums, "none", `${t.name}: ${mood} has no drums`);
    }
  });
}

test("the moods sound different from each other: each has its own kind of music", () => {
  const genres = MOODS.map((m) => MOOD_SPECS[m].genres.join("+"));
  assert.equal(new Set(genres).size, MOODS.length);
});

test("what the brief asked of each mood", () => {
  const all = (mood, check, what) => {
    for (const t of tracksInMood(mood)) assert.ok(check(t), `${t.name} (${mood}): ${what}`);
  };
  const major = (t) => t.mode === "major" || t.mode === "lydian" || t.mode === "mixolydian";
  all("Focus", (t) => t.tempo >= 60 && t.tempo <= 80 && (t.keys === "felt" || t.keys === "grand") && t.drums === "none", "piano, 60 to 80 bpm, no drums");
  all("Deep work", (t) => t.padKind === "drone" && t.keys !== "stab", "drones");
  all("Chill", (t) => t.genre === "lofi" && t.swing > 0.5 && t.vinyl > 0 && t.drums !== "none", "lofi hip hop with swing and vinyl");
  assert.ok(tracksInMood("Chill").filter((t) => t.keys === "rhodes").length >= 3, "Chill is mostly electric piano");
  all("Rainy", (t) => t.ambience === "rain" && !major(t), "rain, minor or modal");
  all("Sunny", (t) => major(t) && t.tempo >= 100 && t.tempo <= 115 && (t.keys === "steel" || t.keys === "nylon"), "bright major, plucked strings, 100 to 115 bpm");
  all("Happy", (t) => major(t) && t.bass === "funk" && t.drums === "funk", "funk bass and a funk kit with claps");
  all("Late night", (t) => t.genre === "jazz" && t.drums === "brushes" && t.bass === "upright", "brushes and an upright bass");
  assert.ok(tracksInMood("Late night").filter((t) => t.lead === "sax").length >= 3, "Late night is mostly saxophone");
  all("Sleepy", (t) => t.tempo >= 48 && t.tempo <= 60 && t.drums === "none", "50 to 60 bpm, no drums");
  all("Energy", (t) => t.drums === "house" && t.tempo >= 120, "four on the floor");
  all("Classical", (t) => t.keys === "grand" && t.drums === "none" && t.pad <= 0.3, "solo piano");
  all("Synthwave", (t) => t.drums === "retro" && t.bass === "synth" && t.lead === "synth", "synths and the big snare");
});

test("every track is between two and four minutes long, and its length is known without writing it", () => {
  for (const t of TRACKS) {
    const song = compose(t, { voiceCentre: 65 });
    const seconds = LEAD_IN + (song.beats * 60) / song.bpm + TAIL;
    assert.ok(Math.abs(trackSeconds(t) - seconds) < 1e-6, `${t.name}: the quick length matches the written song`);
    assert.ok(seconds >= 120 && seconds <= 240, `${t.name} is ${Math.round(seconds)} s long`);
  }
});

test("every track has a loudness trim", () => {
  for (const t of TRACKS) {
    assert.equal(typeof GAINS[t.id], "number", `${t.name} has a trim in gains.ts`);
    assert.equal(t.gain, GAINS[t.id]);
  }
  for (const id of Object.keys(GAINS)) assert.ok(trackById(id), `gains.ts has a trim for ${id}, which is not a track`);
});

test("mood names: the tray, the player and Notice what I do agree on them", () => {
  for (const mood of MOODS) {
    assert.ok(isMood(mood));
    assert.ok(isMoodChoice(mood));
  }
  assert.ok(isMoodChoice("all") && isMoodChoice("liked"));
  assert.equal(isMood("Lofi"), false);
  for (const activity of ["coding", "writing", "designing", "reading", "browsing", "deep work", "evening", "winding down", "break", "workout"]) {
    const mood = moodForActivity(activity);
    assert.ok(mood && isMood(mood), `${activity} maps to a mood`);
  }
  assert.equal(moodForActivity("juggling"), null);
});

test("the list for a mood choice", () => {
  assert.equal(tracksFor("all", []).length, 66);
  assert.deepEqual(
    tracksFor("Chill", []).map((t) => t.mood),
    Array(6).fill("Chill"),
  );
  assert.deepEqual(
    tracksFor("liked", ["night-drive", "desk-lamp"]).map((t) => t.id),
    ["desk-lamp", "night-drive"],
  );
  // Nothing liked yet: Liked plays everything, so Play always has something to play.
  assert.equal(tracksFor("liked", []).length, 66);
});
