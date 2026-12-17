/**
 * Calendar peek in the settings window: add the private iCal address of a calendar, test it,
 * remove it, and pick how early the mascot peeks. The addresses are secrets: the app keeps them
 * in the system's secret store and only ever sends back a masked form, so the field is cleared once
 * an address is added and nothing is kept in this page.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { checkAddress, leadLabel, linkStatus, testLines, type CalendarState, type Upcoming } from "./calendar-model";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const EASE = "cubic-bezier(0.22, 1, 0.36, 1)";

export function initCalendarSettings() {
  const list = $<HTMLUListElement>("calendar-list");
  const input = $<HTMLInputElement>("calendar-url");
  const test = $<HTMLButtonElement>("calendar-test");
  const add = $<HTMLButtonElement>("calendar-add");
  const status = $("calendar-status");
  const next = $<HTMLUListElement>("calendar-next");
  const lead = $("calendar-lead");
  let busy = false;
  let state: CalendarState | null = null;

  const say = (text: string, kind: "error" | "ok" | "busy" | "" = "") => {
    status.textContent = text;
    status.dataset.kind = kind;
  };
  const lines = (rows: string[]) => next.replaceChildren(...rows.map((t) => Object.assign(document.createElement("li"), { textContent: t })));
  const work = (on: boolean) => {
    busy = on;
    for (const b of [test, add]) {
      b.disabled = on;
      if (on) b.setAttribute("aria-busy", "true");
      else b.removeAttribute("aria-busy");
    }
  };

  function render() {
    if (!state) return;
    const now = Date.now();
    list.replaceChildren(
      ...state.links.map((l) => {
        const li = document.createElement("li");
        li.className = `rem-item${l.status === "error" ? " bad" : ""}`;
        const copy = document.createElement("div");
        copy.className = "rem-copy";
        const name = document.createElement("span");
        name.className = "rem-text";
        name.textContent = l.masked;
        const when = document.createElement("span");
        when.className = "rem-when";
        when.textContent = linkStatus(l, now);
        copy.append(name, when);
        const check = document.createElement("button");
        check.type = "button";
        check.className = "btn small";
        check.textContent = "Test";
        check.setAttribute("aria-label", `Test ${l.masked}`);
        check.addEventListener("click", () => void run({ id: l.id }));
        const del = document.createElement("button");
        del.type = "button";
        del.className = "btn small quiet";
        del.textContent = "Remove";
        del.setAttribute("aria-label", `Remove ${l.masked}`);
        del.addEventListener("click", () => {
          li.animate([{ opacity: 1, transform: "none" }, { opacity: 0, transform: "translateX(8px)" }], { duration: 180, easing: "cubic-bezier(0.4, 0, 1, 1)", fill: "forwards" });
          window.setTimeout(() => {
            void invoke<CalendarState>("calendar_remove", { id: l.id })
              .then((s) => {
                state = s;
                lines([]);
                say("");
                render();
              })
              .catch((e) => say(String(e), "error"));
          }, 170);
        });
        li.append(copy, check, del);
        return li;
      }),
    );
    const leads = state.leads;
    if (lead.children.length !== leads.length) {
      lead.replaceChildren(
        ...leads.map((m) => {
          const b = document.createElement("button");
          b.type = "button";
          b.className = "seg-item";
          b.setAttribute("role", "radio");
          b.dataset.lead = String(m);
          b.textContent = leadLabel(m);
          b.addEventListener("click", () => {
            void invoke("calendar_set_lead", { minutes: m }).catch((e) => say(String(e), "error"));
            if (state) state = { ...state, lead: m };
            render();
          });
          return b;
        }),
      );
    }
    lead.querySelectorAll<HTMLButtonElement>("[data-lead]").forEach((b) => b.setAttribute("aria-checked", String(Number(b.dataset.lead) === state!.lead)));
  }

  /** Try the address in the field, or one already added, and show the next three meetings. */
  async function run(which: { id: string } | null) {
    if (busy) return;
    if (!which) {
      const c = checkAddress(input.value);
      if (!c.ok) return void say(c.hint, "error");
    }
    work(true);
    say("Checking...", "busy");
    lines([]);
    try {
      const got = await invoke<Upcoming[]>("calendar_test", { url: which ? null : input.value, id: which?.id ?? null });
      say("It works.", "ok");
      lines(testLines(got));
    } catch (e) {
      say(String(e), "error");
    } finally {
      work(false);
    }
  }

  test.addEventListener("click", () => void run(null));

  add.addEventListener("click", async () => {
    if (busy) return;
    const c = checkAddress(input.value);
    if (!c.ok) return void say(c.hint, "error");
    work(true);
    try {
      state = await invoke<CalendarState>("calendar_add", { url: input.value });
      // The address is a secret: it leaves the page as soon as the app has it.
      input.value = "";
      lines([]);
      say("Added. Checking it now.", "ok");
      render();
      list.lastElementChild?.animate([{ opacity: 0, transform: "translateY(6px)" }, { opacity: 1, transform: "none" }], { duration: 240, easing: EASE });
    } catch (e) {
      say(String(e), "error");
    } finally {
      work(false);
    }
  });

  input.addEventListener("input", () => say(""));
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") add.click();
  });

  async function start() {
    state = await invoke<CalendarState>("calendar_state").catch(() => null);
    render();
    await listen<CalendarState>("calendar:state", (e) => {
      state = e.payload;
      // The check that "Added. Checking it now." spoke of is done: its row now says how it went.
      if (status.dataset.kind === "ok" && status.textContent === "Added. Checking it now.") say("");
      render();
    });
    // "Checked 3 minutes ago" moves on.
    window.setInterval(render, 30_000);
  }

  return { start };
}
