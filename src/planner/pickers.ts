/**
 * Styled pickers for a day, a time and one of a few choices. Never the system's own select or
 * date box: those look different on every computer and do not match the cards.
 *
 * A picker's list opens as a sheet inside the card it belongs to (`host`), so it never spills
 * outside the card. That matters in the mascot window, where only the card itself is drawn.
 * Used by the mascot's reminder card and by the settings window (styles: src/styles/planner.css).
 */
import { clockLabel, dayLabel, MONTH_NAMES, parseClock } from "./model";

function h<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = ""): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate());
const sameDay = (a: Date, b: Date) => +startOfDay(a) === +startOfDay(b);

function chevron(dir: "left" | "right" | "down") {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("width", "12");
  svg.setAttribute("height", "12");
  svg.setAttribute("aria-hidden", "true");
  const p = document.createElementNS(ns, "path");
  p.setAttribute("d", dir === "left" ? "M10 3 5 8l5 5" : dir === "right" ? "M6 3l5 5-5 5" : "M3 6l5 5 5-5");
  p.setAttribute("fill", "none");
  p.setAttribute("stroke", "currentColor");
  p.setAttribute("stroke-width", "1.8");
  p.setAttribute("stroke-linecap", "round");
  p.setAttribute("stroke-linejoin", "round");
  svg.append(p);
  return svg;
}

// ---------- Sheets ----------

let openSheetEl: HTMLElement | null = null;

/** Close the open sheet, if any. */
export function closeSheet() {
  const s = openSheetEl;
  openSheetEl = null;
  if (!s) return;
  s.dispatchEvent(new Event("pl:closed"));
  if (reduced()) return void s.remove();
  s.animate([{ opacity: 1, transform: "none" }, { opacity: 0, transform: "translateY(6px)" }], { duration: 150, easing: "cubic-bezier(0.4, 0, 1, 1)", fill: "forwards" });
  window.setTimeout(() => s.remove(), 160);
}

/** A sheet over the body of `host`, with a title and a Back button. Esc closes it. */
function openSheet(host: HTMLElement, title: string, body: HTMLElement, onClose: () => void) {
  closeSheet();
  const sheet = h("div", "pl-sheet");
  sheet.setAttribute("role", "dialog");
  sheet.setAttribute("aria-label", title);
  const head = h("div", "pl-sheet-head");
  const back = h("button", "pl-sheet-back");
  back.type = "button";
  back.setAttribute("aria-label", "Back");
  back.append(chevron("left"));
  back.addEventListener("click", () => closeSheet());
  head.append(back, h("strong", "", title));
  sheet.append(head, body);
  sheet.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeSheet();
    }
  });
  sheet.addEventListener("pl:closed", onClose, { once: true });
  host.append(sheet);
  openSheetEl = sheet;
  if (!reduced()) sheet.animate([{ opacity: 0, transform: "translateY(8px)" }, { opacity: 1, transform: "none" }], { duration: 220, easing: "cubic-bezier(0.22, 1, 0.36, 1)" });
  return sheet;
}

// ---------- One of a few ----------

export interface Segmented<T extends string> {
  el: HTMLDivElement;
  value(): T;
  set(v: T): void;
}

/** A row of choices, one of them on. Arrow keys move along it. */
export function segmented<T extends string>(label: string, options: { value: T; label: string }[], value: T, onChange: (v: T) => void): Segmented<T> {
  const el = h("div", "pl-seg");
  el.setAttribute("role", "radiogroup");
  el.setAttribute("aria-label", label);
  el.style.setProperty("--n", String(options.length));
  const thumb = h("span", "pl-seg-thumb");
  thumb.setAttribute("aria-hidden", "true");
  el.append(thumb);
  let now = value;
  const buttons = options.map((o, i) => {
    const b = h("button", "pl-seg-item", o.label);
    b.type = "button";
    b.setAttribute("role", "radio");
    b.addEventListener("click", () => {
      set(o.value);
      onChange(o.value);
    });
    b.addEventListener("keydown", (e) => {
      const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
      if (!step) return;
      e.preventDefault();
      e.stopPropagation();
      const next = options[(i + step + options.length) % options.length];
      set(next.value);
      onChange(next.value);
      buttons[options.indexOf(next)].focus();
    });
    el.append(b);
    return b;
  });
  function set(v: T) {
    now = v;
    const i = Math.max(0, options.findIndex((o) => o.value === v));
    buttons.forEach((b, k) => {
      b.setAttribute("aria-checked", String(k === i));
      b.tabIndex = k === i ? 0 : -1;
    });
    thumb.style.transform = `translateX(${i * 100}%)`;
  }
  set(value);
  return { el, value: () => now, set };
}

