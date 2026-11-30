// base-graph: an interactive force-directed graph of entries and their
// links, transclusions and citations (`@base/graph`, and the per-entry
// neighborhood panel of `@base/note`).
//
// Props (build time, see base/entries/graph.hel):
//   { nodes: [{id, title, kind, tags: [string]}],
//     edges: [[from, to, type]]        type: "link" | "transclude" | "cites"
//     mode?: "full" | "neighborhood",  focus?: id (the centre entry),
//     height?: px, seed?: number, title?: string,
//     src?: URL of a graph.json to load when `nodes` is absent }
//
// No dependencies. The layout is a velocity-Verlet simulation in the style
// of d3-force (many-body repulsion with a Barnes-Hut quadtree, springs on
// edges, weak gravity to the origin, alpha cooling), deterministic for a
// fixed seed. Rendering is a 2D canvas with pan (drag the background), zoom
// (wheel, buttons), node dragging, hover highlighting of neighbours and
// click to open the entry (`api.href`). Filters (kind and tag chips, edge
// type toggles) and the search box are device-local state (`api.local`).
// A list of the visible entries is the accessible fallback.

const STYLE_ID = "helia-graph-style";
const KIND_TOKENS = ["note", "definition", "theorem", "proof", "reference", "todo", "daily", "other"];
const KIND_GROUP = {
  lemma: "theorem", proposition: "theorem", corollary: "theorem", theorem: "theorem",
  example: "definition", remark: "note", journal: "daily", daily: "daily",
};
const LIGHT = {
  note: "#4f6d8f", definition: "#2e7d6b", theorem: "#8e44ad", proof: "#9a7d2e", reference: "#c0612b",
  todo: "#c62828", daily: "#5b8c2a", other: "#6b6b6b",
  edge: "rgba(90,90,90,.35)", "edge-hi": "rgba(31,95,139,.9)", label: "#1a1a1a", halo: "rgba(255,255,255,.85)",
};
const DARK = {
  note: "#8fb3dc", definition: "#6cc8b0", theorem: "#c59ae0", proof: "#d8bf6a", reference: "#f0a070",
  todo: "#ef7a7a", daily: "#a6d36e", other: "#a8a8a8",
  edge: "rgba(200,200,200,.28)", "edge-hi": "rgba(140,190,240,.95)", label: "#e8e8e8", halo: "rgba(20,20,20,.85)",
};
const vars = (t) => Object.entries(t).map(([k, v]) => `--g-${k}: var(--helia-graph-${k}, ${v});`).join(" ");
const CSS = `
.helia-graph { ${vars(LIGHT)} color: var(--helia-fg, #1a1a1a); }
@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) .helia-graph { ${vars(DARK)} } }
:root[data-theme="dark"] .helia-graph { ${vars(DARK)} }
.helia-graph-title { margin: 0 0 .4rem; font-size: 1.05em; }
.helia-graph-toolbar { display: flex; flex-wrap: wrap; gap: .35rem .6rem; align-items: center; margin: 0 0 .4rem; font-size: .88em; }
.helia-graph-toolbar input[type="search"] { font: inherit; color: inherit; background: var(--helia-bg, #fff); border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: .2em .45em; min-width: 12rem; }
.helia-graph button { font: inherit; font-size: .88em; color: inherit; background: var(--helia-bg, #fff); border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: .15em .5em; cursor: pointer; }
.helia-graph-chips { display: flex; flex-wrap: wrap; gap: .25rem; align-items: center; margin: 0 0 .3rem; font-size: .82em; }
.helia-graph-chips > span { color: var(--helia-muted, #5c5c5c); margin-right: .2rem; }
.helia-graph-chip { display: inline-flex; align-items: center; gap: .3em; border: 1px solid var(--helia-border, #e2e2e2); border-radius: 999px; padding: .05em .55em; cursor: pointer; user-select: none; }
.helia-graph-chip input { margin: 0; }
.helia-graph-chip:has(input:not(:checked)) { opacity: .55; }
.helia-graph-swatch { width: .7em; height: .7em; border-radius: 50%; display: inline-block; }
.helia-graph-stage { position: relative; border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); background: var(--helia-bg, #fff); overflow: hidden; touch-action: none; }
.helia-graph canvas { display: block; width: 100%; cursor: grab; }
.helia-graph canvas.helia-graph-dragging { cursor: grabbing; }
.helia-graph-zoom { position: absolute; right: .4rem; top: .4rem; display: flex; gap: .2rem; }
.helia-graph-info { min-height: 1.3em; font-size: .85em; color: var(--helia-muted, #5c5c5c); margin: .25rem 0; }
.helia-graph-matches { display: flex; flex-wrap: wrap; gap: .25rem; font-size: .85em; }
.helia-graph-list { font-size: .88em; margin-top: .3rem; }
.helia-graph-list ul { columns: 16rem; margin: .3rem 0; padding-left: 1.2rem; }
.helia-graph :focus-visible { outline: 2px solid var(--helia-accent, #1f5f8b); outline-offset: 1px; }
.helia-graph-neighborhood .helia-graph-toolbar, .helia-graph-neighborhood .helia-graph-chips { display: none; }
`;

