// base-agenda: a todo board (Pending / In progress / Done, plus a collapsed
// Cancelled list). Moving a card proposes a `status` edit through
// `api.propose`; the "New todo" form proposes creating an entry.
//
// Props: { rows: [{id, title, status, due?, priority?, tags?}],
//          today?: "YYYY-MM-DD", kind?: "todo",
//          calendar?: string | null | false | "auto", title?: string }
// `status` is pending | in-progress | done | cancelled; `due` is
// "YYYY-MM-DD", optionally with a time (only the date part is compared).
//
// Task fields (docs/manual/tasks.md), all optional: `deadline` (wins over
// `due`), `scheduled`, `repeat` ("+1w" | "++1m" | ".+1d"), `habit`,
// `effort`, `blockedBy` (IDs), `blocked` (build-time flag), `log` (dates of
// completions). Views (tabs; `props.view` picks the one shown first,
// default "board"): Today (scheduled or due today, and overdue), This week
// (the next seven days, by day), Overdue, Blocked, Habits (consistency
// graph over the last 21 days) and Board. Completing a repeating todo
// proposes `status: done`, which `helia apply` / the daemon turn into advanced
// dates and a log line; the widget shows the next date at once.

const STYLE_ID = "helia-agenda-style";
const CSS = `
.helia-agenda { color: var(--helia-fg, #1a1a1a); }
.helia-agenda-title { margin: 0 0 .5rem; font-size: 1.1em; }
.helia-agenda input, .helia-agenda select, .helia-agenda button {
  font: inherit; font-size: .9em; color: inherit; background: var(--helia-bg, #fff);
  border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: .2em .45em; max-width: 100%;
}
.helia-agenda button { cursor: pointer; }
.helia-agenda button:hover:not([disabled]) { background: var(--helia-hover-strong, rgba(0,100,255,.1)); }
.helia-agenda [disabled] { opacity: .55; cursor: not-allowed; }
.helia-agenda :focus-visible { outline: 2px solid var(--helia-accent, #1f5f8b); outline-offset: 1px; }
.helia-agenda-board { display: flex; flex-wrap: wrap; gap: .75rem; align-items: flex-start; }
.helia-agenda-column { flex: 1 1 14rem; min-width: 0; border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: .4rem .5rem; }
.helia-agenda-column.helia-agenda-dropping { background: var(--helia-hover-strong, rgba(0,100,255,.1)); }
.helia-agenda-column h4 { margin: 0 0 .4rem; font-size: 1em; }
.helia-agenda-list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: .4rem; min-height: 2rem; }
.helia-agenda-card { border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: .35rem .45rem; background: var(--helia-bg, #fff); }
.helia-agenda-card[draggable="true"] { cursor: grab; }
.helia-agenda-card-title { font-weight: 600; }
.helia-agenda-meta { display: flex; flex-wrap: wrap; gap: .25rem .5rem; font-size: .82em; color: var(--helia-muted, #5c5c5c); margin: .15rem 0; }
.helia-agenda-badge { border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: 0 .3em; }
.helia-agenda-prio-high { border-color: var(--helia-accent, #1f5f8b); color: var(--helia-accent, #1f5f8b); font-weight: 600; }
.helia-agenda-tag { background: var(--helia-code-bg, rgba(0,100,100,.05)); border-radius: var(--helia-radius, 5px); padding: 0 .3em; }
.helia-agenda-overdue { border-left: 4px solid var(--helia-error-bg, #c62828); }
.helia-agenda-overdue-label { color: var(--helia-error-fg, #fff); background: var(--helia-error-bg, #c62828); border-radius: var(--helia-radius, 5px); padding: 0 .3em; font-weight: 600; }
.helia-agenda-provisional { border-style: dashed; background: var(--helia-pending-bg, rgba(0,100,100,.06)); color: var(--helia-pending-fg, #6b6b6b); }
.helia-agenda-moves { display: flex; flex-wrap: wrap; gap: .25rem; margin-top: .25rem; }
.helia-agenda-moves button { font-size: .8em; }
.helia-agenda-empty { font-size: .85em; color: var(--helia-faint, #8a8a8a); }
.helia-agenda-cancelled { margin-top: .6rem; }
.helia-agenda-cancelled .helia-agenda-card { opacity: .75; }
.helia-agenda-new { margin: .75rem 0 0; border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: .4rem .6rem; }
.helia-agenda-new-row { display: flex; flex-wrap: wrap; gap: .5rem; align-items: flex-end; }
.helia-agenda-new label { display: flex; flex-direction: column; gap: .15rem; font-size: .85em; color: var(--helia-muted, #5c5c5c); }
.helia-agenda-new label.helia-agenda-grow { flex: 1 1 12rem; }
.helia-agenda-status { min-height: 1.4em; margin: .35rem 0; font-size: .9em; color: var(--helia-muted, #5c5c5c); }
.helia-agenda-status[data-kind="error"] { color: var(--helia-error-fg, #fff); background: var(--helia-error-bg, #c62828); padding: .1em .4em; border-radius: var(--helia-radius, 5px); }
.helia-agenda-status[data-kind="queued"] { color: var(--helia-pending-fg, #6b6b6b); background: var(--helia-pending-bg, rgba(0,100,100,.06)); padding: .1em .4em; border-radius: var(--helia-radius, 5px); }
.helia-agenda-tabs { display: flex; flex-wrap: wrap; gap: .25rem; margin: 0 0 .5rem; }
.helia-agenda-tabs button[aria-selected="true"] { border-color: var(--helia-accent, #1f5f8b); color: var(--helia-accent, #1f5f8b); font-weight: 600; }
.helia-agenda-view h4 { margin: 0 0 .4rem; font-size: 1em; }
.helia-agenda-subhead { margin: .5rem 0 .25rem; font-size: .9em; color: var(--helia-muted, #5c5c5c); }
.helia-agenda-blocked { color: var(--helia-error-bg, #c62828); }
.helia-agenda-habit { font-family: var(--helia-mono, monospace); font-size: .85em; letter-spacing: .1em; color: var(--helia-faint, #8a8a8a); }
.helia-agenda-habit-done { color: var(--helia-accent, #1f5f8b); }
.helia-agenda-habit-count { letter-spacing: normal; font-family: inherit; }
.helia-agenda-note, .helia-agenda-cal { font-size: .85em; color: var(--helia-muted, #5c5c5c); margin: .35rem 0; }
`;

