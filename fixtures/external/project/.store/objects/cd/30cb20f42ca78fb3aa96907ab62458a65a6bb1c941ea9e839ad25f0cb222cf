// base-paper-search: search arXiv, Crossref, OpenAlex, Semantic Scholar and
// DBLP for papers and add them to your notes (the `add-paper` action).
//
// Props: { sources?: [name], limit?: 10, action?: "add-paper",
//   contact?: email | null, placeholder?: string, debounce?: 400,
//   existing?: { dois: [string], arxiv: [string] },
//   endpoints?: { arxiv, crossref, openalex, semanticscholar, dblp } (tests),
//   intervals?: { source: ms } (tests), year?: int (tests) }.
//
// Under `helia serve` (`api.served`) one `ref.search` call asks the daemon,
// which searches all five sources. On a static site the widget fetches the
// sources whose APIs allow browser requests (Crossref, OpenAlex, Semantic
// Scholar) itself; arXiv and DBLP need `helia serve`. Results are merged
// (by DOI, arXiv ID and normalized title) and ranked like the daemon does.
// A contact email (`mailto=`, Crossref/OpenAlex "polite pool") is sent only
// when `props.contact` is set. "Add" runs `api.action(action, {id})`:
// applied at once under `helia serve --allow-edit`, otherwise queued in the
// edit outbox for `helia apply`.

const STYLE_ID = "helia-paper-search-style";
const CSS = `
.helia-paper-search { color: var(--helia-fg, #1a1a1a); }
.helia-paper-search-form { display: flex; flex-direction: column; gap: .2rem; margin: 0 0 .5rem; }
.helia-paper-search-form label { font-size: .85em; color: var(--helia-muted, #5c5c5c); }
.helia-paper-search input, .helia-paper-search button {
  font: inherit; font-size: .92em; color: inherit; background: var(--helia-bg, #fff);
  border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: .25em .5em; max-width: 100%;
}
.helia-paper-search input[type="search"] { width: 100%; box-sizing: border-box; padding: .4em .6em; }
.helia-paper-search button { cursor: pointer; }
.helia-paper-search button:hover:not([disabled]) { background: var(--helia-hover-strong, rgba(0,100,255,.1)); }
.helia-paper-search button[disabled] { opacity: .55; cursor: not-allowed; }
.helia-paper-search :focus-visible { outline: 2px solid var(--helia-accent, #1f5f8b); outline-offset: 1px; }
.helia-paper-search-note, .helia-paper-search-status, .helia-paper-search-errors { font-size: .85em; color: var(--helia-muted, #5c5c5c); margin: .25rem 0; }
.helia-paper-search-errors { list-style: none; padding: 0; }
.helia-paper-search-errors li { color: var(--helia-error-bg, #c62828); }
.helia-paper-search-results { list-style: none; padding: 0; margin: .5rem 0 0; }
.helia-paper-search-hit { padding: .5rem 0; border-bottom: 1px solid var(--helia-border, #e2e2e2); }
.helia-paper-search-title { font-weight: 600; }
.helia-paper-search-title a { color: var(--helia-link, inherit); }
.helia-paper-search-meta { font-size: .9em; color: var(--helia-muted, #5c5c5c); margin: .1rem 0; }
.helia-paper-search-abstract { font-size: .9em; margin: .2rem 0; }
.helia-paper-search-abstract button { border: 0; background: none; padding: 0 .2em; color: var(--helia-link, var(--helia-accent, #1f5f8b)); font-size: 1em; }
.helia-paper-search-row { display: flex; flex-wrap: wrap; gap: .3rem; align-items: center; margin-top: .25rem; }
.helia-paper-search-badge { display: inline-block; background: var(--helia-code-bg, rgba(0,100,100,.05)); border-radius: var(--helia-radius, 5px); padding: 0 .4em; font-size: .8em; color: var(--helia-muted, #5c5c5c); text-decoration: none; }
a.helia-paper-search-badge { color: var(--helia-link, inherit); border: 1px solid var(--helia-border, #e2e2e2); }
.helia-paper-search-cites { font-size: .8em; color: var(--helia-faint, #8a8a8a); }
.helia-paper-search-in { font-size: .85em; font-weight: 600; color: var(--helia-muted, #5c5c5c); }
.helia-paper-search-add-status { font-size: .85em; color: var(--helia-muted, #5c5c5c); }
.helia-paper-search-add-status[data-kind="error"] { color: var(--helia-error-bg, #c62828); }
`;

