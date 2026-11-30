// Tests of the runtime's action additions (`api.served`, `api.call`,
// `api.action`, action records in the outbox), under the DOM shim.
//
//   node actions_test.mjs <runtime.mjs>
//
// Prints "all ok" and exits 0 on success.

import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";
import { makeDocument, el, settle } from "./dom_shim.mjs";

globalThis.__HELIA_WIDGETS_NO_AUTO = true;
const [runtimePath] = process.argv.slice(2);
const rt = await import(pathToFileURL(runtimePath).href);

let passed = 0;
const ok = (name) => {
  passed++;
  console.log("ok " + passed + " " + name);
};

const SITE = "https://example.net/notes/";
const page = (entry, marker) => {
  const doc = makeDocument(SITE + entry + ".html");
  if (marker) doc.head.appendChild(el(doc, "meta", { name: "helia-api", content: marker }));
  return doc;
};

/** A fetch answering JSON-RPC with `reply(body)` (an object, or an Error to throw). */
function rpc(reply) {
  const calls = [];
  const fetch = async (url, init) => {
    const body = JSON.parse(init.body);
    calls.push({ url, init, body });
    const r = reply(body);
    if (r instanceof Error) throw r;
    return { ok: true, status: 200, json: async () => r };
  };
  return { calls, fetch, set: (f) => (reply = f) };
}

// 1. normalizeEdit, describeEdit, editsToCommands, outboxAdd for action records.
{
  assert.deepEqual(rt.normalizeEdit({ op: "action", name: "add-paper", params: { id: "doi:10.1/x" }, junk: 1 }), {
    op: "action",
    name: "add-paper",
    params: { id: "doi:10.1/x" },
  });
  assert.deepEqual(rt.normalizeEdit({ op: "action", name: "tidy" }), { op: "action", name: "tidy", params: {} });
  assert.throws(() => rt.normalizeEdit({ op: "action", name: "" }), /name/);
  assert.throws(() => rt.normalizeEdit({ op: "action" }), /name/);
  assert.throws(() => rt.normalizeEdit({ op: "action", name: "x", params: [1] }), /params/);
  assert.throws(() => rt.normalizeEdit({ op: "action", name: "x", params: "id" }), /params/);
  assert.throws(() => rt.normalizeEdit({ op: "nope" }), /unknown edit op.*action/);

  const a = { op: "action", name: "add-paper", params: { id: "doi:10.1/x" }, page: "p", widget: "w" };
  const b = { op: "action", name: "tag", params: { tags: ["a", "b c"], note: "it's", n: 3, skip: null } };
  let list = rt.outboxAdd([], a);
  list = rt.outboxAdd(list, Object.assign({}, a));
  assert.equal(list.length, 2, "action records are never merged");
  assert.equal(rt.describeEdit(a), "action add-paper id=doi:10.1/x");
  assert.equal(rt.describeEdit(b), "action tag tags=a, b c, note=it's, n=3");
  assert.equal(rt.describeEdit({ op: "action", name: "tidy", params: {} }), "action tidy");
  const cmds = rt.editsToCommands([a, b, { op: "action", name: "tidy", params: {} }]).split("\n");
  assert.equal(cmds[1], "helia action run add-paper --param id=doi:10.1/x");
  assert.equal(cmds[2], "helia action run tag --param 'tags=a, b c' --param 'note=it'\\''s' --param n=3");
  assert.equal(cmds[3], "helia action run tidy");
  ok("action records: normalizeEdit, describeEdit, editsToCommands, never merged in the outbox");
}

// 2. Static site: api.served false, api.call rejects, api.action queues.
{
  let fetched = 0;
  const fetch = async () => {
    fetched++;
    throw new Error("must not fetch");
  };
  const doc = page("abc-0001");
  const ctx = rt.createContext(doc, { env: {}, site: SITE, fetch });
  await ctx.ready;
  const api = rt.widgetApi(ctx, "base-paper-search", el(doc, "div"));
  assert.equal(api.served, false);
  assert.equal(api.canEdit, false);
  await assert.rejects(api.call("ref.search", { query: "x" }), /not served/);
  let r = await api.action("add-paper", { id: "doi:10.1/x" });
  assert.deepEqual(r, { status: "queued", pending: 1 });
  r = await api.action("add-paper", { id: "doi:10.1/x" });
  assert.deepEqual(r, { status: "queued", pending: 2 });
  r = await api.action("add-paper", { id: "doi:10.1/y" }, { dryRun: true });
  assert.deepEqual(r, { status: "unavailable" });
  await assert.rejects(api.action("", {}), /name/);
  assert.equal(fetched, 0);
  const list = await api.outbox.list();
  assert.deepEqual(list[0], { op: "action", name: "add-paper", params: { id: "doi:10.1/x" }, page: "abc-0001", widget: "base-paper-search" });
  assert.equal(list.length, 2);
  // The panel describes it.
  await settle();
  const panel = doc.querySelector(".helia-outbox");
  assert.equal(panel.querySelector(".helia-outbox-toggle").textContent, "2 pending edits");
  assert.match(panel.querySelector(".helia-outbox-list li").textContent, /action add-paper id=doi:10\.1\/x/);
  const file = rt.editsFile(list, SITE);
  assert.equal(file.edits[0].op, "action");
  ok("static site: api.call rejects, api.action queues {op:\"action\", name, params, page, widget}");
}