// ---------- A day ----------

export interface DayField {
  el: HTMLButtonElement;
  value(): Date;
  set(d: Date): void;
}

/** A button that shows the day ("Today", "Fri 19 Dec") and opens a month to pick from. */
export function dayField(host: HTMLElement, value: Date, onChange: (d: Date) => void): DayField {
  let day = startOfDay(value);
  const el = h("button", "pl-field");
  el.type = "button";
  el.setAttribute("aria-haspopup", "dialog");
  const text = h("span", "pl-field-text");
  el.append(text, chevron("down"));
  const show = () => {
    text.textContent = dayLabel(day, new Date());
    el.setAttribute("aria-label", `Day: ${text.textContent}. Change the day`);
  };
  el.addEventListener("click", () => {
    const body = month(day, (d) => {
      day = d;
      show();
      onChange(d);
      closeSheet();
    });
    openSheet(host, "Pick a day", body.el, () => el.focus());
    body.focus();
  });
  show();
  return {
    el,
    value: () => day,
    set(d) {
      day = startOfDay(d);
      show();
    },
  };
}

/** A month of days, Monday first. Days before today cannot be picked. */
function month(picked: Date, onPick: (d: Date) => void) {
  const el = h("div", "pl-cal");
  const today = startOfDay(new Date());
  let shown = new Date(picked.getFullYear(), picked.getMonth(), 1);
  let focusDay = startOfDay(picked);
  const head = h("div", "pl-cal-head");
  const prev = h("button", "pl-cal-step");
  prev.type = "button";
  prev.setAttribute("aria-label", "The month before");
  prev.append(chevron("left"));
  const next = h("button", "pl-cal-step");
  next.type = "button";
  next.setAttribute("aria-label", "The month after");
  next.append(chevron("right"));
  const title = h("strong", "pl-cal-title");
  title.setAttribute("aria-live", "polite");
  head.append(prev, title, next);
  const grid = h("div", "pl-cal-grid");
  grid.setAttribute("role", "grid");
  el.append(head, grid);

  function draw() {
    title.textContent = `${MONTH_NAMES[shown.getMonth()]} ${shown.getFullYear()}`;
    prev.disabled = shown.getFullYear() === today.getFullYear() && shown.getMonth() <= today.getMonth();
    grid.replaceChildren(...["M", "T", "W", "T", "F", "S", "S"].map((d) => h("span", "pl-cal-dow", d)));
    const lead = (shown.getDay() + 6) % 7;
    for (let i = 0; i < lead; i++) grid.append(h("span", "pl-cal-gap"));
    const days = new Date(shown.getFullYear(), shown.getMonth() + 1, 0).getDate();
    for (let n = 1; n <= days; n++) {
      const d = new Date(shown.getFullYear(), shown.getMonth(), n);
      const b = h("button", "pl-cal-day", String(n));
      b.type = "button";
      b.dataset.day = String(+d);
      b.disabled = d < today;
      if (sameDay(d, today)) b.classList.add("today");
      if (sameDay(d, picked)) b.setAttribute("aria-selected", "true");
      b.tabIndex = sameDay(d, focusDay) ? 0 : -1;
      b.setAttribute("aria-label", d.toDateString());
      b.addEventListener("click", () => onPick(d));
      grid.append(b);
    }
  }
  function move(days: number) {
    const d = new Date(focusDay.getFullYear(), focusDay.getMonth(), focusDay.getDate() + days);
    if (d < today) return;
    focusDay = d;
    if (d.getMonth() !== shown.getMonth() || d.getFullYear() !== shown.getFullYear()) shown = new Date(d.getFullYear(), d.getMonth(), 1);
    draw();
    grid.querySelector<HTMLButtonElement>(`[data-day="${+d}"]`)?.focus();
  }
  prev.addEventListener("click", () => {
    shown = new Date(shown.getFullYear(), shown.getMonth() - 1, 1);
    draw();
  });
  next.addEventListener("click", () => {
    shown = new Date(shown.getFullYear(), shown.getMonth() + 1, 1);
    draw();
  });
  grid.addEventListener("keydown", (e) => {
    const step: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -7, ArrowDown: 7 };
    if (step[e.key] !== undefined) {
      e.preventDefault();
      e.stopPropagation();
      move(step[e.key]);
    } else if (e.key === "Enter" || e.key === " ") {
      e.stopPropagation();
    }
  });
  draw();
  return { el, focus: () => grid.querySelector<HTMLButtonElement>('.pl-cal-day[tabindex="0"]')?.focus() };
}