export const SOURCES = ["arxiv", "crossref", "openalex", "semanticscholar", "dblp"];
/** Sources whose APIs allow cross-origin browser requests. */
export const CORS_SOURCES = ["crossref", "openalex", "semanticscholar"];
/** Merge order: hits are processed source by source in this order. */
export const MERGE_ORDER = ["crossref", "openalex", "semanticscholar", "dblp", "arxiv"];
export const ENDPOINTS = {
  arxiv: "https://export.arxiv.org/api/query",
  crossref: "https://api.crossref.org",
  openalex: "https://api.openalex.org",
  semanticscholar: "https://api.semanticscholar.org",
  dblp: "https://dblp.org",
};
/** Minimum interval between two requests to one API (ms). */
export const INTERVALS = { arxiv: 3000, semanticscholar: 1100, crossref: 250, openalex: 250, dblp: 250 };
const LABELS = { arxiv: "arXiv", crossref: "Crossref", openalex: "OpenAlex", semanticscholar: "Semantic Scholar", dblp: "DBLP" };
const S2_FIELDS = "title,authors,venue,year,abstract,externalIds,citationCount,openAccessPdf,url";
export const NOTE = "arXiv and DBLP results need `helia serve` (their APIs do not allow browser requests)";

// ------------------------------------------------------------------ helpers

const enc = encodeURIComponent;
const str = (v) => (v == null ? "" : String(v));
const squash = (s) => str(s).replace(/\s+/g, " ").trim();
const nonEmpty = (v) => v != null && v !== "" && !(Array.isArray(v) && v.length === 0);
const orNull = (v) => (nonEmpty(v) ? v : null);
const intOrNull = (v) => {
  const n = typeof v === "number" ? v : parseInt(str(v), 10);
  return Number.isFinite(n) ? Math.trunc(n) : null;
};
const asJSON = (v) => (typeof v === "string" ? JSON.parse(v) : v || {});
const trimBase = (b) => str(b).replace(/\/+$/, "");
const stripTags = (s) => squash(str(s).replace(/<[^>]*>/g, " "));

/** An arXiv ID without its version suffix. */
export function unversioned(id) {
  return str(id).trim().replace(/^arxiv:/i, "").replace(/v\d+$/, "");
}

