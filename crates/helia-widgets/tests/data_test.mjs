// Tests of the widget runtime's persistent-data API (tier 2: device-local
// storage; tier 3: the edit outbox and write-back), under the DOM shim.
//
//   node data_test.mjs <runtime.mjs>
//
// Prints "all ok" and exits 0 on success.

import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";
import { makeDocument, el, settle, MemoryStorage, fakeIndexedDB, serialize } from "./dom_shim.mjs";

globalThis.__HELIA_WIDGETS_NO_AUTO = true;
const [runtimePath] = process.argv.slice(2);
const rt = await import(pathToFileURL(runtimePath).href);

let passed = 0;
const ok = (name) => {
  passed++;
  console.log("ok " + passed + " " + name);
};

const SITE = "https://example.net/notes/";

function page(entry, extraHead) {
  const doc = makeDocument(SITE + entry + ".html");
  if (extraHead) doc.head.appendChild(extraHead(doc));
  return doc;
}

// 1. Namespacing over the localStorage fallback.
{
  const ls = new MemoryStorage();
  const env = { localStorage: ls };
  const docA = page("abc-0001");
  const ctxA = rt.createContext(docA, { env, site: SITE, panel: false });
  assert.equal(ctxA.entry, "abc-0001", "entry derived from the page URL");
  const a = rt.widgetApi(ctxA, "counter", el(docA, "div"));
  const b = rt.widgetApi(ctxA, "other", el(docA, "div"));
  const a2 = rt.widgetApi(ctxA, "counter", el(docA, "div", { id: "second" }));
  const docB = page("abc-0002");
  const ctxB = rt.createContext(docB, { env, site: SITE, panel: false });
  const c = rt.widgetApi(ctxB, "counter", el(docB, "div"));
  const other = rt.createContext(docA, { env, site: "https://elsewhere.org/", panel: false });
  const d = rt.widgetApi(other, "counter", el(docA, "div"));

  assert.equal(await a.storage, "localstorage");
  await a.local.set("n", 3);
  await a.local.set("draft", { text: "hi", tags: ["x"] });
  assert.equal(await a.local.get("n"), 3);
  assert.deepEqual(await a.local.get("draft"), { text: "hi", tags: ["x"] });
  assert.equal(await b.local.get("n"), undefined, "another widget does not see it");
  assert.equal(await a2.local.get("n", 0), 0, "another instance (element id) does not see it");
  assert.equal(await c.local.get("n"), undefined, "another entry does not see it");
  assert.equal(await d.local.get("n"), undefined, "another site does not see it");
  assert.deepEqual(await a.local.keys(), ["draft", "n"]);
  assert.deepEqual(await c.local.keys(), []);
  await a.shared.set("seen", true);
  assert.equal(await c.shared.get("seen"), true, "shared is per site + widget, across entries");
  assert.equal(await b.shared.get("seen"), undefined);
  await a.local.delete("n");
  assert.deepEqual(await a.local.keys(), ["draft"]);
  await a.local.set("draft", undefined);
  assert.deepEqual(await a.local.keys(), []);
  // Stored as JSON under namespaced keys.
  for (const k of [...ls.m.keys()]) assert.ok(k.startsWith('["fx",'), k);
  ok("api.local / api.shared are namespaced by site, entry, widget and instance (localStorage fallback)");
}

// 2. IndexedDB backend (fake), persistence across "reloads".
{
  const idb = fakeIndexedDB();
  const env = { indexedDB: idb, localStorage: new MemoryStorage() };
  const doc = page("abc-0003");
  const api1 = rt.widgetApi(rt.createContext(doc, { env, site: SITE, panel: false }), "w", el(doc, "div"));
  assert.equal(await api1.storage, "indexeddb");
  await api1.local.set("count", 41);
  await api1.local.set("count", 42);
  const api2 = rt.widgetApi(rt.createContext(page("abc-0003"), { env, site: SITE, panel: false }), "w", el(doc, "div"));
  assert.equal(await api2.local.get("count"), 42, "a new page load sees the stored value");
  assert.deepEqual(await api2.local.keys(), ["count"]);
  assert.equal(env.localStorage.length, 0, "localStorage untouched when IndexedDB works");
  // A broken IndexedDB falls back to localStorage, then memory.
  const broken = { open() { throw new Error("denied"); } };
  const api3 = rt.widgetApi(rt.createContext(doc, { env: { indexedDB: broken, localStorage: new MemoryStorage() }, site: SITE, panel: false }), "w", el(doc, "div"));
  assert.equal(await api3.storage, "localstorage");
  const badLS = { setItem() { throw new Error("quota"); } };
  const api4 = rt.widgetApi(rt.createContext(doc, { env: { localStorage: badLS }, site: SITE, panel: false }), "w", el(doc, "div"));
  assert.equal(await api4.storage, "memory");
  await api4.local.set("k", [1, 2]);
  assert.deepEqual(await api4.local.get("k"), [1, 2]);
  ok("IndexedDB backend persists across page loads; falls back to localStorage, then memory");
}

