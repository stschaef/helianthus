// Tests of the base-graph widget (base/assets/graph.js): layout
// determinism, the cost of one simulation tick on 700 nodes, filters and
// search, and the widget mounted under the DOM shim.
//
//   node graph_test.mjs <graph.mjs> [graph.json]
//
// With a graph.json (from a helia build of fixtures/graph) the tick timing
// also runs on that real graph. Prints "ok N name", timing lines
// "perf ...", and "all ok (N checks)"; exits nonzero on failure.

import { pathToFileURL } from "node:url";
import fs from "node:fs";
import assert from "node:assert/strict";
import { makeDocument, typeInto, settle, Event } from "./dom_shim.mjs";

const [widgetPath, graphJson] = process.argv.slice(2);
const G = await import(pathToFileURL(widgetPath).href);
assert.equal(typeof G.default, "function", "default-exports mount");

let passed = 0;
const ok = (name) => console.log("ok " + ++passed + " " + name);

/** A synthetic graph like fixtures/synthetic-700: n nodes, ~3 links each. */
function synthetic(n, seed) {
  const rand = G.mulberry32(seed);
  const kinds = ["note", "note", "note", "definition", "theorem", "reference", "todo"];
  const tags = ["logic", "category-theory", "cubical", "reading", "types"];
  const nodes = [];
  for (let i = 0; i < n; i++) {
    nodes.push({ id: "n" + i, title: "Entry " + i, kind: kinds[i % kinds.length], tags: [tags[i % 5], tags[(i * 3) % 5]] });
  }
  const edges = [];
  for (let i = 1; i < n; i++) {
    const k = 1 + Math.floor(rand() * 4);
    for (let j = 0; j < k; j++) {
      const t = Math.floor(rand() * i);
      edges.push(["n" + i, "n" + t, j === 0 ? "link" : rand() < 0.2 ? "transclude" : rand() < 0.5 ? "cites" : "link"]);
    }
  }
  return G.normalizeGraph({ nodes, edges });
}

// ------------------------------------------------------------- determinism

{
  const g = synthetic(300, 5);
  const run = (seed) => G.createSimulation(g.nodes, g.edges, { seed }).tick(120);
  const a = run(42), b = run(42), c = run(43);
  assert.deepEqual(Array.from(a.x), Array.from(b.x), "same seed, same x");
  assert.deepEqual(Array.from(a.y), Array.from(b.y), "same seed, same y");
  assert.notDeepEqual(Array.from(a.x), Array.from(c.x), "another seed, another layout");
  for (let i = 0; i < a.n; i++) assert.ok(isFinite(a.x[i]) && isFinite(a.y[i]), "finite positions");
  ok("layout is deterministic for a fixed seed");
}

{
  // Springs pull linked nodes together, repulsion pushes others apart.
  const g = G.normalizeGraph({
    nodes: [{ id: "a" }, { id: "b" }, { id: "c" }],
    edges: [["a", "b", "link"]],
  });
  const s = G.createSimulation(g.nodes, g.edges, { seed: 1 }).settle();
  const d = (i, j) => Math.hypot(s.x[i] - s.x[j], s.y[i] - s.y[j]);
  assert.ok(!s.active(), "the simulation cools down");
  assert.ok(d(0, 1) < d(0, 2) && d(0, 1) < d(1, 2), `linked closer: ab=${d(0, 1)} ac=${d(0, 2)}`);
  assert.equal(s.find(s.x[2], s.y[2], 5), 2, "find by position");
  assert.equal(s.find(s.x[2] + 1000, s.y[2], 5), -1, "nothing within the radius");
  // Previous positions are kept (filters rebuild the simulation).
  const kept = G.createSimulation([{ id: "a", x: 5, y: 7 }, { id: "b" }], [], { seed: 1 });
  assert.equal(kept.x[0], 5);
  assert.equal(kept.y[0], 7);
  // Coincident nodes do not produce NaNs.
  const same = G.createSimulation([{ id: "a", x: 0, y: 0 }, { id: "b", x: 0, y: 0 }, { id: "c", x: 0, y: 0 }], [], { seed: 1 }).tick(30);
  for (let i = 0; i < 3; i++) assert.ok(isFinite(same.x[i]) && isFinite(same.y[i]));
  ok("forces: springs, repulsion, find, kept positions, coincident nodes");
}