function arxivFromUrl(u) {
  const m = /arxiv\.org\/(?:abs|pdf)\/(.+?)(?:\.pdf)?(?:[?#].*)?$/i.exec(str(u));
  return m ? unversioned(m[1]) : null;
}

/** NFKD, combining marks stripped, lowercase, non-alphanumeric runs to one space, trimmed. */
export function norm(s) {
  return str(s)
    .normalize("NFKD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();
}

function hit(source, h) {
  return {
    title: squash(h.title),
    authors: (h.authors || []).map(squash).filter(Boolean),
    venue: orNull(squash(h.venue)),
    year: intOrNull(h.year),
    abstract: orNull(squash(h.abstract)),
    doi: orNull(str(h.doi).trim()),
    arxiv: orNull(h.arxiv ? unversioned(h.arxiv) : ""),
    url: orNull(str(h.url).trim()),
    pdf: orNull(str(h.pdf).trim()),
    citations: intOrNull(h.citations),
    sources: [source],
  };
}

// ---------------------------------------------------------------------- URLs

/** The request URL of one source (`opts`: limit, contact, endpoints). */
export function buildUrl(source, query, opts) {
  opts = opts || {};
  const n = opts.limit || 10;
  const base = trimBase((opts.endpoints && opts.endpoints[source]) || ENDPOINTS[source]);
  const q = str(query).trim();
  const mailto = opts.contact ? "&mailto=" + enc(opts.contact) : "";
  switch (source) {
    case "arxiv": {
      const toks = q.split(/\s+/).filter(Boolean).map((t) => "all:" + enc(t));
      return base + "?search_query=" + toks.join("+AND+") + "&start=0&max_results=" + n;
    }
    case "crossref":
      return base + "/works?query.bibliographic=" + enc(q) + "&rows=" + n + mailto;
    case "openalex":
      return base + "/works?search=" + enc(q) + "&per-page=" + n + mailto;
    case "semanticscholar":
      return base + "/graph/v1/paper/search?query=" + enc(q) + "&limit=" + n + "&fields=" + S2_FIELDS;
    case "dblp":
      return base + "/search/publ/api?q=" + enc(q) + "&format=json&h=" + n;
    default:
      throw new Error("unknown source " + JSON.stringify(source));
  }
}

/** Request URLs of `opts.sources` (default: all five), by source name. */
export function buildUrls(query, opts) {
  opts = opts || {};
  const out = {};
  for (const s of opts.sources || SOURCES) out[s] = buildUrl(s, query, opts);
  return out;
}

// ------------------------------------------------------------------- parsers

const XML_ENTITIES = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };
function xmlText(s) {
  return str(s)
    .replace(/<!\[CDATA\[([\s\S]*?)\]\]>/g, "$1")
    .replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (m, e) => {
      if (e[0] === "#") {
        const c = e[1] === "x" || e[1] === "X" ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10);
        return Number.isFinite(c) ? String.fromCodePoint(c) : m;
      }
      return XML_ENTITIES[e.toLowerCase()] || m;
    });
}

function attr(tag, name) {
  const m = new RegExp("\\s" + name + "\\s*=\\s*(\"([^\"]*)\"|'([^']*)')").exec(tag);
  return m ? xmlText(m[2] != null ? m[2] : m[3]) : null;
}

/** Atom entries as plain records, via a small regex parser (no DOM needed). */
function arxivEntriesRegex(xml) {
  const out = [];
  const inner = (body, tag) => {
    const m = new RegExp("<" + tag + "(?:\\s[^>]*)?>([\\s\\S]*?)</" + tag + ">").exec(body);
    return m ? xmlText(m[1]) : null;
  };
  for (const m of str(xml).matchAll(/<entry(?:\s[^>]*)?>([\s\S]*?)<\/entry>/g)) {
    const body = m[1];
    const authors = [];
    for (const a of body.matchAll(/<author(?:\s[^>]*)?>([\s\S]*?)<\/author>/g)) authors.push(inner(a[1], "name") || "");
    let pdf = null;
    for (const l of body.matchAll(/<link\b[^>]*>/g)) if (attr(l[0], "title") === "pdf") pdf = attr(l[0], "href");
    out.push({
      id: inner(body, "id"),
      title: inner(body, "title"),
      summary: inner(body, "summary"),
      published: inner(body, "published"),
      authors,
      doi: inner(body, "arxiv:doi"),
      journal: inner(body, "arxiv:journal_ref"),
      pdf,
    });
  }
  return out;
}

function arxivEntriesDOM(xml, Parser) {
  const doc = new Parser().parseFromString(str(xml), "application/xml");
  if (doc.getElementsByTagName("parsererror").length) throw new Error("arXiv: malformed XML");
  const kids = (n, local) => Array.from(n.childNodes || []).filter((c) => c.nodeType === 1 && (c.localName || c.nodeName.replace(/^.*:/, "")) === local);
  const text = (n, local) => {
    const k = kids(n, local)[0];
    return k ? k.textContent : null;
  };
  const entries = Array.from(doc.getElementsByTagName("*")).filter((e) => (e.localName || e.nodeName) === "entry");
  return entries.map((e) => ({
    id: text(e, "id"),
    title: text(e, "title"),
    summary: text(e, "summary"),
    published: text(e, "published"),
    authors: kids(e, "author").map((a) => text(a, "name") || ""),
    doi: text(e, "doi"),
    journal: text(e, "journal_ref"),
    pdf: (kids(e, "link").find((l) => l.getAttribute("title") === "pdf") || { getAttribute: () => null }).getAttribute("href"),
  }));
}