// 3. Edit validation.
{
  assert.throws(() => rt.normalizeEdit({ op: "delete", id: "x" }), /unknown edit op/);
  assert.throws(() => rt.normalizeEdit({ op: "set", id: "", field: "a", value: 1 }), /id/);
  assert.throws(() => rt.normalizeEdit({ op: "set", id: "x", field: "a b", value: 1 }), /field/);
  assert.throws(() => rt.normalizeEdit({ op: "set", id: "x", field: "a" }), /value/);
  assert.throws(() => rt.normalizeEdit({ op: "create" }), /kind/);
  assert.throws(() => rt.normalizeEdit({ op: "create", kind: "todo", fields: [] }), /fields/);
  assert.deepEqual(rt.normalizeEdit({ op: "set", id: "x", field: "status", value: "done", expected: "pending", junk: 1 }), {
    op: "set",
    id: "x",
    field: "status",
    value: "done",
    expected: "pending",
  });
  assert.deepEqual(rt.normalizeEdit({ op: "create", kind: "todo", title: "T", fields: { due: "2026-10-01" } }), {
    op: "create",
    kind: "todo",
    title: "T",
    fields: { due: "2026-10-01" },
  });
  ok("normalizeEdit validates set/create edits");
}

// 4. Static page: propose() queues in a persistent outbox shown by the panel.
{
  const idb = fakeIndexedDB();
  const env = { indexedDB: idb };
  let fetched = 0;
  const fetch = async () => {
    fetched++;
    throw new Error("must not fetch");
  };
  const copied = [];
  const downloads = [];
  const doc = page("abc-0004");
  const ctx = rt.createContext(doc, {
    env,
    site: SITE,
    fetch,
    clipboard: async (t) => copied.push(t),
    download: (name, text) => downloads.push([name, text]),
  });
  await ctx.ready;
  assert.equal(ctx.canEdit, false);
  assert.equal(doc.querySelector(".helia-outbox"), null, "no panel while nothing is pending");
  const api = rt.widgetApi(ctx, "agenda", el(doc, "div"));
  let r = await api.propose({ op: "set", id: "abc-0010", field: "status", value: "in-progress", expected: "pending" });
  assert.deepEqual(r, { status: "queued", pending: 1 });
  r = await api.propose({ op: "set", id: "abc-0010", field: "status", value: "done", expected: "in-progress" });
  assert.equal(r.pending, 1, "a second set of the same field replaces the pending one");
  r = await api.propose({ op: "create", kind: "todo", title: "Buy milk", fields: { due: "2026-10-01", priority: "low" } });
  assert.equal(r.pending, 2);
  r = await api.propose({ op: "set", id: "abc-0011", field: "tags", value: ["a", "b c"] });
  assert.equal(fetched, 0);
  let list = await api.outbox.list();
  assert.equal(list.length, 3);
  assert.deepEqual(list[0], { op: "set", id: "abc-0010", field: "status", value: "done", expected: "pending", page: "abc-0004", widget: "agenda" });
  ok("propose() without the server marker queues edits (merging sets of one field, keeping the built value as `expected`)");

  // The panel.
  await settle();
  const panel = doc.querySelector(".helia-outbox");
  assert.ok(panel, "panel appears");
  assert.equal(panel.getAttribute("role"), "region");
  const toggle = panel.querySelector(".helia-outbox-toggle");
  assert.equal(toggle.textContent, "3 pending edits");
  assert.equal(toggle.getAttribute("aria-expanded"), "false");
  assert.ok(panel.querySelector(".helia-outbox-body").hasAttribute("hidden"));
  toggle.click();
  assert.equal(toggle.getAttribute("aria-expanded"), "true");
  assert.ok(!panel.querySelector(".helia-outbox-body").hasAttribute("hidden"));
  const items = panel.querySelectorAll(".helia-outbox-list li");
  assert.equal(items.length, 3);
  assert.match(items[0].textContent, /set abc-0010 status = "done"/);
  assert.match(items[1].textContent, /create todo “Buy milk”/);
  assert.ok(doc.getElementById("helia-outbox-style"), "panel styles injected once");

  panel.querySelector('[data-action="copy"]').click();
  await settle();
  assert.equal(copied.length, 1);
  const cmds = copied[0].split("\n");
  assert.match(cmds[0], /helia apply helia-edits.json/);
  assert.equal(cmds[1], "helia set abc-0010 status done");
  assert.equal(cmds[2], "helia new --kind todo --title 'Buy milk' --field due=2026-10-01 --field priority=low");
  assert.equal(cmds[3], "helia set abc-0011 tags 'a, b c'");
  assert.match(panel.querySelector(".helia-outbox-status").textContent, /Copied 3 commands/);

  panel.querySelector('[data-action="download"]').click();
  assert.equal(downloads.length, 1);
  assert.equal(downloads[0][0], "helia-edits.json");
  const file = JSON.parse(downloads[0][1]);
  assert.equal(file["helia-edits"], 1);
  assert.equal(file.site, SITE);
  assert.equal(file.edits.length, 3);
  assert.equal(file.edits[1].op, "create");
  ok("the panel shows the pending edits and copies them as helia commands / downloads helia-edits.json");

  // Persistence: a new page load (same IndexedDB) shows the panel again.
  const doc2 = page("abc-0005");
  const ctx2 = rt.createContext(doc2, { env, site: SITE });
  await ctx2.ready;
  assert.equal(doc2.querySelector(".helia-outbox-toggle").textContent, "3 pending edits");
  // Discard one, then clear.
  doc2.querySelector(".helia-outbox-toggle").click();
  doc2.querySelectorAll('.helia-outbox-list [data-action="remove"]')[1].click();
  await settle();
  assert.equal(doc2.querySelector(".helia-outbox-toggle").textContent, "2 pending edits");
  list = await ctx2.outbox.list();
  assert.deepEqual(list.map((e) => e.op), ["set", "set"]);
  doc2.querySelector('[data-action="clear"]').click();
  await settle();
  assert.equal(doc2.querySelector(".helia-outbox"), null, "panel removed when the outbox is empty");
  assert.equal(await ctx2.outbox.count(), 0);
  // Setting a field back to its built value drops the pending edit.
  const api2 = rt.widgetApi(ctx2, "library", el(doc2, "div"));
  await api2.propose({ op: "set", id: "r1", field: "reading", value: "read", expected: "to-read" });
  r = await api2.propose({ op: "set", id: "r1", field: "reading", value: "to-read", expected: "read" });
  assert.equal(r.pending, 0);
  ok("the outbox persists across page loads; entries can be discarded or cleared");
}