// ------------------------------------------------------------- performance

function timeTicks(g, label) {
  const s = G.createSimulation(g.nodes, g.edges, { seed: 1 });
  s.tick(20); // warm up the JIT
  const N = 200;
  const times = [];
  for (let i = 0; i < N; i++) {
    s.alpha = Math.max(s.alpha, 0.3); // keep it hot: worst case
    const t0 = performance.now();
    s.tick();
    times.push(performance.now() - t0);
  }
  times.sort((a, b) => a - b);
  const mean = times.reduce((a, b) => a + b, 0) / N;
  const p50 = times[N >> 1], p95 = times[Math.floor(N * 0.95)];
  console.log(`perf ${label}: ${g.nodes.length} nodes, ${g.edges.length} edges: tick mean ${mean.toFixed(3)} ms, p50 ${p50.toFixed(3)} ms, p95 ${p95.toFixed(3)} ms`);
  const t0 = performance.now();
  const cold = G.createSimulation(g.nodes, g.edges, { seed: 1 }).settle();
  console.log(`perf ${label}: full layout (${cold.ticks} ticks, until cooled) ${(performance.now() - t0).toFixed(1)} ms`);
  return mean;
}

{
  const g = synthetic(700, 9);
  const mean = timeTicks(g, "synthetic-700");
  // 60 fps leaves 16.7 ms per frame for tick + draw; the tick must be a
  // small part of it. HELIA_NO_TIMING (CI, a loaded machine) only reports it.
  if (!process.env.HELIA_NO_TIMING) {
    assert.ok(mean < 8, `one tick on 700 nodes takes ${mean} ms`);
    ok("one tick on 700 nodes fits a 60 fps frame");
  }
}

if (graphJson && fs.existsSync(graphJson)) {
  const g = G.normalizeGraph(JSON.parse(fs.readFileSync(graphJson, "utf8")));
  assert.ok(g.nodes.length >= 700, "fixtures/graph has the synthetic project");
  const mean = timeTicks(g, "fixtures/graph graph.json");
  if (!process.env.HELIA_NO_TIMING) {
    assert.ok(mean < 8, `one tick on the fixture graph takes ${mean} ms`);
    ok("tick timing on the built fixture graph");
  }
}

// ----------------------------------------------------------------- filters

{
  const g = G.normalizeGraph({
    nodes: [
      { id: "a", title: "Alpha", kind: "note", tags: ["x"] },
      { id: "b", title: "Beta", kind: "theorem", tags: ["y"] },
      { id: "c", title: "Gamma", kind: "reference", tags: ["x", "y"] },
      { id: "d", title: "Delta", kind: "note" },
      { id: "a", title: "duplicate" },
    ],
    edges: [["a", "b", "link"], ["b", "c", "cites"], ["a", "d", "transclude"], ["a", "zz", "link"], ["a", "a", "link"], { from: "a", to: "b", kind: "link" }],
  });
  assert.equal(g.nodes.length, 4, "duplicate ids dropped");
  assert.equal(g.edges.length, 3, "dangling, self and duplicate edges dropped");
  assert.equal(g.nodes[3].title, "Delta");
  let f = G.filterGraph(g, { kinds: new Set(["note", "reference"]) });
  assert.deepEqual(f.nodes.map((n) => n.id), ["a", "c", "d"]);
  assert.deepEqual(f.edges.map((e) => e.to), ["d"], "edges need both ends visible");
  f = G.filterGraph(g, { tags: new Set(["y"]) });
  assert.deepEqual(f.nodes.map((n) => n.id), ["b", "c"]);
  f = G.filterGraph(g, { tags: new Set(["y"]), keep: new Set(["a"]) });
  assert.deepEqual(f.nodes.map((n) => n.id), ["a", "b", "c"], "kept ids pass every filter");
  f = G.filterGraph(g, { edgeTypes: new Set(["cites"]) });
  assert.equal(f.nodes.length, 4);
  assert.deepEqual(f.edges.map((e) => e.type), ["cites"]);
  assert.deepEqual(G.searchNodes(g.nodes, "ta", 5).map((n) => n.id), ["b", "d"], "substring matches");
  assert.deepEqual(G.searchNodes(g.nodes, "gam").map((n) => n.id), ["c"], "prefix");
  assert.deepEqual(G.searchNodes(g.nodes, "  "), []);
  assert.equal(G.kindToken("lemma"), "theorem");
  assert.equal(G.kindToken("strange"), "other");
  ok("normalize, kind/tag/edge filters, search, kind colours");
}