/** Hits of an arXiv Atom response. Uses DOMParser when available. */
export function parseArxiv(xml, opts) {
  const Parser = opts && "DOMParser" in opts ? opts.DOMParser : globalThis.DOMParser;
  const entries = typeof Parser === "function" ? arxivEntriesDOM(xml, Parser) : arxivEntriesRegex(xml);
  return entries.map((e) => {
    const rawId = squash(e.id);
    const idm = /\/abs\/(.+)$/.exec(rawId);
    const id = unversioned(idm ? idm[1] : rawId.split("/").pop());
    return hit("arxiv", {
      title: e.title,
      authors: e.authors,
      venue: squash(e.journal) || "arXiv",
      year: e.published ? str(e.published).trim().slice(0, 4) : null,
      abstract: e.summary,
      doi: e.doi,
      arxiv: id,
      url: id ? "https://arxiv.org/abs/" + id : null,
      pdf: e.pdf,
    });
  });
}

function crossrefYear(it) {
  for (const k of ["published-print", "published-online", "issued"]) {
    const p = it[k] && it[k]["date-parts"];
    const y = p && p[0] && intOrNull(p[0][0]);
    if (y != null) return y;
  }
  return null;
}

/** Hits of a Crossref `/works` response (`message.items`). */
export function parseCrossref(json) {
  const items = (asJSON(json).message || {}).items || [];
  return items.map((it) =>
    hit("crossref", {
      title: (it.title || [])[0],
      authors: (it.author || []).map((a) => (a.given && a.family ? a.given + " " + a.family : a.family || a.name || a.given || "")),
      venue: (it["container-title"] || [])[0],
      year: crossrefYear(it),
      abstract: it.abstract ? stripTags(it.abstract) : null,
      doi: it.DOI,
      url: it.DOI ? "https://doi.org/" + it.DOI : it.URL,
      citations: it["is-referenced-by-count"],
      pdf: null,
    }),
  );
}

function invertedAbstract(idx) {
  if (!idx || typeof idx !== "object") return null;
  const words = [];
  for (const [w, ps] of Object.entries(idx)) for (const p of ps || []) words[p] = w;
  const s = words.filter((w) => w != null).join(" ");
  return s || null;
}

