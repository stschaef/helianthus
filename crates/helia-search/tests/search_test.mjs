// Node tests of base/theme/search.js, run by the Rust tests:
//
//   node search_test.mjs text <cases.json>         text functions vs the Rust outputs in cases.json
//   node search_test.mjs engine <search-dir> <queries.json>
//                                                 print JSON results of each query (fresh engine per
//                                                 query, with the files and bytes it loaded)
//   node search_test.mjs ui <search-dir> <query> <tag>
//                                                 the palette under the helia-widgets DOM shim
//
// Prints "all ok" (text, ui) or the JSON results (engine); exits nonzero on failure.

import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

const here = path.dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);
const S = require(path.join(here, "../../../base/theme/search.js"));
const shim = await import(path.join(here, "../../helia-widgets/tests/dom_shim.mjs"));

const [mode, a1, a2, a3, a4] = process.argv.slice(2);

function fileLoader(dir, stats) {
  return (key, hash) => {
    const file = path.join(dir, S.fileOf(key) + ".js");
    const txt = fs.readFileSync(file, "utf8");
    if (stats) {
      stats.files.push(S.fileOf(key) + ".js" + (hash ? "?" + hash : ""));
      stats.bytes += Buffer.byteLength(txt);
    }
    let out;
    new Function("heliaSearchData", txt)((k, d) => {
      assert.equal(k, key, "file " + file + " registers the wrong key");
      out = d;
    });
    return Promise.resolve(out);
  };
}

if (mode === "text") {
  const cases = JSON.parse(fs.readFileSync(a1, "utf8"));
  for (const [i, o] of cases.fold) assert.equal(S.fold(i), o, "fold " + JSON.stringify(i));
  for (const [i, o] of cases.words) assert.deepEqual(S.words(i), o, "words " + JSON.stringify(i));
  for (const [i, o] of cases.tokens)
    assert.deepEqual(
      S.tokens(i).map((t) => t.word),
      o,
      "tokens " + JSON.stringify(i),
    );
  for (const [i, o] of cases.stem) assert.equal(S.stem(i), o, "stem " + JSON.stringify(i));
  for (const [i, o] of cases.safe) assert.equal(S.safeName(i), o, "safe_name " + JSON.stringify(i));
  for (const [i, o] of cases.shard) assert.equal(S.shardKey(i[0], i[1]), o, "shard_key " + JSON.stringify(i));
  for (const [i, o] of cases.score) assert.equal(S.fieldScore(i), o, "field_score " + i);
  for (const [i, o] of cases.parse) {
    const q = S.parseQuery(i);
    assert.deepEqual({ words: q.words, prefix: q.prefix, filters: q.filters }, o, "parse " + JSON.stringify(i));
  }
  for (const [body, query, max, text, hl] of cases.snippet) {
    const s = S.snippet(body, S.parseQuery(query), max);
    assert.equal(s.text, text, "snippet text for " + JSON.stringify(query));
    assert.deepEqual(s.hl, hl, "snippet highlights for " + JSON.stringify(query));
  }
  explainCases();
  console.log("all ok");
} else if (mode === "engine") {
  const queries = JSON.parse(fs.readFileSync(a2, "utf8"));
  const out = [];
  for (const q of queries) {
    const stats = { files: [], bytes: 0 };
    const eng = new S.Engine(fileLoader(a1, stats));
    const t0 = performance.now();
    const hits = await eng.search(q.query, q.limit);
    const ms = performance.now() - t0;
    out.push({
      query: q.query,
      // formulas as `$source$`, the way the Rust hits (and the CLI) print them
      hits: hits.map((h) => {
        const x = S.expandMath(h.snippet, h.highlights, (h.math || []).map((m) => m[1]));
        return { id: h.id, score: h.score, href: h.href, snippet: x.text, highlights: x.hl };
      }),
      files: stats.files,
      bytes: stats.bytes,
      ms,
    });
  }
  console.log(JSON.stringify(out));
} else if (mode === "ui") {
  await ui(a1, a2, a3);
  console.log("all ok");
} else {
  console.error("usage: search_test.mjs text|engine|ui ...");
  process.exit(2);
}

