/**
 * The mascot and the music: headphones on while music plays, a soft bob and sway on the beat,
 * and a mouth that opens on the notes it sings.
 *
 * The headphones are a real accessory of the mascot rig ("headphones", head slot). They go on
 * by rebuilding the mascot on the same 3D stage with one accessory swapped, which keeps the
 * element's own rules (badge, mark) exactly as they were. Whatever the mascot normally wears on
 * its head comes back when the music stops.
 *
 * The groove is added after the rig's own animation each frame, so every move still plays as
 * designed. Reduced motion turns the bob and the mouth off; calm mode makes the bob smaller.
 */
import type { MascotEl } from "../shared";
import type { Vowel } from "./compose";
import type { Sung } from "./perform";

/** Accessories that sit where the headphones go. */
const HEAD_SLOT = new Set(["beret", "beanie", "cap", "top-hat", "crown", "headband", "flower", "leaf-sprout", "antenna", "headphones"]);
const HEADPHONES = { kind: "headphones", color: "#F4F1EA", secondaryColor: "#2B2B33" };
/** Keep the headphones on this long after the music stops, so a skipped track does not flap them. */
const TAKE_OFF_MS = 2600;
/** The mouth starts to open this long before the note is heard: the face takes a moment to change. */
const MOUTH_LEAD = 0.07;

interface Obj {
  position: { x: number; y: number; z: number };
  scale: { x: number; y: number; z: number };
  rotation: { y: number };
  rotateX(angle: number): unknown;
  rotateZ(angle: number): unknown;
  updateMatrixWorld(force?: boolean): void;
}

interface FaceParts {
  key: string;
  cfg: Record<string, unknown>;
  group: unknown;
  eyeL: unknown;
  eyeR: unknown;
  openL: boolean;
  openR: boolean;
  fade: unknown[];
}

interface FaceLike {
  readonly expression: string;
  setExpression(key: string, ease?: boolean): void;
  parts?: Map<string, FaceParts>;
  parts_?(key: string): FaceParts;
}

interface RigLike {
  update(dt: number): void;
  readonly state: string;
  root: Obj;
  skeleton?: { update(): void };
  face?: FaceLike;
  rig?: { bones?: { body?: Obj; head?: Obj } };
  on?(event: "done", fn: (state: string) => void): unknown;
}

interface RecipeLike {
  accessories?: { kind: string }[];
}

interface StageX {
  mascot: RigLike | null;
  setRecipe?(recipe: unknown, opts?: { render?: boolean }): RigLike;
  setZoom?(factor: number): void;
  renderFrame(): void;
}

/** Faces for singing: eyes closed in a smile, with the mouth of another expression. */
interface SingFaces {
  smile: string;
  oo: string;
  ah: string;
}

export interface MascotHost {
  el: MascotEl;
  /** Camera zoom the window uses (re-applied after the mascot is rebuilt). */
  zoom: number;
  /** The mascot is free to groove: awake, visible, not walking, not watching a film. */
  free(): boolean;
  calm(): boolean;
  reduced(): boolean;
  /**
   * The face to rest in between notes: "focused" during a focus session, otherwise "neutral".
   * While it is not "neutral" the mascot does not sing along, so the face stays as it is.
   */
  restFace?(): string;
  /** Something changed that needs a few frames drawn. */
  nudge(ms: number): void;
}

/** Where the music is. `time` is the audio clock as heard now; null when the source has no clock. */
export interface GrooveClock {
  beat: number;
  bpm: number;
  time: number | null;
}

export class MascotMusic {
  private host: MascotHost;
  private on = false;
  private worn = false;
  private offTimer = 0;
  private clock: (() => GrooveClock | null) | null = null;
  private level = 0;
  private notes: Sung[] = [];
  private wrapped = new WeakSet<object>();
  private faces = new WeakMap<object, SingFaces | null>();

  constructor(host: MascotHost) {
    this.host = host;
    // A new mascot, or the element rebuilt its stage: put things back as they should be.
    host.el.addEventListener("hatchling:ready", () => {
      this.worn = false;
      if (this.on) this.wear(true);
      else this.attach();
    });
  }

  private stage(): StageX | null {
    return (this.host.el.stage as unknown as StageX | null | undefined) ?? null;
  }

  /** True while the mascot is moving to music (the window should keep drawing frames). */
  get grooving(): boolean {
    return ((this.on && this.host.free()) || this.level > 0.01) && !this.host.reduced();
  }

  /**
   * Music started or stopped. `clock` says where the beat is; leave it out for a steady default
   * (music from another player, whose tempo is not known).
   */
  setMusic(on: boolean, clock?: () => GrooveClock | null) {
    this.clock = on ? (clock ?? null) : this.clock;
    if (on === this.on) return;
    this.on = on;
    window.clearTimeout(this.offTimer);
    if (on) {
      this.wear(true);
    } else {
      this.notes = [];
      this.offTimer = window.setTimeout(() => {
        if (!this.on) this.wear(false);
        this.host.nudge(400); // lets the window settle back to its resting frame rate
      }, TAKE_OFF_MS);
    }
    this.host.nudge(700);
  }

  /** A note the mascot is about to sing (times on the audio clock). */
  sung(note: Sung) {
    this.notes.push(note);
    if (this.notes.length > 64) this.notes.splice(0, this.notes.length - 64);
  }

  /** Forget the notes of a track that was cut short. */
  clearNotes() {
    this.notes = [];
  }

  // ---------- Headphones ----------