/** Hits of an OpenAlex `/works` response (`results`). */
export function parseOpenAlex(json) {
  const results = asJSON(json).results || [];
  return results.map((r) => {
    const pl = r.primary_location || {};
    const doi = r.doi ? str(r.doi).replace(/^https?:\/\/(dx\.)?doi\.org\//i, "") : null;
    let arxiv = arxivFromUrl(pl.landing_page_url);
    for (const l of r.locations || []) if (!arxiv) arxiv = arxivFromUrl(l && l.landing_page_url);
    const oa = r.open_access && r.open_access.is_oa;
    return hit("openalex", {
      title: r.display_name || r.title,
      authors: (r.authorships || []).map((a) => (a.author && a.author.display_name) || ""),
      venue: pl.source && pl.source.display_name,
      year: r.publication_year,
      abstract: invertedAbstract(r.abstract_inverted_index),
      doi,
      arxiv,
      url: pl.landing_page_url || (doi ? "https://doi.org/" + doi : null),
      citations: r.cited_by_count,
      pdf: oa && r.best_oa_location ? r.best_oa_location.pdf_url : null,
    });
  });
}

/** Hits of a Semantic Scholar `/graph/v1/paper/search` response (`data`). */
export function parseS2(json) {
  const data = asJSON(json).data || [];
  return data.map((p) => {
    const ids = p.externalIds || {};
    return hit("semanticscholar", {
      title: p.title,
      authors: (p.authors || []).map((a) => (a && a.name) || ""),
      venue: p.venue,
      year: p.year,
      abstract: p.abstract,
      doi: ids.DOI,
      arxiv: ids.ArXiv,
      url: p.url,
      citations: p.citationCount,
      pdf: p.openAccessPdf && p.openAccessPdf.url,
    });
  });
}

const first = (v) => (Array.isArray(v) ? v[0] : v);

/** Hits of a DBLP `/search/publ/api?format=json` response (`result.hits.hit`). */
export function parseDblp(json) {
  const hits = (((asJSON(json).result || {}).hits || {}).hit) || [];
  return (Array.isArray(hits) ? hits : [hits]).map((h) => {
    const info = h.info || {};
    let authors = (info.authors || {}).author || [];
    if (!Array.isArray(authors)) authors = [authors];
    const ee = first(info.ee);
    return hit("dblp", {
      title: squash(info.title).replace(/\.$/, ""),
      authors: authors.map((a) => (typeof a === "string" ? a : (a && a.text) || "")),
      venue: first(info.venue),
      year: info.year,
      doi: info.doi,
      url: ee || info.url,
      arxiv: arxivFromUrl(ee),
      citations: null,
      pdf: null,
    });
  });
}

export const PARSERS = { arxiv: parseArxiv, crossref: parseCrossref, openalex: parseOpenAlex, semanticscholar: parseS2, dblp: parseDblp };

// ------------------------------------------------------------ merge and rank

function keysOf(h) {
  const k = [];
  if (h.doi) k.push("doi:" + h.doi.toLowerCase());
  if (h.arxiv) k.push("arxiv:" + unversioned(h.arxiv));
  const t = norm(h.title);
  if (t.length >= 3) k.push("title:" + t);
  return k;
}

/** The `input` of the add action: `doi:..`, else `arXiv:..`, else the URL. */
export function inputOf(h) {
  return h.doi ? "doi:" + h.doi : h.arxiv ? "arXiv:" + h.arxiv : h.url || "";
}

/**
 * Merge hits (already in processing order) sharing a DOI, an arXiv ID or
 * a normalized title. First non-empty wins for scalar fields, the longest
 * author list, the largest citation count, the union of sources.
 */
export function dedupe(hits) {
  const groups = [];
  for (const h of hits) {
    const ks = keysOf(h);
    const g = groups.find((g) => ks.some((k) => g.keys.has(k)));
    if (!g) {
      groups.push({ keys: new Set(ks), hit: Object.assign({}, h, { authors: h.authors.slice(), sources: h.sources.slice() }) });
      continue;
    }
    for (const k of ks) g.keys.add(k);
    const m = g.hit;
    for (const f of ["title", "venue", "year", "abstract", "url", "doi", "arxiv", "pdf"]) if (!nonEmpty(m[f]) && nonEmpty(h[f])) m[f] = h[f];
    if (h.authors.length > m.authors.length) m.authors = h.authors.slice();
    if (h.citations != null) m.citations = m.citations == null ? h.citations : Math.max(m.citations, h.citations);
    for (const s of h.sources) if (!m.sources.includes(s)) m.sources.push(s);
  }
  return groups.map((g) => Object.assign(g.hit, { input: inputOf(g.hit) }));
}

/** Score, sort (score desc, year desc with null last, title asc) and round scores. */
export function rank(hits, query, currentYear) {
  const qn = norm(query);
  const qt = new Set(qn.split(" ").filter(Boolean));
  const scored = hits.map((h) => {
    const tn = norm(h.title);
    const tt = new Set(tn.split(" ").filter(Boolean));
    let common = 0;
    for (const t of qt) if (tt.has(t)) common++;
    let s = tn === qn ? 100 : qn && tn.includes(qn) ? 40 : 0;
    s += (30 * common) / Math.max(1, qt.size);
    s += 10 * Math.log10(1 + (h.citations || 0));
    if (h.year) s += Math.min(5, Math.max(0, 5 - (currentYear - h.year) / 4));
    s += 2 * (h.sources.length - 1);
    if (h.pdf) s += 1;
    return Object.assign({}, h, { score: s });
  });
  scored.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score;
    if (a.year !== b.year) return a.year == null ? 1 : b.year == null ? -1 : b.year - a.year;
    return a.title < b.title ? -1 : a.title > b.title ? 1 : 0;
  });
  for (const h of scored) h.score = Math.round(h.score * 1000) / 1000;
  return scored;
}

