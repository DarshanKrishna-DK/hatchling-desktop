/**
 * Gundu, the Hatchling house mascot: a cream bean in a coral beret and a blue scarf.
 * Same recipe as the Hatchling web app (src/lib/mascot/recipe.ts), bundled so the app
 * works offline. Shown through the embed's inline `recipe` path, so it carries the
 * Hatchling mark and badge exactly as an inline embed does on the web.
 */
export const GUNDU = {
  version: 1,
  id: "gundu",
  name: "Gundu",
  body: {
    shape: "bean",
    height: 1.1,
    width: 0.95,
    squish: 0.6,
    color: "#F6EBDD",
    finish: "plush",
    pattern: "belly",
    patternColor: "#FFF8EF",
  },
  face: {
    eyes: "pill",
    eyeColor: "#1A1A1A",
    eyeSpacing: 0.45,
    eyeHeight: 0.62,
    eyeSize: 1,
    mouth: "smile",
    brows: "none",
    cheeks: true,
    cheekColor: "#FF9C8A",
  },
  limbs: { arms: "nub", feet: "nub", color: "#F6EBDD" },
  accessories: [
    { kind: "beret", color: "#FF5A3C" },
    { kind: "scarf", color: "#2F6BFF", secondaryColor: "#FFFFFF" },
  ],
  personality: { energy: 0.6, bounciness: 0.7, idle: "breathe" },
} as const;

export const GUNDU_JSON = JSON.stringify(GUNDU);

/** Pull a mascot id (a UUID) out of anything pasted: a bare id, a link or an embed snippet. */
export function findMascotId(text: string): string | null {
  const m = text.match(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/i);
  return m ? m[0].toLowerCase() : null;
}
