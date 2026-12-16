/**
 * The badge sits right under the mascot's feet. The 3D picture leaves empty room under the
 * feet, and how much differs with the shape and the size, so the place is measured from the
 * picture itself: find the lowest row the mascot covers (with its ground shadow off) and lift
 * the badge so its top is a few pixels under it. The page moves the badge with
 * `hatchling-mascot::part(badge) { transform: translateY(calc(-1 * var(--badge-lift, 16px))) }`.
 */
import type { MascotEl } from "./shared";

/** The room between the feet and the badge, in CSS pixels. */
export const BADGE_GAP = 4;

/** Measure and set `--badge-lift`. Call it while the mascot stands still. False if it could not. */
export function liftBadge(el: MascotEl, gap = BADGE_GAP): boolean {
  const root = el.shadowRoot;
  const canvas = root?.querySelector("canvas");
  const badge = root?.querySelector<HTMLElement>(".badge");
  const st = el.stage;
  if (!canvas || !badge || !st || !canvas.width || !canvas.height) return false;
  const shadow = (st as { shadow?: { visible: boolean } }).shadow;
  const shown = shadow?.visible;
  let lowest = -1;
  try {
    if (shadow) shadow.visible = false;
    st.renderFrame();
    // Read the picture back in the same breath as it was drawn.
    const copy = document.createElement("canvas");
    copy.width = canvas.width;
    copy.height = canvas.height;
    const ctx = copy.getContext("2d", { willReadFrequently: true });
    if (!ctx) return false;
    ctx.drawImage(canvas, 0, 0);
    const data = ctx.getImageData(0, 0, copy.width, copy.height).data;
    rows: for (let y = copy.height - 1; y >= 0; y--) {
      for (let x = 0; x < copy.width; x++) {
        if (data[(y * copy.width + x) * 4 + 3] > 96) {
          lowest = y;
          break rows;
        }
      }
    }
  } catch {
    lowest = -1;
  } finally {
    if (shadow && shown !== undefined) shadow.visible = shown;
    st.renderFrame();
  }
  if (lowest < 0) return false;
  const box = canvas.getBoundingClientRect();
  const feet = box.top + ((lowest + 1) / canvas.height) * box.height;
  const now = parseFloat(el.style.getPropertyValue("--badge-lift"));
  const lifted = Number.isFinite(now) ? now : 16;
  // Where the badge would be with no lift at all.
  const top = badge.getBoundingClientRect().top + lifted;
  const lift = Math.max(0, Math.min(90, Math.round((top - feet - gap) * 2) / 2));
  el.style.setProperty("--badge-lift", `${lift}px`);
  return true;
}