// ------------------------------------------------------------ DOM mounting

function fakeApi() {
  const store = new Map();
  const opened = [];
  return {
    opened,
    store,
    href: (id) => "/project/" + id + ".html",
    url: (p) => "/project/" + p,
    local: {
      get: async (k, d) => (store.has(k) ? JSON.parse(store.get(k)) : d),
      set: async (k, v) => void store.set(k, JSON.stringify(v)),
    },
  };
}

{
  const doc = makeDocument("https://example.net/project/p.html");
  const el = doc.createElement("div");
  doc.body.appendChild(el);
  const api = fakeApi();
  const props = {
    title: "Test graph",
    nodes: [
      { id: "a", title: "Alpha", kind: "note", tags: ["x"] },
      { id: "b", title: "Beta", kind: "theorem", tags: ["y"] },
      { id: "c", title: "Gamma", kind: "reference", tags: ["x", "y"] },
      { id: "d", title: "Delta", kind: "note", tags: [] },
    ],
    edges: [["a", "b", "link"], ["b", "c", "cites"], ["a", "d", "transclude"]],
    onOpen: (id) => api.opened.push(id),
  };
  const slot = doc.createDocumentFragment();
  const unmount = await G.default(el, props, slot, api);
  assert.ok(el.classList.contains("helia-graph"));
  assert.ok(doc.getElementById("helia-graph-style"), "styles injected once");
  const canvas = el.querySelector("canvas");
  assert.equal(canvas.getAttribute("role"), "img");
  assert.match(canvas.getAttribute("aria-label"), /4 entries and 3 edges/);
  const links = () => el.querySelectorAll(".helia-graph-list a").map((a) => a.getAttribute("href"));
  assert.deepEqual(links(), ["/project/a.html", "/project/b.html", "/project/d.html", "/project/c.html"], "fallback list, by title");
  assert.equal(el.querySelectorAll('input[data-filter="kind"]').length, 3);
  assert.equal(el.querySelectorAll('input[data-filter="tag"]').length, 2);
  assert.equal(el.querySelectorAll('input[data-filter="edge"]').length, 3);

  // Kind filter.
  const theorem = el.querySelector('input[data-filter="kind"][value="theorem"]');
  theorem.checked = false;
  theorem.dispatchEvent(new Event("change"));
  assert.equal(links().length, 3, "theorem hidden");
  assert.match(el.querySelector(".helia-graph-count").textContent, /3 entries, 1 edges/);
  await settle();
  assert.deepEqual(JSON.parse(api.store.get("filters")).kinds, ["note", "reference"], "filters are device-local state");

  // Tag filter.
  const tagx = el.querySelector('input[data-filter="tag"][value="x"]');
  tagx.checked = true;
  tagx.dispatchEvent(new Event("change"));
  assert.deepEqual(links(), ["/project/a.html", "/project/c.html"], "tag x only");
  tagx.checked = false;
  tagx.dispatchEvent(new Event("change"));

  // Edge toggle.
  const tr = el.querySelector('input[data-filter="edge"][value="transclude"]');
  tr.checked = false;
  tr.dispatchEvent(new Event("change"));
  assert.equal(el.heliaGraph.view.edges.length, 0);

  // Search focuses a node, even one hidden by a filter.
  const search = el.querySelector('input[type="search"]');
  typeInto(search, "bet");
  const match = el.querySelector('.helia-graph-matches button[data-id="b"]');
  assert.ok(match, "search offers Beta");
  match.click();
  assert.equal(el.heliaGraph.state.selected, "b");
  assert.ok(el.heliaGraph.sim.index.has("b"), "focusing re-enables its kind");
  assert.ok(theorem.checked, "the chip follows");
  assert.match(el.querySelector(".helia-graph-info").textContent, /Beta — theorem, 2 connections · y/);

  // Click on a node (pointer down/up without moving) opens it.
  const s = el.heliaGraph.sim, tf = el.heliaGraph.transform;
  const i = s.index.get("c");
  const pt = { clientX: s.x[i] * tf.k + tf.x, clientY: s.y[i] * tf.k + tf.y };
  const pev = (type) => Object.assign(new Event(type), pt);
  canvas.dispatchEvent(pev("pointermove"));
  assert.equal(el.heliaGraph.state.hover, i, "hover finds the node");
  canvas.dispatchEvent(pev("pointerdown"));
  canvas.dispatchEvent(pev("pointerup"));
  assert.deepEqual(api.opened, ["c"], "click opens the entry");
  // Dragging the background pans.
  const x0 = tf.x;
  canvas.dispatchEvent(Object.assign(new Event("pointerdown"), { clientX: -500, clientY: -500 }));
  canvas.dispatchEvent(Object.assign(new Event("pointermove"), { clientX: -450, clientY: -500 }));
  canvas.dispatchEvent(Object.assign(new Event("pointerup"), { clientX: -450, clientY: -500 }));
  assert.equal(tf.x, x0 + 50, "pan");
  assert.deepEqual(api.opened, ["c"], "a drag does not open");
  const k0 = tf.k;
  el.querySelector(".helia-graph-zoom button").click();
  assert.ok(tf.k > k0, "zoom in");
  unmount();

  // A second mount restores the saved filters.
  const el2 = doc.createElement("div");
  doc.body.appendChild(el2);
  await G.default(el2, props, null, api);
  const saved = JSON.parse(api.store.get("filters"));
  assert.equal(el2.querySelector('input[data-filter="edge"][value="transclude"]').checked, saved.edgeTypes.includes("transclude"));
  ok("widget mounts under the DOM shim: chips, list, filters, search, hover, click, pan, zoom");
}