const COLS = [
  { status: "pending", label: "Pending" },
  { status: "in-progress", label: "In progress" },
  { status: "done", label: "Done" },
];
const LABEL = { pending: "Pending", "in-progress": "In progress", done: "Done", cancelled: "Cancelled" };
const MOVES = {
  pending: [["Start", "in-progress"], ["Done", "done"]],
  "in-progress": [["Back to pending", "pending"], ["Done", "done"]],
  done: [["Reopen", "pending"], ["Resume", "in-progress"]],
  cancelled: [["Reopen", "pending"]],
};
const PRIO = { high: 0, medium: 1, low: 2 };
const VIEWS = [
  { id: "today", label: "Today" },
  { id: "week", label: "This week" },
  { id: "overdue", label: "Overdue" },
  { id: "blocked", label: "Blocked" },
  { id: "habits", label: "Habits" },
  { id: "board", label: "Board" },
];
const WEEKDAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const HABIT_DAYS = 21;
const str = (v) => (typeof v === "string" ? v : v == null ? "" : String(v));

// ------------------------------------------------ dates and repeaters
// Days are "YYYY-MM-DD" strings, computed in UTC (no time zone drift).
const toDate = (s) => new Date(Date.UTC(+s.slice(0, 4), +s.slice(5, 7) - 1, +s.slice(8, 10)));
const fmtDay = (d) => d.toISOString().slice(0, 10);
export const addDays = (s, n) => fmtDay(new Date(toDate(s).getTime() + n * 86400000));
export const daysBetween = (a, b) => Math.round((toDate(b) - toDate(a)) / 86400000);
const weekday = (s) => (toDate(s).getUTCDay() + 6) % 7;
const daysIn = (y, m) => new Date(Date.UTC(y, m, 0)).getUTCDate();

