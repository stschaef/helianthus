// Tests of the showcase widgets in base/assets (base-library, base-agenda,
// base-counter) under the DOM shim, with a fake widget `api`.
//
//   node widgets_test.mjs <library.mjs> <agenda.mjs> <counter.mjs>
//
// Prints "ok N name" per check and "all ok (N checks)"; exits nonzero on failure.

import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";
import { makeDocument, el, settle, typeInto, press, Event } from "./dom_shim.mjs";

const [libPath, agendaPath, counterPath] = process.argv.slice(2);
if (!libPath || !agendaPath || !counterPath) {
  console.error("usage: node widgets_test.mjs <library.mjs> <agenda.mjs> <counter.mjs>");
  process.exit(2);
}
const load = async (p) => {
  const m = await import(pathToFileURL(p).href);
  assert.equal(typeof m.default, "function", p + " default-exports mount");
  return m.default;
};
const mountLibrary = await load(libPath);
const mountAgenda = await load(agendaPath);
const mountCounter = await load(counterPath);

let passed = 0;
const ok = (name) => {
  passed++;
  console.log("ok " + passed + " " + name);
};

const SITE = "https://example.net/notes/";

// Network stub: agenda probes calendar.ics with HEAD when `calendar` is "auto"/absent.
const fetches = [];
let fetchOk = false;
globalThis.fetch = async (url, init) => {
  fetches.push({ url: String(url), init });
  return { ok: fetchOk, status: fetchOk ? 200 : 404 };
};

// Clipboard stub.
const clipboard = [];
const fakeClipboard = { writeText: async (t) => void clipboard.push(t) };
try {
  Object.defineProperty(globalThis.navigator, "clipboard", { value: fakeClipboard, configurable: true, writable: true });
} catch (e) {
  Object.defineProperty(globalThis, "navigator", { value: { clipboard: fakeClipboard }, configurable: true, writable: true });
}
assert.equal(globalThis.navigator.clipboard, fakeClipboard);

function memoryStore(map) {
  map = map || new Map();
  const c = (v) => (v === undefined ? undefined : structuredClone(v));
  return {
    map,
    get: async (k, d) => (map.has(k) ? c(map.get(k)) : d),
    set: async (k, v) => void map.set(k, c(v)),
    delete: async (k) => void map.delete(k),
    keys: async () => [...map.keys()].sort(),
  };
}