// ---------- A time ----------

export interface TimeField {
  el: HTMLDivElement;
  value(): number;
  set(minute: number): void;
  /** Read what was typed. False (and marked) if it is not a time. */
  commit(): boolean;
}

/**
 * A box that shows a time ("6:30 PM") and takes one typed in any usual way, with a button that
 * opens a list of times every 15 minutes. Up and down arrows move by 5 minutes. `earliest` is
 * the first minute that may be picked (on the day picked), or null for any.
 */
export function timeField(host: HTMLElement, value: number, earliest: () => number | null, onChange: (minute: number) => void): TimeField {
  let minute = value;
  const el = h("div", "pl-field pl-time");
  const input = h("input", "pl-time-input");
  input.type = "text";
  input.autocomplete = "off";
  input.spellcheck = false;
  input.setAttribute("aria-label", "Time");
  const open = h("button", "pl-time-open");
  open.type = "button";
  open.setAttribute("aria-label", "Pick a time from a list");
  open.setAttribute("aria-haspopup", "dialog");
  open.append(chevron("down"));
  el.append(input, open);
  const show = () => {
    input.value = clockLabel(minute);
    el.classList.remove("bad");
  };
  const take = (m: number) => {
    minute = ((m % 1440) + 1440) % 1440;
    show();
    onChange(minute);
  };
  function commit(): boolean {
    const typed = input.value.trim();
    if (typed === clockLabel(minute)) return true;
    const m = parseClock(typed);
    if (m === null) {
      el.classList.add("bad");
      return false;
    }
    take(m);
    return true;
  }
  input.addEventListener("focus", () => input.select());
  input.addEventListener("blur", () => void commit());
  input.addEventListener("input", () => el.classList.remove("bad"));
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      e.stopPropagation();
      commit();
      const step = e.key === "ArrowUp" ? 5 : -5;
      take(Math.round((minute + step) / 5) * 5);
    } else if (e.key === "Enter") {
      // Enter in the box only reads the time; the card's own button sends.
      if (!commit()) e.preventDefault();
    }
  });
  open.addEventListener("click", () => {
    commit();
    const list = h("div", "pl-times");
    list.setAttribute("role", "listbox");
    list.setAttribute("aria-label", "Times");
    const first = earliest();
    let near: HTMLButtonElement | null = null;
    for (let m = 0; m < 1440; m += 15) {
      const b = h("button", "pl-time-item", clockLabel(m));
      b.type = "button";
      b.setAttribute("role", "option");
      b.disabled = first !== null && m < first;
      if (m === minute) b.setAttribute("aria-selected", "true");
      if (!near && !b.disabled && m >= minute - 7) near = b;
      b.addEventListener("click", () => {
        take(m);
        closeSheet();
      });
      list.append(b);
    }
    list.addEventListener("keydown", (e) => {
      if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
      e.preventDefault();
      e.stopPropagation();
      const items = [...list.querySelectorAll<HTMLButtonElement>(".pl-time-item:not(:disabled)")];
      const i = items.indexOf(document.activeElement as HTMLButtonElement);
      items[Math.max(0, Math.min(items.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)))]?.focus();
    });
    openSheet(host, "Pick a time", list, () => input.focus());
    if (near) {
      list.scrollTop = Math.max(0, near.offsetTop - list.clientHeight / 2 + near.offsetHeight / 2);
      near.focus({ preventScroll: true });
    }
  });
  show();
  return {
    el,
    value: () => minute,
    set(m) {
      minute = m;
      show();
    },
    commit,
  };
}
