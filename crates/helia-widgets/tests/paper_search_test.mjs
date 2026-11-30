// Tests of the base-paper-search widget (base/assets/paper-search.js):
// the parsers on the canned responses in fixtures/external/search, merging
// and ranking, URL building, rate limiting, and the widget under the DOM
// shim with a mocked fetch and the real runtime's widget api.
//
//   node paper_search_test.mjs <runtime.mjs> <paper-search.mjs>
//
// Prints "ok N name" per check and "all ok (N checks)"; exits nonzero on failure.

import { pathToFileURL, fileURLToPath } from "node:url";
import fs from "node:fs";
import assert from "node:assert/strict";
import { makeDocument, el, typeInto, settle } from "./dom_shim.mjs";

globalThis.__HELIA_WIDGETS_NO_AUTO = true;
const [runtimePath, widgetPath] = process.argv.slice(2);
if (!runtimePath || !widgetPath) {
  console.error("usage: node paper_search_test.mjs <runtime.mjs> <paper-search.mjs>");
  process.exit(2);
}
const rt = await import(pathToFileURL(runtimePath).href);
const ps = await import(pathToFileURL(widgetPath).href);
assert.equal(typeof ps.default, "function", "default-exports mount");

let passed = 0;
const ok = (name) => {
  passed++;
  console.log("ok " + passed + " " + name);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const FIX = fileURLToPath(new URL("../../../fixtures/external/search/", import.meta.url));
const read = (f) => fs.readFileSync(FIX + f, "utf8");
const FIXTURES = {
  arxiv: read("arxiv.xml"),
  crossref: read("crossref.json"),
  openalex: read("openalex.json"),
  semanticscholar: read("s2.json"),
  dblp: read("dblp.json"),
};
const SITE = "https://example.net/notes/";
const Q = "linear logic";
const GIRARD_DOI = "10.1016/0304-3975(87)90045-4";

const sourceOf = (url) => Object.keys(ps.ENDPOINTS).find((s) => url.startsWith(ps.ENDPOINTS[s]));
const response = (status, text) => ({ ok: status >= 200 && status < 300, status, text: async () => text, json: async () => JSON.parse(text) });

/**
 * A mock fetch: external API URLs answer with the fixtures (or
 * `opts.fail[source]` = HTTP status), POST /api answers `opts.rpc(body)`.
 */
function mockFetch(opts) {
  opts = opts || {};
  const calls = [];
  const fetch = async (url, init) => {
    url = String(url);
    const call = { url, init, t: Date.now(), source: sourceOf(url) };
    calls.push(call);
    if (url === "https://example.net/api") {
      call.body = JSON.parse(init.body);
      return response(200, JSON.stringify(opts.rpc(call.body)));
    }
    if (!call.source) throw new Error("unexpected fetch " + url);
    if (opts.fail && opts.fail[call.source]) return response(opts.fail[call.source], "error");
    return response(200, FIXTURES[call.source]);
  };
  return { calls, fetch };
}

// ------------------------------------------------------------------ parsers

{
  const ax = ps.parseArxiv(FIXTURES.arxiv);
  assert.equal(typeof globalThis.DOMParser, "undefined", "node: the regex parser is used");
  assert.equal(ax.length, 2);
  assert.deepEqual(ax[0], {
    title: "Linear Logic for Resource Semantics",
    authors: ["Ada Lovelace", "Alan Turing"],
    venue: "Proc. ACM Program. Lang. 9 (2025)",
    year: 2023,
    abstract: "We study linear logic as a logic of resources, with a new categorical semantics.",
    doi: "10.1145/3729281",
    arxiv: "2301.00001",
    url: "https://arxiv.org/abs/2301.00001",
    pdf: "http://arxiv.org/pdf/2301.00001v2",
    citations: null,
    sources: ["arxiv"],
  });
  assert.equal(ax[1].venue, "arXiv", "no journal_ref: venue arXiv");
  assert.equal(ax[1].arxiv, "2405.12345");
  assert.equal(ax[1].doi, null);
  assert.equal(ax[1].year, 2024);

  const cr = ps.parseCrossref(FIXTURES.crossref);
  assert.equal(cr.length, 2);
  assert.deepEqual(cr[0], {
    title: "Linear Logic for Resource Semantics",
    authors: ["Ada Lovelace", "Alan Turing"],
    venue: "Proceedings of the ACM on Programming Languages",
    year: 2025,
    abstract: "We study linear logic as a logic of resources.",
    doi: "10.1145/3729281",
    arxiv: null,
    url: "https://doi.org/10.1145/3729281",
    pdf: null,
    citations: 12,
    sources: ["crossref"],
  });
  assert.equal(cr[1].year, 1987);
  assert.equal(cr[1].abstract, null);
  assert.equal(cr[1].url, "https://doi.org/" + GIRARD_DOI);
  assert.deepEqual(ps.parseCrossref(JSON.parse(FIXTURES.crossref)), cr, "accepts parsed JSON too");

  const oa = ps.parseOpenAlex(FIXTURES.openalex);
  assert.equal(oa.length, 2);
  assert.equal(oa[0].title, "Linear logic");
  assert.equal(oa[0].doi, GIRARD_DOI);
  assert.equal(oa[0].abstract, "The linear logic paper.");
  assert.equal(oa[0].venue, "Theoretical Computer Science");
  assert.equal(oa[0].citations, 5200);
  assert.equal(oa[0].pdf, "https://www.sciencedirect.com/science/article/pii/0304397587900454/pdf");
  assert.deepEqual(oa[1].authors, ["Luís Caires", "Frank Pfenning"]);
  assert.equal(oa[1].doi, null);
  assert.equal(oa[1].pdf, null, "not open access: no pdf");
  assert.equal(oa[1].url, "https://example.org/caires-pfenning");
  const oaArxiv = ps.parseOpenAlex({ results: [{ display_name: "X", locations: [{ landing_page_url: "https://arxiv.org/abs/2101.00002v3" }] }] });
  assert.equal(oaArxiv[0].arxiv, "2101.00002", "arXiv ID from a location's landing page");

  const s2 = ps.parseS2(FIXTURES.semanticscholar);
  assert.equal(s2.length, 2);
  assert.equal(s2[0].arxiv, "2301.00001");
  assert.equal(s2[0].doi, "10.1145/3729281");
  assert.equal(s2[0].pdf, "https://arxiv.org/pdf/2301.00001");
  assert.equal(s2[0].citations, 15);
  assert.equal(s2[0].venue, "arXiv.org");
  assert.equal(s2[1].pdf, null);
  assert.equal(s2[1].abstract, null);
  assert.equal(ps.parseS2({ data: [{ title: "T", venue: "" }] })[0].venue, null, "empty venue is null");

  const db = ps.parseDblp(FIXTURES.dblp);
  assert.equal(db.length, 2);
  assert.equal(db[0].title, "Linear Logic", "trailing period dropped");
  assert.deepEqual(db[0].authors, ["Jean-Yves Girard"], "single author object");
  assert.equal(db[0].year, 1987);
  assert.equal(db[0].doi, GIRARD_DOI);
  assert.equal(db[0].url, "https://doi.org/" + GIRARD_DOI);
  assert.equal(db[1].arxiv, "2405.12345", "arXiv ID from ee");
  assert.deepEqual(db[1].authors, ["Jean-Yves Girard"], "author array");
  assert.equal(db[1].citations, null);
  assert.equal(db[1].pdf, null);
  ok("parsers: arXiv (regex), Crossref, OpenAlex, Semantic Scholar, DBLP on the canned responses");
}

// ------------------------------------------------------ norm, dedupe, rank

{
  assert.equal(ps.norm("  Session types as Linear-Logic   Propositions. "), "session types as linear logic propositions");
  assert.equal(ps.norm("Luís Caires"), "luis caires");
  assert.equal(ps.norm("Ｌｉｎｅａｒ"), "linear", "NFKD");

  const m = mockFetch();
  const r = await ps.search(Q, { fetch: m.fetch, year: 2026 });
  assert.equal(m.calls.length, 5);
  assert.deepEqual(r.sources.map((s) => [s.name, s.status, s.count]), [
    ["arxiv", "ok", 2],
    ["crossref", "ok", 2],
    ["openalex", "ok", 2],
    ["semanticscholar", "ok", 2],
    ["dblp", "ok", 2],
  ]);
  const hits = r.hits;
  assert.deepEqual(
    hits.map((h) => h.title),
    ["Linear logic", "Session Types as Linear Logic Propositions", "Linear Logic for Resource Semantics", "Proof Nets Revisited"],
  );
  assert.deepEqual(hits.map((h) => h.score.toFixed(2)), ["172.16", "97.93", "91.79", "7.50"]);
  const [girard, session, llrs, nets] = hits;
  assert.equal(girard.doi, GIRARD_DOI);
  assert.deepEqual(girard.sources, ["crossref", "openalex", "dblp"]);
  assert.equal(girard.citations, 5200);
  assert.equal(girard.year, 1987);
  assert.equal(girard.pdf, "https://www.sciencedirect.com/science/article/pii/0304397587900454/pdf");
  assert.equal(girard.input, "doi:" + GIRARD_DOI);
  assert.deepEqual(session.sources, ["openalex", "semanticscholar"]);
  assert.equal(session.citations, 310);
  assert.equal(session.doi, null);
  assert.equal(session.input, "https://example.org/caires-pfenning");
  assert.deepEqual(llrs.sources, ["crossref", "semanticscholar", "arxiv"]);
  assert.equal(llrs.doi, "10.1145/3729281");
  assert.equal(llrs.arxiv, "2301.00001");
  assert.equal(llrs.citations, 15);
  assert.equal(llrs.year, 2025);
  assert.equal(llrs.pdf, "https://arxiv.org/pdf/2301.00001", "Semantic Scholar's pdf comes before arXiv's");
  assert.equal(llrs.input, "doi:10.1145/3729281");
  assert.deepEqual(nets.sources, ["dblp", "arxiv"]);
  assert.equal(nets.arxiv, "2405.12345");
  assert.equal(nets.input, "arXiv:2405.12345");

  // Dedup and rank directly.
  const d = ps.dedupe([...ps.parseCrossref(FIXTURES.crossref), ...ps.parseDblp(FIXTURES.dblp)]);
  assert.equal(d.length, 3);
  assert.deepEqual(d[1].sources, ["crossref", "dblp"]);
  const t = ps.rank(
    [
      { title: "B paper", authors: [], year: null, citations: null, sources: ["x"], pdf: null },
      { title: "A paper", authors: [], year: null, citations: null, sources: ["x"], pdf: null },
      { title: "C paper", authors: [], year: 2020, citations: null, sources: ["x"], pdf: null },
    ],
    "zzz",
    2020,
  );
  assert.deepEqual(t.map((h) => h.title), ["C paper", "A paper", "B paper"], "score, then year (null last), then title");
  ok("norm, dedupe and rank: exactly the 4 expected hits in order (currentYear 2026)");
}

// --------------------------------------------------------------------- URLs

{
  const u = ps.buildUrls(Q, { limit: 7 });
  assert.equal(u.arxiv, "https://export.arxiv.org/api/query?search_query=all:linear+AND+all:logic&start=0&max_results=7");
  assert.equal(u.crossref, "https://api.crossref.org/works?query.bibliographic=linear%20logic&rows=7");
  assert.equal(u.openalex, "https://api.openalex.org/works?search=linear%20logic&per-page=7");
  assert.equal(
    u.semanticscholar,
    "https://api.semanticscholar.org/graph/v1/paper/search?query=linear%20logic&limit=7&fields=title,authors,venue,year,abstract,externalIds,citationCount,openAccessPdf,url",
  );
  assert.equal(u.dblp, "https://dblp.org/search/publ/api?q=linear%20logic&format=json&h=7");
  for (const url of Object.values(u)) assert.ok(!url.includes("mailto"), "no mailto without a contact");
  const c = ps.buildUrls(Q, { contact: "me+x@example.org" });
  assert.ok(c.crossref.endsWith("&rows=10&mailto=me%2Bx%40example.org"));
  assert.ok(c.openalex.endsWith("&per-page=10&mailto=me%2Bx%40example.org"));
  assert.ok(!c.semanticscholar.includes("mailto") && !c.arxiv.includes("mailto") && !c.dblp.includes("mailto"));
  assert.equal(ps.buildUrl("crossref", "x", { endpoints: { crossref: "http://localhost:9/cr/" } }), "http://localhost:9/cr/works?query.bibliographic=x&rows=10");
  assert.deepEqual(Object.keys(ps.buildUrls(Q, { sources: ["dblp"] })), ["dblp"]);
  ok("URL building: per-source URLs; mailto only with a contact (Crossref, OpenAlex)");
}

// ------------------------------------------------------------ rate limiter

{
  let now = 1000;
  const slept = [];
  const lim = ps.createLimiter({ now: () => now, sleep: async (ms) => void slept.push(ms) });
  await lim.wait("semanticscholar");
  await lim.wait("crossref");
  assert.deepEqual(slept, [], "first requests go at once");
  await lim.wait("semanticscholar");
  assert.deepEqual(slept, [1100]);
  now += 100;
  await lim.wait("crossref");
  assert.deepEqual(slept, [1100, 150]);
  now += 5000;
  await lim.wait("arxiv");
  await lim.wait("arxiv");
  assert.deepEqual(slept, [1100, 150, 3000]);
  ok("rate limiter: minimum intervals per API (arXiv 3000, Semantic Scholar 1100, others 250 ms)");
}

// ------------------------------------------------------------------ widget

function staticPage(entry, marker) {
  const doc = makeDocument(SITE + entry + ".html");
  if (marker) doc.head.appendChild(el(doc, "meta", { name: "helia-api", content: marker }));
  return doc;
}

// Rate limiting off except where tested.
const NO_WAIT = { arxiv: 0, crossref: 0, openalex: 0, semanticscholar: 0, dblp: 0 };

async function mountWidget(props, opts) {
  opts = opts || {};
  const m = mockFetch(opts);
  globalThis.fetch = m.fetch;
  const doc = staticPage(opts.entry || "abc-0100", opts.marker);
  const ctx = rt.createContext(doc, { env: {}, site: SITE, fetch: m.fetch, panel: false });
  const host = el(doc, "div", { class: "helia-widget", "data-widget": "base-paper-search" });
  doc.body.appendChild(host);
  const api = rt.widgetApi(ctx, "base-paper-search", host);
  const slot = doc.createDocumentFragment();
  slot.appendChild(el(doc, "p", {}, "The paper search needs JavaScript."));
  const cleanup = ps.default(host, Object.assign({ debounce: 10, year: 2026, intervals: NO_WAIT }, props), slot, api);
  const input = host.querySelector('input[type="search"]');
  return { doc, ctx, host, api, m, input, cleanup };
}

const titles = (host) => host.querySelectorAll(".helia-paper-search-hit .helia-paper-search-title").map((t) => t.textContent);
const hitNamed = (host, title) => host.querySelectorAll(".helia-paper-search-hit").find((li) => li.querySelector(".helia-paper-search-title").textContent === title);

// Static page: only the CORS sources, the note, results, PDF, In your notes, Add → outbox.
{
  const w = await mountWidget({ existing: { dois: [GIRARD_DOI.toUpperCase()], arxiv: [] } });
  const { host, input, m, doc } = w;
  assert.ok(doc.getElementById("helia-paper-search-style"), "styles injected");
  assert.equal(host.querySelector(".helia-paper-search-form").getAttribute("role"), "search");
  const label = host.querySelector("label");
  assert.equal(label.getAttribute("for"), input.id, "labelled search box");
  assert.equal(host.querySelector(".helia-paper-search-status").getAttribute("role"), "status");
  assert.match(host.querySelector(".helia-paper-search-note").textContent, /arXiv and DBLP results need `helia serve`/);
  assert.equal(host.textContent.includes("needs JavaScript"), false, "slot fallback dropped");

  typeInto(input, "li");
  await sleep(40);
  assert.equal(m.calls.length, 0, "fewer than 3 characters: no search");
  assert.match(host.querySelector(".helia-paper-search-status").textContent, /at least 3/);

  typeInto(input, Q);
  await sleep(60);
  await settle();
  const sources = m.calls.map((c) => c.source).sort();
  assert.deepEqual(sources, ["crossref", "openalex", "semanticscholar"], "only the CORS sources are fetched");
  assert.ok(m.calls.every((c) => !c.url.includes("mailto")), "no contact: no mailto");
  assert.ok(!m.calls.some((c) => /arxiv\.org|dblp\.org/.test(c.url)), "never arXiv or DBLP from the browser");
  assert.deepEqual(titles(host), ["Linear logic", "Session Types as Linear Logic Propositions", "Linear Logic for Resource Semantics"]);
  assert.equal(host.querySelector(".helia-paper-search-status").textContent, "3 results");

  const girard = hitNamed(host, "Linear logic");
  assert.equal(girard.querySelector(".helia-paper-search-title a").getAttribute("href"), "https://doi.org/" + GIRARD_DOI);
  assert.equal(girard.querySelector(".helia-paper-search-pdf").textContent, "PDF");
  assert.equal(girard.querySelector(".helia-paper-search-pdf").getAttribute("href"), "https://www.sciencedirect.com/science/article/pii/0304397587900454/pdf");
  assert.equal(girard.querySelector(".helia-paper-search-in").textContent, "In your notes", "existing DOI (case-insensitive)");
  assert.equal(girard.querySelector(".helia-paper-search-add"), null);
  assert.deepEqual(girard.querySelectorAll(".helia-paper-search-badge[data-source]").map((b) => b.textContent), ["Crossref", "OpenAlex"]);
  assert.match(girard.textContent, /5200 citations/);
  assert.match(girard.querySelector(".helia-paper-search-meta").textContent, /Jean-Yves Girard · Theoretical Computer Science · 1987/);

  const llrs = hitNamed(host, "Linear Logic for Resource Semantics");
  assert.equal(llrs.querySelector(".helia-paper-search-pdf").getAttribute("href"), "https://arxiv.org/pdf/2301.00001");
  const add = llrs.querySelector(".helia-paper-search-add");
  assert.ok(add.getAttribute("aria-label").includes("Linear Logic for Resource Semantics"));
  add.click();
  await settle();
  const list = await w.api.outbox.list();
  assert.equal(list.length, 1);
  assert.deepEqual(list[0], { op: "action", name: "add-paper", params: { id: "doi:10.1145/3729281" }, page: "abc-0100", widget: "base-paper-search" });
  assert.equal(llrs.querySelector(".helia-paper-search-add-status").textContent, "Queued in the edit outbox (1 pending; apply with helia apply)");
  assert.equal(m.calls.length, 3, "adding on a static site makes no request");

  // Cache: back to the same query after another one refetches nothing.
  typeInto(input, "session types");
  await sleep(60);
  await settle();
  const n = m.calls.length;
  assert.equal(n, 6);
  typeInto(input, Q + " ");
  await sleep(40);
  await settle();
  assert.equal(m.calls.length, n, "cached per query");
  assert.equal(titles(host).length, 3);
  w.cleanup();
  ok("static page: CORS sources only, the note, results with PDF badge, In your notes, Add queues an action record");
}

// Abstract snippet with a "more" toggle; authors et al.; custom action name.
{
  const long = "word ".repeat(80).trim();
  const w = await mountWidget({ action: "grab", sources: ["semanticscholar"] });
  FIXTURES.semanticscholar_orig = FIXTURES.semanticscholar;
  FIXTURES.semanticscholar = JSON.stringify({
    data: [{ title: "Long one", authors: [{ name: "A" }, { name: "B" }, { name: "C" }, { name: "D" }], abstract: long, externalIds: { ArXiv: "2101.00001v2" }, year: 2021 }],
  });
  assert.equal(w.host.querySelector(".helia-paper-search-note"), null, "no arXiv/DBLP wanted: no note");
  typeInto(w.input, "long one");
  await sleep(40);
  await settle();
  FIXTURES.semanticscholar = FIXTURES.semanticscholar_orig;
  const li = w.host.querySelector(".helia-paper-search-hit");
  assert.match(li.querySelector(".helia-paper-search-meta").textContent, /^A, B, C et al\./);
  const abs = li.querySelector(".helia-paper-search-abstract span");
  assert.equal(abs.textContent.length, 240);
  assert.ok(abs.textContent.endsWith("…"));
  const more = li.querySelector(".helia-paper-search-abstract button");
  assert.equal(more.getAttribute("aria-expanded"), "false");
  more.click();
  assert.equal(abs.textContent, long);
  assert.equal(more.textContent, "less");
  li.querySelector(".helia-paper-search-add").click();
  await settle();
  const list = await w.api.outbox.list();
  assert.deepEqual(list[0].params, { id: "arXiv:2101.00001" });
  assert.equal(list[0].name, "grab");
  ok("result details: authors et al., abstract snippet with more/less, props.action");
}

// Contact email only when configured.
{
  const w = await mountWidget({ contact: "me@example.org" });
  typeInto(w.input, Q);
  await sleep(40);
  await settle();
  const by = Object.fromEntries(w.m.calls.map((c) => [c.source, c.url]));
  assert.ok(by.crossref.includes("&mailto=me%40example.org"));
  assert.ok(by.openalex.includes("&mailto=me%40example.org"));
  assert.ok(!by.semanticscholar.includes("mailto"));
  ok("contact: mailto sent to Crossref and OpenAlex only when props.contact is set");
}

// Debounce: several quick inputs → one search.
{
  const w = await mountWidget({ debounce: 50 });
  for (const s of ["lin", "line", "linea", "linear", "linear l", "linear lo", Q]) {
    typeInto(w.input, s);
    await sleep(5);
  }
  assert.equal(w.m.calls.length, 0, "nothing before the debounce delay");
  await sleep(120);
  await settle();
  assert.equal(w.m.calls.length, 3, "one search (three sources)");
  assert.ok(w.m.calls.every((c) => c.url.includes("linear%20logic")));
  // Enter (form submit) searches at once.
  typeInto(w.input, "proof nets");
  const form = w.host.querySelector("form");
  const { Event } = await import("./dom_shim.mjs");
  form.dispatchEvent(new Event("submit"));
  await settle();
  assert.equal(w.m.calls.length, 6, "submit skips the debounce");
  await sleep(80);
  assert.equal(w.m.calls.length, 6, "and the pending debounced search is cancelled");
  ok("debounce: quick typing runs one search; submit searches at once");
}

// Per-source rate limiting.
{
  const w = await mountWidget({ debounce: 0, intervals: { semanticscholar: 200, crossref: 0, openalex: 0 } });
  typeInto(w.input, Q);
  await sleep(20);
  await settle();
  typeInto(w.input, "session types");
  await sleep(20);
  await settle();
  const s2 = w.m.calls.filter((c) => c.source === "semanticscholar");
  const cr = w.m.calls.filter((c) => c.source === "crossref");
  assert.equal(cr.length, 2);
  assert.equal(s2.length, 1, "second Semantic Scholar request waits for its interval");
  assert.ok(cr[1].t - cr[0].t < 150);
  await sleep(250);
  await settle();
  const s2b = w.m.calls.filter((c) => c.source === "semanticscholar");
  assert.equal(s2b.length, 2);
  assert.ok(s2b[1].t - s2b[0].t >= 190, "at least the minimum interval apart: " + (s2b[1].t - s2b[0].t));
  assert.equal(titles(w.host)[0], "Session Types as Linear Logic Propositions", "results of the last query (\"session types\") rendered");
  ok("rate limiting: per-API minimum interval enforced client-side");
}

// A failing source does not break the others.
{
  const w = await mountWidget({}, { fail: { semanticscholar: 500 } });
  typeInto(w.input, Q);
  await sleep(40);
  await settle();
  const errs = w.host.querySelectorAll(".helia-paper-search-errors li");
  assert.equal(errs.length, 1);
  assert.equal(errs[0].textContent, "Semantic Scholar: HTTP 500");
  assert.equal(w.host.querySelector(".helia-paper-search-errors").hidden, false);
  assert.deepEqual(titles(w.host), ["Linear logic", "Session Types as Linear Logic Propositions", "Linear Logic for Resource Semantics"]);
  assert.deepEqual(hitNamed(w.host, "Linear Logic for Resource Semantics").querySelectorAll("[data-source]").map((b) => b.textContent), ["Crossref"]);
  ok("a failing source shows a per-source error; the others still render");
}

// Served (read-only): one ref.search call, no direct API requests.
const FULL = await ps.search(Q, { fetch: mockFetch().fetch, year: 2026 });
{
  const w = await mountWidget({ existing: { dois: [], arxiv: ["arXiv:2405.12345v1"] } }, {
    marker: "read",
    rpc: (body) => ({ jsonrpc: "2.0", id: body.id, result: Object.assign({}, FULL, { query: body.params.query }) }),
  });
  assert.equal(w.api.served, true);
  assert.equal(w.host.querySelector(".helia-paper-search-note"), null, "served: no note");
  typeInto(w.input, Q);
  await sleep(40);
  await settle();
  assert.equal(w.m.calls.length, 1, "exactly one request");
  const c = w.m.calls[0];
  assert.equal(c.url, "https://example.net/api");
  assert.equal(c.init.method, "POST");
  assert.equal(c.body.method, "ref.search");
  assert.deepEqual(c.body.params, { query: Q, limit: 10 });
  assert.deepEqual(titles(w.host), FULL.hits.map((h) => h.title));
  assert.equal(titles(w.host).length, 4);
  const nets = hitNamed(w.host, "Proof Nets Revisited");
  assert.equal(nets.querySelector(".helia-paper-search-in").textContent, "In your notes", "existing arXiv ID (prefixed, versioned)");
  // Adding without --allow-edit queues.
  hitNamed(w.host, "Linear logic").querySelector(".helia-paper-search-add").click();
  await settle();
  assert.equal(w.m.calls.length, 1);
  assert.match(hitNamed(w.host, "Linear logic").querySelector(".helia-paper-search-add-status").textContent, /^Queued in the edit outbox \(1 pending/);
  ok("served: one POST /api ref.search, no direct API fetches; results rendered");
}

// Served with --allow-edit: Add runs action.run.
{
  const w = await mountWidget({}, {
    marker: "edit",
    rpc: (body) => {
      if (body.method === "ref.search") return { jsonrpc: "2.0", id: body.id, result: FULL };
      if (body.method === "action.run") return { jsonrpc: "2.0", id: body.id, result: { ok: true, dry_run: false, action: body.params.name, applied: 2, results: [] } };
      return { jsonrpc: "2.0", id: body.id, error: { code: -32601, message: "no method" } };
    },
  });
  typeInto(w.input, Q);
  await sleep(40);
  await settle();
  const li = hitNamed(w.host, "Session Types as Linear Logic Propositions");
  li.querySelector(".helia-paper-search-add").click();
  await settle();
  const last = w.m.calls[w.m.calls.length - 1];
  assert.equal(w.m.calls.length, 2);
  assert.equal(last.body.method, "action.run");
  assert.deepEqual(last.body.params, { name: "add-paper", params: { id: "https://example.org/caires-pfenning" }, dry_run: false });
  assert.equal(li.querySelector(".helia-paper-search-add-status").textContent, "Added");
  assert.ok(li.querySelector(".helia-paper-search-add").disabled, "added: button stays disabled");
  assert.equal(await w.api.outbox.count(), 0);
  ok("canEdit: Add POSTs action.run {name, params, dry_run: false} and says Added");
}

console.log("all ok (" + passed + " checks)");