// ------------------------------------------------------------------ utils

/** A seeded PRNG (mulberry32): deterministic floats in [0, 1). */
export function mulberry32(seed) {
  let a = seed >>> 0;
  return function () {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** The colour token of a kind. */
export function kindToken(kind) {
  if (!kind) return "note";
  if (KIND_TOKENS.includes(kind)) return kind;
  return KIND_GROUP[kind] || "other";
}

/** Normalize props (or a graph.json) into {nodes, edges: [{from,to,type}]}. */
export function normalizeGraph(data) {
  const nodes = [];
  const seen = new Set();
  for (const n of (data && data.nodes) || []) {
    if (!n || n.id == null || seen.has(String(n.id))) continue;
    seen.add(String(n.id));
    nodes.push({
      id: String(n.id),
      title: n.title == null || n.title === "" ? String(n.id) : String(n.title),
      kind: n.kind || "note",
      tags: Array.isArray(n.tags) ? n.tags.map(String) : n.tags ? [String(n.tags)] : [],
    });
  }
  const edges = [];
  const eseen = new Set();
  for (const e of (data && data.edges) || []) {
    const [from, to, type] = Array.isArray(e) ? e : [e.from, e.to, e.kind || e.type];
    const f = String(from), t = String(to), ty = type || "link";
    if (f === t || !seen.has(f) || !seen.has(t)) continue;
    const k = f + "\u0000" + t + "\u0000" + ty;
    if (eseen.has(k)) continue;
    eseen.add(k);
    edges.push({ from: f, to: t, type: ty });
  }
  return { nodes, edges };
}

/**
 * The visible subgraph. `f.kinds` / `f.edgeTypes`: sets of enabled values
 * (null = all); `f.tags`: set of selected tags (empty or null = no tag
 * filter; otherwise a node needs one of them). `keep`: ids always kept
 * (the focus node).
 */
export function filterGraph(g, f) {
  f = f || {};
  const keep = f.keep || new Set();
  const nodes = g.nodes.filter((n) => {
    if (keep.has(n.id)) return true;
    if (f.kinds && !f.kinds.has(n.kind)) return false;
    if (f.tags && f.tags.size > 0 && !n.tags.some((t) => f.tags.has(t))) return false;
    return true;
  });
  const ids = new Set(nodes.map((n) => n.id));
  const edges = g.edges.filter((e) => ids.has(e.from) && ids.has(e.to) && (!f.edgeTypes || f.edgeTypes.has(e.type)));
  return { nodes, edges };
}

/** Case-insensitive search over titles and ids, best matches first. */
export function searchNodes(nodes, q, limit) {
  q = String(q || "").trim().toLowerCase();
  if (!q) return [];
  const scored = [];
  for (const n of nodes) {
    const t = n.title.toLowerCase(), id = n.id.toLowerCase();
    let s = -1;
    if (id === q || t === q) s = 0;
    else if (t.startsWith(q) || id.startsWith(q)) s = 1;
    else if (t.includes(q) || id.includes(q)) s = 2;
    if (s >= 0) scored.push([s, t.length, n]);
  }
  scored.sort((a, b) => a[0] - b[0] || a[1] - b[1] || (a[2].id < b[2].id ? -1 : 1));
  return scored.slice(0, limit || 8).map((x) => x[2]);
}

// ------------------------------------------------------------- simulation

/**
 * A force simulation over `nodes` (objects with `id`, optionally `x`, `y`
 * to keep a previous position) and `edges` ({from, to}). Positions live in
 * Float64Arrays `x`, `y`; `fixed[i]` pins node i (while dragged).
 */
export function createSimulation(nodes, edges, opts) {
  opts = opts || {};
  const n = nodes.length;
  const rand = mulberry32(opts.seed == null ? 1 : opts.seed);
  const x = new Float64Array(n), y = new Float64Array(n), vx = new Float64Array(n), vy = new Float64Array(n);
  const fixed = new Uint8Array(n);
  const index = new Map(nodes.map((d, i) => [d.id, i]));
  // Phyllotaxis start (like d3), jittered by the seeded PRNG.
  const initR = 10, angle = Math.PI * (3 - Math.sqrt(5));
  for (let i = 0; i < n; i++) {
    const d = nodes[i];
    if (typeof d.x === "number" && typeof d.y === "number" && isFinite(d.x) && isFinite(d.y)) {
      x[i] = d.x;
      y[i] = d.y;
    } else {
      const r = initR * Math.sqrt(0.5 + i), a = i * angle;
      x[i] = r * Math.cos(a) + (rand() - 0.5);
      y[i] = r * Math.sin(a) + (rand() - 0.5);
    }
  }
  const src = [], dst = [];
  for (const e of edges) {
    const a = index.get(e.from), b = index.get(e.to);
    if (a == null || b == null || a === b) continue;
    src.push(a);
    dst.push(b);
  }
  const m = src.length;
  const deg = new Float64Array(n);
  for (let k = 0; k < m; k++) {
    deg[src[k]]++;
    deg[dst[k]]++;
  }
  const lStrength = new Float64Array(m), lBias = new Float64Array(m);
  for (let k = 0; k < m; k++) {
    const a = deg[src[k]], b = deg[dst[k]];
    lStrength[k] = 1 / Math.min(a, b);
    lBias[k] = a / (a + b);
  }
  const charge = opts.charge == null ? -40 : opts.charge;
  const distance = opts.distance == null ? 36 : opts.distance;
  const gravity = opts.gravity == null ? 0.06 : opts.gravity;
  const theta2 = (opts.theta == null ? 0.9 : opts.theta) ** 2;
  const velocityDecay = 0.6;
  const alphaMin = 0.001;
  const alphaDecay = 1 - Math.pow(alphaMin, 1 / 300);
  const sim = { n, x, y, vx, vy, fixed, index, src, dst, degree: deg, alpha: 1, alphaTarget: 0, alphaMin, ticks: 0 };

  // Quadtree in flat arrays: cell c has bounds (qx, qy, qs), children at
  // kids[c]..kids[c]+3 (or -1: a leaf), bodies chained through `next`
  // from body[c], and total charge / centre of mass (qm, qcx, qcy).
  let cap = 0, qx, qy, qs, kids, body, qm, qcx, qcy;
  const next = new Int32Array(n);
  function grow(want) {
    const c = Math.max(want, cap * 2, 64);
    const cp = (A, T) => {
      const b = new T(c);
      if (A) b.set(A.subarray(0, cap));
      return b;
    };
    qx = cp(qx, Float64Array); qy = cp(qy, Float64Array); qs = cp(qs, Float64Array);
    kids = cp(kids, Int32Array); body = cp(body, Int32Array);
    qm = cp(qm, Float64Array); qcx = cp(qcx, Float64Array); qcy = cp(qcy, Float64Array);
    cap = c;
  }
  grow(4 * n + 8);
  let used = 0;
  function cell(cx, cy, s) {
    if (used >= cap) grow(used + 1);
    const c = used++;
    qx[c] = cx; qy[c] = cy; qs[c] = s; kids[c] = -1; body[c] = -1; qm[c] = 0; qcx[c] = 0; qcy[c] = 0;
    return c;
  }
  function split(c) {
    const h = qs[c] / 2;
    const k = used;
    cell(qx[c], qy[c], h); cell(qx[c] + h, qy[c], h); cell(qx[c], qy[c] + h, h); cell(qx[c] + h, qy[c] + h, h);
    kids[c] = k;
  }
  const quad = (c, i) => (x[i] >= qx[c] + qs[c] / 2 ? 1 : 0) + (y[i] >= qy[c] + qs[c] / 2 ? 2 : 0);
  function insert(i) {
    let c = 0, depth = 0;
    for (;;) {
      if (kids[c] >= 0) {
        c = kids[c] + quad(c, i);
        depth++;
        continue;
      }
      if (body[c] < 0 || depth > 24) {
        next[i] = body[c];
        body[c] = i;
        return;
      }
      const j = body[c];
      body[c] = -1;
      split(c);
      const cj = kids[c] + quad(c, j);
      next[j] = -1;
      body[cj] = j;
      // loop continues: descend with i
    }
  }
  const stack = new Int32Array(64 * 4 + 16);
  function accumulate() {
    // Post-order without recursion: cells are created after their parent,
    // so a reverse sweep sees children before parents.
    for (let c = used - 1; c >= 0; c--) {
      let m = 0, sx = 0, sy = 0;
      if (kids[c] >= 0) {
        for (let q = kids[c]; q < kids[c] + 4; q++) {
          if (qm[q] > 0) {
            m += qm[q];
            sx += qcx[q] * qm[q];
            sy += qcy[q] * qm[q];
          }
        }
      } else {
        for (let i = body[c]; i >= 0; i = next[i]) {
          m += 1;
          sx += x[i];
          sy += y[i];
        }
      }
      qm[c] = m;
      if (m > 0) {
        qcx[c] = sx / m;
        qcy[c] = sy / m;
      }
    }
  }
  function manyBody(alpha) {
    if (n < 2) return;
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (let i = 0; i < n; i++) {
      if (x[i] < x0) x0 = x[i];
      if (x[i] > x1) x1 = x[i];
      if (y[i] < y0) y0 = y[i];
      if (y[i] > y1) y1 = y[i];
    }
    const s = Math.max(x1 - x0, y1 - y0, 1) * 1.0001 + 1e-6;
    used = 0;
    cell(x0, y0, s);
    for (let i = 0; i < n; i++) insert(i);
    accumulate();
    const k = charge * alpha;
    const minD2 = 1;
    for (let i = 0; i < n; i++) {
      let sp = 0;
      stack[sp++] = 0;
      let fx = 0, fy = 0;
      const xi = x[i], yi = y[i];
      while (sp > 0) {
        const c = stack[--sp];
        if (qm[c] === 0) continue;
        let dx = qcx[c] - xi, dy = qcy[c] - yi;
        let d2 = dx * dx + dy * dy;
        const w = qs[c];
        if (kids[c] >= 0) {
          if ((w * w) / theta2 < d2) {
            if (d2 < minD2) d2 = Math.sqrt(minD2 * d2) || minD2;
            const f = (k * qm[c]) / d2;
            fx += dx * f;
            fy += dy * f;
          } else {
            const kc = kids[c];
            stack[sp++] = kc; stack[sp++] = kc + 1; stack[sp++] = kc + 2; stack[sp++] = kc + 3;
          }
        } else {
          for (let j = body[c]; j >= 0; j = next[j]) {
            if (j === i) continue;
            dx = x[j] - xi;
            dy = y[j] - yi;
            d2 = dx * dx + dy * dy;
            if (d2 === 0) {
              // Coincident nodes: a deterministic nudge.
              dx = ((i * 7919 + j) % 13) / 13 - 0.5 || 0.1;
              dy = ((j * 104729 + i) % 17) / 17 - 0.5 || 0.1;
              d2 = dx * dx + dy * dy;
            }
            if (d2 < minD2) d2 = Math.sqrt(minD2 * d2);
            const f = k / d2;
            fx += dx * f;
            fy += dy * f;
          }
        }
      }
      vx[i] += fx;
      vy[i] += fy;
    }
  }
  function links(alpha) {
    for (let k = 0; k < m; k++) {
      const a = src[k], b = dst[k];
      let dx = x[b] + vx[b] - x[a] - vx[a], dy = y[b] + vy[b] - y[a] - vy[a];
      let l = Math.sqrt(dx * dx + dy * dy) || 1e-6;
      l = ((l - distance) / l) * alpha * lStrength[k];
      dx *= l;
      dy *= l;
      const bb = lBias[k];
      vx[b] -= dx * bb;
      vy[b] -= dy * bb;
      vx[a] += dx * (1 - bb);
      vy[a] += dy * (1 - bb);
    }
  }
  sim.tick = function (count) {
    count = count || 1;
    for (let t = 0; t < count; t++) {
      sim.alpha += (sim.alphaTarget - sim.alpha) * alphaDecay;
      const alpha = sim.alpha;
      links(alpha);
      manyBody(alpha);
      const g = gravity * alpha;
      for (let i = 0; i < n; i++) {
        if (fixed[i]) {
          vx[i] = 0;
          vy[i] = 0;
          continue;
        }
        vx[i] -= x[i] * g;
        vy[i] -= y[i] * g;
        vx[i] *= velocityDecay;
        vy[i] *= velocityDecay;
        x[i] += vx[i];
        y[i] += vy[i];
      }
      sim.ticks++;
    }
    return sim;
  };
  sim.active = () => sim.alpha >= sim.alphaMin || sim.alphaTarget > 0;
  sim.reheat = (a) => {
    sim.alpha = Math.max(sim.alpha, a == null ? 0.3 : a);
    return sim;
  };
  /** Run until cooled or `budgetMs` elapsed (default: until cooled). */
  sim.settle = (budgetMs, now) => {
    now = now || (() => Date.now());
    const t0 = now();
    while (sim.active() && sim.alphaTarget === 0) {
      sim.tick();
      if (budgetMs != null && now() - t0 > budgetMs) break;
    }
    return sim;
  };
  /** The index of the node nearest to (px, py) within radius r, or -1. */
  sim.find = (px, py, r) => {
    let best = -1, bd = r * r;
    for (let i = 0; i < n; i++) {
      const dx = x[i] - px, dy = y[i] - py, d = dx * dx + dy * dy;
      if (d < bd) {
        bd = d;
        best = i;
      }
    }
    return best;
  };
  sim.bounds = () => {
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (let i = 0; i < n; i++) {
      x0 = Math.min(x0, x[i]); x1 = Math.max(x1, x[i]); y0 = Math.min(y0, y[i]); y1 = Math.max(y1, y[i]);
    }
    return n ? { x0, y0, x1, y1 } : { x0: -1, y0: -1, x1: 1, y1: 1 };
  };
  return sim;
}

// ----------------------------------------------------------------- widget

function h(doc, tag, attrs, ...children) {
  const e = doc.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === "class") e.className = v;
    else if (k === "text") e.textContent = v;
    else e.setAttribute(k, v === true ? "" : String(v));
  }
  for (const c of children) if (c != null) e.append(typeof c === "string" ? doc.createTextNode(c) : c);
  return e;
}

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