// 5. Served by `helia serve --allow-edit`: propose() POSTs edits.apply.
{
  const calls = [];
  let reply = (body) => ({ jsonrpc: "2.0", id: body.id, result: { ok: true, applied: 1, results: [{ index: 0, status: "applied" }] } });
  const fetch = async (url, init) => {
    const body = JSON.parse(init.body);
    calls.push({ url, init, body });
    const r = reply(body);
    if (r instanceof Error) throw r;
    return { ok: true, status: 200, json: async () => r };
  };
  const doc = page("abc-0006", (d) => el(d, "meta", { name: "helia-api", content: "edit" }));
  const ctx = rt.createContext(doc, { env: {}, site: SITE, fetch });
  await ctx.ready;
  assert.equal(ctx.canEdit, true, "meta marker detected");
  const api = rt.widgetApi(ctx, "agenda", el(doc, "div"));
  assert.equal(api.canEdit, true);
  let r = await api.propose({ op: "set", id: "abc-0010", field: "status", value: "done", expected: "pending" });
  assert.equal(r.status, "applied");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, "https://example.net/api", "same-origin /api");
  assert.equal(calls[0].init.method, "POST");
  assert.equal(calls[0].init.headers["Content-Type"], "application/json");
  assert.equal(calls[0].body.jsonrpc, "2.0");
  assert.equal(calls[0].body.method, "edits.apply");
  assert.deepEqual(calls[0].body.params.edits, [{ op: "set", id: "abc-0010", field: "status", value: "done", expected: "pending" }]);
  assert.equal(await ctx.outbox.count(), 0);

  reply = (body) => ({ jsonrpc: "2.0", id: body.id, result: { ok: false, results: [{ index: 0, status: "conflict", message: "status changed since the page was built" }] } });
  r = await api.propose({ op: "set", id: "abc-0010", field: "status", value: "done", expected: "pending" });
  assert.equal(r.status, "rejected");
  assert.match(r.error, /changed since/);

  reply = (body) => ({ jsonrpc: "2.0", id: body.id, error: { code: -32001, message: "refused" } });
  r = await api.propose({ op: "set", id: "abc-0010", field: "status", value: "done" });
  assert.equal(r.status, "queued", "refused mutation falls back to the outbox");

  reply = () => new Error("connection refused");
  r = await api.propose({ op: "create", kind: "todo", title: "X" });
  assert.deepEqual(r, { status: "queued", pending: 2 }, "network failure falls back to the outbox");

  const plain = page("abc-0007", (d) => el(d, "meta", { name: "helia-api", content: "read" }));
  assert.equal(rt.createContext(plain, { env: {}, site: SITE, panel: false }).canEdit, false, "read-only marker is not an edit server");
  ok("with the server marker propose() POSTs edits.apply (applied / rejected), falling back to the outbox");
}