/**
 * Rate limiter: `wait(source)` resolves when a request to that API is
 * allowed (`intervals[source]` ms after the previous one). `now` and
 * `sleep` can be replaced (tests).
 */
export function createLimiter(opts) {
  opts = opts || {};
  const intervals = Object.assign({}, INTERVALS, opts.intervals || {});
  const now = opts.now || (() => Date.now());
  const sleep = opts.sleep || ((ms) => new Promise((r) => setTimeout(r, ms)));
  const next = new Map();
  return {
    intervals,
    async wait(source) {
      const t = now();
      const at = Math.max(t, next.get(source) || 0);
      next.set(source, at + (intervals[source] != null ? intervals[source] : 250));
      if (at > t) await sleep(at - t);
    },
  };
}

/**
 * Search `opts.sources` (default: all five) directly with `opts.fetch`,
 * merge and rank. Resolves `{query, hits, sources: [{name, status, count,
 * error?}]}` (the daemon's `ref.search` result). A failing source is
 * reported and does not affect the others.
 */
export async function search(query, opts) {
  opts = opts || {};
  const f = opts.fetch || globalThis.fetch;
  const sources = (opts.sources || SOURCES).filter((s) => SOURCES.includes(s));
  const limit = opts.limit || 10;
  const wait = opts.wait || (() => undefined);
  const settled = await Promise.allSettled(
    sources.map(async (s) => {
      await wait(s);
      const res = await f(buildUrl(s, query, { limit, contact: opts.contact, endpoints: opts.endpoints }), { headers: { Accept: s === "arxiv" ? "application/atom+xml" : "application/json" } });
      if (!res || (res.ok === false && res.status !== 200)) throw new Error("HTTP " + (res ? res.status : "error"));
      const body = s === "arxiv" ? await res.text() : typeof res.json === "function" ? await res.json() : JSON.parse(await res.text());
      return PARSERS[s](body);
    }),
  );
  const bySource = {};
  const status = sources.map((s, i) => {
    const r = settled[i];
    if (r.status === "fulfilled") {
      bySource[s] = r.value;
      return { name: s, status: "ok", count: r.value.length };
    }
    return { name: s, status: "error", count: 0, error: r.reason && r.reason.message ? r.reason.message : String(r.reason) };
  });
  const all = [];
  for (const s of MERGE_ORDER) if (bySource[s]) all.push(...bySource[s]);
  const year = opts.year || new Date().getFullYear();
  return { query, hits: rank(dedupe(all), query, year).slice(0, limit), sources: status };
}

// -------------------------------------------------------------------- widget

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

let mounts = 0;