/** `s` plus `n` months, the day clamped to the month's end (as helia does). */
export function addMonths(s, n) {
  const m0 = +s.slice(0, 4) * 12 + (+s.slice(5, 7) - 1) + n;
  const y = Math.floor(m0 / 12);
  const m = m0 - y * 12 + 1;
  const day = Math.min(+s.slice(8, 10), daysIn(y, m));
  return String(y).padStart(4, "0") + "-" + String(m).padStart(2, "0") + "-" + String(day).padStart(2, "0");
}

/** "+1w", "++1m", ".+1d" (an optional habit maximum "/4d" is ignored);
 * hourly repeaters are left to the build. */
export function parseRepeat(s) {
  const m = /^\s*(\+\+|\.\+|\+)\s*(\d+)\s*([dwmy])(?:\s*\/\s*\d+\s*[hdwmy])?\s*$/.exec(str(s));
  return m && +m[2] > 0 ? { kind: m[1], n: +m[2], unit: m[3] } : null;
}

/** `v` (a date, or a date with a "T..." time) plus `n` units; the time is kept. */
export function addUnits(v, unit, n) {
  const d = v.slice(0, 10);
  const nd = unit === "d" ? addDays(d, n) : unit === "w" ? addDays(d, 7 * n) : unit === "m" ? addMonths(d, n) : addMonths(d, 12 * n);
  return nd + v.slice(10);
}

/** Completing on `day`: the new primary date and the number of intervals
 * `k` it moved (org semantics: `+` once, `++` until after `day`, `.+` from
 * `day`). */
export function advance(rep, v, day) {
  if (rep.kind === "+") return { date: addUnits(v, rep.unit, rep.n), k: 1 };
  if (rep.kind === ".+") return { date: addUnits(day + v.slice(10), rep.unit, rep.n), k: 1 };
  let k = 1;
  while (addUnits(v, rep.unit, k * rep.n).slice(0, 10) <= day && k < 100000) k++;
  return { date: addUnits(v, rep.unit, k * rep.n), k };
}

/** Consistency graph: one cell per day up to `today`, oldest first, filled
 * on days with a completion; then the count and the current streak. */
function habitGraph(log, today, h) {
  const done = new Set(log);
  const cells = [];
  let count = 0;
  for (let n = HABIT_DAYS - 1; n >= 0; n--) {
    const d = addDays(today, -n);
    const hit = done.has(d);
    if (hit) count++;
    cells.push(h("span", { class: "helia-agenda-habit-day" + (hit ? " helia-agenda-habit-done" : ""), "data-day": d, title: d + (hit ? ": done" : "") }, hit ? "●" : "·"));
  }
  // The streak may end yesterday when today is not done yet.
  let n = done.has(today) ? 0 : 1;
  let streak = 0;
  while (done.has(addDays(today, -n))) {
    streak++;
    n++;
  }
  const label = " " + count + "/" + HABIT_DAYS + (streak ? ", streak " + streak : "");
  return h("div", { class: "helia-agenda-habit", "aria-label": "Done on " + count + " of the last " + HABIT_DAYS + " days" }, ...cells, h("span", { class: "helia-agenda-habit-count" }, label));
}

let mounts = 0;

// Styles go into the document head and, when the element lives in a shadow
// root (an embedding page), into that root too: document styles do not
// cross the shadow boundary.
function injectStyle(doc, el) {
  if (doc.head && !doc.getElementById(STYLE_ID)) {
    const s = doc.createElement("style");
    s.setAttribute("id", STYLE_ID);
    s.textContent = CSS;
    doc.head.appendChild(s);
  }
  const root = el && el.getRootNode ? el.getRootNode() : null;
  if (root && root !== doc && root.host && root.querySelector && !root.querySelector('style[data-helia-style="' + STYLE_ID + '"]')) {
    const s = doc.createElement("style");
    s.setAttribute("data-helia-style", STYLE_ID);
    s.textContent = CSS;
    root.appendChild(s);
  }
}

