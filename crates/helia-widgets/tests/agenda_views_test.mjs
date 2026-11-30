// Tests of the base-agenda task views (Today / This week / Overdue /
// Blocked / Habits), repeating completion and the habit graph, under the
// DOM shim with a fake widget api.
//
//   node agenda_views_test.mjs <agenda.mjs>
//
// Prints "ok N name" per check and "all ok (N checks)"; exits nonzero on failure.

import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";
import { makeDocument, el, settle } from "./dom_shim.mjs";

const [agendaPath] = process.argv.slice(2);
const mod = await import(pathToFileURL(agendaPath).href);
const mount = mod.default;
globalThis.fetch = async () => ({ ok: false, status: 404 });

let passed = 0;
const ok = (name) => console.log("ok " + ++passed + " " + name);
const SITE = "https://example.net/notes/";

function fakeApi() {
  const proposals = [];
  const api = {
    version: 1,
    entry: "page-0001",
    site: SITE,
    href: (id) => SITE + id + ".html",
    url: (p) => new URL(String(p).replace(/^\/+/, ""), SITE).href,
    proposals,
    reply: (e) => ({ status: "queued", pending: proposals.length }),
    propose: async (e) => {
      proposals.push(structuredClone(e));
      return api.reply(e);
    },
  };
  return api;
}
function host() {
  const doc = makeDocument(SITE + "page-0001.html");
  const root = el(doc, "div", { class: "helia-widget" });
  doc.body.appendChild(root);
  return { doc, root };
}

const TODAY = "2026-09-24"; // a Thursday
const ROWS = [
  { id: "late", title: "Referee report", status: "pending", deadline: "2026-09-20", effort: "2h" },
  { id: "due-alias", title: "Old style due", status: "pending", due: "2026-09-24T17:00" },
  { id: "carried", title: "Carried over", status: "in-progress", scheduled: "2026-09-22" },
  { id: "sat", title: "Saturday", status: "pending", scheduled: "2026-09-26" },
  { id: "next-week", title: "Next week", status: "pending", deadline: "2026-10-01" },
  { id: "blocked", title: "Blocked task", status: "pending", blockedBy: ["late", "done"] },
  { id: "unblocked", title: "Unblocked", status: "pending", blockedBy: ["done"] },
  { id: "flagged", title: "Build-time blocked", status: "pending", blockedBy: ["elsewhere"], blocked: true },
  { id: "done", title: "Finished", status: "done", deadline: "2026-09-01" },
  { id: "rent", title: "Pay rent", status: "pending", deadline: "2026-01-31", repeat: "++1m" },
  {
    id: "stretch",
    title: "Stretch",
    status: "pending",
    scheduled: "2026-09-24T07:30",
    repeat: ".+1d",
    habit: true,
    log: ["2026-09-21", "2026-09-22T08:00:00", "2026-09-23", "2026-09-10"],
  },
];

const ids = (node) => node.querySelectorAll("li.helia-agenda-card").map((li) => li.getAttribute("data-id"));
const tab = (root, v) => root.querySelector('button[role="tab"][data-view="' + v + '"]');
const panel = (root) => root.querySelector(".helia-agenda-view");