/** Mount the search box (see the header comment). */
export default function mount(el, props, slot, api) {
  props = props || {};
  api = api || {};
  const doc = el.ownerDocument;
  injectStyle(doc, el);
  const uid = "helia-paper-search-" + ++mounts;
  const limit = props.limit || 10;
  const actionName = props.action || "add-paper";
  const debounce = props.debounce != null ? props.debounce : 400;
  const year = props.year || new Date().getFullYear();
  const wanted = Array.isArray(props.sources) && props.sources.length ? props.sources.filter((s) => SOURCES.includes(s)) : SOURCES;
  const served = !!api.served && typeof api.call === "function";
  const limiter = createLimiter({ intervals: props.intervals });
  const cache = new Map();
  const existing = props.existing || {};
  const haveDois = new Set((existing.dois || []).map((d) => str(d).trim().toLowerCase()));
  const haveArxiv = new Set((existing.arxiv || []).map((a) => unversioned(a)));

  const h = (tag, attrs, ...children) => {
    const e = doc.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) if (v != null && v !== false) e.setAttribute(k, v === true ? "" : String(v));
    for (const c of children) if (c != null) e.appendChild(typeof c === "string" ? doc.createTextNode(c) : c);
    return e;
  };

  const root = h("section", { class: "helia-paper-search", "aria-label": "Paper search" });
  const form = h("form", { class: "helia-paper-search-form", role: "search" });
  const input = h("input", {
    id: uid + "-q",
    type: "search",
    autocomplete: "off",
    spellcheck: "false",
    placeholder: props.placeholder || "Search arXiv, Crossref, OpenAlex, Semantic Scholar, DBLP",
    "aria-describedby": uid + "-status",
  });
  form.appendChild(h("label", { for: uid + "-q" }, "Search papers"));
  form.appendChild(input);
  root.appendChild(form);
  if (!served && wanted.some((s) => !CORS_SOURCES.includes(s))) root.appendChild(h("p", { class: "helia-paper-search-note" }, NOTE));
  const status = h("p", { class: "helia-paper-search-status", id: uid + "-status", role: "status", "aria-live": "polite" });
  const errors = h("ul", { class: "helia-paper-search-errors", hidden: true });
  const results = h("ol", { class: "helia-paper-search-results", "aria-label": "Search results" });
  root.appendChild(status);
  root.appendChild(errors);
  root.appendChild(results);
  el.appendChild(root);

  let timer = null;
  let seq = 0;
  let disposed = false;

  const inNotes = (hit) => (hit.doi && haveDois.has(str(hit.doi).toLowerCase())) || (hit.arxiv && haveArxiv.has(unversioned(hit.arxiv)));

  const addMessage = (res) => {
    if (!res) return { kind: "error", text: "Could not add the paper." };
    if (res.status === "applied") return { kind: "ok", text: "Added" };
    if (res.status === "queued") {
      const n = res.pending;
      return { kind: "queued", text: "Queued in the edit outbox (" + (typeof n === "number" ? n + " pending; " : "") + "apply with helia apply)" };
    }
    if (res.status === "unavailable") return { kind: "error", text: "Adding papers is unavailable here." };
    return { kind: "error", text: res.error ? String(res.error) : "Rejected." };
  };

  const renderHit = (hit) => {
    const li = h("li", { class: "helia-paper-search-hit" });
    const title = hit.title || hit.input || "(untitled)";
    li.appendChild(h("div", { class: "helia-paper-search-title" }, hit.url ? h("a", { href: hit.url, rel: "noopener", target: "_blank" }, title) : title));
    const meta = [];
    const authors = hit.authors || [];
    if (authors.length) meta.push(authors.slice(0, 3).join(", ") + (authors.length > 3 ? " et al." : ""));
    if (hit.venue) meta.push(hit.venue);
    if (hit.year != null) meta.push(String(hit.year));
    if (meta.length) li.appendChild(h("p", { class: "helia-paper-search-meta" }, meta.join(" · ")));
    if (hit.abstract) {
      const full = String(hit.abstract);
      const p = h("p", { class: "helia-paper-search-abstract" });
      const span = h("span", {}, full.length > 240 ? full.slice(0, 240).trimEnd() + "…" : full);
      p.appendChild(span);
      if (full.length > 240) {
        let open = false;
        const more = h("button", { type: "button", "aria-expanded": "false" }, "more");
        more.addEventListener("click", () => {
          open = !open;
          span.textContent = open ? full : full.slice(0, 240).trimEnd() + "…";
          more.textContent = open ? "less" : "more";
          more.setAttribute("aria-expanded", open ? "true" : "false");
        });
        p.appendChild(doc.createTextNode(" "));
        p.appendChild(more);
      }
      li.appendChild(p);
    }
    const row = h("div", { class: "helia-paper-search-row" });
    for (const s of hit.sources || []) row.appendChild(h("span", { class: "helia-paper-search-badge", "data-source": s }, LABELS[s] || s));
    if (hit.pdf) row.appendChild(h("a", { class: "helia-paper-search-badge helia-paper-search-pdf", href: hit.pdf, rel: "noopener", target: "_blank", "aria-label": "PDF of " + title }, "PDF"));
    if (hit.citations != null) row.appendChild(h("span", { class: "helia-paper-search-cites" }, hit.citations + " citation" + (hit.citations === 1 ? "" : "s")));
    if (inNotes(hit)) {
      row.appendChild(h("span", { class: "helia-paper-search-in" }, "In your notes"));
    } else if (hit.input) {
      const btn = h("button", { type: "button", class: "helia-paper-search-add", "aria-label": "Add “" + title + "” to your notes" }, "Add");
      const note = h("span", { class: "helia-paper-search-add-status", role: "status", "aria-live": "polite" });
      btn.addEventListener("click", async () => {
        if (typeof api.action !== "function") {
          note.setAttribute("data-kind", "error");
          note.textContent = "This page's widget runtime cannot run actions.";
          return;
        }
        btn.disabled = true;
        note.removeAttribute("data-kind");
        note.textContent = "Adding…";
        let res;
        try {
          res = await api.action(actionName, { id: hit.input });
        } catch (e) {
          res = { status: "rejected", error: e && e.message ? e.message : String(e) };
        }
        const m = addMessage(res);
        note.setAttribute("data-kind", m.kind);
        note.textContent = m.text;
        if (m.kind === "error") btn.disabled = false;
      });
      row.appendChild(btn);
      row.appendChild(note);
    }
    li.appendChild(row);
    return li;
  };

  const render = (r) => {
    results.replaceChildren();
    errors.replaceChildren();
    const bad = (r.sources || []).filter((s) => s.status === "error");
    for (const s of bad) errors.appendChild(h("li", { "data-source": s.name }, (LABELS[s.name] || s.name) + ": " + (s.error || "failed")));
    errors.hidden = !bad.length;
    const hits = r.hits || [];
    for (const hit of hits) results.appendChild(renderHit(hit));
    status.textContent = hits.length ? hits.length + " result" + (hits.length === 1 ? "" : "s") : "No results.";
  };

  const run = async (q) => {
    const key = q.replace(/\s+/g, " ");
    const my = ++seq;
    let r = cache.get(key);
    if (!r) {
      status.textContent = "Searching…";
      try {
        if (served) {
          const params = { query: key, limit };
          if (Array.isArray(props.sources) && props.sources.length) params.sources = wanted;
          r = await api.call("ref.search", params);
        } else {
          r = await search(key, {
            sources: wanted.filter((s) => CORS_SOURCES.includes(s)),
            limit,
            contact: props.contact || null,
            endpoints: props.endpoints,
            year,
            wait: (s) => limiter.wait(s),
          });
        }
        cache.set(key, r);
      } catch (e) {
        if (my === seq && !disposed) status.textContent = "Search failed: " + (e && e.message ? e.message : e);
        return;
      }
    }
    if (my !== seq || disposed) return;
    render(r);
  };

  const schedule = (now) => {
    clearTimeout(timer);
    const q = input.value.trim();
    if (q.length < 3) {
      seq++;
      results.replaceChildren();
      errors.replaceChildren();
      errors.hidden = true;
      status.textContent = q ? "Type at least 3 characters." : "";
      return;
    }
    if (now) run(q);
    else timer = setTimeout(() => run(q), debounce);
  };

  input.addEventListener("input", () => schedule(false));
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    schedule(true);
  });

  void slot;
  return () => {
    disposed = true;
    clearTimeout(timer);
  };
}