{
  // Neighbourhood mode: centred on the focus entry, no filter UI.
  const doc = makeDocument("https://example.net/project/p.html");
  const el = doc.createElement("div");
  doc.body.appendChild(el);
  await G.default(el, {
    mode: "neighborhood",
    focus: "b",
    nodes: [{ id: "a", kind: "note" }, { id: "b", title: "Beta", kind: "theorem" }, { id: "c", kind: "proof" }],
    edges: [["a", "b", "link"], ["c", "b", "link"]],
  }, null, fakeApi());
  assert.ok(el.classList.contains("helia-graph-neighborhood"));
  assert.equal(el.heliaGraph.state.selected, "b");
  assert.match(el.querySelector(".helia-graph-info").textContent, /Beta — theorem, 2 connections/);
  assert.equal(el.heliaGraph.sim.active(), false, "small graphs are laid out before the first frame");
  ok("neighbourhood mode");
}

{
  // Props from a served graph.json.
  const doc = makeDocument("https://example.net/project/p.html");
  const el = doc.createElement("div");
  const api = fakeApi();
  const fetched = [];
  globalThis.fetch = async (url) => {
    fetched.push(url);
    return { ok: true, status: 200, json: async () => ({ nodes: [{ id: "a", title: "A", kind: "note", url: "a.html", tags: [] }, { id: "b", title: "B", kind: "note", tags: [] }], edges: [{ from: "a", to: "b", kind: "link" }] }) };
  };
  await G.default(el, { src: "graph.json" }, null, api);
  assert.deepEqual(fetched, ["/project/graph.json"]);
  assert.equal(el.heliaGraph.view.edges.length, 1);
  ok("loads graph.json when no nodes are given");
}

console.log(`all ok (${passed} checks)`);