/** A fake widget api. `opts.store` shares device-local storage across mounts. */
function fakeApi(opts) {
  opts = opts || {};
  const proposals = [];
  const api = {
    version: 1,
    entry: opts.entry || "page-0001",
    site: SITE,
    canEdit: false,
    href: (id) => SITE + id + ".html",
    url: (p) => new URL(String(p).replace(/^\/+/, ""), SITE).href,
    local: memoryStore(opts.store),
    shared: memoryStore(),
    proposals,
    reply: opts.reply || ((e) => ({ status: "queued", pending: proposals.length })),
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

const texts = (nodes) => nodes.map((n) => n.textContent.trim());

// ================================================================= library

const REFS = [
  {
    id: "lambek1958",
    title: "The Mathematics of Sentence Structure",
    author: ["Joachim Lambek"],
    year: 1958,
    "entry-type": "article",
    container: "American Mathematical Monthly",
    doi: "10.2307/2310058",
    tags: ["logic", "linguistics"],
    reading: "read",
    rating: 5,
  },
  {
    id: "maclane1971",
    title: "Categories for the Working Mathematician",
    author: ["Saunders Mac Lane"],
    year: 1971,
    "entry-type": "book",
    publisher: "Springer",
    tags: ["category-theory"],
    pdf: "assets/abc123.pdf",
    bibtex: "@book{maclane1971,\n  title = {CWM}\n}",
  },
  {
    id: "cohen2016",
    title: "Cubical Type Theory",
    author: ["Cyril Cohen", "Thierry Coquand", "Simon Huber", "Anders Mörtberg"],
    year: 2016,
    "entry-type": "inproceedings",
    container: "TYPES 2015",
    tags: ["type-theory", "logic"],
    reading: "to-read",
    notes: "read section 3",
  },
  { id: "noyear", title: "Untitled Draft", pdf: { url: "/assets/draft.pdf", name: "drafts/untitled.pdf" } },
];

const libRows = (root) => root.querySelectorAll("tbody tr[data-id]");
const libIds = (root) => libRows(root).map((r) => r.getAttribute("data-id"));
const rowOf = (root, id) => root.querySelector('tbody tr[data-id="' + id + '"]');
const panelOf = (root, id) => root.querySelector('tbody tr[data-panel-for="' + id + '"]');
const thOf = (root, label) => root.querySelectorAll("thead th").find((th) => th.textContent.trim() === label);

{
  const { doc, root } = host();
  const api = fakeApi();
  const cleanup = mountLibrary(root, { rows: REFS, title: "Library" }, doc.createDocumentFragment(), api);
  await settle();
  assert.equal(typeof cleanup, "function");
  assert.ok(root.classList.contains("helia-library"));
  assert.ok(doc.getElementById("helia-library-style"), "style injected into head");
  assert.equal(libRows(root).length, 4, "one row per reference");
  const link = rowOf(root, "cohen2016").querySelector("a");
  assert.equal(link.getAttribute("href"), SITE + "cohen2016.html");
  assert.equal(link.textContent, "Cubical Type Theory");
  assert.ok(rowOf(root, "cohen2016").textContent.includes("Cyril Cohen, Thierry Coquand, Simon Huber, Anders Mörtberg"));
  ok("library renders one row per reference with api.href links");

  // Default sort: year descending, missing year last.
  assert.deepEqual(libIds(root), ["cohen2016", "maclane1971", "lambek1958", "noyear"]);
  const yearTh = thOf(root, "Year");
  assert.equal(yearTh.getAttribute("aria-sort"), "descending");
  assert.equal(thOf(root, "Title").getAttribute("aria-sort"), "none");
  yearTh.querySelector("button").click();
  await settle();
  assert.deepEqual(libIds(root), ["lambek1958", "maclane1971", "cohen2016", "noyear"]);
  assert.equal(thOf(root, "Year").getAttribute("aria-sort"), "ascending");
  thOf(root, "Year").querySelector("button").click();
  await settle();
  assert.equal(thOf(root, "Year").getAttribute("aria-sort"), "descending");
  assert.deepEqual(libIds(root), ["cohen2016", "maclane1971", "lambek1958", "noyear"]);
  thOf(root, "Title").querySelector("button").click();
  await settle();
  assert.equal(thOf(root, "Title").getAttribute("aria-sort"), "ascending");
  assert.equal(thOf(root, "Year").getAttribute("aria-sort"), "none");
  assert.deepEqual(libIds(root), ["maclane1971", "cohen2016", "lambek1958", "noyear"]);
  ok("library sorting toggles order and aria-sort");

  // Text filter.
  const count = root.querySelector(".helia-library-count");
  assert.equal(count.textContent, "4 of 4 references");
  assert.equal(count.getAttribute("aria-live"), "polite");
  const q = root.querySelector('input[type="search"]');
  assert.ok(root.querySelector('label[for="' + q.id + '"]'), "filter input is labelled");
  typeInto(q, "LOGIC");
  await settle();
  assert.deepEqual(libIds(root).sort(), ["cohen2016", "lambek1958"], "tags match case-insensitively");
  assert.equal(count.textContent, "2 of 4 references");
  typeInto(q, "coquand");
  await settle();
  assert.deepEqual(libIds(root), ["cohen2016"], "authors match");
  typeInto(q, "");
  await settle();
  assert.equal(libRows(root).length, 4);
  ok("library text filter reduces rows and updates the count");

  // Status and tag filters.
  const [statusFilter, tagFilter] = root.querySelectorAll(".helia-library-toolbar select");
  typeInto(statusFilter, "unset");
  await settle();
  assert.deepEqual(libIds(root).sort(), ["maclane1971", "noyear"]);
  typeInto(statusFilter, "all");
  assert.ok(texts(tagFilter.options).includes("category-theory"));
  typeInto(tagFilter, "logic");
  await settle();
  assert.deepEqual(libIds(root).sort(), ["cohen2016", "lambek1958"]);
  typeInto(tagFilter, "all");
  await settle();
  ok("library status and tag filters");

  // View persisted.
  const saved = await api.local.get("view");
  assert.deepEqual(saved, { q: "", status: "all", tag: "all", sort: "title", dir: "asc" });
  ok("library view state persisted to api.local");

  // Status select → proposal with expected = null (absent at build time).
  const statusSel = () => rowOf(root, "maclane1971").querySelector('select[data-field="reading"]');
  assert.equal(statusSel().value, "");
  assert.ok(statusSel().getAttribute("aria-label").includes("Categories for the Working Mathematician"));
  typeInto(statusSel(), "read");
  await settle();
  assert.equal(api.proposals.length, 1);
  assert.deepEqual(api.proposals[0], { op: "set", id: "maclane1971", field: "reading", value: "read", expected: null });
  assert.equal(statusSel().value, "read", "updated optimistically");
  const status = root.querySelector(".helia-library-status");
  assert.equal(status.getAttribute("aria-live"), "polite");
  assert.equal(status.textContent, "Queued: status of “Categories for the Working Mathematician” → read (1 pending edit; apply with helia apply)");
  // Second change keeps the build-time expected.
  typeInto(statusSel(), "reading");
  await settle();
  assert.deepEqual(api.proposals[1], { op: "set", id: "maclane1971", field: "reading", value: "reading", expected: null });
  assert.ok(status.textContent.includes("(2 pending edits; apply with helia apply)"));
  // A row that had a value: expected is the original.
  typeInto(rowOf(root, "lambek1958").querySelector('select[data-field="reading"]'), "reading");
  await settle();
  typeInto(rowOf(root, "lambek1958").querySelector('select[data-field="reading"]'), "to-read");
  await settle();
  assert.deepEqual(api.proposals[2], { op: "set", id: "lambek1958", field: "reading", value: "reading", expected: "read" });
  assert.deepEqual(api.proposals[3], { op: "set", id: "lambek1958", field: "reading", value: "to-read", expected: "read" });
  ok("library status select proposes with the original expected, twice");

  // Rating → number.
  typeInto(rowOf(root, "lambek1958").querySelector('select[data-field="rating"]'), "3");
  await settle();
  assert.deepEqual(api.proposals[4], { op: "set", id: "lambek1958", field: "rating", value: 3, expected: 5 });
  assert.equal(typeof api.proposals[4].value, "number");
  typeInto(rowOf(root, "lambek1958").querySelector('select[data-field="rating"]'), "4");
  await settle();
  assert.equal(api.proposals[5].expected, 5, "still the build-time rating");
  ok("library rating proposes a number value");

  // Cite.
  rowOf(root, "cohen2016").querySelector('button[data-action="cite"]').click();
  await settle();
  assert.equal(clipboard.at(-1), "@cohen2016");
  assert.equal(status.textContent, "Copied @cohen2016");
  ok("library Cite copies @id");

  // BibTeX: stored vs generated.
  rowOf(root, "maclane1971").querySelector('button[data-action="bibtex"]').click();
  await settle();
  assert.equal(clipboard.at(-1), REFS[1].bibtex);
  rowOf(root, "cohen2016").querySelector('button[data-action="bibtex"]').click();
  await settle();
  assert.equal(
    clipboard.at(-1),
    "@inproceedings{cohen2016,\n  author = {Cyril Cohen and Thierry Coquand and Simon Huber and Anders Mörtberg},\n  title = {Cubical Type Theory},\n  year = {2016},\n  booktitle = {TYPES 2015}\n}",
  );
  rowOf(root, "lambek1958").querySelector('button[data-action="bibtex"]').click();
  await settle();
  assert.equal(
    clipboard.at(-1),
    "@article{lambek1958,\n  author = {Joachim Lambek},\n  title = {The Mathematics of Sentence Structure},\n  year = {1958},\n  journal = {American Mathematical Monthly},\n  doi = {10.2307/2310058}\n}",
  );
  rowOf(root, "noyear").querySelector('button[data-action="bibtex"]').click();
  await settle();
  assert.equal(clipboard.at(-1), "@misc{noyear,\n  title = {Untitled Draft}\n}");
  ok("library BibTeX copies stored entry or generates one");

  // PDF links.
  const pdf = rowOf(root, "maclane1971").querySelector('a[data-action="pdf"]');
  assert.equal(pdf.getAttribute("href"), SITE + "assets/abc123.pdf");
  assert.equal(pdf.getAttribute("target"), "_blank");
  assert.equal(pdf.getAttribute("rel"), "noopener");
  assert.equal(rowOf(root, "noyear").querySelector('a[data-action="pdf"]').getAttribute("href"), SITE + "assets/draft.pdf");
  assert.equal(rowOf(root, "cohen2016").querySelector('a[data-action="pdf"]'), null, "no PDF link without pdf");
  ok("library PDF link resolved via api.url");

  // Download links: the same file, saved under its own name, else the ID.
  const dl = rowOf(root, "maclane1971").querySelector('a[data-action="download"]');
  assert.equal(dl.getAttribute("href"), SITE + "assets/abc123.pdf");
  assert.equal(dl.getAttribute("download"), "maclane1971.pdf");
  assert.equal(dl.textContent, "Download");
  assert.equal(rowOf(root, "noyear").querySelector('a[data-action="download"]').getAttribute("download"), "untitled.pdf");
  assert.equal(rowOf(root, "cohen2016").querySelector('a[data-action="download"]'), null, "no download link without pdf");
  ok("library Download link names the file");

  // Notes: toggle, draft, save.
  const notesBtn = rowOf(root, "cohen2016").querySelector('button[data-action="notes"]');
  assert.equal(notesBtn.getAttribute("aria-expanded"), "false");
  assert.equal(panelOf(root, "cohen2016").hidden, true);
  notesBtn.click();
  await settle();
  assert.equal(notesBtn.getAttribute("aria-expanded"), "true");
  assert.equal(panelOf(root, "cohen2016").hidden, false);
  const ta = panelOf(root, "cohen2016").querySelector("textarea");
  assert.equal(ta.value, "read section 3", "prefilled with the row's notes");
  const taLabel = root.querySelector('label[for="' + ta.id + '"]');
  assert.equal(taLabel.textContent, "Notes on Cubical Type Theory");
  typeInto(ta, "read sections 3 and 4");
  await settle();
  assert.equal(await api.local.get("draft:cohen2016"), "read sections 3 and 4", "draft persisted before saving");
  panelOf(root, "cohen2016").querySelector('button[data-action="save-notes"]').click();
  await settle();
  assert.deepEqual(api.proposals.at(-1), { op: "set", id: "cohen2016", field: "notes", value: "read sections 3 and 4", expected: "read section 3" });
  assert.equal(await api.local.get("draft:cohen2016"), undefined, "draft cleared on success");
  assert.equal(panelOf(root, "cohen2016").hidden, false, "panel stays open across re-render");
  assert.equal(panelOf(root, "cohen2016").querySelector("textarea").value, "read sections 3 and 4");
  ok("library notes: draft in api.local, save proposes notes");

  // Tags save → array.
  const tagsIn = panelOf(root, "cohen2016").querySelector('input[type="text"]');
  assert.equal(root.querySelector('label[for="' + tagsIn.id + '"]').textContent, "Tags for Cubical Type Theory (comma-separated)");
  assert.equal(tagsIn.value, "type-theory, logic");
  typeInto(tagsIn, " type-theory , hott,, cubical ");
  panelOf(root, "cohen2016").querySelector('button[data-action="save-tags"]').click();
  await settle();
  assert.deepEqual(api.proposals.at(-1), { op: "set", id: "cohen2016", field: "tags", value: ["type-theory", "hott", "cubical"], expected: ["type-theory", "logic"] });
  assert.ok(rowOf(root, "cohen2016").textContent.includes("hott"), "tags updated optimistically");
  ok("library tags save proposes an array");

  // Rejected → revert + announce.
  api.reply = () => ({ status: "rejected", error: "conflict: reading changed" });
  const before = api.proposals.length;
  typeInto(rowOf(root, "cohen2016").querySelector('select[data-field="reading"]'), "read");
  await settle();
  assert.equal(api.proposals.length, before + 1);
  assert.equal(rowOf(root, "cohen2016").querySelector('select[data-field="reading"]').value, "to-read", "reverted");
  assert.equal(status.textContent, "Rejected: conflict: reading changed");
  assert.equal(status.getAttribute("data-kind"), "error");
  ok("library rejected edit reverts and announces");

  // Applied.
  api.reply = () => ({ status: "applied" });
  typeInto(rowOf(root, "cohen2016").querySelector('select[data-field="reading"]'), "reading");
  await settle();
  assert.ok(status.textContent.startsWith("Saved: "), status.textContent);
  ok("library applied edit announces Saved");

  // Remount with the same local storage restores the view.
  cleanup();
  assert.equal(root.childNodes.length, 0, "cleanup empties the element");
  const api2 = fakeApi({ store: api.local.map });
  await api2.local.set("view", { q: "cubical", status: "all", tag: "all", sort: "year", dir: "asc" });
  mountLibrary(root, { rows: REFS }, doc.createDocumentFragment(), api2);
  await settle();
  assert.equal(root.querySelector('input[type="search"]').value, "cubical");
  assert.deepEqual(libIds(root), ["cohen2016"]);
  assert.equal(thOf(root, "Year").getAttribute("aria-sort"), "ascending");
  assert.equal(root.querySelector(".helia-library-count").textContent, "1 of 4 references");
  ok("library view restored on remount");
}

// Draft restored from api.local on a fresh mount.
{
  const { doc, root } = host();
  const api = fakeApi();
  await api.local.set("draft:cohen2016", "unsaved draft");
  mountLibrary(root, { rows: REFS }, doc.createDocumentFragment(), api);
  await settle();
  rowOf(root, "cohen2016").querySelector('button[data-action="notes"]').click();
  await settle();
  assert.equal(panelOf(root, "cohen2016").querySelector("textarea").value, "unsaved draft");
  ok("library notes draft restored from api.local");
}

// No api (old 3-argument runtime).
{
  const { doc, root } = host();
  mountLibrary(root, { rows: REFS }, doc.createDocumentFragment());
  await settle();
  assert.equal(libRows(root).length, 4);
  assert.ok(rowOf(root, "cohen2016").querySelector('select[data-field="reading"]').disabled, "edit controls disabled");
  assert.ok(root.textContent.includes("Editing is unavailable"));
  assert.equal(rowOf(root, "cohen2016").querySelector("a").getAttribute("href"), "cohen2016.html");
  mountLibrary(root, undefined, doc.createDocumentFragment());
  await settle();
  assert.equal(root.querySelector(".helia-library-count").textContent, "0 of 0 references");
  ok("library mounts without api (read-only) and with no props");
}

// ================================================================== agenda

const TODOS = [
  { id: "t-late", title: "Write referee report", status: "pending", due: "2026-09-01", priority: "high" },
  { id: "t-soon", title: "Book flights", status: "pending", due: "2026-10-01T09:00:00", priority: "low" },
  { id: "t-soon2", title: "Answer email", status: "pending", due: "2026-10-01", priority: "medium" },
  { id: "t-nodue", title: "Read paper", status: "pending", tags: ["reading"] },
  { id: "t-prog", title: "Draft chapter 2", status: "in-progress", due: "2026-09-20" },
  { id: "t-done", title: "Submit abstract", status: "done", due: "2026-09-02" },
  { id: "t-cx", title: "Old idea", status: "cancelled" },
];

const column = (root, status) => root.querySelector('section[data-status="' + status + '"]');
const colIds = (root, status) => column(root, status).querySelectorAll("li.helia-agenda-card").map((li) => li.getAttribute("data-id"));
const cardOf = (root, id) => root.querySelector('li[data-id="' + id + '"]');

{
  const { doc, root } = host();
  const api = fakeApi();
  const cleanup = mountAgenda(root, { rows: TODOS, today: "2026-09-24", calendar: null }, doc.createDocumentFragment(), api);
  await settle();
  assert.equal(typeof cleanup, "function");
  assert.ok(root.classList.contains("helia-agenda"));
  assert.ok(doc.getElementById("helia-agenda-style"));
  assert.deepEqual(colIds(root, "pending"), ["t-late", "t-soon2", "t-soon", "t-nodue"], "due asc, then priority, no due last");
  assert.deepEqual(colIds(root, "in-progress"), ["t-prog"]);
  assert.deepEqual(colIds(root, "done"), ["t-done"]);
  const details = root.querySelector("details.helia-agenda-cancelled");
  assert.equal(details.querySelector("summary").textContent, "Cancelled (1)");
  assert.equal(details.hasAttribute("open"), false, "collapsed");
  assert.ok(details.querySelector('li[data-id="t-cx"]'));
  assert.equal(cardOf(root, "t-late").querySelector("a").getAttribute("href"), SITE + "t-late.html");
  assert.ok(column(root, "pending").querySelector("h4").textContent.startsWith("Pending"));
  ok("agenda cards land in the right columns sorted by due");

  assert.ok(cardOf(root, "t-late").classList.contains("helia-agenda-overdue"));
  assert.ok(cardOf(root, "t-late").textContent.includes("overdue"), "visible overdue label");
  assert.ok(cardOf(root, "t-prog").classList.contains("helia-agenda-overdue"));
  assert.ok(!cardOf(root, "t-done").classList.contains("helia-agenda-overdue"), "done is never overdue");
  assert.ok(!cardOf(root, "t-soon").classList.contains("helia-agenda-overdue"));
  assert.ok(cardOf(root, "t-late").textContent.includes("high priority"));
  ok("agenda overdue class and label with today override");

  // Move buttons.
  const start = cardOf(root, "t-late").querySelector('button[data-move="in-progress"]');
  assert.equal(start.textContent, "Start");
  assert.equal(start.getAttribute("aria-label"), "Move “Write referee report” to In progress");
  assert.deepEqual(texts(cardOf(root, "t-prog").querySelectorAll(".helia-agenda-moves button")), ["Back to pending", "Done"]);
  assert.ok(texts(cardOf(root, "t-done").querySelectorAll(".helia-agenda-moves button")).includes("Reopen"));
  start.click();
  await settle();
  assert.deepEqual(api.proposals[0], { op: "set", id: "t-late", field: "status", value: "in-progress", expected: "pending" });
  assert.deepEqual(colIds(root, "in-progress"), ["t-late", "t-prog"]);
  assert.ok(!colIds(root, "pending").includes("t-late"));
  const status = root.querySelector(".helia-agenda-status");
  assert.equal(status.getAttribute("aria-live"), "polite");
  assert.equal(status.textContent, "Queued: status of “Write referee report” → in-progress (1 pending edit; apply with helia apply)");
  cardOf(root, "t-late").querySelector('button[data-move="done"]').click();
  await settle();
  assert.deepEqual(api.proposals[1], { op: "set", id: "t-late", field: "status", value: "done", expected: "pending" }, "original expected");
  assert.ok(colIds(root, "done").includes("t-late"));
  assert.ok(!cardOf(root, "t-late").classList.contains("helia-agenda-overdue"));
  ok("agenda move button proposes status with original expected and moves the card");

  // Drag and drop (dataTransfer null in the shim).
  assert.equal(cardOf(root, "t-nodue").getAttribute("draggable"), "true");
  cardOf(root, "t-nodue").dispatchEvent(new Event("dragstart"));
  const over = new Event("dragover");
  column(root, "done").dispatchEvent(over);
  assert.ok(over.defaultPrevented, "dragover allows the drop");
  column(root, "done").dispatchEvent(new Event("drop"));
  await settle();
  assert.deepEqual(api.proposals[2], { op: "set", id: "t-nodue", field: "status", value: "done", expected: "pending" });
  assert.ok(colIds(root, "done").includes("t-nodue"));
  // Dropping on the same column proposes nothing.
  cardOf(root, "t-nodue").dispatchEvent(new Event("dragstart"));
  column(root, "done").dispatchEvent(new Event("drop"));
  await settle();
  assert.equal(api.proposals.length, 3);
  ok("agenda drop on a column proposes the status edit");

  // Rejected move reverts.
  api.reply = () => ({ status: "rejected", error: "stale" });
  cardOf(root, "t-prog").querySelector('button[data-move="done"]').click();
  await settle();
  assert.ok(colIds(root, "in-progress").includes("t-prog"));
  assert.equal(status.textContent, "Rejected: stale");
  api.reply = (e) => ({ status: "queued", pending: api.proposals.length });
  ok("agenda rejected move stays put and announces");

  // New todo.
  const titleIn = root.querySelector('input[type="text"]');
  const dueIn = root.querySelector('input[type="date"]');
  const prioIn = root.querySelector(".helia-agenda-new select");
  for (const c of [titleIn, dueIn, prioIn]) assert.ok(root.querySelector('label[for="' + c.id + '"]'), "labelled control");
  const addBtn = root.querySelector('button[data-action="add"]');
  const n0 = api.proposals.length;
  addBtn.click();
  await settle();
  assert.equal(api.proposals.length, n0, "empty title proposes nothing");
  assert.ok(status.textContent.toLowerCase().includes("title"), status.textContent);
  assert.equal(status.getAttribute("data-kind"), "error");
  typeInto(titleIn, "  Review PR  ");
  addBtn.click();
  await settle();
  assert.deepEqual(api.proposals.at(-1), { op: "create", kind: "todo", title: "Review PR", fields: { status: "pending" } });
  const prov = column(root, "pending").querySelector("li.helia-agenda-provisional");
  assert.ok(prov, "provisional card in Pending");
  assert.ok(prov.textContent.includes("Review PR (new — pending)"));
  assert.equal(titleIn.value, "", "form cleared");
  typeInto(titleIn, "Pay invoice");
  typeInto(dueIn, "2026-10-05");
  typeInto(prioIn, "high");
  press(titleIn, "Enter");
  await settle();
  assert.deepEqual(api.proposals.at(-1), { op: "create", kind: "todo", title: "Pay invoice", fields: { status: "pending", due: "2026-10-05", priority: "high" } });
  assert.equal(column(root, "pending").querySelectorAll("li.helia-agenda-provisional").length, 2);
  ok("agenda new todo proposes create, omits empty fields, adds provisional card");

  assert.equal(root.querySelector("a.helia-agenda-calendar"), null, "calendar: null → no link");
  cleanup();
  assert.equal(root.childNodes.length, 0);
  ok("agenda no calendar link when calendar is null");
}

// Custom kind, calendar string, calendar auto.
{
  const { doc, root } = host();
  const api = fakeApi();
  mountAgenda(root, { rows: [], kind: "task", calendar: "feeds/calendar.ics" }, doc.createDocumentFragment(), api);
  await settle();
  const a = root.querySelector("a.helia-agenda-calendar");
  assert.ok(a);
  assert.equal(a.getAttribute("href"), SITE + "feeds/calendar.ics");
  assert.equal(a.textContent, "Subscribe to calendar (calendar.ics)");
  assert.ok(a.parentNode.textContent.includes("read-only feed"));
  typeInto(root.querySelector('input[type="text"]'), "X");
  root.querySelector('button[data-action="add"]').click();
  await settle();
  assert.equal(api.proposals[0].kind, "task");
  ok("agenda calendar link when calendar is a string; custom kind");

  const nf = fetches.length;
  fetchOk = true;
  const h2 = host();
  mountAgenda(h2.root, { rows: [], calendar: "auto" }, h2.doc.createDocumentFragment(), fakeApi());
  await settle();
  assert.equal(fetches.length, nf + 1);
  assert.equal(fetches.at(-1).url, SITE + "calendar.ics");
  assert.equal(fetches.at(-1).init.method, "HEAD");
  assert.equal(h2.root.querySelector("a.helia-agenda-calendar").getAttribute("href"), SITE + "calendar.ics");
  fetchOk = false;
  const h3 = host();
  mountAgenda(h3.root, { rows: [] }, h3.doc.createDocumentFragment(), fakeApi());
  await settle();
  assert.equal(h3.root.querySelector("a.helia-agenda-calendar"), null, "HEAD not ok → no link");
  ok("agenda calendar auto-detected with a HEAD request");
}

// No api.
{
  const { doc, root } = host();
  mountAgenda(root, { rows: TODOS, calendar: false }, doc.createDocumentFragment());
  await settle();
  assert.equal(colIds(root, "pending").length, 4);
  assert.equal(root.querySelectorAll(".helia-agenda-moves button").length, 0, "no move buttons");
  assert.ok(root.querySelector('button[data-action="add"]').disabled);
  assert.ok(root.textContent.includes("Editing is unavailable"));
  mountAgenda(root, null, doc.createDocumentFragment());
  await settle();
  ok("agenda mounts without api (read-only)");
}

// ================================================================= counter

{
  const { doc, root } = host();
  const api = fakeApi({ entry: "page-0001" });
  const cleanup = mountCounter(root, { start: 2 }, doc.createDocumentFragment(), api);
  await settle();
  assert.ok(root.classList.contains("helia-counter"));
  assert.ok(doc.getElementById("helia-counter-style"));
  const out = () => root.querySelector("output");
  assert.equal(out().textContent, "count: 2");
  assert.ok(root.textContent.includes("Counted on this device only"));
  const inc = root.querySelector('button[data-action="increment"]');
  assert.equal(inc.textContent, "Increment");
  inc.click();
  inc.click();
  inc.click();
  await settle();
  assert.equal(out().textContent, "count: 5");
  assert.equal(await api.local.get("count"), 5);
  cleanup();

  const api2 = fakeApi({ store: api.local.map });
  mountCounter(root, { start: 2 }, doc.createDocumentFragment(), api2);
  await settle();
  assert.equal(out().textContent, "count: 5", "second mount shows the stored value");
  ok("counter increments stored in api.local and restored");

  root.querySelector('button[data-action="commit"]').click();
  await settle();
  assert.deepEqual(api2.proposals, [{ op: "set", id: "page-0001", field: "count", value: 5, expected: 2 }]);
  const status = root.querySelector(".helia-counter-status");
  assert.equal(status.getAttribute("aria-live"), "polite");
  assert.equal(status.textContent, "Queued: count = 5 (1 pending edit; apply with helia apply)");
  api2.reply = () => ({ status: "applied" });
  root.querySelector('button[data-action="commit"]').click();
  await settle();
  assert.equal(status.textContent, "Saved to your notes");
  api2.reply = () => ({ status: "rejected", error: "nope" });
  root.querySelector('button[data-action="commit"]').click();
  await settle();
  assert.equal(status.textContent, "Rejected: nope");
  assert.equal(api2.proposals[2].expected, 2);
  ok("counter commit proposes set with expected = start");

  root.querySelector('button[data-action="reset"]').click();
  await settle();
  assert.equal(out().textContent, "count: 2");
  assert.equal(await api2.local.get("count"), undefined, "local key deleted");
  ok("counter reset");
}

{
  const { doc, root } = host();
  const api = fakeApi();
  mountCounter(root, { entry: "other-0002", field: "clicks", label: "Clicks" }, doc.createDocumentFragment(), api);
  await settle();
  assert.equal(root.querySelector("output").textContent, "Clicks: 0");
  root.querySelector('button[data-action="increment"]').click();
  root.querySelector('button[data-action="commit"]').click();
  await settle();
  assert.deepEqual(api.proposals[0], { op: "set", id: "other-0002", field: "clicks", value: 1, expected: 0 });
  assert.equal(root.querySelector(".helia-counter-status").textContent, "Queued: clicks = 1 (1 pending edit; apply with helia apply)");
  ok("counter entry/field/label props");
}

{
  const { doc, root } = host();
  mountCounter(root, {}, doc.createDocumentFragment());
  await settle();
  assert.equal(root.querySelector("output").textContent, "count: 0");
  root.querySelector('button[data-action="increment"]').click();
  await settle();
  assert.equal(root.querySelector("output").textContent, "count: 1");
  assert.ok(root.querySelector('button[data-action="commit"]').disabled, "commit disabled without api");
  mountCounter(root, undefined, doc.createDocumentFragment());
  ok("counter mounts without api (commit disabled)");
}

console.log("all ok (" + passed + " checks)");
