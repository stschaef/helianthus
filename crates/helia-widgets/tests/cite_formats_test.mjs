// Tests of the built-in helia-cite-formats widget (base/widgets/cite-formats.js)
// under the DOM shim: tabs (click, arrow keys, ARIA), the highlighted blocks
// taken from the fallback slot, copy of the visible format, the remembered
// choice (api.shared), and the fallback kept when there is nothing to show.
//
//   node cite_formats_test.mjs <cite-formats.js>
//
// Prints "ok N name" per check and "all ok (N checks)"; exits nonzero on failure.

import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";
import { makeDocument, el, press, settle } from "./dom_shim.mjs";

const [widgetPath] = process.argv.slice(2);
if (!widgetPath) {
  console.error("usage: node cite_formats_test.mjs <cite-formats.js>");
  process.exit(2);
}
const w = await import(pathToFileURL(widgetPath).href);
const mount = w.default;

let passed = 0;
const ok = (name) => {
  passed++;
  console.log("ok " + passed + " " + name);
};

const BIB = "@article{knuth84,\n  author = {Donald E. Knuth},\n  title = {Literate Programming},\n  year = {1984}\n}";
const YML = "knuth84:\n  type: article\n  title: Literate Programming\n";
const PROPS = { key: "knuth84", bibtex: BIB, hayagriva: YML, "bib-file": "knuth84.bib", "yml-file": "knuth84.yml" };

let copied = [];
Object.defineProperty(globalThis, "navigator", {
  value: { clipboard: { writeText: async (t) => void copied.push(t) } },
  configurable: true,
  writable: true,
});

function store() {
  const m = new Map();
  return { m, get: async (k, d) => (m.has(k) ? m.get(k) : d), set: async (k, v) => void m.set(k, v), delete: async (k) => void m.delete(k) };
}

/** The fallback the reference layout writes (highlighted <pre>s). */
function fallback(doc) {
  const f = doc.createDocumentFragment();
  f.appendChild(el(doc, "div", { class: "helia-cite-key", "data-copy": "@knuth84" }, "Cite as @knuth84"));
  f.appendChild(el(doc, "div", { class: "helia-cite-format", "data-format": "bibtex" }, el(doc, "pre", { class: "helia-raw" }, el(doc, "code", { class: "language-bibtex" }, el(doc, "span", { class: "hl-meta" }, BIB)))));
  f.appendChild(el(doc, "div", { class: "helia-cite-format", "data-format": "hayagriva" }, el(doc, "details", {}, el(doc, "pre", { class: "helia-raw" }, el(doc, "code", { class: "language-yaml" }, YML)))));
  return f;
}

function setup(api, props) {
  const doc = makeDocument("https://example.net/knuth84.html");
  const host = el(doc, "div", { class: "helia-widget" });
  doc.body.appendChild(host);
  const cleanup = mount(host, props || PROPS, fallback(doc), api);
  const tabs = host.querySelectorAll('[role="tab"]');
  const panel = host.querySelector('[role="tabpanel"]');
  return { doc, host, tabs, panel, cleanup };
}

// Structure and ARIA.
{
  const s = store();
  const { host, tabs, panel, doc } = setup({ shared: s });
  await settle();
  assert.equal(host.querySelectorAll('[role="tablist"]').length, 1);
  assert.deepEqual(tabs.map((t) => t.textContent), ["BibTeX", "hayagriva YAML", "@key"]);
  assert.equal(tabs[0].getAttribute("aria-selected"), "true");
  assert.equal(tabs[0].getAttribute("tabindex"), "0");
  assert.equal(tabs[1].getAttribute("tabindex"), "-1");
  assert.equal(panel.getAttribute("aria-labelledby"), tabs[0].getAttribute("id"));
  assert.equal(tabs[0].getAttribute("aria-controls"), panel.getAttribute("id"));
  ok("tablist, tabs and tabpanel with ARIA state");
  // The highlighted block from the slot is shown (not re-rendered as text).
  assert.ok(panel.querySelector(".hl-meta"), "highlighted bibtex from the slot");
  assert.equal(panel.textContent, BIB);
  assert.ok(doc.getElementById("helia-cite-formats-style"), "themed style injected");
  ok("panel shows the slot's highlighted BibTeX");
  const dl = host.querySelector(".helia-cite-formats-download");
  assert.equal(dl.getAttribute("href"), "knuth84.bib");
  ok("download link for the visible format");
}