function key(target, k, mods) {
  const ev = new shim.Event("keydown", { key: k });
  Object.assign(ev, { ctrlKey: false, metaKey: false, altKey: false, shiftKey: false }, mods || {});
  target.dispatchEvent(ev);
  return ev;
}

async function ui(dir, query, tag) {
  const doc = shim.makeDocument("https://example.net/a.html");
  const header = shim.el(doc, "header", { class: "helia-header" }, shim.el(doc, "button", { class: "helia-theme-toggle" }, "dark"));
  const other = shim.el(doc, "input", { type: "text", class: "page-input" });
  doc.body.append(header, other);
  const navs = [];
  const p = S.install(doc, {}, { base: "https://example.net/", load: fileLoader(dir), navigate: (h) => navs.push(h) });

  // The header button sits right after the theme toggle.
  const btn = header.querySelector(".helia-search-button");
  assert.ok(btn, "search button in the header");
  assert.equal(header.children[1], btn);
  assert.equal(btn.getAttribute("aria-haspopup"), "dialog");
  assert.equal(p.state.open, false);

  // "/" while typing in a page input does nothing.
  const ev0 = new shim.Event("keydown", { key: "/" });
  ev0.target = other;
  other.dispatchEvent(ev0);
  assert.equal(p.state.open, false, "/ in an input must not open the palette");

  // "/" opens the palette with the input focused.
  btn.focus();
  const ev1 = key(doc.body, "/");
  assert.ok(ev1.defaultPrevented);
  assert.equal(p.state.open, true);
  const u = p.ui;
  assert.equal(u.backdrop.hidden, false);
  assert.equal(u.dialog.getAttribute("role"), "dialog");
  assert.equal(u.dialog.getAttribute("aria-modal"), "true");
  assert.equal(doc.activeElement, u.input);
  assert.ok(doc.documentElement.classList.contains("helia-search-open"));

  // Results as you type.
  shim.typeInto(u.input, query);
  await shim.settle(10);
  const items = () => u.list.querySelectorAll(".helia-search-result");
  const n = items().length;
  assert.ok(n >= 2, "at least two results for " + query + ", got " + n);
  assert.equal(items()[0].getAttribute("aria-selected"), "true");
  assert.equal(u.input.getAttribute("aria-activedescendant"), items()[0].id);
  assert.equal(u.input.getAttribute("aria-expanded"), "true");
  assert.match(u.status.textContent, /results?/);
  assert.ok(u.list.querySelector("mark"), "matches are highlighted");
  for (const it of items()) assert.ok(it.querySelector("a").href.startsWith("https://example.net/"), "absolute hrefs");

  // Arrow keys move (and wrap).
  key(u.input, "ArrowDown");
  assert.equal(p.state.active, 1);
  assert.equal(items()[1].getAttribute("aria-selected"), "true");
  assert.equal(items()[0].getAttribute("aria-selected"), "false");
  key(u.input, "ArrowUp");
  key(u.input, "ArrowUp");
  assert.equal(p.state.active, n - 1, "ArrowUp wraps to the last result");
  key(u.input, "ArrowDown");
  assert.equal(p.state.active, 0);

  // Tab stays inside the dialog.
  u.input.focus();
  key(u.input, "Tab");
  assert.equal(doc.activeElement, u.close);
  key(u.close, "Tab");
  assert.equal(doc.activeElement, u.input);
  key(u.input, "Tab", { shiftKey: true });
  assert.equal(doc.activeElement, u.close);
  u.input.focus();

  // Enter opens the active result and closes the palette.
  key(u.input, "ArrowDown");
  const expected = items()[1].querySelector("a").href;
  key(u.input, "Enter");
  assert.deepEqual(navs, [expected]);
  assert.equal(p.state.open, false);
  assert.equal(u.backdrop.hidden, true);

  // Ctrl-K toggles; Esc closes and gives focus back.
  btn.focus();
  key(doc.body, "k", { ctrlKey: true });
  assert.equal(p.state.open, true);
  key(u.input, "Escape");
  assert.equal(p.state.open, false);
  assert.equal(doc.activeElement, btn, "focus returns to the opener");
  key(doc.body, "K", { metaKey: true });
  assert.equal(p.state.open, true);
  key(doc.body, "k", { ctrlKey: true });
  assert.equal(p.state.open, false);

  // Filters narrow the results.
  btn.click();
  assert.equal(p.state.open, true);
  shim.typeInto(u.input, "tag:" + tag);
  await shim.settle(10);
  assert.ok(items().length >= 1, "tag filter finds entries");
  for (const it of items()) {
    const chips = it.querySelectorAll(".helia-search-tag").map((c) => c.textContent);
    assert.ok(chips.includes("#" + tag), "every result carries #" + tag + ": " + chips);
  }
  shim.typeInto(u.input, query + " kind:nonexistentkind");
  await shim.settle(10);
  assert.equal(items().length, 0);
  assert.equal(u.status.textContent, "No results");
  assert.equal(u.input.getAttribute("aria-expanded"), "false");

  // Clicking the backdrop closes.
  const click = new shim.Event("click");
  u.backdrop.dispatchEvent(click);
  assert.equal(p.state.open, false);

  // A failing loader reports instead of throwing.
  const doc2 = shim.makeDocument("https://example.net/");
  const p2 = S.install(doc2, {}, { load: () => Promise.reject(new Error("offline")) });
  p2.open();
  shim.typeInto(p2.ui.input, "x" + query);
  await shim.settle(10);
  assert.match(p2.ui.status.textContent, /unavailable: offline/);
  // Without a header the button floats.
  assert.ok(p2.button.classList.contains("helia-floating"));
  // With a site top bar the button goes at its end, not in the header.
  const doc3 = shim.makeDocument("https://example.net/");
  const bar = shim.el(doc3, "nav", { class: "helia-topbar" }, shim.el(doc3, "a", { class: "helia-home" }, "Home"));
  const header3 = shim.el(doc3, "header", { class: "helia-header" });
  doc3.body.append(bar, header3);
  const p3 = S.install(doc3, {}, { load: () => Promise.reject(new Error("offline")) });
  assert.equal(bar.children[1], p3.button);
  assert.equal(header3.querySelector(".helia-search-button"), null);
}

