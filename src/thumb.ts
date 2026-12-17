// The picture tiles of saved mascots (Switch mascot): is a saved still worth showing?

/**
 * Does a loaded picture have anything in it? A still saved before the mascot was drawn is a
 * clear (or one-colour) image. Looked at small: a 12 by 12 copy is enough to tell.
 */
export function drawnIn(img: HTMLImageElement): boolean {
  if (!img.naturalWidth || !img.naturalHeight) return false;
  try {
    const c = document.createElement("canvas");
    c.width = c.height = 12;
    const g = c.getContext("2d", { willReadFrequently: true });
    if (!g) return true;
    g.drawImage(img, 0, 0, 12, 12);
    return hasContent(g.getImageData(0, 0, 12, 12).data);
  } catch {
    return true; // cannot look: show it
  }
}

/**
 * RGBA pixels: is something drawn? Empty is clear all over, or one colour all over (a
 * background with nothing on it). Anything visible next to clear, or two colours, is a picture.
 */
export function hasContent(px: ArrayLike<number>): boolean {
  let first = -1;
  let clear = false;
  for (let i = 0; i < px.length; i += 4) {
    if (px[i + 3] < 16) {
      clear = true;
      if (first >= 0) return true;
      continue;
    }
    if (first < 0) {
      first = i;
      if (clear) return true;
      continue;
    }
    const d = Math.abs(px[i] - px[first]) + Math.abs(px[i + 1] - px[first + 1]) + Math.abs(px[i + 2] - px[first + 2]);
    if (d > 24) return true;
  }
  return false;
}