// Clicking and keyboard navigation; copy copies the visible format; choice saved.
{
  copied = [];
  const s = store();
  const { host, tabs, panel, doc } = setup({ shared: s });
  await settle();
  tabs[1].click();
  await settle();
  assert.equal(tabs[1].getAttribute("aria-selected"), "true");
  assert.equal(tabs[0].getAttribute("aria-selected"), "false");
  assert.equal(panel.textContent, YML);
  assert.equal(s.m.get("format"), "hayagriva");
  assert.equal(host.querySelector(".helia-cite-formats-download").getAttribute("href"), "knuth84.yml");
  ok("click selects a tab and remembers it");
  host.querySelector('[data-action="copy"]').click();
  await settle();
  assert.deepEqual(copied, [YML]);
  assert.match(host.querySelector('[role="status"]').textContent, /Copied hayagriva YAML/);
  ok("copy copies the visible format");
  const tablist = host.querySelector('[role="tablist"]');
  const ev = press(tablist, "ArrowRight");
  assert.ok(ev.defaultPrevented);
  assert.equal(tabs[2].getAttribute("aria-selected"), "true");
  assert.equal(doc.activeElement, tabs[2]);
  assert.equal(panel.textContent, "@knuth84\n\\cite{knuth84}\n");
  press(tablist, "ArrowRight");
  assert.equal(tabs[0].getAttribute("aria-selected"), "true", "wraps around");
  press(tablist, "End");
  assert.equal(tabs[2].getAttribute("aria-selected"), "true");
  press(tablist, "Home");
  assert.equal(tabs[0].getAttribute("aria-selected"), "true");
  press(tablist, "ArrowLeft");
  assert.equal(tabs[2].getAttribute("aria-selected"), "true");
  assert.equal(doc.activeElement, tabs[2]);
  ok("arrow keys, Home and End move focus and selection");
  copied = [];
  host.querySelector('[data-action="copy"]').click();
  await settle();
  assert.deepEqual(copied, ["@knuth84"]);
  assert.equal(s.m.get("format"), "key");
  ok("copy of the citation key");
}

// The remembered choice applies on the next page.
{
  const s = store();
  s.m.set("format", "hayagriva");
  const { tabs, panel } = setup({ shared: s });
  await settle();
  assert.equal(tabs[1].getAttribute("aria-selected"), "true");
  assert.equal(panel.textContent, YML);
  s.m.set("format", "bogus");
  const b = setup({ shared: s });
  await settle();
  assert.equal(b.tabs[0].getAttribute("aria-selected"), "true", "unknown stored format ignored");
  // api.local when there is no api.shared; no api at all works too.
  const l = store();
  l.m.set("format", "key");
  const c = setup({ local: l });
  await settle();
  assert.equal(c.tabs[2].getAttribute("aria-selected"), "true");
  const d = setup(undefined);
  await settle();
  assert.equal(d.tabs[0].getAttribute("aria-selected"), "true");
  ok("remembered format per device (api.shared, else api.local)");
}

// Without hayagriva: two tabs; plain text when the slot has no block.
{
  const doc = makeDocument("https://example.net/x.html");
  const host = el(doc, "div", {});
  doc.body.appendChild(host);
  mount(host, { key: "x", bibtex: "@misc{x,\n  title = {T}\n}" }, doc.createDocumentFragment(), {});
  const tabs = host.querySelectorAll('[role="tab"]');
  assert.deepEqual(tabs.map((t) => t.textContent), ["BibTeX", "@key"]);
  assert.equal(host.querySelector('[role="tabpanel"]').textContent, "@misc{x,\n  title = {T}\n}\n");
  assert.ok(host.querySelector(".helia-cite-formats-download").hasAttribute("hidden"));
  ok("formats without data are left out; plain text without a slot block");
}

// Nothing to show: the fallback stays; cleanup empties the element.
{
  const doc = makeDocument("https://example.net/x.html");
  const host = el(doc, "div", {});
  doc.body.appendChild(host);
  mount(host, {}, fallback(doc), {});
  assert.ok(host.querySelector('[data-format="bibtex"] pre'), "fallback kept");
  assert.equal(host.querySelectorAll('[role="tab"]').length, 0);
  const s = setup({ shared: store() });
  s.cleanup();
  assert.equal(s.host.childNodes.length, 0);
  ok("fallback kept when there is nothing to show; cleanup");
}

console.log("all ok (" + passed + " checks)");