// 3. Read-only server: api.served true, api.call works, api.action queues.
{
  const r = rpc((body) => ({ jsonrpc: "2.0", id: body.id, result: { query: body.params.query, hits: [], sources: [] } }));
  const doc = page("abc-0002", "read");
  const ctx = rt.createContext(doc, { env: {}, site: SITE, fetch: r.fetch, panel: false });
  const api = rt.widgetApi(ctx, "w", el(doc, "div"));
  assert.equal(api.served, true);
  assert.equal(api.canEdit, false);
  const res = await api.call("ref.search", { query: "linear logic", limit: 5 });
  assert.deepEqual(res, { query: "linear logic", hits: [], sources: [] });
  assert.equal(r.calls.length, 1);
  assert.equal(r.calls[0].url, "https://example.net/api");
  assert.equal(r.calls[0].init.method, "POST");
  assert.equal(r.calls[0].body.method, "ref.search");
  assert.deepEqual(r.calls[0].body.params, { query: "linear logic", limit: 5 });
  r.set((body) => ({ jsonrpc: "2.0", id: body.id, error: { code: -32602, message: "bad params", data: { param: "query" } } }));
  const err = await api.call("ref.search", {}).then(
    () => null,
    (e) => e,
  );
  assert.ok(err instanceof Error);
  assert.equal(err.code, -32602);
  assert.deepEqual(err.data, { param: "query" });
  assert.match(err.message, /bad params/);
  r.set(() => new Error("connection refused"));
  await assert.rejects(api.call("x"), (e) => e.transport === true);
  const before = r.calls.length;
  const q = await api.action("add-paper", { id: "arXiv:2301.00001" });
  assert.deepEqual(q, { status: "queued", pending: 1 }, "no --allow-edit: action queued without a request");
  assert.equal(r.calls.length, before);
  ok("read-only server: api.served, api.call resolves result / rejects with code and data; actions queue");
}

// 4. Edit server: api.action POSTs action.run.
{
  const applied = { ok: true, dry_run: false, action: "add-paper", edits: [], applied: 2, results: [] };
  const r = rpc((body) => ({ jsonrpc: "2.0", id: body.id, result: Object.assign({}, applied, { dry_run: body.params.dry_run }) }));
  const doc = page("abc-0003", "edit");
  const ctx = rt.createContext(doc, { env: {}, site: SITE, fetch: r.fetch, panel: false });
  const api = rt.widgetApi(ctx, "w", el(doc, "div"));
  assert.equal(api.served, true);
  assert.equal(api.canEdit, true);
  let res = await api.action("add-paper", { id: "doi:10.1/x" });
  assert.equal(res.status, "applied");
  assert.equal(res.result.applied, 2);
  assert.equal(r.calls[0].body.method, "action.run");
  assert.deepEqual(r.calls[0].body.params, { name: "add-paper", params: { id: "doi:10.1/x" }, dry_run: false });
  res = await api.action("add-paper", { id: "doi:10.1/x" }, { dryRun: true });
  assert.equal(res.status, "preview");
  assert.equal(r.calls[1].body.params.dry_run, true);

  r.set((body) => ({ jsonrpc: "2.0", id: body.id, result: { ok: false, results: [{ index: 0, op: "ref.add", status: "error", message: "no such DOI" }] } }));
  res = await api.action("add-paper", { id: "doi:10.1/bad" });
  assert.equal(res.status, "rejected");
  assert.equal(res.error, "no such DOI");
  assert.equal(res.result.ok, false);

  r.set((body) => ({ jsonrpc: "2.0", id: body.id, error: { code: -32602, message: "unknown action nope" } }));
  res = await api.action("nope", {});
  assert.equal(res.status, "rejected");
  assert.match(res.error, /unknown action/);

  r.set((body) => ({ jsonrpc: "2.0", id: body.id, error: { code: -32001, message: "network actions are not allowed" } }));
  res = await api.action("add-paper", { id: "doi:10.1/x" }, { dryRun: true });
  assert.equal(res.status, "rejected", "refused dry run is not queued");
  res = await api.action("add-paper", { id: "doi:10.1/x" });
  assert.deepEqual(res, { status: "queued", pending: 1 }, "refused (-32001) falls back to the outbox");

  r.set(() => new Error("connection refused"));
  res = await api.action("add-paper", { id: "doi:10.1/z" });
  assert.deepEqual(res, { status: "queued", pending: 2 }, "network failure falls back to the outbox");
  const list = await ctx.outbox.list();
  assert.deepEqual(list.map((e) => e.params.id), ["doi:10.1/x", "doi:10.1/z"]);

  // propose() still speaks edits.apply and accepts action records.
  r.set((body) => ({ jsonrpc: "2.0", id: body.id, result: { ok: true, applied: 1, results: [] } }));
  res = await api.propose({ op: "action", name: "add-paper", params: { id: "doi:10.1/q" } });
  assert.equal(res.status, "applied");
  const last = r.calls[r.calls.length - 1].body;
  assert.equal(last.method, "edits.apply");
  assert.deepEqual(last.params.edits, [{ op: "action", name: "add-paper", params: { id: "doi:10.1/q" } }]);
  ok("edit server: api.action POSTs action.run (applied / preview / rejected), -32001 and network failures queue");
}

console.log("all ok (" + passed + " checks)");