// The fzf path (JS only): why a hit matched, and which hits are noise.
function explainCases() {
  const e = ["krishnaswami_typed_2019", "A typed, algebraic approach to parsing", "reference", ["parsing"], "k.html", null,
    ["Jeremy Yallop", "Neel Krishnaswami"], ["PLDI"]];
  const line = S.entryLine(e);
  assert.equal(line, "A typed, algebraic approach to parsing  krishnaswami_typed_2019  reference  :parsing  Jeremy Yallop, Neel Krishnaswami, PLDI");
  const at = (sub, n) => { const i = Array.from(line).join("").indexOf(sub); return Array.from({ length: n ?? sub.length }, (_, k) => i + k); };
  // "krisn yallo" through the ID and an author: explained by author names, not the ID
  let x = S.explainMatch(e, new Set([...at("kris"), at("krishn")[5], ...at("Yallo")]), "krisn yallo");
  assert.ok(x.coherent);
  assert.deepEqual(x.title, []);
  assert.deepEqual(x.why.map((w) => [w.text, w.ranges]), [["Jeremy Yallop", [[7, 12]]], ["Neel Krishnaswami", [[5, 9]]]]);
  // a title match: highlighted in the title, nothing else to explain
  x = S.explainMatch(e, new Set(at("parsing")), "parsing");
  assert.deepEqual(x.title, [[31, 38]]);
  assert.equal(x.titleShare, 1);
  // a tag match: the tag is marked
  x = S.explainMatch(e, new Set(at(":parsing").slice(1)), "parsing");
  assert.deepEqual(x.tags, { parsing: true });
  assert.equal(x.titleShare, 0);
  // letters scattered over unrelated words: noise
  const t = Array.from(line);
  const scattered = new Set(["y", "a", "l", "o", "k", "r"].map((c, k) => t.indexOf(c, k * 6)));
  assert.equal(S.explainMatch(e, scattered, "krisn yallo").coherent, false);
}