{
  const { doc, root } = host();
  const api = fakeApi();
  mount(root, { rows: ROWS, today: TODAY, calendar: null, view: "today" }, doc.createDocumentFragment(), api);
  await settle();
  const tabs = root.querySelectorAll('[role="tab"]').map((b) => b.textContent);
  assert.deepEqual(tabs, ["Today", "This week", "Overdue", "Blocked", "Habits", "Board"]);
  assert.equal(tab(root, "today").getAttribute("aria-selected"), "true");
  assert.equal(root.querySelector(".helia-agenda-board").hidden, true, "board hidden in list views");
  assert.equal(panel(root).getAttribute("data-view"), "today");
  // Overdue first, then today's (deadline today, scheduled today or earlier).
  assert.deepEqual(ids(panel(root)), ["rent", "late", "carried", "due-alias", "stretch"]);
  assert.equal(panel(root).querySelector("h5").textContent, "Overdue");
  ok("today: overdue and due/scheduled today; due is an alias of deadline");

  tab(root, "week").click();
  await settle();
  assert.equal(panel(root).getAttribute("data-view"), "week");
  const days = panel(root).querySelectorAll("h5").map((h) => h.getAttribute("data-day"));
  assert.deepEqual(days, ["2026-09-24", "2026-09-26"], "days with something, in order");
  assert.ok(panel(root).querySelectorAll("h5")[1].textContent.startsWith("Sat"));
  assert.deepEqual(ids(panel(root)), ["due-alias", "stretch", "sat"]);
  assert.ok(!ids(panel(root)).includes("next-week"), "2026-10-01 is beyond seven days");
  ok("this week: grouped by day, seven days from today");

  tab(root, "overdue").click();
  await settle();
  assert.deepEqual(ids(panel(root)), ["rent", "late"], "oldest deadline first; done is never overdue");
  ok("overdue view");

  tab(root, "blocked").click();
  await settle();
  assert.deepEqual(ids(panel(root)), ["blocked", "flagged"]);
  const card = panel(root).querySelector('li[data-id="blocked"]');
  assert.ok(card.textContent.includes("blocked by late, done"));
  ok("blocked view: open blockers in the rows, or the build-time flag");

  tab(root, "habits").click();
  await settle();
  assert.deepEqual(ids(panel(root)), ["stretch"]);
  const cells = panel(root).querySelectorAll(".helia-agenda-habit-day");
  assert.equal(cells.length, 21);
  assert.equal(cells[0].getAttribute("data-day"), "2026-09-04");
  assert.equal(cells[20].getAttribute("data-day"), TODAY);
  const done = cells.filter((c) => c.getAttribute("class").includes("helia-agenda-habit-done")).map((c) => c.getAttribute("data-day"));
  assert.deepEqual(done, ["2026-09-10", "2026-09-21", "2026-09-22", "2026-09-23"]);
  assert.ok(panel(root).querySelector(".helia-agenda-habit-count").textContent.includes("4/21, streak 3"));
  ok("habits view: 21-day consistency graph with count and streak");

  // Completing the habit (a .+1d repeater) from the Habits view.
  panel(root).querySelector('li[data-id="stretch"] button[data-move="done"]').click();
  await settle();
  assert.deepEqual(api.proposals.at(-1), { op: "set", id: "stretch", field: "status", value: "done", expected: "pending" });
  const status = root.querySelector(".helia-agenda-status").textContent;
  assert.ok(status.includes("repeats .+1d; next 2026-09-25 07:30"), status);
  const after = panel(root).querySelectorAll(".helia-agenda-habit-done").map((c) => c.getAttribute("data-day"));
  assert.ok(after.includes(TODAY), "today logged");
  assert.ok(panel(root).querySelector(".helia-agenda-habit-count").textContent.includes("streak 4"));
  ok("completing a repeating todo proposes done, logs today, shows the next date");

  // ++1m on the board: stays pending with an advanced deadline.
  tab(root, "board").click();
  await settle();
  assert.equal(root.querySelector(".helia-agenda-board").hidden, false);
  assert.equal(panel(root).hidden, true);
  const rent = () => root.querySelector('section[data-status="pending"] li[data-id="rent"]');
  rent().querySelector('button[data-move="done"]').click();
  await settle();
  assert.ok(rent(), "still pending");
  assert.ok(rent().textContent.includes("Due 2026-09-30"), rent().textContent);
  assert.ok(!rent().classList.contains("helia-agenda-overdue"));
  assert.ok(rent().textContent.includes("↻ ++1m"));
  // A non-repeating todo still moves to Done.
  root.querySelector('li[data-id="late"] button[data-move="done"]').click();
  await settle();
  assert.ok(root.querySelector('section[data-status="done"] li[data-id="late"]'));
  ok("board: repeating todos advance instead of moving to Done");

  // Rejected completion changes nothing.
  api.reply = () => ({ status: "rejected", error: "conflict" });
  tab(root, "today").click();
  await settle();
  const before = ids(panel(root));
  panel(root).querySelector('li[data-id="carried"] button[data-move="done"]').click();
  await settle();
  assert.deepEqual(ids(panel(root)), before);
  ok("rejected completion leaves the view unchanged");
}

// Default view is the board (backward compatible); unknown views fall back.
{
  const { doc, root } = host();
  mount(root, { rows: ROWS, today: TODAY, calendar: null, view: "nonsense" }, doc.createDocumentFragment(), fakeApi());
  await settle();
  assert.equal(tab(root, "board").getAttribute("aria-selected"), "true");
  assert.equal(root.querySelector(".helia-agenda-board").hidden, false);
  ok("unknown view falls back to the board");
}

// Empty views say so; read-only pages still show views.
{
  const { doc, root } = host();
  mount(root, { rows: [], today: TODAY, calendar: null, view: "week" }, doc.createDocumentFragment(), null);
  await settle();
  assert.ok(panel(root).textContent.includes("Nothing in the next seven days."));
  tab(root, "overdue").click();
  await settle();
  assert.ok(panel(root).textContent.includes("Nothing overdue."));
  ok("empty views and read-only mounts");
}

// Repeater arithmetic exported for tests (mirrors crates/helia-build/src/tasks.rs).
{
  const r = (s) => mod.parseRepeat(s);
  assert.equal(mod.addMonths("2026-01-31", 1), "2026-02-28");
  assert.equal(mod.addMonths("2028-01-31", 1), "2028-02-29");
  assert.equal(mod.addMonths("2028-02-29", 12), "2029-02-28");
  assert.equal(mod.addMonths("2026-12-31", -10), "2026-02-28");
  assert.deepEqual(mod.advance(r("+1w"), "2026-09-01", TODAY), { date: "2026-09-08", k: 1 });
  assert.deepEqual(mod.advance(r("++1w"), "2026-09-01", TODAY), { date: "2026-09-29", k: 4 });
  assert.deepEqual(mod.advance(r(".+2d"), "2026-09-01T08:00", TODAY), { date: "2026-09-26T08:00", k: 1 });
  assert.equal(r("1w"), null);
  assert.equal(r("+0d"), null);
  assert.deepEqual(r(".+2d/4d"), { kind: ".+", n: 2, unit: "d" });
  ok("repeater arithmetic");
}

console.log("all ok (" + passed + " checks)");