// 6. Large props from a sidecar (`data-props-src`).
{
  const doc = page("abc-0008");
  doc.body.appendChild(el(doc, "script", { type: "application/json", id: "helia-widgets" }, JSON.stringify({ big: "widgets/big-1.js" })));
  const m = el(doc, "div", { "data-widget": "big", "data-props-src": "widgets/data/0123456789abcdef.json" }, "slot");
  const bad = el(doc, "div", { "data-widget": "big", "data-props-src": "widgets/data/missing.json" });
  doc.body.appendChild(m);
  doc.body.appendChild(bad);
  const fetched = [];
  const fetch = async (url) => {
    fetched.push(url);
    if (url.endsWith("missing.json")) return { ok: false, status: 404, json: async () => ({}) };
    return { ok: true, status: 200, json: async () => ({ rows: [{ id: "a" }, { id: "b" }] }) };
  };
  let got = null;
  const importer = async () => ({ default: (e, props, slot, api) => { got = { props, api }; e.textContent = "n=" + props.rows.length; } });
  await rt.mountAll(doc, { importer, fetch, env: {}, site: SITE, panel: false });
  assert.deepEqual(fetched.sort(), ["https://example.net/notes/widgets/data/0123456789abcdef.json", "https://example.net/notes/widgets/data/missing.json"]);
  assert.equal(m.getAttribute("data-widget-state"), "mounted");
  assert.equal(m.textContent, "n=2");
  assert.equal(got.api.entry, "abc-0008");
  assert.equal(bad.getAttribute("data-widget-state"), "error");
  assert.match(bad.textContent, /HTTP 404/);
  ok("data-props-src props are fetched relative to the page and passed to mount");
}

// 7. Entry IDs from page URLs.
{
  assert.equal(rt.entryOf("https://example.net/notes/abc-0001.html", SITE), "abc-0001");
  assert.equal(rt.entryOf("https://example.net/abc-0001/", "https://example.net/"), "abc-0001");
  assert.equal(rt.entryOf("https://example.net/abc-0001/index.html?x#y", "https://example.net/"), "abc-0001");
  assert.equal(rt.entryOf("file:///tmp/out/abc-0002.html", "file:///tmp/out/"), "abc-0002");
  const flat = page("abc-0001");
  const fa = rt.widgetApi(rt.createContext(flat, { env: {}, site: SITE, panel: false }), "w", el(flat, "div"));
  assert.equal(fa.href("abc-0009"), SITE + "abc-0009.html");
  assert.equal(fa.url("calendar.ics"), SITE + "calendar.ics");
  assert.equal(fa.url("assets/ab.pdf"), SITE + "assets/ab.pdf");
  const pretty = makeDocument("https://example.net/abc-0001/");
  const pa = rt.widgetApi(rt.createContext(pretty, { env: {}, site: "https://example.net/", panel: false }), "w", el(pretty, "div"));
  assert.equal(pa.entry, "abc-0001");
  assert.equal(pa.href("abc-0009"), "https://example.net/abc-0009/");
  assert.equal(pa.url("/assets/ab.pdf"), "https://example.net/assets/ab.pdf");
  assert.equal(pa.url("https://doi.org/x"), "https://doi.org/x");
  ok("entryOf derives the entry ID from flat and pretty URLs; api.href / api.url build site URLs");
}

void serialize;
console.log("all ok (" + passed + " checks)");