/** Resolved colours: CSS custom properties of `el`, or the light defaults. */
function readColors(el) {
  const out = Object.assign({}, LIGHT);
  const win = el.ownerDocument.defaultView;
  if (win && typeof win.getComputedStyle === "function") {
    try {
      const cs = win.getComputedStyle(el);
      for (const k of Object.keys(LIGHT)) {
        const v = cs.getPropertyValue("--g-" + k);
        if (v && v.trim()) out[k] = v.trim();
      }
    } catch (_) {
      /* keep defaults */
    }
  }
  return out;
}

const EDGE_TYPES = ["link", "transclude", "cites"];
const EDGE_LABEL = { link: "Links", transclude: "Transclusions", cites: "Citations" };

/** Mount the graph. The returned function stops the animation. */
export default async function mount(el, props, slot, api) {
  props = props || {};
  api = api || {};
  const doc = el.ownerDocument;
  const win = doc.defaultView || globalThis;
  injectStyle(doc, el);
  let data = props;
  if (!Array.isArray(props.nodes) && props.src) {
    const url = api.url ? api.url(props.src) : props.src;
    const r = await win.fetch(url);
    if (!r.ok) throw new Error("cannot load " + props.src + " (" + r.status + ")");
    data = await r.json();
  }
  const g = normalizeGraph(data);
  const mode = props.mode === "neighborhood" ? "neighborhood" : "full";
  const focusId = props.focus != null ? String(props.focus) : null;
  const href = (id) => (api.href ? api.href(id) : id + ".html");
  const local = api.local || { get: async (_k, d) => d, set: async () => {} };
  const openEntry = props.onOpen || ((id) => {
    try { win.location.href = href(id); } catch (_) { /* no location */ }
  });

  const kindsAll = [...new Set(g.nodes.map((n) => n.kind))].sort();
  const tagCount = new Map();
  for (const n of g.nodes) for (const t of n.tags) tagCount.set(t, (tagCount.get(t) || 0) + 1);
  const tagsAll = [...tagCount.entries()].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1)).slice(0, 24).map((x) => x[0]);
  const edgeTypesAll = [...new Set(g.edges.map((e) => e.type))].sort((a, b) => (EDGE_TYPES.indexOf(a) + 1 || 99) - (EDGE_TYPES.indexOf(b) + 1 || 99) || (a < b ? -1 : 1));

  const saved = mode === "full" ? await local.get("filters", null) : null;
  const state = {
    kinds: new Set(saved && Array.isArray(saved.kinds) ? saved.kinds.filter((k) => kindsAll.includes(k)) : kindsAll),
    tags: new Set(saved && Array.isArray(saved.tags) ? saved.tags.filter((t) => tagsAll.includes(t)) : []),
    edgeTypes: new Set(saved && Array.isArray(saved.edgeTypes) ? saved.edgeTypes : edgeTypesAll),
    hover: -1,
    selected: focusId,
  };
  if (saved && Array.isArray(saved.kinds) && state.kinds.size === 0) state.kinds = new Set(kindsAll);

  el.classList.add("helia-graph");
  if (mode === "neighborhood") el.classList.add("helia-graph-neighborhood");
  el.replaceChildren();
  if (props.title) el.append(h(doc, "h3", { class: "helia-graph-title", text: props.title }));

  // Toolbar: search.
  const search = h(doc, "input", { type: "search", placeholder: "Find an entry…", "aria-label": "Find an entry in the graph" });
  const matchesBox = h(doc, "div", { class: "helia-graph-matches", role: "list" });
  const count = h(doc, "span", { class: "helia-graph-count" });
  const toolbar = h(doc, "div", { class: "helia-graph-toolbar" }, search, count);
  el.append(toolbar, matchesBox);

  // Chips.
  const chipRow = (label, values, isOn, onToggle, swatch, name) => {
    const row = h(doc, "div", { class: "helia-graph-chips", role: "group", "aria-label": label }, h(doc, "span", { text: label + ":" }));
    for (const v of values) {
      const box = h(doc, "input", { type: "checkbox", "data-filter": name, value: v });
      box.checked = isOn(v);
      box.addEventListener("change", () => onToggle(v, box.checked));
      const chip = h(doc, "label", { class: "helia-graph-chip" }, box);
      if (swatch) chip.append(h(doc, "span", { class: "helia-graph-swatch", style: "background: var(--g-" + kindToken(v) + ")" }));
      chip.append(doc.createTextNode(name === "edge" ? EDGE_LABEL[v] || v : v));
      row.append(chip);
    }
    return row;
  };
  const persist = () => {
    if (mode === "full") local.set("filters", { kinds: [...state.kinds], tags: [...state.tags], edgeTypes: [...state.edgeTypes] });
  };
  const toggle = (set) => (v, on) => {
    if (on) set.add(v);
    else set.delete(v);
    persist();
    rebuild();
  };
  if (kindsAll.length > 1) el.append(chipRow("Kinds", kindsAll, (v) => state.kinds.has(v), toggle(state.kinds), true, "kind"));
  if (tagsAll.length > 0) el.append(chipRow("Tags", tagsAll, (v) => state.tags.has(v), toggle(state.tags), false, "tag"));
  if (edgeTypesAll.length > 1) el.append(chipRow("Edges", edgeTypesAll, (v) => state.edgeTypes.has(v), toggle(state.edgeTypes), false, "edge"));

  // Stage.
  const height = Math.max(120, Number(props.height) || (mode === "neighborhood" ? 260 : 520));
  const canvas = h(doc, "canvas", { role: "img", tabindex: "0", height: String(height) });
  const zin = h(doc, "button", { type: "button", "aria-label": "Zoom in", text: "+" });
  const zout = h(doc, "button", { type: "button", "aria-label": "Zoom out", text: "−" });
  const zfit = h(doc, "button", { type: "button", "aria-label": "Fit the graph", text: "Fit" });
  const stage = h(doc, "div", { class: "helia-graph-stage" }, canvas, h(doc, "div", { class: "helia-graph-zoom" }, zin, zout, zfit));
  const info = h(doc, "div", { class: "helia-graph-info", "aria-live": "polite" });
  const listBody = h(doc, "ul");
  const list = h(doc, "details", { class: "helia-graph-list" }, h(doc, "summary", { text: "List of entries" }), listBody);
  el.append(stage, info, list);
  // The slot (the static fallback list) is superseded by that list.

  // Graph state.
  let view = { nodes: [], edges: [] };
  let sim = null;
  let adj = [];
  let colors = readColors(el);
  const tf = { k: 1, x: 0, y: 0 };
  let width = 600;
  let fitted = false;
  let raf = 0;
  let stopped = false;
  const ctx = typeof canvas.getContext === "function" ? canvas.getContext("2d") : null;
  const rafFn = win.requestAnimationFrame ? win.requestAnimationFrame.bind(win) : (f) => setTimeout(f, 16);
  const cancelFn = win.cancelAnimationFrame ? win.cancelAnimationFrame.bind(win) : clearTimeout;

  function rebuild() {
    const prev = new Map();
    if (sim) view.nodes.forEach((d, i) => prev.set(d.id, [sim.x[i], sim.y[i]]));
    const keep = new Set(focusId ? [focusId] : []);
    const f = filterGraph(g, { kinds: state.kinds, tags: state.tags, edgeTypes: state.edgeTypes, keep });
    view = {
      nodes: f.nodes.map((d) => {
        const p = prev.get(d.id);
        return p ? Object.assign({}, d, { x: p[0], y: p[1] }) : d;
      }),
      edges: f.edges,
    };
    const opts = { seed: props.seed == null ? 1 : props.seed };
    if (mode === "neighborhood") Object.assign(opts, { distance: 48, charge: -90, gravity: 0.1 });
    sim = createSimulation(view.nodes, view.edges, opts);
    if (focusId && sim.index.has(focusId)) {
      const i = sim.index.get(focusId);
      sim.x[i] = 0;
      sim.y[i] = 0;
    }
    adj = view.nodes.map(() => []);
    for (let k = 0; k < sim.src.length; k++) {
      adj[sim.src[k]].push(sim.dst[k]);
      adj[sim.dst[k]].push(sim.src[k]);
    }
    if (prev.size) sim.alpha = 0.3;
    state.hover = -1;
    // Pre-settle so the first frame is readable: small graphs fully, large
    // ones for a short budget; the animation continues from there.
    sim.settle(view.nodes.length <= 150 ? null : props.settleMs == null ? 60 : props.settleMs);
    count.textContent = view.nodes.length + " entries, " + view.edges.length + " edges";
    canvas.setAttribute("aria-label", (props.title || "Graph") + ": " + view.nodes.length + " entries and " + view.edges.length + " edges; the list below has the same entries.");
    renderList();
    if (!prev.size || !fitted) fit();
    schedule();
  }

  function renderList() {
    listBody.replaceChildren();
    const order = view.nodes.map((d, i) => [d, adj[i].length]).sort((a, b) => (a[0].title < b[0].title ? -1 : a[0].title > b[0].title ? 1 : 0));
    for (const [d, deg] of order) {
      const a = h(doc, "a", { href: href(d.id), "data-id": d.id, text: d.title });
      listBody.append(h(doc, "li", null, a, " ", h(doc, "small", { text: "(" + d.kind + ", " + deg + " connection" + (deg === 1 ? "" : "s") + ")" })));
    }
  }

  function size() {
    const r = typeof canvas.getBoundingClientRect === "function" ? canvas.getBoundingClientRect() : null;
    width = (r && r.width) || el.clientWidth || 600;
    const dpr = win.devicePixelRatio || 1;
    canvas.width = Math.round(width * dpr);
    canvas.height = Math.round(height * dpr);
    canvas.style.height = height + "px";
  }

  function fit() {
    if (!sim || !sim.n) return;
    const b = sim.bounds();
    const w = Math.max(b.x1 - b.x0, 1), hh = Math.max(b.y1 - b.y0, 1);
    tf.k = Math.min(4, Math.max(0.05, 0.9 * Math.min(width / w, height / hh)));
    tf.x = width / 2 - tf.k * (b.x0 + b.x1) / 2;
    tf.y = height / 2 - tf.k * (b.y0 + b.y1) / 2;
    fitted = true;
    schedule();
  }

  function centerOn(i, k) {
    if (k) tf.k = k;
    tf.x = width / 2 - tf.k * sim.x[i];
    tf.y = height / 2 - tf.k * sim.y[i];
    schedule();
  }

  function radius(i) {
    return 3 + Math.min(6, Math.sqrt(adj[i].length));
  }

  function draw() {
    if (!ctx || !sim) return;
    const dpr = win.devicePixelRatio || 1;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);
    ctx.setTransform(dpr * tf.k, 0, 0, dpr * tf.k, dpr * tf.x, dpr * tf.y);
    const hi = state.hover >= 0 ? state.hover : state.selected != null && sim.index.has(state.selected) ? sim.index.get(state.selected) : -1;
    const near = new Set(hi >= 0 ? [hi, ...adj[hi]] : []);
    const { x, y, src, dst } = sim;
    ctx.lineWidth = 1 / tf.k;
    // Edges: normal ones batched per type, highlighted ones on top.
    for (const type of edgeTypesAll) {
      ctx.beginPath();
      ctx.strokeStyle = colors.edge;
      if (ctx.setLineDash) ctx.setLineDash(type === "cites" ? [3 / tf.k, 3 / tf.k] : []);
      ctx.lineWidth = (type === "transclude" ? 2 : 1) / tf.k;
      for (let k = 0; k < src.length; k++) {
        if (view.edges[k] && view.edges[k].type !== type) continue;
        if (hi >= 0 && (src[k] === hi || dst[k] === hi)) continue;
        ctx.moveTo(x[src[k]], y[src[k]]);
        ctx.lineTo(x[dst[k]], y[dst[k]]);
      }
      ctx.globalAlpha = hi >= 0 ? 0.35 : 1;
      ctx.stroke();
    }
    ctx.globalAlpha = 1;
    if (ctx.setLineDash) ctx.setLineDash([]);
    if (hi >= 0) {
      ctx.beginPath();
      ctx.strokeStyle = colors["edge-hi"];
      ctx.lineWidth = 1.6 / tf.k;
      for (let k = 0; k < src.length; k++) {
        if (src[k] !== hi && dst[k] !== hi) continue;
        ctx.moveTo(x[src[k]], y[src[k]]);
        ctx.lineTo(x[dst[k]], y[dst[k]]);
      }
      ctx.stroke();
    }
    // Nodes, grouped by colour.
    const byColor = new Map();
    for (let i = 0; i < sim.n; i++) {
      const c = colors[kindToken(view.nodes[i].kind)];
      if (!byColor.has(c)) byColor.set(c, []);
      byColor.get(c).push(i);
    }
    for (const [c, is] of byColor) {
      ctx.fillStyle = c;
      for (const dim of [true, false]) {
        ctx.globalAlpha = dim ? 0.25 : 1;
        ctx.beginPath();
        for (const i of is) {
          if ((hi >= 0 && !near.has(i)) !== dim) continue;
          const r = radius(i) * (i === hi ? 1.5 : 1);
          ctx.moveTo(x[i] + r, y[i]);
          ctx.arc(x[i], y[i], r, 0, 2 * Math.PI);
        }
        ctx.fill();
      }
    }
    ctx.globalAlpha = 1;
    // Labels: the highlighted node and its neighbours, or everything when
    // zoomed in / the graph is small.
    const fs = 11 / tf.k;
    ctx.font = fs + "px system-ui, sans-serif";
    ctx.textBaseline = "middle";
    const labelAll = sim.n <= 40 || tf.k > 2.2;
    for (let i = 0; i < sim.n; i++) {
      if (!(labelAll && (hi < 0 || near.has(i))) && !near.has(i)) continue;
      const t = view.nodes[i].title.length > 40 ? view.nodes[i].title.slice(0, 39) + "…" : view.nodes[i].title;
      const lx = x[i] + radius(i) + 3 / tf.k;
      ctx.lineWidth = 3 / tf.k;
      ctx.strokeStyle = colors.halo;
      ctx.strokeText(t, lx, y[i]);
      ctx.fillStyle = colors.label;
      ctx.fillText(t, lx, y[i]);
    }
  }

  function frame() {
    raf = 0;
    if (stopped) return;
    if (sim && sim.active()) sim.tick();
    draw();
    if (sim && sim.active()) schedule();
  }
  function schedule() {
    if (!raf && !stopped && ctx) raf = rafFn(frame);
  }

  // Interaction.
  const toGraph = (ev) => {
    const r = canvas.getBoundingClientRect ? canvas.getBoundingClientRect() : { left: 0, top: 0 };
    const px = ev.clientX - r.left, py = ev.clientY - r.top;
    return [(px - tf.x) / tf.k, (py - tf.y) / tf.k, px, py];
  };
  let drag = null;
  canvas.addEventListener("pointerdown", (ev) => {
    const [gx, gy, px, py] = toGraph(ev);
    const i = sim.find(gx, gy, 10 / tf.k);
    drag = { i, px, py, tx: tf.x, ty: tf.y, moved: false };
    if (i >= 0) {
      sim.fixed[i] = 1;
      sim.alphaTarget = 0.3;
      sim.reheat(0.3);
    }
    canvas.classList.add("helia-graph-dragging");
    if (canvas.setPointerCapture && ev.pointerId != null) try { canvas.setPointerCapture(ev.pointerId); } catch (_) { /* ignore */ }
    schedule();
  });
  canvas.addEventListener("pointermove", (ev) => {
    const [gx, gy, px, py] = toGraph(ev);
    if (drag) {
      if (Math.abs(px - drag.px) + Math.abs(py - drag.py) > 3) drag.moved = true;
      if (drag.i >= 0) {
        sim.x[drag.i] = gx;
        sim.y[drag.i] = gy;
      } else {
        tf.x = drag.tx + px - drag.px;
        tf.y = drag.ty + py - drag.py;
      }
      schedule();
      return;
    }
    const i = sim.find(gx, gy, 10 / tf.k);
    if (i !== state.hover) {
      state.hover = i;
      showInfo(i);
      canvas.style.cursor = i >= 0 ? "pointer" : "";
      schedule();
    }
  });
  const endDrag = () => {
    if (!drag) return;
    const d = drag;
    drag = null;
    canvas.classList.remove("helia-graph-dragging");
    if (d.i >= 0) {
      sim.fixed[d.i] = 0;
      sim.alphaTarget = 0;
      if (!d.moved) openEntry(view.nodes[d.i].id);
    }
    schedule();
  };
  canvas.addEventListener("pointerup", endDrag);
  canvas.addEventListener("pointercancel", endDrag);
  canvas.addEventListener("pointerleave", () => {
    if (!drag && state.hover >= 0) {
      state.hover = -1;
      showInfo(-1);
      schedule();
    }
  });
  const zoomAt = (factor, px, py) => {
    const k = Math.min(8, Math.max(0.03, tf.k * factor));
    tf.x = px - ((px - tf.x) * k) / tf.k;
    tf.y = py - ((py - tf.y) * k) / tf.k;
    tf.k = k;
    schedule();
  };
  canvas.addEventListener("wheel", (ev) => {
    if (ev.preventDefault) ev.preventDefault();
    const [, , px, py] = toGraph(ev);
    zoomAt(Math.exp(-(ev.deltaY || 0) * 0.0015), px, py);
  }, { passive: false });
  canvas.addEventListener("keydown", (ev) => {
    if (ev.key === "+" || ev.key === "=") zoomAt(1.25, width / 2, height / 2);
    else if (ev.key === "-") zoomAt(0.8, width / 2, height / 2);
    else if (ev.key === "0") fit();
  });
  zin.addEventListener("click", () => zoomAt(1.25, width / 2, height / 2));
  zout.addEventListener("click", () => zoomAt(0.8, width / 2, height / 2));
  zfit.addEventListener("click", () => fit());

  function showInfo(i) {
    info.replaceChildren();
    if (i < 0) {
      if (state.selected && sim.index.has(state.selected)) return showInfo(sim.index.get(state.selected));
      return;
    }
    const d = view.nodes[i];
    info.append(h(doc, "a", { href: href(d.id), text: d.title }), " — " + d.kind + ", " + adj[i].length + " connection" + (adj[i].length === 1 ? "" : "s"));
    if (d.tags.length) info.append(" · " + d.tags.join(", "));
  }

  function focusNode(id) {
    if (!sim.index.has(id)) {
      // Hidden by a filter: show it anyway.
      const n = g.nodes.find((d) => d.id === id);
      if (!n) return false;
      state.kinds.add(n.kind);
      if (state.tags.size && !n.tags.some((t) => state.tags.has(t))) state.tags.clear();
      for (const b of el.querySelectorAll('input[data-filter="kind"]')) b.checked = state.kinds.has(b.value);
      for (const b of el.querySelectorAll('input[data-filter="tag"]')) b.checked = state.tags.has(b.value);
      rebuild();
    }
    state.selected = id;
    const i = sim.index.get(id);
    centerOn(i, Math.max(tf.k, 1.5));
    showInfo(i);
    return true;
  }

  search.addEventListener("input", () => {
    matchesBox.replaceChildren();
    for (const n of searchNodes(g.nodes, search.value, 8)) {
      const b = h(doc, "button", { type: "button", role: "listitem", "data-id": n.id, text: n.title });
      b.addEventListener("click", () => focusNode(n.id));
      matchesBox.append(b);
    }
  });
  search.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      const best = searchNodes(g.nodes, search.value, 1)[0];
      if (best) focusNode(best.id);
    }
  });

  // Theme changes: re-read the colour tokens.
  const recolor = () => {
    colors = readColors(el);
    schedule();
  };
  let mql = null, mo = null;
  if (win.matchMedia) {
    mql = win.matchMedia("(prefers-color-scheme: dark)");
    if (mql && mql.addEventListener) mql.addEventListener("change", recolor);
  }
  if (typeof win.MutationObserver === "function" && doc.documentElement) {
    mo = new win.MutationObserver(recolor);
    mo.observe(doc.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  }
  let ro = null;
  if (typeof win.ResizeObserver === "function") {
    ro = new win.ResizeObserver(() => {
      size();
      schedule();
    });
    ro.observe(stage);
  }

  size();
  rebuild();
  if (focusId) showInfo(sim.index.has(focusId) ? sim.index.get(focusId) : -1);

  const unmount = () => {
    stopped = true;
    if (raf) cancelFn(raf);
    if (mql && mql.removeEventListener) mql.removeEventListener("change", recolor);
    if (mo) mo.disconnect();
    if (ro) ro.disconnect();
  };
  // For tests and scripting.
  el.heliaGraph = { state, get sim() { return sim; }, get view() { return view; }, focusNode, fit, transform: tf };
  return unmount;
}