function localToday() {
  const d = new Date();
  const p = (n) => String(n).padStart(2, "0");
  return d.getFullYear() + "-" + p(d.getMonth() + 1) + "-" + p(d.getDate());
}

function resultMessage(res, desc) {
  if (res.status === "applied") return { kind: "ok", text: "Saved: " + desc };
  if (res.status === "queued") {
    const n = res.pending;
    const count = typeof n === "number" ? n + " pending edit" + (n === 1 ? "" : "s") + "; " : "";
    return { kind: "queued", text: "Queued: " + desc + " (" + count + "apply with helia apply)" };
  }
  return { kind: "error", text: "Rejected: " + (res.error || "edit refused") };
}

const dateOf = (due) => (typeof due === "string" && due ? due.slice(0, 10) : "");
const normStatus = (s) => (s === "in-progress" || s === "done" || s === "cancelled" ? s : "pending");

export default function mount(element, props, slot, api) {
  const doc = element.ownerDocument;
  props = props && typeof props === "object" ? props : {};
  injectStyle(doc, element);
  element.classList.add("helia-agenda");
  const uid = "helia-agenda-" + ++mounts;
  const canPropose = !!(api && typeof api.propose === "function");
  const href = (id) => (api && typeof api.href === "function" ? api.href(id) : encodeURIComponent(String(id)) + ".html");
  const url = (p) => (api && typeof api.url === "function" ? api.url(p) : p);
  const today = typeof props.today === "string" && props.today ? props.today.slice(0, 10) : localToday();
  let dead = false;
  let dragId = null;
  let provisionalN = 0;

  const items = (Array.isArray(props.rows) ? props.rows : [])
    .filter((r) => r && typeof r === "object" && r.id != null)
    .map((r) => ({
      id: String(r.id),
      title: r.title != null && r.title !== "" ? String(r.title) : String(r.id),
      status: normStatus(r.status),
      due: typeof r.due === "string" ? r.due : "",
      priority: typeof r.priority === "string" ? r.priority : "",
      tags: Array.isArray(r.tags) ? r.tags.map(String) : [],
      deadline: str(r.deadline) || str(r.due),
      scheduled: str(r.scheduled),
      repeat: str(r.repeat),
      habit: r.habit === true || r.habit === "true",
      effort: r.effort == null ? "" : String(r.effort),
      blockedBy: Array.isArray(r.blockedBy) ? r.blockedBy.map(String) : [],
      blockedFlag: r.blocked === true || r.blocked === "true",
      log: (Array.isArray(r.log) ? r.log : []).map((d) => dateOf(String(d))).filter(Boolean).sort(),
    }));
  for (const i of items) if (!i.due && i.deadline) i.due = i.deadline;
  const original = new Map((Array.isArray(props.rows) ? props.rows : []).filter((r) => r && r.id != null).map((r) => [String(r.id), r.status == null ? null : r.status]));

  const h = (tag, attrs, ...kids) => {
    const e = doc.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) if (v != null && v !== false) e.setAttribute(k, v === true ? "" : v);
    for (const c of kids) if (c != null) e.appendChild(typeof c === "string" ? doc.createTextNode(c) : c);
    return e;
  };

  const status = h("div", { class: "helia-agenda-status", role: "status", "aria-live": "polite" });
  const announce = (text, kind) => {
    status.textContent = text;
    status.setAttribute("data-kind", kind || "info");
  };

  // ------------------------------------------------------------- columns
  const board = h("div", { class: "helia-agenda-board" });
  const lists = new Map();
  for (const c of COLS) {
    const headId = uid + "-" + c.status;
    const heading = h("h4", { id: headId });
    const list = h("ul", { class: "helia-agenda-list", "aria-labelledby": headId });
    const section = h("section", { class: "helia-agenda-column", "data-status": c.status, "aria-labelledby": headId }, heading, list);
    section.addEventListener("dragover", (ev) => {
      ev.preventDefault();
      if (ev.dataTransfer) ev.dataTransfer.dropEffect = "move";
      section.classList.add("helia-agenda-dropping");
    });
    section.addEventListener("dragleave", () => section.classList.remove("helia-agenda-dropping"));
    section.addEventListener("drop", (ev) => {
      ev.preventDefault();
      section.classList.remove("helia-agenda-dropping");
      let id = dragId;
      if (!id && ev.dataTransfer && typeof ev.dataTransfer.getData === "function") {
        try {
          id = ev.dataTransfer.getData("text/plain");
        } catch (e) {}
      }
      dragId = null;
      if (id) move(id, c.status);
    });
    lists.set(c.status, { heading, list, label: c.label });
    board.appendChild(section);
  }
  const cancelledSummary = h("summary");
  const cancelledList = h("ul", { class: "helia-agenda-list" });
  const cancelled = h("details", { class: "helia-agenda-cancelled" }, cancelledSummary, cancelledList);

  // --------------------------------------------------------------- views
  let view = VIEWS.some((v) => v.id === props.view) ? props.view : "board";
  const tabs = h("div", { class: "helia-agenda-tabs", role: "tablist", "aria-label": "Agenda views" });
  const tabButtons = new Map();
  for (const v of VIEWS) {
    const b = h("button", { type: "button", role: "tab", "data-view": v.id, id: uid + "-tab-" + v.id }, v.label);
    b.addEventListener("click", () => {
      view = v.id;
      render();
    });
    tabButtons.set(v.id, b);
    tabs.appendChild(b);
  }
  const viewBox = h("section", { class: "helia-agenda-view", role: "tabpanel" });

  // ------------------------------------------------------------ new todo
  const titleIn = h("input", { type: "text", id: uid + "-title", required: true, autocomplete: "off", disabled: !canPropose });
  const dueIn = h("input", { type: "date", id: uid + "-due", disabled: !canPropose });
  const prioIn = h("select", { id: uid + "-prio", disabled: !canPropose });
  for (const [v, l] of [["", "None"], ["low", "Low"], ["medium", "Medium"], ["high", "High"]]) prioIn.appendChild(h("option", { value: v }, l));
  prioIn.value = "";
  const addBtn = h("button", { type: "button", "data-action": "add", disabled: !canPropose }, "Add todo");
  const form = h(
    "form",
    { class: "helia-agenda-new", "aria-labelledby": uid + "-new" },
    h("h4", { id: uid + "-new", style: "margin:0 0 .3rem" }, "New todo"),
    h(
      "div",
      { class: "helia-agenda-new-row" },
      h("label", { for: uid + "-title", class: "helia-agenda-grow" }, "Title (required)", titleIn),
      h("label", { for: uid + "-due" }, "Due", dueIn),
      h("label", { for: uid + "-prio" }, "Priority", prioIn),
      addBtn,
    ),
  );
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    add();
  });
  addBtn.addEventListener("click", (ev) => {
    if (ev && ev.preventDefault) ev.preventDefault();
    add();
  });
  titleIn.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      ev.preventDefault();
      add();
    }
  });

  const cal = h("p", { class: "helia-agenda-cal", hidden: true });
  const showCalendar = (link) => {
    if (dead) return;
    cal.replaceChildren(
      h("a", { class: "helia-agenda-calendar", href: link }, "Subscribe to calendar (calendar.ics)"),
      " — a read-only feed; any calendar app can subscribe to it.",
    );
    cal.hidden = false;
  };

  const kids = [];
  if (props.title) kids.push(h("h3", { class: "helia-agenda-title" }, String(props.title)));
  kids.push(status, tabs, viewBox, board, cancelled, form);
  if (!canPropose) kids.push(h("p", { class: "helia-agenda-note" }, "Editing is unavailable here (this page's widget runtime has no edit API); the board is read-only."));
  else kids.push(h("p", { class: "helia-agenda-note" }, "Move cards with the buttons or by dragging. Changes are proposed as edits to your notes."));
  kids.push(cal);
  element.replaceChildren(...kids);

  // ------------------------------------------------------------- actions
  async function propose(edit) {
    try {
      return (await api.propose(edit)) || { status: "rejected", error: "no result" };
    } catch (err) {
      return { status: "rejected", error: (err && err.message) || String(err) };
    }
  }

  async function move(id, to) {
    const item = items.find((i) => i.id === id);
    if (!item || item.provisional || item.status === to) return;
    if (!canPropose) {
      announce("Editing is unavailable on this page.", "error");
      return;
    }
    const res = await propose({ op: "set", id, field: "status", value: to, expected: original.has(id) ? original.get(id) : null });
    if (dead) return;
    const ok = res.status === "applied" || res.status === "queued";
    let desc = "status of “" + item.title + "” → " + to;
    if (ok && to === "done" && parseRepeat(item.repeat)) {
      // The build advances a repeating todo instead of closing it.
      const next = completeRepeating(item, today);
      desc = "“" + item.title + "” done, repeats " + item.repeat + "; next " + next.replace("T", " ");
    } else if (ok) item.status = to;
    const m = resultMessage(res, desc);
    announce(m.text, m.kind);
    render();
  }

  async function add() {
    if (!canPropose) {
      announce("Editing is unavailable on this page.", "error");
      return;
    }
    const title = titleIn.value.trim();
    if (!title) {
      announce("Error: a new todo needs a title.", "error");
      if (typeof titleIn.focus === "function") titleIn.focus();
      return;
    }
    const fields = { status: "pending" };
    const due = dueIn.value.trim();
    if (due) fields.due = due;
    const priority = prioIn.value;
    if (priority) fields.priority = priority;
    const res = await propose({ op: "create", kind: typeof props.kind === "string" && props.kind ? props.kind : "todo", title, fields });
    if (dead) return;
    const ok = res.status === "applied" || res.status === "queued";
    if (ok) {
      items.push({ id: "\u0000new-" + ++provisionalN, title, status: "pending", due, priority, tags: [], deadline: due, scheduled: "", repeat: "", habit: false, effort: "", blockedBy: [], blockedFlag: false, log: [], provisional: true });
      titleIn.value = "";
      dueIn.value = "";
      prioIn.value = "";
    }
    const m = resultMessage(res, "new todo “" + title + "”");
    announce(m.text, m.kind);
    render();
  }

  // -------------------------------------------------------------- render
  function compare(a, b) {
    const da = dateOf(a.due);
    const db = dateOf(b.due);
    if (!!da !== !!db) return da ? -1 : 1;
    if (da !== db) return da < db ? -1 : 1;
    const pa = a.priority in PRIO ? PRIO[a.priority] : 3;
    const pb = b.priority in PRIO ? PRIO[b.priority] : 3;
    return pa - pb || a.title.toLowerCase().localeCompare(b.title.toLowerCase()) || a.id.localeCompare(b.id);
  }

  function card(item) {
    const overdue = !!dateOf(item.due) && dateOf(item.due) < today && item.status !== "done" && item.status !== "cancelled";
    const cls = ["helia-agenda-card"];
    if (overdue) cls.push("helia-agenda-overdue");
    if (item.provisional) cls.push("helia-agenda-provisional");
    const li = h("li", { class: cls.join(" "), "data-id": item.provisional ? null : item.id, draggable: item.provisional || !canPropose ? null : "true" });
    const titleEl = item.provisional
      ? h("span", { class: "helia-agenda-card-title" }, item.title, " (new — pending)")
      : h("a", { class: "helia-agenda-card-title", href: href(item.id) }, item.title);
    li.appendChild(titleEl);
    const meta = h("div", { class: "helia-agenda-meta" });
    if (dateOf(item.due)) meta.appendChild(h("span", { class: "helia-agenda-due" }, "Due " + item.due.replace("T", " ")));
    if (overdue) meta.appendChild(h("span", { class: "helia-agenda-overdue-label" }, "overdue"));
    if (dateOf(item.scheduled)) meta.appendChild(h("span", { class: "helia-agenda-scheduled" }, "Scheduled " + item.scheduled.replace("T", " ")));
    if (item.repeat) meta.appendChild(h("span", { class: "helia-agenda-badge helia-agenda-repeat", title: "repeats" }, "↻ " + item.repeat));
    if (item.effort) meta.appendChild(h("span", { class: "helia-agenda-effort" }, "effort " + item.effort));
    if (item.blockedBy.length && isBlocked(item)) meta.appendChild(h("span", { class: "helia-agenda-blocked" }, "blocked by " + item.blockedBy.join(", ")));
    if (item.priority) meta.appendChild(h("span", { class: "helia-agenda-badge helia-agenda-prio-" + item.priority }, item.priority + " priority"));
    for (const t of item.tags) meta.appendChild(h("span", { class: "helia-agenda-tag" }, "#" + t));
    if (meta.childNodes.length) li.appendChild(meta);
    if (item.habit) li.appendChild(habitGraph(item.log, today, h));
    if (!item.provisional && canPropose) {
      const moves = h("div", { class: "helia-agenda-moves" });
      for (const [label, to] of MOVES[item.status] || []) {
        const b = h("button", { type: "button", "data-move": to, "aria-label": "Move “" + item.title + "” to " + LABEL[to] }, label);
        b.addEventListener("click", () => move(item.id, to));
        moves.appendChild(b);
      }
      li.appendChild(moves);
      li.addEventListener("dragstart", (ev) => {
        dragId = item.id;
        if (ev.dataTransfer) {
          try {
            ev.dataTransfer.setData("text/plain", item.id);
            ev.dataTransfer.effectAllowed = "move";
          } catch (e) {}
        }
      });
      li.addEventListener("dragend", () => {
        dragId = null;
      });
    }
    return li;
  }

  function render() {
    if (dead) return;
    for (const [id, b] of tabButtons) {
      b.setAttribute("aria-selected", id === view ? "true" : "false");
      b.setAttribute("tabindex", id === view ? "0" : "-1");
    }
    const boardView = view === "board";
    board.hidden = !boardView;
    viewBox.hidden = boardView;
    viewBox.setAttribute("aria-labelledby", uid + "-tab-" + view);
    viewBox.setAttribute("data-view", view);
    viewBox.replaceChildren(...(boardView ? [] : renderView(view)));
    if (!boardView) {
      cancelled.hidden = true;
      return;
    }
    for (const c of COLS) {
      const { heading, list, label } = lists.get(c.status);
      const mine = items.filter((i) => i.status === c.status).sort(compare);
      heading.textContent = label + " (" + mine.length + ")";
      list.replaceChildren(...(mine.length ? mine.map(card) : [h("li", { class: "helia-agenda-empty" }, "Nothing here.")]));
    }
    const gone = items.filter((i) => i.status === "cancelled").sort(compare);
    cancelledSummary.textContent = "Cancelled (" + gone.length + ")";
    cancelledList.replaceChildren(...gone.map(card));
    cancelled.hidden = gone.length === 0;
  }

  // Views other than the board: lists of cards.
  const isOpen = (i) => i.status !== "done" && i.status !== "cancelled" && !i.provisional;
  function isBlocked(i) {
    if (!i.blockedBy.length) return i.blockedFlag;
    return i.blockedBy.some((b) => {
      const o = items.find((x) => x.id === b);
      return o ? o.status !== "done" && o.status !== "cancelled" : i.blockedFlag;
    });
  }
  const agendaDate = (i) => dateOf(i.scheduled) || dateOf(i.deadline);
  const late = (i) => !!dateOf(i.deadline) && dateOf(i.deadline) < today;
  const byDate = (a, b) => {
    const da = agendaDate(a) || "9999";
    const db = agendaDate(b) || "9999";
    return da < db ? -1 : da > db ? 1 : compare(a, b);
  };
  const listOf = (list, empty) =>
    h("ul", { class: "helia-agenda-list" }, ...(list.length ? list.map(card) : [h("li", { class: "helia-agenda-empty" }, empty)]));

  function renderView(v) {
    const open = items.filter(isOpen);
    if (v === "today") {
      const overdue = open.filter(late).sort(byDate);
      const now = open
        .filter((i) => !late(i) && (dateOf(i.deadline) === today || (!!dateOf(i.scheduled) && dateOf(i.scheduled) <= today)))
        .sort(byDate);
      const out = [h("h4", {}, "Today (" + today + ")")];
      if (overdue.length) out.push(h("h5", { class: "helia-agenda-subhead" }, "Overdue"), listOf(overdue, ""));
      out.push(listOf(now, overdue.length ? "Nothing else today." : "Nothing scheduled or due today."));
      return out;
    }
    if (v === "week") {
      const out = [h("h4", {}, "This week")];
      for (let k = 0; k < 7; k++) {
        const d = addDays(today, k);
        const day = open.filter((i) => dateOf(i.scheduled) === d || dateOf(i.deadline) === d).sort(compare);
        if (day.length) out.push(h("h5", { class: "helia-agenda-subhead", "data-day": d }, (k === 0 ? "Today" : WEEKDAYS[weekday(d)]) + " " + d), listOf(day, ""));
      }
      if (out.length === 1) out.push(h("p", { class: "helia-agenda-empty" }, "Nothing in the next seven days."));
      return out;
    }
    if (v === "overdue") return [h("h4", {}, "Overdue"), listOf(open.filter(late).sort(byDate), "Nothing overdue.")];
    if (v === "blocked") return [h("h4", {}, "Blocked"), listOf(open.filter(isBlocked).sort(compare), "Nothing blocked.")];
    if (v === "habits") return [h("h4", {}, "Habits"), listOf(items.filter((i) => i.habit && i.status !== "cancelled").sort(compare), "No habits.")];
    return [];
  }

  // A repeating todo completed here: advance its dates as the build will
  // (see crates/helia-build/src/tasks.rs) and log the day. Returns the new
  // primary date (scheduled, else deadline).
  function completeRepeating(item, day) {
    const rep = parseRepeat(item.repeat);
    item.log = [...item.log, day].sort();
    if (item.status === "in-progress") item.status = "pending";
    const primary = item.scheduled ? "scheduled" : item.deadline ? "deadline" : "";
    if (!primary) return (item.scheduled = addUnits(day, rep.unit, rep.n));
    const { date, k } = advance(rep, item[primary], day);
    if (primary === "scheduled" && item.deadline) {
      item.deadline =
        rep.kind === ".+" ? addDays(dateOf(item.deadline), daysBetween(dateOf(item.scheduled), dateOf(date))) + item.deadline.slice(10) : addUnits(item.deadline, rep.unit, k * rep.n);
    }
    item[primary] = date;
    if (item.deadline) item.due = item.deadline;
    return date;
  }

  render();

  // ------------------------------------------------------------ calendar
  const calProp = props.calendar;
  if (typeof calProp === "string" && calProp && calProp !== "auto") {
    showCalendar(url(calProp));
  } else if (calProp === undefined || calProp === "auto") {
    const f = typeof globalThis.fetch === "function" ? globalThis.fetch : null;
    if (f) {
      const link = url("calendar.ics");
      try {
        Promise.resolve(f(link, { method: "HEAD" }))
          .then((res) => {
            if (res && res.ok) showCalendar(link);
          })
          .catch(() => {});
      } catch (e) {}
    }
  }

  return () => {
    dead = true;
    element.replaceChildren();
    element.classList.remove("helia-agenda");
  };
}