  private wear(on: boolean) {
    const stage = this.stage();
    const base = this.host.el.recipe as unknown as RecipeLike | null;
    if (!stage?.setRecipe || !stage.mascot || !base) return;
    if (on === this.worn) return this.attach();
    const old = stage.mascot;
    const yaw = old.root.rotation.y;
    let next: RigLike;
    try {
      const recipe = on ? { ...base, accessories: [...(base.accessories ?? []).filter((a) => !HEAD_SLOT.has(a.kind)), HEADPHONES] } : base;
      next = stage.setRecipe(recipe);
    } catch {
      return; // an engine without this accessory: carry on without headphones
    }
    this.worn = on;
    next.root.rotation.y = yaw;
    stage.setZoom?.(this.host.zoom);
    // The element listened to the old rig. Pass the new rig's "done" on in the same form.
    const el = this.host.el;
    next.on?.("done", (state) => {
      const now = next.state ?? "idle";
      if (el.getAttribute("state") !== now) el.setAttribute("state", now);
      el.dispatchEvent(new CustomEvent("hatchling:done", { detail: { state, next: now }, bubbles: true, composed: true }));
    });
    this.attach();
    this.host.nudge(600);
  }

  // ---------- Groove and mouth, after the rig's own animation ----------

  private attach() {
    const m = this.stage()?.mascot;
    if (!m || this.wrapped.has(m)) return;
    this.wrapped.add(m);
    const update = m.update.bind(m);
    m.update = (dt: number) => {
      update(dt);
      this.after(m, dt);
    };
  }

  private after(m: RigLike, dt: number) {
    const host = this.host;
    const still = m.state === "idle";
    const want = this.on && still && host.free() && !host.reduced() ? (host.calm() ? 0.5 : 1) : 0;
    // Ease in and out so the bob never starts or stops with a jerk.
    this.level += (want - this.level) * (1 - Math.exp(-Math.min(0.1, dt) * (want > this.level ? 3 : 5)));
    if (this.level < 0.002 && want === 0) {
      this.level = 0;
      if (this.on || this.notes.length) this.mouth(m, null);
      return;
    }
    const clock = this.clock?.() ?? { beat: (performance.now() / 1000) * (92 / 60), bpm: 92, time: null };
    const k = this.level;
    const phase = clock.beat * Math.PI * 2;
    // Down on the beat, up between; a slow side to side sway over two beats.
    const pulse = 0.5 + 0.5 * Math.cos(phase);
    const sway = Math.sin(phase / 2);
    const body = m.rig?.bones?.body;
    const head = m.rig?.bones?.head;
    if (body && head) {
      const squash = 1 - 0.03 * k * pulse;
      const wide = 1 / Math.sqrt(squash);
      body.scale.y *= squash;
      body.scale.x *= wide;
      body.scale.z *= wide;
      body.rotateZ(0.035 * k * sway);
      head.rotateX(0.07 * k * pulse);
      head.rotateZ(0.045 * k * Math.sin(phase / 2 - 0.6));
      m.root.updateMatrixWorld(true);
      m.skeleton?.update();
    }
    this.mouth(m, still && clock.time !== null ? clock.time : null);
  }

  private singFaces(face: FaceLike): SingFaces | null {
    if (this.faces.has(face)) return this.faces.get(face) ?? null;
    let made: SingFaces | null = null;
    try {
      if (face.parts && face.parts_) {
        const eyes = face.parts_("happy");
        const mix = (name: string, from: string) => {
          const mouth = face.parts_!(from);
          face.parts!.set(name, { ...eyes, key: name, cfg: { ...eyes.cfg, cheeks: mouth.cfg.cheeks }, group: mouth.group, fade: mouth.fade });
          return name;
        };
        made = { smile: "happy", oo: mix("sing-oo", "focused"), ah: mix("sing-ah", "excited") };
      }
    } catch {
      made = null;
    }
    this.faces.set(face, made);
    return made;
  }

  /** Open the mouth for the note being heard at `time`; null puts the resting face back. */
  private mouth(m: RigLike, time: number | null) {
    const face = m.face;
    if (!face) return;
    const rest = this.host.restFace?.() ?? "neutral";
    let key = rest;
    if (time !== null && this.notes.length && rest === "neutral") {
      const t = time + MOUTH_LEAD;
      while (this.notes.length && this.notes[0].end < t - 0.8) this.notes.shift();
      let vowel: Vowel | null = null;
      let near = false;
      for (const n of this.notes) {
        if (n.when > t + 0.7) break;
        if (n.when <= t && t < n.end - 0.03) vowel = n.glide && t >= n.glideAt ? n.glide : n.vowel;
        // Between the notes of a phrase the eyes stay closed and the mouth rests in a smile.
        if (n.end > t - 0.5) near = true;
      }
      if (vowel || near) {
        const faces = this.singFaces(face);
        key = !faces ? "happy" : vowel === "oo" ? faces.oo : vowel === "ah" ? faces.ah : faces.smile;
      }
    } else if (time === null && !face.expression.startsWith("sing-") && face.expression !== "happy") {
      return; // nothing of ours is showing
    }
    if (m.state !== "idle") return; // a move has its own face
    if (!this.host.free()) {
      // Something else has the mascot (a drag, a film): let go of the singing face once, then leave its face alone.
      if (face.expression.startsWith("sing-")) {
        try {
          face.setExpression(rest, true);
        } catch {
          /* leave it */
        }
      }
      return;
    }
    if (face.expression !== key) {
      try {
        face.setExpression(key, true);
      } catch {
        /* an engine without that face: leave it */
      }
    }
  }
}
