/**
 * Reminders, Focus and today in the settings window: the list of reminders (edit, delete, see
 * what is next), the focus counts, the timer ring switch and when the day's summary comes up.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "../styles/planner.css";
import type { Settings } from "../shared";
import { remindForm } from "./cards";
import { closeSheet, timeField } from "./pickers";
import { hhmm, minuteOf, minutesText, repeatLabel, type ReminderView, type Summary } from "./model";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export function initPlannerSettings() {
  const list = $<HTMLUListElement>("reminders-list");
  const empty = $("reminders-empty");
  const edit = $("reminders-edit");
  const addBtn = $<HTMLButtonElement>("reminders-add");
  const nextPill = $("reminders-next-pill");
  const nextText = $("reminders-next");
  let items: ReminderView[] = [];
  /** The reminder being changed ("" for a new one), or null when the form is shut. */
  let editing: string | null = null;

  function render() {
    list.replaceChildren(
      ...items.map((r) => {
        const li = document.createElement("li");
        li.className = "rem-item";
        li.dataset.id = r.id;
        if (r.waiting) li.classList.add("waiting");
        const copy = document.createElement("div");
        copy.className = "rem-copy";
        const text = document.createElement("span");
        text.className = "rem-text";
        text.textContent = r.text;
        const when = document.createElement("span");
        when.className = "rem-when";
        const rep = r.repeat === "none" ? "" : ` · ${repeatLabel(r.repeat, r.date)}`;
        when.textContent = r.waiting ? "Waiting for you" : `${r.when}${rep}${r.snoozed ? " · snoozed" : ""}`;
        copy.append(text, when);
        const change = document.createElement("button");
        change.type = "button";
        change.className = "btn small";
        change.textContent = "Edit";
        change.setAttribute("aria-label", `Edit ${r.text}`);
        change.addEventListener("click", () => openForm(r));
        const del = document.createElement("button");
        del.type = "button";
        del.className = "btn small quiet";
        del.textContent = "Delete";
        del.setAttribute("aria-label", `Delete ${r.text}`);
        del.addEventListener("click", () => {
          if (editing === r.id) shutForm();
          li.animate([{ opacity: 1, transform: "none" }, { opacity: 0, transform: "translateX(8px)" }], { duration: 180, easing: "cubic-bezier(0.4, 0, 1, 1)", fill: "forwards" });
          window.setTimeout(() => void invoke("reminder_delete", { id: r.id }).catch(() => {}), 170);
        });
        li.append(copy, change, del);
        return li;
      }),
    );
    empty.hidden = items.length > 0;
    const next = items.find((r) => !r.waiting);
    nextPill.hidden = !next;
    nextText.textContent = next ? next.when : "";
  }

  function openForm(r?: ReminderView) {
    closeSheet();
    editing = r?.id ?? "";
    const form = remindForm(edit, {
      edit: r,
      onSaved: () => window.setTimeout(shutForm, 900),
      onCancel: shutForm,
    });
    edit.replaceChildren(form.el);
    edit.hidden = false;
    addBtn.hidden = true;
    edit.animate([{ opacity: 0, transform: "translateY(6px)" }, { opacity: 1, transform: "none" }], { duration: 220, easing: "cubic-bezier(0.22, 1, 0.36, 1)" });
    form.focus();
  }

  function shutForm() {
    closeSheet();
    editing = null;
    edit.hidden = true;
    edit.replaceChildren();
    addBtn.hidden = false;
  }

  addBtn.addEventListener("click", () => openForm());

  // ---------- Focus and today ----------

  const ring = $<HTMLButtonElement>("focus-ring");
  const summaryOn = $<HTMLButtonElement>("summary-on");
  const atField = $("summary-at-field");
  const atHost = $("summary-at");
  const atStatus = $("summary-status");
  let current: Settings | null = null;
  let saving = false;
  const at = timeField(atHost, 18 * 60, () => null, (minute) => {
    if (saving) return;
    saving = true;
    void invoke("set_planner", { summaryAt: hhmm(minute) })
      .then(() => (atStatus.textContent = ""))
      .catch((e) => (atStatus.textContent = String(e)))
      .finally(() => (saving = false));
  });
  atHost.append(at.el);

  ring.addEventListener("click", () => {
    const on = ring.getAttribute("aria-checked") !== "true";
    ring.setAttribute("aria-checked", String(on));
    void invoke("set_planner", { focusRing: on }).catch(() => apply(current));
  });
  summaryOn.addEventListener("click", () => {
    const on = summaryOn.getAttribute("aria-checked") !== "true";
    summaryOn.setAttribute("aria-checked", String(on));
    atField.classList.toggle("off", !on);
    void invoke("set_planner", { summaryOn: on }).catch(() => apply(current));
  });

  function apply(s: Settings | null) {
    if (!s) return;
    current = s;
    ring.setAttribute("aria-checked", String(s.focusRing));
    summaryOn.setAttribute("aria-checked", String(s.summaryOn));
    atField.classList.toggle("off", !s.summaryOn);
    const m = minuteOf(s.summaryAt);
    if (m !== null && m !== at.value() && !atHost.contains(document.activeElement)) at.set(m);
  }

  async function stats() {
    const s = await invoke<Summary>("summary_today").catch(() => null);
    if (!s) return;
    $("stat-today").textContent = minutesText(s.focusMinutes);
    $("stat-sessions").textContent = String(s.focusSessions);
    $("stat-week").textContent = minutesText(s.weekFocusMinutes);
  }

  async function start() {
    items = await invoke<ReminderView[]>("reminders_list").catch(() => []);
    render();
    await listen<ReminderView[]>("planner:reminders", (e) => {
      items = e.payload;
      render();
      void stats();
    });
    void stats();
    // The counts move while the window is open (a focus session ends): read them now and then.
    window.setInterval(() => void stats(), 60_000);
  }

  return { start, apply, stats };
}
