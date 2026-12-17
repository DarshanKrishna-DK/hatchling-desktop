/**
 * Keyboard shortcuts as people read them. The Rust side stores shortcuts as the global
 * shortcut plugin spells them ("Ctrl+Alt+H", "Super+Shift+S"); on a Mac "Ctrl" is the Control
 * key, "Alt" is Option and "Super" is Command, and that is how they are named there.
 */

/** Running on a Mac (by the page's own platform string). */
export const IS_MAC = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform || navigator.userAgent);

/** "Ctrl+Alt+H" as the keys the user sees: Control, Option and Command on a Mac. */
export function keyNames(shortcut: string, mac = IS_MAC): string[] {
  return shortcut.split("+").map((k) => {
    const key = k.trim();
    if (/^(ctrl|control)$/i.test(key)) return mac ? "Control" : "Ctrl";
    if (/^(alt|option)$/i.test(key)) return mac ? "Option" : "Alt";
    if (/^(cmd|command|super|meta)$/i.test(key)) return mac ? "Command" : "Win";
    if (/^shift$/i.test(key)) return "Shift";
    return key.length === 1 ? key.toUpperCase() : key;
  });
}

/** What to hold while a new shortcut is being recorded. */
export function holdHint(mac = IS_MAC): string {
  return mac ? "Hold Command, Option or Control and press a letter or number. Esc cancels." : "Hold Ctrl, Alt or Shift and press a letter or number. Esc cancels.";
}

/** When the keys pressed would get in the way of typing. */
export function weakKeysMessage(mac = IS_MAC): string {
  return mac
    ? "Use Command, Option or Control with a letter or a number, so it does not get in the way of typing."
    : "Use Ctrl or Alt with a letter or a number, so it does not get in the way of typing.";
}

/**
 * The digit key pressed, by where it sits on the keyboard (1 to 9), or 0 for none. On a Mac,
 * Option with a digit types a sign (Option and 1 is "¡"), so `key` cannot be trusted there.
 */
export function digitOf(e: { code: string }): number {
  const m = /^(?:Digit|Numpad)([1-9])$/.exec(e.code);
  return m ? Number(m[1]) : 0;
}
